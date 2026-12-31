@echo off
setlocal EnableExtensions
title DualPad PC v1.2.0-beta.1 - 4-Player Authenticated Wi-Fi Gamepad Hub
cd /d "%~dp0"

set "EXE_PATH=%~dp0dualpad-pc.exe"
if exist "%EXE_PATH%" goto :run_exe

echo DualPad executable not found. Attempting to build from source...
if exist "%~dp0pc\Cargo.toml" goto :check_cargo
echo ERROR: Neither dualpad-pc.exe nor pc\Cargo.toml was found in "%~dp0".
echo Download the Windows release package or run from the repository root.
if not "%NO_WINDOW%"=="1" pause
exit /b 1

:check_cargo
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
if exist "C:\gcc\bin" (
  set "PATH=C:\gcc\bin;%PATH%"
  if not defined RUSTFLAGS set "RUSTFLAGS=-C link-self-contained=yes"
)

where cargo >nul 2>nul
if not errorlevel 1 goto :do_build
echo ERROR: Rust toolchain [cargo] not found on PATH.
echo Install Rust from https://rustup.rs/ and retry, or download a prebuilt release.
if not "%NO_WINDOW%"=="1" pause
exit /b 1

:do_build
pushd "%~dp0pc"
cargo build --release --locked
if not errorlevel 1 goto :copy_built
popd
echo.
echo ERROR: cargo build failed. Refusing to launch a stale binary.
if not "%NO_WINDOW%"=="1" pause
exit /b 1

:copy_built
if exist "target\release\dualpad-pc.exe" (
  copy /Y "target\release\dualpad-pc.exe" "%EXE_PATH%" >nul
) else if exist "%USERPROFILE%\.cargo-target\dualpad-pc\release\dualpad-pc.exe" (
  copy /Y "%USERPROFILE%\.cargo-target\dualpad-pc\release\dualpad-pc.exe" "%EXE_PATH%" >nul
) else (
  popd
  echo ERROR: Build succeeded but dualpad-pc.exe was not found in target\release.
  if not "%NO_WINDOW%"=="1" pause
  exit /b 1
)
popd

:run_exe
echo Starting DualPad PC v1.2.0-beta.1...
if "%NO_WINDOW%"=="1" goto :run_wait
start "" "%EXE_PATH%" %*
exit /b 0

:run_wait
"%EXE_PATH%" %*
set "RUN_RC=%ERRORLEVEL%"
if not "%RUN_RC%"=="0" echo DualPad exited with code %RUN_RC%.
exit /b %RUN_RC%
