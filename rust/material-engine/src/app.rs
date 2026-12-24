//! Application state, navigation, commands and keyboard shortcuts.

use crate::db;
use crate::events::{AppEvent, ConflictChoice, ConflictRequest};
use crate::fs::listing::{self, ListRequest};
use crate::fs::ops::{self, Op};
use crate::i18n::t;
use crate::model::{
    DriveInfo, EntryExtra, FileEntry, Location, SortColumn, SortSpec, ViewMode,
};
use crate::search::{self, Matcher};
use crate::settings::{Accent, Settings, ThemePref, WindowEffectSettings};
use crate::tab::{Rename, Tab};
use crate::ui::theme::{self, Palette};
use crate::util;
use egui::{Key, KeyboardShortcut, Modifiers, TextureHandle};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Clip {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
    /// Clipboard sequence captured after a successful CF_HDROP write. If the
    /// system clipboard changes later, this cached selection is no longer used.
    pub sequence: Option<u32>,
}

#[derive(Default)]
pub struct PreviewState {
    pub path: Option<PathBuf>,
    pub req: u64,
    pub tex: Option<TextureHandle>,
    pub text: Option<String>,
    pub dims: Option<(u32, u32)>,
    pub loading: bool,
    pub unsupported: bool,
}

#[derive(Default)]
pub struct NavTree {
    pub expanded: HashSet<PathBuf>,
    pub children: HashMap<PathBuf, Vec<PathBuf>>,
    pub requested: HashSet<PathBuf>,
    pub this_pc_expanded: bool,
    /// Scroll the navigation pane to the current folder's row once.
    pub reveal: bool,
}

pub struct PropsState {
    pub id: u64,
    pub paths: Vec<PathBuf>,
    pub entry: Option<FileEntry>,
    pub size: u64,
    pub files: u64,
    pub dirs: u64,
    pub done: bool,
    pub cancel: Arc<AtomicBool>,
    pub dims: Option<(u32, u32)>,
}

pub struct DiskAnalyzerState {
    pub id: u64,
    pub root: PathBuf,
    pub progress: crate::disk_analyzer::DiskProgress,
    pub result: Option<crate::disk_analyzer::DiskAnalysis>,
    pub error: Option<String>,
    pub cancel: Arc<AtomicBool>,
}

pub enum Dialog {
    ConfirmDelete { paths: Vec<PathBuf>, permanent: bool },
    ConfirmPurge { all: bool },
    Error { title: String, message: String },
    Properties(PropsState),
    DiskAnalyzer(DiskAnalyzerState),
    Options,
    Shortcuts,
    EditFavorite(usize),
    /// Create an archive (state in `App::compress_ui`).
    Compress,
    /// A copy was cancelled: delete the items already copied?
    CancelledCopy(Vec<PathBuf>),
    /// Transfers interrupted by a previous exit (built-in copy engine).
    ResumeJobs(Vec<db::Job>),
    /// New version from the GitHub releases (state lives in `updater`).
    Update,
}

pub struct ConflictUi {
    pub req: ConflictRequest,
    pub apply_all: bool,
}

#[derive(Clone)]
pub struct DragPayload {
    pub paths: Vec<PathBuf>,
}

#[derive(Clone)]
pub struct DragCandidate {
    pub start: egui::Pos2,
    pub tab_id: u64,
    pub source_index: u32,
    pub select_source_on_start: bool,
    pub payload: DragPayload,
}


/// Actions requested by the UI, executed after the frame's widgets.
pub enum Cmd {
    Navigate(Location),
    NavigateNoHistory(Location),
    Back,
    Forward,
    Up,
    Refresh,
    NewTab(Option<Location>),
    CloseTab(usize),
    CloseOtherTabs(usize),
    DuplicateTab(usize),
    SelectTab(usize),
    MoveTab(usize, usize),
    NewWindow(Option<PathBuf>),
    OpenSelected { new_tab: bool },
    OpenPath(PathBuf),
    OpenInNewTab(PathBuf),
    OpenWith(PathBuf),
    RunAsAdmin(PathBuf),
    OpenTerminal(PathBuf),
    OpenLocation(PathBuf),
    Cut,
    Copy,
    Paste,
    PasteInto(PathBuf),
    CopyPath,
    Delete { permanent: bool },
    DoDelete { paths: Vec<PathBuf>, permanent: bool },
    Rename,
    CommitRename,
    NewFolder,
    NewTextFile,
    SelectAll,
    SelectNone,
    InvertSelection,
    Properties(Vec<PathBuf>),
    AnalyzeFolder(PathBuf),
    NativeMenu(Vec<PathBuf>),
    SendBluetooth(Vec<PathBuf>),
    CreateDesktopShortcuts(Vec<PathBuf>),
    OpenPortableDevice(crate::model::PortableDeviceInfo),
    Pin(PathBuf),
    Unpin(PathBuf),
    SetView(ViewMode),
    SetSort(SortColumn),
    SetSortAscending(bool),
    ToggleNavPane,
    TogglePreview,
    ToggleDetails,
    ToggleHidden,
    ToggleExtensions,
    ToggleCheckboxes,
    ToggleCompact,
    Search(String),
    Undo,
    Options,
    RestoreSelected,
    RestoreAll,
    PurgeSelected,
    EmptyTrash,
    DoPurge { all: bool },
    Drop { paths: Vec<PathBuf>, dest: PathBuf, copy: bool },
    ExpandTree(PathBuf),
    RemoveRecent(String),
    ExtractAll(PathBuf),
    /// Compress items: `quick` uses the saved settings without the dialog.
    Compress { paths: Vec<PathBuf>, quick: Option<crate::compress::Format> },
    ImportExplorerPins,
    Find,
    ToggleFavBar,
    AddFavorite(PathBuf),
    AddFavorites(Vec<PathBuf>),
    RemoveFavorite(usize),
    ClearRecent,
    /// Search every sub-folder of the current location (and file contents).
    DeepSearch { query: String, content: bool, pc: bool },
    StopSearch,
    /// Make this app the default file manager (`set`) or restore Explorer;
    /// `machine`: for every user (administrator, UAC prompt).
    DefaultFileManager { set: bool, machine: bool },
    /// Add folders to the indexed locations.
    IndexFolders(Vec<PathBuf>),
    /// Check GitHub for a new version and show the update dialog.
    CheckUpdates,
    /// Show the update dialog for the release found.
    ShowUpdate,
    Toast(String),
}

pub struct App {
    pub s: Settings,
    pub pal: Palette,
    pub tabs: Vec<Tab>,
    pub active: usize,
    next_tab_id: u64,
    pub drives: Vec<DriveInfo>,
    pub portable_devices: Vec<crate::model::PortableDeviceInfo>,
    last_device_refresh: Instant,
    pub pins: Vec<PathBuf>,
    pending_pin_changes: Vec<(PathBuf, bool)>,
    pins_loaded: bool,
    pub recent: Vec<db::RecentItem>,
    pub clip: Option<Clip>,
    pub tree: NavTree,
    pub cmds: Vec<Cmd>,
    pub dialog: Option<Dialog>,
    pub conflict: Option<ConflictUi>,
    /// Native shell context menus must be invoked after egui has completed the
    /// frame that closes its custom popup.  Keeping the request here prevents
    /// the Windows menu and MyExplorer's menu from being displayed together.
    pub native_menu_pending: Option<Vec<PathBuf>>,
    pub toasts: Vec<(String, Instant)>,
    pub preview: PreviewState,
    dirty_dirs: HashMap<PathBuf, Instant>,
    settings_dirty: Option<Instant>,
    pub kb_focus_visible: bool,
    pub focus_search: bool,
    pub clipboard_has_files: bool,
    last_clip_poll: Instant,
    theme_key: Option<(bool, [u8; 3], Accent, WindowEffectSettings, crate::settings::CornerStyle)>,
    pub thumb_count: i64,
    pub started: Instant,
    pub first_frame_done: bool,
    pub drop_hover_target: Option<PathBuf>,
    /// Stable source payload kept while egui's pointer leaves the viewport;
    /// the Windows OLE loop takes ownership once the cursor crosses the HWND.
    pub drag_out_pending: Option<DragPayload>,
    /// Mouse-down candidate retained until the pointer crosses the drag threshold.
    pub drag_candidate: Option<DragCandidate>,
    pub palette: Option<crate::ui::palette::PaletteState>,
    /// Settings as they were when the Options dialog opened ("Revert").
    pub options_snapshot: Option<Settings>,
    pub options_tab: crate::settings::OptCat,
    /// Active sub-page inside Settings > Appearance (Theme, Appearance, Fonts).
    pub appearance_tab: u8,
    restarting: bool,
    pub compress_ui: Option<crate::ui::compressdlg::CompressUi>,
    /// Fonts must be reinstalled (text rendering option changed).
    pub fonts_dirty: bool,
    /// True only when one of MyExplorer's editable text controls owns focus.
    pub text_input_focused: bool,
}

static NEXT_REQ: AtomicU64 = AtomicU64::new(1);
fn next_req() -> u64 {
    NEXT_REQ.fetch_add(1, Ordering::Relaxed)
}

static NEXT_PROPS: AtomicU64 = AtomicU64::new(1);
static NEXT_DISK_SCAN: AtomicU64 = AtomicU64::new(1);

fn clipboard_sequence_matches(cached: Option<u32>, current: Option<u32>) -> bool {
    cached.is_none() || cached == current
}

fn merge_pin_changes(mut pins: Vec<PathBuf>, changes: &[(PathBuf, bool)]) -> Vec<PathBuf> {
    for (path, pinned) in changes {
        if *pinned {
            if !pins.iter().any(|existing| util::paths_equal(existing, path)) {
                pins.push(path.clone());
            }
        } else {
            pins.retain(|existing| !util::paths_equal(existing, path));
        }
    }
    pins
}

/// egui's logical matching normalizes Ctrl on Windows/Linux and Command on macOS.
/// Comparing the raw `command` field alone is not reliable for native integrations.
fn shortcut_matches(mut actual: Modifiers, expected: Modifiers) -> bool {
    // Native event sources may set Ctrl but leave egui's logical `command`
    // alias false. Normalize the alias before exact matching; this preserves
    // Shift/Alt and prevents Ctrl+Shift from matching plain Ctrl shortcuts.
    #[cfg(target_os = "macos")]
    { actual.command |= actual.mac_cmd; }
    #[cfg(not(target_os = "macos"))]
    { actual.command |= actual.ctrl; }
    actual.matches_exact(expected)
}

