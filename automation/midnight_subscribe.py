#!/usr/bin/env python3
"""RTT-compensated midnight subscriber for GitHub Actions (isolated from main CLI).

Near zero-config storage:
- Default (plug-and-play): Needs only ONE GitHub Actions secret (`NCELL_SESSION`,
  the JSON from `session.json`). Rotated tokens are persisted in GitHub Actions
  Cache at `.ncell-state/session.enc`, AES-256-CBC encrypted using a key derived
  from `sha256(NCELL_SESSION)`. Re-uploading `NCELL_SESSION` automatically
  rotates the key and invalidates stale cached state.
- Optional Gist backend: If `NCELL_GIST_ID`, `NCELL_GIST_TOKEN`, and
  `NCELL_SESSION_KEY` are set, loads/saves `ncell-session.enc` in a private Gist.
"""

from __future__ import annotations

from datetime import datetime, timedelta, timezone
import hashlib
import http.client
import json
import os
from pathlib import Path
import socket
import statistics
import subprocess
import sys
import time
import urllib.request
import uuid

NPT = timezone(timedelta(hours=5, minutes=45))
HOST = "sca.ncell.com.np"
BASE_PATH = "/adl/et/telco/selfcare/ncell/api"
REFRESH_PATH = f"{BASE_PATH}/v1.0/user/refresh/token"
SUBSCRIBE_PATH = f"{BASE_PATH}/v1.0/billingmgt/product/subscribe"
CATEGORY_PATH = f"{BASE_PATH}/v1.0/query/category"
CATEGORY_PLANS_PATH = f"{BASE_PATH}/v1.0/product/category-plans"
BEST_OFFERS_PATH = f"{BASE_PATH}/v1.0/campaignmgt/campaigns/query/v2"

GIST_FILENAME = "ncell-session.enc"
STATE_FILE = Path(".ncell-state/session.enc")

DEFAULT_PLAN_ID = "1225"
BUILTIN_PLANS = {
    "1225": {
        "subscriptionCode": "5021027",
        "productName": "FREE 100MB_NcellApp",
        "productPrice": "0.00",
    }
}

DEFAULT_TARGET_HHMM = "00:00"
TARGET_SECOND_OFFSET = 1.025  # Target server-side arrival: HH:MM:01.025 +05:45
MAX_HALF_RTT_SECS = 0.220
MIN_SAFETY_AFTER_MIDNIGHT = 0.700  # Never send earlier than HH:MM:00.700 NPT
MAX_WAIT_SECS = 900.0
DEFAULT_MAX_LATE_SECS = 120.0
DEFAULT_MAX_RETRIES = 10
DEFAULT_RETRY_DELAY_SECS = 2.5


def fmt_npt(epoch: float) -> str:
    return datetime.fromtimestamp(epoch, tz=NPT).strftime("%Y-%m-%d %H:%M:%S.%f")[:-3]


def log(msg: str, at: float | None = None) -> None:
    stamp = fmt_npt(time.time() if at is None else at)
    print(f"[{stamp} +05:45] {msg}", flush=True)


def mask_github_secret(value: str | None) -> None:
    if value and os.environ.get("GITHUB_ACTIONS") == "true":
        for line in value.splitlines():
            if line:
                print(f"::add-mask::{line}", flush=True)


def mask_account_secrets(session: dict) -> None:
    mask_github_secret(session.get("active"))
    for acc in session.get("accounts") or []:
        mask_github_secret(acc.get("msisdn"))
        mask_github_secret(acc.get("device_id"))
        mask_github_secret(acc.get("access_token"))
        mask_github_secret(acc.get("refresh_token"))


def derive_cache_key(seed_secret: str) -> str:
    return hashlib.sha256(seed_secret.strip().encode("utf-8")).hexdigest()


