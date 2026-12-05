# Disaster Recovery Guide

**Goal:** Recover safely from power loss, network/NAS disconnects, full disks, corrupted destination files, or SQLite upgrades.

## Scenarios

1. **Process crash or power loss mid-migration:**
   - Reconnect original inputs and the exact same destination mount.
   - Run `archiveferry resume --job JOB`. Already-verified entries are checked quickly without re-decompressing ZIP archives; files published right before the checkpoint are verified by SHA-256 and marked `verified` without rewriting.
   - Inspect and remove any orphaned hidden `.archiveferry-*.partial` files only after `verify` succeeds.
2. **Destination ran out of free space:**
   - Free space on the same destination volume (or move unrelated files out).
   - Run `archiveferry resume --job JOB` followed by `archiveferry verify --job JOB`.
3. **NAS mount identity changed (disconnected/remounted on different device):**
   - ArchiveFerry aborts immediately with exit code `4` (`destination identity changed`) to prevent writing into an unmounted local folder.
   - Remount the original share, verify with `mount`, and rerun `resume`. If the NAS volume was replaced, create a fresh `plan` after confirming destination contents.
4. **Schema v3 rollback:**
   - Before enabling schema v3 (`restore-date`, `export-xmp`, `restore-batch`), ArchiveFerry writes an integrity-checked `before-v3-*.sqlite` backup inside the job directory.
   - To roll back, stop all operations, copy that backup to a new private job directory as `inventory.sqlite`, copy `job.lock`, and preserve `Derivatives/`/`Sidecars/` separately for reconciliation.
5. **Independent 3-2-1 backup:**
   - RAID is availability, not backup. Keep the original Takeout archives and at least one separate verified copy plus `SHA256SUMS` before deleting anything in Google Photos.
