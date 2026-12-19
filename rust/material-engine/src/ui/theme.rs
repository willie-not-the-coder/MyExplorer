//! Material 3 color system generated from a seed (accent) color, and the
//! mapping of those roles onto egui's style.

use egui::{Color32, CornerRadius, FontFamily, FontId, Shadow, Stroke, TextStyle};

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub acrylic_popups: bool,
    pub primary: Color32,
    pub on_primary: Color32,
    pub primary_container: Color32,
    pub on_primary_container: Color32,
    pub secondary_container: Color32,
    pub on_secondary_container: Color32,
    pub tertiary: Color32,
    pub surface: Color32,
    pub surface_lowest: Color32,
    pub surface_low: Color32,
    pub surface_container: Color32,
    pub surface_high: Color32,
    pub surface_highest: Color32,
    pub on_surface: Color32,
    pub on_surface_variant: Color32,
    pub outline: Color32,
    pub outline_variant: Color32,
    pub error: Color32,
    pub on_error: Color32,
    pub error_container: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub scrim: Color32,
    pub shadow: Color32,
    /// Opaque semantic background used for the selected ribbon tab.
    pub bg: Color32,
    /// Main window/panel background surface.
    pub window_surface: Color32,
    /// Main chrome surfaces, made clear while a native window effect is active.
    pub ribbon_surface: Color32,
    pub address_surface: Color32,
    pub command_surface: Color32,
    pub sidebar_surface: Color32,
    /// Background of the main content card.
    pub card: Color32,
    pub folder: Color32,
    pub folder_dark: Color32,
}

impl Palette {
    /// State layer (hover) on top of a surface.
    pub fn hover(&self) -> Color32 {
        self.on_surface.gamma_multiply(0.08)
    }
    pub fn pressed(&self) -> Color32 {
        self.on_surface.gamma_multiply(0.12)
    }
    pub fn selection(&self) -> Color32 {
        self.secondary_container
    }
    pub fn selection_hover(&self) -> Color32 {
        blend(self.secondary_container, self.on_secondary_container, 0.08)
    }
    pub fn focus_ring(&self) -> Color32 {
        self.primary
    }
}

pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), a.a())
}

pub fn popup_surface(p: &Palette) -> Color32 {
    let tone = blend(p.surface_container, Color32::BLACK, 0.05);
    let alpha = if p.acrylic_popups { 218 } else { 255 };
    Color32::from_rgba_unmultiplied(tone.r(), tone.g(), tone.b(), alpha)
}

pub fn selected_tab_surface(p: &Palette) -> Color32 {
    blend(p.primary_container, Color32::BLACK, 0.12)
}

// ---------------------------------------------------------------------------
// CIELAB helpers (tone = L*, like Material's HCT tone)

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

const XN: f32 = 0.950_47;
const YN: f32 = 1.0;
const ZN: f32 = 1.088_83;

fn f_lab(t: f32) -> f32 {
    let d = 6.0 / 29.0;
    if t > d * d * d {
        t.cbrt()
    } else {
        t / (3.0 * d * d) + 4.0 / 29.0
    }
}

fn f_lab_inv(t: f32) -> f32 {
    let d = 6.0 / 29.0;
    if t > d {
        t * t * t
    } else {
        3.0 * d * d * (t - 4.0 / 29.0)
    }
}

fn rgb_to_lch(c: [u8; 3]) -> (f32, f32, f32) {
    let r = srgb_to_linear(c[0] as f32 / 255.0);
    let g = srgb_to_linear(c[1] as f32 / 255.0);
    let b = srgb_to_linear(c[2] as f32 / 255.0);
    let x = 0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b;
    let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175 * b;
    let z = 0.019_333_9 * r + 0.119_192 * g + 0.950_304_1 * b;
    let (fx, fy, fz) = (f_lab(x / XN), f_lab(y / YN), f_lab(z / ZN));
    let l = 116.0 * fy - 16.0;
    let a = 500.0 * (fx - fy);
    let bb = 200.0 * (fy - fz);
    (l, (a * a + bb * bb).sqrt(), bb.atan2(a))
}

