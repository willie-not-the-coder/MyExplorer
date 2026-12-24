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
mod disk_analyzer;
mod thumbs;
mod updater;
mod ui;
mod util;
mod startup;

use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Shell {
    app: app::App,
    last_geometry: Option<([f32; 2], bool)>,
    window_handle_set: bool,
    last_appearance: Option<(settings::WindowEffectSettings, settings::CornerStyle, bool)>,
    /// A file Ctrl+V captured before egui consumes the raw input. It is
    /// dispatched once after this frame has recalculated the active text focus.
    pending_file_paste: bool,
    /// Keep the provisional native frame hidden until one complete themed
    /// frame and the HWND style/backdrop state are confirmed.
    window_revealed: bool,
    themed_frames: u8,
    /// Brief opaque cover fades away after the first correctly themed paint.
    launch_fade_started: Option<Instant>,
    /// The initial transparent flag is already installed by ViewportBuilder.
    /// Runtime changes are deferred one frame so winit can apply the viewport
    /// command before DWM/titlebar styles are reasserted.
    viewport_transparent: bool,
    native_appearance_pending: bool,
    last_window_state: Option<bool>,
}

fn persisted_window_size(inner_rect: Option<egui::Rect>, zoom_factor: f32) -> Option<[f32; 2]> {
    // Viewport dimensions follow egui's zoom; the native window builder does not.
    inner_rect.map(|rect| [rect.width() * zoom_factor, rect.height() * zoom_factor])
}

/// Rename mode takes precedence over Explorer's file clipboard shortcuts,
/// even when a context menu temporarily owns the pointer focus.
fn text_editor_owns_shortcuts(text_focus: bool, rename_active: bool, egui_wants_input: bool) -> bool {
    text_focus || rename_active || egui_wants_input
}

fn file_paste_is_allowed(has_file_clipboard: bool, rename_active: bool) -> bool {
    has_file_clipboard && !rename_active
}

/// A real file clipboard uses CF_HDROP, not a text Event::Paste. Detect the
/// physical logical shortcut so the UI can route it after current-frame focus.
fn is_file_paste_shortcut(event: &egui::Event, has_file_clipboard: bool) -> bool {
    has_file_clipboard
        && matches!(
            event,
            egui::Event::Key {
                key: egui::Key::V,
                pressed: true,
                modifiers,
                ..
            } if (modifiers.command || modifiers.ctrl || modifiers.mac_cmd)
                && !modifiers.alt
                && !modifiers.shift
        )
}

/// A repeat is swallowed with the original shortcut, but never starts a second
/// filesystem transfer while the user is holding Ctrl+V.
fn is_initial_file_paste_shortcut(event: &egui::Event, has_file_clipboard: bool) -> bool {
    has_file_clipboard
        && matches!(
            event,
            egui::Event::Key {
                key: egui::Key::V,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } if (modifiers.command || modifiers.ctrl || modifiers.mac_cmd)
                && !modifiers.alt
                && !modifiers.shift
        )
}

/// Capture a native file-paste request at the raw-input boundary. A real
/// Windows CF_HDROP clipboard is a filesystem payload, not text; it takes
/// priority over egui's broad keyboard-focus hint. Text-only Ctrl+V is left
/// entirely to egui and the focused editor.
fn capture_file_paste_events(
    events: &mut Vec<egui::Event>,
    has_file_clipboard: bool,
    native_chord_pressed: bool,
) -> bool {
    if !has_file_clipboard {
        return false;
    }

    let has_v_keydown = events.iter().any(|event| matches!(
        event,
        egui::Event::Key { key: egui::Key::V, pressed: true, .. }
    ));
    let native_keydown = |event: &egui::Event| {
        native_chord_pressed && matches!(
            event,
            egui::Event::Key {
                key: egui::Key::V,
                pressed: true,
                modifiers,
                ..
            } if !modifiers.alt && !modifiers.shift
        )
    };
    let is_file_keydown = |event: &egui::Event| {
        is_file_paste_shortcut(event, true) || native_keydown(event)
    };
    let has_file_keydown = events.iter().any(|event| is_file_keydown(event));
    let has_initial_file_keydown = events.iter().any(|event| {
        is_initial_file_paste_shortcut(event, true)
            || (native_chord_pressed && matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::V,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if !modifiers.alt && !modifiers.shift
            ))
    });
    let has_paste_event = events.iter().any(|event| matches!(event, egui::Event::Paste(_)));

    // Some platform integrations emit both the physical Ctrl/Command+V key
    // event and a synthesized egui Paste event for the same gesture. The
    // native Win32 chord poll is also authoritative when egui drops modifier
    // bits or omits the V keydown entirely. Consume both halves, and dispatch
    // only one request for the rising edge. Modified V shortcuts are preserved.
    let consume_paste_event = has_file_keydown || native_chord_pressed
        || (has_paste_event && !has_v_keydown);
    events.retain(|event| {
        if is_file_keydown(event) {
            return false; // swallow both the initial press and auto-repeat
        }
        if consume_paste_event && matches!(event, egui::Event::Paste(_)) {
            return false;
        }
        true
    });

    has_initial_file_keydown
        || native_chord_pressed
        || (has_paste_event && !has_v_keydown && !has_file_keydown)
}

