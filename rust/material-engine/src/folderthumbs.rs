//! Folder previews, like Windows Explorer: in the large icon views, a
//! folder's icon shows the first pictures (or videos) it contains.
//!
//! Background workers list the beginning of each *visible* folder (LIFO, so
//! what is on screen is served first) and remember up to two preview
//! candidates; their thumbnails then come from the regular thumbnail
//! service (and its SQLite cache).

use crate::model::{FileEntry, FileKind};
use parking_lot::{Condvar, Mutex};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

/// Entries examined per folder (a huge folder must not stall the workers).
const SCAN_LIMIT: usize = 2000;
const MAX_CACHED: usize = 50_000;
const MAX_PENDING: usize = 2000;

enum State {
    Pending(u64),
    Ready(Vec<FileEntry>),
}

struct Inner {
    map: Mutex<HashMap<PathBuf, State>>,
    stack: Mutex<Vec<(PathBuf, u64)>>,
    cv: Condvar,
    gen: AtomicU64,
}

fn inner() -> &'static Inner {
    static I: OnceLock<Inner> = OnceLock::new();
    I.get_or_init(|| {
        for i in 0..3 {
            std::thread::Builder::new()
                .name(format!("folder-preview-{i}"))
                .spawn(worker)
                .ok();
        }
        Inner {
            map: Mutex::new(HashMap::new()),
            stack: Mutex::new(Vec::new()),
            cv: Condvar::new(),
            gen: AtomicU64::new(1),
        }
    })
}

/// Can this file be shown inside a folder icon?
fn previewable(e: &FileEntry, shell: bool) -> bool {
    if e.is_dir || e.is_hidden() || e.size == 0 {
        return false;
    }
    if FileKind::is_builtin_image(&e.ext) {
        return !e.is_offline() || shell;
    }
    shell && matches!(e.kind(), FileKind::Image | FileKind::RawImage | FileKind::Video)
}

/// Preview candidates of a folder (up to 2): `Some` once known (possibly
/// empty), `None` while being looked up.
pub fn get(dir: &Path) -> Option<Vec<FileEntry>> {
    let inn = inner();
    let gen = inn.gen.load(Ordering::Relaxed);
    {
        let mut map = inn.map.lock();
        match map.get(dir) {
            Some(State::Ready(v)) => return Some(v.clone()),
            Some(State::Pending(_)) => return None,
            None => {}
        }
        if map.len() > MAX_CACHED {
            map.clear();
        }
        map.insert(dir.to_path_buf(), State::Pending(gen));
    }
    let mut st = inn.stack.lock();
    st.push((dir.to_path_buf(), gen));
    if st.len() > MAX_PENDING {
        let n = st.len() - MAX_PENDING;
        let dropped: Vec<_> = st.drain(..n).collect();
        drop(st);
        let mut map = inn.map.lock();
        for (p, _) in dropped {
            map.remove(&p);
        }
    } else {
        drop(st);
    }
    inn.cv.notify_one();
    None
}

/// Drops queued lookups (navigation).
pub fn new_generation() {
    let inn = inner();
    inn.gen.fetch_add(1, Ordering::Relaxed);
    let dropped = std::mem::take(&mut *inn.stack.lock());
    let mut map = inn.map.lock();
    for (p, _) in dropped {
        if matches!(map.get(&p), Some(State::Pending(_))) {
            map.remove(&p);
        }
    }
}

/// Forgets everything (Refresh).
pub fn clear() {
    let inn = inner();
    inn.stack.lock().clear();
    inn.map.lock().clear();
}

fn worker() {
    crate::platform::init_com_for_thread();
    crate::platform::background_thread_priority();
    let inn = inner();
    let shell = crate::platform::supports_shell_images();
    loop {
        let (dir, gen) = {
            let mut st = inn.stack.lock();
            loop {
                if let Some(j) = st.pop() {
                    break j;
                }
                inn.cv.wait(&mut st);
            }
        };
        if gen < inn.gen.load(Ordering::Relaxed) {
            // Stale request (the user navigated away): forget it.
            let mut map = inn.map.lock();
            if matches!(map.get(&dir), Some(State::Pending(_))) {
                map.remove(&dir);
            }
            continue;
        }
        let found = scan(&dir, shell);
        inn.map.lock().insert(dir, State::Ready(found));
        crate::events::request_repaint();
    }
}

/// First two previewable files of `dir` in name order (pictures before videos).
fn scan(dir: &Path, shell: bool) -> Vec<FileEntry> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut cands: Vec<FileEntry> = Vec::new();
    for de in rd.flatten().take(SCAN_LIMIT) {
        // Cheap pre-filter on the name before reading metadata.
        let name = de.file_name();
        let ext = crate::util::ext_of(&name.to_string_lossy());
        let k = FileKind::from_ext(&ext);
        if !matches!(k, FileKind::Image | FileKind::RawImage | FileKind::Video) {
            continue;
        }
        if let Some(e) = FileEntry::from_dir_entry(&de) {
            if previewable(&e, shell) {
                cands.push(e);
            }
        }
    }
    cands.sort_by(|a, b| {
        let va = a.kind() == FileKind::Video;
        let vb = b.kind() == FileKind::Video;
        va.cmp(&vb).then_with(|| crate::util::natural_cmp(&a.name, &b.name))
    });
    cands.truncate(2);
    cands
}
