#!/usr/bin/env python3
"""Zero-dependency guided setup for GitHub Actions midnight subscribe.

Uses Python 3's standard library only (no `gh` CLI, no external pip packages):
1. Accepts one Fine-Grained GitHub PAT (`Actions` + `Secrets` Read and write) and detects your fork.
2. Logs into Ncell via SMS OTP in Python (or optionally reuses local `session.json`).
3. Encrypts `NCELL_SESSION` using pure-Python LibSodium `crypto_box_seal` and uploads it via GitHub REST API.
4. Triggers and watches a live `dry_run=true` verification run on GitHub Actions.
5. Outputs a ready-to-import `curl` command for `cron-job.org` using that PAT.
"""

from __future__ import annotations

import argparse
import base64
from datetime import datetime, timedelta, timezone
import getpass
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import time
import urllib.request
import uuid

UPSTREAM_REPO = "rohityadav-sas/ncell-cli"
GITHUB_API_HOST = "api.github.com"
NCELL_HOST = "sca.ncell.com.np"
NCELL_API_BASE = "/adl/et/telco/selfcare/ncell/api"
OTP_GENERATE_PATH = f"{NCELL_API_BASE}/v1.0/user/otp/generate"
OTP_VALIDATE_PATH = f"{NCELL_API_BASE}/v1.0/user/otp/validate"
WORKFLOW_FILE = "midnight-subscribe.yml"

_CURVE25519_P = (1 << 255) - 19
_CURVE25519_A24 = 121665
_CURVE25519_BASE_U = (9).to_bytes(32, "little")
_SALSA_SIGMA = (0x61707865, 0x3320646E, 0x79622D32, 0x6B206574)


def default_session_path() -> Path:
    if sys.platform == "win32":
        base = Path(os.environ.get("APPDATA") or Path.home() / "AppData/Roaming")
        return base / "ncell-cli/session.json"
    if sys.platform == "darwin":
        return Path.home() / "Library/Application Support/ncell-cli/session.json"
    base = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    return base / "ncell-cli/session.json"


def normalize_number(raw: str) -> str:
    clean = "".join(ch for ch in raw if not ch.isspace() and ch != "-")
    if clean.startswith("+977"):
        clean = clean[4:]
    if len(clean) != 10 or not clean.startswith("9") or not clean.isdigit():
        raise ValueError("Use a 10-digit Nepal mobile number (e.g. 98XXXXXXXX)")
    return clean


def _read_tty_line(label: str, secret: bool = False) -> str:
    if sys.stdin.isatty():
        return getpass.getpass(label) if secret else input(label)
    if os.name == "posix":
        with (
            open("/dev/tty", "r", encoding="utf-8") as tty_in,
            open("/dev/tty", "w", encoding="utf-8") as tty_out,
        ):
            tty_out.write(label)
            tty_out.flush()
            if secret:
                try:
                    import termios

                    fd = tty_in.fileno()
                    old = termios.tcgetattr(fd)
                    new = termios.tcgetattr(fd)
                    new[3] &= ~termios.ECHO
                    try:
                        termios.tcsetattr(fd, termios.TCSADRAIN, new)
                        line = tty_in.readline()
                    finally:
                        termios.tcsetattr(fd, termios.TCSADRAIN, old)
                    tty_out.write("\n")
                    tty_out.flush()
                    return line.rstrip("\r\n")
                except Exception:
                    return tty_in.readline().rstrip("\r\n")
            return tty_in.readline().rstrip("\r\n")
    return input(label)


def prompt(label: str, default: str = "") -> str:
    suffix = f" [{default}]" if default else ""
    value = _read_tty_line(f"{label}{suffix}: ").strip()
    return value or default


# --- Pure-Python LibSodium crypto_box_seal (X25519 + BLAKE2b + XSalsa20-Poly1305) ---


def _cswap(swap: int, x2: int, x3: int) -> tuple[int, int]:
    mask = -swap
    dummy = mask & (x2 ^ x3)
    return x2 ^ dummy, x3 ^ dummy


