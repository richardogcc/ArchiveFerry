# Security and Privacy Model

## Assets

1. **Original media and provider exports (immutable source inputs):** Photos, videos, RAW files, Live/Motion Photos, and original Google Takeout JSON/auxiliary files.
2. **Migrated library and evidence on destination:** Published files under `Library/`, `Evidence/`, `Derivatives/`, and `Sidecars/`.
3. **Private local job state (`inventory.sqlite`, `job.lock`, backups):** Contains full source paths, original filenames, capture timestamps, hashes, and manual review decisions.
4. **Generated reports and catalogs:** JSONL, CSV, Markdown, HTML, SHA-256 manifests, and `catalog.jsonl` may contain private file paths, personal titles, descriptions, and GPS coordinates.

## Trust Boundaries

- **Untrusted:** All archive names, archive headers, PAX/GNU extensions, compressed payloads, JSON sidecars, filenames, and media container bytes.
- **Trusted:** The local operating system, the local private state directory (`0700` on Unix), and the owner of the dedicated source and destination directories.
- **Out of current validation envelope:** Compromised kernels/OS, concurrent untrusted local writers with permission to swap parent directories (TOCTOU outside destination root), and malicious NAS firmware.

## Threats and Mitigations

| Threat | Mitigation |
|---|---|
| **Path traversal & ZIP Slip** | `source::safe_name` rejects `..`, leading `/`, `\`, `\0`, Windows drive prefixes (`C:`), and normalizes redundant `./`/`//`. `paths::output` validates every path component via `symlink_metadata` before creating or opening files. |
| **Decompression bombs & resource exhaustion** | Enforces caps per part (`4,000,000` entries, `64 GiB` per member, `4 TiB` total, and `1024x + 1 MiB` expansion ratio). Sidecars > `1 MiB` are not buffered into RAM. |
| **Symlink / special file escapes** | Rejects symlinks, hardlink/device TAR members, and symlinked source/destination roots or output parent directories (`follow_links(false)` + `symlink_metadata`). |
| **Unmounted NAS / silent local fallback** | Records Unix `(dev, ino)` mount identity of destination root at `plan` time and rechecks it before and during writes, verification, and catalog export. |
| **Silent overwrite of preexisting files** | Uses atomic `persist_noclobber` where supported, or journaled exclusive creation (`O_CREAT\|O_EXCL` + `O_APPEND` with `(dev, ino)` and byte-prefix verification) on SMB mounts without no-clobber rename. Differing bytes always abort. |
| **Concurrent writer corruption** | Enforces exclusive `flock` on `job.lock` (local state) and on destination directory + `.archiveferry-write.lock` sentinel. |
| **SQL injection** | All SQLite queries use parameterized bindings (`params![]`). |
| **Command injection & runaway tools** | Optional `exiftool` and `ffprobe` are invoked directly via `std::process::Command` with `Stdio::null()` stdin, explicit `-config ""` for ExifTool, strict wall-clock timeouts (15–30 s), and output byte caps (64–256 KiB). No shell invocation is ever used. |
| **CSV formula injection & HTML/XML XSS** | `reporting::csv_cell` prefixes leading `=`, `+`, `-`, `@`, `\t`, `\r` with `'`. `reporting::html_escape` and `restore::xml_escape` escape all markup characters and strip control chars. |
| **Metadata / GPS privacy leakage** | No telemetry, no network calls during core CLI operation. `report --redact` replaces account, part, path, output, title, and error strings with deterministic BLAKE3 hashes for safe bug reporting. |
| **Supply chain & secrets** | Dependencies pinned in `Cargo.lock`, audited locally with `cargo-deny` (advisories, licenses, sources) and `gitleaks`. Base Docker images pinned by SHA-256 digest and run as non-root `65532:65532`. |

## Residual Risks

- **SMB exclusive-copy visibility window:** On shares that reject atomic no-replace rename, a file's final path is visible while bytes are being appended; wait for `verify` before indexing `Library/`.
- **Interrupted exclusive creation before journal commit:** A hard crash in the narrow window between `O_CREAT|O_EXCL` and SQLite journal insert can leave an unclaimed 0-byte file that must be inspected and moved aside manually before resuming.
- **Unencrypted local state/reports:** SQLite jobs and unredacted reports are private data; protect them with OS filesystem encryption and permissions.
- **Future remote adapters / Web UI:** Must add SSRF protections, local authentication, CSRF protection, keychain secret storage, and confined path allowlists before shipping.