fn lch_to_rgb(l: f32, c: f32, h: f32) -> Option<[f32; 3]> {
    let a = c * h.cos();
    let b = c * h.sin();
    let fy = (l + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let x = XN * f_lab_inv(fx);
    let y = YN * f_lab_inv(fy);
    let z = ZN * f_lab_inv(fz);
    let r = 3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z;
    let g = -0.969_266 * x + 1.876_010_8 * y + 0.041_556 * z;
    let bl = 0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z;
    let eps = 0.0005;
    if [r, g, bl].iter().all(|v| (-eps..=1.0 + eps).contains(v)) {
        Some([
            linear_to_srgb(r.clamp(0.0, 1.0)),
            linear_to_srgb(g.clamp(0.0, 1.0)),
            linear_to_srgb(bl.clamp(0.0, 1.0)),
        ])
    } else {
        None
    }
}

/// Color with the given hue/chroma at tone `t` (0..100), chroma reduced to fit sRGB.
fn tone(hue: f32, chroma: f32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 100.0);
    if let Some(c) = lch_to_rgb(t, chroma, hue) {
        return to_c32(c);
    }
    let (mut lo, mut hi) = (0.0f32, chroma);
    let mut best = lch_to_rgb(t, 0.0, hue).unwrap_or([t / 100.0; 3]);
    for _ in 0..18 {
        let mid = (lo + hi) / 2.0;
        match lch_to_rgb(t, mid, hue) {
            Some(c) => {
                best = c;
                lo = mid;
            }
            None => hi = mid,
        }
    }
    to_c32(best)
}

fn to_c32(c: [f32; 3]) -> Color32 {
    Color32::from_rgb(
        (c[0] * 255.0).round() as u8,
        (c[1] * 255.0).round() as u8,
        (c[2] * 255.0).round() as u8,
    )
}

pub fn palette(seed: [u8; 3], dark: bool) -> Palette {
    palette_with_chroma(seed, dark, false)
}

pub fn automatic_palette(dark: bool) -> Palette {
    let seed = seed_color(crate::settings::Accent::Automatic, dark);
    palette_with_chroma(seed, dark, true)
}

