//! Directory listing service.
//!
//! A small pool of threads lists directories on demand. Each request:
//! 1. immediately sends a cached snapshot (in-memory LRU, else SQLite) so the
//!    folder appears instantly,
//! 2. scans the directory, streaming entries in batches (first batch after
//!    a few milliseconds so huge folders start displaying right away),
//! 3. stores the fresh listing in the memory cache and in SQLite.

use crate::events::{emit, AppEvent};
use crate::model::FileEntry;
use crossbeam_channel::{unbounded, Receiver, Sender};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub struct ListRequest {
    pub tab: u64,
    pub req: u64,
    pub path: PathBuf,
    pub use_cache: bool,
    pub cancel: Arc<AtomicBool>,
}

struct Lister {
    tx: Sender<ListRequest>,
    tree_tx: Sender<PathBuf>,
}

fn lister() -> &'static Lister {
    static L: OnceLock<Lister> = OnceLock::new();
    L.get_or_init(|| {
        let (tx, rx) = unbounded::<ListRequest>();
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 4);
        for i in 0..threads {
            let rx: Receiver<ListRequest> = rx.clone();
            std::thread::Builder::new()
                .name(format!("lister-{i}"))
                .spawn(move || {
                    crate::platform::init_com_for_thread();
                    while let Ok(req) = rx.recv() {
                        if !req.cancel.load(Ordering::Relaxed) {
                            run_request(req);
                        }
                    }
                })
                .ok();
        }
        let (tree_tx, tree_rx) = unbounded::<PathBuf>();
        for i in 0..2 {
            let rx: Receiver<PathBuf> = tree_rx.clone();
            std::thread::Builder::new()
                .name(format!("tree-{i}"))
                .spawn(move || {
                    while let Ok(path) = rx.recv() {
                        let dirs = list_subdirs(&path, false);
                        emit(AppEvent::TreeChildren { path, dirs });
                    }
                })
                .ok();
        }
        Lister { tx, tree_tx }
    })
}

pub fn request(req: ListRequest) {
    let _ = lister().tx.send(req);
}

/// Asynchronously lists the sub-folders of `path` for the navigation tree.
pub fn request_tree_children(path: PathBuf) {
    let _ = lister().tree_tx.send(path);
}

/// Sub-folders of a directory, sorted naturally.
pub fn list_subdirs(path: &Path, include_hidden: bool) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(rd) = std::fs::read_dir(path) {
        for de in rd.flatten() {
            let Ok(ft) = de.file_type() else { continue };
            let is_dir = ft.is_dir() || (ft.is_symlink() && de.path().is_dir());
            if !is_dir {
                continue;
            }
            if !include_hidden {
                if let Ok(md) = de.metadata() {
                    let name = de.file_name();
                    let attrs = crate::platform::attributes(&name.to_string_lossy(), &md);
                    if attrs & (crate::model::ATTR_HIDDEN | crate::model::ATTR_SYSTEM) != 0 {
                        continue;
                    }
                }
            }
            dirs.push(de.path());
        }
    }
    dirs.sort_by(|a, b| {
        crate::util::natural_cmp(&a.to_string_lossy(), &b.to_string_lossy())
    });
    dirs
}

fn dir_mtime(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map(crate::util::system_time_to_unix)
        .unwrap_or(0)
}

fn run_request(req: ListRequest) {
    let key = cache_key(&req.path);
    if req.use_cache {
        if let Some(entries) = mem_get(&key) {
            emit(AppEvent::ListSnapshot {
                tab: req.tab,
                req: req.req,
                entries,
            });
        } else if let Some((_mtime, blob)) = crate::db::get_dircache(&key) {
            if let Some(entries) = decode_listing(&req.path, &blob) {
                emit(AppEvent::ListSnapshot {
                    tab: req.tab,
                    req: req.req,
                    entries: Arc::new(entries),
                });
            }
        }
    }

    let rd = match std::fs::read_dir(&req.path) {
        Ok(rd) => rd,
        Err(e) => {
            emit(AppEvent::ListDone {
                tab: req.tab,
                req: req.req,
                error: Some(e.to_string()),
            });
            return;
        }
    };

    let mut all: Vec<FileEntry> = Vec::new();
    let mut batch: Vec<FileEntry> = Vec::with_capacity(256);
    let mut last_send = Instant::now();
    let mut first = true;
    for de in rd.flatten() {
        if let Some(e) = FileEntry::from_dir_entry(&de) {
            batch.push(e);
        }
        let threshold = if first { 64 } else { 4096 };
        if batch.len() >= threshold || (last_send.elapsed() > Duration::from_millis(40) && !batch.is_empty()) {
            if req.cancel.load(Ordering::Relaxed) {
                return;
            }
            first = false;
            all.extend(batch.iter().cloned());
            emit(AppEvent::ListBatch {
                tab: req.tab,
                req: req.req,
                entries: std::mem::take(&mut batch),
            });
            last_send = Instant::now();
        }
    }
    if req.cancel.load(Ordering::Relaxed) {
        return;
    }
    all.extend(batch.iter().cloned());
    if !batch.is_empty() {
        emit(AppEvent::ListBatch {
            tab: req.tab,
            req: req.req,
            entries: batch,
        });
    }
    emit(AppEvent::ListDone {
        tab: req.tab,
        req: req.req,
        error: None,
    });
    store(&req.path, all);
}

