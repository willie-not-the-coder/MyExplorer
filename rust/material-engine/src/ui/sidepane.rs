//! Right pane: Preview pane (image / text) or Details pane (properties).

use crate::app::App;
use crate::i18n::t;
use crate::model::{FileEntry, FileKind, Location};
use crate::ui::icons;
use crate::ui::theme;
use crate::ui::widgets;
use crate::util;
use egui::{pos2, vec2, Align2, Rect, ScrollArea, Sense, Ui};

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let rect = ui.max_rect();
    // Claim the full panel so egui keeps its width (it sizes panels to their content).
    ui.expand_to_include_rect(rect);
    let radius = widgets::ui_radius(18);
    ui.painter().rect_filled(rect, radius, p.card);
    ui.painter().rect_stroke(rect, radius, egui::Stroke::new(1.0, p.outline_variant.gamma_multiply(0.7)), egui::StrokeKind::Inside);
    let inner = rect.shrink(16.0);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
    let ui = &mut child;
    if app.s.preview_pane {
        preview(app, ui);
    } else {
        details(app, ui);
    }
}

fn centered_message(ui: &mut Ui, icon: icons::Icon, msg: &str) {
    let p = widgets::pal();
    let r = ui.max_rect();
    let c = r.center() - vec2(0.0, 30.0);
    icons::paint(ui.painter(), c, icons::outlined(icon), 44.0, p.on_surface_variant.gamma_multiply(0.6));
    let g = widgets::elided_centered(ui, msg, theme::body(13.0), p.on_surface_variant, r.width() - 20.0, 4);
    ui.painter().galley(pos2(widgets::center_x(&g, c.x), c.y + 36.0), g, p.on_surface_variant);
}

fn preview(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let sel = app.tab().single_selected().cloned();
    let Some(e) = sel.filter(|e| !e.is_dir) else {
        centered_message(ui, icons::ICON_PREVIEW, t("Select a file to preview."));
        return;
    };
    if !app.s.preview_handlers {
        centered_message(ui, icons::ICON_PREVIEW, t("Preview handlers are turned off in Options."));
        return;
    }
    let area = ui.max_rect();
    if let Some(tex) = app.preview.tex.clone() {
        let size = tex.size_vec2();
        let avail = vec2(area.width(), area.height() - 50.0);
        let scale = (avail.x / size.x).min(avail.y / size.y).min(2.0);
        let draw = size * scale;
        let r = Rect::from_center_size(pos2(area.center().x, area.min.y + avail.y / 2.0), draw);
        egui::Image::new((tex.id(), draw)).corner_radius(widgets::ui_radius(8)).paint_at(ui, r);
        let mut caption = e.name.to_string();
        if let Some((w, h)) = app.preview.dims {
            caption = format!("{caption}\n{w} × {h}");
        }
        let g = widgets::elided_centered(ui, &caption, theme::body(12.0), p.on_surface_variant, area.width(), 2);
        ui.painter().galley(pos2(widgets::center_x(&g, area.center().x), area.max.y - 40.0), g, p.on_surface_variant);
    } else if let Some(text) = app.preview.text.clone() {
        ui.label(egui::RichText::new(e.name.to_string()).font(theme::semibold(13.5)).color(p.on_surface));
        ui.add_space(6.0);
        ScrollArea::both().id_salt("preview-text").auto_shrink(false).show(ui, |ui| {
            ui.add(egui::Label::new(egui::RichText::new(text).monospace().size(12.0).color(p.on_surface)).wrap_mode(egui::TextWrapMode::Extend));
        });
    } else if app.preview.loading {
        ui.centered_and_justified(|ui| {
            ui.add(egui::Spinner::new().size(28.0).color(p.primary));
        });
    } else {
        let r = ui.max_rect();
        let ir = Rect::from_center_size(r.center() - vec2(0.0, 40.0), vec2(96.0, 96.0));
        icons::paint_entry_icon(ui.painter(), ir, &e, &p, 1.0);
        let g = widgets::elided_centered(ui, &format!("{}\n\n{}", e.name, t("No preview available.")), theme::body(13.0), p.on_surface_variant, r.width() - 20.0, 5);
        ui.painter().galley(pos2(widgets::center_x(&g, r.center().x), ir.max.y + 16.0), g, p.on_surface_variant);
    }
}

fn prop_row(ui: &mut Ui, label: &str, value: &str) {
    if value.is_empty() {
        return;
    }
    let p = widgets::pal();
    ui.add_space(4.0);
    ui.label(egui::RichText::new(label).font(theme::body(11.5)).color(p.on_surface_variant));
    let g = widgets::wrapped(ui, value, theme::body(13.0), p.on_surface, ui.available_width(), 6);
    let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
    ui.painter().galley(r.min, g, p.on_surface);
}

