//! File operations (copy, move, delete, recycle, restore) running on
//! background threads with progress reporting, cancellation, Windows-style
//! conflict resolution ("Replace / Skip / Keep both") and undo.
//!
//! The built-in copy engine is inspired by TeraCopy: pause / resume, skip
//! the current file, optional CRC32 verification, failed files are skipped
//! and can be retried at the end, optional job queue (one transfer at a
//! time), and transfers are persisted in SQLite so an interrupted copy can be
//! resumed after a restart (partially copied files continue where they
//! stopped). Optionally, copies and moves can be delegated to Windows
//! (IFileOperation, the Explorer engine).

use crate::events::{emit, AppEvent, ConflictChoice, ConflictRequest};
use crate::i18n::t;
use crate::model::FileEntry;
use crate::util;
use parking_lot::{Mutex, RwLock};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpKind {
    Copy,
    Move,
    Delete,
    Recycle,
    Restore,
    Purge,
    Compress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Copied,
    Verified,
    Skipped,
    Failed,
}

#[derive(Clone, Debug)]
pub struct FileRec {
    pub name: String,
    pub size: u64,
    pub status: FileStatus,
}

pub struct OpState {
    pub id: u64,
    pub kind: OpKind,
    pub title: String,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub total_items: u64,
    pub done_items: u64,
    pub current: String,
    pub started: Instant,
    pub finished: bool,
    pub cancel: Arc<AtomicBool>,
    pub scanning: bool,
    /// TeraCopy-like controls and report.
    pub paused: Arc<AtomicBool>,
    pub skip: Arc<AtomicBool>,
    pub waiting: bool,
    pub verifying: bool,
    pub external: bool,
    pub cur_size: u64,
    pub cur_done: u64,
    pub files: Vec<FileRec>,
    pub failed: Vec<(PathBuf, PathBuf, String)>,
    pub skipped: u64,
    pub verified: u64,
    pub dismissed: bool,
    pub paused_time: std::time::Duration,
    /// Persisted job id (resumable transfer).
    pub job: Option<i64>,
    /// Bytes already present when resuming (excluded from the speed).
    pub resumed_bytes: u64,
    /// Copy: sources and destination folder (for "Copy as ZIP").
    pub srcs: Vec<PathBuf>,
    pub dest: Option<PathBuf>,
    /// The destination is a removable / USB / network location.
    pub dest_external: bool,
    /// "Copy as ZIP" clicked: cancel, then compress into a ZIP instead.
    pub switch_zip: bool,
    /// Top-level items this copy created (offered for deletion on cancel).
    pub made: Vec<PathBuf>,
}

impl OpState {
    fn record(&mut self, name: String, size: u64, status: FileStatus) {
        if self.files.len() >= 2000 {
            self.files.remove(0);
        }
        self.files.push(FileRec { name, size, status });
    }

    /// Transfer speed in bytes/s (pauses excluded).
    pub fn speed(&self) -> f64 {
        let secs = (self.started.elapsed().saturating_sub(self.paused_time)).as_secs_f64().max(0.2);
        self.done_bytes.saturating_sub(self.resumed_bytes) as f64 / secs
    }
}

/// Copy engine options (from the settings).
#[derive(Clone, Copy, Debug)]
pub struct CopyOptions {
    pub verify: bool,
    pub skip_errors: bool,
    pub queue: bool,
    pub keep_dates: bool,
    pub buffer_kb: u32,
    pub windows_engine: bool,
    pub persist: bool,
}

impl Default for CopyOptions {
    fn default() -> Self {
        CopyOptions {
            verify: false,
            skip_errors: true,
            queue: false,
            keep_dates: true,
            buffer_kb: 4096,
            windows_engine: false,
            persist: true,
        }
    }
}

fn options_lock() -> &'static RwLock<CopyOptions> {
    static O: OnceLock<RwLock<CopyOptions>> = OnceLock::new();
    O.get_or_init(|| RwLock::new(CopyOptions::default()))
}

pub fn set_options(o: CopyOptions) {
    *options_lock().write() = o;
}

pub fn options() -> CopyOptions {
    *options_lock().read()
}

/// Serializes transfers when the queue option is on.
fn queue_lock() -> &'static Mutex<()> {
    static Q: OnceLock<Mutex<()>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(()))
}

pub type OpHandle = Arc<Mutex<OpState>>;

fn ops() -> &'static Mutex<Vec<OpHandle>> {
    static OPS: OnceLock<Mutex<Vec<OpHandle>>> = OnceLock::new();
    OPS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Operations to show: running ones, and finished ones with failures until dismissed.
