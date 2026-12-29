@echo off
setlocal enabledelayedexpansion
title RailPipe Launcher

cd /d "%~dp0..\"

:menu
cls
echo ============================================================
echo   RailPipe - Zero-Cloud Multi-Path Local File Transfer
echo ============================================================
echo.
echo   [1] Preflight Check
echo   [2] Run Core Benchmarks
echo   [3] Launch Windows App (Dev)
echo   [4] Build ^& ADB-Install Android APK (Rebuilds Rust .so)
echo   [5] Run Full Test Suite
echo   [6] Install iperf3 (WinGet)
echo   [7] Build Windows Release App
echo   [Q] Quit
echo.
set /p "CHOICE=Select option: "

if /i "%CHOICE%"=="1" goto preflight
if /i "%CHOICE%"=="2" goto bench
if /i "%CHOICE%"=="3" goto windows
if /i "%CHOICE%"=="4" goto android
if /i "%CHOICE%"=="5" goto tests
if /i "%CHOICE%"=="6" goto install_iperf3
if /i "%CHOICE%"=="7" goto build_windows
if /i "%CHOICE%"=="Q" goto end
echo Invalid choice.
timeout /t 2 >nul
goto menu

:preflight
cls
powershell -ExecutionPolicy Bypass -File "%~dp0..\scripts\preflight.ps1"
pause
goto menu

:install_iperf3
cls
powershell -ExecutionPolicy Bypass -File "%~dp0..\scripts\preflight.ps1" -InstallIperf3
pause
goto menu

:bench
cls
echo Running railpipe-bench (release)...
cargo run --release -p railpipe-bench -- all --large-mb 96 --small-count 5000
pause
goto menu

:windows
cls
if not exist "%~dp0..\desktop\package.json" (
    echo [ERROR] desktop\package.json not found.
    pause
    goto menu
)
pushd "%~dp0..\desktop"
if not exist "node_modules" (
    echo Installing desktop npm dependencies...
    call npm install
)
echo Launching RailPipe Windows app (Tauri dev)...
call npx tauri dev
popd
pause
goto menu

:build_windows
cls
pushd "%~dp0..\desktop"
if not exist "node_modules" (
    call npm install
)
echo Building RailPipe Windows release installer...
call npx tauri build
popd
pause
goto menu

:android
cls
echo [1/3] Building Android Rust FFI libraries (cargo-ndk)...
powershell -ExecutionPolicy Bypass -File "%~dp0..\scripts\build-android-libs.ps1"
if errorlevel 1 (
    echo [ERROR] Failed to build Android native libraries.
    pause
    goto menu
)
echo [2/3] Building Android debug APK...
pushd "%~dp0..\android"
if exist "gradlew.bat" (
    call gradlew.bat assembleDebug
) else (
    echo [ERROR] android\gradlew.bat not found.
    popd
    pause
    goto menu
)
if errorlevel 1 (
    echo [ERROR] Gradle build failed.
    popd
    pause
    goto menu
)
popd
set "APK=%~dp0..\android\app\build\outputs\apk\debug\app-debug.apk"
if not exist "%APK%" (
    echo [ERROR] APK not found at %APK%
    pause
    goto menu
)
echo [3/3] Installing APK via ADB...
adb install -r "%APK%"
pause
goto menu

:tests
cls
echo Running Rust workspace tests...
cargo test -p railpipe-proto -p railpipe-core
if exist "%~dp0..\desktop\package.json" (
    echo Checking desktop frontend build...
    pushd "%~dp0..\desktop"
    call npm run build
    popd
)
pause
goto menu

:end
endlocal
exit /b 0
