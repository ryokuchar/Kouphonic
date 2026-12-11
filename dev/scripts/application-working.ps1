# GPL-3.0-only. One application candidate, existing offline toolchain/cache.
param([ValidateSet('check','build','test','native')][string]$Action='check',[switch]$Release,[string]$Target='Kouphonic',[switch]$RefreshLock,[string]$Filter='',[string]$Features='',[switch]$CHeap=$true,[ValidatePattern('^[a-z0-9-]+$')][string]$NativeStage='opus-avheap-r2')
$ErrorActionPreference='Stop';$PSNativeCommandUseErrorActionPreference=$false
$root=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$work=Join-Path $root 'dev/target/application-working'
New-Item -ItemType Directory -Force -Path "$work/tmp"|Out-Null
$values=& $env:ComSpec /d /s /c 'call "%ProgramFiles%\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat" >nul && set'
if($LASTEXITCODE){throw 'MSVC setup'}
foreach($line in $values){if($line -match '^([^=]+)=(.*)$'){[Environment]::SetEnvironmentVariable($Matches[1],$Matches[2],'Process')}}
$env:CARGO_HOME=Join-Path $root 'dev/research/tool-cache/cargo'
$env:CARGO_TARGET_DIR=Join-Path $root 'dev/target/native-required-option-init-attachments-r1/worker'
$env:CARGO_INCREMENTAL='0';$env:RUSTFLAGS='-C target-feature=+crt-static'
$env:RUSTC_WRAPPER=$null;$env:CARGO_ENCODED_RUSTFLAGS=$null
$env:TEMP="$work/tmp";$env:TMP=$env:TEMP
if($env:RUST_MIN_STACK){throw 'Unexpected stack override'}
if($Action -eq 'native'){
 $base=Join-Path $root 'dev/artifacts/playback-generalization-20261102-r1/integration/native-allocation-review-20261103'
 $env:FFMPEG_DIR=Join-Path $base 'native-required-option-worker-stack-host-r1/sdk-ordinary'
 $env:FFMPEG_MATCHED_SOURCE=Join-Path $base 'native-required-option-format-api-r2/native-source/ffmpeg-8.0.3'
 if($CHeap){$nativeWork=Join-Path $work $NativeStage;$env:CARGO_TARGET_DIR=Join-Path $nativeWork 'rust';$env:FFMPEG_DIR=Join-Path $nativeWork 'sdk';$env:FFMPEG_MATCHED_SOURCE=Join-Path $nativeWork 'source'}
 $env:LIBCLANG_PATH=Join-Path $root 'dev/research/tool-cache/libclang/libclang-18.1.1.data/platlib/clang/native'
 $env:BINDGEN_EXTRA_CLANG_ARGS=$null;$env:FFMPEG_INCLUDE_DIR=$null;$env:FFMPEG_LIB_DIR=$null
 $args=@('+stable','build','--offline','--manifest-path',"$root/native/optional-ffmpeg/Cargo.toml",'-p','kouphonic-ffmpeg-adapter','--lib','--features','source-lifecycle')
}else{
 $args=@('+stable',$Action,'--offline','--manifest-path',"$root/Cargo.toml")
 if($Action -eq 'check'){$args+='--lib'}elseif($Action -eq 'test'){if($Target -eq 'lib'){$args+='--lib'}else{$args+=@('--test',$Target)}}else{foreach($t in $Target.Split(',')){$args+=@('--bin',$t)}}
}
if($Features){$args+=@('--features',$Features)}
if(!$RefreshLock){$args+='--locked'}
if($Release){$args+='--release'}
if($Action -eq 'test' -and $Filter){$args+=@('--',$Filter,'--exact','--test-threads=1')}
$log=Join-Path $work ("$Action-$Target-$Release-"+(Get-Date -Format "yyyyMMdd-HHmmss-fff")+".log")
& cargo @args *> $log
$result=$LASTEXITCODE
Write-Output "Build log: $log"
Get-Content $log -Tail 45
exit $result