#[cfg(test)]
mod file_paste_shortcut_tests {
    use super::{
        capture_file_paste_events, file_paste_is_allowed, is_file_paste_shortcut,
        is_initial_file_paste_shortcut, text_editor_owns_shortcuts,
    };
    use egui::{Event, Key, Modifiers};

    fn ctrl_v(modifiers: Modifiers, repeat: bool) -> Event {
        Event::Key {
            key: Key::V,
            physical_key: Some(Key::V),
            pressed: true,
            repeat,
            modifiers,
        }
    }

    #[test]
    fn rename_editor_owns_clipboard_shortcuts_even_when_focus_latch_is_stale() {
        assert!(text_editor_owns_shortcuts(false, true, false));
        assert!(!file_paste_is_allowed(true, true));
        assert!(file_paste_is_allowed(true, false));
    }

    #[test]
    fn captures_windows_control_v_even_without_egui_command_alias() {
        let control_only = Modifiers { ctrl: true, command: false, ..Modifiers::default() };
        let mut events = vec![ctrl_v(control_only, false)];
        assert!(capture_file_paste_events(&mut events, true, false));
        assert!(events.is_empty());
    }

    #[test]
    fn captures_windows_control_v_for_file_clipboard() {
        let control = Modifiers { ctrl: true, command: true, ..Modifiers::default() };
        assert!(is_file_paste_shortcut(&ctrl_v(control, false), true));
        assert!(is_initial_file_paste_shortcut(&ctrl_v(control, false), true));
    }

    #[test]
    fn captures_mac_command_v_for_file_clipboard() {
        let command_only = Modifiers { mac_cmd: true, ..Modifiers::default() };
        let mut events = vec![ctrl_v(command_only, false)];
        assert!(capture_file_paste_events(&mut events, true, false));
        assert!(events.is_empty());
    }

    #[test]
    fn repeated_file_paste_keydown_is_swallowed_without_a_second_transfer() {
        let repeat = ctrl_v(Modifiers::COMMAND, true);
        assert!(is_file_paste_shortcut(&repeat, true));
        assert!(!is_initial_file_paste_shortcut(&repeat, true));
        let mut events = vec![repeat];
        assert!(!capture_file_paste_events(&mut events, true, false));
        assert!(events.is_empty());
    }

    #[test]
    fn paste_event_without_a_keydown_queues_one_file_transfer() {
        let mut events = vec![Event::Paste("ignored path text".into())];
        assert!(capture_file_paste_events(&mut events, true, false));
        assert!(events.is_empty());
    }

    #[test]
    fn keydown_and_paste_event_are_coalesced_into_one_request() {
        let mut events = vec![
            ctrl_v(Modifiers::COMMAND, false),
            Event::Paste("ignored path text".into()),
        ];
        assert!(capture_file_paste_events(&mut events, true, false));
        assert!(events.is_empty());
    }

    #[test]
    fn repeated_keydown_and_paste_event_are_consumed_without_second_transfer() {
        let mut events = vec![
            ctrl_v(Modifiers::COMMAND, true),
            Event::Paste("duplicate synthesized paste".into()),
        ];
        assert!(!capture_file_paste_events(&mut events, true, false));
        assert!(events.is_empty());
    }

