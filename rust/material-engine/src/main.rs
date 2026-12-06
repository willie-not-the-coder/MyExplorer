//! MyExplorer — a fast, modern (Material Design 3) re-implementation of
//! the Windows File Explorer in Rust.
//!
//! Single executable; a SQLite database (`MyExplorer.db`) next to it
//! stores settings, the thumbnail cache, folder listing cache and the search
//! index.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(dead_code)]

mod app;
mod archive;
mod db;
mod events;
mod fs;
mod i18n;
mod imaging;
mod index;
mod model;
mod platform;
mod preview;
mod search;
mod settings;
mod tab;
mod compress;
mod deepsearch;
mod folderthumbs;
mod thumbs;
mod updater;
mod ui;
mod util;

use std::path::PathBuf;
use std::time::Duration;

struct Shell {
    app: app::App,
    last_geometry: Option<([f32; 2], bool)>,
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(windows)]
        if !self.app.first_frame_done {
            use raw_window_handle::HasWindowHandle;
            if let Ok(h) = _frame.window_handle() {
                if let raw_window_handle::RawWindowHandle::Win32(w) = h.as_raw() {
                    platform::set_main_window(w.hwnd.get());
                }
            }
        }
        let app = &mut self.app;
        app.apply_theme(&ctx);
        #[cfg(windows)]
        platform::apply_window_appearance(app.s.material, app.s.corner_style, app.is_dark(&ctx));
        ui::widgets::set_pal(app.pal, app.s.corner_style);
        if (ctx.zoom_factor() - app.s.ui_scale).abs() > 0.001 {
            ctx.set_zoom_factor(app.s.ui_scale);
        }
        app.process_events(&ctx);
        thumbs::begin_frame();
        ui::titlebar::resize_handles(&ctx);
        app.handle_keys(&ctx);
        app.run_cmds(&ctx);

        ui::root(app, ui);
        ui::dialogs::show(app, &ctx);
        ui::palette::show(app, &ctx);
        ui::dialogs::progress(app, &ctx);
        ui::dialogs::toasts(app, &ctx);
        ui::dialogs::drag_ghost(app, &ctx);
        native_drag_out(&ctx);
        app.run_cmds(&ctx);

        // Remember window size / maximized state.
        let (size, maximized) = ctx.input(|i| {
            let vp = i.viewport();
            (
                vp.inner_rect.map(|r| [r.width(), r.height()]),
                vp.maximized.unwrap_or(false),
            )
        });
        if let Some(size) = size {
            let geo = (size, maximized);
            if self.last_geometry != Some(geo) {
                if self.last_geometry.is_some() {
                    if !maximized {
                        app.s.window_size = Some(size);
                    }
                    app.s.maximized = maximized;
                    app.mark_settings_dirty();
                }
                self.last_geometry = Some(geo);
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            app.save_settings();
            fs::ops::release_jobs_on_exit();
            db::flush();
        }
        if !app.first_frame_done {
            app.first_frame_done = true;
            if std::env::var_os("FEN_STARTUP_TIMING").is_some() {
                eprintln!("first frame after {:?}", app.started.elapsed());
            }
        }
        // Light periodic refresh while background work is visible.
        if app.tab().loading {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    #[cfg(feature = "glow")]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.app.save_settings();
        fs::ops::release_jobs_on_exit();
        db::flush();
    }

    #[cfg(not(feature = "glow"))]
    fn on_exit(&mut self) {
        self.app.save_settings();
        fs::ops::release_jobs_on_exit();
        db::flush();
    }

    /// Clipboard shortcuts are delivered as plain key events (so Ctrl+V works
    /// even when the clipboard holds files, not text). Text fields still get
    /// Copy / Cut / Paste: we translate the keys for them here.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // The native drag swallowed the mouse-up: tell egui the button is released.
        if RELEASE_AFTER_DRAG.swap(false, std::sync::atomic::Ordering::Relaxed) {
            let pos = ctx.input(|i| i.pointer.latest_pos()).unwrap_or_default();
            raw.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            });
        }
        if !ctx.egui_wants_keyboard_input() {
            return;
        }
        let events = std::mem::take(&mut raw.events);
        for ev in events {
            match &ev {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.command && !modifiers.alt && !modifiers.shift => match key {
                    egui::Key::C => raw.events.push(egui::Event::Copy),
                    egui::Key::X => raw.events.push(egui::Event::Cut),
                    egui::Key::V => {
                        if let Some(text) = arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok()) {
                            let text = text.replace("\r\n", "\n");
                            if !text.is_empty() {
                                raw.events.push(egui::Event::Paste(text));
                            }
                        }
                    }
                    _ => raw.events.push(ev),
                },
                _ => raw.events.push(ev),
            }
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.app.pal.bg.to_normalized_gamma_f32()
    }
}

