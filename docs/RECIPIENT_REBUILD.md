# Recipient source rebuild

## Verify the downloads

Download the Windows ZIP, corresponding-source ZIP and `SHA256SUMS.txt` from the same [GitHub Release](https://github.com/ryokuchar/Kouphonic/releases/latest).
Use `Get-FileHash -Algorithm SHA256 <path-to-zip>` on each ZIP and compare its hash with the line for that filename in `SHA256SUMS.txt` before extracting.
GitHub also offers automatically generated source archives containing the tagged Git tree.
Choose the named `corresponding-source.zip` asset for the bundled Cargo registry dependencies and frozen adapter inputs.

With Python 3.12 or later, run the checker from a Git checkout or from the extracted source of a release that includes it.
Set the variables below to the paths of the three downloads.

```powershell
python -B dev/scripts/verify-release.py --source $SourceZip --runtime $WindowsZip --sums $Checksums
if ($LASTEXITCODE -ne 0) { throw 'Release ZIP verification failed' }
```

The checker verifies each source archive entry against `SOURCE-EXPORT.json`, the project manifest against the build record, and the EXE and four DLLs against the build record and native graph.
To compare the project manifest against Git, add `--git-repository <clone> --git-ref <release-tag>` using a clone with that tag.
For the published `v1.0.0` assets, use `--git-ref 424705d20cb60890fee14ee322cda955f157fd69` because that build preceded the documentation and screenshot update used for the tag.
That release's current source ZIP includes the original project manifest and build record, plus refreshed documentation listed in the export manifest.
The SHA-256 checks establish consistency with the published checksums and records.

## Rebuild the application with the supplied DLLs

For application changes that leave the selected decoder source and graph bindings intact, use the matching release DLLs with an offline application build.
The `-RuntimeZip` option is available in the revised package and current checkout.
Install Visual Studio C++ build tools, a Windows SDK with `rc.exe`, Python 3.12 or later, and the Rust toolchain named in `RELEASE-BUILD.json`.
For the 1.0.0 packages, install the toolchain with `rustup toolchain install 1.99.0-x86_64-pc-windows-msvc --profile minimal`.
From the extracted corresponding-source root, run:

```powershell
$env:RUSTUP_TOOLCHAIN = '1.99.0-x86_64-pc-windows-msvc'
.\dev\scripts\local-build.ps1 -Profile public-x64 -Offline -RuntimeZip $WindowsZip
```

Use the printed evaluation path after the exact DLL graph and synthetic imports pass.
Pass `-CompileOnly` in place of `-RuntimeZip $WindowsZip` to compile only the EXE.
The build uses the bundled vendor directory and any local changes you made.
The resulting executable may differ from the publisher's executable depending on the toolchain and build settings.

## Rebuild the native graph from source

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

Install Python 3.12 or later, Windows x64 MSVC, a Windows SDK, the recorded Rust toolchain, CMake, MSYS2 bash/core utilities, make, NASM and libclang.
The Python scripts use `Path.is_junction()` to check source and output paths.
Pass their actual locations explicitly; the tools do not retrieve SDK/runtime binaries or discover historical private inputs.
Native source/output roots currently require paths without spaces or shell metacharacters; tool executable paths may contain spaces.
Use fresh run names and keep generated state in the source tree's `local-private/` areas.
Inspect the generated tool/version/input records when selecting another toolchain; matching upstream version numbers alone do not establish matching layouts.

## Build the modified library and adapter

From the complete source root, supply the tool locations below as PowerShell variables.
Resolve both Rust executables from the recorded toolchain.

```powershell
$Toolchain = '1.99.0-x86_64-pc-windows-msvc'
$Cargo = rustup which --toolchain $Toolchain cargo
$Rustc = rustup which --toolchain $Toolchain rustc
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

The native builder applies its reporting and version changes to its own working copy of FFmpeg.
In the recipient's separate source extraction, carry those exact changes into the preferred source before binding the DLLs.
The following commands check both copies against the native builder's input and build-source inventories before copying either changed file.

```powershell
$Inputs = Get-Content -Raw (Join-Path $Native 'ffmpeg-source-input.json') | ConvertFrom-Json
$Used = Get-Content -Raw (Join-Path $Native 'ffmpeg-source-used.json') | ConvertFrom-Json
$ChangedFiles = @()
foreach ($File in @('configure', 'libavutil/version.c')) {
    $Before = $Inputs | Where-Object path -eq $File
    $After = $Used | Where-Object path -eq $File
    $Target = Join-Path 'native/build-inputs/source' $File
    $Built = Join-Path (Join-Path $Native 'ffmpeg-source') $File
    if ((Get-FileHash -LiteralPath $Target).Hash -ne $Before.sha256 -or
        (Get-FileHash -LiteralPath $Built).Hash -ne $After.sha256) {
        throw "Source changed since the native build: $File"
    }
    if ($Before.sha256 -ne $After.sha256) { $ChangedFiles += $File }
}
foreach ($File in $ChangedFiles) {
    Copy-Item -LiteralPath (Join-Path (Join-Path $Native 'ffmpeg-source') $File) `
        -Destination (Join-Path 'native/build-inputs/source' $File)
}
```

Build the existing read-only PE inspector from delivered source with local Cargo/target/TEMP directories and the supplied vendor configuration.
Select only `ffmpeg_backend_probe` in the native workspace.

```powershell
$BuildRoot = Join-Path (Get-Location).Path 'local-private/build/recipient-inspector'
$env:CARGO_HOME = Join-Path $BuildRoot 'cargo-home'
$env:CARGO_TARGET_DIR = Join-Path $BuildRoot 'target'
$env:CARGO_BUILD_BUILD_DIR = Join-Path $BuildRoot 'intermediates'
$env:TEMP = Join-Path $BuildRoot 'tmp'
$env:TMP = $env:TEMP
$env:RUSTC = $Rustc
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
```

The binder checks exact preferred source/build receipts, creates a complete PE graph and reviewed notice binding, and generates a new application source-policy file using the preserved profile predicate.
It rejects new unreviewed OS classifications and forwarded native exports.
It does not automatically relax ABI, allocator, ownership, geometry or resource checks to fit values reported by a DLL.

## Audit the distributed notices

Download and extract the corresponding-source ZIP from [GitHub Releases](https://github.com/ryokuchar/Kouphonic/releases/latest) and run the audit from the extracted source root.
To audit your own modified source, run the same command after generating and checking its recipient identity.
Use Python 3.12 or later and resolve the Cargo executable from the recorded Rust toolchain.

```powershell
$Cargo = rustup which --toolchain 1.99.0-x86_64-pc-windows-msvc cargo
python -B dev/scripts/recipient-notice-audit.py --root . --cargo $Cargo --run-name my-notice-audit
if ($LASTEXITCODE -ne 0) { throw 'Notice audit failed; preserve its output' }
```

The audit uses the bundled vendor directory, locks and exact notice texts to check the selected normal/no-proc-macro dependencies, generated Slint widget source and native notice bindings offline.
It writes its result to `local-private/verification/my-notice-audit/RESULT.json` under the extracted source root.
Use a fresh run name for each attempt.
It is an identity audit, not proof of semantic attribution completeness or linker retention.

## Verify the release build record

From the extracted source root, compare the hash of the public project source manifest with `source_root_manifest_sha256` in `RELEASE-BUILD.json`.

```powershell
$BuildRecord = Get-Content -Raw RELEASE-BUILD.json | ConvertFrom-Json
$ManifestHash = (Get-FileHash -Algorithm SHA256 PUBLIC-SOURCE-MANIFEST.json).Hash
if ($ManifestHash -ne $BuildRecord.source_root_manifest_sha256) { throw 'Public source manifest hash mismatch' }
```

`PUBLIC-SOURCE-MANIFEST.json` lists the public project paths, sizes and hashes from the publisher's checkout.
`SOURCE-EXPORT.json` inventories the delivered files, including the vendor and native rebuild inputs and the archive's `.cargo/config.toml` with offline vendor settings.
Updated packages also include the same `RELEASE-BUILD.json` in the Windows ZIP and identify the exact build commit as `source_commit`.

For a full comparison of the two ZIPs and optional Git check, use the [download verification command](#verify-the-downloads).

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
