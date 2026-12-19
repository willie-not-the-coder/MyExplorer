//! Address row (navigation buttons, breadcrumb bar, search box) and the
//! command bar (New, Cut, Copy, Paste, Rename, Delete, Sort, View, ...).

use crate::app::{App, Cmd, DragPayload};
use crate::i18n::t;
use crate::model::Location;
use crate::ui::icons;
use crate::ui::menus;
use crate::ui::theme;
use crate::ui::widgets;
use crate::util;
use egui::text::{CCursor, CCursorRange};
use egui::{pos2, vec2, Align2, Color32, Id, Rect, Sense, Stroke, StrokeKind, TextEdit, Ui};
use std::path::{Component, PathBuf};

pub const ADDRESS_HEIGHT: f32 = 39.6;
/// Command toolbar shares the navigation row's height and vertical insets.
pub const COMMAND_HEIGHT: f32 = ADDRESS_HEIGHT;

pub fn address_row(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0, p.address_surface);
    let ti = app.active;
    let (can_back, can_fwd, can_up) = {
        let t = &app.tabs[ti];
        (!t.back.is_empty(), !t.forward.is_empty(), t.loc.parent().is_some())
    };
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 3.6))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 2.0;
    if widgets::icon_button(ui, icons::ICON_ARROW_BACK, &format!("{} (Alt+←)", t("Back")), can_back).clicked() {
        app.cmds.push(Cmd::Back);
    }
    if widgets::icon_button(ui, icons::ICON_ARROW_FORWARD, &format!("{} (Alt+→)", t("Forward")), can_fwd).clicked() {
        app.cmds.push(Cmd::Forward);
    }
    if widgets::icon_button(ui, icons::ICON_ARROW_UPWARD, &format!("{} (Alt+↑)", t("Up")), can_up).clicked() {
        app.cmds.push(Cmd::Up);
    }
    let loading = app.tabs[ti].loading;
    if widgets::icon_button(ui, if loading { icons::ICON_CLOSE } else { icons::ICON_REFRESH }, &format!("{} (F5)", t("Refresh")), true).clicked() {
        app.cmds.push(Cmd::Refresh);
    }
    ui.add_space(8.0);

    let avail = ui.available_rect_before_wrap();
    // The breadcrumb bar takes the whole row; search lives in the Ctrl+F find
    // bar and the Ctrl+K quick-search palette (button on the right).
    let bar = Rect::from_min_max(
        pos2(avail.min.x, avail.center().y - 16.2),
        pos2(avail.max.x - 46.0, avail.center().y + 16.2),
    );
    breadcrumb_bar(app, ui, bar);
    let btn = Rect::from_center_size(pos2(avail.max.x - 18.0, avail.center().y), vec2(32.4, 32.4));
    let r = ui.put(btn, |ui: &mut Ui| {
        widgets::icon_button_sized(ui, icons::ICON_SEARCH, 32.4, 18.0, &format!("{} (Ctrl+K)", t("Quick search")), true, app.palette.is_some())
    });
    if r.clicked() {
        if app.palette.is_some() {
            app.palette = None;
        } else {
            crate::ui::palette::open(app, "");
        }
    }
}

struct Segment {
    label: String,
    loc: Location,
}