def _x25519(k_bytes: bytes, u_bytes: bytes) -> bytes:
    k_list = bytearray(k_bytes)
    k_list[0] &= 248
    k_list[31] &= 127
    k_list[31] |= 64
    k = int.from_bytes(k_list, "little")

    u_list = bytearray(u_bytes)
    u_list[31] &= 127
    u = int.from_bytes(u_list, "little") % _CURVE25519_P

    x1 = u
    x2, z2 = 1, 0
    x3, z3 = u, 1
    swap = 0

    for t in range(254, -1, -1):
        kt = (k >> t) & 1
        swap ^= kt
        x2, x3 = _cswap(swap, x2, x3)
        z2, z3 = _cswap(swap, z2, z3)
        swap = kt

        a = (x2 + z2) % _CURVE25519_P
        aa = (a * a) % _CURVE25519_P
        b = (x2 - z2) % _CURVE25519_P
        bb = (b * b) % _CURVE25519_P
        e = (aa - bb) % _CURVE25519_P
        c = (x3 + z3) % _CURVE25519_P
        d = (x3 - z3) % _CURVE25519_P
        da = (d * a) % _CURVE25519_P
        cb = (c * b) % _CURVE25519_P
        x3 = pow(da + cb, 2, _CURVE25519_P)
        z3 = (x1 * pow(da - cb, 2, _CURVE25519_P)) % _CURVE25519_P
        x2 = (aa * bb) % _CURVE25519_P
        z2 = (e * (aa + _CURVE25519_A24 * e)) % _CURVE25519_P

    x2, x3 = _cswap(swap, x2, x3)
    z2, z3 = _cswap(swap, z2, z3)
    return ((x2 * pow(z2, _CURVE25519_P - 2, _CURVE25519_P)) % _CURVE25519_P).to_bytes(32, "little")


def _rotl32(val: int, bits: int) -> int:
    return ((val << bits) & 0xFFFFFFFF) | (val >> (32 - bits))


def _salsa20_core(state16: list[int]) -> list[int]:
    x = list(state16)
    for _ in range(10):
        x[4] ^= _rotl32((x[0] + x[12]) & 0xFFFFFFFF, 7)
        x[8] ^= _rotl32((x[4] + x[0]) & 0xFFFFFFFF, 9)
        x[12] ^= _rotl32((x[8] + x[4]) & 0xFFFFFFFF, 13)
        x[0] ^= _rotl32((x[12] + x[8]) & 0xFFFFFFFF, 18)

        x[9] ^= _rotl32((x[5] + x[1]) & 0xFFFFFFFF, 7)
        x[13] ^= _rotl32((x[9] + x[5]) & 0xFFFFFFFF, 9)
        x[1] ^= _rotl32((x[13] + x[9]) & 0xFFFFFFFF, 13)
        x[5] ^= _rotl32((x[1] + x[13]) & 0xFFFFFFFF, 18)

        x[14] ^= _rotl32((x[10] + x[6]) & 0xFFFFFFFF, 7)
        x[2] ^= _rotl32((x[14] + x[10]) & 0xFFFFFFFF, 9)
        x[6] ^= _rotl32((x[2] + x[14]) & 0xFFFFFFFF, 13)
        x[10] ^= _rotl32((x[6] + x[2]) & 0xFFFFFFFF, 18)

        x[3] ^= _rotl32((x[15] + x[11]) & 0xFFFFFFFF, 7)
        x[7] ^= _rotl32((x[3] + x[15]) & 0xFFFFFFFF, 9)
        x[11] ^= _rotl32((x[7] + x[3]) & 0xFFFFFFFF, 13)
        x[15] ^= _rotl32((x[11] + x[7]) & 0xFFFFFFFF, 18)

        x[1] ^= _rotl32((x[0] + x[3]) & 0xFFFFFFFF, 7)
        x[2] ^= _rotl32((x[1] + x[0]) & 0xFFFFFFFF, 9)
        x[3] ^= _rotl32((x[2] + x[1]) & 0xFFFFFFFF, 13)
        x[0] ^= _rotl32((x[3] + x[2]) & 0xFFFFFFFF, 18)

        x[6] ^= _rotl32((x[5] + x[4]) & 0xFFFFFFFF, 7)
        x[7] ^= _rotl32((x[6] + x[5]) & 0xFFFFFFFF, 9)
        x[4] ^= _rotl32((x[7] + x[6]) & 0xFFFFFFFF, 13)
        x[5] ^= _rotl32((x[4] + x[7]) & 0xFFFFFFFF, 18)

        x[11] ^= _rotl32((x[10] + x[9]) & 0xFFFFFFFF, 7)
        x[8] ^= _rotl32((x[11] + x[10]) & 0xFFFFFFFF, 9)
        x[9] ^= _rotl32((x[8] + x[11]) & 0xFFFFFFFF, 13)
        x[10] ^= _rotl32((x[9] + x[8]) & 0xFFFFFFFF, 18)

        x[12] ^= _rotl32((x[15] + x[14]) & 0xFFFFFFFF, 7)
        x[13] ^= _rotl32((x[12] + x[15]) & 0xFFFFFFFF, 9)
        x[14] ^= _rotl32((x[13] + x[12]) & 0xFFFFFFFF, 13)
        x[15] ^= _rotl32((x[14] + x[13]) & 0xFFFFFFFF, 18)
    return x


