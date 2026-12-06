//! Deep search: walks every sub-folder of the scope (never the index) and
//! optionally looks inside file contents.
//!
//! Pipeline, all scoped threads:
//! * walker threads (2 × cores, I/O bound) list directories depth-first and
//!   match names; files that need a content check go into a bounded channel;
//! * reader threads (one per core) read those files in large chunks and run
//!   a SIMD substring search (memchr), ASCII case-insensitive, with UTF-16
//!   files and Office/OpenDocument documents (zipped XML) supported;
//! * a ticker publishes progress (folders explored / found, files, bytes
//!   read, what each thread is working on) ten times per second.

use crate::events::{emit, AppEvent};
use crate::model::{EntryExtra, FileEntry, FileKind};
use crate::search::Matcher;
use memchr::memmem;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Files larger than this are not searched inside.
const MAX_CONTENT_SIZE: u64 = 256 * 1024 * 1024;
const CHUNK: usize = 1024 * 1024;

/// Progress of a deep search, sent to the UI.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub dirs_done: u64,
    pub dirs_found: u64,
    pub files: u64,
    pub matches: u64,
    pub files_read: u64,
    pub bytes_read: u64,
    pub bytes_queued: u64,
    /// Size of the files already processed (read, or skipped as binary).
    pub bytes_done: u64,
    /// What the threads are working on (folders, then files being read).
    pub current: Vec<String>,
    pub walking: bool,
    pub content: bool,
    pub threads: usize,
    pub elapsed: Duration,
    pub finished: bool,
    pub stopped: bool,
}

impl Progress {
    /// Overall completion estimate in 0..1 (the total is discovered as we go).
    pub fn fraction(&self) -> f32 {
        let dirs = if self.dirs_found == 0 { 0.0 } else { self.dirs_done as f32 / self.dirs_found as f32 };
        if !self.content || self.bytes_queued == 0 {
            return dirs;
        }
        let bytes = self.bytes_done as f32 / self.bytes_queued as f32;
        (0.35 * dirs + 0.65 * bytes).min(1.0)
    }
}

/// Text searched inside files.
pub struct Needle {
    lower: String,
    finder: memmem::Finder<'static>,
    ascii: bool,
}

impl Needle {
    /// The free text of a query (filters like `ext:` are not content).
    pub fn from_query(query: &str) -> Option<Needle> {
        let text: Vec<&str> = query.split_whitespace().filter(|w| !w.contains(':')).collect();
        let lower = text.join(" ").to_lowercase();
        if lower.is_empty() {
            return None;
        }
        Some(Needle {
            finder: memmem::Finder::new(lower.as_bytes()).into_owned(),
            ascii: lower.is_ascii(),
            lower,
        })
    }
}

#[derive(Default)]
struct Counters {
    dirs_done: AtomicU64,
    dirs_found: AtomicU64,
    files: AtomicU64,
    matches: AtomicU64,
    files_read: AtomicU64,
    bytes_read: AtomicU64,
    bytes_queued: AtomicU64,
    bytes_done: AtomicU64,
}

struct Shared<'a> {
    tab: u64,
    req: u64,
    c: Counters,
    stop: AtomicBool,
    cancel: &'a AtomicBool,
    pending: Mutex<(Vec<FileEntry>, Instant)>,
    /// Per thread: what it is doing right now.
    slots: Mutex<HashMap<std::thread::ThreadId, String>>,
    max_results: usize,
}

impl Shared<'_> {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.cancel.load(Ordering::Relaxed)
    }

    fn set_slot(&self, what: String) {
        self.slots.lock().insert(std::thread::current().id(), what);
    }

    fn clear_slot(&self) {
        self.slots.lock().remove(&std::thread::current().id());
    }

    fn found(&self, mut e: FileEntry) {
        let location = e.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        e.extra = Some(Box::new(EntryExtra {
            location,
            ..Default::default()
        }));
        let n = self.c.matches.fetch_add(1, Ordering::Relaxed) + 1;
        if n as usize >= self.max_results {
            self.stop.store(true, Ordering::Relaxed);
        }
        let mut p = self.pending.lock();
        p.0.push(e);
        if p.1.elapsed().as_millis() > 80 || p.0.len() > 2000 {
            self.flush_locked(&mut p);
        }
    }

    fn flush_locked(&self, p: &mut (Vec<FileEntry>, Instant)) {
        p.1 = Instant::now();
        if !p.0.is_empty() {
            emit(AppEvent::SearchBatch {
                tab: self.tab,
                req: self.req,
                entries: std::mem::take(&mut p.0),
            });
        }
    }

    fn progress(&self, started: Instant, threads: usize, content: bool, walking: bool) -> Progress {
        let c = &self.c;
        let mut current: Vec<String> = self.slots.lock().values().cloned().collect();
        current.sort();
        Progress {
            dirs_done: c.dirs_done.load(Ordering::Relaxed),
            dirs_found: c.dirs_found.load(Ordering::Relaxed),
            files: c.files.load(Ordering::Relaxed),
            matches: c.matches.load(Ordering::Relaxed),
            files_read: c.files_read.load(Ordering::Relaxed),
            bytes_read: c.bytes_read.load(Ordering::Relaxed),
            bytes_queued: c.bytes_queued.load(Ordering::Relaxed),
            bytes_done: c.bytes_done.load(Ordering::Relaxed),
            current,
            walking,
            content,
            threads,
            elapsed: started.elapsed(),
            finished: false,
            stopped: false,
        }
    }
}

