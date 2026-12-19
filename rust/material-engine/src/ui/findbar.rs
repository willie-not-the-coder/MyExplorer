//! Ctrl+F: find in the current folder. A small floating bar at the top-right
//! of the view that filters the displayed items as you type (wildcards,
//! `ext:` and `kind:` work too). Enter / Shift+Enter step through matches.

use crate::app::App;
use crate::i18n::t;
use crate::ui::{icons, theme, widgets};
use egui::{pos2, vec2, Align2, Id, Key, Rect, TextEdit};

pub fn show(app: &mut App, ctx: &egui::Context, card: Rect) {
    let ti = app.active;
    if app.tabs[ti].find.is_none() {
        return;
    }
    let p = app.pal;
    let width = 430.0f32.min(card.width() - 24.0);
    let pos = pos2(card.max.x - width - 14.0, card.min.y + 8.0);
    let mut close = false;
    let mut find_text_focused = false;
    egui::Area::new(Id::new(("find-bar", app.tabs[ti].id)))
        .order(egui::Order::Middle)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(p.surface_high)
                .corner_radius(widgets::ui_radius(14))
                .stroke(egui::Stroke::new(1.0, p.outline_variant.gamma_multiply(0.6)))
                .shadow(egui::Shadow { offset: [0, 4], blur: 18, spread: 0, color: p.shadow })
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width(width - 16.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let (ir, _) = ui.allocate_exact_size(vec2(26.0, 30.0), egui::Sense::hover());
                        icons::paint(ui.painter(), ir.center(), icons::ICON_FILTER_LIST, 18.0, p.primary);
                        let id = Id::new(("find-input", app.tabs[ti].id));
                        let tab = &mut app.tabs[ti];
                        let mut text = tab.find.clone().unwrap_or_default();
                        let field_w = ui.available_width() - 150.0;
                        let (fr, _) = ui.allocate_exact_size(vec2(field_w, 30.0), egui::Sense::hover());
                        ui.painter().rect_filled(fr, widgets::ui_radius(8), p.surface_lowest);
                        let resp = ui.put(
                            fr.shrink2(vec2(8.0, 3.0)),
                            TextEdit::singleline(&mut text)
                                .id(id)
                                .frame(egui::Frame::NONE)
                                .font(theme::body(13.5))
                                .text_color(p.on_surface)
                                .hint_text(egui::RichText::new(t("Find in this folder")).color(p.on_surface_variant))
                                .horizontal_align(egui::Align::Min).vertical_align(egui::Align::Center)
                                .desired_width(fr.width() - 16.0),
                        );
                        find_text_focused |= resp.has_focus();
                        if tab.find_focus {
                            tab.find_focus = false;
                            resp.request_focus();
                            if let Some(mut st) = TextEdit::load_state(ui.ctx(), id) {
                                let n = text.chars().count();
                                let from = if tab.find_caret_end { n } else { 0 };
                                tab.find_caret_end = false;
                                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                                    egui::text::CCursor::new(from),
                                    egui::text::CCursor::new(n),
                                )));
                                st.store(ui.ctx(), id);
                            }
                        }
                        if resp.changed() {
                            tab.find = Some(text.clone());
                            tab.view_dirty = true;
                            tab.clear_selection();
                            tab.reset_scroll = true;
                        }
                        let (enter, shift, esc) = ui.input(|i| (i.key_pressed(Key::Enter), i.modifiers.shift, i.key_pressed(Key::Escape)));
                        let step = |tab: &mut crate::tab::Tab, back: bool| {
                            let n = tab.view.len();
                            if n == 0 {
                                return;
                            }
                            let cur = tab.focus_pos();
                            let to = match (cur, back) {
                                (None, false) => 0,
                                (None, true) => n - 1,
                                (Some(c), false) => (c + 1) % n,
                                (Some(c), true) => (c + n - 1) % n,
                            };
                            tab.move_focus_to(to, false, false);
                        };
                        if resp.lost_focus() && esc {
                            close = true;
                        } else if resp.lost_focus() && enter {
                            step(tab, shift);
                            resp.request_focus();
                        }
                        // Match counter.
                        let total = tab.entries.iter().filter(|e| tab.show_hidden || !e.is_hidden()).count();
                        let pos_txt = match tab.focus_pos() {
                            Some(f) if !tab.view.is_empty() => format!("{} / {}", f + 1, tab.view.len()),
                            _ => format!("{} / {}", tab.view.len(), total),
                        };
                        let (cr, _) = ui.allocate_exact_size(vec2(62.0, 30.0), egui::Sense::hover());
                        ui.painter().text(cr.center(), Align2::CENTER_CENTER, pos_txt, theme::body(11.5), p.on_surface_variant);
                        if widgets::icon_button_sized(ui, icons::ICON_KEYBOARD_ARROW_UP, 28.0, 18.0, t("Previous match (Shift+Enter)"), true, false).clicked() {
                            step(tab, true);
                        }
                        if widgets::icon_button_sized(ui, icons::ICON_KEYBOARD_ARROW_DOWN, 28.0, 18.0, t("Next match (Enter)"), true, false).clicked() {
                            step(tab, false);
                        }
                        if widgets::icon_button_sized(ui, icons::ICON_CLOSE, 28.0, 16.0, t("Close (Esc)"), true, false).clicked() {
                            close = true;
                        }
                    });
                });
        });
    app.text_input_focused |= find_text_focused;
    if close {
        let tab = &mut app.tabs[ti];
        tab.find = None;
        tab.view_dirty = true;
        tab.scroll_to_focus = true;
    }
}
