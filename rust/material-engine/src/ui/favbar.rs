//! Favorites: shown at the top of the navigation pane, like pinned items.
//! Any file or folder can be added from its context menu; each favorite has
//! its own name, color and icon (see `edit_ui`).

use crate::app::App;
use crate::i18n::t;
use crate::settings::Favorite;
use crate::ui::icons::{self, Icon};
use crate::ui::{theme, widgets};
use crate::util;
use egui::{vec2, Color32, Sense, Stroke, StrokeKind, Ui};
use std::path::{Path, PathBuf};

/// Icons offered in the customization dialog (stable names are persisted).
pub const ICONS: &[(&str, Icon)] = &[
    ("folder", icons::ICON_FOLDER),
    ("star", icons::ICON_STAR),
    ("favorite", icons::ICON_FAVORITE),
    ("bookmark", icons::ICON_BOOKMARK),
    ("home", icons::ICON_HOME),
    ("work", icons::ICON_WORK),
    ("code", icons::ICON_CODE),
    ("terminal", icons::ICON_TERMINAL),
    ("description", icons::ICON_DESCRIPTION),
    ("book", icons::ICON_BOOK),
    ("school", icons::ICON_SCHOOL),
    ("science", icons::ICON_SCIENCE),
    ("photo", icons::ICON_PHOTO),
    ("camera", icons::ICON_CAMERA_ALT),
    ("music", icons::ICON_MUSIC_NOTE),
    ("movie", icons::ICON_MOVIE),
    ("game", icons::ICON_VIDEOGAME_ASSET),
    ("esports", icons::ICON_SPORTS_ESPORTS),
    ("download", icons::ICON_DOWNLOAD),
    ("cloud", icons::ICON_CLOUD),
    ("archive", icons::ICON_FOLDER_ZIP),
    ("inventory", icons::ICON_INVENTORY_2),
    ("database", icons::ICON_DATABASE),
    ("build", icons::ICON_BUILD),
    ("settings", icons::ICON_SETTINGS),
    ("palette", icons::ICON_PALETTE),
    ("brush", icons::ICON_BRUSH),
    ("rocket", icons::ICON_ROCKET_LAUNCH),
    ("bolt", icons::ICON_BOLT),
    ("lightbulb", icons::ICON_LIGHTBULB),
    ("person", icons::ICON_PERSON),
    ("groups", icons::ICON_GROUPS),
    ("event", icons::ICON_EVENT),
    ("receipt", icons::ICON_RECEIPT_LONG),
    ("savings", icons::ICON_SAVINGS),
    ("cart", icons::ICON_SHOPPING_CART),
    ("flight", icons::ICON_FLIGHT),
    ("pets", icons::ICON_PETS),
    ("restaurant", icons::ICON_RESTAURANT),
    ("lock", icons::ICON_LOCK),
    ("public", icons::ICON_PUBLIC),
    ("desktop", icons::ICON_DESKTOP_WINDOWS),
];

/// Color choices for favorites.
pub const COLORS: &[[u8; 3]] = &[
    [0x1A, 0x73, 0xE8],
    [0x00, 0x89, 0x7B],
    [0x1E, 0x8E, 0x3E],
    [0x7C, 0xB3, 0x42],
    [0xF2, 0xB7, 0x05],
    [0xF2, 0x8B, 0x00],
    [0xE5, 0x39, 0x35],
    [0xD8, 0x1B, 0x60],
    [0x8E, 0x24, 0xAA],
    [0x5E, 0x35, 0xB1],
    [0x6D, 0x4C, 0x41],
    [0x54, 0x6E, 0x7A],
];

pub fn icon_by_name(name: &str) -> Icon {
    let i = ICONS.iter().find(|(n, _)| *n == name).map(|(_, i)| *i).unwrap_or(icons::ICON_FOLDER);
    icons::filled(i)
}

