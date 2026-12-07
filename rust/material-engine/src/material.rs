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

fn color_tint(color: Color32, accent: Color32) -> Color32 {
    // Keep the Color material recognizable as an accent-tinted glass surface,
    // while keeping text and foreground roles fully opaque.
    theme::blend(color, accent, 0.10)
}

/// Apply a bounded alpha/tint to the shared palette's actual background roles.
/// Foreground text, icons, error/success states and shadows remain opaque.
pub fn apply_palette(palette: &mut Palette, mode: MaterialMode, transparency_percent: u8) {
    let alpha = surface_alpha(mode, transparency_percent);
    let accent = palette.primary;
    let transform = |color: Color32| {
        let tinted = if mode == MaterialMode::Color {
            color_tint(color, accent)
        } else {
            color
        };
        with_alpha(tinted, alpha)
    };

    palette.bg = transform(palette.bg);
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
    // Keep separators legible while allowing them to participate in the
    // material stack rather than painting a solid strip over the backdrop.
    palette.outline_variant = with_alpha(palette.outline_variant, alpha.saturating_add(32));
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
}
