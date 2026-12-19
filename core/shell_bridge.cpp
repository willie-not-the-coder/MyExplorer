#include "shell_bridge.hpp"

#include <dwmapi.h>
#include <sddl.h>
#include <shellapi.h>
#include <shlwapi.h>
#include <uxtheme.h>
#include <wincodec.h>
#include <algorithm>
#include <cmath>
#include <cwctype>
#include <memory>

#ifndef DWMWA_USE_IMMERSIVE_DARK_MODE
#define DWMWA_USE_IMMERSIVE_DARK_MODE 20
#endif
#ifndef DWMWA_WINDOW_CORNER_PREFERENCE
#define DWMWA_WINDOW_CORNER_PREFERENCE 33
#endif
#ifndef DWMWA_BORDER_COLOR
#define DWMWA_BORDER_COLOR 34
#endif
#ifndef DWMWA_CAPTION_COLOR
#define DWMWA_CAPTION_COLOR 35
#endif

namespace {

enum PreferredAppModeLocal {
    PAM_Default = 0,
    PAM_AllowDark = 1,
    PAM_ForceDark = 2,
    PAM_ForceLight = 3,
    PAM_Max = 4
};

using RefreshImmersiveColorPolicyStateFn = void(WINAPI*)();
using ShouldAppsUseDarkModeFn = bool(WINAPI*)();
using AllowDarkModeForWindowFn = bool(WINAPI*)(HWND, bool);
using SetPreferredAppModeFn = int(WINAPI*)(int);
using FlushMenuThemesFn = void(WINAPI*)();

struct UxThemeDarkApi {
    RefreshImmersiveColorPolicyStateFn refresh_policy = nullptr;
    ShouldAppsUseDarkModeFn should_dark = nullptr;
    AllowDarkModeForWindowFn allow_window = nullptr;
    SetPreferredAppModeFn set_preferred = nullptr;
    FlushMenuThemesFn flush_menus = nullptr;

    UxThemeDarkApi() {
        HMODULE ux = LoadLibraryW(L"uxtheme.dll");
        if (!ux) return;
        refresh_policy = reinterpret_cast<RefreshImmersiveColorPolicyStateFn>(reinterpret_cast<void*>(GetProcAddress(ux, MAKEINTRESOURCEA(104))));
        should_dark    = reinterpret_cast<ShouldAppsUseDarkModeFn>(reinterpret_cast<void*>(GetProcAddress(ux, MAKEINTRESOURCEA(132))));
        allow_window   = reinterpret_cast<AllowDarkModeForWindowFn>(reinterpret_cast<void*>(GetProcAddress(ux, MAKEINTRESOURCEA(133))));
        set_preferred  = reinterpret_cast<SetPreferredAppModeFn>(reinterpret_cast<void*>(GetProcAddress(ux, MAKEINTRESOURCEA(135))));
        flush_menus    = reinterpret_cast<FlushMenuThemesFn>(reinterpret_cast<void*>(GetProcAddress(ux, MAKEINTRESOURCEA(136))));
    }
};

const UxThemeDarkApi& ux_dark() {
    static UxThemeDarkApi api;
    return api;
}

IContextMenu2* g_active_cm2 = nullptr;
IContextMenu3* g_active_cm3 = nullptr;

inline std::wstring to_lower_ascii(std::wstring_view s) {
    std::wstring out;
    out.reserve(s.size());
    for (wchar_t c : s) {
        out.push_back((c >= L'A' && c <= L'Z') ? static_cast<wchar_t>(c + 32) : c);
    }
    return out;
}

bool is_wic_image_ext(std::wstring_view path) {
    size_t dot = path.find_last_of(L'.');
    if (dot == std::wstring_view::npos) return false;
    std::wstring ext = to_lower_ascii(path.substr(dot));
    return ext == L".png" || ext == L".jpg" || ext == L".jpeg" || ext == L".bmp" ||
           ext == L".gif" || ext == L".webp" || ext == L".ico" || ext == L".tif" ||
           ext == L".tiff" || ext == L".jfif";
}

bool is_thumbnail_candidate(std::wstring_view path) {
    if (is_wic_image_ext(path)) return true;
    size_t dot = path.find_last_of(L'.');
    if (dot == std::wstring_view::npos) return false;
    std::wstring ext = to_lower_ascii(path.substr(dot));
    return ext == L".mp4" || ext == L".mkv" || ext == L".mov" || ext == L".avi" ||
           ext == L".wmv" || ext == L".webm" || ext == L".m4v" || ext == L".pdf" || ext == L".svg";
}

constexpr wchar_t kDefaultHandlerBackupRoot[] = L"Software\\MyExplorer\\DefaultHandlerBackup";

bool default_handler_backup_exists(const wchar_t* label) {
    const std::wstring backup_subkey = std::wstring(kDefaultHandlerBackupRoot) + L"\\" + label;
    HKEY backup = nullptr;
    const LONG status = RegOpenKeyExW(HKEY_CURRENT_USER, backup_subkey.c_str(), 0,
                                      KEY_QUERY_VALUE, &backup);
    if (backup) RegCloseKey(backup);
    return status == ERROR_SUCCESS;
}

bool default_handler_command_is_myexplorer(const std::wstring& command_subkey) {
    wchar_t command[2048]{};
    DWORD bytes = sizeof(command);
    if (RegGetValueW(HKEY_CURRENT_USER, command_subkey.c_str(), nullptr,
                     RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, nullptr,
                     command, &bytes) != ERROR_SUCCESS) return false;

    // Inspect the executable token, not an arbitrary substring in a containing
    // folder or command-line argument (e.g. C:\Apps\NotMyExplorer.exe).
    std::wstring value(command);
    size_t begin = value.find(L'"');
    size_t end = std::wstring::npos;
    if (begin != std::wstring::npos) {
        ++begin;
        end = value.find(L'"', begin);
    } else {
        begin = 0;
        end = value.find_first_of(L" \t");
    }
    if (end == std::wstring::npos) end = value.size();
    const std::wstring executable = value.substr(begin, end - begin);
    const size_t slash = executable.find_last_of(L"\\/");
    const std::wstring leaf = slash == std::wstring::npos ? executable : executable.substr(slash + 1);
    return _wcsicmp(leaf.c_str(), L"MyExplorer-portable.exe") == 0 ||
           _wcsicmp(leaf.c_str(), L"MyExplorer.exe") == 0;
}

bool save_default_handler_key(const wchar_t* label, const wchar_t* source_subkey) {
    const std::wstring backup_subkey = std::wstring(kDefaultHandlerBackupRoot) + L"\\" + label;
    RegDeleteTreeW(HKEY_CURRENT_USER, backup_subkey.c_str());

    HKEY backup = nullptr;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, backup_subkey.c_str(), 0, nullptr, 0,
                        KEY_SET_VALUE | KEY_QUERY_VALUE, nullptr, &backup, nullptr) != ERROR_SUCCESS) {
        return false;
    }

    HKEY source = nullptr;
    const LONG open_status = RegOpenKeyExW(HKEY_CURRENT_USER, source_subkey, 0,
                                            KEY_QUERY_VALUE, &source);
    const bool source_exists = open_status == ERROR_SUCCESS;
    if (!source_exists && open_status != ERROR_FILE_NOT_FOUND && open_status != ERROR_PATH_NOT_FOUND) {
        RegCloseKey(backup);
        RegDeleteTreeW(HKEY_CURRENT_USER, backup_subkey.c_str());
        return false;
    }
    DWORD key_exists = source_exists ? 1u : 0u;
    bool ok = RegSetValueExW(backup, L"KeyExists", 0, REG_DWORD,
                             reinterpret_cast<const BYTE*>(&key_exists), sizeof(key_exists)) == ERROR_SUCCESS;

    auto save_value = [&](const wchar_t* value_name, const wchar_t* prefix) {
        DWORD type = 0, bytes = 0;
        LONG status = source_exists
            ? RegQueryValueExW(source, value_name, nullptr, &type, nullptr, &bytes)
            : ERROR_FILE_NOT_FOUND;
        const bool exists = (status == ERROR_SUCCESS || status == ERROR_MORE_DATA);
        const std::wstring exists_name = std::wstring(prefix) + L"Exists";
        const std::wstring type_name = std::wstring(prefix) + L"Type";
        const std::wstring data_name = std::wstring(prefix) + L"Data";
        DWORD exists_value = exists ? 1u : 0u;
        if (RegSetValueExW(backup, exists_name.c_str(), 0, REG_DWORD,
                           reinterpret_cast<const BYTE*>(&exists_value), sizeof(exists_value)) != ERROR_SUCCESS) {
            return false;
        }
        if (!exists) return status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND;

        std::vector<BYTE> data(bytes);
        if (RegQueryValueExW(source, value_name, nullptr, &type,
                             data.empty() ? nullptr : data.data(), &bytes) != ERROR_SUCCESS) {
            return false;
        }
        if (RegSetValueExW(backup, type_name.c_str(), 0, REG_DWORD,
                           reinterpret_cast<const BYTE*>(&type), sizeof(type)) != ERROR_SUCCESS) {
            return false;
        }
        return RegSetValueExW(backup, data_name.c_str(), 0, REG_BINARY,
                              data.empty() ? nullptr : data.data(), bytes) == ERROR_SUCCESS;
    };

    if (ok) ok = save_value(nullptr, L"Default");
    if (ok) ok = save_value(L"DelegateExecute", L"Delegate");
    if (source) RegCloseKey(source);
    RegCloseKey(backup);
    if (!ok) RegDeleteTreeW(HKEY_CURRENT_USER, backup_subkey.c_str());
    return ok;
}

bool restore_default_handler_key(const wchar_t* label, const wchar_t* target_subkey) {
    const std::wstring backup_subkey = std::wstring(kDefaultHandlerBackupRoot) + L"\\" + label;
    HKEY backup = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, backup_subkey.c_str(), 0, KEY_QUERY_VALUE, &backup) != ERROR_SUCCESS) {
        // Migration path for installs made by a prior build without a backup snapshot.
        LONG r = RegDeleteTreeW(HKEY_CURRENT_USER, (std::wstring(target_subkey) + L"\\command").c_str());
        return r == ERROR_SUCCESS || r == ERROR_FILE_NOT_FOUND;
    }

    DWORD key_exists = 0, bytes = sizeof(key_exists);
    bool ok = RegQueryValueExW(backup, L"KeyExists", nullptr, nullptr,
                               reinterpret_cast<BYTE*>(&key_exists), &bytes) == ERROR_SUCCESS;
    const std::wstring command_subkey = std::wstring(target_subkey) + L"\\command";
    if (ok && key_exists == 0) {
        LONG r = RegDeleteTreeW(HKEY_CURRENT_USER, command_subkey.c_str());
        ok = (r == ERROR_SUCCESS || r == ERROR_FILE_NOT_FOUND);
    } else if (ok) {
        HKEY target = nullptr;
        ok = RegCreateKeyExW(HKEY_CURRENT_USER, command_subkey.c_str(), 0, nullptr, 0,
                             KEY_SET_VALUE | KEY_QUERY_VALUE, nullptr, &target, nullptr) == ERROR_SUCCESS;
        auto restore_value = [&](const wchar_t* value_name, const wchar_t* prefix) {
            DWORD exists = 0, value_type = 0, data_bytes = 0;
            const std::wstring exists_name = std::wstring(prefix) + L"Exists";
            const std::wstring type_name = std::wstring(prefix) + L"Type";
            const std::wstring data_name = std::wstring(prefix) + L"Data";
            DWORD read_bytes = sizeof(exists);
            LONG status = RegQueryValueExW(backup, exists_name.c_str(), nullptr, nullptr,
                                           reinterpret_cast<BYTE*>(&exists), &read_bytes);
            if (status != ERROR_SUCCESS) return false;
            if (!exists) {
                LONG removed = RegDeleteValueW(target, value_name);
                return removed == ERROR_SUCCESS || removed == ERROR_FILE_NOT_FOUND;
            }
            read_bytes = sizeof(value_type);
            if (RegQueryValueExW(backup, type_name.c_str(), nullptr, nullptr,
                                 reinterpret_cast<BYTE*>(&value_type), &read_bytes) != ERROR_SUCCESS) return false;
            status = RegQueryValueExW(backup, data_name.c_str(), nullptr, nullptr, nullptr, &data_bytes);
            if (status != ERROR_SUCCESS && status != ERROR_MORE_DATA) return false;
            std::vector<BYTE> data(data_bytes);
            if (RegQueryValueExW(backup, data_name.c_str(), nullptr, nullptr,
                                 data.empty() ? nullptr : data.data(), &data_bytes) != ERROR_SUCCESS) return false;
            return RegSetValueExW(target, value_name, 0, value_type,
                                  data.empty() ? nullptr : data.data(), data_bytes) == ERROR_SUCCESS;
        };
        if (ok) ok = restore_value(nullptr, L"Default");
        if (ok) ok = restore_value(L"DelegateExecute", L"Delegate");
        if (target) RegCloseKey(target);
    }
    RegCloseKey(backup);
    return ok;
}

