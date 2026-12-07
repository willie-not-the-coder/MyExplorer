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
use crate::settings::{MaterialMode, Settings, ThemePref};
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

pub enum Dialog {
    ConfirmDelete { paths: Vec<PathBuf>, permanent: bool },
    ConfirmPurge { all: bool },
    Error { title: String, message: String },
    Properties(PropsState),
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
    NativeMenu(Vec<PathBuf>),
    SendBluetooth(Vec<PathBuf>),
    CreateDesktopShortcuts(Vec<PathBuf>),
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
    pub pins: Vec<PathBuf>,
    pub recent: Vec<db::RecentItem>,
    pub clip: Option<Clip>,
    pub tree: NavTree,
    pub cmds: Vec<Cmd>,
    pub dialog: Option<Dialog>,
    pub conflict: Option<ConflictUi>,
    pub toasts: Vec<(String, Instant)>,
    pub preview: PreviewState,
    dirty_dirs: HashMap<PathBuf, Instant>,
    settings_dirty: Option<Instant>,
    pub kb_focus_visible: bool,
    pub focus_search: bool,
    pub clipboard_has_files: bool,
    last_clip_poll: Instant,
    theme_key: Option<(bool, [u8; 3], MaterialMode, crate::settings::CornerStyle)>,
    pub thumb_count: i64,
    pub started: Instant,
    pub first_frame_done: bool,
    pub drop_hover_target: Option<PathBuf>,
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
}

static NEXT_REQ: AtomicU64 = AtomicU64::new(1);
fn next_req() -> u64 {
    NEXT_REQ.fetch_add(1, Ordering::Relaxed)
}

static NEXT_PROPS: AtomicU64 = AtomicU64::new(1);

