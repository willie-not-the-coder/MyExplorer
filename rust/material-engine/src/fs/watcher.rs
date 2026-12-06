//! Watches the folders currently displayed (ReadDirectoryChangesW on Windows,
//! inotify on Linux) and notifies the UI so views refresh automatically.

use crate::events::{emit, AppEvent};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::OnceLock;

struct State {
    watcher: Option<RecommendedWatcher>,
    watched: HashSet<PathBuf>,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        let watcher = notify::recommended_watcher(|res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            if matches!(ev.kind, EventKind::Access(_)) {
                return;
            }
            let mut dirs: HashSet<PathBuf> = HashSet::new();
            for p in ev.paths {
                if let Some(parent) = p.parent() {
                    dirs.insert(parent.to_path_buf());
                }
                dirs.insert(p);
            }
            for d in dirs {
                emit(AppEvent::DirChanged(d));
            }
        })
        .ok();
        Mutex::new(State {
            watcher,
            watched: HashSet::new(),
        })
    })
}

/// Makes the watched set equal to `dirs` (non-recursive watches).
pub fn set_watched(dirs: HashSet<PathBuf>) {
    let mut st = state().lock();
    if st.watched == dirs {
        return;
    }
    let old = std::mem::take(&mut st.watched);
    let State { watcher, watched } = &mut *st;
    let Some(w) = watcher.as_mut() else { return };
    for d in old.difference(&dirs) {
        let _ = w.unwatch(d);
    }
    for d in dirs.difference(&old) {
        let _ = w.watch(d, RecursiveMode::NonRecursive);
    }
    *watched = dirs;
}