pub fn active() -> Vec<OpHandle> {
    let mut v = ops().lock();
    v.retain(|o| {
        let s = o.lock();
        !s.dismissed && (!s.finished || !s.failed.is_empty())
    });
    v.clone()
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub enum Op {
    Copy { srcs: Vec<PathBuf>, dest: PathBuf },
    Move { srcs: Vec<PathBuf>, dest: PathBuf },
    Delete { paths: Vec<PathBuf>, permanent: bool },
    Restore(Vec<trash::TrashItem>),
    Purge(Vec<trash::TrashItem>),
    /// Extract a whole archive into `dest` ("Extract all").
    Extract { archive: PathBuf, dest: PathBuf },
    /// Continue a transfer interrupted by a restart (persisted job).
    Resume { job: i64, srcs: Vec<PathBuf>, dest: PathBuf, is_move: bool },
    /// Copy again the files that failed (src, dst).
    Retry(Vec<(PathBuf, PathBuf)>),
    /// Create an archive (right-click > Compress).
    Compress(crate::compress::Job),
}

fn new_state(kind: OpKind, title: String, count: usize, job: Option<i64>) -> OpHandle {
    Arc::new(Mutex::new(OpState {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        kind,
        title,
        total_bytes: 0,
        done_bytes: 0,
        total_items: count as u64,
        done_items: 0,
        current: String::new(),
        started: Instant::now(),
        finished: false,
        cancel: Arc::new(AtomicBool::new(false)),
        scanning: true,
        paused: Arc::new(AtomicBool::new(false)),
        skip: Arc::new(AtomicBool::new(false)),
        waiting: false,
        verifying: false,
        external: false,
        cur_size: 0,
        cur_done: 0,
        files: Vec::new(),
        failed: Vec::new(),
        skipped: 0,
        verified: 0,
        dismissed: false,
        paused_time: std::time::Duration::ZERO,
        job,
        resumed_bytes: 0,
        srcs: Vec::new(),
        dest: None,
        dest_external: false,
        switch_zip: false,
        made: Vec::new(),
    }))
}

pub fn start(op: Op) {
    let (kind, title, count) = match &op {
        Op::Copy { srcs, dest } => (OpKind::Copy, format!("{} {} → {}", t("Copying"), describe(srcs), util::file_name_of(dest)), srcs.len()),
        Op::Move { srcs, dest } => (OpKind::Move, format!("{} {} → {}", t("Moving"), describe(srcs), util::file_name_of(dest)), srcs.len()),
        Op::Delete { paths, permanent } => (
            if *permanent { OpKind::Delete } else { OpKind::Recycle },
            format!("{} {}", t("Deleting"), describe(paths)),
            paths.len(),
        ),
        Op::Restore(items) => (OpKind::Restore, format!("{} {}", t("Restoring"), items.len()), items.len()),
        Op::Purge(items) => (OpKind::Purge, t("Emptying Recycle Bin").to_string(), items.len()),
        Op::Extract { archive, .. } => (OpKind::Copy, format!("{} \"{}\"", t("Extracting"), util::file_name_of(archive)), 1),
        Op::Resume { srcs, dest, is_move, .. } => (
            if *is_move { OpKind::Move } else { OpKind::Copy },
            format!("{} {} → {}", t("Resuming"), describe(srcs), util::file_name_of(dest)),
            srcs.len(),
        ),
        Op::Retry(pairs) => (OpKind::Copy, format!("{} ({})", t("Retrying failed files"), pairs.len()), pairs.len()),
        Op::Compress(job) => (OpKind::Compress, format!("{} {} → {}", t("Compressing"), describe(&job.srcs), util::file_name_of(&job.dest)), job.srcs.len()),
    };
    let opts = options();
    // Built-in transfers are persisted so they can be resumed after a restart.
    let virtual_src = |srcs: &[PathBuf]| srcs.iter().any(|p| crate::archive::split_virtual(p).is_some());
    let job: Option<i64> = match &op {
        Op::Resume { job, .. } => Some(*job),
        Op::Copy { srcs, dest } | Op::Move { srcs, dest }
            if opts.persist && !opts.windows_engine && !virtual_src(srcs) =>
        {
            let id = (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_micros())
                .unwrap_or(0)
                & 0x7FFF_FFFF_FFFF) as i64;
            crate::db::send(crate::db::DbCmd::PutJob {
                id,
                is_move: matches!(op, Op::Move { .. }),
                srcs: srcs.iter().map(|p| p.to_string_lossy().into_owned()).collect(),
                dest: dest.to_string_lossy().into_owned(),
            });
            Some(id)
        }
        _ => None,
    };
    let state = new_state(kind, title, count, job);
    if let Op::Copy { srcs, dest } = &op {
        let mut s = state.lock();
        s.srcs = srcs.clone();
        s.dest = Some(dest.clone());
    }
    ops().lock().push(state.clone());
    if let Some(id) = job {
        let st = state.clone();
        std::thread::Builder::new()
            .name("job-heartbeat".into())
            .spawn(move || {
                while !st.lock().finished {
                    crate::db::send(crate::db::DbCmd::TouchJob(id));
                    std::thread::sleep(std::time::Duration::from_secs(5));
                }
            })
            .ok();
    }
    std::thread::Builder::new()
        .name("file-op".into())
        .spawn(move || {
            crate::platform::init_com_for_thread();
            let result = run(op, &state);
            let cancelled = state.lock().cancel.load(Ordering::Relaxed);
            if let Some(id) = job {
                // Done (or cancelled by the user): no longer resumable.
                let _ = cancelled;
                crate::db::send(crate::db::DbCmd::DeleteJob(id));
            }
            {
                let mut s = state.lock();
                s.finished = true;
                let long = s.started.elapsed().as_secs() >= 5;
                if long && result.is_ok() && !cancelled && s.failed.is_empty() && !s.external {
                    emit(AppEvent::Toast(format!(
                        "{} · {} · {}/s",
                        t("Transfer complete"),
                        util::format_size(s.done_bytes),
                        util::format_size(s.speed() as u64)
                    )));
                }
            }
            if cancelled {
                after_cancel(&state);
            }
            let (error, refresh, select) = match result {
                Ok((refresh, select)) => (None, refresh, select),
                Err((e, refresh)) => (Some(e), refresh, Vec::new()),
            };
            emit(AppEvent::OpFinished {
                error,
                refresh,
                select,
            });
        })
        .ok();
}