def parse_target_hhmm(raw: str) -> tuple[int, int, float]:
    clean = raw.strip() or DEFAULT_TARGET_HHMM
    parts = clean.split(":")
    if len(parts) not in {2, 3}:
        raise ValueError(f"Invalid target_time '{raw}'; expected HH:MM or HH:MM:SS")
    hour, minute = int(parts[0]), int(parts[1])
    sec = float(parts[2]) + 0.025 if len(parts) == 3 else TARGET_SECOND_OFFSET
    if not (0 <= hour <= 23 and 0 <= minute <= 59 and 0 <= sec < 60):
        raise ValueError(f"Out-of-range target_time '{raw}'")
    return hour, minute, sec


def resolve_target_npt(
    now_ts: float, immediate: bool, target_hhmm: str = DEFAULT_TARGET_HHMM
) -> datetime:
    if immediate:
        return datetime.fromtimestamp(now_ts + 5.0, tz=NPT)
    hour, minute, sec_offset = parse_target_hhmm(target_hhmm)
    now_npt = datetime.fromtimestamp(now_ts, tz=NPT)
    whole_secs = int(sec_offset)
    micros = round((sec_offset - whole_secs) * 1_000_000)
    candidate = now_npt.replace(hour=hour, minute=minute, second=0, microsecond=0) + timedelta(
        seconds=whole_secs, microseconds=micros
    )
    diff = candidate - now_npt
    if diff < -timedelta(hours=12):
        candidate += timedelta(days=1)
    elif diff > timedelta(hours=12):
        candidate -= timedelta(days=1)
    return candidate


def openssl_encrypt(plaintext: str, key: str) -> str:
    proc = subprocess.run(
        [
            "openssl",
            "enc",
            "-aes-256-cbc",
            "-pbkdf2",
            "-iter",
            "100000",
            "-salt",
            "-base64",
            "-A",
            "-pass",
            "env:NCELL_ENC_PASS",
        ],
        input=plaintext.encode("utf-8"),
        capture_output=True,
        env={**os.environ, "NCELL_ENC_PASS": key},
        check=True,
    )
    return proc.stdout.decode("ascii").strip()


def openssl_decrypt(ciphertext: str, key: str) -> str:
    proc = subprocess.run(
        [
            "openssl",
            "enc",
            "-d",
            "-aes-256-cbc",
            "-pbkdf2",
            "-iter",
            "100000",
            "-base64",
            "-A",
            "-pass",
            "env:NCELL_ENC_PASS",
        ],
        input=ciphertext.strip().encode("ascii"),
        capture_output=True,
        env={**os.environ, "NCELL_ENC_PASS": key},
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"OpenSSL decryption failed (code {proc.returncode}): "
            f"{proc.stderr.decode('utf-8', errors='replace').strip()}"
        )
    return proc.stdout.decode("utf-8")


def gist_request(method: str, url: str, token: str, payload: dict | None = None) -> dict:
    data = None if payload is None else json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=data,
        method=method,
        headers={
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "User-Agent": "ncell-midnight-runner",
            "X-GitHub-Api-Version": "2022-11-28",
        },
    )
    with urllib.request.urlopen(req, timeout=20) as resp:
        return json.loads(resp.read().decode("utf-8"))


def load_session_from_gist(gist_id: str, token: str, enc_key: str) -> dict:
    gist = gist_request("GET", f"https://api.github.com/gists/{gist_id}", token)
    files = gist.get("files", {})
    if GIST_FILENAME not in files:
        raise RuntimeError(f"Private gist is missing {GIST_FILENAME}")
    file_obj = files[GIST_FILENAME]
    ciphertext = file_obj.get("content") or ""
    if file_obj.get("truncated") and file_obj.get("raw_url"):
        req = urllib.request.Request(
            file_obj["raw_url"],
            headers={"Authorization": f"Bearer {token}", "User-Agent": "ncell-midnight-runner"},
        )
        with urllib.request.urlopen(req, timeout=20) as resp:
            ciphertext = resp.read().decode("utf-8")
    session = json.loads(openssl_decrypt(ciphertext, enc_key))
    mask_account_secrets(session)
    return session


def save_session_to_gist(gist_id: str, token: str, enc_key: str, session: dict) -> None:
    plaintext = json.dumps(session, separators=(",", ":"))
    ciphertext = openssl_encrypt(plaintext, enc_key)
    gist_request(
        "PATCH",
        f"https://api.github.com/gists/{gist_id}",
        token,
        {"files": {GIST_FILENAME: {"content": ciphertext}}},
    )


