#![allow(clippy::missing_safety_doc)]

use crate::model::{DriveInfo, DriveKind, ATTR_HIDDEN, ATTR_OFFLINE, ATTR_READONLY, ATTR_SYSTEM};
use std::cell::RefCell;
use std::fs::Metadata;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::core::{s, BOOL, HSTRING, Interface, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BI_RGB, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    FILE_ATTRIBUTE_NORMAL,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::UI::Shell::{
    DragQueryFileW, IShellItemImageFactory, SHCreateItemFromParsingName, SHGetFileInfoW,
    SHObjectProperties, SHOpenWithDialog, ShellExecuteExW, DROPFILES, HDROP, OAIF_ALLOW_REGISTRATION,
    OAIF_EXEC, OPENASINFO, SEE_MASK_INVOKEIDLIST, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHFILEINFOW,
    SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES, SHOP_FILEPATH, SIIGBF, SIIGBF_BIGGERSIZEOK,
    SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Keep DWM on the live window surface and invalidate any cached iconic
/// preview after an effect/swapchain transition so taskbar thumbnails refresh.
fn configure_live_taskbar_preview(hwnd: HWND, invalidate_cache: bool) {
    use windows::Win32::Graphics::Dwm::{
        DwmInvalidateIconicBitmaps, DwmSetWindowAttribute,
        DWMWA_FORCE_ICONIC_REPRESENTATION, DWMWA_HAS_ICONIC_BITMAP,
    };
    use windows::Win32::Graphics::Gdi::{RedrawWindow, RDW_INVALIDATE};

    unsafe {
        let live_preview = BOOL(0);
        for attribute in [DWMWA_FORCE_ICONIC_REPRESENTATION, DWMWA_HAS_ICONIC_BITMAP] {
            if let Err(error) = DwmSetWindowAttribute(
                hwnd,
                attribute,
                &live_preview as *const _ as *const core::ffi::c_void,
                std::mem::size_of_val(&live_preview) as u32,
            ) {
                crate::startup::log(format!("DWM live taskbar preview setting failed: {error}"));
            }
        }
        if invalidate_cache {
            if let Err(error) = DwmInvalidateIconicBitmaps(hwnd) {
                crate::startup::log(format!(
                    "DWM taskbar preview cache invalidation failed: {error}"
                ));
            }
        }
        if !RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE).as_bool() {
            crate::startup::log("window invalidation failed after changing its taskbar preview");
        }
    }
}

#[cfg(test)]
mod rounded_region_tests {
    use super::{legacy_region_bounds, legacy_window_region_shape, rounded_region_diameter};

    #[test]
    fn scales_corner_region_with_monitor_dpi() {
        assert_eq!(rounded_region_diameter(500, 300, 96), Some(24));
        assert_eq!(rounded_region_diameter(500, 300, 144), Some(36));
    }

    #[test]
    fn clamps_corner_region_to_small_window_size() {
        assert_eq!(rounded_region_diameter(30, 12, 144), Some(12));
        assert_eq!(rounded_region_diameter(1, 12, 96), None);
    }

    #[test]
    fn applies_legacy_region_only_when_rounded_and_windowed() {
        assert!(legacy_window_region_shape(false, false, 500, 300, 96).is_none());
        assert!(legacy_window_region_shape(true, true, 500, 300, 96).is_none());
        assert_eq!(
            legacy_window_region_shape(true, false, 500, 300, 96),
            Some(super::LegacyWindowRegion {
                width: 500,
                height: 300,
                dpi: 96,
                diameter: 24,
            })
        );
    }

    #[test]
    fn region_covers_exclusive_right_and_bottom_edges() {
        assert_eq!(legacy_region_bounds(500, 300), Some((501, 301)));
        assert_eq!(legacy_region_bounds(0, 300), None);
        assert_eq!(legacy_region_bounds(i32::MAX, 300), None);
    }
}

/// Eframe creates this window without decorations and MyExplorer paints its
/// own caption controls. Reassert the borderless style after DWM backdrop,
/// transparency and window-state changes; Windows can restore native caption
/// and system-menu flags, producing a second minimize/maximize/close group.
fn enforce_custom_titlebar(hwnd: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE,
        WS_CAPTION, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
        SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_NOACTIVATE,
    };
    // Keep minimize/system-menu styles so taskbar activation can restore the
    // HWND, but remove the caption so only MyExplorer's client-drawn controls
    // are visible. Force a normal taskbar app button, not a tool window.
    unsafe {
        let current = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let updated = current & !(WS_CAPTION.0 as isize);
        if current != updated {
            let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, updated);
        }
        let exstyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let taskbar_style = (exstyle | WS_EX_APPWINDOW.0 as isize) & !(WS_EX_TOOLWINDOW.0 as isize);
        if exstyle != taskbar_style {
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, taskbar_style);
        }
        // Force a non-client recalculation even when styles are already clear.
        // winit/DWM can cache caption-button geometry across effect and
        // maximize/restore transitions; FRAMECHANGED clears that cache.
        let _ = SetWindowPos(
            hwnd,
            None,
            0, 0, 0, 0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let actual = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let actual_exstyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if actual & (WS_CAPTION.0 as isize) != 0
            || actual_exstyle & WS_EX_APPWINDOW.0 as isize == 0
            || actual_exstyle & WS_EX_TOOLWINDOW.0 as isize != 0
        {
            crate::startup::log("custom titlebar/taskbar style verification failed");
        }
    }
}

#[repr(C)]
struct RtlOsVersionInfoW {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    service_pack: [u16; 128],
}

/// Read the real kernel build number. GetVersionEx and manifest-dependent
/// version APIs can lie to unpackaged desktop processes, so use RtlGetVersion
/// from ntdll and keep a registry fallback for restricted environments.
pub fn windows_build_number() -> u32 {
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| unsafe {
        use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
        let dll = HSTRING::from("ntdll.dll");
        if let Ok(module) = GetModuleHandleW(PCWSTR(dll.as_ptr())) {
            if let Some(proc) = GetProcAddress(module, s!("RtlGetVersion")) {
                type RtlGetVersionFn = unsafe extern "system" fn(*mut RtlOsVersionInfoW) -> i32;
                let get_version: RtlGetVersionFn = std::mem::transmute(proc);
                let mut info = RtlOsVersionInfoW {
                    size: std::mem::size_of::<RtlOsVersionInfoW>() as u32,
                    major: 0,
                    minor: 0,
                    build: 0,
                    platform: 0,
                    service_pack: [0; 128],
                };
                if get_version(&mut info) == 0 && info.build > 0 {
                    return info.build;
                }
            }
        }
        use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
        reg_get_sz(
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            Some("CurrentBuildNumber"),
        )
        .and_then(|value| value.trim().parse::<u32>().ok())
        .unwrap_or(0)
    })
}

/// `CornerStyle::Default` follows native Windows 11 corner availability.
pub fn is_windows_11_or_later() -> bool {
    windows_build_number() >= 22_000
}

pub fn system_locale() -> String {
    unsafe {
        let langid = windows::Win32::Globalization::GetUserDefaultUILanguage();
        match langid & 0x3ff {
            0x0c => return "fr".into(),
            0x09 => return "en".into(),
            _ => {}
        }
        let mut buf = [0u16; 85];
        let n = windows::Win32::Globalization::GetUserDefaultLocaleName(&mut buf);
        if n > 1 {
            return String::from_utf16_lossy(&buf[..(n - 1) as usize]);
        }
    }
    "en".into()
}

pub fn attributes(_name: &str, md: &Metadata) -> u32 {
    let a = md.file_attributes();
    let mut r = 0;
    if a & 0x2 != 0 {
        r |= ATTR_HIDDEN;
    }
    if a & 0x4 != 0 {
        r |= ATTR_SYSTEM;
    }
    if a & 0x1 != 0 {
        r |= ATTR_READONLY;
    }
    // FILE_ATTRIBUTE_OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS
    if a & (0x1000 | 0x4_0000 | 0x40_0000) != 0 {
        r |= ATTR_OFFLINE;
    }
    if a & 0x800 != 0 {
        r |= crate::model::ATTR_COMPRESSED;
    }
    if a & 0x4000 != 0 {
        r |= crate::model::ATTR_ENCRYPTED;
    }
    r
}

pub fn native_type_name(ext: &str) -> Option<String> {
    if ext.is_empty() {
        return None;
    }
    unsafe {
        let name = HSTRING::from(format!("file.{ext}"));
        let mut info = SHFILEINFOW::default();
        let ok = SHGetFileInfoW(
            &name,
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
        );
        if ok == 0 {
            return None;
        }
        let len = info.szTypeName.iter().position(|&c| c == 0).unwrap_or(0);
        if len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&info.szTypeName[..len]))
    }
}

fn shell_execute(path: &Path, verb: Option<&str>, params: Option<&str>) -> Result<(), String> {
    unsafe {
        let file = wide(path.as_os_str());
        let verb_w = verb.map(|v| wide(std::ffi::OsStr::new(v)));
        let params_w = params.map(|v| wide(std::ffi::OsStr::new(v)));
        let dir = path.parent().map(|p| wide(p.as_os_str()));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC
                | if verb == Some("properties") {
                    SEE_MASK_INVOKEIDLIST
                } else {
                    0
                },
            lpVerb: verb_w.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: params_w
                .as_ref()
                .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
            lpDirectory: dir.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        ShellExecuteExW(&mut info).map_err(|e| e.message().to_string())
    }
}

pub fn open_path(path: &Path) -> Result<(), String> {
    shell_execute(path, None, None)
}

fn winrar_executable() -> Option<PathBuf> {
    static WINRAR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(path) = WINRAR.get() {
        if path.is_file() {
            return Some(path.clone());
        }
    }

    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    // App Paths is the canonical Windows executable-registration location.
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for key in [
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\WinRAR.exe",
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths\WinRAR.exe",
            r"SOFTWARE\WinRAR",
            r"SOFTWARE\WOW6432Node\WinRAR",
        ] {
            for value_name in [None, Some("exe")] {
                if let Some(value) = reg_get_sz(root, key, value_name) {
                    let candidate = PathBuf::from(value.trim().trim_matches('"'));
                    if candidate.is_file() {
                        let _ = WINRAR.set(candidate.clone());
                        return Some(candidate);
                    }
                }
            }
        }
    }

    // Standard per-machine and per-user installation locations.
    for variable in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(base) = std::env::var_os(variable) {
            let candidate = PathBuf::from(base).join("WinRAR").join("WinRAR.exe");
            if candidate.is_file() {
                let _ = WINRAR.set(candidate.clone());
                return Some(candidate);
            }
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let candidate = PathBuf::from(local).join("Programs").join("WinRAR").join("WinRAR.exe");
        if candidate.is_file() {
            let _ = WINRAR.set(candidate.clone());
            return Some(candidate);
        }
    }

    // Portable or custom installations can still be found through PATH.
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path) {
            let candidate = directory.join("WinRAR.exe");
            if candidate.is_file() {
                let _ = WINRAR.set(candidate.clone());
                return Some(candidate);
            }
        }
    }
    None
}