impl App {
    /// True when the current OS clipboard or MyExplorer's current internal
    /// clipboard contains files. Cached file paths are ignored after a newer
    /// external clipboard sequence replaces them.
    pub fn has_current_file_clipboard(&self) -> bool {
        let current_sequence = crate::platform::clipboard_sequence_number();
        let local = self.clip.as_ref().is_some_and(|clip| {
            !clip.paths.is_empty()
                && (clip.paths.iter().any(|path| crate::archive::split_virtual(path).is_some())
                    || clipboard_sequence_matches(clip.sequence, current_sequence))
        });
        local || crate::platform::clipboard_has_files()
    }
    pub fn new(ctx: &egui::Context, start: Option<PathBuf>, s: Settings) -> App {
        let startup_started = Instant::now();
        crate::startup::log("App::new: begin");
        crate::events::set_context(ctx.clone());
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        crate::startup::log("App::new: reusing preloaded settings");
        crate::model::set_display_flags(s.show_drive_letters, s.show_protected_os);
        crate::fs::ops::set_options(s.copy_options());
        crate::search::set_options(s.search_use_index, s.search_system_dirs);
        crate::i18n::set_lang(s.lang.unwrap_or_else(crate::i18n::detect_system_lang));
        crate::ui::textrender::set_current(crate::ui::textrender::resolve(s.text_rendering));
        crate::ui::fonts::install(ctx, s.font_family);
        crate::startup::log("App::new: base fonts installed");
        crate::thumbs::init();
        crate::startup::log("App::new: thumbnail worker initialized");
        crate::fs::drives::refresh_async();
        crate::fs::known::initialize_async();
        crate::fs::known::classify_paths_async(s.favorites.iter().map(|favorite| favorite.path.clone()).collect());
        crate::startup::log("App::new: drive and known-folder refresh dispatched asynchronously");
        crate::index::set_max_bytes((s.index_max_mb as usize).saturating_mul(1 << 20));
        crate::index::configure(s.index_roots.clone());
        crate::startup::log("App::new: index configuration dispatched");

        let pins = Vec::new();

        let mut app = App {
            pal: theme::palette([0x0B, 0x57, 0xD0], false),
            s,
            tabs: Vec::new(),
            active: 0,
            next_tab_id: 1,
            drives: crate::fs::drives::cached(),
            portable_devices: Vec::new(),
            last_device_refresh: Instant::now(),
            pins,
            pending_pin_changes: Vec::new(),
            pins_loaded: false,
            recent: Vec::new(),
            clip: None,
            tree: NavTree::default(),
            cmds: Vec::new(),
            dialog: None,
            conflict: None,
            native_menu_pending: None,
            toasts: Vec::new(),
            preview: PreviewState::default(),
            dirty_dirs: HashMap::new(),
            settings_dirty: None,
            kb_focus_visible: false,
            focus_search: false,
            clipboard_has_files: false,
            last_clip_poll: Instant::now() - Duration::from_secs(10),
            theme_key: None,
            thumb_count: 0,
            started: Instant::now(),
            first_frame_done: false,
            drop_hover_target: None,
            drag_out_pending: None,
            drag_candidate: None,
            palette: None,
            options_snapshot: None,
            options_tab: crate::settings::OptCat::General,
            appearance_tab: 0,
            restarting: false,
            compress_ui: None,
            fonts_dirty: false,
            text_input_focused: false,
        };
        app.apply_theme(ctx);
        crate::startup::log("App::new: base application state and theme initialized");

        let start_this_pc = start.as_deref() == Some(Path::new("::thispc"));
        let startup_path = start
            .filter(|_| !start_this_pc)
            .map(|p| util::expand_user_path(&p.to_string_lossy()));
        let mut locs: Vec<Location> = Vec::new();
        if start_this_pc {
            locs.push(Location::ThisPc);
        } else if startup_path.is_none() && app.s.restore_tabs {
            for k in &app.s.tabs {
                locs.push(Location::from_key(k));
            }
        }
        if locs.is_empty() {
            locs.push(app.start_location());
        }
        let active = if app.s.restore_tabs { app.s.active_tab.min(locs.len() - 1) } else { 0 };
        for l in locs {
            app.open_tab(l, false);
        }
        crate::startup::log(format!("App::new: initial tab(s) created; count={}", app.tabs.len()));
        app.active = active;
        if app.s.split_mode != crate::settings::SplitMode::Off {
            let left = app.s.split_left_tab.filter(|&i| i < app.tabs.len()).unwrap_or(active);
            let right = app.s.split_right_tab.filter(|&i| i < app.tabs.len() && i != left);
            let right = right.unwrap_or_else(|| {
                let loc = app.tabs[left].loc.clone();
                app.open_tab(loc, false)
            });
            app.s.split_left_tab = Some(left);
            app.s.split_right_tab = Some(right);
            app.s.split_ratio = app.s.split_ratio.clamp(0.25, 0.75);
        }
        if let Some(path) = startup_path {
            std::thread::Builder::new()
                .name("startup-path-resolve".into())
                .spawn(move || {
                    let metadata = std::fs::metadata(&path);
                    let (folder, select) = match metadata {
                        Ok(metadata) if metadata.is_dir() => (path, None),
                        Ok(_) => match path.parent() {
                            Some(parent) => (parent.to_path_buf(), Some(path)),
                            None => (path, None),
                        },
                        Err(_) => (path, None),
                    };
                    crate::events::emit(AppEvent::StartupPathResolved { folder, select });
                })
                .map_err(|error| crate::startup::log(format!("could not spawn startup path resolver: {error}")))
                .ok();
        }
        crate::startup::log("App::new: initial folder state ready; filesystem paths and SQLite lists will hydrate asynchronously");
        // These are housekeeping tasks, not launch prerequisites. Registry
        // probes/repairs and stale-update cleanup can touch slow disk or shell
        // state, so run them off the UI thread after the first window is ready.
        let _ = std::thread::Builder::new()
            .name("startup-maintenance".into())
            .spawn(|| {
                crate::updater::cleanup();
                if let (Some((registered, crate::platform::DefaultScope::User)), Ok(exe)) =
                    (crate::platform::default_file_manager(), std::env::current_exe())
                {
                    if !util::paths_equal(&registered, &exe) {
                        if let Err(error) = crate::platform::set_default_file_manager_in(
                            &exe,
                            crate::platform::DefaultScope::User,
                        ) {
                            crate::startup::log(format!("background default-file-manager repair failed: {error}"));
                        }
                    }
                }
                crate::startup::log("background startup maintenance completed");
            });
        if app.s.update_check && util::now_unix() - app.s.update_last_check >= crate::updater::AUTO_CHECK_INTERVAL {
            app.s.update_last_check = util::now_unix();
            app.mark_settings_dirty();
            crate::updater::check(false, app.s.update_prereleases, Duration::from_secs(8));
        }
        crate::startup::log(format!("App::new: completed in {:?}", startup_started.elapsed()));
        app
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    /// Drives to list, honoring "Hide empty drives" (no media inserted).
    pub fn visible_drives(&self) -> Vec<crate::model::DriveInfo> {
        self.drives
            .iter()
            .filter(|d| !self.s.hide_empty_drives || d.total > 0 || d.kind == crate::model::DriveKind::Fixed)
            .cloned()
            .collect()
    }

    /// "Open File Explorer to": Home or This PC.
    pub fn start_location(&self) -> Location {
        match self.s.start_page {
            crate::settings::StartPage::Home => Location::Home,
            crate::settings::StartPage::ThisPc => Location::ThisPc,
        }
    }

    pub fn mark_settings_dirty(&mut self) {
        self.settings_dirty = Some(Instant::now());
    }

    /// Enables a persistent two-pane layout using two independently navigable tabs.
    pub fn set_split_view(&mut self, mode: crate::settings::SplitMode) {
        use crate::settings::SplitMode;
        if mode == SplitMode::Off {
            self.s.split_mode = SplitMode::Off;
            self.s.split_left_tab = None;
            self.s.split_right_tab = None;
            self.mark_settings_dirty();
            return;
        }
        if self.tabs.is_empty() { return; }
        let left = self.active.min(self.tabs.len() - 1);
        let existing = self.s.split_right_tab.filter(|&i| i < self.tabs.len() && i != left)
            .or_else(|| self.tabs.iter().enumerate().find_map(|(i, _)| (i != left).then_some(i)));
        let right = existing.unwrap_or_else(|| {
            let loc = self.tabs[left].loc.clone();
            self.open_tab(loc, false)
        });
        self.s.split_mode = mode;
        self.s.split_left_tab = Some(left);
        self.s.split_right_tab = Some(right);
        self.s.split_ratio = self.s.split_ratio.clamp(0.25, 0.75);
        self.active = left;
        self.mark_settings_dirty();
    }

    /// Applies the side effects of a settings change made in the Options
    /// dialog (`old` is the previous value).
    pub fn settings_changed(&mut self, old: &Settings) {
        let s = self.s.clone();
        crate::model::set_display_flags(s.show_drive_letters, s.show_protected_os);
        crate::fs::ops::set_options(s.copy_options());
        crate::search::set_options(s.search_use_index, s.search_system_dirs);
        if s.theme != old.theme || s.accent != old.accent || s.ui_scale != old.ui_scale
            || s.dark_window_effect != old.dark_window_effect
            || s.light_window_effect != old.light_window_effect
            || s.corner_style != old.corner_style {
            self.force_theme_refresh();
        }
        if s.text_rendering != old.text_rendering || s.font_family != old.font_family {
            crate::ui::textrender::set_current(crate::ui::textrender::resolve(s.text_rendering));
            self.fonts_dirty = true;
            self.force_theme_refresh();
        }
        if s.lang != old.lang {
            crate::i18n::set_lang(s.lang.unwrap_or_else(crate::i18n::detect_system_lang));
        }
        if s.index_max_mb != old.index_max_mb {
            crate::index::set_max_bytes((s.index_max_mb as usize).saturating_mul(1 << 20));
            if s.index_roots == old.index_roots {
                crate::index::rebuild();
            }
        }
        if s.index_roots != old.index_roots {
            crate::index::configure(s.index_roots.clone());
            crate::index::rebuild();
        }
        if s.show_hidden != old.show_hidden || s.show_protected_os != old.show_protected_os {
            self.tree.children.clear();
            self.tree.requested.clear();
        }
        if s.system_icons != old.system_icons {
            crate::thumbs::clear_memory();
        }
        if s.preview_handlers != old.preview_handlers {
            self.preview_reset();
            self.update_preview();
        }
        for t in &mut self.tabs {
            t.view_dirty = true;
        }
        self.mark_settings_dirty();
    }

    // -----------------------------------------------------------------------
    // Theme

    pub fn is_dark(&self, ctx: &egui::Context) -> bool {
        match self.s.theme {
            ThemePref::Dark => true,
            ThemePref::Light => false,
            ThemePref::Default => crate::platform::system_dark_theme()
                .or_else(|| ctx.system_theme().map(|theme| theme == egui::Theme::Dark))
                .unwrap_or(false),
        }
    }

    pub fn apply_theme(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.fonts_dirty) {
            crate::ui::fonts::reinstall(ctx, self.s.font_family);
        }
        let dark = self.is_dark(ctx);
        let seed = theme::seed_color(self.s.accent, dark);
        let effect = self.s.window_effect(dark);
        let key = (dark, seed, self.s.accent, effect, self.s.corner_style);
        if self.theme_key == Some(key) {
            return;
        }
        self.theme_key = Some(key);
        self.pal = if self.s.accent == Accent::Automatic {
            theme::automatic_palette(dark)
        } else {
            theme::palette(seed, dark)
        };
        let window_effect_active = cfg!(windows)
            && effect.mode != crate::settings::WindowEffectMode::Disabled;
        theme::apply_window_effect_surfaces(
            &mut self.pal,
            if window_effect_active {
                effect.mode
            } else {
                crate::settings::WindowEffectMode::Disabled
            },
        );
        // Set egui's theme first, then install the final app palette once.
        // Window effects are a single native HWND backdrop; the root surfaces
        // are cleared only to let that effect show through the app client area.
        ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
        theme::apply(ctx, &self.pal, self.s.corner_style, window_effect_active);
        crate::ui::textrender::apply_style(ctx);
    }

    pub fn force_theme_refresh(&mut self) {
        self.theme_key = None;
    }

    // -----------------------------------------------------------------------
    // Tabs & navigation

    pub fn open_tab(&mut self, loc: Location, activate: bool) -> usize {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(Tab::new(id, loc.clone()));
        let ti = self.tabs.len() - 1;
        self.load(ti, loc);
        if activate {
            self.active = ti;
        }
        ti
    }

    pub fn close_tab(&mut self, ti: usize, ctx: &egui::Context) {
        if self.tabs.len() <= 1 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.tabs[ti].cancel.store(true, Ordering::Relaxed);
        self.tabs.remove(ti);
        let remap = |v: Option<usize>| v.and_then(|i| if i == ti { None } else { Some(if i > ti { i - 1 } else { i }) });
        self.s.split_left_tab = remap(self.s.split_left_tab);
        self.s.split_right_tab = remap(self.s.split_right_tab);
        if self.s.split_left_tab.is_none() || self.s.split_right_tab.is_none() || self.s.split_left_tab == self.s.split_right_tab {
            self.s.split_mode = crate::settings::SplitMode::Off;
            self.s.split_left_tab = None;
            self.s.split_right_tab = None;
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        } else if self.active > ti {
            self.active -= 1;
        }
        self.update_watches();
        self.preview_reset();
    }

