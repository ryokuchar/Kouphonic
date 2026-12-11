# <img src="assets/icons/app-icon-grad.svg" height="40" align="top"> Kouphonic

Kouphonic is a Windows-first music player built with Rust and Slint, licensed under GPL-3.0-only.

It brings a local music library, playlists, independent playback queues, configurable metadata fields, embedded artwork, lyrics, equalizer profiles and ReplayGain into a desktop interface.
Music files and tags are read-only; application data stays beside the executable under its resolved installation root.

<img src="docs/screenshots/artwork-collapsed.png" alt="Kouphonic with the track list and artwork in the side panel" width="49%" /> <img src="docs/screenshots/artwork-expanded.png" alt="Kouphonic with expanded artwork and lyrics" width="49%" />

## Playback support

The source includes WASAPI Shared and Exclusive output, keyboard-accessible controls, a tray presence and Windows media-control integration.
Format support is restricted by explicit container, profile, layout and integrity checks; a recognized extension does not guarantee playback.
See the [format admission table](docs/domains/decoder-runtime.md#selection-and-support-scope) before evaluating a build.

## Download

Download the portable Windows x64 ZIP from [GitHub Releases](https://github.com/ryokuchar/Kouphonic/releases/latest).
Extract the full ZIP to a writable folder and run `Kouphonic.exe`.
Settings and library data are stored in `data/` beside the executable.

## Build on Windows

Use Windows x64 with the MSVC Rust toolchain, Rust 1.99 or later, Visual Studio C++ build tools and a Windows SDK containing the resource compiler.
The locked dependencies need crates.io access on first use.
From the repository root in PowerShell:

```powershell
.\dev\scripts\local-build.ps1
```

The ordinary script builds the explicitly named `Kouphonic` binary with `--locked` and keeps development outputs under the ignored `local-private/build/` directory.
Add `-Offline` only after the dependencies are cached.
See the [development guide](docs/DEVELOPMENT.md) for compilation checks, selected tests, environment overrides and native-runtime prerequisites.
The ordinary application build does not rebuild or stage the optional FFmpeg runtime.

Use the [public build profiles](docs/DEVELOPMENT.md#public-build-profiles) to build a Windows x64 compatibility candidate or an x86-64-v3 candidate for supported CPUs.

## Design

- SQLite workers own library data, membership and durable settings acknowledgments.
- Slint presents bounded, revision-stamped models while file, image and decode work stays off the UI thread.
- Decoder and audio owners preserve source precision, consumed playback position and resource ownership through cancellation and shutdown.
- An optional FFmpeg host admits an exact native graph; replacing DLLs arbitrarily is unsupported.

Read the [architecture](docs/DESIGN.md), [product requirements](docs/REQUIREMENTS.md) or [documentation index](docs/README.md) for more detail.
Contributors should start with the [development guide](docs/DEVELOPMENT.md) and the contract for the area they change.
Automation instructions are in [AGENTS.md](AGENTS.md).

## License

Kouphonic is [GPL-3.0-only](LICENSE).
Dependency licenses, patched-source obligations and distribution requirements are described in [license and distribution](docs/LICENSE_AND_DISTRIBUTION.md).
System fonts, SDKs, developer caches and personal music are not runtime redistribution assets.
