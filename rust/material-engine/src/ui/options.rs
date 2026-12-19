//! Options dialog, organized in tabs like Windows "Folder Options"
//! (General / View / Search) plus Navigation, Copy, Appearance and Advanced.
//! Changes apply live; "Restore defaults" resets the current tab and
//! "Revert" restores the settings as they were when the dialog opened.

use crate::app::{App, Cmd};
use crate::i18n::{t, Lang};
use crate::model::ViewMode;
use crate::settings::{Accent, CornerStyle, CopyEngine, OptCat, StartPage, ThemePref, WindowEffectMode, WindowEffectSettings, ACCENTS};
use crate::ui::icons::{self, Icon};
use crate::ui::{theme, widgets};
use crate::util;
use egui::{Id, pos2, vec2, Color32, Sense, Stroke, Ui};

/// Tab names whose usual translation would be a verb ("Afficher", "Copier").
fn fr_or(en: &'static str, fr: &'static str) -> &'static str {
    if crate::i18n::lang() == Lang::Fr {
        fr
    } else {
        en
    }
}

fn cat_label(c: OptCat) -> (&'static str, Icon) {
    match c {
        OptCat::General => (t("General"), icons::ICON_TUNE),
        OptCat::View => (fr_or("View", "Affichage"), icons::ICON_VISIBILITY),
        OptCat::Navigation => (t("Navigation"), icons::ICON_VIEW_SIDEBAR),
        OptCat::Search => (fr_or("Search", "Recherche"), icons::ICON_SEARCH),
        OptCat::Copy => (fr_or("Copy", "Copie"), icons::ICON_FILE_COPY),
        OptCat::Appearance => (t("Appearance"), icons::ICON_PALETTE),
        OptCat::Advanced => (t("Advanced"), icons::ICON_SETTINGS),
    }
}

/// Material radio button row.
fn radio(ui: &mut Ui, selected: bool, label: &str, enabled: bool) -> bool {
    let p = widgets::pal();
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, 32.0), if enabled { Sense::click() } else { Sense::hover() });
    if enabled && resp.hovered() {
        ui.painter().rect_filled(r, widgets::ui_radius(8), p.hover());
    }
    let c = pos2(r.min.x + 16.0, r.center().y);
    let col = if !enabled { p.on_surface.gamma_multiply(0.38) } else if selected { p.primary } else { p.on_surface_variant };
    ui.painter().circle_stroke(c, 8.0, Stroke::new(2.0, col));
    if selected {
        ui.painter().circle_filled(c, 4.5, col);
    }
    let fg = if enabled { p.on_surface } else { p.on_surface.gamma_multiply(0.38) };
    let g = widgets::elided(ui, label, theme::body(13.5), fg, w - 44.0, 2);
    ui.painter().galley(pos2(r.min.x + 34.0, r.center().y - g.size().y / 2.0), g, fg);
    enabled && resp.clicked()
}

/// Switch row; `invert` shows the opposite of the stored value (Windows
/// wording such as "Hide extensions for known file types").
fn switch(ui: &mut Ui, label: &str, value: &mut bool, invert: bool) {
    let mut v = if invert { !*value } else { *value };
    if widgets::switch_row(ui, label, &mut v) {
        *value = if invert { !v } else { v };
    }
}

fn group(ui: &mut Ui, title: &str) {
    ui.add_space(8.0);
    widgets::section_title(ui, title);
    ui.add_space(2.0);
}

fn note(ui: &mut Ui, text: &str) {
    let p = widgets::pal();
    // Word wrap (paths use `path_note`).
    let g = widgets::elided(ui, text, theme::body(12.0), p.on_surface_variant, ui.available_width(), 4);
    let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
    ui.painter().galley(r.min, g, p.on_surface_variant);
}

fn path_note(ui: &mut Ui, text: &str) {
    let p = widgets::pal();
    let g = widgets::wrapped(ui, text, theme::body(12.0), p.on_surface_variant, ui.available_width(), 4);
    let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
    ui.painter().galley(r.min, g, p.on_surface_variant);
}

fn segmented<T: PartialEq + Copy>(ui: &mut Ui, label: &str, value: &mut T, choices: &[(T, &str)]) {
    ui.horizontal(|ui| {
        ui.set_min_height(36.0);
        ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for (v, l) in choices.iter().rev() {
                let sel = *value == *v;
                let variant = if sel { widgets::Variant::Tonal } else { widgets::Variant::Text };
                if widgets::pill_button(ui, None, l, false, true, variant).clicked() {
                    *value = *v;
                }
            }
        });
    });
}

