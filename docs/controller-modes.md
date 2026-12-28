# DualPad v1.2 Controller Output Modes

Each of the four logical DualPad ports (`Port 1`–`Port 4`) can run an independent output mode configured from the PC dashboard or via a Game Profile:

| Mode Key | Virtual Output | Driver Required | Notes |
|---|---|---|---|
| `xbox` | Xbox 360 (`XUSB` / XInput) | ViGEmBus (Windows) | Mapped to XInput user slots `0..3` when allocated. |
| `ds4` | DualShock 4 (`DS4` / HID) | ViGEmBus (Windows) | Sony VID `0x054C` / PID `0x05C4` (wired). Touchpad & gyro sensors are **not** emulated. |
| `keyboard` | Host Keyboard Emulation | None | Works on Windows (`SendInput` extended scan codes) and reports unsupported backend safely on non-Windows. |
| `disabled` | No output | None | Port accepts no input output until re-enabled. |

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
- On non-Windows hosts (e.g., Linux), both `xbox` and `ds4` options are disabled cleanly in the dashboard and the host stays in Keyboard Mode Only without claiming controller support.
