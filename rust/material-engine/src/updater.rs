//! Auto-update from the GitHub releases of the project.
//!
//! * Checks `api.github.com/repos/<REPO>/releases` (at startup, at most every
//!   few hours, and on demand from Options) for a version newer than this
//!   build (`CARGO_PKG_VERSION`) that has a `MyExplorer.exe` asset.
//! * Installing downloads the exe next to the running one, verifies its
//!   SHA-256 against the `MyExplorer.exe.sha256` asset, then swaps
//!   the files (a running exe can be renamed on Windows, not overwritten):
//!   `MyExplorer.exe` → `.old`, `.new` → `MyExplorer.exe`, and
//!   restarts. The `.old` file is removed at the next start.
//!
//! HTTPS uses rustls with the operating system's certificate store, and the
//! `HTTPS_PROXY` environment variable when set.

use crate::i18n::t;
use parking_lot::Mutex;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// GitHub repository the releases come from.
pub const REPO: &str = "willie-not-the-coder/MyExplorer";
const EXE_ASSET: &str = "MyExplorer.exe";
const SHA_ASSET: &str = "MyExplorer.exe.sha256";
/// Minimum delay between two automatic checks.
pub const AUTO_CHECK_INTERVAL: i64 = 6 * 3600;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub tag: String,
    pub name: String,
    pub notes: String,
    pub page_url: String,
    pub exe_url: Option<String>,
    pub exe_size: u64,
    pub sha_url: Option<String>,
    pub prerelease: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Checking { manual: bool },
    UpToDate,
    Available { release: Release, manual: bool },
    Downloading { release: Release, done: u64, total: u64 },
    /// Installed: restart with this exe.
    Ready { exe: PathBuf, version: String },
    Error(String),
}

fn state_cell() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State::Idle))
}

pub fn state() -> State {
    state_cell().lock().clone()
}

fn set_state(s: State) {
    *state_cell().lock() = s;
    crate::events::request_repaint();
}

/// Forget an "available" / "up to date" / error notice (the dialog was closed).
pub fn dismiss() {
    let mut s = state_cell().lock();
    if matches!(*s, State::Available { .. } | State::UpToDate | State::Error(_)) {
        *s = State::Idle;
    }
}

/// Version of this build. `MYEXPLORER_UPDATE_FROM=0.0.1` pretends to be another
/// version (to try the update flow).
pub fn current_version() -> &'static str {
    static V: OnceLock<String> = OnceLock::new();
    V.get_or_init(|| std::env::var("MYEXPLORER_UPDATE_FROM").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_string()))
}

/// Can this build replace itself? (Only the Windows exe is published.)
pub fn can_install() -> bool {
    cfg!(windows)
}

/// "v1.2.3" / "1.2.3-beta" → (1, 2, 3).
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut it = core.split('.');
    let a = it.next()?.parse().ok()?;
    let b = it.next().unwrap_or("0").parse().ok()?;
    let c = it.next().unwrap_or("0").parse().ok()?;
    Some((a, b, c))
}

fn agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(600)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .user_agent(format!("MyExplorer/{} (updater)", current_version()))
        .build()
        .into()
}

/// Picks the newest release above `current` from the GitHub API answer.
pub fn pick_release(json: &str, current: &str, include_pre: bool) -> Result<Option<Release>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let list = v.as_array().ok_or_else(|| "unexpected answer from GitHub".to_string())?;
    let cur = parse_version(current).unwrap_or((0, 0, 0));
    let mut best: Option<((u64, u64, u64), Release)> = None;
    for r in list {
        if r["draft"].as_bool().unwrap_or(false) {
            continue;
        }
        let pre = r["prerelease"].as_bool().unwrap_or(false);
        if pre && !include_pre {
            continue;
        }
        let tag = r["tag_name"].as_str().unwrap_or_default();
        let Some(ver) = parse_version(tag) else { continue };
        if ver <= cur || best.as_ref().is_some_and(|(b, _)| *b >= ver) {
            continue;
        }
        let assets = r["assets"].as_array().cloned().unwrap_or_default();
        let find = |name: &str| {
            assets
                .iter()
                .find(|a| a["name"].as_str() == Some(name))
                .map(|a| (a["browser_download_url"].as_str().unwrap_or_default().to_string(), a["size"].as_u64().unwrap_or(0)))
        };
        let exe = find(EXE_ASSET);
        let sha = find(SHA_ASSET);
        best = Some((
            ver,
            Release {
                version: format!("{}.{}.{}", ver.0, ver.1, ver.2),
                tag: tag.to_string(),
                name: r["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(tag).to_string(),
                notes: r["body"].as_str().unwrap_or_default().to_string(),
                page_url: r["html_url"].as_str().unwrap_or_default().to_string(),
                exe_size: exe.as_ref().map(|e| e.1).unwrap_or(0),
                exe_url: exe.map(|e| e.0),
                sha_url: sha.map(|s| s.0),
                prerelease: pre,
            },
        ));
    }
    Ok(best.map(|(_, r)| r))
}