pub fn show(app: &mut App, ui: &mut Ui) -> bool {
    let p = app.pal;
    let mut close = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(icons::ICON_TUNE.codepoint).font(icons::font(icons::ICON_TUNE, 24.0)).color(p.primary));
        ui.label(egui::RichText::new(t("Options")).font(theme::semibold(20.0)).color(p.on_surface));
    });
    ui.add_space(8.0);

    // Tabs.
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    ui.painter().hline(bar.x_range(), bar.max.y - 0.5, Stroke::new(1.0, p.outline_variant));
    let n = OptCat::ALL.len() as f32;
    let tw = bar.width() / n;
    for (i, c) in OptCat::ALL.iter().enumerate() {
        let r = egui::Rect::from_min_size(pos2(bar.min.x + tw * i as f32, bar.min.y), vec2(tw, bar.height()));
        let resp = ui.interact(r, egui::Id::new(("opt-tab", i)), Sense::click());
        let active = app.options_tab == *c;
        if resp.hovered() {
            ui.painter().rect_filled(r.shrink2(vec2(2.0, 2.0)), widgets::ui_radius(8), p.hover());
        }
        let (label, icon) = cat_label(*c);
        let fg = if active { p.primary } else { p.on_surface_variant };
        icons::paint(ui.painter(), pos2(r.center().x, r.min.y + 13.0), icon, 18.0, fg);
        let g = widgets::elided_centered(ui, label, if active { theme::semibold(12.0) } else { theme::body(12.0) }, fg, tw - 4.0, 1);
        ui.painter().galley(pos2(widgets::center_x(&g, r.center().x), r.min.y + 24.0), g, fg);
        if active {
            let ind = egui::Rect::from_min_max(pos2(r.center().x - 24.0, r.max.y - 3.0), pos2(r.center().x + 24.0, r.max.y));
            ui.painter().rect_filled(ind, 2, p.primary);
        }
        if resp.clicked() {
            app.options_tab = *c;
        }
    }
    ui.add_space(6.0);

    let before = app.s.clone();
    let body_h = (ui.available_height() - 64.0).clamp(180.0, 700.0);
    // Size from the current parent window; the ScrollArea reflows whenever
    // the main window is resized while Settings remains open.
    ui.allocate_ui(vec2(ui.available_width(), body_h), |ui| {
        ui.set_min_height(body_h);
        // Use a solid, allocated scrollbar lane. The default egui scrollbar is
        // floating with zero allocated width, which made the narrow thumb
        // difficult to hit in this fixed-height Settings dialog.
        {
            let scroll = &mut ui.spacing_mut().scroll;
            *scroll = egui::style::ScrollStyle::solid();
            scroll.bar_width = 14.0;
            scroll.handle_min_length = 38.0;
            scroll.bar_inner_margin = 2.0;
            scroll.bar_outer_margin = 2.0;
            scroll.foreground_color = true;
        }
        egui::ScrollArea::vertical()
            .id_salt(("options-scroll", app.options_tab as u8))
            .min_scrolled_height(body_h)
            .max_height(body_h)
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .scroll_source(egui::scroll_area::ScrollSource {
                scroll_bar: true,
                drag: egui::scroll_area::DragScroll::Never,
                mouse_wheel: true,
            })
            .show(ui, |ui| {
                match app.options_tab {
                    OptCat::General => general(app, ui),
                    OptCat::View => view(app, ui),
                    OptCat::Navigation => navigation(app, ui),
                    OptCat::Search => search(app, ui),
                    OptCat::Copy => copy(app, ui),
                    OptCat::Appearance => appearance(app, ui),
                    OptCat::Advanced => advanced(app, ui),
                }
                ui.add_space(8.0);
            });
    });
    if app.s != before {
        app.settings_changed(&before);
    }

    // Footer: defaults (current tab), revert (everything since opening), close.
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let can_default = true;
        let r = widgets::pill_button(ui, Some(icons::ICON_RESTART_ALT), t("Restore defaults"), false, can_default, widgets::Variant::Outlined)
            .on_hover_text(t("Restores the default values of this tab"));
        if r.clicked() {
            let old = app.s.clone();
            app.s.reset_category(app.options_tab);
            app.settings_changed(&old);
        }
        let can_revert = app.options_snapshot.as_ref().is_some_and(|snap| *snap != app.s);
        let r = widgets::pill_button(ui, Some(icons::ICON_UNDO), t("Revert"), false, can_revert, widgets::Variant::Outlined)
            .on_hover_text(t("Cancels every change made since this window was opened"));
        if r.clicked() {
            if let Some(snap) = app.options_snapshot.clone() {
                let old = std::mem::replace(&mut app.s, snap);
                app.settings_changed(&old);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::filled_button(ui, t("Close")).clicked() {
                close = true;
            }
        });
    });
    !close
}

