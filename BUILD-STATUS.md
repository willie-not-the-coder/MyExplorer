# MyExplorer build status — Patch14 resumed source package

The active application is the Rust/egui target under `rust/material-engine`. This resumed package carries the interrupted Patch13→Patch14 changes for file clipboard Ctrl+V, Patch10 ribbon styling, configurable per-surface transparency/tint, runtime DWM backdrop selection and native caption-style cleanup.

Run `python3 scripts/verify-source.py` for static source verification (234 checks in the prepared workspace). Build and test the Windows release using `.github/workflows/build.yml` or `scripts/build/build-explorer.bat` on a Windows x64 runner with Rust and the MinGW/UCRT toolchain.

This workspace has not been compiled in the current environment because Cargo, rustc, rustfmt and the Windows GNU toolchain are unavailable. Do not treat this source ZIP as a compiled EXE.

Known platform caveats are documented in `PATCH14-RESUMED-CHANGELOG.md` and `PATCH14-RESUMED-VERIFICATION.md`.
