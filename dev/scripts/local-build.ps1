param(
    [ValidateSet('build','check','test')][string]$Action = 'build',
    [string]$Test,
    [switch]$Offline,
    [switch]$Release,
    [switch]$CompileOnly,
    [ValidateSet('public-x64','public-x64-v3', IgnoreCase = $false)][string]$Profile,
    [string]$RuntimeZip
)
$ErrorActionPreference = 'Stop'
if ($Profile -and $Release) { throw 'Choose either -Profile or -Release.' }
if ($RuntimeZip -and ($CompileOnly -or $Action -ne 'build' -or (-not $Profile -and -not $Release))) {
    throw '-RuntimeZip requires a staged -Profile or -Release build.'
}
if ($Profile -and $Action -eq 'build' -and -not $CompileOnly) {
    & (Join-Path $PSScriptRoot 'local-evaluation.ps1') -Profile $Profile -RuntimeZip $RuntimeZip -Offline:$Offline
    return
}
if ($Release -and $Action -eq 'build' -and -not $CompileOnly) {
    & (Join-Path $PSScriptRoot 'local-evaluation.ps1') -Release -InstallRelease -RuntimeZip $RuntimeZip -Offline:$Offline
    return
}
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $PSScriptRoot 'private-output.ps1')
$work = Join-Path $root 'local-private/build'
$env:CARGO_HOME = Join-Path $work 'cargo-home'
$env:CARGO_TARGET_DIR = Join-Path $work 'target'
$env:CARGO_BUILD_BUILD_DIR = Join-Path $work 'intermediates'
$env:TEMP = Join-Path $work 'tmp'
$env:TMP = $env:TEMP
$env:CARGO_NET_OFFLINE = if ($Offline) { 'true' } else { 'false' }
foreach ($outputVariable in @('CARGO_HOME','CARGO_TARGET_DIR','CARGO_BUILD_BUILD_DIR','TEMP','TMP')) {
    $outputValue = [Environment]::GetEnvironmentVariable($outputVariable, 'Process')
    $outputArea = 'build'
    $null = Get-KouphonicPrivateOutput -Path $outputValue -Area $outputArea
}
New-Item -ItemType Directory -Force $env:CARGO_HOME, $env:TEMP | Out-Null
$encodedFlagsBefore = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $root
try {
    $cargoArgs = @($Action, '--locked')
    if ($Offline) { $cargoArgs += '--offline' }
    if ($Release) { $cargoArgs += '--release' }
    if ($Profile) {
        $targetCpu = if ($Profile -eq 'public-x64-v3') { 'x86-64-v3' } else { 'x86-64' }
        $rustFlags = @(
            "-Ctarget-cpu=$targetCpu",
            '-Ctarget-feature=+crt-static',
            '-Clink-arg=/PDBALTPATH:%_PDB%'
        )
        foreach ($mapping in @(
            @{ Path = $root; Alias = 'kouphonic' },
            @{ Path = $work; Alias = 'kouphonic-build' }
        )) {
            foreach ($prefix in @($mapping.Path, $mapping.Path.Replace('\', '/')) | Select-Object -Unique) {
                $rustFlags += "--remap-path-prefix=$prefix=$($mapping.Alias)"
            }
        }
        $env:CARGO_ENCODED_RUSTFLAGS = $rustFlags -join [char]0x1f
        $cargoArgs += @('--profile', $Profile, '--target', 'x86_64-pc-windows-msvc', '--features', 'portable')
    }
    if ($Action -eq 'test') {
        if (-not $Test) { throw 'Select an explicit test target with -Test.' }
        $cargoArgs += @('--test', $Test)
    } else { $cargoArgs += @('--bin', 'Kouphonic') }
    $releaseImage = ($Profile -or $Release) -and $Action -eq 'build'
    if ($releaseImage) { $cargoArgs[0] = 'rustc' }
    if ($Profile) {
        Write-Output "Public build: cargo $cargoArgs"
        Write-Output "Public CPU target: $targetCpu"
        Write-Output "Cargo configuration SHA256: $((Get-FileHash -LiteralPath .cargo/config.toml).Hash)"
    }
    if ($releaseImage) {
        & python -B (Join-Path $PSScriptRoot 'public_build.py') cargo @cargoArgs
    } else {
        & cargo @cargoArgs
    }
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    if ($Profile -and $Action -eq 'build') {
        $image = Join-Path $env:CARGO_TARGET_DIR "x86_64-pc-windows-msvc/$Profile/Kouphonic.exe"
        & python -B (Join-Path $PSScriptRoot 'public_build.py') scan $image
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }
} finally {
    if ($Profile) { $env:CARGO_ENCODED_RUSTFLAGS = $encodedFlagsBefore }
    Pop-Location
}
