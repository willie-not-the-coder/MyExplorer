//! Core data model shared by the backend and the UI.

use crate::i18n::t;
use crate::util;
use std::ffi::OsString;
use std::fs::{DirEntry, Metadata};
use std::path::{Path, PathBuf};

pub const ATTR_HIDDEN: u32 = 1;
pub const ATTR_SYSTEM: u32 = 2;
pub const ATTR_READONLY: u32 = 4;
pub const ATTR_LINK: u32 = 8;
/// Cloud placeholder (OneDrive "files on demand"): reading it would download it.
pub const ATTR_OFFLINE: u32 = 16;
/// Member of an archive (virtual path, read-only).
pub const ATTR_VIRTUAL: u32 = 32;
/// NTFS compressed / encrypted (shown in color when the option is on).
pub const ATTR_COMPRESSED: u32 = 64;
pub const ATTR_ENCRYPTED: u32 = 128;

static SHOW_DRIVE_LETTERS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static SHOW_PROTECTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Display options read from places that have no access to the settings.
pub fn set_display_flags(drive_letters: bool, protected_os: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    SHOW_DRIVE_LETTERS.store(drive_letters, Relaxed);
    SHOW_PROTECTED.store(protected_os, Relaxed);
}

pub fn show_protected_os() -> bool {
    SHOW_PROTECTED.load(std::sync::atomic::Ordering::Relaxed)
}

/// One file system item as displayed in a view.
#[derive(Clone, Debug)]
pub struct FileEntry {
    pub name: Box<str>,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    /// Unix seconds.
    pub modified: i64,
    pub created: i64,
    pub attrs: u32,
    /// Lowercase extension without dot (empty for folders).
    pub ext: Box<str>,
    pub extra: Option<Box<EntryExtra>>,
}

/// Additional information for virtual items (search results, recycle bin, drives).
#[derive(Clone, Debug, Default)]
pub struct EntryExtra {
    /// Containing folder (search results) or original location (recycle bin).
    pub location: String,
    pub deleted: i64,
    pub trash_id: Option<OsString>,
    pub trash_parent: Option<PathBuf>,
}

impl FileEntry {
    pub fn from_dir_entry(de: &DirEntry) -> Option<FileEntry> {
        let name = de.file_name().to_string_lossy().into_owned();
        let ft = de.file_type().ok()?;
        let is_link = ft.is_symlink();
        // On Windows, DirEntry::metadata is free (comes from FindNextFile).
        let md = if is_link {
            std::fs::metadata(de.path()).or_else(|_| de.metadata()).ok()?
        } else {
            de.metadata().ok()?
        };
        Some(Self::build(name, de.path(), &md, is_link))
    }

    pub fn from_path(path: &Path) -> Option<FileEntry> {
        let lmd = std::fs::symlink_metadata(path).ok()?;
        let is_link = lmd.file_type().is_symlink();
        let md = if is_link {
            std::fs::metadata(path).unwrap_or(lmd)
        } else {
            lmd
        };
        Some(Self::build(util::file_name_of(path), path.to_path_buf(), &md, is_link))
    }

    pub fn build(name: String, path: PathBuf, md: &Metadata, is_link: bool) -> FileEntry {
        let is_dir = md.is_dir();
        let modified = md.modified().map(util::system_time_to_unix).unwrap_or(0);
        let created = md.created().map(util::system_time_to_unix).unwrap_or(modified);
        let mut attrs = crate::platform::attributes(&name, md);
        if is_link {
            attrs |= ATTR_LINK;
        }
        let ext = if is_dir {
            String::new()
        } else {
            util::ext_of(&name)
        };
        FileEntry {
            name: name.into_boxed_str(),
            path,
            is_dir,
            size: if is_dir { 0 } else { md.len() },
            modified,
            created,
            attrs,
            ext: ext.into_boxed_str(),
            extra: None,
        }
    }

    #[inline]
    pub fn is_hidden(&self) -> bool {
        self.attrs & ATTR_HIDDEN != 0
    }

    #[inline]
    pub fn is_virtual(&self) -> bool {
        self.attrs & ATTR_VIRTUAL != 0
    }

    #[inline]
    pub fn is_offline(&self) -> bool {
        self.attrs & ATTR_OFFLINE != 0
    }