fn segments(loc: &Location) -> Vec<Segment> {
    match loc {
        Location::Home => vec![Segment { label: t("Home").into(), loc: Location::Home }],
        Location::Gallery => vec![Segment { label: t("Gallery").into(), loc: Location::Gallery }],
        Location::ThisPc => vec![Segment { label: t("This PC").into(), loc: Location::ThisPc }],
        Location::RecycleBin => vec![Segment { label: t("Recycle Bin").into(), loc: Location::RecycleBin }],
        Location::Search { root, .. } => {
            let mut v = segments(root);
            v.push(Segment {
                label: format!("{} \"{}\"", t("Search Results in"), root.title()),
                loc: loc.clone(),
            });
            v
        }
        Location::Archive { archive, inner } => {
            let mut v = match archive.parent() {
                Some(p) => segments(&Location::Folder(p.to_path_buf())),
                None => Vec::new(),
            };
            v.push(Segment {
                label: util::file_name_of(archive),
                loc: Location::Archive { archive: archive.clone(), inner: String::new() },
            });
            let mut acc = String::new();
            for c in inner.split('/').filter(|c| !c.is_empty()) {
                if !acc.is_empty() {
                    acc.push('/');
                }
                acc.push_str(c);
                v.push(Segment {
                    label: c.to_string(),
                    loc: Location::Archive { archive: archive.clone(), inner: acc.clone() },
                });
            }
            v
        }
        Location::Folder(path) => {
            let mut v = vec![Segment { label: t("This PC").into(), loc: Location::ThisPc }];
            let mut acc = PathBuf::new();
            for comp in path.components() {
                match comp {
                    Component::Prefix(pfx) => {
                        acc.push(pfx.as_os_str());
                    }
                    Component::RootDir => {
                        acc.push(std::path::MAIN_SEPARATOR_STR);
                        v.push(Segment {
                            label: crate::fs::drives::drive_display_name(&acc),
                            loc: Location::Folder(acc.clone()),
                        });
                    }
                    Component::Normal(n) => {
                        acc.push(n);
                        let label = crate::fs::known::display_name_for(&acc)
                            .unwrap_or_else(|| n.to_string_lossy().into_owned());
                        v.push(Segment {
                            label,
                            loc: Location::Folder(acc.clone()),
                        });
                    }
                    _ => {}
                }
            }
            v
        }
    }
}