fn general(app: &mut App, ui: &mut Ui) {
    let s = &mut app.s;
    group(ui, t("Open File Explorer to"));
    if radio(ui, s.start_page == StartPage::Home, t("Home"), true) {
        s.start_page = StartPage::Home;
    }
    if radio(ui, s.start_page == StartPage::ThisPc, t("This PC"), true) {
        s.start_page = StartPage::ThisPc;
    }
    group(ui, t("Browse folders"));
    if radio(ui, !s.open_folders_new_window, t("Open each folder in the same window"), true) {
        s.open_folders_new_window = false;
    }
    if radio(ui, s.open_folders_new_window, t("Open each folder in its own window"), true) {
        s.open_folders_new_window = true;
    }
    group(ui, t("Click items as follows"));
    if radio(ui, s.single_click, t("Single-click to open an item (point to select)"), true) {
        s.single_click = true;
    }
    if radio(ui, !s.single_click, t("Double-click to open an item (single-click to select)"), true) {
        s.single_click = false;
    }
    group(ui, t("Privacy"));
    switch(ui, t("Show recently used files"), &mut s.show_recent, false);
    ui.horizontal(|ui| {
        ui.label(t("Clear File Explorer history"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::outlined_button(ui, t("Clear")).clicked() {
                app.cmds.push(Cmd::ClearRecent);
                app.toast(t("History cleared"));
            }
        });
    });
    let s = &mut app.s;
    group(ui, t("Startup"));
    switch(ui, t("Restore previous tabs at startup"), &mut s.restore_tabs, false);
    group(ui, t("Delete"));
    switch(ui, t("Display delete confirmation dialog"), &mut s.confirm_delete, false);
    group(ui, t("Quick access"));
    note(ui, t("Pinned folders go to Quick access, pinned files to the favorites bar."));
    ui.add_space(4.0);
    let r = widgets::pill_button(ui, Some(icons::ICON_PUSH_PIN), t("Import pinned items from Windows Explorer"), false, cfg!(windows), widgets::Variant::Outlined);
    if r.clicked() {
        app.cmds.push(Cmd::ImportExplorerPins);
    }
    if !cfg!(windows) {
        r.on_disabled_hover_text(t("Only available on Windows"));
    }
    default_file_manager(app, ui);
}

/// Replace Windows Explorer (folders, drives, Win+E, "Show in folder") or
/// give them back; per user, or for every user with administrator rights.
fn default_file_manager(app: &mut App, ui: &mut Ui) {
    use crate::platform::DefaultScope;
    let p = app.pal;
    let can = crate::platform::can_be_default_file_manager();
    group(ui, t("Default file manager"));
    let id = Id::new("myexplorer-default-file-manager-state");
    let now = ui.input(|i| i.time);
    let state: Option<(f64, Option<bool>)> = ui.ctx().data(|d| d.get_temp(id));
    let scope: Option<bool> = match state {
        Some((at, v)) if now - at < 0.75 => v,
        _ => {
            let v = crate::platform::default_file_manager().map(|(_, sc)| sc == DefaultScope::Machine);
            ui.ctx().data_mut(|d| d.insert_temp(id, (now, v)));
            v
        }
    };
    let is_default = scope.is_some();
    let mut enabled = is_default;
    if widgets::switch_row(ui, t("Use MyExplorer as the default for folders, drives and This PC"), &mut enabled) && can {
        app.cmds.push(Cmd::DefaultFileManager { set: enabled, machine: false });
        ui.ctx().data_mut(|d| d.remove::<(f64, Option<bool>)>(id));
    }
    let status = match scope {
        Some(false) => t("Enabled for this Windows user. Turning the switch off restores the saved Windows Explorer handlers."),
        Some(true) => t("Enabled for every user. Turning the switch off restores the saved machine-wide handlers."),
        None => t("Off — Windows Explorer keeps the original folder and drive handlers."),
    };
    ui.label(egui::RichText::new(status).font(theme::body(12.5)).color(p.on_surface_variant));
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let r = widgets::pill_button(
            ui,
            Some(icons::ICON_ADMIN_PANEL_SETTINGS),
            t("Enable for every user…"),
            false,
            can && scope != Some(true),
            widgets::Variant::Outlined,
        );
        if r.clicked() {
            app.cmds.push(Cmd::DefaultFileManager { set: true, machine: true });
            ui.ctx().data_mut(|d| d.remove::<(f64, Option<bool>)>(id));
        }
        let r = widgets::pill_button(
            ui,
            Some(icons::ICON_UNDO),
            t("Restore Windows Explorer now"),
            false,
            can && is_default,
            widgets::Variant::Text,
        );
        if r.clicked() {
            app.cmds.push(Cmd::DefaultFileManager { set: false, machine: false });
            ui.ctx().data_mut(|d| d.remove::<(f64, Option<bool>)>(id));
        }
        if !can { r.on_disabled_hover_text(t("Only available on Windows")); }
    });
    note(ui, t("MyExplorer stores the previous handler values and restores them when switched off. Windows may still use explorer.exe for shell-owned surfaces such as the taskbar and Start menu."));
}

