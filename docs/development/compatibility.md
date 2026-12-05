# Capability and validation matrix

| Component or capability | Status | Evidence / boundary |
|---|---|---|
| Local macOS ARM64 CLI byte migration | supported in prerelease profile | Synthetic directory/ZIP/TGZ tests, extracted package, standalone checksums |
| Linux ARM64 / AMD64 CLI | supported in prerelease profile | Extracted Linux packages in local Docker Desktop; AMD64 under emulation |
| Stored and Deflate ZIP / gzip TAR | supported in documented profile | CRC, truncation, duplicate paths, long names, sidecars across parts; other ZIP codecs and TAR special members fail closed |
| Exact alias-scoped deduplication / sidecar association | supported in documented profile | Divergent metadata and two independent album memberships retained for one output |
| Source or destination on mounted SMB/NFS | experimental | macOS SMB client to containerized Samba: copy, resume, date derivative and server-side hashes passed. NFS and physical NAS validation pending |
| Docker Compose CLI | experimental | Fresh container per operation, read-only inputs, local persistent state, verified Docker Desktop bind mounts |
| JPEG EXIF restoration | experimental | Explicit separate derivative, JFIF/baseline single-scan profile, ExifTool 13.x, readback and original-byte reconstruction |
| RAW, Live / Motion Photos, HEIC and video | byte copy | Special-format semantic playback and embedded writing unverified; unknown bytes preserved |
| Windows native migration | not supported | Destination identity and locking need a Windows implementation and real tests |
| macOS Intel | planned | Package and test on compatible hardware |
| Native UGREEN album API, Synology, QNAP, TrueNAS | planned / unvalidated | Only filesystem migration is implemented. No storage appliance used for acceptance |
| SFTP, Immich API, Apple Photos and other cloud adapters | planned | Provider permissions, API contracts and recovery need end-to-end testing |
| Web / desktop | planned | No service port or GUI in the CLI container |
