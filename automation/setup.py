#!/usr/bin/env python3
"""Near-zero-config plug-and-play setup for GitHub Actions midnight subscribe.

Works completely standalone (even piped via `curl -fsSL .../setup.py | python3`)
without cloning the repository or installing the `ncell` binary:
1. Ensures `gh` CLI is authenticated.
2. Auto-detects your fork (or forks `rohityadav-sas/ncell-cli` cleanly).
3. Enables GitHub Actions on the fork if needed.
4. Performs SMS OTP login directly in Python (or optionally reuses local `session.json`).
5. Uploads encrypted-seed `NCELL_SESSION` secret, runs a live `dry_run=true`
   verification workflow and waits for calibration output, and prints the
   pre-filled `cron-job.org` daily `23:55 NPT` webhook configuration.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timedelta, timezone
import getpass
import http.client
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
import uuid

UPSTREAM_REPO = "rohityadav-sas/ncell-cli"
NCELL_HOST = "sca.ncell.com.np"
NCELL_API_BASE = "/adl/et/telco/selfcare/ncell/api"
OTP_GENERATE_PATH = f"{NCELL_API_BASE}/v1.0/user/otp/generate"
OTP_VALIDATE_PATH = f"{NCELL_API_BASE}/v1.0/user/otp/validate"
WORKFLOW_FILE = "midnight-subscribe.yml"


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


def confirm(label: str, default_yes: bool = True) -> bool:
    hint = "Y/n" if default_yes else "y/N"
    ans = _read_tty_line(f"{label} [{hint}]: ").strip().lower()
    if not ans:
        return default_yes
    return ans in {"y", "yes"}


def run_text(cmd: list[str], stdin_data: str | None = None, check: bool = True) -> subprocess.CompletedProcess[str]:
    proc = subprocess.run(
        cmd,
        input=stdin_data,
        capture_output=True,
        text=True,
        check=False,
    )
    if check and proc.returncode != 0:
        err = proc.stderr.strip() or proc.stdout.strip()
        raise RuntimeError(f"{' '.join(cmd)} failed: {err}")
    return proc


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


def ensure_gh_auth() -> str:
    if shutil.which("gh") is None:
        raise RuntimeError(
            "GitHub CLI (`gh`) is not installed. Install it from https://cli.github.com/ and re-run."
        )
    if run_text(["gh", "auth", "status"], check=False).returncode != 0:
        print("→ Not logged in to GitHub CLI. Starting `gh auth login`...")
        if not sys.stdin.isatty() and os.name == "posix":
            with open("/dev/tty", "rb") as tty_in:
                rc = subprocess.run(["gh", "auth", "login"], stdin=tty_in).returncode
        else:
            rc = subprocess.run(["gh", "auth", "login"]).returncode
        if rc != 0:
            raise RuntimeError("GitHub login failed.")
    return run_text(["gh", "api", "user", "--jq", ".login"]).stdout.strip()


def resolve_target_repo(explicit: str | None, gh_user: str) -> str:
    if explicit:
        return explicit

    local_repo = run_text(
        ["gh", "repo", "view", "--json", "nameWithOwner", "--jq", ".nameWithOwner"],
        check=False,
    )
    if local_repo.returncode == 0:
        repo_name = local_repo.stdout.strip()
        if repo_name and (repo_name != UPSTREAM_REPO or gh_user == "rohityadav-sas"):
            return repo_name

    fork_name = f"{gh_user}/ncell-cli"
    fork_check = run_text(["gh", "api", f"repos/{fork_name}"], check=False)
    if fork_check.returncode == 0:
        return fork_name

    if confirm(f"Fork {UPSTREAM_REPO} into {fork_name} on GitHub now?", default_yes=True):
        run_text(["gh", "repo", "fork", UPSTREAM_REPO, "--clone=false"])
        for _ in range(10):
            if run_text(["gh", "api", f"repos/{fork_name}"], check=False).returncode == 0:
                return fork_name
            time.sleep(1.5)
        return fork_name
    raise RuntimeError("Cancelled: pass `--repo owner/name` or fork the repository first.")


def enable_actions(repo: str) -> None:
    run_text(
        ["gh", "api", "-X", "PUT", f"repos/{repo}/actions/permissions", "-F", "enabled=true"],
        check=False,
    )
    run_text(
        ["gh", "api", "-X", "PUT", f"repos/{repo}/actions/workflows/{WORKFLOW_FILE}/enable"],
        check=False,
    )


def dispatch_and_watch_dry_run(repo: str, plan_id: str) -> None:
    print("→ Running immediate dry-run verification on GitHub Actions...")
    cmd = [
        "gh",
        "workflow",
        "run",
        WORKFLOW_FILE,
        "--repo",
        repo,
        "-f",
        "immediate=true",
        "-f",
        "dry_run=true",
        "-f",
        f"plan_id={plan_id}",
    ]
    res = run_text(cmd, check=False)
    if res.returncode != 0:
        enable_actions(repo)
        res = run_text(cmd, check=False)
    if res.returncode != 0:
        detail = (res.stderr or res.stdout).strip()
        if "disabled" not in detail.lower() and "403" not in detail:
            raise RuntimeError(f"{' '.join(cmd)} failed: {detail}")
        print("\nAction required once on a brand-new fork:")
        print(f"  Open https://github.com/{repo}/actions and click 'I understand my workflows, go ahead and enable them'.")
        _read_tty_line("Press Enter once enabled (or Ctrl+C to skip test): ")
        enable_actions(repo)
        run_text(cmd)

    # Wait briefly for the newly created run to appear, then stream until completion.
    run_id = ""
    for _ in range(15):
        out = run_text(
            [
                "gh",
                "run",
                "list",
                "--repo",
                repo,
                "--workflow",
                WORKFLOW_FILE,
                "--event",
                "workflow_dispatch",
                "--limit",
                "1",
                "--json",
                "databaseId,status",
            ],
            check=False,
        )
        if out.returncode == 0 and out.stdout.strip():
            rows = json.loads(out.stdout)
            if rows:
                run_id = str(rows[0]["databaseId"])
                break
        time.sleep(1.5)

    if not run_id:
        print(f"✓ Dispatched dry-run test. Check status: gh run list --repo {repo} --workflow {WORKFLOW_FILE}")
        return

    print(f"  Watching run {run_id} (takes ~15-30s)...")
    subprocess.run(["gh", "run", "watch", run_id, "--repo", repo, "--exit-status"], check=False)
    log_proc = run_text(["gh", "run", "view", run_id, "--repo", repo, "--log"], check=False)
    for line in log_proc.stdout.splitlines():
        if "+05:45]" in line:
            print("  " + line[line.find("[") :])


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


def guide_cronjob_setup(repo: str, explicit_pat: str | None) -> None:
    print("\n=== Step 4/4: Schedule Daily Trigger on cron-job.org ===")
    print("  1. Create a Fine-Grained PAT scoped ONLY to your fork:")
    print("     https://github.com/settings/personal-access-tokens/new")
    print(f"     • Repository access -> Only select repositories -> {repo}")
    print("     • Repository permissions -> Actions -> Read and write")
    print("     • Click Generate token and copy it.")
    pat = (
        explicit_pat.strip()
        if explicit_pat is not None
        else _read_tty_line(
            "\nPaste that token here to craft your cURL command (or press Enter to use placeholder): "
        ).strip()
    )
    curl_cmd = build_cronjob_curl(repo, pat)
    print("\n  2. Open https://cron-job.org -> Create cronjob -> Import from cURL:")
    print("     Copy & paste this exact command:\n")
    print(curl_cmd)
    print("\n  3. Set the schedule:")
    print("     • Easy:   Every day at 23:55 (Timezone: Asia/Kathmandu)")
    print("     • Custom: 10 18 * * *        (Timezone: UTC)")
    print("  4. Click CREATE. Done — Ncell will auto-subscribe every midnight at 00:00:01 NPT!")


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Near-zero-config setup for GitHub Actions midnight Ncell subscribe."
    )
    parser.add_argument("--repo", help="GitHub repo (owner/name); defaults to fork or auto-forks")
    parser.add_argument("--plan", default="1225", help="Plan ID to subscribe (default: 1225)")
    parser.add_argument("--number", help="Ncell number for fresh cloud OTP login")
    parser.add_argument("--pat", help="Fine-grained GitHub PAT for crafting the cron-job.org cURL command")
    parser.add_argument("--session", type=Path, help="Explicit local session.json path to upload")
    parser.add_argument("--use-local-session", action="store_true", help="Reuse default local session.json without OTP login")
    parser.add_argument("--skip-test", action="store_true", help="Skip immediate dry-run verification")
    args = parser.parse_args()

    try:
        print("=== Step 1/4: GitHub Fork & Actions ===")
        gh_user = ensure_gh_auth()
        repo = resolve_target_repo(args.repo, gh_user)
        print(f"✓ Using GitHub repository: {repo}")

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
        run_text(["gh", "secret", "set", "NCELL_SESSION", "--repo", repo], stdin_data=compact_session)
        print(f"✓ Saved encrypted-ready secret NCELL_SESSION on {repo} (account {msisdn})")

        plan_id = args.plan.strip() or "1225"
        if plan_id != "1225":
            run_text(["gh", "variable", "set", "NCELL_PLAN_ID", "--repo", repo, "--body", plan_id])
            print(f"✓ Set variable NCELL_PLAN_ID={plan_id} on {repo}")

        print("\n=== Step 3/4: Verify Workflow ===")
        enable_actions(repo)
        if not args.skip_test:
            dispatch_and_watch_dry_run(repo, plan_id)
        else:
            print("  Skipped live dry-run test (--skip-test).")

        guide_cronjob_setup(repo, args.pat)
        return 0
    except Exception as err:
        print(f"Error: {err}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
