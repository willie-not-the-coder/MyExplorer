//! Small helpers: formatting of sizes and dates, natural sort, path helpers.

use crate::i18n::{lang, t, Lang};
use chrono::{DateTime, Datelike, Local, TimeZone};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn system_time_to_unix(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

fn group_thousands(mut n: u64) -> String {
    let sep = match lang() {
        Lang::Fr => '\u{202f}',
        Lang::En => ',',
    };
    if n < 1000 {
        return n.to_string();
    }
    let mut parts = Vec::new();
    while n >= 1000 {
        parts.push(format!("{:03}", n % 1000));
        n /= 1000;
    }
    let mut s = n.to_string();
    for p in parts.iter().rev() {
        s.push(sep);
        s.push_str(p);
    }
    s
}

fn units() -> [&'static str; 6] {
    match lang() {
        Lang::Fr => ["octets", "Ko", "Mo", "Go", "To", "Po"],
        Lang::En => ["bytes", "KB", "MB", "GB", "TB", "PB"],
    }
}

/// Size as shown in the "Size" column of the Details view: always in KB, rounded up.
pub fn format_size_kb(bytes: u64) -> String {
    let kb = bytes.div_ceil(1024);
    format!("{} {}", group_thousands(kb), units()[1])
}

/// Human readable size with 3 significant digits ("1.23 MB"), like the status bar.
pub fn format_size(bytes: u64) -> String {
    let u = units();
    if bytes < 1024 {
        return format!("{} {}", bytes, u[0]);
    }
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < u.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    let s = if v >= 100.0 {
        format!("{:.0}", v.floor())
    } else if v >= 10.0 {
        format!("{:.1}", (v * 10.0).floor() / 10.0)
    } else {
        format!("{:.2}", (v * 100.0).floor() / 100.0)
    };
    let s = if lang() == Lang::Fr { s.replace('.', ",") } else { s };
    format!("{} {}", s, u[i])
}

/// Exact size with byte count, e.g. "1.23 MB (1,290,240 bytes)".
pub fn format_size_exact(bytes: u64) -> String {
    format!(
        "{} ({} {})",
        format_size(bytes),
        group_thousands(bytes),
        units()[0]
    )
}

pub fn format_count(n: u64) -> String {
    group_thousands(n)
}

fn local(ts: i64) -> Option<DateTime<Local>> {
    Local.timestamp_opt(ts, 0).single()
}

/// Date as shown in the "Date modified" column.
pub fn format_date(ts: i64) -> String {
    if ts <= 0 {
        return String::new();
    }
    match local(ts) {
        Some(d) => match lang() {
            Lang::Fr => d.format("%d/%m/%Y %H:%M").to_string(),
            Lang::En => d.format("%-m/%-d/%Y %-I:%M %p").to_string(),
        },
        None => String::new(),
    }
}

/// Long date used in property sheets ("lundi 30 novembre 2026, 11:50:21").
pub fn format_date_long(ts: i64) -> String {
    if ts <= 0 {
        return String::new();
    }
    let Some(d) = local(ts) else { return String::new() };
    match lang() {
        Lang::Fr => {
            const DAYS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
            const MONTHS: [&str; 12] = [
                "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre",
                "novembre", "décembre",
            ];
            format!(
                "{} {} {} {}, {}",
                DAYS[d.weekday().num_days_from_monday() as usize],
                d.day(),
                MONTHS[d.month0() as usize],
                d.year(),
                d.format("%H:%M:%S")
            )
        }
        Lang::En => d.format("%A, %B %-d, %Y, %-I:%M:%S %p").to_string(),
    }
}

/// Relative group label for a date ("Today", "Last week", ...), as used by "Group by date".
pub fn date_group(ts: i64) -> &'static str {
    let now = Local::now();
    let Some(d) = local(ts) else {
        return t("A long time ago");
    };
    let days = (now.date_naive() - d.date_naive()).num_days();
    let weekday = now.weekday().num_days_from_monday() as i64;
    if days <= 0 {
        t("Today")
    } else if days == 1 {
        t("Yesterday")
    } else if days <= weekday {
        t("Earlier this week")
    } else if days <= weekday + 7 {
        t("Last week")
    } else if d.year() == now.year() && d.month() == now.month() {
        t("Earlier this month")
    } else if (now.year() * 12 + now.month() as i32) - (d.year() * 12 + d.month() as i32) == 1 {
        t("Last month")
    } else if d.year() == now.year() {
        t("Earlier this year")
    } else {
        t("A long time ago")
    }
}

