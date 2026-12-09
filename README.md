# MyExplorer

<img width="1063" height="643" alt="1" src="https://github.com/user-attachments/assets/3580aa1f-1ca0-468d-b637-426f46c27ad6" />
<img width="1063" height="643" alt="2" src="https://github.com/user-attachments/assets/0a9f6382-eba1-4634-bc1f-ca75b8fd714c" />
<img width="1063" height="641" alt="3" src="https://github.com/user-attachments/assets/cd40d761-5ff8-492a-b152-f815d2f92d4e" />
<img width="1063" height="640" alt="4" src="https://github.com/user-attachments/assets/85cd4098-1ffb-49c5-8c42-679e7cb1a95e" />


**MyExplorer is a modern, tabbed file manager for 64-bit Windows.** Built with Rust and egui, it combines an Explorer-style workflow with a Material-inspired interface, fast indexed search, flexible file operations, archive tools, dual-pane browsing, and configurable native Windows window effects.

The application is designed to manage everyday files and folders without sacrificing control over search, transfers, appearance, or navigation. Its settings and local caches are stored in a SQLite database alongside the application.

## Highlights

- **Tabbed workspace:** Work across multiple folders and locations, restore tabs at startup, duplicate or close tabs, and open locations in a new window.
- **Flexible browsing:** Choose from eight layouts, sort by common file attributes, use breadcrumbs or the editable address bar, and navigate Home, This PC, Gallery, Recycle Bin, and local folders.
- **Two-pane navigation:** Browse side by side or top and bottom, with independent tab navigation in each pane.
- **Powerful file operations:** Copy, cut, paste, move, rename, delete, restore, create folders and text documents, undo supported operations, and resolve name conflicts.
- **Transfer controls:** Use MyExplorer's built-in transfer engine for pause, resume, retry, verification, and queued transfers, or delegate supported operations to the native Windows file-operation engine.
- **Search:** Search indexed locations quickly, fall back to a live folder scan, search recursively, search across the PC, and optionally search file contents.
- **Archive support:** Browse ZIP, 7z, TAR, and TAR.GZ archives as folders; create ZIP and 7z archives with advanced compression and password options.
- **Useful previews:** View supported image and text content in the Preview pane, with optional Windows shell preview support.
- **Native Windows integration:** Optional default file-manager registration, native context-menu access, Windows file drag-out, and system file operations.
- **Personalized interface:** Light, Dark, and system-following themes; accent colors; fonts; text rendering; corner styles; and per-theme window effects.

## Workspace and navigation

### Locations

MyExplorer provides dedicated views for:

- **Home** — Quick access to pinned folders, favorites, and recently used files.
- **This PC** — Browse available drives and storage locations.
- **Gallery** — Browse image files from supported locations in one view.
- **Recycle Bin** — Review deleted items, restore selected items, or permanently delete them.
- **Folders and archives** — Navigate local folders and browse supported archive contents without manually extracting everything first.

The navigation pane provides access to common locations and drives. The favorites bar gives quick access to saved folders and files. Folder paths can be followed through the breadcrumb bar or entered directly in the editable address bar, which provides location suggestions. Back, Forward, and Up navigation are available, and folder changes are reflected by the directory watcher.

### Tabs and split view

- Open multiple locations in tabs and switch between them without losing each tab's navigation state.
- Restore the previous tab set when the application starts.
- Create, duplicate, and close tabs; open folders in another tab or a separate window.
- Split the workspace **side by side** or **top and bottom**. Each pane is backed by its own tab, so navigation and selection remain independent.
- Resize the navigation pane, side pane, and split ratio; layout preferences are saved.

### Folder layouts

Choose among eight view modes:

1. Extra large icons
2. Large icons
3. Medium icons
4. Small icons
5. List
6. Details
7. Tiles
8. Content

Views can be sorted by name, date modified, type, size, and date created. Search and Gallery results can also be sorted by location; Recycle Bin items can be sorted by original location and deletion date. Choose ascending or descending order.

Additional display options include compact spacing, selection checkboxes, hidden items, protected operating-system files, file-name extensions, drive letters, empty-drive visibility, tooltips, and the status bar. Thumbnail display can be enabled or disabled, and folders can show previews of images or videos they contain. On Windows, the application can use system file icons.

## File management

### Everyday operations

Use the toolbar, menus, keyboard shortcuts, or context menus to:

- Open files and folders, open folders in a new tab or window, and use **Open with** for files.
- Create folders and text documents.
- Copy, cut, paste, move, rename, and delete selected items.
- Copy a file or folder path to the clipboard.
- Undo supported file operations.
- View item properties and open a folder in a terminal.
- Pin folders to Quick access and add files or folders to favorites.
- Select all, clear selection, or invert the current selection.
- Access the Windows **Show more options** context menu where supported.

