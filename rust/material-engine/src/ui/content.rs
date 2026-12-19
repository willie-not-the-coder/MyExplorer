//! The main file views: Details, List, Small/Medium/Large/Extra large icons,
//! Tiles and Content. Everything is virtualized (only visible items are laid
//! out and painted), so folders with hundreds of thousands of entries scroll
//! at full frame rate.

use crate::app::{App, Cmd, DragPayload};
use crate::i18n::t;
use crate::model::{FileEntry, FileKind, Location, SortColumn, ViewMode};
use crate::settings::Columns;
use crate::tab::{LayoutInfo, Marquee};
use crate::ui::icons;
use crate::ui::menus;
use crate::ui::pages;
use crate::ui::theme::{self, Palette};
use crate::ui::widgets;
use crate::util;
use egui::text::{CCursor, CCursorRange};
use egui::{
    pos2, vec2, Align2, Color32, Id, Pos2, Rect, Response, ScrollArea, Sense, Stroke, StrokeKind,
    TextEdit, TextureHandle, Ui, Vec2,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn is_slow_second_click(previous: Option<&(PathBuf, Instant)>, path: &Path, now: Instant) -> bool {
    previous.is_some_and(|(previous_path, clicked_at)| {
        previous_path == path
            && now.duration_since(*clicked_at) >= crate::tab::SLOW_CLICK_RENAME_MIN
            && now.duration_since(*clicked_at) <= crate::tab::SLOW_CLICK_RENAME_MAX
    })
}

#[derive(Clone, Copy)]
struct Opts {
    compact: bool,
    checkboxes: bool,
    show_ext: bool,
    thumbs: bool,
    system_icons: bool,
    single_click: bool,
    kb_focus: bool,
    file_icon_on_thumbs: bool,
    tooltips: bool,
    color_compressed: bool,
    folder_previews: bool,
    /// Physical pixels per logical point (system icons at exact sizes).
    ppp: f32,
}

fn opts(app: &App) -> Opts {
    Opts {
        compact: app.s.compact,
        checkboxes: app.s.checkboxes,
        show_ext: app.s.show_extensions,
        thumbs: app.s.thumbnails,
        system_icons: app.s.system_icons,
        single_click: app.s.single_click,
        kb_focus: app.kb_focus_visible,
        file_icon_on_thumbs: app.s.file_icon_on_thumbs,
        tooltips: app.s.show_tooltips,
        color_compressed: app.s.color_compressed,
        folder_previews: app.s.folder_previews && app.s.thumbnails,
        ppp: crate::events::egui_ctx().map(|c| c.pixels_per_point()).unwrap_or(1.0),
    }
}

/// Entry icon; large folder icons show the pictures they contain (Windows-like).
fn paint_icon(ui: &Ui, rect: Rect, e: &FileEntry, o: &Opts, p: &Palette, alpha: f32) {
    if o.folder_previews
        && e.is_dir
        && rect.height() >= 44.0
        && !e.is_virtual()
        && crate::fs::known::kind_of(&e.path).is_none()
    {
        if let Some(files) = crate::folderthumbs::get(&e.path) {
            let texs: Vec<TextureHandle> = files.iter().filter_map(|f| crate::thumbs::get(f, false)).collect();
            if !texs.is_empty() {
                icons::paint_folder_previews(ui.painter(), rect, p, alpha, &texs);
                return;
            }
        }
    }
    if o.system_icons && !e.is_dir && !e.is_virtual() {
        let px = (rect.height() * o.ppp).round().max(1.0) as u32;
        if let Some(tex) = crate::thumbs::get_sized(e, true, px, false) {
            paint_thumb(ui, rect, &tex, alpha, p, false);
            return;
        }
    }
    icons::paint_entry_icon(ui.painter(), rect, e, p, alpha);
}

/// Name color: NTFS compressed files in blue and encrypted ones in green
/// when "Show encrypted or compressed NTFS files in color" is on.
fn name_fg(o: &Opts, e: &FileEntry, sel: bool, p: &Palette) -> Color32 {
    if o.color_compressed {
        if e.attrs & crate::model::ATTR_ENCRYPTED != 0 {
            return Color32::from_rgb(0x1E, 0x9E, 0x3E);
        }
        if e.attrs & crate::model::ATTR_COMPRESSED != 0 {
            return Color32::from_rgb(0x1A, 0x73, 0xE8);
        }
    }
    if sel {
        p.on_secondary_container
    } else {
        p.on_surface
    }
}

/// Geometry of the current layout (content coordinates relative to `origin`).
#[derive(Clone, Copy)]
enum Geo {
    Rows { origin: Pos2, top: f32, row_h: f32, width: f32 },
    Grid { origin: Pos2, pad: Vec2, cell: Vec2, cols: usize },
    Columns { origin: Pos2, pad: Vec2, col_w: f32, row_h: f32, rows: usize },
}

impl Geo {
    fn item_rect(&self, pos: usize) -> Rect {
        match *self {
            Geo::Rows { origin, top, row_h, width } => Rect::from_min_size(
                origin + vec2(0.0, top + pos as f32 * row_h),
                vec2(width, row_h),
            ),
            Geo::Grid { origin, pad, cell, cols } => {
                let (r, c) = (pos / cols, pos % cols);
                Rect::from_min_size(origin + pad + vec2(c as f32 * cell.x, r as f32 * cell.y), cell)
            }
            Geo::Columns { origin, pad, col_w, row_h, rows } => {
                let (c, r) = (pos / rows, pos % rows);
                Rect::from_min_size(origin + pad + vec2(c as f32 * col_w, r as f32 * row_h), vec2(col_w - 8.0, row_h))
            }
        }
    }

    fn origin(&self) -> Pos2 {
        match *self {
            Geo::Rows { origin, .. } | Geo::Grid { origin, .. } | Geo::Columns { origin, .. } => origin,
        }
    }

    /// View positions intersecting `r` (content coordinates).
    fn hits(&self, r: Rect, n: usize) -> Vec<usize> {
        let mut v = Vec::new();
        if n == 0 {
            return v;
        }
        match *self {
            Geo::Rows { top, row_h, width, .. } => {
                if r.min.x > width {
                    return v; // only free space to the right of the columns
                }
                let a = ((r.min.y - top) / row_h).floor().max(0.0) as usize;
                let b = ((r.max.y - top) / row_h).floor();
                if b < 0.0 {
                    return v;
                }
                for p in a..=(b as usize).min(n - 1) {
                    v.push(p);
                }
            }
            Geo::Grid { pad, cell, cols, .. } => {
                let c0 = ((r.min.x - pad.x) / cell.x).floor().max(0.0) as usize;
                let c1 = ((r.max.x - pad.x) / cell.x).floor();
                let r0 = ((r.min.y - pad.y) / cell.y).floor().max(0.0) as usize;
                let r1 = ((r.max.y - pad.y) / cell.y).floor();
                if c1 < 0.0 || r1 < 0.0 {
                    return v;
                }
                for row in r0..=r1 as usize {
                    for col in c0..=(c1 as usize).min(cols - 1) {
                        let p = row * cols + col;
                        if p < n {
                            v.push(p);
                        }
                    }
                }
            }
            Geo::Columns { pad, col_w, row_h, rows, .. } => {
                let c0 = ((r.min.x - pad.x) / col_w).floor().max(0.0) as usize;
                let c1 = ((r.max.x - pad.x) / col_w).floor();
                let r0 = ((r.min.y - pad.y) / row_h).floor().max(0.0) as usize;
                let r1 = ((r.max.y - pad.y) / row_h).floor();
                if c1 < 0.0 || r1 < 0.0 {
                    return v;
                }
                for col in c0..=c1 as usize {
                    for row in r0..=(r1 as usize).min(rows - 1) {
                        let p = col * rows + row;
                        if p < n {
                            v.push(p);
                        }
                    }
                }
            }
        }
        v
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    match app.tab().loc {
        Location::Home => pages::home(app, ui),
        Location::ThisPc => pages::this_pc(app, ui),
        _ => files(app, ui),
    }
    external_drop(app, ui);
}

fn files(app: &mut App, ui: &mut Ui) {
    let full = ui.max_rect();
    match app.tab().mode {
        ViewMode::Details => details(app, ui),
        ViewMode::List => list(app, ui),
        _ => grid(app, ui),
    }
    let p = app.pal;
    let tb = app.tab();
    // Loading indicator (thin bar at the top, like Explorer's address bar progress).
    let deep = matches!(&tb.loc, Location::Search { mode, .. } if mode.deep);
    if tb.loading && !deep && tb.load_started.elapsed().as_millis() > 120 {
        let bar = Rect::from_min_size(full.min + vec2(16.0, 0.0), vec2(full.width() - 32.0, 3.0));
        widgets::progress_bar(ui, bar, None, p.primary, Color32::TRANSPARENT);
    }
    if tb.view.is_empty() {
        let msg = if let Some(e) = &tb.error {
            Some(format!("{}\n\n{}", t("Location is not available"), e))
        } else if tb.loading {
            if tb.load_started.elapsed().as_millis() > 250 {
                Some(if tb.loc.is_search() || matches!(tb.loc, Location::Gallery) {
                    t("Searching...").to_string()
                } else {
                    t("Working on it...").to_string()
                })
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
                None
            }
        } else if tb.loc.is_search() {
            Some(t("No items match your search.").to_string())
        } else if tb.find.as_deref().is_some_and(|f| !f.trim().is_empty()) && !tb.entries.is_empty() {
            Some(t("No items in this folder match your search.").to_string())
        } else if matches!(tb.loc, Location::RecycleBin) {
            Some(t("Recycle Bin is empty.").to_string())
        } else if matches!(tb.loc, Location::Gallery) {
            Some(t("Your photos will show up here.").to_string())
        } else {
            Some(t("This folder is empty.").to_string())
        };
        if let Some(msg) = msg {
            let c = full.center() - vec2(0.0, full.height() * 0.12);
            let icon = if tb.error.is_some() { icons::ICON_ERROR } else if tb.loading { icons::ICON_HOURGLASS_EMPTY } else { icons::ICON_FOLDER_OPEN };
            icons::paint(ui.painter(), c - vec2(0.0, 40.0), icons::outlined(icon), 48.0, p.on_surface_variant.gamma_multiply(0.6));
            let g = widgets::elided_centered(ui, &msg, theme::body(14.0), p.on_surface_variant, full.width() * 0.7, 6);
            let gh = g.size().y;
            ui.painter().galley(pos2(widgets::center_x(&g, c.x), c.y), g, p.on_surface_variant);
            // Nothing found: offer to search every sub-folder (and contents).
            let query = match &tb.loc {
                Location::Search { query, mode, .. } => Some((query.clone(), !mode.deep)),
                _ => tb.find.clone().filter(|f| !f.trim().is_empty() && !tb.entries.is_empty()).map(|f| (f, true)),
            };
            if let (Some((q, deeper)), false, None) = (query, tb.loading, &tb.error) {
                let w = (crate::ui::searchpanel::deep_controls_width(ui, deeper) + 20.0).min(full.width() - 20.0);
                let area = Rect::from_min_size(pos2(c.x - w / 2.0, c.y + gh + 14.0), vec2(w, 40.0));
                let mut cu = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(area)
                        .layout(egui::Layout::left_to_right(egui::Align::Center).with_main_align(egui::Align::Center)),
                );
                crate::ui::searchpanel::deep_controls(app, &mut cu, &q, deeper);
            }
        }
    }
}

/// Thumbnail or system icon for an icon of `size` points. System icons come
/// at the exact designed pixel size (16 px small icons in Details / List,
/// like Explorer) so they stay crisp.
fn thumb_for(o: &Opts, e: &FileEntry, size: f32, big: bool) -> Option<TextureHandle> {
    let px = (size * o.ppp).round().max(1.0) as u32;
    if !o.thumbs {
        if o.system_icons && !e.is_dir && !e.is_virtual() {
            return crate::thumbs::get_sized(e, true, px, false);
        }
        return None;
    }
    let own_icon = matches!(e.kind(), FileKind::Executable | FileKind::Shortcut);
    if !big && !o.system_icons && !own_icon {
        return None;
    }
    crate::thumbs::get_sized(e, o.system_icons, px, big || o.system_icons)
}

/// Paints a texture fitted (aspect preserved) into `area`, bottom-centered.
/// A texture close to the area's size in physical pixels (system icons) is
/// drawn 1:1, aligned on the pixel grid: no resampling, no blur.
fn paint_thumb(ui: &Ui, area: Rect, tex: &TextureHandle, alpha: f32, p: &Palette, frame: bool) -> Rect {
    let ppp = ui.ctx().pixels_per_point();
    let size = tex.size_vec2();
    let native = size / ppp;
    let ratio = (native.x / area.width()).max(native.y / area.height());
    // Square textures (icons) only: content thumbnails always fit the area.
    let r = if (size.x - size.y).abs() < 0.5 && (0.7..=1.08).contains(&ratio) {
        let c = area.center();
        let min = pos2(((c.x - native.x / 2.0) * ppp).round() / ppp, ((c.y - native.y / 2.0) * ppp).round() / ppp);
        Rect::from_min_size(min, native)
    } else {
        let scale = (area.width() / size.x).min(area.height() / size.y);
        let draw = size * scale;
        let r = Rect::from_min_size(pos2(area.center().x - draw.x / 2.0, area.max.y - draw.y), draw);
        if draw.y < area.height() * 0.98 {
            Rect::from_center_size(area.center(), draw)
        } else {
            r
        }
    };
    egui::Image::new((tex.id(), r.size()))
        .corner_radius(if frame { widgets::ui_radius(6) } else { 0 })
        .tint(Color32::WHITE.gamma_multiply(alpha))
        .paint_at(ui, r);
    if frame {
        ui.painter().rect_stroke(r, widgets::ui_radius(6), Stroke::new(1.0, p.outline_variant.gamma_multiply(0.7 * alpha)), StrokeKind::Outside);
    }
    r
}

/// "Display file icon on thumbnails": small type icon at the bottom-right.
fn paint_icon_badge(ui: &Ui, thumb: Rect, e: &FileEntry, p: &Palette, alpha: f32) {
    let s = (thumb.width().min(thumb.height()) * 0.32).clamp(14.0, 28.0);
    let r = Rect::from_min_size(thumb.max - vec2(s + 2.0, s + 2.0), vec2(s, s));
    ui.painter().rect_filled(r.expand(2.0), widgets::ui_radius(4), p.card.gamma_multiply(0.92 * alpha));
    icons::paint_entry_icon(ui.painter(), r, e, p, alpha);
}

fn item_alpha(app_cut: &HashSet<PathBuf>, e: &FileEntry) -> f32 {
    if app_cut.contains(&e.path) {
        0.45
    } else if e.is_hidden() {
        0.6
    } else {
        1.0
    }
}

fn cut_set(app: &App) -> HashSet<PathBuf> {
    match &app.clip {
        Some(c) if c.cut => c.paths.iter().cloned().collect(),
        _ => HashSet::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_item_bg(ui: &Ui, r: Rect, selected: bool, hovered: bool, focused: bool, drop: bool, p: &Palette, radius: u8) {
    let painter = ui.painter();
    // Centralize the selected/hovered/drop corner policy. Round mode uses a
    // larger radius for rows and tiles; Default follows the OS; Square stays 2px.
    let radius = widgets::ui_radius(radius.max(16));
    if drop {
        painter.rect_filled(r, radius, p.primary_container);
        painter.rect_stroke(r, radius, Stroke::new(1.5, p.primary), StrokeKind::Inside);
        return;
    }
    if selected {
        painter.rect_filled(r, radius, if hovered { p.selection_hover() } else { p.selection() });
    } else if hovered {
        painter.rect_filled(r, radius, p.hover());
    }
    if focused {
        painter.rect_stroke(r, radius, Stroke::new(1.5, p.focus_ring()), StrokeKind::Inside);
    }
}

pub fn same_volume(paths: &[PathBuf], dest: &Path) -> bool {
    if paths.is_empty() {
        return true;
    }
    #[cfg(windows)]
    {
        let root = |p: &Path| {
            p.components()
                .next()
                .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        };
        let dest_root = root(dest);
        paths.iter().all(|path| root(path) == dest_root)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let dev = |p: &Path| std::fs::metadata(p).map(|m| m.dev()).ok();
        let dest_dev = dev(dest);
        paths.iter().all(|path| dev(path) == dest_dev)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (paths, dest);
        true
    }
}

pub fn should_copy_on_drop(paths: &[PathBuf], dest: &Path, modifiers: egui::Modifiers) -> bool {
    should_copy_on_drop_for_volume(same_volume(paths, dest), modifiers)
}

fn should_copy_on_drop_for_volume(same_volume: bool, modifiers: egui::Modifiers) -> bool {
    if modifiers.shift {
        false
    } else {
        modifiers.command || !same_volume
    }
}

#[cfg(test)]
mod drop_tests {
    use super::should_copy_on_drop_for_volume;
    use egui::Modifiers;

    #[test]
    fn drop_action_uses_volume_and_modifiers() {
        assert!(!should_copy_on_drop_for_volume(true, Modifiers::NONE));
        assert!(should_copy_on_drop_for_volume(false, Modifiers::NONE));
        assert!(should_copy_on_drop_for_volume(true, Modifiers::COMMAND));
        assert!(!should_copy_on_drop_for_volume(false, Modifiers::SHIFT));
    }

    #[cfg(windows)]
    #[test]
    fn mixed_volume_sources_default_to_copy() {
        use super::same_volume;
        use std::path::{Path, PathBuf};

        let paths = [PathBuf::from(r"C:\first.txt"), PathBuf::from(r"D:\second.txt")];
        assert!(!same_volume(&paths, Path::new(r"C:\target")));
    }
}

/// Common interaction for an item response.
fn handle_item(app: &mut App, ui: &Ui, resp: &Response, idx: u32, o: &Opts) {
    let ti = app.active;
    // While the inline TextEdit is active for this item, its own response must
    // own pointer input. Do not let the underlying file-row response process
    // the same right-click, clear focus, start a drag, or open the item menu.
    if app.tabs[ti].rename.as_ref().is_some_and(|rename| rename.idx == idx) {
        return;
    }
    let mods = ui.input(|i| i.modifiers);
    let (is_dir, path) = {
        let e = &app.tabs[ti].entries[idx as usize];
        (e.is_dir, e.path.clone())
    };
    if (egui::DragAndDrop::has_payload_of_type::<DragPayload>(ui.ctx()) || app.drag_candidate.is_some())
        && resp.contains_pointer()
    {
        let dest = if is_dir {
            Some(path.clone())
        } else {
            app.tabs[ti].loc.target_dir().map(Path::to_path_buf)
        };
        if let Some(dest) = dest {
            app.drop_hover_target = Some(dest);
        }
    }
    let can_rename = !matches!(app.tabs[ti].loc, Location::RecycleBin | Location::Archive { .. })
        && !app.tabs[ti].entries[idx as usize].is_virtual();
    let (primary_pressed, primary_down, pointer_pos) = ui.input(|i| {
        (
            i.pointer.button_pressed(egui::PointerButton::Primary),
            i.pointer.button_down(egui::PointerButton::Primary),
            i.pointer.interact_pos(),
        )
    });
    if primary_pressed && resp.hovered() {
        app.text_input_focused = false;
        ui.ctx().memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        });
    }
    if can_rename && primary_pressed && resp.hovered() {
        if let Some(pos) = pointer_pos {
            app.tabs[ti].rename_press = Some((path.clone(), pos, Instant::now()));
        }
    }
    if let Some((pressed_path, start_pos, started)) = app.tabs[ti].rename_press.as_ref() {
        if pressed_path == &path {
            let moved = pointer_pos.is_none_or(|pos| pos.distance(*start_pos) > 5.0);
            if !primary_down || resp.dragged() || moved {
                app.tabs[ti].rename_press = None;
            } else if can_rename && started.elapsed() >= crate::tab::LONG_PRESS_RENAME_DELAY {
                app.tabs[ti].rename_press = None;
                app.tabs[ti].select_only(idx);
                app.tabs[ti].focus = Some(idx);
                app.cmds.push(Cmd::Rename);
            }
        } else if !primary_down {
            app.tabs[ti].rename_press = None;
        }
    }
    if o.single_click && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        // A click on the file surface transfers keyboard ownership away from
        // a previously focused address/search TextEdit.  Without this, egui
        // continues to report keyboard input wanted and Explorer shortcuts
        // (Ctrl+C/X/V, F2, Delete) never reach App::handle_keys.
        ui.ctx().memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        });
        app.tabs[ti].rename_press = None;
        let now = Instant::now();
        let slow_rename = can_rename
            && app.tabs[ti].is_selected(idx)
            && is_slow_second_click(app.tabs[ti].last_item_click.as_ref(), &path, now);
        if app.tabs[ti].rename.as_ref().is_some_and(|r| r.idx != idx) {
            app.cmds.push(Cmd::CommitRename);
        }
        let checkbox_hit = o.checkboxes
            && resp
                .interact_pointer_pos()
                .is_some_and(|pp| pp.x < resp.rect.min.x + 30.0);
        if checkbox_hit {
            app.tabs[ti].toggle(idx);
        } else if slow_rename {
            app.tabs[ti].select_only(idx);
            app.tabs[ti].focus = Some(idx);
            app.tabs[ti].last_item_click = None;
            app.cmds.push(Cmd::Rename);
        } else {
            app.tabs[ti].click_select(idx, mods.command, mods.shift);
            app.tabs[ti].last_item_click = Some((path.clone(), now));
            if o.single_click && !mods.command && !mods.shift {
                app.cmds.push(Cmd::OpenSelected { new_tab: false });
            }
        }
        app.kb_focus_visible = false;
        app.update_preview();
    }
    if resp.double_clicked() && !o.single_click {
        app.tabs[ti].select_only(idx);
        app.cmds.push(Cmd::OpenSelected { new_tab: false });
    }
    if resp.middle_clicked() && is_dir {
        app.cmds.push(Cmd::OpenInNewTab(path.clone()));
    }
    if resp.secondary_clicked() && !app.tabs[ti].is_selected(idx) {
        app.tabs[ti].select_only(idx);
        app.update_preview();
    }
    if primary_pressed
        && resp.hovered()
        && !matches!(app.tabs[ti].loc, Location::RecycleBin | Location::ThisPc | Location::Archive { .. })
        && !app.tabs[ti].entries[idx as usize].is_virtual()
    {
        if let Some(start) = pointer_pos.or_else(|| ui.ctx().pointer_latest_pos()) {
            let selected = app.tabs[ti].is_selected(idx);
            let paths = if selected {
                app.tabs[ti].selected_paths()
            } else {
                vec![path.clone()]
            };
            if !paths.is_empty() {
                app.drag_candidate = Some(crate::app::DragCandidate {
                    start,
                    tab_id: app.tabs[ti].id,
                    source_index: idx,
                    select_source_on_start: !selected,
                    payload: DragPayload { paths },
                });
            }
        }
    }
    if resp.drag_started_by(egui::PointerButton::Primary)
        && !matches!(app.tabs[ti].loc, Location::RecycleBin | Location::ThisPc | Location::Archive { .. })
        && !app.tabs[ti].entries[idx as usize].is_virtual()
    {
        let candidate = app
            .drag_candidate
            .take()
            .filter(|candidate| candidate.tab_id == app.tabs[ti].id && candidate.source_index == idx);
        let payload = if let Some(candidate) = candidate {
            if candidate.select_source_on_start {
                app.tabs[ti].select_only(idx);
            }
            candidate.payload
        } else {
            if !app.tabs[ti].is_selected(idx) {
                app.tabs[ti].select_only(idx);
            }
            DragPayload {
                paths: app.tabs[ti].selected_paths(),
            }
        };
        if !payload.paths.is_empty() {
            app.drag_out_pending = Some(payload.clone());
            egui::DragAndDrop::set_payload(ui.ctx(), payload);
        }
    }
    // Drop target: folders receive into themselves, files into the current folder.
    if let Some(payload) = resp.dnd_release_payload::<DragPayload>() {
        app.drag_candidate = None;
        app.drag_out_pending = None;
        let dest = if is_dir {
            Some(path.clone())
        } else {
            app.tabs[ti].loc.target_dir().map(Path::to_path_buf)
        };
        if let Some(dest) = dest {
            let copy = should_copy_on_drop(&payload.paths, &dest, mods);
            app.cmds.push(Cmd::Drop {
                paths: payload.paths.clone(),
                dest,
                copy,
            });
        }
    }
    resp.context_menu(|ui| menus::item_menu(app, ui));
}

