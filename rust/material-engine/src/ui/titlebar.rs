//! Custom title bar with Explorer-style tabs and window controls.

use crate::app::{App, Cmd, DragPayload};
use crate::i18n::t;
use crate::model::Location;
use crate::ui::icons::{self, Icon};
use crate::ui::theme::{self, blend};
use crate::ui::widgets;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Rect, ResizeDirection, Sense, Ui, ViewportCommand};

pub const HEIGHT: f32 = 37.8;

pub fn location_icon(loc: &Location) -> (Icon, Option<Color32>) {
    let p = widgets::pal();
    match loc {
        Location::Home => (icons::filled(icons::ICON_HOME), Some(p.primary)),
        Location::Gallery => (icons::filled(icons::ICON_PHOTO_LIBRARY), Some(p.tertiary)),
        Location::ThisPc => (icons::filled(icons::ICON_COMPUTER), Some(p.primary)),
        Location::RecycleBin => (icons::filled(icons::ICON_DELETE), Some(p.on_surface_variant)),
        Location::Search { .. } => (icons::ICON_SEARCH, Some(p.on_surface_variant)),
        Location::Archive { .. } => (icons::filled(icons::ICON_FOLDER_ZIP), Some(p.folder_dark)),
        Location::Folder(path) => {
            if let Some(k) = crate::fs::known::kind_of(path) {
                (icons::known_icon(k), Some(icons::known_color(k, &p)))
            } else if path.parent().is_none() {
                (icons::filled(icons::ICON_HARD_DRIVE), Some(p.on_surface_variant))
            } else {
                (icons::filled(icons::ICON_FOLDER), Some(p.folder))
            }
        }
    }
}

pub fn strip_color(p: &theme::Palette) -> Color32 {
    // The inactive ribbon strip is translucent, while tab_ui keeps the active
    // tab on the original opaque p.bg surface exactly as Patch10 did.
    p.ribbon_surface
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let ctx = ui.ctx().clone();
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0, strip_color(&p));

    // Background: drag to move, double click to maximize.
    let bg = ui.interact(rect, ui.id().with("title-drag"), Sense::click_and_drag());
    let (maximized, fullscreen) = ctx.input(|i| (
        i.viewport().maximized.unwrap_or(false),
        i.viewport().fullscreen.unwrap_or(false),
    ));
    let expanded = maximized || fullscreen;
    if bg.drag_started() && !fullscreen {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if bg.double_clicked() {
        if fullscreen {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
        } else {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }
    }

    // Window controls (right) are always MyExplorer-painted, including
    // maximized/fullscreen states; no native DWM caption buttons are required.
    let ctrl_w = 46.0;
    let controls = Rect::from_min_max(pos2(rect.max.x - ctrl_w * 3.0, rect.min.y), rect.max);
    window_controls(ui, controls, maximized, fullscreen);

    // Tabs (left).
    let tabs_area = Rect::from_min_max(pos2(rect.min.x + 8.0, rect.min.y + 6.0), pos2(controls.min.x - 48.0, rect.max.y));
    let n = app.tabs.len();
    let tab_w = ((tabs_area.width() - 44.0) / n as f32).clamp(64.0, 240.0);
    let mut x = tabs_area.min.x;
    for i in 0..n {
        let r = Rect::from_min_size(pos2(x, tabs_area.min.y), vec2(tab_w, tabs_area.height()));
        // Clickable up to the top edge of the window (Fitts's law: with the
        // window maximized, throwing the mouse to the top of the screen lands
        // on the tab). A thin strip stays for resizing when not maximized.
        let mut hit = r.with_min_y(rect.min.y + if expanded { 0.0 } else { 5.0 });
        hit.max.x += 2.0; // no dead gap between tabs
        if i == 0 && expanded {
            hit.min.x = rect.min.x; // and the screen's top-left corner
        }
        tab_ui(app, ui, i, r, hit);
        x += tab_w + 2.0;
    }
    // New tab button.
    let plus = Rect::from_center_size(pos2(x + 18.0, rect.center().y + 3.0), vec2(32.0, 32.0));
    let r = ui.put(plus, |ui: &mut Ui| widgets::icon_button_sized(ui, icons::ICON_ADD, 32.0, 20.0, &format!("{} (Ctrl+T)", t("New tab")), true, false));
    if r.clicked() {
        app.cmds.push(Cmd::NewTab(None));
    }
}

