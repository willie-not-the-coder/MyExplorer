//! Early-startup and panic diagnostics for the GUI-subsystem executable.
//!
//! Logs are written to %LOCALAPPDATA%\\MyExplorer\\logs\\startup.log by default.
//! Set MYEXPLORER_LOG_FILE to override the path when collecting diagnostics.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{mpsc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

static LOG_TX: OnceLock<Option<mpsc::Sender<String>>> = OnceLock::new();

fn resolve_log_file() -> PathBuf {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("MYEXPLORER_LOG_FILE") {
        candidates.push(PathBuf::from(path));
    }
    if let Some(local) = dirs::data_local_dir() {
        candidates.push(local.join("MyExplorer").join("logs").join("startup.log"));
    }
    candidates.push(std::env::temp_dir().join("MyExplorer").join("logs").join("startup.log"));

    for path in candidates {
        let Some(parent) = path.parent() else { continue };
        if fs::create_dir_all(parent).is_ok() {
            // Check that the selected location is writable before retaining it.
            if OpenOptions::new().create(true).append(true).open(&path).is_ok() {
                return path;
            }
        }
    }
    let fallback = std::env::temp_dir().join("MyExplorer").join("logs").join("startup.log");
    if let Some(parent) = fallback.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fallback
}

fn log_sender() -> Option<&'static mpsc::Sender<String>> {
    LOG_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<String>();
        let spawned = std::thread::Builder::new()
            .name("startup-log-writer".into())
            .spawn(move || {
                let path = resolve_log_file();
                let mut file = OpenOptions::new().create(true).append(true).open(path).ok();
                while let Ok(line) = rx.recv() {
                    if file.is_none() {
                        let retry_path = resolve_log_file();
                        file = OpenOptions::new().create(true).append(true).open(retry_path).ok();
                    }
                    if let Some(file) = file.as_mut() {
                        let _ = file.write_all(line.as_bytes());
                        // Flush on the worker thread, never on the UI thread.
                        let _ = file.flush();
                    }
                }
            });
        spawned.ok().map(|_| tx)
    }).as_ref()
}

fn write_log_fallback(line: &str) {
    let path = resolve_log_file();
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
        let _ = file.flush();
    }
}

/// Append a timestamped event through a dedicated writer thread. Startup and
/// first-frame logging must not repeatedly open and flush a file on the UI
/// thread; a synchronous fallback is retained only if the writer cannot start.
pub fn log(message: impl AsRef<str>) {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let line = format!(
        "{}.{:03} pid={} {}\n",
        elapsed.as_secs(), elapsed.subsec_millis(), std::process::id(), message.as_ref()
    );
    if let Some(sender) = log_sender() {
        if sender.send(line.clone()).is_ok() {
            return;
        }
    }
    write_log_fallback(&line);
}

/// Installs a process-wide panic hook before any UI or worker threads start.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log(format!("PANIC: {info}\nBACKTRACE:\n{}", std::backtrace::Backtrace::force_capture()));
        previous(info);
    }));
}