fn is_drop_target(ui: &Ui, resp: &Response, e: &FileEntry) -> bool {
    e.is_dir
        && resp.contains_pointer()
        && egui::DragAndDrop::payload::<DragPayload>(ui.ctx())
            .is_some_and(|p| !p.paths.iter().any(|x| x == &e.path))
}

#[cfg(test)]
mod interaction_tests {
    use super::is_slow_second_click;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    #[test]
    fn slow_second_click_renames_only_the_same_item_within_the_click_window() {
        let path = PathBuf::from("C:/example.txt");
        let now = Instant::now();

        assert!(is_slow_second_click(
            Some(&(path.clone(), now - Duration::from_millis(800))),
            &path,
            now
        ));
        assert!(!is_slow_second_click(
            Some(&(path.clone(), now - Duration::from_millis(200))),
            &path,
            now
        ));
        assert!(!is_slow_second_click(
            Some(&(path.clone(), now - Duration::from_secs(4))),
            &path,
            now
        ));
        assert!(!is_slow_second_click(
            Some(&(PathBuf::from("C:/other.txt"), now - Duration::from_millis(800))),
            &path,
            now
        ));
    }

    #[test]
    fn right_click_keeps_the_previously_highlighted_rename_range() {
        let name = "résumé.txt";
        let highlighted = Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(1),
            egui::text::CCursor::new(6),
        ));
        assert_eq!(
            super::selected_char_bounds(
                name,
                super::context_menu_cursor_range(name, None, highlighted),
            ),
            Some((1, 6)),
        );
        assert_eq!(
            super::context_menu_selection(name, None, Some((1, 6))),
            Some((1, 6)),
            "a popup frame must retain the saved selection when egui temporarily reports no range",
        );
        assert_eq!(
            super::context_menu_selection(name, None, Some((1, name.chars().count() + 1))),
            None,
            "stale ranges outside the current text must not enable Cut/Copy",
        );

        let current = Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(2),
            egui::text::CCursor::new(5),
        ));
        assert_eq!(
            super::selected_char_bounds(
                name,
                super::context_menu_cursor_range(name, current, highlighted),
            ),
            Some((2, 5)),
        );
    }

    #[test]
    fn rename_selection_uses_character_ranges_and_utf8_byte_offsets() {
        let name = "résumé.txt";
        assert_eq!(super::char_to_byte_index(name, 0), 0);
        assert_eq!(super::char_to_byte_index(name, 2), 3);
        assert_eq!(super::char_to_byte_index(name, name.chars().count()), name.len());

        let range = egui::text::CCursorRange::two(
            egui::text::CCursor::new(1),
            egui::text::CCursor::new(6),
        );
        assert_eq!(super::selected_char_bounds(name, Some(range)), Some((1, 6)));
        assert_eq!(super::selected_char_bounds(name, None), None);
    }
}

