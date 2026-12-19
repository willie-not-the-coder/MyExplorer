//! Navigation pane: Home, Gallery, pinned folders, This PC tree with drives,
//! Recycle Bin. Folder children are listed asynchronously.

use crate::app::{App, Cmd, DragPayload};
use crate::i18n::t;
use crate::model::Location;
use crate::ui::icons::{self, Icon};
use crate::ui::theme;
use crate::ui::widgets;
use crate::util;
use egui::{pos2, vec2, Color32, Id, Rect, Sense, Stroke, Ui};
use std::path::PathBuf;

struct Row<'a> {
    id: Id,
    depth: usize,
    icon: Icon,
    icon_color: Color32,
    label: &'a str,
    loc: Location,
    expandable: Option<bool>,
    pinned: bool,
    /// Index in the favorites (favorite rows have their own menu).
    fav: Option<usize>,
    /// For favorite files: opened instead of navigated to.
    file: Option<PathBuf>,
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0, p.sidebar_surface);
    egui::ScrollArea::vertical()
        .id_salt("navpane")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            if app.s.fav_bar && !app.s.favorites.is_empty() {
                favorites(app, ui);
                separator(ui);
            }
            let home = t("Home").to_string();
            row(app, ui, Row {
                id: Id::new("nav-home"),
                depth: 0,
                icon: icons::filled(icons::ICON_HOME),
                icon_color: p.primary,
                label: &home,
                loc: Location::Home,
                expandable: None,
                pinned: false,
                fav: None,
                file: None,
            });
            let gallery = t("Gallery").to_string();
            row(app, ui, Row {
                id: Id::new("nav-gallery"),
                depth: 0,
                icon: icons::filled(icons::ICON_PHOTO_LIBRARY),
                icon_color: p.tertiary,
                label: &gallery,
                loc: Location::Gallery,
                expandable: None,
                pinned: false,
                fav: None,
                file: None,
            });
            separator(ui);

            let pins = app.pins.clone();
            for pin in &pins {
                let (icon, color) = match crate::fs::known::kind_of(pin) {
                    Some(k) => (icons::known_icon(k), icons::known_color(k, &p)),
                    None => (icons::filled(icons::ICON_FOLDER), p.folder),
                };
                let label = crate::fs::known::display_name_for(pin).unwrap_or_else(|| util::file_name_of(pin));
                let expanded = app.tree.expanded.contains(pin);
                let has_children = app.tree.children.get(pin).map(|c| !c.is_empty());
                row(app, ui, Row {
                    id: Id::new(("nav-pin", pin)),
                    depth: 0,
                    icon,
                    icon_color: color,
                    label: &label,
                    loc: Location::Folder(pin.clone()),
                    expandable: if has_children == Some(false) { None } else { Some(expanded) },
                    pinned: true,
                    fav: None,
                    file: None,
                });
                if expanded {
                    children(app, ui, pin, 1);
                }
            }
            separator(ui);

            let this_pc = t("This PC").to_string();
            let open = app.tree.this_pc_expanded;
            let r = row(app, ui, Row {
                id: Id::new("nav-thispc"),
                depth: 0,
                icon: icons::filled(icons::ICON_COMPUTER),
                icon_color: p.primary,
                label: &this_pc,
                loc: Location::ThisPc,
                expandable: Some(open),
                pinned: false,
                fav: None,
                file: None,
            });
            if r {
                app.tree.this_pc_expanded = !open;
            }
            if app.tree.this_pc_expanded {
                let drives = app.visible_drives();
                for d in drives {
                    let name = d.display_name();
                    let expanded = app.tree.expanded.contains(&d.path);
                    row(app, ui, Row {
                        id: Id::new(("nav-drive", &d.path)),
                        depth: 1,
                        icon: icons::drive_icon(d.kind),
                        icon_color: p.on_surface_variant,
                        label: &name,
                        loc: Location::Folder(d.path.clone()),
                        expandable: Some(expanded),
                        pinned: false,
                        fav: None,
                        file: None,
                    });
                    if expanded {
                        children(app, ui, &d.path, 2);
                    }
                }
            }
            separator(ui);
            let bin = t("Recycle Bin").to_string();
            row(app, ui, Row {
                id: Id::new("nav-bin"),
                depth: 0,
                icon: icons::filled(icons::ICON_DELETE),
                icon_color: p.on_surface_variant,
                label: &bin,
                loc: Location::RecycleBin,
                expandable: None,
                pinned: false,
                fav: None,
                file: None,
            });
            ui.add_space(12.0);
        });
}

