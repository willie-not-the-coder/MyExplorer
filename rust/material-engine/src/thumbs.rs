//! Thumbnail service.
//!
//! * The UI asks for thumbnails of *visible* items only, every frame.
//! * Requests go on a LIFO stack so what is on screen right now is served
//!   first even while scrolling quickly through thousands of photos.
//! * A small bounded worker pool checks the SQLite cache (QOI blobs keyed by
//!   path + mtime + size) before decoding.
//! * Textures are uploaded straight from the workers and kept in an LRU
//!   bounded by GPU memory.
//! * Navigating bumps a generation counter which drops stale requests.

use crate::model::{FileEntry, FileKind};
use egui::{ColorImage, TextureHandle, TextureOptions};
use parking_lot::{Condvar, Mutex};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

pub const THUMB_SIZE: u32 = 256;
const MEMORY_BUDGET: usize = 256 * 1024 * 1024;
const MAX_PENDING: usize = 1600;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum ThumbKey {
    /// Thumbnail of the file content (pictures, videos, PDF...), 256 px.
    File(PathBuf),
    /// Icon of this very file (exe, shortcut) at an exact pixel size.
    Icon(PathBuf, u32),
    /// Per-extension system icon (".txt" icon is the same for every .txt),
    /// at an exact pixel size.
    Ext(String, u32),
}

/// Icon sizes Windows icons are designed for (Explorer uses these exact
/// sizes: 16 for Details/List, 32/48 for medium, 96/256 for large icons).
const ICON_SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

/// Nearest designed icon size for `px` physical pixels.
pub fn icon_bucket(px: u32) -> u32 {
    let px = px.max(1) as f32;
    *ICON_SIZES
        .iter()
        .min_by(|a, b| {
            let da = (**a as f32 / px).ln().abs();
            let db = (**b as f32 / px).ln().abs();
            da.total_cmp(&db)
        })
        .unwrap_or(&256)
}

enum SlotState {
    Pending(u64),
    Ready(TextureHandle),
    Failed,
}

struct Slot {
    state: SlotState,
    last_used: u64,
    bytes: usize,
}

#[derive(Clone)]
struct Job {
    key: ThumbKey,
    path: PathBuf,
    ext: String,
    mtime: i64,
    size: u64,
    gen: u64,
    mode: Mode,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Decode with built-in decoders (falls back to shell thumbnail on Windows).
    Image,
    /// Shell thumbnail only (videos, PDF, RAW...).
    Shell,
    /// Shell icon (exe, lnk, ico, or per-extension icons).
    Icon,
}

struct Inner {
    slots: Mutex<HashMap<ThumbKey, Slot>>,
    stack: Mutex<Vec<Job>>,
    cv: Condvar,
    gen: AtomicU64,
    frame: AtomicU64,
    bytes: AtomicU64,
}

fn inner() -> &'static Inner {
    static I: OnceLock<Inner> = OnceLock::new();
    I.get_or_init(|| {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .saturating_sub(2)
            .clamp(2, 4);
        for i in 0..threads {
            std::thread::Builder::new()
                .name(format!("thumb-{i}"))
                .spawn(worker)
                .ok();
        }
        Inner {
            slots: Mutex::new(HashMap::new()),
            stack: Mutex::new(Vec::new()),
            cv: Condvar::new(),
            gen: AtomicU64::new(1),
            frame: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
        }
    })
}

pub fn init() {
    let _ = inner();
}

/// How (and whether) this entry gets a thumbnail or a system icon.
/// `px`: size of the icon on screen in physical pixels; `thumb`: the view
/// is large enough to show content thumbnails.
fn mode_for(e: &FileEntry, system_icons: bool, px: u32, thumb: bool) -> Option<(ThumbKey, Mode)> {
    if e.is_dir || e.is_virtual() {
        return None;
    }
    let shell = crate::platform::supports_shell_images();
    let kind = e.kind();
    let size = icon_bucket(px);
    let ext_icon = || (shell && system_icons).then(|| (ThumbKey::Ext(e.ext.to_string(), size), Mode::Icon));
    if FileKind::is_builtin_image(&e.ext) {
        if !thumb {
            return ext_icon(); // small views show the type icon, like Explorer
        }
        // Cloud placeholders: ask the shell (cached thumbnail) instead of
        // reading the file, which would download it.
        if e.is_offline() {
            return shell.then(|| (ThumbKey::File(e.path.clone()), Mode::Shell));
        }
        return Some((ThumbKey::File(e.path.clone()), Mode::Image));
    }
    if !shell {
        return None;
    }
    match kind {
        FileKind::Image | FileKind::RawImage | FileKind::Video | FileKind::Pdf if thumb => {
            Some((ThumbKey::File(e.path.clone()), Mode::Shell))
        }
        FileKind::Executable | FileKind::Shortcut => Some((ThumbKey::Icon(e.path.clone(), size), Mode::Icon)),
        _ => ext_icon(),
    }
}

