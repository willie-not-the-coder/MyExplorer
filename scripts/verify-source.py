#!/usr/bin/env python3
"""Static integrity checks for the MyExplorer Rust Windows release source."""
from __future__ import annotations

import re
import sys
import tomllib
from pathlib import Path

try:
    import yaml
except ImportError:  # YAML syntax check is optional when PyYAML is unavailable.
    yaml = None

ROOT = Path(__file__).resolve().parents[1]
errors: list[str] = []
checks = 0


def require(condition: bool, message: str) -> None:
    global checks
    checks += 1
    if not condition:
        errors.append(message)


def read(path: str) -> str:
    p = ROOT / path
    if not p.is_file():
        errors.append(f"Missing required file: {path}")
        return ""
    return p.read_text(encoding="utf-8", errors="replace")


required_files = [
    "README.md",
    "BUILD-STATUS.md",
    "rust/material-engine/Cargo.toml",
    "rust/material-engine/build.rs",
    "res/MyExplorer.ico",
    "res/MyExplorer.manifest",
    "rust/material-engine/src/main.rs",
    "rust/material-engine/src/startup.rs",
    "rust/material-engine/src/app.rs",
    "rust/material-engine/src/settings.rs",
    "rust/material-engine/src/platform/mod.rs",
    "rust/material-engine/src/platform/windows.rs",
    "rust/material-engine/src/platform/unix.rs",
    "rust/material-engine/src/ui/options.rs",
    "rust/material-engine/src/ui/icons.rs",
    "rust/material-engine/src/ui/fonts.rs",
    "rust/material-engine/src/ui/menus.rs",
    "rust/material-engine/src/ui/splitview.rs",
    "rust/material-engine/src/ui/theme.rs",
    "rust/material-engine/src/ui/widgets.rs",
    "rust/material-engine/src/ui/toolbar.rs",
    "rust/material-engine/src/ui/findbar.rs",
    "rust/material-engine/src/db.rs",
    "scripts/build/build-explorer.bat",
    "scripts/build/stamp-build.ps1",
    "scripts/verify-source.py",
    "installer/MyExplorer.iss",
    ".github/workflows/build.yml",
    "third_party/split-view-reference/src/ViewModels/PaneViewModel.cs",
    "third_party/split-view-reference/src/Views/PaneView.xaml",
]
for name in required_files:
    require((ROOT / name).is_file(), f"Missing required file: {name}")

cargo_text = read("rust/material-engine/Cargo.toml")
build_rs = read("rust/material-engine/build.rs")
app = read("rust/material-engine/src/app.rs")
settings = read("rust/material-engine/src/settings.rs")
windows = read("rust/material-engine/src/platform/windows.rs")
unix = read("rust/material-engine/src/platform/unix.rs")
options = read("rust/material-engine/src/ui/options.rs")
icons = read("rust/material-engine/src/ui/icons.rs")
fonts = read("rust/material-engine/src/ui/fonts.rs")
menus = read("rust/material-engine/src/ui/menus.rs")
splitview = read("rust/material-engine/src/ui/splitview.rs")
theme = read("rust/material-engine/src/ui/theme.rs")
widgets = read("rust/material-engine/src/ui/widgets.rs")
ui = read("rust/material-engine/src/ui/mod.rs")
toolbar = read("rust/material-engine/src/ui/toolbar.rs")
findbar = read("rust/material-engine/src/ui/findbar.rs")
db = read("rust/material-engine/src/db.rs")
main_rs = read("rust/material-engine/src/main.rs")
startup_rs = read("rust/material-engine/src/startup.rs")
content = read("rust/material-engine/src/ui/content.rs")
app_shell = main_rs
build = read("scripts/build/build-explorer.bat")
workflow_text = read(".github/workflows/build.yml")
installer = read("installer/MyExplorer.iss")
readme = read("README.md")

# Cargo metadata and the actual Rust GUI application target.
try:
    cargo = tomllib.loads(cargo_text)
except tomllib.TOMLDecodeError as exc:
    cargo = {}
    errors.append(f"Cargo.toml is invalid TOML: {exc}")
checks += 1
require(cargo.get("package", {}).get("name") == "myexplorer", "Cargo package name is not myexplorer")
require(cargo.get("bin", [{}])[0].get("name") == "MyExplorer-portable", "Rust binary target must be MyExplorer-portable")
require(cargo.get("bin", [{}])[0].get("path") == "src/main.rs", "Rust binary does not point at the active GUI entry point")
deps = cargo.get("dependencies", {})
require("eframe" in deps and "egui" in deps, "egui/eframe GUI dependencies are missing")
require("egui_material_icons" in deps, "Material Symbols icon package is not declared")
build_deps = cargo.get("build-dependencies", {})
require("winres" in build_deps and "0.1" in str(build_deps.get("winres")), "Windows PE resource compiler dependency is missing")
require("outline" in deps.get("egui_material_icons", {}).get("features", []), "Outlined Material Symbols feature is not enabled")
win_deps = cargo.get("target", {}).get("cfg(windows)", {}).get("dependencies", {})
win_features = win_deps.get("windows", {}).get("features", [])
require("Win32_System_Registry" in win_features and "Win32_System_LibraryLoader" in win_features,
        "Windows registry/dynamic composition API features are missing")
require("Win32_Security" in win_features and "Win32_UI_Shell_Common" in win_features,
        "Windows CreateFileW and Shell Common APIs are missing required feature gates")
require("Win32_UI_Input_KeyboardAndMouse" in win_features,
        "Native drag-out cursor/button and capture APIs lack their Windows feature gate")
require("Win32_System_DataExchange" in win_features and "Win32_System_Ole" in win_features and
        "Win32_UI_Shell" in win_features,
        "Clipboard sequence, OLE initialization and Shell drag APIs are missing their Windows features")

# Compile compatibility with the pinned eframe/egui 0.36.2 + windows 0.61 API.
rs_sources = "\n".join(
    path.read_text(encoding="utf-8", errors="replace")
    for path in (ROOT / "rust/material-engine/src").rglob("*.rs")
)
require("Id::unique(" not in rs_sources and "egui::Id::unique(" not in rs_sources,
        "egui 0.37+ Id::unique calls remain despite the 0.36.2 dependency")
require("scope_id()" not in rs_sources,
        "egui 0.37+ Ui::scope_id calls remain despite the 0.36.2 dependency")
require(".align(" not in rs_sources,
        "TextEdit::align calls are not compatible with the pinned egui 0.36.2 API")
require("FontInsert::new" not in fonts and "InsertFontFamily" not in fonts,
        "Newer FontInsert API remains in the egui 0.36.2 font loader")
require("FontDefinitions" in fonts and "defs.font_data.insert" in fonts and "ctx.set_fonts(defs)" in fonts,
        "Fallback fonts are not installed through egui 0.36 FontDefinitions")
require("*mut WindowCompositionAttributeData) -> BOOL" in windows,
        "SetWindowCompositionAttribute ABI is not declared with the Win32 BOOL-compatible return type")
require("Error::from_thread()" not in windows and "Error::from_win32()" in windows,
        "Unsupported windows-core Error::from_thread call remains")
require("clipboard_shortcuts:" not in read("rust/material-engine/src/main.rs"),
        "NativeOptions uses clipboard_shortcuts, which is absent in eframe 0.36.2")
require("fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>)" in read("rust/material-engine/src/main.rs"),
        "eframe glow shutdown callback does not match the pinned 0.36.2 trait")

# Rust source is authoritative; the old C++ implementation is not in build steps.
require("cargo build --locked" in build and "--bin MyExplorer-portable" in build,
        "Windows build script does not build the Rust portable executable with a lockfile")
require("cargo generate-lockfile" in build, "Build script does not create a Cargo.lock for fresh source archives")
require("scripts\\build\\stamp-build.ps1" in build and "powershell" in build,
        "Windows release script does not invoke the build-version stamping helper")
require("FAST_BUILD_VERSION" in read("scripts/build/stamp-build.ps1") and
        "build-version.txt" in read("scripts/build/stamp-build.ps1"),
        "Build-version stamping helper does not emit the header and version file expected by CI")
