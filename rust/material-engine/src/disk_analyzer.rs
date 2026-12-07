//! Recursive folder analysis for the Explorer UI.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

const RESULT_LIMIT: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskFile {
    pub path: PathBuf,
    pub size: u64,
    pub modified_unix: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskTypeStat {
    pub extension: String,
    pub bytes: u64,
    pub files: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiskProgress {
    pub bytes: u64,
    pub files: u64,
    pub directories: u64,
    pub inaccessible: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiskAnalysis {
    pub bytes: u64,
    pub files: u64,
    pub directories: u64,
    pub inaccessible: u64,
    pub cancelled: bool,
    pub largest_files: Vec<DiskFile>,
    pub stale_files: Vec<DiskFile>,
    pub file_types: Vec<DiskTypeStat>,
}

/// Scan a directory tree without following symbolic links or junctions.
pub fn analyze(
    root: &Path,
    cancel: &AtomicBool,
    mut report_progress: impl FnMut(DiskProgress),
) -> Result<DiskAnalysis, String> {
    let metadata = std::fs::symlink_metadata(root)
        .map_err(|e| format!("Cannot read {}: {e}", root.display()))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(format!("{} is not a directory", root.display()));
    }

    let mut result = DiskAnalysis::default();
    let mut types: HashMap<String, (u64, u64)> = HashMap::new();
    let mut pending = vec![root.to_path_buf()];
    let mut last_report = Instant::now();
    let stale_cutoff = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .saturating_sub(Duration::from_secs(180 * 24 * 60 * 60).as_secs());

    while let Some(dir) = pending.pop() {
        if cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            break;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => {
                result.inaccessible += 1;
                continue;
            }
        };
        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                result.cancelled = true;
                break;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    result.inaccessible += 1;
                    continue;
                }
            };
            let path = entry.path();
            let metadata = match std::fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(_) => {
                    result.inaccessible += 1;
                    continue;
                }
            };
            let kind = metadata.file_type();
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                result.directories += 1;
                pending.push(path);
                continue;
            }
            if !kind.is_file() {
                continue;
            }

            let size = metadata.len();
            result.bytes = result.bytes.saturating_add(size);
            result.files += 1;
            let modified_unix = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs());
            let file = DiskFile {
                path,
                size,
                modified_unix,
            };
            result.largest_files.push(file.clone());
            result.largest_files.sort_by(|a, b| b.size.cmp(&a.size));
            result.largest_files.truncate(RESULT_LIMIT);

            if modified_unix.is_some_and(|modified| modified <= stale_cutoff) {
                result.stale_files.push(file);
                result
                    .stale_files
                    .sort_by_key(|file| file.modified_unix.unwrap_or(u64::MAX));
                result.stale_files.truncate(RESULT_LIMIT);
            }

            let extension = entry
                .path()
                .extension()
                .and_then(|ext| ext.to_str())
                .filter(|ext| !ext.is_empty())
                .map(|ext| ext.to_ascii_lowercase())
                .unwrap_or_else(|| "(no extension)".to_string());
            let stat = types.entry(extension).or_default();
            stat.0 = stat.0.saturating_add(size);
            stat.1 += 1;

            if last_report.elapsed() >= Duration::from_millis(100) {
                last_report = Instant::now();
                report_progress(DiskProgress {
                    bytes: result.bytes,
                    files: result.files,
                    directories: result.directories,
                    inaccessible: result.inaccessible,
                });
            }
        }
    }

    result.file_types = types
        .into_iter()
        .map(|(extension, (bytes, files))| DiskTypeStat {
            extension,
            bytes,
            files,
        })
        .collect();
    result.file_types.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    report_progress(DiskProgress {
        bytes: result.bytes,
        files: result.files,
        directories: result.directories,
        inaccessible: result.inaccessible,
    });
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn scan_reports_totals_largest_files_and_types() {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let root = std::env::temp_dir().join(format!(
            "myexplorer-disk-analysis-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::write(root.join("small.TXT"), b"abc").unwrap();
        fs::write(root.join("large.bin"), b"12345678").unwrap();
        fs::write(root.join("nested").join("small.txt"), b"xy").unwrap();

        let progress = std::sync::Mutex::new(Vec::new());
        let result = analyze(&root, &AtomicBool::new(false), |p| {
            progress.lock().unwrap().push(p);
        })
        .unwrap();

        assert_eq!(result.bytes, 13);
        assert_eq!(result.files, 3);
        assert_eq!(result.directories, 1);
        assert_eq!(
            result.largest_files[0].path.file_name().unwrap(),
            "large.bin"
        );
        let text_files = result
            .file_types
            .iter()
            .find(|ty| ty.extension == "txt")
            .unwrap();
        assert_eq!(text_files.files, 2);
        assert_eq!(text_files.bytes, 5);
        assert_eq!(progress.lock().unwrap().last().unwrap().files, 3);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scan_rejects_non_directories() {
        let root = std::env::temp_dir().join(format!(
            "myexplorer-disk-analysis-file-{}",
            std::process::id()
        ));
        fs::write(&root, b"x").unwrap();
        let result = analyze(&root, &AtomicBool::new(false), |_| {});
        assert!(result.unwrap_err().contains("is not a directory"));
        fs::remove_file(root).unwrap();
    }
}
