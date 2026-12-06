//! Creating archives (right-click > Compress...).
//!
//! * **ZIP - Deflate**: readable everywhere (Windows Explorer included).
//!   Deflate from zlib-rs; files are compressed in parallel: each worker
//!   thread writes its own part archive, then the parts are merged into the
//!   final ZIP by copying the compressed data (no recompression).
//! * **ZIP - Zstandard**: same pipeline, much faster at a similar ratio
//!   (read by 7-Zip, WinRAR, recent tools; not by the Windows zip folder).
//! * **7z - LZMA2**: best ratio; multi-threaded LZMA2 (independent chunks),
//!   optionally solid (one stream for all files: better ratio).
//!
//! Optional AES-256 password (both formats; 7z can also hide file names).
//! Progress is reported in uncompressed bytes; cancelling removes the
//! partial archive.

use parking_lot::Mutex;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Format {
    #[default]
    ZipDeflate,
    ZipZstd,
    SevenZ,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::ZipDeflate, Format::ZipZstd, Format::SevenZ];

    pub fn ext(self) -> &'static str {
        match self {
            Format::ZipDeflate | Format::ZipZstd => "zip",
            Format::SevenZ => "7z",
        }
    }
}

static NEXT_PART: AtomicUsize = AtomicUsize::new(0);

/// Compression presets, from "store" (0) to "ultra" (5).
pub const LEVELS: usize = 6;

#[derive(Clone, Debug)]
pub struct Job {
    pub srcs: Vec<PathBuf>,
    pub dest: PathBuf,
    pub format: Format,
    /// 0 = store ... 5 = ultra.
    pub level: u8,
    pub threads: usize,
    pub password: Option<String>,
    /// 7z: one compressed stream for every file.
    pub solid: bool,
    /// 7z with password: also encrypt the file names.
    pub encrypt_names: bool,
    /// Where the multi-threaded ZIP writes its part archives (default: next
    /// to the destination). A local folder avoids writing twice to a slow
    /// USB / network destination.
    pub work_dir: Option<PathBuf>,
}

/// Progress callbacks (bytes read from the sources, current file).
pub struct Progress<'a> {
    pub cancel: &'a AtomicBool,
    pub on_bytes: &'a (dyn Fn(u64) + Sync),
    pub on_file: &'a (dyn Fn(&str) + Sync),
}

struct Item {
    path: PathBuf,
    name: String,
    is_dir: bool,
    size: u64,
}

/// Everything to put in the archive: names relative to each source's parent.
fn collect(srcs: &[PathBuf], cancel: &AtomicBool) -> Vec<Item> {
    let mut out = Vec::new();
    for src in srcs {
        let base = src.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut stack = vec![src.clone()];
        while let Some(p) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                return out;
            }
            let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
            let name = p
                .strip_prefix(&base)
                .unwrap_or(&p)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            if md.is_dir() {
                out.push(Item { path: p.clone(), name, is_dir: true, size: 0 });
                if let Ok(rd) = std::fs::read_dir(&p) {
                    let mut kids: Vec<PathBuf> = rd.flatten().map(|d| d.path()).collect();
                    kids.sort();
                    stack.extend(kids.into_iter().rev());
                }
            } else if md.is_file() {
                out.push(Item { path: p, name, is_dir: false, size: md.len() });
            }
            // Symbolic links / junctions are not followed.
        }
    }
    out
}

/// Total size of what `srcs` contain.
pub fn total_size(srcs: &[PathBuf]) -> u64 {
    summary(srcs).0
}

/// (bytes, files) contained in `srcs` (for the dialog).
pub fn summary(srcs: &[PathBuf]) -> (u64, usize) {
    let items = collect(srcs, &AtomicBool::new(false));
    (items.iter().map(|i| i.size).sum(), items.iter().filter(|i| !i.is_dir).count())
}

/// Suggested archive path for `srcs` in `dir` (unique name).
pub fn default_dest(srcs: &[PathBuf], dir: &Path, format: Format) -> PathBuf {
    let stem = match srcs {
        [one] => {
            let name = crate::util::file_name_of(one);
            if one.is_dir() {
                name
            } else {
                Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(name)
            }
        }
        _ => crate::util::file_name_of(dir),
    };
    let stem = if stem.is_empty() { "Archive".to_string() } else { stem };
    crate::util::unique_path(dir, &format!("{stem}.{}", format.ext()), false, false)
}