File drag-out uses the native Windows shell drag-and-drop mechanism. The context menu also provides **Send to** actions for Bluetooth transfer, ZIP compression, and creating Desktop shortcuts on Windows.

### Copy and move engine

The **built-in transfer engine** supports:

- Pause and resume during a transfer.
- Skip the current file and continue with the remaining items.
- Retry failed files at the end of the job.
- Optional CRC32 verification after copying.
- Optional transfer queueing, keeping jobs one at a time.
- Preservation of file modification dates.
- Resuming interrupted transfers after restarting the application.
- Configurable transfer buffer size.
- Conflict handling with Replace, Skip, or Keep both choices.

On Windows, supported copy and move operations can instead use the **Windows file-operation engine**, which provides the native Windows dialogs and progress experience.

### Delete and Recycle Bin

Deletion can use the Recycle Bin or permanent deletion. Recycle Bin items can be restored individually or selected for permanent removal; the Recycle Bin can also be emptied. A delete-confirmation option is available in Settings.

## Search and indexing

MyExplorer includes an indexed search engine and a deeper scan mode.

- Configure which folders are indexed, add the current folder, remove locations, or rebuild the index.
- Indexing runs in the background. Search indexes are stored locally and are available again after restarting the application.
- Search uses the index when it covers the requested location; otherwise, it can search the folder tree directly.
- Use wildcard patterns and filters such as `ext:pdf` or `kind:image`. Supported kind filters include images, videos, audio, documents, archives, code, applications, and folders.
- **Search deeper** traverses subfolders and reports progress.
- **Search file contents too** looks for text inside supported files.
- **Search this PC** expands a deep search across available PC roots.
- Search settings control index use for system files, inclusion of system directories during live searches, and the index memory limit.

Search results can be opened directly or used to jump to the containing file location. The index and search results are local to the device.

## Preview and details panes

The optional **Preview pane** shows a preview for supported selections. Built-in decoders handle common image formats, while Windows shell image support can provide previews for additional image formats, raw images, video, and PDF files when available. Text and source files can show a text preview. Cloud placeholder files are not hydrated merely to create a preview.

The **Details pane** displays information about the selected item. The Preview and Details panes can be toggled independently, and their width is adjustable.

## Archives and compression

### Browse archives

Open supported archives and navigate their contents as though they were folders. Supported archive types are:

- ZIP
- 7z
- TAR
- TAR.GZ / TGZ

Files can be opened or extracted from an archive, and the entire archive can be extracted to a folder.

### Create archives

The Compress command supports three formats:

| Format | Method | Compatibility |
| --- | --- | --- |
| ZIP | Deflate | Broad compatibility, including the Windows ZIP folder. |
| ZIP | Zstandard | High-speed compression; use a recent compatible archive utility. |
| 7z | LZMA2 | High compression; supports optional solid archives. |

Compression settings include compression level, worker-thread count, and optional password protection using AES-256. For 7z archives, file-name encryption is also available. Solid 7z compression can improve the overall ratio, with a trade-off when extracting an individual file. Progress is shown during compression, and a cancelled job removes its incomplete output.

## Disk analysis and properties

Analyze a drive or folder to review:

- Total size, file count, and folder count.
- The largest files found in the scanned tree.
- Space and file counts grouped by file extension.
- Files that have not been modified for more than 180 days.
- Progress and entries that could not be accessed during the scan.

The scan can be cancelled. Symbolic links and junctions are not followed during analysis.

## Appearance and Settings

Settings are organized into **General**, **View**, **Navigation**, **Search**, **Copy**, **Appearance**, and **Advanced** sections. Most appearance and behavior changes apply immediately. Restore defaults resets the current section, while Revert restores the values from when the Settings window was opened.

### Theme and layout

- **Default**, **Light**, and **Dark** themes. Default follows the Windows theme preference.
- System accent color or a selection of custom accent colors.
- Automatic language selection, English, or French.
- UI scaling options from 100% through 140%.
- Default, Rounded, or Square corner styles. Default follows the installed Windows version.

### Native window effects

Dark and Light modes have independent window-effect profiles. Each profile supports:

- **Disabled** — no additional window effect.
- **Solid** — a theme-matched solid/gradient tint.
- **Colors** — a custom RGBA color and opacity.
- **Transparent** — transparent window material.
- **Aero** — blur material where supported.
- **Acrylic** — native acrylic material on supported Windows versions, with a compatibility fallback on older supported builds.

These effects are applied to the MyExplorer window only. They do not modify the Windows taskbar, Start menu, or other applications.

### Fonts and text rendering

Choose System (Segoe UI), Segoe UI Variable, Arial, Tahoma, or Consolas. Text rendering can follow Windows settings or use ClearType, Smooth, Sharp, or Unhinted rendering. A live sample helps compare the selected font and rendering mode.