fn view(app: &mut App, ui: &mut Ui) {
    let s = &mut app.s;
    group(ui, t("Folder views"));
    ui.horizontal(|ui| {
        ui.set_min_height(36.0);
        ui.label(t("Default view for folders"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::ComboBox::from_id_salt("default-view")
                .selected_text(s.default_view.label())
                .width(200.0)
                .show_ui(ui, |ui| {
                    for m in ViewMode::ALL {
                        ui.selectable_value(&mut s.default_view, m, m.label());
                    }
                });
        });
    });
    group(ui, t("Files and folders"));
    switch(ui, t("Show hidden files, folders and drives"), &mut s.show_hidden, false);
    switch(ui, t("Hide protected operating system files"), &mut s.show_protected_os, true);
    switch(ui, t("Hide extensions for known file types"), &mut s.show_extensions, true);
    switch(ui, t("Use check boxes to select items"), &mut s.checkboxes, false);
    switch(ui, t("Decrease space between items (compact view)"), &mut s.compact, false);
    switch(ui, t("Always show icons, never thumbnails"), &mut s.thumbnails, true);
    switch(ui, t("Display file icon on thumbnails"), &mut s.file_icon_on_thumbs, false);
    switch(ui, t("Show previews of pictures in folder icons"), &mut s.folder_previews, false);
    if cfg!(windows) {
        switch(ui, t("Use system file icons"), &mut s.system_icons, false);
        if s.system_icons {
            ui.indent("system-icons-winrar-option", |ui| {
                switch(ui, t("Open archive files with WinRAR"), &mut s.open_archives_with_winrar, false);
                note(ui, t("Supported archive files open in WinRAR instead of the built-in archive browser. WinRAR must be installed."));
            });
        }
    }
    switch(ui, t("Display the full path in the title bar"), &mut s.full_path_in_title, false);
    switch(ui, t("Show drive letters"), &mut s.show_drive_letters, false);
    switch(ui, t("Hide empty drives"), &mut s.hide_empty_drives, false);
    switch(ui, t("Show pop-up description for folder and desktop items"), &mut s.show_tooltips, false);
    switch(ui, t("Show preview handlers in preview pane"), &mut s.preview_handlers, false);
    switch(ui, t("Show status bar"), &mut s.show_status_bar, false);
    switch(ui, t("Show encrypted or compressed NTFS files in color"), &mut s.color_compressed, false);
    group(ui, t("When typing into list view"));
    if radio(ui, !s.typing_selects, t("Automatically type into the Search Box"), true) {
        s.typing_selects = false;
    }
    if radio(ui, s.typing_selects, t("Select the typed item in the view"), true) {
        s.typing_selects = true;
    }
}

fn navigation(app: &mut App, ui: &mut Ui) {
    let s = &mut app.s;
    group(ui, t("Navigation pane"));
    switch(ui, t("Show the navigation pane"), &mut s.nav_pane, false);
    switch(ui, t("Show favorites at the top"), &mut s.fav_bar, false);
    switch(ui, t("Expand to open folder"), &mut s.expand_to_open_folder, false);
    note(ui, t("Favorites are added with a right-click on a file or folder > Add to favorites."));
}

fn search(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    {
        let s = &mut app.s;
        group(ui, t("How to search"));
        switch(ui, t("Don't use the index when searching for system files"), &mut s.search_use_index, true);
        group(ui, t("When searching non-indexed locations"));
        switch(ui, t("Include system directories"), &mut s.search_system_dirs, false);
    }
    group(ui, t("Search index"));
    let st = crate::index::status();
    let status = if let Some(r) = &st.crawling {
        format!("{} {} · {}", t("Indexing"), r.display(), util::format_count(st.crawled as u64))
    } else {
        format!(
            "{} · {} {} · {} {}",
            t("Index ready"),
            util::format_count(st.total as u64),
            t("files indexed"),
            util::format_size(crate::index::memory_size()),
            t("in memory")
        )
    };
    ui.label(egui::RichText::new(status).color(p.on_surface_variant));
    if st.limited {
        ui.label(
            egui::RichText::new(t("Size limit reached: some locations are only partly indexed (searches there walk the disk)."))
                .font(theme::body(12.0))
                .color(p.error),
        );
    }
    ui.add_space(4.0);
    index_limit(app, ui);
    ui.add_space(6.0);
    ui.label(t("Indexed locations"));
    let mut remove = None;
    for (i, r) in app.s.index_roots.iter().enumerate() {
        ui.horizontal(|ui| {
            icons::paint(ui.painter(), ui.cursor().min + vec2(10.0, 12.0), icons::filled(icons::ICON_FOLDER), 18.0, p.folder);
            ui.add_space(24.0);
            let g = widgets::elided(ui, &r.to_string_lossy(), theme::body(13.5), p.on_surface, ui.available_width() - 40.0, 1);
            let (rr, _) = ui.allocate_exact_size(g.size(), Sense::hover());
            ui.painter().galley(rr.min, g, p.on_surface);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::icon_button_sized(ui, icons::ICON_CLOSE, 28.0, 16.0, t("Remove"), true, false).clicked() {
                    remove = Some(i);
                }
            });
        });
    }
    if let Some(i) = remove {
        app.s.index_roots.remove(i);
    }
    if app.s.index_roots.is_empty() {
        note(ui, t("No indexed location: searches walk the disk."));
    }
    ui.add_space(4.0);
    add_index_folder(app, ui);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if let Some(cur) = app.tab().loc.path().map(|x| x.to_path_buf()) {
            if widgets::outlined_button(ui, t("Add current folder")).clicked() {
                let msg = add_index_root(app, cur);
                ui.ctx().data_mut(|d| d.insert_temp(Id::new("index-add-msg"), msg));
            }
        }
        if widgets::outlined_button(ui, t("Rebuild index")).clicked() {
            crate::index::rebuild();
        }
    });
}

