//! Event bus from background workers to the UI thread.
//!
//! Workers call [`emit`]; the UI drains [`drain`] once per frame. Emitting
//! also wakes the UI (egui repaint request) so results appear immediately.

use crate::model::{DriveInfo, FileEntry, PortableDeviceInfo};
use crossbeam_channel::{unbounded, Receiver, Sender};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

pub enum AppEvent {
    /// Cached listing (memory or SQLite) shown instantly while the real scan runs.
    ListSnapshot {
        tab: u64,
        req: u64,
        entries: Arc<Vec<FileEntry>>,
    },
    ListBatch {
        tab: u64,
        req: u64,
        entries: Vec<FileEntry>,
    },
    ListDone {
        tab: u64,
        req: u64,
        error: Option<String>,
    },
    TrashListed {
        tab: u64,
        req: u64,
        entries: Vec<FileEntry>,
        items: Vec<trash::TrashItem>,
        error: Option<String>,
    },
    SearchBatch {
        tab: u64,
        req: u64,
        entries: Vec<FileEntry>,
    },
    /// Deep search progress (folders explored, bytes read, current work).
    SearchProgress {
        tab: u64,
        req: u64,
        progress: crate::deepsearch::Progress,
    },
    SearchDone {
        tab: u64,
        req: u64,
        from_index: bool,
    },
    DirChanged(PathBuf),
    /// A copy was cancelled; these top-level items were already copied.
    CopyCancelled(Vec<PathBuf>),
    TreeChildren {
        path: PathBuf,
        dirs: Vec<PathBuf>,
    },
    Drives(Vec<DriveInfo>),
    PortableDevices(Vec<PortableDeviceInfo>),
    OpFinished {
        error: Option<String>,
        refresh: Vec<PathBuf>,
        select: Vec<PathBuf>,
    },
    Conflict(ConflictRequest),
    FolderStats {
        id: u64,
        size: u64,
        files: u64,
        dirs: u64,
        done: bool,
    },
    DiskScanProgress {
        id: u64,
        progress: crate::disk_analyzer::DiskProgress,
    },
    DiskScanDone {
        id: u64,
        result: Result<crate::disk_analyzer::DiskAnalysis, String>,
    },
    Preview(crate::preview::PreviewResult),
    Toast(String),
    /// Result of importing Windows Explorer's pinned items: (folders, files).
    ExplorerPins(Result<(Vec<PathBuf>, Vec<PathBuf>), String>),
    /// Index results for the Ctrl+K palette.
    Quick {
        req: u64,
        entries: Vec<FileEntry>,
    },
    Fonts(Vec<(String, Vec<u8>, u32)>),
    /// Non-blocking startup snapshot loaded from SQLite after the first window frame.
    DbStartupData { pins: Vec<String>, recent: Vec<crate::db::RecentItem>, thumb_count: i64, jobs: Vec<crate::db::Job> },
    /// Shell/command-line start path resolved on a worker so UNC paths cannot
    /// delay creation of the initial native window.
    StartupPathResolved { folder: PathBuf, select: Option<PathBuf> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictChoice {
    Replace,
    Skip,
    KeepBoth,
    Cancel,
}

pub struct ConflictRequest {
    pub src: PathBuf,
    pub dst: PathBuf,
    pub src_size: u64,
    pub dst_size: u64,
    pub src_modified: i64,
    pub dst_modified: i64,
    pub reply: Sender<(ConflictChoice, bool)>,
}

struct Bus {
    tx: Sender<AppEvent>,
    rx: Receiver<AppEvent>,
    ctx: OnceLock<egui::Context>,
}

fn bus() -> &'static Bus {
    static BUS: OnceLock<Bus> = OnceLock::new();
    BUS.get_or_init(|| {
        let (tx, rx) = unbounded();
        Bus {
            tx,
            rx,
            ctx: OnceLock::new(),
        }
    })
}

pub fn set_context(ctx: egui::Context) {
    let _ = bus().ctx.set(ctx);
}

pub fn emit(ev: AppEvent) {
    let b = bus();
    let _ = b.tx.send(ev);
    if let Some(ctx) = b.ctx.get() {
        ctx.request_repaint();
    }
}

pub fn request_repaint() {
    if let Some(ctx) = bus().ctx.get() {
        ctx.request_repaint();
    }
}

pub fn egui_ctx() -> Option<&'static egui::Context> {
    bus().ctx.get()
}

/// Non-blocking drain of pending events (bounded to keep frames short).
pub fn drain(max: usize) -> Vec<AppEvent> {
    let b = bus();
    let mut v = Vec::new();
    while v.len() < max {
        match b.rx.try_recv() {
            Ok(e) => v.push(e),
            Err(_) => break,
        }
    }
    if !b.rx.is_empty() {
        request_repaint();
    }
    v
}