def load_session_with_cache(
    seed_json: str, state_path: Path = STATE_FILE
) -> tuple[dict, str]:
    """Load latest encrypted session from Actions cache, falling back to `seed_json`."""
    seed_session = json.loads(seed_json)
    mask_account_secrets(seed_session)
    cache_key = derive_cache_key(seed_json)
    if state_path.is_file():
        ciphertext = state_path.read_text(encoding="utf-8").strip()
        if ciphertext:
            try:
                cached = json.loads(openssl_decrypt(ciphertext, cache_key))
                mask_account_secrets(cached)
                return cached, cache_key
            except (RuntimeError, json.JSONDecodeError):
                # Re-seeded NCELL_SESSION changes the derived key cleanly.
                log("Cached encrypted state did not match current NCELL_SESSION; using fresh secret.")
    return seed_session, cache_key


def save_session_to_cache(
    session: dict, cache_key: str, state_path: Path = STATE_FILE
) -> None:
    state_path.parent.mkdir(parents=True, exist_ok=True)
    plaintext = json.dumps(session, separators=(",", ":"))
    state_path.write_text(openssl_encrypt(plaintext, cache_key) + "\n", encoding="utf-8")


def active_account(session: dict) -> dict:
    active = session.get("active")
    accounts = session.get("accounts") or []
    for acc in accounts:
        if acc.get("msisdn") == active:
            return acc
    if accounts:
        return accounts[0]
    raise RuntimeError("No active account in session")


def parse_expiry_epoch(raw: str | None) -> float | None:
    if not raw:
        return None
    try:
        dt = datetime.fromisoformat(raw.replace("Z", "+00:00"))
        if dt.tzinfo is None:
            dt = dt.replace(tzinfo=NPT)
        return dt.timestamp()
    except ValueError:
        return None


def compute_expiry_iso(expires_in: object, now_utc: datetime) -> str | None:
    if isinstance(expires_in, str):
        parsed = parse_expiry_epoch(expires_in)
        if parsed is not None:
            return expires_in
        if expires_in.isdigit():
            expires_in = int(expires_in)
    if isinstance(expires_in, (int, float)) and expires_in > 0:
        return (now_utc + timedelta(seconds=int(expires_in))).isoformat()
    return None


def request_header(
    msisdn: str, action: str, now_utc: datetime, device_id: str | None = None
) -> dict:
    hdr = {
        "requestId": str(uuid.uuid4()),
        "timestamp": now_utc.strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z",
        "channel": "sca",
        "deviceType": "android",
        "clientip": "N/A",
        "action": action,
        "msisdn": msisdn,
        "location": "N/A",
        "primaryMsisdn": msisdn,
        "languageCode": "1",
    }
    if device_id is not None:
        hdr["deviceId"] = device_id
    return hdr


def ncell_post(path: str, payload: dict, token: str | None = None) -> tuple[int, dict]:
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    body = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    conn = http.client.HTTPSConnection(HOST, 443, timeout=20)
    try:
        conn.request("POST", path, body=body, headers=headers)
        resp = conn.getresponse()
        raw = resp.read().decode("utf-8", errors="replace")
        return resp.status, json.loads(raw)
    finally:
        conn.close()


