# Development

## Supported build environment

Use Windows x64 and the `x86_64-pc-windows-msvc` Rust toolchain, Rust 1.99 or later, Visual Studio C++ build tools and a Windows SDK containing `rc.exe`.
The manifest pins dependencies and retains local patched Slint and Symphonia sources; keep those patches and their licenses.
The build selects the MSVC/SDK environment through `cc`; `RC` may explicitly select the resource compiler.
First use needs crates.io access; offline mode needs the complete locked dependency cache.

## Ordinary application

From the repository root in PowerShell:

```powershell
.\dev\scripts\local-build.ps1
.\dev\scripts\local-build.ps1 -Action check
.\dev\scripts\local-build.ps1 -Action test -Test storage_settings
```

The test command is an example of explicit target selection, not a claim that its full target currently passes.
Inspect each test's declared path, feature flags, fixtures and side effects before running it.
Add `-Offline` for a cached build or check.
The script derives the repository root from its own location, sets Cargo home, target, intermediates and temporary directories below `local-private/build/`, passes `--locked` and propagates Cargo failure.
Build/check select `--bin Kouphonic`; test requires one explicit root integration target.
The ordinary compile path leaves native staging to the local Release workflow, and does not run the standalone decoder crate's targets or reconstruct native images.

Cargo's project configuration defaults to `local-private/build/target`, and the ordinary debug image is `local-private/build/target/debug/Kouphonic.exe` with the default host target.
The ordinary script explicitly sets `CARGO_TARGET_DIR`; direct Cargo invocations must also account for inherited target-directory, target-triple and toolchain overrides.
Keep generated state below `local-private/` and use a fresh run directory when evidence must not be overwritten.
The root manifest disables automatic example/test discovery; preserve explicit target names and feature gates.
Do not use a broad all-target or all-feature command as a substitute for selecting a meaningful check.

Run the following PowerShell command to build the local Release installation with its matched decoder runtime.

```powershell
.\dev\scripts\local-build.ps1 -Release
```

This requires Python 3.12 or later and the exact retained runtime inputs described below.
The workflow builds and stages a fresh candidate, then verifies native profile admission and synthetic file and folder imports before updating `local-private/build/target/release/Kouphonic.exe` and its adjacent `native/ffmpeg` runtime.
The installation keeps its existing `data/` directory, and Windows may require the running executable to exit before replacement.
Add `-CompileOnly` when you intentionally need only the Cargo build, for example in a checkout without the retained native inputs.

## Public build profiles

From the repository root in PowerShell:

```powershell
.\dev\scripts\local-build.ps1 -Profile public-x64
.\dev\scripts\local-build.ps1 -Profile public-x64-v3
```