require("SHDoDragDrop(Some(owner), &data, None, allowed)" in windows and
        "SHCreateShellItemArrayFromIDLists(&pidls)" in windows and
        "BindToHandler(None, &BHID_DataObject)" in windows,
        "Native Shell drag does not use a Shell item-array IDataObject")
require("query_continue_drag: shell_drop_source_query_continue_drag as usize" not in windows and
        "struct ShellDropSourceVtbl" not in windows,
        "Hand-written IDropSource vtable remains in the native drag implementation")
build_step_marker = "      - name: Build MyExplorer portable executable"
if build_step_marker in workflow_text:
    build_step = workflow_text.split(build_step_marker, 1)[1].split("      - name:", 1)[0]
else:
    build_step = ""
require("shell: pwsh" in build_step and
        "$buildScript = Join-Path $repo 'scripts\\build\\build-explorer.bat'" in build_step and
        "$stampScript = Join-Path $repo 'scripts\\build\\stamp-build.ps1'" in build_step and
        "Test-Path -LiteralPath $required -PathType Leaf" in build_step,
        "GitHub Actions build step does not validate both Windows helpers using PowerShell literal paths")
require("foreach ($tool in @('cargo', 'rustc', 'windres'))" in build_step and
        "Get-Command $tool" in build_step and "path-type: inherit" in workflow_text,
        "GitHub Actions build step does not verify the required Rust/MinGW tools on the inherited PATH")
require("& $buildScript" in build_step and "$buildExitCode = $LASTEXITCODE" in build_step and
        "Push-Location $repo" in build_step and "Pop-Location" in build_step,
        "GitHub Actions does not invoke the absolute batch path directly from PowerShell and propagate its exit code")
require("cmd.exe /d /c" not in build_step and "shell: msys2 {0}" not in build_step and
        "MSYS2_ARG_CONV_EXCL" not in build_step,
        "Fragile nested MSYS2-to-cmd.exe quoting remains in the Windows build step")
require("--manifest-path rust\\material-engine\\Cargo.toml" in build,
        "Batch build script is not pointing at the imported Rust application")
require("set_icon" in build_rs and "set_manifest_file" in build_rs and "OriginalFilename" in build_rs,
        "MyExplorer PE icon, manifest and file identity are not embedded by the Cargo build script")
require("include_bytes!(\"../../../res/MyExplorer.ico\")" in main_rs and "ImageFormat::Ico" in main_rs,
        "The live window/taskbar icon is not loaded from the branded product ICO")
require("where windres" in build and "windres is required" in build,
        "Build script does not fail early when the MinGW resource compiler is unavailable")
require("apps\\MyExplorer\\main.cpp" not in build and "g++" not in build,
        "Legacy C++ build stages are still active in the release script")

# Settings hierarchy and actual user-facing selection controls.
require("Themes" in options and "Fonts" in options and "Appearance" in options,
        "Appearance sub-tabs (Themes / Appearance / Fonts) are missing")
require("ThemePref::Default" in options and "ThemePref::Light" in options and "ThemePref::Dark" in options,
        "Default / Light / Dark explicit theme choices are missing")
require("CornerStyle::Default" in options and "CornerStyle::Rounded" in options and "CornerStyle::Square" in options,
        "Default / Rounded / Square corner selectors are missing")
require("WindowEffectMode::ALL" in options and all(mode in options for mode in ("Disabled", "Solid", "Colors", "Transparent", "Aero", "Acrylic")),
        "Disabled / Solid / Colors / Transparent / Aero / Acrylic window effect choices are missing")
require("text_rendering(app, ui)" in options and "MyExplorer — Documents and Downloads" in options,
        "Fonts page does not expose rendering settings and a visible sample")
require("FontFamilyChoice::ALL" in options and "font_family" in settings and "font_family" in app,
        "Selectable font family settings are not wired through persistence and font reload")
require("s.font_family != old.font_family" in app,
        "Changing the selected font family does not trigger the font reload path")
require("ui_font_candidates(family)" in read("rust/material-engine/src/ui/fonts.rs") and "semibold_font_candidates(family)" in read("rust/material-engine/src/ui/fonts.rs"),
        "Selected font family is not used by the regular and semibold font loaders")
require("pub fn ui_font_candidates(choice:" in windows and "pub fn ui_font_candidates(choice:" in unix and "pub fn semibold_font_candidates(choice:" in unix,
        "Platform-specific font candidate functions do not accept the selected family")
require("pub appearance_tab: u8" in app and "appearance_tab: 0" in app,
        "Appearance sub-tab state is not initialized")

# Scrollbar: solid track, adequate pointer target, scroll wheel and thumb enabled.
require("ScrollStyle::solid()" in options, "Settings scrollbar is not using a solid allocated track")
require(re.search(r"bar_width\s*=\s*14\.0", options) is not None,
        "Settings scrollbar track is not wide enough to hit reliably")
require(re.search(r"handle_min_length\s*=\s*38\.0", options) is not None,
        "Settings scrollbar minimum thumb size is missing")
require("ScrollBarVisibility::AlwaysVisible" in options and "scroll_bar: true" in options and "mouse_wheel: true" in options,
        "Settings scrollbar thumb or mouse-wheel input is disabled")

# Adaptive theme and operating-system corner policy.
require("#[serde(alias = \"System\")]" in settings and "pub enum ThemePref" in settings,
        "Old saved System theme values are not migrated to Default")
require("theme: ThemePref::Default" in settings, "New profiles do not default to the Default theme")
require("pub fn is_windows_11_or_later()" in windows and "windows_build_number() >= 22_000" in windows and
        "RtlGetVersion" in windows,
        "Windows version-aware automatic corner policy is missing")
require("pub fn is_windows_11_or_later() -> bool { false }" in unix,
        "Non-Windows corner detection fallback is missing")
require("CornerStyle::Default =>" in theme and "crate::platform::is_windows_11_or_later()" in theme,
        "Default corner style is not OS-aware")
require("corner_style: CornerStyle::Rounded" in settings,
        "Fresh settings profiles do not default to rounded corners")
require("widgets::ui_radius" in toolbar and "widgets::ui_radius" in findbar and "theme::corner_radius" in widgets,
        "Path/search controls and icon widgets are not routed through the shared corner policy")

# Material Symbols selected from the imported Rust UI; not white-on-white glyph art.
require("insert_font(&mut defs, egui_material_icons::font_insert())" in fonts and
        "insert_font(&mut defs, egui_material_icons::font_insert_outlined())" in fonts,
        "Material Symbols filled/outlined fonts are not installed through FontDefinitions")
require("pub use egui_material_icons::icons::*" in icons and "for_entry" in icons and "known_icon" in icons,
        "Explorer-specific Material Symbols icon mapping is missing")
require("p.on_surface" in icons and "p.folder" in icons, "Icons are not tinted from the adaptive palette")

# Send-to submenu and split-view implementation are wired to app commands.
for label in ("Send to", "Bluetooth", "Compress into ZIP", "Desktop (create shortcut)"):
    require(label in menus, f"Context menu Send to option missing: {label}")
require("Cmd::SendBluetooth(paths.clone())" in menus and "Cmd::CreateDesktopShortcuts(paths.clone())" in menus,
        "Context-menu Send to items are not wired to executable actions")
require("ZipDeflate" in menus or "Compress" in menus, "ZIP compression action is not implemented")
require("SplitMode::Vertical" in splitview and "SplitMode::Horizontal" in splitview,
        "Two-pane side-by-side/top-bottom modes are missing")
require("show_pane(app, ui, a, left, focused == left)" in splitview and "show_pane(app, ui, b, right, focused == right)" in splitview,
        "Split view does not render two independent tab panes with distinct active-pane state")
require("split_ratio" in splitview and "app.save_settings()" in splitview,
        "Split sash ratio is not persisted")

# Flutter Acrylic modes are native, HWND-scoped, and replace the old surface-opacity engine.
require(not (ROOT / "rust/material-engine/src/material.rs").exists() and
        not (ROOT / "rust/material-engine/src/legacy_material_engine.rs").exists() and
        "mod material;" not in main_rs,
        "Previous Rust material-engine implementation or helper file is still present")