impl App {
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
            pins,
            recent: Vec::new(),
            clip: None,
            tree: NavTree::default(),
            cmds: Vec::new(),
            dialog: None,
            conflict: None,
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
            palette: None,
            options_snapshot: None,
            options_tab: crate::settings::OptCat::General,
            appearance_tab: 0,
            restarting: false,
            compress_ui: None,
            fonts_dirty: false,
        };
        app.apply_theme(ctx);
        crate::startup::log("App::new: base application state and theme initialized");

        let startup_path = start.map(|p| util::expand_user_path(&p.to_string_lossy()));
        let mut locs: Vec<Location> = Vec::new();
        if startup_path.is_none() && app.s.restore_tabs {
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
        crate::updater::cleanup();
        if let (Some((reg, crate::platform::DefaultScope::User)), Ok(exe)) =
            (crate::platform::default_file_manager(), std::env::current_exe())
        {
            if !util::paths_equal(&reg, &exe) {
                let _ = crate::platform::set_default_file_manager_in(&exe, crate::platform::DefaultScope::User);
            }
        }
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
            || s.material != old.material || s.corner_style != old.corner_style {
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
            ThemePref::Default => ctx
                .system_theme()
                .map(|t| t == egui::Theme::Dark)
                .unwrap_or(false),
        }
    }

    pub fn apply_theme(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.fonts_dirty) {
            crate::ui::fonts::reinstall(ctx, self.s.font_family);
        }
        let dark = self.is_dark(ctx);
        let seed = theme::seed_color(self.s.accent);
        if self.theme_key == Some((dark, seed, self.s.material, self.s.corner_style)) {
            return;
        }
        self.theme_key = Some((dark, seed, self.s.material, self.s.corner_style));
        self.pal = theme::palette(seed, dark);
        match self.s.material {
            MaterialMode::Solid => {
                let opaque = |c: egui::Color32| egui::Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 255);
                self.pal.bg = opaque(self.pal.bg);
                self.pal.card = opaque(self.pal.card);
                self.pal.surface = opaque(self.pal.surface);
                self.pal.surface_lowest = opaque(self.pal.surface_lowest);
                self.pal.surface_low = opaque(self.pal.surface_low);
                self.pal.surface_container = opaque(self.pal.surface_container);
                self.pal.surface_high = opaque(self.pal.surface_high);
                self.pal.surface_highest = opaque(self.pal.surface_highest);
                self.pal.primary_container = opaque(self.pal.primary_container);
                self.pal.secondary_container = opaque(self.pal.secondary_container);
                self.pal.outline_variant = opaque(self.pal.outline_variant);
            }
            MaterialMode::Glass | MaterialMode::Acrylic => {
                let alpha = match self.s.material {
                    MaterialMode::Glass => 208,
                    MaterialMode::Acrylic => 178,
                    MaterialMode::Solid => 255,
                };
                let tint = |c: egui::Color32| egui::Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha);
                self.pal.bg = tint(self.pal.bg);
                self.pal.card = tint(self.pal.card);
                self.pal.surface = tint(self.pal.surface);
                self.pal.surface_lowest = tint(self.pal.surface_lowest);
                self.pal.surface_low = tint(self.pal.surface_low);
                self.pal.surface_container = tint(self.pal.surface_container);
                self.pal.surface_high = tint(self.pal.surface_high);
                self.pal.surface_highest = tint(self.pal.surface_highest);
                self.pal.primary_container = tint(self.pal.primary_container);
                self.pal.secondary_container = tint(self.pal.secondary_container);
                self.pal.outline_variant = tint(self.pal.outline_variant);
            }
        }
        theme::apply(ctx, &self.pal, self.s.corner_style);
        ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
        theme::apply(ctx, &self.pal, self.s.corner_style);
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

    pub fn open_file(&mut self, path: &Path) {
        match crate::platform::open_path(path) {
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
        let events = crate::events::drain(2000);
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
                AppEvent::ExplorerPins(res) => self.import_explorer_pins(res),
                AppEvent::Quick { req, entries } => crate::ui::palette::on_results(self, req, entries),
                AppEvent::Fonts(list) => crate::ui::fonts::add_fallbacks(ctx, list),
                AppEvent::DbStartupData { pins, recent, thumb_count, jobs } => {
                    self.pins = pins.into_iter().map(PathBuf::from).collect();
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
                if let Some((archive, inner)) = crate::archive::split_virtual(&p) {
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
                if !in_archive {
                    crate::platform::set_clipboard_files(&paths, cut);
                }
                self.clip = Some(Clip { paths, cut });
            }
            Cmd::Paste => {
                if let Some(dir) = self.tab().loc.target_dir().map(Path::to_path_buf) {
                    self.paste_into(dir);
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
            Cmd::NativeMenu(paths) => {
                if !paths.is_empty() {
                    if let Err(e) = crate::platform::show_native_context_menu(&paths) {
                        self.error(t("Error"), e);
                    }
                    self.dirty_dirs.extend(
                        self.tab().loc.path().map(|p| (p.to_path_buf(), Instant::now())),
                    );
                }
            }
            Cmd::Pin(p) => {
                if !self.pins.iter().any(|x| util::paths_equal(x, &p)) {
                    self.pins.push(p);
                    self.save_pins();
                }
            }
            Cmd::Unpin(p) => {
                self.pins.retain(|x| !util::paths_equal(x, &p));
                self.save_pins();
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
                match crate::platform::send_to_bluetooth(&paths) {
                    Ok(()) => self.toast(t("Bluetooth File Transfer opened")),
                    Err(e) => self.error(t("Send to Bluetooth"), e),
                }
            }
            Cmd::CreateDesktopShortcuts(paths) => {
                match crate::platform::create_desktop_shortcuts(&paths) {
                    Ok(count) => self.toast(&format!("{} {}", count, t("Desktop shortcuts created"))),
                    Err(e) => self.error(t("Create desktop shortcut"), e),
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
                self.pins.push(f);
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

    fn save_pins(&mut self) {
        db::send(db::DbCmd::SetPins(
            self.pins.iter().map(|p| p.to_string_lossy().into_owned()).collect(),
        ));
    }

    fn paste_into(&mut self, dir: PathBuf) {
        let internal_virtual = self
            .clip
            .as_ref()
            .is_some_and(|c| c.paths.iter().any(|p| crate::archive::split_virtual(p).is_some()));
        let system = if internal_virtual { None } else { crate::platform::get_clipboard_files() };
        let (paths, cut) = match system {
            Some((p, cut)) if !p.is_empty() => (p, cut),
            _ => match &self.clip {
                Some(c) => (c.paths.clone(), c.cut),
                None => return,
            },
        };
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

    pub fn reply_conflict(&mut self, choice: ConflictChoice) {
        if let Some(c) = self.conflict.take() {
            let _ = c.req.reply.send((choice, c.apply_all));
        }
    }

    // -----------------------------------------------------------------------
    // Keyboard

    pub fn handle_keys(&mut self, ctx: &egui::Context) {
        let text_focus = ctx.egui_wants_keyboard_input();
        let modal = self.dialog.is_some() || self.conflict.is_some();
        let sc = |m: Modifiers, k: Key| KeyboardShortcut::new(m, k);
        let consume = |s: KeyboardShortcut| {
            ctx.input_mut(|i| {
                let mut hit = false;
                i.events.retain(|e| {
                    let is = matches!(e, egui::Event::Key { key, modifiers, pressed: true, .. }
                        if *key == s.logical_key
                            && modifiers.alt == s.modifiers.alt
                            && modifiers.shift == s.modifiers.shift
                            && modifiers.command == s.modifiers.command);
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

        if modal {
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

        if text_focus {
            return;
        }
        let browsing = !matches!(self.tab().loc, Location::Home | Location::ThisPc);
        if consume(sc(none, Key::Backspace)) {
            self.cmds.push(Cmd::Back);
        }
        if !browsing {
            return;
        }
        if consume(sc(ctrl, Key::A)) {
            self.cmds.push(Cmd::SelectAll);
        }
        if consume(sc(ctrl, Key::C)) {
            self.cmds.push(Cmd::Copy);
        }
        if consume(sc(ctrl, Key::X)) {
            self.cmds.push(Cmd::Cut);
        }
        if consume(sc(ctrl, Key::V)) {
            self.cmds.push(Cmd::Paste);
        }
        if consume(sc(ctrl, Key::Z)) {
            self.cmds.push(Cmd::Undo);
        }
        if consume(sc(shift, Key::Delete)) {
            self.cmds.push(Cmd::Delete { permanent: true });
        }
        if consume(sc(none, Key::Delete)) || consume(sc(ctrl, Key::D)) {
            self.cmds.push(Cmd::Delete { permanent: false });
        }
        if consume(sc(shift, Key::F10)) && crate::platform::has_native_context_menu() {
            self.cmds.push(Cmd::NativeMenu(self.tab().selected_paths()));
        }
        if consume(sc(none, Key::F2)) {
            self.cmds.push(Cmd::Rename);
        }
        if consume(sc(none, Key::Escape)) {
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
```[cite: 10]

---

### Full Updated `src/main.rs`

```rust
//! MyExplorer — a fast, modern (Material Design 3) re-implementation of
//! the Windows File Explorer in Rust.
//!
//! Single executable; a SQLite database (`MyExplorer.db`) next to it
//! stores settings, the thumbnail cache, folder listing cache and the search
//! index.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(dead_code)]

mod app;
mod archive;
mod db;
mod events;
mod fs;
mod i18n;
mod imaging;
mod index;
mod model;
mod platform;
mod preview;
mod search;
mod settings;
mod tab;
mod compress;
mod deepsearch;
mod folderthumbs;
mod thumbs;
mod updater;
mod ui;
mod util;
mod startup;

use std::path::PathBuf;
use std::time::Duration;

struct Shell {
    app: app::App,
    last_geometry: Option<([f32; 2], bool)>,
    window_handle_set: bool,
    last_appearance: Option<(settings::MaterialMode, settings::CornerStyle, bool)>,
}

fn persisted_window_size(inner_rect: Option<egui::Rect>, zoom_factor: f32) -> Option<[f32; 2]> {
    // Viewport dimensions follow egui's zoom; the native window builder does not.
    inner_rect.map(|rect| [rect.width() * zoom_factor, rect.height() * zoom_factor])
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let first_frame = !self.app.first_frame_done;
        if first_frame {
            startup::log("first frame: begin");
        }
        #[cfg(windows)]
        if !self.window_handle_set {
            use raw_window_handle::HasWindowHandle;
            if let Ok(h) = _frame.window_handle() {
                if let raw_window_handle::RawWindowHandle::Win32(w) = h.as_raw() {
                    platform::set_main_window(w.hwnd.get());
                    self.window_handle_set = true;
                    startup::log("native window handle initialized");
                }
            }
        }
        let app = &mut self.app;
        app.apply_theme(&ctx);
        #[cfg(windows)]
        {
            let appearance = (app.s.material, app.s.corner_style, app.is_dark(&ctx));
            // DWM/composition mutations are applied once after the first frame
            // and whenever material, corner style, or dark mode changes.
            if self.window_handle_set && app.first_frame_done && self.last_appearance != Some(appearance) {
                startup::log("native window appearance: apply begin");
                ctx.send_viewport_cmd(egui::ViewportCommand::Transparent(
                    appearance.0 != settings::MaterialMode::Solid,
                ));
                platform::apply_window_appearance(appearance.0, appearance.1, appearance.2);
                self.last_appearance = Some(appearance);
                startup::log(format!(
                    "native window appearance: applied {:?}/{:?}/dark={}",
                    appearance.0, appearance.1, appearance.2
                ));
            } else if self.window_handle_set && !app.first_frame_done {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }
        ui::widgets::set_pal(app.pal, app.s.corner_style);
        if (ctx.zoom_factor() - app.s.ui_scale).abs() > 0.001 {
            ctx.set_zoom_factor(app.s.ui_scale);
        }
        app.process_events(&ctx);
        if first_frame { startup::log("first frame: events processed"); }
        thumbs::begin_frame();
        ui::titlebar::resize_handles(&ctx);
        app.handle_keys(&ctx);
        app.run_cmds(&ctx);

        ui::root(app, ui);
        if first_frame { startup::log("first frame: root explorer UI painted"); }
        ui::dialogs::show(app, &ctx);
        ui::palette::show(app, &ctx);
        ui::dialogs::progress(app, &ctx);
        ui::dialogs::toasts(app, &ctx);
        ui::dialogs::drag_ghost(app, &ctx);
        if first_frame { startup::log("first frame: dialogs and overlays painted"); }
        native_drag_out(&ctx);
        app.run_cmds(&ctx);

        // Remember window size / maximized state.
        let zoom_factor = ctx.zoom_factor();
        let (size, maximized) = ctx.input(|i| {
            let vp = i.viewport();
            (
                persisted_window_size(vp.inner_rect, zoom_factor),
                vp.maximized.unwrap_or(false),
            )
        });
        if let Some(size) = size {
            let geo = (size, maximized);
            if self.last_geometry != Some(geo) {
                let mut changed = false;
                if !maximized && app.s.window_size != Some(size) {
                    app.s.window_size = Some(size);
                    changed = true;
                }
                if app.s.maximized != maximized {
                    app.s.maximized = maximized;
                    changed = true;
                }
                if changed {
                    app.mark_settings_dirty();
                }
                self.last_geometry = Some(geo);
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            app.save_settings();
            fs::ops::release_jobs_on_exit();
            db::flush();
        }
        if !app.first_frame_done {
            app.first_frame_done = true;
            startup::log(format!("first frame completed after {:?}", app.started.elapsed()));
            if std::env::var_os("MYEXPLORER_STARTUP_TIMING").is_some() {
                eprintln!("first frame after {:?}", app.started.elapsed());
            }
        }
        // Light periodic refresh while background work is visible.
        if app.tab().loading {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        startup::log("eframe on_exit entered");
        self.app.save_settings();
        fs::ops::release_jobs_on_exit();
        db::flush();
    }

    /// Clipboard shortcuts are delivered as plain key events (so Ctrl+V works
    /// even when the clipboard holds files, not text). Text fields still get
    /// Copy / Cut / Paste: we translate the keys for them here.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // The native drag swallowed the mouse-up: tell egui the button is released.
        if RELEASE_AFTER_DRAG.swap(false, std::sync::atomic::Ordering::Relaxed) {
            let pos = ctx.input(|i| i.pointer.latest_pos()).unwrap_or_default();
            raw.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            });
        }
        if !ctx.egui_wants_keyboard_input() {
            return;
        }
        let events = std::mem::take(&mut raw.events);
        for ev in events {
            match &ev {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.command && !modifiers.alt && !modifiers.shift => match key {
                    egui::Key::C => raw.events.push(egui::Event::Copy),
                    egui::Key::X => raw.events.push(egui::Event::Cut),
                    egui::Key::V => {
                        if let Some(text) = arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok()) {
                            let text = text.replace("\r\n", "\n");
                            if !text.is_empty() {
                                raw.events.push(egui::Event::Paste(text));
                            }
                        }
                    }
                    _ => raw.events.push(ev),
                },
                _ => raw.events.push(ev),
            }
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.app.pal.bg.to_normalized_gamma_f32()
    }
}

/// The window/taskbar icon, drawn procedurally (no asset files needed).
fn app_icon() -> egui::IconData {
    // Use the same multi-resolution artwork embedded into the PE resources by
    // build.rs, so taskbar/window identity matches the file and shortcut icon.
    const PRODUCT_ICO: &[u8] = include_bytes!("../../../res/MyExplorer.ico");
    if let Ok(decoded) = image::load_from_memory_with_format(PRODUCT_ICO, image::ImageFormat::Ico) {
        let rgba = decoded.into_rgba8();
        startup::log(format!("window icon decoded from bundled ICO: {}x{}", rgba.width(), rgba.height()));
        return egui::IconData {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        };
    }
    startup::log("product ICO could not be decoded; using the procedural fallback icon");
    let n = 64usize;
    let mut rgba = vec![0u8; n * n * 4];
    let inside_round = |x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32| -> bool {
        let cx = x.clamp(x0 + r, x1 - r);
        let cy = y.clamp(y0 + r, y1 - r);
        (x - cx).powi(2) + (y - cy).powi(2) <= r * r
    };
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let i = (y * n + x) * 4;
            let mut c: Option<[u8; 4]> = None;
            if inside_round(fx, fy, 2.0, 2.0, 62.0, 62.0, 14.0) {
                c = Some([0x0B, 0x57, 0xD0, 255]);
            }
            // folder back + tab
            if inside_round(fx, fy, 12.0, 16.0, 32.0, 28.0, 3.0) || inside_round(fx, fy, 12.0, 20.0, 52.0, 48.0, 4.0) {
                c = Some([0xD9, 0x9A, 0x00, 255]);
            }
            // folder front
            if inside_round(fx, fy, 12.0, 25.0, 52.0, 48.0, 4.0) {
                c = Some([0xFF, 0xC8, 0x3D, 255]);
            }
            if let Some(c) = c {
                rgba[i..i + 4].copy_from_slice(&c);
            }
        }
    }
    egui::IconData {
        rgba,
        width: n as u32,
        height: n as u32,
    }
}

/// Start location from the command line, accepting Explorer's syntax too:
/// `folder`, `file` (opens its folder and selects it), `/select,file`,
/// `/e,folder`, `/root,folder`, `/n`.
fn start_arg(args: &[std::ffi::OsString]) -> Option<PathBuf> {
    for a in args.iter().skip(1) {
        let s = a.to_string_lossy();
        let s = s.trim().trim_matches('"');
        let lower = s.to_ascii_lowercase();
        if lower == "/select" || lower == "/select," {
            continue; // the next argument is the file to select
        }
        if let Some(rest) = ["/select,", "/e,", "/root,", "/n,"].iter().find_map(|p| lower.starts_with(p).then(|| &s[p.len()..])) {
            let rest = rest.trim().trim_matches('"');
            if !rest.is_empty() {
                return Some(PathBuf::from(rest));
            }
            continue;
        }
        // Bare switches ("/n", "/e"): not paths (no separator after the slash).
        let is_switch = s.starts_with('/') && s.len() <= 8 && !s[1..].contains(['/', '\\']);
        if s.is_empty() || is_switch {
            continue;
        }
        return Some(PathBuf::from(s));
    }
    None
}

#[cfg(windows)]
fn set_windows_app_user_model_id() {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    let app_id: Vec<u16> = "MyExplorer.Desktop".encode_utf16().chain(std::iter::once(0)).collect();
    // AppUserModelID controls taskbar grouping and which installed product icon
    // Windows associates with this process. Keep it identical across portable
    // and installed launches to avoid a blank/generic taskbar tile.
    match unsafe { SetCurrentProcessExplicitAppUserModelID(PCWSTR::from_raw(app_id.as_ptr())) } {
        Ok(()) => startup::log("Windows AppUserModelID set to MyExplorer.Desktop"),
        Err(error) => startup::log(format!("could not set Windows AppUserModelID: {error}")),
    }
}

fn main() -> eframe::Result {
    startup::install_panic_hook();
    #[cfg(windows)]
    set_windows_app_user_model_id();
    startup::log(format!("process start; version={}; args_count={}", env!("CARGO_PKG_VERSION"), std::env::args_os().count()));
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    startup::log(format!("executable={:?}; current_dir={:?}", std::env::current_exe().ok(), std::env::current_dir().ok()));
    // Elevated helper (default file manager for every user): do it and exit.
    let str_args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    if let Some(code) = platform::elevated_entry(&str_args) {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if str_args.iter().any(|a| a == "--set-default") {
        let code = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| platform::set_default_file_manager_in(&exe, platform::DefaultScope::User));
        match code { Ok(()) => std::process::exit(0), Err(e) => { eprintln!("{e}"); std::process::exit(1); } }
    }
    #[cfg(windows)]
    if str_args.iter().any(|a| a == "--restore-default") {
        let machine_registered = platform::default_file_manager()
            .is_some_and(|(_, scope)| scope == platform::DefaultScope::Machine);
        let machine_result = if machine_registered {
            platform::run_elevated("--myexplorer-restore-machine")
        } else { Ok(()) };
        let user_result = platform::restore_windows_explorer_in(platform::DefaultScope::User);
        match (machine_result, user_result) {
            (Ok(()), Ok(())) => std::process::exit(0),
            (a, b) => {
                if let Err(e) = a { eprintln!("Machine-wide restore failed: {e}"); }
                if let Err(e) = b { eprintln!("Per-user restore failed: {e}"); }
                std::process::exit(1);
            }
        }
    }
    // Virtual folders (Control Panel...) sent by the Folder verb: Explorer's job.
    if platform::forward_to_explorer(&args) {
        startup::log("virtual-folder request forwarded to Windows Explorer");
        return Ok(());
    }
    let start: Option<PathBuf> = start_arg(&args);
    startup::log("database initialization started");
    let db_started = std::time::Instant::now();
    match db::init() {
        Ok(()) => startup::log(format!("database initialization completed in {:?}", db_started.elapsed())),
        Err(e) => {
            startup::log(format!("database initialization failed; continuing without persistence: {e}"));
            eprintln!("database unavailable: {e}");
        }
    }
    let settings_started = std::time::Instant::now();
    let s = settings::Settings::load();
    startup::log(format!("settings load completed in {:?}; corner_style={:?}; material={:?}", settings_started.elapsed(), s.corner_style, s.material));
    let size = s.window_size.unwrap_or([1280.0, 780.0]);
    // Solid mode does not need a layered/transparent HWND. Creating a normal
    // opaque window by default avoids the fragile alpha path on some Windows
    // graphics drivers; Glass/Acrylic still opt into transparency.
    let transparent_window = s.material != settings::MaterialMode::Solid;
    startup::log(format!("window creation config: transparent={transparent_window}; material={:?}", s.material));
    let viewport = egui::ViewportBuilder::default()
        .with_title("MyExplorer")
        .with_app_id("MyExplorer.Desktop")
        .with_inner_size(size)
        .with_min_inner_size([680.0, 420.0])
        .with_decorations(false)
        .with_transparent(transparent_window)
        .with_maximized(s.maximized)
        .with_drag_and_drop(true)
        .with_icon(app_icon());
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        persist_window: false,
        ..Default::default()
    };
    startup::log("eframe::run_native starting");
    let result = eframe::run_native(
        "MyExplorer",
        options,
        Box::new(move |cc| {
            startup::log("eframe creation callback entered");
            let app_started = std::time::Instant::now();
            let app = app::App::new(&cc.egui_ctx, start, s);
            startup::log(format!("App::new completed in {:?}", app_started.elapsed()));
            Ok(Box::new(Shell {
                app,
                last_geometry: None,
                window_handle_set: false,
                last_appearance: None,
            }))
        }),
    );
    match &result {
        Ok(()) => startup::log("eframe::run_native returned normally"),
        Err(e) => startup::log(format!("eframe::run_native returned error: {e}")),
    }
    result
}

static RELEASE_AFTER_DRAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// An internal drag (files) that leaves the window becomes a native drag, so
/// files can be dropped on other applications (browser upload, mail, other
/// Explorer windows), like Windows Explorer.
fn native_drag_out(ctx: &egui::Context) {
    if !platform::has_native_drag() {
        return;
    }
    let Some(payload) = egui::DragAndDrop::payload::<app::DragPayload>(ctx) else { return };
    let (down, hover, latest) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.hover_pos(), i.pointer.latest_pos()));
    let inside = ctx.content_rect().shrink(2.0);
    let outside = hover.is_none() || latest.is_some_and(|p| !inside.contains(p));
    if !(down && outside) || payload.paths.is_empty() {
        return;
    }
    let paths = payload.paths.clone();
    egui::DragAndDrop::clear_payload(ctx);
    ctx.stop_dragging();
    platform::start_native_drag(&paths); // modal until dropped / cancelled
    RELEASE_AFTER_DRAG.store(true, std::sync::atomic::Ordering::Relaxed);
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::{persisted_window_size, start_arg};
    use std::path::PathBuf;

    fn args(v: &[&str]) -> Vec<std::ffi::OsString> {
        std::iter::once("app").chain(v.iter().copied()).map(Into::into).collect()
    }

    #[test]
    fn explorer_style_arguments() {
        assert_eq!(start_arg(&args(&[])), None);
        assert_eq!(start_arg(&args(&[r"C:\Users"])), Some(PathBuf::from(r"C:\Users")));
        assert_eq!(start_arg(&args(&[r#""C:\Users\a b""#])), Some(PathBuf::from(r"C:\Users\a b")));
        assert_eq!(start_arg(&args(&[r"/select,C:\d\f.zip"])), Some(PathBuf::from(r"C:\d\f.zip")));
        assert_eq!(start_arg(&args(&["/select", r"C:\d\f.zip"])), Some(PathBuf::from(r"C:\d\f.zip")));
        assert_eq!(start_arg(&args(&["/n", r"/e,C:\x"])), Some(PathBuf::from(r"C:\x")));
        assert_eq!(start_arg(&args(&["/tmp/dir"])), Some(PathBuf::from("/tmp/dir")));
        assert_eq!(start_arg(&args(&["/select,/tmp/a.txt"])), Some(PathBuf::from("/tmp/a.txt")));
    }

    #[test]
    fn saved_window_size_is_independent_of_ui_zoom() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0));

        assert_eq!(persisted_window_size(Some(rect), 0.9), Some([900.0, 540.0]));
    }
}
```[cite: 10]

---

### Full Updated `src/ui/theme.rs`

```rust
//! Material 3 color system generated from a seed (accent) color, and the
//! mapping of those roles onto egui's style.

use egui::{Color32, CornerRadius, FontFamily, FontId, Shadow, Stroke, TextStyle};

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub primary: Color32,
    pub on_primary: Color32,
    pub primary_container: Color32,
    pub on_primary_container: Color32,
    pub secondary_container: Color32,
    pub on_secondary_container: Color32,
    pub tertiary: Color32,
    pub surface: Color32,
    pub surface_lowest: Color32,
    pub surface_low: Color32,
    pub surface_container: Color32,
    pub surface_high: Color32,
    pub surface_highest: Color32,
    pub on_surface: Color32,
    pub on_surface_variant: Color32,
    pub outline: Color32,
    pub outline_variant: Color32,
    pub error: Color32,
    pub on_error: Color32,
    pub error_container: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub scrim: Color32,
    pub shadow: Color32,
    /// Window chrome background (title bar, toolbars, navigation pane).
    pub bg: Color32,
    /// Background of the main content card.
    pub card: Color32,
    pub folder: Color32,
    pub folder_dark: Color32,
}

impl Palette {
    /// State layer (hover) on top of a surface.
    pub fn hover(&self) -> Color32 {
        self.on_surface.gamma_multiply(0.08)
    }
    pub fn pressed(&self) -> Color32 {
        self.on_surface.gamma_multiply(0.12)
    }
    pub fn selection(&self) -> Color32 {
        self.secondary_container
    }
    pub fn selection_hover(&self) -> Color32 {
        blend(self.secondary_container, self.on_secondary_container, 0.08)
    }
    pub fn focus_ring(&self) -> Color32 {
        self.primary
    }
}

pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), a.a())
}

// ---------------------------------------------------------------------------
// CIELAB helpers (tone = L*, like Material's HCT tone)

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

const XN: f32 = 0.950_47;
const YN: f32 = 1.0;
const ZN: f32 = 1.088_83;

fn f_lab(t: f32) -> f32 {
    let d = 6.0 / 29.0;
    if t > d * d * d {
        t.cbrt()
    } else {
        t / (3.0 * d * d) + 4.0 / 29.0
    }
}

fn f_lab_inv(t: f32) -> f32 {
    let d = 6.0 / 29.0;
    if t > d {
        t * t * t
    } else {
        3.0 * d * d * (t - 4.0 / 29.0)
    }
}

fn rgb_to_lch(c: [u8; 3]) -> (f32, f32, f32) {
    let r = srgb_to_linear(c[0] as f32 / 255.0);
    let g = srgb_to_linear(c[1] as f32 / 255.0);
    let b = srgb_to_linear(c[2] as f32 / 255.0);
    let x = 0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b;
    let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175 * b;
    let z = 0.019_333_9 * r + 0.119_192 * g + 0.950_304_1 * b;
    let (fx, fy, fz) = (f_lab(x / XN), f_lab(y / YN), f_lab(z / ZN));
    let l = 116.0 * fy - 16.0;
    let a = 500.0 * (fx - fy);
    let bb = 200.0 * (fy - fz);
    (l, (a * a + bb * bb).sqrt(), bb.atan2(a))
}

fn lch_to_rgb(l: f32, c: f32, h: f32) -> Option<[f32; 3]> {
    let a = c * h.cos();
    let b = c * h.sin();
    let fy = (l + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let x = XN * f_lab_inv(fx);
    let y = YN * f_lab_inv(fy);
    let z = ZN * f_lab_inv(fz);
    let r = 3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z;
    let g = -0.969_266 * x + 1.876_010_8 * y + 0.041_556 * z;
    let bl = 0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z;
    let eps = 0.0005;
    if [r, g, bl].iter().all(|v| (-eps..=1.0 + eps).contains(v)) {
        Some([
            linear_to_srgb(r.clamp(0.0, 1.0)),
            linear_to_srgb(g.clamp(0.0, 1.0)),
            linear_to_srgb(bl.clamp(0.0, 1.0)),
        ])
    } else {
        None
    }
}

/// Color with the given hue/chroma at tone `t` (0..100), chroma reduced to fit sRGB.
fn tone(hue: f32, chroma: f32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 100.0);
    if let Some(c) = lch_to_rgb(t, chroma, hue) {
        return to_c32(c);
    }
    let (mut lo, mut hi) = (0.0f32, chroma);
    let mut best = lch_to_rgb(t, 0.0, hue).unwrap_or([t / 100.0; 3]);
    for _ in 0..18 {
        let mid = (lo + hi) / 2.0;
        match lch_to_rgb(t, mid, hue) {
            Some(c) => {
                best = c;
                lo = mid;
            }
            None => hi = mid,
        }
    }
    to_c32(best)
}

fn to_c32(c: [f32; 3]) -> Color32 {
    Color32::from_rgb(
        (c[0] * 255.0).round() as u8,
        (c[1] * 255.0).round() as u8,
        (c[2] * 255.0).round() as u8,
    )
}

pub fn palette(seed: [u8; 3], dark: bool) -> Palette {
    let (_, sc, h) = rgb_to_lch(seed);
    let pc = sc.max(48.0);
    let p = |t: f32| tone(h, pc, t);
    let s = |t: f32| tone(h, 16.0, t);
    let tt = |t: f32| tone(h + 1.0, 28.0, t);
    let n = |t: f32| tone(h, 3.0, t);
    let nv = |t: f32| tone(h, 7.0, t);
    if !dark {
        Palette {
            dark,
            primary: p(40.0),
            on_primary: p(100.0),
            primary_container: p(90.0),
            on_primary_container: p(10.0),
            secondary_container: s(88.0),
            on_secondary_container: s(10.0),
            tertiary: tt(40.0),
            surface: n(98.0),
            surface_lowest: n(100.0),
            surface_low: n(96.0),
            surface_container: n(94.0),
            surface_high: n(92.0),
            surface_highest: n(90.0),
            on_surface: n(10.0),
            on_surface_variant: nv(30.0),
            outline: nv(50.0),
            outline_variant: nv(80.0),
            error: Color32::from_rgb(0xB3, 0x26, 0x1E),
            on_error: Color32::WHITE,
            error_container: Color32::from_rgb(0xF9, 0xDE, 0xDC),
            success: Color32::from_rgb(0x1E, 0x8E, 0x3E),
            warning: Color32::from_rgb(0xC2, 0x6B, 0x00),
            scrim: Color32::from_black_alpha(90),
            shadow: Color32::from_black_alpha(40),
            bg: n(94.0),
            card: n(99.0),
            folder: Color32::from_rgb(0xF2, 0xB7, 0x05),
            folder_dark: Color32::from_rgb(0xD9, 0x9A, 0x00),
        }
    } else {
        Palette {
            dark,
            primary: p(80.0),
            on_primary: p(20.0),
            primary_container: p(30.0),
            on_primary_container: p(90.0),
            secondary_container: s(30.0),
            on_secondary_container: s(90.0),
            tertiary: tt(80.0),
            surface: n(6.0),
            surface_lowest: n(4.0),
            surface_low: n(10.0),
            surface_container: n(12.0),
            surface_high: n(17.0),
            surface_highest: n(22.0),
            on_surface: n(90.0),
            on_surface_variant: nv(80.0),
            outline: nv(60.0),
            outline_variant: nv(30.0),
            error: Color32::from_rgb(0xF2, 0xB8, 0xB5),
            on_error: Color32::from_rgb(0x60, 0x14, 0x10),
            error_container: Color32::from_rgb(0x8C, 0x1D, 0x18),
            success: Color32::from_rgb(0x81, 0xC9, 0x95),
            warning: Color32::from_rgb(0xFF, 0xB9, 0x5C),
            scrim: Color32::from_black_alpha(140),
            shadow: Color32::from_black_alpha(90),
            bg: n(10.0),
            card: n(14.0),
            folder: Color32::from_rgb(0xFF, 0xC8, 0x3D),
            folder_dark: Color32::from_rgb(0xE0, 0xA4, 0x1A),
        }
    }
}

pub const FONT_SEMIBOLD: &str = "semibold";

pub fn semibold(size: f32) -> FontId {
    FontId::new(size + 1.0, FontFamily::Name(FONT_SEMIBOLD.into()))
}

pub fn body(size: f32) -> FontId {
    FontId::new(size + 1.0, FontFamily::Proportional)
}

fn corner_radius_for_windows(
    style: crate::settings::CornerStyle,
    requested: u8,
    windows_11_or_later: bool,
) -> u8 {
    match style {
        // Default follows the actual Windows baseline: Windows 11 has
        // rounded surfaces, while Windows 10 uses square native corners.
        crate::settings::CornerStyle::Default => {
            if windows_11_or_later { requested.clamp(8, 12) } else { 0 }
        }
        // Rounded is an explicit cross-version override. Keep a visibly soft
        // radius for small controls, rows and inputs as well as large surfaces.
        crate::settings::CornerStyle::Rounded => requested.saturating_add(4).max(6).min(12),
        crate::settings::CornerStyle::Square => 0,
    }
}

pub fn corner_radius(style: crate::settings::CornerStyle, requested: u8) -> u8 {
    corner_radius_for_windows(style, requested, crate::platform::is_windows_11_or_later())
}

#[cfg(test)]
mod corner_radius_tests {
    #[test]
    fn explicit_rounded_mode_boosts_small_control_radii() {
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Rounded, 4, false), 8);
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Rounded, 6, true), 10);
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Rounded, 16, false), 12);
    }

    #[test]
    fn default_follows_windows_version() {
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Default, 20, false), 0);
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Default, 20, true), 12);
    }

    #[test]
    fn square_mode_is_truly_square_on_every_version() {
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Square, 20, false), 0);
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Square, 20, true), 0);
    }
}

