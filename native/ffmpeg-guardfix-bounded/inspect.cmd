@echo off
setlocal
call "%ProgramFiles%\Microsoft Visual Studio\18\Community\Common7\Tools\VsDevCmd.bat" -arch=x64 -host_arch=x64 >nul
if errorlevel 1 exit /b 1
cl /Bv > "%KOUPHONIC_NATIVE_RECEIPT%\msvc-version.txt" 2>&1
for %%L in (avcodec-62 avformat-62 avutil-60 swresample-6) do (
 dumpbin /dependents "dev/research\tool-cache\%KOUPHONIC_NATIVE_ID%-sdk\bin\%%L.dll" > "%KOUPHONIC_NATIVE_RECEIPT%\%%L-imports.txt"
 if errorlevel 1 exit /b 1
)
exit /b 0
