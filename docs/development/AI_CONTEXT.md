# ArchiveFerry — AI Engineering Context & Change Log

> **Purpose:** Machine- and human-readable architectural map and modification log so any AI assistant or maintainer can immediately understand the codebase, invariants, recent refactorings, and verification commands without reverse-engineering from scratch.

## 1. Repository Layout & Core Modules

Workspace crates (Rust 2024 edition, pinned toolchain `1.96.0` in `rust-toolchain.toml`, zero external dependencies added beyond `Cargo.lock`):

- `crates/archiveferry-core/src/contracts.rs`
  - Decoupled internal engine traits and capability structs: `SourceAdapter`, `DestinationAdapter`, `MetadataProvider`, `MetadataReconciler`, `MediaInspector`, `IntegrityVerifier`, `AuditLogger`.
- `crates/archiveferry-core/src/lib.rs`
  - Public orchestration API (`plan`, `plan_with_policy`, `plan_with_options`, `migrate`, `migrate_with_profile`, `verify`, `status`, `report`, `report_with_options`, `catalog`, `catalog_with_options`, `resolve`, `restore_date`, `export_xmp`, `audit`).
  - Wires `LocalSourceAdapter`, `GoogleTakeoutMetadataProvider`, `BuiltinMediaInspector`, and `TakeoutMetadataReconciler`.
- `crates/archiveferry-core/src/paths.rs`
  - Canonical path validation (`existing`), containment check (`inside`), mount-identity check (`identity` via Unix `dev:ino`), and safe destination path builder (`output` rejecting symlinks and traversal).
- `crates/archiveferry-core/src/source.rs`
  - Implements `LocalSourceAdapter` (`SourceAdapter`) for directories, ZIP (`STORE`/`DEFLATE`), and TGZ/TAR.GZ.
  - Exposes `visit_lazy` so callers skip `File::open` and ZIP `get_entry` decompression for already-verified entries during `resume`.
  - Enforces safety budgets (`MAX_ENTRIES`, `MAX_MEMBER`, `MAX_PART`, 1024x compression ratio cap, path traversal rejection, internal `./` and `//` normalization).
  - Supports TAR PAX local & global headers, PAX `"size"` (> 8 GiB files), `"hdrcharset"`, `"LIBARCHIVE.xattr.*"`, and `"SCHILY.xattr.*"`.
- `crates/archiveferry-core/src/metadata.rs`
  - Implements `GoogleTakeoutMetadataProvider` (`MetadataProvider`).
  - Classifies media extensions and magic-byte signatures (JPEG, PNG, GIF, TIFF, BMP, WebP, AVI, MKV/WebM, HEIC/HEIF/AVIF, CR3, MP4/MOV/3GP/M4V, RAF).
  - Detects both legacy (`albumData`) and modern Takeout album `metadata.json` files (`title` + `access`/`date`/`enrichments`, without `photoTakenTime`) so albums with `geoData` are never misclassified as photo sidecars.
  - Provides zero-dependency canonical Unicode NFC folding (`normalize_nfc`) for Latin-1 / Latin Extended-A combining sequences (macOS APFS NFD vs Takeout NFC) and algorithmic Hangul Jamo composition.
  - Provides `safe_filename` (preserves clean original filenames when unique; appends deterministic `--{key[..16]}` on collisions or Windows reserved device names) and `safe_relative_dir`.
- `crates/archiveferry-core/src/reconcile.rs`
  - Implements `TakeoutMetadataReconciler` (`MetadataReconciler`) and `assign_outputs` with `LayoutTemplate` (`YearMonth`, `YearMonthDay`, `OriginalPath`).
  - Indexed O(N) same-directory reconciler across 3 deterministic tiers: `exact`, `exact-unicode` (NFC), and `takeout-truncated` / `takeout-numbered` (truncated `.supplemental-metadata` prefixes, `IMG(1).jpg` <-> `IMG.jpg(1).json` swaps, 46-char Takeout truncation corroborated by `title`).
  - Conflict guard guarantees any media claimed by >1 sidecar across all tiers is downgraded to `ambiguous` and never auto-applied.
  - Case-insensitive collision detection across output buckets prevents silent clobbering on macOS/Windows/SMB.
