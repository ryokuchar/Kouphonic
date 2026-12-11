param(
    [switch]$Offline,
    [switch]$Release,
    [switch]$InstallRelease,
    [ValidateSet('public-x64','public-x64-v3', IgnoreCase = $false)][string]$Profile,
    [string]$RuntimeZip
)

$ErrorActionPreference = 'Stop'
if ($Profile -and $Release) { throw 'Choose either -Profile or -Release.' }
if ($InstallRelease -and -not $Release) { throw '-InstallRelease requires -Release.' }
if ($RuntimeZip) {
    $runtimeArchive = Get-Item -LiteralPath $RuntimeZip
    if ($runtimeArchive.PSIsContainer) { throw '-RuntimeZip must be a file.' }
    $RuntimeZip = $runtimeArchive.FullName
}
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $PSScriptRoot 'private-output.ps1')
$runPrefix = if ($Profile) { "evaluation-$Profile" } else { 'evaluation' }
$runName = "$runPrefix-" + (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 8)
$verification = Get-KouphonicPrivateOutput -Path (Join-Path $root "local-private/verification/$runName") -Area verification -Fresh
$destination = Get-KouphonicPrivateOutput -Path (Join-Path $root "local-private/build/$runName") -Area build -Fresh
$target = 'x86_64-pc-windows-msvc'
$outputProfile = if ($Profile) { $Profile } elseif ($Release) { 'release' } else { 'debug' }
$image = Get-KouphonicPrivateOutput -Path (Join-Path $root "local-private/build/target/$target/$outputProfile/Kouphonic.exe") -Area build
$targetBefore = $env:CARGO_BUILD_TARGET
New-Item -ItemType Directory -Path $verification | Out-Null
try {
    $env:CARGO_BUILD_TARGET = $target
    Push-Location $root
    try {
        $toolchain = @(& rustc -Vv; & cargo -V)
        $toolchain | Set-Content -LiteralPath (Join-Path $verification 'toolchain.txt')
        $env:CARGO_BUILD_TARGET | Add-Content -LiteralPath (Join-Path $verification 'toolchain.txt')
        $outputProfile | Add-Content -LiteralPath (Join-Path $verification 'toolchain.txt')
        $auditLog = Join-Path $verification 'native-profile-audit.log'
        & python -B (Join-Path $PSScriptRoot 'verify-native-profile.py') --audit-only *> $auditLog
        $auditExit = $LASTEXITCODE
        Set-Content -LiteralPath (Join-Path $verification 'native-profile-audit-exit.txt') -Value $auditExit
        if ($auditExit -ne 0) { throw "Native profile source audit failed ($auditExit). See $auditLog." }
        $buildScript = Join-Path $PSScriptRoot 'local-build.ps1'
        $buildParameters = @{ Offline = $Offline; Release = $Release; CompileOnly = $true }
        if ($Profile) { $buildParameters.Profile = $Profile }
        $global:LASTEXITCODE = 0
        & $buildScript @buildParameters *> (Join-Path $verification 'build.log')
        $buildExit = $LASTEXITCODE
        Set-Content -LiteralPath (Join-Path $verification 'build-exit.txt') -Value $buildExit
        if ($buildExit -ne 0) { throw "Cargo build failed ($buildExit). See $verification." }
        New-Item -ItemType Directory -Path $destination | Out-Null
        $exe = Join-Path $destination 'Kouphonic.exe'
        Copy-Item -LiteralPath $image -Destination $exe
        $stageArguments = @('--executable', $exe, '--receipt', (Join-Path $verification 'runtime.json'))
        if ($RuntimeZip) { $stageArguments += @('--runtime-zip', $RuntimeZip) }
        if ($InstallRelease) {
            $installedExe = Get-KouphonicPrivateOutput -Path (Join-Path $root 'local-private/build/target/release/Kouphonic.exe') -Area build
            $stageArguments += @('--install-into', $installedExe)
        }
        Write-Output "Checking runtime and import: $verification"
        & python -B (Join-Path $PSScriptRoot 'stage-matched-runtime.py') @stageArguments
        if ($LASTEXITCODE -ne 0) { throw "Evaluation staging or import check failed. See $verification." }
        if ($Profile) {
            $dlls = @(Get-ChildItem -LiteralPath (Join-Path $destination 'native/ffmpeg') -Filter '*.dll' -File)
            $privacyLog = Join-Path $verification 'binary-privacy.json'
            & python -B (Join-Path $PSScriptRoot 'public_build.py') scan $exe $dlls.FullName > $privacyLog
            if ($LASTEXITCODE -ne 0) { throw "Public binary privacy check failed. See $privacyLog." }
        }
        if ($InstallRelease) { Write-Output "Release executable: $installedExe" }
        else { Write-Output "Evaluation executable: $exe" }
    } finally {
        Pop-Location
    }
} finally {
    $env:CARGO_BUILD_TARGET = $targetBefore
}
