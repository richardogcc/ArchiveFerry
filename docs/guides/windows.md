# Windows Guide

**Status:** Windows native destination identity (`GetFileInformationByHandle` volume serial + file index) is implemented in `paths.rs`, and filename sanitization guards Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`) and case-insensitive collisions. Real Windows x86_64/ARM64 hardware execution and installer packaging remain pending validation.

## Building from Source on Windows

1. Install Rust `1.96.0` via `rustup` with the MSVC toolchain.
2. Build and verify:
   ```powershell
   git clone https://github.com/richardogcc/ArchiveFerry.git
   cd ArchiveFerry
   cargo build --release --locked -p archiveferry
   .\target\release\archiveferry.exe doctor
   ```
3. Optional tools: install ExifTool 12.x+ and FFmpeg/FFprobe and ensure they are on `PATH`.
4. Keep the `--job` SQLite state directory on a local NTFS drive, not on a mapped SMB drive (`Z:\`).