- `crates/archiveferry-core/src/transfer.rs`
  - Implements `Target` (`DestinationAdapter`), `Sha256IntegrityVerifier` (`IntegrityVerifier`), and `SqliteAuditLogger` (`AuditLogger`).
  - Supports `ExecutionProfile` (`Eco`, `Balanced`, `Performance`) controlling SQLite checkpoint batching and deduplicated dirty-parent directory `fsync`s.
  - Uses `source::visit_lazy` on `resume` to skip re-decompressing/re-hashing already-`verified` entries whose destination regular file still matches its planned size.
  - Handles `EINVAL` / `ENOTSUP` on directory `fsync` with audited events while still enforcing file sync and SHA-256 verification.
- `crates/archiveferry-core/src/exclusive.rs`
  - Fallback exclusive-creation publication (`O_CREAT|O_EXCL` + `O_APPEND` with journaled `dev:ino` and byte-prefix verification) for SMB mounts rejecting atomic no-clobber rename.
- `crates/archiveferry-core/src/jpeg.rs` & `crates/archiveferry-core/src/restore.rs`
  - `jpeg::exif_segment` validates baseline (`SOF0`) and progressive (`SOF2`) JPEGs with JFIF, `ICC_PROFILE`, `Adobe` APP14, and comments while rejecting pre-existing EXIF, XMP, unknown APP markers, and trailing Motion Photo payloads.
  - `restore_date` accepts ExifTool 12.x+, verifies EXIF readback, and proves bit-for-bit that removing the added EXIF segment reproduces the exact original JPEG bytes.
  - `export_xmp` generates XML-escaped normalized XMP sidecars under `Sidecars/` for any verified photo or video (including RAW, HEIC, Motion Photos, and videos) and registers them in `restorations` (schema v3) for `verify` and `sha256` manifests.
- `crates/archiveferry-core/src/config.rs`
  - Zero-dependency TOML-subset loader (`AppConfig`) supporting account, destination, template, profile, consolidate/quarantine/continue flags, workers, and bandwidth limits.
- `crates/archiveferry-core/src/adapters/`
  - `apple_photos.rs`: read-only `ApplePhotosAdapter` resolving `.photoslibrary/originals/` or `Masters/` without ever touching `Photos.sqlite`.
  - `immich.rs`: `ImmichAdapter` and `push_job_to_immich` calling Immich's documented REST API (`/api/server/ping`, `/api/assets`, `/api/albums`) with `ARCHIVEFERRY_IMMICH_API_KEY` passed via stdin config (never CLI argv).
  - `sftp.rs`: `SftpTarget` using OpenSSH `sftp` batch mode (key-based auth only, `.partial` + rename, explicit capability disclosure).
- `crates/archiveferry-core/src/exiftool.rs`
  - Persistent `ExifToolSession` (`-stay_open True -@ -`, `-config ""`, UTF-8 filenames, 30 s per-command timeout, 512 KiB response cap, clean shutdown on `Drop`).
- `crates/archiveferry-core/src/albums.rs`
  - Dedicated `export_albums` (`manifests`, `hardlinks`, `copies`) writing `Albums/*.album.json` and `Albums/index-*.json` with explicit `"native_nas_album_created": false` and indexing warnings.
- `crates/archiveferry-core/src/dedup.rs`
  - Non-destructive `analyze_duplicates`: exact binary duplicate groups, metadata-divergent groups, multilingual `-edited`/`-editado` variant detection, and optional bounded 64-bit dHash perceptual similarity via 4×16-bit banded LSH (using bounded `ffmpeg` 9×8 grayscale extraction, review-only).
- `crates/archiveferry-core/src/incremental.rs`
  - Cross-job `diff_jobs` (unchanged, moved/renamed, modified, new, source-disappeared without auto-deletion) and `apply_previous_job_reuse` (`plan --previous-job`) to reuse verified destination outputs across incremental exports for the same account.
