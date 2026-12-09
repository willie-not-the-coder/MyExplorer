# Build status — Patch22

- Source baseline: MyExplorer Patch21.
- Appearance has independent Dark and Light profiles with Disabled, Solid, Colors, Transparent, Aero and Acrylic. Solid is Flutter Acrylic's native state 1 with the donor's original Dark/Light tints; Colors keeps the custom sRGBA picker. Patch21's prior Solid selections migrate to Colors once.
- Borderless maximize uses the current monitor's work area (`rcWork`) in `WM_GETMINMAXINFO`, with a correction pass for a window already maximized before subclass installation. This is intended to keep the taskbar visible.
- Startup reveal waits for one confirmed themed frame, then fades a theme-colored cover over 140 ms.
- Rename TextEdit has its own right-click Cut/Copy/Paste/Select all menu; the active row yields pointer input to the editor, and background context menus are disabled during rename.
- Popup windows use a theme-aware, darkened 98%-opaque fill, while the root client surface remains transparent for glass effects.
- `python3 scripts/verify-source.py` passes 252 static integrity checks.

This preparation environment does not provide Cargo, rustc or a Windows runtime. Patch22 is not compiled or runtime-tested here. Run the Windows x64 GitHub Actions build and the manual validation checklist in `PATCH22-VERIFICATION.md` before release.