require("pub enum WindowEffectMode" in settings and
        all(mode in settings for mode in ("Disabled", "Solid", "Colors", "Transparent", "Aero", "Acrylic")) and
        "dark_window_effect" in options and "light_window_effect" in options and
        "WindowEffectMode::Mica" not in options and "WindowEffectMode::Tabbed" not in options,
        "Appearance does not expose the six requested modes with separate Dark/Light profiles")
require("SetWindowCompositionAttribute" in windows and "GetProcAddress" in windows and
        "attribute: 19" in windows and "MAIN_HWND.load(Ordering::Relaxed)" in windows and
        "flutter_acrylic v0.0.1 effect apply: HWND=0x" in windows,
        "Flutter Acrylic AccentPolicy is not dynamically resolved and applied to MyExplorer's HWND")
require(not (ROOT / "third_party/blur-engine-reference").exists() and
        "ExplorerBlurMica.dll" not in installer and "register.cmd" not in installer,
        "Explorer-targeted COM material payload is still packaged or installed")
require("pub fn apply_window_effect_surfaces" in theme and
        "Color32::TRANSPARENT" in theme and "window_effect_active" in theme,
        "Native Flutter Acrylic mode does not clear the MyExplorer window surfaces to reveal the effect")
# Default Explorer switch: exact registry value/type backup and restoration, not blanket key deletion.
require("set_with_backup" in windows and "reg_get_typed" in windows and "reg_set_typed" in windows,
        "Default handler does not preserve prior registry values and value types")
require("restore_windows_explorer_in" in windows and "Keep Folder and This-PC command keys intact" in windows,
        "Default handler restore path is missing its non-destructive restoration guard")
require("DefaultFileManager { set, machine }" in app and "Default file manager" in options,
        "Default Explorer on/off UI switch is not wired to the registry action")
require("--restore-default" in read("rust/material-engine/src/main.rs") and "restore_windows_explorer_in" in read("rust/material-engine/src/main.rs"),
        "Installer uninstall restoration command is missing")

# Persistence for sidebar, sidepane, split view and preferences.
require("pub fn save_settings(&mut self)" in app and "self.s.save()" in app,
        "Settings save path is missing")
require("nav_width" in ui and "pane_width" in ui and "app.save_settings()" in ui,
        "Sidebar/side-pane resizing is not saved on release")
require("split_ratio" in settings and "split_left_tab" in settings and "split_right_tab" in settings,
        "Split layout state is not represented in persisted settings")
require("serde_json" in db and "CREATE TABLE IF NOT EXISTS settings" in db,
        "Persistent settings storage table/serialization is missing")

# Startup crash diagnostics and reduced native compositor work.
require("install_panic_hook" in main_rs and "Backtrace::force_capture" in startup_rs,
        "Release startup does not persist panic information and a backtrace")
require("LOG_TX" in startup_rs and "startup-log-writer" in startup_rs and
        "while let Ok(line) = rx.recv()" in startup_rs,
        "Startup diagnostics are not serialized through the dedicated FIFO writer")
require('local.join("MyExplorer").join("logs").join("startup.log")' in startup_rs and "MYEXPLORER_LOG_FILE" in startup_rs,
        "Startup diagnostics do not have a persistent, overridable log location")
require("App::new: begin" in app and "first frame completed" in main_rs and
        "first frame: root explorer UI painted" in main_rs,
        "Startup timing checkpoints do not cover app construction and first-frame UI phases")
require("last_appearance" in main_rs and "self.last_appearance != Some(appearance)" in main_rs,
        "Native window composition settings are still reapplied on every UI frame")
require("s.dark_window_effect" in app and "s.light_window_effect" in app and
        "let key = (dark, seed, self.s.accent, effect, self.s.corner_style)" in app and
        "self.theme_key == Some(key)" in app,
        "Theme cache omits the active Dark/Light Flutter Acrylic profile")
require("window_handle_set" in main_rs and "window handle initialized" in main_rs,
        "Native HWND initialization is not retried/diagnosed")
require("self.last_appearance != Some(appearance)" in main_rs and
        "with_visible(false)" in main_rs and
        "ViewportCommand::Visible(true)" in main_rs and
        "self.window_revealed" in main_rs and "self.themed_frames >= 1" in main_rs and
        "launch_fade_started" in main_rs and "launch-fade-cover" in main_rs and
        "app.first_frame_done" in main_rs and
        "platform::custom_titlebar_ready()" in main_rs and
        main_rs.index("platform::apply_window_effect(") < main_rs.index("ui::root(app, ui)") and
        "app.first_frame_done && self.last_appearance" not in main_rs,
        "The native frame is not held until a themed confirmation and then faded in")
require("with_transparent(transparent_window)" in main_rs and
        "initial_effect.mode != settings::WindowEffectMode::Disabled" in main_rs and
        "platform::apply_window_effect(" in main_rs,
        "Native window transparency is not initialized from the active Dark/Light effect profile")
require("DbStartupData" in read("rust/material-engine/src/events.rs") and "AppEvent::DbStartupData" in app,
        "Asynchronous pin/recent/cache hydration is not connected to the UI event queue")
app_ctor = app[app.index("pub fn new(ctx:") : app.index("pub fn tab(&self)")]
require("db::get_recent(40)" not in app_ctor and "db::thumb_count()" not in app_ctor,
        "Expensive recent/cache-count reads still run directly during App::new")

# Product branding is MyExplorer; old DB/registry names exist only as explicit restore/migration fallbacks.
require("MyExplorer opens folders, drives and Win+E." in read("rust/material-engine/src/i18n.rs"),
        "Default file manager UI copy is not branded MyExplorer")
require("MyExplorer {}" in options, "About page still displays the previous product name")
require("pub const DB_FILE_NAME: &str = \"MyExplorer.db\"" in db and "join(\"MyExplorer\")" in db,
        "New database writes are not stored under the MyExplorer identity")
require("import_legacy_settings" in db and "import_legacy_lists" in db and "FileExplorerNext.db" in db,
        "Read-only legacy settings/list migration is missing")
require("VACUUM INTO" not in db and "migrate_first_legacy_store" not in db,
        "Full legacy database VACUUM/copy still runs on startup")
require("db-startup-snapshot" in db and "schedule_startup_snapshot" in db and "Duration::from_millis(650)" in db and "DbStartupData" in db,
        "Legacy pins/recent/jobs, known folders and cache statistics are not loaded asynchronously after startup")
require("Duration::from_millis(500)" in db and "Duration::from_millis(120)" in db,
        "SQLite busy waits are still long enough to block initial window creation")
require("db::schedule_startup_snapshot(Duration::ZERO)" in app and "self.recent = db::get_recent(40)" not in app,
        "Refreshing Home still reads recent items synchronously on the GUI thread")
require("jobs: Vec<crate::db::Job>" in read("rust/material-engine/src/events.rs") and "get_jobs()" in db,
        "Resumable transfer jobs are not hydrated asynchronously")
require("let pins = Vec::new();" in app and "known_folders()" not in app_ctor,
        "Windows known-folder discovery still runs synchronously during App::new")
known = read("rust/material-engine/src/fs/known.rs")
ui_sources = "\n".join(path.read_text(encoding="utf-8", errors="replace") for path in (ROOT / "rust/material-engine/src/ui").rglob("*.rs"))
require("pub fn known_folders_cached()" in known and "pub fn initialize_async()" in known and "known_folders_cached()" in known,
        "Known-folder resolution does not expose a non-blocking cache for UI rendering")
require("known_folders()" not in ui_sources and "known_folders_cached()" in ui_sources,
        "UI code still triggers synchronous Windows known-folder/redirected-folder discovery")
require("is_dir_cached(&f.path)" in read("rust/material-engine/src/ui/navpane.rs") and "favorite-path-classifier" in known,
        "Saved favorites can still probe network paths synchronously while drawing the navigation pane")
require("StartupPathResolved" in read("rust/material-engine/src/events.rs") and "startup-path-resolve" in app and "metadata(&path)" in app,
        "Command-line path resolution still performs blocking metadata checks before window creation")
require("if p.is_dir()" not in app_ctor and "!p.is_dir()" not in app_ctor,
        "Restored tab validation still probes paths synchronously during application construction")
