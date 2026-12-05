# Architecture Overview

ArchiveFerry is structured as a modular monolith centered on one shared Rust core (`archiveferry-core`) consumed identically by three user interfaces:

1. **CLI (`archiveferry-cli`):** Offline-first, scriptable Rust binary requiring no Node.js, web server, or GUI runtime.
2. **Web Server (`archiveferry-server`):** Authenticated, CSRF-protected, path-confined local Axum server serving the bilingual React + TypeScript UI (`apps/web`).
3. **Desktop Application (`apps/desktop`):** Tauri v2 native wrapper invoking `archiveferry-core` directly over IPC and reusing the exact `apps/web` frontend bundle.

## Reference Pipeline

```text
Sources (Directory / ZIP / TGZ / Apple Photos)
  -> Persistent SQLite Inventory (BLAKE3 + SHA-256 + Signatures)
  -> Indexed Metadata Reconciliation (Exact / Unicode NFC / Takeout Truncated & Numbered)
  -> Deterministic Dry-Run Plan (Layout + Collision Suffixing + Incremental Reuse)
  -> Staged Transfer (.partial) -> Sync -> Verification -> Atomic No-Clobber / Exclusive Publish
  -> Independent Destination Verification (Parallel SHA-256 + Optional FFprobe)
  -> Restoration (Persistent ExifTool Batch Derivatives / XMP Sidecars) + Albums + Audit Reports
```

## Internal Contracts

Defined in `crates/archiveferry-core/src/contracts.rs`: `SourceAdapter`, `DestinationAdapter`, `MetadataProvider`, `MetadataReconciler`, `MediaInspector`, `IntegrityVerifier`, and `AuditLogger`. See [Data Model](data-model.md), [Migration Engine](migration-engine.md), and [Security Model](security-model.md).