    #[test]
    fn modified_paste_is_not_captured_or_removed() {
        let control_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let mut events = vec![
            ctrl_v(control_shift, false),
            Event::Paste("leave modified paste alone".into()),
        ];
        assert!(!capture_file_paste_events(&mut events, true, false));
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn file_clipboard_payload_is_captured_even_when_egui_reports_keyboard_focus() {
        // The helper intentionally has no generic egui-focus gate: CF_HDROP is
        // a file operation and not a string that TextEdit can paste.
        let mut events = vec![ctrl_v(Modifiers::COMMAND, false)];
        assert!(capture_file_paste_events(&mut events, true, false));
        assert!(events.is_empty());
    }

    #[test]
    fn native_chord_fallback_captures_v_when_egui_drops_modifier_bits() {
        let mut events = vec![
            ctrl_v(Modifiers::default(), false),
            Event::Paste("synthesized duplicate".into()),
        ];
        assert!(capture_file_paste_events(&mut events, true, true));
        assert!(events.is_empty());
    }

    #[test]
    fn native_chord_fallback_captures_even_when_egui_omits_key_and_paste_events() {
        let mut events = Vec::new();
        assert!(capture_file_paste_events(&mut events, true, true));
        assert!(events.is_empty());
    }

    #[test]
    fn native_chord_fallback_preserves_shift_and_alt_shortcuts() {
        let mut events = vec![
            ctrl_v(Modifiers::COMMAND | Modifiers::SHIFT, false),
            Event::Paste("modified shortcut".into()),
        ];
        assert!(!capture_file_paste_events(&mut events, true, false));
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn does_not_capture_text_only_clipboard() {
        let mut events = vec![ctrl_v(Modifiers::COMMAND, false), Event::Paste("text".into())];
        assert!(!capture_file_paste_events(&mut events, false, false));
        assert_eq!(events.len(), 2);
    }
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let first_frame = !self.app.first_frame_done;
        if first_frame {
            startup::log("first frame: begin");
        }
        #[cfg(windows)]
        if !self.window_handle_set {
            use raw_window_handle::HasWindowHandle;
            if let Ok(h) = _frame.window_handle() {
                if let raw_window_handle::RawWindowHandle::Win32(w) = h.as_raw() {
                    platform::set_main_window(w.hwnd.get());
                    self.window_handle_set = true;
                    startup::log("native window handle initialized");
                }
            }
        }
        let app = &mut self.app;
        app.apply_theme(&ctx);
        #[cfg(windows)]
        {
            let dark = app.is_dark(&ctx);
            let appearance = (app.s.window_effect(dark), app.s.corner_style, dark);
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            let window_state = maximized;
            let desired_transparency = appearance.0.mode != settings::WindowEffectMode::Disabled;

            if self.window_handle_set {
                // Changing eframe's transparent swapchain can touch Win32
                // styles. Let the queued viewport command land at the end of
                // this frame, then reapply Flutter-Acrylic and the custom
                // caption on the next frame.
                if desired_transparency != self.viewport_transparent {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Transparent(desired_transparency));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
                    self.viewport_transparent = desired_transparency;
                    self.native_appearance_pending = true;
                    startup::log(format!(
                        "window-effect swapchain transition queued: mode={:?}, transparent={desired_transparency}; HWND effect will be reapplied next frame",
                        appearance.0.mode
                    ));
                    ctx.request_repaint();
                } else if self.native_appearance_pending {
                    platform::apply_window_effect(appearance.0, appearance.2, appearance.1, maximized);
                    self.last_appearance = Some(appearance);
                    self.last_window_state = Some(window_state);
                    self.native_appearance_pending = false;
                    startup::log(format!(
                        "Flutter Acrylic effect reapplied after viewport transition: mode={:?}, maximized={maximized}",
                        appearance.0.mode
                    ));
                } else {
                    let appearance_changed = self.last_appearance != Some(appearance);
                    let state_changed = self.last_window_state != Some(window_state);
                    let style_repair = !platform::custom_titlebar_ready();
                    if appearance_changed {
                        // Expensive DWM/AccentPolicy work is required only
                        // when the selected effect, color scheme or corners
                        // actually change, not when the window is maximized.
                        platform::apply_window_effect(appearance.0, appearance.2, appearance.1, maximized);
                        self.last_appearance = Some(appearance);
                        self.last_window_state = Some(window_state);
                        startup::log(format!(
                            "Flutter Acrylic effect applied: mode={:?}, maximized={maximized}",
                            appearance.0.mode
                        ));
                    } else if state_changed || style_repair {
                        // Window-state transitions use a narrow style/work-
                        // area sync. The WM_GETMINMAXINFO subclass retains
                        // taskbar-safe maximize bounds; this avoids clearing
                        // and rebuilding the active DWM backdrop mid-animation.
                        platform::sync_window_state(maximized);
                        self.last_appearance = Some(appearance);
                        self.last_window_state = Some(window_state);
                        if style_repair {
                            self.themed_frames = 0;
                        }
                        startup::log(format!(
                            "native window state synchronized: state_changed={state_changed}, style_repair={style_repair}, maximized={maximized}"
                        ));
                    }
                }
            }
        }
        ui::widgets::set_pal(app.pal, app.s.corner_style);
        if (ctx.zoom_factor() - app.s.ui_scale).abs() > 0.001 {
            ctx.set_zoom_factor(app.s.ui_scale);
        }
        app.process_events(&ctx);
        if first_frame { startup::log("first frame: events processed"); }
        thumbs::begin_frame();
        ui::titlebar::resize_handles(&ctx);

        // Paint controls before dispatching shortcuts so egui's focus state
        // reflects clicks in this frame. This prevents stale TextEdit focus
        // from swallowing file operations such as Ctrl+V or Ctrl+Z.
        app.text_input_focused = false;
        app.drop_hover_target = None;
        ui::root(app, ui);
        app.advance_file_drag(&ctx);
        if first_frame { startup::log("first frame: root explorer UI painted"); }
        // General shortcuts are dispatched after the current frame has set
        // text_input_focused. File Ctrl+V itself was captured at raw-input time
        // and is now dispatched once, after this same fresh focus calculation.
        app.handle_keys(&ctx);
        if std::mem::take(&mut self.pending_file_paste) {
            let text_editor_active = app.text_input_focused || app.tab().rename.is_some();
            let can_paste = !text_editor_active
                && app.dialog.is_none()
                && app.conflict.is_none()
                && app.palette.is_none()
                && app.tab().loc.target_dir().is_some();
            if can_paste {
                app.cmds.retain(|command| !matches!(command, app::Cmd::Paste));
                startup::log("Ctrl+V: captured CF_HDROP/local file payload; queued one post-focus Cmd::Paste");
                app.cmds.push(app::Cmd::Paste);
            } else {
                startup::log("Ctrl+V: file paste suppressed by modal UI or non-filesystem location");
            }
        }
        app.run_cmds(&ctx);
        // Invoke the native menu only after MyExplorer's popup was dismissed
        // and the current frame has closed it.
        let native_menu_pending = app.native_menu_pending.take();
        if let Some(paths) = native_menu_pending {
            if let Err(error) = platform::show_native_context_menu(&paths) {
                app.error(i18n::t("Error"), error);
            }
            // Native shell verbs can rename, move or delete the selected
            // items. Refresh every open tab showing this directory, as the
            // previous synchronous Cmd::NativeMenu path did.
            app.mark_active_directory_dirty();
        }
        ui::dialogs::show(app, &ctx);
        ui::palette::show(app, &ctx);
        ui::dialogs::progress(app, &ctx);
        ui::dialogs::toasts(app, &ctx);
        ui::dialogs::drag_ghost(app, &ctx);
        if first_frame { startup::log("first frame: dialogs and overlays painted"); }
        native_drag_out(app, &ctx);
        app.run_cmds(&ctx);

        // Keep the native viewport hidden until one complete app frame has
        // confirmed the saved palette, window state, DWM backdrop and borderless
        // caption style. A short cover masks the compositor's first transition;
        // the window becomes interactive immediately after this first frame.
        if !self.window_revealed {
            #[cfg(windows)]
            let native_ready = {
                let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                let dark = app.is_dark(&ctx);
                let appearance = (app.s.window_effect(dark), app.s.corner_style, dark);
                self.window_handle_set
                    && app.first_frame_done
                    && self.last_appearance == Some(appearance)
                    && self.last_window_state == Some(maximized)
                    && !self.native_appearance_pending
                    && platform::custom_titlebar_ready()
            };
            #[cfg(not(windows))]
            let native_ready = app.first_frame_done;

            if native_ready {
                self.themed_frames = self.themed_frames.saturating_add(1);
            } else {
                self.themed_frames = 0;
            }
            if self.themed_frames >= 1 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                self.window_revealed = true;
                self.launch_fade_started = Some(Instant::now());
                startup::log(format!(
                    "initial window revealed after first confirmed themed frame: {:?}",
                    app.started.elapsed()
                ));
            } else {
                // A hidden viewport does not receive continuous OS paint
                // requests. Explicitly schedule the confirmation frame.
                ctx.request_repaint();
            }
        }

