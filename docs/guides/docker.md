# Docker & Web UI Guide

**Goal:** Run ArchiveFerry CLI on demand or launch the authenticated ArchiveFerry Web UI (`archiveferry-server` + React frontend) in hardened, non-root containers.

## Security Model

- Multi-stage `Dockerfile` pinned by SHA-256 base digests for Rust build and Debian runtime, running as non-root `65532:65532`.
- `docker-compose.yml` enforces `read_only: true`, `cap_drop: [ALL]`, `no-new-privileges:true`, read-only `/imports`, and `127.0.0.1` loopback port binding by default.
- Never expose ArchiveFerry Web directly to the public Internet; place it behind a TLS reverse proxy (Caddy/Nginx/Traefik) if remote LAN access is needed.

## CLI Mode

```sh
export AF_INPUT=/data/Imports AF_DEST=/data/Ferry AF_STATE=/data/State
export AF_UID="$(id -u)" AF_GID="$(id -g)"
docker compose build archiveferry
docker compose run --rm archiveferry plan --job /state/job1 --destination /destination --account family /imports/*.zip
docker compose run --rm archiveferry migrate --job /state/job1
docker compose run --rm archiveferry verify --job /state/job1
```

## Web UI Mode

```sh
export AF_INPUT=/data/Imports AF_DEST=/data/Ferry AF_STATE=/data/State
export AF_UID="$(id -u)" AF_GID="$(id -g)"
export ARCHIVEFERRY_WEB_TOKEN="$(openssl rand -hex 24)"
docker compose --profile web up -d --build
```

Open `http://127.0.0.1:8787`, paste `ARCHIVEFERRY_WEB_TOKEN` in the local access token bar, and use the bilingual wizard, dashboard, conflict resolver, and report viewer.

## Backup and Upgrades

1. Stop active migrations and stop containers (`docker compose --profile web down`).
2. Back up `$AF_STATE` (including any `-wal`/`-shm` files) before upgrading images.
3. Rebuild and restart; schemas `1..=3` remain readable across upgrades.
