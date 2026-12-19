//! Modal dialogs (Material 3), file operation progress cards, snackbars and
//! the drag & drop ghost.

use crate::app::{App, Cmd, Dialog, DragPayload};
use crate::events::ConflictChoice;
use crate::i18n::t;
use crate::ui::icons;
use crate::ui::theme;
use crate::ui::widgets;
use crate::util;
use egui::{pos2, vec2, Align2, Color32, Frame, Id, Margin, Modal, Rect, Sense, Stroke, StrokeKind, Ui};
use std::path::PathBuf;

fn dialog_frame(p: &theme::Palette) -> Frame {
    Frame::new()
        .fill(theme::popup_surface(p))
        .corner_radius(widgets::ui_radius(28))
        .inner_margin(Margin::same(24))
        .shadow(egui::Shadow {
            offset: [0, 12],
            blur: 40,
            spread: 0,
            color: p.shadow,
        })
}

fn title(ui: &mut Ui, icon: Option<icons::Icon>, text: &str) {
    let p = widgets::pal();
    ui.horizontal(|ui| {
        if let Some(i) = icon {
            ui.label(egui::RichText::new(i.codepoint).font(icons::font(i, 24.0)).color(p.primary));
        }
        ui.label(egui::RichText::new(text).font(theme::semibold(20.0)).color(p.on_surface));
    });
    ui.add_space(12.0);
}

