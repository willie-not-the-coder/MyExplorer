//! Material 3 styled widgets drawn with egui's painter.

use crate::ui::icons::{self, Icon};
use crate::ui::theme::{self, Palette};
use egui::text::LayoutJob;
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, FontId, Galley, Rect, Response, Sense, Stroke,
    StrokeKind, TextFormat, Ui,
};
use std::cell::Cell;
use std::sync::Arc;

thread_local! {
    static PALETTE: Cell<Option<Palette>> = const { Cell::new(None) };
    static CORNER_STYLE: Cell<crate::settings::CornerStyle> = const { Cell::new(crate::settings::CornerStyle::Default) };
}

pub fn set_pal(p: Palette, corner_style: crate::settings::CornerStyle) {
    PALETTE.with(|c| c.set(Some(p)));
    CORNER_STYLE.with(|c| c.set(corner_style));
}

/// Radius for custom-painted controls, kept in sync with the selected global
/// corner style (including components which do not receive `&App`).
pub fn ui_radius(rounded: u8) -> u8 {
    let style = CORNER_STYLE.with(|c| c.get());
    theme::corner_radius(style, rounded)
}

/// Current palette (set by the app at the start of every frame).
pub fn pal() -> Palette {
    PALETTE.with(|c| c.get()).unwrap_or_else(|| theme::palette([0x0B, 0x57, 0xD0], false))
}

/// Round icon button with a state layer.
pub fn icon_button(ui: &mut Ui, icon: Icon, tooltip: &str, enabled: bool) -> Response {
    let size = ui.max_rect().height().min(36.0).max(24.0);
    icon_button_sized(ui, icon, size, size * (20.0 / 36.0), tooltip, enabled, false)
}

pub fn icon_button_sized(
    ui: &mut Ui,
    icon: Icon,
    size: f32,
    glyph: f32,
    tooltip: &str,
    enabled: bool,
    active: bool,
) -> Response {
    let p = pal();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), sense);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let r = CornerRadius::same(ui_radius((size / 2.0) as u8));
        if active {
            painter.rect_filled(rect, r, p.secondary_container);
        }
        if enabled && resp.is_pointer_button_down_on() {
            painter.rect_filled(rect, r, p.pressed());
        } else if enabled && resp.hovered() {
            painter.rect_filled(rect, r, p.hover());
        }
        let color = if !enabled {
            p.on_surface.gamma_multiply(0.38)
        } else if active {
            p.on_secondary_container
        } else {
            p.on_surface_variant
        };
        icons::paint(painter, rect.center(), icon, glyph, color);
    }
    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip)
    } else {
        resp
    }
}

/// Text button with an optional leading icon and trailing chevron
/// (toolbar "Sort", "View", ...).
pub fn text_button(ui: &mut Ui, icon: Option<Icon>, label: &str, chevron: bool, enabled: bool) -> Response {
    pill_button(ui, icon, label, chevron, enabled, Variant::Text)
}

/// Filled tonal button ("New").
pub fn tonal_button(ui: &mut Ui, icon: Option<Icon>, label: &str, chevron: bool) -> Response {
    pill_button(ui, icon, label, chevron, true, Variant::Tonal)
}

pub fn filled_button(ui: &mut Ui, label: &str) -> Response {
    pill_button(ui, None, label, false, true, Variant::Filled)
}

pub fn filled_button_enabled(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    pill_button(ui, None, label, false, enabled, Variant::Filled)
}

pub fn outlined_button(ui: &mut Ui, label: &str) -> Response {
    pill_button(ui, None, label, false, true, Variant::Outlined)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Variant {
    Text,
    Tonal,
    Filled,
    Outlined,
}

pub fn pill_button(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    chevron: bool,
    enabled: bool,
    variant: Variant,
) -> Response {
    let p = pal();
    let font = theme::semibold(13.0);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, Color32::PLACEHOLDER);
    let mut w = galley.size().x + 32.0;
    if icon.is_some() {
        w += 26.0;
    }
    if chevron {
        w += 18.0;
    }
    let h = ui.max_rect().height().min(36.0).max(26.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), sense);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let r = CornerRadius::same(ui_radius(18));
        let (bg, fg) = match variant {
            Variant::Text => (Color32::TRANSPARENT, p.on_surface),
            Variant::Tonal => (p.secondary_container, p.on_secondary_container),
            Variant::Filled => (p.primary, p.on_primary),
            Variant::Outlined => (Color32::TRANSPARENT, p.primary),
        };
        let fg = if enabled { fg } else { p.on_surface.gamma_multiply(0.38) };
        let bg = if enabled {
            bg
        } else if variant == Variant::Filled || variant == Variant::Tonal {
            p.on_surface.gamma_multiply(0.12)
        } else {
            bg
        };
        painter.rect_filled(rect, r, bg);
        if variant == Variant::Outlined {
            painter.rect_stroke(rect.shrink(0.5), r, Stroke::new(1.0, p.outline), StrokeKind::Inside);
        }
        if enabled && resp.is_pointer_button_down_on() {
            painter.rect_filled(rect, r, fg.gamma_multiply(0.12));
        } else if enabled && resp.hovered() {
            painter.rect_filled(rect, r, fg.gamma_multiply(0.08));
        }
        let mut x = rect.min.x + 16.0;
        if let Some(i) = icon {
            icons::paint(painter, pos2(x + 9.0, rect.center().y), i, 20.0, fg);
            x += 26.0;
        }
        painter.galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley.clone(), fg);
        if chevron {
            icons::paint(
                painter,
                pos2(rect.max.x - 18.0, rect.center().y),
                icons::ICON_KEYBOARD_ARROW_DOWN,
                18.0,
                fg,
            );
        }
    }
    resp
}

