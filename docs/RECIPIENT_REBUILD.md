# Recipient source rebuild

This narrow Windows x64 MSVC route rebuilds a recipient's own executable and compatible native graph from delivered preferred source.
The delivered executable retains its compiled hash-locked loader; a changed DLL is admitted by the recipient's separately rebuilt executable after explicit graph, notice and successor-policy generation.
No publisher credential or private evidence is required by these tools.
This route does not establish legal qualification, clean-Windows packaging, complete codec coverage or permission to publish.

## Complete source layout

The source packet must contain the application, local patched crates, all locks/assets/scripts, the complete registry `vendor/`, plain preferred FFmpeg and Opus sources at `native/build-inputs/source` and `native/build-inputs/opus-source`, and the adapter's frozen preferred build input at `third-party/adapter-input`.
The adapter input contains its native workspace plus the actual shared parser and declared development source paths.
This separate adapter snapshot breaks the otherwise circular relationship between an adapter hash and the application's compiled graph containing that hash.
Edit that supplied snapshot when modifying the adapter; the application's native host remains in `native/optional-ffmpeg`.
Preserve original source notices, local modifications, ownership and all prior policy files.
Do not substitute a same-version registry crate for a local preferred patch.

## Tools and scope

Install Windows x64 MSVC, a Windows SDK, the recorded Rust toolchain, CMake, MSYS2 bash/core utilities, make, NASM and libclang.
Pass their actual locations explicitly; the tools do not retrieve SDK/runtime binaries or discover historical private inputs.
Native source/output roots currently require paths without spaces or shell metacharacters; tool executable paths may contain spaces.
Use fresh run names and keep generated state in the source tree's `local-private/` areas.
Inspect the generated tool/version/input records when selecting another toolchain; matching upstream version numbers alone do not establish matching layouts.

## Build the modified library and adapter

From the complete source root, supply the tool locations below as PowerShell variables.
`$Cargo` and `$Rustc` should name the actual toolchain executables rather than an ambiguous toolchain selector.

```powershell
python -B dev/scripts/recipient-native.py --ffmpeg native/build-inputs/source --opus native/build-inputs/opus-source --vsdevcmd $VsDevCmd --cmake $CMake --bash $Bash --make $Make --nasm $Nasm --run-name my-native --version-suffix recipient-local --jobs 4
if ($LASTEXITCODE -ne 0) { throw 'Native rebuild failed; preserve its output' }
$Native = (Resolve-Path local-private/native-builds/my-native).Path
python -B dev/scripts/recipient-adapter.py --native $Native --source third-party/adapter-input --libclang $LibClangDirectory --cargo $Cargo --rustc $Rustc --run-name my-adapter
if ($LASTEXITCODE -ne 0) { throw 'Adapter rebuild failed; preserve its output' }
$AdapterRun = (Resolve-Path local-private/native-builds/my-adapter).Path
$Adapter = Join-Path $AdapterRun 'target/x86_64-pc-windows-msvc/release/kouphonic_ffmpeg_adapter.dll'
```

The optional version suffix makes a harmless observable change to `av_version_info()` while preserving numeric ABI versions.
The source-only bootstrap builds patched avutil without libopus, builds static patched Opus, then configures and builds the final FFmpeg graph using the newly produced import library for detection.
Final DLL and import-library identities, generated configuration, compiler/SDK input supersets, build products, commands, logs and actual process exits are retained.
CODE/DATA classification comes from each produced DLL and is reconciled with its DEF before generating and auditing its MSVC import library.
The adapter's matched internal-header/layout probes remain enabled.
The runtime graph contains the adapter, avcodec, avformat and avutil; an SDK's swresample output is not automatically a runtime dependency.

The native builder uses the reviewed full notice-span inventory in `assets/licenses/native-source-notices.json`.
It records upstream LGPL-2.1-or-later, GPL-3.0-only project additions and the selected GPL-3.0-only combined work separately.
Its reporting-only configure change retains original notices and corrects the generated/runtime license description without enabling optional GPL codecs.
If recipient edits change a notice-bearing source file, review the changes and run `recipient-native-notices.py` to preview, then `--apply` to refresh local source hashes/ranges while preserving every recorded original notice text.
New or removed notice text and changed native object selection need a new explicit source/license review rather than an inferred grant.

## Generate a recipient identity

Build the existing read-only PE inspector from delivered source with local Cargo/target/TEMP directories and the supplied vendor configuration.
Select only `ffmpeg_backend_probe` in the native workspace.