/// Creates the archive. On error or cancel, the partial file is removed.
pub fn run(job: &Job, prog: &Progress) -> Result<(), String> {
    let items = collect(&job.srcs, prog.cancel);
    let tmp = job.dest.with_extension(format!("{}.part", job.format.ext()));
    let res = match job.format {
        Format::ZipDeflate | Format::ZipZstd => zip(job, &items, &tmp, prog),
        Format::SevenZ => seven_z(job, &items, &tmp, prog),
    };
    let res = res.and_then(|_| {
        if prog.cancel.load(Ordering::Relaxed) {
            Err(crate::i18n::t("The operation was cancelled.").to_string())
        } else {
            std::fs::rename(&tmp, &job.dest).map_err(|e| e.to_string())
        }
    });
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Reader that reports progress and stops when cancelled.
struct ProgressReader<'a, R> {
    inner: R,
    prog: &'a Progress<'a>,
}

impl<R: Read> Read for ProgressReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.prog.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = self.inner.read(buf)?;
        (self.prog.on_bytes)(n as u64);
        Ok(n)
    }
}

fn zip_time(path: &Path) -> Option<zip::DateTime> {
    use chrono::{Datelike, Timelike};
    let m = std::fs::metadata(path).ok()?.modified().ok()?;
    let t: chrono::DateTime<chrono::Local> = m.into();
    zip::DateTime::from_date_and_time(
        t.year().clamp(1980, 2107) as u16,
        t.month() as u8,
        t.day() as u8,
        t.hour() as u8,
        t.minute() as u8,
        t.second() as u8,
    )
    .ok()
}

fn zip_options<'k>(job: &'k Job, item: &Item) -> zip::write::FileOptions<'k, 'static, ()> {
    use zip::CompressionMethod;
    let (method, level) = match (job.format, job.level) {
        (_, 0) => (CompressionMethod::Stored, None),
        (Format::ZipZstd, l) => (CompressionMethod::Zstd, Some([0, 1, 2, 3, 9, 19][l as usize] as i64)),
        (_, l) => (CompressionMethod::Deflated, Some([0, 1, 3, 6, 9, 9][l as usize] as i64)),
    };
    let mut o = zip::write::FileOptions::<()>::default()
        .compression_method(method)
        .compression_level(level)
        .large_file(item.size >= 0xFFFF_0000);
    if let Some(t) = zip_time(&item.path) {
        o = o.last_modified_time(t);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(md) = std::fs::metadata(&item.path) {
            o = o.unix_permissions(md.permissions().mode() & 0o7777);
        }
    }
    if let Some(pw) = job.password.as_deref().filter(|p| !p.is_empty()) {
        o = o.with_aes_encryption(zip::AesMode::Aes256, pw);
    }
    o
}

fn zip_add_file<W: Write + std::io::Seek>(w: &mut zip::ZipWriter<W>, job: &Job, item: &Item, prog: &Progress) -> Result<(), String> {
    (prog.on_file)(&item.name);
    w.start_file(item.name.clone(), zip_options(job, item)).map_err(|e| e.to_string())?;
    let f = File::open(&item.path).map_err(|e| format!("{}: {e}", item.path.display()))?;
    let mut r = ProgressReader { inner: std::io::BufReader::with_capacity(1 << 20, f), prog };
    std::io::copy(&mut r, w).map_err(|e| {
        if prog.cancel.load(Ordering::Relaxed) {
            crate::i18n::t("The operation was cancelled.").to_string()
        } else {
            format!("{}: {e}", item.path.display())
        }
    })?;
    Ok(())
}