/// Background: click to deselect, marquee selection, context menu, drops.
fn background(app: &mut App, ui: &Ui, bg: &Response, geo: &Geo, n: usize) {
    let ti = app.active;
    let origin = geo.origin();
    let mods = ui.input(|i| i.modifiers);
    let rename_active = app.tabs[ti].rename.is_some();
    if !rename_active && (bg.clicked() || bg.secondary_clicked()) {
        app.text_input_focused = false;
        ui.ctx().memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        });
        if !mods.command {
            app.tabs[ti].clear_selection();
            app.update_preview();
        }
        app.kb_focus_visible = false;
    }
    if !rename_active && bg.drag_started_by(egui::PointerButton::Primary) {
        if let Some(pp) = bg.interact_pointer_pos() {
            let start = (pp - origin).to_pos2();
            let base = if mods.command || mods.shift { Some(app.tabs[ti].sel.clone()) } else { None };
            app.tabs[ti].marquee = Some(Marquee { start, cur: start, base });
        }
    }
    if !rename_active && bg.dragged() {
        if let (Some(pp), Some(_)) = (ui.ctx().pointer_latest_pos(), app.tabs[ti].marquee.as_ref()) {
            let cur = (pp - origin).to_pos2();
            let t = &mut app.tabs[ti];
            let m = t.marquee.as_mut().unwrap();
            m.cur = cur;
            let r = Rect::from_two_pos(m.start, m.cur);
            let base = m.base.clone();
            let hits = geo.hits(r, n);
            match base {
                Some(b) => t.sel = b,
                None => t.sel.iter_mut().for_each(|s| *s = false),
            }
            for pos in hits {
                let i = t.view[pos] as usize;
                t.sel[i] = true;
            }
            t.sel_count = t.sel.iter().filter(|s| **s).count();
            // Auto-scroll near the edges.
            let clip = ui.clip_rect();
            let mut d = Vec2::ZERO;
            if pp.y > clip.max.y - 24.0 {
                d.y = -14.0;
            } else if pp.y < clip.min.y + 24.0 {
                d.y = 14.0;
            }
            if pp.x > clip.max.x - 24.0 {
                d.x = -14.0;
            } else if pp.x < clip.min.x + 24.0 {
                d.x = 14.0;
            }
            if d != Vec2::ZERO {
                ui.scroll_with_delta(d);
                ui.ctx().request_repaint();
            }
        }
    }
    if !rename_active && bg.drag_stopped() {
        app.tabs[ti].marquee = None;
        app.update_preview();
    }
    if !rename_active {
        if app.drop_hover_target.is_none()
            && (egui::DragAndDrop::has_payload_of_type::<DragPayload>(ui.ctx()) || app.drag_candidate.is_some())
            && bg.contains_pointer()
        {
            app.drop_hover_target = app.tabs[ti].loc.target_dir().map(Path::to_path_buf);
        }
        if let Some(payload) = bg.dnd_release_payload::<DragPayload>() {
            app.drag_candidate = None;
            app.drag_out_pending = None;
            if let Some(dest) = app.tabs[ti].loc.target_dir().map(Path::to_path_buf) {
                let copy = should_copy_on_drop(&payload.paths, &dest, mods);
                app.cmds.push(Cmd::Drop {
                    paths: payload.paths.clone(),
                    dest,
                    copy,
                });
            }
        }
        bg.context_menu(|ui| menus::background_menu(app, ui));
    }
}

