# Portable delivery

## Runtime layout and build constraints

The resolved executable installation root owns application settings, database, journals, caches, logs and temporary state.
Native runtime nodes live under `native/ffmpeg` relative to that executable.
The optional host validates its exact approved graph; libopus is statically incorporated in the retained FFmpeg build.
Portable builds require Windows x64 MSVC and static CRT; do not combine the portable and legacy-diagnostics features.
Preserve compiler/resource selectors and exact source, configuration, notices and binary identities.

## Local evaluation

Use the [development guide](../DEVELOPMENT.md#runtime-and-storage) for the ordinary named build and exact-graph local staging tool.
Generated state belongs under ignored `local-private/`; compatibility paths expose preserved inputs and are not output destinations.
The local Release workflow stages the exact active native graph and checks synthetic imports before updating the local executable.
Cargo compilation alone does not reconstruct or stage native images.
Keep pristine delivery candidates separate from consumed test copies.

The [`public-x64` and `public-x64-v3` build profiles](../DEVELOPMENT.md#public-build-profiles) produce separately staged static-CRT application candidates using the same active native graph.
Use `public-x64` for the compatibility candidate and label `public-x64-v3` with its CPU requirement.
Verify each candidate with its full runtime on the Windows and CPU configurations it is intended to support.

## Distribution qualification

A local build, local runtime staging or historical assembly does not establish clean-Windows packaging, complete attribution, corresponding source or relinking/replacement.
Verify dependencies, permissions, source correspondence and notices before packaging.
Exclude system fonts, SDKs, developer caches and personal music from runtime payloads.
See [license and distribution](../LICENSE_AND_DISTRIBUTION.md) and [verification](../VERIFICATION.md) for distribution review requirements.