/// A copy was cancelled: switch to a ZIP ("Copy as ZIP"), or offer to
/// delete what was already copied.
fn after_cancel(st: &OpHandle) {
    let (switch, made, kind, srcs, dest) = {
        let s = st.lock();
        (s.switch_zip, s.made.clone(), s.kind, s.srcs.clone(), s.dest.clone())
    };
    if kind != OpKind::Copy {
        return; // never offer to delete moved files
    }
    if switch {
        for p in &made {
            let _ = remove_path(p);
        }
        if let Some(dest) = dest {
            let format = crate::compress::Format::ZipDeflate;
            let job = crate::compress::Job {
                dest: crate::compress::default_dest(&srcs, &dest, format),
                srcs,
                format,
                level: 2, // "Fast": the device is the bottleneck
                threads: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4),
                password: None,
                solid: false,
                encrypt_names: false,
                // Part archives on the local disk: the slow device is written once.
                work_dir: Some(std::env::temp_dir()),
            };
            start(Op::Compress(job));
        }
    } else if !made.is_empty() {
        emit(AppEvent::CopyCancelled(made));
    }
}

/// Starts "Copy as ZIP" for a running copy.
pub fn switch_to_zip(op: &OpHandle) {
    let mut s = op.lock();
    s.switch_zip = true;
    s.paused.store(false, Ordering::Relaxed);
    s.cancel.store(true, Ordering::Relaxed);
}

fn describe(paths: &[PathBuf]) -> String {
    if paths.len() == 1 {
        format!("\"{}\"", util::file_name_of(&paths[0]))
    } else {
        format!("{} {}", paths.len(), t("items"))
    }
}

type OpResult = Result<(Vec<PathBuf>, Vec<PathBuf>), (String, Vec<PathBuf>)>;

fn run(op: Op, st: &OpHandle) -> OpResult {
    match op {
        Op::Copy { srcs, dest } | Op::Move { srcs, dest }
            if srcs.iter().any(|p| crate::archive::split_virtual(p).is_some()) =>
        {
            // Copying out of an archive = extraction (archives are read-only).
            let (virt, real): (Vec<PathBuf>, Vec<PathBuf>) =
                srcs.into_iter().partition(|p| crate::archive::split_virtual(p).is_some());
            let mut created = extract_members(&virt, &dest, st).map_err(|e| (e, vec![dest.clone()]))?;
            if !real.is_empty() {
                let (_, more) = transfer(real, dest.clone(), false, false, st)?;
                created.extend(more);
            }
            Ok((vec![dest], created))
        }
        Op::Copy { srcs, dest } | Op::Move { srcs, dest }
            if options().windows_engine && crate::platform::has_shell_transfer() =>
        {
            // Delegate to Windows (IFileOperation): native dialogs and progress.
            let is_move = matches!(st.lock().kind, OpKind::Move);
            {
                let mut s = st.lock();
                s.external = true;
                s.scanning = false;
            }
            let mut refresh = vec![dest.clone()];
            if is_move {
                refresh.extend(parents(&srcs));
            }
            crate::platform::shell_transfer(&srcs, &dest, is_move).map_err(|e| (e, refresh.clone()))?;
            Ok((refresh, Vec::new()))
        }
        Op::Copy { srcs, dest } => {
            st.lock().dest_external = crate::platform::is_external_location(&dest);
            transfer(srcs, dest, false, false, st)
        }
        Op::Move { srcs, dest } => transfer(srcs, dest, true, false, st),
        Op::Resume { srcs, dest, is_move, .. } => transfer(srcs, dest, is_move, true, st),
        Op::Retry(pairs) => retry(pairs, st),
        Op::Compress(job) => {
            let refresh = vec![job.dest.parent().map(Path::to_path_buf).unwrap_or_default()];
            let total = crate::compress::total_size(&job.srcs);
            let cancel = {
                let mut s = st.lock();
                s.total_bytes = total;
                s.scanning = false;
                s.cancel.clone()
            };
            let on_bytes = |n: u64| st.lock().done_bytes += n;
            let on_file = |name: &str| {
                let mut s = st.lock();
                if s.current != name {
                    s.current = name.to_string();
                }
            };
            let prog = crate::compress::Progress { cancel: &cancel, on_bytes: &on_bytes, on_file: &on_file };
            match crate::compress::run(&job, &prog) {
                Ok(()) => Ok((refresh, vec![job.dest])),
                Err(_) if cancel.load(Ordering::Relaxed) => Ok((refresh, Vec::new())), // cancelled: no error box
                Err(e) => Err((e, refresh)),
            }
        }
        Op::Extract { archive, dest } => {
            let cancel = st.lock().cancel.clone();
            {
                let mut s = st.lock();
                s.total_bytes = crate::archive::total_size(&archive, &[String::new()]);
                s.scanning = false;
            }
            let refresh = vec![dest.parent().map(Path::to_path_buf).unwrap_or_else(|| dest.clone())];
            std::fs::create_dir_all(&dest).map_err(|e| (e.to_string(), refresh.clone()))?;
            crate::archive::extract(&archive, &[(String::new(), dest.clone())], &cancel, |n, name| {
                let mut s = st.lock();
                s.done_bytes += n;
                if s.current != name {
                    s.current = name.to_string();
                }
            })
            .map_err(|e| (e, refresh.clone()))?;
            Ok((refresh, vec![dest]))
        }
        Op::Delete { paths, permanent } => {
            let refresh: Vec<PathBuf> = parents(&paths);
            if permanent {
                delete_permanently(&paths, st).map_err(|e| (e, refresh.clone()))?;
            } else {
                st.lock().scanning = false;
                trash::delete_all(&paths).map_err(|e| (e.to_string(), refresh.clone()))?;
                undo_push(UndoAction::Recycled(paths.clone()));
            }
            Ok((refresh, Vec::new()))
        }
        Op::Restore(items) => {
            st.lock().scanning = false;
            let refresh: Vec<PathBuf> = items.iter().map(|i| i.original_parent.clone()).collect();
            trash::os_limited::restore_all(items).map_err(|e| (e.to_string(), refresh.clone()))?;
            Ok((refresh, Vec::new()))
        }
        Op::Purge(items) => {
            st.lock().scanning = false;
            trash::os_limited::purge_all(items).map_err(|e| (e.to_string(), Vec::new()))?;
            Ok((Vec::new(), Vec::new()))
        }
    }
}

