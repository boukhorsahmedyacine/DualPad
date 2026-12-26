@echo off
setlocal EnableExtensions
title DualPad PC v1.1.0 — 2-Player Authenticated Wi-Fi Gamepad Hub
cd /d "%~dp0"

set "EXE_PATH=%~dp0dualpad-pc.exe"

if not exist "%EXE_PATH%" (
  echo DualPad executable not found. Attempting to build from source...
  if not exist "%~dp0pc\Cargo.toml" (
    echo ERROR: Neither dualpad-pc.exe nor pc\Cargo.toml was found in "%~dp0".
    echo Download the Windows release package or run from the repository root.
    pause
    exit /b 1
  )

  set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
  if exist "C:\gcc\bin" set "PATH=C:\gcc\bin;%PATH%"

  where cargo >nul 2>nul
  if errorlevel 1 (
    echo ERROR: Rust toolchain (cargo) not found on PATH.
    echo Install Rust from https://rustup.rs/ and retry, or download a prebuilt release.
    pause
    exit /b 1
  )

  pushd "%~dp0pc"
  cargo build --release --locked
  if errorlevel 1 (
    popd
    echo.
    echo ERROR: cargo build failed. Refusing to launch a stale binary.
    pause
    exit /b 1
  )

  if exist "target\release\dualpad-pc.exe" (
    copy /Y "target\release\dualpad-pc.exe" "%EXE_PATH%" >nul
  ) else if exist "%USERPROFILE%\.cargo-target\dualpad-pc\release\dualpad-pc.exe" (
    copy /Y "%USERPROFILE%\.cargo-target\dualpad-pc\release\dualpad-pc.exe" "%EXE_PATH%" >nul
  ) else (
    popd
    echo ERROR: Build succeeded but dualpad-pc.exe was not found in target\release.
    pause
    exit /b 1
  )
  popd
)

echo Starting DualPad PC v1.1.0...
"%EXE_PATH%"
set "RUN_RC=%ERRORLEVEL%"
if not "%RUN_RC%"=="0" (
  echo.
  echo DualPad exited with code %RUN_RC%.
  pause
)
exit /b %RUN_RC%
