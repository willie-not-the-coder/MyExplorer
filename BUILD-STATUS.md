# Build status — Patch26 source package

Patch26 is a targeted source update based on the user-provided Patch25 archive. It preserves the existing Rust/egui application path, C++ shell integration, taskbar-safe maximize logic, custom titlebar, theme profiles, file operations, and Patch25 same-folder drag/move behavior.

The Patch26 source verifier passes **263 static integrity checks**. `scripts/verify-source.py` also passes Python bytecode compilation, and `rust/material-engine/Cargo.toml` parses successfully as TOML. The Windows executable and Rust unit tests were **not built or run in this environment**: Cargo, rustc, rustfmt, MinGW, and `windres` are unavailable here. Do not treat this package as a compiled Patch26 release binary.

Build on a Windows development machine with stable Rust/Cargo, the `x86_64-pc-windows-gnu` target, and MinGW `windres` by running `scripts\\build\\build-explorer.bat`. The existing `.github/workflows/build.yml` workflow provides the Windows CI build/test path.

## Platform notes

- Rounded HWND corners now use `DWMWA_WINDOW_CORNER_PREFERENCE` and are reasserted after custom-frame/effect changes. Microsoft documents this attribute from Windows 11 build 22000. The code probes DWM on Windows 10 as a compatibility check, but stock Windows 10 does not document/support this attribute. When rejected, it leaves the HWND rectangular rather than reintroducing aliased `SetWindowRgn` clipping.
- Taskbar previews remain on DWM's native live-window capture path. Effect transitions now request a synchronous repaint and DWM composition flush to avoid stale frames. A custom, un-tinted preview bitmap pipeline is not included; the operating system's live capture can still reflect the selected window effect. This requires runtime validation on Windows before claiming the preview is fully effect-independent.
- No `MyExplorer-portable.exe` was produced in this environment. The source archive and unified patch are commit-ready; the Windows build must be run to produce the executable.