    #[inline]
    pub fn is_system(&self) -> bool {
        self.attrs & ATTR_SYSTEM != 0
    }

    /// Protected operating system file (hidden + system), like Explorer.
    #[inline]
    pub fn is_protected(&self) -> bool {
        self.attrs & (ATTR_HIDDEN | ATTR_SYSTEM) == (ATTR_HIDDEN | ATTR_SYSTEM)
    }

    pub fn kind(&self) -> FileKind {
        if self.is_dir {
            FileKind::Folder
        } else {
            FileKind::from_ext(&self.ext)
        }
    }

    /// Name shown in views, honoring the "File name extensions" option.
    pub fn display_name(&self, show_ext: bool) -> &str {
        if self.is_dir {
            // Known folders show their localized name, like Explorer (desktop.ini).
            if let Some(k) = crate::fs::known::kind_of(&self.path) {
                return k.label();
            }
        }
        if show_ext || self.is_dir || self.ext.is_empty() {
            &self.name
        } else {
            let cut = self.name.len() - self.ext.len() - 1;
            &self.name[..cut]
        }
    }

    pub fn type_name(&self) -> String {
        if self.is_dir {
            return t("File folder").to_string();
        }
        crate::platform::type_name(&self.ext)
    }
}

/// Broad category of a file, used for icons, colors and filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileKind {
    Folder,
    Image,
    RawImage,
    Video,
    Audio,
    Pdf,
    Text,
    Word,
    Excel,
    PowerPoint,
    Archive,
    Code,
    Executable,
    Shortcut,
    Font,
    DiskImage,
    Other,
}

impl FileKind {
    pub fn from_ext(ext: &str) -> FileKind {
        match ext {
            "jpg" | "jpeg" | "jfif" | "png" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "ico"
            | "svg" | "heic" | "heif" | "avif" | "tga" | "qoi" | "pnm" | "ppm" | "pgm" | "dds"
            | "hdr" | "exr" | "psd" | "jxl" => FileKind::Image,
            "cr2" | "cr3" | "nef" | "arw" | "dng" | "orf" | "rw2" | "raf" | "srw" => {
                FileKind::RawImage
            }
            "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "m4v" | "mpg" | "mpeg"
            | "3gp" | "ts" | "m2ts" | "vob" => FileKind::Video,
            "mp3" | "wav" | "flac" | "aac" | "ogg" | "wma" | "m4a" | "opus" | "aiff" | "mid"
            | "midi" => FileKind::Audio,
            "pdf" => FileKind::Pdf,
            "txt" | "log" | "md" | "ini" | "cfg" | "conf" | "csv" | "nfo" | "rtf" => {
                FileKind::Text
            }
            "doc" | "docx" | "odt" | "dot" | "dotx" => FileKind::Word,
            "xls" | "xlsx" | "ods" | "xlsm" | "xlsb" => FileKind::Excel,
            "ppt" | "pptx" | "odp" | "pps" | "ppsx" => FileKind::PowerPoint,
            "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "zst" | "cab" | "tgz" | "lz"
            | "lzma" => FileKind::Archive,
            "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "cs" | "java" | "kt" | "py" | "js"
            | "mjs" | "ts_" | "tsx" | "jsx" | "go" | "rb" | "php" | "html" | "htm" | "css"
            | "scss" | "json" | "xml" | "yaml" | "yml" | "toml" | "sql" | "sh" | "bat"
            | "cmd" | "ps1" | "lua" | "swift" | "dart" | "vue" | "svelte" | "zig" => {
                FileKind::Code
            }
            "exe" | "msi" | "com" | "scr" | "appx" | "msix" | "dll" | "sys" => {
                FileKind::Executable
            }
            "lnk" | "url" => FileKind::Shortcut,
            "ttf" | "otf" | "woff" | "woff2" | "fon" => FileKind::Font,
            "iso" | "img" | "vhd" | "vhdx" | "vmdk" => FileKind::DiskImage,
            _ => FileKind::Other,
        }
    }

