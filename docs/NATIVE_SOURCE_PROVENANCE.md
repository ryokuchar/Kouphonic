# Kouphonic 1.0.0 native runtime source and configuration

The selected runtime set `kouphonic-1.0.0-windows-x64-source-r2` consists of an adapter and three FFmpeg libraries built from the preferred source supplied with this release.
The host binds these four files to the application at startup.
The [active graph](../native/optional-ffmpeg/host/src/source-set.json) records each DLL's size, SHA-256 and PE dependency information.

| Component | Preferred source and build input |
| --- | --- |
| FFmpeg 8.0.3 | [Modified FFmpeg tree](../native/build-inputs/source) based on [upstream n8.0.3](https://github.com/FFmpeg/FFmpeg/tree/8ae0b34901ba60a802f183ee75a250a9fc3e09a5), with the [complete preferred source inventory](../native/recipient-correspondence/ffmpeg-source-used.json). |
| Opus 1.6.1 | [Modified Opus tree](../native/build-inputs/opus-source) based on the [upstream release](https://github.com/xiph/opus/releases/tag/v1.6.1), with the [preferred source inventory](../native/recipient-correspondence/opus-source-used.json). The allocator changes are in `celt/os_support.h` and `src/opus.c`, and Opus is linked into avcodec. |
| Kouphonic FFmpeg adapter | The `third-party/adapter-input` snapshot in the corresponding-source ZIP, with the [exact adapter build input inventory](../native/recipient-correspondence/adapter-source-input.json). Build with `source-lifecycle` and the checked Windows x64 MSVC configuration. |

The [build configuration](../native/recipient-correspondence/build-config.json) and [path-free build identity](../native/optional-ffmpeg/host/src/recipient-build.json) record the selected options, tools and receipts.
The native build used MSVC 19.52.37029, VC toolset 14.52.37025, Windows SDK/UCRT 10.0.26100.0 and Rust 1.99.0 for the adapter.
The build remaps compiler-expanded source locations and uses build-relative FFmpeg configure paths in the runtime configuration strings.
The native link trace records `LIBCMT.lib`, `libucrt.lib` and `libvcruntime.lib` along with Windows import libraries.
The runtime payload contains the four DLLs listed in the active graph.
The build's `swresample-6.dll`, import libraries, SDK headers, compiled objects and tools stay outside the runtime payload.

The source-only build creates avutil first, uses that import library to build the modified static Opus library, and then builds the final FFmpeg graph and the corresponding adapter.
The rebuild guide supplies the recipient commands and the binding required to run an independently rebuilt compatible graph.
See the [recipient rebuild guide](RECIPIENT_REBUILD.md) and [import-library audit](../native/recipient-correspondence/final-import-audit.json).

On 2026-12-11 the preferred FFmpeg `configure` source was updated to report the combined GPL-3.0-only work while retaining upstream FFmpeg's LGPL-2.1-or-later notices and the original optional codec selection.
The [reporting-only patch](../native/recipient-correspondence/license-reporting-change.json), [native license selection record](../native/recipient-correspondence/native-license-selection.json) and [source-level notice inventory](../assets/licenses/README.md) preserve those details.
The Opus BSD terms and corresponding source remain available in the supplied tree.

Refer to the [distribution contract](LICENSE_AND_DISTRIBUTION.md) for the final application CRT and delivery review.
