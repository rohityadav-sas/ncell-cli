# Midnight Subscribe & Daily Game Automation

Auto-subscribe to Ncell plan `1225` (`FREE 100MB_NcellApp`) starting at **`00:00:01` Kathmandu time (`+05:45`)** using GitHub Actions + `cron-job.org`, then automatically run [`automation/game.ncell`](game.ncell).

## How it works

1. **Rolling `+1s` schedule** — Starts at `00:00:01` NPT. After each successful subscription, saves Ncell's `serverTimestamp` in the encrypted state and targets `last_success + 24h + 1s` on the next day (auto-resets to `00:00:01` if a day was missed).
2. **`121s × 10` duplicate/already-subscribed retries** — If Ncell responds with `PSU2003` (*already subscribed*) or `BIL2006` (*duplicate subscription request*), waits `121s` between retries (up to `10` retries), proactively refreshing the access token before it expires.
3. **Post-subscribe daily game run** — Once the 100MB subscription succeeds, installs the latest prebuilt `ncell` CLI and runs `automation/game.ncell` (check-in, daily link tasks, Ncell Runner with all tokens, milestone tasks, status, and weekly ranks), then syncs any rotated tokens back into the encrypted state.

## Setup

### 1. Fork the repository
Fork [`rohityadav-sas/ncell-cli`](https://github.com/rohityadav-sas/ncell-cli), then open your fork's **Actions** tab and click **I understand my workflows, go ahead and enable them** if exists.

### 2. Run `setup.py`
Clone your fork and run the setup script with Python:
```sh
git clone https://github.com/<YOUR_USERNAME>/ncell-cli
cd ncell-cli
python automation/setup.py
```
