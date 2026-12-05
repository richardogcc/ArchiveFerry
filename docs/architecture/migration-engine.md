# Migration Engine Design

## State Machine & Invariants

Every discovered entry in SQLite tracks its lifecycle state:

- `inventoried`: structural directory rows (no destination payload).
- `pending`: regular file planned for publication.
- `verified`: staged, synced, published without clobbering, reread from destination with matching length and SHA-256, and committed in a durable SQLite checkpoint.
- `failed`: transfer or verification failed; retains exact error string for recovery.
- `quarantine`: isolated unreadable/symlinked/unsafe/corrupt entry when `--quarantine-errors` is enabled; exported to `Quarantine/quarantine-*.jsonl`.

## Crash-Safe Checkpointing & Resume

1. **Fresh `migrate`:** Preflight validates planned source digests before modifying the destination.
2. **Staged publication:** Bytes stream into `.archiveferry-*.partial`, sync to disk, verify SHA-256, and publish via `persist_noclobber` (or journaled `O_CREAT|O_EXCL` + `O_APPEND` with `(dev, ino)` and byte-prefix verification on SMB mounts without atomic no-replace rename).
3. **Batched checkpoints (`ExecutionProfile`):** Newly verified entry IDs and dirty parent directories are flushed in batches (16 / 64 / 256). No row is committed `verified` in SQLite until both the file and its parent directory have been synced.
4. **Fast `resume`:** Uses `source::visit_lazy` to skip opening or decompressing ZIP entries already marked `verified` whose destination regular file still matches its planned size. Any file published before a hard crash is verified via SHA-256 and marked `verified` without rewriting.
