# Getting Started

**Goal:** Install ArchiveFerry, check optional tools, plan a dry run, migrate a media export, and independently verify every file.

## Requirements

- Rust `1.96.0` (pinned in `rust-toolchain.toml`) if building from source, or a verified release tarball from GitHub Releases.
- Optional tools on `PATH`: `exiftool` (12.x+ for embedded metadata restoration), `ffprobe` (stream inspection), `ffmpeg` (optional perceptual deduplication), `sftp` / `curl` (remote adapters).
- Three disjoint directories: read-only source export, dedicated destination directory, and private local state parent (never place SQLite on SMB/NFS).

## Steps

1. Verify environment and optional tools:
   ```sh
   archiveferry doctor
   ```
2. Create a private local state folder and a dedicated destination folder:
   ```sh
   mkdir -p "$HOME/ArchiveFerry-jobs" "$HOME/Pictures/Ferry"
   ```
3. Run a dry-run plan (does not touch destination or source):
   ```sh
   archiveferry plan --job "$HOME/ArchiveFerry-jobs/first" \
     --destination "$HOME/Pictures/Ferry" \
     --account family \
     "$HOME"/Downloads/takeout-*.zip
   ```
4. Inspect inventory, space sufficiency, and unresolved sidecars:
   ```sh
   archiveferry status --job "$HOME/ArchiveFerry-jobs/first"
   archiveferry conflicts --job "$HOME/ArchiveFerry-jobs/first"
   ```
5. Execute migration and independent destination verification:
   ```sh
   archiveferry migrate --job "$HOME/ArchiveFerry-jobs/first" --progress
   archiveferry verify --job "$HOME/ArchiveFerry-jobs/first" --workers 2
   ```
6. Export an interoperable SHA-256 manifest and verify with system tools:
   ```sh
   archiveferry report --job "$HOME/ArchiveFerry-jobs/first" --format sha256 > "$HOME/ArchiveFerry-jobs/first/SHA256SUMS"
   (cd "$HOME/Pictures/Ferry" && shasum -a 256 -c "$HOME/ArchiveFerry-jobs/first/SHA256SUMS")
   ```

## Recovery

- If interrupted, restore the original inputs and mount and run `archiveferry resume --job "$HOME/ArchiveFerry-jobs/first"`.
- Keep the original Takeout archives and a separate verified backup before making deletion decisions.