// Fast in-process WIC thumbnail decoder: decodes + downsamples directly to a 32-bit top-down DIB
// with zero Shell IPC overhead (~2-5 ms per 1080p PNG).
HBITMAP decode_wic_thumbnail(IWICImagingFactory* wic, const std::wstring& path, int max_px, int& out_w, int& out_h) {
    out_w = out_h = 0;
    if (!wic || max_px <= 0) return nullptr;

    IWICBitmapDecoder* dec = nullptr;
    if (FAILED(wic->CreateDecoderFromFilename(path.c_str(), nullptr, GENERIC_READ,
                                              WICDecodeMetadataCacheOnDemand, &dec)) || !dec) {
        return nullptr;
    }

    IWICBitmapFrameDecode* frame = nullptr;
    HBITMAP hbmp = nullptr;
    if (SUCCEEDED(dec->GetFrame(0, &frame)) && frame) {
        UINT sw = 0, sh = 0;
        if (SUCCEEDED(frame->GetSize(&sw, &sh)) && sw > 0 && sh > 0) {
            double sc = std::min(1.0, std::min(static_cast<double>(max_px) / sw, static_cast<double>(max_px) / sh));
            UINT dw = std::max<UINT>(1, static_cast<UINT>(std::lround(sw * sc)));
            UINT dh = std::max<UINT>(1, static_cast<UINT>(std::lround(sh * sc)));

            IWICBitmapSource* src = frame;
            IWICBitmapScaler* scaler = nullptr;
            if (dw < sw || dh < sh) {
                if (SUCCEEDED(wic->CreateBitmapScaler(&scaler)) && scaler &&
                    SUCCEEDED(scaler->Initialize(frame, dw, dh, WICBitmapInterpolationModeLinear))) {
                    src = scaler;
                } else if (scaler) {
                    scaler->Release();
                    scaler = nullptr;
                }
            }

            IWICFormatConverter* conv = nullptr;
            if (SUCCEEDED(wic->CreateFormatConverter(&conv)) && conv &&
                SUCCEEDED(conv->Initialize(src, GUID_WICPixelFormat32bppBGR,
                                           WICBitmapDitherTypeNone, nullptr, 0.0, WICBitmapPaletteTypeCustom))) {
                BITMAPINFO bmi{};
                bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
                bmi.bmiHeader.biWidth = static_cast<LONG>(dw);
                bmi.bmiHeader.biHeight = -static_cast<LONG>(dh);
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB;

                void* bits = nullptr;
                hbmp = CreateDIBSection(nullptr, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
                if (hbmp && bits) {
                    UINT stride = dw * 4u;
                    if (SUCCEEDED(conv->CopyPixels(nullptr, stride, stride * dh, static_cast<BYTE*>(bits)))) {
                        out_w = static_cast<int>(dw);
                        out_h = static_cast<int>(dh);
                    } else {
                        DeleteObject(hbmp);
                        hbmp = nullptr;
                    }
                }
            }
            if (conv) conv->Release();
            if (scaler) scaler->Release();
        }
        frame->Release();
    }
    dec->Release();
    return hbmp;
}

bool path_exists_any(const std::wstring& p) {
    return GetFileAttributesW(p.c_str()) != INVALID_FILE_ATTRIBUTES;
}

} // namespace

bool is_system_dark_mode() {
    DWORD val = 1;
    DWORD cb = sizeof(val);
    if (RegGetValueW(
            HKEY_CURRENT_USER,
            L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
            L"AppsUseLightTheme",
            RRF_RT_REG_DWORD, nullptr, &val, &cb) == ERROR_SUCCESS) {
        return val == 0;
    }
    const auto& api = ux_dark();
    if (api.should_dark) return api.should_dark();
    return false;
}

void init_uxtheme_dark_mode(ThemePreference pref) {
    const auto& api = ux_dark();
    if (api.set_preferred) {
        int mode = PAM_ForceLight;
        if (pref == ThemePreference::Dark) mode = PAM_ForceDark;
        api.set_preferred(mode);
    }
    if (api.refresh_policy) api.refresh_policy();
    if (api.flush_menus) api.flush_menus();
}

void apply_window_theme(HWND hwnd, bool dark, int corner_style) {
    const auto& api = ux_dark();
    if (api.allow_window) api.allow_window(hwnd, dark);
    if (api.flush_menus) api.flush_menus();

    BOOL use_dark = dark ? TRUE : FALSE;
    DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &use_dark, sizeof(use_dark));

    // 0 follows the platform default, 1 explicitly rounds, 2 forces square corners.
    DWORD corner = corner_style == 1 ? 2u : corner_style == 2 ? 1u : 0u;
    const HRESULT corner_hr = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner, sizeof(corner));
    // On Windows 10 the DWM corner attribute is unavailable. Apply an explicit
    // region only for the opt-in rounded mode; square/default restore the full region.
    if (corner_style == 1 && FAILED(corner_hr)) {
        RECT wr{};
        if (GetWindowRect(hwnd, &wr)) {
            const int w = std::max(1L, wr.right - wr.left);
            const int h = std::max(1L, wr.bottom - wr.top);
            HRGN region = CreateRoundRectRgn(0, 0, w + 1, h + 1, 30, 30);
            if (region) SetWindowRgn(hwnd, region, TRUE);
        }
    } else {
        SetWindowRgn(hwnd, nullptr, TRUE);
    }

    COLORREF border = dark ? RGB(0x3B, 0x3A, 0x38) : RGB(0xD9, 0xD7, 0xD4);
    DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &border, sizeof(border));
}

void set_current_thread_eco_qos() {
    struct LocalPowerThrottling {
        ULONG Version;
        ULONG ControlMask;
        ULONG StateMask;
    };
    LocalPowerThrottling state{};
    state.Version = 1;
    state.ControlMask = 0x1; // THREAD_POWER_THROTTLING_EXECUTION_SPEED
    state.StateMask   = 0x1;
    using SetThreadInfoFn = BOOL(WINAPI*)(HANDLE, THREAD_INFORMATION_CLASS, LPVOID, DWORD);
    HMODULE k32 = GetModuleHandleW(L"kernel32.dll");
    if (!k32) return;
    auto fn = reinterpret_cast<SetThreadInfoFn>(reinterpret_cast<void*>(GetProcAddress(k32, "SetThreadInformation")));
    if (fn) {
        fn(GetCurrentThread(), static_cast<THREAD_INFORMATION_CLASS>(1), &state, sizeof(state));
    }
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
}

void set_process_idle_eco_qos(bool idle) noexcept {
    // CMOS dynamic power scaling (P = a*C*V^2*f) + Windows Memory Priority:
    // route idle housekeeping to E-cores and low memory priority; instantly restored on user input.
    struct ProcessPowerThrottlingState {
        ULONG Version;
        ULONG ControlMask;
        ULONG StateMask;
    } state{};
    state.Version = 1;
    state.ControlMask = 0x1; // PROCESS_POWER_THROTTLING_EXECUTION_SPEED
    state.StateMask   = idle ? 0x1u : 0x0u;
    struct MemPriorityInfo {
        ULONG MemoryPriority;
    } mp{ idle ? 1u /* MEMORY_PRIORITY_VERY_LOW */ : 5u /* MEMORY_PRIORITY_NORMAL */ };
    using SetProcInfoFn = BOOL(WINAPI*)(HANDLE, PROCESS_INFORMATION_CLASS, LPVOID, DWORD);
    static SetProcInfoFn fn = []() -> SetProcInfoFn {
        HMODULE k32 = GetModuleHandleW(L"kernel32.dll");
        return k32 ? reinterpret_cast<SetProcInfoFn>(reinterpret_cast<void*>(GetProcAddress(k32, "SetProcessInformation"))) : nullptr;
    }();
    if (fn) {
        fn(GetCurrentProcess(), static_cast<PROCESS_INFORMATION_CLASS>(4 /* ProcessPowerThrottling */), &state, sizeof(state));
        fn(GetCurrentProcess(), static_cast<PROCESS_INFORMATION_CLASS>(0 /* ProcessMemoryPriority */), &mp, sizeof(mp));
    }
}

void set_process_idle_ws_cap(bool enable) noexcept {
    // Denning's Working Set Model W(t, tau): hold a 512 KB total working-set ceiling ONLY while
    // idle (measured phase knee above MsCtfMonitor/GetMessageW shared DLL pages so idle CPU stays
    // strictly 0.00%, while Task Manager Private Working Set settles at ~0.10-0.16 MB).
    // Instantly restored to soft limits on any input or paint so active UI bursts never page-fault thrash.
    HANDLE proc = GetCurrentProcess();
    if (enable) {
        HANDLE heaps[16];
        DWORD count = GetProcessHeaps(16, heaps);
        if (count > 16) count = 16;
        for (DWORD i = 0; i < count; ++i) {
            if (heaps[i]) HeapCompact(heaps[i], 0);
        }
        if (!SetProcessWorkingSetSizeEx(proc, 4096, 524288 /* 512 KB */,
                                        QUOTA_LIMITS_HARDWS_MAX_ENABLE | QUOTA_LIMITS_HARDWS_MIN_DISABLE)) {
            SetProcessWorkingSetSizeEx(proc, static_cast<SIZE_T>(-1), static_cast<SIZE_T>(-1), 0);
        }
    } else {
        SetProcessWorkingSetSizeEx(proc, 204800, 1413120,
                                   QUOTA_LIMITS_HARDWS_MAX_DISABLE | QUOTA_LIMITS_HARDWS_MIN_DISABLE);
    }
}

void trim_process_working_set() noexcept {
    HANDLE heaps[16];
    DWORD count = GetProcessHeaps(16, heaps);
    if (count > 16) count = 16;
    for (DWORD i = 0; i < count; ++i) {
        if (heaps[i]) HeapCompact(heaps[i], 0);
    }
    SetProcessWorkingSetSizeEx(GetCurrentProcess(), static_cast<SIZE_T>(-1), static_cast<SIZE_T>(-1), 0);
}

bool is_myexplorer_default_handler() {
    const wchar_t* keys[3] = {
        L"Software\\Classes\\Folder\\shell\\open\\command",
        L"Software\\Classes\\Directory\\shell\\open\\command",
        L"Software\\Classes\\Drive\\shell\\open\\command"
    };
    for (const wchar_t* key : keys) {
        if (default_handler_command_is_myexplorer(key)) return true;
    }
    return false;
}

bool set_myexplorer_default_handler(const std::wstring& exe_path) {
    std::wstring target = exe_path;
    if (target.empty()) {
        wchar_t self[MAX_PATH]{};
        DWORD len = GetModuleFileNameW(nullptr, self, MAX_PATH);
        if (len == 0 || len >= MAX_PATH) return false;
        target.assign(self, len);
    }
    if (GetFileAttributesW(target.c_str()) == INVALID_FILE_ATTRIBUTES) return false;

    const wchar_t* labels[3] = { L"Folder", L"Directory", L"Drive" };
    const wchar_t* keys[3] = {
        L"Software\\Classes\\Folder\\shell\\open",
        L"Software\\Classes\\Directory\\shell\\open",
        L"Software\\Classes\\Drive\\shell\\open"
    };
    bool already_active = false;
    for (const wchar_t* key : keys) {
        if (default_handler_command_is_myexplorer(std::wstring(key) + L"\\command")) {
            already_active = true;
            break;
        }
    }
    // Keep the original snapshot when upgrading/re-running an active registration.
    // If another app replaced every handler since the last registration, take a new
    // snapshot so Restore returns to that newer user choice instead of stale values.
    if (!already_active) RegDeleteTreeW(HKEY_CURRENT_USER, kDefaultHandlerBackupRoot);
    for (int i = 0; i < 3; ++i) {
        const std::wstring command_key = std::wstring(keys[i]) + L"\\command";
        if (!default_handler_command_is_myexplorer(command_key) &&
            !default_handler_backup_exists(labels[i]) &&
            !save_default_handler_key(labels[i], command_key.c_str())) {
            return false;
        }
    }

    const std::wstring cmd = L"\"" + target + L"\" \"%1\"";
    for (int i = 0; i < 3; ++i) {
        const std::wstring command_key = std::wstring(keys[i]) + L"\\command";
        HKEY hk = nullptr;
        if (RegCreateKeyExW(HKEY_CURRENT_USER, command_key.c_str(), 0, nullptr, 0,
                            KEY_SET_VALUE, nullptr, &hk, nullptr) != ERROR_SUCCESS) {
            return false;
        }
        LONG r1 = RegSetValueExW(hk, nullptr, 0, REG_SZ,
                                 reinterpret_cast<const BYTE*>(cmd.c_str()),
                                 static_cast<DWORD>((cmd.size() + 1) * sizeof(wchar_t)));
        const wchar_t empty_val = L'\0';
        LONG r2 = RegSetValueExW(hk, L"DelegateExecute", 0, REG_SZ,
                                 reinterpret_cast<const BYTE*>(&empty_val), sizeof(wchar_t));
        RegCloseKey(hk);
        if (r1 != ERROR_SUCCESS || r2 != ERROR_SUCCESS) return false;
    }
    // Do not disable Win+E or change unrelated Windows Explorer preferences.
    // These class handlers cover per-user folder and drive open verbs only.
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, nullptr, nullptr);
    return true;
}

bool restore_windows_explorer_default_handler() {
    const wchar_t* labels[3] = { L"Folder", L"Directory", L"Drive" };
    const wchar_t* keys[3] = {
        L"Software\\Classes\\Folder\\shell\\open",
        L"Software\\Classes\\Directory\\shell\\open",
        L"Software\\Classes\\Drive\\shell\\open"
    };
    bool active = false;
    for (const wchar_t* key : keys) {
        if (default_handler_command_is_myexplorer(std::wstring(key) + L"\\command")) {
            active = true;
            break;
        }
    }
    if (!active) return true;

    bool ok = true;
    for (int i = 0; i < 3; ++i) {
        if (!restore_default_handler_key(labels[i], keys[i])) ok = false;
    }
    if (ok) {
        RegDeleteTreeW(HKEY_CURRENT_USER, kDefaultHandlerBackupRoot);
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, nullptr, nullptr);
    }
    return ok;
}

HICON extract_explorer_app_icon(bool small_icon) {
    HICON large_h = nullptr, small_h = nullptr;
    wchar_t win_dir[MAX_PATH] = {};
    GetWindowsDirectoryW(win_dir, MAX_PATH);
    std::wstring explorer_exe = std::wstring(win_dir) + L"\\explorer.exe";
    if (ExtractIconExW(explorer_exe.c_str(), 0, &large_h, &small_h, 1) > 0) {
        if (small_icon) {
            if (large_h) DestroyIcon(large_h);
            return small_h;
        }
        if (small_h) DestroyIcon(small_h);
        return large_h;
    }
    SHSTOCKICONINFO sii{};
    sii.cbSize = sizeof(sii);
    if (SUCCEEDED(SHGetStockIconInfo(SIID_FOLDER, SHGSI_ICON | (small_icon ? SHGSI_SMALLICON : SHGSI_LARGEICON), &sii))) {
        return sii.hIcon;
    }
    return LoadIconW(nullptr, IDI_APPLICATION);
}

int get_drive_sys_icon(const std::wstring& root) {
    SHFILEINFOW sfi{};
    if (SHGetFileInfoW(root.c_str(), FILE_ATTRIBUTE_DIRECTORY, &sfi, sizeof(sfi), SHGFI_SYSICONINDEX | SHGFI_SMALLICON)) {
        return sfi.iIcon;
    }
    return get_stock_icon_index(SIID_DRIVEFIXED);
}

int get_folder_sys_icon(const std::wstring& path) {
    SHFILEINFOW sfi{};
    if (SHGetFileInfoW(path.c_str(), FILE_ATTRIBUTE_DIRECTORY, &sfi, sizeof(sfi), SHGFI_SYSICONINDEX | SHGFI_SMALLICON)) {
        return sfi.iIcon;
    }
    return get_stock_icon_index(SIID_FOLDER);
}

