# Incremental Migrations Guide

**Goal:** Migrate a newer export for the same account without duplicating previously verified files or losing track of moved, modified, or source-disappeared entries.

## Procedure

1. Keep your previous verified job directory (e.g. `job-2025`).
2. Plan the new export with `--previous-job`:
   ```sh
   archiveferry plan \
     --job "$HOME/ArchiveFerry-jobs/job-2026" \
     --destination /Volumes/UGREEN/ArchiveFerry \
     --account family \
     --previous-job "$HOME/ArchiveFerry-jobs/job-2025" \
     "$HOME"/Downloads/takeout-2026-*.zip
   ```
3. Inspect the exact delta between exports:
   ```sh
   archiveferry diff \
     --previous-job "$HOME/ArchiveFerry-jobs/job-2025" \
     --job "$HOME/ArchiveFerry-jobs/job-2026"
   ```
   Classifications: `unchanged`, `moved_or_renamed`, `modified`, `new`, and `disappeared_from_source`.
4. Run `archiveferry migrate` and `archiveferry verify` on `job-2026`.

## Safety Guarantees

- **Zero automatic deletions:** Entries that disappeared from the newer export are reported under `disappeared_from_source` with `destination_action: "retained-never-auto-deleted"`.
- Unchanged and moved files reuse verified destination paths while keeping their new logical rows, album references, and sidecar provenance.