def _salsa_state(key32: bytes, nonce16: bytes) -> list[int]:
    k = struct.unpack("<8I", key32)
    n = struct.unpack("<4I", nonce16)
    return [
        _SALSA_SIGMA[0], k[0], k[1], k[2],
        k[3], _SALSA_SIGMA[1], n[0], n[1],
        n[2], n[3], _SALSA_SIGMA[2], k[4],
        k[5], k[6], k[7], _SALSA_SIGMA[3],
    ]


def _hsalsa20(key32: bytes, nonce16: bytes) -> bytes:
    x = _salsa20_core(_salsa_state(key32, nonce16))
    return struct.pack("<8I", x[0], x[5], x[10], x[15], x[6], x[7], x[8], x[9])


def _xsalsa20_xor(key32: bytes, nonce24: bytes, data: bytes) -> bytes:
    subkey = _hsalsa20(key32, nonce24[:16])
    nonce8 = nonce24[16:24]
    out = bytearray()
    for block_idx, offset in enumerate(range(0, len(data), 64)):
        state = _salsa_state(subkey, nonce8 + struct.pack("<Q", block_idx))
        core = _salsa20_core(state)
        ks = struct.pack("<16I", *((core[i] + state[i]) & 0xFFFFFFFF for i in range(16)))
        out.extend(b ^ k for b, k in zip(data[offset : offset + 64], ks))
    return bytes(out)


def _poly1305_mac(msg: bytes, key32: bytes) -> bytes:
    r_bytes = bytearray(key32[:16])
    r_bytes[3] &= 15
    r_bytes[7] &= 15
    r_bytes[11] &= 15
    r_bytes[15] &= 15
    r_bytes[4] &= 252
    r_bytes[8] &= 252
    r_bytes[12] &= 252
    r = int.from_bytes(r_bytes, "little")
    s = int.from_bytes(key32[16:32], "little")
    p = (1 << 130) - 5
    acc = 0
    for i in range(0, len(msg), 16):
        n = int.from_bytes(msg[i : i + 16] + b"\x01", "little")
        acc = ((acc + n) * r) % p
    return ((acc + s) % (1 << 128)).to_bytes(16, "little")


def crypto_box_seal(plaintext: bytes, recipient_pk: bytes) -> bytes:
    """Encrypt plaintext for recipient's Curve25519 public key (LibSodium sealed box)."""
    if len(recipient_pk) != 32:
        raise ValueError("Expected a 32-byte X25519 recipient public key")
    eph_sk = os.urandom(32)
    eph_pk = _x25519(eph_sk, _CURVE25519_BASE_U)
    nonce = hashlib.blake2b(eph_pk + recipient_pk, digest_size=24).digest()
    shared = _hsalsa20(_x25519(eph_sk, recipient_pk), b"\x00" * 16)
    streamed = _xsalsa20_xor(shared, nonce, (b"\x00" * 32) + plaintext)
    mac = _poly1305_mac(streamed[32:], streamed[:32])
    return eph_pk + mac + streamed[32:]


