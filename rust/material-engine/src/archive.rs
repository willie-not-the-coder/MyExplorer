//! Archives browsed like folders (zip, 7z, tar, tar.gz / tgz), as Explorer
//! does for .zip files.
//!
//! Members are exposed with *virtual* paths: `C:\dl\photos.zip\2024\img.jpg`.
//! The archive's table of contents is read once (in a background thread),
//! indexed by directory and cached, so browsing sub-folders is instant.
//! Files are extracted on demand (opening, copying, "Extract all").

use crate::model::{FileEntry, ATTR_VIRTUAL};
use crate::util;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Zip,
    SevenZ,
    Tar,
    TarGz,
}

/// Archive format from a file name (case-insensitive).
pub fn kind_of(name: &str) -> Option<Kind> {
    let n = name.to_ascii_lowercase();
    if n.ends_with(".tar.gz") || n.ends_with(".tgz") {
        Some(Kind::TarGz)
    } else if n.ends_with(".tar") {
        Some(Kind::Tar)
    } else if n.ends_with(".zip") || n.ends_with(".cbz") || n.ends_with(".jar") || n.ends_with(".apk") || n.ends_with(".epub") {
        Some(Kind::Zip)
    } else if n.ends_with(".7z") || n.ends_with(".cb7") {
        Some(Kind::SevenZ)
    } else {
        None
    }
}

pub fn is_archive(path: &Path) -> bool {
    path.file_name()
        .map(|n| kind_of(&n.to_string_lossy()).is_some())
        .unwrap_or(false)
}

/// Common archive formats that can be handed off to WinRAR. This is separate
/// from `is_archive`: MyExplorer's built-in browser intentionally supports a
/// smaller set and must not start treating RAR/ISO/CAB files as native folders.
pub fn is_winrar_supported_archive(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "rar" | "zip" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "tbz" | "tbz2"
            | "xz" | "txz" | "z" | "taz" | "lzh" | "lha" | "cab" | "iso"
            | "arj" | "ace" | "uue" | "uu" | "jar" | "war" | "ear" | "apk"
            | "ipa" | "deb" | "rpm" | "cpio" | "wim" | "chm" | "xar"
    )
}

#[cfg(test)]
mod winrar_archive_tests {
    use super::{is_archive, is_winrar_supported_archive};
    use std::path::Path;

    #[test]
    fn winrar_extension_support_is_separate_from_internal_archive_browsing() {
        assert!(is_winrar_supported_archive(Path::new("backup.RAR")));
        assert!(is_winrar_supported_archive(Path::new("backup.tar.gz")));
        assert!(is_winrar_supported_archive(Path::new("disk.iso")));
        assert!(!is_winrar_supported_archive(Path::new("notes.txt")));
        assert!(is_archive(Path::new("backup.zip")));
        assert!(!is_archive(Path::new("backup.rar")));
    }
}

#[derive(Clone, Debug)]
pub struct Member {
    /// Normalized path inside the archive ("a/b/c.txt", no leading/trailing '/').
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: i64,
}

pub struct Index {
    pub members: Vec<Member>,
    /// Directory path ("" = root) -> indices of its direct children.
    pub children: HashMap<String, Vec<usize>>,
}

fn normalize(name: &str) -> String {
    name.replace('\\', "/")
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect::<Vec<_>>()
        .join("/")
}

fn parent_of(p: &str) -> &str {
    p.rfind('/').map(|i| &p[..i]).unwrap_or("")
}

fn name_of(p: &str) -> &str {
    p.rfind('/').map(|i| &p[i + 1..]).unwrap_or(p)
}