    /// Can we decode this with the built-in decoders?
    pub fn is_builtin_image(ext: &str) -> bool {
        matches!(
            ext,
            "jpg"
                | "jpeg"
                | "jfif"
                | "png"
                | "gif"
                | "bmp"
                | "webp"
                | "tif"
                | "tiff"
                | "ico"
                | "tga"
                | "qoi"
                | "pnm"
                | "ppm"
                | "pgm"
                | "dds"
                | "hdr"
                | "exr"
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            FileKind::Folder => t("Folder"),
            FileKind::Image | FileKind::RawImage => t("Image"),
            FileKind::Video => t("Video"),
            FileKind::Audio => t("Audio"),
            FileKind::Archive => t("Archive"),
            FileKind::Code => t("Code"),
            FileKind::Executable => t("Application"),
            FileKind::Shortcut => t("Shortcut"),
            _ => t("Document"),
        }
    }
}

/// A place that can be shown in a tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location {
    Home,
    Gallery,
    ThisPc,
    RecycleBin,
    Folder(PathBuf),
    Search { root: Box<Location>, query: String, mode: crate::search::Deep },
    /// Inside an archive file: `inner` is the folder path in the archive ("" = root).
    Archive { archive: PathBuf, inner: String },
}

impl Location {
    pub fn folder(p: impl Into<PathBuf>) -> Location {
        Location::Folder(p.into())
    }

    pub fn path(&self) -> Option<&Path> {
        match self {
            Location::Folder(p) => Some(p),
            _ => None,
        }
    }

    /// The folder in which file operations (new folder, paste...) apply.
    pub fn target_dir(&self) -> Option<&Path> {
        match self {
            Location::Folder(p) => Some(p),
            _ => None,
        }
    }

    pub fn title(&self) -> String {
        match self {
            Location::Home => t("Home").to_string(),
            Location::Gallery => t("Gallery").to_string(),
            Location::ThisPc => t("This PC").to_string(),
            Location::RecycleBin => t("Recycle Bin").to_string(),
            Location::Folder(p) => {
                if let Some(name) = crate::fs::known::display_name_for(p) {
                    return name;
                }
                if p.parent().is_none() {
                    return crate::fs::drives::drive_display_name(p);
                }
                util::file_name_of(p)
            }
            Location::Search { root, query, mode } => {
                let place = if mode.pc { t("This PC").to_string() } else { root.title() };
                format!("{} - {} {}", query, t("Search Results in"), place)
            }
            Location::Archive { archive, inner } => match inner.rsplit('/').next().filter(|s| !s.is_empty()) {
                Some(last) => last.to_string(),
                None => util::file_name_of(archive),
            },
        }
    }

    pub fn is_search(&self) -> bool {
        matches!(self, Location::Search { .. })
    }

    /// The location a search runs in (the location itself if not a search).
    pub fn search_root(&self) -> &Location {
        match self {
            Location::Search { root, .. } => root,
            other => other,
        }
    }

    pub fn parent(&self) -> Option<Location> {
        match self {
            Location::Folder(p) => match p.parent() {
                Some(parent) => Some(Location::Folder(parent.to_path_buf())),
                None => Some(Location::ThisPc),
            },
            Location::Search { root, .. } => Some((**root).clone()),
            Location::Archive { archive, inner } => {
                if inner.is_empty() {
                    archive.parent().map(|p| Location::Folder(p.to_path_buf()))
                } else {
                    Some(Location::Archive {
                        archive: archive.clone(),
                        inner: inner.rsplit_once('/').map(|(a, _)| a.to_string()).unwrap_or_default(),
                    })
                }
            }
            Location::Gallery | Location::ThisPc | Location::RecycleBin => Some(Location::Home),
            Location::Home => None,
        }
    }

    /// Serialization for persistence (tabs, recent locations).
    pub fn to_key(&self) -> String {
        match self {
            Location::Home => "::home".into(),
            Location::Gallery => "::gallery".into(),
            Location::ThisPc => "::thispc".into(),
            Location::RecycleBin => "::recycle".into(),
            Location::Folder(p) => p.to_string_lossy().into_owned(),
            Location::Search { root, .. } => root.to_key(),
            Location::Archive { archive, inner } => format!("::archive|{}|{}", archive.to_string_lossy(), inner),
        }
    }

