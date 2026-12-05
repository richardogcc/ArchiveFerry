# Synology NAS Guide (Filesystem / Docker — Hardware Validation Pending)

**Status:** Filesystem SMB/NFS mount and Linux Docker CLI/Web workflows are implemented; physical Synology DSM hardware validation remains pending.

## Method A: Mounted SMB Share from macOS / Linux

1. In DSM Control Panel → File Services → SMB, enable SMB3 and grant a dedicated non-admin user read/write permission to a shared folder (e.g., `/volume1/photos/ArchiveFerry`).
2. Mount the share from your computer, keep the SQLite job directory strictly on local disk, and run:
   ```sh
   archiveferry plan --job "$HOME/ArchiveFerry-jobs/synology-01" --destination /Volumes/photos/ArchiveFerry --account family ~/Downloads/takeout-*.zip
   archiveferry migrate --job "$HOME/ArchiveFerry-jobs/synology-01" --profile balanced
   archiveferry verify --job "$HOME/ArchiveFerry-jobs/synology-01"
   ```
3. Configure Synology Photos to index **only** the `Library/` subfolder. Keep `Evidence/`, `Derivatives/`, `Sidecars/`, `Albums/`, and `Quarantine/` outside photo indexing.

## Method B: Docker Compose (Container Manager)

Follow [Docker Guide](docker.md) using non-root `AF_UID` / `AF_GID` matching your Synology user and keeping `/state` on a local NAS volume. Never manipulate Synology Photos internal PostgreSQL databases.