fn palette_with_chroma(seed: [u8; 3], dark: bool, neutral_accent: bool) -> Palette {
    let (_, sc, h) = rgb_to_lch(seed);
    let pc = if neutral_accent { sc.min(2.0) } else { sc.max(48.0) };
    let p = |t: f32| tone(h, pc, t);
    let s = |t: f32| tone(h, 16.0, t);
    let tt = |t: f32| tone(h + 1.0, 28.0, t);
    let n = |t: f32| tone(h, 3.0, t);
    let nv = |t: f32| tone(h, 7.0, t);
    if !dark {
        Palette {
            dark,
            acrylic_popups: false,
            primary: p(40.0),
            on_primary: p(100.0),
            primary_container: p(90.0),
            on_primary_container: p(10.0),
            secondary_container: s(88.0),
            on_secondary_container: s(10.0),
            tertiary: tt(40.0),
            surface: n(99.0),
            surface_lowest: n(100.0),
            surface_low: n(98.0),
            surface_container: n(97.0),
            surface_high: n(96.0),
            surface_highest: n(95.0),
            on_surface: n(10.0),
            on_surface_variant: nv(30.0),
            outline: nv(50.0),
            outline_variant: nv(80.0),
            error: Color32::from_rgb(0xB3, 0x26, 0x1E),
            on_error: Color32::WHITE,
            error_container: Color32::from_rgb(0xF9, 0xDE, 0xDC),
            success: Color32::from_rgb(0x1E, 0x8E, 0x3E),
            warning: Color32::from_rgb(0xC2, 0x6B, 0x00),
            scrim: Color32::from_black_alpha(90),
            shadow: Color32::from_black_alpha(40),
            bg: n(99.0),
            window_surface: n(99.0),
            ribbon_surface: n(97.0),
            address_surface: n(99.0),
            command_surface: n(99.0),
            sidebar_surface: n(99.0),
            card: n(100.0),
            folder: Color32::from_rgb(0xF2, 0xB7, 0x05),
            folder_dark: Color32::from_rgb(0xD9, 0x9A, 0x00),
        }
    } else {
        Palette {
            dark,
            acrylic_popups: false,
            primary: p(80.0),
            on_primary: p(20.0),
            primary_container: p(30.0),
            on_primary_container: p(90.0),
            secondary_container: s(30.0),
            on_secondary_container: s(90.0),
            tertiary: tt(80.0),
            surface: n(6.0),
            surface_lowest: n(4.0),
            surface_low: n(10.0),
            surface_container: n(12.0),
            surface_high: n(17.0),
            surface_highest: n(22.0),
            on_surface: n(90.0),
            on_surface_variant: nv(80.0),
            outline: nv(60.0),
            outline_variant: nv(30.0),
            error: Color32::from_rgb(0xF2, 0xB8, 0xB5),
            on_error: Color32::from_rgb(0x60, 0x14, 0x10),
            error_container: Color32::from_rgb(0x8C, 0x1D, 0x18),
            success: Color32::from_rgb(0x81, 0xC9, 0x95),
            warning: Color32::from_rgb(0xFF, 0xB9, 0x5C),
            scrim: Color32::from_black_alpha(140),
            shadow: Color32::from_black_alpha(90),
            bg: n(10.0),
            window_surface: n(10.0),
            ribbon_surface: n(4.0),
            address_surface: n(10.0),
            command_surface: n(10.0),
            sidebar_surface: n(10.0),
            card: n(14.0),
            folder: Color32::from_rgb(0xFF, 0xC8, 0x3D),
            folder_dark: Color32::from_rgb(0xE0, 0xA4, 0x1A),
        }
    }
}

pub const FONT_SEMIBOLD: &str = "semibold";

pub fn semibold(size: f32) -> FontId {
    FontId::new(size + 1.0, FontFamily::Name(FONT_SEMIBOLD.into()))
}

pub fn body(size: f32) -> FontId {
    FontId::new(size + 1.0, FontFamily::Proportional)
}

fn corner_radius_for_windows(
    style: crate::settings::CornerStyle,
    requested: u8,
    windows_11_or_later: bool,
) -> u8 {
    match style {
        crate::settings::CornerStyle::Default => {
            if windows_11_or_later { requested.clamp(8, 12) } else { 0 }
        }
        crate::settings::CornerStyle::Rounded => requested.saturating_add(4).max(6).min(12),
        crate::settings::CornerStyle::Square => 0,
    }
}

pub fn corner_radius(style: crate::settings::CornerStyle, requested: u8) -> u8 {
    corner_radius_for_windows(style, requested, crate::platform::is_windows_11_or_later())
}

#[cfg(test)]
mod corner_radius_tests {
    #[test]
    fn explicit_rounded_mode_boosts_small_control_radii() {
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Rounded, 4, false), 8);
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Rounded, 6, true), 10);
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Rounded, 16, false), 12);
    }

    #[test]
    fn default_follows_windows_version() {
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Default, 20, false), 0);
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Default, 20, true), 12);
    }

    #[test]
    fn square_mode_is_truly_square_on_every_version() {
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Square, 20, false), 0);
        assert_eq!(super::corner_radius_for_windows(crate::settings::CornerStyle::Square, 20, true), 0);
    }
}

#[cfg(test)]
mod palette_tests {
    use super::{automatic_palette, popup_surface, selected_tab_surface};

