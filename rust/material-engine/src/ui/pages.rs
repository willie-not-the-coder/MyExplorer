//! Special pages: Home (Quick access + Recent) and This PC (folders + drives).

use crate::app::{App, Cmd, DragPayload};
use crate::i18n::t;
use crate::model::{DriveKind, FileEntry, Location};
use crate::ui::icons;
use crate::ui::theme;
use crate::ui::widgets;
use crate::util;
use egui::{pos2, vec2, Align2, Id, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui};
use std::path::PathBuf;

fn section_header(ui: &mut Ui, text: &str, open: &mut bool) {
    let p = widgets::pal();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r.shrink2(vec2(0.0, 2.0)), widgets::ui_radius(8), p.hover());
    }
    icons::paint(
        ui.painter(),
        pos2(r.min.x + 14.0, r.center().y),
        if *open { icons::ICON_KEYBOARD_ARROW_DOWN } else { icons::ICON_CHEVRON_RIGHT },
        18.0,
        p.on_surface_variant,
    );
    ui.painter().text(pos2(r.min.x + 30.0, r.center().y), Align2::LEFT_CENTER, text, theme::semibold(14.5), p.on_surface);
    if resp.clicked() {
        *open = !*open;
    }
}

fn folder_card(app: &mut App, ui: &mut Ui, rect: Rect, path: &PathBuf, subtitle: &str, pinned: bool) {
    let p = app.pal;
    let id = Id::new(("card", path));
    let resp = ui.interact(rect, id, Sense::click());
    let drag = egui::DragAndDrop::has_payload_of_type::<DragPayload>(ui.ctx()) || app.drag_candidate.is_some();
    let drop = drag && resp.contains_pointer();
    if drop {
        app.drop_hover_target = Some(path.clone());
    }
    let painter = ui.painter();
    painter.rect_filled(rect, widgets::ui_radius(14), if drop { p.primary_container } else { p.surface_low });
    if resp.hovered() && !drop {
        painter.rect_filled(rect, widgets::ui_radius(14), p.hover());
    }
    painter.rect_stroke(rect, widgets::ui_radius(14), Stroke::new(1.0, p.outline_variant.gamma_multiply(0.6)), StrokeKind::Inside);
    let (icon, color) = match crate::fs::known::kind_of(path) {
        Some(k) => (icons::known_icon(k), icons::known_color(k, &p)),
        None => (icons::filled(icons::ICON_FOLDER), p.folder),
    };
    let ic = pos2(rect.min.x + 34.0, rect.center().y);
    painter.circle_filled(ic, 22.0, color.gamma_multiply(0.16));
    icons::paint(painter, ic, icon, 24.0, color);
    let name = crate::fs::known::display_name_for(path).unwrap_or_else(|| util::file_name_of(path));
    let tw = rect.width() - 80.0;
    let g = widgets::elided(ui, &name, theme::semibold(13.5), p.on_surface, tw, 1);
    ui.painter().galley(pos2(rect.min.x + 66.0, rect.center().y - 17.0), g, p.on_surface);
    let g = widgets::elided(ui, subtitle, theme::body(11.5), p.on_surface_variant, tw - 16.0, 1);
    ui.painter().galley(pos2(rect.min.x + 66.0, rect.center().y + 3.0), g, p.on_surface_variant);
    if pinned {
        icons::paint(ui.painter(), pos2(rect.max.x - 18.0, rect.min.y + 18.0), icons::outlined(icons::ICON_PUSH_PIN), 14.0, p.on_surface_variant);
    }
    if resp.clicked() {
        app.cmds.push(Cmd::Navigate(Location::Folder(path.clone())));
    }
    if resp.middle_clicked() {
        app.cmds.push(Cmd::OpenInNewTab(path.clone()));
    }
    if let Some(payload) = resp.dnd_release_payload::<DragPayload>() {
        app.drag_out_pending = None;
        let copy = crate::ui::content::should_copy_on_drop(
            &payload.paths,
            path,
            ui.input(|i| i.modifiers),
        );
        app.cmds.push(Cmd::Drop {
            paths: payload.paths.clone(),
            dest: path.clone(),
            copy,
        });
    }
    let path = path.clone();
    resp.context_menu(|ui| {
        widgets::menu_frame(ui, 240.0);
        if widgets::menu_item(ui, Some(icons::ICON_OPEN_IN_NEW), t("Open"), None, true).clicked() {
            app.cmds.push(Cmd::Navigate(Location::Folder(path.clone())));
        }
        if widgets::menu_item(ui, Some(icons::ICON_TAB), t("Open in new tab"), None, true).clicked() {
            app.cmds.push(Cmd::OpenInNewTab(path.clone()));
        }
        if widgets::menu_item(ui, Some(icons::ICON_WEB_ASSET), t("Open in new window"), None, true).clicked() {
            app.cmds.push(Cmd::NewWindow(Some(path.clone())));
        }
        widgets::menu_separator(ui);
        if pinned {
            if widgets::menu_item(ui, Some(icons::ICON_PUSH_PIN), t("Unpin from Quick access"), None, true).clicked() {
                app.cmds.push(Cmd::Unpin(path.clone()));
            }
        } else if widgets::menu_item(ui, Some(icons::ICON_PUSH_PIN), t("Pin to Quick access"), None, true).clicked() {
            app.cmds.push(Cmd::Pin(path.clone()));
        }
        widgets::menu_separator(ui);
        if widgets::menu_item(ui, Some(icons::ICON_INFO), t("Properties"), None, true).clicked() {
            app.cmds.push(Cmd::Properties(vec![path.clone()]));
        }
    });
}