/// Checks GitHub in the background. `manual` shows "up to date" / errors;
/// automatic checks stay silent unless an update is found.
pub fn check(manual: bool, include_pre: bool, delay: Duration) {
    {
        let mut s = state_cell().lock();
        if matches!(*s, State::Checking { .. } | State::Downloading { .. } | State::Ready { .. }) {
            return;
        }
        *s = State::Checking { manual };
    }
    crate::events::request_repaint();
    let spawned = std::thread::Builder::new()
        .name("update-check".into())
        .spawn(move || {
            std::thread::sleep(delay);
            let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=30");
            let res = agent()
                .get(&url)
                .header("Accept", "application/vnd.github+json")
                .call()
                .map_err(|e| e.to_string())
                .and_then(|mut r| r.body_mut().read_to_string().map_err(|e| e.to_string()))
                .and_then(|body| pick_release(&body, current_version(), include_pre));
            set_state(match res {
                Ok(Some(release)) => State::Available { release, manual },
                Ok(None) if manual => State::UpToDate,
                Ok(None) => State::Idle,
                Err(e) if manual => State::Error(format!("{}: {e}", t("Could not check for updates"))),
                Err(_) => State::Idle,
            });
        });
    if let Err(error) = spawned {
        set_state(if manual {
            State::Error(format!("{}: {error}", t("Could not check for updates")))
        } else {
            State::Idle
        });
    }
}

/// Downloads, verifies and installs `release`, then reports `Ready`.
pub fn install(release: Release) {
    if !can_install() {
        return;
    }
    {
        let mut s = state_cell().lock();
        if matches!(*s, State::Downloading { .. } | State::Ready { .. }) {
            return;
        }
        *s = State::Downloading { release: release.clone(), done: 0, total: release.exe_size };
    }
    crate::events::request_repaint();
    let spawned = std::thread::Builder::new()
        .name("update-install".into())
        .spawn(move || {
            let r = download_and_swap(&release);
            set_state(match r {
                Ok(exe) => State::Ready { exe, version: release.version.clone() },
                Err(e) => State::Error(format!("{}: {e}", t("The update failed"))),
            });
        });
    if let Err(error) = spawned {
        set_state(State::Error(format!("{}: {error}", t("The update failed"))));
    }
}

fn sha256_hex(path: &Path) -> std::io::Result<String> {
    use sha2::Digest;
    let mut f = std::fs::File::open(path)?;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn download_and_swap(release: &Release) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new = exe.with_extension("exe.new");
    let old = exe.with_extension("exe.old");
    // Download next to the exe (same volume, so the swap is a rename).
    download_verified(release, &new, |done, total| {
        if let State::Downloading { done: d, total: tt, .. } = &mut *state_cell().lock() {
            *d = done;
            *tt = total;
        }
        crate::events::request_repaint();
    })?;
    swap(&exe, &new, &old)?;
    Ok(exe)
}

/// Downloads the release exe to `dest` and checks its SHA-256 against the
/// release's checksum file (the file is deleted if it doesn't match).
fn download_verified(release: &Release, dest: &Path, mut progress: impl FnMut(u64, u64)) -> Result<(), String> {
    let exe_url = release.exe_url.as_deref().ok_or_else(|| t("This release has no Windows exe").to_string())?;
    let sha_url = release.sha_url.as_deref().ok_or_else(|| t("This release has no SHA-256 checksum").to_string())?;
    let agent = agent();
    // Expected checksum ("<hex>  MyExplorer.exe").
    let sha_text = agent
        .get(sha_url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let expected = sha_text
        .split_whitespace()
        .next()
        .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| t("Invalid checksum file").to_string())?
        .to_ascii_lowercase();

    let mut resp = agent.get(exe_url).call().map_err(|e| e.to_string())?;
    let total = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(release.exe_size);
    let mut out = std::fs::File::create(dest).map_err(|e| format!("{} ({})", e, dest.display()))?;
    let mut reader = resp.body_mut().with_config().limit(1 << 30).reader();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress(done, total);
    }
    out.sync_all().map_err(|e| e.to_string())?;
    drop(out);
    let actual = sha256_hex(dest).map_err(|e| e.to_string())?;
    if actual != expected {
        let _ = std::fs::remove_file(dest);
        return Err(t("the downloaded file is corrupted (SHA-256 mismatch)").to_string());
    }
    Ok(())
}

