# Govee H6178 Music Sync

<p align="center">
  <img src="assets/app_icon.png" alt="Govee H6178 Music Sync" width="96" />
</p>

<p align="center">
  <b>Ultra-fast, native Rust Windows 10/11 desktop app for Govee H6178 (<code>H61780A1</code>) USB Bluetooth LED strips.</b><br/>
  Zero Python, zero .NET, zero JVM — plug &amp; play installer with silky-smooth, punchy WASAPI music sync and motherboard RGB matching.
</p>

<p align="center">
  <a href="https://github.com/deep00987/govee-music-sync/releases/latest">
    <img src="https://img.shields.io/github/v/release/deep00987/govee-music-sync?style=for-the-badge&color=f028fa" alt="Latest Release" />
  </a>
  <img src="https://img.shields.io/badge/Windows-10%20%2F%2011-0078D6?style=for-the-badge&logo=windows" alt="Windows 10/11" />
  <img src="https://img.shields.io/badge/Built%20with-Rust-orange?style=for-the-badge&logo=rust" alt="Rust" />
</p>

---

## Download (`v3.1.0`)

Grab the latest builds from **[Releases](https://github.com/deep00987/govee-music-sync/releases/latest)**:

| File | Description | Size | SHA-256 |
| --- | --- | --- | --- |
| **`GoveeMusicSync-Setup.exe`** | Per-user plug & play Windows installer (Start Menu + Desktop shortcuts, clean uninstaller, no admin needed) | `2.2 MB` | `b5abc3369be68d53f78786f59219ccc9b0e931580244ebefb788958e36881ab8` |
| **`GoveeMusicSync.exe`** | Portable single-file executable | `5.6 MB` | `7caa37b5b3e7549bbffc286a24f28aa62caceaba767760a84a94f6b36e3c55a5` |

> **SmartScreen note:** Unsigned hobby builds trigger Windows SmartScreen ("Unknown publisher"). Click **More info → Run anyway**.

---

## Features

### Minimalist Two-Mode UI
- **Normal Mode** — *completely ignores audio even while music plays*:
  - Styles: `Solid`, `Breathe`, `Color Flow`, `Aurora`, `Ember`
  - Colors: `Single Color`, `Palette`, `Dynamic`
  - Controls: `Brightness`, `Speed`
- **Music Mode** — *real-time WASAPI loopback rhythm sync (zero microphone needed)*:
  - Styles:
    - **Pulse** — deep calm trough with snappy kick slams & smooth fades
    - **Rhythm** — punchy kicks & snares with balanced full-spectrum musical swings
    - **Drop** — ducks dark before drops (up to blackout on tension cuts), then explodes bright on impact
    - **Sparkle** — restrained bass bed with crisp snare & hi-hat shimmer flares
    - **Wave** — hypnotic liquid glow steered by song energy & beats
  - Colors: `Single Color`, `Palette`, `Gradient`, `Dynamic`
  - Controls: `Brightness`, `Sensitivity`, `Smoothness`, `Floor Glow`

### Under the Hood
- **Real-time DSP (`src/dsp.rs`):** Combines a **16-band triangular Mel filterbank** (inspired by Scott Lawson's `audio-reactive-led-strip` / `LedFx`), **MilkDrop v2.25c** self-normalizing relative bands (`bass_rel`, `mid_rel`, `treb_rel`), dual-band spectral flux (`40–185 Hz` kicks + `1.5–8 kHz` snares/claps), pre-drop tension/bass-cut detection, and FPS-independent `ExpFilter` envelopes.
- **Zero-lag onset delivery (`src/audio.rs` + `src/main.rs`):** Non-destructive `peek()` prevents UI repaints from dropping latched kicks/snares/drops, with an `18 ms` onset bypass so beats hit the strip right on time.
- **Auto-follows Bluetooth headphones (`src/audio.rs`):** Polls Windows' default multimedia render endpoint every `600 ms` and cleanly rebinds WASAPI loopback when switching between speakers and BT headsets (explicit device pins in Settings stay pinned).
- **Ultra-low-latency BLE (`src/ble.rs` + `src/protocol.rs`):** Uses a single-slot **latest-frame mailbox** (stale frames are dropped automatically instead of queuing lag), supports Govee H617x opcodes (`rgb`, `rgb_seg`, `rgb_legacy`), built-in **Test R→G→B→Sync** button, and automatic 2s keep-alive heartbeat.
- **Motherboard RGB match:** One-click **`#F028FA`** (`rgb(240, 40, 250)`) quick swatch, curated palettes (*Motherboard Glow*, *Cyberpunk*, *Expedition 33*, *Neon Sunset*, *Ocean Ice*, *Blood Moon*), and per-channel R/G/B tint calibration.

---

## Quick Start on Windows 10 / 11

1. Run **`GoveeMusicSync-Setup.exe`** and launch **Govee H6178 Music Sync**.
2. Close the **Govee Home** phone app (BLE strips allow only 1 active connection) and make sure **Bluetooth is ON**.
3. Click **Connect**, then open **Settings → Test** if you want to verify `R → G → B → Sync`.
   - If power responds but colors don't change, switch **Protocol** to `rgb_seg` (or `rgb_legacy`) and test again.
4. Pick **Normal Mode** or **Music Mode**! Settings auto-save to `%APPDATA%\GoveeMusicSync\config.json` and carry over cleanly across updates.

### Tuning Tips
- For maximum punch with silky fades: try **Drop** or **Rhythm** with **Smoothness `0.25–0.35`** and **Floor Glow `0.00–0.05`**.
- Keep **Audio Output** in Settings on **Default** so connecting/disconnecting Bluetooth headphones switches automatically.
- Note: Classic BT audio (A2DP) and BLE share your PC's single Bluetooth radio; small BLE frame-rate dips under heavy audio traffic are normal and handled smoothly by the `dt`-independent filter.

---

## Project Layout

```text
src/
├── audio.rs      # WASAPI loopback capture, BT headphone auto-rebind & lossless trigger peek
├── ble.rs        # btleplug WinRT worker with single-slot latest-frame mailbox
├── config.rs     # Persistent JSON config (%APPDATA%\GoveeMusicSync\config.json)
├── dsp.rs        # 16-band Mel filterbank, MilkDrop excess, dual-band flux & pre-drop detection
├── lib.rs        # Library exports
├── main.rs       # Minimalist eframe/egui desktop UI & onset-bypass render loop
├── modes.rs      # Normal & Music lighting engines with snap-attack / ExpFilter smoothing
└── protocol.rs   # Govee H6178 20-byte XOR-signed BLE packet builders
installer/
└── GoveeMusicSync.nsi  # Per-user LZMA NSIS installer script
assets/
├── app_icon.ico / app_icon.png
└── app.rc        # Windows version & icon resources
```

---

## Building from Source

### Run Unit Tests (Linux / Windows)
```bash
cargo test --lib
```
*(Linux tests require `libdbus-1-dev` and `pkg-config` for `btleplug`'s crate build.)*

### Cross-compile Windows Release + Installer (from Linux)
Requires Rust target `x86_64-pc-windows-gnu`, `gcc-mingw-w64-x86-64`, `mingw-w64-tools`, and `nsis`:
```bash
cargo build --release --target x86_64-pc-windows-gnu
makensis installer/GoveeMusicSync.nsi
```
Output lands at `target/x86_64-pc-windows-gnu/release/GoveeMusicSync.exe` and `dist/GoveeMusicSync-Setup.exe`.

The compiled Windows binary imports **only built-in Windows 10/11 system DLLs** (`kernel32`, `user32`, `gdi32`, `OPENGL32`, `ole32`, `oleaut32`, `advapi32`, `shell32`, `shlwapi`, `propsys`, `dwmapi`, `uxtheme`, `imm32`, `ntdll`, `msvcrt`, `bcryptprimitives`, `api-ms-win-core-winrt-l1-1-0`, `api-ms-win-core-synch-l1-2-0`).

---

## Credits & Inspiration
- [Scott Lawson — `audio-reactive-led-strip`](https://github.com/scottlawsonbc/audio-reactive-led-strip) & [LedFx](https://github.com/LedFx/LedFx) (triangular Mel filterbank & exponential smoothing)
- MilkDrop v2.25c `DoCustomSoundAnalysis()` (self-normalizing relative audio bands)
- [`btleplug`](https://github.com/deviceplug/btleplug), [`wasapi`](https://github.com/HEnquist/wasapi-rs), [`rustfft`](https://github.com/ejmahler/RustFFT), and [`egui` / `eframe`](https://github.com/emilk/egui)