/// Favorites, at the very top, drawn like pinned items (custom color and icon).
fn favorites(app: &mut App, ui: &mut Ui) {
    let favs = app.s.favorites.clone();
    for (i, f) in favs.iter().enumerate() {
        let color = Color32::from_rgb(f.color[0], f.color[1], f.color[2]);
        let is_dir = crate::fs::known::is_dir_cached(&f.path)
            .unwrap_or_else(|| !crate::archive::is_archive(&f.path));
        let loc = if is_dir {
            Location::Folder(f.path.clone())
        } else if crate::archive::is_archive(&f.path) {
            Location::Archive { archive: f.path.clone(), inner: String::new() }
        } else {
            // Not a place: the row opens the file.
            Location::Folder(PathBuf::new())
        };
        let file = (!is_dir && !matches!(loc, Location::Archive { .. })).then(|| f.path.clone());
        let expanded = is_dir && app.tree.expanded.contains(&f.path);
        let has_children = app.tree.children.get(&f.path).map(|c| !c.is_empty());
        row(app, ui, Row {
            id: Id::new(("nav-fav", i, &f.path)),
            depth: 0,
            icon: crate::ui::favbar::icon_by_name(&f.icon),
            icon_color: color,
            label: &f.label,
            loc,
            expandable: if !is_dir || has_children == Some(false) { None } else { Some(expanded) },
            pinned: false,
            fav: Some(i),
            file,
        });
        if expanded {
            children(app, ui, &f.path, 1);
        }
    }
}

fn separator(ui: &mut Ui) {
    let p = widgets::pal();
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0), Sense::hover());
    ui.painter().hline(r.x_range().shrink(16.0), r.center().y, Stroke::new(1.0, p.outline_variant));
}

fn children(app: &mut App, ui: &mut Ui, path: &PathBuf, depth: usize) {
    if depth > 24 {
        return;
    }
    let p = app.pal;
    match app.tree.children.get(path).cloned() {
        None => {
            app.request_tree(path);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            ui.painter().text(
                pos2(r.min.x + 16.0 + depth as f32 * 16.0 + 28.0, r.center().y),
                egui::Align2::LEFT_CENTER,
                "…",
                theme::body(12.0),
                p.on_surface_variant,
            );
        }
        Some(kids) => {
            for k in kids {
                let name = util::file_name_of(&k);
                let expanded = app.tree.expanded.contains(&k);
                let has_children = app.tree.children.get(&k).map(|c| !c.is_empty());
                let (icon, color) = match crate::fs::known::kind_of(&k) {
                    Some(kk) => (icons::known_icon(kk), icons::known_color(kk, &p)),
                    None => (icons::filled(icons::ICON_FOLDER), p.folder),
                };
                row(app, ui, Row {
                    id: Id::new(("nav-dir", &k)),
                    depth,
                    icon,
                    icon_color: color,
                    label: &name,
                    loc: Location::Folder(k.clone()),
                    expandable: if has_children == Some(false) { None } else { Some(expanded) },
                    pinned: false,
                    fav: None,
                    file: None,
                });
                if expanded {
                    children(app, ui, &k, depth + 1);
                }
            }
        }
    }
}