fn buttons_right(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    ui.add_space(16.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        f(ui);
    });
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    conflict(app, ctx);
    let Some(dialog) = app.dialog.take() else {
        return;
    };
    let p = app.pal;
    let viewport = ctx.input(|i| i.viewport().inner_rect).unwrap_or_else(|| ctx.content_rect());
    let dialog_width = (viewport.width() * (2.0 / 3.0)).clamp(460.0, 1100.0).min((viewport.width() - 32.0).max(360.0));
    let dialog_height = (viewport.height() * (2.0 / 3.0)).clamp(360.0, 860.0).min((viewport.height() - 32.0).max(300.0));
    let mut keep = true;
    let mut next: Option<Dialog> = None;
    let resp = Modal::new(Id::new("modal-dialog"))
        .frame(dialog_frame(&p))
        .backdrop_color(p.scrim)
        .show(ctx, |ui| match &dialog {
            Dialog::ConfirmDelete { paths, permanent } => {
                ui.set_width(420.0);
                title(ui, Some(icons::ICON_DELETE_FOREVER), if *permanent { t("Delete permanently") } else { t("Delete") });
                let q = if paths.len() == 1 {
                    t("Are you sure you want to permanently delete this item?")
                } else {
                    t("Are you sure you want to permanently delete these items?")
                };
                ui.label(egui::RichText::new(q).color(p.on_surface_variant));
                ui.add_space(8.0);
                let what = if paths.len() == 1 {
                    util::file_name_of(&paths[0])
                } else {
                    format!("{} {}", paths.len(), t("items"))
                };
                ui.label(egui::RichText::new(what).font(theme::semibold(14.0)).color(p.on_surface));
                buttons_right(ui, |ui| {
                    if widgets::filled_button(ui, t("Yes")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        app.cmds.push(Cmd::DoDelete {
                            paths: paths.clone(),
                            permanent: *permanent,
                        });
                        keep = false;
                    }
                    if widgets::outlined_button(ui, t("No")).clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::ConfirmPurge { all } => {
                ui.set_width(420.0);
                title(ui, Some(icons::ICON_DELETE_FOREVER), if *all { t("Empty Recycle Bin") } else { t("Delete permanently") });
                let q = if *all {
                    t("Are you sure you want to permanently delete all items in the Recycle Bin?")
                } else {
                    t("Are you sure you want to permanently delete these items?")
                };
                ui.label(egui::RichText::new(q).color(p.on_surface_variant));
                buttons_right(ui, |ui| {
                    if widgets::filled_button(ui, t("Yes")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        app.cmds.push(Cmd::DoPurge { all: *all });
                        keep = false;
                    }
                    if widgets::outlined_button(ui, t("No")).clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::Error { title: tt, message } => {
                ui.set_width(440.0);
                title(ui, Some(icons::ICON_ERROR), tt);
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(message).color(p.on_surface_variant)).wrap());
                });
                buttons_right(ui, |ui| {
                    if widgets::filled_button(ui, t("OK")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        keep = false;
                    }
                });
            }
            Dialog::Properties(ps) => {
                ui.set_width(460.0);
                properties(ui, ps, &p);
                buttons_right(ui, |ui| {
                    if widgets::filled_button(ui, t("OK")).clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::DiskAnalyzer(state) => {
                ui.set_width(dialog_width);
                ui.set_min_height(dialog_height);
                ui.set_max_height(dialog_height);
                disk_analyzer(ui, state, &p);
                buttons_right(ui, |ui| {
                    if state.result.is_none() && state.error.is_none() {
                        if widgets::outlined_button(ui, t("Stop scan")).clicked() {
                            state.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    } else if widgets::filled_button(ui, t("Close")).clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::Options => {
                ui.set_width(dialog_width);
                ui.set_min_height(dialog_height);
                ui.set_max_height(dialog_height);
                keep = crate::ui::options::show(app, ui);
            }
            Dialog::EditFavorite(idx) => {
                ui.set_width(460.0);
                title(ui, Some(icons::ICON_STAR), t("Customize favorite"));
                if !crate::ui::favbar::edit_ui(app, ui, *idx) {
                    keep = false;
                }
                buttons_right(ui, |ui| {
                    if widgets::filled_button(ui, t("Close")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        keep = false;
                    }
                });
            }
            Dialog::ResumeJobs(jobs) => {
                ui.set_width(480.0);
                title(ui, Some(icons::ICON_RESTORE), t("Resume interrupted transfers?"));
                ui.label(egui::RichText::new(t("These transfers were interrupted before they finished. Files already copied are kept; partially copied files continue where they stopped.")).color(p.on_surface_variant));
                ui.add_space(8.0);
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for j in jobs {
                        ui.horizontal(|ui| {
                            let icon = if j.is_move { icons::ICON_DRIVE_FILE_MOVE } else { icons::ICON_FILE_COPY };
                            ui.label(egui::RichText::new(icon.codepoint).font(icons::font(icon, 20.0)).color(p.primary));
                            ui.vertical(|ui| {
                                let what = if j.srcs.len() == 1 {
                                    util::file_name_of(&j.srcs[0])
                                } else {
                                    format!("{} {}", j.srcs.len(), t("items"))
                                };
                                let verb = if j.is_move { t("Moving") } else { t("Copying") };
                                ui.label(egui::RichText::new(format!("{verb} {what}")).font(theme::semibold(13.0)).color(p.on_surface));
                                let g = widgets::elided(ui, &format!("→ {}", j.dest.display()), theme::body(12.0), p.on_surface_variant, 400.0, 1);
                                let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                                ui.painter().galley(r.min, g, p.on_surface_variant);
                            });
                        });
                        ui.add_space(6.0);
                    }
                });
                buttons_right(ui, |ui| {
                    if widgets::filled_button(ui, t("Resume all")).clicked() {
                        for j in jobs {
                            crate::fs::ops::start(crate::fs::ops::Op::Resume {
                                job: j.id,
                                srcs: j.srcs.clone(),
                                dest: j.dest.clone(),
                                is_move: j.is_move,
                            });
                        }
                        keep = false;
                    }
                    if widgets::outlined_button(ui, t("Discard")).clicked() {
                        for j in jobs {
                            crate::db::send(crate::db::DbCmd::DeleteJob(j.id));
                        }
                        keep = false;
                    }
                    if widgets::text_button(ui, None, t("Later"), false, true).clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::Update => {
                keep = update(app, ui);
            }
            Dialog::CancelledCopy(made) => {
                ui.set_width(460.0);
                title(ui, Some(icons::ICON_CANCEL), t("Copy cancelled"));
                let what = if made.len() == 1 {
                    format!("\"{}\"", util::file_name_of(&made[0]))
                } else {
                    format!("{} {}", made.len(), t("items"))
                };
                ui.label(egui::RichText::new(format!("{} {what}", t("Some items were already copied:"))).color(p.on_surface_variant));
                ui.label(egui::RichText::new(t("Delete them from the destination, or keep them?")).color(p.on_surface_variant));
                ui.add_space(4.0);
                egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                    for m in made.iter().take(50) {
                        let g = widgets::elided(ui, &m.to_string_lossy(), theme::body(11.5), p.on_surface_variant, ui.available_width(), 1);
                        let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                        ui.painter().galley(r.min, g, p.on_surface_variant);
                    }
                });
                buttons_right(ui, |ui| {
                    if widgets::filled_button(ui, t("Delete copied items")).clicked() {
                        crate::fs::ops::start(crate::fs::ops::Op::Delete { paths: made.clone(), permanent: true });
                        keep = false;
                    }
                    if widgets::outlined_button(ui, t("Keep")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        keep = false;
                    }
                });
            }
            Dialog::Compress => {
                let mut close = false;
                if let Some(job) = crate::ui::compressdlg::show(app, ui, &mut close) {
                    crate::fs::ops::start(crate::fs::ops::Op::Compress(job));
                    close = true;
                }
                if close {
                    keep = false;
                    app.compress_ui = None;
                }
            }
            Dialog::Shortcuts => {
                ui.set_width(520.0);
                title(ui, Some(icons::ICON_KEYBOARD), t("Keyboard shortcuts"));
                shortcuts(ui);
                buttons_right(ui, |ui| {
                    if widgets::filled_button(ui, t("Close")).clicked() {
                        keep = false;
                    }
                });
            }
        });
    if resp.should_close() {
        if matches!(dialog, Dialog::Update) {
            if matches!(crate::updater::state(), crate::updater::State::Downloading { .. } | crate::updater::State::Ready { .. }) {
                app.dialog = Some(dialog);
                return; // can't be closed while installing
            }
            crate::updater::dismiss();
        }
        keep = false;
    }
    if let Dialog::Properties(ps) = &dialog {
        if !keep {
            ps.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
    if let Dialog::DiskAnalyzer(state) = &dialog {
        if !keep {
            state.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
    if keep {
        app.dialog = Some(dialog);
    } else if let Some(n) = next.take() {
        app.dialog = Some(n);
    }
}

/// Release notes are Markdown: show them as readable plain text.
fn plain_notes(md: &str) -> String {
    md.lines()
        .map(|l| {
            let l = l.trim_end();
            let l = l.trim_start_matches('#').trim_start();
            let l = if let Some(rest) = l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")) { format!("•  {rest}") } else { l.to_string() };
            l.replace("**", "").replace('`', "")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Update dialog: check status, new version with its notes, download progress.
fn update(app: &mut App, ui: &mut Ui) -> bool {
    use crate::updater::{self, State};
    let p = app.pal;
    let mut keep = true;
    ui.set_width(520.0);
    title(ui, Some(icons::ICON_SYSTEM_UPDATE), t("Update"));
    match updater::state() {
        State::Idle | State::Checking { .. } => {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(18.0));
                ui.label(egui::RichText::new(t("Checking for updates...")).color(p.on_surface_variant));
            });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            buttons_right(ui, |ui| {
                if widgets::outlined_button(ui, t("Close")).clicked() {
                    keep = false;
                }
            });
        }
        State::UpToDate => {
            ui.label(egui::RichText::new(format!("{} ({})", t("You have the latest version."), updater::current_version())).color(p.on_surface_variant));
            buttons_right(ui, |ui| {
                if widgets::filled_button(ui, t("OK")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    keep = false;
                }
            });
        }
        State::Error(e) => {
            ui.add(egui::Label::new(egui::RichText::new(e).color(p.error)).wrap());
            buttons_right(ui, |ui| {
                if widgets::filled_button(ui, t("Retry")).clicked() {
                    app.cmds.push(Cmd::CheckUpdates);
                }
                if widgets::outlined_button(ui, t("Close")).clicked() {
                    keep = false;
                }
            });
        }
        State::Available { release, .. } => {
            let mut head = format!("{} {} · {} {}", t("Version"), release.version, t("current version"), updater::current_version());
            if release.prerelease {
                head.push_str(&format!(" · {}", t("pre-release")));
            }
            ui.label(egui::RichText::new(&release.name).font(theme::semibold(15.0)).color(p.on_surface));
            ui.label(egui::RichText::new(head).color(p.on_surface_variant));
            ui.add_space(8.0);
            if !release.notes.trim().is_empty() {
                Frame::new().fill(p.surface_lowest).corner_radius(widgets::ui_radius(10)).inner_margin(Margin::same(10)).show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(egui::RichText::new(plain_notes(&release.notes)).font(theme::body(12.5)).color(p.on_surface)).wrap());
                    });
                });
                ui.add_space(6.0);
            }
            let transfers = !crate::fs::ops::active().is_empty();
            let installable = updater::can_install() && release.exe_url.is_some() && release.sha_url.is_some();
            if !updater::can_install() {
                ui.label(egui::RichText::new(t("Automatic installation is only available on Windows.")).font(theme::body(12.0)).color(p.on_surface_variant));
            } else if !installable {
                ui.label(egui::RichText::new(t("This release has no exe with a checksum: download it from GitHub.")).font(theme::body(12.0)).color(p.on_surface_variant));
            } else if transfers {
                ui.label(egui::RichText::new(t("Wait for the file transfers to finish before updating.")).font(theme::body(12.0)).color(p.on_surface_variant));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if widgets::text_button(ui, None, t("Skip this version"), false, true).clicked() {
                    app.s.update_skipped = release.version.clone();
                    app.mark_settings_dirty();
                    updater::dismiss();
                    keep = false;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if installable {
                        if widgets::filled_button_enabled(ui, t("Install and restart"), !transfers).clicked() {
                            updater::install(release.clone());
                        }
                    } else if widgets::filled_button(ui, t("Open on GitHub")).clicked() {
                        let _ = crate::platform::open_path(std::path::Path::new(&release.page_url));
                    }
                    if widgets::outlined_button(ui, t("Later")).clicked() {
                        updater::dismiss();
                        keep = false;
                    }
                    if installable && widgets::text_button(ui, None, t("Open on GitHub"), false, true).clicked() {
                        let _ = crate::platform::open_path(std::path::Path::new(&release.page_url));
                    }
                });
            });
        }
        State::Downloading { release, done, total } => {
            ui.label(egui::RichText::new(format!("{} {}…", t("Downloading version"), release.version)).color(p.on_surface));
            ui.add_space(8.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
            let frac = (total > 0).then(|| done as f32 / total as f32);
            widgets::progress_bar(ui, r, frac, p.primary, p.surface_highest);
            ui.add_space(4.0);
            ui.label(egui::RichText::new(format!("{} / {}", util::format_size(done), util::format_size(total))).font(theme::body(12.0)).color(p.on_surface_variant));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        State::Ready { version, .. } => {
            ui.label(egui::RichText::new(format!("{} {}…", t("Restarting with version"), version)).color(p.on_surface));
        }
    }
    keep
}

fn kv(ui: &mut Ui, k: &str, v: &str) {
    let p = widgets::pal();
    if v.is_empty() {
        return;
    }
    ui.horizontal_top(|ui| {
        ui.add_sized(vec2(130.0, 18.0), egui::Label::new(egui::RichText::new(k).color(p.on_surface_variant)));
        let g = widgets::wrapped(ui, v, theme::body(13.5), p.on_surface, ui.available_width(), 4);
        let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
        ui.painter().galley(r.min, g, p.on_surface);
    });
    ui.add_space(4.0);
}

fn properties(ui: &mut Ui, ps: &crate::app::PropsState, p: &theme::Palette) {
    let (name, icon_entry) = match &ps.entry {
        Some(e) => (e.name.to_string(), Some(e.clone())),
        None => (format!("{} {}", ps.paths.len(), t("items")), None),
    };
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
        match &icon_entry {
            Some(e) => icons::paint_entry_icon(ui.painter(), r, e, p, 1.0),
            None => {
                icons::paint(ui.painter(), r.center(), icons::filled(icons::ICON_FOLDER_COPY), 40.0, p.folder);
            }
        }
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(&name).font(theme::semibold(16.0)).color(p.on_surface));
            ui.label(egui::RichText::new(t("Properties")).color(p.on_surface_variant));
        });
    });
    ui.add_space(12.0);
    ui.separator();
    ui.add_space(8.0);
    if let Some(e) = &ps.entry {
        kv(ui, t("Type"), &e.type_name());
        let loc = e
            .extra
            .as_ref()
            .map(|x| x.location.clone())
            .or_else(|| e.path.parent().map(|x| x.to_string_lossy().into_owned()))
            .unwrap_or_default();
        kv(ui, t("Location"), &loc);
    }
    let calc = if ps.done { String::new() } else { format!(" — {}", t("Calculating...")) };
    kv(ui, t("Size"), &format!("{}{}", util::format_size_exact(ps.size), calc));
    if ps.files + ps.dirs > 0 || ps.entry.as_ref().is_some_and(|e| e.is_dir) {
        kv(
            ui,
            t("Contains"),
            &format!("{} {}, {} {}", util::format_count(ps.files), t("Files"), util::format_count(ps.dirs), t("Folders")),
        );
    }
    if let Some((w, h)) = ps.dims {
        kv(ui, t("Dimensions"), &format!("{w} × {h}"));
    }
    if let Some(e) = &ps.entry {
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(8.0);
        if let Some(x) = &e.extra {
            if x.deleted > 0 {
                kv(ui, t("Date deleted"), &util::format_date_long(x.deleted));
            }
        }
        kv(ui, t("Created"), &util::format_date_long(e.created));
        kv(ui, t("Modified"), &util::format_date_long(e.modified));
        if let Ok(md) = std::fs::metadata(&e.path) {
            if let Ok(a) = md.accessed() {
                kv(ui, t("Accessed"), &util::format_date_long(util::system_time_to_unix(a)));
            }
        }
        let mut attrs = Vec::new();
        if e.attrs & crate::model::ATTR_READONLY != 0 {
            attrs.push(t("Read-only"));
        }
        if e.is_hidden() {
            attrs.push(t("Hidden"));
        }
        if e.is_system() {
            attrs.push(t("System"));
        }
        kv(ui, t("Attributes"), &attrs.join(", "));
    }
    if !ps.done {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
}

fn disk_analyzer(ui: &mut Ui, state: &crate::app::DiskAnalyzerState, p: &theme::Palette) {
    title(ui, Some(icons::ICON_STORAGE), t("Disk analysis"));
    ui.label(egui::RichText::new(state.root.to_string_lossy()).color(p.on_surface_variant));
    ui.add_space(8.0);
    if let Some(error) = &state.error {
        ui.label(egui::RichText::new(error).color(p.error));
        return;
    }
    let Some(result) = &state.result else {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(16.0).color(p.primary));
            ui.label(
                egui::RichText::new(format!(
                    "{} · {} {} · {}",
                    t("Scanning"),
                    util::format_count(state.progress.files),
                    t("files"),
                    util::format_size(state.progress.bytes)
                ))
                .color(p.on_surface),
            );
        });
        ui.label(
            egui::RichText::new(format!(
                "{} {} · {} {}",
                util::format_count(state.progress.directories),
                t("folders"),
                util::format_count(state.progress.inaccessible),
                t("unavailable")
            ))
            .color(p.on_surface_variant),
        );
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        return;
    };

    ui.horizontal_wrapped(|ui| {
        for text in [
            format!("{} {}", util::format_size(result.bytes), t("total")),
            format!("{} {}", util::format_count(result.files), t("files")),
            format!("{} {}", util::format_count(result.directories), t("folders")),
        ] {
            ui.label(egui::RichText::new(text).font(theme::semibold(13.0)).color(p.on_surface));
            ui.add_space(10.0);
        }
    });
    if result.cancelled {
        ui.label(egui::RichText::new(t("Partial results; scan stopped")).color(p.on_surface_variant));
    }
    if result.inaccessible > 0 {
        ui.label(
            egui::RichText::new(format!(
                "{} {}",
                util::format_count(result.inaccessible),
                t("folders or entries could not be read")
            ))
            .color(p.on_surface_variant),
        );
    }
    let list_height = (ui.available_height() - 72.0).clamp(140.0, 720.0);
    egui::ScrollArea::vertical().max_height(list_height).show(ui, |ui| {
        analyzer_section(ui, t("Largest files"), p);
        if result.largest_files.is_empty() {
            ui.label(egui::RichText::new(t("No files found")).color(p.on_surface_variant));
        }
        for file in &result.largest_files {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(util::file_name_of(&file.path)).color(p.on_surface));
                ui.label(egui::RichText::new(util::format_size(file.size)).color(p.on_surface_variant));
            });
            ui.label(egui::RichText::new(file.path.to_string_lossy()).small().color(p.on_surface_variant));
        }
        analyzer_section(ui, t("File types"), p);
        for ty in result.file_types.iter().take(10) {
            let fraction = if result.bytes == 0 { 0.0 } else { ty.bytes as f32 / result.bytes as f32 };
            ui.add(egui::ProgressBar::new(fraction.clamp(0.0, 1.0)).text(format!(
                "{} · {} {} · {}",
                ty.extension,
                util::format_count(ty.files),
                t("files"),
                util::format_size(ty.bytes)
            )));
        }
        analyzer_section(ui, t("Unmodified for 180+ days"), p);
        if result.stale_files.is_empty() {
            ui.label(egui::RichText::new(t("No older files found")).color(p.on_surface_variant));
        }
        for file in &result.stale_files {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(util::file_name_of(&file.path)).color(p.on_surface));
                ui.label(egui::RichText::new(util::format_size(file.size)).color(p.on_surface_variant));
            });
            ui.label(egui::RichText::new(file.path.to_string_lossy()).small().color(p.on_surface_variant));
        }
    });
}

