param([Parameter(Mandatory)][string]$RunName,[switch]$Offline)
$ErrorActionPreference='Stop'
if ($RunName -notmatch '^[a-zA-Z0-9_-]+$') { throw 'RunName must be one safe path component.' }
$root=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $PSScriptRoot 'private-output.ps1')
$work=Join-Path $root 'local-private/build'
$env:CARGO_HOME=Join-Path $work 'cargo-home'
# The root package also declares application_native_smoke; keep its image separate.
$env:CARGO_TARGET_DIR=Join-Path $work 'target/native-profile';$env:CARGO_BUILD_BUILD_DIR=Join-Path $work 'intermediates/native-profile'
$env:TEMP=Join-Path $work 'tmp';$env:TMP=$env:TEMP
$env:CARGO_NET_OFFLINE=if($Offline){'true'}else{'false'}
foreach ($outputVariable in @('CARGO_HOME','CARGO_TARGET_DIR','CARGO_BUILD_BUILD_DIR','TEMP','TMP')) {
    $outputValue = [Environment]::GetEnvironmentVariable($outputVariable, 'Process')
    $outputArea = 'build'
    $null = Get-KouphonicPrivateOutput -Path $outputValue -Area $outputArea
}
New-Item -ItemType Directory -Force $env:CARGO_HOME,$env:TEMP | Out-Null
& python -B (Join-Path $PSScriptRoot 'verify-native-profile.py') --audit-only
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
$target = 'x86_64-pc-windows-msvc'
$argsList=@('build','--locked','--target',$target,'--manifest-path',(Join-Path $root 'dev/verification/native-profile/harness/Cargo.toml'),'--bin','application_native_smoke')
if($Offline){$argsList+='--offline'}
& cargo @argsList
if($LASTEXITCODE -ne 0){exit $LASTEXITCODE}
& python -B (Join-Path $PSScriptRoot 'verify-native-profile.py') --exe (Join-Path $env:CARGO_TARGET_DIR "$target/debug/application_native_smoke.exe") --run-name $RunName
exit $LASTEXITCODE