def encrypt_github_secret(plaintext: str, public_key_b64: str) -> str:
    """Encrypt a GitHub Actions secret value using the repo's base64 public key."""
    recipient_pk = base64.b64decode(public_key_b64.strip())
    sealed = crypto_box_seal(plaintext.encode("utf-8"), recipient_pk)
    return base64.b64encode(sealed).decode("ascii")


# --- Ncell OTP login ---


def request_header(msisdn: str, action: str) -> dict:
    now_utc = datetime.now(timezone.utc)
    return {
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


def ncell_post(path: str, payload: dict) -> tuple[int, dict]:
    body = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    conn = http.client.HTTPSConnection(NCELL_HOST, 443, timeout=20)
    try:
        conn.request("POST", path, body=body, headers={"Content-Type": "application/json"})
        resp = conn.getresponse()
        raw = resp.read().decode("utf-8", errors="replace")
        return resp.status, json.loads(raw)
    finally:
        conn.close()


def compute_expiry_iso(expires_in: object, now_utc: datetime) -> str | None:
    if isinstance(expires_in, str):
        try:
            datetime.fromisoformat(expires_in.replace("Z", "+00:00"))
            return expires_in
        except ValueError:
            if expires_in.isdigit():
                expires_in = int(expires_in)
    if isinstance(expires_in, (int, float)) and expires_in > 0:
        return (now_utc + timedelta(seconds=int(expires_in))).isoformat()
    return None


def build_session_json(
    msisdn: str,
    device_id: str,
    auth_response: dict,
    now_utc: datetime | None = None,
) -> dict:
    access = (auth_response.get("accessToken") or "").strip()
    if not access:
        raise RuntimeError("Ncell login response did not contain an accessToken")
    now_utc = now_utc or datetime.now(timezone.utc)
    account: dict[str, object] = {
        "msisdn": msisdn,
        "device_id": device_id,
        "access_token": access,
        "refresh_token": auth_response.get("refreshToken"),
        "authenticated_at": now_utc.isoformat(),
        "token_saved_at": now_utc.isoformat(),
    }
    expiry = compute_expiry_iso(auth_response.get("expiresIn"), now_utc)
    if expiry is not None:
        account["access_token_expires_at"] = expiry
    return {"active": msisdn, "accounts": [account]}


def otp_login_session(number_arg: str | None = None) -> tuple[dict, str]:
    while True:
        raw = number_arg or prompt("Ncell 10-digit mobile number (dedicated cloud session)")
        number_arg = None
        try:
            msisdn = normalize_number(raw)
            break
        except ValueError as err:
            print(f"  {err}")

    device_id = uuid.uuid4().hex[:16]
    status, gen = ncell_post(
        OTP_GENERATE_PATH,
        {
            "generateOTPRequest": {
                "msisdn": msisdn,
                "deviceId": device_id,
                "action": "LOGIN",
            },
            "requestHeader": request_header(msisdn, "LOGIN"),
        },
    )
    code = str((gen.get("responseHeader") or {}).get("responseCode", ""))
    if not (200 <= status < 300) or code != "200":
        detail = (gen.get("responseHeader") or {}).get("responseDescDisplay") or code or status
        raise RuntimeError(f"Could not send Ncell OTP ({detail})")
    print(f"✓ OTP sent via SMS to {msisdn}.")

    while True:
        otp = prompt("Enter SMS OTP").strip()
        if not (4 <= len(otp) <= 8 and otp.isdigit()):
            print("  OTP must be 4 to 8 digits.")
            continue
        status, val = ncell_post(
            OTP_VALIDATE_PATH,
            {
                "validateOTPRequest": {
                    "msisdn": msisdn,
                    "deviceId": device_id,
                    "otpDetail": {"action": "LOGIN", "otp": otp},
                },
                "requestHeader": request_header(msisdn, "LOGIN"),
            },
        )
        hdr = val.get("responseHeader") or {}
        if 200 <= status < 300 and str(hdr.get("responseCode", "")) == "200":
            auth_resp = val.get("validateOTPResponse") or val.get("userAuthResponse") or {}
            return build_session_json(msisdn, device_id, auth_resp), msisdn
        detail = hdr.get("responseDescDisplay") or hdr.get("responseCode") or status
        print(f"  OTP verification failed ({detail}). Try again.")


def load_local_session(path: Path) -> tuple[dict, str] | None:
    if not path.is_file():
        return None
    try:
        parsed = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None
    accounts = parsed.get("accounts") or []
    active = parsed.get("active")
    acc = next((a for a in accounts if a.get("msisdn") == active), accounts[0] if accounts else None)
    if not acc or not acc.get("refresh_token") or not acc.get("msisdn"):
        return None
    return parsed, acc["msisdn"]


# --- GitHub REST API client (no `gh` CLI needed) ---


def parse_github_repo(value: str) -> str | None:
    raw = value.strip().rstrip("/")
    if not raw:
        return None
    if re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", raw):
        return raw[:-4] if raw.endswith(".git") else raw
    match = re.search(r"github\.com[:/]([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+?)(?:\.git)?$", raw)
    return match.group(1) if match else None


def detect_local_origin_repo(start_dir: Path | None = None) -> str | None:
    base = (start_dir or Path.cwd()).resolve()
    for folder in (base, *base.parents):
        cfg = folder / ".git/config"
        if cfg.is_file():
            try:
                text = cfg.read_text(encoding="utf-8", errors="ignore")
            except OSError:
                text = ""
            origin_section = False
            for line in text.splitlines():
                stripped = line.strip()
                if stripped.startswith("["):
                    origin_section = stripped.lower() == '[remote "origin"]'
                elif origin_section and stripped.lower().startswith("url ="):
                    return parse_github_repo(stripped.split("=", 1)[1])
            break
    try:
        proc = subprocess.run(
            ["git", "config", "--get", "remote.origin.url"],
            capture_output=True,
            text=True,
            check=False,
        )
        if proc.returncode == 0:
            return parse_github_repo(proc.stdout)
    except OSError:
        pass
    return None


class GitHubClient:
    """Minimal GitHub REST API client using Python stdlib HTTPSConnection."""

    def __init__(self, token: str):
        self.token = token.strip()

    def _headers(self, has_body: bool = False) -> dict[str, str]:
        hdrs = {
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {self.token}",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": "ncell-midnight-setup",
        }
        if has_body:
            hdrs["Content-Type"] = "application/json"
        return hdrs

    def request_json(
        self, method: str, path: str, payload: dict | None = None
    ) -> tuple[int, dict | list | None, str]:
        body = json.dumps(payload, separators=(",", ":")).encode("utf-8") if payload is not None else None
        conn = http.client.HTTPSConnection(GITHUB_API_HOST, 443, timeout=20)
        try:
            conn.request(method, path, body=body, headers=self._headers(has_body=body is not None))
            resp = conn.getresponse()
            raw = resp.read().decode("utf-8", errors="replace")
            if not raw.strip():
                return resp.status, None, raw
            try:
                return resp.status, json.loads(raw), raw
            except json.JSONDecodeError:
                return resp.status, None, raw
        finally:
            conn.close()

    def download_text(self, path: str) -> str:
        conn = http.client.HTTPSConnection(GITHUB_API_HOST, 443, timeout=20)
        try:
            conn.request("GET", path, headers=self._headers())
            resp = conn.getresponse()
            location = resp.getheader("Location")
            raw = resp.read()
        finally:
            conn.close()

        if resp.status in (301, 302, 303, 307, 308) and location:
            req = urllib.request.Request(location, headers={"User-Agent": "ncell-midnight-setup"})
            with urllib.request.urlopen(req, timeout=20) as redirected:
                return redirected.read().decode("utf-8", errors="replace")
        if 200 <= resp.status < 300:
            return raw.decode("utf-8", errors="replace")
        return ""


def _error_detail(parsed: dict | list | None, raw: str, status: int) -> str:
    if isinstance(parsed, dict) and parsed.get("message"):
        return f"HTTP {status}: {parsed['message']}"
    return f"HTTP {status}: {raw.strip() or 'request failed'}"


def prompt_github_pat(suggested_repo: str | None, explicit_pat: str | None) -> str:
    if explicit_pat and explicit_pat.strip():
        return explicit_pat.strip()

    target_hint = suggested_repo or "<YOUR_USERNAME>/ncell-cli"
    print("  1. Create one Fine-Grained PAT scoped ONLY to your fork:")
    print("     https://github.com/settings/personal-access-tokens/new")
    print(f"     • Repository access -> Only select repositories -> {target_hint}")
    print("     • Repository permissions -> Actions: Read and write")
    print("     • Repository permissions -> Secrets: Read and write")
    print("     • Click Generate token and copy it.\n")
    while True:
        pat = _read_tty_line("Paste your GitHub PAT (input hidden): ", secret=True).strip()
        if pat:
            return pat
        print("  Token cannot be empty.")


def fetch_secrets_public_key(client: GitHubClient, repo: str) -> tuple[str, str]:
    status, data, raw = client.request_json("GET", f"/repos/{repo}/actions/secrets/public-key")
    if status == 200 and isinstance(data, dict) and data.get("key_id") and data.get("key"):
        return str(data["key_id"]), str(data["key"])
    detail = _error_detail(data, raw, status)
    if status == 401:
        raise RuntimeError(f"GitHub rejected the PAT ({detail}).")
    if status in (403, 404):
        raise RuntimeError(
            f"Cannot access Secrets on {repo} ({detail}). "
            "Check that the fork exists and the PAT has 'Secrets: Read and write' on that repository."
        )
    raise RuntimeError(f"Failed fetching repository public key on {repo} ({detail}).")


def resolve_target_repo(client: GitHubClient, explicit: str | None, local_repo: str | None) -> str:
    if explicit:
        parsed = parse_github_repo(explicit)
        if not parsed:
            raise RuntimeError(f"Invalid --repo value: {explicit} (expected owner/name)")
        return parsed

    gh_user = ""
    status, user_data, _ = client.request_json("GET", "/user")
    if status == 200 and isinstance(user_data, dict):
        gh_user = str(user_data.get("login") or "").strip()

    if local_repo and (local_repo != UPSTREAM_REPO or gh_user == "rohityadav-sas"):
        return local_repo

    if gh_user:
        fork_name = f"{gh_user}/ncell-cli"
        r_status, _, _ = client.request_json("GET", f"/repos/{fork_name}")
        if r_status == 200:
            return fork_name

    while True:
        entered = prompt("Your forked GitHub repository (owner/name)")
        parsed = parse_github_repo(entered)
        if parsed:
            return parsed
        print("  Enter repository as owner/name (e.g. alice/ncell-cli).")


def enable_workflow(client: GitHubClient, repo: str) -> None:
    client.request_json("PUT", f"/repos/{repo}/actions/workflows/{WORKFLOW_FILE}/enable")


def _list_dispatch_run_ids(client: GitHubClient, repo: str) -> list[dict]:
    status, data, _ = client.request_json(
        "GET", f"/repos/{repo}/actions/workflows/{WORKFLOW_FILE}/runs?event=workflow_dispatch&per_page=5"
    )
    if status == 200 and isinstance(data, dict):
        return list(data.get("workflow_runs") or [])
    return []


def dispatch_and_watch_dry_run(client: GitHubClient, repo: str) -> None:
    print("→ Running immediate dry-run verification on GitHub Actions...")
    known_ids = {int(r["id"]) for r in _list_dispatch_run_ids(client, repo) if r.get("id")}
    payload = {"ref": "main", "inputs": {"immediate": "true", "dry_run": "true"}}
    dispatch_path = f"/repos/{repo}/actions/workflows/{WORKFLOW_FILE}/dispatches"

    status, data, raw = client.request_json("POST", dispatch_path, payload)
    if status != 204:
        enable_workflow(client, repo)
        status, data, raw = client.request_json("POST", dispatch_path, payload)

    if status != 204:
        detail = _error_detail(data, raw, status)
        if "disabled" not in detail.lower() and status != 403:
            raise RuntimeError(f"Workflow dispatch failed ({detail})")
        print("\nAction required once on a brand-new fork:")
        print(f"  Open https://github.com/{repo}/actions and click 'I understand my workflows, go ahead and enable them'.")
        _read_tty_line("Press Enter once enabled (or Ctrl+C to skip test): ")
        enable_workflow(client, repo)
        status, data, raw = client.request_json("POST", dispatch_path, payload)
        if status != 204:
            raise RuntimeError(f"Workflow dispatch failed ({_error_detail(data, raw, status)})")

    run_obj: dict | None = None
    for _ in range(20):
        for r in _list_dispatch_run_ids(client, repo):
            rid = int(r.get("id") or 0)
            if rid and rid not in known_ids:
                run_obj = r
                break
        if run_obj:
            break
        time.sleep(1.5)

    if not run_obj:
        print(f"✓ Dispatched dry-run test. Check status at https://github.com/{repo}/actions")
        return

    run_id = int(run_obj["id"])
    run_url = str(run_obj.get("html_url") or f"https://github.com/{repo}/actions/runs/{run_id}")
    print(f"  Watching run #{run_id} (usually ~15-30s)...")

    last_status = ""
    deadline = time.monotonic() + 240.0
    conclusion = ""
    while time.monotonic() < deadline:
        r_status, r_data, _ = client.request_json("GET", f"/repos/{repo}/actions/runs/{run_id}")
        if r_status == 200 and isinstance(r_data, dict):
            cur_status = str(r_data.get("status") or "")
            if cur_status and cur_status != last_status:
                print(f"  • Status: {cur_status}")
                last_status = cur_status
            if cur_status == "completed":
                conclusion = str(r_data.get("conclusion") or "unknown")
                break
        time.sleep(2.5)

    if not conclusion:
        print(f"  Still running; monitor at {run_url}")
        return

    j_status, j_data, _ = client.request_json("GET", f"/repos/{repo}/actions/runs/{run_id}/jobs")
    if j_status == 200 and isinstance(j_data, dict):
        for job in j_data.get("jobs") or []:
            jid = job.get("id")
            if not jid:
                continue
            logs_text = client.download_text(f"/repos/{repo}/actions/jobs/{jid}/logs")
            for line in logs_text.splitlines():
                if "+05:45]" in line:
                    print("  " + line[line.find("[") :])

    if conclusion != "success":
        raise RuntimeError(f"Dry-run workflow finished with conclusion={conclusion}. Inspect: {run_url}")
    print(f"✓ Dry-run succeeded! ({run_url})")


def build_cronjob_curl(repo: str, pat: str) -> str:
    token = pat.strip() or "<YOUR_FINE_GRAINED_PAT>"
    return (
        f'curl -X POST "https://api.github.com/repos/{repo}/actions/workflows/{WORKFLOW_FILE}/dispatches" \\\n'
        '  -H "Accept: application/vnd.github+json" \\\n'
        f'  -H "Authorization: Bearer {token}" \\\n'
        '  -H "X-GitHub-Api-Version: 2022-11-28" \\\n'
        '  -H "User-Agent: ncell-midnight-trigger" \\\n'
        '  -H "Content-Type: application/json" \\\n'
        "  -d '{\"ref\":\"main\"}'"
    )


def guide_cronjob_setup(repo: str, pat: str) -> None:
    print("\n=== Step 4/4: Schedule Daily Trigger on cron-job.org ===")
    curl_cmd = build_cronjob_curl(repo, pat)
    print("  1. Open https://cron-job.org -> Create cronjob -> Import from cURL")
    print("  2. Paste this exact crafted command:\n")
    print(curl_cmd)
    print("\n  3. Set the schedule:")
    print("     • Easy:   Every day at 23:55 (Timezone: Asia/Kathmandu)")
    print("     • Custom: 10 18 * * *        (Timezone: UTC)")
    print("  4. Click CREATE. Done — Ncell will auto-subscribe every midnight at 00:00:01 NPT!")
    print("\n  Optional: you can uncheck 'Secrets' on that PAT in GitHub Settings now that setup is done.")


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Zero-dependency setup for GitHub Actions midnight Ncell subscribe (no `gh` CLI required)."
    )
    parser.add_argument("--repo", help="GitHub repo (owner/name); defaults to cloned fork or <user>/ncell-cli")
    parser.add_argument("--number", help="Ncell number for fresh cloud OTP login")
    parser.add_argument("--pat", help="Fine-grained GitHub PAT (Actions + Secrets Read and write)")
    parser.add_argument("--session", type=Path, help="Explicit local session.json path to upload")
    parser.add_argument("--use-local-session", action="store_true", help="Reuse default local session.json without OTP login")
    parser.add_argument("--skip-test", action="store_true", help="Skip immediate dry-run verification")
    args = parser.parse_args()

    try:
        print("=== Step 1/4: GitHub PAT & Fork ===")
        local_repo = detect_local_origin_repo()
        suggested = parse_github_repo(args.repo) if args.repo else (
            local_repo if local_repo and local_repo != UPSTREAM_REPO else None
        )
        pat = prompt_github_pat(suggested, args.pat)
        client = GitHubClient(pat)
        repo = resolve_target_repo(client, args.repo, local_repo)
        key_id, public_key_b64 = fetch_secrets_public_key(client, repo)
        print(f"✓ Verified GitHub access on {repo}")

        print("\n=== Step 2/4: Dedicated Ncell Session ===")
        if args.session:
            loaded = load_local_session(args.session)
            if not loaded:
                raise RuntimeError(f"Invalid or missing session file: {args.session}")
            session_data, msisdn = loaded
        elif args.use_local_session:
            loaded = load_local_session(default_session_path())
            if not loaded:
                raise RuntimeError("No valid local session.json found. Re-run without --use-local-session for OTP login.")
            session_data, msisdn = loaded
        else:
            existing = load_local_session(default_session_path())
            if existing and not args.number:
                print(f"Found existing local ncell session ({existing[1]}):")
                print("  [1] Fresh cloud OTP login (recommended — keeps local ncell CLI separate)")
                print(f"  [2] Reuse existing local session ({existing[1]})")
                choice = prompt("Choose", default="1")
                if choice == "2":
                    session_data, msisdn = existing
                else:
                    session_data, msisdn = otp_login_session(args.number)
            else:
                session_data, msisdn = otp_login_session(args.number)

        compact_session = json.dumps(session_data, separators=(",", ":"))
        encrypted_value = encrypt_github_secret(compact_session, public_key_b64)
        s_status, s_data, s_raw = client.request_json(
            "PUT",
            f"/repos/{repo}/actions/secrets/NCELL_SESSION",
            {"encrypted_value": encrypted_value, "key_id": key_id},
        )
        if s_status not in (201, 204):
            raise RuntimeError(f"Failed saving secret NCELL_SESSION ({_error_detail(s_data, s_raw, s_status)})")
        print(f"✓ Saved encrypted secret NCELL_SESSION on {repo} (account {msisdn})")

        print("\n=== Step 3/4: Verify Workflow ===")
        enable_workflow(client, repo)
        if not args.skip_test:
            dispatch_and_watch_dry_run(client, repo)
        else:
            print("  Skipped live dry-run test (--skip-test).")

        guide_cronjob_setup(repo, pat)
        return 0
    except Exception as err:
        print(f"Error: {err}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
