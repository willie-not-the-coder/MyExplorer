//! Panel above search results: "Search deeper" (every sub-folder), the
//! "Search file contents too" switch, and for deep searches a progress bar,
//! statistics and the folders / files the threads are working on.

use crate::app::{App, Cmd};
use crate::i18n::t;
use crate::model::Location;
use crate::ui::{icons, theme, widgets};
use crate::util;
use egui::{pos2, vec2, Rect, Sense, Ui};

const MAX_CURRENT: usize = 4;

/// Height of the panel for the active tab (0 = no panel).
pub fn height(app: &App) -> f32 {
    let tb = app.tab();
    let Location::Search { mode, .. } = &tb.loc else { return 0.0 };
    if !mode.deep {
        return 48.0;
    }
    match &tb.search_progress {
        // Fixed height while running (no jitter as threads come and go).
        Some(p) if !p.finished => 48.0 + 16.0 + 22.0 + 22.0 * MAX_CURRENT as f32 + 16.0,
        _ => 48.0 + 24.0,
    }
}

/// "Search deeper" button + content switch (also used by the empty states).
/// Returns true if something was clicked.
/// Labeled switch; returns true when toggled.
fn switch_label(ui: &mut Ui, label: &str, value: &mut bool) -> bool {
    let resp = widgets::switch(ui, value);
    let r = ui.label(label).interact(Sense::click());
    if r.clicked() {
        *value = !*value;
    }
    resp.changed() || r.clicked()
}

/// Width taken by [`deep_controls`] (to right-align them).
pub fn deep_controls_width(ui: &Ui, show_deeper: bool) -> f32 {
    let p = widgets::pal();
    let w = |s: &str| widgets::elided(ui, s, theme::body(14.0), p.on_surface, 400.0, 1).size().x;
    2.0 * 52.0 + w(t("Search file contents too")) + w(t("Whole PC")) + 16.0 + if show_deeper { 200.0 } else { 0.0 }
}

/// "Search file contents too" and "Whole PC" switches, plus the "Search
/// deeper" button (also used by the empty states).
pub fn deep_controls(app: &mut App, ui: &mut Ui, query: &str, show_deeper: bool) {
    let mut content = app.s.search_content;
    let mut pc = app.s.search_whole_pc;
    let mut toggled = switch_label(ui, t("Search file contents too"), &mut content);
    ui.add_space(12.0);
    toggled |= switch_label(ui, t("Whole PC"), &mut pc);
    if toggled {
        app.s.search_content = content;
        app.s.search_whole_pc = pc;
        app.mark_settings_dirty();
    }
    let deep_now = matches!(&app.tab().loc, Location::Search { mode, .. } if mode.deep);
    if show_deeper {
        ui.add_space(8.0);
        if widgets::pill_button(ui, Some(icons::ICON_TRAVEL_EXPLORE), t("Search deeper"), false, true, widgets::Variant::Filled)
            .on_hover_text(t("Searches every sub-folder and file (without the index)"))
            .clicked()
        {
            app.cmds.push(Cmd::DeepSearch { query: query.to_string(), content, pc });
        }
    } else if toggled && deep_now {
        // Already a deep search: run it again with the new settings.
        app.cmds.push(Cmd::DeepSearch { query: query.to_string(), content, pc });
    }
}

