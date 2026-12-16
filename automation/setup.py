#!/usr/bin/env python3
"""One-command plug-and-play setup for GitHub Actions midnight automation.

Sets the encrypted `NCELL_SESSION` Actions secret from your local Ncell login,
runs an immediate `dry_run=true` verification on GitHub Actions, and prints the
exact webhook settings for your repository.
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys


def default_session_path() -> Path:
    if sys.platform == "win32":
        base = Path(os.environ.get("APPDATA") or Path.home() / "AppData/Roaming")
        return base / "ncell-cli/session.json"
    if sys.platform == "darwin":
        return Path.home() / "Library/Application Support/ncell-cli/session.json"
    base = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    return base / "ncell-cli/session.json"


def run_text(cmd: list[str], stdin_data: str | None = None) -> str:
    proc = subprocess.run(
        cmd,
        input=stdin_data,
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        err = proc.stderr.strip() or proc.stdout.strip()
        raise RuntimeError(f"{' '.join(cmd)} failed: {err}")
    return proc.stdout.strip()


def detect_repo(explicit: str | None) -> str:
    if explicit:
        return explicit
    return run_text(["gh", "repo", "view", "--json", "nameWithOwner", "--jq", ".nameWithOwner"])


def main() -> int:
    parser = argparse.ArgumentParser(description="Configure midnight Ncell subscribe on GitHub Actions.")
    parser.add_argument("--repo", help="GitHub repo (owner/name); defaults to current repo")
    parser.add_argument("--plan", default="1225", help="Plan ID to subscribe at midnight (default: 1225)")
    parser.add_argument("--session", type=Path, default=default_session_path(), help="Path to session.json")
    parser.add_argument("--skip-test", action="store_true", help="Skip immediate dry-run workflow verification")
    args = parser.parse_args()

    if shutil.which("gh") is None:
        print("Error: GitHub CLI (`gh`) is required. Install from https://cli.github.com/", file=sys.stderr)
        return 1

    try:
        run_text(["gh", "auth", "status"])
    except RuntimeError:
        print("Error: Not logged in to GitHub CLI. Run `gh auth login` first.", file=sys.stderr)
        return 1

    if not args.session.is_file():
        print(
            f"Error: No session file at {args.session}. Run `ncell login <number>` first.",
            file=sys.stderr,
        )
        return 1

    raw_session = args.session.read_text(encoding="utf-8").strip()
    parsed = json.loads(raw_session)
    accounts = parsed.get("accounts") or []
    active = parsed.get("active")
    acc = next((a for a in accounts if a.get("msisdn") == active), accounts[0] if accounts else None)
    if not acc or not acc.get("refresh_token"):
        print("Error: Session has no refresh_token. Run `ncell login <number>` again.", file=sys.stderr)
        return 1

    repo = detect_repo(args.repo)
    compact_session = json.dumps(parsed, separators=(",", ":"))
    run_text(["gh", "secret", "set", "NCELL_SESSION", "--repo", repo], stdin_data=compact_session)
    print(f"✓ Set secret NCELL_SESSION on {repo} (account {acc['msisdn']})")

    if args.plan.strip() != "1225":
        run_text(["gh", "variable", "set", "NCELL_PLAN_ID", "--repo", repo, "--body", args.plan.strip()])
        print(f"✓ Set variable NCELL_PLAN_ID={args.plan.strip()} on {repo}")

    if not args.skip_test:
        print("→ Running immediate dry-run check on GitHub Actions...")
        run_text(
            [
                "gh",
                "workflow",
                "run",
                "midnight-subscribe.yml",
                "--repo",
                repo,
                "-f",
                "immediate=true",
                "-f",
                "dry_run=true",
                "-f",
                f"plan_id={args.plan.strip()}",
            ]
        )
        print("✓ Dispatched dry-run test. Check status with:")
        print(f"  gh run list --repo {repo} --workflow midnight-subscribe.yml --limit 1")

    print("\nFinal 30-second step — daily trigger at 23:55 NPT (18:10 UTC):")
    print("  1. Create a fine-grained PAT with `Actions: Read and write` on", repo)
    print("     https://github.com/settings/personal-access-tokens/new")
    print("  2. In https://cron-job.org create a daily job at `10 18 * * *` (UTC):")
    print(
        f"     Method:  POST\n"
        f"     URL:     https://api.github.com/repos/{repo}/actions/workflows/midnight-subscribe.yml/dispatches\n"
        f"     Headers: Accept: application/vnd.github+json\n"
        f"              Authorization: Bearer <YOUR_PAT>\n"
        f"              X-GitHub-Api-Version: 2022-11-28\n"
        f'     Body:    {{"ref":"main"}}'
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
