//! Status bar: item counts, selection size, index state, view toggles.

use crate::app::{App, Cmd};
use crate::i18n::t;
use crate::model::{Location, ViewMode};
use crate::ui::icons;
use crate::ui::theme;
use crate::ui::widgets;
use crate::util;
use egui::{vec2, Ui};

pub const HEIGHT: f32 = 30.0;

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0, p.window_surface);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(16.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 14.0;
    let small = theme::body(12.0);
    let col = p.on_surface_variant;
    let tab = app.tab();
    let browsing = !matches!(tab.loc, Location::Home | Location::ThisPc);
    if browsing {
        let n = tab.view.len();
        let mut txt = format!("{} {}", util::format_count(n as u64), if n == 1 { t("item") } else { t("items") });
        if tab.loading && (tab.loc.is_search() || matches!(tab.loc, Location::Gallery)) {
            txt = format!("{txt} · {}", t("Searching..."));
        } else if tab.from_index {
            txt = format!("{txt} · {}", t("from index"));
        }
        ui.label(egui::RichText::new(txt).font(small.clone()).color(col));
        if tab.sel_count > 0 {
            let entries = tab.selected_entries();
            let files: Vec<_> = entries.iter().filter(|e| !e.is_dir).collect();
            let size: u64 = files.iter().map(|e| e.size).sum();
            let mut s = format!(
                "{} {}",
                util::format_count(tab.sel_count as u64),
                if tab.sel_count == 1 { t("item selected") } else { t("items selected") }
            );
            if !files.is_empty() {
                s = format!("{s}  {}", util::format_size(size));
            }
            ui.label(egui::RichText::new(s).font(small.clone()).color(col));
        }
    } else if matches!(tab.loc, Location::ThisPc) {
        let n = app.drives.len() + crate::fs::known::known_folders_cached().len();
        ui.label(egui::RichText::new(format!("{} {}", n, t("items"))).font(small.clone()).color(col));
    }

    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let mode = app.tab().mode;
        let r = widgets::icon_button_sized(ui, icons::ICON_GRID_VIEW, 26.0, 16.0, t("Large icons"), browsing, mode == ViewMode::LargeIcons);
        if r.clicked() {
            app.cmds.push(Cmd::SetView(ViewMode::LargeIcons));
        }
        let r = widgets::icon_button_sized(ui, icons::ICON_VIEW_HEADLINE, 26.0, 16.0, t("Details"), browsing, mode == ViewMode::Details);
        if r.clicked() {
            app.cmds.push(Cmd::SetView(ViewMode::Details));
        }
        ui.add_space(12.0);
        let st = crate::index::status();
        if st.total > 0 && st.crawling.is_none() {
            ui.label(
                egui::RichText::new(format!("{} · {} {}", t("Index ready"), util::format_count(st.total as u64), t("files indexed")))
                    .font(theme::body(11.0))
                    .color(col.gamma_multiply(0.8)),
            );
        }
    });
}
