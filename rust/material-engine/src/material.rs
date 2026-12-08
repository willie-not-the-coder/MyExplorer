//! MyExplorer material engine.
//!
//! This module owns the Rust-side surface material pipeline. It applies a
//! bounded transparency level to every shared palette surface used by the
//! title/ribbon row, address bar, command bar, navigation sidebar, side pane,
//! and content cards. Windows-specific blur/backdrop composition is delegated
//! to the small platform bridge in `platform::windows`.

use crate::settings::MaterialMode;
use crate::ui::theme::{self, Palette};
use egui::Color32;

pub const MAX_TRANSPARENCY_PERCENT: u8 = 50;

/// Native Windows backdrop recipe. The uploaded WinUI engine uses Mica and
/// Desktop Acrylic system backdrops plus a low-tint DesktopAcrylicController
/// for its clear-blur look. MyExplorer is an egui/Win32 HWND, so it uses the
/// equivalent DWM system-backdrop attribute when available and AccentPolicy
/// only as the legacy fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeBackdropPlan {
    /// DWM_SYSTEMBACKDROP_TYPE: NONE=1, MAINWINDOW/Mica=2, TRANSIENTWINDOW/Desktop Acrylic=3.
    pub system_backdrop_type: i32,
    /// WCA_ACCENT_POLICY state: disabled=0, blur-behind=3, acrylic=4.
    pub accent_state: i32,
    /// AABBGGRR tint alpha used only by the legacy acrylic fallback.
    pub accent_tint_alpha: u8,
}

pub fn native_backdrop_plan(
    mode: MaterialMode,
    system_backdrop_supported: bool,
) -> NativeBackdropPlan {
    match mode {
        MaterialMode::Solid | MaterialMode::Color => NativeBackdropPlan {
            system_backdrop_type: 1,
            accent_state: 0,
            accent_tint_alpha: 0,
        },
        MaterialMode::Glass if system_backdrop_supported => NativeBackdropPlan {
            // The donor's clear-blur material is closest to a Mica base
            // backdrop on current Windows 11; use legacy blur-behind elsewhere.
            system_backdrop_type: 2,
            accent_state: 0,
            accent_tint_alpha: 0,
        },
        MaterialMode::Glass => NativeBackdropPlan {
            system_backdrop_type: 1,
            accent_state: 3,
            accent_tint_alpha: 0,
        },
        MaterialMode::Acrylic if system_backdrop_supported => NativeBackdropPlan {
            system_backdrop_type: 3,
            accent_state: 0,
            accent_tint_alpha: 38, // 15%, matching the uploaded engine's clear-blur tint.
        },
        MaterialMode::Acrylic => NativeBackdropPlan {
            system_backdrop_type: 1,
            accent_state: 4,
            accent_tint_alpha: 38,
        },
    }
}

/// Keep persisted or programmatic values within the UI's 0..=50% contract.
pub fn clamp_transparency(percent: u8) -> u8 {
    percent.min(MAX_TRANSPARENCY_PERCENT)
}

/// Convert a user transparency percentage into an unpremultiplied alpha.
/// Solid is always opaque; all other materials retain at least 50% opacity.
pub fn surface_alpha(mode: MaterialMode, transparency_percent: u8) -> u8 {
    if mode == MaterialMode::Solid {
        return 255;
    }
    let transparency = clamp_transparency(transparency_percent) as u16;
    (((100 - transparency) * 255 + 50) / 100) as u8
}

fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

fn surface_tint(color: Color32, accent: Color32, tint_percent: u8) -> Color32 {
    let strength = tint_percent.min(100) as f32 / 100.0;
    theme::blend(color, accent, strength)
}

/// Build a single, independently composited panel surface. The manual
/// transparency control is clamped to 50%, so every non-solid panel keeps at
/// least 50% foreground opacity. Solid mode is always opaque.
pub fn panel_surface(
    base: Color32,
    mode: MaterialMode,
    appearance: crate::settings::SurfaceAppearance,
    accent: Color32,
) -> Color32 {
    if mode == MaterialMode::Solid {
        return Color32::from_rgb(base.r(), base.g(), base.b());
    }
    let transparency = appearance.transparency_percent.min(MAX_TRANSPARENCY_PERCENT);
    let alpha = surface_alpha(mode, transparency);
    let tinted = if mode == MaterialMode::Color || appearance.tint_percent > 0 {
        surface_tint(base, accent, appearance.tint_percent)
    } else {
        base
    };
    with_alpha(tinted, alpha)
}