    pub fn from_key(s: &str) -> Location {
        match s {
            "::home" => Location::Home,
            "::gallery" => Location::Gallery,
            "::thispc" => Location::ThisPc,
            "::recycle" => Location::RecycleBin,
            p if p.starts_with("::archive|") => {
                let rest = &p["::archive|".len()..];
                let (a, inner) = rest.rsplit_once('|').unwrap_or((rest, ""));
                Location::Archive {
                    archive: PathBuf::from(a),
                    inner: inner.to_string(),
                }
            }
            p => Location::Folder(PathBuf::from(p)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ViewMode {
    ExtraLargeIcons,
    LargeIcons,
    MediumIcons,
    SmallIcons,
    List,
    Details,
    Tiles,
    Content,
}

impl ViewMode {
    pub const ALL: [ViewMode; 8] = [
        ViewMode::ExtraLargeIcons,
        ViewMode::LargeIcons,
        ViewMode::MediumIcons,
        ViewMode::SmallIcons,
        ViewMode::List,
        ViewMode::Details,
        ViewMode::Tiles,
        ViewMode::Content,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ViewMode::ExtraLargeIcons => t("Extra large icons"),
            ViewMode::LargeIcons => t("Large icons"),
            ViewMode::MediumIcons => t("Medium icons"),
            ViewMode::SmallIcons => t("Small icons"),
            ViewMode::List => t("List"),
            ViewMode::Details => t("Details"),
            ViewMode::Tiles => t("Tiles"),
            ViewMode::Content => t("Content"),
        }
    }

    /// Icon size (points) used for grid modes.
    pub fn icon_size(self) -> f32 {
        match self {
            ViewMode::ExtraLargeIcons => 196.0,
            ViewMode::LargeIcons => 96.0,
            ViewMode::MediumIcons => 48.0,
            ViewMode::SmallIcons => 18.0,
            ViewMode::List => 18.0,
            ViewMode::Details => 18.0,
            ViewMode::Tiles => 48.0,
            ViewMode::Content => 40.0,
        }
    }

    pub fn wants_thumbnails(self) -> bool {
        matches!(
            self,
            ViewMode::ExtraLargeIcons
                | ViewMode::LargeIcons
                | ViewMode::MediumIcons
                | ViewMode::Tiles
                | ViewMode::Content
        )
    }

    /// Ctrl+Shift+1..8 order and Ctrl+wheel steps.
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|v| *v == self).unwrap_or(5)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum SortColumn {
    Name,
    Modified,
    Type,
    Size,
    Created,
    Location,
    Deleted,
}

impl SortColumn {
    pub fn label(self) -> &'static str {
        match self {
            SortColumn::Name => t("Name"),
            SortColumn::Modified => t("Date modified"),
            SortColumn::Type => t("Type"),
            SortColumn::Size => t("Size"),
            SortColumn::Created => t("Date created"),
            SortColumn::Location => t("Location"),
            SortColumn::Deleted => t("Date deleted"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SortSpec {
    pub column: SortColumn,
    pub ascending: bool,
}

impl Default for SortSpec {
    fn default() -> Self {
        SortSpec {
            column: SortColumn::Name,
            ascending: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GroupBy {
    None,
    Type,
    Modified,
    Kind,
}

#[derive(Clone, Debug)]
pub struct DriveInfo {
    pub path: PathBuf,
    pub label: String,
    pub fs: String,
    pub total: u64,
    pub free: u64,
    pub kind: DriveKind,
}

#[derive(Clone, Debug)]
pub struct PortableDeviceInfo {
    pub name: String,
    pub parsing_name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    CdRom,
    Ram,
    Unknown,
}

impl DriveInfo {
    pub fn display_name(&self) -> String {
        let letter = self.path.to_string_lossy().trim_end_matches(['\\', '/']).to_string();
        let label = if self.label.is_empty() {
            match self.kind {
                DriveKind::Fixed => t("Local Disk").to_string(),
                DriveKind::Removable => t("USB Drive").to_string(),
                DriveKind::Network => t("Network Drive").to_string(),
                DriveKind::CdRom => t("CD Drive").to_string(),
                DriveKind::Ram => t("RAM Disk").to_string(),
                DriveKind::Unknown => t("Drive").to_string(),
            }
        } else {
            self.label.clone()
        };
        if !SHOW_DRIVE_LETTERS.load(std::sync::atomic::Ordering::Relaxed) {
            label
        } else if cfg!(windows) {
            format!("{} ({})", label, letter)
        } else if letter.is_empty() || letter == "/" {
            label
        } else {
            format!("{} ({})", label, letter)
        }
    }
}