def refresh_ncell_session(session: dict) -> dict:
    acc = active_account(session)
    msisdn = acc["msisdn"]
    device_id = acc.get("device_id") or ""
    old_refresh = acc.get("refresh_token") or ""
    if not old_refresh:
        raise RuntimeError("Saved session has no refresh_token")

    now_utc = datetime.now(timezone.utc)
    payload = {
        "refreshTokenRequest": {"refreshToken": old_refresh},
        "requestHeader": request_header(msisdn, "LOGOUT_ACTION", now_utc, device_id=device_id),
    }
    status, parsed = ncell_post(REFRESH_PATH, payload)
    hdr = parsed.get("responseHeader", {})
    code = str(hdr.get("responseCode", ""))
    desc_disp = str(hdr.get("responseDescDisplay", ""))
    if not (200 <= status < 300) or code != "200":
        raise RuntimeError(
            f"Token refresh rejected: HTTP {status} code={code} detail={desc_disp}"
        )

    auth_resp = parsed.get("userAuthResponse") or parsed.get("validateOTPResponse") or {}
    new_access = (auth_resp.get("accessToken") or "").strip()
    if not new_access:
        raise RuntimeError("Token refresh response missing accessToken")
    new_refresh = auth_resp.get("refreshToken") or old_refresh

    mask_github_secret(new_access)
    mask_github_secret(new_refresh)

    now_utc = datetime.now(timezone.utc)
    acc["access_token"] = new_access
    acc["refresh_token"] = new_refresh
    acc["token_saved_at"] = now_utc.isoformat()
    exp = compute_expiry_iso(auth_resp.get("expiresIn"), now_utc)
    if exp is not None:
        acc["access_token_expires_at"] = exp
    return session


def resolve_plan_spec(account: dict, plan_id: str) -> dict[str, str]:
    plan_id = plan_id.strip() or DEFAULT_PLAN_ID
    if plan_id in BUILTIN_PLANS:
        return BUILTIN_PLANS[plan_id]

    msisdn = account["msisdn"]
    token = account["access_token"]
    now_utc = datetime.now(timezone.utc)

    status, cats = ncell_post(
        CATEGORY_PATH,
        {"requestHeader": request_header(msisdn, "SHOP", now_utc), "roaming": False},
        token=token,
    )
    if not (200 <= status < 300):
        raise RuntimeError(f"Failed to query plan categories (HTTP {status})")

    for cat in cats.get("categoryList") or []:
        if cat.get("name") not in {"GSM_DATA", "GSM_VOICE", "GSM_SMS"}:
            continue
        cat_id = cat.get("id")
        if cat_id is None:
            continue
        _, res = ncell_post(
            CATEGORY_PLANS_PATH,
            {
                "languageCode": "1",
                "keyword": "",
                "pageableDto": {"pageNumber": 0, "pageSize": 100},
                "sortby": {"name": "price", "isDescending": False},
                "categoryId": cat_id,
                "msisdn": msisdn,
                "requestHeader": request_header(msisdn, "SHOP", datetime.now(timezone.utc)),
            },
            token=token,
        )
        for pkg in res.get("availablePackages") or []:
            if str(pkg.get("id", "")).strip() == plan_id:
                sub_code = ((pkg.get("techInfo") or {}).get("subscriptionCode") or "").strip()
                name = (pkg.get("ncellName") or "").strip()
                price = str(((pkg.get("productOfferingPrice") or {}).get("price") or "")).strip()
                if sub_code and name and price:
                    return {
                        "subscriptionCode": sub_code,
                        "productName": name,
                        "productPrice": price,
                    }

    _, best = ncell_post(
        BEST_OFFERS_PATH,
        {
            "queryCampingDto": {
                "campaignStatus": "",
                "campaignType": "NA",
                "channel": "sca",
                "msisdn": msisdn,
                "sortCriteria": "price",
                "isDescending": False,
            },
            "requestHeader": request_header(msisdn, "CAMPAIGN", datetime.now(timezone.utc)),
        },
        token=token,
    )
    for camp in best.get("subscriberEligibleCampaigns") or []:
        if str(camp.get("offerId", "")).strip() == plan_id:
            params = (camp.get("actions") or {}).get("params") or []
            sub_code = next(
                (p.get("value") for p in params if p.get("name") == "optin_store_r_id"),
                camp.get("subscriptionCode") or "",
            )
            name = (camp.get("offerName") or camp.get("campaignName") or "").strip()
            price_val = camp.get("price")
            price = f"{float(price_val):.2f}" if isinstance(price_val, (int, float)) else str(price_val or "")
            if sub_code and name and price:
                return {
                    "subscriptionCode": str(sub_code),
                    "productName": name,
                    "productPrice": price,
                }

    raise RuntimeError(f"Plan ID {plan_id} not found in Ncell catalog")