/// Natural ("logical") string comparison, like Windows' `StrCmpLogicalW`:
/// case-insensitive and numbers compared by value ("file2" < "file10").
/// Allocation-free: this runs millions of times when sorting huge folders.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        let (ca, cb) = (ab[i], bb[j]);
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let si = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let (ra, rb) = (&ab[si..i], &bb[sj..j]);
            let ta = trim_zeros(ra);
            let tb = trim_zeros(rb);
            let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
            if ord != Ordering::Equal {
                return ord;
            }
            // Same value: fewer leading zeros first ("2" < "02").
            let ord = ra.len().cmp(&rb.len());
            if ord != Ordering::Equal {
                return ord;
            }
        } else if ca < 128 && cb < 128 {
            let (la, lb) = (ca.to_ascii_lowercase(), cb.to_ascii_lowercase());
            if la != lb {
                return la.cmp(&lb);
            }
            i += 1;
            j += 1;
        } else {
            // i and j are always on char boundaries here.
            let cha = a[i..].chars().next().unwrap_or('\0');
            let chb = b[j..].chars().next().unwrap_or('\0');
            let (fa, fb) = (fold_char(cha), fold_char(chb));
            if fa != fb {
                return fa.cmp(&fb);
            }
            i += cha.len_utf8();
            j += chb.len_utf8();
        }
    }
    (ab.len() - i).cmp(&(bb.len() - j))
}

#[inline]
fn trim_zeros(d: &[u8]) -> &[u8] {
    let k = d.iter().position(|&c| c != b'0').unwrap_or(d.len());
    &d[k..]
}

#[inline]
fn fold_char(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        // Cheap accent folding for common Latin letters so "é" sorts near "e".
        let l = c.to_lowercase().next().unwrap_or(c);
        match l {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            other => other,
        }
    }
}

/// Characters Windows refuses in file names.
pub const INVALID_NAME_CHARS: &[char] = &['\\', '/', ':', '*', '?', '"', '<', '>', '|'];

pub fn is_valid_file_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed != "."
        && trimmed != ".."
        && !name.chars().any(|c| INVALID_NAME_CHARS.contains(&c) || (c as u32) < 32)
}

/// Returns a path that does not exist yet, using Windows naming rules:
/// "New folder", "New folder (2)", ... or "file - Copy.txt", "file - Copy (2).txt".
pub fn unique_path(dir: &Path, base_name: &str, is_dir: bool, copy_suffix: bool) -> PathBuf {
    let (stem, ext) = if is_dir {
        (base_name.to_string(), String::new())
    } else {
        split_ext(base_name)
    };
    let stem = if copy_suffix {
        format!("{} - {}", stem, copy_word())
    } else {
        stem
    };
    let make = |n: u32| -> PathBuf {
        let name = if n <= 1 {
            format!("{}{}", stem, ext)
        } else {
            format!("{} ({}){}", stem, n, ext)
        };
        dir.join(name)
    };
    let mut n = 1;
    loop {
        let p = make(n);
        if std::fs::symlink_metadata(&p).is_err() {
            return p;
        }
        n += 1;
    }
}

fn copy_word() -> &'static str {
    match lang() {
        Lang::Fr => "Copie",
        Lang::En => "Copy",
    }
}

/// Splits "archive.tar.gz" into ("archive.tar", ".gz"). Names starting with a dot keep it.
pub fn split_ext(name: &str) -> (String, String) {
    match name.rfind('.') {
        Some(i) if i > 0 => (name[..i].to_string(), name[i..].to_string()),
        _ => (name.to_string(), String::new()),
    }
}

