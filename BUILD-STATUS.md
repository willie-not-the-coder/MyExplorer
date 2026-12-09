# Build status — Patch25

Patch25 is the current source update, based on the user-confirmed, successfully compiled Patch24 baseline. It retains the existing taskbar-safe maximize implementation and established UI/window effects. It strengthens rename-editor context-menu selection persistence and adds an opt-in WinRAR archive-opening setting under Options > View when system file icons are enabled.

Static verification passes (260 integrity checks), the verification script passes Python bytecode compilation, and the Cargo manifest parses as TOML. A Windows Rust build and `cargo test` were not run in this preparation environment because `cargo`, `rustc`, and `rustfmt` are unavailable. See `PATCH25-BUILD-STATUS.md` and `PATCH25-VERIFICATION.md` for test details.