    pub fn navigate(&mut self, ti: usize, loc: Location, history: bool) {
        let t = &mut self.tabs[ti];
        if t.loc == loc {
            self.refresh(ti, false);
            return;
        }
        if history {
            let old = t.loc.clone();
            t.back.push(old);
            if t.back.len() > 100 {
                t.back.remove(0);
            }
            t.forward.clear();
        }
        self.load(ti, loc);
    }

    fn view_for(&self, loc: &Location) -> (ViewMode, SortSpec) {
        match loc {
            Location::Gallery => (
                ViewMode::LargeIcons,
                SortSpec {
                    column: SortColumn::Modified,
                    ascending: false,
                },
            ),
            Location::RecycleBin => (
                ViewMode::Details,
                SortSpec {
                    column: SortColumn::Deleted,
                    ascending: false,
                },
            ),
            Location::Search { root, .. } => {
                let (mode, _) = self.view_for(root);
                (
                    if mode == ViewMode::Details || mode == ViewMode::List { ViewMode::Details } else { mode },
                    SortSpec::default(),
                )
            }
            Location::Folder(p) => {
                if let Some(v) = self.s.folder_views.get(&Settings::folder_key(p)) {
                    return *v;
                }
                match crate::fs::known::kind_of(p) {
                    Some(crate::fs::known::KnownKind::Pictures)
                    | Some(crate::fs::known::KnownKind::Videos) => {
                        (ViewMode::LargeIcons, SortSpec::default())
                    }
                    Some(crate::fs::known::KnownKind::Downloads) => (
                        ViewMode::Details,
                        SortSpec {
                            column: SortColumn::Modified,
                            ascending: false,
                        },
                    ),
                    _ => (self.s.default_view, SortSpec::default()),
                }
            }
            _ => (ViewMode::Details, SortSpec::default()),
        }
    }

    fn remember_view(&mut self, ti: usize) {
        let t = &self.tabs[ti];
        if let Location::Folder(p) = &t.loc {
            let key = Settings::folder_key(p);
            let cur = (t.mode, t.sort);
            let (default_mode, default_sort) = {
                let saved = self.s.folder_views.remove(&key);
                let d = self.view_for(&t.loc);
                if let Some(s) = saved {
                    self.s.folder_views.insert(key.clone(), s);
                }
                d
            };
            let differs = self.s.folder_views.contains_key(&key) || cur != (default_mode, default_sort);
            if differs && self.s.folder_views.get(&key) != Some(&cur) {
                if self.s.folder_views.len() > 2000 {
                    self.s.folder_views.clear();
                }
                self.s.folder_views.insert(key, cur);
                self.mark_settings_dirty();
            }
        }
    }

    /// (Re)loads the content of a tab for `loc`.
    fn load(&mut self, ti: usize, loc: Location) {
        if let (true, Location::Folder(p)) = (self.s.expand_to_open_folder && ti == self.active, &loc) {
            let ancestors: Vec<PathBuf> = p.ancestors().skip(1).map(Path::to_path_buf).collect();
            for a in ancestors {
                self.request_tree(&a);
                self.tree.expanded.insert(a);
            }
            self.tree.this_pc_expanded = true;
            self.tree.reveal = true;
        }
        if self.tabs[ti].req != 0 {
            self.remember_view(ti);
        }
        let (mode, sort) = self.view_for(&loc);
        let show_hidden = self.s.show_hidden;
        let t = &mut self.tabs[ti];
        t.cancel.store(true, Ordering::Relaxed);
        t.cancel = Arc::new(AtomicBool::new(false));
        t.req = next_req();
        t.loc = loc.clone();
        t.clear_contents();
        t.mode = mode;
        t.sort = sort;
        t.address_edit = None;
        t.load_started = Instant::now();
        t.search_text = match &loc {
            Location::Search { query, .. } => query.clone(),
            _ => String::new(),
        };
        t.search_changed = None;
        let (tab, req, cancel) = (t.id, t.req, t.cancel.clone());
        match &loc {
            Location::Folder(p) => {
                t.loading = true;
                listing::request(ListRequest {
                    tab,
                    req,
                    path: p.clone(),
                    use_cache: true,
                    cancel,
                });
            }
            Location::Search { root, query, mode } => {
                t.loading = true;
                let scope = search_scope(root);
                search::start(tab, req, scope, query, Matcher::parse(query), show_hidden, *mode, cancel);
            }
            Location::Gallery => {
                t.loading = true;
                search::start(
                    tab,
                    req,
                    crate::fs::known::pictures_dir(),
                    "",
                    Matcher::images(),
                    show_hidden,
                    search::Deep::default(),
                    cancel,
                );
            }
            Location::RecycleBin => {
                t.loading = true;
                list_trash(tab, req);
            }
            Location::Home => {
                self.recent.clear();
            }
            Location::ThisPc => {
                crate::fs::drives::refresh_async();
            }
            Location::Archive { archive, inner } => {
                t.loading = true;
                let (archive, inner) = (archive.clone(), inner.clone());
                std::thread::Builder::new()
                    .name("archive-list".into())
                    .spawn(move || match crate::archive::list(&archive, &inner) {
                        Ok(entries) => {
                            crate::events::emit(AppEvent::ListBatch { tab, req, entries });
                            crate::events::emit(AppEvent::ListDone { tab, req, error: None });
                        }
                        Err(e) => crate::events::emit(AppEvent::ListDone { tab, req, error: Some(e) }),
                    })
                    .ok();
            }
        }
        if ti == self.active {
            crate::thumbs::new_generation();
            crate::folderthumbs::new_generation();
            self.preview_reset();
        }
        self.update_watches();
    }

    /// Re-reads the current location. `silent` keeps the current content
    /// on screen until the new listing is complete (used for auto refresh).
    /// Marks the active location dirty after an external shell context-menu
    /// action.  All tabs showing the same directory are refreshed together by
    /// the normal watcher/debounce path.
    pub fn mark_active_directory_dirty(&mut self) {
        if let Some(dir) = self.tab().loc.path().map(|path| path.to_path_buf()) {
            self.dirty_dirs.entry(dir).or_insert_with(Instant::now);
        }
    }

    pub fn refresh(&mut self, ti: usize, silent: bool) {
        let t = &mut self.tabs[ti];
        match t.loc.clone() {
            Location::Folder(p) => {
                t.cancel.store(true, Ordering::Relaxed);
                t.cancel = Arc::new(AtomicBool::new(false));
                t.req = next_req();
                t.loading = true;
                t.load_started = Instant::now();
                t.snapshot = !t.entries.is_empty();
                t.pending.clear();
                t.error = None;
                if !silent {
                    listing::invalidate(&p);
                }
                listing::request(ListRequest {
                    tab: t.id,
                    req: t.req,
                    path: p,
                    use_cache: false,
                    cancel: t.cancel.clone(),
                });
            }
            Location::Home => {
                self.recent.clear();
                db::schedule_startup_snapshot(Duration::ZERO);
            }
            Location::ThisPc => crate::fs::drives::refresh_async(),
            loc => {
                let selected = t.selected_paths();
                self.load(ti, loc);
                self.tabs[ti].select_after_load = selected;
            }
        }
    }

    pub fn go_back(&mut self, ti: usize) {
        let t = &mut self.tabs[ti];
        if let Some(loc) = t.back.pop() {
            let cur = t.loc.clone();
            t.forward.push(cur.clone());
            self.load(ti, loc);
            if let Location::Folder(p) = cur {
                self.tabs[ti].select_after_load = vec![p];
            }
        }
    }

    pub fn go_forward(&mut self, ti: usize) {
        let t = &mut self.tabs[ti];
        if let Some(loc) = t.forward.pop() {
            let cur = t.loc.clone();
            t.back.push(cur);
            self.load(ti, loc);
        }
    }

    pub fn go_up(&mut self, ti: usize) {
        let cur = self.tabs[ti].loc.clone();
        if let Some(parent) = cur.parent() {
            self.navigate(ti, parent, true);
            if let Location::Folder(p) = cur {
                self.tabs[ti].select_after_load = vec![p];
            }
        }
    }

    pub fn update_watches(&mut self) {
        let dirs: HashSet<PathBuf> = self
            .tabs
            .iter()
            .filter_map(|t| t.loc.path().map(Path::to_path_buf))
            .collect();
        crate::fs::watcher::set_watched(dirs);
    }

    // -----------------------------------------------------------------------
    // Opening items

    fn open_entries(&mut self, ti: usize, idxs: Vec<u32>, new_tab: bool) {
        let entries: Vec<FileEntry> = idxs
            .iter()
            .filter_map(|&i| self.tabs[ti].entries.get(i as usize).cloned())
            .collect();
        let in_trash = matches!(self.tabs[ti].loc, Location::RecycleBin);
        let mut navigated = false;
        for e in entries {
            if in_trash {
                self.dialog = Some(self.make_props(vec![e.path.clone()], Some(e)));
                return;
            }
            if !e.is_virtual() && !e.is_dir && self.should_open_with_winrar(&e.path) {
                self.open_file(&e.path);
                continue;
            }
            let target = if e.is_virtual() {
                match &self.tabs[ti].loc {
                    Location::Archive { archive, inner } => {
                        let child = if inner.is_empty() { e.name.to_string() } else { format!("{inner}/{}", e.name) };
                        Some((archive.clone(), child))
                    }
                    _ => crate::archive::split_virtual(&e.path),
                }
            } else {
                None
            };
            let folder_loc = if let Some((archive, inner)) = &target {
                e.is_dir.then(|| Location::Archive { archive: archive.clone(), inner: inner.clone() })
            } else if e.is_dir {
                Some(Location::Folder(e.path.clone()))
            } else if crate::archive::is_archive(&e.path) {
                Some(Location::Archive { archive: e.path.clone(), inner: String::new() })
            } else {
                None
            };
            if let Some(loc) = folder_loc {
                if let (true, false, Location::Folder(p)) = (self.s.open_folders_new_window, new_tab, &loc) {
                    crate::platform::spawn_new_window(Some(p));
                    continue;
                }
                if new_tab || navigated {
                    self.open_tab(loc, false);
                } else {
                    navigated = true;
                    self.navigate(ti, loc, true);
                }
            } else if let Some((archive, inner)) = target {
                self.toast(format!("{} {}…", t("Extracting"), e.name));
                std::thread::spawn(move || match crate::archive::extract_temp(&archive, &inner) {
                    Ok(p) => {
                        if let Err(err) = crate::platform::open_path(&p) {
                            crate::events::emit(AppEvent::Toast(err));
                        }
                    }
                    Err(err) => crate::events::emit(AppEvent::Toast(err)),
                });
            } else {
                self.open_file(&e.path);
            }
        }
    }

    fn should_open_with_winrar(&self, path: &Path) -> bool {
        cfg!(windows)
            && self.s.system_icons
            && self.s.open_archives_with_winrar
            && path.is_file()
            && crate::archive::is_winrar_supported_archive(path)
    }

    pub fn open_file(&mut self, path: &Path) {
        let result = if self.should_open_with_winrar(path) {
            crate::platform::open_with_winrar(path)
        } else {
            crate::platform::open_path(path)
        };
        match result {
            Ok(()) => {
                db::send(db::DbCmd::AddRecent {
                    path: path.to_string_lossy().into_owned(),
                    is_dir: false,
                    ts: util::now_unix(),
                });
            }
            Err(e) => self.error(t("Error"), format!("{}\n{}", path.display(), e)),
        }
    }

    pub fn error(&mut self, title: &str, message: String) {
        self.dialog = Some(Dialog::Error {
            title: title.to_string(),
            message,
        });
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toasts.push((msg.into(), Instant::now()));
    }

    // -----------------------------------------------------------------------
    // Preview pane

    pub fn preview_reset(&mut self) {
        self.preview = PreviewState::default();
    }

