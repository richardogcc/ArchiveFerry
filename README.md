<img src="docs/brand/mark.svg" width="62" alt="ArchiveFerry">

# ArchiveFerry

**Migrate everything. Lose nothing. Verify everything.**

[![License: Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-133b42.svg)](LICENSE) [![Prerelease](https://img.shields.io/badge/Release-v0.1.0--alpha.3-1d7a6e.svg)](https://github.com/richardogcc/ArchiveFerry/releases)

[Castellano](README.es.md) · [Getting Started](docs/guides/getting-started.md) · [Google Photos → UGREEN NAS](docs/guides/ugreen-nas.md) · [CLI Reference](docs/guides/cli-reference.md) · [Compatibility Matrix](docs/development/compatibility.md) · [Roadmap](ROADMAP.md)

Open-source, privacy-first, cross-platform media migration and preservation engine built in Rust. ArchiveFerry migrates Google Takeout (ZIP, TGZ, unpacked directories), local folders, and read-only Apple Photos libraries to local disks, mounted NAS shares (UGREEN, Synology, QNAP, TrueNAS), SFTP, and Immich — keeping originals immutable, retaining every logical record, and verifying every output by SHA-256.

## Table of Contents

- [Core Principles](#core-principles)
- [Implemented Features](#implemented-features)
- [Installation](#installation)
- [Quick Start (CLI)](#quick-start-cli)
- [Web UI, Docker & Desktop App](#web-ui-docker--desktop-app)
- [Documentation](#documentation)
- [Local Development & Verification](#local-development--verification)
- [License & Independence](#license--independence)

## Core Principles

- **Immutable sources:** Input archives and folders are opened read-only and never modified or moved.
- **Zero silent loss:** Every entry (media, JSON sidecars, albums, auxiliaries, and quarantined errors) is inventoried in private local SQLite.
- **No silent ambiguity:** Ambiguous or conflicting sidecars are never applied automatically; review them via CLI (`conflicts`, `resolve --interactive`), Web UI, or Desktop app.
- **No silent overwrites:** Publication uses staged `.partial` verification, atomic no-clobber rename (or journaled exclusive creation on SMB), and destination mount-identity verification (`dev:ino`).
- **Local-first privacy:** No telemetry, no subscriptions, no remote CI/CD. Reports support `--redact` anonymization.

## Implemented Features

- **Direct archive streaming:** Reads multipart ZIP (`STORE`/`DEFLATE`), TGZ/TAR.GZ (including PAX `size` > 8 GiB, `hdrcharset`, xattrs, global PAX headers), directories, and read-only `.photoslibrary/originals/`.
- **Indexed Google Takeout reconciliation:** Exact, macOS NFD/NFC Unicode (`exact-unicode`), truncated `.supplemental-meta*.json`, numbered `(1)` collision swaps, 46-char truncation, and modern album `metadata.json` detection.
- **Metadata restoration & inspection:** Persistent ExifTool (`-stay_open`) batch restoration (`restore-batch`) preserving valid existing EXIF, restoring missing EXIF/IPTC/XMP/QuickTime/GPS/descriptions/favorites into `Derivatives/`, normalized `export-xmp` sidecars for RAW and Motion Photos, Live Photo pairing, and optional bounded `ffprobe` stream inspection (`inspect`).
- **Deduplication, albums & incremental sync:** Non-destructive `--consolidate-exact`, perceptual dHash analysis (`dedup --perceptual`), dedicated `Albums/` manifests (`export-albums`), and cross-job incremental reuse (`plan --previous-job`, `diff` without auto-deleting destination files).
- **Multi-format auditable reports:** `jsonl`, `sha256`, `csv` (formula-injection safe), `markdown`, and offline `html` (XSS-escaped) with optional `--redact`.
- **Three interfaces over one Rust engine:** Autonomous CLI (`archiveferry`), authenticated local Axum Web UI (`archiveferry-server` + React/TypeScript), and Tauri v2 Desktop app (`apps/desktop`) with English/Castellano and Light/Dark themes.

## Installation

### From Prebuilt GitHub Releases (macOS ARM64, Linux ARM64/AMD64)

Download the tarball and `.sha256` file from [GitHub Releases](https://github.com/richardogcc/ArchiveFerry/releases) and verify integrity before unpacking:

```sh
shasum -a 256 -c archiveferry-0.1.0-alpha.3-aarch64-apple-darwin.sha256
tar -xzf archiveferry-0.1.0-alpha.3-aarch64-apple-darwin.tar.gz
```

Release archives are currently unsigned. Do not disable OS security protections; build from the audited source tag if local policy requires signed binaries.

### From Source

Requires Rust `1.96.0` (pinned in `rust-toolchain.toml`). Optional runtime tools: `exiftool` (12.x+), `ffprobe`, `ffmpeg`.

```sh
git clone https://github.com/richardogcc/ArchiveFerry.git
cd ArchiveFerry
cargo install --locked --path crates/archiveferry-cli
archiveferry doctor
```

Uninstall with `cargo uninstall archiveferry`. Check for new releases manually with `archiveferry check-update` (opt-in, no telemetry, never auto-installs).

## Quick Start (CLI)

```sh
mkdir -p "$HOME/ArchiveFerry-jobs" "$HOME/Pictures/Ferry"
job="$HOME/ArchiveFerry-jobs/first"
dest="$HOME/Pictures/Ferry"

archiveferry plan --job "$job" --destination "$dest" --account family --template year-month "$HOME"/Downloads/takeout-*.zip
archiveferry status --job "$job"
archiveferry conflicts --job "$job"
archiveferry migrate --job "$job" --profile balanced --progress
archiveferry verify --job "$job" --workers 2
archiveferry export-albums --job "$job" --mode manifests
archiveferry restore-batch --job "$job"
archiveferry report --job "$job" --format html > "$job/report.html"
archiveferry report --job "$job" --format sha256 > "$job/SHA256SUMS"
(cd "$dest" && shasum -a 256 -c "$job/SHA256SUMS")
```

## Web UI, Docker & Desktop App

- **Local Web UI:** Build `apps/web` (`just web-build`), then run `archiveferry-server --allow-root /imports --allow-root /destination --allow-root /state --static-dir apps/web/dist` and open `http://127.0.0.1:8787`.
- **Docker CLI / Web:** See [Docker Guide](docs/guides/docker.md) and [docker-compose.yml](docker-compose.yml).
- **Desktop (Tauri v2):** Shares `apps/web` directly over `archiveferry-core`. Validate locally with `just desktop-check`.

## Documentation

- User Guides: [Getting Started](docs/guides/getting-started.md) · [Google Takeout](docs/guides/google-takeout.md) · [UGREEN NAS](docs/guides/ugreen-nas.md) · [Synology](docs/guides/synology.md) · [QNAP](docs/guides/qnap.md) · [TrueNAS](docs/guides/truenas.md) · [Immich](docs/guides/immich.md) · [Docker](docs/guides/docker.md) · [macOS](docs/guides/macos.md) · [Windows](docs/guides/windows.md) · [Linux](docs/guides/linux.md)
- Deep Dives: [Metadata Recovery](docs/guides/metadata-recovery.md) · [Deduplication](docs/guides/deduplication.md) · [Incremental Migrations](docs/guides/incremental-migrations.md) · [Verification](docs/guides/verification.md) · [Disaster Recovery](docs/guides/disaster-recovery.md) · [Configuration](docs/guides/configuration.md) · [CLI Reference](docs/guides/cli-reference.md) · [Troubleshooting](docs/troubleshooting/common-issues.md)
- Architecture & Research: [Overview](docs/architecture/overview.md) · [Data Model](docs/architecture/data-model.md) · [Migration Engine](docs/architecture/migration-engine.md) · [Security Model](docs/architecture/security-model.md) · [Competitive Analysis](docs/research/competitive-analysis.md) · [Benchmarks](benchmarks/README.md)

## Local Development & Verification

No CI/CD or GitHub Actions are used. Run all gates locally:

```sh
just check          # rustfmt + clippy -D warnings
just test           # 26 Rust unit tests + 28 Python E2E tests
just build          # locked release build (CLI + Web server)
just web-build      # TypeScript + Vite build for shared UI
just desktop-check  # Tauri v2 desktop verification
just audit          # cargo-deny + gitleaks
just release-dry-run
```

See [Building](docs/development/building.md), [Testing](docs/development/testing.md), [Creating Adapters](docs/development/creating-adapters.md), [Releasing](docs/development/releasing.md), [Status](docs/development/STATUS.md), and [AI Context](docs/development/AI_CONTEXT.md).

## License & Independence

Own code is licensed under [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). ArchiveFerry is an independent open-source project and is not affiliated with Google, Apple, UGREEN, Synology, QNAP, TrueNAS, or Immich.