require("pub fn new(ctx: &egui::Context, start: Option<PathBuf>, s: Settings)" in app and "App::new(&cc.egui_ctx, start, s)" in main_rs,
        "Settings are queried/deserialized twice during startup instead of reusing the preloaded Settings")
require("FEN_DB" not in db[db.index("fn db_path_candidates") : db.index("fn import_legacy_settings")],
        "The old FileExplorerNext DB can still be selected as the active write database")
require("CREATE INDEX IF NOT EXISTS thumbs_atime" not in db[db.index("fn open_writer") : db.index("fn writer_loop")],
        "Large thumbnail-cache index creation still runs synchronously in database initialization")
require("join(\"MyExplorer\")" in read("rust/material-engine/src/archive.rs"),
        "Temporary archive extraction still uses the previous product folder")
require("Open in MyExplorer" in windows, "Shell integration still displays the previous product name")
require('"--myexplorer-default-machine"' in app and '"--myexplorer-restore-machine"' in main_rs,
        "Elevated machine-scope file-manager commands still use the old product prefix")
require("fen-arch-test-" not in rs_sources and "fen-ops-" not in rs_sources and "fen-upd-" not in rs_sources,
        "Temporary app/test artifacts still create directories under the previous product prefix")

# Rounded preset affects the outer address bar, breadcrumb pills, buttons, and selected rows/tiles.
require("let bar_radius = widgets::ui_radius(20)" in toolbar and "with_clip_rect(bar.shrink(1.0))" in toolbar and
        "base_painter.rect_stroke(bar, bar_radius, Stroke::new(1.25" in toolbar and "painter.rect_filled(bar, bar_radius, p.hover())" in toolbar,
        "Path bar lacks a clipped, stroked rounded surface and consistent hover silhouette")
require("widgets::ui_radius(12)" in toolbar, "Breadcrumb hover/drop segments are not rounded consistently")
require("widgets::ui_radius(radius.max(16))" in content,
        "Selected/hovered file rows and tiles do not use a visibly rounded corner policy")
require("fn corner_radius_for_windows" in theme and "else { 0 }" in theme and "requested.saturating_add(4)" in theme,
        "Default Windows 10 corners are not square or the explicit Rounded preset is too subtle")
require("focused == left" in splitview and "active_pane: bool" in splitview and "Stroke::new(2.0, p.primary)" in splitview,
        "The selected split pane does not have a rounded active-state outline")
require("widgets::ui_radius(8)" in read("rust/material-engine/src/ui/titlebar.rs"),
        "Caption button hover surfaces are not rounded")
require("corner_radius = radius" in theme and "w.inactive.corner_radius = radius" in theme and
        "w.hovered.corner_radius = radius" in theme and "w.active.corner_radius = radius" in theme,
        "Standard egui widgets do not receive the global corner-radius policy")
require("corner_radius(style, rounded)" in widgets and "fn ui_radius" in widgets,
        "Custom buttons, path bar and selection surfaces do not share the corner-radius policy")

# Exactly two user-facing release executables.
require("MyExplorer-portable.exe" in installer and "OutputBaseFilename=MyExplorer-installer" in installer,
        "Installer does not build/install the requested portable and installer names")
require("MyExplorer-portable.exe" in workflow_text and "MyExplorer-installer.exe" in workflow_text,
        "GitHub workflow does not verify both requested executable outputs")
pe_verifier = read("scripts/verify-pe-resources.ps1")
require("Verify embedded MyExplorer PE icon and manifest resources" in workflow_text and
        "RT_GROUP_ICON=14" in pe_verifier and "RT_ICON=3" in pe_verifier and ".rsrc" in pe_verifier,
        "GitHub workflow does not verify both RT_GROUP_ICON and RT_ICON in the PE resource table")
require("MyExplorer-release-windows-x64.zip" not in workflow_text,
        "Release workflow still generates an extra executable bundle not requested")
require("dist/MyExplorer-portable.exe" in workflow_text and "dist/MyExplorer-installer.exe" in workflow_text,
        "Workflow artifact does not upload the two final executables")
require("Stage portable executable in the release directory" in workflow_text and
        "Copy-Item -LiteralPath $buildExe -Destination 'dist/MyExplorer-portable.exe'" in workflow_text,
        "Workflow does not stage the successfully built portable EXE into dist before final release validation")
require("Remove-Item -LiteralPath 'dist' -Recurse -Force" in workflow_text and
        "New-Item -ItemType Directory -Force -Path 'dist'" in workflow_text and
        "Length -ne (Get-Item -LiteralPath $buildExe).Length" in workflow_text,
        "Portable staging does not clear stale release files, create dist, and verify byte-for-byte size")
require(workflow_text.index("Verify portable executable") < workflow_text.index("Stage portable executable in the release directory") < workflow_text.index("Build MyExplorer installer"),
        "Portable executable is not staged after build verification and before installer compilation")
require("cargo test --locked" in workflow_text and "cargo generate-lockfile" in workflow_text,
        "Windows CI does not lock dependencies before compiling/tests")
require("win32-gnu" in build or "x86_64-pc-windows-gnu" in build,
        "Build script does not target Windows x64 GNU")

# No placeholder EXEs are allowed in a source archive.
for directory in (ROOT / "build", ROOT / "dist", ROOT / "rust/material-engine/target"):
    if directory.exists():
        for exe in directory.rglob("*.exe"):
            require(False, f"Generated executable must not be included in source release: {exe.relative_to(ROOT)}")

# Parse YAML syntax; GitHub Actions uses a YAML 1.2-like interpretation of `on`.
if yaml is not None:
    try:
        parsed = yaml.safe_load(workflow_text)
        require(isinstance(parsed, dict) and "jobs" in parsed, "Workflow YAML does not contain a jobs mapping")
        require("build" in parsed.get("jobs", {}), "Workflow does not define the Windows build job")
    except yaml.YAMLError as exc:
        errors.append(f"GitHub Actions workflow YAML is invalid: {exc}")
else:
    require(workflow_text.lstrip().startswith("name:"), "Workflow file does not begin with a valid YAML name key")

# Startup path and identity: preserve diagnostic breadcrumbs and stable taskbar identity.
require("set_windows_app_user_model_id" in main_rs and "MyExplorer.Desktop" in main_rs,
        "Windows taskbar AppUserModelID is not set to the stable MyExplorer identity")
require("window icon decoded from bundled ICO" in main_rs,
        "Window icon decode path does not log the chosen product resource")
build_rs = read("rust/material-engine/build.rs")
require(".set_icon(icon_path.as_ref())" in build_rs and ".set_manifest_file(manifest_path.as_ref())" in build_rs and
        "RT_GROUP_ICON/RT_ICON" in build_rs,
        "Windows build script does not explicitly embed the icon and manifest resources")
require("icon_count" in build_rs and "directory_end" in build_rs and "invalid image payload" in build_rs,
        "Windows icon file is not structurally validated before resource compilation")
require("MyExplorer.ico" in installer and "SetupIconFile" in installer,
        "Installer setup icon is not configured")
workflow = read(".github/workflows/build.yml")
require("verify-pe-resources.ps1" in workflow and "RT_GROUP_ICON=14" in pe_verifier and
        "RT_ICON=3" in pe_verifier and ".rsrc" in pe_verifier,
        "Windows workflow does not validate both executable icon resource types")
require("MyExplorer.Desktop" in main_rs and '.with_app_id("MyExplorer.Desktop")' in main_rs,
        "Taskbar identity and native viewport app ID are not consistent")
require(installer.count('AppUserModelID: "MyExplorer.Desktop"') == 2 and installer.count('IconFilename: "{app}\\MyExplorer-portable.exe"') == 2,
        "Installed Start Menu and Desktop shortcuts do not use the embedded MyExplorer icon and matching AppUserModelID")
require("rect_stroke(bar, bar_radius" in toolbar and "rect_filled(bar, bar_radius" in toolbar,
        "Address/path bar does not paint a rounded perimeter and rounded surface")
require("known_folders_cached()" in known and "initialize_async()" in known,
        "Known-folder UI cache is missing asynchronous initialization")