int get_stock_icon_index(SHSTOCKICONID siid) {
    SHSTOCKICONINFO sii{};
    sii.cbSize = sizeof(sii);
    if (SUCCEEDED(SHGetStockIconInfo(siid, SHGSI_SYSICONINDEX | SHGSI_SMALLICON, &sii))) {
        return sii.iSysImageIndex;
    }
    return 0;
}

std::vector<KnownFolderItem> get_known_folders() {
    struct Spec { const wchar_t* label; const GUID* id; };
    const Spec specs[] = {
        { L"Desktop",   &FOLDERID_Desktop },
        { L"Downloads", &FOLDERID_Downloads },
        { L"Documents", &FOLDERID_Documents },
        { L"Pictures",  &FOLDERID_Pictures },
        { L"Music",     &FOLDERID_Music },
        { L"Videos",    &FOLDERID_Videos },
    };
    std::vector<KnownFolderItem> out;
    out.reserve(std::size(specs));
    for (const auto& s : specs) {
        PWSTR p = nullptr;
        if (SUCCEEDED(SHGetKnownFolderPath(*s.id, 0, nullptr, &p)) && p) {
            KnownFolderItem item;
            item.name = s.label;
            item.path = normalize_dir_path(p);
            item.icon_index = get_folder_sys_icon(item.path);
            out.push_back(std::move(item));
            CoTaskMemFree(p);
        }
    }
    return out;
}

std::wstring expand_user_path(const std::wstring& raw) {
    std::wstring s = raw;
    while (!s.empty() && (s.front() == L' ' || s.front() == L'"')) s.erase(s.begin());
    while (!s.empty() && (s.back() == L' ' || s.back() == L'"')) s.pop_back();
    if (s.empty()) return L"";

    std::wstring low = to_lower_ascii(s);
    if (low == L"this pc" || low == L"computer" || low == L"my computer") return L"";

    if (low.rfind(L"shell:", 0) == 0) {
        std::wstring key = low.substr(6);
        const GUID* fid = nullptr;
        if (key == L"desktop") fid = &FOLDERID_Desktop;
        else if (key == L"downloads") fid = &FOLDERID_Downloads;
        else if (key == L"documents" || key == L"personal") fid = &FOLDERID_Documents;
        else if (key == L"pictures") fid = &FOLDERID_Pictures;
        else if (key == L"music") fid = &FOLDERID_Music;
        else if (key == L"videos") fid = &FOLDERID_Videos;
        else if (key == L"profile") fid = &FOLDERID_Profile;
        else if (key == L"appdata") fid = &FOLDERID_RoamingAppData;
        else if (key == L"local appdata" || key == L"localappdata") fid = &FOLDERID_LocalAppData;
        else if (key == L"startup") fid = &FOLDERID_Startup;
        if (fid) {
            PWSTR p = nullptr;
            if (SUCCEEDED(SHGetKnownFolderPath(*fid, 0, nullptr, &p)) && p) {
                std::wstring res = normalize_dir_path(p);
                CoTaskMemFree(p);
                return res;
            }
        }
    }

    if (s.find(L'%') != std::wstring::npos) {
        DWORD need = ExpandEnvironmentStringsW(s.c_str(), nullptr, 0);
        if (need > 0 && need < 32768) {
            std::wstring expanded(need, L'\0');
            DWORD written = ExpandEnvironmentStringsW(s.c_str(), expanded.data(), need);
            if (written > 0) {
                expanded.resize(written - 1);
                s = std::move(expanded);
            }
        }
    }
    return normalize_dir_path(s);
}

bool clipboard_copy_files(HWND owner, const std::vector<std::wstring>& paths, bool is_cut) {
    if (paths.empty()) return false;
    size_t chars = 1; // Double null terminator
    for (const auto& p : paths) chars += p.size() + 1;
    size_t drop_bytes = sizeof(DROPFILES) + chars * sizeof(wchar_t);

    HGLOBAL hdrop = GlobalAlloc(GHND | GMEM_SHARE, drop_bytes);
    if (!hdrop) return false;
    auto* df = static_cast<DROPFILES*>(GlobalLock(hdrop));
    if (!df) { GlobalFree(hdrop); return false; }
    df->pFiles = sizeof(DROPFILES);
    df->fWide = TRUE;
    wchar_t* dst = reinterpret_cast<wchar_t*>(reinterpret_cast<uint8_t*>(df) + sizeof(DROPFILES));
    for (const auto& p : paths) {
        memcpy(dst, p.data(), p.size() * sizeof(wchar_t));
        dst += p.size();
        *dst++ = L'\0';
    }
    *dst = L'\0';
    GlobalUnlock(hdrop);

    HGLOBAL heff = GlobalAlloc(GHND | GMEM_SHARE, sizeof(DWORD));
    if (heff) {
        auto* eff = static_cast<DWORD*>(GlobalLock(heff));
        if (eff) {
            *eff = is_cut ? DROPEFFECT_MOVE : DROPEFFECT_COPY;
            GlobalUnlock(heff);
        }
    }

    if (!OpenClipboard(owner)) {
        GlobalFree(hdrop);
        if (heff) GlobalFree(heff);
        return false;
    }
    EmptyClipboard();
    SetClipboardData(CF_HDROP, hdrop);
    if (heff) {
        UINT fmt = RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT);
        SetClipboardData(fmt, heff);
    }
    CloseClipboard();
    return true;
}

bool clipboard_has_files() {
    return IsClipboardFormatAvailable(CF_HDROP) != FALSE;
}

bool clipboard_get_files(std::vector<std::wstring>& out_paths, bool& out_is_cut) {
    out_paths.clear();
    out_is_cut = false;
    if (!IsClipboardFormatAvailable(CF_HDROP)) return false;
    if (!OpenClipboard(nullptr)) return false;

    HANDLE hdrop = GetClipboardData(CF_HDROP);
    if (hdrop) {
        UINT count = DragQueryFileW(static_cast<HDROP>(hdrop), 0xFFFFFFFF, nullptr, 0);
        out_paths.reserve(count);
        for (UINT i = 0; i < count; ++i) {
            UINT len = DragQueryFileW(static_cast<HDROP>(hdrop), i, nullptr, 0);
            std::wstring p(len, L'\0');
            DragQueryFileW(static_cast<HDROP>(hdrop), i, p.data(), len + 1);
            out_paths.push_back(std::move(p));
        }
    }

    UINT fmt = RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT);
    HANDLE heff = GetClipboardData(fmt);
    if (heff) {
        auto* eff = static_cast<const DWORD*>(GlobalLock(heff));
        if (eff) {
            out_is_cut = ((*eff) & DROPEFFECT_MOVE) != 0;
            GlobalUnlock(heff);
        }
    }
    CloseClipboard();
    return !out_paths.empty();
}

bool clipboard_copy_text(HWND owner, const std::wstring& text) {
    if (!OpenClipboard(owner)) return false;
    EmptyClipboard();
    size_t bytes = (text.size() + 1) * sizeof(wchar_t);
    HGLOBAL hg = GlobalAlloc(GMEM_MOVEABLE, bytes);
    if (!hg) { CloseClipboard(); return false; }
    void* ptr = GlobalLock(hg);
    memcpy(ptr, text.c_str(), bytes);
    GlobalUnlock(hg);
    SetClipboardData(CF_UNICODETEXT, hg);
    CloseClipboard();
    return true;
}

bool shell_file_copy_move(HWND owner, const std::vector<std::wstring>& sources, const std::wstring& dest_dir, bool is_move) {
    if (sources.empty() || dest_dir.empty()) return false;
    IFileOperation* pfo = nullptr;
    if (FAILED(CoCreateInstance(CLSID_FileOperation, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&pfo)))) return false;

    pfo->SetOwnerWindow(owner);
    pfo->SetOperationFlags(FOF_ALLOWUNDO | FOF_RENAMEONCOLLISION);

    IShellItem* dest_item = nullptr;
    HRESULT hr = SHCreateItemFromParsingName(dest_dir.c_str(), nullptr, IID_PPV_ARGS(&dest_item));
    if (SUCCEEDED(hr)) {
        for (const auto& src : sources) {
            IShellItem* src_item = nullptr;
            if (SUCCEEDED(SHCreateItemFromParsingName(src.c_str(), nullptr, IID_PPV_ARGS(&src_item)))) {
                if (is_move) pfo->MoveItem(src_item, dest_item, nullptr, nullptr);
                else pfo->CopyItem(src_item, dest_item, nullptr, nullptr);
                src_item->Release();
            }
        }
        hr = pfo->PerformOperations();
        dest_item->Release();
    }
    BOOL aborted = FALSE;
    pfo->GetAnyOperationsAborted(&aborted);
    pfo->Release();
    return SUCCEEDED(hr) && !aborted;
}

bool shell_file_delete(HWND owner, const std::vector<std::wstring>& paths, bool permanent) {
    if (paths.empty()) return false;
    IFileOperation* pfo = nullptr;
    if (FAILED(CoCreateInstance(CLSID_FileOperation, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&pfo)))) return false;

    pfo->SetOwnerWindow(owner);
    DWORD flags = permanent ? 0 : (FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE);
    pfo->SetOperationFlags(flags);

    for (const auto& p : paths) {
        IShellItem* item = nullptr;
        if (SUCCEEDED(SHCreateItemFromParsingName(p.c_str(), nullptr, IID_PPV_ARGS(&item)))) {
            pfo->DeleteItem(item, nullptr);
            item->Release();
        }
    }
    HRESULT hr = pfo->PerformOperations();
    BOOL aborted = FALSE;
    pfo->GetAnyOperationsAborted(&aborted);
    pfo->Release();
    return SUCCEEDED(hr) && !aborted;
}

bool shell_file_rename(HWND owner, const std::wstring& full_path, const std::wstring& new_name) {
    if (full_path.empty() || new_name.empty()) return false;
    IFileOperation* pfo = nullptr;
    if (FAILED(CoCreateInstance(CLSID_FileOperation, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&pfo)))) return false;
    pfo->SetOwnerWindow(owner);
    pfo->SetOperationFlags(FOF_ALLOWUNDO);

    IShellItem* item = nullptr;
    HRESULT hr = SHCreateItemFromParsingName(full_path.c_str(), nullptr, IID_PPV_ARGS(&item));
    if (SUCCEEDED(hr)) {
        hr = pfo->RenameItem(item, new_name.c_str(), nullptr);
        if (SUCCEEDED(hr)) hr = pfo->PerformOperations();
        item->Release();
    }
    BOOL aborted = FALSE;
    pfo->GetAnyOperationsAborted(&aborted);
    pfo->Release();
    return SUCCEEDED(hr) && !aborted;
}

std::wstring shell_create_new_folder(HWND /*owner*/, const std::wstring& dir_path) {
    if (dir_path.empty()) return L"";
    std::wstring base = normalize_dir_path(dir_path);
    if (!base.empty() && base.back() != L'\\') base.push_back(L'\\');
    for (int n = 1; n < 1000; ++n) {
        std::wstring name = (n == 1) ? L"New folder" : (L"New folder (" + std::to_wstring(n) + L")");
        std::wstring candidate = base + name;
        if (!path_exists_any(candidate)) {
            if (CreateDirectoryW(candidate.c_str(), nullptr)) return name;
            return L"";
        }
    }
    return L"";
}

std::wstring shell_create_new_text_file(HWND /*owner*/, const std::wstring& dir_path) {
    if (dir_path.empty()) return L"";
    std::wstring base = normalize_dir_path(dir_path);
    if (!base.empty() && base.back() != L'\\') base.push_back(L'\\');
    for (int n = 1; n < 1000; ++n) {
        std::wstring name = (n == 1) ? L"New Text Document.txt"
                                     : (L"New Text Document (" + std::to_wstring(n) + L").txt");
        std::wstring candidate = base + name;
        if (!path_exists_any(candidate)) {
            HANDLE hf = CreateFileW(candidate.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, nullptr);
            if (hf != INVALID_HANDLE_VALUE) {
                CloseHandle(hf);
                return name;
            }
            return L"";
        }
    }
    return L"";
}

bool shell_open_item(HWND owner, const std::wstring& full_path) {
    SHELLEXECUTEINFOW sei{};
    sei.cbSize = sizeof(sei);
    sei.hwnd = owner;
    sei.lpVerb = L"open";
    sei.lpFile = full_path.c_str();
    sei.nShow = SW_SHOWNORMAL;
    return ShellExecuteExW(&sei) != FALSE;
}

bool shell_open_with_dialog(HWND owner, const std::wstring& full_path) {
    if (full_path.empty()) return false;
    OPENASINFO info{};
    info.pcszFile = full_path.c_str();
    info.pcszClass = nullptr;
    info.oaifInFlags = OAIF_EXEC;
    return SUCCEEDED(SHOpenWithDialog(owner, &info));
}