pub fn apply(ctx: &egui::Context, p: &Palette, corner_style: crate::settings::CornerStyle) {
    let mut style = (*ctx.global_style()).clone();
    let mut v = if p.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.dark_mode = p.dark;
    v.override_text_color = None;
    // Preserve p's alpha channel so Glass/Acrylic allow backdrop blur
    // through surfaces while Solid stays fully opaque.
    v.panel_fill = p.bg;
    v.window_fill = p.surface_container;
    v.window_stroke = Stroke::new(1.0, p.outline_variant.gamma_multiply(0.6));
    v.window_corner_radius = CornerRadius::same(corner_radius(corner_style, 20));
    v.menu_corner_radius = CornerRadius::same(corner_radius(corner_style, 14));
    v.window_shadow = Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: p.shadow,
    };
    v.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: p.shadow,
    };
    v.extreme_bg_color = p.surface_highest;
    v.text_edit_bg_color = Some(p.surface_highest);
    v.faint_bg_color = p.surface_low;
    v.code_bg_color = p.surface_high;
    v.hyperlink_color = p.primary;
    v.error_fg_color = p.error;
    v.warn_fg_color = p.warning;
    v.selection.bg_fill = p.primary.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, p.on_surface);
    v.text_cursor.stroke = Stroke::new(2.0, p.primary);
    v.button_frame = true;
    v.striped = false;
    v.indent_has_left_vline = false;

    let radius = CornerRadius::same(corner_radius(corner_style, 14));
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.bg;
    w.noninteractive.weak_bg_fill = p.bg;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.outline_variant);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.on_surface);
    w.noninteractive.corner_radius = radius;

    w.inactive.bg_fill = p.surface_highest;
    w.inactive.weak_bg_fill = p.surface_high;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.5, p.on_surface);
    w.inactive.corner_radius = radius;
    w.inactive.expansion = 0.0;

    w.hovered.bg_fill = blend(p.surface_highest, p.on_surface, 0.08);
    w.hovered.weak_bg_fill = blend(p.surface_high, p.on_surface, 0.08);
    w.hovered.bg_stroke = Stroke::NONE;
    w.hovered.fg_stroke = Stroke::new(1.5, p.on_surface);
    w.hovered.corner_radius = radius;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = blend(p.surface_highest, p.on_surface, 0.12);
    w.active.weak_bg_fill = blend(p.surface_high, p.on_surface, 0.12);
    w.active.bg_stroke = Stroke::NONE;
    w.active.fg_stroke = Stroke::new(1.5, p.on_surface);
    w.active.corner_radius = radius;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.secondary_container;
    w.open.weak_bg_fill = p.secondary_container;
    w.open.bg_stroke = Stroke::NONE;
    w.open.fg_stroke = Stroke::new(1.5, p.on_secondary_container);
    w.open.corner_radius = radius;

    style.visuals = v;
    let sp = &mut style.spacing;
    sp.item_spacing = egui::vec2(8.0, 6.0);
    sp.button_padding = egui::vec2(12.0, 6.0);
    sp.interact_size = egui::vec2(32.0, 30.0);
    sp.menu_margin = egui::Margin::same(6);
    sp.window_margin = egui::Margin::same(20);
    sp.icon_width = 18.0;
    sp.icon_width_inner = 10.0;
    sp.combo_width = 160.0;
    sp.scroll = egui::style::ScrollStyle {
        bar_width: 8.0,
        floating: true,
        floating_allocated_width: 0.0,
        dormant_background_opacity: 0.0,
        dormant_handle_opacity: 0.35,
        active_background_opacity: 0.0,
        active_handle_opacity: 0.7,
        interact_background_opacity: 0.1,
        interact_handle_opacity: 0.9,
        ..egui::style::ScrollStyle::floating()
    };
    style.text_styles = [
        (TextStyle::Small, FontId::new(12.5, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(14.5, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(14.5, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(21.0, FontFamily::Name(FONT_SEMIBOLD.into()))),
        (TextStyle::Monospace, FontId::new(13.5, FontFamily::Monospace)),
    ]
    .into();
    style.interaction.tooltip_delay = 0.6;
    style.interaction.selectable_labels = false;
    style.animation_time = 0.12;
    ctx.set_global_style(style);
}

/// Seed color from settings (or the Windows accent color).
pub fn seed_color(accent: crate::settings::Accent) -> [u8; 3] {
    match accent {
        crate::settings::Accent::Rgb(r, g, b) => [r, g, b],
        crate::settings::Accent::System => crate::platform::accent_color().unwrap_or([0x0B, 0x57, 0xD0]),
    }
}
```[cite: 10]

---

### Full Updated `src/platform/mod.rs` and `src/ui/mod.rs`

```rust
// src/platform/mod.rs
//! Operating system integration. Windows gets the native shell behaviour
//! (ShellExecute, native "Open with" / "Properties" dialogs, CF_HDROP clipboard,
//! shell thumbnails and icons); other platforms get reasonable fallbacks.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::*;

#[cfg(not(windows))]
mod unix;
#[cfg(not(windows))]
pub use self::unix::*;

use std::collections::HashMap;
use std::sync::OnceLock;
use parking_lot::Mutex;

/// Type description for an extension ("Text Document", "JPEG image"...), cached.
pub fn type_name(ext: &str) -> String {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(s) = cache.lock().get(ext) {
        return s.clone();
    }
    let name = native_type_name(ext).unwrap_or_else(|| fallback_type_name(ext));
    cache.lock().insert(ext.to_string(), name.clone());
    name
}

fn fallback_type_name(ext: &str) -> String {
    use crate::i18n::{lang, Lang};
    let fr = lang() == Lang::Fr;
    let known: Option<(&str, &str)> = match ext {
        "txt" => Some(("Text Document", "Document texte")),
        "jpg" | "jpeg" | "jfif" => Some(("JPEG image", "Image JPEG")),
        "png" => Some(("PNG image", "Image PNG")),
        "gif" => Some(("GIF image", "Image GIF")),
        "bmp" => Some(("BMP image", "Image BMP")),
        "webp" => Some(("WebP image", "Image WebP")),
        "svg" => Some(("SVG document", "Document SVG")),
        "pdf" => Some(("PDF document", "Document PDF")),
        "zip" => Some(("Compressed (zipped) Folder", "Dossier compressé")),
        "exe" => Some(("Application", "Application")),
        "mp3" => Some(("MP3 audio", "Audio MP3")),
        "mp4" => Some(("MP4 video", "Vidéo MP4")),
        "docx" | "doc" => Some(("Microsoft Word Document", "Document Microsoft Word")),
        "xlsx" | "xls" => Some(("Microsoft Excel Worksheet", "Feuille de calcul Microsoft Excel")),
        "pptx" | "ppt" => Some(("Microsoft PowerPoint Presentation", "Présentation Microsoft PowerPoint")),
        "lnk" => Some(("Shortcut", "Raccourci")),
        "md" => Some(("Markdown document", "Document Markdown")),
        "rs" => Some(("Rust source file", "Fichier source Rust")),
        "json" => Some(("JSON file", "Fichier JSON")),
        "html" | "htm" => Some(("HTML document", "Document HTML")),
        _ => None,
    };
    match known {
        Some((en, f)) => if fr { f } else { en }.to_string(),
        None if ext.is_empty() => crate::i18n::t("File").to_string(),
        None => {
            if fr {
                format!("Fichier {}", ext.to_uppercase())
            } else {
                format!("{} File", ext.to_uppercase())
            }
        }
    }
}
```[cite: 10]

```rust
// src/ui/mod.rs
//! User interface (egui) with a Material 3 look and the Windows 11 Explorer layout.

pub mod compressdlg;
pub mod content;
pub mod dialogs;
pub mod favbar;
pub mod findbar;
pub mod fonts;
pub mod icons;
pub mod menus;
pub mod navpane;
pub mod options;
pub mod pages;
pub mod searchpanel;
pub mod palette;
pub mod sidepane;
pub mod splitview;
pub mod statusbar;
pub mod textrender;
pub mod theme;
pub mod titlebar;
pub mod toolbar;
pub mod widgets;

use crate::app::App;
use egui::{Rect, CentralPanel, Frame, Margin, Panel, Ui};

pub fn root(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    Panel::top("titlebar")
        .exact_size(titlebar::HEIGHT)
        .frame(Frame::NONE)
        .show_separator_line(false)
        .resizable(false)
        .show(ui, |ui| titlebar::show(app, ui));
    Panel::top("address")
        .exact_size(toolbar::ADDRESS_HEIGHT)
        .frame(Frame::NONE)
        .show_separator_line(false)
        .resizable(false)
        .show(ui, |ui| toolbar::address_row(app, ui));
    Panel::top("commands")
        .exact_size(toolbar::COMMAND_HEIGHT)
        .frame(Frame::NONE)
        .show_separator_line(false)
        .resizable(false)
        .show(ui, |ui| toolbar::command_bar(app, ui));
    if app.s.show_status_bar {
        Panel::bottom("status")
            .exact_size(statusbar::HEIGHT)
            .frame(Frame::NONE)
            .show_separator_line(false)
            .resizable(false)
            .show(ui, |ui| statusbar::show(app, ui));
    }
    if app.s.nav_pane {
        let r = Panel::left("nav")
            .resizable(true)
            .default_size(app.s.nav_width)
            .size_range(150.0..=520.0)
            .frame(Frame::NONE.fill(p.bg).inner_margin(Margin { left: 0, right: 0, top: 6, bottom: 0 }))
            .show_separator_line(false)
            .show(ui, |ui| navpane::show(app, ui));
        let w = r.response.rect.width();
        if (w - app.s.nav_width).abs() > 1.0 && ui.input(|i| i.pointer.any_released()) {
            app.s.nav_width = w;
            app.save_settings();
        }
    }
    if app.s.preview_pane || app.s.details_pane {
        let r = Panel::right("sidepane")
            .resizable(true)
            .default_size(app.s.pane_width)
            .size_range(200.0..=900.0)
            .frame(Frame::NONE.fill(p.bg).inner_margin(Margin { left: 0, right: 8, top: 8, bottom: 0 }))
            .show_separator_line(false)
            .show(ui, |ui| sidepane::show(app, ui));
        let w = r.response.rect.width();
        if (w - app.s.pane_width).abs() > 1.0 && ui.input(|i| i.pointer.any_released()) {
            app.s.pane_width = w;
            app.save_settings();
        }
    }
    let right = if app.s.preview_pane || app.s.details_pane { 6 } else { 10 };
    CentralPanel::default()
        .frame(Frame::NONE.fill(p.bg).inner_margin(Margin {
            left: if app.s.nav_pane { 4 } else { 10 },
            right,
            top: 8,
            bottom: 0,
        }))
        .show(ui, |ui| {
            let r = ui.max_rect();
            ui.painter().rect_filled(r, widgets::ui_radius(18), p.card);
            ui.painter().rect_stroke(r, widgets::ui_radius(18), egui::Stroke::new(1.0, p.outline_variant.gamma_multiply(0.65)), egui::StrokeKind::Inside);
            // Reserve a visible gutter around the rounded card. Row selections
            // and editor surfaces are clipped to this inner rectangle rather
            // than painting square ends over the card's curved corners.
            let mut inner = r.shrink2(egui::vec2(8.0, 8.0));
            // Search results: options and deep search progress above the view.
            let splitting = app.s.split_mode != crate::settings::SplitMode::Off;
            let sp_h = if splitting { 0.0 } else { searchpanel::height(app) };
            if sp_h > 0.0 {
                let pr = Rect::from_min_size(inner.min, egui::vec2(inner.width(), sp_h));
                searchpanel::show(app, ui, pr);
                ui.painter().hline(pr.x_range().shrink(12.0), pr.max.y - 0.5, egui::Stroke::new(1.0, p.outline_variant));
                inner.min.y += sp_h;
            }
            if splitting {
                splitview::show(app, ui, inner);
            } else {
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.set_clip_rect(r.shrink(8.0));
                content::ctrl_wheel(app, &child);
                content::show(app, &mut child);
                findbar::show(app, ui.ctx(), r);
            }
        });
}
```[cite: 10]

---

### Updated Backdrop Section for `src/platform/windows.rs`

Replace the `MAIN_HWND`, `AccentPolicy`, `WindowCompositionAttributeData`, and `apply_window_appearance` block in `src/platform/windows.rs` (around lines 572–692 of the original file) with:

```rust
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

const DWMWA_USE_IMMERSIVE_DARK_MODE_ATTR: u32 = 20;
const DWMWA_SYSTEMBACKDROP_TYPE_ATTR: u32 = 38;

const DWMSBT_NONE_VAL: i32 = 1;
const DWMSBT_MAINWINDOW_VAL: i32 = 2;
const DWMSBT_TRANSIENTWINDOW_VAL: i32 = 3;

const ACCENT_DISABLED: i32 = 0;
const ACCENT_ENABLE_BLURBEHIND: i32 = 3;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: i32 = 4;

pub fn set_main_window(hwnd: isize) {
    MAIN_HWND.store(hwnd, Ordering::Relaxed);
    // Borderless window: ask DWM for Windows 11 rounded corners and the
    // native drop shadow (errors are ignored on older Windows versions).
    use windows::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND,
    };
    use windows::Win32::UI::Controls::MARGINS;
    let h = HWND(hwnd as *mut core::ffi::c_void);
    unsafe {
        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&pref) as u32,
        );
        let m = MARGINS {
            cxLeftWidth: 1,
            cxRightWidth: 1,
            cyTopHeight: 1,
            cyBottomHeight: 1,
        };
        let _ = DwmExtendFrameIntoClientArea(h, &m);
    }
}