fn build_index(raw: Vec<Member>) -> Index {
    let mut members: Vec<Member> = Vec::with_capacity(raw.len());
    let mut by_path: HashMap<String, usize> = HashMap::new();
    for m in raw {
        if m.path.is_empty() || m.path.split('/').any(|c| c == "..") {
            continue; // never expose path traversal entries
        }
        // Synthesize missing parent directories.
        let mut dir = parent_of(&m.path).to_string();
        let mut missing = Vec::new();
        while !dir.is_empty() && !by_path.contains_key(&dir) {
            missing.push(dir.clone());
            dir = parent_of(&dir).to_string();
        }
        for d in missing.into_iter().rev() {
            by_path.insert(d.clone(), members.len());
            members.push(Member {
                path: d,
                is_dir: true,
                size: 0,
                mtime: m.mtime,
            });
        }
        match by_path.get(&m.path) {
            Some(&i) => {
                if !m.is_dir {
                    members[i] = m;
                }
            }
            None => {
                by_path.insert(m.path.clone(), members.len());
                members.push(m);
            }
        }
    }
    let mut children: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, m) in members.iter().enumerate() {
        children.entry(parent_of(&m.path).to_string()).or_default().push(i);
    }
    Index { members, children }
}

fn zip_time(dt: Option<zip::DateTime>) -> i64 {
    dt.and_then(|d| {
        chrono::NaiveDate::from_ymd_opt(d.year() as i32, d.month() as u32, d.day() as u32)
            .and_then(|date| date.and_hms_opt(d.hour() as u32, d.minute() as u32, d.second().min(59) as u32))
    })
    .and_then(|ndt| ndt.and_local_timezone(chrono::Local).single())
    .map(|t| t.timestamp())
    .unwrap_or(0)
}

fn read_members(archive: &Path, kind: Kind) -> Result<Vec<Member>, String> {
    let mut out = Vec::new();
    match kind {
        Kind::Zip => {
            let f = File::open(archive).map_err(|e| e.to_string())?;
            let mut z = zip::ZipArchive::new(BufReader::new(f)).map_err(|e| e.to_string())?;
            for i in 0..z.len() {
                let Ok(e) = z.by_index_raw(i) else { continue };
                let Ok(name) = e.name() else { continue };
                out.push(Member {
                    path: normalize(&name),
                    is_dir: e.is_dir(),
                    size: e.size(),
                    mtime: zip_time(e.last_modified()),
                });
            }
        }
        Kind::SevenZ => {
            let r = sevenz_rust2::ArchiveReader::open(archive, sevenz_rust2::Password::empty())
                .map_err(|e| e.to_string())?;
            for e in &r.archive().files {
                let mtime = std::time::SystemTime::from(e.last_modified_date());
                out.push(Member {
                    path: normalize(e.name()),
                    is_dir: e.is_directory(),
                    size: e.size(),
                    mtime: util::system_time_to_unix(mtime),
                });
            }
        }
        Kind::Tar | Kind::TarGz => {
            let mut ar = open_tar(archive, kind)?;
            for e in ar.entries().map_err(|e| e.to_string())? {
                let Ok(e) = e else { continue };
                let Ok(p) = e.path() else { continue };
                let h = e.header();
                out.push(Member {
                    path: normalize(&p.to_string_lossy()),
                    is_dir: h.entry_type().is_dir(),
                    size: h.size().unwrap_or(0),
                    mtime: h.mtime().unwrap_or(0) as i64,
                });
            }
        }
    }
    Ok(out)
}

fn open_tar(archive: &Path, kind: Kind) -> Result<tar::Archive<Box<dyn Read>>, String> {
    let f = BufReader::new(File::open(archive).map_err(|e| e.to_string())?);
    let r: Box<dyn Read> = if kind == Kind::TarGz {
        Box::new(flate2::read::GzDecoder::new(f))
    } else {
        Box::new(f)
    };
    Ok(tar::Archive::new(r))
}

type CacheMap = HashMap<PathBuf, (i64, u64, Arc<Index>)>;

fn cache() -> &'static Mutex<CacheMap> {
    static C: OnceLock<Mutex<CacheMap>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Table of contents of an archive (cached until the file changes).
pub fn index(archive: &Path) -> Result<Arc<Index>, String> {
    let md = std::fs::metadata(archive).map_err(|e| e.to_string())?;
    let mtime = md.modified().map(util::system_time_to_unix).unwrap_or(0);
    if let Some((m, s, idx)) = cache().lock().get(archive) {
        if *m == mtime && *s == md.len() {
            return Ok(idx.clone());
        }
    }
    let kind = kind_of(&util::file_name_of(archive)).ok_or("not an archive")?;
    let idx = Arc::new(build_index(read_members(archive, kind)?));
    let mut c = cache().lock();
    if c.len() > 16 {
        c.clear();
    }
    c.insert(archive.to_path_buf(), (mtime, md.len(), idx.clone()));
    Ok(idx)
}