/// Adds a folder to the indexed locations; returns an error message if refused.
pub fn add_index_root(app: &mut App, path: std::path::PathBuf) -> Option<String> {
    if !path.is_dir() {
        return Some(format!("{} : {}", t("This folder doesn't exist"), path.display()));
    }
    if let Some(r) = app.s.index_roots.iter().find(|r| util::path_starts_with(&path, r)) {
        return Some(format!("{} ({})", t("Already indexed"), r.display()));
    }
    // A parent folder replaces the folders it contains.
    app.s.index_roots.retain(|r| !util::path_starts_with(r, &path));
    app.s.index_roots.push(path);
    None
}

/// Typed path / Browse... / drives.
fn add_index_folder(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let text_id = Id::new("index-add-text");
    let msg_id = Id::new("index-add-msg");
    let mut text: String = ui.ctx().data(|d| d.get_temp(text_id)).unwrap_or_default();
    let mut msg: Option<String> = ui.ctx().data(|d| d.get_temp(msg_id)).unwrap_or_default();
    let mut add: Option<std::path::PathBuf> = None;
    ui.horizontal(|ui| {
        let browse = crate::platform::has_folder_picker();
        let w = ui.available_width() - if browse { 230.0 } else { 110.0 };
        let resp = ui.add(
            egui::TextEdit::singleline(&mut text)
                .desired_width(w)
                .hint_text(if cfg!(windows) { "D:\\Projets" } else { "~/Projets" }),
        );
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if widgets::filled_button_enabled(ui, t("Add"), !text.trim().is_empty()).clicked() || (enter && !text.trim().is_empty()) {
            add = Some(util::expand_user_path(text.trim()));
        }
        if browse && widgets::outlined_button(ui, t("Browse...")).clicked() {
            if let Some(dir) = crate::platform::pick_folder(t("Folder to index")) {
                add = Some(dir);
            }
        }
    });
    // Whole drives.
    let drives: Vec<std::path::PathBuf> = crate::deepsearch::whole_pc_roots()
        .into_iter()
        .filter(|d| !app.s.index_roots.iter().any(|r| util::paths_equal(r, d)))
        .collect();
    if !drives.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(t("Whole drive:")).font(theme::body(12.0)).color(p.on_surface_variant));
            for d in drives {
                let label = format!("+ {}", d.display());
                if widgets::pill_button(ui, Some(icons::ICON_HARD_DRIVE), &label, false, true, widgets::Variant::Text).clicked() {
                    add = Some(d);
                }
            }
        });
    }
    if let Some(path) = add {
        msg = add_index_root(app, path);
        if msg.is_none() {
            text.clear();
        }
    }
    if let Some(m) = &msg {
        ui.label(egui::RichText::new(m).font(theme::body(12.0)).color(p.error));
    }
    ui.ctx().data_mut(|d| {
        d.insert_temp(text_id, text);
        d.insert_temp(msg_id, msg);
    });
}

/// Maximum size of the index, typed in MB.
fn index_limit(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let mut limited = app.s.index_max_mb > 0;
    if widgets::switch_row(ui, t("Limit the size of the index"), &mut limited) {
        app.s.index_max_mb = if limited { 256 } else { 0 };
    }
    if app.s.index_max_mb == 0 {
        return;
    }
    let id = Id::new("index-max-mb");
    let mut text: String = ui
        .ctx()
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| app.s.index_max_mb.to_string());
    let mut invalid = false;
    ui.horizontal(|ui| {
        ui.set_min_height(34.0);
        ui.label(t("Maximum size"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(t("MB"));
            let resp = ui.add(egui::TextEdit::singleline(&mut text).desired_width(90.0).horizontal_align(egui::Align::Max).vertical_align(egui::Align::Center));
            let commit = resp.lost_focus() || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            match text.trim().replace([' ', '\u{a0}'], "").parse::<u64>() {
                Ok(v) if (8..=1_048_576).contains(&v) => {
                    if commit && v != app.s.index_max_mb {
                        app.s.index_max_mb = v;
                    }
                }
                _ => invalid = !text.trim().is_empty(),
            }
            if !resp.has_focus() && !invalid {
                text = app.s.index_max_mb.to_string();
            }
        });
    });
    if invalid {
        ui.label(egui::RichText::new(t("Enter a number of MB between 8 and 1048576.")).font(theme::body(12.0)).color(p.error));
    }
    let entries = app.s.index_max_mb * 1_000_000 / 70;
    note(
        ui,
        &format!(
            "{} {} {}. {}",
            t("Approximately"),
            util::format_count(entries),
            t("files and folders"),
            t("The index is rebuilt when the limit changes.")
        ),
    );
    ui.ctx().data_mut(|d| d.insert_temp(id, text));
}

