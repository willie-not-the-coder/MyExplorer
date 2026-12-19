/// No Windows Personalize registry setting exists on non-Windows platforms.
pub fn system_dark_theme() -> Option<bool> { None }

/// Non-Windows platforms do not have Windows 11 corner semantics.
pub fn is_windows_11_or_later() -> bool { false }

/// DWM redirection bitmap alpha is a Windows-only capability.
pub fn supports_redirection_bitmap_alpha() -> bool { false }

use crate::model::{DriveInfo, DriveKind, ATTR_HIDDEN, ATTR_READONLY};
use std::fs::Metadata;
use std::path::{Path, PathBuf};

pub fn system_locale() -> String {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        if let Ok(v) = std::env::var(var) {
            if !v.is_empty() && v != "C" && v != "POSIX" {
                return v;
            }
        }
    }
    "en".into()
}

pub fn attributes(name: &str, md: &Metadata) -> u32 {
    let mut r = 0;
    if name.starts_with('.') {
        r |= ATTR_HIDDEN;
    }
    if md.permissions().readonly() {
        r |= ATTR_READONLY;
    }
    r
}

pub fn native_type_name(_ext: &str) -> Option<String> {
    None
}

pub fn open_path(path: &Path) -> Result<(), String> {
    open::that_detached(path).map_err(|e| e.to_string())
}

/// Non-Windows fallback; the WinRAR option is exposed only on Windows.
pub fn open_with_winrar(path: &Path) -> Result<(), String> {
    open_path(path)
}

pub fn open_with(path: &Path) -> Result<(), String> {
    open_path(path)
}

pub fn run_as_admin(path: &Path) -> Result<(), String> {
    open_path(path)
}

pub fn show_properties(_path: &Path) -> bool {
    false
}

pub fn has_native_properties() -> bool {
    false
}

pub fn open_terminal(dir: &Path) {
    for term in ["x-terminal-emulator", "gnome-terminal", "konsole", "xfce4-terminal", "xterm"] {
        if std::process::Command::new(term).current_dir(dir).spawn().is_ok() {
            return;
        }
    }
}

pub fn spawn_new_window(path: Option<&Path>) {
    if let Ok(exe) = std::env::current_exe() {
        let mut cmd = std::process::Command::new(exe);
        if let Some(p) = path {
            cmd.arg(p);
        }
        let _ = cmd.spawn();
    }
}

pub fn set_clipboard_files(_paths: &[PathBuf], _cut: bool) -> bool {
    false
}

pub fn clipboard_has_files() -> bool {
    false
}

pub fn clipboard_sequence_number() -> Option<u32> {
    None
}

pub fn native_file_paste_shortcut_pressed(_has_file_clipboard: bool) -> bool {
    false
}

pub fn get_clipboard_files() -> Option<(Vec<PathBuf>, bool)> {
    None
}

pub fn init_com_for_thread() {}

pub struct ShellImage {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

pub fn supports_shell_images() -> bool {
    false
}

pub fn shell_image(_path: &Path, _size: u32, _icon_only: bool) -> Option<ShellImage> {
    None
}

pub fn list_drives() -> Vec<DriveInfo> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    let mut candidates: Vec<(String, String)> = vec![("/".into(), String::new())];
    for line in mounts.lines() {
        let mut it = line.split_whitespace();
        let (Some(dev), Some(mnt), Some(fs)) = (it.next(), it.next(), it.next()) else {
            continue;
        };
        let mnt = mnt.replace("\\040", " ");
        if mnt == "/" {
            candidates[0].1 = fs.to_string();
            continue;
        }
        let interesting = dev.starts_with("/dev/")
            && (mnt.starts_with("/media/")
                || mnt.starts_with("/mnt/")
                || mnt.starts_with("/run/media/")
                || mnt == "/home");
        if interesting {
            candidates.push((mnt, fs.to_string()));
        }
    }
    for (mnt, fs) in candidates {
        if !seen.insert(mnt.clone()) {
            continue;
        }
        let (total, free) = statvfs(&mnt).unwrap_or((0, 0));
        let label = if mnt == "/" {
            crate::i18n::t("Local Disk").to_string()
        } else {
            Path::new(&mnt)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        out.push(DriveInfo {
            path: PathBuf::from(&mnt),
            label,
            fs,
            total,
            free,
            kind: if mnt == "/" || mnt == "/home" {
                DriveKind::Fixed
            } else {
                DriveKind::Removable
            },
        });
    }
    out
}

pub fn list_portable_devices() -> Vec<crate::model::PortableDeviceInfo> {
    Vec::new()
}

pub fn open_portable_device(_device: &crate::model::PortableDeviceInfo) -> Result<(), String> {
    Err(crate::i18n::t("Only available on Windows").to_string())
}

fn statvfs(path: &str) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(path).ok()?;
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c.as_ptr(), &mut st) == 0 {
            let frsize = st.f_frsize as u64;
            Some((st.f_blocks as u64 * frsize, st.f_bavail as u64 * frsize))
        } else {
            None
        }
    }
}

pub fn accent_color() -> Option<[u8; 3]> {
    None
}

