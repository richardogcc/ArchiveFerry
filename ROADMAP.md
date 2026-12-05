# Delivery gates

| Phase | Acceptance evidence |
|---|---|
| 0. Design | Inspect upstream code and issue history, pin sources, define the data model and threat boundaries. |
| 1. Local engine | Independently hash all regular files from directories, ZIP and TGZ. Persist an exact plan and replay after interruption. |
| 2. Preservation | Preserve original evidence. Test indexed sidecar reconciliation, explicit ambiguities, metadata readback, duplicate policies and album relationships. |
| 3. Reliability | Demonstrate incremental changes, stale input detection, fault recovery and bounded resource use at scale. |
| 4. NAS | Validate mounts, space and identity on real hardware. Test SFTP and Docker separately. |
| 5. Interfaces | Bilingual, accessible web and desktop workflows over the same engine, with authorization and confined filesystem access. |
| 6. Adapters | Validate Immich API permissions, quotas, resume and album membership. Investigate additional sources. |
| 7. Distribution | Verify dependency obligations, packages, SBOM, checksums, benchmark methodology, local release and supported targets. |

The first working CLI covers phase 1 for the tested local inputs. Byte-preserving transfer, conservative cross-part sidecar association and file-level resume are operational. The first container smoke tests cover both Linux architectures. See the development checkpoint for measured coverage.

Phase 2 now includes content-addressed exact consolidation, explicit sidecar review and a verified logical catalog with album-folder references. Embedded metadata writing and advanced candidate reconciliation remain open.

The initial experimental CLI has a local packaging and prerelease gate. Full stable criteria remain open, particularly validated embedded metadata restoration, advanced reconciliation, real NAS testing and the two graphical interfaces.

Verified embedded capture-date restoration is available for a narrow baseline JPEG profile. Broader EXIF/XMP/QuickTime fields and formats remain open. Local and Docker checks are the current validation scope.

The package gate now validates SPDX documents and the local test matrix includes recovery from a full Docker volume. The 10,000-entry baseline and GPTH Neo experiment are documented under benchmarks. Next preservation gate: indexed candidate evidence for truncated names and normalized Unicode.

A local macOS-to-Samba integration now covers the mounted-share path end to end. Separate physical UGREEN and NFS acceptance remain open.
