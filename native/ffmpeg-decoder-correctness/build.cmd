@echo off
setlocal
call "%ProgramFiles%\Microsoft Visual Studio\18\Community\Common7\Tools\VsDevCmd.bat" -arch=x64 -host_arch=x64 >nul
if errorlevel 1 exit /b 1
set MSYS2_PATH_TYPE=inherit
set PATH=%CD%\dev\research\tool-cache\msys-local\usr\bin;%ProgramFiles(x86)%\msys64\usr\bin;%PATH%
"%ProgramFiles(x86)%\msys64\usr\bin\bash.exe" native/ffmpeg-decoder-correctness/build.sh
exit /b %errorlevel%