fn copy(app: &mut App, ui: &mut Ui) {
    let win = crate::platform::has_shell_transfer();
    let s = &mut app.s;
    group(ui, t("Copy engine"));
    if radio(ui, s.copy_engine == CopyEngine::Builtin, t("Built-in engine (pause, resume, verify, retry failed files)"), true) {
        s.copy_engine = CopyEngine::Builtin;
    }
    if radio(ui, s.copy_engine == CopyEngine::Windows, t("Windows engine (same dialogs as File Explorer)"), win) {
        s.copy_engine = CopyEngine::Windows;
    }
    if !win {
        note(ui, t("The Windows engine is only available on Windows."));
    }
    let builtin = s.copy_engine == CopyEngine::Builtin;
    group(ui, t("Built-in engine"));
    ui.add_enabled_ui(builtin, |ui| {
        switch(ui, t("Verify files after copying (CRC32)"), &mut s.copy_verify, false);
        switch(ui, t("On error, skip the file and continue (retry at the end)"), &mut s.copy_skip_errors, false);
        switch(ui, t("Queue transfers (one at a time)"), &mut s.copy_queue, false);
        switch(ui, t("Keep modification dates"), &mut s.copy_keep_dates, false);
        switch(ui, t("Resume interrupted transfers at next start"), &mut s.copy_resume, false);
        segmented(
            ui,
            t("Buffer size"),
            &mut s.copy_buffer_kb,
            &[(1024, "1 Mo"), (4096, "4 Mo"), (16384, "16 Mo"), (65536, "64 Mo")],
        );
    });
    note(ui, t("During a transfer: pause / resume, skip the current file, cancel, and see the list of files. Failed files can be retried at the end."));
}

fn window_effect_profile(
    ui: &mut Ui,
    label: &str,
    id: &'static str,
    profile: &mut WindowEffectSettings,
) {
    group(ui, label);
    ui.horizontal(|ui| {
        ui.label(t("Effect"));
        egui::ComboBox::from_id_salt(id)
            .selected_text(t(profile.mode.label()))
            .width(ui.available_width() - 4.0)
            .show_ui(ui, |ui| {
                for mode in WindowEffectMode::ALL {
                    ui.selectable_value(&mut profile.mode, mode, t(mode.label()));
                }
            });
    });
    if profile.mode == WindowEffectMode::Colors {
        ui.horizontal(|ui| {
            ui.label(t("Colors"));
            let [r, g, b, a] = profile.solid_color;
            let mut color = Color32::from_rgba_unmultiplied(r, g, b, a);
            if ui.color_edit_button_srgba(&mut color).changed() {
                profile.solid_color = crate::settings::unpremultiply_rgba([
                    color.r(), color.g(), color.b(), color.a(),
                ]);
            }
            ui.label(format!("#{:02X}{:02X}{:02X}{:02X}", color.r(), color.g(), color.b(), color.a()));
        });
    }
}

