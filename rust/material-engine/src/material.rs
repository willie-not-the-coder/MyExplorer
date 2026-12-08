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

/// Native Windows backdrop recipe. Supported Windows 11 builds use the public
/// DWM system-backdrop attribute as the primary effect; AccentPolicy is retained
/// only for legacy Windows builds or when DWM rejects the requested material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeBackdropPlan {
    /// DWM_SYSTEMBACKDROP_TYPE: NONE=1, MAINWINDOW/Mica=2, TRANSIENTWINDOW/Desktop Acrylic=3.
    pub system_backdrop_type: i32,
    /// WCA_ACCENT_POLICY state: disabled=0, blur-behind=3, acrylic=4.
    pub accent_state: i32,
    /// AABBGGRR tint alpha used by the legacy Acrylic fallback.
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
            // Modern Windows uses its documented Mica system material. Keep
            // the Windows 10/11-21H2 AccentPolicy fallback in the plan too, so
            // it is available if DWM rejects the modern attribute at runtime.
            system_backdrop_type: 2,
            accent_state: 3,
            accent_tint_alpha: 0,
        },
        MaterialMode::Glass => NativeBackdropPlan {
            system_backdrop_type: 1,
            accent_state: 3,
            accent_tint_alpha: 0,
        },
        MaterialMode::Acrylic if system_backdrop_supported => NativeBackdropPlan {
            // Desktop Acrylic is the public DWM material for transient surfaces.
            // Retain the low-tint legacy Acrylic fallback if DWM declines it.
            system_backdrop_type: 3,
            accent_state: 4,
            accent_tint_alpha: 38,
        },
        MaterialMode::Acrylic => NativeBackdropPlan {
            system_backdrop_type: 1,
            accent_state: 4,
            accent_tint_alpha: 38,
        },
    }
}

/// Select a backdrop recipe for MyExplorer's top-level window.
///
/// The DWM system-backdrop enum applies its material behind the *entire* window
/// bounds, so the same documented Mica/Desktop Acrylic recipe is valid in
/// windowed, maximized and borderless-fullscreen states. Do not downgrade a
/// fullscreen Windows 11 window to the undocumented AccentPolicy path merely
/// because it has no caption. AccentPolicy remains the fallback when DWM is
/// unavailable/rejects the request. Windows builds predating Acrylic use blur.
pub fn native_backdrop_plan_for_window(
    mode: MaterialMode,
    build: u32,
    _fullscreen: bool,
) -> NativeBackdropPlan {
    let mut plan = native_backdrop_plan(mode, build >= 22_621);
    if mode == MaterialMode::Acrylic && build < 17_134 {
        plan.accent_state = 3; // Blur-behind predates the Acrylic AccentPolicy state.
        plan.accent_tint_alpha = 0;
    }
    plan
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
    // Accent tint is reserved for Color mode. Glass and Acrylic must expose
    // the native compositor material instead of looking like a faded accent
    // wash laid over an otherwise opaque window.
    let tinted = if mode == MaterialMode::Color {
        surface_tint(base, accent, appearance.tint_percent)
    } else {
        base
    };
    with_alpha(tinted, alpha)
}

