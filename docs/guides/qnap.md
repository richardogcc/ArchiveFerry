# QNAP NAS Guide (Filesystem / Docker — Hardware Validation Pending)

**Status:** Filesystem SMB/NFS mount and Linux Docker CLI/Web workflows are implemented; physical QNAP QTS/QuTS hero hardware validation remains pending.

## Preparation & Execution

1. Enable SMB3 in QTS Control Panel → Network & File Services → Win/Mac/NFS and create a dedicated shared folder with least-privilege permissions.
2. Mount the share on your workstation and keep the SQLite job directory on local storage (never on SMB/NFS):
   ```sh
   archiveferry plan --job "$HOME/ArchiveFerry-jobs/qnap-01" --destination /Volumes/Media/ArchiveFerry --account family ~/Downloads/takeout-*.zip
   archiveferry migrate --job "$HOME/ArchiveFerry-jobs/qnap-01"
   archiveferry verify --job "$HOME/ArchiveFerry-jobs/qnap-01"
   ```
3. Configure QuMagie / Multimedia Console to index only `Library/`. Wait until `verify` succeeds before enabling indexing.
4. For Container Station deployment, follow [Docker Guide](docker.md) with non-root UID/GID and read-only `/imports`.