# Patch08: native cross-window drag, This PC, transparency, menus and shortcuts.
require("GetCursorPos" in windows and "GetWindowRect" in windows and
        "KeyboardAndMouse::GetAsyncKeyState" in windows and "should_start_native_drag" in main_rs and
        "pub drag_out_pending: Option<DragPayload>" in app and "app.drag_out_pending.clone()" in main_rs,
        "External drag-out does not retain its source payload across the egui viewport boundary")
require("SHParseDisplayName" in windows and "SHCreateShellItemArrayFromIDLists(&pidls)" in windows and
        "BindToHandler(None, &BHID_DataObject)" in windows and
        "SHDoDragDrop(Some(owner), &data, None, allowed)" in windows and
        "OleInitialize(None)" in windows and "OleUninitialize()" in windows and
        "KeyboardAndMouse::ReleaseCapture()" in windows,
        "Native shell drag does not initialize OLE STA and invoke the Shell-owned IDataObject drag helper")
require("app.mark_active_directory_dirty()" in main_rs and "effect.0 & allowed.0 != 0" in windows,
        "Native OLE drop result does not refresh the source view after a successful move/copy")
require("CursorIcon::Grabbing" in read("rust/material-engine/src/ui/dialogs.rs") and
        "CursorIcon::Grabbing" in app,
        "In-app file drag feedback is missing the hand cursor")
require("pub fn primary_button_down() -> bool {\n    false" in unix and "pub fn should_start_native_drag() -> bool {\n    false" in unix,
        "Non-Windows native drag/button-state fallbacks are missing")
require("native_menu_pending.take()" in main_rs and
        main_rs.index("ui::root(app, ui);") < main_rs.index("if let Some(paths) = native_menu_pending"),
        "Windows More options menu is not deferred until after the custom UI popup is closed")
show_more_at = menus.index('t("Show more options")')
require("ui.close();" in menus[show_more_at : show_more_at + 450],
        "Show more options does not close the MyExplorer context popup before opening the shell menu")
require("mod disk_analyzer;" in main_rs and "Cmd::AnalyzeFolder(root)" in toolbar and
        't("Analyze disk")' in toolbar and "pub fn analyze(" in read("rust/material-engine/src/disk_analyzer.rs"),
        "This PC disk analyzer action is not connected to the active Rust analyzer module")
require("[0.0, 0.0, 0.0, 0.0]" in main_rs and
        "initial_effect.mode != settings::WindowEffectMode::Disabled" in main_rs and
        ".with_transparent(transparent_window)" in main_rs,
        "Window effect selection is not connected to the transparent native viewport")
require("SetWindowCompositionAttribute" in windows and
        "attribute: 19" in windows and "accent_state: mode.accent_policy_state(build)" in windows and
        "let gradient_color =" in windows,
        "Native AccentPolicy is not applied to the full MyExplorer HWND")
require('t("Copy path")' in toolbar and 't("Paste path")' in toolbar and
        "ui.ctx().copy_text(current.to_string())" in toolbar and "clipboard.get_text()" in toolbar,
        "Path-bar context menu does not copy the current path or paste a path from the clipboard")
require("0x8007_04C7" in windows and "0x8000_4004" in windows and
        "then_some(HWND(raw as *mut core::ffi::c_void))" in windows,
        "Open With cancellation is not treated as a normal dismissal or lacks an owner HWND")
require("actual.matches_exact(expected)" in app and "actual.command |= actual.ctrl" in app and
        "consume(sc(ctrl, Key::C))" in app and "consume(sc(ctrl, Key::X))" in app and
        "consume(sc(ctrl, Key::V))" in app and "consume(sc(ctrl, Key::Z))" in app and
        "consume(sc(ctrl, Key::T))" in app and "consume(sc(ctrl, Key::N))" in app and
        "consume(sc(ctrl, Key::F))" in app and "consume(sc(alt, Key::ArrowLeft))" in app and
        "memory.surrender_focus(focused)" in content,
        "Core file, undo, tab, window, search and navigation shortcuts are not routed from the file view")
require("capture_file_paste_events(" in main_rs and
        "self.pending_file_paste = true" in main_rs and
        "std::mem::take(&mut self.pending_file_paste)" in main_rs and
        "Ctrl+V raw event: file_source=" in main_rs and
        "native_file_paste_shortcut_pressed(has_file_clipboard)" in main_rs and
        "ctx.request_repaint();" in main_rs and
        "has_current_file_clipboard" in main_rs,
        "Ctrl+V raw input hook does not deterministically route file clipboard paste")
ui_frame = main_rs[main_rs.index("ui::root(app, ui);"):main_rs.index("ui::dialogs::show(app, &ctx);")]
require(ui_frame.index("ui::root(app, ui);") < ui_frame.index("app.handle_keys(&ctx);") < ui_frame.index("app.run_cmds(&ctx);"),
        "Shortcut dispatch still runs before current-frame focus changes are processed")
require("THIS_PC_DESKTOP_CLSID" in windows and "THIS_PC_WIN_E_CLSID" in windows and
        'Some("DelegateExecute")' in windows and "apply_this_pc_keys(hkcu, &launch_this_pc, false)?" in windows,
        "This PC / Win+E per-user namespace handlers are not backed up and overridden")
require("pub const ADDRESS_HEIGHT: f32 = 39.6;" in toolbar and
        "pub const COMMAND_HEIGHT: f32 = ADDRESS_HEIGHT;" in toolbar and
        "shrink2(vec2(10.0, 3.6))" in toolbar and "let h = 32.4;" in toolbar and
        "pub const HEIGHT: f32 = 37.8;" in read("rust/material-engine/src/ui/titlebar.rs"),
        "Address, ribbon/title and command bars have not been reduced by 10% and aligned")
require('t("Analyze disk")' in toolbar and 't("Analyze disk")' not in read("rust/material-engine/src/ui/pages.rs") and
        't("Analyze drive")' not in read("rust/material-engine/src/ui/pages.rs") and
        '"analyze-disk-card"' not in read("rust/material-engine/src/ui/pages.rs"),
        "Analyze Disk is not limited to the This PC command bar")
require("dialog_width = (viewport.width() * (2.0 / 3.0))" in read("rust/material-engine/src/ui/dialogs.rs") and
        "dialog_height = (viewport.height() * (2.0 / 3.0))" in read("rust/material-engine/src/ui/dialogs.rs") and
        "ui.available_height()" in read("rust/material-engine/src/ui/options.rs"),
        "Disk Analyzer and Settings do not size responsively to approximately two thirds of the current window")
require("let text_focus = self.text_input_focused || rename_active || ctx.egui_wants_keyboard_input();" in app and
        "consume(sc(ctrl, Key::Z))" in app and "consume(sc(ctrl, Key::V))" in app and
        "app.text_input_focused = false" in content,
        "Ctrl+V/Ctrl+Z shortcut routing still retains stale text-field focus")

# Patch12 compiler-error regressions from the Windows CI build.
dialogs_rs = read("rust/material-engine/src/ui/dialogs.rs")
require("OleInitialize(None)" in windows and "SHDoDragDrop(Some(owner), &data, None, allowed)" in windows,
        "Windows drag implementation lacks the native OLE initialization and Shell drag result path")
require("unwrap_or_else(|| ctx.content_rect())" in dialogs_rs and "ctx.screen_rect()" not in dialogs_rs,
        "Dialog viewport fallback still calls the removed egui Context::screen_rect API")
require("egui::DragAndDrop::payload::<app::DragPayload>(ctx)" in main_rs and
        ".map(|payload| payload.as_ref().clone())" in main_rs,
        "Native drag-out does not convert egui's Arc<DragPayload> into the owned app payload type")

# Patch13: donor-style persistent mouse drag, clipboard focus routing and Rust material engine.
require("pub struct DragCandidate" in app and "pub fn advance_file_drag" in app and
        "distance <= 4.0" in app and "cursor_distance_from_client(candidate.start" in app,
        "File drag source does not retain mouse-down state through a four-pixel threshold")
require("app.drag_candidate = Some(crate::app::DragCandidate" in content and
        "resp.drag_started_by(egui::PointerButton::Primary)" in content and
        "egui::DragAndDrop::set_payload(ui.ctx(), payload)" in content,
        "File rows do not create a persistent source candidate plus egui payload for in-app drops")
