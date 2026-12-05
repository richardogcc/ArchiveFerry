# Creating Adapters

New source or destination integrations must implement the contracts in `crates/archiveferry-core/src/contracts.rs` and declare their exact capabilities rather than assuming local POSIX guarantees.

## Source Adapter Checklist

1. Implement `SourceAdapter` (`capabilities()` and `visit()`).
2. Keep the source strictly read-only (`read_only: true`).
3. Never read or mutate private third-party application databases (see `crates/archiveferry-core/src/adapters/apple_photos.rs` for a minimal tested example that reads `.photoslibrary/originals/` without touching `Photos.sqlite`).
4. Enforce path sanitization, expansion budgets, and deterministic entry ordering.

## Destination Adapter Checklist

1. Declare honest `DestinationCapabilities` (`supports_atomic_noclobber`, `supports_directory_lock`, `supports_full_fsync`, `verifies_mount_identity`).
2. Never accept secrets or API keys via CLI arguments (use environment variables, stdin, or secret stores — see `crates/archiveferry-core/src/adapters/immich.rs` and `sftp.rs`).
3. Verify transferred bytes independently whenever the remote API or protocol supports checksums.
4. Add unit and synthetic end-to-end tests before updating `docs/development/compatibility.md`.