/// Is it worth looking inside this file?
fn content_candidate(e: &FileEntry) -> bool {
    if e.is_dir || e.size == 0 || e.size > MAX_CONTENT_SIZE || e.is_offline() || e.is_virtual() {
        return false;
    }
    if is_office(&e.ext) {
        return true;
    }
    !matches!(
        e.kind(),
        FileKind::Image | FileKind::RawImage | FileKind::Video | FileKind::Audio | FileKind::Archive | FileKind::Executable
    )
}

fn is_office(ext: &str) -> bool {
    matches!(ext, "docx" | "xlsx" | "pptx" | "docm" | "xlsm" | "odt" | "ods" | "odp")
}

/// What to search and where.
pub struct Job {
    /// Receiver of the events (a tab, or the quick search palette).
    pub tab: u64,
    pub req: u64,
    /// Folders walked (e.g. every drive for "whole PC").
    pub roots: Vec<PathBuf>,
    /// Folders not to walk into (already covered by the index).
    pub skip: Vec<PathBuf>,
    pub show_hidden: bool,
    pub system_dirs: bool,
    /// Background search (palette): fewer threads, low priority.
    pub light: bool,
    pub max_results: usize,
}

/// Every local drive (fixed, removable, RAM disks), nested mounts removed.
pub fn whole_pc_roots() -> Vec<PathBuf> {
    use crate::model::DriveKind;
    let mut roots: Vec<PathBuf> = crate::fs::drives::cached()
        .into_iter()
        .filter(|d| matches!(d.kind, DriveKind::Fixed | DriveKind::Removable | DriveKind::Ram) && d.total > 0)
        .map(|d| d.path)
        .collect();
    if roots.is_empty() {
        roots = crate::fs::drives::cached().into_iter().map(|d| d.path).collect();
    }
    roots.sort_by_key(|p| p.as_os_str().len());
    let mut out: Vec<PathBuf> = Vec::new();
    for r in roots {
        if !out.iter().any(|o| crate::util::path_starts_with(&r, o)) {
            out.push(r);
        }
    }
    out
}

