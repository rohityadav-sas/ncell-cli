# Midnight Subscribe Automation (GitHub Actions)

Isolated from the Rust CLI (`src/` and release binaries). Uses manual / webhook `workflow_dispatch` only so no scheduled GitHub Actions run automatically on this repository.

## Files
- [`.github/workflows/midnight-subscribe.yml`](../.github/workflows/midnight-subscribe.yml): `workflow_dispatch` runner (`ubuntu-latest`) with `immediate` and `dry_run` inputs, sparse-checking out only `automation/`.
- [`midnight_subscribe.py`](midnight_subscribe.py): Decrypts the rotated Ncell session from a private GitHub Gist (`ncell-session.enc`), refreshes the access token before midnight, opens a `TCP_NODELAY` TLS socket to `sca.ncell.com.np`, measures live warm RTT probes, and dispatches `POST /v1.0/billingmgt/product/subscribe` at `00:00:01.025 +05:45 - (min_rtt / 2)`.
- [`test_midnight_subscribe.py`](test_midnight_subscribe.py): Unit tests for Kathmandu midnight resolution, RTT compensation clamping, OpenSSL AES-256-CBC round-trip encryption, and safe log redaction.

## Setup (One-Time)
1. **Generate an encryption key and encrypt your session** (`session.json`):
   ```sh
   KEY="$(openssl rand -base64 32)"
   NCELL_ENC_PASS="$KEY" openssl enc -aes-256-cbc -pbkdf2 -iter 100000 -salt -base64 -A \
     -in ~/.config/ncell-cli/session.json -pass env:NCELL_ENC_PASS > /tmp/ncell-session.enc
   gh gist create /tmp/ncell-session.enc -d "ncell midnight session (encrypted)"
   rm -f /tmp/ncell-session.enc
   ```
   Copy the created Gist ID from the URL (`https://gist.github.com/<user>/<GIST_ID>`).

2. **Add repository Actions secrets** (`Settings -> Secrets and variables -> Actions`, or via `gh secret set`):
   - `NCELL_GIST_ID`: `<GIST_ID>` from step 1
   - `NCELL_SESSION_KEY`: `$KEY` from step 1
   - `NCELL_GIST_TOKEN`: A GitHub PAT with **only `gist` scope** (used to read/write the rotated `ncell-session.enc` in your private Gist)

3. **Test without subscribing (`dry_run=true`, `immediate=true`)**:
   ```sh
   gh workflow run midnight-subscribe.yml -f immediate=true -f dry_run=true
   ```

4. **External `23:55 +05:45` (`18:10 UTC`) webhook trigger** (avoids GitHub's native `schedule:` queue delays):
   - In **cron-job.org** (or similar free webhook scheduler), schedule daily at **`18:10 UTC`** (`23:55 Asia/Kathmandu`):
     - **Method**: `POST`
     - **URL**: `https://api.github.com/repos/rohityadav-sas/ncell-cli/actions/workflows/midnight-subscribe.yml/dispatches`
     - **Headers**:
       - `Accept: application/vnd.github+json`
       - `Authorization: Bearer <PAT_WITH_ONLY_ACTIONS_WRITE>`
       - `X-GitHub-Api-Version: 2022-11-28`
       - `User-Agent: ncell-midnight-trigger`
     - **Body**: `{"ref":"main"}`

> **Note on Ncell Token Rotation:** Refreshing rotates the single-use `refresh_token`. Use a dedicated session for this automation (or re-upload `session.json` to the Gist if you later run `ncell refresh` / `ncell login` locally and invalidate the cloud token).
