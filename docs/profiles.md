# Game Profiles

DualPad v1.2 ships **9 built-in profiles** and supports up to **32 custom profiles** (save, delete, JSON export, and validated JSON import up to 64 KiB):

1. `default` — 4× Xbox 360 (or Keyboard fallback when ViGEmBus is unavailable)
2. `xbox-4p` — All 4 ports Xbox 360
3. `ds4-4p` — All 4 ports DualShock 4
4. `pes-compat` — Alternating Xbox 360 / DualShock 4 (`[xbox, ds4, xbox, ds4]`)
5. `fifa-football` — Dual-stick football layout defaults across 4 ports
6. `blur-racing` — Racing trigger/deadzone tuning
7. `fighting-arcade` — Fighting / arcade presets
8. `keyboard-4p` — Distinct non-conflicting 4-player keyboard presets
9. `mixed-controllers` — Mixed Xbox / DS4 / Keyboard example

## Ownership & Safety

- Output modes, keyboard mappings, deadzones, trigger thresholds, and rumble intensity belong to **logical ports (`P1`–`P4`)** and are controlled by profiles.
- Device identities and Android touch layouts belong to each **physical phone**.
- Custom profile imports are strictly validated server-side (ID regex, length limits, 64 KiB body cap, valid key names, valid deadzone/threshold/intensity ranges). Built-in profiles cannot be overwritten or deleted.
