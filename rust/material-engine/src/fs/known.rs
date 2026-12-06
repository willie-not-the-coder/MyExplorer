//! Well-known user folders (Desktop, Downloads, ...), resolved through the
//! OS (`SHGetKnownFolderPath` on Windows via the `dirs` crate).

use crate::i18n::t;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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
    static KNOWN: OnceLock<Vec<KnownFolder>> = OnceLock::new();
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

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" }))
}

pub fn kind_of(path: &Path) -> Option<KnownKind> {
    // Cheap pre-check on the last component (called for every visible folder).
    let name = path.file_name()?;
    known_folders()
        .iter()
        .find(|k| {
            k.path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
                && crate::util::paths_equal(&k.path, path)
        })
        .map(|k| k.kind)
}

/// Localized display name for known folders ("Téléchargements" for Downloads).
pub fn display_name_for(path: &Path) -> Option<String> {
    kind_of(path).map(|k| k.label().to_string())
}

pub fn pictures_dir() -> PathBuf {
    known_folders()
        .iter()
        .find(|k| k.kind == KnownKind::Pictures)
        .map(|k| k.path.clone())
        .unwrap_or_else(|| home().join("Pictures"))
}
