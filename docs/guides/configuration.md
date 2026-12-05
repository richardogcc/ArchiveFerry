# Configuration Guide

ArchiveFerry accepts an optional TOML configuration file via the global `--config PATH` flag to provide repeatable defaults for `plan`, `migrate`, and `verify`. Explicit CLI flags always override config-file values.

## Example `archiveferry.toml`

```toml
# ArchiveFerry migration profile
[migration]
account = "family"
destination = "/Volumes/UGREEN/ArchiveFerry"
template = "year-month"       # year-month | year-month-day | original-path
profile = "balanced"          # eco | balanced | performance
consolidate_exact = false
quarantine_errors = false
continue_on_error = false
workers = 2                   # 1..8 parallel verification workers
max_bandwidth_mbps = 80       # optional throttle in MB/s
```

## Usage

```sh
archiveferry --config ./archiveferry.toml plan --job "$HOME/ArchiveFerry-jobs/nas-01" ~/Downloads/takeout-*.zip
archiveferry --config ./archiveferry.toml migrate --job "$HOME/ArchiveFerry-jobs/nas-01" --progress
archiveferry --config ./archiveferry.toml verify --job "$HOME/ArchiveFerry-jobs/nas-01"
```

## Environment Variables (Secrets)

Never put credentials or API tokens inside `archiveferry.toml` or CLI arguments:

- `ARCHIVEFERRY_IMMICH_API_KEY`: API key for `archiveferry push-immich`.
- `ARCHIVEFERRY_WEB_TOKEN`: Bearer token (>= 16 chars) for `archiveferry-server`.