/// Whether thumbnails make sense for this entry at all (to avoid flicker).
pub fn eligible(e: &FileEntry, system_icons: bool) -> bool {
    mode_for(e, system_icons, 256, true).is_some()
}

/// Returns the thumbnail texture if ready, otherwise schedules it.
pub fn get(e: &FileEntry, system_icons: bool) -> Option<TextureHandle> {
    get_sized(e, system_icons, 256, true)
}

/// Like [`get`] for an icon shown at `px` physical pixels: system icons are
/// produced at that exact designed size (crisp, never rescaled), content
/// thumbnails only when `thumb` (large views).
pub fn get_sized(e: &FileEntry, system_icons: bool, px: u32, thumb: bool) -> Option<TextureHandle> {
    let (key, mode) = mode_for(e, system_icons, px, thumb)?;
    let inn = inner();
    let frame = inn.frame.load(Ordering::Relaxed);
    let gen = inn.gen.load(Ordering::Relaxed);
    {
        let mut slots = inn.slots.lock();
        if let Some(slot) = slots.get_mut(&key) {
            slot.last_used = frame;
            return match &slot.state {
                SlotState::Ready(t) => Some(t.clone()),
                _ => None,
            };
        }
        slots.insert(
            key.clone(),
            Slot {
                state: SlotState::Pending(gen),
                last_used: frame,
                bytes: 0,
            },
        );
    }
    let job = Job {
        key,
        path: e.path.clone(),
        ext: e.ext.to_string(),
        mtime: e.modified,
        size: e.size,
        gen,
        mode,
    };
    let mut stack = inn.stack.lock();
    stack.push(job);
    if stack.len() > MAX_PENDING {
        let drop_n = stack.len() - MAX_PENDING;
        let dropped: Vec<Job> = stack.drain(..drop_n).collect();
        drop(stack);
        let mut slots = inn.slots.lock();
        for j in dropped {
            slots.remove(&j.key);
        }
    } else {
        drop(stack);
    }
    inn.cv.notify_one();
    None
}

/// Called once per frame by the UI: advances the LRU clock and evicts.
pub fn begin_frame() {
    let inn = inner();
    let frame = inn.frame.fetch_add(1, Ordering::Relaxed) + 1;
    if inn.bytes.load(Ordering::Relaxed) as usize > MEMORY_BUDGET {
        let mut slots = inn.slots.lock();
        let mut ready: Vec<(ThumbKey, u64, usize)> = slots
            .iter()
            .filter(|(_, s)| matches!(s.state, SlotState::Ready(_)) && s.last_used + 2 < frame)
            .map(|(k, s)| (k.clone(), s.last_used, s.bytes))
            .collect();
        ready.sort_by_key(|(_, t, _)| *t);
        let mut total = inn.bytes.load(Ordering::Relaxed) as usize;
        for (k, _, b) in ready {
            if total <= MEMORY_BUDGET * 3 / 4 {
                break;
            }
            slots.remove(&k);
            total = total.saturating_sub(b);
        }
        inn.bytes.store(total as u64, Ordering::Relaxed);
    }
}

/// Drops queued requests (called when the user navigates elsewhere).
pub fn new_generation() {
    let inn = inner();
    inn.gen.fetch_add(1, Ordering::Relaxed);
    let dropped: Vec<Job> = std::mem::take(&mut *inn.stack.lock());
    let mut slots = inn.slots.lock();
    for j in dropped {
        if matches!(slots.get(&j.key).map(|s| &s.state), Some(SlotState::Pending(_))) {
            slots.remove(&j.key);
        }
    }
}

/// Forgets a file's thumbnail (after it changed on disk).
pub fn invalidate(path: &std::path::Path) {
    let inn = inner();
    let mut slots = inn.slots.lock();
    let keys: Vec<ThumbKey> = slots
        .keys()
        .filter(|k| matches!(k, ThumbKey::File(p) | ThumbKey::Icon(p, _) if p == path))
        .cloned()
        .collect();
    for k in keys {
        if let Some(slot) = slots.remove(&k) {
            inn.bytes.fetch_sub(slot.bytes as u64, Ordering::Relaxed);
        }
    }
}

pub fn clear_memory() {
    let inn = inner();
    inn.slots.lock().clear();
    inn.bytes.store(0, Ordering::Relaxed);
}

