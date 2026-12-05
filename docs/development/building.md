# Building from Source

All builds, tests, audits, and packaging run locally with zero remote CI/CD.

## Prerequisites

- Rust toolchain pinned in `rust-toolchain.toml` (`1.96.0`, components `rustfmt` and `clippy`).
- `just`, Python 3.11.4+, `cargo-deny`, `gitleaks`.
- Node.js 24+ / `npm` (only required to build `apps/web` or `apps/desktop`).
- Optional runtime tools: `exiftool` (12.x+), `ffprobe`/`ffmpeg`.

## Commands

```sh
just check          # rustfmt + clippy -D warnings across workspace
just build          # locked release build (archiveferry + archiveferry-server)
just web-build      # TypeScript typecheck + Vite bundle for apps/web
just desktop-check  # web-build + clippy -D warnings for Tauri v2 desktop app
just test           # Rust unit tests + Python E2E black-box suite
just audit          # cargo-deny (advisories, licenses, sources) + gitleaks
```
