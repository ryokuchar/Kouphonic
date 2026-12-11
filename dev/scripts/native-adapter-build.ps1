param(
    [Parameter(Mandatory)][string]$Sdk,
    [Parameter(Mandatory)][string]$RunName,
    [switch]$Offline
)
$ErrorActionPreference='Stop'
$root=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $PSScriptRoot 'private-output.ps1')
if ($RunName -notmatch '^[a-zA-Z0-9_-]+$') { throw 'RunName must be one safe path component.' }
$sdkPath=(Resolve-Path -LiteralPath $Sdk).Path
foreach ($p in @('include/libavcodec/avcodec.h','lib/avcodec.lib','lib/avformat.lib','lib/avutil.lib')) {
    if (-not (Test-Path -LiteralPath (Join-Path $sdkPath $p) -PathType Leaf)) { throw "Missing SDK input: $p" }
}
$clang=Join-Path $root 'dev/tools/native/libclang-18.1.1'
if (-not (Test-Path -LiteralPath (Join-Path $clang 'libclang.dll') -PathType Leaf)) { throw 'Missing recovered libclang.' }
$target=Join-Path $root ("local-private/native-builds/"+$RunName)
$target=Get-KouphonicPrivateOutput -Path $target -Area native-builds -Fresh
if (Test-Path -LiteralPath $target) { throw "Fresh target required: $target" }
$env:CARGO_HOME=Join-Path $root 'local-private/build/cargo-home'
$env:CARGO_TARGET_DIR=$target
$env:CARGO_BUILD_BUILD_DIR=Join-Path $root ('local-private/build/intermediates/'+$RunName)
$env:TEMP=Join-Path $root 'local-private/build/tmp'; $env:TMP=$env:TEMP
foreach ($outputVariable in @('CARGO_HOME','CARGO_TARGET_DIR','CARGO_BUILD_BUILD_DIR','TEMP','TMP')) {
    $outputValue = [Environment]::GetEnvironmentVariable($outputVariable, 'Process')
    $outputArea = if ($outputVariable -eq 'CARGO_TARGET_DIR') { 'native-builds' } else { 'build' }
    $null = Get-KouphonicPrivateOutput -Path $outputValue -Area $outputArea
}
New-Item -ItemType Directory -Force $env:CARGO_HOME,$env:TEMP | Out-Null
$env:FFMPEG_DIR=$sdkPath
$env:FFMPEG_MATCHED_SOURCE=Join-Path $root 'native/build-inputs/source'
$env:LIBCLANG_PATH=$clang
$env:RUSTFLAGS='-C target-feature=+crt-static'
$env:PATH=(Join-Path $sdkPath 'bin')+';'+$env:PATH
$argsList=@('build','--locked','--manifest-path',(Join-Path $root 'native/optional-ffmpeg/Cargo.toml'),'-p','kouphonic-ffmpeg-adapter','--lib','--features','source-lifecycle')
if ($Offline) { $argsList+='--offline' }
& cargo @argsList
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Output "Candidate adapter: $target/debug/kouphonic_ffmpeg_adapter.dll (not approved for runtime use)"