/// Open an archive in the installed WinRAR GUI without changing file
/// associations or requiring WinRAR to become the system-wide default.
pub fn open_with_winrar(path: &Path) -> Result<(), String> {
    let executable = winrar_executable().ok_or_else(|| {
        "WinRAR was not found. Install WinRAR or disable 'Open archive files with WinRAR' in Options > View.".to_string()
    })?;
    std::process::Command::new(&executable)
        .arg(path)
        .current_dir(path.parent().unwrap_or_else(|| Path::new(".")))
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not start WinRAR ({}): {error}", executable.display()))
}

pub fn open_with(path: &Path) -> Result<(), String> {
    unsafe {
        let file = HSTRING::from(path.as_os_str());
        let info = OPENASINFO {
            pcszFile: PCWSTR(file.as_ptr()),
            pcszClass: PCWSTR::null(),
            oaifInFlags: OAIF_EXEC | OAIF_ALLOW_REGISTRATION,
        };
        let raw = MAIN_HWND.load(Ordering::Relaxed);
        let owner = (raw != 0).then_some(HWND(raw as *mut core::ffi::c_void));
        match SHOpenWithDialog(owner, &info) {
            Ok(()) => Ok(()),
            // ERROR_CANCELLED, E_ABORT and RPC_E_CALL_CANCELED are ordinary
            // user-dismissal paths, not application errors to show in a modal.
            Err(error) if matches!(error.code().0 as u32, 0x8007_04C7 | 0x8000_4004 | 0x8001_0002) => Ok(()),
            Err(error) => Err(error.message().to_string()),
        }
    }
}

pub fn run_as_admin(path: &Path) -> Result<(), String> {
    shell_execute(path, Some("runas"), None)
}

/// Shows the native Windows property sheet. Returns true if handled.
pub fn show_properties(path: &Path) -> bool {
    unsafe {
        let p = HSTRING::from(path.as_os_str());
        SHObjectProperties(None::<HWND>, SHOP_FILEPATH, &p, PCWSTR::null()).as_bool()
    }
}

pub fn has_native_properties() -> bool {
    true
}

pub fn open_terminal(dir: &Path) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    if std::process::Command::new("wt.exe")
        .arg("-d")
        .arg(dir)
        .spawn()
        .is_err()
    {
        let _ = std::process::Command::new("cmd.exe")
            .current_dir(dir)
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn();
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

// ---------------------------------------------------------------------------
// Clipboard (CF_HDROP + "Preferred DropEffect"), interoperable with Explorer.

static FILE_PASTE_CHORD_HELD: AtomicBool = AtomicBool::new(false);

/// Detect a Ctrl+V edge from Win32 when the window is foreground. Eframe's
/// event stream remains the primary path; this covers Windows/egui backends
/// that translate the chord to a system Paste event or omit the keydown.
pub fn native_file_paste_shortcut_pressed(has_file_clipboard: bool) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let raw = MAIN_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        FILE_PASTE_CHORD_HELD.store(false, Ordering::Relaxed);
        return false;
    }
    let hwnd = HWND(raw as *mut core::ffi::c_void);
    let foreground = unsafe { GetForegroundWindow() == hwnd };
    let down = if foreground {
        unsafe {
            let ctrl = GetAsyncKeyState(0x11) < 0
                || GetAsyncKeyState(0xA2) < 0
                || GetAsyncKeyState(0xA3) < 0;
            let alt = GetAsyncKeyState(0x12) < 0;
            let shift = GetAsyncKeyState(0x10) < 0;
            let v = GetAsyncKeyState(0x56) < 0;
            ctrl && v && !alt && !shift
        }
    } else {
        false
    };
    let was_down = FILE_PASTE_CHORD_HELD.swap(down, Ordering::Relaxed);
    has_file_clipboard && down && !was_down
}

fn open_clipboard_retry() -> bool {
    // OpenClipboard(NULL) is valid for reads, but it is not valid for our
    // EmptyClipboard + SetClipboardData write sequence: Windows assigns a NULL
    // clipboard owner and SetClipboardData then fails. Always associate writes
    // and reads with MyExplorer's actual top-level HWND.
    let raw = MAIN_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        crate::startup::log("clipboard open refused: MyExplorer HWND is not initialized");
        return false;
    }
    let owner = HWND(raw as *mut core::ffi::c_void);
    // Windows Explorer and other clipboard providers can hold the clipboard
    // briefly while publishing delayed-rendered CF_HDROP data. A 100 ms window
    // was too short for some real-world Shell clipboard hand-offs.
    for _ in 0..30 {
        if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    crate::startup::log("clipboard open failed after 30 retries (600 ms)");
    false
}

pub fn set_clipboard_files(paths: &[PathBuf], cut: bool) -> bool {
    unsafe {
        if !open_clipboard_retry() {
            return false;
        }
        if paths.is_empty() {
            let ok = EmptyClipboard().is_ok();
            let _ = CloseClipboard();
            return ok;
        }
        let result = (|| -> windows::core::Result<()> {
            EmptyClipboard()?;
            let mut list: Vec<u16> = Vec::new();
            for p in paths {
                list.extend(p.as_os_str().encode_wide());
                list.push(0);
            }
            list.push(0);
            let header = std::mem::size_of::<DROPFILES>();
            let total = header + list.len() * 2;
            let h: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, total)?;
            let ptr = GlobalLock(h) as *mut u8;
            if ptr.is_null() {
                return Err(windows::core::Error::from_win32());
            }
            let df = DROPFILES {
                pFiles: header as u32,
                pt: POINT { x: 0, y: 0 },
                fNC: false.into(),
                fWide: true.into(),
            };
            std::ptr::write_unaligned(ptr as *mut DROPFILES, df);
            std::ptr::copy_nonoverlapping(
                list.as_ptr() as *const u8,
                ptr.add(header),
                list.len() * 2,
            );
            let _ = GlobalUnlock(h);
            SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(h.0)))?;

            let fmt = RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect"));
            let h2: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, 4)?;
            let p2 = GlobalLock(h2) as *mut u32;
            if !p2.is_null() {
                // DROPEFFECT_MOVE = 2, DROPEFFECT_COPY|LINK = 5 (what Explorer uses)
                *p2 = if cut { 2 } else { 5 };
                let _ = GlobalUnlock(h2);
                SetClipboardData(fmt, Some(HANDLE(h2.0)))?;
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        match result {
            Ok(()) => {
                crate::startup::log(format!("CF_HDROP clipboard write succeeded: {} path(s), cut={cut}", paths.len()));
                true
            }
            Err(error) => {
                crate::startup::log(format!("CF_HDROP clipboard write failed: {error}"));
                false
            }
        }
    }
}

pub fn clipboard_has_files() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() }
}

/// Stable sequence number for detecting external clipboard replacements.
pub fn clipboard_sequence_number() -> Option<u32> {
    let sequence = unsafe { GetClipboardSequenceNumber() };
    (sequence != 0).then_some(sequence)
}

pub fn get_clipboard_files() -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        if !clipboard_has_files() {
            crate::startup::log("CF_HDROP read skipped: clipboard format is not available");
            return None;
        }
        if !open_clipboard_retry() {
            crate::startup::log("CF_HDROP read failed: could not open the Windows clipboard");
            return None;
        }
        let result = (|| {
            let h = match GetClipboardData(CF_HDROP.0 as u32) {
                Ok(handle) => handle,
                Err(error) => {
                    crate::startup::log(format!("CF_HDROP GetClipboardData failed: {error}"));
                    return None;
                }
            };
            let hdrop = HDROP(h.0);
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
            if count == 0 {
                crate::startup::log("CF_HDROP contains zero file paths");
                return None;
            }
            let mut files = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let n = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                files.push(PathBuf::from(std::ffi::OsString::from_wide(&buf[..n])));
            }
            let fmt = RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect"));
            let mut cut = false;
            if let Ok(h2) = GetClipboardData(fmt) {
                let g = HGLOBAL(h2.0);
                let p = GlobalLock(g) as *const u32;
                if !p.is_null() {
                    cut = (*p & 2) != 0 && (*p & 1) == 0;
                    let _ = GlobalUnlock(g);
                }
            }
            Some((files, cut))
        })();
        let _ = CloseClipboard();
        if let Some((paths, cut)) = &result {
            crate::startup::log(format!("CF_HDROP read succeeded: {} path(s), cut={cut}", paths.len()));
        } else {
            crate::startup::log("CF_HDROP read returned no usable filesystem paths");
        }
        result
    }
}

// ---------------------------------------------------------------------------
// Shell thumbnails / icons (same source as Explorer: the Windows thumbnail cache)

thread_local! {
    static COM_INIT: RefCell<ComThreadState> = const {
        RefCell::new(ComThreadState { attempted: false, initialized: false })
    };
}

struct ComThreadState {
    attempted: bool,
    initialized: bool,
}

