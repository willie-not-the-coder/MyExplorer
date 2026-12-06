//! Well-known user folders (Desktop, Downloads, ...), resolved through the
//! OS (`SHGetKnownFolderPath` on Windows via the `dirs` crate).

use crate::i18n::t;
use std::path::{Path, PathBuf};
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

// The first resolution may invoke shell APIs and probe redirected/network
// folders. UI code must only read this cache; the startup worker initializes it.
static KNOWN: OnceLock<Vec<KnownFolder>> = OnceLock::new();
static PATH_IS_DIR: OnceLock<RwLock<HashMap<PathBuf, bool>>> = OnceLock::new();

fn path_kind_cache() -> &'static RwLock<HashMap<PathBuf, bool>> {
    PATH_IS_DIR.get_or_init(|| RwLock::new(HashMap::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KnownKind {
    Desktop,
    Downloads,
    Documents,
    Pictures,
    Music,
    Videos,
    Home,
}

impl KnownKind {
    pub fn label(self) -> &'static str {
        match self {
            KnownKind::Desktop => t("Desktop"),
            KnownKind::Downloads => t("Downloads"),
            KnownKind::Documents => t("Documents"),
            KnownKind::Pictures => t("Pictures"),
            KnownKind::Music => t("Music"),
            KnownKind::Videos => t("Videos"),
            KnownKind::Home => "Home",
        }
    }
}

#[derive(Clone, Debug)]
pub struct KnownFolder {
    pub kind: KnownKind,
    pub path: PathBuf,
}

pub fn known_folders() -> &'static [KnownFolder] {
    KNOWN.get_or_init(|| {
        let mut v = Vec::new();
        let mut push = |kind, p: Option<PathBuf>| {
            if let Some(p) = p {
                if p.is_dir() {
                    v.push(KnownFolder { kind, path: p });
                }
            }
        };
        push(KnownKind::Desktop, dirs::desktop_dir());
        push(KnownKind::Downloads, dirs::download_dir());
        push(KnownKind::Documents, dirs::document_dir());
        push(KnownKind::Pictures, dirs::picture_dir());
        push(KnownKind::Music, dirs::audio_dir());
        push(KnownKind::Videos, dirs::video_dir());
        v
    })
}

/// Non-blocking view of known folders for rendering code. Returns an empty
/// slice until the startup worker has initialized the cache; it never calls
/// SHGetKnownFolderPath or probes network/redirected directories.
pub fn known_folders_cached() -> &'static [KnownFolder] {
    KNOWN.get().map(Vec::as_slice).unwrap_or(&[])
}

/// Schedule known-folder resolution away from the GUI thread. Safe to call
/// repeatedly; OnceLock ensures the operating-system lookup runs only once.
pub fn initialize_async() {
    let _ = std::thread::Builder::new()
        .name("known-folders".into())
        .spawn(|| {
            let folders = known_folders();
            crate::startup::log(format!("known folders initialized asynchronously: {}", folders.len()));
            crate::events::request_repaint();
        });
}

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" }))
}

pub fn kind_of(path: &Path) -> Option<KnownKind> {
    // Cheap pre-check on the last component (called for every visible folder).
    let name = path.file_name()?;
    known_folders_cached()
        .iter()
        .find(|k| {
            k.path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
                && crate::util::paths_equal(&k.path, path)
        })
        .map(|k| k.kind)
}

/// Cached directory classification for UI paths. `None` means the path has
/// not been classified yet; callers must not fall back to a synchronous
/// filesystem probe while drawing a frame.
pub fn is_dir_cached(path: &Path) -> Option<bool> {
    path_kind_cache().read().ok()?.get(path).copied()
}

/// Retain a classification already obtained by an explicit user action.
pub fn remember_path_kind(path: &Path, is_dir: bool) {
    if let Ok(mut cache) = path_kind_cache().write() {
        cache.insert(path.to_path_buf(), is_dir);
    }
}

/// Classify persisted favorite paths off the GUI thread. The UI can paint
/// immediately using its neutral folder fallback, then repaint with file or
/// directory-specific behavior once metadata is available.
pub fn classify_paths_async(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("favorite-path-classifier".into())
        .spawn(move || {
            let mut values = Vec::with_capacity(paths.len());
            for path in paths.into_iter().take(1000) {
                let is_dir = std::fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false);
                values.push((path, is_dir));
            }
            if let Ok(mut cache) = path_kind_cache().write() {
                cache.extend(values);
            }
            crate::events::request_repaint();
        });
}

/// Localized display name for known folders ("Téléchargements" for Downloads).
pub fn display_name_for(path: &Path) -> Option<String> {
    kind_of(path).map(|k| k.label().to_string())
}

pub fn pictures_dir() -> PathBuf {
    known_folders_cached()
        .iter()
        .find(|k| k.kind == KnownKind::Pictures)
        .map(|k| k.path.clone())
        .unwrap_or_else(|| home().join("Pictures"))
}
