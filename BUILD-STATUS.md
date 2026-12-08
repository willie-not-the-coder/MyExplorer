# MyExplorer build status — Patch17

Current source is Patch17, based on the exact resumed Patch16 source archive that the user successfully compiled.

Patch17 fixes file clipboard Ctrl+V with eframe event coalescing plus a foreground-MyExplorer HWND-scoped native Ctrl+V edge fallback. CF_HDROP takes priority over stale text-field focus, keydown/Paste pairs queue only one file transfer, and unavailable file paths now produce a visible toast and detailed clipboard logging.

Patch17 also fixes the material layering that concealed the Windows backdrop: the default egui panel/widget fills, status bar and other shared surfaces now preserve alpha. Windows 11 uses documented DWM Mica (Glass) / Desktop Acrylic (Acrylic) as primary per-window backdrops. AccentPolicy/legacy blur is fallback only. Glass/Acrylic are not accent-tinted; only Color uses the accent wash. No Explorer COM registration, DLL injection or Windows Explorer process modification is used.

Static verification: **241 checks passed**; verifier Python syntax check passed. Patch application/reproduction and source archive integrity are documented in `PATCH17-VERIFICATION.md`.

No Rust tests or Windows build are claimed for Patch17: Cargo, rustc and the Windows GNU toolchain are not available in the current preparation environment. Use the Windows GitHub Actions workflow to compile and run the full test suite, then verify native clipboard behavior and the visible DWM materials on the target Windows build.