    /// Requests a preview for the current single selection if the pane is visible.
    pub fn update_preview(&mut self) {
        if !(self.s.preview_pane || self.s.details_pane) {
            return;
        }
        let sel = self.tab().single_selected().cloned().filter(|e| !e.is_virtual());
        let path = sel.as_ref().filter(|e| !e.is_dir).map(|e| e.path.clone());
        if path == self.preview.path {
            return;
        }
        self.preview = PreviewState::default();
        if let Some(e) = sel.filter(|e| !e.is_dir && (self.s.preview_handlers || self.s.details_pane)) {
            self.preview.path = Some(e.path.clone());
            self.preview.loading = true;
            self.preview.req =
                crate::preview::request(e.path.clone(), e.ext.to_string(), e.size, e.is_offline());
        }
    }

    // -----------------------------------------------------------------------
    // Events from workers

    fn poll_updater(&mut self, ctx: &egui::Context) {
        use crate::updater::State;
        match crate::updater::state() {
            State::Available { release, manual: false }
                if self.dialog.is_none() && release.version != self.s.update_skipped =>
            {
                self.dialog = Some(Dialog::Update);
                ctx.request_repaint();
            }
            State::Ready { exe, .. } if !self.restarting => {
                self.restarting = true;
                self.save_settings();
                crate::fs::ops::release_jobs_on_exit();
                db::flush();
                match crate::updater::restart(&exe) {
                    Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    Err(e) => self.dialog = Some(Dialog::Error { title: t("Update").to_string(), message: e }),
                }
            }
            _ => {}
        }
    }

