//! Drive enumeration (done on a background thread: network or optical drives
//! can block for seconds).

use crate::events::{emit, AppEvent};
use crate::model::DriveInfo;
use parking_lot::RwLock;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

static REFRESHING: AtomicBool = AtomicBool::new(false);

fn cache() -> &'static RwLock<Vec<DriveInfo>> {
    static C: OnceLock<RwLock<Vec<DriveInfo>>> = OnceLock::new();
    C.get_or_init(|| RwLock::new(Vec::new()))
}

pub fn refresh_async() {
    if REFRESHING.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("drives".into())
        .spawn(|| {
            struct RefreshGuard;
            impl Drop for RefreshGuard {
                fn drop(&mut self) {
                    REFRESHING.store(false, Ordering::Release);
                }
            }
            let _guard = RefreshGuard;
            let drives = crate::platform::list_drives();
            *cache().write() = drives.clone();
            emit(AppEvent::Drives(drives));
            let devices = crate::platform::list_portable_devices();
            emit(AppEvent::PortableDevices(devices));
        })
        ;
    if let Err(error) = spawned {
        REFRESHING.store(false, Ordering::Release);
        crate::startup::log(format!("could not start device refresh: {error}"));
    }
}

pub fn cached() -> Vec<DriveInfo> {
    cache().read().clone()
}

/// "Local Disk (C:)" for a drive root.
pub fn drive_display_name(path: &Path) -> String {
    if let Some(d) = cache()
        .read()
        .iter()
        .find(|d| crate::util::paths_equal(&d.path, path))
    {
        return d.display_name();
    }
    let s = path.to_string_lossy();
    if cfg!(windows) {
        format!("{} ({})", crate::i18n::t("Local Disk"), s.trim_end_matches(['\\', '/']))
    } else if s == "/" {
        crate::i18n::t("Local Disk").to_string()
    } else {
        s.into_owned()
    }
}