    #[test]
    fn automatic_accent_is_muted_and_tracks_theme_brightness() {
        let light = automatic_palette(false);
        let dark = automatic_palette(true);
        assert!(light.primary.r() <= 110);
        assert!(dark.primary.r() > light.primary.r());
        assert_eq!(light.primary.r(), light.primary.g());
        assert_eq!(light.primary.g(), light.primary.b());
        assert_eq!(dark.primary.r(), dark.primary.g());
        assert_eq!(dark.primary.g(), dark.primary.b());
    }

    #[test]
    fn popup_surface_is_darker_than_its_theme_surface() {
        let palette = automatic_palette(false);
        let popup = popup_surface(&palette);
        assert!(popup.r() < palette.surface_container.r());
        assert!(popup.g() < palette.surface_container.g());
        assert!(popup.b() < palette.surface_container.b());
    }

    #[test]
    fn acrylic_popups_are_translucent_but_regular_popups_remain_opaque() {
        let mut palette = automatic_palette(false);
        assert_eq!(popup_surface(&palette).a(), 255);
        super::apply_window_effect_surfaces(
            &mut palette,
            crate::settings::WindowEffectMode::Acrylic,
        );
        assert_eq!(popup_surface(&palette).a(), 218);
    }

    #[test]
    fn selected_tab_fill_is_darker_than_the_accent_container() {
        let palette = automatic_palette(false);
        let selected = selected_tab_surface(&palette);
        assert!(selected.r() < palette.primary_container.r());
        assert!(selected.g() < palette.primary_container.g());
        assert!(selected.b() < palette.primary_container.b());
    }
}

/// Clear only the window-level surfaces while a native Flutter-Acrylic effect
/// is active. This is not a per-surface opacity engine: the OS effect is applied
/// once to MyExplorer's HWND, and the root egui surfaces simply let it show through.
pub fn apply_window_effect_surfaces(
    p: &mut Palette,
    effect: crate::settings::WindowEffectMode,
) {
    p.acrylic_popups = matches!(
        effect,
        crate::settings::WindowEffectMode::Aero | crate::settings::WindowEffectMode::Acrylic
    );
    if effect == crate::settings::WindowEffectMode::Disabled {
        return;
    }
    p.window_surface = Color32::TRANSPARENT;
    p.ribbon_surface = Color32::TRANSPARENT;
    p.address_surface = Color32::TRANSPARENT;
    p.command_surface = Color32::TRANSPARENT;
    p.sidebar_surface = Color32::TRANSPARENT;
    p.card = Color32::TRANSPARENT;
}

