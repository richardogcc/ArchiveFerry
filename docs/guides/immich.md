# Immich Integration Guide

**Goal:** Push verified media and album memberships from a completed ArchiveFerry job to an Immich server using its documented public REST API (`/api/server/ping`, `/api/assets`, `/api/albums`).

## Requirements & Security

- A completed and verified ArchiveFerry job (`archiveferry verify --job JOB`).
- An Immich API key created in Immich Account Settings with asset upload and album permissions.
- `curl` available on `PATH`.
- **Never pass the API key on the command line.** ArchiveFerry reads it exclusively from `ARCHIVEFERRY_IMMICH_API_KEY` and passes it to `curl` over stdin (`--config -`).

## Procedure

```sh
export ARCHIVEFERRY_IMMICH_API_KEY="your-immich-api-key"
archiveferry push-immich \
  --job "$HOME/ArchiveFerry-jobs/first" \
  --url "http://192.168.1.50:2283" \
  --create-albums
unset ARCHIVEFERRY_IMMICH_API_KEY
```

## Verification & Notes

- ArchiveFerry sends `x-immich-checksum` and a deterministic `deviceAssetId` so Immich deduplicates retried uploads (`status: "duplicate"`).
- Always run over HTTPS / reverse proxy when connecting outside a trusted LAN.
- Validated locally against a synthetic HTTP server exercising `/api/server/ping`, `/api/assets`, and `/api/albums`; live validation against a production Immich server should be run on a test album first.