### Other settings

Other options include the startup location (Home or This PC), same-window or new-window folder navigation, single-click or double-click opening, recent-file history, previous-tab restoration, file display rules, navigation behavior, search-index configuration, and transfer-engine preferences. Advanced settings provide update controls and access to the local cache information.

## Windows integration

On Windows, MyExplorer can optionally register itself as the handler for folder, drive, and This PC open requests.

- Registration can be enabled for the current Windows user without administrator privileges.
- Machine-wide registration is available when elevated permissions are granted.
- The previous Windows handler values and registry value types are saved so they can be restored when the setting is turned off or the application is uninstalled.
- The optional installer task can enable MyExplorer as the current user's folder and drive handler.

Windows continues to manage shell-owned surfaces such as the taskbar and Start menu. MyExplorer does not replace or modify those components.

## Updates and local data

The Advanced settings page can check for application releases, optionally include pre-releases, and install an available update. Downloaded executables are checked against the published SHA-256 checksum before replacement.

The application stores its settings, search index, thumbnail cache, and other local cache data in a SQLite database associated with the application. Thumbnail and folder-preview work, indexing, searches, and file operations use background workers to keep the interface responsive. Cached thumbnails are managed with a bounded memory cache and can be cleared from Settings.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+T` / `Ctrl+W` | New tab / Close tab |
| `Ctrl+Tab` | Next tab |
| `Ctrl+N` | Open in new window |
| `Alt+Left` / `Alt+Right` / `Alt+Up` | Back / Forward / Up |
| `Backspace` | Back |
| `F5` | Refresh |
| `Ctrl+L`, `Alt+D`, `F4` | Focus the address bar |
| `Ctrl+F`, `F3` | Find in this folder |
| `Ctrl+K`, `Ctrl+P` | Quick search |
| `Ctrl+Shift+P` | Command palette |
| `Ctrl+Shift+N` | New folder |
| `F2` | Rename selected item |
| `Delete` / `Shift+Delete` | Delete / Delete permanently |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / Cut / Paste |
| `Ctrl+Shift+C` | Copy as path |
| `Ctrl+Z` | Undo supported operation |
| `Ctrl+A` | Select all |
| `Alt+Enter` | Properties |
| `Alt+P` / `Alt+Shift+P` | Preview pane / Details pane |
| `Ctrl+Shift+1` … `Ctrl+Shift+8` | Switch view mode |
| `Ctrl+Mouse wheel` | Change view mode |
| `F11` | Toggle taskbar-visible borderless maximize |

The application also provides a Keyboard shortcuts reference from its menu.

## Install and run

### Portable application

Download or build `MyExplorer-portable.exe` and run it. The application is portable; its local database is stored alongside the executable.

### Installer

The Windows installer is built with Inno Setup 6. It installs the portable application, can create Start Menu and optional Desktop shortcuts, and can optionally register MyExplorer as the current user's folder and drive handler. The installer restores the previous Windows handler registration when the application is uninstalled.

## Build from source

### Requirements

- 64-bit Windows build environment.
- Stable Rust toolchain and Cargo.
- Rust target `x86_64-pc-windows-gnu`.
- MSYS2 MinGW-w64 UCRT64 GCC toolchain (`mingw-w64-ucrt-x86_64-gcc`).
- Inno Setup 6, if building the installer.

### Build the portable executable

From the repository root, in PowerShell:

```
rustup target add x86_64-pc-windows-gnu
scripts\build\build-explorer.bat
```

The portable executable is written to:

```
build\MyExplorer-portable.exe
```

### Build the installer

After building the portable executable:

```
$version = (Get-Content build\build-version.txt -Raw).Trim()
ISCC.exe "/DAppVersion=$version" installer\MyExplorer.iss
```

The installer is written to:

```
dist\MyExplorer-installer.exe
```

### Run tests

From the repository root:

```
cargo test --locked --manifest-path rust/material-engine/Cargo.toml
```

The Windows CI workflow runs the Rust tests, builds the portable executable, verifies its Windows resources, and produces the installer.

## Project structure

The active application is implemented in `rust/material-engine/`.

- `src/app.rs` — application state and command handling.
- `src/ui/` — interface, menus, panes, dialogs, themes, and Settings.
- `src/fs/` — filesystem navigation, directory watching, and file operations.
- `src/search.rs`, `src/index.rs`, `src/deepsearch.rs` — search and indexing.
- `src/archive.rs`, `src/compress.rs` — archive browsing and creation.
- `src/preview.rs`, `src/imaging.rs`, `src/thumbs.rs` — previews and thumbnails.
- `src/db.rs` — persistent local database.
- `src/platform/windows.rs` — Windows shell and native window integration.