fn card_grid(ui: &mut Ui, count: usize, min_w: f32, h: f32, mut f: impl FnMut(&mut Ui, usize, Rect)) {
    if count == 0 {
        return;
    }
    let w = ui.available_width();
    let gap = 10.0;
    let cols = (((w + gap) / (min_w + gap)).floor() as usize).max(1);
    let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    let rows = count.div_ceil(cols);
    let (area, _) = ui.allocate_exact_size(vec2(w, rows as f32 * (h + gap)), Sense::hover());
    for i in 0..count {
        let (r, c) = (i / cols, i % cols);
        let rect = Rect::from_min_size(area.min + vec2(c as f32 * (cw + gap), r as f32 * (h + gap)), vec2(cw, h));
        f(ui, i, rect);
    }
}

pub fn home(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    ScrollArea::vertical().id_salt("home").auto_shrink(false).show(ui, |ui| {
        ui.add_space(8.0);
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect().shrink2(vec2(20.0, 0.0))).layout(egui::Layout::top_down(egui::Align::Min)));
        let ui = &mut c;
        let id_qa = Id::new("home-qa-open");
        let mut open_qa = ui.data_mut(|d| *d.get_temp_mut_or(id_qa, true));
        section_header(ui, t("Quick access"), &mut open_qa);
        ui.data_mut(|d| d.insert_temp(id_qa, open_qa));
        if open_qa {
            ui.add_space(4.0);
            let pins = app.pins.clone();
            if pins.is_empty() {
                ui.label(egui::RichText::new(t("Folders you pin will show up here.")).color(p.on_surface_variant));
            }
            card_grid(ui, pins.len(), 230.0, 64.0, |ui, i, rect| {
                let path = &pins[i];
                let sub = path.parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                let sub = if crate::fs::known::kind_of(path).is_some() { t("Pinned").to_string() } else { sub };
                folder_card(app, ui, rect, path, &sub, true);
            });
            ui.add_space(14.0);
        }

        // Folder option "Show recently used files".
        if app.s.show_recent {
            let id_rec = Id::new("home-recent-open");
            let mut open_rec = ui.data_mut(|d| *d.get_temp_mut_or(id_rec, true));
            section_header(ui, t("Recent"), &mut open_rec);
            ui.data_mut(|d| d.insert_temp(id_rec, open_rec));
            if open_rec {
                ui.add_space(4.0);
                let recent: Vec<(String, i64)> = app.recent.iter().map(|r| (r.path.clone(), r.ts)).collect();
                if recent.is_empty() {
                    ui.label(egui::RichText::new(t("Files you've opened recently will show up here.")).color(p.on_surface_variant));
                }
                // Header row
                if !recent.is_empty() {
                    let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                    let w = hr.width();
                    ui.painter().text(pos2(hr.min.x + 44.0, hr.center().y), Align2::LEFT_CENTER, t("Name"), theme::body(12.5), p.on_surface_variant);
                    ui.painter().text(pos2(hr.min.x + w * 0.45, hr.center().y), Align2::LEFT_CENTER, t("Date modified"), theme::body(12.5), p.on_surface_variant);
                    ui.painter().text(pos2(hr.min.x + w * 0.65, hr.center().y), Align2::LEFT_CENTER, t("Location"), theme::body(12.5), p.on_surface_variant);
                    ui.painter().hline(hr.x_range(), hr.max.y, Stroke::new(1.0, p.outline_variant.gamma_multiply(0.6)));
                }
                for (path_s, ts) in recent {
                    let path = PathBuf::from(&path_s);
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(r, widgets::ui_radius(8), p.hover());
                    }
                    let entry = FileEntry {
                        name: util::file_name_of(&path).into_boxed_str(),
                        ext: util::ext_of(&path_s).into_boxed_str(),
                        path: path.clone(),
                        is_dir: false,
                        size: 0,
                        modified: ts,
                        created: ts,
                        attrs: 0,
                        extra: None,
                    };
                    let ir = Rect::from_center_size(pos2(r.min.x + 22.0, r.center().y), vec2(20.0, 20.0));
                    icons::paint_entry_icon(ui.painter(), ir, &entry, &p, 1.0);
                    let w = r.width();
                    let g = widgets::elided(ui, &entry.name, theme::body(13.0), p.on_surface, w * 0.45 - 54.0, 1);
                    ui.painter().galley(pos2(r.min.x + 44.0, r.center().y - g.size().y / 2.0), g, p.on_surface);
                    ui.painter().text(pos2(r.min.x + w * 0.45, r.center().y), Align2::LEFT_CENTER, util::format_date(ts), theme::body(12.5), p.on_surface_variant);
                    let loc = path.parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                    let g = widgets::elided(ui, &loc, theme::body(12.5), p.on_surface_variant, w * 0.35 - 10.0, 1);
                    ui.painter().galley(pos2(r.min.x + w * 0.65, r.center().y - g.size().y / 2.0), g, p.on_surface_variant);
                    if resp.double_clicked() {
                        app.cmds.push(Cmd::OpenPath(path.clone()));
                    }
                    resp.context_menu(|ui| {
                        widgets::menu_frame(ui, 240.0);
                        if widgets::menu_item(ui, Some(icons::ICON_OPEN_IN_NEW), t("Open"), None, true).clicked() {
                            app.cmds.push(Cmd::OpenPath(path.clone()));
                        }
                        if widgets::menu_item(ui, Some(icons::ICON_FOLDER_OPEN), t("Open file location"), None, true).clicked() {
                            app.cmds.push(Cmd::OpenLocation(path.clone()));
                        }
                        widgets::menu_separator(ui);
                        if widgets::menu_item(ui, Some(icons::ICON_HISTORY), t("Remove from Recent"), None, true).clicked() {
                            app.cmds.push(Cmd::RemoveRecent(path_s.clone()));
                        }
                        if widgets::menu_item(ui, Some(icons::ICON_DELETE_SWEEP), t("Clear recent files"), None, true).clicked() {
                            app.cmds.push(Cmd::ClearRecent);
                        }
                    });
                }
            }
        }
        ui.add_space(20.0);
    });
}