/// A new favorite with a sensible default name, icon and color.
pub fn make_favorite(path: &Path) -> Favorite {
    let label = crate::fs::known::display_name_for(path).unwrap_or_else(|| util::file_name_of(path));
    let is_dir = path.is_dir();
    crate::fs::known::remember_path_kind(path, is_dir);
    let icon = if let Some(k) = crate::fs::known::kind_of(path) {
        match k {
            crate::fs::known::KnownKind::Desktop => "desktop",
            crate::fs::known::KnownKind::Downloads => "download",
            crate::fs::known::KnownKind::Documents => "description",
            crate::fs::known::KnownKind::Pictures => "photo",
            crate::fs::known::KnownKind::Music => "music",
            crate::fs::known::KnownKind::Videos => "movie",
            crate::fs::known::KnownKind::Home => "home",
        }
    } else if crate::archive::is_archive(path) {
        "archive"
    } else if is_dir {
        "folder"
    } else {
        "description"
    };
    let color = if is_dir { COLORS[4] } else { COLORS[0] };
    Favorite {
        path: path.to_path_buf(),
        label,
        icon: icon.to_string(),
        color,
    }
}

/// Customization dialog content (name, color, icon).
pub fn edit_ui(app: &mut App, ui: &mut Ui, idx: usize) -> bool {
    let p = app.pal;
    let Some(f) = app.s.favorites.get(idx).cloned() else { return false };
    let mut changed = false;
    let mut fav: Favorite = f;
    let color = Color32::from_rgb(fav.color[0], fav.color[1], fav.color[2]);
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
        ui.painter().rect_filled(r, widgets::ui_radius(16), color.gamma_multiply(0.18));
        icons::paint(ui.painter(), r.center(), icon_by_name(&fav.icon), 30.0, color);
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(t("Name")).color(p.on_surface_variant));
            let resp = ui.add(egui::TextEdit::singleline(&mut fav.label).desired_width(300.0));
            changed |= resp.changed();
        });
    });
    let g = widgets::wrapped(ui, &fav.path.to_string_lossy(), theme::body(11.5), p.on_surface_variant, 380.0, 2);
    let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
    ui.painter().galley(r.min, g, p.on_surface_variant);
    ui.add_space(10.0);
    widgets::section_title(ui, t("Color"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for c in COLORS {
            let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
            ui.painter().circle_filled(r.center(), 13.0, Color32::from_rgb(c[0], c[1], c[2]));
            if fav.color == *c {
                ui.painter().circle_stroke(r.center(), 13.5, Stroke::new(2.5, p.on_surface));
                icons::paint(ui.painter(), r.center(), icons::ICON_CHECK, 16.0, Color32::WHITE);
            }
            if resp.clicked() {
                fav.color = *c;
                changed = true;
            }
        }
    });
    ui.add_space(10.0);
    widgets::section_title(ui, t("Icon"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (name, icon) in ICONS {
            let (r, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
            let sel = fav.icon == *name;
            if sel {
                ui.painter().rect_filled(r, widgets::ui_radius(12), color.gamma_multiply(0.25));
                ui.painter().rect_stroke(r, widgets::ui_radius(12), Stroke::new(1.5, color), StrokeKind::Inside);
            } else if resp.hovered() {
                ui.painter().rect_filled(r, widgets::ui_radius(12), p.hover());
            }
            icons::paint(ui.painter(), r.center(), icons::filled(*icon), 22.0, if sel { color } else { p.on_surface_variant });
            if resp.clicked() {
                fav.icon = name.to_string();
                changed = true;
            }
        }
    });
    if changed {
        if let Some(slot) = app.s.favorites.get_mut(idx) {
            *slot = fav;
        }
        app.mark_settings_dirty();
    }
    true
}

pub fn add(app: &mut App, paths: Vec<PathBuf>) {
    let mut added = 0;
    for p in paths {
        if !app.s.favorites.iter().any(|f| util::paths_equal(&f.path, &p)) {
            let mut f = make_favorite(&p);
            // Each new favorite gets the next color of the palette.
            f.color = COLORS[(app.s.favorites.len() * 5) % COLORS.len()];
            app.s.favorites.push(f);
            added += 1;
        }
    }
    if added > 0 {
        app.s.fav_bar = true;
        app.mark_settings_dirty();
        app.toast(t("Added to favorites"));
    }
}