#[repr(C)]
struct AccentPolicy {
    accent_state: i32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: i32,
}

#[repr(C)]
struct WindowCompositionAttributeData {
    attribute: i32,
    data: *mut core::ffi::c_void,
    size: usize,
}

/// Applies Solid/Glass/Acrylic backdrop modes, dark-mode attribute, and
/// corner preferences to MyExplorer's main window.
pub fn apply_window_appearance(
    material: crate::settings::MaterialMode,
    corners: crate::settings::CornerStyle,
    dark: bool,
) {
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_DONOTROUND,
        DWMWCP_ROUND,
    };
    let raw = MAIN_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    let hwnd = HWND(raw as *mut core::ffi::c_void);
    unsafe {
        let dark_val: i32 = if dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE_ATTR,
            &dark_val as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&dark_val) as u32,
        );

        let backdrop_type: i32 = match material {
            crate::settings::MaterialMode::Solid => DWMSBT_NONE_VAL,
            crate::settings::MaterialMode::Glass => DWMSBT_MAINWINDOW_VAL,
            crate::settings::MaterialMode::Acrylic => DWMSBT_TRANSIENTWINDOW_VAL,
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE_ATTR,
            &backdrop_type as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&backdrop_type) as u32,
        );

        let (state, alpha, rgb, flags) = match material {
            crate::settings::MaterialMode::Solid => (ACCENT_DISABLED, 0u32, 0u32, 0u32),
            crate::settings::MaterialMode::Glass => (
                ACCENT_ENABLE_BLURBEHIND,
                if dark { 120 } else { 200 },
                if dark { 0x000000u32 } else { 0xFFFFFFu32 },
                2u32,
            ),
            crate::settings::MaterialMode::Acrylic => (
                ACCENT_ENABLE_ACRYLICBLURBEHIND,
                if dark { 140 } else { 185 },
                if dark { 0x000000u32 } else { 0xFFFFFFu32 },
                2u32,
            ),
        };
        let color = (alpha << 24) | ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF);
        let mut policy = AccentPolicy {
            accent_state: state,
            accent_flags: flags,
            gradient_color: color,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttributeData {
            attribute: 19, // WCA_ACCENT_POLICY
            data: &mut policy as *mut _ as *mut core::ffi::c_void,
            size: std::mem::size_of::<AccentPolicy>(),
        };
        if let Ok(module) = windows::Win32::System::LibraryLoader::GetModuleHandleW(PCWSTR(
            HSTRING::from("user32.dll").as_ptr(),
        )) {
            if let Some(raw_fn) = windows::Win32::System::LibraryLoader::GetProcAddress(
                module,
                s!("SetWindowCompositionAttribute"),
            ) {
                type SetWindowCompositionAttributeFn =
                    unsafe extern "system" fn(HWND, *mut WindowCompositionAttributeData) -> i32;
                let call: SetWindowCompositionAttributeFn = std::mem::transmute(raw_fn);
                let _ = call(hwnd, &mut data);
            }
        }

        let pref = match corners {
            crate::settings::CornerStyle::Default => DWMWCP_DEFAULT,
            crate::settings::CornerStyle::Rounded => DWMWCP_ROUND,
            crate::settings::CornerStyle::Square => DWMWCP_DONOTROUND,
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&pref) as u32,
        );
    }
}
```[cite: 10]