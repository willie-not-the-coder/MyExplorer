//! Fonts: the system UI font (Segoe UI on Windows) is loaded synchronously
//! (one small file); large CJK / symbol fallbacks are read on a background
//! thread and added when ready, so startup stays instant.

use crate::ui::theme::FONT_SEMIBOLD;
use egui::{FontData, FontDefinitions, FontFamily, FontInsert, InsertFontFamily};
use std::sync::Arc;

fn read_first(cands: Vec<std::path::PathBuf>) -> Option<Vec<u8>> {
    cands.into_iter().find_map(|p| std::fs::read(p).ok())
}

/// Fallback fonts already loaded (re-added when the fonts are reinstalled).
static FALLBACKS: parking_lot::Mutex<Vec<(String, Vec<u8>, u32)>> = parking_lot::Mutex::new(Vec::new());

/// Reinstalls the selected typeface and text-rendering configuration.
pub fn reinstall(ctx: &egui::Context, family: crate::settings::FontFamilyChoice) {
    install_base(ctx, family);
    let list = FALLBACKS.lock().clone();
    add_fallbacks(ctx, list);
}

pub fn install(ctx: &egui::Context, family: crate::settings::FontFamilyChoice) {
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
    defs.families.insert(FontFamily::Proportional, prop);
    defs.families
        .insert(FontFamily::Name(FONT_SEMIBOLD.into()), semi);
    // Text rendering option (hinting target per font).
    for data in defs.font_data.values_mut() {
        crate::ui::textrender::tweak(&mut Arc::make_mut(data).tweak);
    }
    ctx.set_fonts(defs);
    egui_material_icons::initialize(ctx);
}

pub fn add_fallbacks(ctx: &egui::Context, list: Vec<(String, Vec<u8>, u32)>) {
    {
        let mut known = FALLBACKS.lock();
        for item in &list {
            if !known.iter().any(|k| k.0 == item.0) {
                known.push(item.clone());
            }
        }
    }
    for (name, bytes, index) in list {
        let mut data = FontData::from_owned(bytes);
        data.index = index;
        crate::ui::textrender::tweak(&mut data.tweak);
        ctx.add_font(FontInsert::new(
            &name,
            data,
            vec![
                InsertFontFamily {
                    family: FontFamily::Proportional,
                    priority: egui::FontPriority::Lowest,
                },
                InsertFontFamily {
                    family: FontFamily::Name(FONT_SEMIBOLD.into()),
                    priority: egui::FontPriority::Lowest,
                },
            ],
        ));
    }
}