/// The window/taskbar icon, drawn procedurally (no asset files needed).
fn app_icon() -> egui::IconData {
    let n = 64usize;
    let mut rgba = vec![0u8; n * n * 4];
    let inside_round = |x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32| -> bool {
        let cx = x.clamp(x0 + r, x1 - r);
        let cy = y.clamp(y0 + r, y1 - r);
        (x - cx).powi(2) + (y - cy).powi(2) <= r * r
    };
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let i = (y * n + x) * 4;
            let mut c: Option<[u8; 4]> = None;
            if inside_round(fx, fy, 2.0, 2.0, 62.0, 62.0, 14.0) {
                c = Some([0x0B, 0x57, 0xD0, 255]);
            }
            // folder back + tab
            if inside_round(fx, fy, 12.0, 16.0, 32.0, 28.0, 3.0) || inside_round(fx, fy, 12.0, 20.0, 52.0, 48.0, 4.0) {
                c = Some([0xD9, 0x9A, 0x00, 255]);
            }
            // folder front
            if inside_round(fx, fy, 12.0, 25.0, 52.0, 48.0, 4.0) {
                c = Some([0xFF, 0xC8, 0x3D, 255]);
            }
            if let Some(c) = c {
                rgba[i..i + 4].copy_from_slice(&c);
            }
        }
    }
    egui::IconData {
        rgba,
        width: n as u32,
        height: n as u32,
    }
}

/// Start location from the command line, accepting Explorer's syntax too:
/// `folder`, `file` (opens its folder and selects it), `/select,file`,
/// `/e,folder`, `/root,folder`, `/n`.
fn start_arg(args: &[std::ffi::OsString]) -> Option<PathBuf> {
    for a in args.iter().skip(1) {
        let s = a.to_string_lossy();
        let s = s.trim().trim_matches('"');
        let lower = s.to_ascii_lowercase();
        if lower == "/select" || lower == "/select," {
            continue; // the next argument is the file to select
        }
        if let Some(rest) = ["/select,", "/e,", "/root,", "/n,"].iter().find_map(|p| lower.starts_with(p).then(|| &s[p.len()..])) {
            let rest = rest.trim().trim_matches('"');
            if !rest.is_empty() {
                return Some(PathBuf::from(rest));
            }
            continue;
        }
        // Bare switches ("/n", "/e"): not paths (no separator after the slash).
        let is_switch = s.starts_with('/') && s.len() <= 8 && !s[1..].contains(['/', '\\']);
        if s.is_empty() || is_switch {
            continue;
        }
        return Some(PathBuf::from(s));
    }
    None
}

