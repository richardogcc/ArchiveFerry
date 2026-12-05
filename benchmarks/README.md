# Local measurements, 2026-12-05

## Small-file preservation on a Mac

On a Mac with an M4 Pro, 24 GiB RAM and internal APFS storage, ArchiveFerry alpha 2 (cfa5306) planned a ZIP of 10,000 distinct 1 KiB regular files in 0.238 seconds. Migration took 114.557 seconds and a subsequent independent verify took 1.534 seconds. All 10,000 outputs verified. Peak child RSS was 7,847,936 bytes. This is one run with concurrent local build activity, no cold-cache control and a heavily compressed fixture. A small-file workload emphasizes per-file publication and sync costs. It cannot predict time for a large video library or a NAS.

Run `just benchmark 10000` from the checkout. The byte payloads have image extensions to exercise storage paths; they are synthetic storage records. The generator and CLI run separately. The peak child RSS is the maximum reported by getrusage, not cumulative memory or filesystem cache. [Machine-readable result](local-10000-macos.json)

## GPTH Neo and ArchiveFerry

The paired test used 1,000 distinct baseline JPEGs with unique comments and 1,000 matched original JSON sidecars. Three trials used fresh directories and alternating tool order, in local Linux ARM64 Docker on the same Mac. Each container had a 768 MiB tmpfs, two virtual CPUs, a 1 GiB memory limit and networking disabled. Both programs saw the same source layout and ExifTool 13.55 on PATH. Original source and output hashes were computed outside the timed interval.

| Observed outcome in each trial | ArchiveFerry alpha 2 | GPTH Neo 6.4.3 |
|---|---:|---:|
| Original media digests present in destination | 1,000 / 1,000 | 1,000 / 1,000 |
| Original sidecar digests present in destination | 1,000 / 1,000 | 0 / 1,000 |
| Source tree byte-identical after the run | yes | yes |
| Median elapsed seconds for the configured command(s) | 0.0809 | 1.8855 |

The Neo run used its JSON album policy, --keep-input and disabled EXIF writing. That policy stages a working copy and may consume sidecar values without retaining their original bytes. ArchiveFerry ran plan and migrate with its default per-entry layout and verified publication. The elapsed times include those different operations. We did not measure comparative crash recovery, semantic accuracy across formats, persistent-storage latency or superiority on a real library. [All six observations](neo-6.4.3-arm64.jsonl)

To reproduce, build ArchiveFerry at cfa5306 or extract the alpha 2 ARM64 Linux package. Use the upstream gpth_neo-6.4.3-release-linux-arm64.bin from [the official release](https://github.com/Xentraxx/GooglePhotosTakeoutHelper_Neo/releases/tag/v6.4.3). The observed publisher SHA-256 was fe3ead2071226d3f4f1b6df2f6274600b4e8a3db3bf765c099e40610c47713a1. With both executables available on a local Linux ARM64 host, run the following in the checkout:

```sh
python3 benchmarks/compare_takeout.py --archiveferry /path/to/archiveferry --gpth-neo /path/to/gpth --assets 1000 --runs 3
```

The test generates the media from tests/fixtures/red-16x16.jpg and requires Python 3. No third-party executable is bundled. GPTH classic and Immich Go have not been benchmarked here. A server-backed upload needs a separate comparable workload.