def build_subscribe_payload(
    account: dict, target_npt: datetime, plan: dict[str, str]
) -> tuple[bytes, dict[str, str]]:
    msisdn = account["msisdn"]
    device_id = account["device_id"]
    token = account["access_token"]
    header = request_header(
        msisdn,
        "SUBSCRIBE",
        target_npt.astimezone(timezone.utc),
        device_id=device_id,
    )
    header["appVersion"] = "8.4.0.0"

    body = json.dumps(
        {
            "productSubscriptionSummaryRequest": {
                "deviceId": device_id,
                "msisdn": msisdn,
                "subscriptionCode": plan["subscriptionCode"],
                "productName": plan["productName"],
                "productPrice": plan["productPrice"],
                "ncellProductName": plan["productName"],
                "medium": "APP",
                "linkId": "0000000000000000",
                "termCode": 0,
                "useCoupon": False,
                "deeplinkClickId": "",
            },
            "requestHeader": header,
        },
        separators=(",", ":"),
    ).encode("utf-8")

    headers = {
        "Authorization": f"Bearer {token}",
        "Content-Type": "application/json",
        "Connection": "close",
    }
    return body, headers


def open_tcp_tls() -> http.client.HTTPSConnection:
    conn = http.client.HTTPSConnection(HOST, 443, timeout=15)
    conn.connect()
    if conn.sock is not None:
        conn.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    return conn


def measure_warm_rtts(conn: http.client.HTTPSConnection, samples: int = 4) -> list[float]:
    rtts: list[float] = []
    for idx in range(samples):
        t0 = time.monotonic()
        conn.request("HEAD", "/", headers={"Connection": "keep-alive"})
        resp = conn.getresponse()
        resp.read()
        rtts.append(time.monotonic() - t0)
        if idx + 1 < samples:
            time.sleep(0.15)
    return rtts


def compute_compensated_send_time(target_npt: datetime, rtts: list[float]) -> tuple[float, float]:
    steady = rtts[1:] if len(rtts) > 1 else rtts
    min_rtt = min(steady)
    half_rtt = min(min_rtt / 2.0, MAX_HALF_RTT_SECS)
    target_ts = target_npt.timestamp()
    midnight_ts = target_npt.replace(second=0, microsecond=0).timestamp()
    floor_ts = midnight_ts + MIN_SAFETY_AFTER_MIDNIGHT
    send_ts = (
        max(target_ts - half_rtt, floor_ts)
        if target_ts > midnight_ts + 0.5
        else target_ts - half_rtt
    )
    return send_ts, half_rtt


def sleep_until(target_ts: float) -> None:
    while True:
        remaining = target_ts - time.time()
        if remaining <= 0:
            return
        time.sleep(remaining if remaining <= 0.04 else min(remaining - 0.015, 1.0))


def is_subscribe_success(status: int, raw_body: str) -> bool:
    if not (200 <= status < 300):
        return False
    try:
        parsed = json.loads(raw_body)
    except ValueError:
        return False
    hdr = parsed.get("responseHeader") or {}
    sub = parsed.get("productSubscriptionSummaryResponse") or {}
    return hdr.get("responseDescDisplay") == "BIL1000" or (
        str(sub.get("status") or "").strip().lower() == "success"
    )


def safe_response_summary(raw_body: str) -> str:
    try:
        parsed = json.loads(raw_body)
        hdr = parsed.get("responseHeader", {})
        sub = parsed.get("productSubscriptionSummaryResponse", {})
        summary = {
            "responseCode": hdr.get("responseCode"),
            "responseDescDisplay": hdr.get("responseDescDisplay"),
            "responseDesc": hdr.get("responseDesc"),
            "serverTimestamp": hdr.get("timestamp"),
            "product": sub.get("product"),
            "status": sub.get("status"),
            "finalChargedAmount": sub.get("finalChargedAmount"),
        }
        return json.dumps(summary, separators=(",", ":"))
    except ValueError:
        return f"<non-json {len(raw_body)} bytes>"


