@echo off
title DualPad PC — 2-Player Wi-Fi Gamepad Hub
cd /d "%~dp0"
if not exist "dualpad-pc.exe" (
  echo Building DualPad PC...
  cd pc
  set "PATH=%USERPROFILE%\.cargo\bin;C:\gcc\bin;%PATH%"
  cargo build --release
  copy /Y "C:\Users\pc\.cargo-target\dualpad-pc\release\dualpad-pc.exe" "..\dualpad-pc.exe" >nul
  cd ..
)
echo Starting DualPad PC Hub...
dualpad-pc.exe
pause