impl Drop for ComThreadState {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

pub fn init_com_for_thread() {
    COM_INIT.with(|c| {
        let mut state = c.borrow_mut();
        if !state.attempted {
            state.attempted = true;
            let result =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            if result.is_ok() {
                state.initialized = true;
            } else {
                crate::startup::log(format!(
                    "COM apartment initialization failed: {}",
                    result.message()
                ));
            }
        }
    });
}

pub struct ShellImage {
    pub w: u32,
    pub h: u32,
    /// RGBA, straight alpha.
    pub rgba: Vec<u8>,
}

pub fn supports_shell_images() -> bool {
    true
}

/// Gets the thumbnail (or icon when `icon_only`) of a file from the Windows shell.
pub fn shell_image(path: &Path, size: u32, icon_only: bool) -> Option<ShellImage> {
    init_com_for_thread();
    unsafe {
        let p = HSTRING::from(path.as_os_str());
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&p, None).ok()?;
        let flags = if icon_only {
            // The icon at exactly this size (Windows picks the image designed
            // for it, like Explorer); no "bigger size OK" that would hand back
            // a 256 px image to be shrunk (blurry) or a small one padded.
            SIIGBF_ICONONLY
        } else {
            SIIGBF(SIIGBF_RESIZETOFIT.0 | SIIGBF_BIGGERSIZEOK.0)
        };
        let hbmp = factory
            .GetImage(
                windows::Win32::Foundation::SIZE {
                    cx: size as i32,
                    cy: size as i32,
                },
                flags,
            )
            .ok()?;
        let img = hbitmap_to_rgba(hbmp);
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
        img
    }
}

unsafe fn hbitmap_to_rgba(hbmp: HBITMAP) -> Option<ShellImage> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(
            HGDIOBJ(hbmp.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut core::ffi::c_void),
        ) == 0
        {
            return None;
        }
        let w = bm.bmWidth;
        let h = bm.bmHeight.abs();
        if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
            return None;
        }
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let hdc = CreateCompatibleDC(None);
        let lines = GetDIBits(
            hdc,
            hbmp,
            0,
            h as u32,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(hdc);
        if lines == 0 {
            return None;
        }
        let has_alpha = buf.chunks_exact(4).any(|px| px[3] != 0);
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2); // BGRA -> RGBA
            if !has_alpha {
                px[3] = 255;
            } else {
                let a = px[3] as u32;
                if a > 0 && a < 255 {
                    // premultiplied -> straight
                    px[0] = ((px[0] as u32 * 255 + a / 2) / a).min(255) as u8;
                    px[1] = ((px[1] as u32 * 255 + a / 2) / a).min(255) as u8;
                    px[2] = ((px[2] as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        Some(ShellImage {
            w: w as u32,
            h: h as u32,
            rgba: buf,
        })
    }
}

// ---------------------------------------------------------------------------
// Drives

pub fn list_drives() -> Vec<DriveInfo> {
    let mut out = Vec::new();
    unsafe {
        // Avoid "There is no disk in the drive" system popups.
        let _ = windows::Win32::System::Diagnostics::Debug::SetErrorMode(
            windows::Win32::System::Diagnostics::Debug::SEM_FAILCRITICALERRORS,
        );
        let mask = GetLogicalDrives();
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = (b'A' + i as u8) as char;
            let root = format!("{letter}:\\");
            let root_h = HSTRING::from(root.as_str());
            let kind = match GetDriveTypeW(&root_h) {
                2 => DriveKind::Removable,
                3 => DriveKind::Fixed,
                4 => DriveKind::Network,
                5 => DriveKind::CdRom,
                6 => DriveKind::Ram,
                _ => DriveKind::Unknown,
            };
            let mut label = [0u16; 261];
            let mut fsname = [0u16; 261];
            let mut label_s = String::new();
            let mut fs_s = String::new();
            if GetVolumeInformationW(
                &root_h,
                Some(&mut label),
                None,
                None,
                None,
                Some(&mut fsname),
            )
            .is_ok()
            {
                let l = label.iter().position(|&c| c == 0).unwrap_or(0);
                label_s = String::from_utf16_lossy(&label[..l]);
                let f = fsname.iter().position(|&c| c == 0).unwrap_or(0);
                fs_s = String::from_utf16_lossy(&fsname[..f]);
            }
            let mut free = 0u64;
            let mut total = 0u64;
            let _ = GetDiskFreeSpaceExW(&root_h, Some(&mut free), Some(&mut total), None);
            out.push(DriveInfo {
                path: PathBuf::from(root),
                label: label_s,
                fs: fs_s,
                total,
                free,
                kind,
            });
        }
    }
    out
}

/// Enumerate non-filesystem children of This PC, including MTP phones.
pub fn list_portable_devices() -> Vec<crate::model::PortableDeviceInfo> {
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, FOLDERID_ComputerFolder, IEnumShellItems, IShellItem,
        KF_FLAG_DEFAULT, SHGetKnownFolderItem, SIGDN_DESKTOPABSOLUTEPARSING,
        SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY,
    };

    init_com_for_thread();
    unsafe {
        let computer: IShellItem = match SHGetKnownFolderItem(
            &FOLDERID_ComputerFolder,
            KF_FLAG_DEFAULT,
            None,
        ) {
            Ok(item) => item,
            Err(error) => {
                crate::startup::log(format!("could not enumerate This PC shell items: {error}"));
                return Vec::new();
            }
        };
        let items: IEnumShellItems = match computer.BindToHandler(None, &BHID_EnumItems) {
            Ok(items) => items,
            Err(error) => {
                crate::startup::log(format!("could not enumerate This PC devices: {error}"));
                return Vec::new();
            }
        };
        let mut devices = Vec::new();
        loop {
            let mut item: [Option<IShellItem>; 1] = [None];
            let mut fetched = 0;
            if items.Next(&mut item, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = item[0].take() else { continue };
            if let Ok(filesystem_path) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                windows::Win32::System::Com::CoTaskMemFree(Some(
                    filesystem_path.0 as *const core::ffi::c_void,
                ));
                continue;
            }
            let Ok(display_name) = item.GetDisplayName(SIGDN_NORMALDISPLAY) else {
                continue;
            };
            let name = display_name.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(
                display_name.0 as *const core::ffi::c_void,
            ));
            let Ok(parsing_name_ptr) = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) else {
                continue;
            };
            let parsing_name = parsing_name_ptr.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(
                parsing_name_ptr.0 as *const core::ffi::c_void,
            ));
            if !name.is_empty() && !parsing_name.is_empty() {
                devices.push(crate::model::PortableDeviceInfo { name, parsing_name });
            }
        }
        devices
    }
}

pub fn open_portable_device(device: &crate::model::PortableDeviceInfo) -> Result<(), String> {
    std::process::Command::new("explorer.exe")
        .arg(&device.parsing_name)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not open {} in Windows Explorer: {error}", device.name))
}

/// Read the user's AppsUseLightTheme preference before the first eframe
/// viewport exists. egui's system_theme() may be unavailable during App::new,
/// which otherwise paints a light default theme and flips on the first frame.
pub fn system_dark_theme() -> Option<bool> {
    static THEME: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *THEME.get_or_init(|| unsafe {
        use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
        let mut value: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            windows::core::w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        );
        if status.is_ok() {
            Some(value == 0)
        } else {
            None
        }
    })
}

/// Windows accent color (DWM), if available.
pub fn accent_color() -> Option<[u8; 3]> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    unsafe {
        let mut val: u32 = 0;
        let mut size: u32 = 4;
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            windows::core::w!("Software\\Microsoft\\Windows\\DWM"),
            windows::core::w!("AccentColor"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        );
        if r.is_ok() {
            Some([
                (val & 0xff) as u8,
                ((val >> 8) & 0xff) as u8,
                ((val >> 16) & 0xff) as u8,
            ])
        } else {
            None
        }
    }
}

/// Font files to try for the UI (first existing wins), then fallbacks.
pub fn ui_font_candidates(choice: crate::settings::FontFamilyChoice) -> Vec<PathBuf> {
    use crate::settings::FontFamilyChoice as Font;
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let fonts = PathBuf::from(windir).join("Fonts");
    let names: &[&str] = match choice {
        Font::System => &["segoeui.ttf", "SegUIVar.ttf"],
        Font::SegoeUiVariable => &["SegUIVar.ttf", "segoeui.ttf"],
        Font::Arial => &["arial.ttf", "segoeui.ttf"],
        Font::Tahoma => &["tahoma.ttf", "segoeui.ttf"],
        Font::Consolas => &["consola.ttf", "segoeui.ttf"],
    };
    names.iter().map(|name| fonts.join(name)).collect()
}

pub fn fallback_font_candidates() -> Vec<(PathBuf, u32)> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let fonts = PathBuf::from(windir).join("Fonts");
    // Symbols, CJK and Indic scripts (emoji are covered by egui's built-in font).
    vec![
        (fonts.join("seguisym.ttf"), 0),
        (fonts.join("msyh.ttc"), 0),
        (fonts.join("malgun.ttf"), 0),
        (fonts.join("Nirmala.ttc"), 0),
    ]
}

pub fn semibold_font_candidates(choice: crate::settings::FontFamilyChoice) -> Vec<PathBuf> {
    use crate::settings::FontFamilyChoice as Font;
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let fonts = PathBuf::from(windir).join("Fonts");
    let names: &[&str] = match choice {
        Font::System | Font::SegoeUiVariable => &["seguisb.ttf", "segoeuib.ttf"],
        Font::Arial => &["arialbd.ttf", "seguisb.ttf"],
        Font::Tahoma => &["tahomabd.ttf", "seguisb.ttf"],
        Font::Consolas => &["consolab.ttf", "seguisb.ttf"],
    };
    names.iter().map(|name| fonts.join(name)).collect()
}

// ---------------------------------------------------------------------------
// Native shell context menu ("Show more options")

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static ROUNDED_WINDOW_REQUESTED: AtomicBool = AtomicBool::new(false);

const WINDOW_CORNER_RADIUS_DIP: i32 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LegacyWindowRegion {
    width: i32,
    height: i32,
    dpi: u32,
    diameter: i32,
}

static LEGACY_WINDOW_REGION: std::sync::Mutex<Option<LegacyWindowRegion>> =
    std::sync::Mutex::new(None);

fn rounded_region_diameter(width: i32, height: i32, dpi: u32) -> Option<i32> {
    let max_radius = width.min(height) / 2;
    if max_radius < 1 {
        return None;
    }
    let radius = ((WINDOW_CORNER_RADIUS_DIP * dpi.max(96) as i32 + 48) / 96)
        .clamp(1, max_radius);
    Some(radius * 2)
}

fn legacy_region_bounds(width: i32, height: i32) -> Option<(i32, i32)> {
    if width <= 0 || height <= 0 {
        return None;
    }
    Some((width.checked_add(1)?, height.checked_add(1)?))
}

fn legacy_window_region_shape(
    rounded: bool,
    maximized: bool,
    width: i32,
    height: i32,
    dpi: u32,
) -> Option<LegacyWindowRegion> {
    if !rounded || maximized {
        return None;
    }
    let diameter = rounded_region_diameter(width, height, dpi)?;
    Some(LegacyWindowRegion {
        width,
        height,
        dpi,
        diameter,
    })
}