/// Virtual path of a member.
pub fn virtual_path(archive: &Path, inner: &str) -> PathBuf {
    let mut p = archive.to_path_buf();
    for c in inner.split('/').filter(|c| !c.is_empty()) {
        p.push(c);
    }
    p
}

/// Splits a virtual path into (archive file, inner path), if it points inside an archive.
pub fn split_virtual(path: &Path) -> Option<(PathBuf, String)> {
    let mut cur = path;
    let mut tail: Vec<String> = Vec::new();
    loop {
        if is_archive(cur) && cur.is_file() {
            tail.reverse();
            return if tail.is_empty() { None } else { Some((cur.to_path_buf(), tail.join("/"))) };
        }
        tail.push(cur.file_name()?.to_string_lossy().into_owned());
        cur = cur.parent()?;
    }
}

/// Direct children of `inner` as file entries.
pub fn list(archive: &Path, inner: &str) -> Result<Vec<FileEntry>, String> {
    let idx = index(archive)?;
    let inner = normalize(inner);
    let Some(kids) = idx.children.get(&inner) else {
        return if inner.is_empty() { Ok(Vec::new()) } else { Err(format!("\"{inner}\" not found")) };
    };
    Ok(kids
        .iter()
        .map(|&i| {
            let m = &idx.members[i];
            let name = name_of(&m.path).to_string();
            FileEntry {
                ext: if m.is_dir { String::new() } else { util::ext_of(&name) }.into_boxed_str(),
                path: virtual_path(archive, &m.path),
                name: name.into_boxed_str(),
                is_dir: m.is_dir,
                size: m.size,
                modified: m.mtime,
                created: m.mtime,
                attrs: ATTR_VIRTUAL,
                extra: None,
            }
        })
        .collect())
}

/// Total uncompressed size of the given members (folders recursively).
pub fn total_size(archive: &Path, inners: &[String]) -> u64 {
    let Ok(idx) = index(archive) else { return 0 };
    idx.members
        .iter()
        .filter(|m| !m.is_dir && inners.iter().any(|i| i.is_empty() || m.path == *i || m.path.starts_with(&format!("{i}/"))))
        .map(|m| m.size)
        .sum()
}

/// Extracts the given members (files or folders) into `dest`. Each item is
/// written as `dest/<item name>`; `rename` lets the caller pick another
/// top-level name (conflict resolution). Returns the created top-level paths.
pub fn extract(
    archive: &Path,
    items: &[(String, PathBuf)],
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, &str),
) -> Result<Vec<PathBuf>, String> {
    let kind = kind_of(&util::file_name_of(archive)).ok_or("not an archive")?;
    // Map each member path to its destination path.
    let target = |path: &str| -> Option<PathBuf> {
        for (inner, dst) in items {
            if inner.is_empty() {
                return Some(virtual_path(dst, path));
            }
            if path == inner {
                return Some(dst.clone());
            }
            if let Some(rest) = path.strip_prefix(&format!("{inner}/")) {
                return Some(virtual_path(dst, rest));
            }
        }
        None
    };
    let write = |dst: &Path, r: &mut dyn Read, progress: &mut dyn FnMut(u64, &str), name: &str| -> Result<(), String> {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = File::create(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            if cancel.load(Ordering::Relaxed) {
                drop(out);
                let _ = std::fs::remove_file(dst);
                return Ok(());
            }
            let n = r.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            progress(n as u64, name);
        }
        Ok(())
    };
    for (_, dst) in items {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    match kind {
        Kind::Zip => {
            let f = File::open(archive).map_err(|e| e.to_string())?;
            let mut z = zip::ZipArchive::new(BufReader::new(f)).map_err(|e| e.to_string())?;
            for i in 0..z.len() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let mut e = z.by_index(i).map_err(|e| e.to_string())?;
                let path = normalize(&e.name().map_err(|e| e.to_string())?);
                if path.split('/').any(|c| c == "..") {
                    continue;
                }
                let Some(dst) = target(&path) else { continue };
                if e.is_dir() {
                    std::fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
                } else {
                    let name = name_of(&path).to_string();
                    write(&dst, &mut e, &mut progress, &name)?;
                }
            }
        }
        Kind::SevenZ => {
            let mut r = sevenz_rust2::ArchiveReader::open(archive, sevenz_rust2::Password::empty())
                .map_err(|e| e.to_string())?;
            let mut err: Option<String> = None;
            r.for_each_entries(|e, reader| {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                let path = normalize(e.name());
                if path.split('/').any(|c| c == "..") {
                    return Ok(true);
                }
                if let Some(dst) = target(&path) {
                    let res = if e.is_directory() {
                        std::fs::create_dir_all(&dst).map_err(|e| e.to_string())
                    } else {
                        write(&dst, reader, &mut progress, name_of(&path))
                    };
                    if let Err(x) = res {
                        err = Some(x);
                        return Ok(false);
                    }
                }
                Ok(true)
            })
            .map_err(|e| e.to_string())?;
            if let Some(e) = err {
                return Err(e);
            }
        }
        Kind::Tar | Kind::TarGz => {
            let mut ar = open_tar(archive, kind)?;
            for e in ar.entries().map_err(|e| e.to_string())? {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let mut e = e.map_err(|e| e.to_string())?;
                let path = normalize(&e.path().map_err(|e| e.to_string())?.to_string_lossy());
                if path.split('/').any(|c| c == "..") {
                    continue;
                }
                let Some(dst) = target(&path) else { continue };
                let et = e.header().entry_type();
                if et.is_dir() {
                    std::fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
                } else if et.is_file() {
                    let name = name_of(&path).to_string();
                    write(&dst, &mut e, &mut progress, &name)?;
                }
            }
        }
    }
    Ok(items.iter().map(|(_, d)| d.clone()).collect())
}