/// Starts a menu: sets a comfortable minimum width.
pub fn menu_frame(ui: &mut Ui, width: f32) {
    let width = if crate::i18n::lang() == crate::i18n::Lang::Fr { width + 30.0 } else { width };
    ui.set_min_width(width);
    ui.set_max_width(width);
    ui.spacing_mut().item_spacing.y = 0.0;
}

pub fn menu_item(ui: &mut Ui, icon: Option<Icon>, label: &str, shortcut: Option<&str>, enabled: bool) -> Response {
    menu_row(ui, MenuMark::Icon(icon), label, shortcut, enabled)
}

pub fn menu_check(ui: &mut Ui, checked: bool, label: &str, shortcut: Option<&str>) -> Response {
    menu_row(ui, MenuMark::Check(checked), label, shortcut, true)
}

pub fn menu_radio(ui: &mut Ui, selected: bool, icon: Option<Icon>, label: &str) -> Response {
    menu_row(ui, MenuMark::Radio(selected, icon), label, None, true)
}

enum MenuMark {
    Icon(Option<Icon>),
    Check(bool),
    Radio(bool, Option<Icon>),
}

fn menu_row(ui: &mut Ui, mark: MenuMark, label: &str, shortcut: Option<&str>, enabled: bool) -> Response {
    let p = pal();
    let h = 34.0;
    let w = ui.available_width().max(200.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), sense);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let row = rect.shrink2(vec2(0.0, 1.0));
        if enabled && resp.hovered() {
            painter.rect_filled(row, ui_radius(8), p.hover());
        }
        let fg = if enabled { p.on_surface } else { p.on_surface.gamma_multiply(0.38) };
        let icon_color = if enabled { p.on_surface_variant } else { fg };
        let cy = rect.center().y;
        let ix = rect.min.x + 22.0;
        match mark {
            MenuMark::Icon(Some(i)) => {
                icons::paint(painter, pos2(ix, cy), i, 20.0, icon_color);
            }
            MenuMark::Icon(None) => {}
            MenuMark::Check(true) => {
                icons::paint(painter, pos2(ix, cy), icons::ICON_CHECK, 20.0, p.primary);
            }
            MenuMark::Check(false) => {}
            MenuMark::Radio(sel, icon) => {
                if let Some(i) = icon {
                    icons::paint(painter, pos2(ix, cy), i, 20.0, icon_color);
                }
                if sel {
                    painter.circle_filled(pos2(rect.max.x - 18.0, cy), 4.0, p.primary);
                }
            }
        }
        let mut label_max = rect.width() - 56.0;
        if let Some(s) = shortcut {
            let r = painter.text(
                pos2(rect.max.x - 12.0, cy),
                Align2::RIGHT_CENTER,
                s,
                theme::body(12.0),
                p.on_surface_variant.gamma_multiply(if enabled { 1.0 } else { 0.5 }),
            );
            label_max -= r.width() + 12.0;
        }
        let g = elided(ui, label, theme::body(13.5), fg, label_max, 1);
        ui.painter().galley(pos2(rect.min.x + 44.0, cy - g.size().y / 2.0), g, fg);
    }
    if resp.clicked() {
        ui.close();
    }
    resp
}

pub fn menu_separator(ui: &mut Ui) {
    let p = pal();
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 9.0), Sense::hover());
    ui.painter().hline(
        rect.x_range().shrink(8.0),
        rect.center().y,
        Stroke::new(1.0, p.outline_variant),
    );
}

pub fn vsep(ui: &mut Ui, height: f32) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, height), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range().shrink(height * 0.22),
        Stroke::new(1.0, p.outline_variant),
    );
}