/// Runs a deep search and streams results / progress to the receiver.
pub fn run(job: Job, matcher: &Matcher, needle: Option<Needle>, cancel: &Arc<AtomicBool>) -> Progress {
    let Job { tab, req, roots, skip, show_hidden, system_dirs, light, max_results } = job;
    let started = Instant::now();
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let walkers = if light { cores.clamp(2, 8) } else { (cores * 2).clamp(4, 32) };
    let readers = if needle.is_some() { cores.clamp(2, 16) } else { 0 };
    let content = needle.is_some();
    let sh = Shared {
        tab,
        req,
        c: Counters::default(),
        stop: AtomicBool::new(false),
        cancel,
        pending: Mutex::new((Vec::new(), Instant::now())),
        slots: Mutex::new(HashMap::new()),
        max_results,
    };
    sh.c.dirs_found.store(roots.len() as u64, Ordering::Relaxed);
    let walking = AtomicBool::new(true);
    let done = AtomicBool::new(false);
    let (tx, rx) = crossbeam_channel::bounded::<FileEntry>(8192);
    std::thread::scope(|s| {
        // Content readers.
        let mut reader_handles = Vec::new();
        for _ in 0..readers {
            let rx = rx.clone();
            let sh = &sh;
            let Some(needle) = needle.as_ref() else { break };
            reader_handles.push(s.spawn(move || {
                let mut buf = vec![0u8; CHUNK + needle.lower.len() + 8];
                for e in rx {
                    if sh.stopped() {
                        continue; // drain so the walkers never block
                    }
                    sh.set_slot(e.path.to_string_lossy().into_owned());
                    let hit = if is_office(&e.ext) {
                        office_contains(&e.path, needle, sh)
                    } else {
                        file_contains(&e.path, needle, &mut buf, sh)
                    };
                    sh.c.files_read.fetch_add(1, Ordering::Relaxed);
                    sh.c.bytes_done.fetch_add(e.size, Ordering::Relaxed);
                    if hit {
                        sh.found(e);
                    }
                    sh.clear_slot();
                }
            }));
        }
        drop(rx);
        // Progress ticker.
        let (sh_r, walking_r) = (&sh, &walking);
        let done_r = &done;
        s.spawn(move || {
            while !done_r.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
                if sh_r.cancel.load(Ordering::Relaxed) {
                    sh_r.stop.store(true, Ordering::Relaxed);
                }
                let p = sh_r.progress(started, walkers + readers, content, walking_r.load(Ordering::Relaxed));
                emit(AppEvent::SearchProgress { tab, req, progress: p });
                let mut pend = sh_r.pending.lock();
                if pend.1.elapsed().as_millis() > 150 {
                    sh_r.flush_locked(&mut pend);
                }
            }
        });
        // Walkers (this call returns when the whole tree has been listed).
        let roots: Vec<(PathBuf, ())> = roots.into_iter().map(|r| (r, ())).collect();
        crate::fs::walk::walk_roots(roots, walkers, &sh.stop, light, |dir, _, entries| {
            if sh.stopped() {
                sh.stop.store(true, Ordering::Relaxed);
                return Vec::new();
            }
            sh.set_slot(dir.to_string_lossy().into_owned());
            let mut sub = Vec::new();
            let mut nfiles = 0u64;
            for e in entries {
                if e.is_hidden() && !show_hidden {
                    continue;
                }
                if crate::fs::walk::descend(&e)
                    && (system_dirs || !crate::search::is_system_dir(&e.path))
                    && !skip.iter().any(|k| crate::util::paths_equal(k, &e.path))
                {
                    sub.push((e.path.clone(), ()));
                }
                if !e.is_dir {
                    nfiles += 1;
                }
                let lname = e.name.to_lowercase();
                if matcher.matches(&lname, e.is_dir) {
                    sh.found(e);
                } else if content && content_candidate(&e) && matcher.filters_match(&lname, e.is_dir) {
                    sh.c.bytes_queued.fetch_add(e.size, Ordering::Relaxed);
                    if tx.send(e).is_err() {
                        break;
                    }
                }
            }
            sh.c.files.fetch_add(nfiles, Ordering::Relaxed);
            sh.c.dirs_found.fetch_add(sub.len() as u64, Ordering::Relaxed);
            sh.c.dirs_done.fetch_add(1, Ordering::Relaxed);
            sh.clear_slot();
            sub
        });
        walking.store(false, Ordering::Relaxed);
        // Closing the channel lets the readers finish the queue and exit.
        drop(tx);
        for h in reader_handles {
            let _ = h.join();
        }
        done.store(true, Ordering::Relaxed);
    });
    let mut p = sh.pending.lock();
    sh.flush_locked(&mut p);
    drop(p);
    let mut fin = sh.progress(started, walkers + readers, content, false);
    fin.current.clear();
    fin.finished = true;
    fin.stopped = cancel.load(Ordering::Relaxed) || sh.stop.load(Ordering::Relaxed);
    emit(AppEvent::SearchProgress { tab, req, progress: fin.clone() });
    fin
}

/// Lowercases ASCII letters in place (fast path for ASCII needles).
#[inline]
fn lower_ascii(b: &mut [u8]) {
    b.make_ascii_lowercase();
}

