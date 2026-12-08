# MyExplorer
<img width="1199" height="728" alt="image" src="https://github.com/user-attachments/assets/28f3b698-1e4f-4bb4-bd1f-46a8de98c289" />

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

## Material engine ownership

Solid, Color, Glass and Acrylic are built into MyExplorer. Rust paints alpha-capable background, ribbon, address/command bars, navigation sidebar, status bar, cards and popup surfaces. On supported Windows 11 builds, the Windows backend applies the documented DWM Mica (Glass) or Desktop Acrylic (Acrylic) system backdrop to MyExplorer's own top-level HWND; older builds use the legacy per-HWND blur-behind/AccentPolicy fallback. Glass/Acrylic surfaces do not receive an accent-color wash; accent tint belongs to Color mode. These effects do not install a shell extension, inject a DLL, or change the appearance of the separate Windows Explorer process. The donor's Explorer-targeted `ExplorerBlurMica.dll` and its COM registration scripts are not packaged or used.

Split view is implemented natively in MyExplorer's Rust tab model in `rust/material-engine/src/ui/splitview.rs`.

The Send to context-menu submenu provides Bluetooth transfer, ZIP compression, and Desktop shortcut creation. Bluetooth delegates to the Windows File Transfer experience; the Windows wizard may still require the user to select a receiver.

## Default file manager and restoration

The optional default-file-manager switch backs up the prior registry values and their types before changing folder, drive, Folder, and This PC handlers. Turning the switch off restores those saved values. Machine-wide registration uses UAC; per-user registration does not. Windows shell-owned surfaces such as Start and the taskbar continue to be managed by Windows.

## Release outputs

- `MyExplorer-portable.exe`
- `MyExplorer-installer.exe`