/// Selection rectangle, painted after the items so it stays on top of them.
fn paint_marquee(app: &App, ui: &Ui, origin: Pos2) {
    let p = app.pal;
    if let Some(m) = &app.tab().marquee {
        let r = Rect::from_two_pos(m.start, m.cur).translate(origin.to_vec2());
        ui.painter().rect_filled(r, widgets::ui_radius(4), p.primary.gamma_multiply(0.16));
        ui.painter().rect_stroke(r, widgets::ui_radius(4), Stroke::new(1.0, p.primary), StrokeKind::Inside);
    }
}

fn char_to_byte_index(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map_or(text.len(), |(byte_index, _)| byte_index)
}

fn selected_char_bounds(text: &str, range: Option<CCursorRange>) -> Option<(usize, usize)> {
    let range = range?;
    // egui 0.36 stores cursor positions as CharIndex. Convert explicitly
    // before doing usize bounds checks and byte-offset calculations.
    let a: usize = range.primary.index.into();
    let b: usize = range.secondary.index.into();
    let a = a.min(text.chars().count());
    let b = b.min(text.chars().count());
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    (start < end).then_some((start, end))
}

fn context_menu_cursor_range(
    text: &str,
    current: Option<CCursorRange>,
    previous: Option<CCursorRange>,
) -> Option<CCursorRange> {
    if selected_char_bounds(text, current).is_some() {
        current
    } else if selected_char_bounds(text, previous).is_some() {
        previous
    } else {
        current
    }
}

fn valid_saved_selection(text: &str, selection: Option<(usize, usize)>) -> Option<(usize, usize)> {
    let (start, end) = selection?;
    (start < end && end <= text.chars().count()).then_some((start, end))
}

fn cursor_range_from_bounds(bounds: (usize, usize)) -> CCursorRange {
    CCursorRange::two(CCursor::new(bounds.0), CCursor::new(bounds.1))
}

/// A right-click or an open context menu may temporarily make egui report a
/// collapsed caret. Prefer the stored selection in those frames; ordinary
/// editor clicks and caret-navigation events deliberately clear the snapshot.
fn context_menu_selection(
    text: &str,
    current: Option<CCursorRange>,
    saved: Option<(usize, usize)>,
) -> Option<(usize, usize)> {
    selected_char_bounds(text, current).or_else(|| valid_saved_selection(text, saved))
}

