<p align="left">
  <img src="assets/icon.png" width="72" alt="RazerControl logo">
</p>

# RazerControl

A lightweight, native Windows Rust utility for controlling Razer peripheral hardware functions without running Razer Synapse. Built with `eframe`/`egui`, `hidapi`, and direct Win32/COM APIs.

This project is licensed under the MIT license and is not officially endorsed by Razer, Inc. It is not affiliated with Razer Inc.

## Features

- **Ultra-lightweight tray startup (`--minimized`):** Applies saved hardware settings and parks in the Windows system tray at ~0% CPU and minimal RAM until you open the window.
- **BlackWidow V3:**
  - Hardware Game Mode (disables Windows key)
  - Optional low-level keyboard hook to block `Alt+Tab` and `Alt+F4` while Game Mode is active
  - USB polling rate selector (`125 Hz`, `500 Hz`, `1000 Hz`)
- **Leviathan V2 X, Kraken Ultimate & Base Station V2 Chroma:**
  - Quick default Windows playback output switcher (also available from the tray right-click menu)
  - Per-device Windows volume and mute controls
  - Leviathan V2 X hardware EQ presets (`Flat`, `Game`, `Movie`, `Music`, and a custom 10-band EQ from `-10 dB` to `+10 dB`)
  - Leviathan V2 X idle timeout and power-saving mode
- **Seiren V3 Mini:**
  - Windows microphone gain / input level and mute controls, plus quick links to Windows Recording Properties
- **Kiyo X:**
  - DirectShow UVC hardware controls (Brightness, Contrast, Saturation, White Balance, Sharpness, Exposure, Focus, Zoom, etc.) with Auto/Manual toggles
  - Save, apply, and delete custom camera profiles
- **Optional Chroma RGB Control:**
  - Remembers whether Chroma Control was on or off, plus the last target, effect, color, brightness, and wave direction
  - Supports brightness and basic effects (`Off`, `Static`, `Breathing`, `Spectrum Cycle`, `Wave`, `Reactive`) when enabled
- **Start with Windows:** Optional `HKCU\...\Run` autostart toggle (launches `--minimized`). Settings persist in `%APPDATA%\RazerControl\config.json` (automatically migrated from `%APPDATA%\razer-func-ctrl\config.json` if present).
- **Missing device preview:** In a debug build, Settings can show pages for devices that are not connected. Those pages stay marked not found, and their controls do not send hardware commands. Release builds hide this option and ignore it.

## Supported Devices

| Device | USB VID:PID |
| --- | --- |
| Razer BlackWidow V3 | `1532:024E` |
| Razer Kraken Ultimate | `1532:0527` |
| Razer Leviathan V2 X | `1532:054A` |
| Razer Seiren V3 Mini | `1532:056A` |
| Razer Kiyo X | `1532:0E06` |
| Razer Base Station V2 Chroma | `1532:0F20` |

## Building from Source (Windows)

Requires the [Rust toolchain](https://rustup.rs/) (MSVC target).

```powershell
cargo build --release
```

The standalone executable will be output to `target\release\RazerControl.exe`.

## Usage

- Run `RazerControl.exe` normally to open the control window.
- Run `RazerControl.exe --minimized` to apply saved settings and start silently in the system tray.
- Starting RazerControl again brings the existing window forward instead of opening a second copy.
- Minimizing the window hides it to the system tray; click the tray icon to restore it or right-click to switch audio outputs / exit.

## License

Licensed under the [MIT License](LICENSE).

This project is not affiliated with Razer Inc. It is not officially endorsed by Razer, Inc.