fn file_contains(path: &Path, needle: &Needle, buf: &mut [u8], sh: &Shared) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let keep = needle.lower.len().saturating_sub(1);
    let mut carry = 0usize;
    let mut first = true;
    let mut utf16 = false;
    let mut text16 = String::new();
    loop {
        if sh.stopped() {
            return false;
        }
        // The first read is small: most binary files are rejected after 8 KB.
        let want = if first { 8192 } else { CHUNK };
        let n = match f.read(&mut buf[carry..carry + want]) {
            Ok(0) | Err(_) => return false,
            Ok(n) => n,
        };
        sh.c.bytes_read.fetch_add(n as u64, Ordering::Relaxed);
        let len = carry + n;
        if first {
            first = false;
            let head = &buf[..len.min(8192)];
            if head.starts_with(&[0xFF, 0xFE]) {
                utf16 = true;
            } else if memchr::memchr(0, head).is_some() {
                return false; // binary file
            }
        }
        if utf16 {
            // UTF-16LE text (Windows "Unicode" files): decode and compare.
            let even = len & !1;
            let units: Vec<u16> = buf[..even].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            text16.push_str(&String::from_utf16_lossy(&units).to_lowercase());
            if text16.contains(&needle.lower) {
                return true;
            }
            let cut = text16.len().saturating_sub(needle.lower.len() * 4);
            let cut = (0..=cut).rev().find(|&i| text16.is_char_boundary(i)).unwrap_or(0);
            text16.drain(..cut);
            let rest = len - even;
            buf.copy_within(even..len, 0);
            carry = rest;
            continue;
        }
        let hit = if needle.ascii {
            lower_ascii(&mut buf[carry..len]);
            needle.finder.find(&buf[..len]).is_some()
        } else {
            String::from_utf8_lossy(&buf[..len]).to_lowercase().contains(&needle.lower)
        };
        if hit {
            return true;
        }
        // Keep the tail so a match across two chunks is found.
        let k = keep.min(len);
        buf.copy_within(len - k..len, 0);
        carry = k;
    }
}

/// Word / Excel / PowerPoint / OpenDocument: zipped XML parts.
fn office_contains(path: &Path, needle: &Needle, sh: &Shared) -> bool {
    let Ok(f) = std::fs::File::open(path) else { return false };
    let Ok(mut z) = zip::ZipArchive::new(std::io::BufReader::new(f)) else { return false };
    let mut data = Vec::new();
    for i in 0..z.len() {
        if sh.stopped() {
            return false;
        }
        let Ok(mut entry) = z.by_index(i) else { continue };
        let Ok(name) = entry.name().map(|n| n.to_ascii_lowercase()) else { continue };
        let text_part = name.ends_with(".xml")
            && (name.starts_with("word/") || name.starts_with("xl/") || name.starts_with("ppt/slides/") || name == "content.xml");
        if !text_part || entry.size() > MAX_CONTENT_SIZE {
            continue;
        }
        data.clear();
        if entry.read_to_end(&mut data).is_err() {
            continue;
        }
        sh.c.bytes_read.fetch_add(data.len() as u64, Ordering::Relaxed);
        let hit = if needle.ascii {
            data.make_ascii_lowercase();
            needle.finder.find(&data).is_some()
        } else {
            String::from_utf8_lossy(&data).to_lowercase().contains(&needle.lower)
        };
        if hit {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_in(dir: &Path, query: &str, content: bool) -> Progress {
        let cancel = Arc::new(AtomicBool::new(false));
        let needle = if content { Needle::from_query(query) } else { None };
        let job = Job {
            tab: 0,
            req: 0,
            roots: vec![dir.to_path_buf()],
            skip: Vec::new(),
            show_hidden: true,
            system_dirs: true,
            light: false,
            max_results: crate::search::MAX_RESULTS,
        };
        run(job, &Matcher::parse(query), needle, &cancel)
    }

    #[test]
    fn finds_names_and_contents() {
        let d = std::env::temp_dir().join(format!("myexplorer-deep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let deep = d.join("a").join("b").join("c");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("notes.txt"), "Some text with the Magic Word inside").unwrap();
        std::fs::write(d.join("a").join("magic word.md"), "name match").unwrap();
        std::fs::write(d.join("other.txt"), "nothing here").unwrap();
        // Match straddling the 1 MB chunk boundary.
        let mut big = vec![b'x'; CHUNK - 3];
        big.extend_from_slice(b"MAGIC WORD");
        big.extend(std::iter::repeat_n(b'y', 1000));
        std::fs::write(d.join("big.log"), &big).unwrap();
        // UTF-16LE file with BOM.
        let mut u16f = vec![0xFF, 0xFE];
        for c in "hello magic word".encode_utf16() {
            u16f.extend_from_slice(&c.to_le_bytes());
        }
        std::fs::write(d.join("unicode.txt"), &u16f).unwrap();
        // Binary file: never matched by content.
        let mut bin = vec![0u8; 100];
        bin.extend_from_slice(b"magic word");
        std::fs::write(d.join("data.bin"), &bin).unwrap();

        let names = run_in(&d, "magic word", false);
        assert_eq!(names.matches, 1, "name-only search");
        assert!(names.dirs_done >= 4);
        let all = run_in(&d, "magic word", true);
        // name match + notes.txt + big.log + unicode.txt
        assert_eq!(all.matches, 4);
        assert!(all.bytes_read > CHUNK as u64);
        let _ = std::fs::remove_dir_all(&d);
    }
}