fn breadcrumb_bar(app: &mut App, ui: &mut Ui, bar: Rect) {
    let p = app.pal;
    let ti = app.active;
    let base_painter = ui.painter().clone();
    let editing = app.tabs[ti].address_edit.is_some();
    let bar_radius = widgets::ui_radius(20);
    if editing { base_painter.rect_filled(bar, bar_radius, p.surface_lowest); }
    // Keep the entire path field visually separated from the toolbar at all
    // scales; the outline is repainted after the hover layer below.
    if editing {
        base_painter.rect_stroke(bar, bar_radius, Stroke::new(2.0, p.primary), StrokeKind::Inside);
        address_editor(app, ui, bar);
        return;
    }
    // Give the path field a visible rounded perimeter in every theme. Segment
    // hover/drop layers are inset from this edge, so they cannot square off the
    // outer contour.
    base_painter.rect_stroke(bar, bar_radius, Stroke::new(1.25, p.outline_variant), StrokeKind::Inside);
    // Clip breadcrumb paint to the inner surface; individual hit targets are
    // inset vertically and use the same central corner-radius policy.
    let painter = base_painter.with_clip_rect(bar.shrink(1.0));

    // Click on empty space -> edit mode.
    let bg = ui.interact(bar, Id::new("crumb-bg"), Sense::click());
    if bg.hovered() {
        painter.rect_filled(bar, bar_radius, p.hover());
    }
    // Repaint the rounded perimeter last so custom hover segments never make
    // the address control appear square at its left/right ends.
    base_painter.rect_stroke(bar, bar_radius, Stroke::new(1.25, p.outline_variant), StrokeKind::Inside);
    if bg.clicked() {
        let t = &mut app.tabs[ti];
        t.address_edit = Some(
            t.loc
                .search_root()
                .path()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| t.loc.title()),
        );
        t.address_focus_pending = true;
    }

    let loc = app.tabs[ti].loc.clone();
    let address = loc
        .search_root()
        .path()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| loc.title());
    let mut pasted_address = None;
    bg.context_menu(|ui| address_context_menu(ui, &address, &mut pasted_address));
    if let Some(result) = pasted_address.take() {
        apply_pasted_address(app, ti, result);
    }
    let (icon, color) = crate::ui::titlebar::location_icon(&loc);
    icons::paint(&painter, pos2(bar.min.x + 22.0, bar.center().y), icon, 18.0, color.unwrap_or(p.on_surface_variant));

    let segs = segments(&loc);
    let font = theme::body(13.5);
    let chevron_w = 22.0;
    let widths: Vec<f32> = segs
        .iter()
        .map(|s| painter.layout_no_wrap(s.label.clone(), font.clone(), Color32::PLACEHOLDER).size().x.min(260.0) + 16.0)
        .collect();
    let avail = bar.width() - 44.0 - 40.0;
    // Drop leading segments that don't fit.
    let mut start = 0;
    let mut total: f32 = widths.iter().map(|w| w + chevron_w).sum();
    while total > avail && start + 1 < segs.len() {
        total -= widths[start] + chevron_w;
        start += 1;
    }
    let mut x = bar.min.x + 40.0;
    if start > 0 {
        let r = Rect::from_min_size(pos2(x, bar.min.y + 4.0), vec2(28.0, bar.height() - 8.0));
        let resp = ui.interact(r, Id::new("crumb-overflow"), Sense::click());
        if resp.hovered() {
            painter.rect_filled(r, widgets::ui_radius(12), p.hover());
        }
        icons::paint(&painter, r.center(), icons::ICON_KEYBOARD_DOUBLE_ARROW_LEFT, 18.0, p.on_surface_variant);
        egui::Popup::menu(&resp).show(|ui| {
            widgets::menu_frame(ui, 240.0);
            for s in segs[..start].iter().rev() {
                if widgets::menu_item(ui, Some(icons::filled(icons::ICON_FOLDER)), &s.label, None, true).clicked() {
                    app.cmds.push(Cmd::Navigate(s.loc.clone()));
                }
            }
        });
        x += 30.0;
    }
    let drag_active = egui::DragAndDrop::has_payload_of_type::<DragPayload>(ui.ctx())
        || app.drag_candidate.is_some();
    for (i, s) in segs.iter().enumerate().skip(start) {
        if i > start || start > 0 {
            // Chevron: dropdown with sub-folders of the previous segment.
            let r = Rect::from_min_size(pos2(x, bar.min.y + 6.0), vec2(chevron_w - 2.0, bar.height() - 12.0));
            let resp = ui.interact(r, Id::new(("crumb-chev", i)), Sense::click());
            if resp.hovered() {
                painter.rect_filled(r, widgets::ui_radius(10), p.hover());
            }
            let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            icons::paint(&painter, r.center(), if open { icons::ICON_KEYBOARD_ARROW_DOWN } else { icons::ICON_CHEVRON_RIGHT }, 16.0, p.on_surface_variant);
            let parent_loc = segs[i - 1].loc.clone();
            egui::Popup::menu(&resp).show(|ui| subfolder_menu(app, ui, &parent_loc));
            x += chevron_w;
        }
        let w = widths[i];
        let r = Rect::from_min_size(pos2(x, bar.min.y + 4.0), vec2(w, bar.height() - 8.0));
        let resp = ui.interact(r, Id::new(("crumb", i)), Sense::click());
        let last = i + 1 == segs.len();
        let is_drop = drag_active && resp.contains_pointer() && matches!(s.loc, Location::Folder(_)) && !last;
        if is_drop {
            if let Location::Folder(dest) = &s.loc {
                app.drop_hover_target = Some(dest.clone());
            }
            painter.rect_filled(r, widgets::ui_radius(12), p.primary_container);
        } else if resp.hovered() {
            painter.rect_filled(r, widgets::ui_radius(12), p.hover());
        }
        let g = widgets::elided(ui, &s.label, font.clone(), p.on_surface, w - 12.0, 1);
        painter.galley(pos2(r.min.x + 8.0, r.center().y - g.size().y / 2.0), g, p.on_surface);
        if resp.clicked() && !last {
            app.cmds.push(Cmd::Navigate(s.loc.clone()));
        }
        if let (Some(payload), Location::Folder(dest)) = (resp.dnd_release_payload::<DragPayload>(), &s.loc) {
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
        let mut pasted_address = None;
        resp.context_menu(|ui| address_context_menu(ui, &address, &mut pasted_address));
        if let Some(result) = pasted_address.take() {
            apply_pasted_address(app, ti, result);
        }
        x += w;
    }
    // Trailing chevron for children of the current folder.
    if let Location::Folder(_) = &loc {
        let r = Rect::from_min_size(pos2(x, bar.min.y + 6.0), vec2(chevron_w - 2.0, bar.height() - 12.0));
        if r.max.x < bar.max.x - 30.0 {
            let resp = ui.interact(r, Id::new("crumb-chev-last"), Sense::click());
            if resp.hovered() {
                painter.rect_filled(r, widgets::ui_radius(10), p.hover());
            }
            icons::paint(&painter, r.center(), icons::ICON_CHEVRON_RIGHT, 16.0, p.on_surface_variant);
            egui::Popup::menu(&resp).show(|ui| subfolder_menu(app, ui, &loc));
        }
    }
}

