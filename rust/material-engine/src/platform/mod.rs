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
        .frame(Frame::NONE.fill(app.pal.bg).inner_margin(Margin {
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
