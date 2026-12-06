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
    "third_party/blur-engine-reference/ExplorerBlurMica.dll",
    "third_party/blur-engine-reference/README.md",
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
require("FontInsert::new" not in fonts and "InsertFontFamily" not in fonts and "FontPriority" not in fonts,
        "Newer FontInsert API remains in the egui 0.36.2 font loader")
require("FontDefinitions" in fonts and "defs.font_data.insert" in fonts and "ctx.set_fonts(defs)" in fonts,
        "Fallback fonts are not installed through egui 0.36 FontDefinitions")
require("windows::Win32::Foundation::{BOOL" not in windows and "-> i32;" in windows,
        "Legacy Foundation::BOOL import remains in the SetWindowCompositionAttribute ABI")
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
require("MaterialMode::Solid" in options and "MaterialMode::Glass" in options and "MaterialMode::Acrylic" in options,
        "Solid / Glass / Acrylic transparency choices are missing")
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
require("pub fn is_windows_11_or_later()" in windows and "build >= 22_000" in windows,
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
require("egui_material_icons::initialize(ctx)" in fonts, "Material Symbols font is not initialized")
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

# Imported blur settings are applied to MyExplorer only and are resolved dynamically.
require("MaterialMode::Glass" in windows and "MaterialMode::Acrylic" in windows,
        "Glass/Acrylic composition modes are not connected to the Windows layer")
require("SetWindowCompositionAttribute" in windows and "GetProcAddress" in windows,
        "Composition API is not dynamically resolved")
require("not register or inject" in windows and "COM DLL into the stock Windows shell" in windows,
        "Safety boundary around imported Explorer COM engine is missing")
require("Explorer-targeted COM registration scripts are reference material only" in readme,
        "README does not explain why the Explorer-targeted COM DLL is not installed")
require("ExplorerBlurMica.dll" not in installer and "register.cmd" not in installer,
        "Installer attempts to install/register the Explorer COM DLL")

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
require("static LOG_LOCK: Mutex<()>" in startup_rs and "LOG_LOCK.lock()" in startup_rs,
        "Startup diagnostics are not serialized across worker-thread panics/events")
require('local.join("MyExplorer").join("logs").join("startup.log")' in startup_rs and "MYEXPLORER_LOG_FILE" in startup_rs,
        "Startup diagnostics do not have a persistent, overridable log location")
require("App::new: begin" in app and "first frame completed" in main_rs and
        "first frame: root explorer UI painted" in main_rs,
        "Startup timing checkpoints do not cover app construction and first-frame UI phases")
require("last_appearance" in main_rs and "self.last_appearance != Some(appearance)" in main_rs,
        "Native window composition settings are still reapplied on every UI frame")
require("Option<(bool, [u8; 3], crate::settings::MaterialMode, crate::settings::CornerStyle)>" in app and
        "Some((dark, seed, self.s.material, self.s.corner_style))" in app,
        "Theme cache omits material/corner settings, leaving egui widgets with stale corner radii or surface colors")
require("window_handle_set" in main_rs and "window handle initialized" in main_rs,
        "Native HWND initialization is not retried/diagnosed")
require("app.first_frame_done && self.last_appearance != Some(appearance)" in main_rs and "request_repaint_after(Duration::from_millis(120))" in main_rs,
        "Native composition APIs are still applied before the first usable frame")
require("with_transparent(transparent_window)" in main_rs and "s.material != settings::MaterialMode::Solid" in main_rs,
        "Solid mode still creates a layered transparent window by default")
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
require("fn corner_radius_for_windows" in theme and "else { 0 }" in theme and "requested.saturating_add(8)" in theme,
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
require("Verify embedded MyExplorer PE icon and manifest resources" in workflow_text and "objdump.exe" in workflow_text and r"\.rsrc" in workflow_text and "0x0*e" in workflow_text and "0x0*3" in workflow_text,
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

if errors:
    print("MyExplorer Rust source verification: FAILED")
    for error in errors:
        print(f" - {error}")
    sys.exit(1)

# Startup path and identity: preserve diagnostic breadcrumbs and stable taskbar identity.
require("set_windows_app_user_model_id" in main_rs and "MyExplorer.Desktop" in main_rs,
        "Windows taskbar AppUserModelID is not set to the stable MyExplorer identity")
require("window icon decoded from bundled ICO" in main_rs,
        "Window icon decode path does not log the chosen product resource")
build_rs = read("rust/material-engine/build.rs")
require("MYEXPLORER_PE_RESOURCES_EMBEDDED" in build_rs and "RT_GROUP_ICON=14" in build_rs,
        "Windows build script does not explicitly report icon resource embedding")
require("Validated MyExplorer.ico directory" in build_rs and "invalid image payload" in build_rs,
        "Windows icon file is not structurally validated before resource compilation")
require("MyExplorer.ico" in installer and "SetupIconFile" in installer,
        "Installer setup icon is not configured")
workflow = read(".github/workflows/build.yml")
require("RT_GROUP_ICON" in workflow and "RT_ICON" in workflow and "objdump.exe" in workflow,
        "Windows workflow does not validate both executable icon resource types")
require("MyExplorer.Desktop" in main_rs and '.with_app_id("MyExplorer.Desktop")' in main_rs,
        "Taskbar identity and native viewport app ID are not consistent")
require(installer.count('AppUserModelID: "MyExplorer.Desktop"') == 2 and installer.count('IconFilename: "{app}\\MyExplorer-portable.exe"') == 2,
        "Installed Start Menu and Desktop shortcuts do not use the embedded MyExplorer icon and matching AppUserModelID")
require("rect_stroke(bar, bar_radius" in toolbar and "rect_filled(bar, bar_radius" in toolbar,
        "Address/path bar does not paint a rounded perimeter and rounded surface")
require("known_folders_cached()" in known and "initialize_async()" in known,
        "Known-folder UI cache is missing asynchronous initialization")

print("MyExplorer Rust source verification: PASSED")
print(f"Completed {checks} static integrity checks.")
print("The active application target is Rust/egui; Windows binaries require the Windows GitHub Actions runner.")