fn rename_editor(app: &mut App, ui: &mut Ui, rect: Rect, multiline: bool) {
    let ti = app.active;
    let p = app.pal;
    let id = Id::new(("rename", app.tabs[ti].id));
    let Some(rename) = app.tabs[ti].rename.as_mut() else { return };
    let mut text = rename.text.clone();
    let original_text = text.clone();
    // Keep the range outside egui's transient focus state. Opening a popup
    // transfers pointer focus away from TextEdit and can otherwise erase the
    // selection before the popup evaluates Cut/Copy availability.
    let mut saved_selection = valid_saved_selection(&text, rename.selection);
    let previous_cursor_range = TextEdit::load_state(ui.ctx(), id)
        .and_then(|state| state.cursor.char_range());
    if saved_selection.is_none() {
        saved_selection = selected_char_bounds(&text, previous_cursor_range);
    }
    ui.painter().rect_filled(rect, widgets::ui_radius(4), p.surface_lowest);
    let edit = if multiline {
        TextEdit::multiline(&mut text).desired_rows(2).horizontal_align(egui::Align::Center).vertical_align(egui::Align::Min)
    } else {
        TextEdit::singleline(&mut text).horizontal_align(egui::Align::Min).vertical_align(egui::Align::Center)
    };
    let resp = ui.put(
        rect,
        edit.id(id)
            .font(theme::body(13.0))
            .margin(vec2(4.0, 2.0))
            .desired_width(rect.width()),
    );
    ui.painter().rect_stroke(rect, widgets::ui_radius(4), Stroke::new(1.5, p.primary), StrokeKind::Outside);
    if resp.has_focus() { app.text_input_focused = true; }
    if rename.init {
        rename.init = false;
        resp.request_focus();
        let is_dir = rename.path.is_dir();
        let stem = if is_dir { text.chars().count() } else { util::split_ext(&text).0.chars().count() };
        let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let initial = (0, stem);
        saved_selection = valid_saved_selection(&text, Some(initial));
        state.cursor.set_char_range(Some(cursor_range_from_bounds(initial)));
        state.store(ui.ctx(), id);
    }

    // Attach the editor menu to the TextEdit response. The saved selection is
    // authoritative if a secondary click or popup has temporarily collapsed
    // egui's live cursor range.
    let mut cursor_range = TextEdit::load_state(ui.ctx(), id)
        .and_then(|state| state.cursor.char_range());
    let secondary_clicked = resp.secondary_clicked();
    let caret_navigation = ui.input(|input| {
        [
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
            egui::Key::ArrowUp,
            egui::Key::ArrowDown,
            egui::Key::Home,
            egui::Key::End,
            egui::Key::Backspace,
            egui::Key::Delete,
        ]
        .into_iter()
        .any(|key| input.key_pressed(key))
    });
    let current_selection = selected_char_bounds(&text, cursor_range);
    if let Some(bounds) = current_selection {
        saved_selection = Some(bounds);
    } else if secondary_clicked {
        if let Some(bounds) = valid_saved_selection(&text, saved_selection)
            .or_else(|| selected_char_bounds(&text, previous_cursor_range))
        {
            saved_selection = Some(bounds);
            cursor_range = Some(cursor_range_from_bounds(bounds));
        }
    } else if text != original_text || resp.clicked() {
        saved_selection = None;
    }
    if secondary_clicked {
        resp.request_focus();
        app.text_input_focused = true;
    }

    let mut rename_menu_visible = false;
    let mut restore_editor_focus = false;
    let menu_selection = context_menu_selection(&text, cursor_range, saved_selection);
    resp.context_menu(|menu| {
        rename_menu_visible = true;
        widgets::menu_frame(menu, 210.0);
        let selection = menu_selection;
        let has_selection = selection.is_some();
        if widgets::menu_item(menu, None, t("Cut"), Some("Ctrl+X"), has_selection).clicked() {
            if let Some((start, end)) = selection {
                let from = char_to_byte_index(&text, start);
                let to = char_to_byte_index(&text, end);
                let removed = text[from..to].to_owned();
                menu.ctx().copy_text(removed);
                text.replace_range(from..to, "");
                cursor_range = Some(CCursorRange::two(CCursor::new(start), CCursor::new(start)));
                saved_selection = None;
            }
            restore_editor_focus = true;
            menu.close();
        }
        if widgets::menu_item(menu, None, t("Copy"), Some("Ctrl+C"), has_selection).clicked() {
            if let Some((start, end)) = selection {
                let from = char_to_byte_index(&text, start);
                let to = char_to_byte_index(&text, end);
                menu.ctx().copy_text(text[from..to].to_owned());
            }
            restore_editor_focus = true;
            menu.close();
        }
        let clipboard_text = arboard::Clipboard::new()
            .ok()
            .and_then(|mut clipboard| clipboard.get_text().ok());
        let paste_enabled = clipboard_text.is_some();
        if widgets::menu_item(menu, None, t("Paste"), Some("Ctrl+V"), paste_enabled).clicked() {
            if let Some(paste) = clipboard_text {
                let selection = menu_selection.or_else(|| selected_char_bounds(&text, cursor_range));
                let (start, end) = selection.unwrap_or_else(|| {
                    let cursor = cursor_range.map_or(text.chars().count(), |range| {
                        let cursor: usize = range.primary.index.into();
                        cursor
                    });
                    (cursor.min(text.chars().count()), cursor.min(text.chars().count()))
                });
                let from = char_to_byte_index(&text, start);
                let to = char_to_byte_index(&text, end);
                let paste = paste.replace("\r\n", "\n").replace('\n', "");
                text.replace_range(from..to, &paste);
                let cursor = start + paste.chars().count();
                cursor_range = Some(CCursorRange::two(CCursor::new(cursor), CCursor::new(cursor)));
                saved_selection = None;
            }
            restore_editor_focus = true;
            menu.close();
        }
        menu.separator();
        if widgets::menu_item(menu, None, t("Select all"), Some("Ctrl+A"), !text.is_empty()).clicked() {
            let end = text.chars().count();
            cursor_range = Some(cursor_range_from_bounds((0, end)));
            saved_selection = valid_saved_selection(&text, Some((0, end)));
            restore_editor_focus = true;
            menu.close();
        }
    });
    if !rename_menu_visible && resp.has_focus() && caret_navigation {
        saved_selection = None;
    }
    if restore_editor_focus {
        resp.request_focus();
        app.text_input_focused = true;
    }
    // The popup can take several frames to render. Re-apply the saved range
    // while it is open, and after Copy, so the selected characters remain
    // visibly highlighted rather than merely enabling the menu command.
    if secondary_clicked || rename_menu_visible || restore_editor_focus {
        if let Some(bounds) = valid_saved_selection(&text, saved_selection) {
            cursor_range = Some(cursor_range_from_bounds(bounds));
        }
    }
    if let Some(range) = cursor_range {
        let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(range));
        state.store(ui.ctx(), id);
    }

    // Enter commits even in multi-line mode.
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    if multiline && enter {
        text = text.replace('\n', "");
    }
    if let Some(rename) = app.tabs[ti].rename.as_mut() {
        rename.text = text.replace('\n', "");
        rename.selection = valid_saved_selection(&rename.text, saved_selection);
    }
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if escape {
        app.tabs[ti].rename = None;
    } else if (resp.lost_focus() && !rename_menu_visible) || (multiline && enter) {
        app.cmds.push(Cmd::CommitRename);
    }
}

// ---------------------------------------------------------------------------
// Details view

#[derive(Clone, Copy, PartialEq)]
enum Col {
    Name,
    Modified,
    Type,
    Size,
    Created,
    Location,
    Deleted,
}

impl Col {
    fn label(self, loc: &Location) -> &'static str {
        match self {
            Col::Name => t("Name"),
            Col::Modified => t("Date modified"),
            Col::Type => t("Type"),
            Col::Size => t("Size"),
            Col::Created => t("Date created"),
            Col::Location => {
                if matches!(loc, Location::RecycleBin) {
                    t("Original location")
                } else {
                    t("Folder path")
                }
            }
            Col::Deleted => t("Date deleted"),
        }
    }
    fn sort(self) -> SortColumn {
        match self {
            Col::Name => SortColumn::Name,
            Col::Modified => SortColumn::Modified,
            Col::Type => SortColumn::Type,
            Col::Size => SortColumn::Size,
            Col::Created => SortColumn::Created,
            Col::Location => SortColumn::Location,
            Col::Deleted => SortColumn::Deleted,
        }
    }
    fn width(self, c: &Columns) -> f32 {
        match self {
            Col::Name => c.name,
            Col::Modified | Col::Deleted => c.modified,
            Col::Type => c.kind,
            Col::Size => c.size,
            Col::Created => c.created,
            Col::Location => c.location,
        }
    }
    fn set_width(self, c: &mut Columns, w: f32) {
        let w = w.clamp(50.0, 1200.0);
        match self {
            Col::Name => c.name = w,
            Col::Modified | Col::Deleted => c.modified = w,
            Col::Type => c.kind = w,
            Col::Size => c.size = w,
            Col::Created => c.created = w,
            Col::Location => c.location = w,
        }
    }
}

fn columns_for(loc: &Location, c: &Columns) -> Vec<Col> {
    match loc {
        Location::RecycleBin => vec![Col::Name, Col::Location, Col::Deleted, Col::Size, Col::Type],
        Location::Search { .. } | Location::Gallery => {
            let mut v = vec![Col::Name, Col::Modified, Col::Type, Col::Size, Col::Location];
            if c.show_created {
                v.insert(4, Col::Created);
            }
            v
        }
        _ => {
            let mut v = vec![Col::Name];
            if c.show_modified {
                v.push(Col::Modified);
            }
            if c.show_kind {
                v.push(Col::Type);
            }
            if c.show_size {
                v.push(Col::Size);
            }
            if c.show_created {
                v.push(Col::Created);
            }
            v
        }
    }
}

fn cell_text(col: Col, e: &FileEntry) -> String {
    match col {
        Col::Name => String::new(),
        Col::Modified => util::format_date(e.modified),
        Col::Created => util::format_date(e.created),
        Col::Type => e.type_name(),
        Col::Size => {
            if e.is_dir {
                String::new()
            } else {
                util::format_size_kb(e.size)
            }
        }
        Col::Location => e.extra.as_ref().map(|x| x.location.clone()).unwrap_or_default(),
        Col::Deleted => util::format_date(e.extra.as_ref().map(|x| x.deleted).unwrap_or(0)),
    }
}