fn subfolder_menu(app: &mut App, ui: &mut Ui, loc: &Location) {
    widgets::menu_frame(ui, 240.0);
    let dirs: Vec<(String, Location)> = match loc {
        Location::Folder(p) => crate::fs::listing::list_subdirs(p, app.s.show_hidden)
            .into_iter()
            .take(500)
            .map(|d| (util::file_name_of(&d), Location::Folder(d)))
            .collect(),
        Location::ThisPc => app
            .drives
            .iter()
            .map(|d| (d.display_name(), Location::Folder(d.path.clone())))
            .collect(),
        _ => Vec::new(),
    };
    egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
        for (name, l) in dirs {
            if widgets::menu_item(ui, Some(icons::filled(icons::ICON_FOLDER)), &name, None, true).clicked() {
                app.cmds.push(Cmd::Navigate(l));
            }
        }
    });
}

fn address_editor(app: &mut App, ui: &mut Ui, bar: Rect) {
    let p = app.pal;
    let ti = app.active;
    let id = Id::new(("address-edit", app.tabs[ti].id));
    let mut text = app.tabs[ti].address_edit.clone().unwrap_or_default();
    let inner = bar.shrink2(vec2(16.0, 5.4));
    let resp = ui.put(
        inner,
        TextEdit::singleline(&mut text)
            .id(id)
            .frame(egui::Frame::NONE)
            .font(theme::body(13.5))
            .text_color(p.on_surface)
            .horizontal_align(egui::Align::Min).vertical_align(egui::Align::Center)
            .desired_width(inner.width()),
    );
    if resp.has_focus() { app.text_input_focused = true; }
    let mut pasted_address = None;
    resp.context_menu(|ui| address_context_menu(ui, &text, &mut pasted_address));
    if let Some(result) = pasted_address.take() {
        match result {
            Ok(value) => {
                text = value;
                resp.request_focus();
            }
            Err(error) => app.toast(format!("{}: {error}", t("Could not read the clipboard"))),
        }
    }
    if app.tabs[ti].address_focus_pending {
        app.tabs[ti].address_focus_pending = false;
        resp.request_focus();
        if let Some(mut state) = TextEdit::load_state(ui.ctx(), id) {
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()))));
            state.store(ui.ctx(), id);
        }
    }
    // Autocomplete popup with matching sub-folders.
    let suggestions = if resp.has_focus() { suggestions(&text, app.s.show_hidden) } else { Vec::new() };
    let mut chosen: Option<String> = None;
    if !suggestions.is_empty() {
        let area_rect = Rect::from_min_size(pos2(bar.min.x, bar.max.y + 4.0), vec2(bar.width(), 0.0));
        egui::Area::new(Id::new("address-suggest"))
            .order(egui::Order::Foreground)
            .fixed_pos(area_rect.min)
            .show(ui.ctx(), |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.set_width(bar.width() - 16.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for s in suggestions.iter().take(12) {
                        let r = widgets::menu_item(ui, Some(icons::filled(icons::ICON_FOLDER)), s, None, true);
                        if r.clicked() {
                            chosen = Some(s.clone());
                        }
                    }
                });
            });
    }
    if let Some(c) = chosen {
        text = c;
        app.tabs[ti].address_edit = Some(text.clone());
        app.tabs[ti].address_focus_pending = false;
        go_to_typed(app, &text);
        return;
    }
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let tab_key = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Tab));
    if tab_key {
        if let Some(first) = suggestions.first() {
            text = format!("{}{}", first, std::path::MAIN_SEPARATOR);
            if let Some(mut state) = TextEdit::load_state(ui.ctx(), id) {
                let n = text.chars().count();
                state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(n))));
                state.store(ui.ctx(), id);
            }
            resp.request_focus();
        }
    }
    app.tabs[ti].address_edit = Some(text.clone());
    if enter {
        go_to_typed(app, &text);
    } else if resp.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.tabs[ti].address_edit = None;
    }
}