pub fn ui_font_candidates(choice: crate::settings::FontFamilyChoice) -> Vec<PathBuf> {
    use crate::settings::FontFamilyChoice as Font;
    match choice {
        Font::Consolas => vec![
            PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"),
        ],
        _ => vec![
            PathBuf::from("/usr/share/fonts/truetype/roboto/Roboto-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        ],
    }
}

pub fn semibold_font_candidates(choice: crate::settings::FontFamilyChoice) -> Vec<PathBuf> {
    let list: &[&str] = if choice == crate::settings::FontFamilyChoice::Consolas {
        &[
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf",
        ]
    } else {
        &[
            "/usr/share/fonts/truetype/roboto/unhinted/RobotoTTF/Roboto-Medium.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Medium.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ]
    };
    list.iter().map(PathBuf::from).collect()
}

pub fn fallback_font_candidates() -> Vec<(PathBuf, u32)> {
    vec![
        (PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"), 0),
        (PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"), 0),
    ]
}

pub fn has_native_context_menu() -> bool {
    false
}

pub fn show_native_context_menu(_paths: &[PathBuf]) -> Result<(), String> {
    Err("not supported".into())
}

/// Lowers the scheduling priority of the calling thread (Linux: per-thread nice).
pub fn background_thread_priority() {
    unsafe {
        let _ = libc::nice(10);
    }
}

/// Windows Explorer pins only exist on Windows.
pub fn explorer_pinned_items() -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
    Err(crate::i18n::t("Only available on Windows").to_string())
}

/// The Windows copy engine does not exist elsewhere.
pub fn has_shell_transfer() -> bool {
    false
}

pub fn shell_transfer(_srcs: &[PathBuf], _dest: &Path, _is_move: bool) -> Result<(), String> {
    Err(crate::i18n::t("Only available on Windows").to_string())
}

/// No native folder picker here (the path is typed instead).
pub fn has_folder_picker() -> bool {
    false
}

pub fn pick_folder(_title: &str) -> Option<PathBuf> {
    None
}

/// Is `path` on a removable or network file system (USB stick, NFS, SMB...)?
pub fn is_external_location(path: &Path) -> bool {
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    let mut best: Option<(usize, String, String)> = None;
    for line in mounts.lines() {
        let mut it = line.split_whitespace();
        let (Some(_dev), Some(mnt), Some(fs)) = (it.next(), it.next(), it.next()) else { continue };
        let mnt = mnt.replace("\\040", " ");
        if path.starts_with(&mnt) && best.as_ref().is_none_or(|b| mnt.len() > b.0) {
            best = Some((mnt.len(), mnt, fs.to_string()));
        }
    }
    let Some((_, mnt, fs)) = best else { return false };
    let network = matches!(fs.as_str(), "nfs" | "nfs4" | "cifs" | "smb3" | "smbfs" | "fuse.sshfs" | "9p" | "davfs" | "fuse.rclone" | "afs");
    let removable = mnt.starts_with("/media/") || mnt.starts_with("/run/media/") || mnt.starts_with("/mnt/");
    network || removable
}

/// Dragging files to other applications is only implemented on Windows.
pub fn has_native_drag() -> bool {
    false
}

/// Native OLE drag-out is unavailable on non-Windows targets.
pub fn primary_button_down() -> bool {
    false
}

pub fn cursor_distance_from_client(_start: egui::Pos2, _pixels_per_point: f32) -> Option<f32> {
    None
}

pub fn should_start_native_drag() -> bool {
    false
}

pub fn start_native_drag(_paths: &[PathBuf]) -> bool {
    false
}

/// Windows font smoothing settings (enabled, ClearType, contrast): not here.
pub fn font_smoothing() -> Option<(bool, bool, u32)> {
    None
}

/// Replacing the system file manager is only supported on Windows.
pub fn can_be_default_file_manager() -> bool {
    false
}

pub fn default_file_manager_exe() -> Option<PathBuf> {
    None
}

pub fn set_default_file_manager(_exe: &Path) -> Result<(), String> {
    Err(crate::i18n::t("Only available on Windows").to_string())
}

pub fn restore_windows_explorer() -> Result<(), String> {
    Err(crate::i18n::t("Only available on Windows").to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultScope {
    User,
    Machine,
}

pub fn default_file_manager() -> Option<(PathBuf, DefaultScope)> {
    None
}

pub fn set_default_file_manager_in(_exe: &Path, _scope: DefaultScope) -> Result<(), String> {
    Err(crate::i18n::t("Only available on Windows").to_string())
}

pub fn restore_windows_explorer_in(_scope: DefaultScope) -> Result<(), String> {
    Err(crate::i18n::t("Only available on Windows").to_string())
}

pub fn run_elevated(_args: &str) -> Result<(), String> {
    Err(crate::i18n::t("Only available on Windows").to_string())
}

pub fn elevated_entry(_args: &[String]) -> Option<i32> {
    None
}

pub fn forward_to_explorer(_args: &[std::ffi::OsString]) -> bool {
    false
}


pub fn apply_window_effect(
    _effect: crate::settings::WindowEffectSettings,
    _dark: bool,
    _corners: crate::settings::CornerStyle,
    _maximized: bool,
) {}

pub fn custom_titlebar_ready() -> bool { true }

pub fn create_desktop_shortcuts(_paths: &[PathBuf]) -> Result<usize, String> {
    Err("Desktop shortcuts are only available on Windows".into())
}
