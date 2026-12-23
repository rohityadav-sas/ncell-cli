#!/usr/bin/env python3
"""RTT-compensated midnight subscriber for GitHub Actions (isolated from main CLI).

Near zero-config storage:
- Default (plug-and-play): Needs only ONE GitHub Actions secret (`NCELL_SESSION`,
  the JSON from `session.json`). Rotated tokens and rolling target metadata are
  persisted in GitHub Actions Cache at `.ncell-state/session.enc`, AES-256-CBC
  encrypted using a key derived from `sha256(NCELL_SESSION)`. Re-uploading
  `NCELL_SESSION` automatically rotates the key and invalidates stale cache.
- Optional Gist backend: If `NCELL_GIST_ID`, `NCELL_GIST_TOKEN`, and
  `NCELL_SESSION_KEY` are set, loads/saves `ncell-session.enc` in a private Gist.

Automation behaviour:
- Defaults to `00:00:01.025 +05:45` (Kathmandu time) when no prior success
  timestamp is saved (or when >24h have already elapsed since the last success).
- On subscribe success, saves `responseHeader.timestamp` (`serverTimestamp`)
  and targets `last_success + 24h + 1s` on the next run.
- On already-subscribed / duplicate subscription responses (`PSU2003`, `BIL2006`,
  etc.), waits `121s` between retries up to `10` retries (11 total attempts),
  proactively refreshing the access token before it expires mid-loop.
- Exports a clean CLI-compatible `session.json` on success for post-subscribe
  `ncell script run automation/game.ncell`, and `--sync-session` merges any
  rotated tokens back into the encrypted state while preserving metadata.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timedelta, timezone
import hashlib
import http.client
import json
import os
from pathlib import Path
import shutil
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

GIST_FILENAME = "ncell-session.enc"
STATE_FILE = Path(".ncell-state/session.enc")

PLAN_1225 = {
    "subscriptionCode": "5021027",
    "productName": "FREE 100MB_NcellApp",
    "productPrice": "0.00",
}

DEFAULT_TARGET_HHMM = "00:00"
TARGET_SECOND_OFFSET = 1.025  # Default server-side arrival: HH:MM:01.025 +05:45
ROLLING_STEP_SECS = 1.0  # Next day target = previous serverTimestamp + 24h + 1s
MAX_HALF_RTT_SECS = 0.220
MIN_SAFETY_AFTER_MIDNIGHT = 0.700  # Never send earlier than 00:00:00.700 NPT for 00:00:01 target
MAX_WAIT_SECS = 2400.0  # Up to 40 min to support drifted targets after prior-day retries
DEFAULT_MAX_LATE_SECS = 120.0
DEFAULT_MAX_RETRIES = 10
DEFAULT_RETRY_STEP_SECS = 5.0
DUPLICATE_RETRY_WAIT_SECS = 121.0

DUPLICATE_OR_SUBSCRIBED_DISPLAY_CODES = frozenset(
    {"PSU2003", "BIL2006", "PSU2002", "OPS2008"}
)
DUPLICATE_OR_SUBSCRIBED_RESPONSE_CODES = frozenset({"07", "08"})


def retry_wait_secs(failed_attempt: int, base_step: float = DEFAULT_RETRY_STEP_SECS) -> float:
    """Progressive wait for transient errors: 5s after 1st failure, +5s per subsequent failure."""
    return max(1.0, base_step) * max(1, failed_attempt)


def fmt_npt(epoch: float) -> str:
    return datetime.fromtimestamp(epoch, tz=NPT).strftime("%Y-%m-%d %H:%M:%S.%f")[:-3]


def fmt_dt_npt(dt: datetime) -> str:
    return dt.astimezone(NPT).strftime("%Y-%m-%d %H:%M:%S.%f")[:-3]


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


def parse_server_timestamp_npt(raw: str | None) -> datetime | None:
    """Parse Ncell `responseHeader.timestamp` (naive Kathmandu ISO or offset ISO) into NPT."""
    if not raw or not isinstance(raw, str):
        return None
    clean = raw.strip()
    if not clean:
        return None
    try:
        dt = datetime.fromisoformat(clean.replace("Z", "+00:00"))
    except ValueError:
        return None
    if dt.tzinfo is None:
        return dt.replace(tzinfo=NPT)
    return dt.astimezone(NPT)


def extract_server_timestamp(raw_body: str) -> str | None:
    try:
        parsed = json.loads(raw_body)
    except ValueError:
        return None
    ts = (parsed.get("responseHeader") or {}).get("timestamp")
    if isinstance(ts, str) and ts.strip():
        return ts.strip()
    return None


def compute_next_day_target(last_server_ts: str) -> datetime | None:
    last_dt = parse_server_timestamp_npt(last_server_ts)
    if last_dt is None:
        return None
    return last_dt + timedelta(days=1, seconds=ROLLING_STEP_SECS)


def resolve_effective_target(
    now_ts: float,
    immediate: bool,
    target_hhmm: str,
    explicit_target: bool,
    session: dict,
) -> tuple[datetime, str]:
    """Compute effective target time, rolling +1s from last saved serverTimestamp by default."""
    if immediate:
        return resolve_target_npt(now_ts, immediate=True, target_hhmm=target_hhmm), "immediate"

    default_target = resolve_target_npt(now_ts, immediate=False, target_hhmm=target_hhmm)
    if explicit_target:
        return default_target, f"explicit_override({target_hhmm})"

    auto = session.get("automation") if isinstance(session.get("automation"), dict) else {}
    saved_ts = auto.get("last_subscribe_server_ts")
    if isinstance(saved_ts, str) and saved_ts.strip():
        rolling = compute_next_day_target(saved_ts)
        if rolling is not None:
            if rolling > default_target:
                return rolling, f"rolling(+1s from {saved_ts})"
            return (
                default_target,
                f"default_reset(last_success={saved_ts} already >24h before default)",
            )
    return default_target, f"default({target_hhmm})"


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
            "-salt",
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
    seed_json: str, state_path: Path | None = None
) -> tuple[dict, str]:
    """Load latest encrypted session from Actions cache, falling back to `seed_json`."""
    path = STATE_FILE if state_path is None else state_path
    seed_session = json.loads(seed_json)
    mask_account_secrets(seed_session)
    cache_key = derive_cache_key(seed_json)
    if path.is_file():
        try:
            ciphertext = path.read_text(encoding="ascii").strip()
            if ciphertext:
                cached = json.loads(openssl_decrypt(ciphertext, cache_key))
                mask_account_secrets(cached)
                return cached, cache_key
        except (RuntimeError, UnicodeError, json.JSONDecodeError):
            log("Could not read encrypted cache; using NCELL_SESSION.")
    return seed_session, cache_key


def save_session_to_cache(
    session: dict, cache_key: str, state_path: Path | None = None
) -> None:
    path = STATE_FILE if state_path is None else state_path
    path.parent.mkdir(parents=True, exist_ok=True)
    plaintext = json.dumps(session, separators=(",", ":"))
    path.write_text(openssl_encrypt(plaintext, cache_key) + "\n", encoding="utf-8")


def export_cli_session(session: dict, config_root: Path) -> Path:
    """Export a clean `ncell` CLI session.json (0600) under `<config_root>/ncell-cli/`."""
    cli_dir = config_root / "ncell-cli"
    cli_dir.mkdir(parents=True, exist_ok=True)
    try:
        os.chmod(cli_dir, 0o700)
    except OSError:
        pass

    clean_payload = {
        "active": session.get("active"),
        "accounts": session.get("accounts") or [],
    }
    target = cli_dir / "session.json"
    tmp = cli_dir / "session.json.tmp"
    if tmp.exists():
        tmp.unlink()
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            json.dump(clean_payload, fh, separators=(",", ":"))
            fh.flush()
    except Exception:
        if tmp.exists():
            tmp.unlink()
        raise
    os.replace(tmp, target)
    return target


def sync_cli_session_back(session: dict, config_root: Path) -> tuple[bool, bool]:
    """Merge rotated tokens from `<config_root>/ncell-cli/session.json` into `session`.

    Preserves `session["automation"]` metadata and always removes the temporary
    plaintext directory afterwards. Returns `(found_file, tokens_changed)`.
    """
    cli_dir = config_root / "ncell-cli"
    target = cli_dir / "session.json"
    found = target.is_file()
    changed = False
    try:
        if found:
            cli_session = json.loads(target.read_text(encoding="utf-8"))
            mask_account_secrets(cli_session)
            new_accounts = cli_session.get("accounts")
            if isinstance(new_accounts, list) and new_accounts:
                prev_accounts = session.get("accounts")
                prev_active = session.get("active")
                new_active = cli_session.get("active") or prev_active
                if new_accounts != prev_accounts or new_active != prev_active:
                    session["accounts"] = new_accounts
                    session["active"] = new_active
                    changed = True
    finally:
        if cli_dir.exists():
            shutil.rmtree(cli_dir, ignore_errors=True)
    return found, changed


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


def build_subscribe_payload(
    account: dict, target_npt: datetime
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
                "subscriptionCode": PLAN_1225["subscriptionCode"],
                "productName": PLAN_1225["productName"],
                "productPrice": PLAN_1225["productPrice"],
                "ncellProductName": PLAN_1225["productName"],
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
    # Apply the 00:00:00.700 safety floor only when targeting the initial 00:00:01 boundary.
    near_midnight_first_sec = (
        target_npt.hour == 0 and target_npt.minute == 0 and target_npt.second < 2
    )
    if near_midnight_first_sec:
        midnight_ts = target_npt.replace(second=0, microsecond=0).timestamp()
        floor_ts = midnight_ts + MIN_SAFETY_AFTER_MIDNIGHT
        send_ts = max(target_ts - half_rtt, floor_ts) if target_ts > midnight_ts + 0.5 else target_ts - half_rtt
    else:
        send_ts = target_ts - half_rtt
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


def is_duplicate_or_already_subscribed(status: int, raw_body: str) -> bool:
    """True when Ncell rejects with already-subscribed (PSU2003) or duplicate-request (BIL2006)."""
    if status == 401:
        return False
    try:
        parsed = json.loads(raw_body)
    except ValueError:
        lower = raw_body.lower()
        return "already subscribed" in lower or "duplicate" in lower
    hdr = parsed.get("responseHeader") or {}
    code = str(hdr.get("responseCode") or "").strip()
    disp = str(hdr.get("responseDescDisplay") or "").strip().upper()
    desc = str(hdr.get("responseDesc") or "").strip().lower()
    if disp in DUPLICATE_OR_SUBSCRIBED_DISPLAY_CODES:
        return True
    if code in DUPLICATE_OR_SUBSCRIBED_RESPONSE_CODES and (
        "already subscribed" in desc or "duplicate" in desc or not desc
    ):
        return True
    return "already subscribed" in desc or "duplicate" in desc


def choose_retry_wait(
    status: int,
    raw_body: str,
    failed_attempt: int,
    duplicate_wait: float = DUPLICATE_RETRY_WAIT_SECS,
    transient_step: float = DEFAULT_RETRY_STEP_SECS,
) -> tuple[str, float]:
    """Return `(reason, wait_seconds)` for the next retry attempt."""
    if is_duplicate_or_already_subscribed(status, raw_body):
        return "already_subscribed_or_duplicate", max(1.0, duplicate_wait)
    return "transient_error", retry_wait_secs(failed_attempt, transient_step)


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


def load_backend_state(
    use_gist: bool,
    gist_id: str,
    gist_token: str,
    gist_key: str,
    seed_session_json: str,
) -> tuple[dict, str]:
    if use_gist:
        return load_session_from_gist(gist_id, gist_token, gist_key), ""
    return load_session_with_cache(seed_session_json)


def persist_backend_state(
    use_gist: bool,
    gist_id: str,
    gist_token: str,
    gist_key: str,
    cache_key: str,
    session: dict,
) -> None:
    if use_gist:
        save_session_to_gist(gist_id, gist_token, gist_key, session)
    else:
        save_session_to_cache(session, cache_key)


def run_sync_session_mode(
    use_gist: bool,
    gist_id: str,
    gist_token: str,
    gist_key: str,
    seed_session_json: str,
    export_dir_raw: str,
) -> int:
    mode = "gist" if use_gist else "encrypted-cache"
    if not export_dir_raw:
        log("Sync skipped: NCELL_EXPORT_SESSION_DIR is not set.")
        return 0
    export_dir = Path(export_dir_raw)
    session, cache_key = load_backend_state(
        use_gist, gist_id, gist_token, gist_key, seed_session_json
    )
    found, changed = sync_cli_session_back(session, export_dir)
    saved_ts = (session.get("automation") or {}).get("last_subscribe_server_ts")
    if changed:
        persist_backend_state(use_gist, gist_id, gist_token, gist_key, cache_key, session)
        log(
            f"Synced rotated CLI session back to {mode} "
            f"(preserved last_subscribe_server_ts={saved_ts})."
        )
    else:
        log(
            f"Post-game session sync complete (cli_file_found={found}, tokens_changed=False, "
            f"last_subscribe_server_ts={saved_ts}); cleaned up temp session dir."
        )
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="RTT-compensated Ncell midnight subscriber.")
    parser.add_argument(
        "--sync-session",
        action="store_true",
        help="Merge tokens rotated by `ncell` CLI back into encrypted state and delete temp session.",
    )
    args = parser.parse_args(argv)

    gist_id = os.environ.get("NCELL_GIST_ID", "").strip()
    gist_token = os.environ.get("NCELL_GIST_TOKEN", "").strip()
    gist_key = os.environ.get("NCELL_SESSION_KEY", "").strip()
    seed_session_json = os.environ.get("NCELL_SESSION", "").strip()
    export_dir_raw = os.environ.get("NCELL_EXPORT_SESSION_DIR", "").strip()

    use_gist = bool(gist_id and gist_token and gist_key)
    if not use_gist and not seed_session_json:
        raise RuntimeError(
            "Missing session secret: set NCELL_SESSION (recommended, 1 secret) "
            "or set NCELL_GIST_ID + NCELL_GIST_TOKEN + NCELL_SESSION_KEY."
        )

    if args.sync_session:
        return run_sync_session_mode(
            use_gist, gist_id, gist_token, gist_key, seed_session_json, export_dir_raw
        )

    explicit_input = os.environ.get("NCELL_TARGET_TIME_INPUT", "").strip()
    target_hhmm = explicit_input or os.environ.get("NCELL_TARGET_TIME", "").strip() or DEFAULT_TARGET_HHMM
    explicit_target = bool(explicit_input)
    immediate = os.environ.get("IMMEDIATE", "false").lower() == "true"
    dry_run = os.environ.get("DRY_RUN", "false").lower() == "true"
    max_late_secs = float(os.environ.get("MAX_LATE_SECS", str(DEFAULT_MAX_LATE_SECS)))
    max_retries = max(0, int(os.environ.get("NCELL_MAX_RETRIES", str(DEFAULT_MAX_RETRIES))))
    retry_step = max(
        1.0, float(os.environ.get("NCELL_RETRY_DELAY_SECS", str(DEFAULT_RETRY_STEP_SECS)))
    )
    duplicate_retry_secs = max(
        1.0,
        float(os.environ.get("NCELL_DUPLICATE_RETRY_SECS", str(DUPLICATE_RETRY_WAIT_SECS))),
    )

    mode = "gist" if use_gist else "encrypted-cache"
    cache_existed = STATE_FILE.is_file()
    session, cache_key = load_backend_state(
        use_gist, gist_id, gist_token, gist_key, seed_session_json
    )

    def persist_state() -> None:
        persist_backend_state(use_gist, gist_id, gist_token, gist_key, cache_key, session)

    now_ts = time.time()
    target_npt, target_reason = resolve_effective_target(
        now_ts=now_ts,
        immediate=immediate,
        target_hhmm=target_hhmm,
        explicit_target=explicit_target,
        session=session,
    )
    target_ts = target_npt.timestamp()
    remaining = target_ts - now_ts

    saved_ts = (session.get("automation") or {}).get("last_subscribe_server_ts")
    acc = active_account(session)
    exp_ts = parse_expiry_epoch(acc.get("access_token_expires_at"))
    exp_rem = f"{exp_ts - now_ts:.0f}s" if exp_ts is not None else "unknown"

    log(
        f"Runner started (mode={mode}, cache_exists={cache_existed}, plan=1225, "
        f"immediate={immediate}, dry_run={dry_run}, saved_last_ts={saved_ts}, "
        f"token_ttl={exp_rem}, dup_retry={duplicate_retry_secs:.0f}s, max_retries={max_retries})."
    )
    log(
        f"Target resolved: {fmt_dt_npt(target_npt)} +05:45 "
        f"(reason={target_reason}, wait={remaining:+.1f}s)."
    )

    if not immediate and remaining > MAX_WAIT_SECS:
        log(
            f"Aborting: target is {remaining:.1f}s away (> {MAX_WAIT_SECS:.0f}s limit). "
            "Pass immediate=true or target_time override for out-of-window runs."
        )
        return 1
    if not immediate and remaining < -max_late_secs:
        log(
            f"Aborting: runner started {-remaining:.1f}s past target "
            f"(> max_late_secs={max_late_secs:.0f}s)."
        )
        return 1

    needs_refresh = exp_ts is None or exp_ts < (target_ts + 180.0) or dry_run or not immediate
    deferred_save = False
    if needs_refresh:
        session = refresh_ncell_session(session)
        acc = active_account(session)
        new_exp = parse_expiry_epoch(acc.get("access_token_expires_at"))
        new_ttl = f"{new_exp - time.time():.0f}s" if new_exp is not None else "unknown"
        log(f"Ncell session token refreshed successfully (new_ttl={new_ttl}).")
        if target_ts - time.time() > 15.0:
            persist_state()
            log(f"Saved rotated encrypted session ({mode}).")
        else:
            deferred_save = True
            log(f"Target <15s away; deferring encrypted save ({mode}) until after dispatch.")

    try:
        body, headers = build_subscribe_payload(acc, target_npt)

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
                else build_subscribe_payload(acc, datetime.now(NPT))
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
                    conn = None
                try:
                    conn = open_tcp_tls()
                    sent_wall = time.time()
                    t_send = time.monotonic()
                    conn.request("POST", SUBSCRIBE_PATH, body=attempt_body, headers=attempt_headers)
                    resp = conn.getresponse()
                    resp_body = resp.read().decode("utf-8", errors="replace")
                    status = resp.status
                    log(f"Attempt {attempt}: socket reset ({err}); reconnected once.")
                except (http.client.HTTPException, OSError) as err2:
                    status = 0
                    resp_body = f"network error: {err2}"
                    log(f"Attempt {attempt}: socket reconnect also failed ({err2}).")
            finally:
                if conn is not None:
                    conn.close()
                    conn = None

            rtt_ms = (time.monotonic() - t_send) * 1000
            if attempt == 1:
                drift_ms = (sent_wall - send_ts) * 1000
                log(
                    f"Dispatched POST /subscribe (attempt 1/{total_attempts}, "
                    f"retried={retried_socket}, send_drift={drift_ms:+.2f} ms).",
                    at=sent_wall,
                )
            else:
                log(
                    f"Resubscribe attempt {attempt}/{total_attempts} dispatched "
                    f"(retried={retried_socket}).",
                    at=sent_wall,
                )
            log(f"HTTP {status} in {rtt_ms:.1f} ms | {safe_response_summary(resp_body)}")

            if is_subscribe_success(status, resp_body):
                server_ts = extract_server_timestamp(resp_body) or fmt_npt(sent_wall).replace(" ", "T")
                auto = session.setdefault("automation", {})
                auto["last_subscribe_server_ts"] = server_ts
                auto["last_subscribe_recorded_npt"] = fmt_npt(time.time())
                auto["last_subscribe_attempts"] = attempt
                persist_state()
                deferred_save = False
                next_dt = compute_next_day_target(server_ts)
                next_str = f"{fmt_dt_npt(next_dt)} +05:45" if next_dt else "default"
                log(
                    f"Subscription succeeded on attempt {attempt}/{total_attempts}; "
                    f"saved serverTimestamp={server_ts} -> next target={next_str}."
                )
                if export_dir_raw:
                    export_path = export_cli_session(session, Path(export_dir_raw))
                    log(f"Exported clean CLI session for post-subscribe script ({export_path}).")
                return 0

            if attempt >= total_attempts:
                log(f"Subscription did not succeed after {total_attempts} attempts.")
                return 1

            retry_reason, wait_secs = choose_retry_wait(
                status,
                resp_body,
                attempt,
                duplicate_wait=duplicate_retry_secs,
                transient_step=retry_step,
            )
            next_try_at = time.time() + wait_secs
            log(
                f"Retry {attempt}/{max_retries} scheduled in {wait_secs:.0f}s "
                f"(reason={retry_reason}, next_at={fmt_npt(next_try_at)} +05:45)."
            )

            if status == 401:
                try:
                    session = refresh_ncell_session(session)
                    acc = active_account(session)
                    persist_state()
                    deferred_save = False
                    log("Re-refreshed & saved session token after HTTP 401.")
                except Exception as refresh_err:
                    log(f"Token re-refresh failed ({refresh_err}); continuing retry loop.")

            # Sleep until 8s before the next retry, proactively refreshing the access token
            # if it will expire during the long 121s retry sequence.
            refresh_window = next_try_at - 8.0
            if refresh_window > time.time() + 1.0:
                sleep_until(refresh_window)

            cur_exp = parse_expiry_epoch(acc.get("access_token_expires_at"))
            if cur_exp is None or cur_exp < next_try_at + 120.0:
                try:
                    session = refresh_ncell_session(session)
                    acc = active_account(session)
                    persist_state()
                    deferred_save = False
                    refreshed_exp = parse_expiry_epoch(acc.get("access_token_expires_at"))
                    ttl_str = f"{refreshed_exp - time.time():.0f}s" if refreshed_exp else "unknown"
                    log(f"Proactively refreshed & saved session token before retry {attempt} (ttl={ttl_str}).")
                except Exception as refresh_err:
                    log(f"Proactive token refresh failed ({refresh_err}); proceeding with existing token.")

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