require("app.advance_file_drag(&ctx)" in main_rs and "should_start_native_drag" in main_rs,
        "Persistent file drag state is not promoted before the native Shell boundary check")
require("GetClipboardSequenceNumber" in windows and "clipboard_sequence_number" in unix and
        "clipboard_sequence_matches(clip.sequence, current_sequence)" in app and
        "clipboard_sequence_matches" in app,
        "Ctrl+V clipboard arbitration cannot detect replacement of MyExplorer's cached file clipboard")
require("app.text_input_focused = false" in content and "find_text_focused" in findbar and
        "let text_focus = self.text_input_focused || rename_active || ctx.egui_wants_keyboard_input();" in app,
        "File click does not release the current-frame text-field shortcut focus latch")
require("pub const HEIGHT: f32 = 37.8" in read("rust/material-engine/src/ui/titlebar.rs") and
        "pub const ADDRESS_HEIGHT: f32 = 39.6" in toolbar and
        "pub const COMMAND_HEIGHT: f32 = ADDRESS_HEIGHT" in toolbar and
        "rect.shrink2(vec2(10.0, 3.6))" in toolbar,
        "10 percent reduced top bars do not share the same compact height model")

# Patch13: donor-derived drag lifecycle, robust file paste, and material surfaces.
require(app.count("pub struct DragCandidate") == 1 and
        app.count("pub fn advance_file_drag") == 1 and
        app.count("drag_candidate: None,") == 1,
        "Persistent drag candidate has duplicate or missing Rust declarations/initialization")
require("cursor_distance_from_client(candidate.start, ctx.pixels_per_point())" in app and
        "ClientToScreen(hwnd, &mut origin)" in windows and
        "GetCursorPos(&mut cursor)" in windows and
        "pointer.distance(candidate.start)" not in app,
        "Drag threshold is not measured against the live global cursor after WM_MOUSELEAVE")
require("SHCreateShellItemArrayFromIDLists(&pidls)" in windows and
        "BindToHandler(None, &BHID_DataObject)" in windows and
        "SHDoDragDrop(Some(owner), &data, None, allowed)" in windows and
        "CursorIcon::Grabbing" in read("rust/material-engine/src/ui/dialogs.rs"),
        "Shell-native file drag or its hand-cursor feedback is missing")
require("clipboard_sequence_matches(clip.sequence, current_sequence)" in app and
        "CF_HDROP clipboard write failed; keeping an in-process fallback" in app and
        "external_clipboard_replacement_invalidates_cached_file_paths" in app,
        "Ctrl+V does not arbitrate local and external file clipboards or test stale-cache invalidation")
ui_frame = main_rs[main_rs.index("ui::root(app, ui);"):main_rs.index("ui::dialogs::show(app, &ctx);")]
require("app.handle_keys(&ctx);" in ui_frame and
        "std::mem::take(&mut self.pending_file_paste)" in ui_frame and
        "app.cmds.push(app::Cmd::Paste)" in ui_frame and
        ui_frame.index("app.handle_keys(&ctx);") < ui_frame.index("std::mem::take(&mut self.pending_file_paste)") < ui_frame.index("app.run_cmds(&ctx);") and
        "captured CF_HDROP/local file payload; queued one post-focus Cmd::Paste" in ui_frame,
        "Ctrl+V file clipboard is not dispatched once after current-frame focus refresh")
require("let down = egui_down || (crate::platform::has_native_drag() && crate::platform::primary_button_down())" in app,
        "External drag promotion still depends only on egui pointer state after WM_MOUSELEAVE")
require("&format!(\"{} (Alt+P)\", t(\"Preview pane\"))" in toolbar and
        '&format!"' not in toolbar,
        "Narrow toolbar contains malformed format! syntax")
require("pub fn cursor_distance_from_client" in windows and
        "pub fn cursor_distance_from_client" in unix,
        "Global drag pointer distance lacks a non-Windows fallback")
require("use windows::Win32::Graphics::Gdi::ClientToScreen;" in windows and
        "use windows::Win32::UI::WindowsAndMessaging::{ClientToScreen, GetCursorPos}" not in windows and
        "!ClientToScreen(hwnd, &mut origin).as_bool()" in windows,
        "ClientToScreen must use the GDI module and check its BOOL return value")
require("pub const ADDRESS_HEIGHT: f32 = 39.6;" in toolbar and
        "pub const HEIGHT: f32 = 37.8;" in read("rust/material-engine/src/ui/titlebar.rs") and
        "let h = 32.4;" in toolbar,
        "Address/title/command rows are not reduced by ten percent")

# Patch14: deterministic file clipboard paste, native clipboard ownership, and Patch13 ribbon restoration.
require("actual.matches_exact(expected)" in app and "actual.command |= actual.ctrl" in app,
        "Keyboard shortcut dispatcher does not normalize native Ctrl/Command modifiers before exact matching")
require("let owner = HWND(raw as *mut core::ffi::c_void)" in windows and
        "OpenClipboard(Some(owner))" in windows and
        "OpenClipboard(None)" not in windows,
        "Native CF_HDROP writer does not associate clipboard ownership with MyExplorer's HWND")
require("capture_file_paste_events(" in main_rs and
        "self.pending_file_paste = true" in main_rs and
        "std::mem::take(&mut self.pending_file_paste)" in main_rs and
        "captured CF_HDROP/local file payload; queued one post-focus Cmd::Paste" in main_rs and
        "native_file_paste_shortcut_pressed(has_file_clipboard)" in main_rs and
        "file paste left to focused text editor" not in main_rs,
        "File clipboard Ctrl+V is not captured at raw input and dispatched once after current-frame focus")
require("capture_file_paste_events, file_paste_is_allowed, is_file_paste_shortcut" in main_rs and
        "repeated_file_paste_keydown_is_swallowed_without_a_second_transfer" in main_rs and
        "paste_event_without_a_keydown_queues_one_file_transfer" in main_rs and
        "modified_paste_is_not_captured_or_removed" in main_rs and
        "file_clipboard_payload_is_captured_even_when_egui_reports_keyboard_focus" in main_rs and
        "native_chord_fallback_captures_v_when_egui_drops_modifier_bits" in main_rs,
        "File-paste event pipeline lacks runtime-path regression tests")
require("let consume_paste_event = has_file_keydown || native_chord_pressed" in main_rs and
        "if consume_paste_event && matches!(event, egui::Event::Paste(_))" in main_rs and
        "native_chord_pressed" in main_rs and
        "keydown_and_paste_event_are_coalesced_into_one_request" in main_rs and
        "repeated_keydown_and_paste_event_are_consumed_without_second_transfer" in main_rs,
        "File Ctrl+V keydown plus synthesized Paste events are not both consumed/coalesced")
require("fn enforce_custom_titlebar(hwnd: HWND)" in windows and
        "let current = GetWindowLongPtrW(hwnd, GWL_STYLE);" in windows and
        "SetWindowLongPtrW(hwnd, GWL_STYLE, updated)" in windows and
        "WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0" in windows and
        "let Ok(current) = GetWindowLongPtrW" not in windows,
        "Native caption and min/max button styles are not removed to prevent duplicate system caption controls")
require("p.ribbon_surface" in read("rust/material-engine/src/ui/titlebar.rs") and
        "painter.rect_filled(selected, tab_radius, fill)" in read("rust/material-engine/src/ui/titlebar.rs") and
        "theme::selected_tab_surface(&p)" in read("rust/material-engine/src/ui/titlebar.rs"),
        "Ribbon inactive transparency or current active-tab contrast is missing")
# Patch17: native file-paste recovery and built-in-only material rendering.
require("GetAsyncKeyState(0x11)" in windows and
        "GetAsyncKeyState(0x56)" in windows and
        "GetForegroundWindow() == hwnd" in windows and
        "FILE_PASTE_CHORD_HELD.swap(down, Ordering::Relaxed)" in windows and
        "has_file_clipboard && down && !was_down" in windows,
        "Native Ctrl+V fallback is not edge-triggered and scoped to the MyExplorer foreground HWND")