fn details(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let tab = app.tab();
    let sel_count = tab.sel_count;
    let entry: Option<FileEntry> = if sel_count == 1 { tab.single_selected().cloned() } else { None };
    ScrollArea::vertical().id_salt("details-pane").auto_shrink(false).show(ui, |ui| {
        match (&entry, sel_count) {
            (Some(e), _) => {
                let w = ui.available_width();
                let (r, _) = ui.allocate_exact_size(vec2(w, 170.0), Sense::hover());
                let ir = Rect::from_center_size(r.center(), vec2(150.0, 150.0));
                match &app.preview.tex {
                    Some(tex) => {
                        let size = tex.size_vec2();
                        let scale = (ir.width() / size.x).min(ir.height() / size.y);
                        egui::Image::new((tex.id(), size * scale))
                            .corner_radius(widgets::ui_radius(8))
                            .paint_at(ui, Rect::from_center_size(ir.center(), size * scale));
                    }
                    None => {
                        if let Some(tex) = crate::thumbs::get(e, app.s.system_icons).filter(|_| app.s.thumbnails) {
                            let size = tex.size_vec2();
                            let scale = (ir.width() / size.x).min(ir.height() / size.y);
                            egui::Image::new((tex.id(), size * scale))
                                .corner_radius(widgets::ui_radius(8))
                                .paint_at(ui, Rect::from_center_size(ir.center(), size * scale));
                        } else {
                            icons::paint_entry_icon(ui.painter(), ir.shrink(30.0), e, &p, 1.0);
                        }
                    }
                }
                ui.add_space(8.0);
                ui.add(egui::Label::new(egui::RichText::new(e.name.to_string()).font(theme::semibold(15.0)).color(p.on_surface)).wrap());
                ui.label(egui::RichText::new(e.type_name()).font(theme::body(12.5)).color(p.on_surface_variant));
                ui.add_space(10.0);
                ui.separator();
                ui.label(egui::RichText::new(t("Details")).font(theme::semibold(13.5)).color(p.on_surface));
                if !e.is_dir {
                    prop_row(ui, t("Size"), &util::format_size_exact(e.size));
                }
                if let Some((w, h)) = app.preview.dims {
                    prop_row(ui, t("Dimensions"), &format!("{w} × {h}"));
                }
                if let Some(x) = &e.extra {
                    if x.deleted > 0 {
                        prop_row(ui, t("Original location"), &x.location);
                        prop_row(ui, t("Date deleted"), &util::format_date_long(x.deleted));
                    } else {
                        prop_row(ui, t("Location"), &x.location);
                    }
                } else if let Some(parent) = e.path.parent() {
                    prop_row(ui, t("Location"), &parent.to_string_lossy());
                }
                if e.extra.as_ref().is_none_or(|x| x.deleted == 0) {
                    prop_row(ui, t("Modified"), &util::format_date_long(e.modified));
                    prop_row(ui, t("Created"), &util::format_date_long(e.created));
                }
                let mut attrs = Vec::new();
                if e.attrs & crate::model::ATTR_READONLY != 0 {
                    attrs.push(t("Read-only"));
                }
                if e.is_hidden() {
                    attrs.push(t("Hidden"));
                }
                if e.is_system() {
                    attrs.push(t("System"));
                }
                prop_row(ui, t("Attributes"), &attrs.join(", "));
                let _ = FileKind::Other;
            }
            (None, n) if n > 1 => {
                let entries: Vec<FileEntry> = app.tab().selected_entries().into_iter().cloned().collect();
                let total: u64 = entries.iter().map(|e| e.size).sum();
                let w = ui.available_width();
                let (r, _) = ui.allocate_exact_size(vec2(w, 140.0), Sense::hover());
                // Stacked icons.
                for (k, e) in entries.iter().take(3).enumerate().rev() {
                    let off = k as f32 * 14.0;
                    let ir = Rect::from_center_size(r.center() + vec2(off - 14.0, -off + 14.0), vec2(80.0, 80.0));
                    icons::paint_entry_icon(ui.painter(), ir, e, &p, 1.0 - k as f32 * 0.2);
                }
                ui.label(egui::RichText::new(format!("{} {}", n, t("items selected"))).font(theme::semibold(15.0)).color(p.on_surface));
                ui.add_space(8.0);
                prop_row(ui, t("Size"), &util::format_size_exact(total));
            }
            _ => {
                let loc = app.tab().loc.clone();
                let w = ui.available_width();
                let (r, _) = ui.allocate_exact_size(vec2(w, 140.0), Sense::hover());
                let (icon, color) = crate::ui::titlebar::location_icon(&loc);
                icons::paint(ui.painter(), r.center(), icon, 80.0, color.unwrap_or(p.on_surface_variant));
                ui.add(egui::Label::new(egui::RichText::new(loc.title()).font(theme::semibold(15.0)).color(p.on_surface)).wrap());
                let n = app.tab().view.len();
                ui.label(
                    egui::RichText::new(format!("{} {}", util::format_count(n as u64), if n == 1 { t("item") } else { t("items") }))
                        .color(p.on_surface_variant),
                );
                if let Location::Folder(path) = &loc {
                    prop_row(ui, t("Location"), &path.to_string_lossy());
                }
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new(t("Select a single file to get more information and share your cloud content."))
                        .font(theme::body(12.0))
                        .color(p.on_surface_variant),
                );
            }
        }
    });
    let _ = Align2::CENTER_CENTER;
}
