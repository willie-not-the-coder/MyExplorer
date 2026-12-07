//! Text rendering ("antialiasing") options.
//!
//! egui rasterizes glyphs itself in grayscale (no RGB sub-pixel ClearType),
//! but its hinting, horizontal grid fitting, sub-pixel positioning and
//! coverage curve can reproduce the look of Windows font smoothing: the
//! "ClearType" preset snaps stems to whole pixels in both directions and
//! renders a little darker, like ClearType's contrast. "System" follows the
//! Windows settings (smoothing on/off, ClearType, ClearType contrast).

use egui::epaint::text::{FontTweak, HintingTarget, SmoothHinting};
use egui::epaint::FontColorTransferFunction;
use parking_lot::RwLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum TextRendering {
    /// Follow Windows (ClearType when enabled there).
    #[default]
    System,
    /// Crisp, pixel-aligned, slightly darker (like ClearType).
    ClearType,
    /// egui's default: smoother shapes, sub-pixel positions.
    Smooth,
    /// Strongest grid fitting (pixel perfect, like font smoothing off).
    Sharp,
    /// Outlines exactly as designed (no hinting).
    Unhinted,
}

impl TextRendering {
    pub const ALL: [TextRendering; 5] =
        [TextRendering::System, TextRendering::ClearType, TextRendering::Smooth, TextRendering::Sharp, TextRendering::Unhinted];
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub hinting: bool,
    pub target: HintingTarget,
    pub subpixel: bool,
    /// Light theme: `alpha = coverage^gamma` (< 1 = darker / bolder).
    pub gamma_light: f32,
}

static CURRENT: RwLock<Option<Params>> = RwLock::new(None);

fn crisp() -> HintingTarget {
    HintingTarget::Smooth(SmoothHinting { light: false, symmetric_rendering: false, preserve_linear_metrics: false })
}

/// Concrete parameters for a preference.
pub fn resolve(pref: TextRendering) -> Params {
    match pref {
        TextRendering::System => match crate::platform::font_smoothing() {
            // Windows: smoothing off -> sharp; ClearType -> crisp with its contrast.
            Some((false, _, _)) => resolve(TextRendering::Sharp),
            Some((true, true, contrast)) => {
                let c = (contrast.clamp(1000, 2200) as f32) / 1000.0_f32; // default 1.4
                Params { gamma_light: (1.15 / c * 1.0).clamp(0.55, 1.15), ..resolve(TextRendering::ClearType) }
            }
            Some((true, false, _)) => resolve(TextRendering::Smooth),
            // Elsewhere: the ClearType-like rendering also reads best.
            None => resolve(TextRendering::ClearType),
        },
        TextRendering::ClearType => Params { hinting: true, target: crisp(), subpixel: false, gamma_light: 0.82 },
        TextRendering::Smooth => Params { hinting: true, target: HintingTarget::default(), subpixel: true, gamma_light: 1.0 },
        TextRendering::Sharp => Params { hinting: true, target: HintingTarget::Mono, subpixel: false, gamma_light: 0.75 },
        TextRendering::Unhinted => Params { hinting: false, target: HintingTarget::default(), subpixel: true, gamma_light: 1.0 },
    }
}

pub fn set_current(p: Params) {
    *CURRENT.write() = Some(p);
}

pub fn current() -> Params {
    CURRENT.read().unwrap_or_else(|| resolve(TextRendering::System))
}

/// Per-font part (hinting target), applied when fonts are installed.
pub fn tweak(t: &mut FontTweak) {
    let p = current();
    t.hinting = Some(p.hinting);
    t.hinting_target = p.target;
    t.subpixel_binning = Some(p.subpixel);
}

/// Global part (hinting, sub-pixel binning, coverage curve) for both themes.
pub fn apply_style(ctx: &egui::Context) {
    let p = current();
    ctx.all_styles_mut(|s| {
        s.visuals.text_options.font_hinting = p.hinting;
        s.visuals.text_options.subpixel_binning = p.subpixel;
        s.visuals.text_options.color_transfer_function = if s.visuals.dark_mode {
            // White on dark: egui's sharper curve, a bit bolder when crisp.
            if p.gamma_light < 0.95 {
                FontColorTransferFunction::Gamma((p.gamma_light * 0.62).clamp(0.4, 0.62))
            } else {
                FontColorTransferFunction::TwoCoverageMinusCoverageSq
            }
        } else if (p.gamma_light - 1.0).abs() < 0.01 {
            FontColorTransferFunction::Off
        } else {
            FontColorTransferFunction::Gamma(p.gamma_light)
        };
    });
}