fn worker() {
    crate::platform::init_com_for_thread();
    let inn = inner();
    loop {
        let job = {
            let mut stack = inn.stack.lock();
            loop {
                if let Some(j) = stack.pop() {
                    break j;
                }
                inn.cv.wait(&mut stack);
            }
        };
        if job.gen < inn.gen.load(Ordering::Relaxed) {
            let mut slots = inn.slots.lock();
            if matches!(slots.get(&job.key).map(|s| &s.state), Some(SlotState::Pending(_))) {
                slots.remove(&job.key);
            }
            continue;
        }
        let t0 = std::time::Instant::now();
        let img = produce(&job);
        if timing_enabled() {
            eprintln!("thumb {:?} in {:?}", job.path.file_name().unwrap_or_default(), t0.elapsed());
        }
        // Upload outside of the slots lock.
        let tex = img.and_then(|img| {
            let ctx = crate::events::egui_ctx()?;
            let size = [img.width() as usize, img.height() as usize];
            let color = ColorImage::from_rgba_unmultiplied(size, img.as_raw());
            let tex = ctx.load_texture(
                "thumb",
                color,
                TextureOptions {
                    mipmap_mode: Some(egui::TextureFilter::Linear),
                    ..TextureOptions::LINEAR
                },
            );
            Some((tex, size[0] * size[1] * 4 * 4 / 3))
        });
        let mut slots = inn.slots.lock();
        let Some(slot) = slots.get_mut(&job.key) else { continue };
        match tex {
            Some((tex, bytes)) => {
                slot.bytes = bytes;
                slot.state = SlotState::Ready(tex);
                inn.bytes.fetch_add(bytes as u64, Ordering::Relaxed);
                drop(slots);
                crate::events::request_repaint();
            }
            None => slot.state = SlotState::Failed,
        }
    }
}

fn timing_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("MYEXPLORER_STARTUP_TIMING").is_some())
}

fn produce(job: &Job) -> Option<image::RgbaImage> {
    let cache_key = match &job.key {
        ThumbKey::File(p) => Some(p.to_string_lossy().into_owned()),
        ThumbKey::Icon(p, px) => Some(format!("{}#icon{px}", p.to_string_lossy())),
        ThumbKey::Ext(..) => None,
    };
    if let Some(k) = &cache_key {
        if let Some(c) = crate::db::get_thumb(k, job.mtime, job.size as i64) {
            if let Some(img) = crate::imaging::decode_qoi(&c.data) {
                return Some(img);
            }
        }
    }
    let img = match (&job.mode, &job.key) {
        (Mode::Image, _) => crate::imaging::decode_scaled(&job.path, &job.ext, THUMB_SIZE)
            .or_else(|| shell(&job.path, false, THUMB_SIZE))
            .map(|i| crate::imaging::fit(i, THUMB_SIZE)),
        (Mode::Shell, _) => shell(&job.path, false, THUMB_SIZE).map(|i| crate::imaging::fit(i, THUMB_SIZE)),
        // Icons: the exact designed size, never rescaled.
        (Mode::Icon, ThumbKey::Icon(_, px) | ThumbKey::Ext(_, px)) => shell(&job.path, true, *px),
        (Mode::Icon, ThumbKey::File(_)) => shell(&job.path, true, THUMB_SIZE),
    }?;
    if let Some(k) = cache_key {
        if let Some(data) = crate::imaging::encode_qoi(&img) {
            crate::db::send(crate::db::DbCmd::PutThumb {
                path: k,
                mtime: job.mtime,
                size: job.size as i64,
                w: img.width(),
                h: img.height(),
                data,
            });
        }
    }
    Some(img)
}

fn shell(path: &std::path::Path, icon: bool, size: u32) -> Option<image::RgbaImage> {
    let si = crate::platform::shell_image(path, size, icon)?;
    image::RgbaImage::from_raw(si.w, si.h, si.rgba)
}

#[cfg(test)]
mod tests {
    use super::icon_bucket;

    #[test]
    fn icon_sizes_follow_dpi() {
        // Details / List: 16 pt small icons at 100 %, 125 %, 150 %, 200 %.
        assert_eq!(icon_bucket(16), 16);
        assert_eq!(icon_bucket(20), 20);
        assert_eq!(icon_bucket(24), 24);
        assert_eq!(icon_bucket(32), 32);
        // Large views pick the nearest designed size.
        assert_eq!(icon_bucket(46), 48);
        assert_eq!(icon_bucket(100), 96);
        assert_eq!(icon_bucket(400), 256);
    }
}
