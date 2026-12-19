@echo off
setlocal
cd /d "%~dp0"

if "%~1"=="" (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\sync-desktop.ps1"
    exit /b %ERRORLEVEL%
)

if /I "%~1"=="app" (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\sync-desktop.ps1"
    exit /b %ERRORLEVEL%
)

if /I "%~1"=="sync" (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\sync-desktop.ps1"
    exit /b %ERRORLEVEL%
)

if /I "%~1"=="build-app" (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\sync-desktop.ps1" -NoLaunch
    exit /b %ERRORLEVEL%
)

if /I "%~1"=="release" (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\sync-desktop.ps1" -Release
    exit /b %ERRORLEVEL%
)

if /I "%~1"=="watch" (
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\sync-desktop.ps1" -Watch
    exit /b %ERRORLEVEL%
)

set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
for /f "delims=" %%i in ('rustc --print sysroot') do set "SYSROOT=%%i"
if not defined SYSROOT exit /b 1

set "TOOLS=%SYSROOT%\lib\rustlib\x86_64-pc-windows-gnu\bin"
set "LOCAL_TC=%CD%\.star-toolchain"

if exist "%LOCAL_TC%\bin\zigcc.exe" (
    set "PATH=%LOCAL_TC%\bin;%USERPROFILE%\.cargo\bin;%PATH%"
    set "CC_x86_64_pc_windows_gnu=%LOCAL_TC%\bin\zigcc.exe"
    set "AR_x86_64_pc_windows_gnu=%TOOLS%\llvm-ar.exe"
)

if /I "%~1"=="server" (
    cargo run -p star-server
) else (
    cargo %*
)
