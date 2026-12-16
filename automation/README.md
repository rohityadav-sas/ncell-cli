# Midnight Subscribe Automation (Plug & Play)

Isolated from the Rust CLI (`src/` and release binaries). Uses manual / webhook `workflow_dispatch` only so no scheduled GitHub Actions run automatically on upstream or forks unless you wire a trigger.

## 60-Second Fork & Run Setup

**Prerequisites**: `ncell` logged in (`ncell login <number>`), `gh` CLI logged in (`gh auth login`), and Python 3.

1. **Fork & clone** (or run inside your existing clone):
   ```sh
   gh repo fork rohityadav-sas/ncell-cli --clone
   cd ncell-cli
   ```

2. **Run one-command setup**:
   ```sh
   python3 automation/setup.py
   ```
   That single script automatically:
   - Reads your local Ncell `session.json` and stores it encrypted inside **1 GitHub secret** (`NCELL_SESSION`).
   - Triggers an immediate `dry_run=true` workflow check to verify token refresh, encrypted Actions cache state, and RTT calibration.
   - Prints your repo-specific `https://cron-job.org` daily `23:55 NPT` (`18:10 UTC`) webhook config.

*(To subscribe to a different plan ID instead of default `1225`, run `python3 automation/setup.py --plan <ID>`.)*

---

## How It Stays Accurate & Secret-Free
- **Single-secret encrypted state**: Rotated `refresh_token` state is stored in GitHub Actions Cache (`.ncell-state/session.enc`) encrypted with OpenSSL AES-256-CBC using `sha256(NCELL_SESSION)` — no extra Gist, no `gist` PAT, and re-running `setup.py` after a new `ncell login` automatically rotates the encryption key and replaces stale cache. *(Optional Gist backend via `NCELL_GIST_ID`, `NCELL_GIST_TOKEN`, and `NCELL_SESSION_KEY` is still supported if preferred.)*
- **Early wake (`23:55` NPT) + RTT compensation**: Waking 5 minutes before midnight avoids VM queue delays, refreshes the session cleanly before midnight, measures warm TLS `HEAD /` RTT probes to `sca.ncell.com.np`, and fires `POST /v1.0/billingmgt/product/subscribe` at `00:00:01.025 +05:45 - (min_rtt / 2)` (clamped so it never fires early).
- **Separate from your daily CLI session**: Because Ncell rotates `refresh_token` on each refresh, run a dedicated login in the cloud if you also run `ncell refresh` locally.