/// Apply the common content material and prepare independent chrome surfaces.
/// `bg` intentionally remains opaque: the selected ribbon tab uses that role,
/// matching Patch10's original tab hierarchy. Each major panel is painted once
/// with its own `*_surface` color to avoid stacked-alpha darkening.
pub fn apply_palette(
    palette: &mut Palette,
    mode: MaterialMode,
    transparency_percent: u8,
    ribbon: crate::settings::SurfaceAppearance,
    address: crate::settings::SurfaceAppearance,
    command: crate::settings::SurfaceAppearance,
    sidebar: crate::settings::SurfaceAppearance,
) {
    let accent = palette.primary;
    let global_alpha = surface_alpha(mode, transparency_percent);
    let transform = |color: Color32| {
        let tinted = if mode == MaterialMode::Color {
            surface_tint(color, accent, 18)
        } else {
            color
        };
        with_alpha(tinted, global_alpha)
    };

    // Do not transform palette.bg: Patch10's selected ribbon tab is an opaque
    // foreground surface and must remain visually distinct from the strip.
    palette.ribbon_surface = panel_surface(
        if palette.dark { palette.surface_lowest } else { palette.surface_highest },
        mode, ribbon, accent,
    );
    palette.address_surface = panel_surface(palette.bg, mode, address, accent);
    palette.command_surface = panel_surface(palette.bg, mode, command, accent);
    palette.sidebar_surface = panel_surface(palette.bg, mode, sidebar, accent);

    // Content and popup surfaces continue to use the global material control.
    palette.card = transform(palette.card);
    palette.surface = transform(palette.surface);
    palette.surface_lowest = transform(palette.surface_lowest);
    palette.surface_low = transform(palette.surface_low);
    palette.surface_container = transform(palette.surface_container);
    palette.surface_high = transform(palette.surface_high);
    palette.surface_highest = transform(palette.surface_highest);
    palette.primary_container = transform(palette.primary_container);
    palette.secondary_container = transform(palette.secondary_container);
    palette.error_container = transform(palette.error_container);
    palette.outline_variant = with_alpha(palette.outline_variant, global_alpha.saturating_add(32));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_is_always_opaque() {
        assert_eq!(surface_alpha(MaterialMode::Solid, 50), 255);
    }

    #[test]
    fn manual_transparency_is_capped_at_half() {
        assert_eq!(clamp_transparency(100), 50);
        assert_eq!(surface_alpha(MaterialMode::Glass, 100), 128);
        assert_eq!(surface_alpha(MaterialMode::Acrylic, 50), 128);
    }

    #[test]
    fn zero_transparency_keeps_surfaces_opaque() {
        assert_eq!(surface_alpha(MaterialMode::Color, 0), 255);
    }

    #[test]
    fn solid_and_color_do_not_enable_a_system_backdrop() {
        let solid = native_backdrop_plan(MaterialMode::Solid, true);
        let color = native_backdrop_plan(MaterialMode::Color, true);
        assert_eq!(solid.system_backdrop_type, 1);
        assert_eq!(solid.accent_state, 0);
        assert_eq!(color.system_backdrop_type, 1);
        assert_eq!(color.accent_state, 0);
    }

    #[test]
    fn glass_uses_mica_with_legacy_blur_behind_fallback() {
        let modern = native_backdrop_plan(MaterialMode::Glass, true);
        let legacy = native_backdrop_plan(MaterialMode::Glass, false);
        assert_eq!(modern.system_backdrop_type, 2);
        assert_eq!(modern.accent_state, 0);
        assert_eq!(legacy.system_backdrop_type, 1);
        assert_eq!(legacy.accent_state, 3);
        assert_eq!(modern.accent_tint_alpha, 0);
        assert_eq!(legacy.accent_tint_alpha, 0);
    }

    #[test]
    fn acrylic_uses_dwm_then_legacy_accent_fallback() {
        let modern = native_backdrop_plan(MaterialMode::Acrylic, true);
        let legacy = native_backdrop_plan(MaterialMode::Acrylic, false);
        assert_eq!(modern.system_backdrop_type, 3);
        assert_eq!(modern.accent_state, 0);
        assert_eq!(legacy.system_backdrop_type, 1);
        assert_eq!(legacy.accent_state, 4);
        assert_eq!(legacy.accent_tint_alpha, 38);
    }
}