fn dpi_for_window(hwnd: HWND) -> u32 {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    type GetDpiForWindowFn = unsafe extern "system" fn(HWND) -> u32;
    unsafe {
        let user32 = HSTRING::from("user32.dll");
        GetModuleHandleW(PCWSTR(user32.as_ptr()))
            .ok()
            .and_then(|module| GetProcAddress(module, s!("GetDpiForWindow")))
            .map(|proc| std::mem::transmute::<_, GetDpiForWindowFn>(proc)(hwnd))
            .filter(|dpi| *dpi > 0)
            .unwrap_or(96)
    }
}

/// Windows 10 has no DWM corner preference. Use a DPI-scaled HWND region only
/// for an explicitly rounded, restored window; Windows 11 keeps native DWM
/// corners and maximized windows retain their full rectangular work area.
fn update_legacy_window_region(hwnd: HWND) {
    use windows::Win32::Graphics::Gdi::{
        CreateRoundRectRgn, DeleteObject, HGDIOBJ, SetWindowRgn,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsZoomed};

    if windows_build_number() >= 22_000 {
        return;
    }

    let desired = if ROUNDED_WINDOW_REQUESTED.load(Ordering::Relaxed)
        && !unsafe { IsZoomed(hwnd).as_bool() }
    {
        let mut bounds = windows::Win32::Foundation::RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut bounds) }.is_err() {
            crate::startup::log("failed to read window bounds for rounded HWND region");
            return;
        }
        let width = bounds.right - bounds.left;
        let height = bounds.bottom - bounds.top;
        let dpi = dpi_for_window(hwnd);
        legacy_window_region_shape(true, false, width, height, dpi)
    } else {
        None
    };

    let mut current = LEGACY_WINDOW_REGION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *current == desired {
        return;
    }

    // Set this before SetWindowRgn: Windows synchronously sends
    // WM_WINDOWPOSCHANGED, which re-enters this function.
    let previous = *current;
    *current = desired;
    drop(current);

    let applied = match desired {
        Some(shape) => {
            if let Some((right, bottom)) = legacy_region_bounds(shape.width, shape.height) {
                let region = unsafe {
                    CreateRoundRectRgn(0, 0, right, bottom, shape.diameter, shape.diameter)
                };
                if region.0.is_null() {
                    crate::startup::log("CreateRoundRectRgn failed");
                    false
                } else if unsafe { SetWindowRgn(hwnd, Some(region), true) } != 0 {
                    // SetWindowRgn owns the region after success.
                    true
                } else {
                    unsafe {
                        let _ = DeleteObject(HGDIOBJ(region.0));
                    }
                    crate::startup::log("SetWindowRgn failed to apply rounded HWND region");
                    false
                }
            } else {
                crate::startup::log("rounded HWND region dimensions are out of range");
                false
            }
        }
        None if previous.is_some() => {
            if unsafe { SetWindowRgn(hwnd, None, true) } != 0 {
                true
            } else {
                crate::startup::log("failed to clear rounded HWND region");
                false
            }
        }
        None => true,
    };

    if !applied {
        *LEGACY_WINDOW_REGION
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = previous;
    }
}

/// Correct the native maximize rectangle for a borderless window. Removing
/// WS_CAPTION also removes the default non-client work-area adjustment, so
/// Windows otherwise maximizes to rcMonitor and covers the taskbar.
unsafe extern "system" fn main_window_work_area_subclass(
    hwnd: HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _subclass_id: usize,
    _reference_data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        MINMAXINFO, WM_DPICHANGED, WM_GETMINMAXINFO, WM_SIZE, WM_WINDOWPOSCHANGED,
    };
    use windows::Win32::UI::Shell::DefSubclassProc;

    // Let the original window procedure initialize its tracking values first,
    // then override only the maximized rectangle. Editing before forwarding
    // would allow the previous procedure to replace our work-area dimensions.
    let result = DefSubclassProc(hwnd, message, wparam, lparam);
    if message == WM_GETMINMAXINFO && lparam.0 != 0 {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let work = info.rcWork;
            let full = info.rcMonitor;
            let max_info = &mut *(lparam.0 as *mut MINMAXINFO);
            max_info.ptMaxPosition = POINT {
                x: work.left - full.left,
                y: work.top - full.top,
            };
            max_info.ptMaxSize = POINT {
                x: work.right - work.left,
                y: work.bottom - work.top,
            };
            // This message is fully handled; preserve every other subclass
            // message through DefSubclassProc above.
            return windows::Win32::Foundation::LRESULT(0);
        }
    }
    if message == WM_SIZE || message == WM_DPICHANGED || message == WM_WINDOWPOSCHANGED {
        update_legacy_window_region(hwnd);
    }

    result
}

fn install_main_window_work_area_subclass(hwnd: HWND) {
    use windows::Win32::UI::Shell::SetWindowSubclass;
    const SUBCLASS_ID: usize = 0x4D45_5850; // "MEXP"
    let installed = unsafe { SetWindowSubclass(hwnd, Some(main_window_work_area_subclass), SUBCLASS_ID, 0).as_bool() };
    if installed {
        crate::startup::log("borderless maximize work-area subclass installed");
    } else {
        crate::startup::log("borderless maximize work-area subclass installation failed");
    }
}

fn apply_maximized_work_area(hwnd: HWND) {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, IsZoomed, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER,
    };
    unsafe {
        if !IsZoomed(hwnd).as_bool() {
            return;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let work = info.rcWork;
        // WM_GETMINMAXINFO normally puts the HWND directly at rcWork. Avoid a
        // redundant SetWindowPos in that case: it can interrupt DWM's native
        // maximize animation and cause a one-frame resize/repaint.
        let mut current = windows::Win32::Foundation::RECT::default();
        if GetWindowRect(hwnd, &mut current).is_ok()
            && current.left == work.left
            && current.top == work.top
            && current.right == work.right
            && current.bottom == work.bottom
        {
            return;
        }
        let _ = SetWindowPos(
            hwnd,
            None,
            work.left,
            work.top,
            work.right - work.left,
            work.bottom - work.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Repair only the native frame geometry after maximize/restore transitions.
/// The expensive DWM backdrop setup remains cached until the appearance itself
/// changes. WM_GETMINMAXINFO still owns the taskbar-safe maximized rectangle.
pub fn sync_window_state(maximized: bool) {
    let raw = MAIN_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    let hwnd = HWND(raw as *mut core::ffi::c_void);
    if !custom_titlebar_ready() {
        enforce_custom_titlebar(hwnd);
    }
    if maximized {
        apply_maximized_work_area(hwnd);
    }
    update_legacy_window_region(hwnd);
}

pub fn set_main_window(hwnd: isize) {
    MAIN_HWND.store(hwnd, Ordering::Relaxed);
    // Borderless window: ask DWM for Windows 11 rounded corners and the
    // native drop shadow (errors are ignored on older Windows versions).
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    let h = HWND(hwnd as *mut core::ffi::c_void);
    enforce_custom_titlebar(h);
    install_main_window_work_area_subclass(h);
    unsafe {
        configure_live_taskbar_preview(h, false);
        // Native corner preferences are supported on Windows 11 and later.
        if windows_build_number() >= 22_000 {
            let pref = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                h,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &pref as *const _ as *const core::ffi::c_void,
                std::mem::size_of_val(&pref) as u32,
            );
        }
    }
}

/// True when the current MyExplorer HWND has no native caption/system-menu controls.
pub fn custom_titlebar_ready() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, GWL_STYLE, WS_CAPTION, WS_SYSMENU, WS_MINIMIZEBOX, WS_MAXIMIZEBOX,
    };
    let raw = MAIN_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        return false;
    }
    let hwnd = HWND(raw as *mut core::ffi::c_void);
    let forbidden = (
        WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0
    ) as isize;
    unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) & forbidden == 0 }
}

