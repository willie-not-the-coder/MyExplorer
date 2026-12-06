//! Ctrl+K quick search, VS Code style: a floating box that searches
//! everything at once (search index, places, favorites, current folder,
//! recent files) and runs commands with a `>` prefix.

use crate::app::{App, Cmd, Dialog};
use crate::events::{emit, AppEvent};
use crate::i18n::t;
use crate::model::{FileEntry, Location, ViewMode};
use crate::settings::ThemePref;
use crate::ui::icons::{self, Icon};
use crate::ui::{theme, widgets};
use crate::util;
use egui::{pos2, vec2, Align2, Color32, Id, Key, Modifiers, Rect, Sense, TextEdit};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Receiver id of the background whole-PC search (not a tab).
pub const PALETTE_TAB: u64 = u64::MAX;
/// Typing pause before the whole-PC walk starts.
const PC_DEBOUNCE: Duration = Duration::from_millis(350);
const PC_SHOWN: usize = 60;

#[derive(Clone)]
pub enum Action {
    Navigate(Location),
    Open(PathBuf),
    Search(String),
    Command(PCmd),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PCmd {
    NewTab,
    CloseTab,
    NewWindow,
    NewFolder,
    Refresh,
    Undo,
    SelectAll,
    ToggleHidden,
    ToggleExtensions,
    TogglePreview,
    ToggleDetails,
    ToggleNav,
    ToggleFavBar,
    ThemeLight,
    ThemeDark,
    ThemeSystem,
    View(ViewMode),
    Options,
    Shortcuts,
    EmptyTrash,
    RebuildIndex,
    FindInFolder,
    AddFavorite,
    CheckUpdates,
}

#[derive(Clone)]
pub struct Item {
    pub icon: Icon,
    pub color: Option<Color32>,
    pub title: String,
    pub subtitle: String,
    pub kind: &'static str,
    pub action: Action,
}

pub struct PaletteState {
    pub query: String,
    pub sel: usize,
    pub local: Vec<Item>,
    pub index: Vec<Item>,
    pub req: u64,
    pub built_for: Option<String>,
    pub focus: bool,
    pub scroll_to_sel: bool,
    /// Background walk of every drive (after the index results).
    pub pc: Vec<(u8, usize, Item)>,
    pub pc_keys: std::collections::HashSet<String>,
    pub pc_req: u64,
    pub pc_query: Option<String>,
    pub pc_cancel: Option<Arc<AtomicBool>>,
    pub pc_progress: Option<crate::deepsearch::Progress>,
    pub edited: Instant,
}

impl Default for PaletteState {
    fn default() -> Self {
        PaletteState {
            query: String::new(),
            sel: 0,
            local: Vec::new(),
            index: Vec::new(),
            req: 0,
            built_for: None,
            focus: false,
            scroll_to_sel: false,
            pc: Vec::new(),
            pc_keys: Default::default(),
            pc_req: 0,
            pc_query: None,
            pc_cancel: None,
            pc_progress: None,
            edited: Instant::now(),
        }
    }
}

impl Drop for PaletteState {
    fn drop(&mut self) {
        self.stop_pc();
    }
}

static REQ: AtomicU64 = AtomicU64::new(1);

impl PaletteState {
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.local.iter().chain(self.index.iter()).chain(self.pc.iter().map(|(_, _, i)| i))
    }
    pub fn len(&self) -> usize {
        self.local.len() + self.index.len() + self.pc.len()
    }
    /// Cancels the background whole-PC search and forgets its results.
    fn stop_pc(&mut self) {
        if let Some(c) = self.pc_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        self.pc.clear();
        self.pc_keys.clear();
        self.pc_progress = None;
        self.pc_query = None;
        self.pc_req = 0;
    }
}