fn analyzer_section(ui: &mut Ui, label: &str, p: &theme::Palette) {
    ui.add_space(8.0);
    ui.label(egui::RichText::new(label).font(theme::semibold(14.0)).color(p.primary));
    ui.separator();
}

fn shortcuts(ui: &mut Ui) {
    let rows: &[(&str, &str)] = &[
        ("Ctrl+T / Ctrl+W", "New tab / Close tab"),
        ("Ctrl+Tab", "Next tab"),
        ("Ctrl+N", "Open in new window"),
        ("Alt+← / Alt+→ / Alt+↑", "Back / Forward / Up"),
        ("Backspace", "Back"),
        ("F5", "Refresh"),
        ("Ctrl+L, Alt+D, F4", "Address bar"),
        ("Ctrl+F, F3", "Find in this folder"),
        ("Ctrl+K, Ctrl+P", "Quick search"),
        ("Ctrl+Shift+P", "Commands"),
        ("Ctrl+Shift+N", "New folder"),
        ("F2", "Rename"),
        ("Del / Shift+Del", "Delete / Delete permanently"),
        ("Ctrl+C / Ctrl+X / Ctrl+V", "Copy / Cut / Paste"),
        ("Ctrl+Shift+C", "Copy as path"),
        ("Ctrl+Z", "Undo"),
        ("Ctrl+A", "Select all"),
        ("Alt+Enter", "Properties"),
        ("Alt+P / Alt+Shift+P", "Preview pane / Details pane"),
        ("Ctrl+Shift+1…8", "View"),
        ("Ctrl+Wheel", "View"),
    ];
    let p = widgets::pal();
    egui::Grid::new("shortcuts").num_columns(2).spacing(vec2(24.0, 6.0)).show(ui, |ui| {
        for (k, v) in rows {
            ui.label(egui::RichText::new(*k).font(theme::semibold(12.5)).color(p.primary));
            ui.label(egui::RichText::new(t_dyn(v)).color(p.on_surface));
            ui.end_row();
        }
    });
}

