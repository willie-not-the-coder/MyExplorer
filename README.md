# MyExplorer

MyExplorer is a Rust/egui Windows file manager with Material Symbols, persistent Explorer-style tabs, optional two-pane navigation, archive operations, search, preview, and configurable appearance. The active application and its Settings implementation are in `rust/material-engine/`. The previous C++ implementation remains in the repository as a legacy reference and is not part of the current Windows build.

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

## Material engine ownership

Solid, Color, Glass and Acrylic are built into MyExplorer. Rust paints alpha-capable background, ribbon, address/command bars, navigation sidebar, status bar, cards and popup surfaces. On supported Windows 11 builds, the Windows backend applies the documented DWM Mica (Glass) or Desktop Acrylic (Acrylic) system backdrop to MyExplorer's own top-level HWND; older builds use the legacy per-HWND blur-behind/AccentPolicy fallback. Glass/Acrylic surfaces do not receive an accent-color wash; accent tint belongs to Color mode. These effects do not install a shell extension, inject a DLL, or change the appearance of the separate Windows Explorer process. The donor's Explorer-targeted `ExplorerBlurMica.dll` and its COM registration scripts are not packaged or used.

Split view is implemented natively in MyExplorer's Rust tab model in `rust/material-engine/src/ui/splitview.rs`.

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

## Resumed Patch14 source package

This working tree includes the resumed Patch13-to-Patch14 changes. See `PATCH14-RESUMED-CHANGELOG.md` for the Ctrl+V event flow, Patch10 ribbon restoration, per-panel material settings, Windows backdrop mapping and titlebar behavior. See `PATCH14-RESUMED-VERIFICATION.md` for source checks and Windows-only runtime limitations.


## Patch15 — reliable file paste and app-owned materials

Patch15 captures CF_HDROP Ctrl+V at the eframe raw-input boundary, keeps a one-shot pending request, and dispatches it after the current frame has refreshed text-editor focus. The initial keydown starts exactly one transfer; key repeats are swallowed; a paste-only platform event is supported; modified shortcuts and text-editor input are preserved. The Explorer-specific COM DLL and registration scripts have been removed. The built-in material path remains in MyExplorer's Rust palette and its own HWND-based DWM bridge. See `PATCH15-CHANGELOG.md` and `PATCH15-VERIFICATION.md`.


## Patch16 — file Ctrl+V event coalescing fix

Patch16 consumes both the plain file Ctrl/Command+V keydown and its paired egui Paste event, preventing a synthesized text Paste from leaking through after the filesystem paste is queued. Paste-only input and repeated-key suppression remain covered; modified shortcuts and text-editor handling are preserved. See `PATCH16-CHANGELOG.md` and `PATCH16-VERIFICATION.md`.


## Patch17 — file paste recovery and full-window material surfaces

Patch17 adds an HWND-scoped native Ctrl+V rising-edge fallback alongside the eframe event route, coalesces keydown/Paste events, dispatches one file transfer after the UI frame, and displays a visible failure toast when the file clipboard contains no usable paths. A real CF_HDROP payload takes precedence over stale egui text-focus state; ordinary text-only paste and modified shortcuts remain intact.

The material fix makes the main window, default egui panel/widget fills, status bar and content surfaces alpha-capable so the native backdrop can actually show through. Supported Windows 11 builds use public DWM Mica/Desktop Acrylic as primary composition; legacy AccentPolicy/blur-behind is used only as a fallback. Glass/Acrylic are neutral materials and no longer inherit the accent wash used by Color. All effects remain scoped to MyExplorer's HWND; no Windows Explorer process integration is installed. See `PATCH17-CHANGELOG.md`, `PATCH17-VERIFICATION.md` and `PATCH17-BUILD-STATUS.md`.


## Patch18 — first-frame theme, startup and backdrop compatibility

Patch18 applies the MyExplorer HWND material and custom caption before the first visible UI paint, resolves the Windows light/dark preference from the Personalize registry before eframe's initial theme pass, and moves non-essential update/registry maintenance and log-file I/O off the UI thread. Windows 11 22H2+ uses the documented DWM Mica/Desktop Acrylic system backdrop. Windows 10 and Windows 11 21H2 use the HWND-scoped AccentPolicy compatibility path; modern DWM rejection also falls back instead of silently disabling blur. The legacy Acrylic tint follows the donor engine's 15% neutral clear-blur recipe. The Patch17 Color32 premultiplication test is corrected to compare complete RGBA values.


## Patch18 — startup first-frame reveal and Windows material compatibility

Patch18 starts the native viewport hidden and reveals it only after the first fully themed MyExplorer frame has been rendered, the HWND has been captured, and the custom caption/backdrop has been applied. This prevents the default native titlebar/old client frame from appearing briefly during launch. Startup logging is asynchronous; theme selection is read from the saved Windows AppsUseLightTheme preference before the first frame; expensive update cleanup and default-file-manager registry repair run on a worker; pins/recents/cache statistics and folder listings hydrate asynchronously.

Glass/Acrylic remain MyExplorer-owned effects. Windows 11 22H2+ uses the documented per-window DWM Mica (Glass) or Desktop Acrylic (Acrylic) backdrop; Windows 10 and Windows 11 21H2 use a per-window AccentPolicy compatibility fallback. The obsolete DwmEnableBlurBehindWindow call is not used because it no longer produces blur on Windows 8 and later. The donor's Explorer-specific COM/DLL integration is excluded.


## Patch19 — Windows registry result type fix

Patch19 corrects `system_dark_theme()` to treat `RegGetValueW` as a Windows `WIN32_ERROR` status result. It now explicitly maps a successful status to `Some(value == 0)` and a failed registry read to `None`, matching the function's `Option<bool>` return type and the existing registry helper conventions. The startup theme selection behavior is unchanged. A static verifier prevents reintroducing the mismatched `.ok().map(...)` expression.