Both [Cargo profiles](../.cargo/config.toml) inherit Release settings and use `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, and `panic = "unwind"`.
The script selects `x86_64-pc-windows-msvc`, builds with the `portable` feature and static CRT, and sets the Rust CPU target for the selected profile.
It supplies its own Rust compiler flags for these profiles, remaps paths under the checkout and build root, and disables linker debug records for the final executable.
The release executable build requires Python 3.12 or later for the publication checks.
Kouphonic's build script validates the repository URL after Cargo applies its environment configuration and writes the validated value to the application build input.
Set `KOUPHONIC_PUBLIC_REPOSITORY_URL` in the build process environment to include the publisher-approved GitHub link in Settings → About.
The variable accepts an HTTPS GitHub repository URL with an optional `.git` suffix.
When the variable is unset, the build omits the GitHub button.
Kouphonic embeds its UI assets, and its build script rejects Slint modes that use local source or asset paths.
Keep previous linker PDBs and other Cargo products under `local-private/`, where they can contain toolchain paths and local account names.

| Profile | Rust CPU target | Intended use |
| --- | --- | --- |
| `public-x64` | `x86-64` | Default download for Windows x64 compatibility |
| `public-x64-v3` | `x86-64-v3` | Optional download for CPUs supporting the x86-64-v3 instruction set, including AVX2, BMI2 and FMA |

Each command stages the FFmpeg runtime matching the active native source graph next to a fresh candidate under `local-private/build/evaluation-<profile>-<run>/` and verifies startup and synthetic imports on a separate copy.
It checks the executable and all staged runtime DLLs for local identities, credential patterns, unreviewed email addresses, UNC shares and CodeView paths.
The command prints the candidate executable path after verification passes and records the check under `local-private/verification/evaluation-<profile>-<run>/`.
Use `Kouphonic.exe --check-installation` on an extracted copy to report the active application native graph and its loaded DLL origins at startup.
For a public checkout, pass the downloaded Windows ZIP for a release that uses the same native graph.

```powershell
.\dev\scripts\local-build.ps1 -Profile public-x64 -RuntimeZip 'C:\Downloads\Kouphonic-1.0.0-windows-x64.zip'
```

The script verifies all four DLL names, sizes and hashes against the checkout's active graph before copying those images.
Without `-RuntimeZip`, keep the four matching DLLs under `local-private/native-builds/runtime/<uppercase source-set SHA-256>/` for the current graph.
Both staging routes require Python 3.12 or later.
See [native source and configuration](NATIVE_SOURCE_PROVENANCE.md) for the selected 1.0.0 graph and the corresponding inputs.
Run the v3 staging command on a host with x86-64-v3 support because the check executes that binary.

Add `-CompileOnly` for the Cargo executable at `local-private/build/target/x86_64-pc-windows-msvc/<profile>/Kouphonic.exe`, or use `-Action check` to type-check the selected configuration.
`-Offline` is available with a complete locked dependency cache.
Use `-Profile` by itself to select a public profile and `-Release` to select the ordinary local Release workflow.
See [distribution qualification](domains/portable-delivery.md#distribution-qualification) for the checks required before packaging or publishing a candidate.

## Development layout

Paths below are relative to the repository root and are independent of its drive or parent directory.
Public scripts, explicit tests, diagnostics and the current native harness remain under `dev/`.
Generated state and retained private inputs use the ignored layout below.

| Directory | Purpose |
| --- | --- |
| `local-private/build/` | Cargo cache, target products, intermediates and build temporary files |
| `local-private/verification/<fresh-run>/` | New check outputs and receipts |
| `local-private/fixture-maps/<fresh-run>/` | Verified fixture extraction and mapping outputs |
| `local-private/native-builds/<fresh-run>/` | Native reconstruction candidates |
| `local-private/preserved/` | Original private evidence, fixture archives, native SDK/configuration/runtime inputs and historical namespaces |

The ordinary application build creates its own output directories and does not require the private archive.
Python-based fixture, native audit and staging tools require Python 3.12 or later; individual tools may have additional prerequisites.
When retained private inputs are available, `dev/scripts/connect-private-inputs.ps1` connects twelve ignored compatibility junctions below `dev/` and `native/build-inputs/` to storage within this repository.
Rerun that script after relocating the root, before using a workflow that requires those inputs.
It refuses missing private directories or existing non-junction paths rather than replacing them.
In particular, `dev/target` exposes preserved historical products; new builds use `local-private/build/target`.
Compatibility junctions are optional for ordinary source development and do not make private inputs available in a public checkout.

## Runtime and storage

Application state belongs below the resolved executable installation root, including settings, database, journals, caches, logs and application temporary files.
A development executable therefore creates application state below its own installation directory; the source directory and current working directory do not grant fallback storage authority.
Denied or incompatible state must remain intact and fail visibly.
Startup is silent unless saved autoplay and a valid queue permit playback; device tests need separate explicit authorization.

The optional host expects its exact approved runtime graph under `native/ffmpeg` relative to the executable.
The Cargo compile does not reconstruct this graph, and local staging does not establish its distribution packaging.
Without admitted native runtime, native-only profiles are unavailable; independent routes retain their own admission rules.
Review the [decoder contract](domains/decoder-runtime.md) and [native host guide](../native/optional-ffmpeg/README.md) before working on it.
Use `-Release -RuntimeZip <path>` to supply the matching DLLs for the ordinary local Release installation.
When exact retained runtime inputs are available, build and verify a fresh local evaluation installation with:

```powershell
.\dev\scripts\local-evaluation.ps1 -Offline
```

Omit `-Offline` if the locked dependencies are not cached.
Use `-Release` to stage an optimized image for performance evaluation.
The [staging tool](../dev/scripts/stage-matched-runtime.py) checks the exact runtime identities and refuses differing existing images.
It runs a byte-identical copy in a fresh verification directory through original startup, requires the full native codec mask, and checks actual SQL commits from importing a synthetic WAV file and a folder containing synthetic WAV and FLAC.
Keep the verification copy and its logs as evidence, and use the separate evaluation installation only when the staging receipt records a passing import check.
A source-policy mismatch can compile but reduces runtime codec admission.
The evaluation workflow checks the active source binding before building and records any mismatched file in its verification log.
Review changed bound sources and prepare an explicit successor policy before rebuilding.
The check does not open the UI or an audio endpoint.
This local evaluation workflow does not establish a distribution package.

## Native candidate reconstruction

Native reconstruction is a separate development workflow requiring Windows x64 MSVC, CMake, MSYS2 bash, matching make/NASM tools and appropriate patched FFmpeg/Opus source and SDK inputs.
The adapter build uses `FFMPEG_DIR` for its SDK and `FFMPEG_MATCHED_SOURCE` for corresponding source, plus libclang/bindgen prerequisites.
Inspect retained scripts and provenance before invoking them: historical captured configuration may contain obsolete absolute paths and is not a verified clean-machine recipe.
Some historical native scripts require a path without spaces or shell metacharacters.
Keep candidate SDK and DLL outputs in fresh `local-private/native-builds/` directories, test outputs in fresh `local-private/verification/` directories, and preserve the ordinary approved graph.

An adapter build, direct FFmpeg synthetic smoke or test-only graph manifest does not grant ordinary runtime authority.
The host binds exact images, sources, configuration and a compiled admission policy; arbitrary DLL, header, PATH or CWD substitution is unsupported.
See [portable delivery](domains/portable-delivery.md) and [licensing](LICENSE_AND_DISTRIBUTION.md) for the additional distribution work.

## Tests and fixtures

Root integration tests are selected with the ordinary script.
Run `cargo test --locked --lib decoder_provider::native_reservation` with the local build paths below to exercise the application's shared ledger and reporting.
The `native_resource_reservation_20261102` integration target exercises reservation geometry independently.
For Debug library tests that instantiate `MainWindow`, set `RUST_MIN_STACK=8388608` in the test process environment so the generated Slint window fits on the Rust test threads.
The standalone `eq_closed_composition` and `eq_gate_a_composition` diagnostics require `--features original-startup-eq-diagnostics` and take their own arguments after `--`.
Run them by explicit target with the original fixture and runtime prerequisites for the selected mode.
Decoder-core targets are separate: `decoder_foundation`, `decoder_expansion` and `decoder_expansion_repair` in `crates/decoder-core/Cargo.toml`.
For example, after inspecting prerequisites:

```powershell
$projectRoot = (Get-Location).Path
$env:CARGO_HOME = Join-Path $projectRoot 'local-private/build/cargo-home'
$env:CARGO_TARGET_DIR = Join-Path $projectRoot 'local-private/build/target/selected-decoder-check'
$env:CARGO_BUILD_BUILD_DIR = Join-Path $projectRoot 'local-private/build/intermediates/selected-decoder-check'
$env:TEMP = Join-Path $projectRoot 'local-private/build/tmp/selected-decoder-check'
$env:TMP = $env:TEMP
New-Item -ItemType Directory -Force $env:CARGO_HOME, $env:CARGO_TARGET_DIR, $env:CARGO_BUILD_BUILD_DIR, $env:TEMP | Out-Null
# Set fixture variables required by the selected test before invoking it.
cargo test --locked --manifest-path crates/decoder-core/Cargo.toml --test decoder_foundation <test-name>
```

`KOUPHONIC_DECODER_FOUNDATION_FIXTURES` supplies the absolute foundation fixture root where required.
Other harnesses may require a distinct mapped root; historical variable names containing `D` do not select a particular drive.
The D07, D08, D51, D59 and D67 unit tests use the [checked-in decoder regression inputs](../dev/tests/fixtures/decoder-regressions/README.md) and need no fixture environment variables.
Use `python -B dev/scripts/check-decoder-closure.py --public-only` to verify their hashes and per-file size budget from a source checkout.
Use `--historical-counts` with the full closure audit to check the original D59 count files separately.
If the original table contains absolute Windows keys, also pass its recorded root as `--historical-workspace`.
Generate the long-position MP3 and Vorbis carriers and independent PCM windows with `python -B dev/scripts/generate-decoder-late-position.py --output local-private/fixture-maps/late-position`.
Set `KOUPHONIC_LATE_FIXTURES` to the absolute output directory and run `cargo test --locked --release --manifest-path crates/decoder-core/Cargo.toml --test decoder_late_position_20261025`.
The generator takes a local FFmpeg executable with libmp3lame and libvorbis and records the identities of that executable, the media and the PCM windows.
Larger synthetic media and independent PCM oracles are retained privately and are not assumed present in a public checkout.
See [evidence and fixtures](EVIDENCE_AND_FIXTURES.md) for identity checks, mapping rules and diagnostic prerequisites.
Keep original expected bytes, hashes and failed results; do not regenerate an oracle merely to make a test pass.
The `decoder_provider` integration target generates the D51 AIFC cases at runtime and tests them by default.
The historical rate-floor and Vorbis cases remain explicit diagnostics against their reviewed synthetic fixtures.
After mapping the exact media and independent references, set `KOUPHONIC_D_WORKSPACE` to the mapped root and use `cargo test --locked --test decoder_provider <test-name> -- --ignored` with the local build environment above.
The rate-floor test also requires `KOUPHONIC_I_RATE_MATRIX` to point to the reviewed case table.
The Vorbis tests verify the identity of the mapped `TAIL_CASES.tsv` table before selecting any inputs.
Run `dev/scripts/native-allocation-foundation-20261103.ps1` for the three joined C and Rust controls recorded as ignored in the Cargo integration target.
The C/Rust fixture sources live under `dev/tests/support/native_allocation_foundation_20261103` and the script finds the installed MSVC development environment through Visual Studio Installer.
The historical S1A measurement cases require `--features historical-s1a-host-controls` and the exact original diagnostic DLL graph, synthetic fixtures and any recorded case arguments.
Each case runs in a fresh process with its matching `KOUPHONIC_S1A_RUNTIME`, `KOUPHONIC_S1A_VERIFY_GRAPH` and `KOUPHONIC_S1A_ROOT` because the test pins its DLLs until process exit.
These cases preserve fixed allocation measurements from their original graph.
The synthetic S1A close controls use fake ABI callbacks with ordinary Cargo features and a fresh `KOUPHONIC_S1A_WORK` directory.
Select one exact test per process with `cargo test --locked --lib <fully-qualified-test-name> -- --ignored --exact`.
The Opus and ALAC inspection authority controls use a copy of the test executable staged with the current approved DLLs under its own `native/ffmpeg` directory.
Pass the mapped project-layout root containing the hash-verified synthetic inputs in `KOUPHONIC_NATIVE_CALLBACK_FIXTURES` and select each ignored inspection test in its own process.
The controls check that an inspection source cannot read playback PCM or seek, and that the original owner can close it and release its lease.
Legacy controls that drive the historical native finalization path also require the matching feature configuration and private compile-time artifacts described in [evidence and fixtures](EVIDENCE_AND_FIXTURES.md#diagnostic-prerequisites).
The synthetic original phase-owner test uses the same exact-test command with ordinary Cargo features and no candidate inputs.

### Native application tests

Run each device or window test in a fresh copy of the libtest executable's installation and reuse its own `data/` directory for outputs.
Keep the default output and system volume unchanged and run real output cases sequentially.
The `native_session_owner_480_2400_silence` and related historical geometry witnesses need the endpoint and tuple declared in their harness.
The full-application live EQ test creates a disposable two-track queue and uses generated silent WAVs.
Set `KOUPHONIC_NORMAL_RECEIPT` to a fresh absolute path below the test installation's `data/` and select `normal_qualification_fixed_four_cases` explicitly.
The Winit EQ test requires an interactive Windows desktop and the explicit `KOUPHONIC_U_NATIVE_OPT_IN=three-cycles-v1` selector.
For `one_synthetic_flac_direct_import`, generate a fixture using `python -B dev/scripts/recipient-fixture.py --output local-private/verification/flac-import-fixture`.
Set `KOUPHONIC_TEST_SYNTHETIC_FLAC` to the absolute path of that `recipient.flac` and stage the approved DLL graph alongside the test executable as above.
This test verifies a first import, an unchanged repeat import and exact source bytes after application shutdown.

## Native source audit and synthetic controls

The [native profile audit](../dev/scripts/verify-native-profile.py) checks the selected decoder policy's source identities without native playback or private fixtures.

```powershell
python -B dev/scripts/verify-native-profile.py --audit-only
```

The [native control runner](../dev/scripts/verify-native-profile.ps1) additionally builds the explicit `application_native_smoke` harness and runs six synthetic cases with 36 PCM/count/seek/EOF checks:

```powershell
.\dev\scripts\verify-native-profile.ps1 -RunName <fresh-run> -Offline
```

The runner requires the retained fixtures, independent references and historical fixture expectation from `local-private/preserved/`.
It runs the current policy with the four matched DLLs from the active graph and records both the current runtime and the original fixture expectation.
It retains fresh output under `local-private/verification/<fresh-run>/`, waits for the original process to exit and does not open a physical audio endpoint or GUI.
An identity-only audit, a synthetic native control and ordinary application playback establish different scopes.
See [verification](VERIFICATION.md) for reporting requirements.

## Changing dependencies or notices

`build.rs` compares Cargo metadata and the active native source set with compiled notice bindings.
A mismatch is an audit boundary, not a reason to copy hashes blindly.
Collect and review the new locked Windows dependency graph, original license expressions, exact notice texts, patched source and native correspondence before updating bindings.
See [license and distribution](LICENSE_AND_DISTRIBUTION.md) and the [notice inventory](../assets/licenses/README.md).