fn appearance(app: &mut App, ui: &mut Ui) {
    // Split Appearance into explicit sub-pages so themes, accent/surfaces, and
    // fonts are discoverable and do not become one long, mixed settings list.
    let tabs = [(0u8, t("Themes")), (1u8, t("Appearance")), (2u8, t("Fonts"))];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (idx, label) in tabs {
            let selected = app.appearance_tab == idx;
            let variant = if selected { widgets::Variant::Tonal } else { widgets::Variant::Outlined };
            if widgets::pill_button(ui, None, label, false, true, variant).clicked() {
                app.appearance_tab = idx;
            }
        }
    });
    ui.add_space(4.0);

    match app.appearance_tab {
        0 => {
            group(ui, t("Theme"));
            segmented(
                ui,
                t("Color scheme"),
                &mut app.s.theme,
                &[(ThemePref::Default, t("Default")), (ThemePref::Light, t("Light")), (ThemePref::Dark, t("Dark"))],
            );
            note(ui, t("Default follows the operating system theme. Light and Dark force the selected scheme."));
            let p = app.pal;
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                for (name, bg, fg) in [
                    (t("Default"), p.bg, p.on_surface),
                    (t("Light"), Color32::from_rgb(0xF4, 0xF6, 0xFA), Color32::from_rgb(0x20, 0x25, 0x2E)),
                    (t("Dark"), Color32::from_rgb(0x18, 0x1A, 0x20), Color32::from_rgb(0xEA, 0xEC, 0xF0)),
                ] {
                    egui::Frame::new()
                        .fill(bg)
                        .stroke(Stroke::new(1.0, p.outline_variant))
                        .corner_radius(widgets::ui_radius(10))
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_min_width(106.0);
                            ui.label(egui::RichText::new("Aa  MyExplorer").color(fg).strong());
                            ui.label(egui::RichText::new(name).color(fg));
                        });
                }
            });
        }
        1 => {
            let p = app.pal;
            group(ui, t("Accent color"));
            ui.horizontal(|ui| {
                ui.set_min_height(36.0);
                ui.label(t("Accent color"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for &(r, g, b) in ACCENTS.iter().rev() {
                        let selected = app.s.accent == Accent::Rgb(r, g, b);
                        let (rect, response) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                        ui.painter().circle_filled(rect.center(), 12.0, Color32::from_rgb(r, g, b));
                        if selected {
                            ui.painter().circle_stroke(rect.center(), 12.5, Stroke::new(2.5, p.on_surface));
                        }
                        if response.clicked() { app.s.accent = Accent::Rgb(r, g, b); }
                    }
                    if cfg!(windows) {
                        let selected = app.s.accent == Accent::System;
                        let variant = if selected { widgets::Variant::Tonal } else { widgets::Variant::Text };
                        if widgets::pill_button(ui, Some(icons::ICON_PALETTE), "Windows", false, true, variant).clicked() {
                            app.s.accent = Accent::System;
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                let selected = app.s.accent == Accent::Automatic;
                let variant = if selected { widgets::Variant::Tonal } else { widgets::Variant::Outlined };
                if widgets::pill_button(ui, None, t("Automatic"), false, true, variant).clicked() {
                    app.s.accent = Accent::Automatic;
                }
                ui.add_space(8.0);
                let seed = theme::seed_color(app.s.accent, p.dark);
                let mut custom = Color32::from_rgb(seed[0], seed[1], seed[2]);
                ui.label(t("Custom"));
                if ui.color_edit_button_srgba(&mut custom).changed() {
                    app.s.accent = Accent::Rgb(custom.r(), custom.g(), custom.b());
                }
            });
            note(ui, t("Windows matches the Windows accent; Automatic uses a muted black or white accent based on the active theme."));
            segmented(
                ui,
                t("Language"),
                &mut app.s.lang,
                &[(None, t("Automatic")), (Some(Lang::En), "English"), (Some(Lang::Fr), "Français")],
            );
            segmented(ui, t("UI scale"), &mut app.s.ui_scale, &[(0.9, "100%"), (1.0, "110%"), (1.1, "120%"), (1.25, "140%")]);
            group(ui, t("Window and surfaces"));
            segmented(
                ui, t("Corner style"), &mut app.s.corner_style,
                &[(CornerStyle::Default, t("Default")), (CornerStyle::Rounded, t("Rounded")), (CornerStyle::Square, t("Square"))],
            );
            note(ui, t("Default follows the installed Windows version: rounded corners on Windows 11 and square corners on Windows 10."));
            group(ui, t("Window effects"));
            window_effect_profile(ui, t("Dark mode"), "myexplorer-dark-window-effect", &mut app.s.dark_window_effect);
            window_effect_profile(ui, t("Light mode"), "myexplorer-light-window-effect", &mut app.s.light_window_effect);
            note(ui, t("Window effects are based on Flutter Acrylic: Disabled, Solid, Colors, Transparent, Aero and Acrylic. Solid restores the plugin's native gradient effect with the original Dark/Light tint; Colors keeps MyExplorer's custom color picker. Acrylic uses the native Windows acrylic effect where supported (Windows 10 version 1803 or later); older systems fall back to Aero. Effects apply only to the MyExplorer window. Mica and Tabbed are not included."));
        }
        _ => {
            use crate::settings::FontFamilyChoice;
            group(ui, t("Font family"));
            let before = app.s.font_family;
            egui::ComboBox::from_id_salt("myexplorer-font-family")
                .selected_text(app.s.font_family.label())
                .width(ui.available_width() - 8.0)
                .show_ui(ui, |ui| {
                    for family in FontFamilyChoice::ALL {
                        ui.selectable_value(&mut app.s.font_family, family, family.label());
                    }
                });
            if before != app.s.font_family {
                app.fonts_dirty = true;
                app.force_theme_refresh();
            }
            note(ui, t("Choose the typeface used across file names, paths, menus, and Settings. The sample below uses the selected font."));
            group(ui, t("Fonts and rendering"));
            text_rendering(app, ui);
            let p = app.pal;
            ui.add_space(4.0);
            egui::Frame::new()
                .fill(p.surface_lowest)
                .stroke(Stroke::new(1.0, p.outline_variant))
                .corner_radius(widgets::ui_radius(12))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(egui::RichText::new("MyExplorer — Documents and Downloads").font(theme::semibold(20.0)).color(p.on_surface));
                    ui.label(egui::RichText::new("The quick brown fox jumps over the lazy dog 0123456789").font(theme::body(15.0)).color(p.on_surface));
                    ui.label(egui::RichText::new("C:\\Users\\Public\\Documents\\Example folder").font(theme::body(12.0)).color(p.on_surface_variant));
                });
        }
    }
}