fn address_context_menu(
    ui: &mut Ui,
    current: &str,
    pasted: &mut Option<Result<String, String>>,
) {
    widgets::menu_frame(ui, 210.0);
    if widgets::menu_item(ui, Some(icons::ICON_CONTENT_COPY), t("Copy path"), None, true).clicked() {
        ui.ctx().copy_text(current.to_string());
        ui.close();
    }
    if widgets::menu_item(ui, Some(icons::ICON_CONTENT_PASTE), t("Paste path"), None, true).clicked() {
        *pasted = Some(
            arboard::Clipboard::new()
                .and_then(|mut clipboard| clipboard.get_text())
                .map_err(|error| error.to_string()),
        );
        ui.close();
    }
}

fn apply_pasted_address(app: &mut App, tab: usize, pasted: Result<String, String>) {
    match pasted {
        Ok(text) => {
            app.tabs[tab].address_edit = Some(text);
            app.tabs[tab].address_focus_pending = true;
        }
        Err(error) => app.toast(format!("{}: {error}", t("Could not read the clipboard"))),
    }
}

fn go_to_typed(app: &mut App, text: &str) {
    let ti = app.active;
    app.tabs[ti].address_edit = None;
    let trimmed = text.trim();
    let lower = trimmed.to_lowercase();
    let loc = match lower.as_str() {
        "" => return,
        "home" | "accueil" => Some(Location::Home),
        "this pc" | "ce pc" | "computer" => Some(Location::ThisPc),
        "recycle bin" | "corbeille" | "shell:recyclebinfolder" => Some(Location::RecycleBin),
        "gallery" | "galerie" => Some(Location::Gallery),
        _ => None,
    };
    if let Some(l) = loc {
        app.cmds.push(Cmd::Navigate(l));
        return;
    }
    let path = util::expand_user_path(trimmed);
    if path.is_dir() {
        app.cmds.push(Cmd::Navigate(Location::Folder(path)));
    } else if path.is_file() {
        app.cmds.push(Cmd::OpenPath(path));
    } else {
        app.error(
            t("Location is not available"),
            format!("{} \"{}\".", t("Could not find"), trimmed),
        );
    }
}

fn suggestions(text: &str, show_hidden: bool) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let path = util::expand_user_path(text);
    let (dir, prefix) = if text.ends_with(['\\', '/']) {
        (path.clone(), String::new())
    } else {
        match (path.parent(), path.file_name()) {
            (Some(d), Some(f)) => (d.to_path_buf(), f.to_string_lossy().to_lowercase()),
            _ => return Vec::new(),
        }
    };
    if !dir.is_dir() {
        return Vec::new();
    }
    crate::fs::listing::list_subdirs(&dir, show_hidden)
        .into_iter()
        .filter(|d| {
            util::file_name_of(d).to_lowercase().starts_with(&prefix)
                && !(prefix.is_empty() && false)
        })
        .filter(|d| !util::paths_equal(d, &path))
        .take(12)
        .map(|d| d.to_string_lossy().into_owned())
        .collect()
}

// ---------------------------------------------------------------------------