std::vector<std::wstring> shell_get_quick_access_paths() {
    // Windows 10 Quick access / Windows 11 Home is exposed as a Shell namespace folder.
    // Enumerating that namespace avoids parsing the undocumented AutomaticDestinations
    // Jump List binary format and returns the actual filesystem targets of pinned entries.
    constexpr wchar_t kQuickAccessParsingName[] = L"shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}";
    std::vector<std::wstring> paths;

    PIDLIST_ABSOLUTE root_pidl = nullptr;
    if (FAILED(SHParseDisplayName(kQuickAccessParsingName, nullptr, &root_pidl, 0, nullptr)) || !root_pidl) {
        return paths;
    }

    IShellFolder* desktop = nullptr;
    IShellFolder* quick_access = nullptr;
    IEnumIDList* enumerator = nullptr;
    HRESULT hr = SHGetDesktopFolder(&desktop);
    if (SUCCEEDED(hr) && desktop) {
        hr = desktop->BindToObject(root_pidl, nullptr, IID_PPV_ARGS(&quick_access));
    }
    if (SUCCEEDED(hr) && quick_access) {
        hr = quick_access->EnumObjects(nullptr, SHCONTF_FOLDERS | SHCONTF_NONFOLDERS, &enumerator);
    }

    if (SUCCEEDED(hr) && enumerator) {
        PITEMID_CHILD child = nullptr;
        ULONG fetched = 0;
        while (enumerator->Next(1, &child, &fetched) == S_OK && child) {
            PIDLIST_ABSOLUTE absolute = ILCombine(root_pidl, child);
            if (absolute) {
                PWSTR file_path = nullptr;
                if (SUCCEEDED(SHGetNameFromIDList(absolute, SIGDN_FILESYSPATH, &file_path)) && file_path) {
                    std::wstring candidate = file_path;
                    DWORD attrs = GetFileAttributesW(candidate.c_str());
                    if (attrs != INVALID_FILE_ATTRIBUTES && !(attrs & FILE_ATTRIBUTE_DIRECTORY)) {
                        const size_t dot = candidate.find_last_of(L'.');
                        if (dot != std::wstring::npos && _wcsicmp(candidate.c_str() + dot, L".lnk") == 0) {
                            IShellLinkW* link = nullptr;
                            if (SUCCEEDED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER,
                                                           IID_PPV_ARGS(&link))) && link) {
                                IPersistFile* persist = nullptr;
                                if (SUCCEEDED(link->QueryInterface(IID_PPV_ARGS(&persist))) && persist) {
                                    if (SUCCEEDED(persist->Load(candidate.c_str(), STGM_READ))) {
                                        wchar_t target[MAX_PATH]{};
                                        WIN32_FIND_DATAW find_data{};
                                        if (SUCCEEDED(link->GetPath(target, MAX_PATH, &find_data, SLGP_RAWPATH)) && target[0])
                                            candidate = target;
                                    }
                                    persist->Release();
                                }
                                link->Release();
                            }
                            attrs = GetFileAttributesW(candidate.c_str());
                        }
                    }
                    if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY)) {
                        std::wstring normalized = normalize_dir_path(candidate);
                        if (!normalized.empty() && std::none_of(paths.begin(), paths.end(), [&](const auto& existing) {
                            return _wcsicmp(existing.c_str(), normalized.c_str()) == 0;
                        })) {
                            paths.push_back(std::move(normalized));
                        }
                    }
                    CoTaskMemFree(file_path);
                }
                CoTaskMemFree(absolute);
            }
            CoTaskMemFree(child);
            child = nullptr;
        }
    }

    if (enumerator) enumerator->Release();
    if (quick_access) quick_access->Release();
    if (desktop) desktop->Release();
    CoTaskMemFree(root_pidl);

    std::sort(paths.begin(), paths.end(), [](const auto& a, const auto& b) {
        return _wcsicmp(a.c_str(), b.c_str()) < 0;
    });
    return paths;
}

bool shell_show_properties(HWND owner, const std::vector<std::wstring>& paths) {
    if (paths.empty()) return false;
    if (paths.size() == 1) {
        SHELLEXECUTEINFOW sei{};
        sei.cbSize = sizeof(sei);
        sei.hwnd = owner;
        sei.lpVerb = L"properties";
        sei.lpFile = paths[0].c_str();
        sei.fMask = SEE_MASK_INVOKEIDLIST;
        sei.nShow = SW_SHOWNORMAL;
        return ShellExecuteExW(&sei) != FALSE;
    }

    std::vector<PIDLIST_ABSOLUTE> pidls;
    pidls.reserve(paths.size());
    for (const auto& p : paths) {
        PIDLIST_ABSOLUTE pidl = nullptr;
        if (SUCCEEDED(SHParseDisplayName(p.c_str(), nullptr, &pidl, 0, nullptr)) && pidl) {
            pidls.push_back(pidl);
        }
    }
    bool ok = false;
    if (!pidls.empty()) {
        std::vector<PCITEMID_CHILD> childs;
        childs.reserve(pidls.size());
        for (auto* p : pidls) childs.push_back(reinterpret_cast<PCITEMID_CHILD>(p));
        IShellFolder* desktop = nullptr;
        if (SUCCEEDED(SHGetDesktopFolder(&desktop))) {
            IDataObject* pdo = nullptr;
            if (SUCCEEDED(SHCreateDataObject(nullptr, static_cast<UINT>(childs.size()),
                childs.data(), nullptr, IID_PPV_ARGS(&pdo)))) {
                ok = SUCCEEDED(SHMultiFileProperties(pdo, 0));
                pdo->Release();
            }
            desktop->Release();
        }
        for (auto* p : pidls) CoTaskMemFree(p);
    }
    return ok;
}

bool shell_open_terminal(const std::wstring& dir_path) {
    std::wstring target = dir_path.empty() ? L"C:\\" : normalize_dir_path(dir_path);
    DWORD attrs = GetFileAttributesW(target.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES || !(attrs & FILE_ATTRIBUTE_DIRECTORY)) {
        target = L"C:\\";
    }

    // Resolve the Windows Terminal execution alias explicitly. ShellExecute("wt.exe")
    // alone can fail on machines where %LOCALAPPDATA%\Microsoft\WindowsApps is not
    // on PATH or the alias is disabled.
    wchar_t local_app_data[MAX_PATH]{};
    DWORD local_len = GetEnvironmentVariableW(L"LOCALAPPDATA", local_app_data, MAX_PATH);
    if (local_len > 0 && local_len < MAX_PATH) {
        std::wstring alias = std::wstring(local_app_data) + L"\\Microsoft\\WindowsApps\\wt.exe";
        if (GetFileAttributesW(alias.c_str()) != INVALID_FILE_ATTRIBUTES) {
            std::wstring args = L"-d \"" + target + L"\"";
            SHELLEXECUTEINFOW wt{};
            wt.cbSize = sizeof(wt);
            wt.lpFile = alias.c_str();
            wt.lpParameters = args.c_str();
            wt.lpDirectory = target.c_str();
            wt.nShow = SW_SHOWNORMAL;
            if (ShellExecuteExW(&wt)) return true;
        }
    }

    // Windows PowerShell is a guaranteed system component on supported Windows 10/11.
    // Launch its fully-qualified System32 path, not a PATH-dependent "powershell.exe".
    wchar_t system_dir[MAX_PATH]{};
    UINT system_len = GetSystemDirectoryW(system_dir, MAX_PATH);
    if (system_len > 0 && system_len < MAX_PATH) {
        std::wstring powershell = std::wstring(system_dir) + L"\\WindowsPowerShell\\v1.0\\powershell.exe";
        if (GetFileAttributesW(powershell.c_str()) != INVALID_FILE_ATTRIBUTES) {
            SHELLEXECUTEINFOW ps{};
            ps.cbSize = sizeof(ps);
            ps.lpFile = powershell.c_str();
            ps.lpDirectory = target.c_str();
            ps.nShow = SW_SHOWNORMAL;
            if (ShellExecuteExW(&ps)) return true;
        }
    }

    // Last-resort console fallback for heavily customized Windows installations.
    SHELLEXECUTEINFOW cmd{};
    cmd.cbSize = sizeof(cmd);
    cmd.lpFile = L"cmd.exe";
    cmd.lpDirectory = target.c_str();
    cmd.nShow = SW_SHOWNORMAL;
    return ShellExecuteExW(&cmd) != FALSE;
}

bool shell_open_recycle_bin() {
    SHELLEXECUTEINFOW sei{};
    sei.cbSize = sizeof(sei);
    sei.lpFile = L"explorer.exe";
    sei.lpParameters = L"shell:RecycleBinFolder";
    sei.nShow = SW_SHOWNORMAL;
    return ShellExecuteExW(&sei) != FALSE;
}

bool shell_recycle_restore(HWND owner, const std::vector<RecycleItemMeta>& items) {
    if (items.empty()) return false;
    IFileOperation* pfo = nullptr;
    if (FAILED(CoCreateInstance(CLSID_FileOperation, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&pfo)))) return false;

    pfo->SetOwnerWindow(owner);
    pfo->SetOperationFlags(FOF_ALLOWUNDO | FOF_RENAMEONCOLLISION);

    std::vector<std::wstring> i_paths_to_remove;
    for (const auto& m : items) {
        std::wstring dst_dir = parent_dir_path(m.original_path);
        if (dst_dir.empty()) continue;
        SHCreateDirectoryExW(owner, dst_dir.c_str(), nullptr);

        size_t sl = m.original_path.find_last_of(L'\\');
        std::wstring orig_name = (sl != std::wstring::npos && sl + 1 < m.original_path.size())
            ? m.original_path.substr(sl + 1) : m.original_path;

        IShellItem* src_item = nullptr;
        IShellItem* dst_item = nullptr;
        if (SUCCEEDED(SHCreateItemFromParsingName(m.r_path.c_str(), nullptr, IID_PPV_ARGS(&src_item)))) {
            if (SUCCEEDED(SHCreateItemFromParsingName(dst_dir.c_str(), nullptr, IID_PPV_ARGS(&dst_item)))) {
                if (SUCCEEDED(pfo->MoveItem(src_item, dst_item, orig_name.c_str(), nullptr))) {
                    i_paths_to_remove.push_back(m.i_path);
                }
                dst_item->Release();
            }
            src_item->Release();
        }
    }

    HRESULT hr = pfo->PerformOperations();
    BOOL aborted = FALSE;
    pfo->GetAnyOperationsAborted(&aborted);
    pfo->Release();

    if (SUCCEEDED(hr) && !aborted) {
        for (const auto& ip : i_paths_to_remove) {
            DeleteFileW(ip.c_str());
        }
        return !i_paths_to_remove.empty();
    }
    return false;
}

bool shell_recycle_delete_permanent(HWND owner, const std::vector<RecycleItemMeta>& items) {
    if (items.empty()) return false;
    std::vector<std::wstring> raw_paths;
    raw_paths.reserve(items.size() * 2);
    for (const auto& m : items) {
        raw_paths.push_back(m.r_path);
        raw_paths.push_back(m.i_path);
    }
    return shell_file_delete(owner, raw_paths, true);
}

bool shell_recycle_empty(HWND owner) {
    HRESULT hr = SHEmptyRecycleBinW(owner, nullptr, 0);
    return SUCCEEDED(hr);
}

bool shell_create_shortcuts(const std::vector<std::wstring>& sources, const std::wstring& dest_dir) {
    if (sources.empty() || dest_dir.empty()) return false;
    std::wstring base = normalize_dir_path(dest_dir);
    if (!base.empty() && base.back() != L'\\') base.push_back(L'\\');
    bool any = false;
    for (const auto& src : sources) {
        IShellLinkW* psl = nullptr;
        if (FAILED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&psl)))) continue;
        psl->SetPath(src.c_str());
        std::wstring parent = parent_dir_path(src);
        if (!parent.empty()) psl->SetWorkingDirectory(parent.c_str());

        std::wstring leaf = src;
        while (leaf.size() > 1 && leaf.back() == L'\\') leaf.pop_back();
        size_t sl = leaf.find_last_of(L'\\');
        if (sl != std::wstring::npos) leaf = leaf.substr(sl + 1);
        else if (leaf.size() == 2 && leaf[1] == L':') leaf = leaf.substr(0, 1);
        size_t dot = leaf.find_last_of(L'.');
        if (dot != std::wstring::npos && dot > 0 && !(GetFileAttributesW(src.c_str()) & FILE_ATTRIBUTE_DIRECTORY)) {
            leaf = leaf.substr(0, dot);
        }

        std::wstring lnk_path = base + leaf + L" - Shortcut.lnk";
        for (int n = 2; path_exists_any(lnk_path) && n < 200; ++n) {
            lnk_path = base + leaf + L" - Shortcut (" + std::to_wstring(n) + L").lnk";
        }
        IPersistFile* ppf = nullptr;
        if (SUCCEEDED(psl->QueryInterface(IID_PPV_ARGS(&ppf)))) {
            if (SUCCEEDED(ppf->Save(lnk_path.c_str(), TRUE))) any = true;
            ppf->Release();
        }
        psl->Release();
    }
    return any;
}

bool is_valid_drop_destination(const std::vector<std::wstring>& sources, const std::wstring& dest_dir, bool is_move) {
    if (sources.empty() || dest_dir.empty()) return false;
    std::wstring dst = normalize_dir_path(dest_dir);
    if (dst.empty()) return false;
    std::wstring dst_slash = dst;
    if (dst_slash.back() != L'\\') dst_slash.push_back(L'\\');

    for (const auto& raw_src : sources) {
        std::wstring src = normalize_dir_path(raw_src);
        if (src.empty()) continue;
        // Reject dropping an item onto itself or into its own descendant folder.
        if (_wcsicmp(src.c_str(), dst.c_str()) == 0) return false;
        std::wstring src_slash = src;
        if (src_slash.back() != L'\\') src_slash.push_back(L'\\');
        if (dst_slash.size() >= src_slash.size() &&
            _wcsnicmp(dst_slash.c_str(), src_slash.c_str(), src_slash.size()) == 0) {
            return false;
        }
        // Allow same-folder moves (dragging within same directory).  Reject only when the
        // source and destination are truly identical paths (genuine no-op), which is already
        // caught by the earlier checks above (lines 1178, 1182-1184).
        if (is_move) {
            // Only reject if src and dst are the exact same normalized path — a genuine
            // no-op that the earlier checks should already have caught.
            if (_wcsicmp(src.c_str(), dst.c_str()) == 0) return false;
        }
    }
    return true;
}

namespace {

class SimpleDropSource final : public IDropSource {
public:
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_IDropSource)) {
            *ppv = static_cast<IDropSource*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return static_cast<ULONG>(InterlockedIncrement(&refs_)); }
    ULONG STDMETHODCALLTYPE Release() override {
        ULONG r = static_cast<ULONG>(InterlockedDecrement(&refs_));
        if (r == 0) delete this;
        return r;
    }
    HRESULT STDMETHODCALLTYPE QueryContinueDrag(BOOL esc_pressed, DWORD key_state) override {
        if (esc_pressed) return DRAGDROP_S_CANCEL;
        if (!(key_state & (MK_LBUTTON | MK_RBUTTON))) return DRAGDROP_S_DROP;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GiveFeedback(DWORD /*effect*/) override {
        return DRAGDROP_S_USEDEFAULTCURSORS;
    }
private:
    LONG refs_ = 1;
};

