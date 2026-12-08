# MyExplorer build status — Patch21

Patch21 is based on the exact Patch20 source archive that the user reports compiled successfully. It preserves the Windows file Ctrl+V path, hidden-first-frame startup, custom titlebar, Patch10 ribbon styling, drag/drop and file operations.

## Patch21 changes

- F11 now uses a borderless work-area maximize instead of monitor fullscreen; the Windows taskbar remains visible.
- Replaced the old Material/Glass/Color transparency port with two independent effect profiles (Dark mode and Light mode).
- Each profile contains exactly Disabled, Solid, Transparent, Aero and Acrylic. Solid stores a user-selected sRGBA color.
- Adapted the Windows behavior of `flutter_acrylic.zip` into the native Rust/Win32 HWND backend without adding Flutter/Dart or another Cargo dependency.
- Removed the old `material.rs`, `legacy_material_engine.rs`, per-surface opacity/tint settings and UI controls. Mica and Tabbed are excluded.
- Existing Patch20 material settings are migrated to the nearest effect without overwriting existing Dark/Light profiles.

## Static verification

`scripts/verify-source.py` passes **245 static integrity checks**. Python verifier syntax and Cargo manifest parsing pass. Patch20 baseline application/reproduction, source ZIP CRC and SHA-256 checks pass.

## Build limitation

This preparation environment has no Cargo, rustc, rustfmt, PowerShell or Windows GNU/UCRT toolchain. Patch21 has not been compiled or run here. Use `.github/workflows/build.yml` on Windows x64 to compile and execute the full Rust test suite. Validate the five effects and taskbar-safe F11 behavior on Windows 10/11 hardware.
