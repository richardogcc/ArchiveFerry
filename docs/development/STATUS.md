# Maintainer checkpoint

## First working CLI, 2026-12-05

The research checkpoint is d692116. Reproduce this implementation by checking out the commit containing this record and running just check, just test, just build and just audit. Toolchain 1.96.0. The CLI works offline after compilation. Local synthetic testing only.

- macOS ARM64 27.2.1: format, Clippy with warnings denied, locked build, 11 black-box tests passed. Python independently hashed the outputs. Tests include multipart exact matches and conflicts, same-name ZIP entries, changed source, missing file, corrupt archives, unsafe path, mount replacement, symlink rejection, differing destination bytes and recovery after publication before checkpoint.
- cargo-deny reported the chrono maintenance advisory. Removed the dependency and used SQLite date conversion. Reran advisories, licenses and sources successfully. Gitleaks checked committed history.
- Docker Desktop became available locally. Built separate ARM64 and AMD64 Linux CLI images (AMD64 under emulation). Commands: docker build --platform linux/arm64 -t archiveferry:local-arm64 . and the equivalent for amd64. Use sh tests/docker-smoke.sh IMAGE PLATFORM for functional tests.
- No identified UGREEN device was used. No personal media tested. Native Windows lacks validated destination identity; macOS Intel remains untested. Web, Tauri, SFTP and API adapters are pending.
- Next acceptance gate: indexed duplicate/reference reporting, explicit sidecar review, persistent album manifests and verified normalized metadata. See ROADMAP.md for later gates.

Both local Linux images completed plan, migrate, resume, verify and standalone sha256sum verification as a non-root user with the network disabled. The host test used a container-local tmpfs and synthetic bytes. NAS bind mounts remain a separate validation gate.

## Preservation checkpoint

Parent 6e67f2d. The 13 black-box tests now include two independent metadata sets and two album memberships for shared bytes, and explicit resolution with divergent GPS. Schema 2 allows shared paths. The current reader also opens schema 1 jobs in place. Old job files retain their original physical layout. Use a separate job for a new plan. Format, Clippy, release build, end-to-end suite and dependency audits passed. Next: package the CLI from a clean commit, verify the extracted package and compare checksums before publishing a prerelease.

## Release candidate

Parent 8d991f3. Reproduce the package gate with just release-dry-run at the release tag. Each host tarball embeds the commit, SBOM, notices and executable hash and runs the 13 synthetic black-box tests after extraction. The local GitHub CLI reports repository access without write:packages. GHCR is not configured in Docker. Publish checked GitHub release assets; retain the Dockerfile and Compose method for local builds. Next: verify remote asset digests and record the actual tested platforms.