pub fn show(app: &mut App, ui: &mut Ui, rect: Rect) {
    let p = app.pal;
    let (query, mode, root_title) = match &app.tab().loc {
        Location::Search { query, mode, root } => (query.clone(), *mode, if mode.pc { t("This PC").to_string() } else { root.title() }),
        _ => return,
    };
    let prog = app.tab().search_progress.clone();
    let loading = app.tab().loading;
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(14.0, 6.0))).layout(egui::Layout::top_down(egui::Align::Min)));
    let ui = &mut ui;

    // Row 1: title, content switch, deeper / stop.
    ui.horizontal(|ui| {
        ui.set_min_height(34.0);
        let icon = if mode.content { icons::ICON_MANAGE_SEARCH } else if mode.deep { icons::ICON_TRAVEL_EXPLORE } else { icons::ICON_SEARCH };
        ui.label(egui::RichText::new(icon.codepoint).font(icons::font(icon, 20.0)).color(p.primary));
        let title = if mode.deep {
            format!("{} « {} » · {}", t("Deep search for"), query, root_title)
        } else {
            format!("« {} » · {}", query, root_title)
        };
        let g = widgets::elided(ui, &title, theme::semibold(13.5), p.on_surface, (ui.available_width() - deep_controls_width(ui, !mode.deep) - 120.0).max(120.0), 1);
        let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
        ui.painter().galley(r.min, g, p.on_surface);
        // Controls aligned right: measure them first.
        let stop_w = if mode.deep && loading { 110.0 } else { 0.0 };
        let ctrl_w = deep_controls_width(ui, !mode.deep) + stop_w;
        ui.add_space((ui.available_width() - ctrl_w).max(8.0));
        deep_controls(app, ui, &query, !mode.deep);
        if mode.deep && loading {
            ui.add_space(8.0);
            if widgets::pill_button(ui, Some(icons::ICON_STOP), t("Stop"), false, true, widgets::Variant::Outlined).clicked() {
                app.cmds.push(Cmd::StopSearch);
            }
        }
    });

    if !mode.deep {
        return;
    }
    let Some(pr) = prog else {
        return;
    };
    // Row 2: progress bar.
    if !pr.finished {
        ui.add_space(6.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
        let frac = pr.fraction();
        widgets::progress_bar(ui, r, if pr.dirs_found <= 1 { None } else { Some(frac) }, p.primary, p.surface_highest);
        ui.add_space(4.0);
    }
    // Row 3: statistics.
    let mut parts = vec![
        format!("{} / {} {}", util::format_count(pr.dirs_done), util::format_count(pr.dirs_found), t("folders explored")),
        format!("{} {}", util::format_count(pr.files), t("files")),
    ];
    if pr.content {
        parts.push(format!(
            "{} {} · {} / {}",
            util::format_count(pr.files_read),
            t("files read"),
            util::format_size(pr.bytes_read),
            util::format_size(pr.bytes_queued)
        ));
    }
    parts.push(format!("{} {}", util::format_count(pr.matches), if pr.matches == 1 { t("result") } else { t("results") }));
    if !pr.finished {
        parts.push(format!("{} {}", pr.threads, t("threads")));
    }
    parts.push(format!("{:.1} s", pr.elapsed.as_secs_f32()));
    let prefix = if pr.finished {
        if pr.stopped { format!("{} · ", t("Search stopped")) } else { format!("{} · ", t("Search complete")) }
    } else {
        String::new()
    };
    let text = format!("{prefix}{}", parts.join(" · "));
    let g = widgets::elided(ui, &text, theme::body(12.0), p.on_surface_variant, ui.available_width(), 1);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    ui.painter().galley(pos2(r.min.x, r.center().y - g.size().y / 2.0), g, p.on_surface_variant);

    // Rows: what the threads are exploring / reading right now.
    if !pr.finished {
        for c in pr.current.iter().take(MAX_CURRENT) {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
            let is_dir = std::path::Path::new(c).is_dir();
            let icon = if is_dir { icons::ICON_FOLDER_OPEN } else { icons::ICON_DESCRIPTION };
            icons::paint(ui.painter(), pos2(r.min.x + 8.0, r.center().y), icon, 14.0, if is_dir { p.folder } else { p.on_surface_variant });
            let g = widgets::elided(ui, c, theme::body(11.5), p.on_surface_variant, r.width() - 24.0, 1);
            ui.painter().galley(pos2(r.min.x + 22.0, r.center().y - g.size().y / 2.0), g, p.on_surface_variant);
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
}
