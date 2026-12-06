//! Search index ("Everything"-style).
//!
//! Each indexed root is crawled in parallel into a compact in-memory tree
//! (parent ids + name arenas). Searching is a parallel scan over lowercase
//! names (SIMD substring search) and takes a few milliseconds for millions
//! of files. Snapshots are persisted in SQLite so the index is available
//! instantly at the next start, then refreshed in the background.

use crate::model::{EntryExtra, FileEntry, ATTR_HIDDEN, ATTR_LINK, ATTR_SYSTEM};
use crate::search::Matcher;
use crate::util;
use crossbeam_channel::{unbounded, Sender};
use parking_lot::{Mutex, RwLock};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const NO_PARENT: u32 = u32::MAX;
const F_DIR: u8 = 1;
const F_HIDDEN: u8 = 2;
const F_SYSTEM: u8 = 4;
const F_LINK: u8 = 8;

#[derive(Clone, Copy)]
struct Node {
    parent: u32,
    name_off: u32,
    lname_off: u32,
    name_len: u16,
    lname_len: u16,
    flags: u8,
    size: u64,
    mtime: i64,
}

pub struct RootIndex {
    pub root: PathBuf,
    pub scanned: i64,
    /// False when the crawl stopped at the size limit: searches in this root
    /// then fall back to a live walk (the index doesn't cover everything).
    pub complete: bool,
    nodes: Vec<Node>,
    names: String,
    lnames: String,
}

impl RootIndex {
    fn new(root: PathBuf) -> Self {
        let mut r = RootIndex {
            root: root.clone(),
            scanned: util::now_unix(),
            complete: true,
            nodes: Vec::new(),
            names: String::new(),
            lnames: String::new(),
        };
        r.push(NO_PARENT, &root.to_string_lossy(), F_DIR, 0, 0);
        r
    }

    fn push(&mut self, parent: u32, name: &str, flags: u8, size: u64, mtime: i64) -> u32 {
        let name = if name.len() > u16::MAX as usize { &name[..1024] } else { name };
        let lname = name.to_lowercase();
        let id = self.nodes.len() as u32;
        self.nodes.push(Node {
            parent,
            name_off: self.names.len() as u32,
            lname_off: self.lnames.len() as u32,
            name_len: name.len() as u16,
            lname_len: lname.len() as u16,
            flags,
            size,
            mtime,
        });
        self.names.push_str(name);
        self.lnames.push_str(&lname);
        id
    }

    #[inline]
    fn name(&self, n: &Node) -> &str {
        &self.names[n.name_off as usize..n.name_off as usize + n.name_len as usize]
    }

    #[inline]
    fn lname(&self, n: &Node) -> &str {
        &self.lnames[n.lname_off as usize..n.lname_off as usize + n.lname_len as usize]
    }

    pub fn len(&self) -> usize {
        self.nodes.len().saturating_sub(1)
    }

    fn full_path(&self, id: u32) -> PathBuf {
        let mut parts = Vec::new();
        let mut cur = id;
        while cur != 0 && cur != NO_PARENT {
            let n = &self.nodes[cur as usize];
            parts.push(self.name(n));
            cur = n.parent;
        }
        let mut p = self.root.clone();
        for part in parts.iter().rev() {
            p.push(part);
        }
        p
    }

    fn is_under(&self, mut id: u32, ancestor: u32) -> bool {
        if ancestor == 0 {
            return true;
        }
        while id != NO_PARENT && id != 0 {
            if id == ancestor {
                return true;
            }
            id = self.nodes[id as usize].parent;
        }
        false
    }

    /// Node id of a directory path inside this root.
    fn resolve(&self, path: &Path) -> Option<u32> {
        if util::paths_equal(path, &self.root) {
            return Some(0);
        }
        let last = path.file_name()?.to_string_lossy().to_lowercase();
        self.nodes
            .par_iter()
            .enumerate()
            .filter(|(_, n)| n.flags & F_DIR != 0 && self.lname(n) == last)
            .map(|(i, _)| i as u32)
            .find_any(|&i| util::paths_equal(&self.full_path(i), path))
    }

