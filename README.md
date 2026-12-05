<img src="docs/brand/mark.svg" width="62" alt="ArchiveFerry">

# ArchiveFerry

**Migrate everything. Lose nothing. Verify everything.**
[Castellano](README.es.md) · [Takeout to UGREEN](docs/guides/ugreen-nas.md) · [Roadmap](ROADMAP.md)

ArchiveFerry copies the files you received from Google Takeout to a local or mounted directory. This experimental Rust CLI keeps media, original JSON and auxiliary files. It records each input, even when two entries have identical names or bytes. A private SQLite job connects each source path to its final path and SHA-256. No account login is required.

## First migration on macOS

1. Install Git, the Xcode command line tools and Rust via rustup. Clone and build the pinned sources. Cargo needs network access for the initial build.

   ```sh
   git clone https://github.com/richardogcc/ArchiveFerry.git
   cd ArchiveFerry
   cargo install --locked --path crates/archiveferry-cli
   archiveferry doctor
   ```

2. Download **every part of one export from one account**. Create a dedicated destination and a private state parent on the computer. These example paths assume the ZIPs are in `~/Downloads/photos-export/`.

   ```sh
   mkdir -p "$HOME/Pictures/Ferry" "$HOME/ArchiveFerry-jobs"
   job="$HOME/ArchiveFerry-jobs/first"
   dest="$HOME/Pictures/Ferry"
   archiveferry plan --job "$job" --destination "$dest" --account family "$HOME"/Downloads/photos-export/*.zip
   archiveferry report --job "$job"
   ```

   Use explicit TGZ paths or an unpacked directory in place of the ZIP arguments. Pass archive files individually. A directory input copies its contents as ordinary files, including any archives inside it. Planning reads and hashes the entire export. It writes only the new local job.

3. Review the counts and output paths. Use a destination with room for all planned file bytes. Run the approved plan, then verify. Exit code 0 indicates command success. A changed input, inaccessible destination or differing preexisting file stops migration.

   ```sh
   archiveferry migrate --job "$job"
   archiveferry verify --job "$job"
   archiveferry status --job "$job"
   archiveferry report --job "$job" --format sha256 > "$job/SHA256SUMS"
   (cd "$dest" && shasum -a 256 -c "$job/SHA256SUMS")
   ```

4. If interrupted, restore the original inputs and mount, then run `archiveferry resume --job "$job"`. Existing outputs are reread, and equal files keep their timestamps. A hard interruption may leave an unreferenced hidden partial file. Keep the export, job directory and a separate verified backup. Review actual media playback and metadata before making retention decisions.

## What the outputs mean

| Output | Contents |
|---|---|
| `Library/YYYY/MM` | Media recognized by extension with a unique, same-directory Takeout sidecar and matching JSON title. The month is in UTC. |
| `Library/Unknown-Date` | Other recognized media. Download time is never substituted. |
| `Evidence/` | Original JSON, unknown files, hidden files and auxiliary bytes. |
| Private job and JSON Lines report | Source account, part, path, ordinal, original names, content hashes, sidecar match, status, errors and output mapping. Directory entries are recorded as structural records. |

Stored and Deflate ZIP, regular TGZ members and unpacked directories work in the tested file workflow. Ambiguous JSON is preserved for review. Original embedded metadata and embedded Motion Photo bytes pass through unchanged. Semantic playback, native albums, broader embedded-tag restoration, advanced incremental change tracking, web and desktop are separate roadmap gates. Filesystem ACLs, extended attributes and filesystem timestamps are outside this byte-copy format. Reports may contain private paths.

## Metadata, albums and exact duplicates

Use `archiveferry plan --consolidate-exact` with the usual plan arguments to share a physical output for identical bytes in the same account, date folder and extension. This optional layout uses content-based filenames and can reuse outputs across exports with the same account alias. Each input retains a row, provenance and separate metadata. The default keeps separate copies. Selected JPEG, PNG, GIF, TIFF, WebP, AVI and ISO media signatures supplement extension-based classification.

After migration, run `archiveferry catalog --job "$job" > "$job/catalog.jsonl"`. This verifies the destination, exports separate media records, preserves both provider and EXIF GPS alternatives, and records folder membership where exactly one album metadata marker is present. Use `archiveferry resolve --job "$job" --sidecar 12 --media 8` with IDs from your report to persist a reviewed relationship. This changes the catalog association and leaves planned filenames intact. [Review and recovery guide](docs/guides/metadata-recovery.md)

## Restore a missing capture date

With ExifTool 13.x installed, select a verified, metadata-free baseline JPEG and a resolved Takeout capture time. Run `archiveferry restore-date --job "$job" --media 8` with its real report ID. The CLI writes a separate file under Derivatives, records UTC explicitly, reads the EXIF tags back and compares every byte outside the added EXIF segment. Original files stay available in Library. Subsequent verify and SHA-256 manifests include the derivative. [Limits, audit and recovery](docs/guides/metadata-recovery.md)

## Operations

[UGREEN and Docker](docs/guides/ugreen-nas.md) · [Limits and recovery](docs/guides/verification.md) · [Threat model](docs/architecture/security-model.md) · [Development and validation](docs/development/STATUS.md) · [Competitor research](docs/research/competitive-analysis.md) · [Changelog](CHANGELOG.md)

Run `just check`, `just test`, `just build` and `just audit` locally. The end-to-end checks require Python 3, the audit uses cargo-deny and Gitleaks. To remove the locally installed CLI run `cargo uninstall archiveferry`. Keep job data for later verification. Own code is [Apache-2.0](LICENSE). See [third-party notices](THIRD_PARTY_NOTICES.md).

Local maintainers can build and validate a host package with `just release-dry-run`. [Release procedure](docs/development/releasing.md)

[Compatibility matrix](docs/development/compatibility.md) · [GitHub Releases](https://github.com/richardogcc/ArchiveFerry/releases)

[Measured preservation comparison and 10,000-entry storage test](benchmarks/README.md)

A local Samba server in Docker passed macOS SMB migration, resume, JPEG derivative and independent server-side hash verification. On shares that need exclusive-copy publication, wait for verification before indexing Library. Physical NAS testing remains pending.
