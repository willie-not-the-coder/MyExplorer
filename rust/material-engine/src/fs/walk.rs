//! Multi-threaded recursive directory walker.
//!
//! Work items are directories; a pool of scoped threads pops them from a
//! shared stack (depth-first for locality), lists them, hands the entries to
//! a visitor and pushes the sub-directories the visitor returns.
//! Symlinks / junctions are never followed (avoids cycles like
//! "Application Data" on Windows).

use crate::model::{FileEntry, ATTR_LINK};
use parking_lot::{Condvar, Mutex};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

struct Queue<T> {
    items: Vec<(PathBuf, T)>,
    active: usize,
    done: bool,
}

/// Walks the tree below `root`.
///
/// `visit(dir, token, entries)` is called for every directory with its
/// entries and must return the sub-directories to descend into, each with
/// the token to associate with it.
pub fn walk<T, F>(root: PathBuf, token: T, threads: usize, cancel: &AtomicBool, visit: F)
where
    T: Send,
    F: Fn(&Path, T, Vec<FileEntry>) -> Vec<(PathBuf, T)> + Sync,
{
    walk_ext(root, token, threads, cancel, false, visit)
}

/// Like [`walk`]; `background` lowers the CPU and I/O priority of the worker
/// threads (used by the indexer so it never competes with the UI).
pub fn walk_ext<T, F>(root: PathBuf, token: T, threads: usize, cancel: &AtomicBool, background: bool, visit: F)
where
    T: Send,
    F: Fn(&Path, T, Vec<FileEntry>) -> Vec<(PathBuf, T)> + Sync,
{
    walk_roots(vec![(root, token)], threads, cancel, background, visit)
}

/// Like [`walk_ext`] with several roots walked by the same thread pool.
pub fn walk_roots<T, F>(roots: Vec<(PathBuf, T)>, threads: usize, cancel: &AtomicBool, background: bool, visit: F)
where
    T: Send,
    F: Fn(&Path, T, Vec<FileEntry>) -> Vec<(PathBuf, T)> + Sync,
{
    let queue = Mutex::new(Queue {
        items: roots,
        active: 0,
        done: false,
    });
    let cv = Condvar::new();
    let threads = threads.max(1);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                if background {
                    crate::platform::background_thread_priority();
                }
                loop {
                let item = {
                    let mut q = queue.lock();
                    loop {
                        if q.done {
                            break None;
                        }
                        if let Some(it) = q.items.pop() {
                            q.active += 1;
                            break Some(it);
                        }
                        if q.active == 0 {
                            q.done = true;
                            cv.notify_all();
                            break None;
                        }
                        cv.wait(&mut q);
                    }
                };
                let Some((dir, token)) = item else { return };
                let entries = if cancel.load(Ordering::Relaxed) {
                    Vec::new()
                } else {
                    read_entries(&dir)
                };
                let subdirs = if cancel.load(Ordering::Relaxed) {
                    Vec::new()
                } else {
                    visit(&dir, token, entries)
                };
                let mut q = queue.lock();
                q.active -= 1;
                let pushed = !subdirs.is_empty();
                q.items.extend(subdirs);
                if pushed {
                    cv.notify_all();
                } else if q.active == 0 && q.items.is_empty() {
                    q.done = true;
                    cv.notify_all();
                }
                }
            });
        }
    });
}

pub fn read_entries(dir: &Path) -> Vec<FileEntry> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for de in rd.flatten() {
            if let Some(e) = FileEntry::from_dir_entry(&de) {
                v.push(e);
            }
        }
    }
    v
}

/// Should the walker descend into this entry?
#[inline]
pub fn descend(e: &FileEntry) -> bool {
    e.is_dir && e.attrs & ATTR_LINK == 0
}

/// Total size / file count / folder count of a set of paths (Properties dialog).
pub fn measure(
    paths: &[PathBuf],
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64, u64) + Send,
) -> (u64, u64, u64) {
    use std::sync::atomic::AtomicU64;
    let size = AtomicU64::new(0);
    let files = AtomicU64::new(0);
    let dirs = AtomicU64::new(0);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    for p in paths {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(e) = FileEntry::from_path(p) else { continue };
        if !e.is_dir {
            size.fetch_add(e.size, Ordering::Relaxed);
            files.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let last = Mutex::new(std::time::Instant::now());
        let progress_cell = Mutex::new(&mut progress);
        walk(p.clone(), (), threads, cancel, |_, _, entries| {
            let mut sub = Vec::new();
            for e in entries {
                if e.is_dir {
                    dirs.fetch_add(1, Ordering::Relaxed);
                    if descend(&e) {
                        sub.push((e.path, ()));
                    }
                } else {
                    files.fetch_add(1, Ordering::Relaxed);
                    size.fetch_add(e.size, Ordering::Relaxed);
                }
            }
            let mut l = last.lock();
            if l.elapsed().as_millis() > 100 {
                *l = std::time::Instant::now();
                (progress_cell.lock())(
                    size.load(Ordering::Relaxed),
                    files.load(Ordering::Relaxed),
                    dirs.load(Ordering::Relaxed),
                );
            }
            sub
        });
    }
    (
        size.load(Ordering::Relaxed),
        files.load(Ordering::Relaxed),
        dirs.load(Ordering::Relaxed),
    )
}
