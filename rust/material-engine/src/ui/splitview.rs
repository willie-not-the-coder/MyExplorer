//! Two-pane split view ported from the imported WinXplorer pane model.
//! Each pane is backed by a regular MyExplorer tab, so navigation/history/selection
//! remain independent and the two pane indices are serialized in Settings.
use crate::app::App;
use crate::settings::SplitMode;
use crate::ui::widgets;
use egui::{pos2, vec2, Id, Rect, Sense, Stroke, StrokeKind, Ui};

pub fn show(app: &mut App, ui: &mut Ui, rect: Rect) {
    let (Some(mut left), Some(right)) = (app.s.split_left_tab, app.s.split_right_tab) else {
        app.s.split_mode = SplitMode::Off;
        app.mark_settings_dirty();
        super::content::show(app, ui);
        return;
    };
    // A tab selected from the tab strip becomes the left pane; right-pane
    // navigation remains independent.
    if app.active < app.tabs.len() && app.active != left && app.active != right {
        left = app.active;
        app.s.split_left_tab = Some(left);
        app.mark_settings_dirty();
    }
    if left >= app.tabs.len() || right >= app.tabs.len() || left == right {
        app.s.split_mode = SplitMode::Off;
        app.s.split_left_tab = None;
        app.s.split_right_tab = None;
        app.mark_settings_dirty();
        super::content::show(app, ui);
        return;
    }

    let p = app.pal;
    let ratio = app.s.split_ratio.clamp(0.25, 0.75);
    let gap = 5.0;
    let (a, b, sash) = match app.s.split_mode {
        SplitMode::Vertical => {
            let x = rect.min.x + (rect.width() - gap) * ratio;
            let sash = Rect::from_min_max(pos2(x, rect.min.y), pos2(x + gap, rect.max.y));
            (Rect::from_min_max(rect.min, pos2(x, rect.max.y)), Rect::from_min_max(pos2(x + gap, rect.min.y), rect.max), sash)
        }
        SplitMode::Horizontal => {
            let y = rect.min.y + (rect.height() - gap) * ratio;
            let sash = Rect::from_min_max(pos2(rect.min.x, y), pos2(rect.max.x, y + gap));
            (Rect::from_min_max(rect.min, pos2(rect.max.x, y)), Rect::from_min_max(pos2(rect.min.x, y + gap), rect.max), sash)
        }
        SplitMode::Off => {
            super::content::show(app, ui);
            return;
        }
    };

    // A click in either pane transfers keyboard/command focus to that pane.
    let pointer = ui.ctx().input(|i| (i.pointer.primary_pressed(), i.pointer.interact_pos()));
    let mut focused = if app.active == right { right } else { left };
    if pointer.0 {
        if let Some(pos) = pointer.1 {
            if a.contains(pos) { focused = left; }
            else if b.contains(pos) { focused = right; }
        }
    }

    show_pane(app, ui, a, left, focused == left);
    show_pane(app, ui, b, right, focused == right);
    let response = ui.interact(sash, Id::new("myexplorer-split-sash"), Sense::click_and_drag());
    if response.hovered() || response.dragged() {
        ui.painter().rect_filled(sash, 2, p.primary.gamma_multiply(0.45));
    } else {
        ui.painter().rect_filled(sash, 2, p.outline_variant);
    }
    if response.dragged() {
        if let Some(pos) = ui.ctx().input(|i| i.pointer.interact_pos()) {
            let next = match app.s.split_mode {
                SplitMode::Vertical => (pos.x - rect.min.x) / rect.width().max(1.0),
                SplitMode::Horizontal => (pos.y - rect.min.y) / rect.height().max(1.0),
                SplitMode::Off => ratio,
            };
            app.s.split_ratio = next.clamp(0.25, 0.75);
            app.mark_settings_dirty();
            if ui.ctx().input(|i| i.pointer.any_released()) {
                app.save_settings();
            }
        }
    }
    ui.painter().rect_stroke(a, widgets::ui_radius(18), Stroke::new(1.0, p.outline_variant), StrokeKind::Inside);
    ui.painter().rect_stroke(b, widgets::ui_radius(18), Stroke::new(1.0, p.outline_variant), StrokeKind::Inside);
    app.active = focused;
}

fn show_pane(app: &mut App, ui: &mut Ui, pane: Rect, index: usize, active_pane: bool) {
    if index >= app.tabs.len() { return; }
    let tab_id = app.tabs[index].id;
    ui.push_id(("split-pane", tab_id), |ui| {
        let p = app.pal;
        let pane_radius = widgets::ui_radius(20);
        ui.painter().rect_filled(pane, pane_radius, p.card);
        // The active split pane now has a clear, rounded focus contour; both
        // panes still use the same corner policy and inset content clip.
        let pane_stroke = if active_pane {
            Stroke::new(2.0, p.primary)
        } else {
            Stroke::new(1.0, p.outline_variant.gamma_multiply(0.8))
        };
        ui.painter().rect_stroke(pane, pane_radius, pane_stroke, StrokeKind::Inside);
        // Leave a gutter so selection fills and scrollbars do not cover the
        // rounded outline at the corners of either pane.
        let inner = pane.shrink2(vec2(8.0, 8.0));
        app.active = index;
        let search_h = super::searchpanel::height(app);
        let mut content_rect = inner;
        if search_h > 0.0 {
            let sr = Rect::from_min_size(inner.min, vec2(inner.width(), search_h));
            super::searchpanel::show(app, ui, sr);
            ui.painter().hline(sr.x_range().shrink(10.0), sr.max.y - 0.5, Stroke::new(1.0, p.outline_variant));
            content_rect.min.y += search_h;
        }
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(content_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.set_clip_rect(pane.shrink(8.0));
        super::content::ctrl_wheel(app, &child);
        super::content::show(app, &mut child);
        super::findbar::show(app, ui.ctx(), pane);
    });
}
