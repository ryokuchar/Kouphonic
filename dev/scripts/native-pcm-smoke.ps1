param(
    [Parameter(Mandatory)][string]$Sdk,
    [Parameter(Mandatory)][string]$RunName,
    [string]$VsDevCmd=(Join-Path $env:ProgramFiles 'Microsoft Visual Studio\18\Community\Common7\Tools\VsDevCmd.bat')
)
$ErrorActionPreference='Stop'
$root=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. (Join-Path $PSScriptRoot 'private-output.ps1')
if ($RunName -notmatch '^[a-zA-Z0-9_-]+$') { throw 'RunName must be one safe path component.' }
$sdkPath=(Resolve-Path -LiteralPath $Sdk).Path
$run=Join-Path $root ("local-private/native-builds/"+$RunName)
$run=Get-KouphonicPrivateOutput -Path $run -Area native-builds -Fresh
if (Test-Path -LiteralPath $run) { throw "Fresh output required: $run" }
foreach($p in @($VsDevCmd,(Join-Path $sdkPath 'include/libavformat/avformat.h'),(Join-Path $sdkPath 'lib/avformat.lib'),(Join-Path $sdkPath 'lib/avcodec.lib'),(Join-Path $sdkPath 'lib/avutil.lib'))) { if(-not (Test-Path -LiteralPath $p -PathType Leaf)){throw "Missing prerequisite: $p"} }
New-Item -ItemType Directory -Path $run,(Join-Path $run 'tmp') | Out-Null
$env:TEMP=Join-Path $run 'tmp';$env:TMP=$env:TEMP
foreach($name in @('avcodec-62.dll','avformat-62.dll','avutil-60.dll')) { Copy-Item -LiteralPath (Join-Path $sdkPath "bin/$name") -Destination $run }
$fixture=Join-Path $run 'marker.wav'
& python (Join-Path $root 'dev/scripts/native-marker-fixture.py') $fixture
if($LASTEXITCODE -ne 0){throw 'Synthetic fixture generation failed'}
$source=Join-Path $root 'dev/tests/native_reconstruction_pcm_smoke.c'
$batch=@"
@echo off
call "$VsDevCmd" -arch=x64 -host_arch=x64 >nul
if errorlevel 1 exit /b %errorlevel%
cl /nologo /std:c17 /W4 /O2 /MT /I"$sdkPath\include" "$source" "$sdkPath\lib\avformat.lib" "$sdkPath\lib\avcodec.lib" "$sdkPath\lib\avutil.lib" /Fo:"$run\pcm-smoke.obj" /Fe:"$run\pcm-smoke.exe"
exit /b %errorlevel%
"@
$cmd=Join-Path $run 'build.cmd';Set-Content -Encoding ascii -LiteralPath $cmd $batch
& cmd.exe /d /c $cmd *> (Join-Path $run 'build.log')
$build=$LASTEXITCODE
if($build -ne 0){throw "PCM smoke compilation failed: $build; see $run/build.log"}
& (Join-Path $run 'pcm-smoke.exe') $fixture *> (Join-Path $run 'run.log')
$code=$LASTEXITCODE
$files=@($source,(Join-Path $root 'dev/scripts/native-marker-fixture.py'),$fixture,(Join-Path $run 'pcm-smoke.exe'))+@('avcodec-62.dll','avformat-62.dll','avutil-60.dll'|ForEach-Object {Join-Path $run $_})
$ids=@($files|ForEach-Object { $f=Get-Item -LiteralPath $_; [ordered]@{path=$f.FullName;bytes=$f.Length;sha256=(Get-FileHash -LiteralPath $f.FullName).Hash} })
[ordered]@{build_exit=$build;run_exit=$code;scope='Direct candidate FFmpeg PCM16 and seek, no adapter, device or product admission';inputs_and_outputs=$ids} | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 (Join-Path $run 'result.json')
Get-Content (Join-Path $run 'run.log')
if($code -ne 0){exit $code}