fn zip(job: &Job, items: &[Item], tmp: &Path, prog: &Progress) -> Result<(), String> {
    let files: Vec<&Item> = items.iter().filter(|i| !i.is_dir).collect();
    let threads = job.threads.clamp(1, 64).min(files.len().max(1));
    let out = BufWriter::with_capacity(1 << 20, File::create(tmp).map_err(|e| e.to_string())?);
    let mut w = zip::ZipWriter::new(out);
    for d in items.iter().filter(|i| i.is_dir) {
        let mut o = zip::write::SimpleFileOptions::default();
        if let Some(t) = zip_time(&d.path) {
            o = o.last_modified_time(t);
        }
        w.add_directory(format!("{}/", d.name), o).map_err(|e| e.to_string())?;
    }
    if threads <= 1 {
        for f in &files {
            zip_add_file(&mut w, job, f, prog)?;
        }
    } else {
        // Biggest files first so the threads finish together; each thread
        // writes a part archive next to the destination.
        let mut order: Vec<&Item> = files.clone();
        order.sort_by_key(|i| std::cmp::Reverse(i.size));
        let next = AtomicUsize::new(0);
        let error: Mutex<Option<String>> = Mutex::new(None);
        let parts: Vec<PathBuf> = (0..threads)
            .map(|i| match &job.work_dir {
                Some(d) => d.join(format!("myexplorer-zip-{}-{}-{i}.part", std::process::id(), NEXT_PART.fetch_add(1, Ordering::Relaxed))),
                None => tmp.with_extension(format!("part{i}")),
            })
            .collect();
        std::thread::scope(|s| {
            for part in &parts {
                let (order, next, error) = (&order, &next, &error);
                s.spawn(move || {
                    let r = (|| -> Result<(), String> {
                        let f = BufWriter::with_capacity(1 << 20, File::create(part).map_err(|e| e.to_string())?);
                        let mut pw = zip::ZipWriter::new(f);
                        loop {
                            if prog.cancel.load(Ordering::Relaxed) || error.lock().is_some() {
                                break;
                            }
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            let Some(item) = order.get(i) else { break };
                            zip_add_file(&mut pw, job, item, prog)?;
                        }
                        pw.finish().map_err(|e| e.to_string())?;
                        Ok(())
                    })();
                    if let Err(e) = r {
                        error.lock().get_or_insert(e);
                    }
                });
            }
        });
        let merged = (|| -> Result<(), String> {
            if let Some(e) = error.lock().take() {
                return Err(e);
            }
            for part in &parts {
                if prog.cancel.load(Ordering::Relaxed) {
                    return Ok(());
                }
                let f = File::open(part).map_err(|e| e.to_string())?;
                let a = zip::ZipArchive::new(std::io::BufReader::with_capacity(1 << 20, f)).map_err(|e| e.to_string())?;
                w.merge_archive(a).map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        for part in &parts {
            let _ = std::fs::remove_file(part);
        }
        merged?;
    }
    if prog.cancel.load(Ordering::Relaxed) {
        return Ok(());
    }
    let mut out = w.finish().map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())?;
    Ok(())
}

fn seven_z(job: &Job, items: &[Item], tmp: &Path, prog: &Progress) -> Result<(), String> {
    use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter, EncoderConfiguration, EncoderMethod, SourceReader};
    let out = File::create(tmp).map_err(|e| e.to_string())?;
    let mut w = ArchiveWriter::new(out).map_err(|e| e.to_string())?;
    let mut methods: Vec<EncoderConfiguration> = Vec::new();
    let password = job.password.as_deref().filter(|p| !p.is_empty());
    if let Some(pw) = password {
        methods.push(AesEncoderOptions::new(pw.into()).into());
    }
    if job.level == 0 {
        methods.push(EncoderMethod::COPY.into());
    } else {
        let preset = [0u32, 1, 3, 5, 7, 9][job.level as usize];
        let threads = job.threads.clamp(1, 64) as u32;
        let opts = if threads > 1 {
            // Each thread compresses independent chunks (>= dictionary size).
            Lzma2Options::from_level_mt(preset, threads, 0)
        } else {
            Lzma2Options::from_level(preset)
        };
        methods.push(EncoderConfiguration::new(EncoderMethod::LZMA2).with_options(opts.into()));
    }
    w.set_content_methods(methods);
    w.set_encrypt_header(password.is_some() && job.encrypt_names);
    let total: u64 = items.iter().map(|i| i.size).sum();
    for d in items.iter().filter(|i| i.is_dir) {
        w.push_archive_entry::<File>(ArchiveEntry::from_path(&d.path, d.name.clone()), None)
            .map_err(|e| e.to_string())?;
    }
    let files: Vec<&Item> = items.iter().filter(|i| !i.is_dir).collect();
    let err_map = |e: sevenz_rust2::Error| {
        if prog.cancel.load(Ordering::Relaxed) {
            crate::i18n::t("The operation was cancelled.").to_string()
        } else {
            e.to_string()
        }
    };
    if job.solid && files.len() > 1 && total > 0 {
        // Solid: every file in one stream, in name order (similar files together).
        let entries: Vec<ArchiveEntry> = files.iter().map(|f| ArchiveEntry::from_path(&f.path, f.name.clone())).collect();
        let readers: Vec<SourceReader<LazyFile>> = files
            .iter()
            .map(|f| SourceReader::new(LazyFile { path: f.path.clone(), name: f.name.clone(), file: None, prog }))
            .collect();
        w.push_archive_entries(entries, readers).map_err(err_map)?;
    } else {
        for f in &files {
            (prog.on_file)(&f.name);
            let file = File::open(&f.path).map_err(|e| format!("{}: {e}", f.path.display()))?;
            let r = ProgressReader { inner: std::io::BufReader::with_capacity(1 << 20, file), prog };
            w.push_archive_entry(ArchiveEntry::from_path(&f.path, f.name.clone()), Some(r)).map_err(err_map)?;
        }
    }
    if prog.cancel.load(Ordering::Relaxed) {
        return Ok(());
    }
    w.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// Opens its file on first read (a solid archive of 100 000 files must not
/// keep 100 000 handles open).
struct LazyFile<'a> {
    path: PathBuf,
    name: String,
    file: Option<std::io::BufReader<File>>,
    prog: &'a Progress<'a>,
}

impl Read for LazyFile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.prog.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
        }
        if self.file.is_none() {
            (self.prog.on_file)(&self.name);
            self.file = Some(std::io::BufReader::with_capacity(1 << 20, File::open(&self.path)?));
        }
        let n = self.file.as_mut().map(|f| f.read(buf)).transpose()?.unwrap_or(0);
        if n == 0 {
            self.file = None; // done: close the handle
        }
        (self.prog.on_bytes)(n as u64);
        Ok(n)
    }
}

