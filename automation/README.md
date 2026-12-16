# Midnight Subscribe Automation (Plug & Play)

## One-Command Zero-Install Setup

Anyone (even without cloning this repo or installing `ncell`) only needs Python 3 and [`gh` CLI](https://cli.github.com/):

```sh
curl -fsSL https://raw.githubusercontent.com/rohityadav-sas/ncell-cli/main/automation/setup.py | python3
```
*(Or run `python3 automation/setup.py` if you already cloned the repo; pass `--plan <ID>` to change from default `1225`.)*

What `setup.py` automates for you:
1. Logs in to `gh` if needed, detects or forks `rohityadav-sas/ncell-cli`, and enables Actions on the fork.
2. Creates a **dedicated Ncell cloud session via SMS OTP** directly in Python (or optionally reuses local `session.json` if one already exists) so your local CLI stays signed in.
3. Saves the single encrypted-seed secret `NCELL_SESSION` on your repo, triggers and watches a live `dry_run=true` verification run, and prints the ready-to-paste `cron-job.org` daily `23:55 NPT` (`18:10 UTC`) webhook config.

---

## Manual / Browser-Only Alternative
If you prefer not to use `gh` CLI:
1. Fork this repository on GitHub and click **Enable workflows** under the **Actions** tab.
2. Add one repository secret under **Settings → Secrets and variables → Actions → New repository secret**:
   - Name: `NCELL_SESSION`
   - Value: contents of `~/.config/ncell-cli/session.json` (or `%APPDATA%\ncell-cli\session.json` on Windows)
3. Run **Actions → Midnight subscribe → Run workflow** with `immediate=true` and `dry_run=true` to verify token refresh, encrypted cache persistence, and RTT calibration.
4. Create a daily trigger at **`10 18 * * *` (UTC)** (`23:55 Asia/Kathmandu`) on [cron-job.org](https://cron-job.org):
   - Method: `POST`
   - URL: `https://api.github.com/repos/<YOUR_USERNAME>/ncell-cli/actions/workflows/midnight-subscribe.yml/dispatches`
   - Headers: `Accept: application/vnd.github+json`, `Authorization: Bearer <FINE_GRAINED_PAT>`, `X-GitHub-Api-Version: 2022-11-28`
   - Body: `{"ref":"main"}`
   *(Create the fine-grained PAT with `Actions: Read and write` scoped only to your forked repo.)*

---
