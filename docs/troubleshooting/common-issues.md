# Troubleshooting & Common Issues

## `destination identity changed; restore the original mount` (Exit Code 4)

The destination directory's underlying `(dev, ino)` changed since `plan` ran (for example, an SMB NAS share disconnected and macOS recreated an empty mountpoint). Verify with `mount`, reconnect the original share, and rerun `resume`. Never force-write over an unmounted path.

## `unsupported link or special file` or Corrupt Archive Member During `plan`

By default, ArchiveFerry fails closed on symlinks, special files, or corrupt members so nothing is silently omitted. If you intentionally want to isolate damaged entries and migrate all valid media, re-run `plan` with `--quarantine-errors` and inspect `Quarantine/quarantine-*.jsonl` afterwards.

## Photos Placed in `Library/Unknown-Date`

ArchiveFerry never substitutes file download timestamps for capture dates. Check `archiveferry conflicts --job JOB` to see if sidecars were classified as `ambiguous`, `title-conflict`, or `orphan`, and resolve them interactively with `archiveferry resolve --job JOB --interactive`.

## `ExifTool 12.x+ is required`

Install ExifTool (`brew install exiftool` on macOS, `apt install libimage-exiftool-perl` on Debian/Ubuntu) and confirm `archiveferry doctor` reports version `12.x` or newer.

## `missing CSRF header` or `path is outside allowed roots` in Web UI

`archiveferry-server` enforces bearer token authentication, `X-Requested-With: ArchiveFerry` on POST requests, and strict `--allow-root` confinement. Start the server with explicit `--allow-root` directories covering your imports, destination, and local state folder.