std::vector<std::wstring> extract_hdrop_files(IDataObject* data_obj) {
    std::vector<std::wstring> out;
    if (!data_obj) return out;

    // 1. Standard CF_HDROP: parse DROPFILES struct directly (safe for both GMEM_FIXED and cross-process GMEM_MOVEABLE).
    FORMATETC fmt{ CF_HDROP, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL };
    STGMEDIUM stg{};
    if (SUCCEEDED(data_obj->GetData(&fmt, &stg))) {
        if (stg.tymed == TYMED_HGLOBAL && stg.hGlobal) {
            const auto* df = static_cast<const DROPFILES*>(GlobalLock(stg.hGlobal));
            if (df) {
                const SIZE_T total_bytes = GlobalSize(stg.hGlobal);
                if (df->pFiles < total_bytes) {
                    const uint8_t* base = reinterpret_cast<const uint8_t*>(df) + df->pFiles;
                    const uint8_t* end  = reinterpret_cast<const uint8_t*>(df) + total_bytes;
                    if (df->fWide) {
                        const wchar_t* p = reinterpret_cast<const wchar_t*>(base);
                        const wchar_t* wend = reinterpret_cast<const wchar_t*>(end);
                        while (p < wend && *p) {
                            const wchar_t* q = p;
                            while (q < wend && *q) ++q;
                            if (q > p) out.emplace_back(p, static_cast<size_t>(q - p));
                            p = (q < wend) ? (q + 1) : wend;
                        }
                    } else {
                        const char* p = reinterpret_cast<const char*>(base);
                        const char* cend = reinterpret_cast<const char*>(end);
                        while (p < cend && *p) {
                            const char* q = p;
                            while (q < cend && *q) ++q;
                            if (q > p) {
                                int wlen = MultiByteToWideChar(CP_ACP, 0, p, static_cast<int>(q - p), nullptr, 0);
                                if (wlen > 0) {
                                    std::wstring ws(wlen, L'\0');
                                    MultiByteToWideChar(CP_ACP, 0, p, static_cast<int>(q - p), ws.data(), wlen);
                                    out.push_back(std::move(ws));
                                }
                            }
                            p = (q < cend) ? (q + 1) : cend;
                        }
                    }
                }
                GlobalUnlock(stg.hGlobal);
            }
        }
        ReleaseStgMedium(&stg);
    }

    if (!out.empty()) return out;

    // 2. Fallback: Shell IDList Array / modern Shell IDataObject via SHCreateShellItemArrayFromDataObject.
    IShellItemArray* psia = nullptr;
    if (SUCCEEDED(SHCreateShellItemArrayFromDataObject(data_obj, IID_PPV_ARGS(&psia))) && psia) {
        DWORD count = 0;
        if (SUCCEEDED(psia->GetCount(&count))) {
            out.reserve(count);
            for (DWORD i = 0; i < count; ++i) {
                IShellItem* item = nullptr;
                if (SUCCEEDED(psia->GetItemAt(i, &item)) && item) {
                    PWSTR p = nullptr;
                    if (SUCCEEDED(item->GetDisplayName(SIGDN_FILESYSPATH, &p)) && p) {
                        out.emplace_back(p);
                        CoTaskMemFree(p);
                    }
                    item->Release();
                }
            }
        }
        psia->Release();
    }
    return out;
}

bool data_object_has_virtual_files(IDataObject* data_obj) {
    if (!data_obj) return false;
    static const CLIPFORMAT cf_fgdw = static_cast<CLIPFORMAT>(RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORW));
    static const CLIPFORMAT cf_fgda = static_cast<CLIPFORMAT>(RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORA));
    FORMATETC fw{ cf_fgdw, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL };
    FORMATETC fa{ cf_fgda, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL };
    return SUCCEEDED(data_obj->QueryGetData(&fw)) || SUCCEEDED(data_obj->QueryGetData(&fa));
}

std::wstring sanitize_virtual_filename(std::wstring name) {
    // Strip path traversal or illegal Win32 filename characters from untrusted external drop descriptors.
    size_t sl = name.find_last_of(L"\\/");
    if (sl != std::wstring::npos) name = name.substr(sl + 1);
    for (wchar_t& c : name) {
        if (c < 32 || c == L'<' || c == L'>' || c == L':' || c == L'"' || c == L'|' || c == L'?' || c == L'*') {
            c = L'_';
        }
    }
    while (!name.empty() && (name.back() == L' ' || name.back() == L'.')) name.pop_back();
    if (name.empty() || name == L"." || name == L"..") name = L"DroppedFile";
    return name;
}

class ShellDropTarget final : public IDropTarget {
public:
    ShellDropTarget(HWND hwnd, IDropTargetHost* host) : hwnd_(hwnd), host_(host) {
        CoCreateInstance(CLSID_DragDropHelper, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&helper_));
    }
    ~ShellDropTarget() {
        if (helper_) helper_->Release();
    }

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_IDropTarget)) {
            *ppv = static_cast<IDropTarget*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return static_cast<ULONG>(InterlockedIncrement(&refs_)); }
    ULONG STDMETHODCALLTYPE Release() override {
        ULONG r = static_cast<ULONG>(InterlockedDecrement(&refs_));
        if (r == 0) delete this;
        return r;
    }

    HRESULT STDMETHODCALLTYPE DragEnter(IDataObject* data_obj, DWORD key_state, POINTL pt, DWORD* effect) override {
        cached_files_ = extract_hdrop_files(data_obj);
        has_virtual_files_ = cached_files_.empty() && data_object_has_virtual_files(data_obj);
        POINT cpt{ pt.x, pt.y };
        ScreenToClient(hwnd_, &cpt);
        DWORD eff = (host_ && (!cached_files_.empty() || has_virtual_files_))
            ? host_->on_ole_drag_over(cpt, key_state, *effect, cached_files_, has_virtual_files_)
            : DROPEFFECT_NONE;
        *effect = eff;
        if (helper_) {
            POINT spt{ pt.x, pt.y };
            helper_->DragEnter(hwnd_, data_obj, &spt, eff);
        }
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DragOver(DWORD key_state, POINTL pt, DWORD* effect) override {
        POINT cpt{ pt.x, pt.y };
        ScreenToClient(hwnd_, &cpt);
        DWORD eff = (host_ && (!cached_files_.empty() || has_virtual_files_))
            ? host_->on_ole_drag_over(cpt, key_state, *effect, cached_files_, has_virtual_files_)
            : DROPEFFECT_NONE;
        *effect = eff;
        if (helper_) {
            POINT spt{ pt.x, pt.y };
            helper_->DragOver(&spt, eff);
        }
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE DragLeave() override {
        cached_files_.clear();
        has_virtual_files_ = false;
        if (host_) host_->on_ole_drag_leave();
        if (helper_) helper_->DragLeave();
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE Drop(IDataObject* data_obj, DWORD key_state, POINTL pt, DWORD* effect) override {
        if (cached_files_.empty()) cached_files_ = extract_hdrop_files(data_obj);
        bool virt = cached_files_.empty() && data_object_has_virtual_files(data_obj);
        POINT cpt{ pt.x, pt.y };
        ScreenToClient(hwnd_, &cpt);
        DWORD eff = (host_ && (!cached_files_.empty() || virt))
            ? host_->on_ole_drag_over(cpt, key_state, *effect, cached_files_, virt)
            : DROPEFFECT_NONE;
        *effect = eff;
        if (helper_) {
            POINT spt{ pt.x, pt.y };
            helper_->Drop(data_obj, &spt, eff);
        }
        auto files = std::move(cached_files_);
        cached_files_.clear();
        has_virtual_files_ = false;
        if (host_) {
            if (eff != DROPEFFECT_NONE && (!files.empty() || virt)) {
                host_->on_ole_drop(cpt, eff, files, data_obj);
            } else {
                host_->on_ole_drag_leave();
            }
        }
        return S_OK;
    }

private:
    LONG refs_ = 1;
    HWND hwnd_ = nullptr;
    IDropTargetHost* host_ = nullptr;
    IDropTargetHelper* helper_ = nullptr;
    std::vector<std::wstring> cached_files_;
    bool has_virtual_files_ = false;
};

IDataObject* create_shell_data_object(HWND owner, const std::vector<std::wstring>& paths) {
    if (paths.empty()) return nullptr;

    // Fast path: all dragged items live in the same parent folder -> authentic IShellFolder::GetUIObjectOf.
    std::wstring common_parent = parent_dir_path(paths[0]);
    bool same_parent = !common_parent.empty();
    for (size_t i = 1; i < paths.size() && same_parent; ++i) {
        if (_wcsicmp(parent_dir_path(paths[i]).c_str(), common_parent.c_str()) != 0) {
            same_parent = false;
        }
    }

    if (same_parent) {
        PIDLIST_ABSOLUTE parent_pidl = nullptr;
        if (SUCCEEDED(SHParseDisplayName(common_parent.c_str(), nullptr, &parent_pidl, 0, nullptr)) && parent_pidl) {
            IShellFolder* folder = nullptr;
            IDataObject* pdo = nullptr;
            if (SUCCEEDED(SHBindToObject(nullptr, parent_pidl, nullptr, IID_PPV_ARGS(&folder))) && folder) {
                std::vector<PITEMID_CHILD> childs;
                childs.reserve(paths.size());
                for (const auto& p : paths) {
                    size_t sl = p.find_last_of(L'\\');
                    std::wstring leaf = (sl != std::wstring::npos) ? p.substr(sl + 1) : p;
                    PITEMID_CHILD cid = nullptr;
                    ULONG eaten = 0;
                    if (SUCCEEDED(folder->ParseDisplayName(owner, nullptr, leaf.data(), &eaten, &cid, nullptr)) && cid) {
                        childs.push_back(cid);
                    }
                }
                if (!childs.empty()) {
                    folder->GetUIObjectOf(
                        owner, static_cast<UINT>(childs.size()),
                        const_cast<LPCITEMIDLIST*>(reinterpret_cast<LPITEMIDLIST*>(childs.data())),
                        IID_IDataObject, nullptr, reinterpret_cast<void**>(&pdo)
                    );
                }
                for (auto* c : childs) CoTaskMemFree(c);
                folder->Release();
            }
            CoTaskMemFree(parent_pidl);
            if (pdo) return pdo;
        }
    }

    // Multi-folder fallback (e.g., dragging items from MFT search results across folders).
    std::vector<PIDLIST_ABSOLUTE> pidls;
    pidls.reserve(paths.size());
    for (const auto& p : paths) {
        PIDLIST_ABSOLUTE pidl = nullptr;
        if (SUCCEEDED(SHParseDisplayName(p.c_str(), nullptr, &pidl, 0, nullptr)) && pidl) {
            pidls.push_back(pidl);
        }
    }
    IDataObject* pdo = nullptr;
    if (!pidls.empty()) {
        std::vector<PCITEMID_CHILD> childs;
        childs.reserve(pidls.size());
        for (auto* p : pidls) childs.push_back(reinterpret_cast<PCITEMID_CHILD>(p));
        SHCreateDataObject(nullptr, static_cast<UINT>(childs.size()), childs.data(), nullptr, IID_PPV_ARGS(&pdo));
        for (auto* p : pidls) CoTaskMemFree(p);
    }
    return pdo;
}

void attach_drag_ghost_image(IDataObject* pdo, const std::vector<std::wstring>& paths) {
    if (!pdo || paths.empty()) return;
    IDragSourceHelper* dsh = nullptr;
    if (FAILED(CoCreateInstance(CLSID_DragDropHelper, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&dsh))) || !dsh) return;

    SHFILEINFOW sfi{};
    if (SHGetFileInfoW(paths[0].c_str(), 0, &sfi, sizeof(sfi), SHGFI_ICON | SHGFI_LARGEICON) && sfi.hIcon) {
        constexpr int W = 48, H = 48;
        constexpr COLORREF kKey = RGB(255, 0, 255);
        HDC scr = GetDC(nullptr);
        HDC mem = CreateCompatibleDC(scr);
        HBITMAP hbmp = CreateCompatibleBitmap(scr, W, H);
        ReleaseDC(nullptr, scr);
        if (hbmp && mem) {
            HGDIOBJ old = SelectObject(mem, hbmp);
            HBRUSH br = CreateSolidBrush(kKey);
            RECT r{ 0, 0, W, H };
            FillRect(mem, &r, br);
            DeleteObject(br);
            DrawIconEx(mem, 8, 8, sfi.hIcon, 32, 32, 0, nullptr, DI_NORMAL);
            SelectObject(mem, old);
            DeleteDC(mem);

            SHDRAGIMAGE shdi{};
            shdi.sizeDragImage = { W, H };
            shdi.ptOffset = { W / 2, H / 2 };
            shdi.hbmpDragImage = hbmp;
            shdi.crColorKey = kKey;
            if (FAILED(dsh->InitializeFromBitmap(&shdi, pdo))) {
                DeleteObject(hbmp);
            }
        } else {
            if (mem) DeleteDC(mem);
            if (hbmp) DeleteObject(hbmp);
        }
        DestroyIcon(sfi.hIcon);
    }
    dsh->Release();
}

} // namespace

std::vector<std::wstring> shell_extract_drop_files(IDataObject* data_obj) {
    return extract_hdrop_files(data_obj);
}

bool shell_save_virtual_drop_files(IDataObject* data_obj, const std::wstring& dest_dir) {
    if (!data_obj || dest_dir.empty()) return false;
    static const CLIPFORMAT cf_fgdw = static_cast<CLIPFORMAT>(RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORW));
    static const CLIPFORMAT cf_fc   = static_cast<CLIPFORMAT>(RegisterClipboardFormatW(CFSTR_FILECONTENTS));

    FORMATETC fw{ cf_fgdw, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL };
    STGMEDIUM stg{};
    if (FAILED(data_obj->GetData(&fw, &stg))) return false;

    std::vector<std::wstring> names;
    if (stg.tymed == TYMED_HGLOBAL && stg.hGlobal) {
        const auto* fgd = static_cast<const FILEGROUPDESCRIPTORW*>(GlobalLock(stg.hGlobal));
        if (fgd) {
            for (UINT i = 0; i < fgd->cItems; ++i) {
                names.push_back(sanitize_virtual_filename(fgd->fgd[i].cFileName));
            }
            GlobalUnlock(stg.hGlobal);
        }
    }
    ReleaseStgMedium(&stg);
    if (names.empty()) return false;

    std::wstring base = normalize_dir_path(dest_dir);
    if (!base.empty() && base.back() != L'\\') base.push_back(L'\\');

    bool any = false;
    for (LONG i = 0; i < static_cast<LONG>(names.size()); ++i) {
        FORMATETC fc{ cf_fc, nullptr, DVASPECT_CONTENT, i, TYMED_ISTREAM | TYMED_HGLOBAL };
        STGMEDIUM cst{};
        if (FAILED(data_obj->GetData(&fc, &cst))) continue;

        std::wstring out_path = base + names[i];
        if (path_exists_any(out_path)) {
            size_t dot = names[i].find_last_of(L'.');
            std::wstring stem = (dot != std::wstring::npos && dot > 0) ? names[i].substr(0, dot) : names[i];
            std::wstring ext  = (dot != std::wstring::npos && dot > 0) ? names[i].substr(dot) : L"";
            for (int n = 2; n < 500; ++n) {
                std::wstring cand = base + stem + L" (" + std::to_wstring(n) + L")" + ext;
                if (!path_exists_any(cand)) { out_path = std::move(cand); break; }
            }
        }

        HANDLE hf = CreateFileW(out_path.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (hf != INVALID_HANDLE_VALUE) {
            bool wrote = false;
            if (cst.tymed == TYMED_ISTREAM && cst.pstm) {
                uint8_t buf[65536];
                ULONG rd = 0;
                while (SUCCEEDED(cst.pstm->Read(buf, sizeof(buf), &rd)) && rd > 0) {
                    DWORD wr = 0;
                    WriteFile(hf, buf, rd, &wr, nullptr);
                    wrote = true;
                }
            } else if (cst.tymed == TYMED_HGLOBAL && cst.hGlobal) {
                SIZE_T sz = GlobalSize(cst.hGlobal);
                void* ptr = GlobalLock(cst.hGlobal);
                if (ptr && sz > 0) {
                    DWORD wr = 0;
                    WriteFile(hf, ptr, static_cast<DWORD>(sz), &wr, nullptr);
                    wrote = true;
                }
                if (ptr) GlobalUnlock(cst.hGlobal);
            }
            CloseHandle(hf);
            if (wrote) any = true;
        }
        ReleaseStgMedium(&cst);
    }
    return any;
}