fn tab_ui(app: &mut App, ui: &mut Ui, i: usize, r: Rect, hit: Rect) {
    let p = app.pal;
    let active = i == app.active;
    let id = ui.id().with(("tab", app.tabs[i].id));
    let resp = ui.interact(hit, id, Sense::click_and_drag());
    // Drag to reorder tabs.
    if resp.drag_started() && !active {
        app.cmds.push(Cmd::SelectTab(i));
    }
    if resp.dragged() {
        if let Some(px) = ui.ctx().pointer_latest_pos().map(|p| p.x) {
            let w = r.width() + 2.0;
            if px > r.max.x + 2.0 + w * 0.5 && i + 1 < app.tabs.len() {
                app.cmds.push(Cmd::MoveTab(i, i + 1));
            } else if px < r.min.x - w * 0.5 && i > 0 {
                app.cmds.push(Cmd::MoveTab(i, i - 1));
            }
        }
    }
    let painter = ui.painter();
    let tab_radius = widgets::ui_radius(10);
    let radius = CornerRadius { nw: tab_radius, ne: tab_radius, sw: 0, se: 0 };
    if active {
        painter.rect_filled(r, radius, p.bg);
        // Inverted corners so the tab flows into the toolbar.
        let s = 8.0;
        for (cx, dir) in [(r.min.x, -1.0f32), (r.max.x, 1.0)] {
            let corner = Rect::from_min_size(pos2(if dir < 0.0 { cx - s } else { cx }, r.max.y - s), vec2(s, s));
            painter.rect_filled(corner, 0, p.bg);
            let center = pos2(if dir < 0.0 { cx - s } else { cx + s }, r.max.y - s);
            painter.circle_filled(center, s, strip_color(&p));
        }
    } else if resp.hovered() {
        painter.rect_filled(r.shrink2(vec2(2.0, 3.0)), widgets::ui_radius(8), blend(strip_color(&p), p.on_surface, 0.07));
    } else if i + 1 != app.active && i + 1 < app.tabs.len() {
        painter.vline(r.max.x + 1.0, r.y_range().shrink(10.0), egui::Stroke::new(1.0, p.outline_variant));
    }
    let (icon, color) = location_icon(&app.tabs[i].loc);
    icons::paint(painter, pos2(r.min.x + 20.0, r.center().y), icon, 17.0, color.unwrap_or(p.on_surface_variant));
    let title = match app.tabs[i].loc.path() {
        // Folder option "Display the full path in the title bar".
        Some(path) if app.s.full_path_in_title => path.to_string_lossy().into_owned(),
        _ => app.tabs[i].title(),
    };
    let show_close = active || resp.hovered() || r.width() > 120.0;
    let text_w = r.width() - 36.0 - if show_close { 30.0 } else { 6.0 };
    let galley = widgets::elided(ui, &title, theme::body(12.5), p.on_surface, text_w, 1);
    painter.galley(pos2(r.min.x + 34.0, r.center().y - galley.size().y / 2.0), galley, p.on_surface);
    let resp = resp.on_hover_text(&title);

    if show_close {
        let cr = Rect::from_center_size(pos2(r.max.x - 18.0, r.center().y), vec2(24.0, 24.0));
        let close = ui.put(cr, |ui: &mut Ui| widgets::icon_button_sized(ui, icons::ICON_CLOSE, 24.0, 16.0, "", true, false));
        if close.clicked() {
            app.cmds.push(Cmd::CloseTab(i));
            return;
        }
    }
    if resp.clicked() {
        app.cmds.push(Cmd::SelectTab(i));
    }
    if resp.middle_clicked() {
        app.cmds.push(Cmd::CloseTab(i));
    }
    // Dragging files over a tab switches to it.
    if egui::DragAndDrop::has_payload_of_type::<DragPayload>(ui.ctx()) && resp.contains_pointer() && !active {
        app.cmds.push(Cmd::SelectTab(i));
    }
    resp.context_menu(|ui| {
        widgets::menu_frame(ui, 220.0);
        if widgets::menu_item(ui, Some(icons::ICON_ADD), t("New tab"), Some("Ctrl+T"), true).clicked() {
            app.cmds.push(Cmd::NewTab(None));
        }
        if widgets::menu_item(ui, Some(icons::ICON_TAB), t("Duplicate tab"), None, true).clicked() {
            app.cmds.push(Cmd::DuplicateTab(i));
        }
        widgets::menu_separator(ui);
        if widgets::menu_item(ui, Some(icons::ICON_CLOSE), t("Close tab"), Some("Ctrl+W"), true).clicked() {
            app.cmds.push(Cmd::CloseTab(i));
        }
        if widgets::menu_item(ui, None, t("Close other tabs"), None, app.tabs.len() > 1).clicked() {
            app.cmds.push(Cmd::CloseOtherTabs(i));
        }
    });
}