    pub fn process_events(&mut self, ctx: &egui::Context) {
        self.poll_updater(ctx);
        if matches!(self.tab().loc, Location::ThisPc)
            && self.last_device_refresh.elapsed() >= Duration::from_secs(8)
        {
            self.last_device_refresh = Instant::now();
            crate::fs::drives::refresh_async();
        }
        // Process a bounded number of worker messages per frame. A large
        // directory can enqueue many 4K-entry batches; draining thousands at
        // once steals time from input and window animation. events::drain
        // schedules another repaint whenever work remains queued.
        let events = crate::events::drain(8);
        for ev in events {
            match ev {
                AppEvent::ListSnapshot { tab, req, entries } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.req == req) {
                        if t.entries.is_empty() {
                            if std::env::var_os("MYEXPLORER_STARTUP_TIMING").is_some() {
                                eprintln!("cached snapshot ({} entries) shown after {:?}", entries.len(), t.load_started.elapsed());
                            }
                            t.append((*entries).clone());
                            t.snapshot = true;
                            apply_select_after_load(t);
                        }
                    }
                }
                AppEvent::ListBatch { tab, req, entries } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.req == req) {
                        if t.snapshot {
                            t.pending.extend(entries);
                        } else {
                            t.append(entries);
                        }
                    }
                }
                AppEvent::ListDone { tab, req, error } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.req == req) {
                        if std::env::var_os("MYEXPLORER_STARTUP_TIMING").is_some() {
                            eprintln!(
                                "listed {:?}: {} entries in {:?}",
                                t.loc.path(),
                                t.entries.len() + t.pending.len(),
                                t.load_started.elapsed()
                            );
                        }
                        t.loading = false;
                        if t.snapshot {
                            if error.is_none() {
                                let pending = std::mem::take(&mut t.pending);
                                t.replace_entries(pending);
                            }
                            t.snapshot = false;
                        }
                        if let Some(e) = error {
                            if t.entries.is_empty() {
                                t.error = Some(e);
                            }
                        }
                        t.view_dirty = true;
                        apply_select_after_load(t);
                    }
                }
                AppEvent::TrashListed {
                    tab,
                    req,
                    entries,
                    items,
                    error,
                } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.req == req) {
                        let selected = t.selected_paths();
                        t.clear_contents();
                        t.loading = false;
                        t.append(entries);
                        t.trash = items;
                        t.error = error;
                        t.select_paths(&selected);
                    }
                }
                AppEvent::SearchBatch { tab, req, entries } if tab == crate::ui::palette::PALETTE_TAB => {
                    crate::ui::palette::on_pc_results(self, req, entries);
                }
                AppEvent::SearchProgress { tab, req, progress } if tab == crate::ui::palette::PALETTE_TAB => {
                    crate::ui::palette::on_pc_progress(self, req, progress);
                }
                AppEvent::SearchBatch { tab, req, entries } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.req == req) {
                        t.append(entries);
                    }
                }
                AppEvent::SearchProgress { tab, req, progress } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.req == req) {
                        t.search_progress = Some(progress);
                    }
                }
                AppEvent::SearchDone { tab, req, from_index } => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.req == req) {
                        t.loading = false;
                        t.from_index = from_index;
                        t.view_dirty = true;
                        apply_select_after_load(t);
                    }
                }
                AppEvent::CopyCancelled(made) => {
                    if self.dialog.is_none() {
                        self.dialog = Some(Dialog::CancelledCopy(made));
                    }
                }
                AppEvent::DirChanged(dir) => {
                    if self.tree.children.contains_key(&dir) {
                        self.tree.children.remove(&dir);
                        self.tree.requested.remove(&dir);
                    }
                    crate::thumbs::invalidate(&dir);
                    if self
                        .tabs
                        .iter()
                        .any(|t| t.loc.path().is_some_and(|p| util::paths_equal(p, &dir)))
                    {
                        self.dirty_dirs.entry(dir).or_insert_with(Instant::now);
                    }
                }
                AppEvent::TreeChildren { path, dirs } => {
                    self.tree.children.insert(path, dirs);
                }
                AppEvent::Drives(d) => self.drives = d,
                AppEvent::PortableDevices(devices) => self.portable_devices = devices,
                AppEvent::OpFinished {
                    error,
                    refresh,
                    select,
                } => {
                    if let Some(e) = error {
                        self.error(t("Error"), e);
                    }
                    for (ti, tab) in self.tabs.iter_mut().enumerate() {
                        if let Some(p) = tab.loc.path() {
                            if refresh.iter().any(|r| util::paths_equal(r, p)) {
                                let here: Vec<PathBuf> = select
                                    .iter()
                                    .filter(|s| s.parent().is_some_and(|sp| util::paths_equal(sp, p)))
                                    .cloned()
                                    .collect();
                                if !here.is_empty() && ti == self.active {
                                    tab.select_after_load = here;
                                }
                                self.dirty_dirs.insert(p.to_path_buf(), Instant::now() - Duration::from_secs(1));
                            }
                        }
                        if matches!(tab.loc, Location::RecycleBin) {
                            self.dirty_dirs.insert(PathBuf::from("::recycle"), Instant::now());
                        }
                    }
                    crate::fs::drives::refresh_async();
                }
                AppEvent::Conflict(req) => {
                    self.conflict = Some(ConflictUi {
                        req,
                        apply_all: false,
                    });
                }
                AppEvent::FolderStats {
                    id,
                    size,
                    files,
                    dirs,
                    done,
                } => {
                    if let Some(Dialog::Properties(p)) = &mut self.dialog {
                        if p.id == id {
                            p.size = size;
                            p.files = files;
                            p.dirs = dirs;
                            p.done = done;
                        }
                    }
                }
                AppEvent::DiskScanProgress { id, progress } => {
                    if let Some(Dialog::DiskAnalyzer(state)) = &mut self.dialog {
                        if state.id == id {
                            state.progress = progress;
                        }
                    }
                }
                AppEvent::DiskScanDone { id, result } => {
                    if let Some(Dialog::DiskAnalyzer(state)) = &mut self.dialog {
                        if state.id == id {
                            match result {
                                Ok(result) => state.result = Some(result),
                                Err(error) => state.error = Some(error),
                            }
                        }
                    }
                }
                AppEvent::Preview(r) => {
                    if Some(&r.path) == self.preview.path.as_ref() && r.req == self.preview.req {
                        self.preview.loading = false;
                        match r.data {
                            crate::preview::PreviewData::Image { w, h, rgba, orig } => {
                                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                                self.preview.tex = Some(ctx.load_texture(
                                    "preview",
                                    img,
                                    egui::TextureOptions {
                                        mipmap_mode: Some(egui::TextureFilter::Linear),
                                        ..egui::TextureOptions::LINEAR
                                    },
                                ));
                                self.preview.dims = orig.or(Some((w, h)));
                            }
                            crate::preview::PreviewData::Text(s) => self.preview.text = Some(s),
                            crate::preview::PreviewData::Unsupported { dims } => {
                                self.preview.unsupported = true;
                                self.preview.dims = dims;
                            }
                        }
                    }
                }
                AppEvent::Toast(s) => self.toast(s),
                AppEvent::ExplorerPins(res) => {
                    self.import_explorer_pins(res);
                    ctx.request_repaint();
                }
                AppEvent::Quick { req, entries } => crate::ui::palette::on_results(self, req, entries),
                AppEvent::Fonts(list) => crate::ui::fonts::add_fallbacks(ctx, list),
                AppEvent::DbStartupData { pins, recent, thumb_count, jobs } => {
                    let loaded_pins = pins.into_iter().map(PathBuf::from).collect();
                    self.pins = merge_pin_changes(loaded_pins, &self.pending_pin_changes);
                    self.pending_pin_changes.clear();
                    self.pins_loaded = true;
                    self.recent = recent;
                    self.thumb_count = thumb_count.max(0);
                    if self.s.copy_resume
                        && self.s.copy_engine == crate::settings::CopyEngine::Builtin
                        && self.dialog.is_none()
                        && !jobs.is_empty()
                    {
                        self.dialog = Some(Dialog::ResumeJobs(jobs));
                    }
                }
                AppEvent::StartupPathResolved { folder, select } => {
                    let ti = self.active.min(self.tabs.len().saturating_sub(1));
                    if !self.tabs.is_empty() {
                        self.load(ti, Location::Folder(folder));
                        if let Some(path) = select {
                            self.tabs[ti].select_after_load = vec![path];
                        }
                    }
                }
            }
        }

        let now = Instant::now();
        let ready: Vec<PathBuf> = self
            .dirty_dirs
            .iter()
            .filter(|(_, t)| now.duration_since(**t) > Duration::from_millis(250))
            .map(|(p, _)| p.clone())
            .collect();
        for dir in ready {
            self.dirty_dirs.remove(&dir);
            for ti in 0..self.tabs.len() {
                let hit = match &self.tabs[ti].loc {
                    Location::Folder(p) => util::paths_equal(p, &dir),
                    Location::RecycleBin => dir == Path::new("::recycle"),
                    _ => false,
                };
                if hit && !self.tabs[ti].loading {
                    self.refresh(ti, true);
                }
            }
        }
        if !self.dirty_dirs.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        let show_hidden = self.s.show_hidden;
        let mut changed_active = false;
        for (ti, t) in self.tabs.iter_mut().enumerate() {
            if t.view_dirty {
                let throttle = if t.loading && t.view.len() > 2000 {
                    Duration::from_millis(300)
                } else {
                    Duration::ZERO
                };
                if t.last_rebuild.elapsed() >= throttle || !t.loading {
                    t.rebuild_view(show_hidden);
                    if ti == self.active {
                        changed_active = true;
                    }
                } else {
                    ctx.request_repaint_after(throttle);
                }
            }
        }
        if changed_active {
            self.update_preview();
        }

        let t = &self.tabs[self.active];
        if let Some(at) = t.search_changed {
            if at.elapsed() > Duration::from_millis(220) {
                let q = t.search_text.clone();
                self.tabs[self.active].search_changed = None;
                self.exec(Cmd::Search(q), ctx);
            } else {
                ctx.request_repaint_after(Duration::from_millis(60));
            }
        }

        self.toasts.retain(|(_, at)| at.elapsed() < Duration::from_secs(4));
        if !self.toasts.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        if let Some(at) = self.settings_dirty {
            if at.elapsed() > Duration::from_secs(1) {
                self.save_settings();
            } else {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }

        if self.last_clip_poll.elapsed() > Duration::from_millis(700) {
            self.last_clip_poll = Instant::now();
            self.clipboard_has_files = crate::platform::clipboard_has_files();
        }

        if !ops::active().is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if crate::index::status().crawling.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    pub fn save_settings(&mut self) {
        self.settings_dirty = None;
        self.s.tabs = self
            .tabs
            .iter()
            .map(|t| t.loc.search_root().to_key())
            .collect();
        self.s.active_tab = self.active;
        self.s.save();
    }

    // -----------------------------------------------------------------------
    // Commands

    pub fn run_cmds(&mut self, ctx: &egui::Context) {
        let cmds = std::mem::take(&mut self.cmds);
        for c in cmds {
            self.exec(c, ctx);
        }
    }

    pub fn exec(&mut self, cmd: Cmd, ctx: &egui::Context) {
        let ti = self.active;
        match cmd {
            Cmd::Navigate(loc) => self.navigate(ti, loc, true),
            Cmd::NavigateNoHistory(loc) => self.load(ti, loc),
            Cmd::Back => self.go_back(ti),
            Cmd::Forward => self.go_forward(ti),
            Cmd::Up => self.go_up(ti),
            Cmd::Refresh => {
                if matches!(self.tab().loc, Location::Folder(_)) {
                    crate::thumbs::new_generation();
                    crate::folderthumbs::clear();
                }
                self.refresh(ti, false)
            }
            Cmd::NewTab(loc) => {
                let loc = loc.unwrap_or_else(|| self.start_location());
                self.open_tab(loc, true);
                self.preview_reset();
            }
            Cmd::CloseTab(i) => self.close_tab(i, ctx),
            Cmd::CloseOtherTabs(i) => {
                let keep = self.tabs.remove(i);
                for t in &self.tabs {
                    t.cancel.store(true, Ordering::Relaxed);
                }
                self.tabs = vec![keep];
                self.active = 0;
                self.s.split_mode = crate::settings::SplitMode::Off;
                self.s.split_left_tab = None;
                self.s.split_right_tab = None;
                self.mark_settings_dirty();
                self.update_watches();
            }
            Cmd::DuplicateTab(i) => {
                let loc = self.tabs[i].loc.clone();
                self.open_tab(loc, true);
            }
            Cmd::SelectTab(i) => {
                if i < self.tabs.len() && i != self.active {
                    self.active = i;
                    crate::thumbs::new_generation();
                    self.preview_reset();
                    self.update_preview();
                }
            }
            Cmd::MoveTab(from, to) => {
                if from < self.tabs.len() && to < self.tabs.len() && from != to {
                    let active_id = self.tabs[self.active].id;
                    let tab = self.tabs.remove(from);
                    self.tabs.insert(to, tab);
                    self.active = self.tabs.iter().position(|t| t.id == active_id).unwrap_or(0);
                    let remap = |value: Option<usize>| value.map(|i| {
                        if i == from { to }
                        else if from < to && i > from && i <= to { i - 1 }
                        else if from > to && i >= to && i < from { i + 1 }
                        else { i }
                    });
                    self.s.split_left_tab = remap(self.s.split_left_tab);
                    self.s.split_right_tab = remap(self.s.split_right_tab);
                    self.mark_settings_dirty();
                }
            }
            Cmd::NewWindow(p) => crate::platform::spawn_new_window(p.as_deref()),
            Cmd::OpenSelected { new_tab } => {
                let idxs = self.tab().selected_indices();
                self.open_entries(ti, idxs, new_tab);
            }
            Cmd::OpenPath(p) => {
                if self.should_open_with_winrar(&p) {
                    self.open_file(&p);
                } else if let Some((archive, inner)) = crate::archive::split_virtual(&p) {
                    let parent = inner.rsplit_once('/').map(|(a, _)| a.to_string()).unwrap_or_default();
                    self.navigate(ti, Location::Archive { archive, inner: parent }, true);
                    self.tabs[ti].select_after_load = vec![p];
                } else if crate::archive::is_archive(&p) && p.is_file() {
                    self.navigate(ti, Location::Archive { archive: p, inner: String::new() }, true);
                } else if p.is_dir() {
                    self.navigate(ti, Location::Folder(p), true);
                } else {
                    self.open_file(&p);
                }
            }
            Cmd::OpenInNewTab(p) => {
                self.open_tab(Location::Folder(p), false);
            }
            Cmd::OpenWith(p) => {
                if let Err(e) = crate::platform::open_with(&p) {
                    self.error(t("Error"), e);
                }
            }
            Cmd::RunAsAdmin(p) => {
                if let Err(e) = crate::platform::run_as_admin(&p) {
                    self.error(t("Error"), e);
                }
            }
            Cmd::OpenTerminal(p) => crate::platform::open_terminal(&p),
            Cmd::OpenLocation(p) => {
                if let Some(parent) = p.parent() {
                    self.navigate(ti, Location::Folder(parent.to_path_buf()), true);
                    self.tabs[ti].select_after_load = vec![p];
                }
            }
            Cmd::Cut | Cmd::Copy => {
                let in_archive = matches!(self.tab().loc, Location::Archive { .. });
                let cut = matches!(cmd, Cmd::Cut) && !in_archive;
                let paths = self.tab().selected_paths();
                if paths.is_empty() || matches!(self.tab().loc, Location::RecycleBin) {
                    return;
                }
                let os_clipboard_written = !in_archive && crate::platform::set_clipboard_files(&paths, cut);
                if !in_archive && !os_clipboard_written {
                    crate::startup::log("CF_HDROP clipboard write failed; keeping an in-process fallback");
                }
                crate::startup::log(format!(
                    "file clipboard prepared: paths={}, cut={}, os_cf_hdrop_written={}",
                    paths.len(), cut, os_clipboard_written
                ));
                // Capture the current sequence even if OpenClipboard was busy
                // and the OS write failed. If another application later replaces
                // the clipboard, its sequence changes and the external CF_HDROP
                // is preferred over this cached fallback.
                let sequence = crate::platform::clipboard_sequence_number();
                self.clip = Some(Clip { paths, cut, sequence });
            }
            Cmd::Paste => {
                if let Some(dir) = self.tab().loc.target_dir().map(Path::to_path_buf) {
                    crate::startup::log(format!("file paste command dispatched to {}", dir.display()));
                    self.paste_into(dir);
                } else {
                    crate::startup::log("file paste ignored: active location has no filesystem target");
                }
            }
            Cmd::PasteInto(dir) => self.paste_into(dir),
            Cmd::CopyPath => {
                let paths = self.tab().selected_paths();
                let paths = if paths.is_empty() {
                    self.tab().loc.path().map(|p| vec![p.to_path_buf()]).unwrap_or_default()
                } else {
                    paths
                };
                if !paths.is_empty() {
                    let text = paths
                        .iter()
                        .map(|p| format!("\"{}\"", p.display()))
                        .collect::<Vec<_>>()
                        .join("\r\n");
                    ctx.copy_text(text);
                    self.toast(t("Path copied to clipboard"));
                }
            }
            Cmd::Delete { permanent } => {
                if matches!(self.tab().loc, Location::Archive { .. }) {
                    return;
                }
                if matches!(self.tab().loc, Location::RecycleBin) {
                    if self.tab().sel_count > 0 {
                        self.dialog = Some(Dialog::ConfirmPurge { all: false });
                    }
                    return;
                }
                let paths = self.tab().selected_paths();
                if paths.is_empty() {
                    return;
                }
                if permanent || self.s.confirm_delete {
                    self.dialog = Some(Dialog::ConfirmDelete { paths, permanent });
                } else {
                    self.exec(Cmd::DoDelete { paths, permanent }, ctx);
                }
            }
            Cmd::DoDelete { paths, permanent } => {
                let set: HashSet<&PathBuf> = paths.iter().collect();
                let t = self.tab_mut();
                let remaining: Vec<FileEntry> = t
                    .entries
                    .iter()
                    .filter(|e| !set.contains(&e.path))
                    .cloned()
                    .collect();
                t.replace_entries(remaining);
                t.clear_selection();
                ops::start(Op::Delete { paths, permanent });
            }
            Cmd::Rename => {
                let t = self.tab_mut();
                if matches!(t.loc, Location::RecycleBin | Location::Archive { .. }) {
                    return;
                }
                let idx = t
                    .focus
                    .filter(|f| t.is_selected(*f))
                    .or_else(|| t.selected_indices().first().copied());
                if let Some(idx) = idx {
                    let e = &t.entries[idx as usize];
                    t.rename = Some(Rename {
                        idx,
                        path: e.path.clone(),
                        text: e.name.to_string(),
                        init: true,
                        selection: None,
                    });
                    t.focus = Some(idx);
                    t.scroll_to_focus = true;
                }
            }
            Cmd::CommitRename => self.commit_rename(),
            Cmd::NewFolder | Cmd::NewTextFile => {
                let Some(dir) = self.tab().loc.target_dir().map(Path::to_path_buf) else {
                    return;
                };
                let r = if matches!(cmd, Cmd::NewFolder) {
                    ops::new_folder(&dir)
                } else {
                    ops::new_text_file(&dir)
                };
                match r {
                    Ok(p) => {
                        if let Some(e) = FileEntry::from_path(&p) {
                            let t = self.tab_mut();
                            t.append(vec![e]);
                            let sh = t.show_hidden;
                            t.rebuild_view(sh);
                            let idx = (t.entries.len() - 1) as u32;
                            t.select_only(idx);
                            t.scroll_to_focus = true;
                            t.rename = Some(Rename {
                                idx,
                                path: p.clone(),
                                text: util::file_name_of(&p),
                                init: true,
                                selection: None,
                            });
                        }
                    }
                    Err(e) => self.error(t("Error"), e),
                }
            }
            Cmd::SelectAll => self.tab_mut().select_all(),
            Cmd::SelectNone => self.tab_mut().clear_selection(),
            Cmd::InvertSelection => self.tab_mut().invert_selection(),
            Cmd::Properties(paths) => {
                let paths = if paths.is_empty() {
                    self.tab().loc.path().map(|p| vec![p.to_path_buf()]).unwrap_or_default()
                } else {
                    paths
                };
                if paths.is_empty() {
                    return;
                }
                if paths.len() == 1
                    && crate::platform::has_native_properties()
                    && !matches!(self.tab().loc, Location::RecycleBin | Location::Archive { .. })
                    && crate::platform::show_properties(&paths[0])
                {
                    return;
                }
                let entry = if paths.len() == 1 {
                    FileEntry::from_path(&paths[0]).or_else(|| {
                        self.tab()
                            .entries
                            .iter()
                            .find(|e| e.path == paths[0])
                            .cloned()
                    })
                } else {
                    None
                };
                self.dialog = Some(self.make_props(paths, entry));
            }
            Cmd::AnalyzeFolder(root) => self.start_disk_analysis(root),
            Cmd::NativeMenu(paths) => {
                if !paths.is_empty() {
                    egui::Popup::close_all(ctx);
                    self.native_menu_pending = Some(paths);
                    ctx.request_repaint();
                }
            }
            Cmd::Pin(p) => {
                if !self.pins.iter().any(|x| util::paths_equal(x, &p)) {
                    self.pins.push(p.clone());
                    self.record_pin_change(p, true);
                    self.save_pins();
                }
            }
            Cmd::Unpin(p) => {
                let was_pinned = self.pins.iter().any(|x| util::paths_equal(x, &p));
                self.pins.retain(|x| !util::paths_equal(x, &p));
                if was_pinned {
                    self.record_pin_change(p, false);
                    self.save_pins();
                }
            }
            Cmd::SetView(mode) => {
                self.tab_mut().mode = mode;
                self.tab_mut().scroll_to_focus = true;
                if matches!(self.tab().loc, Location::Folder(_)) {
                    self.remember_view(ti);
                }
            }
            Cmd::SetSort(col) => {
                let t = self.tab_mut();
                if t.sort.column == col {
                    t.sort.ascending = !t.sort.ascending;
                } else {
                    t.sort.column = col;
                    t.sort.ascending = !matches!(col, SortColumn::Modified | SortColumn::Created | SortColumn::Deleted | SortColumn::Size);
                }
                t.view_dirty = true;
                t.scroll_to_focus = true;
                self.remember_view(ti);
            }
            Cmd::SetSortAscending(asc) => {
                let t = self.tab_mut();
                t.sort.ascending = asc;
                t.view_dirty = true;
                self.remember_view(ti);
            }
            Cmd::ToggleNavPane => {
                self.s.nav_pane = !self.s.nav_pane;
                self.mark_settings_dirty();
            }
            Cmd::TogglePreview => {
                self.s.preview_pane = !self.s.preview_pane;
                if self.s.preview_pane {
                    self.s.details_pane = false;
                }
                self.preview_reset();
                self.update_preview();
                self.mark_settings_dirty();
            }
            Cmd::ToggleDetails => {
                self.s.details_pane = !self.s.details_pane;
                if self.s.details_pane {
                    self.s.preview_pane = false;
                }
                self.preview_reset();
                self.update_preview();
                self.mark_settings_dirty();
            }
            Cmd::ToggleHidden => {
                self.s.show_hidden = !self.s.show_hidden;
                for t in &mut self.tabs {
                    t.view_dirty = true;
                }
                self.tree.children.clear();
                self.tree.requested.clear();
                self.mark_settings_dirty();
            }
            Cmd::ToggleExtensions => {
                self.s.show_extensions = !self.s.show_extensions;
                self.mark_settings_dirty();
            }
            Cmd::ToggleCheckboxes => {
                self.s.checkboxes = !self.s.checkboxes;
                self.mark_settings_dirty();
            }
            Cmd::ToggleCompact => {
                self.s.compact = !self.s.compact;
                self.mark_settings_dirty();
            }
            Cmd::DeepSearch { query, content, pc } => {
                let cur = self.tab().loc.clone();
                let root = cur.search_root().clone();
                let query = query.trim().to_string();
                if query.is_empty() || (!pc && matches!(root, Location::RecycleBin | Location::Home | Location::ThisPc)) {
                    return;
                }
                if self.s.search_content != content || self.s.search_whole_pc != pc {
                    self.s.search_content = content;
                    self.s.search_whole_pc = pc;
                    self.mark_settings_dirty();
                }
                self.tab_mut().find = None;
                let new = Location::Search {
                    root: Box::new(root),
                    query,
                    mode: search::Deep { deep: true, content, pc },
                };
                if cur.is_search() {
                    self.load(ti, new);
                } else {
                    self.navigate(ti, new, true);
                }
            }
            Cmd::IndexFolders(dirs) => {
                let old = self.s.clone();
                let mut errors = Vec::new();
                for d in dirs {
                    if let Some(e) = crate::ui::options::add_index_root(self, d) {
                        errors.push(e);
                    }
                }
                if self.s != old {
                    self.settings_changed(&old);
                    self.toast(t("Folder added to the index"));
                } else if let Some(e) = errors.into_iter().next() {
                    self.toast(&e);
                }
            }
            Cmd::SendBluetooth(paths) => {
                if paths.is_empty() {
                    self.error(
                        t("Send to Bluetooth"),
                        t("Select files to send").to_string(),
                    );
                } else if crate::platform::has_native_context_menu() {
                    // The Windows shell Send to handler needs the selected
                    // paths. Defer its context menu until egui closes ours.
                    self.native_menu_pending = Some(paths);
                    self.toast(t("Choose Bluetooth File Transfer from Send to"));
                } else {
                    self.error(
                        t("Send to Bluetooth"),
                        t("Only available on Windows").to_string(),
                    );
                }
            }
            Cmd::CreateDesktopShortcuts(paths) => {
                match crate::platform::create_desktop_shortcuts(&paths) {
                    Ok(count) => self.toast(&format!("{} {}", count, t("Desktop shortcuts created"))),
                    Err(e) => self.error(t("Create desktop shortcut"), e),
                }
            }
            Cmd::OpenPortableDevice(device) => {
                if let Err(error) = crate::platform::open_portable_device(&device) {
                    self.error(t("Portable device"), error);
                }
            }
            Cmd::DefaultFileManager { set, machine } => {
                use crate::platform::DefaultScope;
                let registered = crate::platform::default_file_manager().map(|(_, sc)| sc);
                let machine = if set { machine } else { registered == Some(DefaultScope::Machine) };
                if machine {
                    let args = if set { "--myexplorer-default-machine" } else { "--myexplorer-restore-machine" };
                    std::thread::spawn(move || {
                        let msg = match crate::platform::run_elevated(args) {
                            Ok(()) if set => t("Folders now open in MyExplorer (all users)").to_string(),
                            Ok(()) => t("Windows Explorer restored (all users)").to_string(),
                            Err(e) => format!("{} : {e}", t("Administrator rights were not granted")),
                        };
                        crate::events::emit(AppEvent::Toast(msg));
                    });
                    if !set {
                        let _ = crate::platform::restore_windows_explorer_in(DefaultScope::User);
                    }
                    return;
                }
                let res = if set {
                    std::env::current_exe()
                        .map_err(|e| e.to_string())
                        .and_then(|exe| crate::platform::set_default_file_manager_in(&exe, DefaultScope::User))
                } else {
                    crate::platform::restore_windows_explorer_in(DefaultScope::User)
                };
                match res {
                    Ok(()) if set => self.toast(t("Folders now open in MyExplorer")),
                    Ok(()) => self.toast(t("Windows Explorer restored")),
                    Err(e) => self.error(t("Default file manager"), e),
                }
            }
            Cmd::StopSearch => {
                let t = self.tab_mut();
                t.cancel.store(true, Ordering::Relaxed);
            }
            Cmd::CheckUpdates => {
                self.s.update_last_check = util::now_unix();
                self.mark_settings_dirty();
                crate::updater::check(true, self.s.update_prereleases, Duration::ZERO);
                self.dialog = Some(Dialog::Update);
            }
            Cmd::ShowUpdate => self.dialog = Some(Dialog::Update),
            Cmd::Search(q) => {
                let q = q.trim().to_string();
                let cur = self.tab().loc.clone();
                if q.is_empty() {
                    if let Location::Search { root, .. } = cur {
                        self.load(ti, *root);
                    }
                    return;
                }
                let root = cur.search_root().clone();
                if matches!(root, Location::RecycleBin) {
                    return;
                }
                let new = Location::Search {
                    root: Box::new(root),
                    query: q,
                    mode: search::Deep::default(),
                };
                if new == cur {
                    return;
                }
                if cur.is_search() {
                    self.load(ti, new);
                } else {
                    self.navigate(ti, new, true);
                }
            }
            Cmd::Undo => match ops::undo() {
                Ok(dirs) => {
                    for d in dirs {
                        self.dirty_dirs.insert(d, Instant::now() - Duration::from_secs(1));
                    }
                }
                Err(e) => self.error(t("Error"), e),
            },
            Cmd::Options => {
                self.options_snapshot = Some(self.s.clone());
                self.dialog = Some(Dialog::Options);
            }
            Cmd::RestoreSelected | Cmd::RestoreAll | Cmd::PurgeSelected => {
                let t = self.tab();
                let items: Vec<trash::TrashItem> = if matches!(cmd, Cmd::RestoreAll) {
                    t.trash.clone()
                } else {
                    t.selected_indices()
                        .into_iter()
                        .filter_map(|i| t.trash.get(i as usize).cloned())
                        .collect()
                };
                if items.is_empty() {
                    return;
                }
                if matches!(cmd, Cmd::PurgeSelected) {
                    ops::start(Op::Purge(items));
                } else {
                    ops::start(Op::Restore(items));
                }
            }
            Cmd::EmptyTrash => self.dialog = Some(Dialog::ConfirmPurge { all: true }),
            Cmd::DoPurge { all } => {
                if all {
                    std::thread::spawn(|| {
                        if let Ok(items) = trash::os_limited::list() {
                            if !items.is_empty() {
                                ops::start(Op::Purge(items));
                            }
                        }
                    });
                } else {
                    self.exec(Cmd::PurgeSelected, ctx);
                }
            }
            Cmd::Drop { paths, dest, copy } => {
                let copy = copy || paths.iter().any(|p| crate::archive::split_virtual(p).is_some());
                let paths: Vec<PathBuf> = paths
                    .into_iter()
                    .filter(|p| !util::paths_equal(p, &dest) && !p.parent().is_some_and(|pp| util::paths_equal(pp, &dest) && !copy))
                    .collect();
                if paths.is_empty() {
                    return;
                }
                if copy {
                    ops::start(Op::Copy { srcs: paths, dest });
                } else {
                    ops::start(Op::Move { srcs: paths, dest });
                }
            }
            Cmd::ExpandTree(p) => {
                if self.tree.expanded.contains(&p) {
                    self.tree.expanded.remove(&p);
                } else {
                    self.tree.expanded.insert(p.clone());
                    self.request_tree(&p);
                }
            }
            Cmd::RemoveRecent(p) => {
                db::send(db::DbCmd::RemoveRecent(p.clone()));
                self.recent.retain(|r| r.path != p);
            }
            Cmd::ClearRecent => {
                db::send(db::DbCmd::ClearRecent);
                self.recent.clear();
            }
            Cmd::Toast(s) => self.toast(s),
            Cmd::Find => {
                if !matches!(self.tab().loc, Location::Home | Location::ThisPc) {
                    let t = self.tab_mut();
                    if t.find.is_none() {
                        t.find = Some(String::new());
                    }
                    t.find_focus = true;
                }
            }
            Cmd::ToggleFavBar => {
                self.s.fav_bar = !self.s.fav_bar;
                self.mark_settings_dirty();
            }
            Cmd::AddFavorite(p) => crate::ui::favbar::add(self, vec![p]),
            Cmd::AddFavorites(ps) => crate::ui::favbar::add(self, ps),
            Cmd::RemoveFavorite(i) => {
                if i < self.s.favorites.len() {
                    self.s.favorites.remove(i);
                    self.mark_settings_dirty();
                }
            }
            Cmd::ImportExplorerPins => {
                self.toast(t("Importing pinned items…"));
                std::thread::Builder::new()
                    .name("import-pins".into())
                    .spawn(|| crate::events::emit(AppEvent::ExplorerPins(crate::platform::explorer_pinned_items())))
                    .ok();
            }
            Cmd::Compress { paths, quick } => {
                let paths: Vec<PathBuf> = paths.into_iter().filter(|p| crate::archive::split_virtual(p).is_none()).collect();
                if paths.is_empty() {
                    return;
                }
                match quick {
                    Some(format) => {
                        let mut ui = crate::ui::compressdlg::CompressUi::new(self, paths);
                        ui.format = format;
                        let mut job = ui.job();
                        job.dest = crate::compress::default_dest(&job.srcs, &ui.dir, format);
                        ops::start(Op::Compress(job));
                    }
                    None => {
                        self.compress_ui = Some(crate::ui::compressdlg::CompressUi::new(self, paths));
                        self.dialog = Some(Dialog::Compress);
                    }
                }
            }
            Cmd::ExtractAll(archive) => {
                let dest = crate::archive::default_extract_dir(&archive);
                ops::start(Op::Extract { archive, dest });
            }
        }
    }

    fn import_explorer_pins(&mut self, res: Result<(Vec<PathBuf>, Vec<PathBuf>), String>) {
        let (folders, files) = match res {
            Ok(v) => v,
            Err(e) => {
                self.error(t("Import pinned items from Windows Explorer"), e);
                return;
            }
        };
        let mut n_folders = 0;
        for f in folders {
            if !self.pins.iter().any(|x| util::paths_equal(x, &f)) {
                self.pins.push(f.clone());
                self.record_pin_change(f, true);
                n_folders += 1;
            }
        }
        if n_folders > 0 {
            self.save_pins();
        }
        let before = self.s.favorites.len();
        let new_files: Vec<PathBuf> = files
            .into_iter()
            .filter(|f| !self.s.favorites.iter().any(|x| util::paths_equal(&x.path, f)))
            .collect();
        if !new_files.is_empty() {
            crate::ui::favbar::add(self, new_files);
        }
        let n_files = self.s.favorites.len() - before;
        self.toasts.clear();
        if n_folders + n_files == 0 {
            self.toast(t("No new pinned items to import"));
        } else {
            self.toast(format!(
                "{} : {} {}, {} {}",
                t("Imported"),
                n_folders,
                t("folders into Quick access"),
                n_files,
                t("files into favorites")
            ));
        }
    }

    pub fn request_tree(&mut self, p: &Path) {
        if !self.tree.children.contains_key(p) && self.tree.requested.insert(p.to_path_buf()) {
            listing::request_tree_children(p.to_path_buf());
        }
    }

    fn record_pin_change(&mut self, path: PathBuf, pinned: bool) {
        if self.pins_loaded {
            return;
        }
        if let Some((_, current)) = self.pending_pin_changes
            .iter_mut()
            .find(|(existing, _)| util::paths_equal(existing, &path))
        {
            *current = pinned;
        } else {
            self.pending_pin_changes.push((path, pinned));
        }
    }

    fn save_pins(&mut self) {
        db::send(db::DbCmd::SetPins(
            self.pins.iter().map(|p| p.to_string_lossy().into_owned()).collect(),
        ));
    }

    fn paste_into(&mut self, dir: PathBuf) {
        // Prefer MyExplorer's cached selection only while it still represents
        // the current OS clipboard. This prevents Ctrl+V from pasting stale
        // paths after the user copied something in another application.
        let current_sequence = crate::platform::clipboard_sequence_number();
        let local_clip = self.clip.as_ref().filter(|clip| {
            clip.paths.iter().any(|path| crate::archive::split_virtual(path).is_some())
                || clipboard_sequence_matches(clip.sequence, current_sequence)
        });
        let internal_virtual = local_clip
            .is_some_and(|c| c.paths.iter().any(|p| crate::archive::split_virtual(p).is_some()));
        let system = if internal_virtual { None } else { crate::platform::get_clipboard_files() };
        let (paths, cut) = if let Some(clip) = local_clip {
            (clip.paths.clone(), clip.cut)
        } else {
            match system {
                Some((paths, cut)) if !paths.is_empty() => (paths, cut),
                _ => {
                    crate::startup::log(format!(
                        "file paste has no usable CF_HDROP source (local_clip={}, os_clipboard_files={})",
                        self.clip.is_some(), crate::platform::clipboard_has_files()
                    ));
                    self.toast(t("No accessible files are available on the clipboard"));
                    return;
                }
            }
        };
        crate::startup::log(format!(
            "file paste accepted: paths={}, cut={}, target={}", paths.len(), cut, dir.display()
        ));
        if cut {
            ops::start(Op::Move { srcs: paths, dest: dir });
            self.clip = None;
            crate::platform::set_clipboard_files(&[], false);
        } else {
            ops::start(Op::Copy { srcs: paths, dest: dir });
        }
    }

    pub fn commit_rename(&mut self) {
        let Some(r) = self.tab_mut().rename.take() else { return };
        let old_name = util::file_name_of(&r.path);
        if r.text.trim().is_empty() || r.text == old_name {
            return;
        }
        match ops::rename(&r.path, &r.text) {
            Ok(newp) => {
                if let Some(e) = FileEntry::from_path(&newp) {
                    let t = self.tab_mut();
                    if let Some(slot) = t.entries.get_mut(r.idx as usize) {
                        *slot = e;
                    }
                    t.view_dirty = true;
                    t.select_only(r.idx);
                    t.scroll_to_focus = true;
                }
            }
            Err(e) => self.error(t("Rename"), e),
        }
    }

    fn make_props(&self, paths: Vec<PathBuf>, entry: Option<FileEntry>) -> Dialog {
        let id = NEXT_PROPS.fetch_add(1, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        let dims = entry
            .as_ref()
            .filter(|e| crate::model::FileKind::from_ext(&e.ext) == crate::model::FileKind::Image)
            .and_then(|e| crate::imaging::dimensions(&e.path));
        let in_trash = entry.as_ref().is_some_and(|e| {
            e.is_virtual() || e.extra.as_ref().is_some_and(|x| x.trash_id.is_some())
        });
        if !in_trash {
            let ps = paths.clone();
            let c = cancel.clone();
            std::thread::spawn(move || {
                let (size, files, dirs) = crate::fs::walk::measure(&ps, &c, |size, files, dirs| {
                    crate::events::emit(AppEvent::FolderStats {
                        id,
                        size,
                        files,
                        dirs,
                        done: false,
                    });
                });
                crate::events::emit(AppEvent::FolderStats {
                    id,
                    size,
                    files,
                    dirs,
                    done: true,
                });
            });
        }
        Dialog::Properties(PropsState {
            id,
            paths,
            size: entry.as_ref().map_or(0, |e| e.size),
            entry,
            files: 0,
            dirs: 0,
            done: in_trash,
            cancel,
            dims,
        })
    }

    fn start_disk_analysis(&mut self, root: PathBuf) {
        let id = NEXT_DISK_SCAN.fetch_add(1, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.dialog = Some(Dialog::DiskAnalyzer(DiskAnalyzerState {
            id,
            root: root.clone(),
            progress: crate::disk_analyzer::DiskProgress::default(),
            result: None,
            error: None,
            cancel: cancel.clone(),
        }));
        std::thread::spawn(move || {
            let result = crate::disk_analyzer::analyze(&root, &cancel, |progress| {
                crate::events::emit(AppEvent::DiskScanProgress { id, progress });
            });
            crate::events::emit(AppEvent::DiskScanDone { id, result });
        });
    }

    pub fn reply_conflict(&mut self, choice: ConflictChoice) {
        if let Some(c) = self.conflict.take() {
            let _ = c.req.reply.send((choice, c.apply_all));
        }
    }

    // -----------------------------------------------------------------------
    // File drag source

    /// Promote a pressed file row to a persistent in-app drag once it moves
    /// beyond four points. This is independent of egui's transient
    /// `Response::drag_started_by` event, which may be missed when a pointer
    /// leaves an undecorated native viewport.
    pub fn advance_file_drag(&mut self, ctx: &egui::Context) {
        let released = ctx.input(|i| i.pointer.button_released(egui::PointerButton::Primary));
        if released {
            let dest = self.drop_hover_target.take();
            let candidate = self.drag_candidate.take();
            let payload = egui::DragAndDrop::take_payload::<DragPayload>(ctx)
                .map(|payload| payload.as_ref().clone())
                .or_else(|| {
                    let candidate = candidate?;
                    let pointer = ctx.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()));
                    let distance = crate::platform::cursor_distance_from_client(
                        candidate.start,
                        ctx.pixels_per_point(),
                    )
                    .or_else(|| pointer.map(|pos| pos.distance(candidate.start)))
                    .unwrap_or(0.0);
                    (distance > 4.0).then_some(candidate.payload)
                });
            if let (Some(dest), Some(payload)) = (dest, payload) {
                let modifiers = ctx.input(|i| i.modifiers);
                let copy = crate::ui::content::should_copy_on_drop(&payload.paths, &dest, modifiers);
                self.cmds.push(Cmd::Drop { paths: payload.paths, dest, copy });
            }
            self.drag_out_pending = None;
        }
        let Some(candidate) = self.drag_candidate.as_ref() else { return };
        let (egui_down, pointer, escape) = ctx.input(|i| (
            i.pointer.button_down(egui::PointerButton::Primary),
            i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()),
            i.key_pressed(Key::Escape),
        ));
        // Windows may stop delivering egui pointer-button state after the
        // pointer crosses the undecorated HWND. Keep the native key state as
        // the source of truth for external drag promotion, with egui as the
        // non-Windows/in-window fallback.
        let down = egui_down || (crate::platform::has_native_drag() && crate::platform::primary_button_down());
        if !down || escape {
            self.drag_candidate = None;
            return;
        }
        let distance = crate::platform::cursor_distance_from_client(candidate.start, ctx.pixels_per_point())
            .or_else(|| pointer.map(|pos| pos.distance(candidate.start)))
            .unwrap_or(0.0);
        if distance <= 4.0 {
            return;
        }
        let candidate = self.drag_candidate.take().expect("drag candidate was just checked");
        if candidate.select_source_on_start {
            if let Some(ti) = self.tabs.iter().position(|tab| tab.id == candidate.tab_id) {
                self.tabs[ti].select_only(candidate.source_index);
                self.active = ti;
                self.update_preview();
            }
        }
        self.drag_out_pending = Some(candidate.payload.clone());
        egui::DragAndDrop::set_payload(ctx, candidate.payload);
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        ctx.request_repaint();
    }


    // -----------------------------------------------------------------------
    // Keyboard

    pub fn handle_keys(&mut self, ctx: &egui::Context) {
        // A rename editor owns clipboard shortcuts for its entire lifetime.
        // The app-level file commands must not win a frame where the popup or
        // a right-click temporarily moves focus away from the TextEdit widget.
        let rename_active = self.tabs.get(self.active).is_some_and(|tab| tab.rename.is_some());
        let text_focus = self.text_input_focused || rename_active || ctx.egui_wants_keyboard_input();
        let modal = self.dialog.is_some() || self.conflict.is_some();
        let sc = |m: Modifiers, k: Key| KeyboardShortcut::new(m, k);
        let consume = |s: KeyboardShortcut| {
            ctx.input_mut(|i| {
                let mut hit = false;
                i.events.retain(|e| {
                    let is = match e {
                        egui::Event::Key { key, modifiers, pressed: true, .. } => {
                            *key == s.logical_key && shortcut_matches(*modifiers, s.modifiers)
                        }
                        egui::Event::Copy => {
                            s.logical_key == Key::C
                                && s.modifiers == Modifiers::COMMAND
                        }
                        egui::Event::Cut => {
                            s.logical_key == Key::X
                                && s.modifiers == Modifiers::COMMAND
                        }
                        egui::Event::Paste(_) => {
                            s.logical_key == Key::V
                                && s.modifiers == Modifiers::COMMAND
                        }
                        _ => false,
                    };
                    hit |= is;
                    !is
                });
                hit
            })
        };
        let none = Modifiers::NONE;
        let ctrl = Modifiers::COMMAND;
        let shift = Modifiers::SHIFT;
        let alt = Modifiers::ALT;
        let ctrl_shift = Modifiers::COMMAND | Modifiers::SHIFT;

        // The custom caption removes WS_SYSMENU to prevent native caption
        // buttons from reappearing during layered-window transitions. Preserve
        // the expected close shortcut in the application's own event path.
        if consume(sc(alt, Key::F4)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if modal {
            return;
        }
        // F11 toggles a borderless work-area maximize rather than native
        // monitor fullscreen. This preserves the Windows taskbar and reuses
        // the same window/effect lifecycle as the custom maximize button.
        if consume(sc(none, Key::F11)) {
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            ctx.request_repaint();
            return;
        }
        if consume(sc(ctrl, Key::K)) || consume(sc(ctrl, Key::P)) || consume(sc(ctrl, Key::E)) {
            if self.palette.is_some() {
                self.palette = None;
            } else {
                crate::ui::palette::open(self, "");
            }
            return;
        }
        if consume(sc(ctrl_shift, Key::P)) {
            crate::ui::palette::open(self, ">");
            return;
        }
        if self.palette.is_some() {
            return;
        }
        let (b1, b2) = ctx.input(|i| {
            (
                i.pointer.button_pressed(egui::PointerButton::Extra1),
                i.pointer.button_pressed(egui::PointerButton::Extra2),
            )
        });
        if b1 {
            self.cmds.push(Cmd::Back);
        }
        if b2 {
            self.cmds.push(Cmd::Forward);
        }

        if consume(sc(ctrl, Key::T)) {
            self.cmds.push(Cmd::NewTab(None));
        }
        if consume(sc(ctrl, Key::W)) || consume(sc(ctrl, Key::F4)) {
            self.cmds.push(Cmd::CloseTab(self.active));
        }
        if consume(sc(ctrl, Key::N)) {
            self.cmds.push(Cmd::NewWindow(self.tab().loc.path().map(Path::to_path_buf)));
        }
        if consume(sc(ctrl_shift, Key::N)) {
            self.cmds.push(Cmd::NewFolder);
        }
        if consume(sc(ctrl, Key::Tab)) && !self.tabs.is_empty() {
            self.cmds.push(Cmd::SelectTab((self.active + 1) % self.tabs.len()));
        }
        if consume(sc(ctrl_shift, Key::Tab)) && !self.tabs.is_empty() {
            self.cmds.push(Cmd::SelectTab((self.active + self.tabs.len() - 1) % self.tabs.len()));
        }
        if consume(sc(alt, Key::ArrowLeft)) {
            self.cmds.push(Cmd::Back);
        }
        if consume(sc(alt, Key::ArrowRight)) {
            self.cmds.push(Cmd::Forward);
        }
        if consume(sc(alt, Key::ArrowUp)) {
            self.cmds.push(Cmd::Up);
        }
        if consume(sc(none, Key::F5)) || consume(sc(ctrl, Key::R)) {
            self.cmds.push(Cmd::Refresh);
        }
        if consume(sc(ctrl, Key::L)) || consume(sc(alt, Key::D)) || consume(sc(none, Key::F4)) {
            let t = self.tab_mut();
            t.address_edit = Some(
                t.loc
                    .path()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| t.loc.title()),
            );
            t.address_focus_pending = true;
        }
        if consume(sc(ctrl, Key::F)) || consume(sc(none, Key::F3)) {
            self.cmds.push(Cmd::Find);
        }
        if consume(sc(alt, Key::P)) {
            self.cmds.push(Cmd::TogglePreview);
        }
        if consume(sc(Modifiers::ALT | Modifiers::SHIFT, Key::P)) {
            self.cmds.push(Cmd::ToggleDetails);
        }
        for (k, n) in [
            (Key::Num1, 0),
            (Key::Num2, 1),
            (Key::Num3, 2),
            (Key::Num4, 3),
            (Key::Num5, 4),
            (Key::Num6, 5),
            (Key::Num7, 6),
            (Key::Num8, 7),
        ] {
            if consume(sc(ctrl_shift, k)) {
                self.cmds.push(Cmd::SetView(ViewMode::ALL[n]));
            }
        }
        if consume(sc(alt, Key::Enter)) {
            self.cmds.push(Cmd::Properties(self.tab().selected_paths()));
        }
        if consume(sc(ctrl_shift, Key::C)) {
            self.cmds.push(Cmd::CopyPath);
        }

        // Preserve normal text editing in the address/find fields.  Clicking
        // a file row explicitly surrenders focus (see content.rs), so file
        // shortcuts are routed to the explorer instead of a stale TextEdit.
        if text_focus {
            return;
        }
        if consume(sc(none, Key::Backspace)) {
            self.cmds.push(Cmd::Back);
        }
        if consume(sc(ctrl, Key::A)) {
            self.cmds.push(Cmd::SelectAll);
        }
        if consume(sc(ctrl, Key::C)) {
            self.cmds.push(Cmd::Copy);
        }
        let can_cut = !matches!(self.tab().loc, Location::ThisPc | Location::RecycleBin | Location::Archive { .. });
        let can_delete = !matches!(self.tab().loc, Location::ThisPc | Location::Archive { .. });
        if can_cut && consume(sc(ctrl, Key::X)) {
            self.cmds.push(Cmd::Cut);
        }
        if consume(sc(ctrl, Key::V)) {
            crate::startup::log("Ctrl+V: logical shortcut consumed by App::handle_keys");
            self.cmds.push(Cmd::Paste);
        }
        if consume(sc(ctrl, Key::Z)) {
            self.cmds.push(Cmd::Undo);
        }
        if can_delete && consume(sc(shift, Key::Delete)) {
            self.cmds.push(Cmd::Delete { permanent: true });
        }
        if can_delete && (consume(sc(none, Key::Delete)) || consume(sc(ctrl, Key::D))) {
            self.cmds.push(Cmd::Delete { permanent: false });
        }
        if consume(sc(shift, Key::F10)) && crate::platform::has_native_context_menu() {
            self.cmds.push(Cmd::NativeMenu(self.tab().selected_paths()));
        }
        if consume(sc(none, Key::F2)) {
            self.cmds.push(Cmd::Rename);
        }
        if consume(sc(none, Key::Escape)) {
            self.drag_candidate = None;
            self.drag_out_pending = None;
            egui::DragAndDrop::clear_payload(ctx);
            self.tab_mut().clear_selection();
        }
        if consume(sc(none, Key::Enter)) {
            self.cmds.push(Cmd::OpenSelected { new_tab: false });
        }
        if consume(sc(ctrl, Key::Enter)) {
            self.cmds.push(Cmd::OpenSelected { new_tab: true });
        }

        let mods = ctx.input(|i| i.modifiers);
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
        let t = &mut self.tabs[self.active];
        let n = t.view.len();
        if n == 0 {
            return;
        }
        let lay = t.layout;
        let cols = lay.cols.max(1);
        let page = lay.rows_per_page.max(1);
        let cur = t.focus_pos();
        let mut target: Option<usize> = None;
        let (step_lr, step_ud) = if lay.column_major { (page, 1) } else { (1, cols) };
        let grid = lay.column_major || cols > 1;
        if pressed(Key::ArrowDown) {
            target = Some(cur.map_or(0, |c| (c + step_ud).min(n - 1)));
        }
        if pressed(Key::ArrowUp) {
            target = Some(cur.map_or(0, |c| c.saturating_sub(step_ud)));
        }
        if grid && pressed(Key::ArrowRight) {
            target = Some(cur.map_or(0, |c| (c + step_lr).min(n - 1)));
        }
        if grid && pressed(Key::ArrowLeft) {
            target = Some(cur.map_or(0, |c| c.saturating_sub(step_lr)));
        }
        if pressed(Key::Home) {
            target = Some(0);
        }
        if pressed(Key::End) {
            target = Some(n - 1);
        }
        if pressed(Key::PageDown) {
            let step = if lay.column_major { page } else { page * cols };
            target = Some(cur.map_or(0, |c| (c + step).min(n - 1)));
        }
        if pressed(Key::PageUp) {
            let step = if lay.column_major { page } else { page * cols };
            target = Some(cur.map_or(0, |c| c.saturating_sub(step)));
        }
        if let Some(to) = target {
            self.kb_focus_visible = true;
            t.move_focus_to(to, mods.shift, mods.command);
            t.rename = None;
        }
        if mods.command && pressed(Key::Space) {
            if let Some(f) = t.focus {
                t.toggle(f);
            }
        }
        let chord = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { modifiers, .. } if modifiers.alt || modifiers.command)
            })
        });
        if !mods.command && !mods.alt && !chord {
            let typed: Vec<char> = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Text(s) => Some(s.chars().collect::<Vec<_>>()),
                        _ => None,
                    })
                    .flatten()
                    .collect()
            });
            let browsing = !matches!(t.loc, Location::Home | Location::ThisPc);
            if !self.s.typing_selects && browsing {
                let text: String = typed.iter().filter(|c| !c.is_control()).collect();
                if !text.trim().is_empty() || (!text.is_empty() && t.find.is_some()) {
                    let mut f = t.find.take().unwrap_or_default();
                    f.push_str(&text);
                    t.find = Some(f);
                    t.find_focus = true;
                    t.find_caret_end = true;
                    t.view_dirty = true;
                    t.clear_selection();
                    t.reset_scroll = true;
                }
                return;
            }
            for ch in typed {
                if !ch.is_control() && !(ch == ' ' && t.typeahead.is_empty()) {
                    t.type_ahead(ch);
                    self.kb_focus_visible = true;
                }
            }
        }
    }
}