pub fn apply(
    ctx: &egui::Context,
    p: &Palette,
    corner_style: crate::settings::CornerStyle,
    window_effect_active: bool,
) {
    let mut style = (*ctx.global_style()).clone();
    let mut v = if p.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.dark_mode = p.dark;
    v.override_text_color = None;
    // Flutter-Acrylic acts on the HWND background. Keep the app's root panels
    // clear only while one of the six native window effects is selected;
    // normal Disabled mode retains the full Material 3 surfaces.
    v.panel_fill = if window_effect_active { Color32::TRANSPARENT } else { p.window_surface };
    // Menus and popups sit above the native glass/acrylic surface. Keep them
    // almost opaque and slightly darker than the regular palette so item text
    // stays legible without changing the transparent root client area.
    v.window_fill = popup_surface(p);
    v.window_stroke = Stroke::new(1.0, p.outline_variant.gamma_multiply(0.6));
    v.window_corner_radius = CornerRadius::same(corner_radius(corner_style, 20));
    v.menu_corner_radius = CornerRadius::same(corner_radius(corner_style, 14));
    v.window_shadow = Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: p.shadow,
    };
    v.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: p.shadow,
    };
    v.extreme_bg_color = p.surface_highest;
    v.text_edit_bg_color = Some(p.surface_highest);
    v.faint_bg_color = p.surface_low;
    v.code_bg_color = p.surface_high;
    v.hyperlink_color = p.primary;
    v.error_fg_color = p.error;
    v.warn_fg_color = p.warning;
    v.selection.bg_fill = p.primary.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, p.on_surface);
    v.text_cursor.stroke = Stroke::new(2.0, p.primary);
    v.button_frame = true;
    v.striped = false;
    v.indent_has_left_vline = false;

    let radius = CornerRadius::same(corner_radius(corner_style, 14));
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = if window_effect_active { Color32::TRANSPARENT } else { p.window_surface };
    w.noninteractive.weak_bg_fill = if window_effect_active { Color32::TRANSPARENT } else { p.window_surface };
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.outline_variant);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.on_surface);
    w.noninteractive.corner_radius = radius;

    w.inactive.bg_fill = p.surface_highest;
    w.inactive.weak_bg_fill = p.surface_high;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.5, p.on_surface);
    w.inactive.corner_radius = radius;
    w.inactive.expansion = 0.0;

    w.hovered.bg_fill = blend(p.surface_highest, p.on_surface, 0.08);
    w.hovered.weak_bg_fill = blend(p.surface_high, p.on_surface, 0.08);
    w.hovered.bg_stroke = Stroke::NONE;
    w.hovered.fg_stroke = Stroke::new(1.5, p.on_surface);
    w.hovered.corner_radius = radius;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = blend(p.surface_highest, p.on_surface, 0.12);
    w.active.weak_bg_fill = blend(p.surface_high, p.on_surface, 0.12);
    w.active.bg_stroke = Stroke::NONE;
    w.active.fg_stroke = Stroke::new(1.5, p.on_surface);
    w.active.corner_radius = radius;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.secondary_container;
    w.open.weak_bg_fill = p.secondary_container;
    w.open.bg_stroke = Stroke::NONE;
    w.open.fg_stroke = Stroke::new(1.5, p.on_secondary_container);
    w.open.corner_radius = radius;

    style.visuals = v;
    let sp = &mut style.spacing;
    sp.item_spacing = egui::vec2(8.0, 6.0);
    sp.button_padding = egui::vec2(12.0, 6.0);
    sp.interact_size = egui::vec2(32.0, 30.0);
    sp.menu_margin = egui::Margin::same(6);
    sp.window_margin = egui::Margin::same(20);
    sp.icon_width = 18.0;
    sp.icon_width_inner = 10.0;
    sp.combo_width = 160.0;
    sp.scroll = egui::style::ScrollStyle {
        bar_width: 8.0,
        floating: true,
        floating_allocated_width: 0.0,
        dormant_background_opacity: 0.0,
        dormant_handle_opacity: 0.35,
        active_background_opacity: 0.0,
        active_handle_opacity: 0.7,
        interact_background_opacity: 0.1,
        interact_handle_opacity: 0.9,
        ..egui::style::ScrollStyle::floating()
    };
    style.text_styles = [
        (TextStyle::Small, FontId::new(12.5, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(14.5, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(14.5, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(21.0, FontFamily::Name(FONT_SEMIBOLD.into()))),
        (TextStyle::Monospace, FontId::new(13.5, FontFamily::Monospace)),
    ]
    .into();
    style.interaction.tooltip_delay = 0.6;
    style.interaction.selectable_labels = false;
    style.animation_time = 0.12;
    ctx.set_global_style(style);
}

/// Seed color from settings (or the Windows accent color).
pub fn seed_color(accent: crate::settings::Accent, dark: bool) -> [u8; 3] {
    match accent {
        crate::settings::Accent::Automatic => {
            if dark { [224, 224, 224] } else { [64, 64, 64] }
        }
        crate::settings::Accent::Rgb(r, g, b) => [r, g, b],
        crate::settings::Accent::System => crate::platform::accent_color().unwrap_or([0x0B, 0x57, 0xD0]),
    }
}