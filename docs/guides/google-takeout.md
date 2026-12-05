# Google Takeout Guide

**Goal:** Export Google Photos cleanly and migrate multipart ZIP/TGZ archives or unpacked folders without losing original files, sidecars, or album relationships.

## Preparation

1. Open Google Takeout, deselect all products, and select only **Google Photos**.
2. Choose **Export once**, `.zip` or `.tgz`, and a split size your local disk can hold (e.g. 10 GB or 50 GB).
3. Download **every part** and verify against Google's download list. ArchiveFerry verifies every file inside the parts you supply, but cannot prove Google did not omit an unexported remote asset.

## Planning and Reconciliation

Pass all archive parts for one account together in one `plan` invocation:

```sh
archiveferry plan \
  --job "$HOME/ArchiveFerry-jobs/google-2026" \
  --destination /Volumes/UGREEN/ArchiveFerry \
  --account family \
  --template year-month \
  "$HOME"/Downloads/takeout-*.zip
```

### Supported Takeout Edge Cases

- Multipart ZIP (`STORE`/`DEFLATE`) and TGZ (`tar.gz`, including PAX `size` > 8 GiB, `hdrcharset`, xattrs, and global PAX headers) read directly without unpacking the full export.
- Modern album `metadata.json` (with `title`, `access`, `date`, `geoData`) and legacy `albumData` markers.
- Indexed deterministic sidecar reconciliation: exact matches, macOS NFD vs Takeout NFC Unicode matches (`exact-unicode`), truncated `.supplemental-meta*.json` suffixes, numbered collision swaps (`IMG_001(1).jpg` ↔ `IMG_001.jpg(1).json`), and 46-character Takeout truncation corroborated by JSON `title`.
- Ambiguous or conflicting sidecars are never applied silently; inspect with `archiveferry conflicts --job JOB` and resolve via `archiveferry resolve --job JOB --interactive`.
- Damaged exports: add `--quarantine-errors` during `plan` to isolate corrupt/symlinked entries in `Quarantine/` without aborting valid media.

## Albums and Metadata Restoration

```sh
archiveferry migrate --job "$HOME/ArchiveFerry-jobs/google-2026"
archiveferry export-albums --job "$HOME/ArchiveFerry-jobs/google-2026" --mode manifests
archiveferry restore-batch --job "$HOME/ArchiveFerry-jobs/google-2026"
archiveferry verify --job "$HOME/ArchiveFerry-jobs/google-2026"
```

Originals remain untouched in `Library/`; restored derivatives go to `Derivatives/` and RAW/Motion Photo sidecars go to `Sidecars/`.