/// Apply the common content material and prepare independent chrome surfaces.
/// `bg` intentionally remains opaque for the selected ribbon tab; the main
/// window's otherwise transparent surface uses `window_surface`. Each major
/// panel is painted once with its own surface color to avoid stacked alpha.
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

    // Keep the active ribbon tab opaque for hierarchy, but route all other
    // default panel fills through a translucent app-owned surface so the
    // native backdrop is visible behind the full MyExplorer client area.
    palette.window_surface = panel_surface(
        palette.bg,
        mode,
        crate::settings::SurfaceAppearance { transparency_percent, tint_percent: 18 },
        accent,
    );
    palette.ribbon_surface = panel_surface(
        if palette.dark { palette.surface_lowest } else { palette.surface_highest },
        mode, ribbon, accent,
    );
    palette.address_surface = panel_surface(palette.bg, mode, address, accent);
    palette.command_surface = panel_surface(palette.bg, mode, command, accent);
    palette.sidebar_surface = panel_surface(palette.bg, mode, sidebar, accent);

    // Content cards and popups keep the global alpha above the native
    // compositor material; their opaque text/icon foregrounds remain readable.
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
    fn glass_uses_mica_with_blur_behind_fallback_even_if_dwm_rejects_it() {
        let modern = native_backdrop_plan(MaterialMode::Glass, true);
        let legacy = native_backdrop_plan(MaterialMode::Glass, false);
        assert_eq!(modern.system_backdrop_type, 2);
        assert_eq!(modern.accent_state, 3);
        assert_eq!(legacy.system_backdrop_type, 1);
        assert_eq!(legacy.accent_state, 3);
        assert_eq!(modern.accent_tint_alpha, 0);
        assert_eq!(legacy.accent_tint_alpha, 0);
    }

    #[test]
    fn acrylic_uses_dwm_desktop_acrylic_with_low_tint_legacy_fallback() {
        let modern = native_backdrop_plan(MaterialMode::Acrylic, true);
        let legacy = native_backdrop_plan(MaterialMode::Acrylic, false);
        assert_eq!(modern.system_backdrop_type, 3);
        assert_eq!(modern.accent_state, 4);
        assert_eq!(legacy.system_backdrop_type, 1);
        assert_eq!(legacy.accent_state, 4);
        assert_eq!(modern.accent_tint_alpha, 38);
        assert_eq!(legacy.accent_tint_alpha, 38);
    }

    #[test]
    fn fullscreen_keeps_documented_dwm_materials_on_windows_11() {
        let glass = native_backdrop_plan_for_window(MaterialMode::Glass, 26_100, true);
        let acrylic = native_backdrop_plan_for_window(MaterialMode::Acrylic, 26_100, true);
        assert_eq!(glass.system_backdrop_type, 2); // Mica
        assert_eq!(acrylic.system_backdrop_type, 3); // Desktop Acrylic
    }

    #[test]
    fn windowed_and_fullscreen_windows_11_use_the_same_backdrop_materials() {
        for mode in [MaterialMode::Glass, MaterialMode::Acrylic] {
            let windowed = native_backdrop_plan_for_window(mode, 22_621, false);
            let fullscreen = native_backdrop_plan_for_window(mode, 22_621, true);
            assert_eq!(windowed.system_backdrop_type, fullscreen.system_backdrop_type);
        }
    }

    #[test]
    fn windowed_windows_11_keeps_the_public_dwm_materials() {
        let glass = native_backdrop_plan_for_window(MaterialMode::Glass, 22_621, false);
        let acrylic = native_backdrop_plan_for_window(MaterialMode::Acrylic, 22_621, false);
        assert_eq!(glass.system_backdrop_type, 2);
        assert_eq!(acrylic.system_backdrop_type, 3);
    }

    #[test]
    fn pre_acrylic_windows_10_uses_blur_fallback() {
        let plan = native_backdrop_plan_for_window(MaterialMode::Acrylic, 17_150, false);
        assert_eq!(plan.accent_state, 4);
        assert_eq!(plan.accent_tint_alpha, 38);
        let older = native_backdrop_plan_for_window(MaterialMode::Acrylic, 16_299, false);
        assert_eq!(older.accent_state, 3);
        assert_eq!(older.accent_tint_alpha, 0);
    }

    #[test]
    fn glass_and_acrylic_surfaces_do_not_receive_accent_washes() {
        let base = Color32::from_rgb(70, 90, 110);
        let accent = Color32::from_rgb(220, 40, 130);
        let appearance = crate::settings::SurfaceAppearance {
            transparency_percent: 40,
            tint_percent: 100,
        };
        // Color32 stores translucent colors in premultiplied-alpha form.
        // Compare against a separately constructed RGBA value, not the
        // unmultiplied RGB input channels via r()/g()/b().
        let expected = Color32::from_rgba_unmultiplied(70, 90, 110, 153);
        for mode in [MaterialMode::Glass, MaterialMode::Acrylic] {
            let surface = panel_surface(base, mode, appearance, accent);
            assert_eq!(surface, expected, "{mode:?} must preserve the base hue");
            assert_eq!(surface.a(), 153);
        }
    }

    #[test]
    fn window_surface_reveals_the_native_material_on_all_non_solid_modes() {
        let accent = [0x0B, 0x57, 0xD0];
        for mode in [MaterialMode::Color, MaterialMode::Glass, MaterialMode::Acrylic] {
            let mut palette = theme::palette(accent, false);
            let surface = crate::settings::SurfaceAppearance {
                transparency_percent: 45,
                tint_percent: 100,
            };
            apply_palette(&mut palette, mode, 45, surface, surface, surface, surface);
            assert_eq!(palette.window_surface.a(), surface_alpha(mode, 45));
            assert_eq!(palette.card.a(), surface_alpha(mode, 45));
        }
    }
}
