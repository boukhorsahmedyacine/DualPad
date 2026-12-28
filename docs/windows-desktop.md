# Windows Desktop Experience & ViGEmBus Setup Assistant

## System Tray & Background Mode

- Release Windows builds (`windows_subsystem = "windows"`) run without a persistent console window. Pass `--console` (or set `DUALPAD_CONSOLE=1`) for diagnostic console output.
- The native Win32 system tray icon offers: Open DualPad, connected-player summary, quick links to Controllers / Game Profiles / Windows Devices / Diagnostics, Start with Windows, Start Minimized, Disconnect All, and clean Exit DualPad.
- Single-instance protection probes `/api/info` (`"app": "DualPad"`) so relaunching DualPad opens the existing dashboard instead of spawning duplicate workers.
- Optional **Start DualPad with Windows** (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\DualPad`) is **disabled by default**, uses quoted executable paths, requires no admin rights, and can be toggled off anytime.

## Live Windows Device Scanner

- Uses `XInputGetState` (user indices `0..3`) and SetupAPI/HID enumeration (`VID_054C` / `PID_05C4` or `PID_09CC` for DualShock 4).
- Runs outside gameplay loops and Tokio networking workers via `spawn_blocking` with debounced caching.
- Annotates `dualpadPort` and `origin = "virtual"` **only** on exact XInput user-index matches.
- Clearly distinguishes Android phone session, ViGEmBus allocation, Windows detection, and game recognition.

## Safe ViGEmBus Setup Assistant

- Upstream **ViGEmBus is retired/archived**. DualPad does **not** bundle any driver binary and **never** installs drivers automatically at startup.
- Official release reference: `v1.22.0` (`https://github.com/nefarius/ViGEmBus/releases/tag/v1.22.0`), publisher `Nefarius Software Solutions e.U.`, SHA-256 `89220a7865076b342892f98865f3499fb7c4cfd673159e89d352c360fd014c6a`.
- Installation requires explicit user consent in the dashboard, verifies TLS download + SHA-256 + Authenticode signature, reports exit code `3010` (reboot required) accurately, and removes temporary files.

> Real Windows tray behavior, Explorer restarts, `HKCU\Run`, live ViGEmBus installation, and physical XInput/DS4 detection are marked **Pending community hardware validation** in this cloud-validated beta.