fn main() -> eframe::Result {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    // Elevated helper (default file manager for every user): do it and exit.
    let str_args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    if let Some(code) = platform::elevated_entry(&str_args) {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if str_args.iter().any(|a| a == "--set-default") {
        let code = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| platform::set_default_file_manager_in(&exe, platform::DefaultScope::User));
        match code { Ok(()) => std::process::exit(0), Err(e) => { eprintln!("{e}"); std::process::exit(1); } }
    }
    #[cfg(windows)]
    if str_args.iter().any(|a| a == "--restore-default") {
        let machine_registered = platform::default_file_manager()
            .is_some_and(|(_, scope)| scope == platform::DefaultScope::Machine);
        let machine_result = if machine_registered {
            platform::run_elevated("--fen-restore-machine")
        } else { Ok(()) };
        let user_result = platform::restore_windows_explorer_in(platform::DefaultScope::User);
        match (machine_result, user_result) {
            (Ok(()), Ok(())) => std::process::exit(0),
            (a, b) => {
                if let Err(e) = a { eprintln!("Machine-wide restore failed: {e}"); }
                if let Err(e) = b { eprintln!("Per-user restore failed: {e}"); }
                std::process::exit(1);
            }
        }
    }
    // Virtual folders (Control Panel...) sent by the Folder verb: Explorer's job.
    if platform::forward_to_explorer(&args) {
        return Ok(());
    }
    let start: Option<PathBuf> = start_arg(&args);
    if let Err(e) = db::init() {
        eprintln!("database unavailable: {e}");
    }
    let s = settings::Settings::load();
    let size = s.window_size.unwrap_or([1280.0, 780.0]);
    let viewport = egui::ViewportBuilder::default()
        .with_title("MyExplorer")
        .with_app_id("MyExplorer")
        .with_inner_size(size)
        .with_min_inner_size([680.0, 420.0])
        .with_decorations(false)
        .with_transparent(true)
        .with_maximized(s.maximized)
        .with_drag_and_drop(true)
        .with_icon(app_icon());
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        persist_window: false,
        clipboard_shortcuts: false,
        ..Default::default()
    };
    eframe::run_native(
        "MyExplorer",
        options,
        Box::new(move |cc| {
            Ok(Box::new(Shell {
                app: app::App::new(&cc.egui_ctx, start),
                last_geometry: None,
            }))
        }),
    )
}

static RELEASE_AFTER_DRAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// An internal drag (files) that leaves the window becomes a native drag, so
/// files can be dropped on other applications (browser upload, mail, other
/// Explorer windows), like Windows Explorer.
fn native_drag_out(ctx: &egui::Context) {
    if !platform::has_native_drag() {
        return;
    }
    let Some(payload) = egui::DragAndDrop::payload::<app::DragPayload>(ctx) else { return };
    let (down, hover, latest) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.hover_pos(), i.pointer.latest_pos()));
    let inside = ctx.content_rect().shrink(2.0);
    let outside = hover.is_none() || latest.is_some_and(|p| !inside.contains(p));
    if !(down && outside) || payload.paths.is_empty() {
        return;
    }
    let paths = payload.paths.clone();
    egui::DragAndDrop::clear_payload(ctx);
    ctx.stop_dragging();
    platform::start_native_drag(&paths); // modal until dropped / cancelled
    RELEASE_AFTER_DRAG.store(true, std::sync::atomic::Ordering::Relaxed);
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::start_arg;
    use std::path::PathBuf;

    fn args(v: &[&str]) -> Vec<std::ffi::OsString> {
        std::iter::once("app").chain(v.iter().copied()).map(Into::into).collect()
    }

    #[test]
    fn explorer_style_arguments() {
        assert_eq!(start_arg(&args(&[])), None);
        assert_eq!(start_arg(&args(&[r"C:\Users"])), Some(PathBuf::from(r"C:\Users")));
        assert_eq!(start_arg(&args(&[r#""C:\Users\a b""#])), Some(PathBuf::from(r"C:\Users\a b")));
        assert_eq!(start_arg(&args(&[r"/select,C:\d\f.zip"])), Some(PathBuf::from(r"C:\d\f.zip")));
        assert_eq!(start_arg(&args(&["/select", r"C:\d\f.zip"])), Some(PathBuf::from(r"C:\d\f.zip")));
        assert_eq!(start_arg(&args(&["/n", r"/e,C:\x"])), Some(PathBuf::from(r"C:\x")));
        assert_eq!(start_arg(&args(&["/tmp/dir"])), Some(PathBuf::from("/tmp/dir")));
        assert_eq!(start_arg(&args(&["/select,/tmp/a.txt"])), Some(PathBuf::from("/tmp/a.txt")));
    }
}