- `crates/archiveferry-core/src/inspect.rs`
  - Implements `BuiltinMediaInspector` (`MediaInspector`), Live Photo photo+video pairing, Motion Photo trailer offset detection, zero-byte detection, and bounded optional `ffprobe` stream inspection (`inspect_job`).
- `crates/archiveferry-core/src/reporting.rs`
  - Streams `jsonl`, `sha256`, `csv` (RFC 4180 + formula-injection neutralization), `markdown`, and offline self-contained `html` (HTML-escaped), with optional `--redact` privacy anonymization.
  - Adds `zero_byte_media`, `destination_available_bytes`, and `space_sufficient` to `status`.
- `crates/archiveferry-core/src/catalog.rs`
  - Exports logical media and album records with `catalog_with_options(job, out, skip_verify)` and records manual resolutions via `resolve`.
- `crates/archiveferry-core/src/schema.sql`
  - SQLite schema v2 (`job`, `parts`, `entries`, `partial_copies`, `events`); schema v3 adds `restorations` after an integrity-checked `VACUUM INTO` backup. Reader accepts schemas `1..=3`.
- `crates/archiveferry-server/src/main.rs`
  - Authenticated local Axum web server (`127.0.0.1:8787` default) enforcing constant-time bearer token (`ARCHIVEFERRY_WEB_TOKEN` or ephemeral CSPRNG startup token), CSRF header (`X-Requested-With: ArchiveFerry`), `--allow-root` path confinement, `/health`, `/api/defaults`, `/api/browse` (visual folder/file picker confined to allowed roots), and background cooperative cancellation over `archiveferry-core`.
- `apps/web/`
  - Shared React 19 + TypeScript + Vite beginner-friendly bilingual (`es`/`en`), light/dark frontend (`src/App.tsx`, `src/PathPicker.tsx`, `src/api.ts`, `src/i18n.ts`, `src/styles.css`): 5-step guided wizard with auto-generated local job paths, mounted NAS/drive detection with free space, native Finder pickers (Desktop) / confined visual browser (Web), expandable Google Takeout instructions, live progress bar with pause/resume, human-readable post-migration actions, automatic History tab, and optional Advanced tab. Automatically routes to Tauri IPC (`window.__TAURI_INTERNALS__`) in desktop mode or Axum REST API in web mode.
- `apps/desktop/src-tauri/`
  - Tauri v2 desktop application (excluded from root headless workspace so CLI/Docker builds stay WebKit-free) with `default = ["custom-protocol"]` enabled so `just desktop` / `cargo run --release` embeds and serves `apps/web/dist` directly without requiring an external Vite dev server (use `--no-default-features` for Vite HMR dev mode). Invokes `archiveferry-core` directly via async `#[tauri::command]` handlers (`cmd_defaults`, `cmd_pick_files`, `cmd_pick_folder`, `cmd_open_folder`, `cmd_list_jobs`, `cmd_plan`, `cmd_migrate` in background thread, `cmd_cancel`, `cmd_verify`, `cmd_conflicts`, `cmd_resolve`, `cmd_report`, `cmd_audit`, `cmd_dedup`, `cmd_export_albums`, `cmd_restore_batch`), and applies the ArchiveFerry brand icon at runtime (macOS Dock via `NSApplication::setApplicationIconImage`, window icon, and `icons/icon.icns` + PNG sizes). Launch directly via `just desktop`.
- `crates/archiveferry-cli/src/main.rs`
  - Clap CLI exposing `plan`/`scan` (`--consolidate-exact`, `--template`, `--source`, `--quarantine-errors`, `--previous-job`), `migrate`/`resume` (`--profile`, `--continue-on-error`, `--max-bandwidth-mbps`, `--progress`), `verify` (`--workers`), `status`, `report` (`--format`, `--redact`), `catalog` (`--skip-verify`), `conflicts`, `resolve` (`--interactive`), `restore-date`, `restore-batch`, `export-xmp`, `export-albums`, `inspect`, `dedup`, `diff`, `push-immich`, `push-sftp`, `audit`, `completions`, `check-update`, and `doctor`, with `--config` TOML defaults and exit codes `0/1/2/3/4/130`.

