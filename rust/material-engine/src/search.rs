//! Search: query parsing / matching, and search jobs that use the in-memory
//! index when it covers the scope (instant) or a parallel live walk otherwise.

use crate::events::{emit, AppEvent};
use crate::model::{EntryExtra, FileEntry, FileKind, ATTR_HIDDEN, ATTR_SYSTEM};
use memchr::memmem;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

pub const MAX_RESULTS: usize = 20_000;

#[allow(clippy::large_enum_variant)]
enum Term {
    Sub(memmem::Finder<'static>),
    Glob(Vec<char>),
    Ext(Vec<String>),
    Kind(Vec<FileKind>),
}

pub struct Matcher {
    terms: Vec<Term>,
    pub folders: bool,
}

impl Matcher {
    pub fn parse(query: &str) -> Matcher {
        let mut terms = Vec::new();
        for raw in query.split_whitespace() {
            let lower = raw.to_lowercase();
            if let Some(v) = lower
                .strip_prefix("ext:")
                .or_else(|| lower.strip_prefix("extension:"))
            {
                let exts = v
                    .split([',', ';'])
                    .map(|e| e.trim_start_matches("*.").trim_start_matches('.').to_string())
                    .filter(|e| !e.is_empty())
                    .collect::<Vec<_>>();
                if !exts.is_empty() {
                    terms.push(Term::Ext(exts));
                }
            } else if let Some(v) = lower
                .strip_prefix("kind:")
                .or_else(|| lower.strip_prefix("type:"))
                .or_else(|| lower.strip_prefix("genre:"))
            {
                let kinds = match v {
                    "image" | "images" | "picture" | "pictures" | "photo" | "photos" => {
                        vec![FileKind::Image, FileKind::RawImage]
                    }
                    "video" | "videos" | "movie" | "film" => vec![FileKind::Video],
                    "music" | "audio" | "musique" | "son" => vec![FileKind::Audio],
                    "document" | "documents" | "doc" | "docs" => vec![
                        FileKind::Pdf,
                        FileKind::Text,
                        FileKind::Word,
                        FileKind::Excel,
                        FileKind::PowerPoint,
                    ],
                    "archive" | "zip" => vec![FileKind::Archive],
                    "code" | "source" => vec![FileKind::Code],
                    "program" | "app" | "application" | "exe" => vec![FileKind::Executable],
                    "folder" | "folders" | "dossier" => vec![FileKind::Folder],
                    _ => continue,
                };
                terms.push(Term::Kind(kinds));
            } else if lower.contains('*') || lower.contains('?') {
                terms.push(Term::Glob(lower.chars().collect()));
            } else {
                terms.push(Term::Sub(memmem::Finder::new(lower.as_bytes()).into_owned()));
            }
        }
        Matcher {
            terms,
            folders: true,
        }
    }