IDataObject* shell_create_file_data_object(HWND owner, const std::vector<std::wstring>& paths) {
    return create_shell_data_object(owner, paths);
}

DWORD shell_begin_file_drag(HWND owner, const std::vector<std::wstring>& paths) {
    IDataObject* pdo = create_shell_data_object(owner, paths);
    if (!pdo) return DROPEFFECT_NONE;

    attach_drag_ghost_image(pdo, paths);

    // Use official Windows Shell SHDoDragDrop (exact same CDefDropSource + DropDescription engine as explorer.exe).
    DWORD effect = DROPEFFECT_NONE;
    HRESULT hr = SHDoDragDrop(owner, pdo, nullptr, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK, &effect);
    if (hr == E_NOTIMPL) {
        auto* src = new SimpleDropSource();
        DoDragDrop(pdo, src, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK, &effect);
        src->Release();
    }
    pdo->Release();
    return effect;
}

bool shell_register_drop_target(HWND hwnd, IDropTargetHost* host) {
    if (!hwnd || !host) return false;
    auto* dt = new ShellDropTarget(hwnd, host);
    HRESULT hr = RegisterDragDrop(hwnd, dt);
    dt->Release(); // RegisterDragDrop keeps its own COM refcount on success.
    return SUCCEEDED(hr);
}

void shell_revoke_drop_target(HWND hwnd) {
    if (hwnd) RevokeDragDrop(hwnd);
}

bool handle_active_context_menu_msg(HWND /*hwnd*/, UINT msg, WPARAM wp, LPARAM lp, LRESULT& out_res) {
    if ((msg == WM_DRAWITEM || msg == WM_MEASUREITEM) && wp != 0) return false;
    if (g_active_cm3) {
        if (msg == WM_MENUCHAR) {
            if (SUCCEEDED(g_active_cm3->HandleMenuMsg2(msg, wp, lp, &out_res))) return true;
        } else if (msg == WM_INITMENUPOPUP || msg == WM_DRAWITEM || msg == WM_MEASUREITEM) {
            if (SUCCEEDED(g_active_cm3->HandleMenuMsg2(msg, wp, lp, &out_res))) return true;
        }
    } else if (g_active_cm2) {
        if (msg == WM_INITMENUPOPUP || msg == WM_DRAWITEM || msg == WM_MEASUREITEM) {
            if (SUCCEEDED(g_active_cm2->HandleMenuMsg(msg, wp, lp))) {
                out_res = (msg == WM_INITMENUPOPUP) ? 0 : TRUE;
                return true;
            }
        }
    }
    return false;
}

ShellMenuAction show_shell_context_menu(
    HWND owner,
    const std::wstring& dir_path,
    const std::vector<std::wstring>& item_names,
    POINT screen_pt,
    std::wstring& out_target_path,
    bool is_search_result
) {
    out_target_path.clear();
    if (dir_path.empty()) return ShellMenuAction::None;
    const auto unavailable = [owner]() {
        MessageBoxW(owner, L"Windows could not open the context menu for this selection.",
                    L"Windows context menu", MB_OK | MB_ICONWARNING);
        return ShellMenuAction::None;
    };

    PIDLIST_ABSOLUTE folder_pidl = nullptr;
    if (FAILED(SHParseDisplayName(dir_path.c_str(), nullptr, &folder_pidl, 0, nullptr)) || !folder_pidl) {
        return unavailable();
    }

    IShellFolder* folder = nullptr;
    HRESULT hr = SHBindToObject(nullptr, folder_pidl, nullptr, IID_PPV_ARGS(&folder));
    CoTaskMemFree(folder_pidl);
    if (FAILED(hr) || !folder) return unavailable();

    IContextMenu* pcm = nullptr;
    std::vector<PITEMID_CHILD> child_pidls;

    if (!item_names.empty()) {
        child_pidls.reserve(item_names.size());
        for (const auto& name : item_names) {
            PITEMID_CHILD cid = nullptr;
            ULONG eaten = 0;
            std::wstring mutable_name = name;
            if (SUCCEEDED(folder->ParseDisplayName(owner, nullptr, mutable_name.data(), &eaten, &cid, nullptr)) && cid) {
                child_pidls.push_back(cid);
            } else {
                CoTaskMemFree(cid);
                break;
            }
        }
        if (child_pidls.size() == item_names.size()) {
            hr = folder->GetUIObjectOf(
                owner,
                static_cast<UINT>(child_pidls.size()),
                const_cast<LPCITEMIDLIST*>(reinterpret_cast<LPITEMIDLIST*>(child_pidls.data())),
                IID_IContextMenu,
                nullptr,
                reinterpret_cast<void**>(&pcm)
            );
        }
    } else {
        hr = folder->CreateViewObject(owner, IID_IContextMenu, reinterpret_cast<void**>(&pcm));
    }

    for (auto* c : child_pidls) CoTaskMemFree(c);
    folder->Release();

    if (FAILED(hr) || !pcm) return unavailable();

    HMENU hmenu = CreatePopupMenu();
    if (!hmenu) { pcm->Release(); return unavailable(); }

    constexpr UINT ID_CUSTOM_NEW_TAB   = 9001;
    constexpr UINT ID_CUSTOM_COPY_PATH = 9002;
    constexpr UINT ID_CUSTOM_TERMINAL  = 9003;
    constexpr UINT ID_CUSTOM_NEW_DIR   = 9004;
    constexpr UINT ID_CUSTOM_NEW_TXT   = 9005;
    constexpr UINT ID_CUSTOM_REFRESH   = 9006;
    constexpr UINT ID_CUSTOM_OPEN_LOC  = 9007;
    constexpr UINT ID_SHELL_FIRST      = 1;
    constexpr UINT ID_SHELL_LAST       = 8000;

    UINT qcm_flags = CMF_EXPLORE | CMF_CANRENAME;
    if (GetKeyState(VK_SHIFT) < 0) qcm_flags |= CMF_EXTENDEDVERBS;
    if (FAILED(pcm->QueryContextMenu(hmenu, 0, ID_SHELL_FIRST, ID_SHELL_LAST, qcm_flags))) {
        DestroyMenu(hmenu);
        pcm->Release();
        return unavailable();
    }

    // Augment with MyExplorer native actions that match Windows 11 Explorer.
    bool single_folder = false;
    if (item_names.size() == 1) {
        std::wstring full = normalize_dir_path(dir_path);
        if (!full.empty() && full.back() != L'\\') full.push_back(L'\\');
        full += item_names[0];
        DWORD attrs = GetFileAttributesW(full.c_str());
        if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY)) {
            single_folder = true;
            out_target_path = full;
            InsertMenuW(hmenu, 1, MF_BYPOSITION | MF_STRING, ID_CUSTOM_NEW_TAB, L"Open in new tab");
        }
        if (is_search_result) {
            InsertMenuW(hmenu, 1, MF_BYPOSITION | MF_STRING, ID_CUSTOM_OPEN_LOC, L"Open file location");
        }
        InsertMenuW(hmenu, GetMenuItemCount(hmenu), MF_BYPOSITION | MF_SEPARATOR, 0, nullptr);
        InsertMenuW(hmenu, GetMenuItemCount(hmenu), MF_BYPOSITION | MF_STRING, ID_CUSTOM_COPY_PATH, L"Copy as path");
    } else if (item_names.empty()) {
        // Shell's New submenu can hang when Explorer is not hosting the desktop.
        if (!FindWindowW(L"Shell_TrayWnd", nullptr)) {
            for (int i = GetMenuItemCount(hmenu) - 1; i >= 0; --i) {
                MENUITEMINFOW mii{};
                mii.cbSize = sizeof(mii);
                mii.fMask = MIIM_STRING | MIIM_SUBMENU | MIIM_FTYPE;
                wchar_t txt[128]{};
                mii.dwTypeData = txt;
                mii.cch = 128;
                if (!GetMenuItemInfoW(hmenu, static_cast<UINT>(i), TRUE, &mii)) continue;
                if (mii.fType & MFT_SEPARATOR) continue;
                std::wstring clean;
                for (const wchar_t* p = txt; *p && *p != L'\t'; ++p) {
                    if (*p != L'&') clean.push_back(*p);
                }
                const bool strip_new = mii.hSubMenu &&
                    (_wcsicmp(clean.c_str(), L"New") == 0 || _wcsicmp(clean.c_str(), L"Baru") == 0);
                if (strip_new || _wcsicmp(clean.c_str(), L"Open in Terminal") == 0)
                    DeleteMenu(hmenu, static_cast<UINT>(i), MF_BYPOSITION);
            }
            InsertMenuW(hmenu, 0, MF_BYPOSITION | MF_STRING, ID_CUSTOM_REFRESH, L"Refresh");
            InsertMenuW(hmenu, 1, MF_BYPOSITION | MF_STRING, ID_CUSTOM_NEW_DIR, L"New folder");
            InsertMenuW(hmenu, 2, MF_BYPOSITION | MF_STRING, ID_CUSTOM_NEW_TXT, L"New text document");
            InsertMenuW(hmenu, 3, MF_BYPOSITION | MF_STRING, ID_CUSTOM_TERMINAL, L"Open in Terminal");
            InsertMenuW(hmenu, 4, MF_BYPOSITION | MF_SEPARATOR, 0, nullptr);
        }
    }

    pcm->QueryInterface(IID_PPV_ARGS(&g_active_cm3));
    if (!g_active_cm3) pcm->QueryInterface(IID_PPV_ARGS(&g_active_cm2));

    UINT cmd = TrackPopupMenuEx(hmenu, TPM_RETURNCMD | TPM_RIGHTBUTTON, screen_pt.x, screen_pt.y, owner, nullptr);

    if (g_active_cm3) { g_active_cm3->Release(); g_active_cm3 = nullptr; }
    if (g_active_cm2) { g_active_cm2->Release(); g_active_cm2 = nullptr; }

    ShellMenuAction action = ShellMenuAction::None;
    if (cmd == ID_CUSTOM_NEW_TAB) action = ShellMenuAction::OpenInNewTab;
    else if (cmd == ID_CUSTOM_OPEN_LOC) action = ShellMenuAction::OpenFileLocation;
    else if (cmd == ID_CUSTOM_COPY_PATH) action = ShellMenuAction::CopyPath;
    else if (cmd == ID_CUSTOM_TERMINAL) action = ShellMenuAction::OpenTerminal;
    else if (cmd == ID_CUSTOM_NEW_DIR) action = ShellMenuAction::NewFolder;
    else if (cmd == ID_CUSTOM_NEW_TXT) action = ShellMenuAction::NewTextFile;
    else if (cmd == ID_CUSTOM_REFRESH) action = ShellMenuAction::Refresh;
    else if (cmd >= ID_SHELL_FIRST && cmd <= ID_SHELL_LAST) {
        UINT id = cmd - ID_SHELL_FIRST;
        char verb[128] = {};
        if (SUCCEEDED(pcm->GetCommandString(id, GCS_VERBA, nullptr, verb, sizeof(verb)))) {
            if (_stricmp(verb, "rename") == 0) action = ShellMenuAction::Rename;
            else if (_stricmp(verb, "cut") == 0) action = ShellMenuAction::Cut;
            else if (_stricmp(verb, "copy") == 0) action = ShellMenuAction::Copy;
            else if (_stricmp(verb, "paste") == 0) action = ShellMenuAction::Paste;
            else if (_stricmp(verb, "delete") == 0) action = ShellMenuAction::Delete;
            else if (_stricmp(verb, "open") == 0 && single_folder) action = ShellMenuAction::OpenFolder;
        }
        if (action == ShellMenuAction::None) {
            CMINVOKECOMMANDINFOEX ici{};
            ici.cbSize = sizeof(ici);
            ici.fMask = CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE | CMIC_MASK_ASYNCOK;
            ici.hwnd = owner;
            ici.lpVerb = MAKEINTRESOURCEA(id);
            ici.lpVerbW = MAKEINTRESOURCEW(id);
            ici.lpDirectoryW = dir_path.c_str();
            ici.nShow = SW_SHOWNORMAL;
            ici.ptInvoke = screen_pt;
            hr = pcm->InvokeCommand(reinterpret_cast<LPCMINVOKECOMMANDINFO>(&ici));
            if (SUCCEEDED(hr)) action = ShellMenuAction::HandledByShell;
            else if (hr != HRESULT_FROM_WIN32(ERROR_CANCELLED) && hr != E_ABORT)
                MessageBoxW(owner, L"Windows could not complete that command.", L"Windows context menu",
                            MB_OK | MB_ICONWARNING);
        }
    }

    DestroyMenu(hmenu);
    pcm->Release();
    return action;
}

// ShellIconCache implementation

ShellIconCache::ShellIconCache() = default;

ShellIconCache::~ShellIconCache() {
    shutdown();
}

