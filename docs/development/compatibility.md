# Capability and Validation Matrix

| Component or capability | Status | Evidence / boundary |
|---|---|---|
| Local macOS ARM64 CLI (plan, migrate, resume, parallel verify, reports, albums, dedup, incremental) | supported | 26 Rust unit tests + 28 black-box E2E tests, extracted packages, standalone SHA-256 verification |
| Linux ARM64 / AMD64 CLI | supported | Extracted Linux packages and container checks in Docker Desktop (AMD64 under emulation) |
| Stored and Deflate ZIP / gzip TAR (incl. PAX `size`, xattrs, global headers) | supported | Unit + E2E tests covering CRC, truncation, duplicates, PAX attributes, traversal, and quarantine mode |
| Indexed Google Takeout reconciliation (exact, Unicode NFC/NFD, truncated `.supplemental-meta*`, numbered `(1)`, modern album `metadata.json`) | supported | Rust unit + E2E tests; ambiguous/conflicting sidecars never auto-applied |
| Persistent ExifTool batch restoration (`restore-batch`), JPEG `restore-date`, and `export-xmp` | supported / experimental | Verified with ExifTool 13.55 on baseline/progressive/ICC JPEGs, GPS, description, favorites, and XMP fallback for RAW/Motion Photos |
| Live Photo pairing, Motion Photo trailer detection, and optional `ffprobe` stream inspection (`inspect`) | supported | Unit + E2E verified; binary-only verification explicitly distinguished when `ffprobe` is absent |
| Source or destination on mounted SMB/NFS | experimental | macOS SMB client to containerized Samba passed copy, resume, EXIF derivative, and server-side SHA-256 checks; physical UGREEN/Synology/QNAP/TrueNAS hardware & NFS validation pending |
| Docker CLI & Web (`archiveferry-server` + `apps/web`) | experimental | Multi-stage non-root `Dockerfile`, `HEALTHCHECK`, token auth + CSRF + `--allow-root` confinement tested in Rust unit tests + Vite production build |
| Desktop App (`apps/desktop`, Tauri v2 sharing `apps/web`) | experimental | Compiled and verified with `clippy -D warnings` on macOS ARM64; Windows/Linux installers require native host signing & testing |
| Apple Photos read-only source (`--source apple-photos`) | supported | Unit + E2E verified reading `.photoslibrary/originals/` strictly read-only without touching `Photos.sqlite` |
| Immich REST API destination (`push-immich`) | experimental | E2E verified against local HTTP server (`/api/server/ping`, `/api/assets`, `/api/albums`, stdin API key); live Immich instance validation pending |
| SFTP destination (`push-sftp`) | experimental | Batch key-only OpenSSH transport with argument hardening; live remote SFTP server validation pending |
| Windows native migration | experimental (unvalidated on hardware) | Native `GetFileInformationByHandle` identity & Windows reserved-name guards implemented; requires native Windows build & test run |
| macOS Intel (`x86_64`) | planned | Requires Intel macOS hardware validation |
| Native UGREEN/Synology/QNAP album APIs | not supported | No official public album API verified; dedicated `Albums/` JSON manifests and optional folders/hardlinks provided instead |