/// Starts the whole-PC walk once the user paused typing (the index answered
/// instantly; this finds what the index doesn't cover).
fn maybe_start_pc(app: &mut App, ctx: &egui::Context) {
    let show_hidden = app.s.show_hidden;
    let Some(ps) = app.palette.as_mut() else { return };
    let q = ps.query.trim().to_string();
    if q.chars().count() < 2 || q.starts_with('>') || ps.pc_query.as_deref() == Some(q.as_str()) {
        return;
    }
    let wait = PC_DEBOUNCE.saturating_sub(ps.edited.elapsed());
    if !wait.is_zero() {
        ctx.request_repaint_after(wait);
        return;
    }
    ps.stop_pc();
    let matcher = crate::search::Matcher::parse(&q);
    if matcher.is_empty() {
        return;
    }
    let req = REQ.fetch_add(1, Ordering::Relaxed);
    let cancel = Arc::new(AtomicBool::new(false));
    ps.pc_req = req;
    ps.pc_query = Some(q);
    ps.pc_cancel = Some(cancel.clone());
    let job = crate::deepsearch::Job {
        tab: PALETTE_TAB,
        req,
        roots: crate::deepsearch::whole_pc_roots(),
        // Already answered by the index.
        skip: crate::index::complete_roots(),
        show_hidden,
        system_dirs: crate::search::system_dirs_enabled(),
        light: true,
        max_results: 5000,
    };
    std::thread::Builder::new()
        .name("pc-search".into())
        .spawn(move || {
            crate::deepsearch::run(job, &matcher, None, &cancel);
        })
        .ok();
}

/// "Searching the whole PC… 12 340 folders · /path" (text, still running).
fn pc_status_text(ps: &PaletteState) -> Option<(String, bool)> {
    ps.pc_query.as_ref()?;
    let Some(pr) = &ps.pc_progress else {
        return Some((t("Searching the whole PC…").to_string(), true));
    };
    if pr.finished {
        return Some((
            format!(
                "{} · {} {} · {:.1} s",
                if pr.stopped { t("Whole PC search stopped") } else { t("Whole PC searched") },
                util::format_count(pr.dirs_done),
                t("folders"),
                pr.elapsed.as_secs_f32()
            ),
            false,
        ));
    }
    let cur = pr.current.first().cloned().unwrap_or_default();
    Some((
        format!(
            "{} {} {} · {} {} · {}",
            t("Searching the whole PC…"),
            util::format_count(pr.dirs_done),
            t("folders"),
            util::format_count(pr.matches),
            t("found"),
            cur
        ),
        true,
    ))
}

/// Ranking class like the index quick search: exact, prefix, word, substring.
fn rank(name: &str, first: &str) -> u8 {
    let ln = name.to_lowercase();
    if ln == first {
        0
    } else if ln.starts_with(first) {
        1
    } else if ln
        .match_indices(first)
        .any(|(p, _)| p > 0 && !ln.as_bytes()[p - 1].is_ascii_alphanumeric())
    {
        2
    } else {
        3
    }
}