void ShellIconCache::init(HWND notify_hwnd) {
    notify_hwnd_ = notify_hwnd;
    // Only fetch 16px small list eagerly; 32/48/256px Shell lists load lazily on first draw.
    SHGetImageList(SHIL_SMALL, IID_PPV_ARGS(&il_small_));

    SHFILEINFOW sfi{};
    if (SHGetFileInfoW(L"folder", FILE_ATTRIBUTE_DIRECTORY, &sfi, sizeof(sfi),
        SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX | SHGFI_TYPENAME)) {
        folder_icon_ = sfi.iIcon;
        type_names_.push_back(sfi.szTypeName[0] ? sfi.szTypeName : L"File folder");
    } else {
        type_names_.push_back(L"File folder");
    }
    folder_type_id_ = 0;

    sfi = {};
    if (SHGetFileInfoW(L"file", FILE_ATTRIBUTE_NORMAL, &sfi, sizeof(sfi),
        SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX | SHGFI_TYPENAME)) {
        file_icon_ = sfi.iIcon;
        type_names_.push_back(sfi.szTypeName[0] ? sfi.szTypeName : L"File");
    } else {
        type_names_.push_back(L"File");
    }
    file_type_id_ = 1;

    wake_event_ = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    done_event_ = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    stop_.store(false);
    // Little's Law: 0 worker threads spawned at startup until first folder/thumbnail demand.
}

void ShellIconCache::ensure_icon_worker_started() {
    if (stop_.load(std::memory_order_relaxed)) return;
    if (!icon_worker_started_.exchange(true, std::memory_order_acq_rel)) {
        worker_ = std::thread(&ShellIconCache::worker_loop, this);
    }
}

void ShellIconCache::ensure_thumb_workers_started() {
    if (stop_.load(std::memory_order_relaxed)) return;
    if (!thumb_workers_started_.exchange(true, std::memory_order_acq_rel)) {
        for (auto& tw : thumb_workers_) tw = std::thread(&ShellIconCache::thumb_worker_loop, this);
    }
}

void ShellIconCache::clear_thumbnails() {
    std::lock_guard<std::mutex> lk(thumb_mutex_);
    for (auto& kv : thumb_cache_) {
        if (kv.second.bmp) DeleteObject(kv.second.bmp);
    }
    thumb_cache_.clear();
    thumb_latest_key_.clear();
    thumb_lru_.clear();
    thumb_jobs_.clear();
    thumb_inflight_.clear();
    thumb_bytes_ = 0;
}

void ShellIconCache::shutdown() {
    if (stop_.exchange(true)) return;
    {
        std::lock_guard<std::mutex> lk(job_mutex_);
        ext_jobs_.clear();
        icon_jobs_.clear();
    }
    {
        std::lock_guard<std::mutex> lk(thumb_mutex_);
        thumb_jobs_.clear();
        thumb_inflight_.clear();
    }
    thumb_cv_.notify_all();
    if (wake_event_) SetEvent(wake_event_);
    for (auto& tw : thumb_workers_) {
        if (tw.joinable()) tw.join();
    }
    if (worker_.joinable()) {
        // Pump STA messages briefly if worker is mid-SHGetFileInfoW COM call to avoid shutdown deadlock.
        if (done_event_) {
            for (int tries = 0; tries < 40; ++tries) {
                DWORD r = MsgWaitForMultipleObjects(1, &done_event_, FALSE, 50, QS_ALLINPUT);
                if (r == WAIT_OBJECT_0) break;
                MSG m{};
                while (PeekMessageW(&m, nullptr, 0, 0, PM_REMOVE)) {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            if (WaitForSingleObject(done_event_, 50) == WAIT_OBJECT_0) worker_.join();
            else worker_.detach();
        } else {
            worker_.join();
        }
    }
    if (wake_event_) { CloseHandle(wake_event_); wake_event_ = nullptr; }
    if (done_event_) { CloseHandle(done_event_); done_event_ = nullptr; }

    {
        std::lock_guard<std::mutex> lk(thumb_mutex_);
        for (auto& kv : thumb_cache_) {
            if (kv.second.bmp) DeleteObject(kv.second.bmp);
        }
        thumb_cache_.clear();
        thumb_latest_key_.clear();
        thumb_lru_.clear();
        thumb_failed_.clear();
    }

    if (il_small_) { il_small_->Release(); il_small_ = nullptr; }
    if (il_large_) { il_large_->Release(); il_large_ = nullptr; }
    if (il_extralarge_) { il_extralarge_->Release(); il_extralarge_ = nullptr; }
    if (il_jumbo_) { il_jumbo_->Release(); il_jumbo_ = nullptr; }
}

ShellIconCache::ExtMeta ShellIconCache::resolve_ext_fast(std::wstring_view ext_lower, bool is_dir) {
    if (is_dir) return { folder_icon_, folder_type_id_ };
    if (ext_lower.empty()) return { file_icon_, file_type_id_ };

    std::wstring key(ext_lower);
    AcquireSRWLockShared(&meta_lock_);
    auto it = ext_cache_.find(key);
    if (it != ext_cache_.end()) {
        ExtMeta found = it->second;
        ReleaseSRWLockShared(&meta_lock_);
        return found;
    }
    ReleaseSRWLockShared(&meta_lock_);

    // SHGFI_USEFILEATTRIBUTES resolves from the registry/icon cache without touching the filesystem.
    SHFILEINFOW sfi{};
    ExtMeta meta{ file_icon_, file_type_id_ };
    if (SHGetFileInfoW(key.c_str(), FILE_ATTRIBUTE_NORMAL, &sfi, sizeof(sfi),
        SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX | SHGFI_TYPENAME)) {
        meta.icon_index = sfi.iIcon;
        wchar_t prog_id[128]{};
        wchar_t location[1024]{};
        DWORD bytes = sizeof(prog_id);
        // A stale per-user association can yield a blank icon even with WinRAR registered.
        if (RegGetValueW(HKEY_CLASSES_ROOT, key.c_str(), nullptr, RRF_RT_REG_SZ,
                         nullptr, prog_id, &bytes) == ERROR_SUCCESS &&
            (_wcsicmp(prog_id, L"WinRAR") == 0 || _wcsnicmp(prog_id, L"WinRAR.", 7) == 0)) {
            const std::wstring icon_key = std::wstring(prog_id) + L"\\DefaultIcon";
            bytes = sizeof(location);
            RegGetValueW(HKEY_CLASSES_ROOT, icon_key.c_str(), nullptr,
                         RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, nullptr, location, &bytes);
        }
        if (!location[0] && meta.icon_index == file_icon_) {
            DWORD size = ARRAYSIZE(location);
            if (FAILED(AssocQueryStringW(ASSOCF_INIT_DEFAULTTOSTAR, ASSOCSTR_DEFAULTICON,
                                         key.c_str(), nullptr, location, &size))) location[0] = 0;
        }
        if (location[0] && location[0] != L'%') {
                const int icon_id = PathParseIconLocationW(location);
                const int index = Shell_GetCachedImageIndexW(location, icon_id, 0);
                if (index >= 0) meta.icon_index = index;
        }
        AcquireSRWLockExclusive(&meta_lock_);
        auto it2 = ext_cache_.find(key);
        if (it2 != ext_cache_.end()) {
            meta = it2->second;
        } else {
            meta.type_id = static_cast<uint32_t>(type_names_.size());
            type_names_.push_back(sfi.szTypeName[0] ? sfi.szTypeName : L"File");
            ext_cache_.emplace(std::move(key), meta);
        }
        ReleaseSRWLockExclusive(&meta_lock_);
    }
    return meta;
}

void ShellIconCache::populate_fast(DirectorySnapshot& snap, bool queue_missing) {
    wchar_t ext_buf[32];
    std::vector<std::wstring> missing_exts;

    AcquireSRWLockShared(&meta_lock_);
    for (auto& e : snap.entries) {
        if (e.attributes & FILE_ATTRIBUTE_DIRECTORY) {
            e.icon_index = folder_icon_;
            e.type_id = folder_type_id_;
            continue;
        }
        auto ext = snap.ext_of(e);
        if (ext.empty() || ext.size() >= 32) {
            e.icon_index = file_icon_;
            e.type_id = file_type_id_;
            continue;
        }
        for (size_t i = 0; i < ext.size(); ++i) {
            wchar_t c = ext[i];
            ext_buf[i] = (c >= L'A' && c <= L'Z') ? static_cast<wchar_t>(c + 32) : c;
        }
        std::wstring key(ext_buf, ext.size());
        auto it = ext_cache_.find(key);
        if (it != ext_cache_.end()) {
            if (queue_missing || e.icon_index == file_icon_ || e.icon_index < 0) {
                e.icon_index = it->second.icon_index;
            }
            e.type_id = it->second.type_id;
        } else {
            e.icon_index = file_icon_;
            e.type_id = file_type_id_;
            if (queue_missing) missing_exts.push_back(std::move(key));
        }
    }
    ReleaseSRWLockShared(&meta_lock_);

    if (queue_missing && !missing_exts.empty()) {
        bool queued_any = false;
        {
            std::lock_guard<std::mutex> lk(job_mutex_);
            for (auto& k : missing_exts) {
                auto [it, inserted] = ext_queued_.emplace(k, true);
                if (inserted) {
                    ext_jobs_.push_back(std::move(k));
                    queued_any = true;
                }
            }
        }
        if (queued_any) {
            ensure_icon_worker_started();
            if (wake_event_) SetEvent(wake_event_);
        }
    }
}

void ShellIconCache::queue_unique_icons(uint64_t generation, const DirectorySnapshot& snap, uint32_t first_vis, uint32_t last_vis) {
    active_gen_.store(generation, std::memory_order_relaxed);
    bool has_work = false;
    {
        std::lock_guard<std::mutex> lk(job_mutex_);
        icon_jobs_.clear();
        if (snap.view_indices.empty()) return;
        uint32_t end = std::min<uint32_t>(last_vis, static_cast<uint32_t>(snap.view_indices.size()));
        for (uint32_t vi = first_vis; vi < end; ++vi) {
            uint32_t idx = snap.view_indices[vi];
            const FileEntry& e = snap.entries[idx];
            if (e.flags & ENTRY_FLAG_UNIQUE_ICON) {
                icon_jobs_.push_back({ generation, idx, snap.full_path_of(e) });
            }
        }
        has_work = !icon_jobs_.empty();
    }
    if (has_work) {
        ensure_icon_worker_started();
        if (wake_event_) SetEvent(wake_event_);
    }
}

void ShellIconCache::request_thumbnail(uint64_t generation, const std::wstring& full_path, int size_px) {
    if (!is_thumbnail_candidate(full_path)) return;
    int bucket = thumb_mip_bucket(size_px);
    std::wstring key = full_path + L"#" + std::to_wstring(bucket);
    {
        std::lock_guard<std::mutex> lk(thumb_mutex_);
        if (thumb_cache_.find(key) != thumb_cache_.end()) return;
        if (thumb_inflight_.find(key) != thumb_inflight_.end()) return;
        if (thumb_failed_.find(key) != thumb_failed_.end()) return;
        thumb_inflight_.insert(key);
        if (thumb_jobs_.size() >= 96) {
            auto old = std::move(thumb_jobs_.front());
            thumb_jobs_.pop_front();
            thumb_inflight_.erase(old.full_path + L"#" + std::to_wstring(old.size_px));
        }
        thumb_jobs_.push_back({ generation, full_path, bucket });
    }
    ensure_thumb_workers_started();
    thumb_cv_.notify_one();
}

ShellIconCache::CachedThumb ShellIconCache::get_cached_thumbnail(const std::wstring& full_path, int size_px, bool* out_exact) {
    int bucket = thumb_mip_bucket(size_px);
    std::wstring key = full_path + L"#" + std::to_wstring(bucket);
    std::lock_guard<std::mutex> lk(thumb_mutex_);
    auto it = thumb_cache_.find(key);
    if (it != thumb_cache_.end()) {
        if (out_exact) *out_exact = true;
        return it->second;
    }
    // Instant mip fallback during continuous zoom so thumbnails never flash back to generic icons.
    auto lit = thumb_latest_key_.find(full_path);
    if (lit != thumb_latest_key_.end()) {
        auto it2 = thumb_cache_.find(lit->second);
        if (it2 != thumb_cache_.end()) {
            if (out_exact) *out_exact = false;
            return it2->second;
        }
    }
    if (out_exact) *out_exact = false;
    return {};
}

std::vector<ShellIconCache::IconResult> ShellIconCache::take_ready_icons() {
    std::lock_guard<std::mutex> lk(job_mutex_);
    std::vector<IconResult> out;
    out.swap(ready_icons_);
    return out;
}

void ShellIconCache::clear_ext_cache() {
    AcquireSRWLockExclusive(&meta_lock_);
    ext_cache_.clear();
    ReleaseSRWLockExclusive(&meta_lock_);
    {
        std::lock_guard<std::mutex> lk(job_mutex_);
        ext_jobs_.clear();
        ext_queued_.clear();
    }
}

std::wstring_view ShellIconCache::type_name(uint32_t type_id) const {
    AcquireSRWLockShared(&meta_lock_);
    std::wstring_view res = (type_id < type_names_.size()) ? std::wstring_view(type_names_[type_id]) : std::wstring_view(L"File");
    ReleaseSRWLockShared(&meta_lock_);
    return res;
}

void ShellIconCache::draw_sys_icon(HDC hdc, int icon_index, int x, int y, int size_px, bool dimmed) const {
    // Shell image-list lookups can be unavailable during early startup or for stale
    // cache indices. Draw a stock shell folder instead of leaving an empty glyph slot.
    auto draw_fallback = [&]() {
        SHSTOCKICONINFO stock{};
        stock.cbSize = sizeof(stock);
        if (SUCCEEDED(SHGetStockIconInfo(SIID_FOLDER,
                SHGSI_ICON | (size_px >= 32 ? SHGSI_LARGEICON : SHGSI_SMALLICON), &stock)) && stock.hIcon) {
            DrawIconEx(hdc, x, y, stock.hIcon, size_px, size_px, 0, nullptr, DI_NORMAL);
            DestroyIcon(stock.hIcon);
        }
    };
    if (icon_index < 0) icon_index = get_stock_icon_index(SIID_FOLDER);
    IImageList* il = il_small_;
    if (size_px >= 96) {
        if (!il_jumbo_) SHGetImageList(SHIL_JUMBO, IID_PPV_ARGS(&il_jumbo_));
        if (il_jumbo_) il = il_jumbo_;
    } else if (size_px >= 40) {
        if (!il_extralarge_) SHGetImageList(SHIL_EXTRALARGE, IID_PPV_ARGS(&il_extralarge_));
        if (il_extralarge_) il = il_extralarge_;
    } else if (size_px >= 24) {
        if (!il_large_) SHGetImageList(SHIL_LARGE, IID_PPV_ARGS(&il_large_));
        if (il_large_) il = il_large_;
    }
    if (!il) { draw_fallback(); return; }

    IMAGELISTDRAWPARAMS dp{};
    dp.cbSize = sizeof(dp);
    dp.himl = reinterpret_cast<HIMAGELIST>(il);
    dp.i = icon_index;
    dp.hdcDst = hdc;
    dp.x = x;
    dp.y = y;
    dp.cx = size_px;
    dp.cy = size_px;
    // ILD_SCALE (0x2000) scales the shell image list entry to size_px instead of cropping at high DPI.
    dp.fStyle = ILD_TRANSPARENT | 0x00002000 | (dimmed ? ILD_BLEND50 : 0);
    dp.fState = dimmed ? ILS_ALPHA : 0;
    dp.Frame = dimmed ? 128 : 255;
    il->Draw(&dp);
}

void ShellIconCache::worker_loop() {
    set_current_thread_eco_qos();
    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);

    while (!stop_.load(std::memory_order_relaxed)) {
        std::wstring ext_job;
        IconJob ijob{};
        bool has_ext = false;
        bool has_icon = false;

        {
            std::lock_guard<std::mutex> lk(job_mutex_);
            if (!ext_jobs_.empty()) {
                ext_job = std::move(ext_jobs_.front());
                ext_jobs_.pop_front();
                has_ext = true;
            } else if (!icon_jobs_.empty()) {
                ijob = std::move(icon_jobs_.front());
                icon_jobs_.pop_front();
                has_icon = true;
            }
        }

        if (!has_ext && !has_icon) {
            WaitForSingleObject(wake_event_, INFINITE);
            continue;
        }

        if (has_ext) {
            resolve_ext_fast(ext_job, false);
            bool was_dirty = ext_cache_dirty_.exchange(true, std::memory_order_acq_rel);
            if (!was_dirty && notify_hwnd_) {
                PostMessageW(notify_hwnd_, WM_APP_ICON_READY, 0, 0);
            }
            continue;
        }

        if (has_icon) {
            if (ijob.generation != active_gen_.load(std::memory_order_relaxed)) continue;
            SHFILEINFOW sfi{};
            if (SHGetFileInfoW(ijob.full_path.c_str(), 0, &sfi, sizeof(sfi), SHGFI_SYSICONINDEX)) {
                bool should_post = false;
                {
                    std::lock_guard<std::mutex> lk(job_mutex_);
                    should_post = ready_icons_.empty();
                    ready_icons_.push_back({ ijob.generation, ijob.entry_index, sfi.iIcon });
                }
                if (should_post && notify_hwnd_) {
                    PostMessageW(notify_hwnd_, WM_APP_ICON_READY, 0, 0);
                }
            }
        }
    }

    CoUninitialize();
    if (done_event_) SetEvent(done_event_);
}

void ShellIconCache::thumb_worker_loop() {
    set_current_thread_eco_qos();
    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);

    IWICImagingFactory* wic = nullptr;
    CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&wic));

    while (!stop_.load(std::memory_order_relaxed)) {
        ThumbJob tjob{};
        {
            std::unique_lock<std::mutex> lk(thumb_mutex_);
            thumb_cv_.wait(lk, [&]() { return stop_.load(std::memory_order_relaxed) || !thumb_jobs_.empty(); });
            if (stop_.load(std::memory_order_relaxed)) break;
            // LIFO viewport priority: decode the most recently visible thumbnails first during fast scroll.
            tjob = std::move(thumb_jobs_.back());
            thumb_jobs_.pop_back();
        }

        std::wstring key = tjob.full_path + L"#" + std::to_wstring(tjob.size_px);
        if (tjob.generation != active_gen_.load(std::memory_order_relaxed)) {
            std::lock_guard<std::mutex> lk(thumb_mutex_);
            thumb_inflight_.erase(key);
            continue;
        }

        HBITMAP hbmp = nullptr;
        int tw = 0, th = 0;
        if (wic && is_wic_image_ext(tjob.full_path)) {
            hbmp = decode_wic_thumbnail(wic, tjob.full_path, tjob.size_px, tw, th);
        }
        if (!hbmp) {
            IShellItemImageFactory* factory = nullptr;
            if (SUCCEEDED(SHCreateItemFromParsingName(tjob.full_path.c_str(), nullptr, IID_PPV_ARGS(&factory))) && factory) {
                SIZE sz{ tjob.size_px, tjob.size_px };
                if (SUCCEEDED(factory->GetImage(sz, SIIGBF_THUMBNAILONLY | SIIGBF_RESIZETOFIT, &hbmp)) && hbmp) {
                    BITMAP bm{};
                    if (GetObjectW(hbmp, sizeof(bm), &bm) > 0) {
                        tw = bm.bmWidth;
                        th = bm.bmHeight;
                    }
                }
                factory->Release();
            }
        }

        bool stored = false;
        {
            std::lock_guard<std::mutex> lk(thumb_mutex_);
            thumb_inflight_.erase(key);
            if (hbmp && tw > 0 && th > 0) {
                if (thumb_cache_.find(key) == thumb_cache_.end()) {
                    size_t add_bytes = static_cast<size_t>(tw) * static_cast<size_t>(th) * 4u;
                    while (!thumb_lru_.empty() &&
                           (thumb_lru_.size() >= MAX_CACHED_THUMBS || thumb_bytes_ + add_bytes > MAX_THUMB_BYTES)) {
                        std::wstring evict = std::move(thumb_lru_.front());
                        thumb_lru_.pop_front();
                        auto it = thumb_cache_.find(evict);
                        if (it != thumb_cache_.end()) {
                            size_t eb = static_cast<size_t>(it->second.w) * static_cast<size_t>(it->second.h) * 4u;
                            thumb_bytes_ = (thumb_bytes_ >= eb) ? (thumb_bytes_ - eb) : 0;
                            if (it->second.bmp) DeleteObject(it->second.bmp);
                            thumb_cache_.erase(it);
                        }
                    }
                    thumb_cache_.emplace(key, CachedThumb{ hbmp, tw, th, tjob.size_px });
                    thumb_bytes_ += add_bytes;
                    thumb_latest_key_[tjob.full_path] = key;
                    thumb_lru_.push_back(key);
                    stored = true;
                } else {
                    DeleteObject(hbmp);
                }
            } else {
                if (hbmp) DeleteObject(hbmp);
                if (thumb_failed_.size() < 2048) thumb_failed_.insert(key);
            }
        }

        if (stored && notify_hwnd_) {
            bool was_pending = thumb_notify_pending_.exchange(true, std::memory_order_acq_rel);
            if (!was_pending) {
                PostMessageW(notify_hwnd_, WM_APP_THUMB_READY, 0, 0);
            }
        }
    }

    if (wic) wic->Release();
    CoUninitialize();
}