        // A short theme-colored cover prevents any transient compositor
        // frame from flashing through as the native window becomes visible.
        // It fades out with an ease-out curve and does not block app startup.
        if let Some(started) = self.launch_fade_started {
            let duration = Duration::from_millis(140);
            let progress = (started.elapsed().as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0);
            if progress >= 1.0 {
                self.launch_fade_started = None;
            } else {
                let alpha = ((1.0 - progress).powi(3) * 255.0).round() as u8;
                let cover = app.pal.surface;
                let color = egui::Color32::from_rgba_unmultiplied(
                    cover.r(), cover.g(), cover.b(), alpha,
                );
                let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("launch-fade-cover"));
                ctx.layer_painter(layer).rect_filled(ctx.content_rect(), 0.0, color);
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        }

        // AccentPolicy modes expose the HWND surface, so give the entire
        // window a stronger client-drawn edge against both light and dark
        // backdrops. Keep this above dialogs and the launch cover.
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        // Windows 10 has no documented DWM outer-corner preference. A
        // client-painted rounded outline on its rectangular HWND creates the
        // conspicuous "drawn-in" corner arcs users reported for every native
        // AccentPolicy effect. Do not fake the outer window silhouette there:
        // keep the effect surface clean and let Windows 10 retain square HWND
        // bounds. Windows 11 gets its antialiased outer corners from DWM.
        if !maximized
            && app.pal.window_surface == egui::Color32::TRANSPARENT
            && platform::is_windows_11_or_later()
        {
            let border_rect = ctx.content_rect().shrink(0.75);
            let border_radius = ui::theme::corner_radius(app.s.corner_style, 12);
            let border_layer = egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("native-window-effect-border"),
            );
            ctx.layer_painter(border_layer).rect_stroke(
                border_rect,
                border_radius,
                egui::Stroke::new(1.5, app.pal.outline),
                egui::StrokeKind::Inside,
            );
        }

        // Remember window size / maximized state.
        let zoom_factor = ctx.zoom_factor();
        let (size, maximized) = ctx.input(|i| {
            let vp = i.viewport();
            (
                persisted_window_size(vp.inner_rect, zoom_factor),
                vp.maximized.unwrap_or(false),
            )
        });
        if let Some(size) = size {
            let geo = (size, maximized);
            if self.last_geometry != Some(geo) {
                let mut changed = false;
                if !maximized && app.s.window_size != Some(size) {
                    app.s.window_size = Some(size);
                    changed = true;
                }
                if app.s.maximized != maximized {
                    app.s.maximized = maximized;
                    changed = true;
                }
                if changed {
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
            startup::log(format!("first frame completed after {:?}", app.started.elapsed()));
            if std::env::var_os("MYEXPLORER_STARTUP_TIMING").is_some() {
                eprintln!("first frame after {:?}", app.started.elapsed());
            }
        }
        // Light periodic refresh while background work is visible.
        if app.tab().loading {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        startup::log("eframe on_exit entered");
        self.app.save_settings();
        fs::ops::release_jobs_on_exit();
        db::flush();
    }

    /// Capture CF_HDROP file shortcuts before egui consumes their key events.
    /// Shell::ui dispatches the saved request after the current frame refreshes
    /// text-editor focus, preventing both lost shortcuts and duplicate paste.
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

        // Capture file clipboard gestures independently from egui's broad
        // keyboard-focus hint. A CF_HDROP payload remains a filesystem
        // operation when an ordinary text-focus latch is stale; inline rename
        // is the deliberate exception and always keeps text-editor priority.
        let text_focus_before_frame = self.app.text_input_focused;
        let rename_active = self.app.tabs.get(self.app.active).is_some_and(|tab| tab.rename.is_some());
        let egui_text_focus_before_frame = ctx.egui_wants_keyboard_input();
        // Treat rename as a text editor even during the frame where a context
        // menu temporarily owns pointer focus. This routes Ctrl+C/Ctrl+X/Ctrl+V
        // to egui's text-edit events instead of the file-operation commands.
        let wants_text_input = text_editor_owns_shortcuts(
            text_focus_before_frame,
            rename_active,
            egui_text_focus_before_frame,
        );
        // Rename is an explicit text-editing mode. Do not steal Ctrl+V for a
        // CF_HDROP file transfer while the inline name editor is active.
        let has_file_clipboard = file_paste_is_allowed(
            !rename_active && self.app.has_current_file_clipboard(),
            rename_active,
        );
        let raw_v_keydown = raw.events.iter().any(|event| matches!(
            event,
            egui::Event::Key { key: egui::Key::V, pressed: true, .. }
        ));
        let mut events = std::mem::take(&mut raw.events);
        // Poll every frame so the native chord edge latch is reset on key-up
        // even when the clipboard changes between gestures. This path is
        // HWND-scoped and cannot react to Ctrl+V in another application.
        let native_file_paste = platform::native_file_paste_shortcut_pressed(has_file_clipboard);
        let captured_file_paste = capture_file_paste_events(
            &mut events, has_file_clipboard, native_file_paste,
        );
        if raw_v_keydown {
            startup::log(format!(
                "Ctrl+V raw event: file_source={has_file_clipboard}; text_focus={text_focus_before_frame}; native_edge={native_file_paste}"
            ));
        }
        if captured_file_paste || native_file_paste {
            self.pending_file_paste = true;
            ctx.request_repaint();
            startup::log(format!(
                "Ctrl+V: file paste captured; source_available={has_file_clipboard}; event_capture={captured_file_paste}; native_fallback={native_file_paste}; previous_text_focus={text_focus_before_frame}"
            ));
        }
        let incoming_has_text_paste = events.iter().any(|event| matches!(event, egui::Event::Paste(_)));
        for ev in events {
            if let egui::Event::Key { key: egui::Key::V, pressed: true, repeat: false, modifiers, .. } = &ev {
                if modifiers.ctrl || modifiers.command || modifiers.mac_cmd {
                    startup::log(format!(
                        "Ctrl+V native key observed: ctrl={} command={} mac_cmd={} CF_HDROP_or_local_files={} text_focus_before_frame={}",
                        modifiers.ctrl, modifiers.command, modifiers.mac_cmd,
                        has_file_clipboard, wants_text_input
                    ));
                }
            }
            // Do not synthesize a textual representation for CF_HDROP. The
            // file-paste helper already consumed the matching key/Paste event;
            // modified combinations not recognized as file-paste stay intact.
            if has_file_clipboard && matches!(&ev, egui::Event::Paste(_)) {
                raw.events.push(ev);
                continue;
            }

            match &ev {
                egui::Event::Key { key, pressed: true, modifiers, .. }
                    if wants_text_input
                        && !has_file_clipboard
                        && (modifiers.ctrl || modifiers.command || modifiers.mac_cmd)
                        && !modifiers.alt
                        && !modifiers.shift =>
                {
                    match key {
                        egui::Key::C => raw.events.push(egui::Event::Copy),
                        egui::Key::X => raw.events.push(egui::Event::Cut),
                        egui::Key::V => {
                            let text = arboard::Clipboard::new()
                                .ok()
                                .and_then(|mut clipboard| clipboard.get_text().ok())
                                .filter(|text| !text.is_empty())
                                .map(|text| text.replace("\r\n", "\n"));
                            if let Some(text) = text.filter(|_| !incoming_has_text_paste) {
                                raw.events.push(egui::Event::Paste(text));
                            } else {
                                raw.events.push(ev);
                            }
                        }
                        _ => raw.events.push(ev),
                    }
                }
                _ => raw.events.push(ev),
            }
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Flutter-Acrylic is a single HWND background effect. Clear the
        // window only when its active theme profile is enabled; root UI
        // surfaces are then transparent while controls retain normal colors.
        if self.app.pal.window_surface == egui::Color32::TRANSPARENT {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            self.app.pal.bg.to_normalized_gamma_f32()
        }
    }
}

/// The window/taskbar icon, drawn procedurally (no asset files needed).
fn app_icon() -> egui::IconData {
    // Use the same multi-resolution artwork embedded into the PE resources by
    // build.rs, so taskbar/window identity matches the file and shortcut icon.
    const PRODUCT_ICO: &[u8] = include_bytes!("../../../res/MyExplorer.ico");
    if let Ok(decoded) = image::load_from_memory_with_format(PRODUCT_ICO, image::ImageFormat::Ico) {
        let rgba = decoded.into_rgba8();
        startup::log(format!("window icon decoded from bundled ICO: {}x{}", rgba.width(), rgba.height()));
        return egui::IconData {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        };
    }
    startup::log("product ICO could not be decoded; using the procedural fallback icon");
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
        if lower == "--this-pc" {
            return Some(PathBuf::from("::thispc"));
        }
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

#[cfg(windows)]
fn set_windows_app_user_model_id() {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    let app_id: Vec<u16> = "MyExplorer.Desktop".encode_utf16().chain(std::iter::once(0)).collect();
    match unsafe { SetCurrentProcessExplicitAppUserModelID(PCWSTR::from_raw(app_id.as_ptr())) } {
        Ok(()) => startup::log("Windows AppUserModelID set to MyExplorer.Desktop"),
        Err(error) => startup::log(format!("could not set Windows AppUserModelID: {error}")),
    }
}

fn main() -> eframe::Result {
    startup::install_panic_hook();
    // OLE drag-and-drop requires an STA on the thread that owns the UI loop.
    // Keep this guard alive until eframe exits; individual drag sessions take
    // a balanced nested OleInitialize reference.
    #[cfg(windows)]
    let _ole_sta = platform::initialize_ole_sta();
    #[cfg(windows)]
    set_windows_app_user_model_id();
    startup::log(format!("process start; version={}; args_count={}", env!("CARGO_PKG_VERSION"), std::env::args_os().count()));
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    startup::log(format!("executable={:?}; current_dir={:?}", std::env::current_exe().ok(), std::env::current_dir().ok()));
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
            platform::run_elevated("--myexplorer-restore-machine")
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
    if platform::forward_to_explorer(&args) {
        startup::log("virtual-folder request forwarded to Windows Explorer");
        return Ok(());
    }
    let start: Option<PathBuf> = start_arg(&args);
    startup::log("database initialization started");
    let db_started = std::time::Instant::now();
    match db::init() {
        Ok(()) => startup::log(format!("database initialization completed in {:?}", db_started.elapsed())),
        Err(e) => {
            startup::log(format!("database initialization failed; continuing without persistence: {e}"));
            eprintln!("database unavailable: {e}");
        }
    }
    let settings_started = std::time::Instant::now();
    let s = settings::Settings::load();
    let initial_dark = match s.theme {
        settings::ThemePref::Dark => true,
        settings::ThemePref::Light => false,
        settings::ThemePref::Default => platform::system_dark_theme().unwrap_or(false),
    };
    let initial_effect = s.window_effect(initial_dark);
    startup::log(format!(
        "settings load completed in {:?}; corner_style={:?}; dark_effect={:?}; light_effect={:?}",
        settings_started.elapsed(), s.corner_style, s.dark_window_effect.mode, s.light_window_effect.mode
    ));
    let size = s.window_size.unwrap_or([1280.0, 780.0]);
    let transparent_window = cfg!(windows) && initial_effect.mode != settings::WindowEffectMode::Disabled;
    startup::log(format!("window creation config: transparent={transparent_window}; effect={:?}; dark={initial_dark}", initial_effect.mode));
    let viewport = egui::ViewportBuilder::default()
        .with_title("MyExplorer")
        .with_app_id("MyExplorer.Desktop")
        .with_inner_size(size)
        .with_min_inner_size([680.0, 420.0])
        .with_decorations(false)
        .with_transparent(transparent_window)
        // Windows can otherwise display a default native caption/client frame
        // before the first egui frame applies the saved MyExplorer theme.
        .with_visible(false)
        .with_maximized(s.maximized)
        .with_drag_and_drop(true)
        .with_icon(app_icon());
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        persist_window: false,
        ..Default::default()
    };
    startup::log("eframe::run_native starting");
    let result = eframe::run_native(
        "MyExplorer",
        options,
        Box::new(move |cc| {
            startup::log("eframe creation callback entered");
            let app_started = std::time::Instant::now();
            let app = app::App::new(&cc.egui_ctx, start, s);
            startup::log(format!("App::new completed in {:?}", app_started.elapsed()));
            // Ensure an initial redraw is scheduled even though the native
            // viewport starts hidden; Shell reveals it after its first frame.
            cc.egui_ctx.request_repaint();
            Ok(Box::new(Shell {
                app,
                last_geometry: None,
                window_handle_set: false,
                last_appearance: None,
                pending_file_paste: false,
                window_revealed: false,
                themed_frames: 0,
                launch_fade_started: None,
                viewport_transparent: transparent_window,
                native_appearance_pending: false,
                last_window_state: None,
            }))
        }),
    );
    match &result {
        Ok(()) => startup::log("eframe::run_native returned normally"),
        Err(e) => startup::log(format!("eframe::run_native returned error: {e}")),
    }
    result
}

static RELEASE_AFTER_DRAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// An internal drag (files) that leaves the window becomes a native drag, so
/// files can be dropped on other applications (browser upload, mail, other
/// Explorer windows), like Windows Explorer.
fn native_drag_out(app: &mut app::App, ctx: &egui::Context) {
    if !platform::has_native_drag() {
        return;
    }
    let payload = app.drag_out_pending.clone().or_else(|| {
        egui::DragAndDrop::payload::<app::DragPayload>(ctx)
            .map(|payload| payload.as_ref().clone())
    });
    let Some(payload) = payload else { return };
    ctx.request_repaint_after(Duration::from_millis(16));
    if payload.paths.is_empty() {
        app.drag_out_pending = None;
        egui::DragAndDrop::clear_payload(ctx);
        return;
    }
    // If the mouse was released or Escape cancelled the in-window drag,
    // discard the source payload instead of starting an unrelated later drag.
    if !platform::primary_button_down() {
        app.drag_out_pending = None;
        egui::DragAndDrop::clear_payload(ctx);
        return;
    }
    // Win32 global coordinates remain valid after egui sends WM_MOUSELEAVE.
    if !platform::should_start_native_drag() {
        return;
    }
    let paths = payload.paths.clone();
    app.drag_out_pending = None;
    egui::DragAndDrop::clear_payload(ctx);
    ctx.stop_dragging();
    let accepted = platform::start_native_drag(&paths);
    startup::log(format!("native OLE drag finished; accepted={accepted}; items={}", paths.len()));
    if accepted {
        // An OLE move may have removed the source files outside this process.
        // Refresh the current folder so moved items do not remain as stale rows.
        app.mark_active_directory_dirty();
    }
    RELEASE_AFTER_DRAG.store(true, std::sync::atomic::Ordering::Relaxed);
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::{persisted_window_size, start_arg};
    use std::path::PathBuf;

    fn args(v: &[&str]) -> Vec<std::ffi::OsString> {
        std::iter::once("app").chain(v.iter().copied()).map(Into::into).collect()
    }

    #[test]
    fn explorer_style_arguments() {
        assert_eq!(start_arg(&args(&[])), None);
        assert_eq!(start_arg(&args(&["--this-pc"])), Some(PathBuf::from("::thispc")));
        assert_eq!(start_arg(&args(&[r"C:\Users"])), Some(PathBuf::from(r"C:\Users")));
        assert_eq!(start_arg(&args(&[r#""C:\Users\a b""#])), Some(PathBuf::from(r"C:\Users\a b")));
        assert_eq!(start_arg(&args(&[r"/select,C:\d\f.zip"])), Some(PathBuf::from(r"C:\d\f.zip")));
        assert_eq!(start_arg(&args(&["/select", r"C:\d\f.zip"])), Some(PathBuf::from(r"C:\d\f.zip")));
        assert_eq!(start_arg(&args(&["/n", r"/e,C:\x"])), Some(PathBuf::from(r"C:\x")));
        assert_eq!(start_arg(&args(&["/tmp/dir"])), Some(PathBuf::from("/tmp/dir")));
        assert_eq!(start_arg(&args(&["/select,/tmp/a.txt"])), Some(PathBuf::from("/tmp/a.txt")));
    }

    #[test]
    fn saved_window_size_is_independent_of_ui_zoom() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0));

        assert_eq!(persisted_window_size(Some(rect), 0.9), Some([900.0, 540.0]));
    }
}