fn parents(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = paths
        .iter()
        .filter_map(|p| p.parent().map(Path::to_path_buf))
        .collect();
    v.sort();
    v.dedup();
    v
}

struct Ctx<'a> {
    st: &'a OpHandle,
    cancel: Arc<AtomicBool>,
    remembered: Option<ConflictChoice>,
    created: Vec<PathBuf>,
    resume: bool,
    opts: CopyOptions,
    paused: Arc<AtomicBool>,
    skip: Arc<AtomicBool>,
}

impl Ctx<'_> {
    fn new(st: &OpHandle, resume: bool) -> Ctx<'_> {
        let (cancel, paused, skip) = {
            let s = st.lock();
            (s.cancel.clone(), s.paused.clone(), s.skip.clone())
        };
        Ctx {
            st,
            cancel,
            remembered: None,
            created: Vec::new(),
            resume,
            opts: options(),
            paused,
            skip,
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Blocks while the transfer is paused.
    fn wait_if_paused(&self) {
        if !self.paused.load(Ordering::Relaxed) {
            return;
        }
        let t0 = Instant::now();
        while self.paused.load(Ordering::Relaxed) && !self.cancelled() {
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        self.st.lock().paused_time += t0.elapsed();
    }

    /// A file could not be copied: record it, and either continue (TeraCopy
    /// behavior) or abort the transfer.
    fn fail(&mut self, src: &Path, dst: &Path, e: &std::io::Error) -> std::io::Result<()> {
        let mut s = self.st.lock();
        s.failed.push((src.to_path_buf(), dst.to_path_buf(), e.to_string()));
        s.record(util::file_name_of(src), 0, FileStatus::Failed);
        drop(s);
        if self.opts.skip_errors {
            Ok(())
        } else {
            Err(std::io::Error::new(e.kind(), format!("{}: {}", util::file_name_of(src), e)))
        }
    }

    fn add_bytes(&self, n: u64) {
        self.st.lock().done_bytes += n;
    }

    fn resolve(&mut self, src: &Path, dst: &Path) -> ConflictChoice {
        if let Some(c) = self.remembered {
            return c;
        }
        let s = FileEntry::from_path(src);
        let d = FileEntry::from_path(dst);
        let (tx, rx) = crossbeam_channel::bounded(1);
        emit(AppEvent::Conflict(ConflictRequest {
            src: src.to_path_buf(),
            dst: dst.to_path_buf(),
            src_size: s.as_ref().map_or(0, |e| e.size),
            dst_size: d.as_ref().map_or(0, |e| e.size),
            src_modified: s.as_ref().map_or(0, |e| e.modified),
            dst_modified: d.as_ref().map_or(0, |e| e.modified),
            reply: tx,
        }));
        match rx.recv() {
            Ok((choice, all)) => {
                if all {
                    self.remembered = Some(choice);
                }
                choice
            }
            Err(_) => ConflictChoice::Cancel,
        }
    }
}

/// Extracts archive members (virtual paths) into `dest`, with conflict prompts.
fn extract_members(paths: &[PathBuf], dest: &Path, st: &OpHandle) -> Result<Vec<PathBuf>, String> {
    let cancel = st.lock().cancel.clone();
    let mut groups: Vec<(PathBuf, Vec<String>)> = Vec::new();
    for p in paths {
        if let Some((archive, inner)) = crate::archive::split_virtual(p) {
            match groups.iter_mut().find(|(a, _)| *a == archive) {
                Some((_, v)) => v.push(inner),
                None => groups.push((archive, vec![inner])),
            }
        }
    }
    {
        let mut s = st.lock();
        s.total_bytes = groups.iter().map(|(a, i)| crate::archive::total_size(a, i)).sum();
        s.total_items = paths.len() as u64;
        s.scanning = false;
    }
    let mut ctx = Ctx::new(st, false);
    for (archive, inners) in groups {
        let mut items = Vec::new();
        for inner in inners {
            let name = inner.rsplit('/').next().unwrap_or(&inner).to_string();
            let mut dst = dest.join(&name);
            if dst.exists() {
                let src = crate::archive::virtual_path(&archive, &inner);
                match ctx.resolve(&src, &dst) {
                    ConflictChoice::Replace => {}
                    ConflictChoice::Skip => continue,
                    ConflictChoice::KeepBoth => dst = util::unique_path(dest, &name, dst.is_dir(), false),
                    ConflictChoice::Cancel => return Ok(ctx.created),
                }
            }
            items.push((inner, dst));
        }
        if items.is_empty() {
            continue;
        }
        let made = crate::archive::extract(&archive, &items, &cancel, |n, name| {
            let mut s = st.lock();
            s.done_bytes += n;
            if s.current != name {
                s.current = name.to_string();
            }
        })?;
        ctx.created.extend(made);
    }
    if !ctx.created.is_empty() {
        undo_push(UndoAction::Created(ctx.created.clone()));
    }
    Ok(ctx.created)
}

fn transfer(srcs: Vec<PathBuf>, dest: PathBuf, is_move: bool, resume: bool, st: &OpHandle) -> OpResult {
    let mut refresh = vec![dest.clone()];
    if is_move {
        refresh.extend(parents(&srcs));
    }
    let cancel = st.lock().cancel.clone();
    // Queue: one transfer at a time (avoids disk thrashing, like TeraCopy).
    let _queue = if options().queue {
        st.lock().waiting = true;
        let g = queue_lock().lock();
        st.lock().waiting = false;
        Some(g)
    } else {
        None
    };

    // Pre-scan for progress (bytes and item count).
    let (bytes, files, dirs) = crate::fs::walk::measure(&srcs, &cancel, |_, _, _| {});
    {
        let mut s = st.lock();
        s.total_bytes = bytes;
        s.total_items = files + dirs;
        s.scanning = false;
    }

    let mut ctx = Ctx::new(st, resume);
    let mut moved_pairs = Vec::new();
    let mut errors = Vec::new();
    // Top-level items that did not exist before this copy.
    let mut made: Vec<PathBuf> = Vec::new();

    for src in &srcs {
        if ctx.cancelled() {
            break;
        }
        let Some(name) = src.file_name() else { continue };
        let src_is_dir = src.is_dir();
        let same_folder = src.parent().is_some_and(|p| util::paths_equal(p, &dest));
        let mut dst = dest.join(name);
        if src_is_dir && util::path_starts_with(&dest, src) {
            errors.push(format!(
                "{}: the destination folder is a subfolder of the source folder.",
                util::file_name_of(src)
            ));
            continue;
        }
        if same_folder {
            if is_move || resume {
                continue;
            }
            dst = util::unique_path(&dest, &name.to_string_lossy(), src_is_dir, true);
        } else if dst.exists() && !src_is_dir && !resume {
            match ctx.resolve(src, &dst) {
                ConflictChoice::Replace => {}
                ConflictChoice::Skip => continue,
                ConflictChoice::KeepBoth => {
                    dst = util::unique_path(&dest, &name.to_string_lossy(), false, false)
                }
                ConflictChoice::Cancel => {
                    cancel.store(true, Ordering::Relaxed);
                    break;
                }
            }
        }
        st.lock().current = util::file_name_of(src);

        if is_move {
            // Fast path: same volume rename.
            let can_rename = !(dst.exists() && src_is_dir);
            if can_rename {
                if dst.exists() && !src_is_dir {
                    let _ = std::fs::remove_file(&dst);
                }
                if std::fs::rename(src, &dst).is_ok() {
                    let size = FileEntry::from_path(&dst).map_or(0, |e| e.size);
                    ctx.add_bytes(size);
                    st.lock().done_items += 1;
                    moved_pairs.push((src.clone(), dst.clone()));
                    ctx.created.push(dst);
                    continue;
                }
            }
            // Cross-volume (or merge): copy then delete source — only if every
            // file of this item was copied (never lose data on errors/skips).
            let (failed_before, skipped_before) = {
                let s = st.lock();
                (s.failed.len(), s.skipped)
            };
            let res = copy_item(src, &dst, &mut ctx);
            let complete = {
                let s = st.lock();
                s.failed.len() == failed_before && s.skipped == skipped_before
            };
            match res {
                Ok(()) if !ctx.cancelled() && !complete => ctx.created.push(dst),
                Ok(()) if !ctx.cancelled() => {
                    if let Err(e) = remove_path(src) {
                        errors.push(format!("{}: {}", util::file_name_of(src), e));
                    } else {
                        moved_pairs.push((src.clone(), dst.clone()));
                    }
                    ctx.created.push(dst);
                }
                Ok(()) => {}
                Err(e) => errors.push(format!("{}: {}", util::file_name_of(src), e)),
            }
        } else {
            if !dst.exists() {
                made.push(dst.clone());
            }
            match copy_item(src, &dst, &mut ctx) {
                Ok(()) => ctx.created.push(dst),
                Err(e) => errors.push(format!("{}: {}", util::file_name_of(src), e)),
            }
        }
    }

    if ctx.cancelled() && !is_move {
        made.retain(|p| p.exists());
        st.lock().made = made;
    }
    if is_move && !moved_pairs.is_empty() {
        undo_push(UndoAction::Moved(moved_pairs));
    } else if !is_move && !ctx.created.is_empty() {
        undo_push(UndoAction::Created(ctx.created.clone()));
    }
    let created = std::mem::take(&mut ctx.created);
    if errors.is_empty() {
        Ok((refresh, created))
    } else {
        Err((errors.join("\n"), refresh))
    }
}

/// Persisted (interrupted) transfers that can be resumed.
/// The app is closing: running transfers become resumable right away at the
/// next start (their heartbeat is cleared).
pub fn release_jobs_on_exit() {
    for o in ops().lock().iter() {
        let s = o.lock();
        if let (false, Some(id)) = (s.finished, s.job) {
            crate::db::send(crate::db::DbCmd::ReleaseJob(id));
        }
    }
}

pub fn resumable_jobs() -> Vec<crate::db::Job> {
    crate::db::get_jobs()
}

fn copy_item(src: &Path, dst: &Path, ctx: &mut Ctx) -> std::io::Result<()> {
    ctx.wait_if_paused();
    if ctx.cancelled() {
        return Ok(());
    }
    let md = match std::fs::symlink_metadata(src) {
        Ok(m) => m,
        Err(e) => return ctx.fail(src, dst, &e),
    };
    if md.is_dir() {
        if let Err(e) = std::fs::create_dir_all(dst) {
            return ctx.fail(src, dst, &e);
        }
        ctx.st.lock().done_items += 1;
        let mut children: Vec<PathBuf> = match std::fs::read_dir(src) {
            Ok(rd) => rd.flatten().map(|d| d.path()).collect(),
            Err(e) => return ctx.fail(src, dst, &e),
        };
        children.sort();
        for child in children {
            if ctx.cancelled() {
                break;
            }
            let Some(name) = child.file_name() else { continue };
            let mut target = dst.join(name);
            if target.exists() && !child.is_dir() && !ctx.resume {
                match ctx.resolve(&child, &target) {
                    ConflictChoice::Replace => {}
                    ConflictChoice::Skip => continue,
                    ConflictChoice::KeepBoth => {
                        target = util::unique_path(dst, &name.to_string_lossy(), false, false)
                    }
                    ConflictChoice::Cancel => {
                        ctx.cancel.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            }
            copy_item(&child, &target, ctx)?;
        }
        Ok(())
    } else {
        ctx.st.lock().current = util::file_name_of(src);
        match copy_file(src, dst, md.len(), ctx) {
            Ok(status) => {
                let mut s = ctx.st.lock();
                s.done_items += 1;
                match status {
                    FileStatus::Skipped => s.skipped += 1,
                    FileStatus::Verified => s.verified += 1,
                    _ => {}
                }
                s.record(util::file_name_of(src), md.len(), status);
                Ok(())
            }
            Err(e) => {
                if !ctx.resume {
                    let _ = std::fs::remove_file(dst);
                }
                ctx.st.lock().done_items += 1;
                ctx.fail(src, dst, &e)
            }
        }
    }
}

fn crc32_of(path: &Path, ctx: &Ctx) -> std::io::Result<u32> {
    let mut f = std::fs::File::open(path)?;
    let mut h = crc32fast::Hasher::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if ctx.cancelled() {
            break;
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize())
}

fn same_time(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    match (a.modified(), b.modified()) {
        (Ok(x), Ok(y)) => {
            let d = if x > y { x.duration_since(y) } else { y.duration_since(x) };
            d.map(|d| d.as_secs() <= 2).unwrap_or(false)
        }
        _ => false,
    }
}

/// Copies one file. Returns how it ended (copied, verified or skipped).
fn copy_file(src: &Path, dst: &Path, len: u64, ctx: &Ctx) -> std::io::Result<FileStatus> {
    use std::io::Seek;
    ctx.skip.store(false, Ordering::Relaxed);
    let src_md = std::fs::metadata(src)?;
    // Resume: finished files are skipped, partial ones continue at their size.
    let mut offset = 0u64;
    if ctx.resume {
        if let Ok(dm) = std::fs::metadata(dst) {
            if dm.len() == len && same_time(&src_md, &dm) {
                ctx.add_bytes(len);
                ctx.st.lock().resumed_bytes += len;
                return Ok(FileStatus::Copied);
            }
            if dm.len() < len {
                offset = dm.len();
            }
        }
    }
    {
        let mut s = ctx.st.lock();
        s.cur_size = len;
        s.cur_done = offset;
        s.done_bytes += offset;
        s.resumed_bytes += offset;
    }
    const SMALL: u64 = 1024 * 1024;
    if len < SMALL && offset == 0 {
        std::fs::copy(src, dst)?;
        ctx.add_bytes(len);
    } else {
        let mut input = std::fs::File::open(src)?;
        let mut output = if offset > 0 {
            input.seek(std::io::SeekFrom::Start(offset))?;
            std::fs::OpenOptions::new().append(true).open(dst)?
        } else {
            std::fs::File::create(dst)?
        };
        let mut buf = vec![0u8; (ctx.opts.buffer_kb.clamp(64, 65536) as usize) * 1024];
        loop {
            ctx.wait_if_paused();
            if ctx.cancelled() {
                drop(output);
                // Keep the partial file only if the job can be resumed later.
                if !ctx.opts.persist {
                    let _ = std::fs::remove_file(dst);
                }
                return Ok(FileStatus::Skipped);
            }
            if ctx.skip.swap(false, Ordering::Relaxed) {
                drop(output);
                let _ = std::fs::remove_file(dst);
                let rest = len.saturating_sub(ctx.st.lock().cur_done);
                ctx.add_bytes(rest);
                ctx.st.lock().resumed_bytes += rest; // not transferred: excluded from the speed
                return Ok(FileStatus::Skipped);
            }
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            output.write_all(&buf[..n])?;
            let mut s = ctx.st.lock();
            s.done_bytes += n as u64;
            s.cur_done += n as u64;
        }
        output.flush()?;
        let _ = output.set_permissions(src_md.permissions());
        if ctx.opts.keep_dates {
            if let Ok(m) = src_md.modified() {
                let _ = output.set_modified(m);
            }
        }
    }
    if ctx.opts.verify && !ctx.cancelled() {
        ctx.st.lock().verifying = true;
        let a = crc32_of(src, ctx);
        let b = crc32_of(dst, ctx);
        ctx.st.lock().verifying = false;
        match (a, b) {
            (Ok(a), Ok(b)) if a == b => return Ok(FileStatus::Verified),
            (Ok(_), Ok(_)) => {
                return Err(std::io::Error::other(crate::i18n::t("verification failed (CRC32 mismatch)")))
            }
            (Err(e), _) | (_, Err(e)) => return Err(e),
        }
    }
    Ok(FileStatus::Copied)
}

/// Copies failed files again (TeraCopy "Retry").
fn retry(pairs: Vec<(PathBuf, PathBuf)>, st: &OpHandle) -> OpResult {
    let refresh: Vec<PathBuf> = parents(&pairs.iter().map(|(_, d)| d.clone()).collect::<Vec<_>>());
    let (bytes, files, dirs) = crate::fs::walk::measure(
        &pairs.iter().map(|(s, _)| s.clone()).collect::<Vec<_>>(),
        &st.lock().cancel.clone(),
        |_, _, _| {},
    );
    {
        let mut s = st.lock();
        s.total_bytes = bytes;
        s.total_items = files + dirs;
        s.scanning = false;
    }
    let mut ctx = Ctx::new(st, false);
    let mut created = Vec::new();
    for (src, dst) in pairs {
        if ctx.cancelled() {
            break;
        }
        if let Some(parent) = dst.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if copy_item(&src, &dst, &mut ctx).is_ok() {
            created.push(dst);
        }
    }
    Ok((refresh, created))
}

fn remove_path(p: &Path) -> std::io::Result<()> {
    let md = std::fs::symlink_metadata(p)?;
    let r = if md.is_dir() {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    };
    match r {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            // Read-only files on Windows: clear the flag and retry.
            let mut perm = md.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            let _ = std::fs::set_permissions(p, perm);
            if md.is_dir() {
                std::fs::remove_dir_all(p)
            } else {
                std::fs::remove_file(p)
            }
        }
        other => other,
    }
}

fn delete_permanently(paths: &[PathBuf], st: &OpHandle) -> Result<(), String> {
    let cancel = st.lock().cancel.clone();
    st.lock().scanning = false;
    let mut errors = Vec::new();
    for p in paths {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        st.lock().current = util::file_name_of(p);
        if let Err(e) = remove_path(p) {
            errors.push(format!("{}: {}", util::file_name_of(p), e));
        }
        st.lock().done_items += 1;
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

// ---------------------------------------------------------------------------
// Quick synchronous operations

pub fn rename(from: &Path, new_name: &str) -> Result<PathBuf, String> {
    if !util::is_valid_file_name(new_name) {
        return Err(format!(
            "{} \\ / : * ? \" < > |",
            t("A file name can't contain any of the following characters:")
        ));
    }
    let to = from
        .parent()
        .map(|p| p.join(new_name.trim_end()))
        .ok_or_else(|| "invalid path".to_string())?;
    if to == from {
        return Ok(to);
    }
    let case_only = util::paths_equal(&to, from);
    if to.exists() && !case_only {
        return Err(format!(
            "{} \"{}\"",
            t("The destination already has a file named"),
            new_name
        ));
    }
    std::fs::rename(from, &to).map_err(|e| e.to_string())?;
    undo_push(UndoAction::Renamed(from.to_path_buf(), to.clone()));
    Ok(to)
}

pub fn new_folder(dir: &Path) -> Result<PathBuf, String> {
    let p = util::unique_path(dir, t("New folder"), true, false);
    std::fs::create_dir(&p).map_err(|e| e.to_string())?;
    undo_push(UndoAction::Created(vec![p.clone()]));
    Ok(p)
}

pub fn new_text_file(dir: &Path) -> Result<PathBuf, String> {
    let p = util::unique_path(dir, &format!("{}.txt", t("New Text Document")), false, false);
    std::fs::File::create(&p).map_err(|e| e.to_string())?;
    undo_push(UndoAction::Created(vec![p.clone()]));
    Ok(p)
}

// ---------------------------------------------------------------------------
// Undo (Ctrl+Z)

pub enum UndoAction {
    Renamed(PathBuf, PathBuf),
    Moved(Vec<(PathBuf, PathBuf)>),
    Created(Vec<PathBuf>),
    Recycled(Vec<PathBuf>),
}

fn undo_stack() -> &'static Mutex<Vec<UndoAction>> {
    static U: OnceLock<Mutex<Vec<UndoAction>>> = OnceLock::new();
    U.get_or_init(|| Mutex::new(Vec::new()))
}

fn undo_push(a: UndoAction) {
    let mut s = undo_stack().lock();
    s.push(a);
    if s.len() > 50 {
        s.remove(0);
    }
}

pub fn can_undo() -> bool {
    !undo_stack().lock().is_empty()
}

/// Undoes the last operation. Returns the folders to refresh.
pub fn undo() -> Result<Vec<PathBuf>, String> {
    let Some(action) = undo_stack().lock().pop() else {
        return Ok(Vec::new());
    };
    match action {
        UndoAction::Renamed(from, to) => {
            std::fs::rename(&to, &from).map_err(|e| e.to_string())?;
            Ok(parents(&[from]))
        }
        UndoAction::Moved(pairs) => {
            let mut refresh = Vec::new();
            for (from, to) in pairs.iter().rev() {
                if std::fs::rename(to, from).is_err() {
                    // Cross volume: move back through the regular machinery.
                    if let Some(parent) = from.parent() {
                        start(Op::Move {
                            srcs: vec![to.clone()],
                            dest: parent.to_path_buf(),
                        });
                    }
                }
                refresh.extend(parents(&[from.clone(), to.clone()]));
            }
            Ok(refresh)
        }
        UndoAction::Created(paths) => {
            let refresh = parents(&paths);
            trash::delete_all(&paths).map_err(|e| e.to_string())?;
            Ok(refresh)
        }
        UndoAction::Recycled(paths) => {
            let refresh = parents(&paths);
            let items = trash::os_limited::list().map_err(|e| e.to_string())?;
            let mut wanted: Vec<trash::TrashItem> = Vec::new();
            for p in &paths {
                // Most recently deleted item with that original path.
                if let Some(it) = items
                    .iter()
                    .filter(|i| util::paths_equal(&i.original_path(), p))
                    .max_by_key(|i| i.time_deleted)
                {
                    wanted.push(it.clone());
                }
            }
            if !wanted.is_empty() {
                trash::os_limited::restore_all(wanted).map_err(|e| e.to_string())?;
            }
            Ok(refresh)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("myexplorer-ops-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn resume_continues_partial_file() {
        let d = tmpdir("resume");
        let (src, dst) = (d.join("a.bin"), d.join("b.bin"));
        let content = data(3 * 1024 * 1024 + 123);
        std::fs::write(&src, &content).unwrap();
        // An interrupted copy left the first megabyte.
        std::fs::write(&dst, &content[..1024 * 1024]).unwrap();
        let st = new_state(OpKind::Copy, String::new(), 1, None);
        let mut ctx = Ctx::new(&st, true);
        ctx.opts.verify = true;
        let status = copy_file(&src, &dst, content.len() as u64, &ctx).unwrap();
        assert_eq!(status, FileStatus::Verified);
        assert_eq!(std::fs::read(&dst).unwrap(), content);
        assert_eq!(st.lock().done_bytes, content.len() as u64);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn verify_detects_mismatch() {
        let d = tmpdir("verify");
        let (src, dst) = (d.join("a.bin"), d.join("b.bin"));
        let content = data(2 * 1024 * 1024);
        std::fs::write(&src, &content).unwrap();
        // Destination already complete in size but with different bytes and the
        // same mtime as the source: resume treats it as done, so copy without resume.
        let st = new_state(OpKind::Copy, String::new(), 1, None);
        let mut ctx = Ctx::new(&st, false);
        ctx.opts.verify = true;
        assert_eq!(copy_file(&src, &dst, content.len() as u64, &ctx).unwrap(), FileStatus::Verified);
        let mut bad = content.clone();
        bad[10] ^= 0xFF;
        std::fs::write(&dst, &bad).unwrap();
        let a = crc32_of(&src, &ctx).unwrap();
        let b = crc32_of(&dst, &ctx).unwrap();
        assert_ne!(a, b);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn move_transfer_removes_the_source_after_placing_it_in_destination() {
        let d = tmpdir("move");
        let source = d.join("source");
        let dest = d.join("destination");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        let src = source.join("move-me.txt");
        std::fs::write(&src, b"move").unwrap();

        let st = new_state(OpKind::Move, String::new(), 1, None);
        transfer(vec![src.clone()], dest.clone(), true, false, &st).unwrap();

        assert!(!src.exists());
        assert_eq!(std::fs::read(dest.join("move-me.txt")).unwrap(), b"move");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn transfer_continues_after_failed_file() {
        let d = tmpdir("skip");
        let src_dir = d.join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(src_dir.join("ok1.txt"), b"one").unwrap();
        std::fs::write(src_dir.join("ok2.txt"), b"two").unwrap();
        let dest = d.join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        // A source that disappears between scan and copy fails; the others are copied.
        let missing = src_dir.join("gone.txt");
        let st = new_state(OpKind::Copy, String::new(), 3, None);
        let srcs = vec![src_dir.join("ok1.txt"), missing.clone(), src_dir.join("ok2.txt")];
        let _ = transfer(srcs, dest.clone(), false, false, &st);
        assert!(dest.join("ok1.txt").exists());
        assert!(dest.join("ok2.txt").exists());
        let s = st.lock();
        assert_eq!(s.failed.len(), 1, "{:?}", s.failed);
        assert_eq!(s.failed[0].0, missing);
        drop(s);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn copy_as_zip_after_cancel() {
        let d = tmpdir("tozip");
        let src = d.join("photos");
        std::fs::create_dir_all(&src).unwrap();
        for i in 0..30 {
            std::fs::write(src.join(format!("p{i}.txt")), format!("data {i}").repeat(500)).unwrap();
        }
        let dest = d.join("usb");
        std::fs::create_dir_all(dest.join("photos")).unwrap();
        std::fs::write(dest.join("photos/p0.txt"), b"partial").unwrap();
        // State of a copy cancelled by "Copy as ZIP" after it created dest/photos.
        let st = new_state(OpKind::Copy, String::new(), 1, None);
        {
            let mut s = st.lock();
            s.srcs = vec![src.clone()];
            s.dest = Some(dest.clone());
            s.switch_zip = true;
            s.made = vec![dest.join("photos")];
        }
        after_cancel(&st);
        assert!(!dest.join("photos").exists(), "partial copy removed");
        let zip = dest.join("photos.zip");
        for _ in 0..200 {
            if zip.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let mut a = zip::ZipArchive::new(std::fs::File::open(&zip).unwrap()).unwrap();
        assert_eq!(a.len(), 31, "30 files + folder");
        let mut s = String::new();
        std::io::Read::read_to_string(&mut a.by_name("photos/p7.txt").unwrap(), &mut s).unwrap();
        assert_eq!(s, "data 7".repeat(500));
        let leftovers = std::fs::read_dir(&dest).unwrap().count();
        assert_eq!(leftovers, 1, "only the zip at the destination (parts were local)");
        let _ = std::fs::remove_dir_all(&d);
    }
}