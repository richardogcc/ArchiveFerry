# Changelog

## Unreleased

### Added

- Internal modular engine contracts (`SourceAdapter`, `DestinationAdapter`, `MetadataProvider`, `MetadataReconciler`, `MediaInspector`, `IntegrityVerifier`, `AuditLogger`) and bounded optional `ffprobe` media inspection (`inspect.rs`).
- Indexed Google Takeout sidecar reconciliation supporting macOS NFD/NFC Unicode normalization, truncated `.supplemental-metadata` suffixes, numbered collision swaps (`IMG(1).jpg` ↔ `IMG.jpg(1).json`), and 46-char filename truncation without auto-applying ambiguities.
- Configurable library organization templates (`plan --template year-month|year-month-day|original-path`) with clean original filename preservation and deterministic case-insensitive collision suffixing.
- Normalized XMP sidecar export (`archiveferry export-xmp`) for verified media where embedded writes are unsafe (including RAW, HEIC, Motion Photos, and videos).
- CSV (with formula-injection escaping), Markdown, and offline standalone HTML report formats, plus `--redact` privacy anonymization and destination free-space reporting in `status`.
- Checkpoint/sync batching profiles (`migrate --profile eco|balanced|performance`), lazy ZIP/file skipping for already-verified entries on `resume`, and `catalog --skip-verify`.
- 16 Rust unit tests across core modules, expanded security model documentation, ADR 0002, and `docs/development/AI_CONTEXT.md`.
- Quarantine mode (`plan --quarantine-errors`, `Quarantine/quarantine-*.jsonl`), persistent ExifTool `-stay_open` batch restoration (`restore-batch`), Live/Motion Photo + `ffprobe` inspection (`inspect`), `export-albums`, perceptual `dedup`, and incremental `plan --previous-job` + `diff`.
- Parallel verification (`verify --workers`), bandwidth pacing, cooperative cancellation, Windows native `GetFileInformationByHandle` destination identity, TOML `--config`, shell completions, `conflicts`, `resolve --interactive`, `check-update`, and documented exit codes.
- Pluggable adapters for read-only Apple Photos (`--source apple-photos`), Immich REST API (`push-immich`), and OpenSSH SFTP (`push-sftp`).
- Authenticated local Axum web server (`archiveferry-server`), shared bilingual EN/ES light/dark React+TypeScript UI (`apps/web`), Tauri v2 desktop application (`apps/desktop`), Web Docker target with `HEALTHCHECK`, and complete 29-file documentation set.

### Fixed

- Fixed `paths::inside` failing with `Operation not permitted` / `Permission denied` on traverse-only (`0711`) or sandboxed ancestor directories by avoiding `File::open` on arbitrary ancestors.
- Fixed modern Google Takeout album `metadata.json` detection (without `albumData`) so albums containing `geoData` are never misclassified as orphan photo sidecars.
- Fixed TAR/TGZ handling to accept PAX `"size"` (> 8 GiB files), `"hdrcharset"`, `LIBARCHIVE.xattr.*`, `SCHILY.xattr.*`, and PAX global headers, and normalized internal `./`/`//` archive paths.
- Expanded `restore-date` to support ExifTool 12.x+ and progressive (`SOF2`) / `ICC_PROFILE` JPEGs while retaining bit-exact original-byte reconstruction verification.
- Included `partial_copies` in `schema.sql` and closed SQLite connections cleanly in `tests/end_to_end.py`.

## [0.1.0-alpha.3] - 2026-12-05

### Fixed

- Support macOS SMB shares with regular-file locking, audited POSIX fsync and no-replace exclusive publication. Resume checks the recorded file identity and existing byte prefix before appending.
- Emit grammar-compliant SPDX identifiers and translate legacy Cargo license alternatives into SPDX expressions. Validate all platform SBOMs before publishing.

### Added

- Reproducible GPTH Neo comparison and Docker out-of-space recovery checks.

## [0.1.0-alpha.2] - 2026-12-05

### Added

- Opt-in JPEG capture-date restoration in separate verified derivatives, a schema backup before enabling derivative tracking, extended SHA-256 manifests and JSON Lines audit events.
- Black-box regressions for a killed migration process, exclusive locking, archive CRC, EXIF readback and Motion Photo trailer preservation.

### Fixed

- Resume a draft release using its GitHub database ID when the public tag endpoint does not expose drafts.

## [0.1.0-alpha.1] - 2026-12-05

### Added

- Local Rust CLI for persistent planning, copying, recovery, independent verification and reporting.
- Direct directory, ZIP and TGZ readers, exact sidecar association across parts, provenance-preserving output and local Docker builds.
- Initial preservation design, bilingual getting-started instructions and upstream research.
- Verified logical catalog, optional content-addressed copies, manual sidecar resolution and selected content signatures.
- Host-specific archives with SPDX inventory, third-party notices, platform manifest, SHA-256 files and local release verification.