## 2. Non-Negotiable Invariants

1. **Source inputs are strictly read-only** — never modify, rename, or delete source files.
2. **Every logical record is preserved** — even with `--consolidate-exact`, each input entry retains its own row, provenance, album association, and sidecar evidence.
3. **Ambiguity fails closed** — `ambiguous`, `title-conflict`, and `orphan` sidecars are never auto-applied.
4. **No silent overwrite** — destination publication uses `persist_noclobber` or journaled exclusive creation; differing preexisting bytes always error.
5. **Mount identity verification** — Unix `dev:ino` of the destination root is checked before and during every write/verify operation.
6. **Crash-safe checkpointing** — SQLite marks an entry `verified` only after file bytes are synced, verified by SHA-256 readback, and its parent directory has been synced (when supported by the filesystem).
7. **No CI/CD** — `.github/` contains only issue/PR templates. All checks, tests, audits, packaging, and releases are local.
8. **Packaged Markdown link check** — `scripts/package.py` verifies that every relative markdown link in `docs/**/*.md` exists inside the release tarball; reference source files under `crates/` or `tests/` with backticks, not relative markdown links.

## 3. Summary of Audit Refactorings & Fixes Applied

1. **Fixed `paths::inside` permission bug** (`crates/archiveferry-core/src/paths.rs`): replaced `same_file::is_same_file` ancestor opening with canonical prefix check + `fs::metadata` `(dev, ino)` comparison resilient to traverse-only (`0711`) or sandboxed parent directories.
2. **Fixed TAR/TGZ real-world compatibility** (`crates/archiveferry-core/src/source.rs`): added PAX `"size"`, `"hdrcharset"`, `LIBARCHIVE.xattr.*`, `SCHILY.xattr.*`, global PAX headers, internal `./`/`//` path normalization, and lazy payload opening (`visit_lazy`).
3. **Fixed Google Takeout reconciliation & albums** (`crates/archiveferry-core/src/metadata.rs`, `crates/archiveferry-core/src/reconcile.rs`): removed `reconcile.sql` in favor of indexed O(N) Rust reconciliation handling modern album `metadata.json`, macOS NFD/NFC Unicode normalization, truncated `.supplemental-metadata` suffixes, numbered `(1)` swaps, 46-char truncation, configurable layout templates, and clean original filename preservation with case-insensitive collision suffixing.
4. **Optimized transfer, resume & catalog** (`crates/archiveferry-core/src/transfer.rs`, `crates/archiveferry-core/src/catalog.rs`): skipped redundant ZIP/file decompression for already-verified entries on `resume`, batched SQLite checkpoints with deduplicated dirty-directory `fsync`, added `ExecutionProfile`, added `partial_copies` to `schema.sql`, and added `--skip-verify` to `catalog`.
5. **Expanded metadata restoration & inspection** (`crates/archiveferry-core/src/jpeg.rs`, `crates/archiveferry-core/src/restore.rs`, `crates/archiveferry-core/src/inspect.rs`): supported progressive + ICC JPEGs, ExifTool 12.x+, normalized `export-xmp` sidecars, and bounded `ffprobe` inspection.
6. **Added reporting formats & privacy redaction** (`crates/archiveferry-core/src/reporting.rs`): added CSV (with formula-injection escaping), Markdown, standalone HTML (XSS-escaped), `--redact`, and destination free-space reporting in `status`.
7. **Added modular contracts & tests**: introduced `contracts.rs`, added 16 Rust unit tests across core modules, fixed `sqlite3` `ResourceWarning`s in `tests/end_to_end.py`, and expanded black-box E2E coverage to 23 cases.

## 4. Verification Commands

```sh
just check                  # cargo fmt --check + clippy -D warnings
just test                   # 16 Rust unit tests + 23 Python E2E black-box tests
just build                  # locked release build
just audit                  # cargo-deny (advisories, licenses, sources) + gitleaks
just benchmark 10000        # 10,000-file local storage benchmark
```
