# Testing Strategy

ArchiveFerry separates fast unit checks, deterministic black-box end-to-end tests, container/SMB integration checks, and storage benchmarks. All fixtures are synthetic and legally redistributable; never commit personal photographs or real reports.

## Test Suites

1. **Rust unit tests (`cargo test --workspace --locked`):** 26 unit tests covering path confinement, traversal rejection, TAR PAX `size`/xattrs/global headers, album vs sidecar disambiguation, Unicode NFC/Hangul folding, indexed Takeout reconciliation, JPEG baseline/progressive/ICC parsing, persistent ExifTool worker, CSV formula-injection neutralization, HTML/XML escaping, TOML config parsing, perceptual dHash LSH, Apple Photos read-only adapter, SFTP argument validation, and Axum token/CSRF/path confinement.
2. **Black-box E2E tests (`python3 tests/end_to_end.py`):** 28 synthetic end-to-end tests covering multipart ZIP/TGZ, exact deduplication with divergent metadata/albums, truncated/numbered/NFD Takeout matching, quarantine mode, real `SIGKILL` interruption recovery, exclusive SMB partial recovery, lock conflicts, mount replacement, persistent ExifTool `restore-batch`, Motion Photo preservation + `export-xmp`, `export-albums`, `inspect`, `dedup`, incremental `diff`, CSV/HTML/Markdown/`--redact` reports, TOML config, parallel `verify`, exit codes, and local HTTP `push-immich`.
3. **Docker & SMB integration:** `sh tests/docker-smoke.sh`, `sh tests/docker-recovery.sh`, and `sh tests/smb/macos.sh` (macOS SMB client against containerized Samba with server-side SHA-256 verification).
