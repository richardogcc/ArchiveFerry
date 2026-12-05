# Migration tools and preservation evidence

Consulted 2026-12-05. Snapshots are default-branch commits. Tags below are the first tag returned by GitHub at consultation and can refer to another commit. Source inspection and issue sampling do not measure benchmark performance or establish parity.

## GooglePhotosTakeoutHelper

The Dart JSON extractor reads photoTakenTime.timestamp. Separate extractors implement EXIF and date guessing. The first ArchiveFerry rule will keep uncertain dates unknown.

Snapshot [a9de187efd9c](https://github.com/TheLastGimbus/GooglePhotosTakeoutHelper/commit/a9de187efd9ce7cd072c5803dabc45079d416e64), tag v3.4.3. License evidence: Apache-2.0.

- [lib/date_extractor.dart](https://github.com/TheLastGimbus/GooglePhotosTakeoutHelper/blob/a9de187efd9ce7cd072c5803dabc45079d416e64/lib/date_extractor.dart)
- [lib/date_extractors/exif_extractor.dart](https://github.com/TheLastGimbus/GooglePhotosTakeoutHelper/blob/a9de187efd9ce7cd072c5803dabc45079d416e64/lib/date_extractors/exif_extractor.dart)
- [lib/date_extractors/guess_extractor.dart](https://github.com/TheLastGimbus/GooglePhotosTakeoutHelper/blob/a9de187efd9ce7cd072c5803dabc45079d416e64/lib/date_extractors/guess_extractor.dart)
- [lib/date_extractors/json_extractor.dart](https://github.com/TheLastGimbus/GooglePhotosTakeoutHelper/blob/a9de187efd9ce7cd072c5803dabc45079d416e64/lib/date_extractors/json_extractor.dart)
- Open issue: [Anyone interested in sharing the $39 costs for Metadata Fixer?](https://github.com/TheLastGimbus/GooglePhotosTakeoutHelper/issues/479)
- Closed issue: [Can't find anything in input foler](https://github.com/TheLastGimbus/GooglePhotosTakeoutHelper/issues/305)

## GooglePhotosTakeoutHelper_Neo

The matcher distinguishes own sidecars from candidates from other assets. It handles truncated supplemental names, numbered suffixes and extension variants. Cross-extension fallbacks can assign the wrong GPS or capture date. Its README documents Pixel conversion and separate Apple Live Photo components. Preserve embedded bytes and retain ambiguous candidates for review.

Snapshot [1d58090d4c13](https://github.com/Xentraxx/GooglePhotosTakeoutHelper_Neo/commit/1d58090d4c13067927a3b29487a7b46557360024), tag v6.4.3. License evidence: Apache-2.0.

- [lib/common/services/infrastructure_services/consolidated_disk_space_service.dart](https://github.com/Xentraxx/GooglePhotosTakeoutHelper_Neo/blob/1d58090d4c13067927a3b29487a7b46557360024/lib/common/services/infrastructure_services/consolidated_disk_space_service.dart)
- [lib/common/services/interactive_mode_services/consolidated_interactive_service.dart](https://github.com/Xentraxx/GooglePhotosTakeoutHelper_Neo/blob/1d58090d4c13067927a3b29487a7b46557360024/lib/common/services/interactive_mode_services/consolidated_interactive_service.dart)
- [lib/common/services/json_metadata_services/json_metadata_matcher_service.dart](https://github.com/Xentraxx/GooglePhotosTakeoutHelper_Neo/blob/1d58090d4c13067927a3b29487a7b46557360024/lib/common/services/json_metadata_services/json_metadata_matcher_service.dart)
- [lib/common/services/media_services/date_time_extraction_method.dart](https://github.com/Xentraxx/GooglePhotosTakeoutHelper_Neo/blob/1d58090d4c13067927a3b29487a7b46557360024/lib/common/services/media_services/date_time_extraction_method.dart)
- Closed issue: [Preserve Google Photos description/caption in EXIF/XMP metadata](https://github.com/Xentraxx/GooglePhotosTakeoutHelper_Neo/issues/150)

## exiftool

QuickTime and XMP handlers are format-specific. Readback and stream preservation need separate tests before enabling writes. The README licenses redistribution under the terms of Perl itself and lists component exceptions.

Snapshot [7326db194efd](https://github.com/exiftool/exiftool/commit/7326db194efdfa620d16994b3e33e536850490dc), tag 13.65. License evidence: Perl terms and component-specific notices.

- [lib/Image/ExifTool/QuickTime.pm](https://github.com/exiftool/exiftool/blob/7326db194efdfa620d16994b3e33e536850490dc/lib/Image/ExifTool/QuickTime.pm)
- [lib/Image/ExifTool/XMP.pm](https://github.com/exiftool/exiftool/blob/7326db194efdfa620d16994b3e33e536850490dc/lib/Image/ExifTool/XMP.pm)
- Open issue: [Expose the Action 6 D-Log M recording profile from DJI metadata](https://github.com/exiftool/exiftool/issues/526)
- Closed issue: [Differences in metadata for image formats](https://github.com/exiftool/exiftool/issues/483)

## immich

Album and asset controllers declare operations and permission checks. A future adapter must bind an API version and test permission, duplicate and membership semantics against a real instance.

Snapshot [a703878dd770](https://github.com/immich-app/immich/commit/a703878dd77033f004c065951ab13622e35190bf), tag v4.0.0-rc.0. License evidence: AGPL-3.0.

- [server/src/controllers/album.controller.ts](https://github.com/immich-app/immich/blob/a703878dd77033f004c065951ab13622e35190bf/server/src/controllers/album.controller.ts)
- [server/src/controllers/asset.controller.ts](https://github.com/immich-app/immich/blob/a703878dd77033f004c065951ab13622e35190bf/server/src/controllers/asset.controller.ts)
- Open issue: [The Job Queue Sidecar Metadata has a wrong name](https://github.com/immich-app/immich/issues/33202)
- Closed issue: [Insta360 mp4 metadata extraction can exhaust host RAM even at concurrency 1](https://github.com/immich-app/immich/issues/33766)

## immich-go

The Google adapter handles title truncation, localized edited copies and capture timestamps. File names alone can be insufficient across multipart Takeouts. Scope candidates by account and internal directory before considering titles.

Snapshot [bc54ad2485b3](https://github.com/simulot/immich-go/commit/bc54ad2485b3e9c9b7c751445a28083950ffec60), tag v1.0.0-alpha1. License evidence: AGPL-3.0.

- [adapters/googlePhotos/cmdFromGooglePhotos.go](https://github.com/simulot/immich-go/blob/bc54ad2485b3e9c9b7c751445a28083950ffec60/adapters/googlePhotos/cmdFromGooglePhotos.go)
- [adapters/googlePhotos/googlephotos.go](https://github.com/simulot/immich-go/blob/bc54ad2485b3e9c9b7c751445a28083950ffec60/adapters/googlePhotos/googlephotos.go)
- [adapters/googlePhotos/json.go](https://github.com/simulot/immich-go/blob/bc54ad2485b3e9c9b7c751445a28083950ffec60/adapters/googlePhotos/json.go)
- [adapters/googlePhotos/logs.go](https://github.com/simulot/immich-go/blob/bc54ad2485b3e9c9b7c751445a28083950ffec60/adapters/googlePhotos/logs.go)
- Open issue: [Empty Takeout title causes matched sidecar metadata to be ignored](https://github.com/simulot/immich-go/issues/1494)
- Closed issue: [Error: GetAllAssets metadata](https://github.com/simulot/immich-go/issues/1240)

## photoprism

The project documents Live Photo playback, sidecars and indexing. Its show metadata command provides a diagnostic entry point. A preserved file pair still needs a consumer-specific playback test.

Snapshot [9afa1288a012](https://github.com/photoprism/photoprism/commit/9afa1288a01248523d4767956516b9bf2816f4a7), tag 261029-963b58c50. License evidence: AGPL-3.0 in root LICENSE; inspect exceptions.

- [internal/ai/onnx/metadata_info.go](https://github.com/photoprism/photoprism/blob/9afa1288a01248523d4767956516b9bf2816f4a7/internal/ai/onnx/metadata_info.go)
- [internal/auth/oauth/metadata.go](https://github.com/photoprism/photoprism/blob/9afa1288a01248523d4767956516b9bf2816f4a7/internal/auth/oauth/metadata.go)
- [internal/commands/show_metadata.go](https://github.com/photoprism/photoprism/blob/9afa1288a01248523d4767956516b9bf2816f4a7/internal/commands/show_metadata.go)
- [internal/config/config_metadata.go](https://github.com/photoprism/photoprism/blob/9afa1288a01248523d4767956516b9bf2816f4a7/internal/config/config_metadata.go)
- Open issue: [Metadata: Embed XMP metadata in JPEG files](https://github.com/photoprism/photoprism/issues/243)
- Closed issue: [Metadata: Changing the time zone to or from UTC keeps the old date](https://github.com/photoprism/photoprism/issues/5918)

## rclone

check.go implements checksum-manifest parsing, duplicate checksum-line detection and download-based verification. copy.go accounts for backend features. An acknowledged transfer and an independent destination read are different evidence.

Snapshot [2884f218a14f](https://github.com/rclone/rclone/commit/2884f218a14ffca51dee2b29eca395b1e4c0d020), tag v1.76.0. License evidence: MIT.

- [fs/operations/check.go](https://github.com/rclone/rclone/blob/2884f218a14ffca51dee2b29eca395b1e4c0d020/fs/operations/check.go)
- [fs/operations/copy.go](https://github.com/rclone/rclone/blob/2884f218a14ffca51dee2b29eca395b1e4c0d020/fs/operations/copy.go)
- Open issue: [s3: read MD5 checksums from custom metadata fields](https://github.com/rclone/rclone/issues/10516)
- Closed issue: [Checksum support for crypted remote (--cryptsum maybe)](https://github.com/rclone/rclone/issues/1712)

## Open questions and test plan

No comparative measurements yet for memory, throughput, interruption recovery, scalability, audiovisual equivalence or account completeness. A report in an issue is evidence of a reported case, not evidence that the pinned version still fails. Use synthetic sidecars split across parts, repeated names and differing GPS, interrupted transfers, truncated archives and Live/Motion pairs. Compare output mappings, independently read SHA-256, elapsed time and peak memory on identical input and destination before publishing performance claims.

## Name search

GitHub repository-name search returned only this project; the exact crates.io API endpoint for archiveferry returned HTTP 404. These searches cover two namespaces on the consultation date. Trademark clearance and other registries remain open.

## Paired storage experiment

The first measured comparison used 1,000 distinct synthetic JPEGs with their original JSON files. Both tools produced byte-identical media for this fixture. The count of raw JSON documents preserved in the destination differed under the selected policies. See the [method, release digest, timings and limits](../../benchmarks/README.md).