    fn entry(&self, id: u32) -> FileEntry {
        let n = &self.nodes[id as usize];
        let path = self.full_path(id);
        let name = self.name(n).to_string();
        let is_dir = n.flags & F_DIR != 0;
        let mut attrs = 0;
        if n.flags & F_HIDDEN != 0 {
            attrs |= ATTR_HIDDEN;
        }
        if n.flags & F_SYSTEM != 0 {
            attrs |= ATTR_SYSTEM;
        }
        if n.flags & F_LINK != 0 {
            attrs |= ATTR_LINK;
        }
        let ext = if is_dir { String::new() } else { util::ext_of(&name) };
        let location = path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        FileEntry {
            name: name.into_boxed_str(),
            path,
            is_dir,
            size: n.size,
            modified: n.mtime,
            created: n.mtime,
            attrs,
            ext: ext.into_boxed_str(),
            extra: Some(Box::new(EntryExtra {
                location,
                ..Default::default()
            })),
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.nodes.len() * 32 + self.names.len());
        out.push(2u8);
        out.push(self.complete as u8);
        let root = self.root.to_string_lossy();
        out.extend_from_slice(&(root.len() as u32).to_le_bytes());
        out.extend_from_slice(root.as_bytes());
        out.extend_from_slice(&self.scanned.to_le_bytes());
        out.extend_from_slice(&(self.nodes.len() as u32).to_le_bytes());
        for n in &self.nodes {
            out.extend_from_slice(&n.parent.to_le_bytes());
            out.push(n.flags);
            out.extend_from_slice(&n.size.to_le_bytes());
            out.extend_from_slice(&n.mtime.to_le_bytes());
            let name = self.name(n).as_bytes();
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(name);
        }
        out
    }

    fn decode(data: &[u8]) -> Option<RootIndex> {
        let mut r = crate::fs::listing::Reader { data, pos: 0 };
        let complete = match r.u8()? {
            1 => true,
            2 => r.u8()? != 0,
            _ => return None,
        };
        let rl = r.u32()? as usize;
        let root = PathBuf::from(std::str::from_utf8(r.bytes(rl)?).ok()?);
        let scanned = r.i64()?;
        let count = r.u32()? as usize;
        let mut idx = RootIndex {
            root,
            scanned,
            complete,
            nodes: Vec::with_capacity(count),
            names: String::new(),
            lnames: String::new(),
        };
        for _ in 0..count {
            let parent = r.u32()?;
            let flags = r.u8()?;
            let size = r.u64()?;
            let mtime = r.i64()?;
            let len = r.u16()? as usize;
            let name = std::str::from_utf8(r.bytes(len)?).ok()?;
            idx.push(parent, name, flags, size, mtime);
        }
        Some(idx)
    }
}

// ---------------------------------------------------------------------------
// Global state

#[derive(Clone, Debug, Default)]
pub struct IndexStatus {
    pub crawling: Option<PathBuf>,
    pub crawled: usize,
    pub total: usize,
    pub loaded: bool,
    /// The size limit was reached (some locations are only partly indexed).
    pub limited: bool,
}

struct Global {
    roots: RwLock<Vec<Arc<RootIndex>>>,
    status: Mutex<IndexStatus>,
    configured: Mutex<Vec<PathBuf>>,
    wake: Sender<Cmd>,
}

enum Cmd {
    Rebuild,
    Configure(Vec<PathBuf>),
}

fn global() -> &'static Global {
    static G: OnceLock<Global> = OnceLock::new();
    G.get_or_init(|| {
        let (tx, rx) = unbounded::<Cmd>();
        std::thread::Builder::new()
            .name("indexer".into())
            .spawn(move || indexer_loop(rx))
            .ok();
        Global {
            roots: RwLock::new(Vec::new()),
            status: Mutex::new(IndexStatus::default()),
            configured: Mutex::new(Vec::new()),
            wake: tx,
        }
    })
}

static MAX_BYTES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Maximum memory of the index across all roots, in bytes (0 = unlimited).
/// Takes effect at the next crawl (call `rebuild`).
pub fn set_max_bytes(n: usize) {
    MAX_BYTES.store(n, Ordering::Relaxed);
}

impl RootIndex {
    /// Memory used by this root (entries + names).
    fn mem_bytes(&self) -> usize {
        self.nodes.len() * std::mem::size_of::<Node>() + self.names.len() + self.lnames.len()
    }
}

/// Approximate memory used by the index (bytes).
pub fn memory_size() -> u64 {
    global().roots.read().iter().map(|r| r.mem_bytes() as u64).sum()
}

pub fn configure(roots: Vec<PathBuf>) {
    let _ = global().wake.send(Cmd::Configure(roots));
}

pub fn rebuild() {
    let _ = global().wake.send(Cmd::Rebuild);
}

pub fn status() -> IndexStatus {
    global().status.lock().clone()
}

