# Midnight Subscribe Automation

Auto-subscribe to Ncell plan `1225` (or any custom `--plan <ID>`) at **`00:00:01` Kathmandu time (`+05:45`)** using GitHub Actions + `cron-job.org` — **zero credit card, zero server, and no `ncell` CLI install required**.

## Setup (Under 1 Minute)

**Requirements:** Python 3 and [`gh` CLI](https://cli.github.com/).

### 1. Fork the repository
Click **Fork** on GitHub (or let `setup.py` fork it for you), then open your fork's **Actions** tab and click **I understand my workflows, go ahead and enable them**.

### 2. Run `setup.py`
```sh
curl -fsSL https://raw.githubusercontent.com/rohityadav-sas/ncell-cli/main/automation/setup.py | python3
```
*(Or run `python3 automation/setup.py` inside a local clone; pass `--plan <ID>` to pick a plan other than `1225`.)*

### 3. Follow the guided prompts to finish
`setup.py` walks you through everything interactively:
1. Detects or forks `ncell-cli` and verifies GitHub Actions is enabled.
2. Creates a dedicated Ncell SMS OTP login in Python (keeping any local `ncell` CLI session separate) and stores it in **1 GitHub secret** (`NCELL_SESSION`).
3. Triggers and streams a live `dry_run=true` verification run on GitHub Actions.
4. Prompts for your GitHub Fine-Grained PAT (`Actions: Read and write` scoped only to your fork) and prints a **ready-to-paste `curl` command**.
5. On **[cron-job.org](https://cron-job.org)** → **Create cronjob** → **Import from cURL**, paste that `curl` command, set daily schedule to **`23:55` (`Asia/Kathmandu`)** (or `10 18 * * *` `UTC`), and save.

---

## Manual / Browser-Only Alternative
If you prefer not to install `gh` CLI:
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