def main() -> int:
    gist_id = os.environ.get("NCELL_GIST_ID", "").strip()
    gist_token = os.environ.get("NCELL_GIST_TOKEN", "").strip()
    gist_key = os.environ.get("NCELL_SESSION_KEY", "").strip()
    seed_session_json = os.environ.get("NCELL_SESSION", "").strip()

    use_gist = bool(gist_id and gist_token and gist_key)
    if not use_gist and not seed_session_json:
        raise RuntimeError(
            "Missing session secret: set NCELL_SESSION (recommended, 1 secret) "
            "or set NCELL_GIST_ID + NCELL_GIST_TOKEN + NCELL_SESSION_KEY."
        )

    plan_id = os.environ.get("NCELL_PLAN_ID", "").strip() or DEFAULT_PLAN_ID
    target_hhmm = os.environ.get("NCELL_TARGET_TIME", "").strip() or DEFAULT_TARGET_HHMM
    immediate = os.environ.get("IMMEDIATE", "false").lower() == "true"
    dry_run = os.environ.get("DRY_RUN", "false").lower() == "true"
    max_late_secs = float(os.environ.get("MAX_LATE_SECS", str(DEFAULT_MAX_LATE_SECS)))
    max_retries = max(0, int(os.environ.get("NCELL_MAX_RETRIES", str(DEFAULT_MAX_RETRIES))))
    retry_delay = max(
        1.0, float(os.environ.get("NCELL_RETRY_DELAY_SECS", str(DEFAULT_RETRY_DELAY_SECS)))
    )

    now_ts = time.time()
    target_npt = resolve_target_npt(now_ts, immediate=immediate, target_hhmm=target_hhmm)
    target_ts = target_npt.timestamp()
    remaining = target_ts - now_ts

    mode = "gist" if use_gist else "encrypted-cache"
    log(
        f"Runner started (mode={mode}, plan={plan_id}, immediate={immediate}, dry_run={dry_run}, "
        f"target={target_npt.strftime('%Y-%m-%d %H:%M:%S.%f')[:-3]} +05:45)."
    )

    if not immediate and remaining > MAX_WAIT_SECS:
        log(
            f"Aborting: target midnight is {remaining:.1f}s away (> {MAX_WAIT_SECS:.0f}s limit). "
            "Pass immediate=true for out-of-window runs."
        )
        return 1
    if not immediate and remaining < -max_late_secs:
        log(
            f"Aborting: runner started {-remaining:.1f}s past target "
            f"(> max_late_secs={max_late_secs:.0f}s)."
        )
        return 1

    cache_key = ""
    if use_gist:
        session = load_session_from_gist(gist_id, gist_token, gist_key)
    else:
        session, cache_key = load_session_with_cache(seed_session_json)

    def persist_state() -> None:
        if use_gist:
            save_session_to_gist(gist_id, gist_token, gist_key, session)
        else:
            save_session_to_cache(session, cache_key)

    acc = active_account(session)
    exp_ts = parse_expiry_epoch(acc.get("access_token_expires_at"))
    needs_refresh = exp_ts is None or exp_ts < (target_ts + 180.0) or dry_run or not immediate

    deferred_save = False
    if needs_refresh:
        session = refresh_ncell_session(session)
        acc = active_account(session)
        log("Ncell session token refreshed successfully.")
        if target_ts - time.time() > 15.0:
            persist_state()
            log(f"Saved rotated encrypted session ({mode}).")
        else:
            deferred_save = True
            log(f"Target <15s away; deferring encrypted save ({mode}) until after dispatch.")

    try:
        plan = resolve_plan_spec(acc, plan_id)
        body, headers = build_subscribe_payload(acc, target_npt, plan)

        cal_time = target_ts - 6.0
        if time.time() < cal_time:
            sleep_until(cal_time)

        t_conn = time.monotonic()
        conn = open_tcp_tls()
        conn_ms = (time.monotonic() - t_conn) * 1000
        rtts = measure_warm_rtts(conn, samples=4)
        steady_ms = [round(r * 1000, 1) for r in (rtts[1:] if len(rtts) > 1 else rtts)]
        send_ts, half_rtt = compute_compensated_send_time(target_npt, rtts)
        log(
            f"TLS ready in {conn_ms:.1f} ms; warm RTT probes ms={steady_ms}, "
            f"median={statistics.median(steady_ms):.1f} ms, comp={half_rtt * 1000:.1f} ms."
        )

        if send_ts - time.time() > 3.5:
            conn.close()
            sleep_until(send_ts - 2.5)
            t_re = time.monotonic()
            conn = open_tcp_tls()
            log(f"Pre-warmed fresh TLS socket in {(time.monotonic() - t_re) * 1000:.1f} ms.")

        log(
            f"Armed dispatch for {fmt_npt(send_ts)} +05:45 "
            f"(compensated for {half_rtt * 1000:.1f} ms one-way transit)."
        )
        sleep_until(send_ts)

        if dry_run:
            conn.close()
            drift_ms = (time.time() - send_ts) * 1000
            log(f"DRY RUN complete (wakeup_drift={drift_ms:+.2f} ms); skipped POST /subscribe.")
            return 0

        total_attempts = 1 + max_retries
        for attempt in range(1, total_attempts + 1):
            attempt_body, attempt_headers = (
                (body, headers)
                if attempt == 1
                else build_subscribe_payload(acc, datetime.now(NPT), plan)
            )
            sent_wall = time.time()
            t_send = time.monotonic()
            retried_socket = False
            try:
                if conn is None:
                    conn = open_tcp_tls()
                    sent_wall = time.time()
                    t_send = time.monotonic()
                conn.request("POST", SUBSCRIBE_PATH, body=attempt_body, headers=attempt_headers)
                resp = conn.getresponse()
                resp_body = resp.read().decode("utf-8", errors="replace")
                status = resp.status
            except (http.client.HTTPException, OSError) as err:
                retried_socket = True
                if conn is not None:
                    conn.close()
                conn = open_tcp_tls()
                sent_wall = time.time()
                t_send = time.monotonic()
                conn.request("POST", SUBSCRIBE_PATH, body=attempt_body, headers=attempt_headers)
                resp = conn.getresponse()
                resp_body = resp.read().decode("utf-8", errors="replace")
                status = resp.status
                log(f"Attempt {attempt}: socket reset ({err}); reconnected once.")
            finally:
                if conn is not None:
                    conn.close()
                    conn = None

            rtt_ms = (time.monotonic() - t_send) * 1000
            if attempt == 1:
                drift_ms = (sent_wall - send_ts) * 1000
                log(
                    f"Dispatched POST /subscribe (attempt 1/{total_attempts}, retried={retried_socket}, send_drift={drift_ms:+.2f} ms).",
                    at=sent_wall,
                )
            else:
                log(
                    f"Resubscribe attempt {attempt}/{total_attempts} dispatched.",
                    at=sent_wall,
                )
            log(f"HTTP {status} in {rtt_ms:.1f} ms | {safe_response_summary(resp_body)}")

            if is_subscribe_success(status, resp_body):
                return 0

            if attempt >= total_attempts:
                log(f"Subscription did not succeed after {total_attempts} attempts.")
                return 1

            next_try_at = time.time() + retry_delay
            if status == 401:
                try:
                    session = refresh_ncell_session(session)
                    acc = active_account(session)
                    deferred_save = True
                    log("Re-refreshed session token after HTTP 401 before retrying.")
                except Exception as refresh_err:
                    log(f"Token re-refresh failed ({refresh_err}); continuing retry loop.")

            remaining_wait = next_try_at - time.time()
            if remaining_wait > 1.5:
                sleep_until(next_try_at - 1.5)
            try:
                conn = open_tcp_tls()
            except OSError as conn_err:
                conn = None
                log(f"Next retry pre-warm failed ({conn_err}); will connect at send time.")
            sleep_until(next_try_at)
        return 1
    finally:
        if deferred_save:
            persist_state()
            log(f"Saved rotated encrypted session ({mode}, deferred).")


if __name__ == "__main__":
    sys.exit(main())