/// Used by tests and benchmarks: compress with counters.
#[allow(dead_code)]
pub fn run_simple(job: &Job) -> Result<u64, String> {
    let cancel = AtomicBool::new(false);
    let bytes = AtomicU64::new(0);
    let on_bytes = |n: u64| {
        bytes.fetch_add(n, Ordering::Relaxed);
    };
    let on_file = |_: &str| {};
    run(job, &Progress { cancel: &cancel, on_bytes: &on_bytes, on_file: &on_file })?;
    Ok(bytes.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("myexplorer-zip-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let src = d.join("src");
        std::fs::create_dir_all(src.join("sub/empty")).unwrap();
        for i in 0..40 {
            let text = format!("file {i} ").repeat(2000 + i * 300);
            std::fs::write(src.join(format!("f{i}.txt")), &text).unwrap();
        }
        std::fs::write(src.join("sub/data.bin"), (0..300_000u32).map(|x| (x * 7 % 251) as u8).collect::<Vec<_>>()).unwrap();
        d
    }

    fn job(d: &Path, format: Format, threads: usize, password: Option<&str>, solid: bool) -> Job {
        Job {
            srcs: vec![d.join("src")],
            dest: d.join(format!("out-{threads}-{solid}.{}", format.ext())),
            format,
            level: 3,
            threads,
            password: password.map(str::to_string),
            solid,
            encrypt_names: true,
            work_dir: None,
        }
    }

    fn check_zip(path: &Path, password: Option<&str>) {
        let mut a = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
        assert_eq!(a.len(), 41 + 3, "40 files + data.bin + 3 directories");
        let mut f = match password {
            Some(p) => a.by_name_decrypt("src/f7.txt", p.as_bytes()).unwrap(),
            None => a.by_name("src/f7.txt").unwrap(),
        };
        let mut s = String::new();
        f.read_to_string(&mut s).unwrap();
        assert_eq!(s, "file 7 ".repeat(2000 + 7 * 300));
    }

    #[test]
    fn zip_single_and_multi_thread() {
        let d = tree("zip");
        for format in [Format::ZipDeflate, Format::ZipZstd] {
            for threads in [1, 4] {
                let j = job(&d, format, threads, None, false);
                run_simple(&j).unwrap();
                check_zip(&j.dest, None);
                assert!(!j.dest.with_extension("zip.part").exists());
            }
        }
        let j = job(&d, Format::ZipDeflate, 4, Some("secret"), false);
        run_simple(&j).unwrap();
        check_zip(&j.dest, Some("secret"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn seven_z_solid_and_password() {
        let d = tree("7z");
        for (threads, solid) in [(1, false), (4, true)] {
            let j = job(&d, Format::SevenZ, threads, None, solid);
            run_simple(&j).unwrap();
            let out = d.join(format!("x-{threads}"));
            sevenz_rust2::decompress_file(&j.dest, &out).unwrap();
            assert_eq!(std::fs::read(out.join("src/f9.txt")).unwrap(), std::fs::read(d.join("src/f9.txt")).unwrap());
            assert!(out.join("src/sub/empty").is_dir());
        }
        let j = job(&d, Format::SevenZ, 4, Some("pw"), true);
        run_simple(&j).unwrap();
        let out = d.join("x-pw");
        assert!(sevenz_rust2::decompress_file(&j.dest, &out).is_err(), "needs the password");
        sevenz_rust2::decompress_file_with_password(&j.dest, &out, "pw".into()).unwrap();
        assert_eq!(std::fs::read(out.join("src/sub/data.bin")).unwrap(), std::fs::read(d.join("src/sub/data.bin")).unwrap());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cancel_removes_partial_archive() {
        let d = tree("cancel");
        let j = job(&d, Format::ZipDeflate, 2, None, false);
        let cancel = AtomicBool::new(true);
        let r = run(&j, &Progress { cancel: &cancel, on_bytes: &|_| {}, on_file: &|_| {} });
        assert!(r.is_err());
        assert!(!j.dest.exists() && !j.dest.with_extension("zip.part").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// `MYEXPLORER_BENCH_DIR=<dir> cargo test --profile bench-fast bench_compress -- --ignored --nocapture`
#[cfg(test)]
mod bench {
    use super::*;

    #[test]
    #[ignore]
    fn bench_compress() {
        let Some(dir) = std::env::var_os("MYEXPLORER_BENCH_DIR") else { return };
        let src = PathBuf::from(dir);
        let total = total_size(std::slice::from_ref(&src));
        let out_dir = std::env::temp_dir().join(format!("myexplorer-bench-{}", std::process::id()));
        std::fs::create_dir_all(&out_dir).unwrap();
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        for format in Format::ALL {
            for threads in [1, cores] {
                let job = Job {
                    srcs: vec![src.clone()],
                    dest: out_dir.join(format!("b-{threads}.{}", format.ext())),
                    format,
                    level: 3,
                    threads,
                    password: None,
                    solid: true,
                    encrypt_names: false,
                    work_dir: None,
                };
                let t = std::time::Instant::now();
                run_simple(&job).unwrap();
                let secs = t.elapsed().as_secs_f64();
                let size = std::fs::metadata(&job.dest).unwrap().len();
                eprintln!(
                    "{format:?} threads={threads}: {:.2} s, {:.0} MB/s, ratio {:.1} %",
                    secs,
                    total as f64 / secs / 1e6,
                    size as f64 * 100.0 / total as f64
                );
                let _ = std::fs::remove_file(&job.dest);
            }
        }
        let _ = std::fs::remove_dir_all(&out_dir);
    }
}

/// `MYEXPLORER_7Z=<file> MYEXPLORER_PW=<pw> MYEXPLORER_SRC=<dir> cargo test verify_archive -- --ignored`
#[cfg(test)]
mod verify {
    #[test]
    #[ignore]
    fn verify_archive() {
        let (Some(a), Some(pw), Some(src)) = (std::env::var_os("MYEXPLORER_7Z"), std::env::var("MYEXPLORER_PW").ok(), std::env::var_os("MYEXPLORER_SRC")) else { return };
        let out = std::env::temp_dir().join(format!("myexplorer-verify-{}", std::process::id()));
        assert!(sevenz_rust2::decompress_file(&a, &out).is_err(), "must need the password");
        sevenz_rust2::decompress_file_with_password(&a, &out, pw.as_str().into()).unwrap();
        let src = std::path::PathBuf::from(src);
        let name = src.file_name().unwrap();
        for e in std::fs::read_dir(&src).unwrap().flatten() {
            let got = std::fs::read(out.join(name).join(e.file_name())).unwrap();
            assert_eq!(got, std::fs::read(e.path()).unwrap(), "{:?}", e.file_name());
            eprintln!("ok {:?} ({} bytes)", e.file_name(), got.len());
        }
        let _ = std::fs::remove_dir_all(&out);
    }
}