fn window_controls(ui: &mut Ui, rect: Rect, maximized: bool, fullscreen: bool) {
    let p = widgets::pal();
    let ctx = ui.ctx().clone();
    let w = rect.width() / 3.0;
    let items: [(Icon, &str, u8); 3] = [
        (icons::ICON_REMOVE, t("Minimize"), 0),
        (if maximized || fullscreen { icons::ICON_FILTER_NONE } else { icons::ICON_CROP_SQUARE }, if fullscreen { t("Exit full screen") } else { t("Maximize") }, 1),
        (icons::ICON_CLOSE, t("Close"), 2),
    ];
    for (k, (icon, tip, kind)) in items.into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(rect.min.x + w * k as f32, rect.min.y), vec2(w, rect.height()));
        let resp = ui.interact(r, ui.id().with(("winctl", k)), Sense::click()).on_hover_text(tip);
        let hovered = resp.hovered();
        let (bg, fg) = if kind == 2 && hovered {
            (Color32::from_rgb(0xC4, 0x2B, 0x1C), Color32::WHITE)
        } else if hovered {
            (p.on_surface.gamma_multiply(0.08), p.on_surface)
        } else {
            (Color32::TRANSPARENT, p.on_surface)
        };
        ui.painter().rect_filled(r.shrink2(vec2(2.0, 2.0)), widgets::ui_radius(8), bg);
        let size = if kind == 1 { 15.0 } else { 18.0 };
        icons::paint(ui.painter(), r.center(), icons::outlined(icon), size, fg);
        if resp.clicked() {
            match kind {
                0 => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                1 => {
                    if fullscreen {
                        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
                    } else {
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                    }
                }
                _ => ctx.send_viewport_cmd(ViewportCommand::Close),
            }
        }
    }
}

/// Invisible resize borders for the undecorated window. Returns true if a
/// resize started this frame (so the title bar does not start a drag).
pub fn resize_handles(ctx: &egui::Context) -> bool {
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
    if maximized || fullscreen {
        return false;
    }
    let screen = ctx.content_rect();
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return false;
    };
    let m = 5.0;
    let corner = 14.0;
    let left = pos.x - screen.min.x < m;
    let right = screen.max.x - pos.x < m;
    let top = pos.y - screen.min.y < m;
    let bottom = screen.max.y - pos.y < m;
    let near_left = pos.x - screen.min.x < corner;
    let near_right = screen.max.x - pos.x < corner;
    let near_top = pos.y - screen.min.y < corner;
    let near_bottom = screen.max.y - pos.y < corner;
    let dir = if (top && near_left) || (left && near_top) {
        Some(ResizeDirection::NorthWest)
    } else if (top && near_right) || (right && near_top) {
        Some(ResizeDirection::NorthEast)
    } else if (bottom && near_left) || (left && near_bottom) {
        Some(ResizeDirection::SouthWest)
    } else if (bottom && near_right) || (right && near_bottom) {
        Some(ResizeDirection::SouthEast)
    } else if top {
        Some(ResizeDirection::North)
    } else if bottom {
        Some(ResizeDirection::South)
    } else if left {
        Some(ResizeDirection::West)
    } else if right {
        Some(ResizeDirection::East)
    } else {
        None
    };
    let Some(dir) = dir else { return false };
    let cursor = match dir {
        ResizeDirection::North | ResizeDirection::South => egui::CursorIcon::ResizeVertical,
        ResizeDirection::East | ResizeDirection::West => egui::CursorIcon::ResizeHorizontal,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => egui::CursorIcon::ResizeNwSe,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => egui::CursorIcon::ResizeNeSw,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        return true;
    }
    false
}

/// Small helper used by other modules to paint the app icon.
pub fn app_badge(painter: &egui::Painter, center: egui::Pos2, size: f32) {
    let p = widgets::pal();
    painter.rect_filled(Rect::from_center_size(center, vec2(size, size)), (size * 0.25) as u8, p.primary_container);
    icons::paint(painter, center, icons::filled(icons::ICON_FOLDER_OPEN), size * 0.7, p.on_primary_container);
    let _ = Align2::CENTER_CENTER;
}
