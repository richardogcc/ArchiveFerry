# Changelog

## Unreleased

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
