# Deduplication Guide

**Goal:** Consolidate identical bytes safely without losing logical provenance, metadata, or album memberships, and review edited or visually similar candidates without automatic deletion.

## Policies

1. **Keep-all (default):** Every input file gets its own verified destination file.
2. **Exact consolidation (`plan --consolidate-exact`):** Identical bytes in the same account, date bucket, and extension share one content-addressed physical file (`{account_hash}-{sha256}.{ext}`), while **every logical record, sidecar, and album membership remains independent** in SQLite and `catalog.jsonl`.
3. **Non-destructive analysis (`archiveferry dedup`):**
   ```sh
   archiveferry dedup --job "$HOME/ArchiveFerry-jobs/first" --perceptual --max-distance 6
   ```
   - Reports exact binary groups, metadata-divergent exact groups, multilingual `-edited`/`-editado` variants, and optional 64-bit dHash visual similarity suggestions (using bounded 4×16-bit LSH bands via `ffmpeg`, never O(N²)).
   - **Never deletes or alters any file.** All perceptual matches are strictly review-only suggestions.
