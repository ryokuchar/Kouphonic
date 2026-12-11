# FFmpeg decoder correctness source

The exact patch applies to the official FFmpeg 8.0.3 archive with SHA-256 `6136812EA6D4E68BDBA27E33C2A94382711CDF4F8602FFEF056FF792BD6F9818`.
The patch preserves parser density-guard removal and the explicit 16 MiB FIFO bound.
Its FLAC-local numeric reader accepts canonical seven-byte variable sample numbers below 2^36, rejects overlong, truncated or invalid continuation codes and keeps fixed frame numbers below 2^31.
Generic UTF-8 handling and the public ABI are unchanged.

The patch and separately displayed `flac-number.txt` contribution are LGPL-2.1-or-later, consistent with the affected FFmpeg files.
The application and project build/verification scripts remain GPL-3.0-only.
Preserve the patch, native preferred source, configuration, notices and exact admitted image identities together.

Use the [development guide](../../docs/DEVELOPMENT.md) for current reconstruction prerequisites and the [decoder contract](../../docs/domains/decoder-runtime.md) for admission boundaries.
Historical build receipts, alternate tuple environments and independent oracle records are private evidence, not current reconstruction or release approval.
Official libFLAC and the CC0 IETF corpus are independent verification inputs, not production dependencies or shipped runtime components.
