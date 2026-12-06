//! Material Symbols glyphs and file type icons.

pub use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

use crate::fs::known::KnownKind;
use crate::model::{DriveKind, FileEntry, FileKind};
use crate::ui::theme::Palette;
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect};

pub type Icon = MaterialIcon;

/// Filled variant (default font of the crate).
pub fn filled(i: Icon) -> Icon {
    i.filled()
}

pub fn outlined(i: Icon) -> Icon {
    i.outlined()
}

pub fn font(icon: Icon, size: f32) -> FontId {
    FontId::new(size, icon.font_family())
}

/// Paints an icon glyph centered at `center`.
pub fn paint(painter: &Painter, center: Pos2, icon: Icon, size: f32, color: Color32) -> Rect {
    painter.text(center, Align2::CENTER_CENTER, icon.codepoint, font(icon, size), color)
}

/// Icon + color for a file system entry.
pub fn for_entry(e: &FileEntry, p: &Palette) -> (Icon, Color32) {
    if e.is_dir {
        if let Some(k) = crate::fs::known::kind_of(&e.path) {
            return (known_icon(k), p.folder);
        }
        return (filled(ICON_FOLDER), p.folder);
    }
    for_kind(e.kind(), &e.ext, p)
}

pub fn for_kind(kind: FileKind, ext: &str, p: &Palette) -> (Icon, Color32) {
    let d = p.dark;
    let c = |light: u32, dark: u32| {
        let v = if d { dark } else { light };
        Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    };
    match kind {
        FileKind::Folder => (filled(ICON_FOLDER), p.folder),
        FileKind::Image | FileKind::RawImage => (filled(ICON_IMAGE), c(0x0F9D58, 0x81C995)),
        FileKind::Video => (filled(ICON_MOVIE), c(0xD93025, 0xF28B82)),
        FileKind::Audio => (filled(ICON_AUDIO_FILE), c(0x9334E6, 0xD7AEFB)),
        FileKind::Pdf => (filled(ICON_PICTURE_AS_PDF), c(0xD93025, 0xF28B82)),
        FileKind::Text => (filled(ICON_DESCRIPTION), c(0x5F6368, 0xBDC1C6)),
        FileKind::Word => (filled(ICON_ARTICLE), c(0x1A73E8, 0x8AB4F8)),
        FileKind::Excel => (filled(ICON_TABLE_CHART), c(0x188038, 0x81C995)),
        FileKind::PowerPoint => (filled(ICON_SLIDESHOW), c(0xE8710A, 0xFCAD70)),
        FileKind::Archive => (filled(ICON_FOLDER_ZIP), c(0xB06000, 0xFDD663)),
        FileKind::Code => match ext {
            "js" | "mjs" | "jsx" => (filled(ICON_JAVASCRIPT), c(0xC29D00, 0xFDD663)),
            "html" | "htm" => (filled(ICON_HTML), c(0xE8710A, 0xFCAD70)),
            "css" | "scss" => (filled(ICON_CSS), c(0x1A73E8, 0x8AB4F8)),
            "json" | "xml" | "yaml" | "yml" | "toml" => (filled(ICON_DATA_OBJECT), c(0x5F6368, 0xBDC1C6)),
            "bat" | "cmd" | "ps1" | "sh" => (filled(ICON_TERMINAL), c(0x3C4043, 0xBDC1C6)),
            _ => (filled(ICON_CODE), c(0x3F51B5, 0xAECBFA)),
        },
        FileKind::Executable => match ext {
            "dll" | "sys" => (filled(ICON_SETTINGS_APPLICATIONS), c(0x5F6368, 0xBDC1C6)),
            "msi" | "msix" | "appx" => (filled(ICON_INSTALL_DESKTOP), c(0x1A73E8, 0x8AB4F8)),
            _ => (filled(ICON_APPS), c(0x1A73E8, 0x8AB4F8)),
        },
        FileKind::Shortcut => (filled(ICON_SHORTCUT), c(0x1A73E8, 0x8AB4F8)),
        FileKind::Font => (filled(ICON_FONT_DOWNLOAD), c(0x5F6368, 0xBDC1C6)),
        FileKind::DiskImage => (filled(ICON_ALBUM), c(0x5F6368, 0xBDC1C6)),
        FileKind::Other => (outlined(ICON_DRAFT), c(0x5F6368, 0xBDC1C6)),
    }
}

pub fn known_icon(k: KnownKind) -> Icon {
    filled(match k {
        KnownKind::Desktop => ICON_DESKTOP_WINDOWS,
        KnownKind::Downloads => ICON_DOWNLOAD,
        KnownKind::Documents => ICON_DESCRIPTION,
        KnownKind::Pictures => ICON_PHOTO_LIBRARY,
        KnownKind::Music => ICON_LIBRARY_MUSIC,
        KnownKind::Videos => ICON_VIDEO_LIBRARY,
        KnownKind::Home => ICON_HOME,
    })
}

pub fn known_color(k: KnownKind, p: &Palette) -> Color32 {
    let d = p.dark;
    let pick = |l: u32, dk: u32| {
        let v = if d { dk } else { l };
        Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    };
    match k {
        KnownKind::Desktop => pick(0x1A73E8, 0x8AB4F8),
        KnownKind::Downloads => pick(0x188038, 0x81C995),
        KnownKind::Documents => pick(0x5F6368, 0xBDC1C6),
        KnownKind::Pictures => pick(0x1A73E8, 0x8AB4F8),
        KnownKind::Music => pick(0xE8710A, 0xFCAD70),
        KnownKind::Videos => pick(0x9334E6, 0xD7AEFB),
        KnownKind::Home => p.primary,
    }
}

