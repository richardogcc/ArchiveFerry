# Delivery Gates

| Phase | Status | Acceptance evidence |
|---|---|---|
| 0. Design & Research | Complete | Competitive analysis pinned to commits/issues, ADRs 0001–0002, data model, full threat model, synthetic fixtures. |
| 1. Local Engine | Complete | Workspace, modular contracts, CLI, directory/ZIP/TGZ/PAX, persistent SQLite, dry-run plans, atomic/exclusive copy, SHA-256 verify. |
| 2. Preservation | Complete | Indexed Takeout reconciliation (NFC/NFD, truncated, numbered, modern albums), quarantine mode, persistent ExifTool batch restore, XMP sidecars, exact + perceptual dedup, `Albums/` manifests, Live/Motion inspection, JSONL/SHA-256/CSV/HTML/Markdown + `--redact` reports. |
| 3. Reliability & Performance | Complete (scale hardware tests ongoing) | Lazy ZIP/file resume, `ExecutionProfile` batched checkpoints (40.4% faster 10k migrate, 42.9% faster verify), parallel verification workers, bandwidth throttling, cooperative cancellation, incremental `plan --previous-job` + `diff`, fault-injection recovery tests. |
| 4. NAS & Docker | Implemented (physical NAS hardware pending) | Local macOS-to-Samba SMB validation, SFTP adapter, hardened multi-stage CLI & Web Docker images + Compose; physical UGREEN/Synology/QNAP/TrueNAS and NFS hardware tests remain open. |
| 5. UX (Web & Desktop) | Implemented | Authenticated Axum server (`archiveferry-server`), shared bilingual EN/ES light/dark React+TypeScript wizard/dashboard/conflicts/reports UI (`apps/web`), and compiled Tauri v2 desktop app (`apps/desktop`) sharing `archiveferry-core`. |
| 6. Universal Adapters | Initial adapters complete | `SourceAdapter`/`DestinationAdapter` contracts, read-only Apple Photos `.photoslibrary/originals/`, Immich REST API (`push-immich`), OpenSSH SFTP (`push-sftp`); additional cloud APIs remain planned per API feasibility. |
| 7. Distribution & Docs | Complete (signing & cross-OS hardware pending) | All 29 operational docs & bilingual READMEs, Apache-2.0 + SPDX 2.3 SBOMs, `cargo-deny` + `gitleaks`, local reproducible packaging & GitHub prereleases, zero CI/CD. Native Windows/macOS Intel testing and code signing remain open. |