fn details(app: &mut App, ui: &mut Ui) {
    let ti = app.active;
    let p = app.pal;
    let o = opts(app);
    let row_h = if o.compact { 26.0 } else { 32.0 };
    let header_h = 34.0;
    let loc = app.tabs[ti].loc.clone();
    let cols = columns_for(&loc, &app.s.columns);
    let chk_w = if o.checkboxes { 30.0 } else { 0.0 };
    let left = 12.0;
    let total_w = left + chk_w + cols.iter().map(|c| c.width(&app.s.columns)).sum::<f32>() + 24.0;
    let n = app.tabs[ti].view.len();
    let tab_id = app.tabs[ti].id;
    let cut = cut_set(app);
    let mut sa = ScrollArea::both().id_salt(("details", tab_id)).auto_shrink(false);
    if app.tabs[ti].reset_scroll {
        sa = sa.scroll_offset(Vec2::ZERO);
        app.tabs[ti].reset_scroll = false;
    }
    sa.show_viewport(ui, |ui, vp| {
        let content_w = total_w.max(vp.width());
        // Like Explorer, free space stays below the rows and to the right of
        // the columns: clicking there is "the folder background" (right-click
        // > New folder, marquee, deselect).
        let content_h = (header_h + n as f32 * row_h + row_h * 2.0).max(vp.height());
        let rows_w = (total_w - 24.0 + 8.0).min(content_w);
        let (rect, bg) = ui.allocate_exact_size(vec2(content_w, content_h), Sense::click_and_drag());
        let origin = rect.min;
        let geo = Geo::Rows {
            origin,
            top: header_h,
            row_h,
            width: rows_w,
        };
        app.tabs[ti].layout = LayoutInfo {
            cols: 1,
            rows_per_page: ((vp.height() - header_h) / row_h).floor().max(1.0) as usize,
            column_major: false,
        };
        if app.tabs[ti].scroll_to_focus {
            app.tabs[ti].scroll_to_focus = false;
            if let Some(fp) = app.tabs[ti].focus_pos() {
                let r = geo.item_rect(fp);
                ui.scroll_to_rect(r.with_min_y(r.min.y - header_h), None);
            }
        }
        background(app, ui, &bg, &geo, n);

        let first = ((vp.min.y - header_h) / row_h).floor().max(0.0) as usize;
        let last = (((vp.max.y - header_h) / row_h).ceil().max(0.0) as usize).min(n);
        let mut rename_rect = None;
        for pos in first..last {
            let idx = app.tabs[ti].view[pos];
            let r = geo.item_rect(pos);
            let resp = ui.interact(r, Id::new(("item", tab_id, idx)), Sense::click_and_drag());
            let e = &app.tabs[ti].entries[idx as usize];
            let sel = app.tabs[ti].is_selected(idx);
            let focus = o.kb_focus && app.tabs[ti].focus == Some(idx);
            let drop = is_drop_target(ui, &resp, e);
            let row_rect = Rect::from_min_max(pos2(r.min.x + 4.0, r.min.y + 1.0), pos2(r.max.x - 4.0, r.max.y - 1.0));
            paint_item_bg(ui, row_rect, sel, resp.hovered(), focus, drop, &p, 6);
            let alpha = item_alpha(&cut, e);
            let mut x = r.min.x + left;
            if o.checkboxes {
                if sel || resp.hovered() || app.tabs[ti].sel_count > 0 {
                    widgets::paint_checkbox(ui.painter(), pos2(x + 12.0, r.center().y), sel, &p);
                }
                x += chk_w;
            }
            let fg = name_fg(&o, e, sel, &p);
            let fg2 = p.on_surface_variant;
            for col in &cols {
                let w = col.width(&app.s.columns);
                let cell = Rect::from_min_size(pos2(x, r.min.y), vec2(w, row_h));
                if *col == Col::Name {
                    let icon_r = Rect::from_center_size(pos2(x + 12.0, r.center().y), vec2(18.0, 18.0));
                    match thumb_for(&o, e, 16.0, false) {
                        Some(tex) => {
                            paint_thumb(ui, icon_r, &tex, alpha, &p, false);
                        }
                        None => icons::paint_entry_icon(ui.painter(), icon_r, e, &p, alpha),
                    }
                    let name_x = x + 30.0;
                    if app.tabs[ti].rename.as_ref().is_some_and(|rn| rn.idx == idx) {
                        rename_rect = Some(Rect::from_min_max(pos2(name_x - 4.0, r.min.y + 3.0), pos2(cell.max.x - 4.0, r.max.y - 3.0)));
                    } else {
                        let g = widgets::elided(ui, e.display_name(o.show_ext), theme::body(13.0), fg.gamma_multiply(alpha), w - 40.0, 1);
                        ui.painter().galley(pos2(name_x, r.center().y - g.size().y / 2.0), g, fg);
                    }
                } else {
                    let txt = cell_text(*col, e);
                    if !txt.is_empty() {
                        let g = widgets::elided(ui, &txt, theme::body(12.5), fg2.gamma_multiply(alpha), w - 20.0, 1);
                        let tx = if *col == Col::Size { cell.max.x - 14.0 - g.size().x } else { x + 10.0 };
                        ui.painter().galley(pos2(tx, r.center().y - g.size().y / 2.0), g, fg2);
                    }
                }
                x += w;
            }
            handle_item(app, ui, &resp, idx, &o);
        }
        if let Some(rr) = rename_rect {
            rename_editor(app, ui, rr, false);
        }
        paint_marquee(app, ui, origin);
        // Sticky header (painted last so it covers rows scrolling below it).
        let hy = origin.y + vp.min.y;
        details_header(app, ui, &cols, pos2(origin.x, hy), content_w, header_h, left + chk_w);
    });
}

fn details_header(app: &mut App, ui: &mut Ui, cols: &[Col], at: Pos2, width: f32, h: f32, left: f32) {
    let p = app.pal;
    let ti = app.active;
    let hr = Rect::from_min_size(at, vec2(width, h));
    let header_radius = widgets::ui_radius(14);
    let header_corners = egui::CornerRadius { nw: header_radius, ne: header_radius, sw: 0, se: 0 };
    ui.painter().rect_filled(hr, header_corners, p.card);
    ui.painter().hline(hr.x_range(), hr.max.y - 0.5, Stroke::new(1.0, p.outline_variant.gamma_multiply(0.7)));
    // Header context menu (columns).
    let bg = ui.interact(hr, Id::new("details-header-bg"), Sense::click());
    let loc = app.tabs[ti].loc.clone();
    bg.context_menu(|ui| {
        widgets::menu_frame(ui, 220.0);
        let c = &mut app.s.columns;
        let mut changed = false;
        if widgets::menu_check(ui, c.show_modified, t("Date modified"), None).clicked() {
            c.show_modified = !c.show_modified;
            changed = true;
        }
        if widgets::menu_check(ui, c.show_kind, t("Type"), None).clicked() {
            c.show_kind = !c.show_kind;
            changed = true;
        }
        if widgets::menu_check(ui, c.show_size, t("Size"), None).clicked() {
            c.show_size = !c.show_size;
            changed = true;
        }
        if widgets::menu_check(ui, c.show_created, t("Date created"), None).clicked() {
            c.show_created = !c.show_created;
            changed = true;
        }
        if changed {
            app.mark_settings_dirty();
        }
    });
    let sort = app.tabs[ti].sort;
    let mut x = at.x + left;
    for (k, col) in cols.iter().enumerate() {
        let w = col.width(&app.s.columns);
        let cell = Rect::from_min_size(pos2(x, at.y), vec2(w, h));
        let resp = ui.interact(cell.shrink2(vec2(3.0, 0.0)), Id::new(("hdr", k)), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(cell.shrink2(vec2(2.0, 4.0)), widgets::ui_radius(6), p.hover());
        }
        let label = col.label(&loc);
        let active = sort.column == col.sort();
        let font = if active { theme::semibold(12.5) } else { theme::body(12.5) };
        let g = widgets::elided(ui, label, font, p.on_surface_variant, w - 36.0, 1);
        let gw = g.size().x;
        let tx = if *col == Col::Size { cell.max.x - 14.0 - gw } else { x + 10.0 };
        ui.painter().galley(pos2(tx, cell.center().y - g.size().y / 2.0), g, p.on_surface_variant);
        if active {
            let ax = if *col == Col::Size { tx - 12.0 } else { tx + gw + 12.0 };
            icons::paint(
                ui.painter(),
                pos2(ax, cell.center().y),
                if sort.ascending { icons::ICON_ARROW_UPWARD } else { icons::ICON_ARROW_DOWNWARD },
                14.0,
                p.primary,
            );
        }
        if resp.clicked() {
            app.cmds.push(Cmd::SetSort(col.sort()));
        }
        resp.context_menu(|ui| {
            widgets::menu_frame(ui, 200.0);
            ui.label(label);
        });
        // Resize handle on the right edge.
        let handle = Rect::from_center_size(pos2(cell.max.x, cell.center().y), vec2(8.0, h));
        let hresp = ui.interact(handle, Id::new(("hdr-resize", k)), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeColumn);
        let line_col = if hresp.hovered() || hresp.dragged() { p.primary } else { p.outline_variant.gamma_multiply(0.8) };
        ui.painter().vline(cell.max.x, cell.y_range().shrink(9.0), Stroke::new(1.0, line_col));
        if hresp.dragged() {
            let dx = hresp.drag_delta().x;
            col.set_width(&mut app.s.columns, w + dx);
        }
        if hresp.drag_stopped() {
            app.mark_settings_dirty();
        }
        if hresp.double_clicked() {
            // Auto-size: fit visible content (approximate with name length).
            let max_len = app.tabs[ti]
                .view
                .iter()
                .take(2000)
                .map(|&i| {
                    let e = &app.tabs[ti].entries[i as usize];
                    if *col == Col::Name { e.name.chars().count() } else { cell_text(*col, e).chars().count() }
                })
                .max()
                .unwrap_or(10);
            col.set_width(&mut app.s.columns, max_len as f32 * 7.4 + 60.0);
            app.mark_settings_dirty();
        }
        x += w;
    }
}

// ---------------------------------------------------------------------------
// List view (column-major, horizontal scrolling)

