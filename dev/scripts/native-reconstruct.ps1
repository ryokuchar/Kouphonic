param(
    [string]$VsDevCmd = (Join-Path $env:ProgramFiles 'Microsoft Visual Studio\18\Community\Common7\Tools\VsDevCmd.bat'),
    [string]$CMake = (Join-Path $env:ProgramFiles 'Microsoft Visual Studio\18\Community\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe'),
    [string]$Bash = (Join-Path ${env:ProgramFiles(x86)} 'msys64\usr\bin\bash.exe'),
    [int]$Jobs = 2,
    [string]$RunName = 'native-reconstruction'
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $PSScriptRoot 'private-output.ps1')
if ($root -match '[\s"&|<>^%!]' ) { throw 'Native reconstruction currently requires a project path without spaces or shell metacharacters.' }
if ($RunName -notmatch '^[a-zA-Z0-9_-]+$') { throw 'RunName must be one safe path component.' }
if ($Jobs -lt 1 -or $Jobs -gt 32) { throw 'Jobs must be 1 through 32.' }
foreach ($p in @($VsDevCmd,$CMake,$Bash,(Join-Path $root 'native/build-inputs/source/configure'),(Join-Path $root 'native/build-inputs/opus-source/CMakeLists.txt'),(Join-Path $root 'dev/tools/native/make-4.4.1-3-x86_64/usr/bin/make.exe'),(Join-Path $root 'dev/tools/native/nasm-2.16.03-1-x86_64/usr/bin/nasm.exe'))) { if (-not (Test-Path -LiteralPath $p -PathType Leaf)) { throw "Missing prerequisite: $p" } }
$out = Join-Path $root ("local-private/native-builds/" + $RunName)
$out=Get-KouphonicPrivateOutput -Path $out -Area native-builds -Fresh
if (Test-Path -LiteralPath $out) { throw "Use a fresh output directory; preserve or remove $out explicitly." }
New-Item -ItemType Directory -Path $out,(Join-Path $out 'tmp') | Out-Null
$env:KP_ROOT=$root; $env:KP_OUT=$out; $env:KP_JOBS="$Jobs"; $env:KP_CMAKE=$CMake
$env:TEMP=Join-Path $out 'tmp'; $env:TMP=$env:TEMP; $env:MSYS2_PATH_TYPE='inherit'
$batch = @"
@echo off
call "$VsDevCmd" -arch=x64 -host_arch=x64 >nul
if errorlevel 1 exit /b %errorlevel%
"$CMake" -S "$root\native\build-inputs\opus-source" -B "$out\opus-build" -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$out\opus-sdk" -DBUILD_SHARED_LIBS=OFF -DOPUS_BUILD_SHARED_LIBRARY=OFF -DOPUS_BUILD_PROGRAMS=OFF -DOPUS_BUILD_TESTING=OFF -DOPUS_STATIC_RUNTIME=ON -DOPUS_ENABLE_FLOAT_API=ON -DOPUS_FIXED_POINT=OFF -DOPUS_FLOAT_APPROX=OFF -DOPUS_HARDENING=ON -DOPUS_DRED=OFF -DOPUS_OSCE=OFF -DOPUS_CUSTOM_MODES=OFF -DOPUS_INSTALL_PKG_CONFIG_MODULE=ON
if errorlevel 1 exit /b %errorlevel%
"$CMake" --build "$out\opus-build" --config Release --parallel $Jobs
if errorlevel 1 exit /b %errorlevel%
"$CMake" --install "$out\opus-build" --config Release
if errorlevel 1 exit /b %errorlevel%
"$Bash" "$root\dev\scripts\native-reconstruct.sh"
exit /b %errorlevel%
"@
$cmd=Join-Path $out 'reconstruct.cmd'; Set-Content -LiteralPath $cmd -Value $batch -Encoding ascii
& cmd.exe /d /c $cmd
if ($LASTEXITCODE -ne 0) { throw "Native reconstruction failed with exit $LASTEXITCODE. Preserve $out for diagnosis." }
Write-Output "Candidate native SDK: $out\sdk (not approved for runtime use)"
