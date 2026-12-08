# MyExplorer build status — Patch15

The active application is the Rust/egui target under `rust/material-engine`. Patch15 is based on `MyExplorer-Patch14-Resumed-source.zip` and retains its ribbon/theme work, configurable per-surface transparency/tint, native DWM material mapping and file operations.

Patch15 changes file Ctrl+V capture to a one-shot request recorded in eframe's raw-input hook and dispatched after the current UI frame refreshes text-editor focus. Regression cases cover Ctrl-only Windows events, Command events, paste-only input, duplicate/repeat suppression, modified shortcuts and text-field preservation. The Windows clipboard open retry is extended to 600 ms.

The Explorer-targeted `ExplorerBlurMica.dll` and its COM registration/unregistration scripts are removed. Solid, Color, Glass and Acrylic are rendered by MyExplorer's Rust palette and applied through DWM to the HWND created for MyExplorer; the separate `explorer.exe` process is not modified by these theme settings.

Run `python3 scripts/verify-source.py` for static verification (**233 checks**). Build and test the Windows release using `.github/workflows/build.yml` or `scripts/build/build-explorer.bat` on a Windows x64 runner with Rust and the MinGW/UCRT toolchain.

The environment used to prepare this Patch15 source package has no Cargo, rustc, PowerShell or Windows GNU toolchain. The successful compilation log supplied in the request is for Patch14; Patch15 has not yet been compiled here and is not a prebuilt executable. Windows CI compilation and runtime testing remain required.