    pub fn images() -> Matcher {
        Matcher {
            terms: vec![Term::Kind(vec![FileKind::Image, FileKind::RawImage])],
            folders: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// Only the filter terms (`ext:`, `kind:`) — used for content search,
    /// where the free text is looked for inside the file instead.
    pub fn filters_match(&self, lname: &str, is_dir: bool) -> bool {
        self.terms.iter().all(|term| match term {
            Term::Sub(_) | Term::Glob(_) => true,
            Term::Ext(exts) => !is_dir && exts.contains(&crate::util::ext_of(lname)),
            Term::Kind(kinds) => {
                let k = if is_dir { FileKind::Folder } else { FileKind::from_ext(&crate::util::ext_of(lname)) };
                kinds.contains(&k)
            }
        })
    }

    /// `lname` must be lowercase.
    #[inline]
    pub fn matches(&self, lname: &str, is_dir: bool) -> bool {
        if is_dir && !self.folders {
            return false;
        }
        if self.terms.is_empty() {
            return false;
        }
        for term in &self.terms {
            let ok = match term {
                Term::Sub(f) => f.find(lname.as_bytes()).is_some(),
                Term::Glob(p) => crate::util::wildcard_match(p, lname),
                Term::Ext(exts) => {
                    !is_dir && {
                        let e = crate::util::ext_of(lname);
                        exts.contains(&e)
                    }
                }
                Term::Kind(kinds) => {
                    let k = if is_dir {
                        FileKind::Folder
                    } else {
                        FileKind::from_ext(&crate::util::ext_of(lname))
                    };
                    kinds.contains(&k)
                }
            };
            if !ok {
                return false;
            }
        }
        true
    }
}

/// Starts a search job. Results are streamed to the tab as `SearchBatch` events.
static USE_INDEX: AtomicBool = AtomicBool::new(true);
static SYSTEM_DIRS: AtomicBool = AtomicBool::new(false);

/// Search options: use the index when available, and whether live searches
/// walk into system directories (Windows, Program Files, /proc...).
pub fn set_options(use_index: bool, system_dirs: bool) {
    USE_INDEX.store(use_index, Ordering::Relaxed);
    SYSTEM_DIRS.store(system_dirs, Ordering::Relaxed);
}

pub fn system_dirs_enabled() -> bool {
    SYSTEM_DIRS.load(Ordering::Relaxed)
}

pub(crate) fn is_system_dir(path: &std::path::Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if cfg!(windows) {
        matches!(
            name.as_str(),
            "windows" | "program files" | "program files (x86)" | "programdata" | "$recycle.bin" | "system volume information" | "$windows.~bt" | "$windows.~ws" | "recovery"
        ) && path.parent().is_some_and(|p| p.parent().is_none())
    } else {
        matches!(path.to_str(), Some("/proc" | "/sys" | "/dev" | "/run" | "/boot" | "/usr" | "/lib" | "/lib64" | "/bin" | "/sbin" | "/snap" | "/var/lib"))
    }
}

/// Deep search options (see `deepsearch`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Deep {
    /// Walk every sub-folder (never the index), with progress.
    pub deep: bool,
    /// Also look inside file contents (`query` text).
    pub content: bool,
    /// Search every drive of the PC instead of the current location.
    pub pc: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn start(
    tab: u64,
    req: u64,
    scope: PathBuf,
    query: &str,
    matcher: Matcher,
    show_hidden: bool,
    deep: Deep,
    cancel: Arc<AtomicBool>,
) {
    let needle = if deep.content { crate::deepsearch::Needle::from_query(query) } else { None };
    std::thread::Builder::new()
        .name("search".into())
        .spawn(move || {
            if deep.deep {
                if !matcher.is_empty() || needle.is_some() {
                    let roots = if deep.pc { crate::deepsearch::whole_pc_roots() } else { vec![scope] };
                    let job = crate::deepsearch::Job {
                        tab,
                        req,
                        roots,
                        skip: Vec::new(),
                        show_hidden,
                        system_dirs: SYSTEM_DIRS.load(Ordering::Relaxed),
                        light: false,
                        max_results: MAX_RESULTS,
                    };
                    crate::deepsearch::run(job, &matcher, needle, &cancel);
                }
                emit(AppEvent::SearchDone {
                    tab,
                    req,
                    from_index: false,
                });
                return;
            }
            if matcher.is_empty() {
                emit(AppEvent::SearchDone {
                    tab,
                    req,
                    from_index: false,
                });
                return;
            }
            let indexed = if USE_INDEX.load(Ordering::Relaxed) {
                crate::index::search(&scope, &matcher, MAX_RESULTS, &cancel)
            } else {
                None
            };
            if let Some(mut results) = indexed {
                if !show_hidden {
                    results.retain(|e| e.attrs & (ATTR_HIDDEN | ATTR_SYSTEM) == 0);
                }
                for chunk in results.chunks(4096) {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    emit(AppEvent::SearchBatch {
                        tab,
                        req,
                        entries: chunk.to_vec(),
                    });
                }
                emit(AppEvent::SearchDone {
                    tab,
                    req,
                    from_index: true,
                });
                return;
            }
            live_search(tab, req, scope, &matcher, show_hidden, &cancel);
            if !cancel.load(Ordering::Relaxed) {
                emit(AppEvent::SearchDone {
                    tab,
                    req,
                    from_index: false,
                });
            }
        })
        .ok();
}

fn live_search(
    tab: u64,
    req: u64,
    scope: PathBuf,
    matcher: &Matcher,
    show_hidden: bool,
    cancel: &Arc<AtomicBool>,
) {
    let pending: Mutex<(Vec<FileEntry>, Instant, usize)> =
        Mutex::new((Vec::new(), Instant::now(), 0));
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8);
    let stop = AtomicBool::new(false);
    let system_dirs = SYSTEM_DIRS.load(Ordering::Relaxed);
    crate::fs::walk::walk(scope, (), threads, &stop, |dir, _, entries| {
        if cancel.load(Ordering::Relaxed) {
            stop.store(true, Ordering::Relaxed);
            return Vec::new();
        }
        let mut sub = Vec::new();
        let mut found = Vec::new();
        for e in entries {
            let hidden = e.attrs & (ATTR_HIDDEN | ATTR_SYSTEM) != 0;
            if hidden && !show_hidden {
                continue;
            }
            if crate::fs::walk::descend(&e) && (system_dirs || !is_system_dir(&e.path)) {
                sub.push((e.path.clone(), ()));
            }
            if matcher.matches(&e.name.to_lowercase(), e.is_dir) {
                let mut e = e;
                e.extra = Some(Box::new(EntryExtra {
                    location: dir.to_string_lossy().into_owned(),
                    ..Default::default()
                }));
                found.push(e);
            }
        }
        let mut p = pending.lock();
        p.2 += found.len();
        p.0.extend(found);
        if p.2 >= MAX_RESULTS {
            stop.store(true, Ordering::Relaxed);
        }
        if !p.0.is_empty() && (p.1.elapsed().as_millis() > 80 || p.0.len() > 2000) {
            let batch = std::mem::take(&mut p.0);
            p.1 = Instant::now();
            emit(AppEvent::SearchBatch {
                tab,
                req,
                entries: batch,
            });
        }
        sub
    });
    let rest = std::mem::take(&mut pending.lock().0);
    if !rest.is_empty() {
        emit(AppEvent::SearchBatch {
            tab,
            req,
            entries: rest,
        });
    }
}