/// Apply flutter_acrylic v0.0.1's AccentPolicy effects to MyExplorer's HWND.
/// The plugin's five effect indices map directly to ACCENT_STATE; Colors is a
/// MyExplorer custom-tint variant of Solid.
pub fn apply_window_effect(
    effect: crate::settings::WindowEffectSettings,
    dark: bool,
    corners: crate::settings::CornerStyle,
    maximized: bool,
) {
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWINDOWATTRIBUTE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_DEFAULT, DWMWCP_DONOTROUND, DWMWCP_ROUND,
    };
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    let raw = MAIN_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    let hwnd = HWND(raw as *mut core::ffi::c_void);
    let build = windows_build_number();
    let mode = effect.mode;
    ROUNDED_WINDOW_REQUESTED.store(
        corners == crate::settings::CornerStyle::Rounded,
        Ordering::Relaxed,
    );
    crate::startup::log(format!(
        "flutter_acrylic v0.0.1 effect apply: HWND=0x{raw:X}, mode={mode:?}, dark={dark}, build={build}, maximized={maximized}"
    ));

    // flutter_acrylic encodes GradientColor as AABBGGRR, not ARGB.
    let solid = effect.solid_color;
    let neutral_tint = crate::settings::flutter_acrylic_tint(dark);
    let color = match mode {
        crate::settings::WindowEffectMode::Disabled => [0, 0, 0, 0],
        crate::settings::WindowEffectMode::Colors => solid,
        // The donor plugin passes the theme tint for every native effect.
        // In particular Solid is ACCENT_ENABLE_GRADIENT (state 1), not the
        // custom-color picker; Transparent also retains its configured tint.
        crate::settings::WindowEffectMode::Solid
        | crate::settings::WindowEffectMode::Transparent
        | crate::settings::WindowEffectMode::Aero
        | crate::settings::WindowEffectMode::Acrylic => neutral_tint,
    };
    let gradient_color = ((color[3] as u32) << 24)
        | ((color[2] as u32) << 16)
        | ((color[1] as u32) << 8)
        | color[0] as u32;

    #[repr(C)]
    struct AccentPolicy {
        accent_state: i32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: i32,
    }
    #[repr(C)]
    struct WindowCompositionAttributeData {
        attribute: i32,
        data: *mut core::ffi::c_void,
        size: usize,
    }
    type SetWindowCompositionAttributeFn = unsafe extern "system" fn(HWND, *mut WindowCompositionAttributeData) -> BOOL;

    unsafe {
        let user32_name = HSTRING::from("user32.dll");
        let set_composition = GetModuleHandleW(PCWSTR(user32_name.as_ptr()))
            .ok()
            .and_then(|module| GetProcAddress(module, s!("SetWindowCompositionAttribute")));
        let set_composition: Option<SetWindowCompositionAttributeFn> =
            set_composition.map(|proc| std::mem::transmute(proc));

        // Clear any DWM system backdrop installed by prior builds; v0.0.1
        // applies effects exclusively through SetWindowCompositionAttribute.
        const DWMWA_SYSTEMBACKDROP_TYPE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(38);
        let no_backdrop: i32 = 1;
        if let Err(error) = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &no_backdrop as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&no_backdrop) as u32,
        ) {
            crate::startup::log(format!("DWM backdrop reset failed: {error}"));
        }

        let mut policy = AccentPolicy {
            accent_state: mode.accent_policy_state(build),
            accent_flags: 2,
            gradient_color,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttributeData {
            attribute: 19, // WCA_ACCENT_POLICY
            data: &mut policy as *mut _ as *mut core::ffi::c_void,
            size: std::mem::size_of::<AccentPolicy>(),
        };
        if let Some(set_attr) = set_composition {
            let accepted = set_attr(hwnd, &mut data).as_bool();
            crate::startup::log(format!(
                "flutter_acrylic v0.0.1 AccentPolicy result: mode={mode:?}, state={}, accepted={accepted}, build={build}",
                policy.accent_state
            ));
        } else {
            crate::startup::log("flutter_acrylic AccentPolicy unavailable: SetWindowCompositionAttribute export not found");
        }

        // Keep Win11 corner preference independent from the selected effect.
        let pref = match corners {
            crate::settings::CornerStyle::Default => DWMWCP_DEFAULT,
            crate::settings::CornerStyle::Rounded => DWMWCP_ROUND,
            crate::settings::CornerStyle::Square => DWMWCP_DONOTROUND,
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&pref) as u32,
        );
    }
    // Reassert MyExplorer's custom client-drawn titlebar after every effect
    // pass; the Flutter plugin's HWND-level composition does not own caption UI.
    enforce_custom_titlebar(hwnd);
    if maximized {
        // Correct a maximized viewport that was created before the subclass
        // was attached, and reassert the current monitor's taskbar-safe bounds.
        apply_maximized_work_area(hwnd);
    }
    // Apply the shape after the frame recalculation above. Setting it earlier
    // lets the non-client frame refresh restore square edges over the region.
    update_legacy_window_region(hwnd);
    configure_live_taskbar_preview(hwnd, true);
}

pub fn create_desktop_shortcuts(paths: &[PathBuf]) -> Result<usize, String> {
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    if paths.is_empty() {
        return Ok(0);
    }
    let desktop = dirs::desktop_dir()
        .ok_or_else(|| crate::i18n::t("Could not locate the Desktop folder").to_string())?;
    if !desktop.is_dir() {
        return Err(format!("Desktop folder does not exist: {}", desktop.display()));
    }
    init_com_for_thread();
    unsafe {
        let mut created = 0;
        for target in paths {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|error| {
                    format!(
                        "Could not create shortcut for {}: {error}",
                        target.display()
                    )
                })?;
            let target_wide = wide(target.as_os_str());
            link.SetPath(PCWSTR(target_wide.as_ptr()))
                .map_err(|error| {
                    format!(
                        "Could not set shortcut target {}: {error}",
                        target.display()
                    )
                })?;
            if let Some(parent) = target.parent() {
                let parent_wide = wide(parent.as_os_str());
                link.SetWorkingDirectory(PCWSTR(parent_wide.as_ptr()))
                    .map_err(|error| {
                        format!(
                            "Could not set shortcut folder {}: {error}",
                            target.display()
                        )
                    })?;
            }
            let persist: IPersistFile = link.cast().map_err(|error| {
                format!("Could not save shortcut for {}: {error}", target.display())
            })?;

            let base = target.file_name().unwrap_or(std::ffi::OsStr::new("Shortcut"));
            let mut filename = base.to_os_string();
            filename.push(".lnk");
            let mut output = desktop.join(&filename);
            let mut suffix = 2u32;
            while output.exists() {
                filename = base.to_os_string();
                filename.push(format!(" ({suffix}).lnk"));
                output = desktop.join(&filename);
                suffix += 1;
            }
            let output_wide = wide(output.as_os_str());
            persist
                .Save(PCWSTR(output_wide.as_ptr()), true)
                .map_err(|error| format!("Could not save shortcut {}: {error}", output.display()))?;
            created += 1;
        }
        Ok(created)
    }
}

pub fn has_native_context_menu() -> bool {
    MAIN_HWND.load(Ordering::Relaxed) != 0
}

/// Shows the classic Windows shell context menu (with third-party entries such
/// as 7-Zip, "Send to", ...) for `paths` at the mouse position, and runs the
/// chosen command.
pub fn show_native_context_menu(paths: &[PathBuf]) -> Result<(), String> {
    use windows::core::PCSTR;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        IContextMenu, IShellItemArray, SHCreateShellItemArrayFromIDLists, SHParseDisplayName,
        BHID_SFUIObject, CMF_EXPLORE, CMF_NORMAL, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX,
        CMIC_MASK_PTINVOKE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, GetCursorPos, TrackPopupMenuEx, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    };
    const CMIC_MASK_UNICODE: u32 = 0x4000;
    let hwnd = HWND(MAIN_HWND.load(Ordering::Relaxed) as *mut core::ffi::c_void);
    unsafe {
        init_com_for_thread();
        let mut pidls: Vec<*mut ITEMIDLIST> = Vec::new();
        for p in paths {
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            let name = HSTRING::from(p.as_os_str());
            if SHParseDisplayName(&name, None, &mut pidl, 0, None).is_ok() && !pidl.is_null() {
                pidls.push(pidl);
            }
        }
        let result = (|| -> windows::core::Result<()> {
            if pidls.is_empty() {
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_FAIL,
                ));
            }
            let list: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| *p as *const ITEMIDLIST).collect();
            let array: IShellItemArray = SHCreateShellItemArrayFromIDLists(&list)?;
            let cm: IContextMenu = array.BindToHandler(None, &BHID_SFUIObject)?;
            let menu = CreatePopupMenu()?;
            cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL | CMF_EXPLORE)
                .ok()?;
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let cmd = TrackPopupMenuEx(
                menu,
                (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                pt.x,
                pt.y,
                hwnd,
                None,
            )
            .0;
            if cmd > 0 {
                let id = (cmd - 1) as usize;
                let info = CMINVOKECOMMANDINFOEX {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                    fMask: CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE,
                    hwnd,
                    lpVerb: PCSTR(id as *const u8),
                    lpVerbW: PCWSTR(id as *const u16),
                    nShow: SW_SHOWNORMAL.0,
                    ptInvoke: pt,
                    ..Default::default()
                };
                cm.InvokeCommand(&info as *const CMINVOKECOMMANDINFOEX as *const CMINVOKECOMMANDINFO)?;
            }
            let _ = DestroyMenu(menu);
            Ok(())
        })();
        for p in pidls {
            windows::Win32::System::Com::CoTaskMemFree(Some(p as *const core::ffi::c_void));
        }
        result.map_err(|e| e.message().to_string())
    }
}

/// Lowers CPU and I/O priority of the calling thread (background indexing).
pub fn background_thread_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
    };
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
}

// ---------------------------------------------------------------------------
// Import from Windows Explorer

/// Items pinned in Windows Explorer's Quick access / Home: (folders, files).
/// Uses the shell namespace Explorer itself displays and the
/// `System.Home.IsPinned` property (Windows 11) to tell pinned items from
/// frequent ones. If that property is unknown (older Windows 10 builds), every
/// Quick access folder is returned.
pub fn explorer_pinned_items() -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
    use windows::core::Interface;
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
    use windows::Win32::UI::Shell::{
        IEnumShellItems, IShellItem, IShellItem2, BHID_EnumItems, SIGDN_FILESYSPATH,
    };
    init_com_for_thread();
    unsafe {
        let home: IShellItem = SHCreateItemFromParsingName(
            windows::core::w!("shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}"),
            None,
        )
        .map_err(|e| e.message().to_string())?;
        let items: IEnumShellItems = home
            .BindToHandler(None, &BHID_EnumItems)
            .map_err(|e| e.message().to_string())?;
        let mut key = PROPERTYKEY::default();
        let has_pin_key =
            PSGetPropertyKeyFromName(windows::core::w!("System.Home.IsPinned"), &mut key).is_ok();
        let (mut folders, mut files) = (Vec::new(), Vec::new());
        loop {
            let mut batch: [Option<IShellItem>; 1] = [None];
            let mut fetched = 0u32;
            if items.Next(&mut batch, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = batch[0].take() else {
                break;
            };
            let Ok(pw) = item.GetDisplayName(SIGDN_FILESYSPATH) else {
                continue;
            };
            let path = PathBuf::from(pw.to_string().unwrap_or_default());
            windows::Win32::System::Com::CoTaskMemFree(Some(pw.0 as *const core::ffi::c_void));
            if path.as_os_str().is_empty() {
                continue;
            }
            let pinned = if has_pin_key {
                item.cast::<IShellItem2>()
                    .ok()
                    .and_then(|i2| i2.GetBool(&key).ok())
                    .map(|b| b.as_bool())
                    .unwrap_or(false)
            } else {
                path.is_dir()
            };
            if !pinned {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else if path.is_file() {
                files.push(path);
            }
        }
        Ok((folders, files))
    }
}

// ---------------------------------------------------------------------------
// Windows copy engine (IFileOperation: same dialogs/progress as Explorer)

pub fn has_shell_transfer() -> bool {
    true
}

pub fn shell_transfer(srcs: &[PathBuf], dest: &Path, is_move: bool) -> Result<(), String> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
    use windows::Win32::UI::Shell::{
        FileOperation, IFileOperation, IFileOperationProgressSink, IShellItem, FILEOPERATION_FLAGS,
        FOFX_ADDUNDORECORD, FOF_ALLOWUNDO, FOF_NOCONFIRMMKDIR,
    };
    init_com_for_thread();
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)
            .map_err(|e| e.message().to_string())?;
        op.SetOperationFlags(FILEOPERATION_FLAGS(
            FOF_ALLOWUNDO.0 | FOF_NOCONFIRMMKDIR.0 | FOFX_ADDUNDORECORD.0,
        ))
        .map_err(|e| e.message().to_string())?;
        let hwnd = MAIN_HWND.load(Ordering::Relaxed);
        if hwnd != 0 {
            let _ = op.SetOwnerWindow(HWND(hwnd as *mut core::ffi::c_void));
        }
        let dst: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(dest.as_os_str()), None)
            .map_err(|e| e.message().to_string())?;
        for s in srcs {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(s.as_os_str()), None)
                .map_err(|e| format!("{}: {}", s.display(), e.message()))?;
            let r = if is_move {
                op.MoveItem(&item, &dst, PCWSTR::null(), None::<&IFileOperationProgressSink>)
            } else {
                op.CopyItem(&item, &dst, PCWSTR::null(), None::<&IFileOperationProgressSink>)
            };
            r.map_err(|e| e.message().to_string())?;
        }
        op.PerformOperations().map_err(|e| e.message().to_string())?;
        if op.GetAnyOperationsAborted()
            .map(|b| b.as_bool())
            .unwrap_or(false)
        {
            return Err(crate::i18n::t("The operation was cancelled.").to_string());
        }
        Ok(())
    }
}

