#!/usr/bin/env python3
"""RTT-compensated midnight subscriber for GitHub Actions (isolated from main CLI).

Reads an OpenSSL-encrypted Ncell session from a private GitHub Gist, refreshes
the rotating access/refresh token ahead of midnight, measures live TLS round-trip
latency to sca.ncell.com.np, and dispatches POST /v1.0/billingmgt/product/subscribe
on a pre-warmed socket compensated by half-RTT so arrival lands right after
00:00:01 Asia/Kathmandu.
"""

from __future__ import annotations

from datetime import datetime, timedelta, timezone
import http.client
import json
import os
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

TARGET_SECOND_OFFSET = 1.025  # Target server-side arrival: 00:00:01.025 +05:45
MAX_HALF_RTT_SECS = 0.220
MIN_SAFETY_AFTER_MIDNIGHT = 0.700  # Never send earlier than 00:00:00.700 NPT
MAX_WAIT_SECS = 900.0
DEFAULT_MAX_LATE_SECS = 120.0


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


def resolve_target_npt(now_ts: float, immediate: bool) -> datetime:
    if immediate:
        return datetime.fromtimestamp(now_ts + 5.0, tz=NPT)
    now_npt = datetime.fromtimestamp(now_ts, tz=NPT)
    midnight_today = now_npt.replace(hour=0, minute=0, second=0, microsecond=0)
    if now_npt.hour >= 12:
        target_midnight = midnight_today + timedelta(days=1)
    else:
        target_midnight = midnight_today
    whole_secs = int(TARGET_SECOND_OFFSET)
    micros = round((TARGET_SECOND_OFFSET - whole_secs) * 1_000_000)
    return target_midnight + timedelta(seconds=whole_secs, microseconds=micros)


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
            f"OpenSSL decryption failed (code {proc.returncode}): {proc.stderr.decode('utf-8', errors='replace').strip()}"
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


def active_account(session: dict) -> dict:
    active = session.get("active")
    accounts = session.get("accounts") or []
    for acc in accounts:
        if acc.get("msisdn") == active:
            return acc
    if accounts:
        return accounts[0]
    raise RuntimeError("No active account in decrypted session")


def mask_account_secrets(session: dict) -> None:
    mask_github_secret(session.get("active"))
    for acc in session.get("accounts") or []:
        mask_github_secret(acc.get("msisdn"))
        mask_github_secret(acc.get("device_id"))
        mask_github_secret(acc.get("access_token"))
        mask_github_secret(acc.get("refresh_token"))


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


def request_header(msisdn: str, action: str, now_utc: datetime, device_id: str | None = None) -> dict:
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
    body = json.dumps(payload, separators=(",", ":")).encode("utf-8")

    conn = http.client.HTTPSConnection(HOST, 443, timeout=20)
    try:
        conn.request("POST", REFRESH_PATH, body=body, headers={"Content-Type": "application/json"})
        resp = conn.getresponse()
        raw = resp.read().decode("utf-8", errors="replace")
    finally:
        conn.close()

    parsed = json.loads(raw)
    hdr = parsed.get("responseHeader", {})
    code = str(hdr.get("responseCode", ""))
    desc_disp = str(hdr.get("responseDescDisplay", ""))
    if not (200 <= resp.status < 300) or code != "200":
        raise RuntimeError(f"Token refresh rejected: HTTP {resp.status} code={code} detail={desc_disp}")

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


def build_subscribe_payload(account: dict, target_npt: datetime) -> tuple[bytes, dict[str, str]]:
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
                "subscriptionCode": "5021027",
                "productName": "FREE 100MB_NcellApp",
                "productPrice": "0.00",
                "ncellProductName": "FREE 100MB_NcellApp",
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
        elapsed = time.monotonic() - t0
        # Discard first sample when computing steady-state TCP+TLS reuse if >1 samples exist.
        rtts.append(elapsed)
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
    send_ts = max(target_ts - half_rtt, floor_ts) if target_ts > midnight_ts + 0.5 else target_ts - half_rtt
    return send_ts, half_rtt


def sleep_until(target_ts: float) -> None:
    while True:
        remaining = target_ts - time.time()
        if remaining <= 0:
            return
        time.sleep(remaining if remaining <= 0.04 else min(remaining - 0.015, 1.0))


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