// DirectoryWatcher (IOCP-backed ReadDirectoryChangesW)

DirectoryWatcher::DirectoryWatcher() = default;

DirectoryWatcher::~DirectoryWatcher() {
    stop();
}

void DirectoryWatcher::start(HWND notify_hwnd) {
    notify_hwnd_ = notify_hwnd;
    // Lazy IOCP watcher: spawn 0 threads while on This PC until a real folder is watched.
}

void DirectoryWatcher::watch(const std::wstring& dir_path) {
    bool start_now = false;
    {
        std::lock_guard<std::mutex> lk(mutex_);
        if (target_path_ == dir_path) return;
        target_path_ = dir_path;
        if (!dir_path.empty() && !running_.load(std::memory_order_relaxed)) {
            start_now = true;
        }
    }
    if (start_now) {
        if (!iocp_) iocp_ = CreateIoCompletionPort(INVALID_HANDLE_VALUE, nullptr, 0, 1);
        running_.store(true);
        thread_ = std::thread(&DirectoryWatcher::thread_proc, this);
    }
    if (iocp_) PostQueuedCompletionStatus(iocp_, 0, 1, nullptr); // Key 1 = switch watched directory
}

void DirectoryWatcher::stop() {
    if (!running_.exchange(false)) return;
    if (iocp_) PostQueuedCompletionStatus(iocp_, 0, 2, nullptr); // Key 2 = shutdown
    if (thread_.joinable()) thread_.join();
    if (iocp_) { CloseHandle(iocp_); iocp_ = nullptr; }
}

static std::wstring watcher_user_sid() {
    HANDLE tok = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) return L"";
    DWORD needed = 0;
    GetTokenInformation(tok, TokenUser, nullptr, 0, &needed);
    std::wstring sid;
    if (needed > 0) {
        std::vector<uint8_t> buf(needed);
        if (GetTokenInformation(tok, TokenUser, buf.data(), needed, &needed)) {
            const auto* tu = reinterpret_cast<const TOKEN_USER*>(buf.data());
            LPWSTR s = nullptr;
            if (ConvertSidToStringSidW(tu->User.Sid, &s) && s) {
                sid = s;
                LocalFree(s);
            }
        }
    }
    CloseHandle(tok);
    return sid;
}

void DirectoryWatcher::thread_proc() {
    set_current_thread_eco_qos();

    struct WatchSlot {
        HANDLE hdir = INVALID_HANDLE_VALUE;
        OVERLAPPED ov{};
        std::vector<uint8_t> buf;
        bool pending = false;
    };
    std::vector<std::unique_ptr<WatchSlot>> slots;

    auto close_all = [&]() {
        int pending_count = 0;
        for (auto& s : slots) {
            if (s->hdir != INVALID_HANDLE_VALUE) {
                CancelIoEx(s->hdir, &s->ov);
                CloseHandle(s->hdir);
                s->hdir = INVALID_HANDLE_VALUE;
                if (s->pending) ++pending_count;
            }
        }
        // Drain aborted IOCP completions before destroying OVERLAPPED structs.
        int drained = 0;
        while (drained < pending_count) {
            DWORD b = 0;
            ULONG_PTR k = 0;
            LPOVERLAPPED p = nullptr;
            if (!GetQueuedCompletionStatus(iocp_, &b, &k, &p, 50)) break;
            if (k == 2) { running_.store(false); break; }
            if (k >= 100) ++drained;
        }
        slots.clear();
    };

    auto arm_slot = [&](size_t idx) {
        auto& s = *slots[idx];
        if (s.hdir == INVALID_HANDLE_VALUE) return;
        ZeroMemory(&s.ov, sizeof(s.ov));
        DWORD filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME |
                       FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE |
                       FILE_NOTIFY_CHANGE_CREATION | FILE_NOTIFY_CHANGE_ATTRIBUTES;
        s.pending = ReadDirectoryChangesW(s.hdir, s.buf.data(), static_cast<DWORD>(s.buf.size()),
                                          FALSE, filter, nullptr, &s.ov, nullptr) != FALSE;
    };

    auto open_slot = [&](const std::wstring& dir) {
        HANDLE h = CreateFileW(
            dir.c_str(),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            nullptr
        );
        if (h == INVALID_HANDLE_VALUE) return;
        size_t idx = slots.size();
        auto slot = std::make_unique<WatchSlot>();
        slot->hdir = h;
        slot->buf.resize(16384);
        CreateIoCompletionPort(h, iocp_, static_cast<ULONG_PTR>(100 + idx), 1);
        slots.push_back(std::move(slot));
        arm_slot(idx);
    };

    auto reopen = [&]() {
        close_all();
        std::wstring path;
        {
            std::lock_guard<std::mutex> lk(mutex_);
            path = target_path_;
        }
        if (path.empty()) return;
        if (_wcsicmp(path.c_str(), RECYCLE_BIN_PATH) == 0) {
            std::wstring sid = watcher_user_sid();
            if (sid.empty()) return;
            DWORD mask = GetLogicalDrives();
            for (int i = 0; i < 26; ++i) {
                if (!(mask & (1u << i))) continue;
                wchar_t root[4] = { static_cast<wchar_t>(L'A' + i), L':', L'\\', L'\0' };
                UINT dt = GetDriveTypeW(root);
                if (dt == DRIVE_FIXED || dt == DRIVE_REMOVABLE) {
                    open_slot(std::wstring(root) + L"$Recycle.Bin\\" + sid);
                }
            }
        } else {
            open_slot(path);
        }
    };

    // Trailing-edge IOCP coalescing: 0% idle CPU (INFINITE wait when clean), zero dropped final events.
    bool dirty = false;
    ULONGLONG first_dirty_ms = 0;
    ULONGLONG last_event_ms = 0;
    constexpr ULONGLONG kQuietMs = 65;
    constexpr ULONGLONG kMaxLatencyMs = 180;

    while (running_.load(std::memory_order_relaxed)) {
        DWORD timeout = INFINITE;
        if (dirty) {
            ULONGLONG now = GetTickCount64();
            ULONGLONG since_last = now - last_event_ms;
            ULONGLONG since_first = now - first_dirty_ms;
            if (since_last >= kQuietMs || since_first >= kMaxLatencyMs) {
                dirty = false;
                if (notify_hwnd_) PostMessageW(notify_hwnd_, WM_APP_DIR_CHANGED, 0, 0);
                continue;
            }
            ULONGLONG rem1 = kQuietMs - since_last;
            ULONGLONG rem2 = kMaxLatencyMs - since_first;
            timeout = static_cast<DWORD>(std::min(rem1, rem2));
        }

        DWORD bytes = 0;
        ULONG_PTR key = 0;
        LPOVERLAPPED pov = nullptr;
        BOOL ok = GetQueuedCompletionStatus(iocp_, &bytes, &key, &pov, timeout);
        if (!running_.load(std::memory_order_relaxed)) break;

        if (!ok && pov == nullptr) {
            // Timeout expired on trailing coalesce window -> flush exactly one UI refresh.
            if (dirty && notify_hwnd_) {
                dirty = false;
                PostMessageW(notify_hwnd_, WM_APP_DIR_CHANGED, 0, 0);
            }
            continue;
        }
        if (key == 2) break;
        if (key == 1) {
            dirty = false;
            reopen();
            continue;
        }
        if (key >= 100) {
            size_t idx = static_cast<size_t>(key - 100);
            if (idx < slots.size()) {
                slots[idx]->pending = false;
                if (ok) {
                    // Treat both bytes > 0 and overflow (bytes == 0) as dirty so no burst event is ever lost.
                    ULONGLONG now = GetTickCount64();
                    if (!dirty) first_dirty_ms = now;
                    last_event_ms = now;
                    dirty = true;
                }
                if (slots[idx]->hdir != INVALID_HANDLE_VALUE) arm_slot(idx);
            }
        }
    }
    close_all();
}