/// Material 3 switch. Returns true if toggled.
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let p = pal();
    let (rect, mut resp) = ui.allocate_exact_size(vec2(46.0, 26.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.12);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let track = if *on { p.primary } else { p.surface_highest };
        painter.rect_filled(rect, ui_radius(13), track);
        if !*on {
            painter.rect_stroke(rect, ui_radius(13), Stroke::new(2.0, p.outline), StrokeKind::Inside);
        }
        let r = egui::lerp(7.0..=10.0, t);
        let x = egui::lerp((rect.min.x + 13.0)..=(rect.max.x - 13.0), t);
        let thumb = if *on { p.on_primary } else { p.outline };
        if resp.hovered() {
            painter.circle_filled(pos2(x, rect.center().y), 17.0, p.on_surface.gamma_multiply(0.08));
        }
        painter.circle_filled(pos2(x, rect.center().y), r, thumb);
    }
    resp
}

/// A labelled settings row with a switch on the right.
pub fn switch_row(ui: &mut Ui, label: &str, on: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.set_min_height(36.0);
        ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            changed = switch(ui, on).changed();
        });
    });
    changed
}

/// Lays out text constrained to `max_width` and `max_rows`, eliding with "…".
pub fn elided(ui: &Ui, text: &str, font: FontId, color: Color32, max_width: f32, max_rows: usize) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(
        text.to_string(),
        TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    job.wrap.max_width = max_width.max(8.0);
    job.wrap.max_rows = max_rows;
    job.wrap.break_anywhere = max_rows == 1;
    job.wrap.overflow_character = Some('…');
    ui.painter().layout_job(job)
}

/// Multi-line text that may break anywhere (paths without spaces).
pub fn wrapped(ui: &Ui, text: &str, font: FontId, color: Color32, max_width: f32, max_rows: usize) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(
        text.to_string(),
        TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    job.wrap.max_width = max_width.max(8.0);
    job.wrap.max_rows = max_rows;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    ui.painter().layout_job(job)
}

pub fn elided_centered(ui: &Ui, text: &str, font: FontId, color: Color32, max_width: f32, max_rows: usize) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(
        text.to_string(),
        TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    job.wrap.max_width = max_width.max(8.0);
    job.wrap.max_rows = max_rows;
    job.wrap.break_anywhere = false;
    job.wrap.overflow_character = Some('…');
    job.halign = egui::Align::Center;
    ui.painter().layout_job(job)
}

/// X position at which to paint `g` so that it is horizontally centered on `cx`
/// (works for both left- and center-aligned galleys).
pub fn center_x(g: &Galley, cx: f32) -> f32 {
    cx - (g.rect.min.x + g.rect.max.x) / 2.0
}

/// Linear progress indicator.
pub fn progress_bar(ui: &Ui, rect: Rect, fraction: Option<f32>, color: Color32, track: Color32) {
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same((rect.height() / 2.0) as u8), track);
    match fraction {
        Some(f) => {
            let f = f.clamp(0.0, 1.0);
            if f > 0.0 {
                let r = Rect::from_min_size(rect.min, vec2(rect.width() * f, rect.height()));
                painter.rect_filled(r, CornerRadius::same((rect.height() / 2.0) as u8), color);
            }
        }
        None => {
            // Indeterminate: a sliding segment.
            let t = ui.input(|i| i.time) as f32;
            let w = rect.width() * 0.3;
            let x = rect.min.x + ((t * 0.8).fract() * (rect.width() + w)) - w;
            let seg = Rect::from_min_max(
                pos2(x.max(rect.min.x), rect.min.y),
                pos2((x + w).min(rect.max.x), rect.max.y),
            );
            if seg.width() > 0.0 {
                painter.rect_filled(seg, CornerRadius::same((rect.height() / 2.0) as u8), color);
            }
            ui.ctx().request_repaint();
        }
    }
}

/// Checkbox glyph (item check boxes).
pub fn paint_checkbox(painter: &egui::Painter, center: egui::Pos2, checked: bool, p: &Palette) {
    let r = Rect::from_center_size(center, vec2(16.0, 16.0));
    if checked {
        painter.rect_filled(r, ui_radius(3), p.primary);
        icons::paint(painter, center, icons::ICON_CHECK, 14.0, p.on_primary);
    } else {
        painter.rect_stroke(r, ui_radius(3), Stroke::new(1.5, p.on_surface_variant), StrokeKind::Inside);
    }
}

pub fn section_title(ui: &mut Ui, text: &str) {
    let p = pal();
    ui.label(egui::RichText::new(text).font(theme::semibold(15.0)).color(p.on_surface));
}