/// Stores a listing in the memory cache and in SQLite.
pub fn store(path: &Path, entries: Vec<FileEntry>) {
    let key = cache_key(path);
    let blob = encode_listing(&entries);
    let entries = Arc::new(entries);
    mem_put(key.clone(), entries);
    crate::db::send(crate::db::DbCmd::PutDirCache {
        path: key,
        mtime: dir_mtime(path),
        data: blob,
    });
}

pub fn invalidate(path: &Path) {
    mem_cache().lock().map.remove(&cache_key(path));
}

fn cache_key(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.into_owned()
    }
}

// ---------------------------------------------------------------------------
// In-memory LRU of recent listings (instant back/forward navigation)

struct MemCache {
    map: HashMap<String, (u64, Arc<Vec<FileEntry>>)>,
    tick: u64,
}

const MEM_CACHE_DIRS: usize = 96;
const MEM_CACHE_MAX_ENTRIES: usize = 600_000;

fn mem_cache() -> &'static Mutex<MemCache> {
    static C: OnceLock<Mutex<MemCache>> = OnceLock::new();
    C.get_or_init(|| {
        Mutex::new(MemCache {
            map: HashMap::new(),
            tick: 0,
        })
    })
}

fn mem_get(key: &str) -> Option<Arc<Vec<FileEntry>>> {
    let mut c = mem_cache().lock();
    c.tick += 1;
    let tick = c.tick;
    c.map.get_mut(key).map(|(t, v)| {
        *t = tick;
        v.clone()
    })
}

fn mem_put(key: String, entries: Arc<Vec<FileEntry>>) {
    let mut c = mem_cache().lock();
    c.tick += 1;
    let tick = c.tick;
    c.map.insert(key, (tick, entries));
    loop {
        let total: usize = c.map.values().map(|(_, v)| v.len()).sum();
        if c.map.len() <= MEM_CACHE_DIRS && total <= MEM_CACHE_MAX_ENTRIES || c.map.len() <= 1 {
            break;
        }
        let oldest = c
            .map
            .iter()
            .min_by_key(|(_, (t, _))| *t)
            .map(|(k, _)| k.clone());
        match oldest {
            Some(k) => {
                c.map.remove(&k);
            }
            None => break,
        }
    }
}

// ---------------------------------------------------------------------------
// Compact binary encoding of a listing for the SQLite cache.

const LISTING_VERSION: u8 = 1;

pub fn encode_listing(entries: &[FileEntry]) -> Vec<u8> {
    let mut out = Vec::with_capacity(entries.len() * 48 + 8);
    out.push(LISTING_VERSION);
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for e in entries {
        let name = e.name.as_bytes();
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(name);
        out.push(e.is_dir as u8);
        out.extend_from_slice(&e.size.to_le_bytes());
        out.extend_from_slice(&e.modified.to_le_bytes());
        out.extend_from_slice(&e.created.to_le_bytes());
        out.extend_from_slice(&e.attrs.to_le_bytes());
    }
    out
}

pub fn decode_listing(dir: &Path, data: &[u8]) -> Option<Vec<FileEntry>> {
    let mut r = Reader { data, pos: 0 };
    if r.u8()? != LISTING_VERSION {
        return None;
    }
    let n = r.u32()? as usize;
    let mut v = Vec::with_capacity(n.min(1_000_000));
    for _ in 0..n {
        let len = r.u16()? as usize;
        let name = std::str::from_utf8(r.bytes(len)?).ok()?.to_string();
        let is_dir = r.u8()? != 0;
        let size = r.u64()?;
        let modified = r.i64()?;
        let created = r.i64()?;
        let attrs = r.u32()?;
        let ext = if is_dir {
            String::new()
        } else {
            crate::util::ext_of(&name)
        };
        v.push(FileEntry {
            path: dir.join(&name),
            name: name.into_boxed_str(),
            is_dir,
            size,
            modified,
            created,
            attrs,
            ext: ext.into_boxed_str(),
            extra: None,
        });
    }
    Some(v)
}

pub struct Reader<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

impl<'a> Reader<'a> {
    pub fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.data.get(self.pos..self.pos + n)?;
        self.pos += n;
        Some(s)
    }
    pub fn u8(&mut self) -> Option<u8> {
        Some(self.bytes(1)?[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.bytes(2)?.try_into().ok()?))
    }
    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
    pub fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes(8)?.try_into().ok()?))
    }
    pub fn i64(&mut self) -> Option<i64> {
        Some(i64::from_le_bytes(self.bytes(8)?.try_into().ok()?))
    }
}