fn t_dyn(s: &str) -> String {
    s.split(" / ")
        .map(|part| {
            // Translate the known command names that are in the table.
            let known: &[&'static str] = &[
                "New tab", "Close tab", "Back", "Forward", "Up", "Refresh", "Search", "New folder", "Rename", "Delete",
                "Delete permanently", "Copy", "Cut", "Paste", "Copy as path", "Undo", "Select all", "Properties",
                "Preview pane", "Details pane", "View", "Open in new window", "Find in this folder", "Quick search",
                "Commands",
            ];
            known
                .iter()
                .find(|k| **k == part)
                .map(|k| t(k).to_string())
                .unwrap_or_else(|| part.to_string())
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

fn conflict(app: &mut App, ctx: &egui::Context) {
    let Some(c) = app.conflict.as_mut() else { return };
    let p = app.pal;
    let mut choice: Option<ConflictChoice> = None;
    let mut apply_all = c.apply_all;
    let src_name = util::file_name_of(&c.req.dst);
    let dst_dir = c.req.dst.parent().map(util::file_name_of).unwrap_or_default();
    let (ss, ds, sm, dm) = (c.req.src_size, c.req.dst_size, c.req.src_modified, c.req.dst_modified);
    Modal::new(Id::new("conflict-dialog"))
        .frame(dialog_frame(&p))
        .backdrop_color(p.scrim)
        .show(ctx, |ui| {
            ui.set_width(480.0);
            title(ui, Some(icons::ICON_FILE_COPY), t("Replace or Skip Files"));
            ui.label(egui::RichText::new(format!("{} \"{}\" ({})", t("The destination already has a file named"), src_name, dst_dir)).color(p.on_surface_variant));
            ui.add_space(12.0);
            let opt = |ui: &mut Ui, icon: icons::Icon, label: &str, detail: &str| -> bool {
                let w = ui.available_width();
                let (r, resp) = ui.allocate_exact_size(vec2(w, 56.0), Sense::click());
                ui.painter().rect_filled(r, widgets::ui_radius(14), if resp.hovered() { p.secondary_container } else { p.surface_high });
                icons::paint(ui.painter(), pos2(r.min.x + 26.0, r.center().y), icon, 22.0, p.primary);
                ui.painter().text(pos2(r.min.x + 52.0, r.center().y - 9.0), Align2::LEFT_CENTER, label, theme::semibold(13.5), p.on_surface);
                ui.painter().text(pos2(r.min.x + 52.0, r.center().y + 10.0), Align2::LEFT_CENTER, detail, theme::body(11.5), p.on_surface_variant);
                ui.add_space(6.0);
                resp.clicked()
            };
            let src_detail = format!("{} · {}", util::format_size(ss), util::format_date(sm));
            let dst_detail = format!("{} · {}", util::format_size(ds), util::format_date(dm));
            if opt(ui, icons::ICON_SWAP_HORIZ, t("Replace"), &src_detail) {
                choice = Some(ConflictChoice::Replace);
            }
            if opt(ui, icons::ICON_BLOCK, t("Skip"), &dst_detail) {
                choice = Some(ConflictChoice::Skip);
            }
            if opt(ui, icons::ICON_FILE_COPY, t("Keep both"), &src_name) {
                choice = Some(ConflictChoice::KeepBoth);
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                widgets::switch(ui, &mut apply_all);
                ui.label(t("Do this for all conflicts"));
            });
            buttons_right(ui, |ui| {
                if widgets::outlined_button(ui, t("Cancel")).clicked() {
                    choice = Some(ConflictChoice::Cancel);
                }
            });
        });
    c.apply_all = apply_all;
    if let Some(ch) = choice {
        app.reply_conflict(ch);
    }
}

/// Progress cards for running file operations (bottom-right).
fn fmt_duration(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{} h {:02} min", s / 3600, (s % 3600) / 60)
    } else if s >= 60 {
        format!("{} min {:02} s", s / 60, s % 60)
    } else {
        format!("{s} s")
    }
}

/// Snapshot of an operation for one frame (the lock is not held while drawing).
struct OpView {
    id: u64,
    kind: crate::fs::ops::OpKind,
    title: String,
    current: String,
    frac: Option<f32>,
    cur_frac: Option<f32>,
    scanning: bool,
    waiting: bool,
    verifying: bool,
    external: bool,
    finished: bool,
    paused: bool,
    elapsed: std::time::Duration,
    done_b: u64,
    total_b: u64,
    done_items: u64,
    total_items: u64,
    speed: f64,
    skipped: u64,
    verified: u64,
    files: Vec<crate::fs::ops::FileRec>,
    failed: Vec<(PathBuf, PathBuf, String)>,
    dest_external: bool,
}

/// Transfer cards (bottom-right), TeraCopy-like for the built-in engine:
/// pause / resume, skip the current file, cancel, per-file progress, speed,
/// file list with status, and "Retry" for failed files at the end.
pub fn progress(app: &mut App, ctx: &egui::Context) {
    use crate::fs::ops::OpKind;
    use std::sync::atomic::Ordering;
    let ops = crate::fs::ops::active();
    if ops.is_empty() {
        return;
    }
    let screen = ctx.content_rect();
    let mut any_running = false;
    egui::Area::new(Id::new("ops-progress"))
        .order(egui::Order::Foreground)
        .anchor(Align2::RIGHT_BOTTOM, vec2(-20.0, -44.0))
        .show(ctx, |ui| {
            for op in ops {
                let v = {
                    let s = op.lock();
                    let frac = if s.total_bytes > 0 {
                        Some((s.done_bytes as f32 / s.total_bytes as f32).min(1.0))
                    } else if s.total_items > 0 && !s.scanning && !matches!(s.kind, OpKind::Copy | OpKind::Move) {
                        Some(s.done_items as f32 / s.total_items as f32)
                    } else {
                        None
                    };
                    let detailed = ui.ctx().data(|d| d.get_temp::<bool>(details_id(s.id))).unwrap_or(false);
                    OpView {
                        id: s.id,
                        kind: s.kind,
                        title: s.title.clone(),
                        current: s.current.clone(),
                        frac,
                        cur_frac: (s.cur_size > 0).then(|| (s.cur_done as f32 / s.cur_size as f32).min(1.0)),
                        scanning: s.scanning,
                        waiting: s.waiting,
                        verifying: s.verifying,
                        external: s.external,
                        finished: s.finished,
                        paused: s.paused.load(Ordering::Relaxed),
                        elapsed: s.started.elapsed(),
                        done_b: s.done_bytes,
                        total_b: s.total_bytes,
                        done_items: s.done_items,
                        total_items: s.total_items,
                        speed: s.speed(),
                        skipped: s.skipped,
                        verified: s.verified,
                        files: if detailed { s.files.iter().rev().take(300).cloned().collect() } else { Vec::new() },
                        failed: s.failed.clone(),
                        dest_external: s.dest_external,
                    }
                };
                if v.elapsed.as_millis() < 400 && !v.finished {
                    continue; // quick operations don't flash a card
                }
                if !v.finished {
                    any_running = true;
                }
                op_card(app, ui, &op, &v, screen.width());
                ui.add_space(8.0);
            }
        });
    if any_running {
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
    }
}

/// Id of the "details expanded" flag of an operation card.
fn details_id(op: u64) -> Id {
    Id::new(("op-details", op))
}

fn op_card(app: &mut App, ui: &mut Ui, op: &crate::fs::ops::OpHandle, v: &OpView, screen_w: f32) {
    use crate::fs::ops::{FileStatus, OpKind};
    use std::sync::atomic::Ordering;
    let p = app.pal;
    let transfer = matches!(v.kind, OpKind::Copy | OpKind::Move);
    let controls = transfer && !v.external && !v.finished;
    let details_id = details_id(v.id);
    let mut detailed = ui.ctx().data(|d| d.get_temp::<bool>(details_id)).unwrap_or(false);
    let with_errors = v.finished && !v.failed.is_empty();
    Frame::new()
        .fill(p.surface_high)
        .corner_radius(widgets::ui_radius(16))
        .inner_margin(Margin::same(16))
        .shadow(egui::Shadow {
            offset: [0, 6],
            blur: 24,
            spread: 0,
            color: p.shadow,
        })
        .show(ui, |ui| {
            ui.set_width(400.0f32.min(screen_w - 40.0));
            // Header: icon, title, controls.
            ui.horizontal(|ui| {
                let (icon, col) = if with_errors {
                    (icons::ICON_ERROR, p.error)
                } else {
                    match v.kind {
                        OpKind::Copy => (icons::ICON_FILE_COPY, p.primary),
                        OpKind::Move => (icons::ICON_DRIVE_FILE_MOVE, p.primary),
                        OpKind::Delete | OpKind::Purge => (icons::ICON_DELETE, p.primary),
                        OpKind::Recycle => (icons::ICON_DELETE, p.primary),
                        OpKind::Restore => (icons::ICON_RESTORE_FROM_TRASH, p.primary),
                        OpKind::Compress => (icons::ICON_FOLDER_ZIP, p.primary),
                    }
                };
                ui.label(egui::RichText::new(icon.codepoint).font(icons::font(icon, 20.0)).color(col));
                let title = if with_errors { t("Finished with errors").to_string() } else { v.title.clone() };
                let reserve = if controls { 4.0 * 30.0 } else { 2.0 * 30.0 };
                let g = widgets::elided(ui, &title, theme::semibold(13.0), p.on_surface, ui.available_width() - reserve, 1);
                let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                ui.painter().galley(r.min, g, p.on_surface);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let st = op.lock();
                    let (cancel, paused, skip) = (st.cancel.clone(), st.paused.clone(), st.skip.clone());
                    drop(st);
                    if v.finished {
                        if widgets::icon_button_sized(ui, icons::ICON_CLOSE, 28.0, 18.0, t("Close"), true, false).clicked() {
                            op.lock().dismissed = true;
                        }
                    } else if !v.external
                        && widgets::icon_button_sized(ui, icons::ICON_CLOSE, 28.0, 18.0, t("Cancel"), true, false).clicked()
                    {
                        paused.store(false, Ordering::Relaxed);
                        cancel.store(true, Ordering::Relaxed);
                    }
                    if controls {
                        if widgets::icon_button_sized(ui, icons::ICON_SKIP_NEXT, 28.0, 18.0, t("Skip current file"), !v.scanning && !v.waiting, false).clicked() {
                            skip.store(true, Ordering::Relaxed);
                        }
                        let (pi, pt) = if v.paused { (icons::ICON_PLAY_ARROW, t("Resume")) } else { (icons::ICON_PAUSE, t("Pause")) };
                        if widgets::icon_button_sized(ui, pi, 28.0, 18.0, pt, true, v.paused).clicked() {
                            paused.store(!v.paused, Ordering::Relaxed);
                        }
                    }
                    if transfer && !v.external {
                        let di = if detailed { icons::ICON_EXPAND_LESS } else { icons::ICON_EXPAND_MORE };
                        if widgets::icon_button_sized(ui, di, 28.0, 18.0, t("Details"), true, detailed).clicked() {
                            detailed = !detailed;
                            ui.ctx().data_mut(|d| d.insert_temp(details_id, detailed));
                        }
                    }
                });
            });
            ui.add_space(6.0);

            if with_errors {
                let msg = format!(
                    "{} · {} {} · {} {}",
                    util::format_size(v.done_b),
                    v.failed.len(),
                    t("failed"),
                    v.skipped,
                    t("skipped")
                );
                ui.label(egui::RichText::new(msg).font(theme::body(12.0)).color(p.on_surface_variant));
                ui.add_space(4.0);
                egui::ScrollArea::vertical().id_salt(("op-failed", v.id)).max_height(140.0).show(ui, |ui| {
                    for (src, _, err) in v.failed.iter().take(200) {
                        let name = util::file_name_of(src);
                        let g = widgets::elided(ui, &name, theme::body(12.5), p.on_surface, ui.available_width(), 1);
                        let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                        ui.painter().galley(r.min, g, p.on_surface);
                        let g = widgets::elided(ui, err, theme::body(11.5), p.error, ui.available_width(), 2);
                        let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                        ui.painter().galley(r.min, g, p.error);
                        ui.add_space(3.0);
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if widgets::filled_button(ui, t("Retry")).clicked() {
                            let pairs: Vec<(PathBuf, PathBuf)> = v.failed.iter().map(|(s, d, _)| (s.clone(), d.clone())).collect();
                            op.lock().dismissed = true;
                            crate::fs::ops::start(crate::fs::ops::Op::Retry(pairs));
                        }
                        if widgets::outlined_button(ui, t("Close")).clicked() {
                            op.lock().dismissed = true;
                        }
                    });
                });
                return;
            }

            // Overall progress.
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
            let bar = if v.paused { p.outline } else { p.primary };
            widgets::progress_bar(ui, r, if v.waiting || v.external { None } else { v.frac }, bar, p.surface_highest);
            ui.add_space(4.0);
            let status = if v.external {
                t("Windows is handling this transfer").to_string()
            } else if v.waiting {
                t("Waiting in queue…").to_string()
            } else if v.scanning {
                t("Preparing...").to_string()
            } else if v.total_b > 0 {
                let remain = if v.speed > 0.0 { (v.total_b.saturating_sub(v.done_b)) as f64 / v.speed } else { 0.0 };
                let pct = (v.frac.unwrap_or(0.0) * 100.0).round();
                if v.paused {
                    format!("{} · {pct}% · {} / {}", t("Paused"), util::format_size(v.done_b), util::format_size(v.total_b))
                } else {
                    format!(
                        "{pct}% · {} / {} · {}/s · {} {}",
                        util::format_size(v.done_b),
                        util::format_size(v.total_b),
                        util::format_size(v.speed as u64),
                        fmt_duration(remain),
                        t("remaining")
                    )
                }
            } else {
                v.current.clone()
            };
            let g = widgets::elided(ui, &status, theme::body(11.5), p.on_surface_variant, ui.available_width(), 1);
            let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
            ui.painter().galley(r.min, g, p.on_surface_variant);

            // Current file with its own bar (built-in transfers).
            if transfer && !v.external && !v.scanning && !v.waiting && !v.current.is_empty() {
                ui.add_space(6.0);
                let label = if v.verifying { format!("{} {}", t("Verifying"), v.current) } else { v.current.clone() };
                let g = widgets::elided(ui, &label, theme::body(12.0), p.on_surface, ui.available_width(), 1);
                let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                ui.painter().galley(r.min, g, p.on_surface);
                ui.add_space(3.0);
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 3.0), Sense::hover());
                let col = if v.verifying { p.tertiary } else { bar };
                widgets::progress_bar(ui, r, if v.verifying { None } else { v.cur_frac }, col, p.surface_highest);
                ui.add_space(3.0);
                let mut parts = vec![format!("{} / {} {}", util::format_count(v.done_items), util::format_count(v.total_items), t("items"))];
                if v.verified > 0 {
                    parts.push(format!("{} {}", v.verified, t("verified")));
                }
                if v.skipped > 0 {
                    parts.push(format!("{} {}", v.skipped, t("skipped")));
                }
                if !v.failed.is_empty() {
                    parts.push(format!("{} {}", v.failed.len(), t("failed")));
                }
                parts.push(fmt_duration(v.elapsed.as_secs_f64()));
                ui.label(egui::RichText::new(parts.join(" · ")).font(theme::body(11.0)).color(p.on_surface_variant));

                // Many files to a USB / network destination: one ZIP is much faster.
                let remaining = if v.speed > 0.0 { v.total_b.saturating_sub(v.done_b) as f64 / v.speed } else { 0.0 };
                if v.kind == OpKind::Copy && v.dest_external && v.total_items > 1000 && remaining > 120.0 && v.elapsed.as_secs() >= 3 {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let g = widgets::elided(ui, t("Many small files to a slow device:"), theme::body(11.5), p.on_surface_variant, ui.available_width() - 150.0, 2);
                        let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                        ui.painter().galley(r.min, g, p.on_surface_variant);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if widgets::pill_button(ui, Some(icons::ICON_FOLDER_ZIP), t("Copy as ZIP"), false, true, widgets::Variant::Tonal)
                                .on_hover_text(t("Stops this copy, removes what it already copied, and writes everything as a single ZIP file to the destination: much faster for thousands of small files."))
                                .clicked()
                            {
                                crate::fs::ops::switch_to_zip(op);
                            }
                        });
                    });
                }
            }

            // Details: recent files with their status (newest first).
            if detailed && transfer && !v.external {
                ui.add_space(6.0);
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, p.outline_variant));
                ui.add_space(4.0);
                if v.files.is_empty() {
                    ui.label(egui::RichText::new(t("No file copied yet")).font(theme::body(12.0)).color(p.on_surface_variant));
                }
                egui::ScrollArea::vertical().id_salt(("op-files", v.id)).max_height(180.0).show(ui, |ui| {
                    for f in &v.files {
                        let (icon, col, tip) = match f.status {
                            FileStatus::Copied => (icons::ICON_CHECK, p.primary, t("Copied")),
                            FileStatus::Verified => (icons::ICON_VERIFIED, p.tertiary, t("Verified")),
                            FileStatus::Skipped => (icons::ICON_SKIP_NEXT, p.on_surface_variant, t("Skipped")),
                            FileStatus::Failed => (icons::ICON_ERROR, p.error, t("Failed")),
                        };
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                        icons::paint(ui.painter(), pos2(r.min.x + 9.0, r.center().y), icon, 16.0, col);
                        let size = if f.size > 0 { util::format_size(f.size) } else { String::new() };
                        let sg = widgets::elided(ui, &size, theme::body(11.5), p.on_surface_variant, 90.0, 1);
                        let ng = widgets::elided(ui, &f.name, theme::body(12.0), p.on_surface, r.width() - 30.0 - sg.size().x - 8.0, 1);
                        ui.painter().galley(pos2(r.min.x + 24.0, r.center().y - ng.size().y / 2.0), ng, p.on_surface);
                        ui.painter().galley(pos2(r.max.x - sg.size().x - 4.0, r.center().y - sg.size().y / 2.0), sg, p.on_surface_variant);
                        resp.on_hover_text(tip);
                    }
                });
            }
        });
}

