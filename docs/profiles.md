# Game Profiles

DualPad v1.2 ships **9 built-in profiles** and supports up to **32 custom profiles**:

1. `default` — 4× Xbox 360 when ViGEmBus is ready (adaptive Keyboard fallback only on this profile when ViGEmBus is unavailable)
2. `xbox-4p` — All 4 ports Xbox 360 (`xbox`)
3. `ds4-4p` — All 4 ports DualShock 4 (`ds4`; VID `0x054C`, PID `0x05C4` on P1/P3 and `0x09CC` on P2/P4 — two supported Sony PIDs, not four unique PIDs)
4. `pes-compat` — Alternating Xbox 360 / DualShock 4 (`[xbox, ds4, xbox, ds4]`)
5. `fifa-football` — Mixed Xbox / DS4 with classic FIFA keyboard preset on P1
6. `blur-racing` — Mixed Xbox / DS4 with racing trigger/deadzone tuning
7. `fighting-arcade` — Mixed Xbox / DS4 with fighting / arcade presets
8. `keyboard-4p` — Distinct non-conflicting 4-player keyboard presets
9. `mixed-controllers` — `P1` Xbox, `P2` DS4, `P3` Keyboard, `P4` Keyboard

## Immutable Profile IDs & Full CRUD

- Custom profiles created from the dashboard or API receive unique, immutable OS-random IDs (`prof-<16hex>`) completely independent of their display name.
- Names like `"PES 2026"` and `"PES-2026"`, duplicates, punctuation, spaces, and Unicode names (e.g. Arabic `"بيس ٢٠٢٦"`, French `"Tournoi Été"`) can coexist safely without overwriting each other.
- Legacy custom profiles with duplicate or reserved IDs are deduplicated automatically during config migration.
- Supported operations: **Create**, **Save As**, **Update**, **Rename** (preserves ID), **Duplicate**, **Delete**, **Set Default**, **Restore Default**, **Export**, and **Import** (with explicit `conflictPolicy`: `reject` [safe default, HTTP `409`], `keepBoth`, or `overwrite`).

## Safe Transactional Activation

- Activating a profile first preflights ViGEmBus availability. Virtual-controller profiles (`xbox-4p`, `ds4-4p`, `pes-compat`, `fifa-football`, `blur-racing`, `fighting-arcade`, `mixed-controllers`) return an explicit `409 Conflict` when ViGEmBus is unavailable instead of silently persisting keyboard fallback.
- Only ports whose configuration actually changed are touched; unchanged ports preserve their active controllers, ownership generations, keyboard refcounts, and rumble state.
- If a virtual controller worker fails to settle or settings persistence fails, changed ports are rolled back to the previous coherent configuration.

## Ownership & Validation

- Output modes, keyboard mappings, deadzones, trigger thresholds, and rumble intensity belong to **logical ports (`P1`–`P4`)** and are controlled by profiles.
- Device identities and Android touch layouts belong to each **physical phone**.
- Custom profile imports are strictly validated server-side (ID regex, character & UTF-8 byte limits, 64 KiB body cap, valid key names, valid deadzone/threshold/intensity ranges). Built-in profiles cannot be overwritten or deleted.