pub fn has_folder_picker() -> bool {
    true
}

/// Native "select folder" dialog (IFileOpenDialog with FOS_PICKFOLDERS).
pub fn pick_folder(title: &str) -> Option<PathBuf> {
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };
    unsafe {
        init_com_for_thread();
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dlg.GetOptions().ok()?;
        dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        let _ = dlg.SetTitle(&HSTRING::from(title));
        let hwnd = MAIN_HWND.load(Ordering::Relaxed);
        let owner = (hwnd != 0).then_some(HWND(hwnd as *mut core::ffi::c_void));
        dlg.Show(owner).ok()?; // cancelled -> Err
        let item = dlg.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(name.0 as *const core::ffi::c_void));
        path
    }
}

/// Is `path` on a removable drive, a USB / SD / FireWire disk (often seen as
/// "fixed"), or a network location (mapped drive or UNC path)?
pub fn is_external_location(path: &Path) -> bool {
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, BusType1394, BusTypeSd, BusTypeUsb, FILE_FLAGS_AND_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::Win32::System::Ioctl::{
        PropertyStandardQuery, StorageDeviceProperty, IOCTL_STORAGE_QUERY_PROPERTY,
        STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY,
    };
    let s = path.to_string_lossy();
    if s.starts_with(r"\\?\UNC\")
        || (s.starts_with(r"\\") && !s.starts_with(r"\\?\") && !s.starts_with(r"\\.\"))
    {
        return true; // \\server\share
    }
    let s = s.trim_start_matches(r"\\?\");
    let b = s.as_bytes();
    if b.len() < 2 || b[1] != b':' {
        return false;
    }
    let letter = b[0] as char;
    unsafe {
        let root = HSTRING::from(format!("{letter}:\\"));
        // DRIVE_REMOVABLE = 2, DRIVE_REMOTE = 4, DRIVE_CDROM = 5
        if matches!(GetDriveTypeW(&root), 2 | 4 | 5) {
            return true;
        }
        // External hard disks report "fixed": ask the storage bus type.
        let dev = HSTRING::from(format!(r"\\.\{letter}:"));
        let Ok(h) = CreateFileW(
            &dev,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        ) else {
            return false;
        };
        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceProperty,
            QueryType: PropertyStandardQuery,
            ..Default::default()
        };
        let mut desc = STORAGE_DEVICE_DESCRIPTOR::default();
        let mut got = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&query as *const _ as *const core::ffi::c_void),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(&mut desc as *mut _ as *mut core::ffi::c_void),
            std::mem::size_of::<STORAGE_DEVICE_DESCRIPTOR>() as u32,
            Some(&mut got),
            None,
        )
        .is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(h);
        ok && (desc.BusType == BusTypeUsb
            || desc.BusType == BusTypeSd
            || desc.BusType == BusType1394
            || desc.RemovableMedia)
    }
}

/// Keeps the UI thread in an OLE-enabled STA for native shell drag-and-drop.
pub struct OleStaGuard {
    initialized: bool,
}

impl Drop for OleStaGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { windows::Win32::System::Ole::OleUninitialize() };
        }
    }
}

pub fn initialize_ole_sta() -> OleStaGuard {
    match unsafe { windows::Win32::System::Ole::OleInitialize(None) } {
        Ok(()) => OleStaGuard { initialized: true },
        Err(error) => {
            crate::startup::log(format!("OLE STA initialization failed: {error}"));
            OleStaGuard { initialized: false }
        }
    }
}

pub fn has_native_drag() -> bool {
    true
}

/// Returns true only while the user is dragging with the primary button down
/// and the global cursor has crossed the top-level MyExplorer window bounds.
/// This avoids relying on egui pointer coordinates after WM_MOUSELEAVE.
pub fn primary_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    unsafe { GetAsyncKeyState(0x01) < 0 }
}

/// Distance from a stored egui client-space position to the current global
/// mouse cursor. Unlike egui's latest pointer event, this remains current after
/// WM_MOUSELEAVE while the user is still holding the left button.
pub fn cursor_distance_from_client(start: egui::Pos2, pixels_per_point: f32) -> Option<f32> {
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let raw_hwnd = MAIN_HWND.load(Ordering::Relaxed);
    if raw_hwnd == 0 {
        return None;
    }
    let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
    unsafe {
        let mut origin = POINT { x: 0, y: 0 };
        let mut cursor = POINT::default();
        if !ClientToScreen(hwnd, &mut origin).as_bool() || GetCursorPos(&mut cursor).is_err() {
            return None;
        }
        let scale = pixels_per_point.max(0.1);
        let current = egui::pos2(
            (cursor.x - origin.x) as f32 / scale,
            (cursor.y - origin.y) as f32 / scale,
        );
        Some(current.distance(start))
    }
}

pub fn should_start_native_drag() -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};

    let raw_hwnd = MAIN_HWND.load(Ordering::Relaxed);
    if raw_hwnd == 0 {
        return false;
    }
    let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
    unsafe {
        let mut point = POINT::default();
        let mut bounds = RECT::default();
        if GetCursorPos(&mut point).is_err() || GetWindowRect(hwnd, &mut bounds).is_err() {
            return false;
        }
        let left_button_down = GetAsyncKeyState(0x01) < 0;
        let outside = point.x < bounds.left
            || point.x >= bounds.right
            || point.y < bounds.top
            || point.y >= bounds.bottom;
        left_button_down && outside
    }
}

/// Hands a drag that left the window over to Windows (OLE drag and drop,
/// like Explorer): browsers (Google Drive...), mail clients, other Explorer
/// windows accept the files. Blocks until the drop; returns true if the
/// target accepted it.
pub fn start_native_drag(paths: &[PathBuf]) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CoTaskMemFree, IDataObject};
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        BHID_DataObject, SHCreateShellItemArrayFromIDLists, SHDoDragDrop, SHParseDisplayName,
    };

    if paths.is_empty() { return false; }
    let raw = MAIN_HWND.load(Ordering::Relaxed);
    if raw == 0 { return false; }
    let owner = HWND(raw as *mut core::ffi::c_void);

    unsafe {
        if OleInitialize(None).is_err() { return false; }
        struct OleGuard;
        impl Drop for OleGuard {
            fn drop(&mut self) { unsafe { OleUninitialize() }; }
        }
        let _ole_guard = OleGuard;

        // Resolve filesystem paths to PIDLs and ask the Shell to build its own
        // canonical IDataObject through BHID_DataObject. This is the same
        // transfer path used by Windows Shell item arrays and avoids a custom
        // hand-written IDropSource vtable or a partial CF_HDROP-only object.
        let mut pidls: Vec<*const ITEMIDLIST> = Vec::with_capacity(paths.len());
        let mut allocated: Vec<*mut ITEMIDLIST> = Vec::with_capacity(paths.len());
        for path in paths {
            let wide = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<_>>();
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_ok() && !pidl.is_null() {
                pidls.push(pidl as *const ITEMIDLIST);
                allocated.push(pidl);
            }
        }
        if pidls.len() != paths.len() {
            crate::startup::log(format!("Shell drag could resolve only {} of {} source paths", pidls.len(), paths.len()));
            for pidl in allocated {
                CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
            }
            return false;
        }
        if pidls.is_empty() { return false; }
        let array_result = SHCreateShellItemArrayFromIDLists(&pidls);
        for pidl in allocated {
            CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
        }
        let array = match array_result {
            Ok(array) => array,
            Err(error) => {
                crate::startup::log(format!("Shell drag item-array creation failed: {error}"));
                return false;
            }
        };
        let data: IDataObject = match array.BindToHandler(None, &BHID_DataObject) {
            Ok(data) => data,
            Err(error) => {
                crate::startup::log(format!("Shell drag IDataObject binding failed: {error}"));
                return false;
            }
        };

        // Release egui's mouse capture before handing the pointer to OLE. The
        // Shell supplies the standard file drag image and hand/copy/move
        // feedback, and uses the current modifier keys to choose the effect.
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
        let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        match SHDoDragDrop(Some(owner), &data, None, allowed) {
            Ok(effect) => {
                let accepted = effect.0 & allowed.0 != 0;
                crate::startup::log(format!(
                    "Shell drag finished: effect=0x{:X}, accepted={}, items={}",
                    effect.0, accepted, paths.len()
                ));
                accepted
            }
            Err(error) => {
                crate::startup::log(format!("Shell SHDoDragDrop failed: {error}"));
                false
            }
        }
    }
}

/// Windows font smoothing settings: (enabled, ClearType, ClearType contrast
/// 1000..2200, default 1400).
pub fn font_smoothing() -> Option<(bool, bool, u32)> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETFONTSMOOTHING, SPI_GETFONTSMOOTHINGCONTRAST,
        SPI_GETFONTSMOOTHINGTYPE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    unsafe {
        let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        let mut enabled: i32 = 1;
        SystemParametersInfoW(
            SPI_GETFONTSMOOTHING,
            0,
            Some(&mut enabled as *mut _ as *mut core::ffi::c_void),
            none,
        )
        .ok()?;
        let mut kind: u32 = 2;
        let _ = SystemParametersInfoW(
            SPI_GETFONTSMOOTHINGTYPE,
            0,
            Some(&mut kind as *mut _ as *mut core::ffi::c_void),
            none,
        );
        let mut contrast: u32 = 1400;
        let _ = SystemParametersInfoW(
            SPI_GETFONTSMOOTHINGCONTRAST,
            0,
            Some(&mut contrast as *mut _ as *mut core::ffi::c_void),
            none,
        );
        // FE_FONTSMOOTHINGCLEARTYPE = 2
        Some((enabled != 0, kind == 2, contrast))
    }
}

