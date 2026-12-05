# 0002. Modular Engine Contracts, Indexed Takeout Reconciliation, and Batched Checkpoints

Accepted 2026-12-05.

## Context

The initial `0.1.0-alpha.3` CLI validated byte-preserving copy, mount identity checks, and macOS SMB exclusive publication, but revealed four structural limits during technical audit:

1. Core modules had no trait boundaries separating source, destination, metadata, inspection, verification, and audit responsibilities.
2. SQL-only exact sidecar matching missed real Google Takeout patterns: modern album `metadata.json` without `albumData`, macOS APFS NFD vs Takeout NFC Unicode differences, truncated `.supplemental-metadata.json` names, and numbered collision swaps (`IMG(1).jpg` vs `IMG.jpg(1).json`).
3. Per-file directory `F_FULLFSYNC` and single-row SQLite commits caused 10,000 tiny files (10 MiB) to take 114.6 s on local NVMe, while `resume` re-decompressed and re-hashed already-verified ZIP entries.
4. `paths::inside` opened ancestor directories up to `/` via `same_file::is_same_file`, failing with `EPERM`/`EACCES` on traverse-only (`0711`) or sandboxed directories.

## Decision

1. Introduce explicit internal traits in `archiveferry-core::contracts` (`SourceAdapter`, `DestinationAdapter`, `MetadataProvider`, `MetadataReconciler`, `MediaInspector`, `IntegrityVerifier`, `AuditLogger`) implemented directly by the active engine types without creating premature empty crates.
2. Replace `reconcile.sql` with an indexed, deterministic multi-tier Rust reconciler (`reconcile.rs`) strictly scoped to one account and same-directory candidates, keeping a global conflict guard so any multi-claim media downgrades all claimants to `ambiguous`.
3. Use `source::visit_lazy` so `resume` skips opening/decompressing already-verified files whose destination regular file still matches planned length, while keeping full preflight checks for fresh migrations and full cryptographic reread in `verify`.
4. Batch SQLite `verified` commits and deduplicate dirty parent directory `fsync`s according to `ExecutionProfile` (`eco`, `balanced`, `performance`). No row is committed as `verified` until both its file data and its parent directory have been synced.
5. Expand `jpeg::exif_segment` to accept progressive (`SOF2`) and `ICC_PROFILE` JPEGs while preserving the bit-exact original-byte reconstruction proof, and add normalized `export-xmp` sidecars for formats where embedded writing is unsafe.

## Consequences

- Preserves 100% backward compatibility with SQLite schemas 1–3 and all existing CLI workflows.
- Dramatically reduces per-file flush overhead and resume I/O without weakening crash recovery or integrity guarantees.
- Prepares clean extension points for future adapters (SFTP, Immich, Windows destination identity, Web/Tauri frontends) without coupling core logic to Google JSON or POSIX-only assumptions.