require("capture_file_paste_events(" in main_rs and
        "&mut events, has_file_clipboard, native_file_paste" in main_rs and
        "native_chord_fallback_captures_even_when_egui_omits_key_and_paste_events" in main_rs and
        "native_chord_fallback_preserves_shift_and_alt_shortcuts" in main_rs and
        "No accessible files are available on the clipboard" in app,
        "Ctrl+V fallback lacks event-coalescing coverage or a visible failure reason")
require(not (ROOT / "third_party/blur-engine-reference/ExplorerBlurMica.dll").exists() and
        not (ROOT / "third_party/blur-engine-reference/register.cmd").exists() and
        not (ROOT / "third_party/blur-engine-reference/uninstall.cmd").exists(),
        "Explorer-targeted COM material payload must not be shipped or registered by MyExplorer")

# Patch18: avoid native-titlebar/theme flash, move non-essential startup work off UI, and correct Win10/11 material fallback.
require("self.last_appearance != Some(appearance)" in main_rs and
        "self.last_window_state != Some(window_state)" in main_rs and
        "native_appearance_pending" in main_rs and
        "window-effect swapchain transition queued" in main_rs and
        "self.window_handle_set && app.first_frame_done" not in main_rs,
        "Native Flutter Acrylic/custom caption is not reapplied after swapchain or maximize transitions")
require("system_dark_theme()" in app and "AppsUseLightTheme" in windows and
        "ctx.set_theme(if dark" in app and app.count("theme::apply(ctx, &self.pal, self.s.corner_style, window_effect_active)") == 1,
        "Initial theme can use an unknown system-theme fallback or apply the stock palette more than once")
require("let status = RegGetValueW(" in windows and
        "if status.is_ok()" in windows and "Some(value == 0)" in windows and
        "None" in windows[windows.index("pub fn system_dark_theme") : windows.index("/// Windows accent color") ] and
        ".ok().map(|_| value == 0)" not in windows,
        "AppsUseLightTheme registry status is mapped to Result<bool, Error> instead of Option<bool>")
require("startup-log-writer" in read("rust/material-engine/src/startup.rs") and
        "LOG_TX" in read("rust/material-engine/src/startup.rs") and
        "startup-maintenance" in app and
        "background startup maintenance completed" in app,
        "Synchronous startup logging or non-essential registry/update maintenance still blocks first paint")
require("MAIN_HWND" in windows and "DWMWINDOWATTRIBUTE(38)" in windows and
        "with_transparent(transparent_window)" in main_rs and
        "v.panel_fill = if window_effect_active { Color32::TRANSPARENT }" in theme,
        "Flutter Acrylic effect is not scoped to MyExplorer or the window surface remains opaque")
require(".with_visible(false)" in main_rs and
        "ViewportCommand::Visible(true)" in main_rs and
        "initial window revealed after first confirmed themed frame" in main_rs and
        "self.themed_frames >= 1" in main_rs and
        "launch_fade_started" in main_rs and "Duration::from_millis(140)" in main_rs and
        "launch-fade-cover" in main_rs and "cc.egui_ctx.request_repaint()" in main_rs,
        "Startup viewport does not use the one-frame verified reveal and smooth launch fade")

# Patch20/21: taskbar-safe F11 maximize and Flutter Acrylic replacement.
require("last_window_state: Option<bool>" in main_rs and
        "platform::apply_window_effect(" in main_rs and
        "custom_titlebar_ready()" in main_rs and
        "self.last_window_state != Some(window_state)" in main_rs and
        "self.last_window_state == Some(maximized)" in main_rs,
        "Window effects and custom titlebar are not reapplied across maximize/restore transitions")
require("consume(sc(none, Key::F11))" in app and
        "ViewportCommand::Maximized(!maximized)" in app and
        "ViewportCommand::Fullscreen" not in app,
        "F11 still uses monitor fullscreen and can cover the Windows taskbar")
require("SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE" in windows and
        "pub fn custom_titlebar_ready()" in windows and
        "WS_CAPTION" in windows and "WS_SYSMENU" in windows and
        "WS_MINIMIZEBOX" in windows and "WS_MAXIMIZEBOX" in windows and
        "ViewportCommand::Decorations(false)" in main_rs and
        "consume(sc(alt, Key::F4))" in app,
        "Borderless custom titlebar does not clear native controls or preserve Alt+F4")
require("pub const ALL: [Self; 6]" in settings and
        "pub dark_window_effect: WindowEffectSettings" in settings and
        "pub light_window_effect: WindowEffectSettings" in settings and
        'window_effect_profile(ui, t("Dark mode")' in options and
        'window_effect_profile(ui, t("Light mode")' in options,
        "Separate Dark/Light effect profiles or the requested six options are missing")
require("unpremultiply_rgba" in settings and
        "solid_color_is_unpremultiplied_before_persistence" in settings and
        "unpremultiply_rgba([" in options,
        "Colors custom tint is not persisted with the correct unpremultiplied sRGBA channels")
require("fn accent_policy_state" in settings and
        "Acrylic if windows_build >= 17_134 => 4" in settings and
        "Acrylic => 3" in settings and
        "WindowEffectMode::ALL" in options,
        "Flutter Acrylic Windows-build fallbacks or six effect choices are incomplete")
require("pub fn window_effect(&self, dark: bool)" in settings and
        "settings_choose_profile_for_active_theme" in settings and
        "existing_new_dark_and_light_profiles_are_never_overwritten" in settings,
        "Dark and Light profiles are not independently selected and persisted")
require("AccentPolicy" in windows and "attribute: 19" in windows and
        "accent_state: mode.accent_policy_state(build)" in windows and
        "DWMWINDOWATTRIBUTE(38)" in windows,
        "Flutter Acrylic AccentPolicy states or DWM backdrop reset path are incomplete")
require("pub enum MaterialMode" not in settings and "pub struct SurfaceAppearance" not in settings and
        "pub transparency_percent" not in settings and
        "Slider::new(&mut appearance.transparency_percent" not in options and
        not (ROOT / "rust/material-engine/src/material.rs").exists() and
        not (ROOT / "rust/material-engine/src/legacy_material_engine.rs").exists(),
        "The previous Material/Glass/Acrylic opacity engine or per-surface controls are still present")
require("fn migrate_legacy_material_settings" in settings and
        "old_glass_and_acrylic_profiles_map_to_flutter_effects" in settings and
        "existing_new_dark_and_light_profiles_are_never_overwritten" in settings,
        "Existing Patch20 settings are not safely migrated into Dark/Light effect profiles")
require("DWMWINDOWATTRIBUTE(38)" in windows and
        "DwmSetWindowAttribute(" in windows and
        "no_backdrop" in windows and "SetWindowCompositionAttribute" in windows,
        "AccentPolicy effect path does not clear stale DWM system-backdrop state")
require("theme::apply_window_effect_surfaces(" in app and
        "effect.mode" in app and
        "w.noninteractive.bg_fill = if window_effect_active { Color32::TRANSPARENT }" in theme and
        "window_effect_active" in theme,
        "Root client and window surfaces do not reveal the native effect")
require("Flutter Acrylic" in options and "Mica and Tabbed are not included" in options and
        "Solid restores the plugin's native gradient effect" in options and
        "Colors keeps MyExplorer's custom color picker" in options,
        "Appearance help text does not distinguish native Solid from the custom Colors profile")
require(not any(name in cargo_text for name in ("flutter", "dart", "mica")) and
        not (ROOT / "flutter_acrylic").exists() and
        not (ROOT / "pubspec.yaml").exists(),
        "Flutter/Dart plugin runtime files were copied into the native Rust application")
# Patch22: exact Flutter Solid tint, safe maximize work-area handling, editable rename menu and popup legibility.
require("pub fn flutter_acrylic_tint(dark: bool) -> [u8; 4]" in settings and
        "[34, 34, 34, 204]" in settings and "[248, 248, 248, 34]" in settings and
        "flutter_acrylic_tints_preserve_the_dark_default_and_whiten_light_mode" in settings,
        "Current Flutter Acrylic Dark/Light tint values are missing")
require("WindowEffectMode::Colors => solid" in windows and
        "WindowEffectMode::Solid" in windows and "| crate::settings::WindowEffectMode::Transparent" in windows and
        "let neutral_tint = crate::settings::flutter_acrylic_tint(dark)" in windows,
        "Native Solid and custom Colors do not use their separate tint paths")