fn list(app: &mut App, ui: &mut Ui) {
    let ti = app.active;
    let p = app.pal;
    let o = opts(app);
    let row_h = if o.compact { 24.0 } else { 28.0 };
    let col_w = 280.0;
    let pad = vec2(12.0, 10.0);
    let n = app.tabs[ti].view.len();
    let tab_id = app.tabs[ti].id;
    let cut = cut_set(app);
    let avail_h = ui.available_height();
    let rows = (((avail_h - pad.y * 2.0 - 12.0) / row_h).floor() as usize).max(1);
    let ncols = n.div_ceil(rows).max(1);
    let mut sa = ScrollArea::horizontal().id_salt(("list", tab_id)).auto_shrink(false);
    if app.tabs[ti].reset_scroll {
        sa = sa.scroll_offset(Vec2::ZERO);
        app.tabs[ti].reset_scroll = false;
    }
    sa.show_viewport(ui, |ui, vp| {
        let content = vec2((pad.x * 2.0 + ncols as f32 * col_w).max(vp.width()), vp.height().max(avail_h - 12.0));
        let (rect, bg) = ui.allocate_exact_size(content, Sense::click_and_drag());
        let geo = Geo::Columns {
            origin: rect.min,
            pad,
            col_w,
            row_h,
            rows,
        };
        app.tabs[ti].layout = LayoutInfo {
            cols: ncols,
            rows_per_page: rows,
            column_major: true,
        };
        if app.tabs[ti].scroll_to_focus {
            app.tabs[ti].scroll_to_focus = false;
            if let Some(fp) = app.tabs[ti].focus_pos() {
                ui.scroll_to_rect(geo.item_rect(fp), None);
            }
        }
        background(app, ui, &bg, &geo, n);
        let c0 = ((vp.min.x - pad.x) / col_w).floor().max(0.0) as usize;
        let c1 = (((vp.max.x - pad.x) / col_w).ceil().max(0.0) as usize).min(ncols);
        let mut rename_rect = None;
        for c in c0..c1 {
            for r_ in 0..rows {
                let pos = c * rows + r_;
                if pos >= n {
                    break;
                }
                let idx = app.tabs[ti].view[pos];
                let r = geo.item_rect(pos);
                let resp = ui.interact(r, Id::new(("item", tab_id, idx)), Sense::click_and_drag());
                let e = &app.tabs[ti].entries[idx as usize];
                let sel = app.tabs[ti].is_selected(idx);
                let focus = o.kb_focus && app.tabs[ti].focus == Some(idx);
                let drop = is_drop_target(ui, &resp, e);
                paint_item_bg(ui, r, sel, resp.hovered(), focus, drop, &p, 6);
                let alpha = item_alpha(&cut, e);
                let mut x = r.min.x + 6.0;
                if o.checkboxes {
                    if sel || resp.hovered() {
                        widgets::paint_checkbox(ui.painter(), pos2(x + 9.0, r.center().y), sel, &p);
                    }
                    x += 24.0;
                }
                let icon_r = Rect::from_center_size(pos2(x + 10.0, r.center().y), vec2(18.0, 18.0));
                match thumb_for(&o, e, 16.0, false) {
                    Some(tex) => {
                        paint_thumb(ui, icon_r, &tex, alpha, &p, false);
                    }
                    None => icons::paint_entry_icon(ui.painter(), icon_r, e, &p, alpha),
                }
                if app.tabs[ti].rename.as_ref().is_some_and(|rn| rn.idx == idx) {
                    // Text edit margin is 4 px: the edited text lands exactly on the label (x + 26).
                    rename_rect = Some(Rect::from_min_max(pos2(x + 22.0, r.min.y + 2.0), pos2(r.max.x - 2.0, r.max.y - 2.0)));
                } else {
                    let fg = name_fg(&o, e, sel, &p);
                    let g = widgets::elided(ui, e.display_name(o.show_ext), theme::body(13.0), fg.gamma_multiply(alpha), r.max.x - x - 34.0, 1);
                    ui.painter().galley(pos2(x + 26.0, r.center().y - g.size().y / 2.0), g, fg);
                }
                handle_item(app, ui, &resp, idx, &o);
            }
        }
        if let Some(rr) = rename_rect {
            rename_editor(app, ui, rr, false);
        }
        paint_marquee(app, ui, rect.min);
    });
}

// ---------------------------------------------------------------------------
// Icon / tile / content views

#[derive(Clone, Copy, PartialEq)]
enum Flow {
    Vertical,
    Horizontal,
}

fn grid_params(mode: ViewMode, compact: bool, width: f32) -> (Vec2, f32, Flow) {
    let k = if compact { 0.9 } else { 1.0 };
    match mode {
        ViewMode::ExtraLargeIcons => (vec2(228.0, 252.0) * k, 192.0 * k, Flow::Vertical),
        ViewMode::LargeIcons => (vec2(136.0, 152.0) * k, 96.0 * k, Flow::Vertical),
        ViewMode::MediumIcons => (vec2(108.0, 100.0) * k, 48.0, Flow::Vertical),
        ViewMode::SmallIcons => (vec2(250.0, if compact { 26.0 } else { 30.0 }), 18.0, Flow::Horizontal),
        ViewMode::Tiles => (vec2(300.0, 70.0 * k), 48.0, Flow::Horizontal),
        ViewMode::Content => (vec2(width.max(300.0), 62.0 * k), 40.0, Flow::Horizontal),
        _ => (vec2(124.0, 150.0), 96.0, Flow::Vertical),
    }
}

