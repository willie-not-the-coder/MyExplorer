//! "Compress" dialog: archive name, format, level, threads, password.

use crate::app::App;
use crate::compress::{Format, Job, LEVELS};
use crate::i18n::t;
use crate::ui::{icons, theme, widgets};
use crate::util;
use egui::{pos2, vec2, Sense, Stroke, StrokeKind, Ui};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;

pub struct CompressUi {
    pub srcs: Vec<PathBuf>,
    pub dir: PathBuf,
    pub name: String,
    pub format: Format,
    pub level: u8,
    pub threads: usize,
    pub password: String,
    pub show_password: bool,
    pub solid: bool,
    pub encrypt_names: bool,
    /// (bytes, files), computed in the background.
    pub summary: Arc<Mutex<Option<(u64, usize)>>>,
    pub error: Option<String>,
}

pub fn cores() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4)
}

fn level_name(l: u8) -> &'static str {
    match l {
        0 => t("Store"),
        1 => t("Fastest"),
        2 => t("Fast"),
        3 => t("Normal"),
        4 => t("Maximum"),
        _ => t("Ultra"),
    }
}

fn format_info(f: Format) -> (&'static str, &'static str) {
    match f {
        Format::ZipDeflate => ("ZIP · Deflate", t("Opens everywhere, including the Windows zip folder")),
        Format::ZipZstd => ("ZIP · Zstandard", t("Very fast, similar ratio (7-Zip, WinRAR, recent tools)")),
        Format::SevenZ => ("7z · LZMA2", t("Best compression (7-Zip, WinRAR, this app)")),
    }
}

impl CompressUi {
    pub fn new(app: &App, srcs: Vec<PathBuf>) -> CompressUi {
        let dir = srcs
            .first()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| app.tab().loc.target_dir().map(|p| p.to_path_buf()).unwrap_or_default());
        let format = app.s.compress_format;
        let dest = crate::compress::default_dest(&srcs, &dir, format);
        let summary = Arc::new(Mutex::new(None));
        {
            let (srcs, summary) = (srcs.clone(), summary.clone());
            std::thread::spawn(move || {
                *summary.lock() = Some(crate::compress::summary(&srcs));
                crate::events::request_repaint();
            });
        }
        CompressUi {
            name: util::file_name_of(&dest),
            srcs,
            dir,
            format,
            level: app.s.compress_level.min(LEVELS as u8 - 1),
            threads: if app.s.compress_threads == 0 { cores() } else { app.s.compress_threads.min(cores().max(1) * 2) },
            password: String::new(),
            show_password: false,
            solid: app.s.compress_solid,
            encrypt_names: app.s.compress_encrypt_names,
            summary,
            error: None,
        }
    }

    /// Keeps the name's extension in line with the format.
    fn set_format(&mut self, f: Format) {
        let old = self.format.ext();
        self.format = f;
        if let Some(stem) = self.name.strip_suffix(&format!(".{old}")) {
            self.name = format!("{stem}.{}", f.ext());
        }
    }

    pub fn job(&self) -> Job {
        Job {
            srcs: self.srcs.clone(),
            dest: self.dir.join(self.name.trim()),
            format: self.format,
            level: self.level,
            threads: self.threads.max(1),
            password: Some(self.password.clone()).filter(|p| !p.is_empty()),
            solid: self.solid,
            encrypt_names: self.encrypt_names,
            work_dir: None,
        }
    }
}

