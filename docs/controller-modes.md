# DualPad v1.2 Controller Output Modes

Each of the four logical DualPad ports (`Port 1`–`Port 4`) can run an independent output mode configured from the PC dashboard or via a Game Profile:

| Mode Key | Virtual Output | Driver Required | Notes |
|---|---|---|---|
| `xbox` | Xbox 360 (`XUSB` / XInput) | ViGEmBus (Windows) | Mapped to XInput user slots `0..3` when allocated. |
| `ds4` | DualShock 4 (`DS4` / HID) | ViGEmBus (Windows) | Sony VID `0x054C`; PID `0x05C4` (Rev 1) on P1/P3 and `0x09CC` (Rev 2) on P2/P4 (wired). **Two supported PIDs, not four unique PIDs.** Touchpad & gyro sensors are **not** emulated. |
| `keyboard` | Host Keyboard Emulation | None | Works on Windows (`SendInput` extended scan codes) and uses a no-op/unsupported backend on non-Windows. |
| `disabled` | No output | None | Port accepts no controller output until re-enabled. |

## Six-Layer Identity Model

DualPad keeps these six concepts strictly distinct:

1. **Logical DualPad Port (`P1`–`P4`):** DualPad's internal assignment slot and owner of per-port settings.
2. **Virtual Controller Instance:** The ViGEmBus target handle created for that port (`Xbox 360` or `DualShock 4`).
3. **Vendor ID (VID):** USB vendor identifier (`0x045E` for Xbox 360, `0x054C` for Sony DualShock 4).
4. **Product ID (PID):** Supported USB product identifier. For DualShock 4, ViGEmBus accepts Sony wired Rev 1 (`0x05C4`) and Rev 2 (`0x09CC`). DualPad alternates `P1/P3 -> 0x05C4` and `P2/P4 -> 0x09CC`; it does **not** invent four unique Sony PIDs.
5. **Windows Device Enumeration:** The XInput user index (`0..3`) or HID/DirectInput instance order assigned by Windows (affected by existing physical controllers).
6. **Game Recognition:** How an individual game (e.g. PES / eFootball, FIFA, Steam Input) detects, orders, or merges those Windows devices.

## Visual Style vs. Output Mode

Android button labels (`PlayStation` vs. `Xbox`) are completely independent of the PC port's virtual controller mode. A phone showing PlayStation labels can drive an Xbox 360 virtual controller, and vice versa.

## Physical-to-Logical Button Mapping

- `A` ↔ `Cross`
- `B` ↔ `Circle`
- `X` ↔ `Square`
- `Y` ↔ `Triangle`
- `LB` / `RB` ↔ `L1` / `R1`
- `LT` / `RT` ↔ `L2` / `R2` (analog `0..255` + digital bit when pressed)
- `Back` / `Start` ↔ `Share` / `Options`
- `Guide` ↔ `PS` (special byte bit 0 on DS4)

## DS4 ABI & Conversion Notes

- Exact 10-byte `DS4_REPORT` structure verified via compile-time `size_of` and `offset_of!` assertions.
- Stick axes convert signed `i16` to unsigned `u8` with **vertical axis inversion** (`-32768 -> 0xFF`, `0 -> 0x80`, `+32767 -> 0x00` on Y).
- D-pad encodes all 8 HAT directions (`0..=7`) plus neutral (`8`), canceling opposing cardinal inputs.
- Rumble output report reads `small_motor` first, then `large_motor` per official `ViGEmClient` `BusShared.h`.
- On non-Windows hosts (e.g., Linux), virtual controller modes are unavailable, the dashboard disables `xbox`/`ds4` selectors, and activating virtual-controller profiles returns an explicit `409 Conflict` instead of silently overwriting settings with keyboard fallback.
