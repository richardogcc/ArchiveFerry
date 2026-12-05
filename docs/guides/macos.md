# macOS Guide

**Supported & Validated:** macOS Apple Silicon (`aarch64-apple-darwin`). Intel (`x86_64-apple-darwin`) remains planned/untested on hardware.

## Installation

1. **From source (recommended if local policy requires signed binaries):**
   ```sh
   git clone https://github.com/richardogcc/ArchiveFerry.git
   cd ArchiveFerry
   cargo install --locked --path crates/archiveferry-cli
   ```
2. **From GitHub Releases tarball:** Download the `.tar.gz` and `.sha256` assets from GitHub Releases and verify checksums before extracting:
   ```sh
   shasum -a 256 -c archiveferry-0.1.0-alpha.3-aarch64-apple-darwin.sha256
   ```
   Release archives are currently unsigned (no Apple Developer notarization certificate). Do not disable Gatekeeper globally; build from the audited source tag if local policy requires signed executables.
3. Optional tools via Homebrew: `brew install exiftool ffmpeg`.

## macOS Specifics

- **APFS Unicode NFD:** macOS often stores accented filenames in NFD while Google Takeout JSON titles use NFC. ArchiveFerry's `exact-unicode` reconciler normalizes Latin-1/Extended-A and Hangul automatically.
- **SMB Shares:** Keep SQLite job directories on local macOS SSD (never on `/Volumes/...`). ArchiveFerry automatically handles macOS SMB `EISDIR` on directory locks, `ENOTSUP` on `F_FULLFSYNC`, and exclusive-copy publication when atomic no-clobber rename is unsupported.
- **Apple Photos:** Use `archiveferry plan --source apple-photos ... ~/Pictures/Photos\ Library.photoslibrary` to scan `originals/` strictly read-only without opening `Photos.sqlite`.
