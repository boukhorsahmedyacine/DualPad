@echo off
title DualPad PC — 2-Player Wi-Fi Gamepad Hub
cd /d "%~dp0"
if not exist "dualpad-pc.exe" (
  echo Building DualPad PC...
  cd pc
  set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
  if exist "C:\gcc\bin" set "PATH=C:\gcc\bin;%PATH%"
  cargo build --release
  if exist "target\release\dualpad-pc.exe" (
    copy /Y "target\release\dualpad-pc.exe" "..\dualpad-pc.exe" >nul
  ) else if exist "%USERPROFILE%\.cargo-target\dualpad-pc\release\dualpad-pc.exe" (
    copy /Y "%USERPROFILE%\.cargo-target\dualpad-pc\release\dualpad-pc.exe" "..\dualpad-pc.exe" >nul
  )
  cd ..
)
echo Starting DualPad PC Hub...
dualpad-pc.exe
pause
