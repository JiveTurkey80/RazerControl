@echo off
setlocal EnableExtensions EnableDelayedExpansion
cd /d "%~dp0"
rem Usage:
rem   build.bat    - cargo build --release
rem
rem Output:
rem   target\release\RazerControl.exe
rem
rem This build stays on this PC. It does not upload to a server or website.

if exist "%USERPROFILE%\.cargo\bin\cargo.exe" (
    set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
)

where cargo >nul 2>&1
if errorlevel 1 (
    echo cargo was not found. Install the Rust toolchain, then run build.bat again.
    goto build_failed
)

echo Stopping stale RazerControl instances...
echo ##PROGRESS kind=build pct=5 label=Stopping stale processes
powershell -NoProfile -ExecutionPolicy Bypass -Command "Get-Process -Name 'RazerControl','razer-func-ctrl' -ErrorAction SilentlyContinue | ForEach-Object { try { Stop-Process -Id $_.Id -Force -ErrorAction Stop; Write-Output ('Stopped ' + $_.ProcessName + ' PID ' + $_.Id); } catch { Write-Output ('Could not stop ' + $_.ProcessName + ' PID ' + $_.Id + ': ' + $_.Exception.Message); } }"
ping -n 2 127.0.0.1 >nul

echo Building release binary...
echo ##PROGRESS kind=build pct=35 label=cargo build --release
call cargo build --release
set "BUILD_EXIT=!errorlevel!"
if !BUILD_EXIT! neq 0 goto build_failed
if not exist "%~dp0target\release\RazerControl.exe" (
    echo Release exe missing after cargo build.
    goto build_failed
)

echo ##PROGRESS kind=build pct=100 label=Build complete
echo Release exe: %~dp0target\release\RazerControl.exe
echo Nothing was uploaded.
set "BUILD_EXIT=0"
goto build_done

:build_failed
set "BUILD_EXIT=1"

:build_done
echo.
echo Build command exited with code !BUILD_EXIT!.
if !BUILD_EXIT! equ 0 (
    powershell -NoProfile -Command "$p = New-Object Media.SoundPlayer 'C:\Windows\Media\Windows Ding.wav'; $p.PlaySync()"
) else (
    powershell -NoProfile -Command "$p = New-Object Media.SoundPlayer 'C:\Windows\Media\Windows Critical Stop.wav'; 1..3 | ForEach-Object { $p.PlaySync(); Start-Sleep -Milliseconds 200 }"
)
if !BUILD_EXIT! neq 0 if not defined RFC_NONINTERACTIVE pause
exit /b !BUILD_EXIT!