pub fn drive_icon(kind: DriveKind) -> Icon {
    filled(match kind {
        DriveKind::Fixed => ICON_HARD_DRIVE,
        DriveKind::Removable => ICON_USB,
        DriveKind::Network => ICON_DNS,
        DriveKind::CdRom => ICON_ALBUM,
        DriveKind::Ram => ICON_DEVELOPER_BOARD,
        DriveKind::Unknown => ICON_STORAGE,
    })
}

/// Paints the icon of an entry in a square `rect`; big folders get a
/// two-tone Material look.
pub fn paint_entry_icon(painter: &Painter, rect: Rect, e: &FileEntry, p: &Palette, alpha: f32) {
    let (icon, color) = for_entry(e, p);
    let size = rect.height();
    let color = color.gamma_multiply(alpha);
    if e.is_dir && size >= 40.0 && crate::fs::known::kind_of(&e.path).is_none() {
        paint_big_folder(painter, rect, p, alpha);
        return;
    }
    paint(painter, rect.center(), icon, size, color);
    if size >= 40.0 && !e.is_dir && matches!(e.kind(), FileKind::Other) && !e.ext.is_empty() {
        // Extension badge on generic documents.
        let label: String = e.ext.chars().take(4).collect::<String>().to_uppercase();
        let font = crate::ui::theme::semibold((size * 0.16).max(9.0));
        painter.text(
            rect.center() + egui::vec2(0.0, size * 0.12),
            Align2::CENTER_CENTER,
            label,
            font,
            p.on_surface_variant.gamma_multiply(alpha),
        );
    }
}

/// A flat two-tone folder drawn with shapes (crisp at every size).
/// Large folder icon with pictures peeking out of it (Windows 11 style):
/// back of the folder, up to two photos, then the front flap over them.
pub fn paint_folder_previews(painter: &Painter, rect: Rect, p: &Palette, alpha: f32, texs: &[egui::TextureHandle]) {
    let s = rect.height();
    let w = s;
    let h = s * 0.78;
    let r = rect.center() - egui::vec2(w / 2.0, h / 2.0 - s * 0.02);
    let back = Rect::from_min_size(r, egui::vec2(w, h));
    let radius = (s * 0.07) as u8;
    let tab = Rect::from_min_size(back.min - egui::vec2(0.0, s * 0.06), egui::vec2(w * 0.42, s * 0.2));
    painter.rect_filled(tab, radius, p.folder_dark.gamma_multiply(alpha));
    painter.rect_filled(back, radius, p.folder_dark.gamma_multiply(alpha));
    // Photos: the second one behind, shifted right and up.
    let area_w = w * 0.84;
    let area_h = h * 0.8;
    let n = texs.len().min(2);
    for (i, tex) in texs.iter().take(2).enumerate().rev() {
        let size = tex.size_vec2();
        let k = (area_w / size.x).min(area_h / size.y);
        let d = size * k;
        let shift = if n == 2 && i == 1 { egui::vec2(w * 0.07, -h * 0.07) } else if n == 2 { egui::vec2(-w * 0.04, 0.0) } else { egui::Vec2::ZERO };
        let c = egui::pos2(back.center().x, back.min.y + h * 0.07 + d.y / 2.0) + shift;
        let pr = Rect::from_center_size(c, d);
        let border = (s * 0.018).max(1.5);
        let cr = (s * 0.03) as u8;
        painter.rect_filled(pr.expand(border), cr, Color32::WHITE.gamma_multiply(alpha));
        painter.add(
            egui::epaint::RectShape::filled(pr, cr, Color32::WHITE.gamma_multiply(alpha))
                .with_texture(tex.id(), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))),
        );
    }
    // Front flap, lower than usual so the photos show.
    let front = Rect::from_min_max(back.min + egui::vec2(0.0, h * 0.6), back.max);
    painter.rect_filled(front, radius, p.folder.gamma_multiply(alpha));
    painter.hline(
        front.x_range().shrink(radius as f32),
        front.min.y + 1.0,
        egui::Stroke::new((s * 0.012).max(1.0), Color32::from_white_alpha((40.0 * alpha) as u8)),
    );
}

pub fn paint_big_folder(painter: &Painter, rect: Rect, p: &Palette, alpha: f32) {
    let s = rect.height();
    let w = s;
    let h = s * 0.78;
    let r = rect.center() - egui::vec2(w / 2.0, h / 2.0 - s * 0.02);
    let back = Rect::from_min_size(r, egui::vec2(w, h));
    let radius = (s * 0.07) as u8;
    // tab
    let tab = Rect::from_min_size(back.min - egui::vec2(0.0, s * 0.06), egui::vec2(w * 0.42, s * 0.2));
    painter.rect_filled(tab, radius, p.folder_dark.gamma_multiply(alpha));
    painter.rect_filled(back, radius, p.folder_dark.gamma_multiply(alpha));
    let front = Rect::from_min_max(back.min + egui::vec2(0.0, h * 0.16), back.max);
    painter.rect_filled(front, radius, p.folder.gamma_multiply(alpha));
    // subtle highlight line
    painter.hline(
        front.x_range().shrink(radius as f32),
        front.min.y + 1.0,
        egui::Stroke::new((s * 0.012).max(1.0), Color32::from_white_alpha((40.0 * alpha) as u8)),
    );
}