// ---------------------------------------------------------------------------
// Default file manager
//
// Per user (HKCU, no administrator rights) or for every user (HKLM, run
// elevated through UAC). Folders, drives, "This PC" (desktop icon + Win+E)
// and the generic Folder "open" verb (used by "Show in folder" in Chrome and
// other apps) go to this app. Every value we change is backed up first (under
// <root>\Software\FileExplorerNext\DefaultBackup) and restored exactly.

use windows::Win32::System::Registry::HKEY;

const DFM_VERB: &str = "FileExplorerNext";
/// "This PC" taskbar / Win+E shell CLSID.
const THIS_PC_WIN_E_CLSID: &str = r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";
/// "This PC" desktop icon CLSID.
const THIS_PC_DESKTOP_CLSID: &str = r"Software\Classes\CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
const BACKUP_KEY: &str = r"Software\FileExplorerNext\DefaultBackup";
/// Backup marker: the value did not exist before.
const ABSENT: &str = "\u{1}absent";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultScope {
    /// Current user only (HKCU).
    User,
    /// Every user of the PC (HKLM, needs administrator rights).
    Machine,
}

fn root_of(scope: DefaultScope) -> HKEY {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    match scope {
        DefaultScope::User => HKEY_CURRENT_USER,
        DefaultScope::Machine => HKEY_LOCAL_MACHINE,
    }
}

fn win_err(code: windows::Win32::Foundation::WIN32_ERROR) -> String {
    windows::core::Error::from(code.to_hresult()).message().to_string()
}

pub fn is_elevated() -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut core::ffi::c_void),
            size,
            &mut size,
        )
        .is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

fn reg_set_sz(root: HKEY, subkey: &str, name: Option<&str>, value: &str) -> Result<(), String> {
    use windows::Win32::System::Registry::{RegSetKeyValueW, REG_SZ};
    let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let sub = HSTRING::from(subkey);
    let name_h = name.map(HSTRING::from);
    let name_p = name_h
        .as_ref()
        .map(|h| PCWSTR(h.as_ptr()))
        .unwrap_or(PCWSTR::null());
    unsafe {
        let r = RegSetKeyValueW(
            root,
            &sub,
            name_p,
            REG_SZ.0,
            Some(data.as_ptr() as *const core::ffi::c_void),
            (data.len() * 2) as u32,
        );
        if r.is_ok() {
            Ok(())
        } else {
            Err(format!("{subkey}: {}", win_err(r)))
        }
    }
}

fn reg_get_sz(root: HKEY, subkey: &str, name: Option<&str>) -> Option<String> {
    use windows::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};
    let sub = HSTRING::from(subkey);
    let name_h = name.map(HSTRING::from);
    let name_p = name_h
        .as_ref()
        .map(|h| PCWSTR(h.as_ptr()))
        .unwrap_or(PCWSTR::null());
    unsafe {
        let mut buf = vec![0u16; 2048];
        let mut size = (buf.len() * 2) as u32;
        let r = RegGetValueW(
            root,
            &sub,
            name_p,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut size),
        );
        if !r.is_ok() {
            return None;
        }
        let n = (size as usize / 2).saturating_sub(1);
        Some(String::from_utf16_lossy(&buf[..n.min(buf.len())]))
    }
}

fn reg_delete_value(root: HKEY, subkey: &str, name: Option<&str>) -> Result<(), String> {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
    use windows::Win32::System::Registry::RegDeleteKeyValueW;
    let name_h = name.map(HSTRING::from);
    let name_p = name_h
        .as_ref()
        .map(|h| PCWSTR(h.as_ptr()))
        .unwrap_or(PCWSTR::null());
    unsafe {
        let r = RegDeleteKeyValueW(root, &HSTRING::from(subkey), name_p);
        if r.is_ok() || r == ERROR_FILE_NOT_FOUND || r == ERROR_PATH_NOT_FOUND {
            Ok(())
        } else {
            Err(format!("{subkey}: {}", win_err(r)))
        }
    }
}

fn reg_delete_tree(root: HKEY, subkey: &str) -> Result<(), String> {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
    use windows::Win32::System::Registry::RegDeleteTreeW;
    unsafe {
        let r = RegDeleteTreeW(root, &HSTRING::from(subkey));
        if r.is_ok() || r == ERROR_FILE_NOT_FOUND || r == ERROR_PATH_NOT_FOUND {
            Ok(())
        } else {
            Err(format!("{subkey}: {}", win_err(r)))
        }
    }
}

/// Reads a string value with its type (REG_SZ or REG_EXPAND_SZ, unexpanded).
fn reg_get_typed(root: HKEY, subkey: &str, name: Option<&str>) -> Option<(u32, String)> {
    use windows::Win32::System::Registry::{
        RegGetValueW, REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    };
    let sub = HSTRING::from(subkey);
    let name_h = name.map(HSTRING::from);
    let name_p = name_h
        .as_ref()
        .map(|h| PCWSTR(h.as_ptr()))
        .unwrap_or(PCWSTR::null());
    unsafe {
        let mut buf = vec![0u16; 2048];
        let mut size = (buf.len() * 2) as u32;
        let mut ty = REG_VALUE_TYPE(0);
        let r = RegGetValueW(
            root,
            &sub,
            name_p,
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            Some(&mut ty),
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut size),
        );
        if !r.is_ok() {
            return None;
        }
        let n = (size as usize / 2).saturating_sub(1);
        Some((ty.0, String::from_utf16_lossy(&buf[..n.min(buf.len())])))
    }
}

fn reg_set_typed(
    root: HKEY,
    subkey: &str,
    name: Option<&str>,
    ty: u32,
    value: &str,
) -> Result<(), String> {
    use windows::Win32::System::Registry::RegSetKeyValueW;
    let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let name_h = name.map(HSTRING::from);
    let name_p = name_h
        .as_ref()
        .map(|h| PCWSTR(h.as_ptr()))
        .unwrap_or(PCWSTR::null());
    unsafe {
        let r = RegSetKeyValueW(
            root,
            &HSTRING::from(subkey),
            name_p,
            ty,
            Some(data.as_ptr() as *const core::ffi::c_void),
            (data.len() * 2) as u32,
        );
        if r.is_ok() {
            Ok(())
        } else {
            Err(format!("{subkey}: {}", win_err(r)))
        }
    }
}

/// Sets a value after saving its previous content and type (once) for the
/// restore. Backup format: "<type>\u{2}<value>" or ABSENT.
fn set_with_backup(root: HKEY, subkey: &str, name: Option<&str>, value: &str) -> Result<(), String> {
    let id = format!("{subkey}|{}", name.unwrap_or(""));
    if reg_get_sz(root, BACKUP_KEY, Some(&id)).is_none() {
        let prev = match reg_get_typed(root, subkey, name) {
            Some((ty, v)) => format!("{ty}\u{2}{v}"),
            None => ABSENT.to_string(),
        };
        reg_set_sz(root, BACKUP_KEY, Some(&id), &prev)?;
    }
    reg_set_sz(root, subkey, name, value)
}

fn delete_with_backup(root: HKEY, subkey: &str, name: Option<&str>) -> Result<(), String> {
    let id = format!("{subkey}|{}", name.unwrap_or(""));
    if reg_get_sz(root, BACKUP_KEY, Some(&id)).is_none() {
        let prev = match reg_get_typed(root, subkey, name) {
            Some((ty, v)) => format!("{ty}\u{2}{v}"),
            None => ABSENT.to_string(),
        };
        reg_set_sz(root, BACKUP_KEY, Some(&id), &prev)?;
    }
    reg_delete_value(root, subkey, name)
}