const REFRESH_INTERVAL: Duration = Duration::from_secs(20 * 60);

fn indexer_loop(rx: crossbeam_channel::Receiver<Cmd>) {
    // Lower priority work: give the UI and listing threads the CPU first.
    let mut first = true;
    loop {
        let timeout = if first {
            Duration::from_secs(3600 * 24 * 365)
        } else {
            REFRESH_INTERVAL
        };
        let cmd = rx.recv_timeout(timeout);
        let force = matches!(cmd, Ok(Cmd::Rebuild));
        match cmd {
            Ok(Cmd::Configure(roots)) => {
                *global().configured.lock() = roots.clone();
                load_snapshots(&roots);
                if first {
                    // Let the app start and display its first folder before crawling.
                    std::thread::sleep(Duration::from_secs(4));
                }
                first = false;
            }
            Ok(Cmd::Rebuild) => {}
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(_) => return,
        }
        let roots = global().configured.lock().clone();
        // Memory used by the roots before this one (size limit).
        let mut used = 0usize;
        for root in roots {
            let existing = global()
                .roots
                .read()
                .iter()
                .find(|r| util::paths_equal(&r.root, &root))
                .map(|r| (r.mem_bytes(), util::now_unix() - r.scanned < REFRESH_INTERVAL.as_secs() as i64));
            if let (Some((bytes, true)), false) = (existing, force) {
                used += bytes;
                continue;
            }
            used += crawl(root, used);
        }
        update_total();
    }
}

fn load_snapshots(roots: &[PathBuf]) {
    let mut loaded = Vec::new();
    for root in roots {
        let key = root.to_string_lossy().into_owned();
        if let Some(snap) = crate::db::get_index_snapshot(&key) {
            if let Some(idx) = RootIndex::decode(&snap.data) {
                loaded.push(Arc::new(idx));
            }
        }
    }
    {
        let mut g = global().roots.write();
        g.retain(|r| roots.iter().any(|x| util::paths_equal(x, &r.root)));
        for idx in loaded {
            g.retain(|r| !util::paths_equal(&r.root, &idx.root));
            g.push(idx);
        }
    }
    global().status.lock().loaded = true;
    update_total();
    crate::events::request_repaint();
}

fn update_total() {
    let (total, limited) = {
        let roots = global().roots.read();
        (roots.iter().map(|r| r.len()).sum(), roots.iter().any(|r| !r.complete))
    };
    let mut s = global().status.lock();
    s.total = total;
    s.limited = limited;
}

/// Crawls `root`; `used` bytes of the size limit are taken by other roots.
/// Returns the memory used by this root.
fn crawl(root: PathBuf, used: usize) -> usize {
    if !root.is_dir() {
        return 0;
    }
    {
        let mut s = global().status.lock();
        s.crawling = Some(root.clone());
        s.crawled = 0;
    }
    crate::events::request_repaint();
    let builder = Mutex::new(RootIndex::new(root.clone()));
    let cancel = AtomicBool::new(false);
    // Size limit: what the roots crawled before don't already use.
    let budget = match MAX_BYTES.load(Ordering::Relaxed) {
        0 => usize::MAX,
        max => max.saturating_sub(used).max(1),
    };
    let truncated = AtomicBool::new(false);
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 6);
    let mut last = std::time::Instant::now();
    let last_ref = Mutex::new(&mut last);
    crate::fs::walk::walk_ext(root.clone(), 0u32, threads, &cancel, true, |_, parent, entries| {
        let mut sub = Vec::new();
        let mut b = builder.lock();
        for e in entries {
            if b.mem_bytes() > budget {
                truncated.store(true, Ordering::Relaxed);
                cancel.store(true, Ordering::Relaxed);
                return Vec::new();
            }
            let mut flags = 0u8;
            if e.is_dir {
                flags |= F_DIR;
            }
            if e.attrs & ATTR_HIDDEN != 0 {
                flags |= F_HIDDEN;
            }
            if e.attrs & ATTR_SYSTEM != 0 {
                flags |= F_SYSTEM;
            }
            if e.attrs & ATTR_LINK != 0 {
                flags |= F_LINK;
            }
            let id = b.push(parent, &e.name, flags, e.size, e.modified);
            // Like Windows Search, don't index the inside of hidden/system
            // folders (AppData, .cache, ...): huge and rarely searched.
            if crate::fs::walk::descend(&e) && e.attrs & (ATTR_HIDDEN | ATTR_SYSTEM) == 0 {
                sub.push((e.path, id));
            }
        }
        let n = b.nodes.len();
        drop(b);
        let mut l = last_ref.lock();
        if l.elapsed().as_millis() > 250 {
            **l = std::time::Instant::now();
            global().status.lock().crawled = n;
            crate::events::request_repaint();
        }
        sub
    });
    let mut idx = builder.into_inner();
    idx.complete = !truncated.load(Ordering::Relaxed);
    let len = idx.mem_bytes();
    let data = idx.encode();
    crate::db::send(crate::db::DbCmd::PutIndex {
        root: root.to_string_lossy().into_owned(),
        scanned: idx.scanned,
        count: idx.len() as i64,
        data,
    });
    {
        let mut g = global().roots.write();
        g.retain(|r| !util::paths_equal(&r.root, &root));
        g.push(Arc::new(idx));
    }
    {
        let mut s = global().status.lock();
        s.crawling = None;
        s.loaded = true;
    }
    update_total();
    crate::events::request_repaint();
    len
}