fn advanced(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    updates(app, ui);
    group(ui, t("Database"));
    let db_path = crate::db::path().map(|p| p.display().to_string()).unwrap_or_default();
    path_note(ui, &format!("{} ({})", db_path, util::format_size(crate::db::db_file_size())));
    group(ui, t("Cache"));
    ui.label(egui::RichText::new(format!("{} {}", util::format_count(app.thumb_count.max(0) as u64), t("thumbnails cached"))).color(p.on_surface_variant));
    ui.add_space(4.0);
    if widgets::outlined_button(ui, t("Clear thumbnail cache")).clicked() {
        crate::db::send(crate::db::DbCmd::ClearThumbs);
        crate::thumbs::clear_memory();
        app.thumb_count = 0;
    }
    group(ui, t("About"));
    note(ui, &format!("MyExplorer {}", env!("CARGO_PKG_VERSION")));
}

/// Updates from the GitHub releases.
fn updates(app: &mut App, ui: &mut Ui) {
    use crate::updater::{self, State};
    let p = app.pal;
    group(ui, t("Updates"));
    note(ui, &format!("{} {} · github.com/{}", t("Current version"), updater::current_version(), updater::REPO));
    ui.add_space(4.0);
    switch(ui, t("Check for updates automatically"), &mut app.s.update_check, false);
    switch(ui, t("Include pre-releases"), &mut app.s.update_prereleases, false);
    ui.add_space(2.0);
    let st = updater::state();
    ui.horizontal(|ui| {
        let busy = matches!(st, State::Checking { .. } | State::Downloading { .. } | State::Ready { .. });
        if widgets::pill_button(ui, Some(icons::ICON_UPDATE), t("Check for updates"), false, !busy, widgets::Variant::Outlined).clicked() {
            app.s.update_last_check = util::now_unix();
            app.mark_settings_dirty();
            updater::check(true, app.s.update_prereleases, std::time::Duration::ZERO);
        }
        ui.add_space(6.0);
        match &st {
            State::Checking { .. } => {
                ui.add(egui::Spinner::new().size(16.0));
                ui.label(egui::RichText::new(t("Checking...")).color(p.on_surface_variant));
            }
            State::UpToDate => {
                ui.label(egui::RichText::new(t("You have the latest version.")).color(p.on_surface_variant));
            }
            State::Error(e) => {
                let g = widgets::elided(ui, e, theme::body(12.5), p.error, ui.available_width(), 2);
                let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                ui.painter().galley(r.min, g, p.error);
            }
            State::Available { release, .. } => {
                ui.label(egui::RichText::new(format!("{} {}", t("Version available:"), release.version)).color(p.primary));
                if widgets::filled_button(ui, t("Details...")).clicked() {
                    app.cmds.push(Cmd::ShowUpdate);
                }
            }
            State::Downloading { done, total, .. } => {
                ui.label(egui::RichText::new(format!("{} {} / {}", t("Downloading"), util::format_size(*done), util::format_size(*total))).color(p.on_surface_variant));
            }
            State::Ready { .. } | State::Idle => {}
        }
    });
}

fn text_rendering(app: &mut App, ui: &mut Ui) {
    use crate::ui::textrender::TextRendering;
    let p = app.pal;
    group(ui, t("Text rendering"));
    for r in TextRendering::ALL {
        let (label, sub) = match r {
            TextRendering::System => (t("System (Windows settings)"), t("ClearType when it is enabled in Windows, with its contrast")),
            TextRendering::ClearType => ("ClearType", t("Crisp, aligned on pixels, slightly darker")),
            TextRendering::Smooth => (t("Smooth"), t("Softer shapes, sub-pixel positioning")),
            TextRendering::Sharp => (t("Sharp (pixel perfect)"), t("Strongest pixel alignment, like font smoothing off")),
            TextRendering::Unhinted => (t("Unhinted"), t("Shapes exactly as designed, no pixel alignment")),
        };
        if radio(ui, app.s.text_rendering == r, &format!("{label} \u{2014} {sub}"), true) {
            app.s.text_rendering = r;
        }
    }
    // Sample in the current rendering.
    ui.add_space(4.0);
    egui::Frame::new().fill(p.surface_lowest).corner_radius(widgets::ui_radius(10)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(egui::RichText::new("Explorateur de fichiers — Documents  ·  Téléchargements  ·  1 234 Ko").font(theme::body(13.0)).color(p.on_surface));
        ui.label(egui::RichText::new("The quick brown fox jumps over the lazy dog 0123456789").font(theme::body(11.5)).color(p.on_surface_variant));
    });
}
