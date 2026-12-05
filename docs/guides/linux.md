# Linux Guide

**Validated:** Linux `aarch64-unknown-linux-gnu` and `x86_64-unknown-linux-gnu` (tested in Docker Desktop; `x86_64` under emulation).

## Installation

1. **From GitHub Releases:** Download the matching Linux tarball and `.sha256` file, verify with `sha256sum -c`, and copy `archiveferry` to `~/.local/bin/` or `/usr/local/bin/`.
2. **From source:**
   ```sh
   git clone https://github.com/richardogcc/ArchiveFerry.git
   cd ArchiveFerry
   cargo install --locked --path crates/archiveferry-cli
   ```
3. Optional metadata and stream tools: install `libimage-exiftool-perl` (ExifTool 12.x+) and `ffmpeg` via your distribution package manager.

## Permissions and Mounts

- Keep SQLite job state on local ext4/XFS/Btrfs storage, not on CIFS/NFS mounts.
- ArchiveFerry supports traverse-only (`0711`) parent directories (e.g. `/home` or NAS user roots) without requiring read permissions on upper ancestors.