/// Lowercase extension without the dot.
pub fn ext_of(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => name[i + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Display name of a path's last component (drive roots keep their letter).
pub fn file_name_of(path: &Path) -> String {
    match path.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => {
            let s = path.to_string_lossy().into_owned();
            s.trim_end_matches(['\\', '/']).to_string()
        }
    }
}

/// Expands `%VAR%` (Windows style) and `~` in a user typed path.
pub fn expand_user_path(input: &str) -> PathBuf {
    let mut s = input.trim().trim_matches('"').to_string();
    // %VAR% expansion
    let mut out = String::new();
    let mut rest = s.as_str();
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var = &after[..end];
            match std::env::var(var) {
                Ok(v) => out.push_str(&v),
                Err(_) => {
                    out.push('%');
                    out.push_str(var);
                    out.push('%');
                }
            }
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
        }
    }
    out.push_str(rest);
    s = out;
    if s == "~" || s.starts_with("~/") || s.starts_with("~\\") {
        if let Some(home) = dirs::home_dir() {
            s = format!("{}{}", home.display(), &s[1..]);
        }
    }
    // "C:" -> "C:\"
    if cfg!(windows) && s.len() == 2 && s.ends_with(':') {
        s.push('\\');
    }
    PathBuf::from(s)
}

/// Is `child` equal to or inside `parent`? (case-insensitive on Windows)
pub fn path_starts_with(child: &Path, parent: &Path) -> bool {
    if cfg!(windows) {
        let c = child.to_string_lossy().to_lowercase();
        let p = parent.to_string_lossy().to_lowercase();
        let p = p.trim_end_matches(['\\', '/']);
        c == p || (c.starts_with(p) && matches!(c.as_bytes().get(p.len()), Some(b'\\') | Some(b'/')))
    } else {
        child.starts_with(parent)
    }
}

pub fn paths_equal(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        let a = a.to_string_lossy();
        let b = b.to_string_lossy();
        a.trim_end_matches(['\\', '/'])
            .eq_ignore_ascii_case(b.trim_end_matches(['\\', '/']))
    } else {
        a == b
    }
}

/// Simple wildcard matcher supporting `*` and `?` on chars.
pub fn wildcard_match(pattern: &[char], text: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut s) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    while s < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[s]) {
            p += 1;
            s += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = p;
            mark = s;
            p += 1;
        } else if star != usize::MAX {
            p = star + 1;
            mark += 1;
            s = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_sort() {
        let mut v = vec!["file10", "File2", "file1", "a", "file02", "B"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["a", "B", "file1", "File2", "file02", "file10"]);
        let mut w = vec!["été", "Zèbre", "abc", "ecole", "Éclair"];
        w.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(w, vec!["abc", "Éclair", "ecole", "été", "Zèbre"]);
        assert_eq!(natural_cmp("x", "x1"), Ordering::Less);
        assert_eq!(natural_cmp("img9.jpg", "img10.jpg"), Ordering::Less);
    }

    #[test]
    fn wildcard() {
        let p: Vec<char> = "*.jp?g".chars().collect();
        assert!(wildcard_match(&p, "photo.jpeg"));
        assert!(!wildcard_match(&p, "photo.png"));
    }

    #[test]
    fn split() {
        assert_eq!(split_ext("a.tar.gz"), ("a.tar".into(), ".gz".into()));
        assert_eq!(split_ext(".bashrc"), (".bashrc".into(), "".into()));
        assert_eq!(ext_of("IMG.JPG"), "jpg");
    }

    #[test]
    fn sizes() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        assert_eq!(format_size_kb(1), "1 KB");
        assert_eq!(format_size_kb(0), "0 KB");
        assert_eq!(format_size(1536), "1.50 KB");
        assert_eq!(format_size_kb(5_000_000), "4,883 KB");
    }
}