/// Returns `Some(job)` when the user clicks Compress, `None` to keep the
/// dialog open; `close` is set on Cancel.
pub fn show(app: &mut App, ui: &mut Ui, close: &mut bool) -> Option<Job> {
    let p = app.pal;
    let Some(c) = app.compress_ui.as_mut() else {
        *close = true;
        return None;
    };
    let mut start = None;
    ui.set_width(540.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(icons::ICON_FOLDER_ZIP.codepoint).font(icons::font(icons::ICON_FOLDER_ZIP, 24.0)).color(p.primary));
        ui.label(egui::RichText::new(t("Compress")).font(theme::semibold(20.0)).color(p.on_surface));
    });
    let what = match c.summary.lock().as_ref() {
        Some((bytes, files)) => format!("{} · {} {}", util::format_size(*bytes), util::format_count(*files as u64), t("files")),
        None => t("Calculating size...").to_string(),
    };
    let names = if c.srcs.len() == 1 { util::file_name_of(&c.srcs[0]) } else { format!("{} {}", c.srcs.len(), t("items")) };
    ui.label(egui::RichText::new(format!("{names} · {what}")).color(p.on_surface_variant));
    ui.add_space(10.0);

    // Name and location.
    widgets::section_title(ui, t("Archive name"));
    ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(f32::INFINITY));
    let g = widgets::elided(ui, &format!("{} {}", t("in"), c.dir.display()), theme::body(11.5), p.on_surface_variant, ui.available_width(), 1);
    let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
    ui.painter().galley(r.min, g, p.on_surface_variant);
    ui.add_space(8.0);

    // Format.
    widgets::section_title(ui, t("Format"));
    for f in Format::ALL {
        let (title, sub) = format_info(f);
        let sel = c.format == f;
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
        if sel {
            ui.painter().rect_filled(r, widgets::ui_radius(10), p.secondary_container);
            ui.painter().rect_stroke(r, widgets::ui_radius(10), Stroke::new(1.0, p.primary), StrokeKind::Inside);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, widgets::ui_radius(10), p.hover());
        }
        let cc = pos2(r.min.x + 18.0, r.center().y);
        let col = if sel { p.primary } else { p.on_surface_variant };
        ui.painter().circle_stroke(cc, 8.0, Stroke::new(2.0, col));
        if sel {
            ui.painter().circle_filled(cc, 4.5, col);
        }
        let g = widgets::elided(ui, title, theme::semibold(13.5), p.on_surface, r.width() - 50.0, 1);
        ui.painter().galley(pos2(r.min.x + 36.0, r.min.y + 5.0), g, p.on_surface);
        let g = widgets::elided(ui, sub, theme::body(11.5), p.on_surface_variant, r.width() - 50.0, 1);
        ui.painter().galley(pos2(r.min.x + 36.0, r.min.y + 24.0), g, p.on_surface_variant);
        if resp.clicked() {
            c.set_format(f);
        }
        ui.add_space(2.0);
    }
    ui.add_space(6.0);

    // Level.
    widgets::section_title(ui, t("Compression level"));
    // Segmented control: equal cells on one row.
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    ui.painter().rect_stroke(bar, widgets::ui_radius(18), Stroke::new(1.0, p.outline), StrokeKind::Inside);
    let w = bar.width() / LEVELS as f32;
    for l in 0..LEVELS as u8 {
        let cell = egui::Rect::from_min_size(pos2(bar.min.x + w * l as f32, bar.min.y), vec2(w, bar.height()));
        let resp = ui.interact(cell, egui::Id::new(("compress-level", l)), Sense::click());
        let sel = c.level == l;
        if sel {
            ui.painter().rect_filled(cell.shrink(3.0), widgets::ui_radius(15), p.secondary_container);
        } else if resp.hovered() {
            ui.painter().rect_filled(cell.shrink(3.0), widgets::ui_radius(15), p.hover());
        }
        if l > 0 {
            ui.painter().vline(cell.min.x, cell.y_range().shrink(9.0), Stroke::new(1.0, p.outline_variant));
        }
        let fg = if sel { p.on_secondary_container } else { p.on_surface };
        let font = if sel { theme::semibold(12.5) } else { theme::body(12.5) };
        let g = widgets::elided(ui, level_name(l), font, fg, w - 8.0, 1);
        ui.painter().galley(pos2(widgets::center_x(&g, cell.center().x), cell.center().y - g.size().y / 2.0), g, fg);
        if resp.clicked() {
            c.level = l;
        }
    }
    ui.add_space(6.0);

    // Threads.
    let max_threads = cores();
    ui.horizontal(|ui| {
        ui.label(t("Threads"));
        ui.spacing_mut().slider_width = 240.0;
        ui.add(egui::Slider::new(&mut c.threads, 1..=max_threads.max(1)).show_value(true));
        let hint = if c.threads > 1 { t("multi-threaded") } else { t("single thread") };
        ui.label(egui::RichText::new(hint).font(theme::body(12.0)).color(p.on_surface_variant));
    });
    let thread_note = match c.format {
        Format::SevenZ => t("LZMA2 splits the data into independent blocks, one per thread: much faster, slightly larger."),
        _ => t("Files are compressed in parallel, one per thread (a single large file uses one thread)."),
    };
    let g = widgets::elided(ui, thread_note, theme::body(11.5), p.on_surface_variant, ui.available_width(), 3);
    let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
    ui.painter().galley(r.min, g, p.on_surface_variant);
    if c.format == Format::SevenZ {
        widgets::switch_row(ui, t("Solid archive (better ratio, slower to extract a single file)"), &mut c.solid);
    }
    ui.add_space(6.0);

    // Password.
    widgets::section_title(ui, t("Password (optional, AES-256)"));
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut c.password)
                .password(!c.show_password)
                .desired_width(ui.available_width() - 40.0)
                .hint_text(t("No password")),
        );
        let icon = if c.show_password { icons::ICON_VISIBILITY_OFF } else { icons::ICON_VISIBILITY };
        if widgets::icon_button_sized(ui, icon, 32.0, 18.0, t("Show password"), true, c.show_password).clicked() {
            c.show_password = !c.show_password;
        }
    });
    if !c.password.is_empty() && c.format == Format::SevenZ {
        widgets::switch_row(ui, t("Also encrypt file names"), &mut c.encrypt_names);
    }
    if !c.password.is_empty() && c.format != Format::SevenZ {
        ui.label(egui::RichText::new(t("ZIP AES encryption: file names stay visible. Use 7z to hide them.")).font(theme::body(11.5)).color(p.on_surface_variant));
    }

    if let Some(e) = &c.error {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(e).color(p.error));
    }
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            if widgets::filled_button_enabled(ui, t("Compress"), !c.name.trim().is_empty()).clicked() || enter {
                let job = c.job();
                let bad_name = c.name.trim().contains(['/', '\\']) || c.name.trim().is_empty();
                if bad_name {
                    c.error = Some(t("Invalid name").to_string());
                } else if job.dest.exists() {
                    c.error = Some(t("A file with this name already exists.").to_string());
                } else {
                    start = Some(job);
                }
            }
            if widgets::outlined_button(ui, t("Cancel")).clicked() {
                *close = true;
            }
        });
    });
    if let Some(j) = &start {
        // Remember the settings for next time (and for the quick commands).
        app.s.compress_format = j.format;
        app.s.compress_level = j.level;
        app.s.compress_threads = if j.threads >= cores() { 0 } else { j.threads };
        app.s.compress_solid = j.solid;
        app.s.compress_encrypt_names = j.encrypt_names;
        app.mark_settings_dirty();
    }
    start
}
