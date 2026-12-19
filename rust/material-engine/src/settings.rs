//! User settings, persisted as JSON in the SQLite `settings` table.

use crate::i18n::Lang;
use crate::model::{SortSpec, ViewMode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemePref {
    #[serde(alias = "System")]
    Default,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitMode {
    Off,
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FontFamilyChoice {
    /// Platform default (Segoe UI on Windows).
    #[default]
    System,
    SegoeUiVariable,
    Arial,
    Tahoma,
    Consolas,
}

impl FontFamilyChoice {
    pub const ALL: [Self; 5] = [
        Self::System,
        Self::SegoeUiVariable,
        Self::Arial,
        Self::Tahoma,
        Self::Consolas,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System (Segoe UI)",
            Self::SegoeUiVariable => "Segoe UI Variable",
            Self::Arial => "Arial",
            Self::Tahoma => "Tahoma",
            Self::Consolas => "Consolas",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CornerStyle {
    Default,
    Rounded,
    Square,
}

/// Window effects adapted from the uploaded `flutter_acrylic` Windows plugin.
/// `Colors` preserves MyExplorer's custom-color option, while `Solid` is the
/// plugin's native ACCENT_ENABLE_GRADIENT mode with its theme tint. Mica and
/// Tabbed remain excluded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowEffectMode {
    #[default]
    Disabled,
    Solid,
    Colors,
    Transparent,
    Aero,
    Acrylic,
}

/// Flutter Acrylic theme tints in sRGBA order; keep the light tint near white.
pub fn flutter_acrylic_tint(dark: bool) -> [u8; 4] {
    if dark { [34, 34, 34, 204] } else { [248, 248, 248, 34] }
}

impl WindowEffectMode {
    pub const ALL: [Self; 6] = [
        Self::Disabled,
        Self::Solid,
        Self::Colors,
        Self::Transparent,
        Self::Aero,
        Self::Acrylic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Disabled => "Disabled",
            Self::Solid => "Solid",
            Self::Colors => "Colors",
            Self::Transparent => "Transparent",
            Self::Aero => "Aero",
            Self::Acrylic => "Acrylic",
        }
    }

    /// The Flutter Acrylic Windows plugin applies Desktop Acrylic through DWM
    /// on newer Windows 11 builds and falls back to AccentPolicy on earlier
    /// Windows versions. Mica and Tabbed values are intentionally omitted.
    pub fn uses_modern_dwm_acrylic(self, windows_build: u32) -> bool {
        self == Self::Acrylic && windows_build >= 22_523
    }

    /// ACCENT_STATE values used by flutter_acrylic's Windows plugin. Acrylic
    /// falls back to Aero on builds predating Windows 10 version 1803.
    pub fn accent_policy_state(self, windows_build: u32) -> i32 {
        match self {
            Self::Disabled => 0,
            Self::Solid | Self::Colors => 1,
            Self::Transparent => 2,
            Self::Aero => 3,
            Self::Acrylic if windows_build >= 17_134 => 4,
            Self::Acrylic => 3,
        }
    }
}


/// Convert egui's premultiplied RGBA bytes back to unmultiplied sRGBA for
/// persistence and Win32 AccentPolicy's AABBGGRR color field.
pub fn unpremultiply_rgba(color: [u8; 4]) -> [u8; 4] {
    let [r, g, b, a] = color;
    if a == 0 {
        return [0, 0, 0, 0];
    }
    let unpremultiply = |channel: u8| -> u8 {
        (((channel as u32 * 255) + (a as u32 / 2)) / a as u32).min(255) as u8
    };
    [unpremultiply(r), unpremultiply(g), unpremultiply(b), a]
}

/// One appearance profile for either Dark mode or Light mode. `Colors` uses
/// the saved custom color; the other enabled modes use flutter_acrylic's
/// original per-theme tint recipe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowEffectSettings {
    pub mode: WindowEffectMode,
    /// sRGBA bytes (red, green, blue, alpha) for the custom Colors effect.
    /// Kept under the existing `solid_color` JSON key for settings compatibility.
    pub solid_color: [u8; 4],
}

impl Default for WindowEffectSettings {
    fn default() -> Self {
        Self {
            mode: WindowEffectMode::Disabled,
            solid_color: [34, 34, 34, 255],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartPage {
    Home,
    ThisPc,
}

/// Which engine performs copies and moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CopyEngine {
    /// MyExplorer's engine (pause, verify, retry, resume).
    Builtin,
    /// Windows (IFileOperation), like Explorer.
    Windows,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Accent {
    Automatic,
    System,
    Rgb(u8, u8, u8),
}

pub const ACCENTS: &[(u8, u8, u8)] = &[
    (0x0B, 0x57, 0xD0), // blue
    (0x00, 0x67, 0x7F), // teal
    (0x38, 0x6A, 0x20), // green
    (0x67, 0x50, 0xA4), // purple
    (0xB4, 0x25, 0x6E), // pink
    (0xA3, 0x40, 0x00), // orange
    (0x8B, 0x50, 0x00), // amber
    (0x5D, 0x5F, 0x71), // slate
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Columns {
    pub name: f32,
    pub modified: f32,
    pub kind: f32,
    pub size: f32,
    pub created: f32,
    pub location: f32,
    pub show_created: bool,
    pub show_kind: bool,
    pub show_size: bool,
    pub show_modified: bool,
}

impl Default for Columns {
    fn default() -> Self {
        Columns {
            name: 280.0,
            modified: 146.0,
            kind: 140.0,
            size: 100.0,
            created: 150.0,
            location: 280.0,
            show_created: false,
            show_kind: true,
            show_size: true,
            show_modified: true,
        }
    }
}

/// An entry of the favorites bar.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Favorite {
    pub path: PathBuf,
    pub label: String,
    pub icon: String,
    pub color: [u8; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemePref,
    pub accent: Accent,
    pub lang: Option<Lang>,
    pub ui_scale: f32,
    pub show_hidden: bool,
    pub show_extensions: bool,
    pub checkboxes: bool,
    pub compact: bool,
    pub nav_pane: bool,
    pub preview_pane: bool,
    pub details_pane: bool,
    pub single_click: bool,
    pub confirm_delete: bool,
    pub thumbnails: bool,
    pub system_icons: bool,
    /// Open known archive formats in the installed WinRAR application.
    /// The View option is shown only when system file icons are enabled.
    pub open_archives_with_winrar: bool,
    pub default_view: ViewMode,
    pub folder_views: HashMap<String, (ViewMode, SortSpec)>,
    pub index_roots: Vec<PathBuf>,
    pub nav_width: f32,
    pub pane_width: f32,
    pub columns: Columns,
    pub window_size: Option<[f32; 2]>,
    pub window_pos: Option<[f32; 2]>,
    pub maximized: bool,
    pub tabs: Vec<String>,
    pub active_tab: usize,
    /// Persisted two-pane layout; tab indices refer to `tabs`.
    pub split_mode: SplitMode,
    pub split_left_tab: Option<usize>,
    pub split_right_tab: Option<usize>,
    pub split_ratio: f32,
    /// Native and egui corner treatment.
    pub corner_style: CornerStyle,
    /// Independent Flutter-Acrylic-compatible profiles for each OS theme.
    pub dark_window_effect: WindowEffectSettings,
    pub light_window_effect: WindowEffectSettings,
    /// Versioned separately so Patch21's old Solid=custom-color choice can
    /// migrate to Colors without rewriting the Flutter plugin's Solid mode.
    pub window_effects_version: u8,
    pub restore_tabs: bool,
    pub favorites: Vec<Favorite>,
    pub fav_bar: bool,
    // --- Windows Explorer folder options ---
    pub start_page: StartPage,
    pub open_folders_new_window: bool,
    pub show_recent: bool,
    pub file_icon_on_thumbs: bool,
    pub full_path_in_title: bool,
    pub hide_empty_drives: bool,
    pub show_protected_os: bool,
    pub show_drive_letters: bool,
    pub show_tooltips: bool,
    pub preview_handlers: bool,
    pub show_status_bar: bool,
    /// Typing in the view selects the item (true) or types in the find bar.
    pub typing_selects: bool,
    pub expand_to_open_folder: bool,
    pub color_compressed: bool,
    pub search_use_index: bool,
    pub search_system_dirs: bool,
    /// Maximum memory of the index in MB (0 = unlimited).
    pub index_max_mb: u64,
    /// Deep search: also search inside file contents.
    pub search_content: bool,
    /// Deep search: every drive of the PC instead of the current folder.
    pub search_whole_pc: bool,
    /// Folder icons show previews of the pictures they contain.
    pub folder_previews: bool,
    /// Text rendering ("antialiasing"); System = Windows settings (ClearType).
    pub text_rendering: crate::ui::textrender::TextRendering,
    pub font_family: FontFamilyChoice,
    // --- Compression (right-click > Compress) ---
    pub compress_format: crate::compress::Format,
    /// 0 = store ... 5 = ultra.
    pub compress_level: u8,
    /// 0 = every core.
    pub compress_threads: usize,
    pub compress_solid: bool,
    pub compress_encrypt_names: bool,
    // --- Updates (GitHub releases) ---
    pub update_check: bool,
    pub update_prereleases: bool,
    /// Version the user chose to skip.
    pub update_skipped: String,
    pub update_last_check: i64,
    // --- Copy engine (TeraCopy-like) ---
    pub copy_engine: CopyEngine,
    pub copy_verify: bool,
    pub copy_skip_errors: bool,
    pub copy_queue: bool,
    pub copy_keep_dates: bool,
    pub copy_buffer_kb: u32,
    pub copy_resume: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: ThemePref::Default,
            accent: if cfg!(windows) {
                Accent::System
            } else {
                Accent::Rgb(ACCENTS[0].0, ACCENTS[0].1, ACCENTS[0].2)
            },
            lang: None,
            ui_scale: 0.9,
            show_hidden: false,
            show_extensions: true,
            checkboxes: false,
            compact: false,
            nav_pane: true,
            preview_pane: false,
            details_pane: false,
            single_click: false,
            confirm_delete: false,
            thumbnails: true,
            system_icons: false,
            open_archives_with_winrar: false,
            default_view: ViewMode::Details,
            folder_views: HashMap::new(),
            index_roots: dirs::home_dir().into_iter().collect(),
            nav_width: 248.0,
            pane_width: 320.0,
            columns: Columns::default(),
            window_size: None,
            window_pos: None,
            maximized: false,
            tabs: Vec::new(),
            active_tab: 0,
            split_mode: SplitMode::Off,
            split_left_tab: None,
            split_right_tab: None,
            split_ratio: 0.5,
            corner_style: CornerStyle::Rounded,
            dark_window_effect: WindowEffectSettings {
                mode: WindowEffectMode::Disabled,
                solid_color: [34, 34, 34, 255],
            },
            light_window_effect: WindowEffectSettings {
                mode: WindowEffectMode::Disabled,
                solid_color: [244, 246, 250, 255],
            },
            window_effects_version: 2,
            restore_tabs: true,
            favorites: Vec::new(),
            fav_bar: true,
            start_page: StartPage::Home,
            open_folders_new_window: false,
            show_recent: true,
            file_icon_on_thumbs: false,
            full_path_in_title: false,
            hide_empty_drives: false,
            show_protected_os: false,
            show_drive_letters: true,
            show_tooltips: true,
            preview_handlers: true,
            show_status_bar: true,
            typing_selects: true,
            expand_to_open_folder: false,
            color_compressed: false,
            search_use_index: true,
            search_system_dirs: false,
            index_max_mb: 0,
            text_rendering: crate::ui::textrender::TextRendering::System,
            font_family: FontFamilyChoice::System,
            compress_format: crate::compress::Format::ZipDeflate,
            compress_level: 3,
            compress_threads: 0,
            compress_solid: true,
            compress_encrypt_names: true,
            update_check: true,
            update_prereleases: true,
            update_skipped: String::new(),
            update_last_check: 0,
            search_content: false,
            search_whole_pc: false,
            folder_previews: true,
            copy_engine: CopyEngine::Builtin,
            copy_verify: false,
            copy_skip_errors: true,
            copy_queue: false,
            copy_keep_dates: true,
            copy_buffer_kb: 4096,
            copy_resume: true,
        }
    }
}

const KEY: &str = "settings.v1";

/// Convert the previous single MaterialMode into the closest matching
/// Flutter-Acrylic profile when loading an old settings row. Unknown legacy
/// fields are otherwise ignored by Serde; the old per-surface transparency
/// percentages are intentionally discarded.
fn migrate_legacy_material_settings(
    settings: &mut Settings,
    old_json: Option<&serde_json::Value>,
) -> bool {
    let Some(json) = old_json.and_then(serde_json::Value::as_object) else {
        return false;
    };
    if json.contains_key("dark_window_effect") || json.contains_key("light_window_effect") {
        return false;
    }
    let Some(old_mode) = json.get("material").and_then(serde_json::Value::as_str) else {
        return false;
    };
    let mode = match old_mode {
        "Glass" => WindowEffectMode::Aero,
        "Acrylic" => WindowEffectMode::Acrylic,
        "Color" => WindowEffectMode::Colors,
        "Solid" => WindowEffectMode::Disabled,
        _ => return false,
    };
    let accent_color = match settings.accent {
        Accent::Automatic => [64, 64, 64, 255],
        Accent::Rgb(r, g, b) => [r, g, b, 255],
        Accent::System => [11, 87, 208, 255],
    };
    settings.dark_window_effect.mode = mode;
    settings.light_window_effect.mode = mode;
    if mode == WindowEffectMode::Colors {
        settings.dark_window_effect.solid_color = accent_color;
        settings.light_window_effect.solid_color = accent_color;
    }
    true
}

/// Patch21 called the custom-color state `Solid`. Patch22 restores the
/// plugin's native `Solid` state and moves the old saved choice to `Colors`.
/// The version field prevents a Patch22 Solid selection being migrated again.
fn migrate_patch21_solid_to_colors(json: &mut serde_json::Value) -> bool {
    let Some(object) = json.as_object_mut() else { return false };
    let has_profiles = object.contains_key("dark_window_effect")
        || object.contains_key("light_window_effect");
    if !has_profiles {
        return false;
    }
    let version = object
        .get("window_effects_version")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(1);
    if version >= 2 {
        return false;
    }
    for key in ["dark_window_effect", "light_window_effect"] {
        if let Some(profile) = object.get_mut(key).and_then(serde_json::Value::as_object_mut) {
            if profile.get("mode").and_then(serde_json::Value::as_str) == Some("Solid") {
                profile.insert("mode".to_owned(), serde_json::Value::String("Colors".to_owned()));
            }
        }
    }
    object.insert("window_effects_version".to_owned(), serde_json::Value::from(2));
    true
}

impl Settings {
    /// Select the saved Acrylic profile matching the active app color scheme.
    pub fn window_effect(&self, dark: bool) -> WindowEffectSettings {
        if dark { self.dark_window_effect } else { self.light_window_effect }
    }

    pub fn load() -> Settings {
        let raw = crate::db::get_setting(KEY);
        let mut raw_json = raw.as_ref().and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
        let patch21_migrated = raw_json.as_mut().is_some_and(migrate_patch21_solid_to_colors);
        let mut settings = raw
            .and_then(|text| {
                let value = if patch21_migrated {
                    raw_json.as_ref().and_then(|json| serde_json::to_string(json).ok()).unwrap_or(text)
                } else {
                    text
                };
                serde_json::from_str(&value).ok()
            })
            .unwrap_or_default();
        let legacy_migrated = migrate_legacy_material_settings(&mut settings, raw_json.as_ref());
        if patch21_migrated || legacy_migrated {
            settings.window_effects_version = 2;
            settings.save();
            crate::startup::log(
                "appearance migration: restored Flutter Acrylic Solid and retained Patch21 custom colors as Colors",
            );
        }
        settings
    }

    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string(self) {
            crate::db::set_setting(KEY, s);
        }
    }

    pub fn folder_key(path: &std::path::Path) -> String {
        path.to_string_lossy().to_lowercase()
    }
}

/// Categories of the Options dialog (tabs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptCat {
    General,
    View,
    Navigation,
    Search,
    Copy,
    Appearance,
    Advanced,
}

impl OptCat {
    pub const ALL: [OptCat; 7] = [
        OptCat::General,
        OptCat::View,
        OptCat::Navigation,
        OptCat::Search,
        OptCat::Copy,
        OptCat::Appearance,
        OptCat::Advanced,
    ];
}

impl Settings {
    /// Resets the options of one category to their default values
    /// ("Restore defaults" of that tab). Window state, tabs, favorites,
    /// column widths and per-folder views are never touched.
    pub fn reset_category(&mut self, cat: OptCat) {
        let d = Settings::default();
        match cat {
            OptCat::General => {
                self.start_page = d.start_page;
                self.single_click = d.single_click;
                self.open_folders_new_window = d.open_folders_new_window;
                self.show_recent = d.show_recent;
                self.restore_tabs = d.restore_tabs;
                self.confirm_delete = d.confirm_delete;
            }
            OptCat::View => {
                self.show_hidden = d.show_hidden;
                self.show_protected_os = d.show_protected_os;
                self.show_extensions = d.show_extensions;
                self.checkboxes = d.checkboxes;
                self.compact = d.compact;
                self.thumbnails = d.thumbnails;
                self.file_icon_on_thumbs = d.file_icon_on_thumbs;
                self.system_icons = d.system_icons;
                self.open_archives_with_winrar = d.open_archives_with_winrar;
                self.full_path_in_title = d.full_path_in_title;
                self.show_drive_letters = d.show_drive_letters;
                self.hide_empty_drives = d.hide_empty_drives;
                self.show_tooltips = d.show_tooltips;
                self.preview_handlers = d.preview_handlers;
                self.show_status_bar = d.show_status_bar;
                self.color_compressed = d.color_compressed;
                self.typing_selects = d.typing_selects;
                self.default_view = d.default_view;
                self.folder_previews = d.folder_previews;
            }
            OptCat::Navigation => {
                self.nav_pane = d.nav_pane;
                self.fav_bar = d.fav_bar;
                self.expand_to_open_folder = d.expand_to_open_folder;
            }
            OptCat::Search => {
                self.search_use_index = d.search_use_index;
                self.search_system_dirs = d.search_system_dirs;
                self.index_roots = d.index_roots;
                self.index_max_mb = d.index_max_mb;
                self.search_content = d.search_content;
                self.search_whole_pc = d.search_whole_pc;
            }
            OptCat::Copy => {
                self.copy_engine = d.copy_engine;
                self.copy_verify = d.copy_verify;
                self.copy_skip_errors = d.copy_skip_errors;
                self.copy_queue = d.copy_queue;
                self.copy_keep_dates = d.copy_keep_dates;
                self.copy_buffer_kb = d.copy_buffer_kb;
                self.copy_resume = d.copy_resume;
            }
            OptCat::Appearance => {
                self.theme = d.theme;
                self.accent = d.accent;
                self.lang = d.lang;
                self.ui_scale = d.ui_scale;
                self.text_rendering = d.text_rendering;
                self.font_family = d.font_family;
                self.corner_style = d.corner_style;
                self.dark_window_effect = d.dark_window_effect;
                self.light_window_effect = d.light_window_effect;
            }
            OptCat::Advanced => {
                self.update_check = d.update_check;
                self.update_prereleases = d.update_prereleases;
                self.update_skipped = d.update_skipped;
            }
        }
    }

    pub fn copy_options(&self) -> crate::fs::ops::CopyOptions {
        crate::fs::ops::CopyOptions {
            verify: self.copy_verify,
            skip_errors: self.copy_skip_errors,
            queue: self.copy_queue,
            keep_dates: self.copy_keep_dates,
            buffer_kb: self.copy_buffer_kb,
            windows_engine: self.copy_engine == CopyEngine::Windows,
            persist: self.copy_resume,
        }
    }
}

#[cfg(test)]
mod window_effect_migration_tests {
    use super::*;

    #[test]
    fn solid_color_is_unpremultiplied_before_persistence() {
        assert_eq!(unpremultiply_rgba([42, 54, 66, 153]), [70, 90, 110, 153]);
        assert_eq!(unpremultiply_rgba([0, 0, 0, 0]), [0, 0, 0, 0]);
    }

    #[test]
    fn flutter_acrylic_tints_preserve_the_dark_default_and_whiten_light_mode() {
        assert_eq!(flutter_acrylic_tint(true), [34, 34, 34, 204]);
        assert_eq!(flutter_acrylic_tint(false), [248, 248, 248, 34]);
    }

    #[test]
    fn old_glass_and_acrylic_profiles_map_to_flutter_effects() {
        for (old, expected) in [
            ("Glass", WindowEffectMode::Aero),
            ("Acrylic", WindowEffectMode::Acrylic),
            ("Color", WindowEffectMode::Colors),
            ("Solid", WindowEffectMode::Disabled),
        ] {
            let old_json = serde_json::json!({"material": old});
            let mut settings = Settings::default();
            assert!(migrate_legacy_material_settings(&mut settings, Some(&old_json)));
            assert_eq!(settings.dark_window_effect.mode, expected);
            assert_eq!(settings.light_window_effect.mode, expected);
        }
    }

    #[test]
    fn existing_new_dark_and_light_profiles_are_never_overwritten() {
        let old_json = serde_json::json!({
            "material": "Acrylic",
            "dark_window_effect": {"mode": "Acrylic", "solid_color": [34, 34, 34, 255]},
            "light_window_effect": {"mode": "Disabled", "solid_color": [244, 246, 250, 255]}
        });
        let mut settings = Settings::default();
        settings.dark_window_effect.mode = WindowEffectMode::Acrylic;
        settings.light_window_effect.mode = WindowEffectMode::Disabled;
        assert!(!migrate_legacy_material_settings(&mut settings, Some(&old_json)));
        assert_eq!(settings.dark_window_effect.mode, WindowEffectMode::Acrylic);
        assert_eq!(settings.light_window_effect.mode, WindowEffectMode::Disabled);
    }

    #[test]
    fn patch21_solid_profiles_migrate_to_colors_once() {
        let mut json = serde_json::json!({
            "dark_window_effect": {"mode": "Solid", "solid_color": [12, 34, 56, 255]},
            "light_window_effect": {"mode": "Acrylic", "solid_color": [220, 220, 220, 40]}
        });
        assert!(migrate_patch21_solid_to_colors(&mut json));
        assert_eq!(json["dark_window_effect"]["mode"], "Colors");
        assert_eq!(json["light_window_effect"]["mode"], "Acrylic");
        assert_eq!(json["window_effects_version"], 2);
        assert!(!migrate_patch21_solid_to_colors(&mut json));
    }

    #[test]
    fn patch22_native_solid_selection_is_not_migrated() {
        let mut json = serde_json::json!({
            "window_effects_version": 2,
            "dark_window_effect": {"mode": "Solid", "solid_color": [34, 34, 34, 204]},
            "light_window_effect": {"mode": "Colors", "solid_color": [20, 30, 40, 255]}
        });
        assert!(!migrate_patch21_solid_to_colors(&mut json));
        assert_eq!(json["dark_window_effect"]["mode"], "Solid");
    }

    #[test]
    fn settings_choose_profile_for_active_theme() {
        let mut settings = Settings::default();
        settings.dark_window_effect.mode = WindowEffectMode::Acrylic;
        settings.light_window_effect.mode = WindowEffectMode::Aero;
        assert_eq!(settings.window_effect(true).mode, WindowEffectMode::Acrylic);
        assert_eq!(settings.window_effect(false).mode, WindowEffectMode::Aero);
    }

    #[test]
    fn flutter_acrylic_solid_and_colors_match_native_accent_state_one() {
        assert_eq!(WindowEffectMode::Disabled.accent_policy_state(26_100), 0);
        assert_eq!(WindowEffectMode::Solid.accent_policy_state(26_100), 1);
        assert_eq!(WindowEffectMode::Colors.accent_policy_state(26_100), 1);
        assert_eq!(WindowEffectMode::Transparent.accent_policy_state(26_100), 2);
        assert_eq!(WindowEffectMode::Aero.accent_policy_state(26_100), 3);
        assert_eq!(WindowEffectMode::Acrylic.accent_policy_state(22_000), 4);
        assert_eq!(WindowEffectMode::Acrylic.accent_policy_state(16_299), 3);
        assert!(WindowEffectMode::Acrylic.uses_modern_dwm_acrylic(22_523));
        assert!(!WindowEffectMode::Acrylic.uses_modern_dwm_acrylic(22_000));
        assert!(!WindowEffectMode::Aero.uses_modern_dwm_acrylic(26_100));
    }

    #[test]
    fn light_solid_effect_uses_a_near_white_tint() {
        let [r, g, b, alpha] = flutter_acrylic_tint(false);
        assert!(r >= 240 && g >= 240 && b >= 240);
        assert_eq!(alpha, 34);
    }
}
