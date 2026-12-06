//! Early-startup and panic diagnostics for the GUI-subsystem executable.
//!
//! Logs are written to %LOCALAPPDATA%\\MyExplorer\\logs\\startup.log by default.
//! Set MYEXPLORER_LOG_FILE to override the path when collecting diagnostics.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

static LOG_FILE: OnceLock<PathBuf> = OnceLock::new();
static LOG_LOCK: Mutex<()> = Mutex::new(());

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

/// Append a timestamped startup/runtime event. Errors are deliberately ignored:
/// diagnostics must never become a new reason for the application to fail.
pub fn log(message: impl AsRef<str>) {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = LOG_FILE.get_or_init(resolve_log_file);
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let line = format!(
        "{}.{:03} pid={} {}\n",
        elapsed.as_secs(), elapsed.subsec_millis(), std::process::id(), message.as_ref()
    );
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
        let _ = file.flush();
    }
}

/// Installs a process-wide panic hook before any UI or worker threads start.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log(format!("PANIC: {info}\nBACKTRACE:\n{}", std::backtrace::Backtrace::force_capture()));
        previous(info);
    }));
}
