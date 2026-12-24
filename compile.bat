@echo off
setlocal EnableExtensions EnableDelayedExpansion
cd /d "%~dp0"
rem Usage:
rem   compile.bat           - dev mode: build, launch, then rebuild on save
rem   compile.bat build     - cargo build only (no launch)
rem   compile.bat run       - launch existing debug exe (build if missing)
rem   compile.bat release   - cargo build --release, then launch
rem
rem This is a native egui app, so a save rebuilds and restarts the window.
rem Keep this window open while dev mode is running.
rem This app does not need Administrator.
rem This script never uploads to a server or website.

if exist "%USERPROFILE%\.cargo\bin\cargo.exe" (
    set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
)

set "RFC_BUILD_ONLY="
set "RFC_RUN_ONLY="
set "RFC_RELEASE="

:parse_args
if "%~1"=="" goto args_done
if /i "%~1"=="build" (
    set "RFC_BUILD_ONLY=1"
    shift
    goto parse_args
)
if /i "%~1"=="run" (
    set "RFC_RUN_ONLY=1"
    shift
    goto parse_args
)
if /i "%~1"=="release" (
    set "RFC_RELEASE=1"
    shift
    goto parse_args
)
shift
goto parse_args

:args_done

where cargo >nul 2>&1
if errorlevel 1 (
    echo cargo was not found. Install the Rust toolchain, then run compile.bat again.
    goto build_failed
)

call :resolve_exes
call :kill_app
if errorlevel 1 goto build_failed

set "RFC_CARGO_BUILD=cargo build"
if defined RFC_RELEASE set "RFC_CARGO_BUILD=cargo build --release"

if defined RFC_BUILD_ONLY goto do_build_only
if defined RFC_RUN_ONLY goto do_run
if defined RFC_RELEASE goto do_release

call :do_dev
if !BUILD_EXIT! neq 0 goto build_failed
goto build_done

:do_release
call :do_cargo_build
if !BUILD_EXIT! neq 0 goto build_failed
call :launch_app
if !BUILD_EXIT! neq 0 goto build_failed
goto build_done

:do_build_only
echo Build-only mode: compiling ^(no launch^)...
call :do_cargo_build
if !BUILD_EXIT! neq 0 goto build_failed
echo.
echo Build succeeded: !EXE!
goto build_done

:do_dev
echo.
echo Dev mode.
echo Save a file under src\ or assets\ and the app rebuilds and restarts.
echo Keep this window open. Close it or press Ctrl+C to stop.
echo.
call :do_cargo_build
if !BUILD_EXIT! neq 0 exit /b !BUILD_EXIT!
call :launch_app
if !BUILD_EXIT! neq 0 exit /b !BUILD_EXIT!
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\dev-reload.ps1" -ProjectRoot "%~dp0."
set "BUILD_EXIT=!errorlevel!"
exit /b !BUILD_EXIT!

:do_run
if not exist "!EXE!" (
    echo Exe missing - building first...
    call :do_cargo_build
    if !BUILD_EXIT! neq 0 goto build_failed
)
call :launch_app
if !BUILD_EXIT! neq 0 goto build_failed
goto build_done

:kill_app
echo Stopping running Razer Functional Control...
call :app_running
if errorlevel 1 (
    echo No running Razer Functional Control process.
    exit /b 0
)

taskkill /F /IM razer-func-ctrl.exe /T >nul 2>&1
ping -n 2 127.0.0.1 >nul

call :app_running
if errorlevel 1 (
    echo Stopped Razer Functional Control.
    exit /b 0
)

echo Could not close Razer Functional Control. Close it from the tray, then run compile.bat again.
exit /b 1

:app_running
tasklist /FI "IMAGENAME eq razer-func-ctrl.exe" | find /I "razer-func-ctrl.exe" >nul
if not errorlevel 1 exit /b 0
exit /b 1

:resolve_exes
if defined RFC_RELEASE (
    set "EXE=%~dp0target\release\razer-func-ctrl.exe"
) else (
    set "EXE=%~dp0target\debug\razer-func-ctrl.exe"
)
exit /b 0

:launch_app
echo.
echo Launching: !EXE!
if not exist "!EXE!" (
    echo Launch exe missing: !EXE!
    set "BUILD_EXIT=1"
    exit /b 1
)
start "Razer Functional Control" /D "%~dp0" "!EXE!"
if errorlevel 1 (
    echo Could not start Razer Functional Control.
    set "BUILD_EXIT=1"
    exit /b 1
)
echo Razer Functional Control is running. Close the window or use the tray icon to quit.
set "BUILD_EXIT=0"
exit /b 0

:do_cargo_build
echo.
echo Running: !RFC_CARGO_BUILD!
call !RFC_CARGO_BUILD!
set "BUILD_EXIT=!errorlevel!"
if !BUILD_EXIT! equ 0 exit /b 0
echo.
echo Build failed ^(exit !BUILD_EXIT!^). Cleaning stale objects and retrying once...
call cargo clean -p razer-func-ctrl
call !RFC_CARGO_BUILD!
set "BUILD_EXIT=!errorlevel!"
exit /b !BUILD_EXIT!

:build_failed
set "BUILD_EXIT=1"

:build_done
echo.
echo Compile command exited with code !BUILD_EXIT!.
if !BUILD_EXIT! equ 0 (
    powershell -NoProfile -Command "$p = New-Object Media.SoundPlayer 'C:\Windows\Media\Windows Ding.wav'; $p.PlaySync()"
) else (
    powershell -NoProfile -Command "$p = New-Object Media.SoundPlayer 'C:\Windows\Media\Windows Critical Stop.wav'; 1..3 | ForEach-Object { $p.PlaySync(); Start-Sleep -Milliseconds 200 }"
)
if !BUILD_EXIT! neq 0 pause
exit /b !BUILD_EXIT!