fn apply_select_after_load(t: &mut Tab) {
    if !t.select_after_load.is_empty() {
        let want = t.select_after_load.clone();
        t.select_paths(&want);
        if !t.loading {
            t.select_after_load.clear();
        }
    }
}

fn search_scope(root: &Location) -> PathBuf {
    match root {
        Location::Folder(p) => p.clone(),
        Location::Gallery => crate::fs::known::pictures_dir(),
        _ => crate::fs::known::home(),
    }
}

fn list_trash(tab: u64, req: u64) {
    std::thread::Builder::new()
        .name("trash-list".into())
        .spawn(move || {
            crate::platform::init_com_for_thread();
            match trash::os_limited::list() {
                Ok(mut items) => {
                    items.sort_by_key(|i| std::cmp::Reverse(i.time_deleted));
                    let entries = items
                        .iter()
                        .map(|it| {
                            let name = it.name.to_string_lossy().into_owned();
                            let meta = trash::os_limited::metadata(it).ok();
                            let (is_dir, size) = match meta.map(|m| m.size) {
                                Some(trash::TrashItemSize::Entries(_)) => (true, 0),
                                Some(trash::TrashItemSize::Bytes(b)) => (false, b),
                                None => (false, 0),
                            };
                            FileEntry {
                                ext: if is_dir { String::new() } else { util::ext_of(&name) }.into_boxed_str(),
                                path: it.original_path(),
                                name: name.into_boxed_str(),
                                is_dir,
                                size,
                                modified: it.time_deleted,
                                created: it.time_deleted,
                                attrs: 0,
                                extra: Some(Box::new(EntryExtra {
                                    location: it.original_parent.to_string_lossy().into_owned(),
                                    deleted: it.time_deleted,
                                    trash_id: Some(it.id.clone()),
                                    trash_parent: Some(it.original_parent.clone()),
                                })),
                            }
                        })
                        .collect();
                    crate::events::emit(AppEvent::TrashListed {
                        tab,
                        req,
                        entries,
                        items,
                        error: None,
                    });
                }
                Err(e) => crate::events::emit(AppEvent::TrashListed {
                    tab,
                    req,
                    entries: Vec::new(),
                    items: Vec::new(),
                    error: Some(e.to_string()),
                }),
            }
        })
        .ok();
}