require("fn migrate_patch21_solid_to_colors" in settings and
        "window_effects_version" in settings and
        "patch21_solid_profiles_migrate_to_colors_once" in settings and
        "patch22_native_solid_selection_is_not_migrated" in settings,
        "Patch21 custom Solid preferences are not migrated safely to Colors exactly once")
require("SetWindowSubclass" in windows and "DefSubclassProc" in windows and
        "return windows::Win32::Foundation::LRESULT(0)" in windows and
        "WM_GETMINMAXINFO" in windows and "GetMonitorInfoW" in windows and
        "MonitorFromWindow" in windows and "info.rcWork" in windows and
        "ptMaxPosition" in windows and "ptMaxSize" in windows and
        "let result = DefSubclassProc(hwnd, message, wparam, lparam)" in windows and
        "apply_maximized_work_area(hwnd)" in windows,
        "Borderless maximize does not use monitor work-area bounds to preserve the taskbar")
require("app.tabs[ti].rename.as_ref().is_some_and(|rename| rename.idx == idx)" in content and
        "rename_selection_uses_character_ranges_and_utf8_byte_offsets" in content,
        "The active rename row can still compete with the editor or UTF-8 cursor offsets are untested")
require("fn char_to_byte_index" in content and "fn selected_char_bounds" in content and
        "resp.context_menu(|menu|" in content and
        "t(\"Cut\")" in content and "t(\"Copy\")" in content and
        "t(\"Paste\")" in content and "t(\"Select all\")" in content and
        "its own response must" in content and "if !rename_active" in content,
        "Rename editor does not own its text context menu or suppress competing file/background input")
# Rename text selection is persisted outside transient egui focus state so the
# editor's custom context menu keeps Cut/Copy enabled across popup frames.
require("previous_cursor_range = TextEdit::load_state(ui.ctx(), id)" in content and
        "rename.selection" in content and "valid_saved_selection" in content and
        "context_menu_selection(&text, cursor_range, saved_selection)" in content and
        "right_click_keeps_the_previously_highlighted_rename_range" in content and
        "a popup frame must retain the saved selection" in content,
        "Rename right-click does not retain a highlighted character range for Cut/Copy")
require("ctx.egui_wants_keyboard_input()" in app and
        "let rename_active = self.tabs.get(self.active).is_some_and(|tab| tab.rename.is_some())" in app and
        "self.text_input_focused || rename_active || ctx.egui_wants_keyboard_input()" in app,
        "App-level file shortcuts are not suppressed while the rename TextEdit owns input")
# WinRAR is an opt-in View setting tied to system icons, but it does not alter
# system file associations or broaden the built-in archive browser's formats.
archive_rs = read("rust/material-engine/src/archive.rs")
platform_unix = read("rust/material-engine/src/platform/unix.rs")
require("pub open_archives_with_winrar: bool" in settings and
        "open_archives_with_winrar: false" in settings and
        "self.open_archives_with_winrar = d.open_archives_with_winrar" in settings and
        'if s.system_icons' in options and "Open archive files with WinRAR" in options,
        "The WinRAR preference is not persisted and conditionally exposed under system file icons")
require("is_winrar_supported_archive" in archive_rs and
        "winrar_extension_support_is_separate_from_internal_archive_browsing" in archive_rs and
        "fn winrar_executable" in windows and "pub fn open_with_winrar" in windows and
        "pub fn open_with_winrar" in platform_unix,
        "WinRAR archive dispatch or non-Windows backend fallback is missing")
require("self.should_open_with_winrar(&e.path)" in app and
        "self.should_open_with_winrar(&p)" in app and
        "crate::platform::open_with_winrar(path)" in app,
        "Selected archive and Open Path actions do not honor the WinRAR preference")
require("fn text_editor_owns_shortcuts" in main_rs and
        "fn file_paste_is_allowed" in main_rs and
        "rename_editor_owns_clipboard_shortcuts_even_when_focus_latch_is_stale" in main_rs and
        "ctx.egui_wants_keyboard_input()" in main_rs and
        "let wants_text_input = text_editor_owns_shortcuts(" in main_rs and
        "let has_file_clipboard = file_paste_is_allowed(" in main_rs,
        "Raw input does not prioritize rename-editor clipboard shortcuts over CF_HDROP file paste")
require("let events = crate::events::drain(8)" in app and
        "schedules another repaint whenever work remains queued" in app,
        "Worker-event processing is not bounded to keep the UI responsive under large listings")
require("pub fn sync_window_state(maximized: bool)" in windows and
        "platform::sync_window_state(maximized)" in main_rs and
        "else if state_changed || style_repair" in main_rs and
        "GetWindowRect(hwnd, &mut current).is_ok()" in windows and
        "current.left == work.left" in windows,
        "Window-state transitions still rebuild DWM effects or reposition an already taskbar-sized HWND")
require("pub fn popup_surface(p: &Palette) -> Color32" in theme and
        "Color32::BLACK, 0.05" in theme and
        "let alpha = if p.acrylic_popups { 218 } else { 255 }" in theme and
        "Color32::from_rgba_unmultiplied(tone.r(), tone.g(), tone.b(), alpha)" in theme and
        "v.window_fill = popup_surface(p)" in theme,
        "Effect-mode context menus do not use a darkened, near-opaque theme popup surface")

titlebar_rs = read("rust/material-engine/src/ui/titlebar.rs")
require("painter.rect_filled(selected, tab_radius, fill)" in titlebar_rs and
        "theme::selected_tab_surface(&p)" in titlebar_rs and
        "color.unwrap_or(p.on_surface_variant)" in titlebar_rs and
        "theme::body(12.5), tab_fg" in titlebar_rs,
        "Ribbon active-tab fill, icon and text styling no longer match the current titlebar")

# Patch26: native DWM corners, clean unsupported-Windows-10 fallback, live taskbar refresh and bounded memory.
require("fn native_corner_preference_value" in windows and
        "fn stored_corner_style_value" in windows and
        "fn apply_native_corner_preference" in windows and
        "DWMWA_WINDOW_CORNER_PREFERENCE" in windows and
        "NATIVE_CORNER_FAILURE_REPORTED" in windows and
        "persisted_corner_style_round_trips_without_swapping_square_and_rounded" in windows and
        "native_corner_preference_value(CornerStyle::Rounded), 2" in windows and
        not re.search(r"\bSetWindowRgn\s*\(", windows) and
        not re.search(r"\bCreateRoundRectRgn\s*\(", windows),
        "Native DWM corners or the non-aliased Windows 10 fallback policy regressed")
require("DwmFlush()" in windows and "RDW_UPDATENOW" in windows and
        "DWMWA_FORCE_ICONIC_REPRESENTATION" in windows and
        "DWMWA_HAS_ICONIC_BITMAP" in windows,
        "Taskbar preview no longer refreshes the native DWM live-composition path after effect changes")
require("MEMORY_BUDGET: usize = 256 * 1024 * 1024" in read("rust/material-engine/src/thumbs.rs") and
        "MAX_PENDING: usize = 1600" in read("rust/material-engine/src/thumbs.rs") and
        ".clamp(2, 4)" in read("rust/material-engine/src/thumbs.rs") and
        "MAX_CACHED: usize = 30_000" in read("rust/material-engine/src/folderthumbs.rs") and
        "MAX_THUMBS: i64 = 100_000" in db,
        "Thumbnail memory, pending-work or persistent-cache ceilings are not bounded for Patch26")

require("platform::is_windows_11_or_later()" in main_rs and
        "Do not fake the outer window silhouette there" in main_rs,
        "Windows 10 native-effect outline is not suppressed (would draw rounded corners inside the HWND)")
require("CursorIcon::Grabbing" in app and
        "CursorIcon::Grabbing" in read("rust/material-engine/src/ui/dialogs.rs"),
        "Active file drag does not use the stock-style grabbing hand cursor")

if errors:
    print("MyExplorer Rust source verification: FAILED")
    for error in errors:
        print(f" - {error}")
    sys.exit(1)

print("MyExplorer Rust source verification: PASSED")
print(f"Completed {checks} static integrity checks.")
print("The active application target is Rust/egui; Windows binaries require the Windows GitHub Actions runner.")