def require_env(name: str) -> str:
    val = os.environ.get(name, "").strip()
    if not val:
        raise RuntimeError(f"Missing required environment variable: {name}")
    return val


def main() -> int:
    gist_id = require_env("NCELL_GIST_ID")
    gist_token = require_env("NCELL_GIST_TOKEN")
    enc_key = require_env("NCELL_SESSION_KEY")
    immediate = os.environ.get("IMMEDIATE", "false").lower() == "true"
    dry_run = os.environ.get("DRY_RUN", "false").lower() == "true"
    max_late_secs = float(os.environ.get("MAX_LATE_SECS", str(DEFAULT_MAX_LATE_SECS)))

    now_ts = time.time()
    target_npt = resolve_target_npt(now_ts, immediate=immediate)
    target_ts = target_npt.timestamp()
    remaining = target_ts - now_ts

    log(f"Runner started (immediate={immediate}, dry_run={dry_run}, target={target_npt.strftime('%Y-%m-%d %H:%M:%S.%f')[:-3]} +05:45).")

    if not immediate and remaining > MAX_WAIT_SECS:
        log(f"Aborting: target midnight is {remaining:.1f}s away (> {MAX_WAIT_SECS:.0f}s limit). Pass immediate=true for out-of-window runs.")
        return 1
    if not immediate and remaining < -max_late_secs:
        log(f"Aborting: runner started {-remaining:.1f}s past target (> max_late_secs={max_late_secs:.0f}s).")
        return 1

    session = load_session_from_gist(gist_id, gist_token, enc_key)
    acc = active_account(session)
    exp_ts = parse_expiry_epoch(acc.get("access_token_expires_at"))
    needs_refresh = exp_ts is None or exp_ts < (target_ts + 180.0) or dry_run or not immediate

    deferred_gist_save = False
    if needs_refresh:
        session = refresh_ncell_session(session)
        acc = active_account(session)
        log("Ncell session token refreshed successfully.")
        if target_ts - time.time() > 15.0:
            save_session_to_gist(gist_id, gist_token, enc_key, session)
            log("Saved rotated encrypted session to private Gist.")
        else:
            deferred_gist_save = True
            log("Target <15s away; deferring private Gist save until after dispatch.")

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

        # Ensure socket stays freshly connected if send is >3s away
        if send_ts - time.time() > 3.5:
            conn.close()
            sleep_until(send_ts - 2.5)
            t_re = time.monotonic()
            conn = open_tcp_tls()
            log(f"Pre-warmed fresh TLS socket in {(time.monotonic() - t_re) * 1000:.1f} ms.")

        log(f"Armed dispatch for {fmt_npt(send_ts)} +05:45 (compensated for {half_rtt * 1000:.1f} ms one-way transit).")
        sleep_until(send_ts)

        if dry_run:
            conn.close()
            drift_ms = (time.time() - send_ts) * 1000
            log(f"DRY RUN complete (wakeup_drift={drift_ms:+.2f} ms); skipped POST /subscribe.")
            return 0

        sent_wall = time.time()
        t_send = time.monotonic()
        retried = False
        try:
            conn.request("POST", SUBSCRIBE_PATH, body=body, headers=headers)
            resp = conn.getresponse()
            resp_body = resp.read().decode("utf-8", errors="replace")
        except (http.client.HTTPException, OSError) as err:
            retried = True
            conn.close()
            conn = open_tcp_tls()
            sent_wall = time.time()
            t_send = time.monotonic()
            conn.request("POST", SUBSCRIBE_PATH, body=body, headers=headers)
            resp = conn.getresponse()
            resp_body = resp.read().decode("utf-8", errors="replace")
            log(f"Pre-warmed socket reset ({err}); reconnected once.")
        finally:
            conn.close()

        rtt_ms = (time.monotonic() - t_send) * 1000
        drift_ms = (sent_wall - send_ts) * 1000
        log(f"Dispatched POST /subscribe (retried={retried}, send_drift={drift_ms:+.2f} ms).", at=sent_wall)
        log(f"HTTP {resp.status} in {rtt_ms:.1f} ms | {safe_response_summary(resp_body)}")
        return 0 if 200 <= resp.status < 300 else 1
    finally:
        if deferred_gist_save:
            save_session_to_gist(gist_id, gist_token, enc_key, session)
            log("Saved rotated encrypted session to private Gist (deferred).")


if __name__ == "__main__":
    sys.exit(main())