#[cfg(test)]
mod shortcut_matching_tests {
    use super::shortcut_matches;
    use egui::Modifiers;

    #[test]
    fn control_modifier_matches_command_shortcuts() {
        let control_only = Modifiers { ctrl: true, command: false, ..Modifiers::default() };
        assert!(shortcut_matches(control_only, Modifiers::COMMAND));
    }

    #[test]
    fn unmodified_key_does_not_match_command_shortcut() {
        assert!(!shortcut_matches(Modifiers::NONE, Modifiers::COMMAND));
    }

    #[test]
    fn shift_is_preserved_for_shortcut_matching() {
        let control_shift = Modifiers { ctrl: true, shift: true, ..Modifiers::default() };
        assert!(shortcut_matches(control_shift, Modifiers::COMMAND | Modifiers::SHIFT));
        assert!(!shortcut_matches(control_shift, Modifiers::COMMAND));
    }
}

#[cfg(test)]
mod clipboard_sequence_tests {
    use super::clipboard_sequence_matches;

    #[test]
    fn local_clipboard_is_used_while_os_clipboard_sequence_is_unchanged() {
        assert!(clipboard_sequence_matches(Some(12), Some(12)));
    }

    #[test]
    fn external_clipboard_replacement_invalidates_cached_file_paths() {
        assert!(!clipboard_sequence_matches(Some(12), Some(13)));
        assert!(!clipboard_sequence_matches(Some(12), None));
    }

    #[test]
    fn platforms_without_a_sequence_number_keep_the_in_process_clipboard() {
        assert!(clipboard_sequence_matches(None, None));
    }
}

#[cfg(test)]
mod pin_merge_tests {
    use super::merge_pin_changes;
    use std::path::PathBuf;

    #[test]
    fn startup_pins_preserve_imports_and_user_unpins() {
        let changes = vec![
            (PathBuf::from(r"C:\Imported"), true),
            (PathBuf::from(r"C:\Removed"), false),
        ];
        let merged = merge_pin_changes(
            vec![PathBuf::from(r"C:\Existing"), PathBuf::from(r"C:\Removed")],
            &changes,
        );
        assert_eq!(
            merged,
            vec![PathBuf::from(r"C:\Existing"), PathBuf::from(r"C:\Imported")]
        );
    }

    #[test]
    fn pin_merge_deduplicates_paths_case_insensitively() {
        let changes = vec![(PathBuf::from(r"c:\existing"), true)];
        let merged = merge_pin_changes(vec![PathBuf::from(r"C:\Existing")], &changes);
        assert_eq!(merged, vec![PathBuf::from(r"C:\Existing")]);
    }
}