/// Roots that are fully indexed (a background walk can skip them).
pub fn complete_roots() -> Vec<PathBuf> {
    global().roots.read().iter().filter(|r| r.complete).map(|r| r.root.clone()).collect()
}

/// Does the index cover this folder (fully crawled root containing it)?
pub fn covers(path: &Path) -> bool {
    global()
        .roots
        .read()
        .iter()
        .any(|r| r.complete && util::path_starts_with(path, &r.root))
}

/// Searches the index. Returns `None` if the scope is not indexed.
pub fn search(
    scope: &Path,
    matcher: &Matcher,
    limit: usize,
    cancel: &AtomicBool,
) -> Option<Vec<FileEntry>> {
    let idx = {
        let roots = global().roots.read();
        roots
            .iter()
            .filter(|r| util::path_starts_with(scope, &r.root))
            .max_by_key(|r| r.root.as_os_str().len())
            .cloned()?
    };
    if !idx.complete {
        return None; // partial index: a live walk finds everything
    }
    let scope_id = idx.resolve(scope)?;
    let mut hits: Vec<u32> = idx
        .nodes
        .par_iter()
        .enumerate()
        .skip(1)
        .filter(|(i, n)| {
            !cancel.load(Ordering::Relaxed)
                && matcher.matches(idx.lname(n), n.flags & F_DIR != 0)
                && *i as u32 != scope_id
                && (scope_id == 0 || idx.is_under(*i as u32, scope_id))
        })
        .map(|(i, _)| i as u32)
        .collect();
    hits.truncate(limit);
    Some(hits.par_iter().map(|&i| idx.entry(i)).collect())
}

/// Quick-open search over every indexed root (Ctrl+K palette): results are
/// ranked like an editor's "go to file" (exact name, then prefix, then word
/// start, then substring; shorter names and shallower paths first).
pub fn quick(query: &str, limit: usize) -> Vec<FileEntry> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let matcher = Matcher::parse(&q);
    if matcher.is_empty() {
        return Vec::new();
    }
    let first = q.split_whitespace().next().unwrap_or("").to_string();
    let roots: Vec<Arc<RootIndex>> = global().roots.read().clone();
    let mut scored: Vec<(u32, usize, usize, Arc<RootIndex>, u32)> = Vec::new();
    for idx in roots {
        let hits: Vec<(u32, usize, u32)> = idx
            .nodes
            .par_iter()
            .enumerate()
            .skip(1)
            .filter_map(|(i, n)| {
                let ln = idx.lname(n);
                if !matcher.matches(ln, n.flags & F_DIR != 0) {
                    return None;
                }
                let class = if ln == first {
                    0
                } else if ln.starts_with(first.as_str()) {
                    1
                } else if ln
                    .match_indices(first.as_str())
                    .any(|(p, _)| p > 0 && !ln.as_bytes()[p - 1].is_ascii_alphanumeric())
                {
                    2
                } else {
                    3
                };
                Some((class, ln.len(), i as u32))
            })
            .collect();
        for (class, len, i) in hits {
            let mut depth = 0usize;
            let mut cur = idx.nodes[i as usize].parent;
            while cur != NO_PARENT && cur != 0 && depth < 64 {
                depth += 1;
                cur = idx.nodes[cur as usize].parent;
            }
            scored.push((class, len, depth, idx.clone(), i));
        }
    }
    scored.sort_by_key(|a| (a.0, a.2, a.1));
    scored.truncate(limit);
    scored.into_iter().map(|(_, _, _, idx, i)| idx.entry(i)).collect()
}