/// Draws one tree row. Returns true when the row was clicked and it has no
/// path (used by "This PC" to toggle).
fn row(app: &mut App, ui: &mut Ui, r: Row) -> bool {
    let p = app.pal;
    let h = if app.s.compact { 28.0 } else { 32.0 };
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let row_rect = rect.shrink2(vec2(8.0, 0.0));
    let current = r.file.is_none() && app.tab().loc.search_root() == &r.loc;
    if current && app.tree.reveal && r.depth > 0 {
        app.tree.reveal = false;
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
    let drag = egui::DragAndDrop::has_payload_of_type::<DragPayload>(ui.ctx());
    let is_drop = drag && resp.contains_pointer() && r.file.is_none() && matches!(r.loc, Location::Folder(_));
    let painter = ui.painter();
    if is_drop {
        painter.rect_filled(row_rect, widgets::ui_radius(16), p.primary_container);
    } else if current {
        painter.rect_filled(row_rect, widgets::ui_radius(16), p.secondary_container);
    } else if resp.hovered() {
        painter.rect_filled(row_rect, widgets::ui_radius(16), p.hover());
    }
    let indent = 12.0 + r.depth as f32 * 16.0;
    let chev_c = pos2(row_rect.min.x + indent + 8.0, rect.center().y);
    let mut chevron_clicked = false;
    if let Some(expanded) = r.expandable {
        let cr = Rect::from_center_size(chev_c, vec2(20.0, 20.0));
        let cresp = ui.interact(cr, r.id.with("chev"), Sense::click());
        let col = if cresp.hovered() { p.on_surface } else { p.on_surface_variant };
        icons::paint(ui.painter(), chev_c, if expanded { icons::ICON_KEYBOARD_ARROW_DOWN } else { icons::ICON_CHEVRON_RIGHT }, 18.0, col);
        if cresp.clicked() {
            chevron_clicked = true;
            if let Location::Folder(path) = &r.loc {
                app.cmds.push(Cmd::ExpandTree(path.clone()));
            }
        }
    }
    let painter = ui.painter();
    let fg = if current { p.on_secondary_container } else { p.on_surface };
    icons::paint(painter, pos2(chev_c.x + 22.0, rect.center().y), r.icon, 19.0, r.icon_color);
    let text_x = chev_c.x + 38.0;
    let max_w = row_rect.max.x - text_x - if r.pinned || r.fav.is_some() { 26.0 } else { 8.0 };
    let font = if current { theme::semibold(13.0) } else { theme::body(13.0) };
    let g = widgets::elided(ui, r.label, font, fg, max_w, 1);
    painter.galley(pos2(text_x, rect.center().y - g.size().y / 2.0), g, fg);
    if r.fav.is_some() && resp.hovered() {
        icons::paint(painter, pos2(row_rect.max.x - 14.0, rect.center().y), icons::filled(icons::ICON_STAR), 14.0, p.on_surface_variant);
    }
    if r.pinned && resp.hovered() {
        icons::paint(painter, pos2(row_rect.max.x - 14.0, rect.center().y), icons::outlined(icons::ICON_PUSH_PIN), 15.0, p.on_surface_variant);
    }

    let mut toggled = false;
    if resp.clicked() && !chevron_clicked && r.file.is_some() {
        app.cmds.push(Cmd::OpenPath(r.file.clone().unwrap_or_default()));
    } else if resp.clicked() && !chevron_clicked {
        if matches!(r.loc, Location::ThisPc) && app.tab().loc == Location::ThisPc {
            toggled = true;
        } else {
            app.cmds.push(Cmd::Navigate(r.loc.clone()));
            if matches!(r.loc, Location::ThisPc) {
                app.tree.this_pc_expanded = true;
            }
        }
    }
    if resp.double_clicked() {
        if let Location::Folder(path) = &r.loc {
            if r.expandable.is_some() {
                app.cmds.push(Cmd::ExpandTree(path.clone()));
            }
        }
    }
    if resp.middle_clicked() && r.file.is_none() {
        app.cmds.push(Cmd::NewTab(Some(r.loc.clone())));
    }
    if r.file.is_none()
        && resp.contains_pointer()
        && (egui::DragAndDrop::has_payload_of_type::<DragPayload>(ui.ctx()) || app.drag_candidate.is_some())
    {
        if let Location::Folder(dest) = &r.loc {
            app.drop_hover_target = Some(dest.clone());
        }
    }
    if let (Some(payload), Location::Folder(dest), None) = (resp.dnd_release_payload::<DragPayload>(), &r.loc, &r.file) {
        app.drag_out_pending = None;
        let copy = crate::ui::content::should_copy_on_drop(
            &payload.paths,
            dest,
            ui.input(|i| i.modifiers),
        );
        app.cmds.push(Cmd::Drop {
            paths: payload.paths.clone(),
            dest: dest.clone(),
            copy,
        });
    }
    if let Some(i) = r.fav {
        favorite_menu(app, &resp, i, r.file.clone(), r.loc.clone());
        return toggled;
    }
    let loc = r.loc.clone();
    let pinned = r.pinned;
    resp.context_menu(|ui| {
        widgets::menu_frame(ui, 240.0);
        if widgets::menu_item(ui, Some(icons::ICON_OPEN_IN_NEW), t("Open"), None, true).clicked() {
            app.cmds.push(Cmd::Navigate(loc.clone()));
        }
        if widgets::menu_item(ui, Some(icons::ICON_TAB), t("Open in new tab"), None, true).clicked() {
            app.cmds.push(Cmd::NewTab(Some(loc.clone())));
        }
        if let Location::Folder(path) = &loc {
            if widgets::menu_item(ui, Some(icons::ICON_WEB_ASSET), t("Open in new window"), None, true).clicked() {
                app.cmds.push(Cmd::NewWindow(Some(path.clone())));
            }
            widgets::menu_separator(ui);
            let is_pinned = pinned || app.pins.iter().any(|x| util::paths_equal(x, path));
            if is_pinned {
                if widgets::menu_item(ui, Some(icons::ICON_PUSH_PIN), t("Unpin from Quick access"), None, true).clicked() {
                    app.cmds.push(Cmd::Unpin(path.clone()));
                }
            } else if widgets::menu_item(ui, Some(icons::ICON_PUSH_PIN), t("Pin to Quick access"), None, true).clicked() {
                app.cmds.push(Cmd::Pin(path.clone()));
            }
            let paste_ok = app.clip.is_some() || app.clipboard_has_files;
            if widgets::menu_item(ui, Some(icons::ICON_CONTENT_PASTE), t("Paste"), None, paste_ok).clicked() {
                app.cmds.push(Cmd::PasteInto(path.clone()));
            }
            if widgets::menu_item(ui, Some(icons::ICON_TERMINAL), t("Open in Terminal"), None, true).clicked() {
                app.cmds.push(Cmd::OpenTerminal(path.clone()));
            }
            if widgets::menu_item(ui, Some(icons::ICON_STAR), t("Add to favorites"), None, true).clicked() {
                app.cmds.push(Cmd::AddFavorite(path.clone()));
            }
            if widgets::menu_item(ui, Some(icons::ICON_MANAGE_SEARCH), t("Index this folder"), None, true).clicked() {
                app.cmds.push(Cmd::IndexFolders(vec![path.clone()]));
            }
            widgets::menu_separator(ui);
            if widgets::menu_item(ui, Some(icons::ICON_INFO), t("Properties"), None, true).clicked() {
                app.cmds.push(Cmd::Properties(vec![path.clone()]));
            }
        } else if matches!(loc, Location::RecycleBin) {
            widgets::menu_separator(ui);
            if widgets::menu_item(ui, Some(icons::ICON_DELETE_FOREVER), t("Empty Recycle Bin"), None, true).clicked() {
                app.cmds.push(Cmd::EmptyTrash);
            }
        }
    });
    toggled
}

fn favorite_menu(app: &mut App, resp: &egui::Response, i: usize, file: Option<PathBuf>, loc: Location) {
    let n = app.s.favorites.len();
    let path = app.s.favorites.get(i).map(|f| f.path.clone()).unwrap_or_default();
    resp.context_menu(|ui| {
        widgets::menu_frame(ui, 240.0);
        if widgets::menu_item(ui, Some(icons::ICON_OPEN_IN_NEW), t("Open"), None, true).clicked() {
            match &file {
                Some(f) => app.cmds.push(Cmd::OpenPath(f.clone())),
                None => app.cmds.push(Cmd::Navigate(loc.clone())),
            }
        }
        if file.is_none() && widgets::menu_item(ui, Some(icons::ICON_TAB), t("Open in new tab"), None, true).clicked() {
            app.cmds.push(Cmd::NewTab(Some(loc.clone())));
        }
        if file.is_some() && widgets::menu_item(ui, Some(icons::ICON_FOLDER_OPEN), t("Open file location"), None, true).clicked() {
            app.cmds.push(Cmd::OpenLocation(path.clone()));
        }
        widgets::menu_separator(ui);
        if widgets::menu_item(ui, Some(icons::ICON_PALETTE), t("Customize..."), None, true).clicked() {
            app.dialog = Some(crate::app::Dialog::EditFavorite(i));
        }
        if widgets::menu_item(ui, Some(icons::ICON_ARROW_UPWARD), t("Move up"), None, i > 0).clicked() {
            app.s.favorites.swap(i, i - 1);
            app.mark_settings_dirty();
        }
        if widgets::menu_item(ui, Some(icons::ICON_ARROW_DOWNWARD), t("Move down"), None, i + 1 < n).clicked() {
            app.s.favorites.swap(i, i + 1);
            app.mark_settings_dirty();
        }
        widgets::menu_separator(ui);
        if widgets::menu_item(ui, Some(icons::ICON_DELETE), t("Remove from favorites"), None, true).clicked() {
            app.cmds.push(Cmd::RemoveFavorite(i));
        }
        if widgets::menu_item(ui, Some(icons::ICON_INFO), t("Properties"), None, true).clicked() {
            app.cmds.push(Cmd::Properties(vec![path.clone()]));
        }
    });
}
