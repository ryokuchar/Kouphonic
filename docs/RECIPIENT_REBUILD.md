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

Install Python 3.12 or later, Windows x64 MSVC, a Windows SDK, the recorded Rust toolchain, CMake, MSYS2 bash/core utilities, make, NASM and libclang.
The Python scripts use `Path.is_junction()` to check source and output paths.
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
```

The binder checks exact preferred source/build receipts, creates a complete PE graph and reviewed notice binding, and generates a new application source-policy file using the preserved profile predicate.
It rejects new unreviewed OS classifications and forwarded native exports.
It does not automatically relax ABI, allocator, ownership, geometry or resource checks to fit values reported by a DLL.

## Audit the distributed notices

Download and extract the corresponding-source ZIP from [GitHub Releases](https://github.com/ryokuchar/Kouphonic/releases/latest) and run the audit from the extracted source root.
To audit your own modified source, run the same command after generating and checking its recipient identity.
Use Python 3.12 or later and set `$Cargo` to the actual Cargo executable from the recorded Rust toolchain.

```powershell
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
When a source ZIP is refreshed for documentation, the build record and public source manifest still identify the original executable's source tree, and the export manifest accounts for the revised documentation.

The original `v1.0.0` source ZIP omitted `PUBLIC-SOURCE-MANIFEST.json`.
To reproduce its hash, run the following in a Git clone that has the public `v1.0.0` tag and compare the output with the ZIP's `source_root_manifest_sha256`.

```powershell
@'
import hashlib
import json
import subprocess
import tarfile

with subprocess.Popen(['git', 'archive', '--format=tar', 'v1.0.0'], stdout=subprocess.PIPE) as git:
    with tarfile.open(fileobj=git.stdout, mode='r|') as archive:
        files = {
            member.name: {
                'bytes': member.size,
                'sha256': hashlib.file_digest(archive.extractfile(member), 'sha256').hexdigest(),
            }
            for member in archive if member.isfile()
        }
    if git.wait():
        raise SystemExit('Could not read the v1.0.0 Git tree')
manifest = json.dumps({'files': dict(sorted(files.items()))}, ensure_ascii=False, indent=2) + '\n'
print(hashlib.sha256(manifest.encode('utf-8')).hexdigest())
'@ | python -B -
```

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
