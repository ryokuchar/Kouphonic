# GPL-3.0-only. S0 only: no application, SDK, endpoint or personal source input.
[CmdletBinding()]
param([string]$RunName = ('run-' + (Get-Date -Format 'yyyyMMdd-HHmmss')),
    [switch]$ReviewCorrectionsOnly,
    [string]$VsDevCmd)
$ErrorActionPreference = 'Stop'
$project = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $PSScriptRoot 'private-output.ps1')
if ($RunName -notmatch '^[a-zA-Z0-9_-]+$') { throw 'RunName must be one path component' }
$out = Join-Path $project "local-private/build/native-allocation-foundation-20261103/$RunName"
$evidence = Join-Path $project "local-private/verification/native-allocation-foundation-20261103/$RunName"
$out = Get-KouphonicPrivateOutput -Path $out -Area build -Fresh
$evidence = Get-KouphonicPrivateOutput -Path $evidence -Area verification -Fresh
if ((Test-Path -LiteralPath $out) -or (Test-Path -LiteralPath $evidence)) { throw 'Fresh destinations required' }
New-Item -ItemType Directory -Path $out,$evidence | Out-Null
$support = 'dev/tests/support/native_allocation_foundation_20261103'
$source = Join-Path $project $support
$test = Join-Path $project 'dev/tests/native_allocation_foundation_20261103.rs'
$inputs = @('Cargo.toml', 'dev/scripts/native-allocation-foundation-20261103.ps1',
    'dev/tests/native_allocation_foundation_20261103.rs') + @('domain.h','domain.c','domain_test.c','slot.rs' | ForEach-Object { "$support/$_" })
$before = @($inputs | ForEach-Object {
    $f = Get-Item -LiteralPath (Join-Path $project $_)
    [ordered]@{path=$_;bytes=$f.Length;sha256=(Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash}
})
$before | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $evidence 'SOURCE_BEFORE.json') -Encoding utf8
if (-not $VsDevCmd) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) {
        throw 'Visual Studio Installer was not found. Specify -VsDevCmd for a custom installation.'
    }
    $VsDevCmd = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -find 'Common7\Tools\VsDevCmd.bat' | Select-Object -First 1
}
if (-not $VsDevCmd -or -not (Test-Path -LiteralPath $VsDevCmd -PathType Leaf)) {
    throw 'MSVC x64 developer command file was not found.'
}
$devcmd = (Resolve-Path -LiteralPath $VsDevCmd).Path
$batch = @"
@echo off
call "$devcmd" -arch=x64 -host_arch=x64
if errorlevel 1 exit /b %errorlevel%
cl /nologo /std:c17 /W4 /WX /Od /Zi /MD /I"$source" "$source\domain.c" "$source\domain_test.c" /Fe:"$out\domain_test.exe" /Fo:"$out\\" /Fd:"$out\c.pdb" /link /INCREMENTAL:NO
if errorlevel 1 exit /b %errorlevel%
cl /nologo /std:c17 /W4 /WX /Od /Zi /MD /DS0_DLL /LD /I"$source" "$source\domain.c" "$source\domain_test.c" /Fe:"$out\s0bridge.dll" /Fo:"$out\\" /Fd:"$out\bridge.pdb" /link /INCREMENTAL:NO
if errorlevel 1 exit /b %errorlevel%
rustc +stable --version --verbose
rustc +stable --edition=2024 --test -D warnings -C opt-level=0 -C debuginfo=2 -C debug-assertions=yes "$test" -o "$out\slot_test.exe"
exit /b %errorlevel%
"@
$batchPath = Join-Path $out 'build.cmd'
Set-Content -LiteralPath $batchPath -Value $batch -Encoding ascii
$previousDll = $env:KOUPHONIC_S0_TEST_DLL
Push-Location $out
try {
    & cmd.exe /d /c $batchPath *> (Join-Path $evidence 'build.log')
    $buildExit = $LASTEXITCODE
    [ordered]@{build=$buildExit} | ConvertTo-Json | Set-Content (Join-Path $evidence 'EXITS.json')
    if ($buildExit -ne 0) { throw "S0 build failed: $buildExit; see $evidence/build.log" }
    $cExit=$null
    if (-not $ReviewCorrectionsOnly) {
        & (Join-Path $out 'domain_test.exe') *> (Join-Path $evidence 'c-tests.log')
        $cExit=$LASTEXITCODE
    }
    $env:KOUPHONIC_S0_TEST_DLL=Join-Path $out 's0bridge.dll'
    $focused=@()
    $rustExit=0
    if ($ReviewCorrectionsOnly) {
        $filters=@('concurrent_fault_after_precheck_is_refused_after_work_cas',
            'work_fault_and_unwind_release_still_allow_one_original_cleanup',
            'work_wins_without_close_mutation_then_close_wins',
            'close_wins_after_work_view_before_work_cas',
            'joined_c_raw_free_and_rust_close_fence_before_and_after_raw_free',
            'joined_fixture_observer_assertion_unwinds_releases_joins_and_cleans',
            'joined_actual_c_credit_failure_poisons_retirement_and_cannot_repeat_destruction')
        foreach ($filter in $filters) {
            $log=Join-Path $evidence "rust-$filter.log"
            & (Join-Path $out 'slot_test.exe') --exact $filter --include-ignored --nocapture --test-threads=1 *> $log
            $code=$LASTEXITCODE
            $executed=([IO.File]::ReadAllText($log) -match 'test result: ok\. 1 passed; 0 failed; 0 ignored;')
            $focused += [ordered]@{filter=$filter;exit=$code;one_pass=$executed}
            if ($code -ne 0 -or -not $executed) { $rustExit=1 }
        }
    } else {
        & (Join-Path $out 'slot_test.exe') --include-ignored --nocapture --test-threads=1 *> (Join-Path $evidence 'rust-tests.log')
        $rustExit=$LASTEXITCODE
    }
    [ordered]@{build=$buildExit;c=$cExit;c_executed=(-not $ReviewCorrectionsOnly);rust=$rustExit;focused=$focused} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $evidence 'EXITS.json')
    if (($null -ne $cExit -and $cExit -ne 0) -or $rustExit -ne 0) { throw "S0 controls failed: C=$cExit Rust=$rustExit; see $evidence" }
} finally {
    Pop-Location
    $env:KOUPHONIC_S0_TEST_DLL=$previousDll
}
$after = @($inputs | ForEach-Object {
    $f=Get-Item -LiteralPath (Join-Path $project $_)
    [ordered]@{path=$_;bytes=$f.Length;sha256=(Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash}
})
$after | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $evidence 'SOURCE_AFTER.json') -Encoding utf8
if (($before | ConvertTo-Json -Compress) -cne ($after | ConvertTo-Json -Compress)) { throw 'S0 inputs changed during execution' }
Get-ChildItem -LiteralPath $out -File | ForEach-Object {
    [ordered]@{path=$_.FullName;bytes=$_.Length;sha256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash}
} | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $evidence 'OUTPUTS.json') -Encoding utf8
Write-Output "S0 PASS: $evidence"
