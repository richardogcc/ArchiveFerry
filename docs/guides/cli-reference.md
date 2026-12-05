# CLI Reference

Every command emits structured JSON, JSON Lines, CSV, Markdown, HTML, or SHA-256 manifests to `stdout` and human-readable progress or diagnostics to `stderr`.

## Exit Codes

| Code | Meaning |
|---:|---|
| `0` | Success |
| `1` | Runtime or I/O error |
| `2` | Invalid CLI arguments |
| `3` | Verification, SHA-256, or EXIF readback failure |
| `4` | Lock contention, mount identity change, conflict, or stale source |
| `130` | Cooperative cancellation |

## Commands

- `archiveferry [--config FILE] plan|scan --job JOB --destination DIR [--source auto|google-takeout|local|apple-photos] [--account ALIAS] [--consolidate-exact] [--template year-month|year-month-day|original-path] [--quarantine-errors] [--previous-job OLD_JOB] INPUT...`
- `archiveferry migrate|resume --job JOB [--profile eco|balanced|performance] [--continue-on-error] [--max-bandwidth-mbps N] [--progress]`
- `archiveferry verify --job JOB [--workers 1..8]`
- `archiveferry status --job JOB`
- `archiveferry report --job JOB [--format jsonl|sha256|csv|markdown|html] [--redact]`
- `archiveferry catalog --job JOB [--skip-verify]`
- `archiveferry conflicts --job JOB`
- `archiveferry resolve --job JOB (--sidecar ID --media ID | --interactive)`
- `archiveferry restore-date --job JOB --media ID`
- `archiveferry restore-batch --job JOB [--media ID...] [--overwrite-existing]`
- `archiveferry export-xmp --job JOB --media ID`
- `archiveferry export-albums --job JOB [--mode manifests|hardlinks|copies]`
- `archiveferry inspect --job JOB [--media ID]`
- `archiveferry dedup --job JOB [--perceptual] [--max-distance 6]`
- `archiveferry diff --previous-job OLD_JOB --job NEW_JOB`
- `archiveferry push-immich --job JOB --url URL [--create-albums]` (uses `ARCHIVEFERRY_IMMICH_API_KEY`)
- `archiveferry push-sftp --job JOB --host USER@HOST [--port 22] --remote-dir DIR`
- `archiveferry audit --job JOB`
- `archiveferry completions bash|zsh|fish|powershell`
- `archiveferry check-update`
- `archiveferry doctor`
