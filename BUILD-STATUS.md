# MyExplorer build status — Patch20

Patch20 is based on the user's successfully compiled Patch19 source package. It retains Patch19's Windows registry theme-read correction, Patch17's working file Ctrl+V path, the Patch18 hidden-startup/theme initialization path, and the resumed Patch14/Patch10 ribbon styling.

## Patch20 changes

- The eframe root viewport remains hidden while MyExplorer loads saved settings, installs the app palette/fonts, captures its HWND, applies native material/titlebar styles, and paints the UI. It is revealed only after the first frame is marked complete and two consecutive frames confirm the same current appearance/window state and the verified borderless caption style.
- Windowed, maximized and fullscreen transitions are tracked. DWM material and custom caption styles are reapplied when state changes or Windows/winit restores native caption/system-menu style bits.
- Glass/Mica and Acrylic/Desktop Acrylic are attempted with the documented DWM system-backdrop type on supported Windows 11 builds in every top-level state. The older AccentPolicy path is now a runtime fallback only when the DWM request is unavailable or rejected; fullscreen is no longer automatically downgraded.
- The native titlebar/system-menu/minimize/maximize flags are removed from MyExplorer's HWND while retaining WS_THICKFRAME for resize handling. The minimize/maximize/close buttons remain MyExplorer-rendered, and Alt+F4 is handled by the application.
- The Ribbon/tab row uses its maximized/fullscreen top-edge hit area in either mode; no fullscreen-specific stock theme is used. F11 toggles borderless fullscreen through the same state-aware lifecycle.

## Static verification

`scripts/verify-source.py` passes **253 static integrity checks**. Checks cover hidden reveal gating, current-window-state verification, titlebar style repair, fullscreen DWM material plans, Windows 10 pre-Acrylic fallback and the shared windowed/fullscreen ribbon behavior.

## Build limitation

This preparation environment has no `cargo`, `rustc`, `rustfmt`, PowerShell or Windows GNU/UCRT toolchain. Patch20 has not been compiled or run on Windows here. The user's successful Patch19 build is the baseline only; run `.github/workflows/build.yml` on the Windows x64 runner to compile Patch20 and execute the Rust tests. DWM material rendering and window-style behavior still require runtime validation on Windows 10 and Windows 11 hardware.