/// Replaces `exe` by `new`, keeping the previous one as `old` (a running exe
/// can be renamed on Windows, not overwritten). Rolls back on failure.
fn swap(exe: &Path, new: &Path, old: &Path) -> Result<(), String> {
    let _ = std::fs::remove_file(old);
    std::fs::rename(exe, old).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(new, exe) {
        let _ = std::fs::rename(old, exe);
        return Err(e.to_string());
    }
    Ok(())
}

/// Removes what a previous update left behind (the replaced exe).
pub fn cleanup() {
    if let Ok(exe) = std::env::current_exe() {
        for ext in ["exe.old", "exe.new"] {
            let p = exe.with_extension(ext);
            if p.exists() {
                // The old process may still be exiting: retry for a moment.
                std::thread::spawn(move || {
                    for _ in 0..20 {
                        if std::fs::remove_file(&p).is_ok() || !p.exists() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(500));
                    }
                });
            }
        }
    }
}

/// Starts the updated exe (the caller then closes this window).
pub fn restart(exe: &Path) -> Result<(), String> {
    std::process::Command::new(exe).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"[
      {"tag_name":"v0.3.0","name":"Draft","draft":true,"prerelease":false,"body":"","html_url":"","assets":[]},
      {"tag_name":"v0.2.1","name":"","draft":false,"prerelease":true,"body":"pre","html_url":"https://x/0.2.1",
       "assets":[{"name":"MyExplorer.exe","size":10,"browser_download_url":"https://x/exe"},
                 {"name":"MyExplorer.exe.sha256","size":1,"browser_download_url":"https://x/sha"}]},
      {"tag_name":"v0.2.0","name":"MyExplorer 0.2.0","draft":false,"prerelease":false,"body":"notes","html_url":"https://x/0.2.0",
       "assets":[{"name":"MyExplorer.exe","size":12,"browser_download_url":"https://x/exe2"}]},
      {"tag_name":"v0.1.0","name":"","draft":false,"prerelease":false,"body":"","html_url":"","assets":[]}
    ]"#;

    /// Real request to GitHub (network): `cargo test live_github -- --ignored`.
    #[test]
    #[ignore]
    fn live_github() {
        let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=30");
        let body = agent()
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .call()
            .expect("request")
            .body_mut()
            .read_to_string()
            .expect("body");
        let r = pick_release(&body, "0.0.0", true).expect("parse");
        eprintln!("newest release: {r:?}");
    }

    /// Downloads the real release exe and checks its SHA-256 (network):
    /// `cargo test live_download -- --ignored`.
    #[test]
    #[ignore]
    fn live_download() {
        let body = agent()
            .get(&format!("https://api.github.com/repos/{REPO}/releases?per_page=30"))
            .call()
            .unwrap()
            .body_mut()
            .read_to_string()
            .unwrap();
        let r = pick_release(&body, "0.0.0", true).unwrap().expect("a release");
        let d = std::env::temp_dir().join(format!("myexplorer-upd-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let dest = d.join("MyExplorer.exe.new");
        let mut last = 0;
        download_verified(&r, &dest, |done, _| last = done).expect("verified download");
        assert_eq!(std::fs::metadata(&dest).unwrap().len(), last);
        // A wrong checksum is detected and the file removed.
        let mut bad = r.clone();
        bad.sha_url = bad.exe_url.clone(); // "checksum" = the exe itself: invalid
        assert!(download_verified(&bad, &dest, |_, _| {}).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn swap_and_rollback() {
        let d = std::env::temp_dir().join(format!("myexplorer-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (exe, new, old) = (d.join("a.exe"), d.join("a.exe.new"), d.join("a.exe.old"));
        std::fs::write(&exe, b"v1").unwrap();
        std::fs::write(&new, b"v2").unwrap();
        swap(&exe, &new, &old).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"v2");
        assert_eq!(std::fs::read(&old).unwrap(), b"v1");
        // Missing new file: the original is put back.
        std::fs::write(&exe, b"v2").unwrap();
        assert!(swap(&exe, &d.join("missing"), &old).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"v2");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("0.2"), Some((0, 2, 0)));
        assert_eq!(parse_version("v2.0.0-beta.1"), Some((2, 0, 0)));
        assert_eq!(parse_version("nightly"), None);
    }

    #[test]
    fn picks_newest() {
        let r = pick_release(JSON, "0.1.0", true).unwrap().unwrap();
        assert_eq!(r.version, "0.2.1");
        assert!(r.prerelease);
        assert_eq!(r.exe_url.as_deref(), Some("https://x/exe"));
        assert_eq!(r.sha_url.as_deref(), Some("https://x/sha"));
        let r = pick_release(JSON, "0.1.0", false).unwrap().unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(r.name, "MyExplorer 0.2.0");
        assert!(r.sha_url.is_none());
        assert!(pick_release(JSON, "0.2.1", true).unwrap().is_none());
        assert!(pick_release("{}", "0.1.0", true).is_err());
    }
}
