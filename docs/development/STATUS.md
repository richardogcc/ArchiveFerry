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

## Verified release and preservation follow-up

Alpha 1 (fbe33b4) published with all 12 remote asset digests checked. Downloaded the macOS ARM64 assets and independently verified all three checksum entries. Extracted executables passed all 13 black-box cases on macOS ARM64, Linux ARM64 and emulated Linux AMD64. Packaging needed Python 3.13 on Linux because the Python in the base Rust image lacked the tar data filter. A draft was recovered by its GitHub ID without replacing any asset. A fresh Compose container per step preserved a two-part migration through verify and catalog using host bind mounts and a non-root identity. The project validation scope is local storage and Docker; physical NAS testing remains pending.

Alpha 2 adds an opt-in single-asset restore and independent readback for an EXIF-free baseline JPEG. The original, processed, staged and published content are checked. Schema 3 enables derivative tracking after VACUUM INTO and an integrity check. Next priorities include date restoration for additional containers, album conflict review, normalized XMP and portable CLI/report UX.

## Local and container validation

Alpha 2 (cfa5306) published with all 12 GitHub asset digests verified. All 18 black-box cases passed on the extracted macOS ARM64, Linux ARM64 and Linux AMD64 binaries with a separately provisioned ExifTool 13.55. The per-architecture container smoke checks used the actual non-root runtime. Both container architectures also recovered from an 8 MiB destination running out of space after its first publication. Source and final SHA-256 checks passed independently.

A post-publication SPDX parser check found invalid dependency identifiers and legacy slash-separated license expressions in the first two releases. Alpha 3 is a new immutable package version, with validation of all SBOMs before publication. Test inputs and benchmark methods are available under tests and benchmarks. No production photo library or NAS was accessed.

The actual macOS SMB mount initially rejected directory flock, Darwin full sync and atomic no-replace rename. A controlled Samba container on loopback reproduced each failure. The implementation uses regular-file locking, records the POSIX fsync fallback, and falls back to exclusive creation with journaled file identity and append-only prefix verification. Original media, provider JSON and a restored JPEG all passed SHA-256 verification inside the server. Includes reproducible tests/smb/macos.sh and regressions for foreign files, conflicting prefixes and replaced inodes. The release gate rebuilds the final clean commit after these fixes.