pub fn this_pc(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    ScrollArea::vertical().id_salt("thispc").auto_shrink(false).show(ui, |ui| {
        ui.add_space(8.0);
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect().shrink2(vec2(20.0, 0.0))).layout(egui::Layout::top_down(egui::Align::Min)));
        let ui = &mut c;
        let id_f = Id::new("pc-folders-open");
        let mut open_f = ui.data_mut(|d| *d.get_temp_mut_or(id_f, true));
        section_header(ui, t("Folders"), &mut open_f);
        ui.data_mut(|d| d.insert_temp(id_f, open_f));
        if open_f {
            ui.add_space(4.0);
            let known: Vec<PathBuf> = crate::fs::known::known_folders_cached().iter().map(|k| k.path.clone()).collect();
            card_grid(ui, known.len(), 230.0, 64.0, |ui, i, rect| {
                let pinned = app.pins.iter().any(|x| util::paths_equal(x, &known[i]));
                folder_card(app, ui, rect, &known[i], t("System Folder"), pinned);
            });
            ui.add_space(14.0);
        }
        let portable_devices = app.portable_devices.clone();
        if !portable_devices.is_empty() {
            let id_p = Id::new("pc-portable-devices-open");
            let mut open_p = ui.data_mut(|d| *d.get_temp_mut_or(id_p, true));
            section_header(ui, t("Portable devices"), &mut open_p);
            ui.data_mut(|d| d.insert_temp(id_p, open_p));
            if open_p {
                ui.add_space(4.0);
                card_grid(ui, portable_devices.len(), 300.0, 78.0, |ui, i, rect| {
                    let device = &portable_devices[i];
                    let resp = ui.interact(
                        rect,
                        Id::new(("portable-device", &device.parsing_name)),
                        Sense::click(),
                    );
                    let fill = if resp.hovered() {
                        p.hover()
                    } else {
                        p.surface_low
                    };
                    ui.painter().rect_filled(rect, widgets::ui_radius(14), fill);
                    ui.painter().rect_stroke(
                        rect,
                        widgets::ui_radius(14),
                        Stroke::new(1.0, p.outline_variant.gamma_multiply(0.6)),
                        StrokeKind::Inside,
                    );
                    let icon_center = pos2(rect.min.x + 36.0, rect.center().y);
                    ui.painter()
                        .circle_filled(icon_center, 24.0, p.primary.gamma_multiply(0.12));
                    icons::paint(ui.painter(), icon_center, icons::ICON_USB, 26.0, p.primary);
                    let x = rect.min.x + 72.0;
                    let width = rect.width() - 86.0;
                    let name = widgets::elided(
                        ui,
                        &device.name,
                        theme::semibold(13.5),
                        p.on_surface,
                        width,
                        1,
                    );
                    ui.painter().galley(pos2(x, rect.min.y + 24.0), name, p.on_surface);
                    let subtitle = widgets::elided(
                        ui,
                        t("Portable device"),
                        theme::body(11.5),
                        p.on_surface_variant,
                        width,
                        1,
                    );
                    ui.painter()
                        .galley(pos2(x, rect.min.y + 49.0), subtitle, p.on_surface_variant);
                    if resp.clicked() {
                        app.cmds.push(Cmd::OpenPortableDevice(device.clone()));
                    }
                    resp.context_menu(|ui| {
                        widgets::menu_frame(ui, 240.0);
                        if widgets::menu_item(
                            ui,
                            Some(icons::ICON_FOLDER_OPEN),
                            t("Open in Windows Explorer"),
                            None,
                            true,
                        )
                        .clicked()
                        {
                            app.cmds.push(Cmd::OpenPortableDevice(device.clone()));
                        }
                    });
                });
                ui.add_space(14.0);
            }
        }
        let id_d = Id::new("pc-drives-open");
        let mut open_d = ui.data_mut(|d| *d.get_temp_mut_or(id_d, true));
        section_header(ui, t("Devices and drives"), &mut open_d);
        ui.data_mut(|d| d.insert_temp(id_d, open_d));
        if open_d {
            ui.add_space(4.0);
            let drives = app.visible_drives();
            card_grid(ui, drives.len(), 300.0, 78.0, |ui, i, rect| {
                let d = &drives[i];
                let resp = ui.interact(rect, Id::new(("drive", &d.path)), Sense::click());
                if resp.contains_pointer()
                    && (egui::DragAndDrop::has_payload_of_type::<DragPayload>(ui.ctx()) || app.drag_candidate.is_some())
                {
                    app.drop_hover_target = Some(d.path.clone());
                }
                let painter = ui.painter();
                painter.rect_filled(rect, widgets::ui_radius(14), p.surface_low);
                if resp.hovered() {
                    painter.rect_filled(rect, widgets::ui_radius(14), p.hover());
                }
                painter.rect_stroke(rect, widgets::ui_radius(14), Stroke::new(1.0, p.outline_variant.gamma_multiply(0.6)), StrokeKind::Inside);
                let ic = pos2(rect.min.x + 36.0, rect.center().y);
                painter.circle_filled(ic, 24.0, p.primary.gamma_multiply(0.12));
                icons::paint(painter, ic, icons::drive_icon(d.kind), 26.0, p.primary);
                let x = rect.min.x + 72.0;
                let tw = rect.max.x - x - 14.0;
                let g = widgets::elided(ui, &d.display_name(), theme::semibold(13.5), p.on_surface, tw, 1);
                ui.painter().galley(pos2(x, rect.min.y + 12.0), g, p.on_surface);
                if d.total > 0 {
                    let used = 1.0 - d.free as f32 / d.total as f32;
                    let bar = Rect::from_min_size(pos2(x, rect.center().y + 2.0), vec2(tw, 6.0));
                    let col = if used > 0.9 { p.error } else { p.primary };
                    widgets::progress_bar(ui, bar, Some(used), col, p.surface_highest);
                    let txt = format!("{} {} {}", util::format_size(d.free), t("free of"), util::format_size(d.total));
                    ui.painter().text(pos2(x, rect.max.y - 14.0), Align2::LEFT_CENTER, txt, theme::body(11.5), p.on_surface_variant);
                } else if d.kind == DriveKind::CdRom {
                    ui.painter().text(pos2(x, rect.center().y + 8.0), Align2::LEFT_CENTER, &d.fs, theme::body(11.5), p.on_surface_variant);
                }
                if resp.clicked() || resp.double_clicked() {
                    app.cmds.push(Cmd::Navigate(Location::Folder(d.path.clone())));
                }
                if let Some(payload) = resp.dnd_release_payload::<DragPayload>() {
                    app.drag_out_pending = None;
                    let copy = crate::ui::content::should_copy_on_drop(
                        &payload.paths,
                        &d.path,
                        ui.input(|i| i.modifiers),
                    );
                    app.cmds.push(Cmd::Drop {
                        paths: payload.paths.clone(),
                        dest: d.path.clone(),
                        copy,
                    });
                }
                let path = d.path.clone();
                resp.context_menu(|ui| {
                    widgets::menu_frame(ui, 220.0);
                    if widgets::menu_item(ui, Some(icons::ICON_OPEN_IN_NEW), t("Open"), None, true).clicked() {
                        app.cmds.push(Cmd::Navigate(Location::Folder(path.clone())));
                    }
                    if widgets::menu_item(ui, Some(icons::ICON_TAB), t("Open in new tab"), None, true).clicked() {
                        app.cmds.push(Cmd::OpenInNewTab(path.clone()));
                    }
                    if widgets::menu_item(ui, Some(icons::ICON_TERMINAL), t("Open in Terminal"), None, true).clicked() {
                        app.cmds.push(Cmd::OpenTerminal(path.clone()));
                    }
                    widgets::menu_separator(ui);
                    if widgets::menu_item(ui, Some(icons::ICON_INFO), t("Properties"), None, true).clicked() {
                        app.cmds.push(Cmd::Properties(vec![path.clone()]));
                    }
                });
            });
        }
        ui.add_space(20.0);
    });
}
