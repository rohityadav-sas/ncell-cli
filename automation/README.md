# Midnight Subscribe Automation

Auto-subscribe to Ncell plan `1225` (`FREE 100MB_NcellApp`) at **`00:00:01` Kathmandu time (`+05:45`)** using GitHub Actions + `cron-job.org`.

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