/// Results of the background whole-PC search.
pub fn on_pc_results(app: &mut App, req: u64, entries: Vec<FileEntry>) {
    let Some(ps) = app.palette.as_ref() else { return };
    if ps.pc_req != req {
        return;
    }
    let first = ps.query.trim().to_lowercase().split_whitespace().next().unwrap_or("").to_string();
    let known: std::collections::HashSet<String> = ps
        .local
        .iter()
        .chain(ps.index.iter())
        .filter_map(|i| match &i.action {
            Action::Open(p) => Some(p.to_string_lossy().to_lowercase()),
            Action::Navigate(Location::Folder(p)) => Some(p.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    let new: Vec<(u8, usize, String, Item)> = entries
        .iter()
        .filter_map(|e| {
            let key = e.path.to_string_lossy().to_lowercase();
            (!known.contains(&key)).then(|| (rank(&e.name, &first), e.name.len(), key, entry_item(app, e, t("This PC"))))
        })
        .collect();
    let Some(ps) = app.palette.as_mut() else { return };
    for (class, len, key, item) in new {
        if ps.pc_keys.insert(key) {
            ps.pc.push((class, len, item));
        }
    }
    ps.pc.sort_by_key(|(c, l, _)| (*c, *l));
    ps.pc.truncate(PC_SHOWN);
}

pub fn on_pc_progress(app: &mut App, req: u64, progress: crate::deepsearch::Progress) {
    if let Some(ps) = app.palette.as_mut() {
        if ps.pc_req == req {
            ps.pc_progress = Some(progress);
        }
    }
}

pub fn open(app: &mut App, prefix: &str) {
    let mut ps = PaletteState::default();
    ps.query = prefix.to_string();
    ps.focus = true;
    app.palette = Some(ps);
}

/// Subsequence fuzzy score (higher is better), `None` if not matching.
fn fuzzy(query: &str, text: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let tl = text.to_lowercase();
    if let Some(p) = tl.find(query) {
        return Some(1000 - p as i32 * 2 - tl.len() as i32);
    }
    let mut score = 0;
    let mut qi = query.chars().peekable();
    let mut prev_match = false;
    let mut prev_char = ' ';
    for c in tl.chars() {
        match qi.peek() {
            Some(&q) if q == c => {
                score += if prev_match { 8 } else { 2 };
                if !prev_char.is_alphanumeric() {
                    score += 10;
                }
                prev_match = true;
                qi.next();
            }
            _ => prev_match = false,
        }
        prev_char = c;
    }
    if qi.peek().is_none() {
        Some(score - tl.len() as i32)
    } else {
        None
    }
}

fn commands() -> Vec<(PCmd, Icon, &'static str, &'static str)> {
    let mut v = vec![
        (PCmd::NewTab, icons::ICON_ADD, t("New tab"), "Ctrl+T"),
        (PCmd::CloseTab, icons::ICON_CLOSE, t("Close tab"), "Ctrl+W"),
        (PCmd::NewWindow, icons::ICON_WEB_ASSET, t("Open in new window"), "Ctrl+N"),
        (PCmd::NewFolder, icons::ICON_CREATE_NEW_FOLDER, t("New folder"), "Ctrl+Shift+N"),
        (PCmd::FindInFolder, icons::ICON_FILTER_LIST, t("Find in this folder"), "Ctrl+F"),
        (PCmd::AddFavorite, icons::ICON_STAR, t("Add current folder to favorites"), ""),
        (PCmd::Refresh, icons::ICON_REFRESH, t("Refresh"), "F5"),
        (PCmd::Undo, icons::ICON_UNDO, t("Undo"), "Ctrl+Z"),
        (PCmd::SelectAll, icons::ICON_SELECT_ALL, t("Select all"), "Ctrl+A"),
        (PCmd::ToggleHidden, icons::ICON_VISIBILITY, t("Hidden items"), ""),
        (PCmd::ToggleExtensions, icons::ICON_TEXT_FIELDS, t("File name extensions"), ""),
        (PCmd::TogglePreview, icons::ICON_VERTICAL_SPLIT, t("Preview pane"), "Alt+P"),
        (PCmd::ToggleDetails, icons::ICON_INFO, t("Details pane"), "Alt+Shift+P"),
        (PCmd::ToggleNav, icons::ICON_VIEW_SIDEBAR, t("Navigation pane"), ""),
        (PCmd::ToggleFavBar, icons::ICON_STAR, t("Favorites bar"), ""),
        (PCmd::ThemeLight, icons::ICON_LIGHT_MODE, t("Light theme"), ""),
        (PCmd::ThemeDark, icons::ICON_DARK_MODE, t("Dark theme"), ""),
        (PCmd::ThemeSystem, icons::ICON_BRIGHTNESS_AUTO, t("System theme"), ""),
        (PCmd::Options, icons::ICON_TUNE, t("Options"), ""),
        (PCmd::CheckUpdates, icons::ICON_UPDATE, t("Check for updates"), ""),
        (PCmd::Shortcuts, icons::ICON_KEYBOARD, t("Keyboard shortcuts"), ""),
        (PCmd::EmptyTrash, icons::ICON_DELETE_FOREVER, t("Empty Recycle Bin"), ""),
        (PCmd::RebuildIndex, icons::ICON_MANAGE_SEARCH, t("Rebuild index"), ""),
    ];
    for (i, m) in ViewMode::ALL.iter().enumerate() {
        let sc: &'static str = ["Ctrl+Shift+1", "Ctrl+Shift+2", "Ctrl+Shift+3", "Ctrl+Shift+4", "Ctrl+Shift+5", "Ctrl+Shift+6", "Ctrl+Shift+7", "Ctrl+Shift+8"][i];
        v.push((PCmd::View(*m), crate::ui::menus::view_icon(*m), m.label(), sc));
    }
    v
}

/// Places that can be jumped to: special locations, known folders, pins,
/// favorites and drives.
fn places(app: &App) -> Vec<Item> {
    let p = app.pal;
    let mut v = vec![
        Item { icon: icons::filled(icons::ICON_HOME), color: Some(p.primary), title: t("Home").into(), subtitle: String::new(), kind: t("Location"), action: Action::Navigate(Location::Home) },
        Item { icon: icons::filled(icons::ICON_PHOTO_LIBRARY), color: Some(p.tertiary), title: t("Gallery").into(), subtitle: String::new(), kind: t("Location"), action: Action::Navigate(Location::Gallery) },
        Item { icon: icons::filled(icons::ICON_COMPUTER), color: Some(p.primary), title: t("This PC").into(), subtitle: String::new(), kind: t("Location"), action: Action::Navigate(Location::ThisPc) },
        Item { icon: icons::filled(icons::ICON_DELETE), color: None, title: t("Recycle Bin").into(), subtitle: String::new(), kind: t("Location"), action: Action::Navigate(Location::RecycleBin) },
    ];
    for f in &app.s.favorites {
        v.push(Item {
            icon: crate::ui::favbar::icon_by_name(&f.icon),
            color: Some(Color32::from_rgb(f.color[0], f.color[1], f.color[2])),
            title: f.label.clone(),
            subtitle: f.path.to_string_lossy().into_owned(),
            kind: t("Favorite"),
            action: Action::Open(f.path.clone()),
        });
    }
    let mut seen: Vec<PathBuf> = app.s.favorites.iter().map(|f| f.path.clone()).collect();
    for k in crate::fs::known::known_folders_cached() {
        if !seen.contains(&k.path) {
            seen.push(k.path.clone());
            v.push(Item {
                icon: icons::known_icon(k.kind),
                color: Some(icons::known_color(k.kind, &p)),
                title: k.kind.label().to_string(),
                subtitle: k.path.to_string_lossy().into_owned(),
                kind: t("Folder"),
                action: Action::Navigate(Location::Folder(k.path.clone())),
            });
        }
    }
    for pin in &app.pins {
        if !seen.contains(pin) {
            seen.push(pin.clone());
            v.push(Item {
                icon: icons::filled(icons::ICON_FOLDER),
                color: Some(p.folder),
                title: util::file_name_of(pin),
                subtitle: pin.to_string_lossy().into_owned(),
                kind: t("Pinned"),
                action: Action::Navigate(Location::Folder(pin.clone())),
            });
        }
    }
    for d in &app.drives {
        v.push(Item {
            icon: icons::drive_icon(d.kind),
            color: Some(p.on_surface_variant),
            title: d.display_name(),
            subtitle: d.path.to_string_lossy().into_owned(),
            kind: t("Drive"),
            action: Action::Navigate(Location::Folder(d.path.clone())),
        });
    }
    v
}

fn entry_item(app: &App, e: &FileEntry, kind: &'static str) -> Item {
    let (icon, color) = icons::for_entry(e, &app.pal);
    let sub = e
        .extra
        .as_ref()
        .map(|x| x.location.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| e.path.parent().map(|p| p.to_string_lossy().into_owned()))
        .unwrap_or_default();
    Item {
        icon,
        color: Some(color),
        title: e.name.to_string(),
        subtitle: sub,
        kind,
        action: Action::Open(e.path.clone()),
    }
}

/// Recomputes the local results and starts the asynchronous index search.
fn rebuild(app: &mut App) {
    let Some(ps) = app.palette.as_ref() else { return };
    let query = ps.query.clone();
    let q = query.trim().to_lowercase();
    let mut local: Vec<Item> = Vec::new();

    if let Some(cq) = q.strip_prefix('>') {
        let cq = cq.trim();
        let mut cmds: Vec<(i32, Item)> = commands()
            .into_iter()
            .filter_map(|(c, icon, label, sc)| {
                fuzzy(cq, label).map(|s| {
                    (s, Item {
                        icon,
                        color: None,
                        title: label.to_string(),
                        subtitle: sc.to_string(),
                        kind: t("Command"),
                        action: Action::Command(c),
                    })
                })
            })
            .collect();
        cmds.sort_by_key(|c| std::cmp::Reverse(c.0));
        local.extend(cmds.into_iter().map(|(_, i)| i));
    } else if q.is_empty() && app.s.show_recent {
        for r in app.recent.iter().take(8) {
            let path = PathBuf::from(&r.path);
            let e = FileEntry {
                name: util::file_name_of(&path).into_boxed_str(),
                ext: util::ext_of(&r.path).into_boxed_str(),
                path,
                is_dir: r.is_dir,
                size: 0,
                modified: r.ts,
                created: r.ts,
                attrs: 0,
                extra: None,
            };
            local.push(entry_item(app, &e, t("Recent")));
        }
        local.extend(places(app).into_iter().take(14));
    } else {
        // A typed path?
        let looks_like_path = q.contains('\\') || q.contains('/') || q.starts_with('~') || q.starts_with('%') || (q.len() >= 2 && q.as_bytes()[1] == b':');
        if looks_like_path {
            let path = util::expand_user_path(query.trim());
            if path.exists() {
                local.push(Item {
                    icon: icons::ICON_ARROW_FORWARD,
                    color: Some(app.pal.primary),
                    title: format!("{} {}", t("Go to"), path.display()),
                    subtitle: String::new(),
                    kind: t("Location"),
                    action: Action::Open(path),
                });
            }
        }
        // Deep search in the current folder.
        if matches!(app.tab().loc.search_root(), Location::Folder(_)) {
            local.push(Item {
                icon: icons::ICON_MANAGE_SEARCH,
                color: Some(app.pal.primary),
                title: format!("{} \u{ab} {} \u{bb}", t("Search for"), query.trim()),
                subtitle: format!("{} {}", t("in"), app.tab().loc.search_root().title()),
                kind: t("Search"),
                action: Action::Search(query.trim().to_string()),
            });
        }
        let mut pl: Vec<(i32, Item)> = places(app)
            .into_iter()
            .filter_map(|i| fuzzy(&q, &i.title).map(|s| (s, i)))
            .collect();
        pl.sort_by_key(|c| std::cmp::Reverse(c.0));
        local.extend(pl.into_iter().take(6).map(|(_, i)| i));
        // Items of the current folder (instant, from memory).
        let tab = app.tab();
        let mut here: Vec<(usize, &FileEntry)> = tab
            .view
            .iter()
            .map(|&i| &tab.entries[i as usize])
            .filter_map(|e| e.name.to_lowercase().find(&q).map(|p| (p, e)))
            .collect();
        here.sort_by_key(|(p, e)| (*p, e.name.len()));
        let here: Vec<Item> = here.into_iter().take(8).map(|(_, e)| entry_item(app, e, t("In this folder"))).collect();
        local.extend(here);
    }

    let ps = app.palette.as_mut().unwrap();
    ps.stop_pc();
    ps.edited = Instant::now();
    ps.local = local;
    ps.index.clear();
    ps.built_for = Some(query.clone());
    ps.sel = ps.sel.min(ps.len().saturating_sub(1));
    let req = REQ.fetch_add(1, Ordering::Relaxed);
    ps.req = req;
    if !q.is_empty() && !q.starts_with('>') {
        std::thread::Builder::new()
            .name("quick-search".into())
            .spawn(move || {
                let entries = crate::index::quick(&query, 40);
                emit(AppEvent::Quick { req, entries });
            })
            .ok();
    }
}

/// Receives index results for the current query.
pub fn on_results(app: &mut App, req: u64, entries: Vec<FileEntry>) {
    let Some(ps) = app.palette.as_ref() else { return };
    if ps.req != req {
        return;
    }
    let known: std::collections::HashSet<String> = ps
        .local
        .iter()
        .filter_map(|i| match &i.action {
            Action::Open(p) => Some(p.to_string_lossy().to_lowercase()),
            Action::Navigate(Location::Folder(p)) => Some(p.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    let items: Vec<Item> = entries
        .iter()
        .filter(|e| !known.contains(&e.path.to_string_lossy().to_lowercase()))
        .filter(|e| app.s.show_hidden || !e.is_hidden())
        .map(|e| entry_item(app, e, if e.is_dir { t("Folder") } else { t("File") }))
        .collect();
    if let Some(ps) = app.palette.as_mut() {
        ps.index = items;
    }
}

fn run(app: &mut App, item: &Item, alt: bool) {
    match item.action.clone() {
        Action::Navigate(loc) => app.cmds.push(Cmd::Navigate(loc)),
        Action::Open(p) => {
            if alt {
                app.cmds.push(Cmd::OpenLocation(p));
            } else {
                app.cmds.push(Cmd::OpenPath(p));
            }
        }
        Action::Search(q) => app.cmds.push(Cmd::Search(q)),
        Action::Command(c) => match c {
            PCmd::NewTab => app.cmds.push(Cmd::NewTab(None)),
            PCmd::CloseTab => app.cmds.push(Cmd::CloseTab(app.active)),
            PCmd::NewWindow => app.cmds.push(Cmd::NewWindow(app.tab().loc.path().map(|p| p.to_path_buf()))),
            PCmd::NewFolder => app.cmds.push(Cmd::NewFolder),
            PCmd::Refresh => app.cmds.push(Cmd::Refresh),
            PCmd::Undo => app.cmds.push(Cmd::Undo),
            PCmd::SelectAll => app.cmds.push(Cmd::SelectAll),
            PCmd::ToggleHidden => app.cmds.push(Cmd::ToggleHidden),
            PCmd::ToggleExtensions => app.cmds.push(Cmd::ToggleExtensions),
            PCmd::TogglePreview => app.cmds.push(Cmd::TogglePreview),
            PCmd::ToggleDetails => app.cmds.push(Cmd::ToggleDetails),
            PCmd::ToggleNav => app.cmds.push(Cmd::ToggleNavPane),
            PCmd::ToggleFavBar => app.cmds.push(Cmd::ToggleFavBar),
            PCmd::ThemeLight | PCmd::ThemeDark | PCmd::ThemeSystem => {
                app.s.theme = match c {
                    PCmd::ThemeLight => ThemePref::Light,
                    PCmd::ThemeDark => ThemePref::Dark,
                    _ => ThemePref::Default,
                };
                app.force_theme_refresh();
                app.mark_settings_dirty();
            }
            PCmd::View(m) => app.cmds.push(Cmd::SetView(m)),
            PCmd::Options => app.cmds.push(Cmd::Options),
            PCmd::CheckUpdates => app.cmds.push(Cmd::CheckUpdates),
            PCmd::Shortcuts => app.dialog = Some(Dialog::Shortcuts),
            PCmd::EmptyTrash => app.cmds.push(Cmd::EmptyTrash),
            PCmd::RebuildIndex => crate::index::rebuild(),
            PCmd::FindInFolder => app.cmds.push(Cmd::Find),
            PCmd::AddFavorite => {
                if let Some(p) = app.tab().loc.path().map(|p| p.to_path_buf()) {
                    app.cmds.push(Cmd::AddFavorite(p));
                }
            }
        },
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    if app.palette.is_none() {
        return;
    }
    let p = app.pal;
    let needs_rebuild = {
        let ps = app.palette.as_ref().unwrap();
        ps.built_for.as_deref() != Some(ps.query.as_str())
    };
    if needs_rebuild {
        rebuild(app);
    }
    maybe_start_pc(app, ctx);

    // Keyboard navigation (consumed before the text field sees it).
    let (up, down, enter, ctrl_enter, esc) = ctx.input_mut(|i| {
        (
            i.consume_key(Modifiers::NONE, Key::ArrowUp),
            i.consume_key(Modifiers::NONE, Key::ArrowDown),
            i.consume_key(Modifiers::NONE, Key::Enter),
            i.consume_key(Modifiers::COMMAND, Key::Enter),
            i.consume_key(Modifiers::NONE, Key::Escape),
        )
    });
    if esc {
        app.palette = None;
        return;
    }
    {
        let ps = app.palette.as_mut().unwrap();
        let n = ps.len();
        if n > 0 {
            if down {
                ps.sel = (ps.sel + 1) % n;
                ps.scroll_to_sel = true;
            }
            if up {
                ps.sel = (ps.sel + n - 1) % n;
                ps.scroll_to_sel = true;
            }
        }
    }
    if enter || ctrl_enter {
        let item = {
            let ps = app.palette.as_ref().unwrap();
            ps.items().nth(ps.sel).cloned()
        };
        if let Some(item) = item {
            app.palette = None;
            run(app, &item, ctrl_enter);
        }
        return;
    }

    let screen = ctx.content_rect();
    let width = (screen.width() - 80.0).clamp(320.0, 680.0);
    let pos = pos2(screen.center().x - width / 2.0, screen.min.y + 52.0);
    let mut chosen: Option<(Item, bool)> = None;
    let area = egui::Area::new(Id::new("quick-palette"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(p.surface_high)
                .corner_radius(widgets::ui_radius(16))
                .stroke(egui::Stroke::new(1.0, p.outline_variant.gamma_multiply(0.6)))
                .shadow(egui::Shadow { offset: [0, 10], blur: 36, spread: 0, color: p.shadow })
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(width - 16.0);
                    // Input row.
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
                    ui.painter().rect_filled(row, widgets::ui_radius(12), p.surface_lowest);
                    icons::paint(ui.painter(), pos2(row.min.x + 22.0, row.center().y), icons::ICON_SEARCH, 20.0, p.primary);
                    let id = Id::new("quick-palette-input");
                    let ps = app.palette.as_mut().unwrap();
                    let inner = Rect::from_min_max(pos2(row.min.x + 44.0, row.min.y + 4.0), pos2(row.max.x - 10.0, row.max.y - 4.0));
                    let resp = ui.put(
                        inner,
                        TextEdit::singleline(&mut ps.query)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .font(theme::body(15.0))
                            .text_color(p.on_surface)
                            .hint_text(egui::RichText::new(t("Search files, folders and places… (> for commands)")).color(p.on_surface_variant))
                            .horizontal_align(egui::Align::Min).vertical_align(egui::Align::Center)
                            .desired_width(inner.width()),
                    );
                    if ps.focus {
                        ps.focus = false;
                        resp.request_focus();
                        if let Some(mut st) = TextEdit::load_state(ui.ctx(), id) {
                            let n = ps.query.chars().count();
                            st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(n))));
                            st.store(ui.ctx(), id);
                        }
                    } else if !resp.has_focus() {
                        resp.request_focus();
                    }
                    if resp.changed() {
                        ps.sel = 0;
                    }
                    ui.add_space(6.0);
                    // Results.
                    let sel = ps.sel;
                    let scroll_to = std::mem::take(&mut ps.scroll_to_sel);
                    let items: Vec<Item> = ps.items().cloned().collect();
                    let local_len = ps.local.len();
                    let index_end = local_len + ps.index.len();
                    let pc_status = pc_status_text(ps);
                    if items.is_empty() {
                        let msg = if ps.query.trim().is_empty() { "" } else { t("No results") };
                        if !msg.is_empty() {
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new(msg).color(p.on_surface_variant));
                            ui.add_space(6.0);
                        }
                    }
                    let headers = (items.len() > local_len && local_len > 0) as usize + (items.len() > index_end) as usize;
                    let list_h = (items.len() as f32 * 44.0 + headers as f32 * 22.0).min(430.0);
                    egui::ScrollArea::vertical()
                        .max_height(430.0)
                        .min_scrolled_height(list_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (k, it) in items.iter().enumerate() {
                            if k == local_len && k > 0 && k < index_end {
                                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                                ui.painter().text(pos2(r.min.x + 12.0, r.center().y), Align2::LEFT_CENTER, t("Search index"), theme::semibold(11.0), p.on_surface_variant);
                            }
                            if k == index_end {
                                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                                ui.painter().text(pos2(r.min.x + 12.0, r.center().y), Align2::LEFT_CENTER, t("Everywhere on this PC"), theme::semibold(11.0), p.on_surface_variant);
                            }
                            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
                            let selected = k == sel;
                            if selected {
                                ui.painter().rect_filled(r, widgets::ui_radius(10), p.secondary_container);
                            } else if resp.hovered() {
                                ui.painter().rect_filled(r, widgets::ui_radius(10), p.hover());
                            }
                            if scroll_to && selected {
                                resp.scroll_to_me(None);
                            }
                            icons::paint(ui.painter(), pos2(r.min.x + 22.0, r.center().y), it.icon, 20.0, it.color.unwrap_or(p.on_surface_variant));
                            let right_w = 110.0;
                            let tw = r.width() - 44.0 - right_w;
                            let fg = if selected { p.on_secondary_container } else { p.on_surface };
                            if it.subtitle.is_empty() {
                                let g = widgets::elided(ui, &it.title, theme::body(13.5), fg, tw, 1);
                                ui.painter().galley(pos2(r.min.x + 44.0, r.center().y - g.size().y / 2.0), g, fg);
                            } else {
                                let g = widgets::elided(ui, &it.title, theme::body(13.5), fg, tw, 1);
                                ui.painter().galley(pos2(r.min.x + 44.0, r.min.y + 5.0), g, fg);
                                let g = widgets::elided(ui, &it.subtitle, theme::body(11.5), p.on_surface_variant, tw, 1);
                                ui.painter().galley(pos2(r.min.x + 44.0, r.min.y + 24.0), g, p.on_surface_variant);
                            }
                            let label = if selected { format!("{}  ↵", it.kind) } else { it.kind.to_string() };
                            ui.painter().text(pos2(r.max.x - 12.0, r.center().y), Align2::RIGHT_CENTER, label, theme::body(11.5), p.on_surface_variant);
                            if resp.clicked() {
                                chosen = Some((it.clone(), ui.input(|i| i.modifiers.command)));
                            }
                        }
                    });
                    // Background whole-PC search status.
                    if let Some((text, running)) = pc_status {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            if running {
                                ui.add(egui::Spinner::new().size(12.0).color(p.primary));
                                ui.ctx().request_repaint_after(Duration::from_millis(120));
                            } else {
                                icons::paint(ui.painter(), ui.cursor().min + vec2(6.0, 8.0), icons::ICON_CHECK, 14.0, p.primary);
                                ui.add_space(14.0);
                            }
                            let g = widgets::elided(ui, &text, theme::body(11.5), p.on_surface_variant, ui.available_width() - 8.0, 1);
                            let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                            ui.painter().galley(r.min, g, p.on_surface_variant);
                        });
                    }
                    // Footer.
                    ui.add_space(4.0);
                    let hint = format!(
                        "↑↓ {}   ↵ {}   Ctrl+↵ {}   Échap/Esc {}",
                        t("Navigate"),
                        t("Open"),
                        t("Open file location"),
                        t("Close")
                    );
                    ui.label(egui::RichText::new(hint).font(theme::body(11.0)).color(p.on_surface_variant));
                });
        });
    if let Some((item, alt)) = chosen {
        app.palette = None;
        run(app, &item, alt);
        return;
    }
    // Click outside closes.
    let outside = ctx.input(|i| {
        i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|pp| !area.response.rect.contains(pp))
    });
    if outside {
        app.palette = None;
    }
}