pub fn command_bar(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0, p.command_surface);
    ui.painter().hline(rect.x_range(), rect.max.y - 0.5, Stroke::new(1.0, p.outline_variant.gamma_multiply(0.5)));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(10.0, 3.6)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 4.0;
    let loc = app.tab().loc.clone();
    let has_sel = app.tab().sel_count > 0;
    let single = app.tab().sel_count == 1;
    let can_paste = loc.target_dir().is_some() && (app.clip.is_some() || app.clipboard_has_files);
    let h = 32.4;

    if matches!(loc, Location::RecycleBin) {
        let empty = app.tab().entries.is_empty();
        let r = widgets::pill_button(ui, Some(icons::ICON_DELETE_FOREVER), t("Empty Recycle Bin"), false, !empty, widgets::Variant::Tonal);
        if r.clicked() {
            app.cmds.push(Cmd::EmptyTrash);
        }
        widgets::vsep(ui, h);
        let wide = ui.available_width() > 980.0;
        let r = if wide {
            widgets::text_button(ui, Some(icons::ICON_RESTORE_FROM_TRASH), t("Restore all items"), false, !empty)
        } else {
            widgets::icon_button(ui, icons::ICON_RESTORE_FROM_TRASH, t("Restore all items"), !empty)
        };
        if r.clicked() {
            app.cmds.push(Cmd::RestoreAll);
        }
        let r = if wide {
            widgets::text_button(ui, Some(icons::ICON_RESTORE), t("Restore the selected items"), false, has_sel)
        } else {
            widgets::icon_button(ui, icons::ICON_RESTORE, t("Restore the selected items"), has_sel)
        };
        if r.clicked() {
            app.cmds.push(Cmd::RestoreSelected);
        }
        widgets::vsep(ui, h);
        if widgets::icon_button(ui, icons::ICON_DELETE, t("Delete"), has_sel).clicked() {
            app.cmds.push(Cmd::Delete { permanent: true });
        }
    } else if let Location::Archive { archive, .. } = &loc {
        // Archives are read-only: extract, copy out.
        let r = widgets::pill_button(ui, Some(icons::ICON_UNARCHIVE), t("Extract all"), false, true, widgets::Variant::Tonal);
        if r.clicked() {
            app.cmds.push(Cmd::ExtractAll(archive.clone()));
        }
        widgets::vsep(ui, h);
        if widgets::icon_button(ui, icons::ICON_CONTENT_COPY, &format!("{} (Ctrl+C)", t("Copy")), has_sel).clicked() {
            app.cmds.push(Cmd::Copy);
        }
        if widgets::icon_button(ui, icons::ICON_LINK, &format!("{} (Ctrl+Shift+C)", t("Copy as path")), has_sel).clicked() {
            app.cmds.push(Cmd::CopyPath);
        }
    } else if matches!(loc, Location::ThisPc) {
        let drives = app.visible_drives();
        let target = drives
            .iter()
            .find(|drive| drive.kind == crate::model::DriveKind::Fixed)
            .or_else(|| drives.first())
            .map(|drive| drive.path.clone());
        let analyze = widgets::pill_button(
            ui,
            Some(icons::ICON_STORAGE),
            t("Analyze disk"),
            false,
            target.is_some(),
            widgets::Variant::Tonal,
        );
        if analyze.clicked() {
            if let Some(root) = target {
                app.cmds.push(Cmd::AnalyzeFolder(root));
            }
        }
    } else {
        let new_resp = widgets::pill_button(ui, Some(icons::ICON_ADD), t("New"), true, loc.target_dir().is_some(), widgets::Variant::Tonal);
        egui::Popup::menu(&new_resp).show(|ui| menus::new_menu(app, ui));
        widgets::vsep(ui, h);
        if widgets::icon_button(ui, icons::ICON_CONTENT_CUT, &format!("{} (Ctrl+X)", t("Cut")), has_sel).clicked() {
            app.cmds.push(Cmd::Cut);
        }
        if widgets::icon_button(ui, icons::ICON_CONTENT_COPY, &format!("{} (Ctrl+C)", t("Copy")), has_sel).clicked() {
            app.cmds.push(Cmd::Copy);
        }
        if widgets::icon_button(ui, icons::ICON_CONTENT_PASTE, &format!("{} (Ctrl+V)", t("Paste")), can_paste).clicked() {
            app.cmds.push(Cmd::Paste);
        }
        if widgets::icon_button(ui, icons::ICON_DRIVE_FILE_RENAME_OUTLINE, &format!("{} (F2)", t("Rename")), single).clicked() {
            app.cmds.push(Cmd::Rename);
        }
        if widgets::icon_button(ui, icons::ICON_LINK, &format!("{} (Ctrl+Shift+C)", t("Copy as path")), has_sel).clicked() {
            app.cmds.push(Cmd::CopyPath);
        }
        if widgets::icon_button(ui, icons::ICON_DELETE, &format!("{} (Del)", t("Delete")), has_sel).clicked() {
            app.cmds.push(Cmd::Delete { permanent: false });
        }
        // Like Explorer: "Extract all" appears when an archive is selected.
        let sel_archive = app
            .tab()
            .single_selected()
            .filter(|e| !e.is_dir && crate::archive::is_archive(&e.path))
            .map(|e| e.path.clone());
        if let Some(a) = sel_archive {
            widgets::vsep(ui, h);
            if widgets::text_button(ui, Some(icons::ICON_UNARCHIVE), t("Extract all"), false, true).clicked() {
                app.cmds.push(Cmd::ExtractAll(a));
            }
        }
    }
    widgets::vsep(ui, h);
    let browsing = !matches!(loc, Location::Home | Location::ThisPc);
    let sort_resp = widgets::text_button(ui, Some(icons::ICON_SWAP_VERT), t("Sort"), true, browsing);
    egui::Popup::menu(&sort_resp).show(|ui| menus::sort_menu(app, ui));
    let view_resp = widgets::text_button(ui, Some(menus::view_icon(app.tab().mode)), t("View"), true, true);
    egui::Popup::menu(&view_resp).show(|ui| menus::view_menu(app, ui));
    widgets::vsep(ui, h);
    let more = widgets::icon_button(ui, icons::ICON_MORE_HORIZ, "", true);
    egui::Popup::menu(&more).show(|ui| menus::more_menu(app, ui));

    // Right side: details / preview pane toggles.
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let r = widgets::icon_button_sized(ui, icons::ICON_VERTICAL_SPLIT, 32.4, 18.0, &format!("{} (Alt+P)", t("Preview pane")), true, app.s.preview_pane);
        if r.clicked() {
            app.cmds.push(Cmd::TogglePreview);
        }
        let split_icon = if app.s.split_mode == crate::settings::SplitMode::Horizontal { icons::ICON_HORIZONTAL_SPLIT } else { icons::ICON_SPLITSCREEN };
        let split_resp = widgets::icon_button_sized(
            ui, split_icon, 32.4, 18.0, t("Split view"), true, app.s.split_mode != crate::settings::SplitMode::Off,
        );
        egui::Popup::menu(&split_resp).show(|ui| {
            widgets::menu_frame(ui, 220.0);
            if widgets::menu_item(ui, Some(icons::ICON_VIEW_COLUMN), t("Side by side"), None, true).clicked() {
                app.set_split_view(crate::settings::SplitMode::Vertical);
                ui.close();
            }
            if widgets::menu_item(ui, Some(icons::ICON_HORIZONTAL_SPLIT), t("Top and bottom"), None, true).clicked() {
                app.set_split_view(crate::settings::SplitMode::Horizontal);
                ui.close();
            }
            if widgets::menu_item(ui, Some(icons::ICON_CLOSE), t("Turn split view off"), None, app.s.split_mode != crate::settings::SplitMode::Off).clicked() {
                app.set_split_view(crate::settings::SplitMode::Off);
                ui.close();
            }
        });
        let label = t("Details");
        let r = if ui.available_width() > 150.0 {
            widgets::pill_button(
                ui,
                Some(icons::ICON_INFO),
                label,
                false,
                true,
                if app.s.details_pane { widgets::Variant::Tonal } else { widgets::Variant::Text },
            )
        } else {
            widgets::icon_button_sized(ui, icons::ICON_INFO, 36.0, 20.0, "", true, app.s.details_pane)
        }
        .on_hover_text(format!("{} (Alt+Shift+P)", t("Details pane")));
        if r.clicked() {
            app.cmds.push(Cmd::ToggleDetails);
        }
        // Index status
        let st = crate::index::status();
        if let Some(root) = st.crawling.filter(|_| ui.available_width() > 260.0) {
            let txt = format!("{} {} · {}", t("Indexing"), util::file_name_of(&root), util::format_count(st.crawled as u64));
            ui.add_space(8.0);
            ui.label(egui::RichText::new(txt).font(theme::body(11.5)).color(p.on_surface_variant));
            ui.add(egui::Spinner::new().size(14.0).color(p.primary));
        }
    });
    let _ = Align2::CENTER_CENTER;
}