fn notify_assoc_changed() {
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

pub fn can_be_default_file_manager() -> bool {
    true
}

fn registered_exe(root: HKEY) -> Option<PathBuf> {
    if reg_get_sz(root, r"Software\Classes\Directory\shell", None).as_deref() != Some(DFM_VERB) {
        return None;
    }
    let cmd = reg_get_sz(
        root,
        &format!(r"Software\Classes\Directory\shell\{DFM_VERB}\command"),
        None,
    )?;
    let exe = cmd.trim().strip_prefix('"')?.split('"').next()?.to_string();
    Some(PathBuf::from(exe))
}

/// Where this app is registered as the default file manager (user first).
pub fn default_file_manager() -> Option<(PathBuf, DefaultScope)> {
    // Machine-wide registration takes precedence in the UI so switching the
    // default off invokes the elevated restore and also restores the user hive.
    registered_exe(root_of(DefaultScope::Machine))
        .map(|e| (e, DefaultScope::Machine))
        .or_else(|| registered_exe(root_of(DefaultScope::User)).map(|e| (e, DefaultScope::User)))
}

pub fn default_file_manager_exe() -> Option<PathBuf> {
    default_file_manager().map(|(e, _)| e)
}

fn apply_this_pc_keys(root: HKEY, launch_this_pc: &str, best_effort: bool) -> Result<(), String> {
    let desktop_shell = format!(r"{THIS_PC_DESKTOP_CLSID}\shell");
    let desktop_open_verb = format!(r"{desktop_shell}\open");
    let desktop_new_verb = format!(r"{desktop_shell}\opennewwindow");
    let desktop_cmd = format!(r"{desktop_open_verb}\command");
    let desktop_new_cmd = format!(r"{desktop_new_verb}\command");

    let win_e_shell = format!(r"{THIS_PC_WIN_E_CLSID}\shell");
    let win_e_open_verb = format!(r"{win_e_shell}\open");
    let win_e_new_verb = format!(r"{win_e_shell}\opennewwindow");
    let win_e_open_cmd = format!(r"{win_e_open_verb}\command");
    let win_e_new_cmd = format!(r"{win_e_new_verb}\command");

    // Register an explicit default verb as well as both open forms. Some
    // Windows builds enter the This PC namespace through `open`, others use
    // `opennewwindow` (the Win+E activation CLSID). Back up every touched
    // value so Restore Windows Explorer can put the exact previous state back.
    let entries: [(&str, Option<&str>, &str); 14] = [
        (&desktop_shell, None, "open"),
        (&desktop_open_verb, None, "Open in MyExplorer"),
        (&desktop_cmd, None, launch_this_pc),
        (&desktop_cmd, Some("DelegateExecute"), ""),
        (&desktop_new_verb, None, "Open in new MyExplorer window"),
        (&desktop_new_cmd, None, launch_this_pc),
        (&desktop_new_cmd, Some("DelegateExecute"), ""),
        (&win_e_shell, None, "opennewwindow"),
        (&win_e_open_verb, None, "Open in MyExplorer"),
        (&win_e_open_cmd, None, launch_this_pc),
        (&win_e_open_cmd, Some("DelegateExecute"), ""),
        (&win_e_new_verb, None, "Open in new MyExplorer window"),
        (&win_e_new_cmd, None, launch_this_pc),
        (&win_e_new_cmd, Some("DelegateExecute"), ""),
    ];
    for (subkey, name, value) in entries {
        let result = set_with_backup(root, subkey, name, value);
        if !best_effort {
            result?;
        }
    }
    Ok(())
}

/// Registers `exe` as the file manager in `scope` (Machine needs elevation:
/// see [`run_elevated`]).
pub fn set_default_file_manager_in(exe: &Path, scope: DefaultScope) -> Result<(), String> {
    if scope == DefaultScope::Machine && !is_elevated() {
        return Err(
            "Administrator rights are required to set the default file manager for every user."
                .into(),
        );
    }
    let root = root_of(scope);
    let exe = exe.to_string_lossy();
    let open = format!("\"{exe}\" \"%1\"");
    let launch_this_pc = format!("\"{exe}\" --this-pc");
    for class in ["Directory", "Drive"] {
        let base = format!(r"Software\Classes\{class}\shell");
        reg_set_sz(root, &format!(r"{base}\{DFM_VERB}"), None, "Open in MyExplorer")?;
        reg_set_sz(
            root,
            &format!(r"{base}\{DFM_VERB}"),
            Some("Icon"),
            &format!("\"{exe}\",0"),
        )?;
        reg_set_sz(root, &format!(r"{base}\{DFM_VERB}\command"), None, &open)?;
        // Default verb of the class: double-click / "open" uses ours.
        set_with_backup(root, &base, None, DFM_VERB)?;
    }
    // Generic folders: "Show in folder" (Chrome, Edge, Teams...). Virtual
    // folders (Control Panel...) are handed back to Explorer by the app.
    let folder = r"Software\Classes\Folder\shell\open\command";
    set_with_backup(root, folder, None, &open)?;
    set_with_backup(root, folder, Some("DelegateExecute"), "")?;
    let folder_explore = r"Software\Classes\Folder\shell\explore\command";
    set_with_backup(root, folder_explore, None, &open)?;
    set_with_backup(root, folder_explore, Some("DelegateExecute"), "")?;

    // "This PC" desktop icon ({20D04FE0-3AEA-1069-A2D8-08002B30309D}) + Win+E ({52205fd8-5dfb-447d-801a-d0b52f2e83e1}).
    // In HKLM, built-in CLSID keys may be locked by TrustedInstaller; apply to
    // HKLM best-effort and also apply THIS_PC_DESKTOP_CLSID to HKCU so the
    // current user's desktop "This PC" shortcut opens MyExplorer reliably.
    match scope {
        DefaultScope::User => {
            apply_this_pc_keys(root, &launch_this_pc, false)?;
        }
        DefaultScope::Machine => {
            let _ = apply_this_pc_keys(root, &launch_this_pc, true);
            let hkcu = root_of(DefaultScope::User);
            // Also install the current user's This PC overrides.  HKLM
            // namespace CLSID keys are protected on some Windows builds.
            apply_this_pc_keys(hkcu, &launch_this_pc, false)?;
        }
    }
    notify_assoc_changed();
    Ok(())
}

/// Puts back every value changed in `scope` and removes our verbs.
pub fn restore_windows_explorer_in(scope: DefaultScope) -> Result<(), String> {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY as Hk, KEY_READ,
    };
    if scope == DefaultScope::Machine && !is_elevated() {
        return Err(
            "Administrator rights are required to restore Windows Explorer for every user.".into(),
        );
    }
    let root = root_of(scope);
    let mut errors = Vec::new();
    // Restore the backed-up values.
    let mut entries: Vec<(String, String)> = Vec::new();
    unsafe {
        let mut key = Hk::default();
        if RegOpenKeyExW(root, &HSTRING::from(BACKUP_KEY), None, KEY_READ, &mut key).is_ok() {
            let mut i = 0u32;
            loop {
                let mut name = vec![0u16; 1024];
                let mut name_len = name.len() as u32;
                let r = RegEnumValueW(
                    key,
                    i,
                    Some(windows::core::PWSTR(name.as_mut_ptr())),
                    &mut name_len,
                    None,
                    None,
                    None,
                    None,
                );
                if !r.is_ok() {
                    break;
                }
                let n = String::from_utf16_lossy(&name[..name_len as usize]);
                if let Some(v) = reg_get_sz(root, BACKUP_KEY, Some(&n)) {
                    entries.push((n, v));
                }
                i += 1;
            }
            let _ = RegCloseKey(key);
        }
    }
    for (id, prev) in entries {
        let (subkey, name) = id.rsplit_once('|').unwrap_or((&id, ""));
        let name = (!name.is_empty()).then_some(name);
        let r = if prev == ABSENT {
            reg_delete_value(root, subkey, name)
        } else if let Some((ty, v)) = prev
            .split_once('\u{2}')
            .and_then(|(t, v)| t.parse::<u32>().ok().map(|t| (t, v)))
        {
            reg_set_typed(root, subkey, name, ty, v)
        } else {
            reg_set_sz(root, subkey, name, &prev)
        };
        if let Err(e) = r {
            if !(scope == DefaultScope::Machine && subkey.starts_with(r"Software\Classes\CLSID\")) {
                errors.push(e);
            }
        }
    }
    // Remove our own keys.
    for class in ["Directory", "Drive"] {
        // Older versions set the default verb without a backup.
        let base = format!(r"Software\Classes\{class}\shell");
        if reg_get_sz(root, &base, None).as_deref() == Some(DFM_VERB) {
            let _ = reg_delete_value(root, &base, None);
        }
        if let Err(e) = reg_delete_tree(root, &format!(r"{base}\{DFM_VERB}")) {
            errors.push(e);
        }
    }
    // Keep Folder and This-PC command keys intact: the values above were
    // restored individually from the backup. Deleting these keys wholesale
    // here would silently erase a pre-existing third-party handler.
    let _ = reg_delete_tree(root, BACKUP_KEY);
    notify_assoc_changed();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

/// Per-user registration (no elevation).
pub fn set_default_file_manager(exe: &Path) -> Result<(), String> {
    set_default_file_manager_in(exe, DefaultScope::User)
}

/// Restores Explorer wherever this app is registered (machine-wide needs elevation).
pub fn restore_windows_explorer() -> Result<(), String> {
    restore_windows_explorer_in(DefaultScope::User)
}

fn elevated_log_path() -> PathBuf {
    std::env::temp_dir().join("myexplorer_elevated.log")
}

/// Runs this exe elevated (UAC prompt) with `args` and waits for it.
pub fn run_elevated(args: &str) -> Result<(), String> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    let flag = args.trim();
    if is_elevated() {
        let argv = vec![String::new(), flag.to_string()];
        if let Some(code) = elevated_entry(&argv) {
            if code == 0 {
                return Ok(());
            }
            let detail = std::fs::read_to_string(elevated_log_path()).unwrap_or_default();
            return Err(if detail.trim().is_empty() {
                format!("Failed with exit code {code}")
            } else {
                detail.trim().to_string()
            });
        }
    }
    let log_path = elevated_log_path();
    let _ = std::fs::remove_file(&log_path);

    let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(args);
    let verb = HSTRING::from("runas");
    let hwnd = MAIN_HWND.load(Ordering::Relaxed);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        hwnd: HWND(hwnd as *mut core::ffi::c_void),
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                return Err("UAC elevation prompt was cancelled.".into());
            }
            return Err(format!("Elevation failed: {}", e.message()));
        }
        if info.hProcess.is_invalid() {
            return Ok(());
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 0u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        if code == 0 {
            Ok(())
        } else {
            let detail = std::fs::read_to_string(&log_path).unwrap_or_default();
            Err(if detail.trim().is_empty() {
                format!("Elevated helper failed with exit code {code}")
            } else {
                detail.trim().to_string()
            })
        }
    }
}

/// Command-line entry points used by the elevated instance.
pub fn elevated_entry(args: &[String]) -> Option<i32> {
    let scope = match args.get(1).map(String::as_str) {
        Some("--myexplorer-default-machine") | Some("--fen-default-machine") => {
            (true, DefaultScope::Machine)
        }
        Some("--myexplorer-restore-machine") | Some("--fen-restore-machine") => {
            (false, DefaultScope::Machine)
        }
        _ => return None,
    };
    let res = match scope {
        (true, sc) => std::env::current_exe()
            .map_err(|e| format!("current_exe failed: {e}"))
            .and_then(|exe| set_default_file_manager_in(&exe, sc)),
        (false, sc) => restore_windows_explorer_in(sc),
    };
    match res {
        Ok(()) => Some(0),
        Err(msg) => {
            let _ = std::fs::write(elevated_log_path(), &msg);
            eprintln!("elevated_entry error: {msg}");
            Some(1)
        }
    }
}

/// Hands virtual folders (Control Panel, "::{CLSID}", "shell:...") back to
/// Explorer, since the generic Folder verb may send them here.
pub fn forward_to_explorer(args: &[std::ffi::OsString]) -> bool {
    let Some(first) = args.get(1) else {
        return false;
    };
    let s = first.to_string_lossy();
    if !(s.starts_with("::") || s.to_ascii_lowercase().starts_with("shell:")) {
        return false;
    }
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    std::process::Command::new(format!(r"{windir}\explorer.exe"))
        .args(&args[1..])
        .spawn()
        .is_ok()
}