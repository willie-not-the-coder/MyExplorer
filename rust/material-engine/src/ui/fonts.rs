//! Fonts: the selected system/UI font is loaded synchronously; fallback fonts
//! are read in the background and merged into FontDefinitions when ready.

use crate::ui::theme::FONT_SEMIBOLD;
use egui::epaint::text::{FontInsert, FontPriority};
use egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

fn read_first(cands: Vec<std::path::PathBuf>) -> Option<Vec<u8>> {
    cands.into_iter().find_map(|p| std::fs::read(p).ok())
}

fn insert_font(definitions: &mut FontDefinitions, font: FontInsert) {
    for family in font.families {
        let fonts = definitions.families.entry(family.family).or_default();
        match family.priority {
            FontPriority::Highest => fonts.insert(0, font.name.clone()),
            FontPriority::Lowest => fonts.push(font.name.clone()),
        }
    }
    definitions.font_data.insert(font.name, Arc::new(font.data));
}

/// Fallback fonts are retained so a font-family change can rebuild all faces.
static FALLBACKS: parking_lot::Mutex<Vec<(String, Vec<u8>, u32)>> = parking_lot::Mutex::new(Vec::new());
static SELECTED_FAMILY: parking_lot::Mutex<crate::settings::FontFamilyChoice> =
    parking_lot::Mutex::new(crate::settings::FontFamilyChoice::System);

/// Reinstalls the selected typeface and text-rendering configuration.
pub fn reinstall(ctx: &egui::Context, family: crate::settings::FontFamilyChoice) {
    *SELECTED_FAMILY.lock() = family;
    install_base(ctx, family);
}

pub fn install(ctx: &egui::Context, family: crate::settings::FontFamilyChoice) {
    *SELECTED_FAMILY.lock() = family;
    install_base(ctx, family);
    std::thread::Builder::new()
        .name("fonts".into())
        .spawn(|| {
            let mut list = Vec::new();
            for (i, (path, index)) in crate::platform::fallback_font_candidates().into_iter().enumerate() {
                if let Ok(bytes) = std::fs::read(&path) {
                    list.push((format!("fallback-{i}"), bytes, index));
                }
            }
            if !list.is_empty() {
                crate::events::emit(crate::events::AppEvent::Fonts(list));
            }
        })
        .ok();
}

fn install_base(ctx: &egui::Context, family: crate::settings::FontFamilyChoice) {
    let mut defs = FontDefinitions::default();
    let mut prop = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if let Some(bytes) = read_first(crate::platform::ui_font_candidates(family)) {
        defs.font_data.insert("ui".into(), Arc::new(FontData::from_owned(bytes)));
        prop.insert(0, "ui".into());
    }

    let mut semi = prop.clone();
    if let Some(bytes) = read_first(crate::platform::semibold_font_candidates(family)) {
        defs.font_data
            .insert("ui-semibold".into(), Arc::new(FontData::from_owned(bytes)));
        semi.insert(0, "ui-semibold".into());
    }

    // Keep every custom font in this replacement set; Context::add_font may
    // deduplicate against the active set even when set_fonts is replacing it.
    for (name, bytes, index) in FALLBACKS.lock().iter() {
        let mut data = FontData::from_owned(bytes.clone());
        data.index = *index;
        defs.font_data.insert(name.clone(), Arc::new(data));
        if !prop.iter().any(|existing| existing == name) {
            prop.push(name.clone());
        }
        if !semi.iter().any(|existing| existing == name) {
            semi.push(name.clone());
        }
    }

    defs.families.insert(FontFamily::Proportional, prop);
    defs.families.insert(FontFamily::Name(FONT_SEMIBOLD.into()), semi);
    insert_font(&mut defs, egui_material_icons::font_insert());
    insert_font(&mut defs, egui_material_icons::font_insert_outlined());
    for data in defs.font_data.values_mut() {
        crate::ui::textrender::tweak(&mut Arc::make_mut(data).tweak);
    }
    ctx.set_fonts(defs);
}

/// Merge newly loaded fallback faces and reinstall without losing the user's
/// selected UI typeface. This replaces the newer FontInsert API, unavailable
/// in the project's pinned egui 0.36.2 dependency.
pub fn add_fallbacks(ctx: &egui::Context, list: Vec<(String, Vec<u8>, u32)>) {
    {
        let mut known = FALLBACKS.lock();
        for item in list {
            if let Some(existing) = known.iter_mut().find(|known| known.0 == item.0) {
                *existing = item;
            } else {
                known.push(item);
            }
        }
    }
    let family = *SELECTED_FAMILY.lock();
    install_base(ctx, family);
}

#[cfg(test)]
mod tests {
    use super::insert_font;
    use egui::{FontDefinitions, FontFamily};

    #[test]
    fn material_icon_families_are_present_in_reinstalled_definitions() {
        let mut definitions = FontDefinitions::default();
        insert_font(&mut definitions, egui_material_icons::font_insert());
        insert_font(&mut definitions, egui_material_icons::font_insert_outlined());

        let filled = FontFamily::Name(egui_material_icons::FONT_FAMILY.into());
        let outlined = FontFamily::Name(egui_material_icons::FONT_FAMILY_OUTLINED.into());
        assert!(definitions
            .families
            .get(&filled)
            .is_some_and(|fonts| fonts.iter().any(|name| name == egui_material_icons::FONT_FAMILY)));
        assert!(definitions.families.get(&outlined).is_some_and(|fonts| {
            fonts
                .iter()
                .any(|name| name == egui_material_icons::FONT_FAMILY_OUTLINED)
        }));
        assert!(definitions
            .font_data
            .contains_key(egui_material_icons::FONT_FAMILY_OUTLINED));
    }
}