fn grid(app: &mut App, ui: &mut Ui) {
    let ti = app.active;
    let p = app.pal;
    let o = opts(app);
    let mode = app.tabs[ti].mode;
    let n = app.tabs[ti].view.len();
    let tab_id = app.tabs[ti].id;
    let cut = cut_set(app);
    let pad = vec2(12.0, 10.0);
    let avail_w = ui.available_width() - pad.x * 2.0 - 4.0;
    let (cell, icon, flow) = grid_params(mode, o.compact, avail_w);
    let cols = ((avail_w / cell.x).floor() as usize).max(1);
    // Stretch cells to use the full width (like a responsive Material grid).
    let cell = if flow == Flow::Vertical || mode == ViewMode::Content {
        vec2((avail_w / cols as f32).max(cell.x).min(cell.x * 1.25), cell.y)
    } else {
        cell
    };
    let rows = n.div_ceil(cols);
    let mut sa = ScrollArea::vertical().id_salt(("grid", tab_id)).auto_shrink(false);
    if app.tabs[ti].reset_scroll {
        sa = sa.scroll_offset(Vec2::ZERO);
        app.tabs[ti].reset_scroll = false;
    }
    let content_menu_mode = mode == ViewMode::Content;
    sa.show_viewport(ui, |ui, vp| {
        let content = vec2(vp.width(), (pad.y * 2.0 + rows as f32 * cell.y + 24.0).max(vp.height()));
        let (rect, bg) = ui.allocate_exact_size(content, Sense::click_and_drag());
        let geo = Geo::Grid {
            origin: rect.min,
            pad,
            cell,
            cols,
        };
        app.tabs[ti].layout = LayoutInfo {
            cols,
            rows_per_page: (vp.height() / cell.y).floor().max(1.0) as usize,
            column_major: false,
        };
        if app.tabs[ti].scroll_to_focus {
            app.tabs[ti].scroll_to_focus = false;
            if let Some(fp) = app.tabs[ti].focus_pos() {
                ui.scroll_to_rect(geo.item_rect(fp), None);
            }
        }
        background(app, ui, &bg, &geo, n);
        let r0 = ((vp.min.y - pad.y) / cell.y).floor().max(0.0) as usize;
        let r1 = (((vp.max.y - pad.y) / cell.y).ceil().max(0.0) as usize).min(rows);
        let mut rename_rect = None;
        for row in r0..r1 {
            for col in 0..cols {
                let pos = row * cols + col;
                if pos >= n {
                    break;
                }
                let idx = app.tabs[ti].view[pos];
                let r = geo.item_rect(pos).shrink(3.0);
                let resp = ui.interact(r, Id::new(("item", tab_id, idx)), Sense::click_and_drag());
                let e = &app.tabs[ti].entries[idx as usize];
                let sel = app.tabs[ti].is_selected(idx);
                let focus = o.kb_focus && app.tabs[ti].focus == Some(idx);
                let drop = is_drop_target(ui, &resp, e);
                let hovered = resp.hovered();
                paint_item_bg(ui, r, sel, hovered, focus, drop, &p, if flow == Flow::Vertical { 10 } else { 8 });
                let alpha = item_alpha(&cut, e);
                let fg = name_fg(&o, e, sel, &p);
                let renaming = app.tabs[ti].rename.as_ref().is_some_and(|rn| rn.idx == idx);
                let big = icon >= 40.0;
                match flow {
                    Flow::Vertical => {
                        let ir = Rect::from_min_size(pos2(r.center().x - icon / 2.0, r.min.y + 8.0), vec2(icon, icon));
                        match thumb_for(&o, e, icon, big) {
                            Some(tex) => {
                                let tr = paint_thumb(ui, ir, &tex, alpha, &p, matches!(e.kind(), FileKind::Image | FileKind::RawImage | FileKind::Video | FileKind::Pdf));
                                if o.file_icon_on_thumbs && big && !e.is_dir {
                                    paint_icon_badge(ui, tr, e, &p, alpha);
                                }
                            }
                            None => paint_icon(ui, ir.shrink(icon * 0.04), e, &o, &p, alpha),
                        }
                        let text_top = ir.max.y + 6.0;
                        if renaming {
                            rename_rect = Some(Rect::from_min_max(pos2(r.min.x + 2.0, text_top - 2.0), pos2(r.max.x - 2.0, (text_top + 40.0).min(r.max.y + 20.0))));
                        } else {
                            let rows_txt = if sel || hovered { 3 } else { 2 };
                            let g = widgets::elided_centered(ui, e.display_name(o.show_ext), theme::body(12.5), fg.gamma_multiply(alpha), r.width() - 10.0, rows_txt);
                            let gp = pos2(widgets::center_x(&g, r.center().x), text_top);
                            if g.size().y + text_top > r.max.y && (sel || hovered) {
                                // Let the expanded label overflow the cell, with a backdrop.
                                let back = g.rect.translate(gp.to_vec2()).expand2(vec2(4.0, 2.0));
                                ui.painter().rect_filled(back, widgets::ui_radius(12), if sel { p.selection() } else { theme::blend(p.card, p.on_surface, 0.08) });
                            }
                            ui.painter().galley(gp, g, fg);
                        }
                        if o.checkboxes && (sel || hovered) {
                            widgets::paint_checkbox(ui.painter(), pos2(r.min.x + 14.0, r.min.y + 14.0), sel, &p);
                        }
                    }
                    Flow::Horizontal => {
                        let mut x = r.min.x + 8.0;
                        if o.checkboxes {
                            if sel || hovered {
                                widgets::paint_checkbox(ui.painter(), pos2(x + 9.0, r.center().y), sel, &p);
                            }
                            x += 24.0;
                        }
                        let ir = Rect::from_min_size(pos2(x, r.center().y - icon / 2.0), vec2(icon, icon));
                        match thumb_for(&o, e, icon, big) {
                            Some(tex) => {
                                paint_thumb(ui, ir, &tex, alpha, &p, big);
                            }
                            None => paint_icon(ui, ir, e, &o, &p, alpha),
                        }
                        let tx = ir.max.x + 10.0;
                        let tw = r.max.x - tx - 8.0;
                        if renaming {
                            rename_rect = Some(Rect::from_min_max(pos2(tx - 4.0, r.min.y + 4.0), pos2(r.max.x - 4.0, r.min.y + 4.0 + 24.0)));
                        }
                        match mode {
                            ViewMode::SmallIcons => {
                                if !renaming {
                                    let g = widgets::elided(ui, e.display_name(o.show_ext), theme::body(13.0), fg.gamma_multiply(alpha), tw, 1);
                                    ui.painter().galley(pos2(tx, r.center().y - g.size().y / 2.0), g, fg);
                                }
                            }
                            ViewMode::Tiles => {
                                let l2 = e.type_name();
                                let l3 = if e.is_dir { String::new() } else { util::format_size(e.size) };
                                let mut y = r.center().y - if l3.is_empty() { 18.0 } else { 26.0 };
                                if !renaming {
                                    let g = widgets::elided(ui, e.display_name(o.show_ext), theme::body(13.0), fg.gamma_multiply(alpha), tw, 1);
                                    ui.painter().galley(pos2(tx, y), g, fg);
                                }
                                y += 18.0;
                                for line in [l2, l3] {
                                    if line.is_empty() {
                                        continue;
                                    }
                                    let g = widgets::elided(ui, &line, theme::body(12.0), p.on_surface_variant.gamma_multiply(alpha), tw, 1);
                                    ui.painter().galley(pos2(tx, y), g, p.on_surface_variant);
                                    y += 16.0;
                                }
                            }
                            _ => {
                                // Content view: name + type/location on the left, date + size on the right.
                                let right_w = 260.0f32.min(tw * 0.4);
                                let lw = tw - right_w - 12.0;
                                if !renaming {
                                    let g = widgets::elided(ui, e.display_name(o.show_ext), theme::semibold(13.5), fg.gamma_multiply(alpha), lw, 1);
                                    ui.painter().galley(pos2(tx, r.center().y - 18.0), g, fg);
                                }
                                let sub = e
                                    .extra
                                    .as_ref()
                                    .map(|x| x.location.clone())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| e.type_name());
                                let g = widgets::elided(ui, &sub, theme::body(12.0), p.on_surface_variant.gamma_multiply(alpha), lw, 1);
                                ui.painter().galley(pos2(tx, r.center().y + 2.0), g, p.on_surface_variant);
                                let rx = r.max.x - 12.0;
                                let date = format!("{}: {}", t("Date modified"), util::format_date(e.modified));
                                ui.painter().text(pos2(rx, r.center().y - 9.0), Align2::RIGHT_CENTER, date, theme::body(12.0), p.on_surface_variant.gamma_multiply(alpha));
                                if !e.is_dir {
                                    let size = format!("{}: {}", t("Size"), util::format_size(e.size));
                                    ui.painter().text(pos2(rx, r.center().y + 10.0), Align2::RIGHT_CENTER, size, theme::body(12.0), p.on_surface_variant.gamma_multiply(alpha));
                                }
                                if content_menu_mode {
                                    ui.painter().hline(r.x_range().shrink(8.0), r.max.y + 2.5, Stroke::new(1.0, p.outline_variant.gamma_multiply(0.5)));
                                }
                            }
                        }
                    }
                }
                let resp = if o.tooltips && resp.hovered() && !egui::DragAndDrop::has_any_payload(ui.ctx()) {
                    resp.on_hover_text(item_tooltip(e))
                } else {
                    resp
                };
                handle_item(app, ui, &resp, idx, &o);
            }
        }
        if let Some(rr) = rename_rect {
            rename_editor(app, ui, rr, flow == Flow::Vertical);
        }
        paint_marquee(app, ui, rect.min);
    });
}

/// Explorer-like tooltip: name, type, size and date.
fn item_tooltip(e: &FileEntry) -> String {
    let mut s = format!("{}\n{}: {}", e.name, t("Type"), e.type_name());
    if !e.is_dir {
        s.push_str(&format!("\n{}: {}", t("Size"), util::format_size(e.size)));
    }
    s.push_str(&format!("\n{}: {}", t("Date modified"), util::format_date(e.modified)));
    if let Some(x) = &e.extra {
        if !x.location.is_empty() {
            s.push_str(&format!("\n{}: {}", t("Location"), x.location));
        }
    }
    s
}

/// Ctrl + mouse wheel: cycle through view modes (handled for every view).
pub fn ctrl_wheel(app: &mut App, ui: &Ui) {
    let zoom = ui.input(|i| i.zoom_delta());
    if (zoom - 1.0).abs() < 0.01 || !ui.rect_contains_pointer(ui.max_rect()) {
        return;
    }
    let step: i32 = if zoom > 1.0 { -1 } else { 1 };
    let id = Id::new("ctrl-wheel-last");
    let now = ui.input(|i| i.time);
    let last = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(0.0);
    if now - last < 0.18 {
        return;
    }
    ui.data_mut(|d| d.insert_temp(id, now));
    let order = [
        ViewMode::ExtraLargeIcons,
        ViewMode::LargeIcons,
        ViewMode::MediumIcons,
        ViewMode::SmallIcons,
        ViewMode::List,
        ViewMode::Details,
    ];
    let cur = app.tab().mode;
    let i = order.iter().position(|m| *m == cur).unwrap_or(5) as i32;
    let ni = (i + step).clamp(0, order.len() as i32 - 1) as usize;
    if order[ni] != cur {
        app.cmds.push(Cmd::SetView(order[ni]));
    }
}

/// Files dragged from other applications onto the window.
fn external_drop(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let (hovered, dropped) = ui.input(|i| (i.raw.hovered_files.len(), i.raw.dropped_files.clone()));
    let dest = app.tab().loc.target_dir().map(Path::to_path_buf);
    if hovered > 0 {
        if let Some(d) = &dest {
            let r = ui.max_rect().shrink(8.0);
            ui.painter().rect_filled(r, widgets::ui_radius(16), p.primary_container.gamma_multiply(0.5));
            ui.painter().rect_stroke(r, widgets::ui_radius(16), Stroke::new(2.0, p.primary), StrokeKind::Inside);
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                format!("{} → {}", t("Copy"), util::file_name_of(d)),
                theme::semibold(16.0),
                p.on_primary_container,
            );
        }
    }
    if !dropped.is_empty() {
        if let Some(d) = dest {
            let paths: Vec<PathBuf> = dropped.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect();
            if !paths.is_empty() {
                let copy = should_copy_on_drop(&paths, &d, ui.input(|i| i.modifiers));
                app.cmds.push(Cmd::Drop { paths, dest: d, copy });
            }
        }
    }
}