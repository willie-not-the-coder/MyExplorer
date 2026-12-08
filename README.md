# MyExplorer

MyExplorer is a Rust/egui Windows file manager with Material Symbols, persistent Explorer-style tabs, optional two-pane navigation, archive operations, search, preview, and configurable appearance. The active application and its Settings implementation are in `rust/material-engine/`. The release repository contains only components used by the active Rust build, Windows packaging workflow, or installer.

## Build on Windows

Requirements: stable Rust, the `x86_64-pc-windows-gnu` target, MSYS2 MinGW-w64 GCC, Windows PowerShell, and Inno Setup 6.

```powershell
rustup target add x86_64-pc-windows-gnu
scripts\build\build-explorer.bat
```

The batch script creates `rust/material-engine/Cargo.lock` when missing, then builds with `--locked`. Its portable output is `build\MyExplorer-portable.exe`. Build the installer with:

```powershell
$version = (Get-Content build\build-version.txt -Raw).Trim()
ISCC.exe "/DAppVersion=$version" installer\MyExplorer.iss
```

The installer output is `dist\MyExplorer-installer.exe`. GitHub Actions builds and uploads exactly two application outputs: `MyExplorer-portable.exe` and `MyExplorer-installer.exe`.

## Settings and persistence

The Settings dialog is implemented in `rust/material-engine/src/ui/options.rs`. Appearance is organized into Themes, Appearance, and Fonts sub-pages. The theme choices are Default, Light, and Dark. The Fonts page allows System (Segoe UI), Segoe UI Variable, Arial, Tahoma, or Consolas, with a live multi-size preview and text-rendering controls. Default follows the Windows theme. Corner style Default follows the operating system's native convention (rounded on Windows 11+, square on Windows 10); Rounded and Square force the corresponding treatment.

Preferences are serialized in the SQLite settings table. Navigation width, side-pane width, split-pane tab assignments and split ratio are saved when resized or changed; pending settings are flushed on shutdown.

## Patch08 fixes

Patch08 adds Windows OLE drag-out for file selections, per-user This PC / Win+E file-manager overrides with restoration, window-wide Glass/Acrylic transparency, deferred native “Show more options”, path-bar clipboard actions, Open With cancellation handling, file-list Ctrl+C/X/V shortcuts, and a This PC Analyze disk command. See `PATCH08-CHANGELOG.md` for implementation details and the Windows test checklist.

## Native components

Split view and Solid/Color/Glass/Acrylic materials are implemented natively in the Rust application. The reference-only C++, WPF, COM DLL, and icon-source trees are excluded from the release source because they are not compiled, linked, loaded, or installed by the active build. MyExplorer uses its own Win32/DWM implementation and does not register or inject an Explorer-targeted COM DLL into the stock Windows shell.

The Send to context-menu submenu provides Bluetooth transfer, ZIP compression, and Desktop shortcut creation. Bluetooth delegates to the Windows File Transfer experience; the Windows wizard may still require the user to select a receiver.

## Default file manager and restoration

The optional default-file-manager switch backs up the prior registry values and their types before changing folder, drive, Folder, and This PC handlers. Turning the switch off restores those saved values. Machine-wide registration uses UAC; per-user registration does not. Windows shell-owned surfaces such as Start and the taskbar continue to be managed by Windows.

## Release outputs

- `MyExplorer-portable.exe`
- `MyExplorer-installer.exe`

No generated executable binaries are checked into the source archive. Windows compilation and runtime validation must be performed by the Windows GitHub Actions runner.

## Patch09 and Patch10 build fixes

Patch09 restores the two Windows release helper scripts under `scripts/build/` and fixes the Rust function-pointer cast warning in the native shell drag vtable. Patch10 replaces the nested MSYS2/Bash-to-`cmd.exe` invocation with a PowerShell step that validates the helper scripts and Rust/MinGW tools, invokes the absolute batch-file path directly, and propagates its exit code. See `PATCH09-CHANGELOG.md` and `PATCH10-CHANGELOG.md`.

## Patch11 interaction and layout fixes

Patch11 improves current-frame shortcut focus handling and file clipboard paste, adds persistent selection payloads and OLE STA drag-out with Windows cursor feedback and move completion, extends This PC / Win+E namespace verbs, enables DWM full-window Mica/Acrylic backdrops with translucent egui surfaces, sizes Settings and Disk Analyzer dialogs relative to the current window, aligns the command/address rows, and keeps Analyze Disk only in the This PC command bar. See `PATCH11-CHANGELOG.md` for implementation details, Windows limitations and the target-platform test checklist.


## Patch13 drag, clipboard and transparency engine

Patch13 adapts the supplied donor's persistent drag lifecycle and Shell-native `IDataObject`/`SHDoDragDrop` drag-out to MyExplorer's own Rust modules, repairs file Ctrl+V dispatch, adds the drag hand symbol, introduces Solid/Color/Glass/Acrylic material modes with a maximum 50% manual transparency setting, and reduces title/address/command chrome heights by 10%. See `PATCH13-CHANGELOG.md` and `PATCH13-VERIFICATION.md`. Windows compilation and shell/DWM runtime validation are still required.


## Patch14

Patch14 restores the Patch13 ribbon/titlebar visuals, corrects native CF_HDROP clipboard ownership and file Ctrl+V routing, and adapts the uploaded WinUI material reference into MyExplorer's Rust/Win32 DWM material engine. See `PATCH14-CHANGELOG.md` and `PATCH14-VERIFICATION.md` for details and Windows testing requirements.


## Patch15 source cleanup

Patch15 fixes the Windows 0.61 `BOOL` import by using `windows::core::BOOL`. It also removes the unused C++ legacy application, old RC resource script, reference-only WPF/Explorer COM trees, and the unused Supercons glyph source. The active Rust build only consumes the icon and application manifest from `res/`; `build.rs` generates the executable resources itself. The build workflow and installer are retained. See `PATCH15-CHANGELOG.md`, `PATCH15-CLEANUP-REPORT.md`, and `PATCH15-VERIFICATION.md`.

## Patch16 shortcut modifier fix

Patch16 normalizes native Ctrl/Command modifier aliases before exact shortcut matching. This addresses the Windows CI regression where `ctrl=true, command=false` did not match egui's `Modifiers::COMMAND` pattern. Exact matching retains Shift and Alt distinctions. See `PATCH16-CHANGELOG.md` and `PATCH16-VERIFICATION.md`.