```powershell
$BuildRoot = Join-Path (Get-Location).Path 'local-private/build/recipient-inspector'
$env:CARGO_HOME = Join-Path $BuildRoot 'cargo-home'
$env:CARGO_TARGET_DIR = Join-Path $BuildRoot 'target'
$env:CARGO_BUILD_BUILD_DIR = Join-Path $BuildRoot 'intermediates'
$env:TEMP = Join-Path $BuildRoot 'tmp'
$env:TMP = $env:TEMP
New-Item -ItemType Directory -Force $env:CARGO_HOME,$env:CARGO_TARGET_DIR,$env:CARGO_BUILD_BUILD_DIR,$env:TEMP | Out-Null
& $Cargo build --locked --offline --manifest-path native/optional-ffmpeg/Cargo.toml -p kouphonic-ffmpeg-host --bin ffmpeg_backend_probe
if ($LASTEXITCODE -ne 0) { throw 'Inspector build failed' }
$Inspector = Join-Path $env:CARGO_TARGET_DIR 'debug/ffmpeg_backend_probe.exe'
```

Choose an unused successor revision greater than the currently selected revision; preserve all predecessors.
Set `$Revision` and a distinct `$SetId` explicitly.

```powershell
python -B dev/scripts/recipient-bind.py --native $Native --adapter $Adapter --adapter-receipt (Join-Path $AdapterRun 'adapter-result.json') --inspector $Inspector --revision $Revision --set-id $SetId
if ($LASTEXITCODE -ne 0) { throw 'Recipient binding failed' }
python -B dev/scripts/recipient-bind.py --native $Native --adapter $Adapter --adapter-receipt (Join-Path $AdapterRun 'adapter-result.json') --inspector $Inspector --revision $Revision --set-id $SetId --check
if ($LASTEXITCODE -ne 0) { throw 'Recipient binding is not byte-identical' }
python -B dev/scripts/recipient-notice-audit.py --root . --cargo $Cargo --run-name my-notice-audit
```

The binder checks exact preferred source/build receipts, creates a complete PE graph and reviewed notice binding, and generates a new application source-policy file using the preserved profile predicate.
It rejects new unreviewed OS classifications and forwarded native exports.
It does not automatically relax ABI, allocator, ownership, geometry or resource checks to fit values reported by a DLL.
The notice audit uses delivered source, exact text objects and locked offline Cargo metadata/tree selections; it does not require the historical private audit runs.
It checks the existing catalog's selected normal/no-proc-macro scope and the separately retained generated Slint widget source.
It is an identity audit, not proof of semantic attribution completeness or linker retention.

## Build and demonstrate ordinary admission

```powershell
python -B dev/scripts/recipient-application.py --native $Native --cargo $Cargo --rustc $Rustc --run-name my-application
if ($LASTEXITCODE -ne 0) { throw 'Recipient application build failed' }
$Proof = Join-Path (Get-Location).Path 'local-private/build/my-application/target/x86_64-pc-windows-msvc/release/application_native_smoke.exe'
python -B dev/scripts/recipient-proof.py --native $Native --adapter $Adapter --exe $Proof --version-suffix recipient-local --run-name my-proof
if ($LASTEXITCODE -ne 0) { throw 'Recipient proof failed; retain its logs' }
```

The application builder selects the locked offline portable `Kouphonic` binary and the separately declared ordinary-engine proof harness, with static CRT flags and a fresh Cargo home.
It records complete source-input and output identities and checks that source stayed unchanged during compilation.
The proof creates mathematical PCM and verbatim FLAC using pure Python, then uses the ordinary admitted application decoder through existing engine/worker controls and a deterministic output sink.
It checks six PCM/count/seek/EOF legs, the modified library version and native license APIs, original owner joins, zero remaining native allocation debt, and refusal of a same-size unbound DLL change before decoder entry.
It opens no physical audio endpoint and does not run the UI.
This is one synthetic FLAC profile; it does not qualify all admitted codecs or physical playback.

## Export and preserve correspondence

```powershell
python -B dev/scripts/recipient-export.py --output local-private/native-builds/my-source-export --vendor vendor --ffmpeg (Join-Path $Native 'ffmpeg-source') --opus (Join-Path $Native 'opus-source') --adapter-input third-party/adapter-input
```

The exporter copies complete declared source areas, exact preferred native/adapter inputs and vendor files, preserves legitimate source directories named `target`, rejects reparse inputs, and verifies source/copy identities.
It omits private evidence, compatibility junctions, build caches, personal media and developer tools.
The source manifest and actual build/proof receipts identify this recipient build; they do not grant publisher qualification to the changed graph.
Keep original failed attempts and pristine delivery files separate from consumed proof installations.
Final source/binary pairing, all required notices and modification records, CRT/payload review, clean-Windows checks and an actual corresponding-source delivery route remain release-owner responsibilities.
No push, upload or publication follows from this workflow.