/// Extracts one member to a temporary folder (to open it with its application).
pub fn extract_temp(archive: &Path, inner: &str) -> Result<PathBuf, String> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    archive.hash(&mut h);
    let dir = std::env::temp_dir()
        .join("MyExplorer")
        .join(format!("{:016x}", h.finish()));
    let dst = virtual_path(&dir, inner);
    let cancel = AtomicBool::new(false);
    extract(archive, &[(inner.to_string(), dst.clone())], &cancel, |_, _| {})?;
    if dst.exists() {
        Ok(dst)
    } else {
        Err(format!("\"{inner}\" not found"))
    }
}

/// Default "Extract all" destination: next to the archive, named after it.
pub fn default_extract_dir(archive: &Path) -> PathBuf {
    let name = util::file_name_of(archive);
    let lower = name.to_ascii_lowercase();
    let stem = if lower.ends_with(".tar.gz") {
        &name[..name.len() - 7]
    } else {
        let (s, _) = name.rsplit_once('.').unwrap_or((&name, ""));
        s
    };
    let parent = archive.parent().unwrap_or(Path::new("."));
    util::unique_path(parent, stem, true, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_roundtrip() {
        let dir = std::env::temp_dir().join(format!("myexplorer-arch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zp = dir.join("t.zip");
        {
            let f = File::create(&zp).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let o: zip::write::SimpleFileOptions = Default::default();
            w.start_file("a/b/c.txt", o).unwrap();
            w.write_all(b"hello").unwrap();
            w.start_file("root.txt", o).unwrap();
            w.write_all(b"x").unwrap();
            w.finish().unwrap();
        }
        let root = list(&zp, "").unwrap();
        let mut names: Vec<_> = root.iter().map(|e| (e.name.to_string(), e.is_dir)).collect();
        names.sort();
        assert_eq!(names, vec![("a".into(), true), ("root.txt".into(), false)]);
        let b = list(&zp, "a/b").unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!(&*b[0].name, "c.txt");
        assert_eq!(split_virtual(&b[0].path), Some((zp.clone(), "a/b/c.txt".to_string())));
        let out = dir.join("out");
        let cancel = AtomicBool::new(false);
        extract(&zp, &[("a".into(), out.join("a"))], &cancel, |_, _| {}).unwrap();
        assert_eq!(std::fs::read_to_string(out.join("a/b/c.txt")).unwrap(), "hello");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