/// Material snackbars (bottom-center).
pub fn toasts(app: &mut App, ctx: &egui::Context) {
    if app.toasts.is_empty() {
        return;
    }
    let p = app.pal;
    let inverse_bg = if p.dark { p.on_surface } else { Color32::from_rgb(0x31, 0x30, 0x33) };
    let inverse_fg = if p.dark { p.surface } else { Color32::from_rgb(0xF4, 0xEF, 0xF4) };
    egui::Area::new(Id::new("toasts"))
        .order(egui::Order::Tooltip)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -48.0))
        .show(ctx, |ui| {
            for (msg, _) in app.toasts.iter() {
                Frame::new()
                    .fill(inverse_bg)
                    .corner_radius(widgets::ui_radius(8))
                    .inner_margin(Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(msg).color(inverse_fg));
                    });
                ui.add_space(6.0);
            }
        });
}

/// Ghost following the pointer while dragging items.
pub fn drag_ghost(app: &App, ctx: &egui::Context) {
    let egui_payload = app
        .drag_out_pending
        .is_none()
        .then(|| egui::DragAndDrop::payload::<DragPayload>(ctx))
        .flatten();
    let Some(payload) = app.drag_out_pending.as_ref().or_else(|| egui_payload.as_deref()) else {
        return;
    };
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    let Some(pos) = ctx.pointer_latest_pos() else { return };
    let p = app.pal;
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("drag-ghost")));
    let modifiers = ctx.input(|i| i.modifiers);
    let copy = app.drop_hover_target.as_ref().map_or(modifiers.command, |dest| {
        crate::ui::content::should_copy_on_drop(&payload.paths, dest, modifiers)
    });
    let n = payload.paths.len();
    let label = if n == 1 {
        util::file_name_of(&payload.paths[0])
    } else {
        format!("{} {}", n, t("items"))
    };
    let verb = if copy { t("Copy") } else { t("Move") };
    let text = format!("{verb}  {label}");
    let galley = painter.layout_no_wrap(text, theme::body(12.5), p.on_primary_container);
    let r = Rect::from_min_size(pos + vec2(14.0, 14.0), galley.size() + vec2(58.0, 16.0));
    painter.rect_filled(r.translate(vec2(0.0, 3.0)), widgets::ui_radius(12), p.shadow);
    painter.rect_filled(r, widgets::ui_radius(12), p.primary_container);
    icons::paint(
        &painter,
        pos2(r.min.x + 16.0, r.center().y),
        icons::filled(if copy { icons::ICON_FILE_COPY } else { icons::ICON_DRIVE_FILE_MOVE }),
        16.0,
        p.on_primary_container,
    );
    icons::paint(&painter, pos2(r.min.x + 35.0, r.center().y), icons::filled(icons::ICON_BACK_HAND), 16.0, p.on_primary_container);
    painter.galley(pos2(r.min.x + 48.0, r.center().y - galley.size().y / 2.0), galley, p.on_primary_container);
    if n > 1 {
        let b = pos2(r.max.x - 2.0, r.min.y + 2.0);
        painter.circle_filled(b, 10.0, p.primary);
        painter.text(b, Align2::CENTER_CENTER, n.to_string(), theme::semibold(11.0), p.on_primary);
    }
    let _ = StrokeKind::Inside;
}
