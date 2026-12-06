//! Preview pane loader: decodes the selected file (image at screen
//! resolution, or the beginning of a text file) on a background thread.
//! Only the latest request matters; older ones are abandoned.

use crate::events::{emit, AppEvent};
use crate::model::FileKind;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

pub enum PreviewData {
    Image {
        w: u32,
        h: u32,
        rgba: Vec<u8>,
        orig: Option<(u32, u32)>,
    },
    Text(String),
    Unsupported {
        dims: Option<(u32, u32)>,
    },
}

pub struct PreviewResult {
    pub path: PathBuf,
    pub req: u64,
    pub data: PreviewData,
}

static LATEST: AtomicU64 = AtomicU64::new(0);

pub const PREVIEW_MAX: u32 = 1600;
const TEXT_MAX: usize = 128 * 1024;

pub fn request(path: PathBuf, ext: String, size: u64, offline: bool) -> u64 {
    let req = LATEST.fetch_add(1, Ordering::Relaxed) + 1;
    std::thread::Builder::new()
        .name("preview".into())
        .spawn(move || {
            crate::platform::init_com_for_thread();
            // Tiny debounce: arrow-key navigation through a folder should not
            // decode every image on the way.
            std::thread::sleep(std::time::Duration::from_millis(30));
            if LATEST.load(Ordering::Relaxed) != req {
                return;
            }
            let data = if offline {
                // Never hydrate cloud placeholders just to preview them.
                match crate::platform::shell_image(&path, 1024, false) {
                    Some(si) => PreviewData::Image { w: si.w, h: si.h, rgba: si.rgba, orig: None },
                    None => PreviewData::Unsupported { dims: None },
                }
            } else {
                load(&path, &ext, size)
            };
            if LATEST.load(Ordering::Relaxed) != req {
                return;
            }
            emit(AppEvent::Preview(PreviewResult { path, req, data }));
        })
        .ok();
    req
}

pub fn latest() -> u64 {
    LATEST.load(Ordering::Relaxed)
}

fn load(path: &PathBuf, ext: &str, size: u64) -> PreviewData {
    let kind = FileKind::from_ext(ext);
    if FileKind::is_builtin_image(ext) {
        let orig = crate::imaging::dimensions(path);
        if let Some(img) = crate::imaging::decode_scaled(path, ext, PREVIEW_MAX) {
            return PreviewData::Image {
                w: img.width(),
                h: img.height(),
                orig,
                rgba: img.into_raw(),
            };
        }
    }
    if matches!(kind, FileKind::Image | FileKind::RawImage | FileKind::Video | FileKind::Pdf) {
        if let Some(si) = crate::platform::shell_image(path, 1024, false) {
            return PreviewData::Image {
                w: si.w,
                h: si.h,
                rgba: si.rgba,
                orig: None,
            };
        }
    }
    if is_texty(kind, ext) && size < 64 * 1024 * 1024 {
        if let Ok(mut f) = std::fs::File::open(path) {
            let mut buf = vec![0u8; TEXT_MAX];
            let n = f.read(&mut buf).unwrap_or(0);
            buf.truncate(n);
            if !buf.iter().take(4096).any(|&b| b == 0) {
                let mut s = String::from_utf8_lossy(&buf).into_owned();
                if n == TEXT_MAX {
                    s.push_str("\n…");
                }
                return PreviewData::Text(s);
            }
        }
    }
    PreviewData::Unsupported { dims: None }
}

fn is_texty(kind: FileKind, ext: &str) -> bool {
    matches!(kind, FileKind::Text | FileKind::Code)
        || matches!(
            ext,
            "svg" | "gitignore" | "env" | "properties" | "gradle" | "cmake" | "makefile" | "tex" | "srt" | "vtt" | "reg" | "inf" | "lock"
        )
        || ext.is_empty()
}
