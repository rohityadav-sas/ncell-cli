# Midnight Subscribe Automation

Auto-subscribe to Ncell plan `1225` (`FREE 100MB_NcellApp`) at **`00:00:01` Kathmandu time (`+05:45`)** using GitHub Actions + `cron-job.org`.

## Setup

**Requirements:** Python 3 only (uses built-in standard library — no `gh` CLI or extra packages required).

### 1. Fork the repository
Fork [`rohityadav-sas/ncell-cli`](https://github.com/rohityadav-sas/ncell-cli) on GitHub, then open your fork's **Actions** tab and click **I understand my workflows, go ahead and enable them**.

### 2. Run `setup.py`
Clone your fork and run the setup script with Python:
```sh
git clone https://github.com/<YOUR_USERNAME>/ncell-cli
cd ncell-cli
python automation/setup.py
```
*(On macOS/Linux, use `python3 automation/setup.py` if `python` is not available.)*

### 3. Follow the guided prompts to finish
`setup.py` handles everything interactively and tells you each next click:
1. Guides you to create one Fine-Grained GitHub PAT (`Actions: Read and write` + `Secrets: Read and write` scoped only to your fork) and asks you to paste it once.
2. Logs into Ncell with your mobile number + SMS OTP in Python (keeping any local `ncell` CLI session separate), encrypts `NCELL_SESSION` with LibSodium sealed-box encryption in pure Python, and uploads it to your fork via GitHub's REST API.
3. Triggers and watches a live `dry_run=true` verification run on GitHub Actions.
4. Generates your ready-to-import `curl` command using that PAT. Open **[cron-job.org](https://cron-job.org)** → **Create cronjob** → **Import from cURL**, paste it, set the daily schedule to **`23:55` (`Asia/Kathmandu`)** (or `10 18 * * *` `UTC`), and click **Create**.

---

## Manual / Browser-Only Alternative
If you prefer not to run Python locally:
1. Fork this repository and click **Enable workflows** under the **Actions** tab.
2. Go to **Settings → Secrets and variables → Actions → New repository secret**, create `NCELL_SESSION`, and paste the JSON from `~/.config/ncell-cli/session.json` (`%APPDATA%\ncell-cli\session.json` on Windows).
3. Under **Actions → Midnight subscribe → Run workflow**, run once with `immediate=true` and `dry_run=true`.
4. On **[cron-job.org](https://cron-job.org)** → **Create cronjob** → **Import from cURL**, paste:
   ```sh
   curl -X POST "https://api.github.com/repos/<YOUR_USERNAME>/ncell-cli/actions/workflows/midnight-subscribe.yml/dispatches" \
     -H "Accept: application/vnd.github+json" \
     -H "Authorization: Bearer <YOUR_FINE_GRAINED_PAT>" \
     -H "X-GitHub-Api-Version: 2022-11-28" \
     -H "User-Agent: ncell-midnight-trigger" \
     -H "Content-Type: application/json" \
     -d '{"ref":"main"}'
   ```
   Set the daily schedule to **`23:55` (`Asia/Kathmandu`)** or `10 18 * * *` (`UTC`).

---

## How Accuracy & Retries Work
- **Wakes 5 minutes early (`23:55` NPT)** to absorb GitHub runner VM boot time before midnight.
- **Encrypted rotated session**: Stores the refreshed single-use `refresh_token` in GitHub Actions Cache (`.ncell-state/session.enc`), AES-256-CBC encrypted using `sha256(NCELL_SESSION)`.
- **RTT-compensated dispatch**: Pre-warms a `TCP_NODELAY` TLS socket, measures warm `HEAD /` RTT probes to `sca.ncell.com.np`, and fires `POST /v1.0/billingmgt/product/subscribe` at `00:00:01.025 +05:45 - (min_rtt / 2)`.
- **Automatic retry**: If the plan isn't unlocked at rollover or Ncell rejects the initial attempt, retries up to **10 times** (`2.5s` apart with fresh `requestId`s and pre-warmed TLS sockets) until subscribed.
