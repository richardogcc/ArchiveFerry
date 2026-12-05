# TrueNAS Guide (Filesystem / Docker — Hardware Validation Pending)

**Status:** Filesystem SMB/NFS mount and Linux Docker CLI/Web workflows are implemented; physical TrueNAS SCALE/CORE hardware validation remains pending.

## Preparation & Execution

1. Create dedicated ZFS datasets for `Imports` (read-only mount) and `ArchiveFerry` destination. Consider taking a ZFS snapshot before major incremental runs (snapshots complement, but do not replace, an independent off-box backup).
2. Share the destination dataset via SMB or NFS with a non-root user. Mount it on your workstation while keeping SQLite job state on local disk:
   ```sh
   archiveferry plan --job "$HOME/ArchiveFerry-jobs/truenas-01" --destination /mnt/truenas/ArchiveFerry --account family ~/Downloads/takeout-*.zip
   archiveferry migrate --job "$HOME/ArchiveFerry-jobs/truenas-01"
   archiveferry verify --job "$HOME/ArchiveFerry-jobs/truenas-01"
   ```
3. On TrueNAS SCALE, you can also run ArchiveFerry CLI or Web via Compose as documented in [Docker Guide](docker.md).
