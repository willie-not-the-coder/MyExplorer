#include "explorer_window.hpp"

#include <commctrl.h>
#include <dwmapi.h>
#include <shellapi.h>
#include <windowsx.h>
#include <wincodec.h>
#include <unordered_map>

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <cwctype>
#include <fstream>
#include <sstream>

extern "C" uint32_t myexplorer_material_composite(uint32_t base, uint32_t tint, uint32_t amount, uint32_t mode, int32_t x, int32_t y) noexcept;

namespace {

enum CmdId : int {
    CMD_BACK = 100,
    CMD_FORWARD,
    CMD_UP,
    CMD_REFRESH,
    CMD_NEW,
    CMD_CUT,
    CMD_COPY,
    CMD_PASTE,
    CMD_RENAME,
    CMD_COPY_PATH,
    CMD_DELETE,
    CMD_SORT,
    CMD_VIEW,
    CMD_TERMINAL,
    CMD_DETAIL_PANE,
    CMD_STATUS_DETAILS,
    CMD_STATUS_LARGE_ICONS,
    CMD_EMPTY_RECYCLE,
    CMD_RESTORE_RECYCLE,
    CMD_DISK_ANALYZER,
    CMD_ZOOM_OUT,
    CMD_ZOOM_RESET,
    CMD_ZOOM_IN,
    CMD_SETTINGS
};

constexpr float ZOOM_MIN_DIP     = 44.0f;
constexpr float ZOOM_MAX_DIP     = 260.0f;
constexpr float ZOOM_DEFAULT_DIP = 96.0f;

inline bool is_icon_view_mode(ViewMode vm) noexcept {
    return vm == ViewMode::MediumIcons || vm == ViewMode::LargeIcons || vm == ViewMode::ExtraLargeIcons;
}

inline RECT rect_union_nonempty(const RECT& a, const RECT& b) noexcept {
    bool ea = (a.right <= a.left || a.bottom <= a.top);
    bool eb = (b.right <= b.left || b.bottom <= b.top);
    if (ea) return b;
    if (eb) return a;
    return { std::min(a.left, b.left), std::min(a.top, b.top),
             std::max(a.right, b.right), std::max(a.bottom, b.bottom) };
}

inline void invalidate_clamped(HWND hwnd, RECT r, const RECT& bounds, int pad) noexcept {
    if (!hwnd || r.right <= r.left || r.bottom <= r.top) return;
    InflateRect(&r, pad, pad);
    RECT clipped{};
    if (IntersectRect(&clipped, &r, &bounds)) {
        InvalidateRect(hwnd, &clipped, FALSE);
    }
}

constexpr int IDC_ADDR_EDIT   = 2001;
constexpr int IDC_SEARCH_EDIT = 2002;
constexpr int IDC_RENAME_EDIT = 2003;
constexpr UINT WM_APP_BEGIN_RENAME = WM_APP + 25;
constexpr UINT_PTR ANIM_TIMER_ID        = 101;
constexpr UINT_PTR IDLE_TRIM_TIMER_ID   = 103; // One-shot Denning Working Set trim (0 ms idle CPU)
constexpr UINT_PTR MFT_RECLAIM_TIMER_ID = 104; // One-shot MFT auto-reclaim after 60s search idle
constexpr UINT_PTR RENAME_HOLD_TIMER_ID = 105; // Long-press rename on a selected file or folder

enum SuperIconResource : UINT {
    IDR_SUPER_BACK = 301, IDR_SUPER_FORWARD, IDR_SUPER_UP, IDR_SUPER_DOWN,
    IDR_SUPER_PLUS, IDR_SUPER_MINUS, IDR_SUPER_COPY, IDR_SUPER_DELETE,
    IDR_SUPER_EDIT, IDR_SUPER_LINK, IDR_SUPER_SEARCH, IDR_SUPER_SETTINGS,
    IDR_SUPER_HOME, IDR_SUPER_SHARE, IDR_SUPER_PIN, IDR_SUPER_APPS,
    IDR_SUPER_ARCHIVE, IDR_SUPER_PACKAGE, IDR_SUPER_GRID, IDR_SUPER_LIST,
    IDR_SUPER_INFO, IDR_SUPER_CLOCK, IDR_SUPER_MENU, IDR_SUPER_FILTER,
    IDR_SUPER_TERMINAL, IDR_SUPER_DOCS, IDR_SUPER_SEND, IDR_SUPER_CHECK,
    IDR_SUPER_MORE, IDR_SUPER_VIEW_CLOSE, IDR_SUPER_VIEW_RELOAD,
    IDR_SUPER_CLIPBOARD, IDR_SUPER_SUN, IDR_SUPER_MOON,
    IDR_SUPER_ZOOM_IN, IDR_SUPER_ZOOM_OUT, IDR_SUPER_ANALYTICS,
    IDR_SUPER_RIGHT_CARET, IDR_SUPER_DOWN_CARET, IDR_SUPER_UP_CARET
};
constexpr wchar_t kSettingsRegKey[] = L"Software\\MyExplorer";
constexpr wchar_t kQuickAccessRegKey[] = L"Software\\MyExplorer\\QuickAccess";
constexpr wchar_t kFolderViewsRegKey[] = L"Software\\MyExplorer\\FolderViews";
constexpr wchar_t kLegacySettingsRegKey[] = L"Software\\MyExplorer";
constexpr wchar_t kLegacyQuickAccessRegKey[] = L"Software\\MyExplorer\\QuickAccess";
constexpr wchar_t kThisPcSessionToken[] = L"@MYEXPLORER_THIS_PC@";

inline bool is_this_pc_view(const TabState& t) noexcept {
    return !t.settings_view && t.path.empty() && !t.deep_search_active;
}

inline bool is_recycle_bin_view(const TabState& t) noexcept {
    return !t.deep_search_active && _wcsicmp(t.path.c_str(), RECYCLE_BIN_PATH) == 0;
}

inline bool is_disk_analyzer_view(const TabState& t) noexcept {
    return _wcsicmp(t.path.c_str(), DISK_ANALYZER_PATH) == 0;
}

inline bool pt_in(const RECT& r, POINT p) noexcept {
    return PtInRect(&r, p) != FALSE;
}

inline bool rects_intersect(const RECT& a, const RECT& b) noexcept {
    return !(a.right <= b.left || a.left >= b.right || a.bottom <= b.top || a.top >= b.bottom);
}

inline void fill_solid(HDC hdc, const RECT& r, COLORREF c) noexcept {
    // Stock GDI fast fill: zero CreateSolidBrush/DeleteObject handle churn.
    SetBkColor(hdc, c);
    ExtTextOutW(hdc, 0, 0, ETO_OPAQUE, &r, nullptr, 0, nullptr);
}

void apply_accent_palette(ThemeColors& theme, int index) noexcept {
    static constexpr COLORREF accents[] = {
        RGB(0, 120, 212), RGB(0, 153, 188), RGB(16, 124, 16),
        RGB(136, 23, 152), RGB(196, 43, 28), RGB(202, 80, 16),
        RGB(0, 99, 177), RGB(102, 102, 102)
    };
    const COLORREF accent = accents[std::clamp(index, 0, 7)];
    theme.accent = accent;
    theme.focus_ring = accent;
}

COLORREF material_surface_color(COLORREF base, const ThemeColors& theme, SurfaceMaterial material, int strength) noexcept {
    strength = std::clamp(strength, 1, 3);
    if (material == SurfaceMaterial::Solid) return base;
    COLORREF tint = RGB(232, 242, 255);
    unsigned amount = 0;
    switch (material) {
        case SurfaceMaterial::Glass:
            tint = theme.dark ? RGB(76, 105, 139) : RGB(224, 239, 255);
            amount = static_cast<unsigned>(8 + strength * 5);
            break;
        case SurfaceMaterial::Acrylic:
            tint = theme.dark ? RGB(34, 55, 82) : RGB(248, 251, 255);
            amount = static_cast<unsigned>(12 + strength * 6);
            break;
        default: return theme.sidebar_bg;
    }
    const uint32_t mode = material == SurfaceMaterial::Glass ? 1u : 2u;
    return static_cast<COLORREF>(myexplorer_material_composite(
        static_cast<uint32_t>(base), static_cast<uint32_t>(tint), amount, mode, 0, 0));
}

std::wstring folder_view_registry_key(const std::wstring& path) {
    // Stable FNV-1a key keeps arbitrary folder paths out of registry subkey syntax.
    uint64_t hash = 14695981039346656037ULL;
    for (wchar_t ch : path) {
        wchar_t folded = static_cast<wchar_t>(towupper(ch));
        hash ^= static_cast<uint16_t>(folded);
        hash *= 1099511628211ULL;
        hash ^= static_cast<uint16_t>(folded >> 8);
        hash *= 1099511628211ULL;
    }
    wchar_t suffix[24]{};
    swprintf_s(suffix, L"\\%016llX", static_cast<unsigned long long>(hash));
    return std::wstring(kFolderViewsRegKey) + suffix;
}

bool registry_read_dword(HKEY root, const wchar_t* key, const wchar_t* name, DWORD& value) {
    DWORD bytes = sizeof(value);
    return RegGetValueW(root, key, name, RRF_RT_REG_DWORD, nullptr, &value, &bytes) == ERROR_SUCCESS;
}


void draw_round_box(HDC hdc, const RECT& r, int radius, COLORREF fill, COLORREF border, bool has_border = true) {
    const int effective_radius = myexplorer_effective_corner_radius(radius);
    HGDIOBJ old_br = SelectObject(hdc, GetStockObject(DC_BRUSH));
    HGDIOBJ old_pen = SelectObject(hdc, GetStockObject(has_border ? DC_PEN : NULL_PEN));
    SetDCBrushColor(hdc, fill);
    if (has_border) SetDCPenColor(hdc, border);
    if (effective_radius <= 0) Rectangle(hdc, r.left, r.top, r.right, r.bottom);
    else RoundRect(hdc, r.left, r.top, r.right, r.bottom, effective_radius, effective_radius);
    SelectObject(hdc, old_br);
    SelectObject(hdc, old_pen);
}

void draw_focus_rect_ring(HDC hdc, const RECT& r, COLORREF color, int thickness, int radius = 12) {
    HPEN pen = CreatePen(PS_SOLID, thickness, color);
    HGDIOBJ old_pen = SelectObject(hdc, pen);
    HGDIOBJ old_br = SelectObject(hdc, GetStockObject(NULL_BRUSH));
    const int effective_radius = myexplorer_effective_corner_radius(radius);
    if (effective_radius <= 0) Rectangle(hdc, r.left + 1, r.top + 1, r.right - 1, r.bottom - 1);
    else RoundRect(hdc, r.left + 1, r.top + 1, r.right - 1, r.bottom - 1, effective_radius, effective_radius);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_br);
    DeleteObject(pen);
}

UINT super_icon_resource_for_glyph(wchar_t glyph, COLORREF color) noexcept {
    switch (glyph) {
        case Icons::Back: return IDR_SUPER_BACK;
        case Icons::Forward: return IDR_SUPER_FORWARD;
        case Icons::Up: return IDR_SUPER_UP;
        case Icons::Refresh: return IDR_SUPER_VIEW_RELOAD;
        case Icons::Plus: return IDR_SUPER_PLUS;
        case Icons::Close: return IDR_SUPER_VIEW_CLOSE;
        case Icons::Copy: return IDR_SUPER_COPY;
        case Icons::Paste: return IDR_SUPER_CLIPBOARD;
        case Icons::Rename: return IDR_SUPER_EDIT;
        case Icons::Link: return IDR_SUPER_LINK;
        case Icons::Delete: return IDR_SUPER_DELETE;
        case Icons::Sort: return IDR_SUPER_FILTER;
        case Icons::ViewDetails: return IDR_SUPER_LIST;
        case Icons::ViewGrid: return IDR_SUPER_GRID;
        case Icons::Search: return IDR_SUPER_SEARCH;
        case Icons::Clear: return IDR_SUPER_VIEW_CLOSE;
        case Icons::ChevronRight: return IDR_SUPER_RIGHT_CARET;
        case Icons::ChevronDown: return IDR_SUPER_DOWN_CARET;
        case Icons::ChevronUp: return IDR_SUPER_UP_CARET;
        case Icons::Home: return IDR_SUPER_HOME;
        case Icons::ThisPC: return IDR_SUPER_APPS;
        case Icons::Folder: return IDR_SUPER_DOCS;
        case Icons::Drive: return IDR_SUPER_ANALYTICS;
        case Icons::InfoPane: return IDR_SUPER_INFO;
        case Icons::Theme: return GetRValue(color) > 160 ? IDR_SUPER_MOON : IDR_SUPER_SUN;
        case Icons::Settings: return IDR_SUPER_SETTINGS;
        case Icons::Pin: return IDR_SUPER_PIN;
        case Icons::OpenWith: return IDR_SUPER_APPS;
        case Icons::Share: return IDR_SUPER_SHARE;
        case Icons::Font: return IDR_SUPER_DOCS;
        case Icons::Import: return IDR_SUPER_SEND;
        case Icons::FolderOpen: return IDR_SUPER_DOCS;
        case Icons::Package: return IDR_SUPER_PACKAGE;
        case Icons::More: return IDR_SUPER_MORE;
        case Icons::Terminal: return IDR_SUPER_TERMINAL;
        case Icons::Storage: return IDR_SUPER_ANALYTICS;
        case Icons::Clock: return IDR_SUPER_CLOCK;
        case Icons::Document: return IDR_SUPER_DOCS;
        case Icons::NewFolder: return IDR_SUPER_DOCS;
        case Icons::Check: return IDR_SUPER_CHECK;
        case Icons::Filter: return IDR_SUPER_FILTER;
        case Icons::Minus: return IDR_SUPER_MINUS;
        case Icons::ZoomIn: return IDR_SUPER_ZOOM_IN;
        case Icons::ZoomOut: return IDR_SUPER_ZOOM_OUT;
        case Icons::ChevronLeft: return IDR_SUPER_BACK;
        default: return 0;
    }
}

HBITMAP get_tinted_super_icon(UINT resource_id, COLORREF color) {
    if (!resource_id) return nullptr;
    static std::unordered_map<uint64_t, HBITMAP> cache;
    const uint64_t key = (static_cast<uint64_t>(resource_id) << 32) | static_cast<uint32_t>(color);
    if (auto it = cache.find(key); it != cache.end()) return it->second;

    HMODULE module = GetModuleHandleW(nullptr);
    HRSRC resource = FindResourceW(module, MAKEINTRESOURCEW(resource_id), RT_RCDATA);
    if (!resource) return nullptr;
    HGLOBAL loaded = LoadResource(module, resource);
    const DWORD resource_size = SizeofResource(module, resource);
    const void* resource_data = loaded ? LockResource(loaded) : nullptr;
    if (!resource_data || !resource_size) return nullptr;

    HGLOBAL memory = GlobalAlloc(GMEM_MOVEABLE, resource_size);
    if (!memory) return nullptr;
    void* memory_data = GlobalLock(memory);
    if (!memory_data) { GlobalFree(memory); return nullptr; }
    memcpy(memory_data, resource_data, resource_size);
    GlobalUnlock(memory);

    IStream* stream = nullptr;
    if (FAILED(CreateStreamOnHGlobal(memory, TRUE, &stream)) || !stream) {
        GlobalFree(memory);
        return nullptr;
    }
    IWICImagingFactory* factory = nullptr;
    IWICBitmapDecoder* decoder = nullptr;
    IWICBitmapFrameDecode* frame = nullptr;
    IWICFormatConverter* converter = nullptr;
    HBITMAP bitmap = nullptr;
    do {
        if (FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                    IID_PPV_ARGS(&factory))) || !factory) break;
        if (FAILED(factory->CreateDecoderFromStream(stream, nullptr, WICDecodeMetadataCacheOnLoad, &decoder)) || !decoder) break;
        if (FAILED(decoder->GetFrame(0, &frame)) || !frame) break;
        if (FAILED(factory->CreateFormatConverter(&converter)) || !converter) break;
        if (FAILED(converter->Initialize(frame, GUID_WICPixelFormat32bppPBGRA,
                                         WICBitmapDitherTypeNone, nullptr, 0.0,
                                         WICBitmapPaletteTypeCustom))) break;
        UINT width = 0, height = 0;
        if (FAILED(converter->GetSize(&width, &height)) || !width || !height || width > 128 || height > 128) break;
        std::vector<BYTE> pixels(static_cast<size_t>(width) * height * 4u);
        if (FAILED(converter->CopyPixels(nullptr, width * 4u, static_cast<UINT>(pixels.size()), pixels.data()))) break;
        BITMAPINFO bmi{};
        bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bmi.bmiHeader.biWidth = static_cast<LONG>(width);
        bmi.bmiHeader.biHeight = -static_cast<LONG>(height);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        void* target_bits = nullptr;
        bitmap = CreateDIBSection(nullptr, &bmi, DIB_RGB_COLORS, &target_bits, nullptr, 0);
        if (!bitmap || !target_bits) { if (bitmap) DeleteObject(bitmap); bitmap = nullptr; break; }
        const BYTE tr = GetRValue(color), tg = GetGValue(color), tb = GetBValue(color);
        BYTE* dst = static_cast<BYTE*>(target_bits);
        for (size_t i = 0; i < pixels.size(); i += 4) {
            const unsigned a = pixels[i + 3];
            dst[i + 0] = static_cast<BYTE>((tb * a + 127u) / 255u);
            dst[i + 1] = static_cast<BYTE>((tg * a + 127u) / 255u);
            dst[i + 2] = static_cast<BYTE>((tr * a + 127u) / 255u);
            dst[i + 3] = static_cast<BYTE>(a);
        }
    } while (false);
    if (converter) converter->Release();
    if (frame) frame->Release();
    if (decoder) decoder->Release();
    if (factory) factory->Release();
    stream->Release();
    if (bitmap) cache.emplace(key, bitmap);
    return bitmap;
}

void draw_glyph(HDC hdc, HFONT icon_font, wchar_t glyph, const RECT& r, COLORREF color) {
    const UINT resource_id = super_icon_resource_for_glyph(glyph, color);
    HBITMAP icon_bitmap = get_tinted_super_icon(resource_id, color);
    if (icon_bitmap) {
        HDC memory_dc = CreateCompatibleDC(hdc);
        if (memory_dc) {
            HGDIOBJ old_bitmap = SelectObject(memory_dc, icon_bitmap);
            const int width = std::max(1L, r.right - r.left);
            const int height = std::max(1L, r.bottom - r.top);
            BLENDFUNCTION blend{ AC_SRC_OVER, 0, 255, AC_SRC_ALPHA };
            AlphaBlend(hdc, r.left, r.top, width, height, memory_dc, 0, 0, 32, 32, blend);
            SelectObject(memory_dc, old_bitmap);
            DeleteDC(memory_dc);
            return;
        }
    }
    HGDIOBJ old = SelectObject(hdc, icon_font);
    SetTextColor(hdc, color);
    SetBkMode(hdc, TRANSPARENT);
    RECT rr = r;
    DrawTextW(hdc, &glyph, 1, &rr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(hdc, old);
}

void draw_text_clipped(HDC hdc, HFONT font, std::wstring_view text, const RECT& r, COLORREF color, UINT flags) {
    if (text.empty() || r.right <= r.left || r.bottom <= r.top) return;
    HGDIOBJ old = SelectObject(hdc, font);
    SetTextColor(hdc, color);
    SetBkMode(hdc, TRANSPARENT);
    RECT rr = r;
    DrawTextW(hdc, text.data(), static_cast<int>(text.size()), &rr,
              flags | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
    SelectObject(hdc, old);
}

// Fast single-line clipped text via ExtTextOutW (skips DrawTextW prefix/ellipsis/tab layout for Date & Size).
void draw_text_fast(HDC hdc, HFONT font, std::wstring_view text, const RECT& r, COLORREF color, bool right_align) noexcept {
    if (text.empty() || r.right <= r.left || r.bottom <= r.top) return;
    HGDIOBJ old = SelectObject(hdc, font);
    SetTextColor(hdc, color);
    SetBkMode(hdc, TRANSPARENT);
    SIZE sz{};
    GetTextExtentPoint32W(hdc, text.data(), static_cast<int>(text.size()), &sz);
    int x = right_align ? (r.right - sz.cx) : r.left;
    int y = r.top + ((r.bottom - r.top) - sz.cy) / 2;
    ExtTextOutW(hdc, x, y, ETO_CLIPPED, &r, text.data(), static_cast<UINT>(text.size()), nullptr);
    SelectObject(hdc, old);
}

bool is_text_previewable(std::wstring_view path) {
    size_t dot = path.find_last_of(L'.');
    if (dot == std::wstring_view::npos) return false;
    std::wstring ext;
    for (wchar_t c : path.substr(dot)) {
        ext.push_back((c >= L'A' && c <= L'Z') ? static_cast<wchar_t>(c + 32) : c);
    }
    static const wchar_t* kExts[] = {
        L".txt", L".md", L".log", L".ini", L".cfg", L".json", L".xml", L".yaml", L".yml", L".toml",
        L".csv", L".c", L".h", L".cpp", L".hpp", L".cc", L".rs", L".py", L".js", L".ts", L".jsx",
        L".tsx", L".css", L".html", L".htm", L".sql", L".bat", L".cmd", L".ps1", L".sh", L".gitignore"
    };
    for (const wchar_t* e : kExts) {
        if (ext == e) return true;
    }
    return false;
}

std::wstring format_bytes_exact(uint64_t bytes) {
    std::wstring raw = std::to_wstring(bytes);
    std::wstring out;
    int cnt = 0;
    for (int i = static_cast<int>(raw.size()) - 1; i >= 0; --i) {
        if (cnt > 0 && cnt % 3 == 0) out.push_back(L',');
        out.push_back(raw[i]);
        ++cnt;
    }
    std::reverse(out.begin(), out.end());
    return format_file_size(bytes) + L" (" + out + L" bytes)";
}

std::wstring format_attributes_text(uint32_t attrs) {
    std::wstring out;
    auto add = [&](const wchar_t* s) {
        if (!out.empty()) out += L", ";
        out += s;
    };
    if (attrs & FILE_ATTRIBUTE_DIRECTORY) add(L"Directory");
    if (attrs & FILE_ATTRIBUTE_READONLY)  add(L"Read-only");
    if (attrs & FILE_ATTRIBUTE_HIDDEN)    add(L"Hidden");
    if (attrs & FILE_ATTRIBUTE_SYSTEM)    add(L"System");
    if (attrs & FILE_ATTRIBUTE_ARCHIVE)   add(L"Archive");
    if (attrs & FILE_ATTRIBUTE_COMPRESSED) add(L"Compressed");
    if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) add(L"Link");
    return out.empty() ? L"Normal" : out;
}

std::wstring_view strip_extension_for_display(std::wstring_view name, uint32_t attrs, bool show_ext) noexcept {
    if (show_ext || (attrs & FILE_ATTRIBUTE_DIRECTORY)) return name;
    size_t dot = name.find_last_of(L'.');
    if (dot == std::wstring_view::npos || dot == 0) return name;
    return name.substr(0, dot);
}

std::wstring powershell_quote(std::wstring_view value) {
    std::wstring out = L"'";
    for (wchar_t ch : value) {
        if (ch == L'\'') out += L"''";
        else out += ch;
    }
    out += L"'";
    return out;
}

bool launch_powershell_script(const std::wstring& script) {
    wchar_t temp_dir[MAX_PATH]{};
    wchar_t temp_file[MAX_PATH]{};
    if (!GetTempPathW(MAX_PATH, temp_dir) || !GetTempFileNameW(temp_dir, L"MEX", 0, temp_file)) return false;
    std::wstring script_path(temp_file);
    const size_t dot = script_path.find_last_of(L'.');
    if (dot != std::wstring::npos) script_path.resize(dot);
    script_path += L".ps1";
    DeleteFileW(temp_file);

    HANDLE file = CreateFileW(script_path.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS,
                              FILE_ATTRIBUTE_TEMPORARY, nullptr);
    if (file == INVALID_HANDLE_VALUE) return false;
    const wchar_t bom = 0xFEFF;
    DWORD written = 0;
    bool ok = WriteFile(file, &bom, sizeof(bom), &written, nullptr) && written == sizeof(bom);
    const DWORD bytes = static_cast<DWORD>(script.size() * sizeof(wchar_t));
    if (ok && bytes) ok = WriteFile(file, script.data(), bytes, &written, nullptr) && written == bytes;
    CloseHandle(file);
    if (!ok) { DeleteFileW(script_path.c_str()); return false; }

    std::wstring command = L"powershell.exe -NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File \"" + script_path + L"\"";
    STARTUPINFOW si{}; si.cb = sizeof(si);
    PROCESS_INFORMATION pi{};
    std::vector<wchar_t> mutable_command(command.begin(), command.end());
    mutable_command.push_back(L'\0');
    BOOL created = CreateProcessW(nullptr, mutable_command.data(), nullptr, nullptr, FALSE,
                                  CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi);
    if (!created) { DeleteFileW(script_path.c_str()); return false; }
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return true;
}

std::wstring timestamp_suffix() {
    SYSTEMTIME now{}; GetLocalTime(&now);
    wchar_t value[32]{};
    swprintf_s(value, L"%04u%02u%02u_%02u%02u%02u", now.wYear, now.wMonth, now.wDay,
               now.wHour, now.wMinute, now.wSecond);
    return value;
}

} // namespace

ExplorerWindow::ExplorerWindow() = default;

ExplorerWindow::~ExplorerWindow() {
    stop_anim_timer();
    cancel_deep_search();
    disk_engine_.cancel();
    media_viewer_.shutdown();
    treemap_.release();
    mft_.shutdown();
    watcher_.stop();
    icons_.shutdown();
    glass_.release();
    destroy_gdi_resources();
    if (app_icon_sm_) DestroyIcon(app_icon_sm_);
    if (app_icon_lg_) DestroyIcon(app_icon_lg_);
}

void ExplorerWindow::set_theme_preference(ThemePreference pref) {
    theme_pref_ = pref;
    DWORD stored_pref = static_cast<DWORD>(pref);
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"ThemePreference", REG_DWORD, &stored_pref, sizeof(stored_pref));
    theme_ = make_theme(pref);
    g_myexplorer_corner_style = corner_style_;
    apply_accent_palette(theme_, accent_color_index_);
    invalidate_treemap();
    init_uxtheme_dark_mode(pref);
    if (hwnd_) {
        apply_window_theme(hwnd_, theme_.dark, corner_style_);
        apply_window_transparency();
        if (brush_input_bg_) DeleteObject(brush_input_bg_);
        brush_input_bg_ = CreateSolidBrush(theme_.input_bg);
        media_viewer_.set_resources(theme_, dpi_, font_ui_, font_ui_bold_, font_ui_small_, font_icon_, font_icon_sm_);
        InvalidateRect(hwnd_, nullptr, FALSE);
        if (hwnd_addr_edit_) InvalidateRect(hwnd_addr_edit_, nullptr, TRUE);
        if (hwnd_search_edit_) InvalidateRect(hwnd_search_edit_, nullptr, TRUE);
        if (hwnd_rename_edit_) InvalidateRect(hwnd_rename_edit_, nullptr, TRUE);
    }
}

bool ExplorerWindow::create(HINSTANCE hinst, const std::wstring& initial_path, int nCmdShow) {
    hinst_ = hinst;
    // Use the project identity icon compiled from res/MyExplorer.ico rather than
    // borrowing the Windows Explorer icon from the host shell.
    app_icon_lg_ = static_cast<HICON>(LoadImageW(hinst_, MAKEINTRESOURCEW(1), IMAGE_ICON,
                                                  GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON), LR_DEFAULTCOLOR));
    app_icon_sm_ = static_cast<HICON>(LoadImageW(hinst_, MAKEINTRESOURCEW(1), IMAGE_ICON,
                                                  GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR));

    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.style = CS_DBLCLKS;
    wc.lpfnWndProc = &ExplorerWindow::wnd_proc_static;
    wc.hInstance = hinst;
    wc.hIcon = app_icon_lg_;
    wc.hIconSm = app_icon_sm_;
    wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wc.lpszClassName = L"MyExplorerMainWindow";
    RegisterClassExW(&wc);

    RECT wa{};
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &wa, 0);
    int wa_w = wa.right - wa.left;
    int wa_h = wa.bottom - wa.top;
    int w = std::min<int>(1220, std::max<int>(760, wa_w - 60));
    int h = std::min<int>(780, std::max<int>(540, wa_h - 60));
    int x = wa.left + (wa_w - w) / 2;
    int y = wa.top + (wa_h - h) / 2;

    hwnd_ = CreateWindowExW(
        WS_EX_APPWINDOW,
        wc.lpszClassName,
        L"MyExplorer",
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        x, y, w, h,
        nullptr, nullptr, hinst, this
    );
    if (!hwnd_) return false;

    dpi_ = GetDpiForWindow(hwnd_);
    theme_ = make_theme(theme_pref_);
    g_myexplorer_corner_style = corner_style_;
    apply_window_theme(hwnd_, theme_.dark, corner_style_);
    apply_window_transparency();
    // Force WM_NCCALCSIZE(TRUE) so our custom tab bar replaces the standard non-client titlebar.
    SetWindowPos(hwnd_, nullptr, 0, 0, 0, 0,
                 SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    update_dpi_resources();

    // Create child Win32 controls (tooltip + native EDITs for address, search, inline rename).
    hwnd_tooltip_ = CreateWindowExW(
        WS_EX_TOPMOST, TOOLTIPS_CLASSW, nullptr,
        WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
        CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT,
        hwnd_, nullptr, hinst, nullptr
    );
    if (hwnd_tooltip_) {
        TTTOOLINFOW ti{};
        ti.cbSize = sizeof(ti);
        ti.uFlags = TTF_SUBCLASS;
        ti.hwnd = hwnd_;
        ti.uId = 1;
        ti.lpszText = const_cast<LPWSTR>(L"");
        GetClientRect(hwnd_, &ti.rect);
        SendMessageW(hwnd_tooltip_, TTM_ADDTOOLW, 0, reinterpret_cast<LPARAM>(&ti));
        SendMessageW(hwnd_tooltip_, TTM_SETDELAYTIME, TTDT_INITIAL, 350);
    }

    hwnd_addr_edit_ = CreateWindowExW(
        0, L"EDIT", L"",
        WS_CHILD | ES_AUTOHSCROLL,
        0, 0, 100, 22, hwnd_, reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDC_ADDR_EDIT)), hinst, nullptr
    );
    hwnd_search_edit_ = CreateWindowExW(
        0, L"EDIT", L"",
        WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL,
        0, 0, 100, 22, hwnd_, reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDC_SEARCH_EDIT)), hinst, nullptr
    );
    hwnd_rename_edit_ = CreateWindowExW(
        0, L"EDIT", L"",
        WS_CHILD | WS_BORDER | ES_AUTOHSCROLL,
        0, 0, 100, 22, hwnd_, reinterpret_cast<HMENU>(static_cast<INT_PTR>(IDC_RENAME_EDIT)), hinst, nullptr
    );

    SendMessageW(hwnd_addr_edit_, WM_SETFONT, reinterpret_cast<WPARAM>(font_ui_), TRUE);
    SendMessageW(hwnd_search_edit_, WM_SETFONT, reinterpret_cast<WPARAM>(font_ui_), TRUE);
    SendMessageW(hwnd_rename_edit_, WM_SETFONT, reinterpret_cast<WPARAM>(font_ui_), TRUE);
    SendMessageW(hwnd_search_edit_, EM_SETCUEBANNER, TRUE, reinterpret_cast<LPARAM>(L"Search"));

    SetWindowSubclass(hwnd_addr_edit_, &ExplorerWindow::edit_subclass_proc, IDC_ADDR_EDIT, reinterpret_cast<DWORD_PTR>(this));
    SetWindowSubclass(hwnd_search_edit_, &ExplorerWindow::edit_subclass_proc, IDC_SEARCH_EDIT, reinterpret_cast<DWORD_PTR>(this));
    SetWindowSubclass(hwnd_rename_edit_, &ExplorerWindow::edit_subclass_proc, IDC_RENAME_EDIT, reinterpret_cast<DWORD_PTR>(this));

    ChangeWindowMessageFilterEx(hwnd_, WM_DROPFILES, MSGFLT_ALLOW, nullptr);
    ChangeWindowMessageFilterEx(hwnd_, WM_COPYDATA, MSGFLT_ALLOW, nullptr);
    ChangeWindowMessageFilterEx(hwnd_, 0x0049 /* WM_COPYGLOBALDATA */, MSGFLT_ALLOW, nullptr);
    shell_register_drop_target(hwnd_, this);

    icons_.init(hwnd_);
    watcher_.start(hwnd_);
    // MFT index is built lazily on first search focus/input so startup RAM stays minimal (0 MB MFT).

    media_viewer_.init(hwnd_, hinst_, dpi_, theme_);
    media_viewer_.set_resources(theme_, dpi_, font_ui_, font_ui_bold_, font_ui_small_, font_icon_, font_icon_sm_);
    media_viewer_.on_closed = [this]() {
        layout();
        InvalidateRect(hwnd_, nullptr, FALSE);
        schedule_idle_trim(600);
    };
    media_viewer_.on_toggle_fullscreen = [this](bool fs) {
        set_media_fullscreen(fs);
    };
    media_viewer_.on_file_deleted = [this](const std::wstring&) {
        if (!tabs_.empty()) refresh_current(false);
    };
    media_viewer_.on_request_anim = [this]() {
        ensure_anim_running();
    };

    known_folders_ = get_known_folders();
    drives_ = enumerate_drives();
    for (auto& d : drives_) d.icon_index = get_drive_sys_icon(d.root);

    std::wstring start_dir = initial_path.empty() ? L"" : expand_user_path(initial_path);
    os_reduced_motion_ = LiquidMath::is_windows_reduced_motion();
    anim_interval_ms_ = LiquidMath::query_display_anim_interval_ms();
    load_persisted_preferences();
    apply_window_theme(hwnd_, theme_.dark, corner_style_);
    update_dpi_resources();
    rebuild_sidebar();
    sync_motion_preference();
    tab_glass_.configure(27.0f, 0.78f);
    sidebar_active_glass_.configure(26.0f, 0.80f);
    sidebar_hover_glass_.configure(28.0f, 0.84f);
    nav_hover_glass_.configure(29.0f, 0.82f);
    cmd_hover_glass_.configure(29.0f, 0.82f);
    list_hover_glass_.configure(30.0f, 0.86f);
    sidebar_hover_glass_.snap({}, 0.0f);
    nav_hover_glass_.snap({}, 0.0f);
    cmd_hover_glass_.snap({}, 0.0f);
    list_hover_glass_.snap({}, 0.0f);
    nav_slide_spring_.snap(0.0f);

    bool restored = false;
    if (initial_path.empty() && continue_last_session_) restored = restore_session_state();
    if (!restored) open_new_tab(start_dir, true);

    layout();
    sync_tab_glass_target(true);
    sync_sidebar_glass_target(true);
    ShowWindow(hwnd_, nCmdShow);
    UpdateWindow(hwnd_);
    schedule_idle_trim(900);
    return true;
}

void ExplorerWindow::load_persisted_preferences() {
    DWORD val = 0;
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"LiquidAnimations", val)) {
        liquid_anim_enabled_ = (val != 0);
    } else if (registry_read_dword(HKEY_CURRENT_USER, kLegacySettingsRegKey, L"LiquidAnimations", val)) {
        liquid_anim_enabled_ = (val != 0);
    } else {
        liquid_anim_enabled_ = false;
    }

    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"ThemePreference", val) && val <= 2)
        theme_pref_ = static_cast<ThemePreference>(val);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"AccentColor", val))
        accent_color_index_ = std::clamp(static_cast<int>(val), 0, 7);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"SettingsCategory", val))
        settings_category_ = std::clamp(static_cast<int>(val), 0, 3);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"SettingsScrollY", val))
        settings_scroll_y_ = std::clamp(static_cast<int>(val), 0, 1000000);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"CornerStyle", val))
        corner_style_ = std::clamp(static_cast<int>(val), 0, 2);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"SurfaceMaterial", val) && val <= 3)
        surface_material_ = val == 3 ? SurfaceMaterial::Acrylic : static_cast<SurfaceMaterial>(val);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"MaterialStrength", val))
        material_strength_ = std::clamp(static_cast<int>(val), 1, 3);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"TransparentTopBar", val))
        transparent_topbar_ = (val != 0);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"TransparentSidebar", val))
        transparent_sidebar_ = (val != 0);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"ContinueLastSession", val))
        continue_last_session_ = (val != 0);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"FontQuality", val)) {
        switch (val) {
            case 0: font_quality_ = NONANTIALIASED_QUALITY; break;
            case 1: font_quality_ = ANTIALIASED_QUALITY; break;
            default: font_quality_ = CLEARTYPE_QUALITY; break;
        }
    }
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"RoundedFont", val))
        rounded_font_ = (val != 0);

    wchar_t face[LF_FACESIZE]{};
    DWORD face_bytes = sizeof(face);
    if (RegGetValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"FontFace", RRF_RT_REG_SZ,
                     nullptr, face, &face_bytes) == ERROR_SUCCESS && face[0]) {
        font_face_ = face;
    }

    // Migrate the previous MyExplorer Quick access pins without deleting the old values.
    HKEY new_key = nullptr;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, kQuickAccessRegKey, 0, nullptr, 0,
                        KEY_SET_VALUE | KEY_QUERY_VALUE, nullptr, &new_key, nullptr) == ERROR_SUCCESS) {
        HKEY old_key = nullptr;
        if (RegOpenKeyExW(HKEY_CURRENT_USER, kLegacyQuickAccessRegKey, 0, KEY_QUERY_VALUE, &old_key) == ERROR_SUCCESS) {
            DWORD longest = 0;
            if (RegQueryInfoKeyW(old_key, nullptr, nullptr, nullptr, nullptr, nullptr, nullptr,
                                 nullptr, &longest, nullptr, nullptr, nullptr) == ERROR_SUCCESS) {
                std::wstring name(std::max<DWORD>(longest + 1, 2), L'\0');
                for (DWORD index = 0;;) {
                    DWORD chars = static_cast<DWORD>(name.size());
                    DWORD type = 0, data = 0, bytes = sizeof(data);
                    LSTATUS status = RegEnumValueW(old_key, index, name.data(), &chars, nullptr, &type,
                                                   reinterpret_cast<BYTE*>(&data), &bytes);
                    if (status == ERROR_MORE_DATA) { name.resize(name.size() * 2); continue; }
                    if (status != ERROR_SUCCESS) break;
                    if (chars && type == REG_DWORD) {
                        DWORD existing = 0, existing_bytes = sizeof(existing);
                        if (RegGetValueW(new_key, nullptr, std::wstring(name.data(), chars).c_str(),
                                         RRF_RT_REG_DWORD, nullptr, &existing, &existing_bytes) != ERROR_SUCCESS) {
                            RegSetValueExW(new_key, std::wstring(name.data(), chars).c_str(), 0, REG_DWORD,
                                           reinterpret_cast<const BYTE*>(&data), sizeof(data));
                        }
                    }
                    ++index;
                }
            }
            RegCloseKey(old_key);
        }
        RegCloseKey(new_key);
    }

    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"SidebarWidth", val))
        sidebar_w_ = std::clamp(static_cast<int>(val), 140, 420);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"SidebarScrollY", val))
        sidebar_scroll_y_ = std::clamp(static_cast<int>(val), 0, 1000000);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"FontSizePercent", val))
        font_size_percent_ = std::clamp(static_cast<int>(val), 85, 140);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"ContextMenuWidthPercent", val))
        context_menu_width_percent_ = std::clamp(static_cast<int>(val), 90, 140);
    if (registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"ContextMenuFontPercent", val))
        context_menu_font_percent_ = std::clamp(static_cast<int>(val), 85, 140);

    theme_ = make_theme(theme_pref_);
    g_myexplorer_corner_style = corner_style_;
    apply_accent_palette(theme_, accent_color_index_);
    set_liquid_menu_preferences(context_menu_width_percent_, context_menu_font_percent_);
    init_uxtheme_dark_mode(theme_pref_);
}

void ExplorerWindow::load_folder_view_preferences(TabState& tab) {
    if (tab.path.empty() || _wcsicmp(tab.path.c_str(), RECYCLE_BIN_PATH) == 0 ||
        _wcsicmp(tab.path.c_str(), DISK_ANALYZER_PATH) == 0) return;
    DWORD mode = 0, zoom = 0;
    const auto key = folder_view_registry_key(tab.path);
    if (registry_read_dword(HKEY_CURRENT_USER, key.c_str(), L"ViewMode", mode) && mode <= 4)
        tab.view_mode = static_cast<ViewMode>(mode);
    if (registry_read_dword(HKEY_CURRENT_USER, key.c_str(), L"Zoom100", zoom)) {
        const float dip = static_cast<float>(zoom) / 100.0f;
        tab.zoom_ico_dip = std::clamp(dip, ZOOM_MIN_DIP, ZOOM_MAX_DIP);
    }
}

void ExplorerWindow::save_folder_view_preferences(const TabState& tab) const {
    if (tab.path.empty() || _wcsicmp(tab.path.c_str(), RECYCLE_BIN_PATH) == 0 ||
        _wcsicmp(tab.path.c_str(), DISK_ANALYZER_PATH) == 0) return;
    const auto key = folder_view_registry_key(tab.path);
    DWORD mode = static_cast<DWORD>(tab.view_mode);
    DWORD zoom = static_cast<DWORD>(std::lround(std::clamp(tab.zoom_ico_dip, ZOOM_MIN_DIP, ZOOM_MAX_DIP) * 100.0f));
    RegSetKeyValueW(HKEY_CURRENT_USER, key.c_str(), L"ViewMode", REG_DWORD, &mode, sizeof(mode));
    RegSetKeyValueW(HKEY_CURRENT_USER, key.c_str(), L"Zoom100", REG_DWORD, &zoom, sizeof(zoom));
}

void ExplorerWindow::save_session_state() {
    if (!continue_last_session_ || restoring_session_ || tabs_.empty()) {
        if (!continue_last_session_) {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"SessionTabs");
            RegDeleteKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"ActiveSessionTab");
        }
        return;
    }
    std::vector<wchar_t> buffer;
    for (const auto& tab : tabs_) {
        const std::wstring value = tab.path.empty() ? std::wstring(kThisPcSessionToken) : tab.path;
        buffer.insert(buffer.end(), value.begin(), value.end());
        buffer.push_back(L'\0');
    }
    buffer.push_back(L'\0');
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"SessionTabs", REG_MULTI_SZ,
                    buffer.data(), static_cast<DWORD>(buffer.size() * sizeof(wchar_t)));
    DWORD active = static_cast<DWORD>(std::clamp(active_tab_, 0, static_cast<int>(tabs_.size()) - 1));
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"ActiveSessionTab", REG_DWORD,
                    &active, sizeof(active));
}

bool ExplorerWindow::restore_session_state() {
    DWORD type = 0, bytes = 0;
    if (RegGetValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"SessionTabs", RRF_RT_REG_MULTI_SZ,
                     &type, nullptr, &bytes) != ERROR_SUCCESS || bytes < 2 * sizeof(wchar_t)) return false;
    bytes = std::min<DWORD>(bytes, 64 * 1024);
    std::vector<wchar_t> buffer(bytes / sizeof(wchar_t) + 1, L'\0');
    if (RegGetValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"SessionTabs", RRF_RT_REG_MULTI_SZ,
                     nullptr, buffer.data(), &bytes) != ERROR_SUCCESS) return false;
    std::vector<std::wstring> paths;
    for (const wchar_t* p = buffer.data(); *p; p += wcslen(p) + 1) {
        std::wstring path(p);
        if (path == kThisPcSessionToken) paths.emplace_back();
        else if (GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES &&
                 (GetFileAttributesW(path.c_str()) & FILE_ATTRIBUTE_DIRECTORY)) paths.push_back(path);
        if (paths.size() >= 24) break;
    }
    if (paths.empty()) return false;
    DWORD active = 0;
    registry_read_dword(HKEY_CURRENT_USER, kSettingsRegKey, L"ActiveSessionTab", active);
    active = std::min<DWORD>(active, static_cast<DWORD>(paths.size() - 1));
    restoring_session_ = true;
    tabs_.clear();
    active_tab_ = 0;
    open_new_tab(paths.front(), true);
    for (size_t i = 1; i < paths.size(); ++i) open_new_tab(paths[i], false);
    active_tab_ = static_cast<int>(active);
    watcher_.watch(cur_tab().path);
    SetWindowTextW(hwnd_search_edit_, cur_tab().filter_text.c_str());
    SetWindowTextW(hwnd_, (cur_tab().title + L" - MyExplorer").c_str());
    zoom_spring_.snap(cur_tab().zoom_ico_dip);
    scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
    restoring_session_ = false;
    save_session_state();
    queue_visible_icons();
    return true;
}

void ExplorerWindow::sync_motion_preference() {
    reduced_motion_ = !liquid_anim_enabled_ || os_reduced_motion_;
    glass_.set_enabled(liquid_anim_enabled_);
    if (reduced_motion_) {
        stop_anim_timer();
        sync_tab_glass_target(true);
        sync_sidebar_glass_target(true);
        nav_hover_glass_.alpha.snap(0.0f);
        cmd_hover_glass_.alpha.snap(0.0f);
        list_hover_glass_.alpha.snap(0.0f);
        nav_slide_spring_.snap(0.0f);
        if (!tabs_.empty()) {
            scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
            zoom_spring_.snap(cur_tab().zoom_ico_dip);
        }
    }
}

void ExplorerWindow::set_liquid_animations(bool enabled, bool persist) {
    liquid_anim_enabled_ = enabled;
    if (persist) {
        DWORD v = enabled ? 1u : 0u;
        RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"LiquidAnimations",
                        REG_DWORD, &v, sizeof(v));
    }
    sync_motion_preference();
    if (!enabled) schedule_idle_trim(300);
    if (hwnd_) InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::schedule_idle_trim(UINT delay_ms) {
    if (hwnd_) SetTimer(hwnd_, IDLE_TRIM_TIMER_ID, delay_ms, nullptr);
}

void ExplorerWindow::release_idle_buffers() {
    if (backbuf_dc_) { DeleteDC(backbuf_dc_); backbuf_dc_ = nullptr; }
    if (backbuf_bmp_) { DeleteObject(backbuf_bmp_); backbuf_bmp_ = nullptr; }
    if (thumb_blit_dc_) { DeleteDC(thumb_blit_dc_); thumb_blit_dc_ = nullptr; }
    backbuf_w_ = backbuf_h_ = 0;
    glass_.release();
    if (!tabs_.empty() && !is_disk_analyzer_view(cur_tab())) {
        treemap_.release();
    }
    if (!tabs_.empty() && !is_icon_view_mode(cur_tab().view_mode) && !show_detail_pane_) {
        icons_.clear_thumbnails();
    }
}

void ExplorerWindow::mark_user_active() {
    if (idle_eco_active_) {
        idle_eco_active_ = false;
        set_process_idle_ws_cap(false);
        set_process_idle_eco_qos(false);
    }
}

void ExplorerWindow::destroy_gdi_resources() {
    auto del = [](auto& h) { if (h) { DeleteObject(h); h = nullptr; } };
    del(font_ui_);
    del(font_ui_bold_);
    del(font_ui_small_);
    del(font_icon_);
    del(font_icon_sm_);
    del(font_mono_);
    del(brush_input_bg_);
    if (backbuf_dc_) { DeleteDC(backbuf_dc_); backbuf_dc_ = nullptr; }
    if (thumb_blit_dc_) { DeleteDC(thumb_blit_dc_); thumb_blit_dc_ = nullptr; }
    del(backbuf_bmp_);
    backbuf_w_ = backbuf_h_ = 0;
}

void ExplorerWindow::update_dpi_resources() {
    auto del = [](auto& h) { if (h) { DeleteObject(h); h = nullptr; } };
    del(font_ui_);
    del(font_ui_bold_);
    del(font_ui_small_);
    del(font_icon_);
    del(font_icon_sm_);
    del(font_mono_);
    del(brush_input_bg_);

    auto mk_font = [&](const wchar_t* face, int px, int weight, int quality = -1) {
        return CreateFontW(-dpi_scale(px, dpi_), 0, 0, 0, weight, FALSE, FALSE, FALSE,
                           DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                           quality < 0 ? font_quality_ : quality, DEFAULT_PITCH | FF_DONTCARE, face);
    };
    const wchar_t* ui_face = rounded_font_ ? L"Segoe UI Variable Display" : font_face_.c_str();
    auto scaled_pt = [&](int pt) { return std::max(8, MulDiv(pt, font_size_percent_, 100)); };
    font_ui_       = mk_font(ui_face, scaled_pt(13), FW_NORMAL);
    font_ui_bold_  = mk_font(ui_face, scaled_pt(13), FW_SEMIBOLD);
    font_ui_small_ = mk_font(ui_face, scaled_pt(12), FW_NORMAL);
    font_icon_     = mk_font(L"Segoe MDL2 Assets", 14, FW_NORMAL, CLEARTYPE_QUALITY);
    font_icon_sm_  = mk_font(L"Segoe MDL2 Assets", 11, FW_NORMAL, CLEARTYPE_QUALITY);
    font_mono_     = mk_font(L"Cascadia Mono", 12, FW_NORMAL);
    brush_input_bg_ = CreateSolidBrush(theme_.input_bg);

    if (!thumb_blit_dc_) {
        thumb_blit_dc_ = CreateCompatibleDC(nullptr);
    }
    if (thumb_blit_dc_ && font_ui_small_) {
        HGDIOBJ old_f = SelectObject(thumb_blit_dc_, font_ui_small_);
        TEXTMETRICW tm{};
        if (GetTextMetricsW(thumb_blit_dc_, &tm) && tm.tmHeight > 0) {
            font_small_line_h_ = std::max(dpi_scale(14, dpi_), static_cast<int>(tm.tmHeight + tm.tmExternalLeading));
        } else {
            font_small_line_h_ = dpi_scale(16, dpi_);
        }
        SelectObject(thumb_blit_dc_, old_f);
    } else {
        font_small_line_h_ = dpi_scale(16, dpi_);
    }

    if (hwnd_addr_edit_) SendMessageW(hwnd_addr_edit_, WM_SETFONT, reinterpret_cast<WPARAM>(font_ui_), TRUE);
    if (hwnd_search_edit_) SendMessageW(hwnd_search_edit_, WM_SETFONT, reinterpret_cast<WPARAM>(font_ui_), TRUE);
    if (hwnd_rename_edit_) SendMessageW(hwnd_rename_edit_, WM_SETFONT, reinterpret_cast<WPARAM>(font_ui_), TRUE);
    media_viewer_.set_resources(theme_, dpi_, font_ui_, font_ui_bold_, font_ui_small_, font_icon_, font_icon_sm_);
}

void ExplorerWindow::layout() {
    if (!hwnd_) return;
    GetClientRect(hwnd_, &rc_client_);
    const int W = rc_client_.right;
    const int H = rc_client_.bottom;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };

    const int tab_h = S(38);
    const int nav_h = S(42);
    const int cmd_h = S(42);
    const int status_h = S(26);
    const int split_w = S(4);

    rc_tabbar_     = { 0, 0, W, tab_h };
    rc_navbar_     = { 0, tab_h, W, tab_h + nav_h };
    rc_commandbar_ = { 0, rc_navbar_.bottom, W, rc_navbar_.bottom + cmd_h };
    rc_statusbar_  = { 0, std::max<int>(rc_commandbar_.bottom, H - status_h), W, H };

    int body_top = rc_commandbar_.bottom;
    int body_bot = rc_statusbar_.top;

    const bool settings_view = !tabs_.empty() && cur_tab().settings_view;
    int sb_w = settings_view ? 0 : ((W < S(600)) ? 0 : std::clamp(S(sidebar_w_), S(140), std::max(S(140), W / 2)));
    rc_sidebar_ = { 0, body_top, sb_w, body_bot };
    rc_splitter_ = { sb_w, body_top, sb_w + (sb_w > 0 ? split_w : 0), body_bot };

    int dp_w = (show_detail_pane_ && W >= S(620)) ? std::min<int>(S(detailpane_w_), W / 3) : 0;
    rc_detailpane_ = { W - dp_w, body_top, W, body_bot };
    rc_content_ = { rc_splitter_.right, body_top, rc_detailpane_.left, body_bot };

    bool show_col_header = !tabs_.empty() && !cur_tab().settings_view && !is_this_pc_view(cur_tab()) &&
                           cur_tab().view_mode == ViewMode::Details &&
                           cur_tab().snapshot.error_code == ERROR_SUCCESS;
    int hdr_h = show_col_header ? S(30) : 0;
    rc_header_ = { rc_content_.left, rc_content_.top, rc_content_.right, rc_content_.top + hdr_h };
    rc_list_   = { rc_content_.left, rc_header_.bottom, rc_content_.right, rc_content_.bottom };

    // Fluid Details-view column widths fill available space dynamically until manually resized.
    if (!user_resized_cols_ && rc_list_.right > rc_list_.left) {
        int list_dip = MulDiv(rc_list_.right - rc_list_.left, 96, static_cast<int>(dpi_));
        int avail_dip = std::max(320, list_dip - 22);
        int w_size = 84;
        int w_type = std::clamp((avail_dip * 20) / 100, 108, 184);
        int w_date = std::clamp((avail_dip * 20) / 100, 120, 168);
        int right_gutter = (avail_dip >= 560) ? 24 : 8;
        int w_name = std::max(140, avail_dip - w_size - w_type - w_date - right_gutter);
        col_w_[0] = w_name;
        col_w_[1] = w_date;
        col_w_[2] = w_type;
        col_w_[3] = w_size;
    }

    layout_chrome_buttons();
    build_breadcrumbs();

    if (hwnd_tooltip_) {
        TTTOOLINFOW ti{};
        ti.cbSize = sizeof(ti);
        ti.hwnd = hwnd_;
        ti.uId = 1;
        ti.rect = rc_client_;
        SendMessageW(hwnd_tooltip_, TTM_NEWTOOLRECTW, 0, reinterpret_cast<LPARAM>(&ti));
    }

    // Position Search EDIT inside rc_search_ (hidden while native Media Viewer is open).
    if (hwnd_search_edit_) {
        int sw = rc_search_.right - rc_search_.left;
        if (!media_viewer_.is_open() && sw >= S(80)) {
            int pad_l = S(28);
            int pad_r = (!tabs_.empty() && !cur_tab().filter_text.empty()) ? S(26) : S(8);
            int eh = S(18);
            int ey = rc_search_.top + ((rc_search_.bottom - rc_search_.top) - eh) / 2;
            MoveWindow(hwnd_search_edit_, rc_search_.left + pad_l, ey,
                       std::max(10, sw - pad_l - pad_r), eh, TRUE);
            ShowWindow(hwnd_search_edit_, SW_SHOW);
        } else {
            ShowWindow(hwnd_search_edit_, SW_HIDE);
        }
    }

    if (editing_address_ && hwnd_addr_edit_) {
        int eh = S(18);
        int ey = rc_addr_.top + ((rc_addr_.bottom - rc_addr_.top) - eh) / 2;
        MoveWindow(hwnd_addr_edit_, rc_addr_.left + S(28), ey,
                   std::max<int>(20, (rc_addr_.right - rc_addr_.left) - S(34)), eh, TRUE);
    }

    RECT media_bounds = media_viewer_.is_fullscreen()
                      ? rc_client_
                      : RECT{ 0, rc_tabbar_.bottom, W, H };
    media_viewer_.set_bounds(media_bounds);

    if (!tabs_.empty() && is_disk_analyzer_view(cur_tab())) {
        layout_disk_analyzer();
    }
    clamp_scroll();
}

void ExplorerWindow::layout_chrome_buttons() {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    const int W = rc_client_.right;

    // Caption buttons on top right (Windows 11 exact 46px width).
    int cap_w = S(46);
    int cap_h = rc_tabbar_.bottom;
    rc_cap_close_ = { W - cap_w, 0, W, cap_h };
    rc_cap_max_   = { W - cap_w * 2, 0, W - cap_w, cap_h };
    rc_cap_min_   = { W - cap_w * 3, 0, W - cap_w * 2, cap_h };

    // Tabs on top left.
    tab_rects_.clear();
    tab_close_rects_.clear();
    int avail_tabs = std::max<int>(S(120), rc_cap_min_.left - S(48));
    int ntabs = std::max(1, static_cast<int>(tabs_.size()));
    int tw = std::clamp(avail_tabs / ntabs, S(96), S(220));
    int tx = S(8);
    int ty = S(6);
    for (int i = 0; i < static_cast<int>(tabs_.size()); ++i) {
        RECT tr{ tx, ty, tx + tw, rc_tabbar_.bottom };
        tab_rects_.push_back(tr);
        int cb = S(20);
        int cy = tr.top + ((tr.bottom - tr.top) - cb) / 2;
        tab_close_rects_.push_back({ tr.right - cb - S(6), cy, tr.right - S(6), cy + cb });
        tx += tw + S(2);
    }
    int nb = S(28);
    rc_new_tab_ = { tx + S(4), ty + S(2), tx + S(4) + nb, ty + S(2) + nb };

    // Navigation bar buttons (Back, Forward, Up, Refresh).
    nav_buttons_.clear();
    int bx = S(8);
    int by = rc_navbar_.top + S(6);
    int bh = S(30);
    int bw = S(32);
    const bool has_tab = !tabs_.empty();
    const bool can_back = has_tab && cur_tab().history_pos > 0;
    const bool can_fwd  = has_tab && cur_tab().history_pos + 1 < static_cast<int>(cur_tab().history.size());
    const bool can_up   = has_tab && !cur_tab().settings_view && !cur_tab().path.empty();

    auto add_nav = [&](int id, wchar_t glyph, bool en, const wchar_t* tip) {
        nav_buttons_.push_back({ id, { bx, by, bx + bw, by + bh }, en, false, L"", tip, glyph, false });
        bx += bw + S(2);
    };
    add_nav(CMD_BACK,    Icons::Back,    can_back, L"Back (Alt+Left)");
    add_nav(CMD_FORWARD, Icons::Forward, can_fwd,  L"Forward (Alt+Right)");
    add_nav(CMD_UP,      Icons::Up,      can_up,   L"Up one level (Alt+Up)");
    add_nav(CMD_REFRESH, Icons::Refresh, true,     L"Refresh (F5)");

    // Address bar + Search box.
    int search_w = (!tabs_.empty() && cur_tab().settings_view) ? 0
                 : ((W >= S(780)) ? S(240) : ((W >= S(560)) ? S(160) : 0));
    int addr_left = bx + S(6);
    int addr_right = (search_w > 0) ? (W - search_w - S(16)) : (W - S(10));
    rc_addr_ = { addr_left, by, std::max(addr_left + S(120), addr_right), by + bh };
    if (search_w > 0) {
        rc_search_ = { rc_addr_.right + S(8), by, W - S(10), by + bh };
        rc_search_clear_ = { rc_search_.right - S(26), rc_search_.top + S(3), rc_search_.right - S(4), rc_search_.bottom - S(3) };
    } else {
        rc_search_ = {};
        rc_search_clear_ = {};
    }

    // Command bar buttons (1:1 Windows 11 Explorer actions).
    cmd_buttons_.clear();
    int cx = S(10);
    int cy = rc_commandbar_.top + S(6);
    int ch = S(30);
    bool in_settings = has_tab && cur_tab().settings_view;
    bool in_disk = has_tab && is_disk_analyzer_view(cur_tab());
    bool in_recycle = has_tab && is_recycle_bin_view(cur_tab());
    bool in_fs = has_tab && !in_settings && !cur_tab().path.empty() && !in_recycle && !in_disk && cur_tab().snapshot.error_code == ERROR_SUCCESS;
    bool in_list = has_tab && !in_settings && !is_this_pc_view(cur_tab()) && !in_disk && cur_tab().snapshot.error_code == ERROR_SUCCESS;
    size_t sel_n = has_tab ? selected_count() : 0;
    bool has_sel = in_list && sel_n > 0;
    bool has_any_items = has_tab && !cur_tab().snapshot.entries.empty();
    bool can_paste = in_fs && clipboard_has_files();

    HDC hdc_meas = GetDC(hwnd_);
    HGDIOBJ old_meas_f = SelectObject(hdc_meas, font_ui_);
    auto add_cmd = [&](int id, wchar_t glyph, const wchar_t* lbl, const wchar_t* tip, bool en, bool chev, bool act = false) {
        int w = S(34);
        if (lbl[0]) {
            SIZE sz{};
            GetTextExtentPoint32W(hdc_meas, lbl, static_cast<int>(wcslen(lbl)), &sz);
            w = S(32) + sz.cx + (chev ? S(24) : S(12));
        }
        cmd_buttons_.push_back({ id, { cx, cy, cx + w, cy + ch }, en, act, lbl, tip, glyph, chev });
        cx += w + S(4);
    };

    if (in_recycle) {
        add_cmd(CMD_EMPTY_RECYCLE, Icons::Delete, L"Empty Recycle Bin", L"Permanently delete all items in Recycle Bin", has_any_items, false);
        add_cmd(CMD_RESTORE_RECYCLE, Icons::Refresh, has_sel ? L"Restore selected" : L"Restore all",
                has_sel ? L"Restore selected items to original location" : L"Restore all items in Recycle Bin",
                has_any_items, false);
        cx += S(8);
        add_cmd(CMD_DELETE, Icons::Delete, L"", L"Delete permanently (Del)", has_sel, false);
        cx += S(8);
        add_cmd(CMD_SORT, Icons::Sort,        L"Sort", L"Sort items", in_list, true);
        add_cmd(CMD_VIEW, Icons::ViewDetails, L"View", L"Change view, options, and theme", true, true);
    } else {
        add_cmd(CMD_NEW, Icons::NewFolder, L"New", L"Create new folder or file (Ctrl+Shift+N)", in_fs, true);
        cx += S(8);
        add_cmd(CMD_CUT,       Icons::Cut,    L"", L"Cut (Ctrl+X)", has_sel, false);
        add_cmd(CMD_COPY,      Icons::Copy,   L"", L"Copy (Ctrl+C)", has_sel, false);
        add_cmd(CMD_PASTE,     Icons::Paste,  L"", L"Paste (Ctrl+V)", can_paste, false);
        add_cmd(CMD_RENAME,    Icons::Rename, L"", L"Rename (F2)", in_list && sel_n == 1, false);
        add_cmd(CMD_COPY_PATH, Icons::Link,   L"", L"Copy path (Ctrl+Shift+C)", in_list, false);
        add_cmd(CMD_DELETE,    Icons::Delete, L"", L"Delete to Recycle Bin (Del)", has_sel, false);
        cx += S(8);
        add_cmd(CMD_SORT, Icons::Sort,        L"Sort", L"Sort items", in_list, true);
        add_cmd(CMD_VIEW, Icons::ViewDetails, L"View", L"Change view, options, and theme", true, true);
    }

    // Right-aligned Command Bar actions (Settings + Split view + Terminal).
    SIZE dp_sz{};
    GetTextExtentPoint32W(hdc_meas, L"Details pane", 12, &dp_sz);
    int dp_btn_w = S(42) + dp_sz.cx;
    int term_btn_w = S(34);
    int settings_btn_w = S(34);
    int rx = W - S(10);
    if (rx - settings_btn_w > cx + S(8)) {
        cmd_buttons_.push_back({
            CMD_SETTINGS, { rx - settings_btn_w, cy, rx, cy + ch }, true, false,
            L"", L"Settings", Icons::Settings, false
        });
        rx -= settings_btn_w + S(4);
    }
    if (rx - dp_btn_w > cx + S(8)) {
        cmd_buttons_.push_back({
            CMD_DETAIL_PANE, { rx - dp_btn_w, cy, rx, cy + ch }, true, show_detail_pane_,
            L"Details pane", L"Toggle the secondary details and preview pane (Alt+P)", Icons::ViewDetails, false
        });
        rx -= dp_btn_w + S(6);
    }
    if (rx - term_btn_w > cx + S(8)) {
        cmd_buttons_.push_back({
            CMD_TERMINAL, { rx - term_btn_w, cy, rx, cy + ch }, true, false,
            L"", L"Open in Terminal", Icons::Terminal, false
        });
    }
    SelectObject(hdc_meas, old_meas_f);
    ReleaseDC(hwnd_, hdc_meas);

    // Status bar right-side zoom controls + view toggles (Details / Large icons / Disk Analyzer).
    status_buttons_.clear();
    int sb_btn = S(24);
    int sby = rc_statusbar_.top + 1;
    int sbh = rc_statusbar_.bottom - rc_statusbar_.top - 2;
    ViewMode vm = has_tab ? cur_tab().view_mode : ViewMode::Details;
    int srx = W - S(6);

    HitButton btn_grid{
        CMD_STATUS_LARGE_ICONS, { srx - sb_btn, sby, srx, sby + sbh },
        true, !in_disk && is_icon_view_mode(vm),
        L"", L"Thumbnail / icon view", Icons::ViewGrid, false
    };
    srx -= sb_btn + S(4);

    HitButton btn_det{
        CMD_STATUS_DETAILS, { srx - sb_btn, sby, srx, sby + sbh },
        true, !in_disk && vm == ViewMode::Details, L"", L"Details view", Icons::ViewDetails, false
    };
    srx -= sb_btn + S(4);

    // Disk Analyzer remains available from the navigation pane and keyboard shortcut.
    // Keep it out of the compact status strip so zoom/view controls have room.
    srx -= S(10);

    if (in_list && W >= S(540)) {
        int z_btn = S(22);
        int z_pct_w = S(46);
        int pct = current_zoom_percent();
        std::wstring zlbl = is_icon_view_mode(vm) ? (std::to_wstring(pct) + L"%") : L"100%";

        HitButton btn_zin{
            CMD_ZOOM_IN, { srx - z_btn, sby, srx, sby + sbh },
            true, false, L"", L"Zoom in (Ctrl++ or Ctrl+Wheel)", Icons::Plus, false
        };
        srx -= z_btn + S(2);

        HitButton btn_zrst{
            CMD_ZOOM_RESET, { srx - z_pct_w, sby, srx, sby + sbh },
            true, is_icon_view_mode(vm), zlbl, L"Reset zoom (Ctrl+0)", 0, false
        };
        srx -= z_pct_w + S(2);

        HitButton btn_zout{
            CMD_ZOOM_OUT, { srx - z_btn, sby, srx, sby + sbh },
            true, false, L"", L"Zoom out (Ctrl+- or Ctrl+Wheel)", Icons::Minus, false
        };

        // Keep left-to-right order in status_buttons_ for Tab/Arrow focus and right-edge text clipping.
        status_buttons_.push_back(btn_zout);
        status_buttons_.push_back(btn_zrst);
        status_buttons_.push_back(btn_zin);
    }

    status_buttons_.push_back(btn_det);
    status_buttons_.push_back(btn_grid);
}

void ExplorerWindow::build_breadcrumbs() {
    breadcrumbs_.clear();
    if (tabs_.empty()) return;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };

    HDC hdc = GetDC(hwnd_);
    HGDIOBJ old_f = SelectObject(hdc, font_ui_);

    std::vector<std::pair<std::wstring, std::wstring>> parts;
    parts.push_back({ L"This PC", L"" });

    const std::wstring& p = cur_tab().path;
    if (cur_tab().settings_view) {
        parts.push_back({ L"Settings", L"" });
    } else
    if (_wcsicmp(p.c_str(), RECYCLE_BIN_PATH) == 0) {
        parts.push_back({ L"Recycle Bin", RECYCLE_BIN_PATH });
    } else if (_wcsicmp(p.c_str(), DISK_ANALYZER_PATH) == 0) {
        parts.push_back({ L"Disk Analyzer", DISK_ANALYZER_PATH });
        if (!disk_target_path_.empty()) {
            parts.push_back({ disk_target_path_, DISK_ANALYZER_PATH });
        }
    } else if (!p.empty()) {
        if (p.size() >= 2 && p[1] == L':') {
            std::wstring root = p.substr(0, 2) + L"\\";
            std::wstring drive_lbl = p.substr(0, 2);
            for (const auto& d : drives_) {
                if (_wcsicmp(d.root.c_str(), root.c_str()) == 0) {
                    drive_lbl = d.display_name;
                    break;
                }
            }
            parts.push_back({ drive_lbl, root });
            size_t pos = 3;
            while (pos < p.size()) {
                size_t next = p.find(L'\\', pos);
                std::wstring seg = (next == std::wstring::npos) ? p.substr(pos) : p.substr(pos, next - pos);
                if (!seg.empty()) {
                    std::wstring accum = (next == std::wstring::npos) ? p : p.substr(0, next);
                    parts.push_back({ seg, accum });
                }
                if (next == std::wstring::npos) break;
                pos = next + 1;
            }
        } else {
            parts.push_back({ p, p });
        }
    }

    int x = rc_addr_.left + S(28);
    const int max_x = rc_addr_.right - S(8);
    const int top = rc_addr_.top + S(2);
    const int bot = rc_addr_.bottom - S(2);
    const int chev_w = S(16);

    // Keep trailing segments visible when path is very deep.
    std::vector<int> widths(parts.size());
    int total_w = 0;
    for (size_t i = 0; i < parts.size(); ++i) {
        SIZE sz{};
        GetTextExtentPoint32W(hdc, parts[i].first.c_str(), static_cast<int>(parts[i].first.size()), &sz);
        widths[i] = sz.cx + S(12);
        total_w += widths[i] + chev_w;
    }
    size_t start_i = 0;
    while (start_i + 1 < parts.size() && total_w > (max_x - x)) {
        total_w -= (widths[start_i] + chev_w);
        ++start_i;
    }

    for (size_t i = start_i; i < parts.size(); ++i) {
        int seg_w = std::min(widths[i], std::max(S(32), max_x - x));
        BreadcrumbSeg seg;
        seg.label = parts[i].first;
        seg.path = parts[i].second;
        seg.text_rc = { x, top, x + seg_w, bot };
        x += seg_w;
        if (x + chev_w <= max_x) {
            seg.has_chevron = true;
            seg.chev_rc = { x, top, x + chev_w, bot };
            x += chev_w;
        }
        breadcrumbs_.push_back(std::move(seg));
        if (x >= max_x) break;
    }

    SelectObject(hdc, old_f);
    ReleaseDC(hwnd_, hdc);
}

void ExplorerWindow::update_tooltip_text(const std::wstring& text) {
    if (!hwnd_tooltip_ || text == last_tooltip_) return;
    last_tooltip_ = text;
    TTTOOLINFOW ti{};
    ti.cbSize = sizeof(ti);
    ti.hwnd = hwnd_;
    ti.uId = 1;
    ti.lpszText = const_cast<LPWSTR>(last_tooltip_.c_str());
    SendMessageW(hwnd_tooltip_, TTM_UPDATETIPTEXTW, 0, reinterpret_cast<LPARAM>(&ti));
}

// Liquid Glass optics styles and analytical spring physics loop

LiquidMath::LiquidGlassStyle ExplorerWindow::glass_style_selected() const noexcept {
    auto S = [&](int px) { return static_cast<float>(dpi_scale(px, dpi_)); };
    if (theme_.dark) {
        return { RGB(43, 84, 126), RGB(158, 226, 255), RGB(76, 152, 224), 0.88f, 0.36f, S(7), 2.0f, true };
    }
    return { RGB(196, 226, 255), RGB(54, 112, 170), RGB(92, 154, 214), 0.86f, 0.28f, S(7), 2.0f, false };
}

LiquidMath::LiquidGlassStyle ExplorerWindow::glass_style_hover() const noexcept {
    auto S = [&](int px) { return static_cast<float>(dpi_scale(px, dpi_)); };
    if (theme_.dark) {
        return { RGB(62, 76, 94), RGB(174, 224, 255), RGB(76, 126, 178), 0.44f, 0.22f, S(7), 1.6f, true };
    }
    return { RGB(210, 230, 250), RGB(72, 126, 180), RGB(116, 164, 214), 0.56f, 0.24f, S(7), 1.6f, false };
}

LiquidMath::LiquidGlassStyle ExplorerWindow::glass_style_tab() const noexcept {
    auto S = [&](int px) { return static_cast<float>(dpi_scale(px, dpi_)); };
    if (theme_.dark) {
        return { RGB(52, 62, 74), RGB(166, 220, 255), RGB(78, 134, 192), 0.84f, 0.32f, S(8), 2.0f, true };
    }
    return { RGB(248, 251, 255), RGB(72, 126, 180), RGB(116, 164, 214), 0.92f, 0.24f, S(8), 2.0f, false };
}

void ExplorerWindow::ensure_anim_running() {
    if ((reduced_motion_ && !dragging_marquee_ && !disk_engine_.is_scanning()) || !hwnd_) return;
    mark_user_active();
    if (!anim_timer_on_) {
        last_anim_ms_ = qpc_now_ms();
        SetTimer(hwnd_, ANIM_TIMER_ID, anim_interval_ms_, nullptr);
        anim_timer_on_ = true;
    }
}

void ExplorerWindow::stop_anim_timer() {
    if (anim_timer_on_ && hwnd_) {
        KillTimer(hwnd_, ANIM_TIMER_ID);
        anim_timer_on_ = false;
        schedule_idle_trim(750);
    }
}

void ExplorerWindow::sync_tab_glass_target(bool snap_now) {
    if (active_tab_ < 0 || active_tab_ >= static_cast<int>(tab_rects_.size())) return;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    RECT pill = tab_rects_[active_tab_];
    pill.top = std::max<LONG>(S(3), pill.top - S(2));
    pill.bottom -= S(3);
    if (snap_now || reduced_motion_) {
        tab_glass_.snap(pill, 1.0f);
    } else {
        tab_glass_.set_target(pill, 1.0f, false);
        ensure_anim_running();
    }
}

void ExplorerWindow::sync_sidebar_glass_target(bool snap_now) {
    if (rc_sidebar_.right <= rc_sidebar_.left || tabs_.empty()) {
        sidebar_active_glass_.alpha.snap(0.0f);
        return;
    }
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    const int row_h = sidebar_row_height();
    const int sb_w = S(10);
    const int content_h = static_cast<int>(sidebar_nodes_.size()) * row_h + S(12);
    const int view_h = rc_sidebar_.bottom - rc_sidebar_.top;
    const bool has_sb = content_h > view_h;
    const int right_edge = rc_sidebar_.right - (has_sb ? sb_w + S(4) : S(6));
    const std::wstring& cur_p = cur_tab().path;

    for (int i = 0; i < static_cast<int>(sidebar_nodes_.size()); ++i) {
        const auto& node = sidebar_nodes_[i];
        if (node.kind == SidebarNode::Kind::Header) continue;
        bool is_current = (node.kind == SidebarNode::Kind::ThisPC && cur_p.empty()) ||
                          (node.kind == SidebarNode::Kind::RecycleBin && _wcsicmp(cur_p.c_str(), RECYCLE_BIN_PATH) == 0) ||
                          (node.kind == SidebarNode::Kind::DiskAnalyzer && _wcsicmp(cur_p.c_str(), DISK_ANALYZER_PATH) == 0) ||
                          (!node.path.empty() && !cur_p.empty() && _wcsicmp(node.path.c_str(), cur_p.c_str()) == 0);
        if (is_current) {
            int y = rc_sidebar_.top + S(6) + i * row_h - sidebar_scroll_y_;
            RECT row_r{ rc_sidebar_.left + S(6), y + S(1), right_edge, y + row_h - S(1) };
            if (snap_now || reduced_motion_) {
                sidebar_active_glass_.snap(row_r, 1.0f);
            } else {
                sidebar_active_glass_.set_target(row_r, 1.0f, false);
                ensure_anim_running();
            }
            return;
        }
    }
    if (snap_now || reduced_motion_) {
        sidebar_active_glass_.alpha.snap(0.0f);
    } else {
        sidebar_active_glass_.alpha.set_target(0.0f, false);
        ensure_anim_running();
    }
}

void ExplorerWindow::on_anim_tick() {
    double now = qpc_now_ms();
    float dt = static_cast<float>((now - last_anim_ms_) * 0.001);
    last_anim_ms_ = now;
    if (dt < 0.001f) dt = static_cast<float>(anim_interval_ms_) * 0.001f;
    if (dt > 0.04f) dt = 0.04f;

    auto rect_eq = [](const RECT& a, const RECT& b) noexcept {
        return a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom;
    };
    auto step_glass = [&](LiquidMath::LiquidRectSpring& sp, RECT& out_dirty_union, bool& out_vis_changed) {
        RECT old_r = sp.current_rect();
        int old_a = static_cast<int>(std::lround(sp.alpha.value * 255.0f));
        bool moving = sp.step(dt, reduced_motion_);
        RECT new_r = sp.current_rect();
        int new_a = static_cast<int>(std::lround(sp.alpha.value * 255.0f));
        out_vis_changed = (!rect_eq(old_r, new_r) || old_a != new_a);
        if (out_vis_changed) out_dirty_union = rect_union_nonempty(old_r, new_r);
        return moving;
    };

    RECT u_tab{}, u_sb_a{}, u_sb_h{}, u_nav{}, u_cmd{}, u_list{};
    bool v_tab = false, v_sb_a = false, v_sb_h = false, v_nav = false, v_cmd = false, v_list = false;

    bool tab_m  = step_glass(tab_glass_, u_tab, v_tab);
    bool sb_m   = step_glass(sidebar_active_glass_, u_sb_a, v_sb_a) |
                  step_glass(sidebar_hover_glass_, u_sb_h, v_sb_h);
    bool nav_m  = step_glass(nav_hover_glass_, u_nav, v_nav);
    bool cmd_m  = step_glass(cmd_hover_glass_, u_cmd, v_cmd);

    RECT old_list_glass = prev_list_glass_rc_;
    int old_list_a = static_cast<int>(std::lround(list_hover_glass_.alpha.value * 255.0f));
    bool list_h = list_hover_glass_.step(dt, reduced_motion_);
    RECT cur_list_glass = list_hover_glass_.current_rect();
    int cur_list_a = static_cast<int>(std::lround(list_hover_glass_.alpha.value * 255.0f));
    prev_list_glass_rc_ = cur_list_glass;
    v_list = (!rect_eq(old_list_glass, cur_list_glass) || old_list_a != cur_list_a);
    if (v_list) u_list = rect_union_nonempty(old_list_glass, cur_list_glass);

    int old_slide = static_cast<int>(std::lround(nav_slide_spring_.value));
    bool slide_m = nav_slide_spring_.step(dt, reduced_motion_);
    bool v_slide = (static_cast<int>(std::lround(nav_slide_spring_.value)) != old_slide);
    bool scr_m  = false;
    bool zoom_m = false;
    bool marquee_scr = false;
    bool disk_scan_live = (!tabs_.empty() && is_disk_analyzer_view(cur_tab()) && disk_engine_.is_scanning());
    bool full_list_dirty = v_slide || disk_scan_live;

    if (!tabs_.empty() && is_icon_view_mode(cur_tab().view_mode) && zoom_spring_.initialized) {
        int old_h = std::max(1, list_content_height());
        zoom_m = zoom_spring_.step(dt, reduced_motion_);
        float clamped_z = std::clamp(zoom_spring_.value, ZOOM_MIN_DIP, ZOOM_MAX_DIP);
        if (std::fabs(clamped_z - cur_tab().zoom_ico_dip) > 0.05f || zoom_m) {
            cur_tab().zoom_ico_dip = clamped_z;
            int new_h = std::max(1, list_content_height());
            int view_h = std::max(1, static_cast<int>(rc_list_.bottom - rc_list_.top));
            if (old_h != new_h) {
                double ratio = static_cast<double>(cur_tab().scroll_y + view_h / 2) / static_cast<double>(old_h);
                int target_scroll = static_cast<int>(std::llround(ratio * new_h - view_h * 0.5));
                cur_tab().scroll_y = std::clamp(target_scroll, 0, std::max(0, new_h - view_h));
                scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
            }
            std::wstring zlbl = std::to_wstring(current_zoom_percent()) + L"%";
            for (auto& b : status_buttons_) {
                if (b.id == CMD_ZOOM_RESET) { b.label = zlbl; break; }
            }
            if (pt_in(rc_list_, cursor_pt_)) {
                hover_list_ = list_hit_test(cursor_pt_);
                if (hover_list_ >= 0) {
                    list_hover_glass_.snap(list_item_rect(hover_list_), list_hover_glass_.alpha.value);
                    prev_list_glass_rc_ = list_hover_glass_.current_rect();
                }
            }
            full_list_dirty = true;
            InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
        }
    }

    if (dragging_marquee_ && !tabs_.empty()) {
        auto S = [&](int px) { return dpi_scale(px, dpi_); };
        RECT active_rc = is_this_pc_view(cur_tab()) ? rc_content_ : rc_list_;
        int view_h = std::max(1, static_cast<int>(active_rc.bottom - active_rc.top));
        int max_y = std::max(0, list_content_height() - view_h);
        int zone = S(28);
        if (max_y > 0) {
            float speed = 0.0f;
            if (marquee_cur_.y < active_rc.top + zone && cur_tab().scroll_y > 0) {
                float u = std::clamp(static_cast<float>((active_rc.top + zone) - marquee_cur_.y) / static_cast<float>(zone), 0.0f, 2.5f);
                speed = -static_cast<float>(S(420)) * u * u;
            } else if (marquee_cur_.y > active_rc.bottom - zone && cur_tab().scroll_y < max_y) {
                float u = std::clamp(static_cast<float>(marquee_cur_.y - (active_rc.bottom - zone)) / static_cast<float>(zone), 0.0f, 2.5f);
                speed = static_cast<float>(S(420)) * u * u;
            }
            if (speed != 0.0f) {
                int step = static_cast<int>(std::lround(speed * dt));
                if (step == 0) step = (speed < 0.0f) ? -1 : 1;
                int next_y = std::clamp(cur_tab().scroll_y + step, 0, max_y);
                if (next_y != cur_tab().scroll_y) {
                    cur_tab().scroll_y = next_y;
                    scroll_spring_.snap(static_cast<float>(next_y));
                    queue_visible_icons();
                    update_marquee_selection();
                    full_list_dirty = true;
                    marquee_scr = true;
                }
            }
        }
    }

    if (!tabs_.empty() && scroll_spring_.initialized && !dragging_scrollbar_ && !dragging_marquee_) {
        scr_m = scroll_spring_.step(dt, reduced_motion_);
        int new_y = static_cast<int>(std::lround(scroll_spring_.value));
        if (new_y != cur_tab().scroll_y) {
            cur_tab().scroll_y = new_y;
            clamp_scroll();
            queue_visible_icons();
            if (pt_in(rc_content_, cursor_pt_)) {
                hover_list_ = list_hit_test(cursor_pt_);
                if (hover_list_ >= 0) {
                    list_hover_glass_.snap(list_item_rect(hover_list_), list_hover_glass_.alpha.value);
                    prev_list_glass_rc_ = list_hover_glass_.current_rect();
                }
            }
            full_list_dirty = true;
        }
    }

    const int pad = dpi_scale(6, dpi_);
    if (v_tab)  invalidate_clamped(hwnd_, u_tab, rc_tabbar_, pad);
    if (v_nav)  invalidate_clamped(hwnd_, u_nav, rc_navbar_, pad);
    if (v_sb_a || v_sb_h) {
        RECT u_sb = v_sb_a && v_sb_h ? rect_union_nonempty(u_sb_a, u_sb_h) : (v_sb_a ? u_sb_a : u_sb_h);
        invalidate_clamped(hwnd_, u_sb, rc_sidebar_, pad);
    }
    if (v_cmd)  invalidate_clamped(hwnd_, u_cmd, rc_commandbar_, pad);
    if (full_list_dirty) {
        InvalidateRect(hwnd_, &rc_content_, FALSE);
    } else if (v_list) {
        // Dirty-rect only the gliding hover pill so thumbnail/details views never repaint unrelated items.
        invalidate_clamped(hwnd_, u_list, rc_content_, dpi_scale(8, dpi_));
    }

    bool media_m = media_viewer_.step_anim(dt);

    if (!(tab_m || nav_m || sb_m || cmd_m || list_h || slide_m || scr_m || zoom_m || marquee_scr || disk_scan_live || media_m)) {
        stop_anim_timer();
    }
}

// Painting

void ExplorerWindow::paint(HDC hdc, const RECT& raw_dirty) {
    const int W = rc_client_.right;
    const int H = rc_client_.bottom;
    if (W <= 0 || H <= 0) return;

    if (idle_eco_active_) {
        mark_user_active();
        if (!anim_timer_on_) schedule_idle_trim(500);
    }

    RECT dirty = raw_dirty;
    if (dirty.left < 0) dirty.left = 0;
    if (dirty.top < 0) dirty.top = 0;
    if (dirty.right > W) dirty.right = W;
    if (dirty.bottom > H) dirty.bottom = H;
    const int dw = dirty.right - dirty.left;
    const int dh = dirty.bottom - dirty.top;
    if (dw <= 0 || dh <= 0) return;

    // Bucketed dirty-sized offscreen backbuffer: grows in 256x128 steps to avoid reallocation during
    // hover glides, stays compact on small repaints, and is freed completely by IDLE_TRIM_TIMER_ID.
    if (!backbuf_dc_ || backbuf_w_ < dw || backbuf_h_ < dh) {
        int nw = std::min(W, std::max(backbuf_w_, (dw + 255) & ~255));
        int nh = std::min(H, std::max(backbuf_h_, (dh + 127) & ~127));
        if (nw < dw) nw = dw;
        if (nh < dh) nh = dh;
        if (backbuf_dc_) DeleteDC(backbuf_dc_);
        if (backbuf_bmp_) DeleteObject(backbuf_bmp_);
        backbuf_dc_ = CreateCompatibleDC(hdc);
        backbuf_bmp_ = CreateCompatibleBitmap(hdc, nw, nh);
        SelectObject(backbuf_dc_, backbuf_bmp_);
        backbuf_w_ = nw;
        backbuf_h_ = nh;
    }

    int saved = SaveDC(backbuf_dc_);
    SetViewportOrgEx(backbuf_dc_, -dirty.left, -dirty.top, nullptr);
    IntersectClipRect(backbuf_dc_, dirty.left, dirty.top, dirty.right, dirty.bottom);

    if (media_viewer_.is_open()) {
        if (!media_viewer_.is_fullscreen() && rects_intersect(dirty, rc_tabbar_)) {
            paint_tabbar(backbuf_dc_);
        }
        media_viewer_.paint(backbuf_dc_, dirty, glass_);
    } else {
        if (rects_intersect(dirty, rc_tabbar_))     paint_tabbar(backbuf_dc_);
        if (rects_intersect(dirty, rc_navbar_))     paint_navbar(backbuf_dc_);
        if (rects_intersect(dirty, rc_commandbar_)) paint_commandbar(backbuf_dc_);
        if (rects_intersect(dirty, rc_sidebar_))    paint_sidebar(backbuf_dc_);
        if (rects_intersect(dirty, rc_splitter_)) {
            fill_solid(backbuf_dc_, rc_splitter_, theme_.sidebar_bg);
            RECT hairline{ rc_splitter_.right - 1, rc_splitter_.top, rc_splitter_.right, rc_splitter_.bottom };
            fill_solid(backbuf_dc_, hairline, theme_.border_subtle);
        }
        if (rects_intersect(dirty, rc_content_))    paint_file_pane(backbuf_dc_);
        if (rects_intersect(dirty, rc_detailpane_)) paint_detail_pane(backbuf_dc_);
        if (rects_intersect(dirty, rc_statusbar_))  paint_statusbar(backbuf_dc_);
    }

    RestoreDC(backbuf_dc_, saved);

    BitBlt(hdc, dirty.left, dirty.top, dw, dh, backbuf_dc_, 0, 0, SRCCOPY);
}

void ExplorerWindow::paint_tabbar(HDC hdc) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    fill_solid(hdc, rc_tabbar_, transparent_topbar_
        ? material_surface_color(theme_.titlebar_bg, theme_, surface_material_, material_strength_)
        : theme_.titlebar_bg);

    int saved = SaveDC(hdc);
    IntersectClipRect(hdc, rc_tabbar_.left, rc_tabbar_.top, rc_cap_min_.left, rc_tabbar_.bottom);

    for (int i = 0; i < static_cast<int>(tabs_.size()) && i < static_cast<int>(tab_rects_.size()); ++i) {
        bool is_drop = (drop_zone_ == DropZone::Tab && drop_index_ == i);
        if (!is_drop && (i == active_tab_ || i != hover_tab_)) continue;
        RECT hr = tab_rects_[i];
        hr.top = std::max<LONG>(S(3), hr.top - S(2));
        hr.bottom -= S(3);
        glass_.draw_pill(hdc, hr, cursor_pt_, is_drop ? glass_style_selected() : glass_style_hover(),
                         is_drop ? 0.95f : 0.75f, 0.0f);
    }

    if (tab_glass_.alpha.value > 0.02f && !tabs_.empty()) {
        RECT active_pill = tab_glass_.current_rect();
        glass_.draw_pill(hdc, active_pill, cursor_pt_, glass_style_tab(),
                         tab_glass_.alpha.value, tab_glass_.speed_norm());
    }

    for (int i = 0; i < static_cast<int>(tabs_.size()) && i < static_cast<int>(tab_rects_.size()); ++i) {
        const RECT& tr = tab_rects_[i];
        RECT pill = tr;
        pill.top = std::max<LONG>(S(3), pill.top - S(2));
        pill.bottom -= S(3);
        bool active = (i == active_tab_);
        bool hov = (i == hover_tab_);

        int ico = S(16);
        int iy = pill.top + ((pill.bottom - pill.top) - ico) / 2;
        if (tabs_[i].icon_index >= 0) {
            icons_.draw_sys_icon(hdc, tabs_[i].icon_index, pill.left + S(10), iy, ico, false);
        } else {
            RECT ir{ pill.left + S(8), pill.top, pill.left + S(26), pill.bottom };
            wchar_t tg = tabs_[i].settings_view ? Icons::Settings
                       : (is_disk_analyzer_view(tabs_[i]) ? Icons::Storage
                       : (tabs_[i].path.empty() ? Icons::ThisPC : Icons::Folder));
            draw_glyph(hdc, font_icon_sm_, tg, ir, is_disk_analyzer_view(tabs_[i]) ? theme_.accent : theme_.text_primary);
        }
        RECT label_r{ pill.left + S(30), pill.top, tab_close_rects_[i].left - S(4), pill.bottom };
        draw_text_clipped(hdc, active ? font_ui_bold_ : font_ui_, tabs_[i].title, label_r,
                          active ? theme_.text_primary : theme_.text_secondary, DT_LEFT | DT_VCENTER);

        RECT cr = tab_close_rects_[i];
        int cb = cr.bottom - cr.top;
        cr.top = pill.top + ((pill.bottom - pill.top) - cb) / 2;
        cr.bottom = cr.top + cb;
        if (i == hover_tab_close_) {
            glass_.draw_pill(hdc, cr, cursor_pt_, glass_style_hover(), 0.90f, 0.0f);
        }
        draw_glyph(hdc, font_icon_sm_, Icons::Close, cr,
                   (active || hov) ? theme_.text_primary : theme_.text_secondary);

        if (keyboard_focus_visible_ && focus_zone_ == FocusZone::TabBar && active) {
            draw_focus_rect_ring(hdc, pill, theme_.focus_ring, 2, S(16));
        }
    }

    if (hover_new_tab_) {
        glass_.draw_pill(hdc, rc_new_tab_, cursor_pt_, glass_style_hover(), 0.9f, 0.0f);
    }
    draw_glyph(hdc, font_icon_sm_, Icons::Plus, rc_new_tab_, theme_.text_primary);

    RestoreDC(hdc, saved);

    // Caption buttons (Minimize, Maximize/Restore, Close).
    auto draw_cap = [&](const RECT& rc, wchar_t g, int cap_id, bool is_close) {
        bool hov = (hover_cap_ == cap_id);
        if (hov) {
            fill_solid(hdc, rc, is_close ? theme_.close_hover_bg : theme_.hover_bg);
        }
        COLORREF fg = (hov && is_close) ? theme_.close_hover_fg
                    : (window_active_ ? theme_.text_primary : theme_.text_secondary);
        draw_glyph(hdc, font_icon_sm_, g, rc, fg);
    };
    draw_cap(rc_cap_min_,   Icons::Minimize, 1, false);
    draw_cap(rc_cap_max_,   IsZoomed(hwnd_) ? Icons::Restore : Icons::Maximize, 2, false);
    draw_cap(rc_cap_close_, Icons::Close,    3, true);
}

void ExplorerWindow::paint_navbar(HDC hdc) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    fill_solid(hdc, rc_navbar_, transparent_topbar_
        ? material_surface_color(theme_.navbar_bg, theme_, surface_material_, material_strength_)
        : theme_.navbar_bg);

    if (nav_hover_glass_.alpha.value > 0.02f) {
        glass_.draw_pill(hdc, nav_hover_glass_.current_rect(), cursor_pt_, glass_style_hover(),
                         nav_hover_glass_.alpha.value, nav_hover_glass_.speed_norm());
    }

    for (int i = 0; i < static_cast<int>(nav_buttons_.size()); ++i) {
        const auto& b = nav_buttons_[i];
        if (b.enabled && i == pressed_nav_) {
            glass_.draw_pill(hdc, b.rc, cursor_pt_, glass_style_selected(), 0.85f, 0.0f);
        }
        COLORREF fg = b.enabled ? theme_.text_primary : theme_.text_disabled;
        draw_glyph(hdc, font_icon_, b.glyph, b.rc, fg);
        if (keyboard_focus_visible_ && focus_zone_ == FocusZone::NavBar && focus_btn_idx_ == i) {
            draw_focus_rect_ring(hdc, b.rc, theme_.focus_ring, 2);
        }
    }

    // Address bar container.
    COLORREF addr_border = editing_address_ ? theme_.accent : theme_.border_interactive;
    draw_round_box(hdc, rc_addr_, S(10), theme_.input_bg, addr_border, true);
    int ico = S(16);
    int iy = rc_addr_.top + ((rc_addr_.bottom - rc_addr_.top) - ico) / 2;
    if (!tabs_.empty() && cur_tab().icon_index >= 0) {
        icons_.draw_sys_icon(hdc, cur_tab().icon_index, rc_addr_.left + S(7), iy, ico, false);
    } else {
        RECT ir{ rc_addr_.left + S(5), rc_addr_.top, rc_addr_.left + S(25), rc_addr_.bottom };
        bool in_disk = !tabs_.empty() && is_disk_analyzer_view(cur_tab());
        wchar_t ag = in_disk ? Icons::Storage : ((!tabs_.empty() && cur_tab().path.empty()) ? Icons::ThisPC : Icons::Folder);
        draw_glyph(hdc, font_icon_sm_, ag, ir, in_disk ? theme_.accent : theme_.text_primary);
    }

    if (!editing_address_) {
        for (int i = 0; i < static_cast<int>(breadcrumbs_.size()); ++i) {
            const auto& seg = breadcrumbs_[i];
            if (drop_zone_ == DropZone::Breadcrumb && drop_index_ == i) {
                glass_.draw_pill(hdc, seg.text_rc, cursor_pt_, glass_style_selected(), 0.95f, 0.0f);
            } else if (i == hover_crumb_) {
                glass_.draw_pill(hdc, seg.text_rc, cursor_pt_, glass_style_hover(), 0.92f, 0.0f);
            }
            RECT tr = seg.text_rc;
            tr.left += S(5);
            tr.right -= S(4);
            draw_text_clipped(hdc, font_ui_, seg.label, tr, theme_.text_primary, DT_LEFT | DT_VCENTER);
            if (seg.has_chevron) {
                if (i == hover_crumb_chev_) {
                    glass_.draw_pill(hdc, seg.chev_rc, cursor_pt_, glass_style_hover(), 0.92f, 0.0f);
                }
                draw_glyph(hdc, font_icon_sm_, Icons::ChevronRight, seg.chev_rc, theme_.text_secondary);
            }
        }
    }

    // Search box container.
    if (rc_search_.right > rc_search_.left) {
        bool search_focused = (GetFocus() == hwnd_search_edit_);
        draw_round_box(hdc, rc_search_, S(10), theme_.input_bg, search_focused ? theme_.accent : theme_.border_interactive, true);
        RECT icon_r{ rc_search_.left + S(4), rc_search_.top, rc_search_.left + S(26), rc_search_.bottom };
        draw_glyph(hdc, font_icon_sm_, Icons::Search, icon_r, theme_.text_secondary);
        if (!tabs_.empty() && !cur_tab().filter_text.empty()) {
            draw_glyph(hdc, font_icon_sm_, Icons::Clear, rc_search_clear_, theme_.text_primary);
        }
    }

    RECT sep{ rc_navbar_.left, rc_navbar_.bottom - 1, rc_navbar_.right, rc_navbar_.bottom };
    fill_solid(hdc, sep, theme_.border_subtle);
}

void ExplorerWindow::paint_commandbar(HDC hdc) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    fill_solid(hdc, rc_commandbar_, transparent_topbar_
        ? material_surface_color(theme_.commandbar_bg, theme_, surface_material_, material_strength_)
        : theme_.commandbar_bg);

    if (cmd_hover_glass_.alpha.value > 0.02f) {
        glass_.draw_pill(hdc, cmd_hover_glass_.current_rect(), cursor_pt_, glass_style_hover(),
                         cmd_hover_glass_.alpha.value, cmd_hover_glass_.speed_norm());
    }

    for (int i = 0; i < static_cast<int>(cmd_buttons_.size()); ++i) {
        const auto& b = cmd_buttons_[i];
        bool prs = (i == pressed_cmd_);
        if (b.active) {
            glass_.draw_pill(hdc, b.rc, cursor_pt_, glass_style_selected(), 1.0f, 0.0f);
        } else if (b.enabled && prs) {
            glass_.draw_pill(hdc, b.rc, cursor_pt_, glass_style_selected(), 0.82f, 0.0f);
        }

        COLORREF fg = !b.enabled ? theme_.text_disabled
                    : (b.active ? theme_.text_on_selected : theme_.text_primary);

        if (b.label.empty()) {
            draw_glyph(hdc, font_icon_, b.glyph, b.rc, fg);
        } else {
            RECT ir{ b.rc.left + S(6), b.rc.top, b.rc.left + S(28), b.rc.bottom };
            draw_glyph(hdc, font_icon_, b.glyph, ir, (b.id == CMD_NEW && b.enabled) ? theme_.accent : fg);
            int right_pad = b.has_chevron ? S(18) : S(8);
            RECT lr{ b.rc.left + S(30), b.rc.top, b.rc.right - right_pad, b.rc.bottom };
            draw_text_clipped(hdc, font_ui_, b.label, lr, fg, DT_LEFT | DT_VCENTER);
            if (b.has_chevron) {
                RECT cr{ b.rc.right - S(18), b.rc.top, b.rc.right - S(4), b.rc.bottom };
                draw_glyph(hdc, font_icon_sm_, Icons::ChevronDown, cr, fg);
            }
        }

        if (keyboard_focus_visible_ && focus_zone_ == FocusZone::CommandBar && focus_btn_idx_ == i) {
            draw_focus_rect_ring(hdc, b.rc, theme_.focus_ring, 2, S(14));
        }
    }

    RECT sep{ rc_commandbar_.left, rc_commandbar_.bottom - 1, rc_commandbar_.right, rc_commandbar_.bottom };
    fill_solid(hdc, sep, theme_.border_subtle);
}

void ExplorerWindow::paint_sidebar(HDC hdc) {
    if (rc_sidebar_.right <= rc_sidebar_.left) return;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    fill_solid(hdc, rc_sidebar_, transparent_sidebar_
        ? material_surface_color(theme_.sidebar_bg, theme_, surface_material_, material_strength_)
        : theme_.sidebar_bg);

    int saved = SaveDC(hdc);
    IntersectClipRect(hdc, rc_sidebar_.left, rc_sidebar_.top, rc_sidebar_.right, rc_sidebar_.bottom);
    RECT clip_rc{};
    GetClipBox(hdc, &clip_rc);

    const int row_h = sidebar_row_height();
    const int sb_w = S(10);
    const int content_h = static_cast<int>(sidebar_nodes_.size()) * row_h + S(12);
    const int view_h = rc_sidebar_.bottom - rc_sidebar_.top;
    const bool has_sb = content_h > view_h;
    const int right_edge = rc_sidebar_.right - (has_sb ? sb_w + S(4) : S(6));

    const std::wstring_view cur_p = tabs_.empty() ? std::wstring_view{} : std::wstring_view(cur_tab().path);

    if (sidebar_hover_glass_.alpha.value > 0.02f) {
        RECT hr = sidebar_hover_glass_.current_rect();
        if (rects_intersect(hr, clip_rc)) {
            glass_.draw_pill(hdc, hr, cursor_pt_, glass_style_hover(),
                             sidebar_hover_glass_.alpha.value, sidebar_hover_glass_.speed_norm());
        }
    }
    if (sidebar_active_glass_.alpha.value > 0.02f) {
        RECT ar = sidebar_active_glass_.current_rect();
        if (rects_intersect(ar, clip_rc)) {
            glass_.draw_pill(hdc, ar, cursor_pt_, glass_style_tab(),
                             sidebar_active_glass_.alpha.value, sidebar_active_glass_.speed_norm());
            RECT pill{ ar.left + S(4), ar.top + S(7), ar.left + S(7), ar.bottom - S(7) };
            draw_round_box(hdc, pill, S(3), theme_.accent, theme_.accent, false);
        }
    }

    for (int i = 0; i < static_cast<int>(sidebar_nodes_.size()); ++i) {
        int y = rc_sidebar_.top + S(6) + i * row_h - sidebar_scroll_y_;
        if (y + row_h < clip_rc.top) continue;
        if (y > clip_rc.bottom) break;

        const auto& node = sidebar_nodes_[i];
        RECT row_r{ rc_sidebar_.left + S(6), y + S(1), right_edge, y + row_h - S(1) };

        if (node.kind == SidebarNode::Kind::Header) {
            RECT hr{ row_r.left + S(8), row_r.top + S(4), row_r.right, row_r.bottom };
            draw_text_clipped(hdc, font_ui_small_, node.label, hr, theme_.text_secondary, DT_LEFT | DT_VCENTER);
            continue;
        }

        bool is_current = false;
        if (node.kind == SidebarNode::Kind::ThisPC && cur_p.empty()) is_current = true;
        else if (!cur_p.empty() && node.kind == SidebarNode::Kind::RecycleBin && _wcsicmp(cur_p.data(), RECYCLE_BIN_PATH) == 0) is_current = true;
        else if (!cur_p.empty() && node.kind == SidebarNode::Kind::DiskAnalyzer && _wcsicmp(cur_p.data(), DISK_ANALYZER_PATH) == 0) is_current = true;
        else if (!node.path.empty() && !cur_p.empty() && _wcsicmp(node.path.c_str(), cur_p.data()) == 0) is_current = true;

        if (drop_zone_ == DropZone::Sidebar && drop_index_ == i) {
            glass_.draw_pill(hdc, row_r, cursor_pt_, glass_style_selected(), 0.95f, 0.0f);
        }

        int indent = S(8) + node.depth * S(14);
        if (node.expandable) {
            RECT cr{ row_r.left + indent, row_r.top, row_r.left + indent + S(16), row_r.bottom };
            draw_glyph(hdc, font_icon_sm_, node.expanded ? Icons::ChevronDown : Icons::ChevronRight, cr, theme_.text_secondary);
        }
        int icon_x = row_r.left + indent + S(18);
        int ico = S(16);
        int icon_y = row_r.top + ((row_r.bottom - row_r.top) - ico) / 2;
        if (node.icon_index >= 0) {
            icons_.draw_sys_icon(hdc, node.icon_index, icon_x, icon_y, ico, false);
        } else {
            RECT ir{ icon_x, row_r.top, icon_x + ico, row_r.bottom };
            wchar_t g = (node.kind == SidebarNode::Kind::ThisPC) ? Icons::ThisPC
                      : (node.kind == SidebarNode::Kind::DiskAnalyzer) ? Icons::Storage
                      : (node.kind == SidebarNode::Kind::Drive) ? Icons::Drive : Icons::Folder;
            COLORREF ic = (node.kind == SidebarNode::Kind::DiskAnalyzer) ? theme_.accent : theme_.text_primary;
            draw_glyph(hdc, font_icon_sm_, g, ir, ic);
        }

        RECT lr{ icon_x + ico + S(8), row_r.top, row_r.right - S(6), row_r.bottom };
        draw_text_clipped(hdc, is_current ? font_ui_bold_ : font_ui_, node.label, lr, theme_.text_primary, DT_LEFT | DT_VCENTER);

        if (keyboard_focus_visible_ && focus_zone_ == FocusZone::Sidebar && focus_btn_idx_ == i) {
            draw_focus_rect_ring(hdc, row_r, theme_.focus_ring, 2, S(16));
        }
    }

    if (has_sb) {
        RECT track{ rc_sidebar_.right - sb_w, rc_sidebar_.top, rc_sidebar_.right, rc_sidebar_.bottom };
        paint_scrollbar(hdc, track, content_h, view_h, sidebar_scroll_y_, hover_sidebar_scroll_);
    }

    RestoreDC(hdc, saved);
}

void ExplorerWindow::paint_file_pane(HDC hdc) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    fill_solid(hdc, rc_content_, theme_.list_bg);
    if (tabs_.empty()) return;

    const auto& tab = cur_tab();
    rc_empty_cta_ = {};
    rc_error_retry_ = {};
    rc_error_thispc_ = {};
    rc_search_stop_ = {};

    if (tab.settings_view) {
        paint_settings_page(hdc);
        return;
    }

    // Error state (Access Denied, Path Not Found, Drive Not Ready) with actionable recovery buttons.
    if (!tab.path.empty() && tab.snapshot.error_code != ERROR_SUCCESS) {
        int cx = (rc_content_.left + rc_content_.right) / 2;
        int cy = rc_content_.top + S(120);
        RECT ir{ cx - S(20), cy - S(42), cx + S(20), cy - S(6) };
        draw_glyph(hdc, font_icon_, Icons::Warning, ir, theme_.error_text);

        std::wstring title = L"Cannot open " + tab.path;
        RECT tr{ rc_content_.left + S(40), cy, rc_content_.right - S(40), cy + S(26) };
        draw_text_clipped(hdc, font_ui_bold_, title, tr, theme_.text_primary, DT_CENTER | DT_VCENTER);

        RECT mr{ rc_content_.left + S(40), cy + S(28), rc_content_.right - S(40), cy + S(52) };
        draw_text_clipped(hdc, font_ui_, tab.snapshot.error_message, mr, theme_.error_text, DT_CENTER | DT_VCENTER);

        rc_error_retry_  = { cx - S(115), cy + S(68), cx - S(10), cy + S(98) };
        rc_error_thispc_ = { cx + S(10),  cy + S(68), cx + S(125), cy + S(98) };
        glass_.draw_pill(hdc, rc_error_retry_, cursor_pt_, glass_style_tab(), 0.95f, 0.0f);
        glass_.draw_pill(hdc, rc_error_thispc_, cursor_pt_, glass_style_tab(), 0.95f, 0.0f);
        draw_text_clipped(hdc, font_ui_, L"Retry", rc_error_retry_, theme_.text_primary, DT_CENTER | DT_VCENTER);
        draw_text_clipped(hdc, font_ui_, L"Go to This PC", rc_error_thispc_, theme_.text_primary, DT_CENTER | DT_VCENTER);
        return;
    }

    if (is_disk_analyzer_view(tab)) {
        paint_disk_analyzer(hdc);
        return;
    }

    if (is_this_pc_view(tab)) {
        paint_this_pc(hdc, rc_content_);
        if (dragging_marquee_) paint_marquee(hdc, rc_content_);
        return;
    }

    // Active recursive search loading banner (non-blocking).
    RECT list_rc = rc_list_;
    if (tab.deep_searching) {
        int banner_h = S(30);
        RECT br{ rc_content_.left, rc_header_.bottom, rc_content_.right, rc_header_.bottom + banner_h };
        fill_solid(hdc, br, theme_.header_bg);
        std::wstring scope_lbl = tab.path.empty() ? L"This PC" : tab.path;
        std::wstring status = L"Searching \"" + tab.filter_text + L"\" in " + scope_lbl +
                              L" (" + std::to_wstring(tab.snapshot.entries.size()) + L" matches)...";
        RECT sr{ br.left + S(12), br.top, br.right - S(96), br.bottom };
        draw_text_clipped(hdc, font_ui_, status, sr, theme_.text_primary, DT_LEFT | DT_VCENTER);
        rc_search_stop_ = { br.right - S(84), br.top + S(3), br.right - S(12), br.bottom - S(3) };
        draw_round_box(hdc, rc_search_stop_, S(8), theme_.hover_bg, theme_.border_interactive, true);
        draw_text_clipped(hdc, font_ui_small_, L"Stop", rc_search_stop_, theme_.text_primary, DT_CENTER | DT_VCENTER);
        RECT bsep{ br.left, br.bottom - 1, br.right, br.bottom };
        fill_solid(hdc, bsep, theme_.border_subtle);
        list_rc.top = br.bottom;
    }

    // Empty state (folder empty vs filter returned zero matches).
    if (tab.snapshot.view_indices.empty() && !tab.deep_searching) {
        if (tab.view_mode == ViewMode::Details) {
            // Keep column header visible even when empty.
            fill_solid(hdc, rc_header_, theme_.header_bg);
            RECT hsep{ rc_header_.left, rc_header_.bottom - 1, rc_header_.right, rc_header_.bottom };
            fill_solid(hdc, hsep, theme_.border_subtle);
        }
        int cx = (list_rc.left + list_rc.right) / 2;
        int cy = list_rc.top + S(96);
        bool filtered = !tab.filter_text.empty();
        bool in_recycle = is_recycle_bin_view(tab);
        std::wstring msg = filtered
            ? (L"No items match \"" + tab.filter_text + L"\".")
            : (in_recycle ? L"Recycle Bin is empty." : L"This folder is empty.");
        RECT tr{ list_rc.left + S(24), cy, list_rc.right - S(24), cy + S(26) };
        draw_text_clipped(hdc, font_ui_, msg, tr, theme_.text_secondary, DT_CENTER | DT_VCENTER);

        if (filtered || !in_recycle) {
            rc_empty_cta_ = { cx - S(64), cy + S(36), cx + S(64), cy + S(66) };
            glass_.draw_pill(hdc, rc_empty_cta_, cursor_pt_, glass_style_tab(), 0.95f, 0.0f);
            draw_text_clipped(hdc, font_ui_, filtered ? L"Clear search" : L"New folder",
                              rc_empty_cta_, theme_.text_primary, DT_CENTER | DT_VCENTER);
        }
        return;
    }

    switch (tab.view_mode) {
        case ViewMode::Details:
            paint_details_view(hdc, list_rc);
            break;
        case ViewMode::List:
            paint_list_view(hdc, list_rc);
            break;
        case ViewMode::MediumIcons:
        case ViewMode::LargeIcons:
        case ViewMode::ExtraLargeIcons:
            paint_icon_view(hdc, list_rc);
            break;
    }

    // Active OLE drop into current folder background indicator.
    if (drop_zone_ == DropZone::ListBg) {
        HPEN pen = CreatePen(PS_SOLID, 2, theme_.accent);
        HGDIOBJ old_p = SelectObject(hdc, pen);
        HGDIOBJ old_b = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        RECT br{ list_rc.left + 2, list_rc.top + 2, list_rc.right - 2, list_rc.bottom - 2 };
        const int corner = myexplorer_effective_corner_radius(S(8));
        if (corner <= 0) Rectangle(hdc, br.left, br.top, br.right, br.bottom);
        else RoundRect(hdc, br.left, br.top, br.right, br.bottom, corner, corner);
        SelectObject(hdc, old_p);
        SelectObject(hdc, old_b);
        DeleteObject(pen);
    }

    // Marquee selection box.
    if (dragging_marquee_) {
        paint_marquee(hdc, list_rc);
    }
}

void ExplorerWindow::paint_marquee(HDC hdc, const RECT& clip_rc) {
    RECT mr = current_marquee_rect();
    if (mr.right <= mr.left && mr.bottom <= mr.top) return;
    if (mr.right - mr.left < 2) mr.right = mr.left + 2;
    if (mr.bottom - mr.top < 2) mr.bottom = mr.top + 2;

    int saved = SaveDC(hdc);
    IntersectClipRect(hdc, clip_rc.left, clip_rc.top, clip_rc.right, clip_rc.bottom);

    int w = mr.right - mr.left;
    int h = mr.bottom - mr.top;
    HDC mem = CreateCompatibleDC(hdc);
    HBITMAP bmp = CreateCompatibleBitmap(hdc, 1, 1);
    if (mem && bmp) {
        HGDIOBJ old_b = SelectObject(mem, bmp);
        SetPixelV(mem, 0, 0, theme_.accent);
        BLENDFUNCTION bf{ AC_SRC_OVER, 0, static_cast<BYTE>(theme_.dark ? 56 : 48), 0 };
        AlphaBlend(hdc, mr.left, mr.top, w, h, mem, 0, 0, 1, 1, bf);
        SelectObject(mem, old_b);
    }
    if (bmp) DeleteObject(bmp);
    if (mem) DeleteDC(mem);

    HPEN pen = CreatePen(PS_SOLID, 1, theme_.marquee_border);
    HGDIOBJ old_pen = SelectObject(hdc, pen);
    HGDIOBJ old_br = SelectObject(hdc, GetStockObject(NULL_BRUSH));
    Rectangle(hdc, mr.left, mr.top, mr.right, mr.bottom);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_br);
    DeleteObject(pen);

    RestoreDC(hdc, saved);
}

ExplorerWindow::ThisPcGrid ExplorerWindow::compute_this_pc_grid(const RECT& rc) const {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    ThisPcGrid g{};
    g.pad = S(14);
    g.gap = S(10);
    const int n_f = static_cast<int>(known_folders_.size());
    const int n_d = static_cast<int>(drives_.size());
    const int view_w = std::max<int>(S(260), rc.right - rc.left);
    g.avail_w = std::max<int>(S(220), view_w - g.pad * 2 - S(6));

    // CSS Grid repeat(auto-fill, minmax(162 DIP, 1fr)) with balanced divisor snapping (zero orphan holes!).
    int max_fc = std::max(1, (g.avail_w + g.gap) / (S(162) + g.gap));
    g.f_cols = std::min(std::max(1, n_f), max_fc);
    if (n_f > 1 && g.f_cols > 1 && (n_f % g.f_cols) != 0) {
        for (int c = g.f_cols - 1; c >= 2; --c) {
            if ((n_f % c) == 0 && (g.avail_w / c) <= S(360)) {
                g.f_cols = c;
                break;
            }
        }
    }
    g.f_card_w = (g.avail_w - g.gap * (g.f_cols - 1)) / g.f_cols;
    g.f_card_h = S(48);
    g.f_rows   = (n_f + g.f_cols - 1) / g.f_cols;

    int max_dc = std::max(1, (g.avail_w + g.gap) / (S(230) + g.gap));
    g.d_cols   = std::min(std::max(1, n_d), max_dc);
    g.d_card_w = (g.avail_w - g.gap * (g.d_cols - 1)) / g.d_cols;
    g.d_card_h = S(78);
    g.d_rows   = (n_d + g.d_cols - 1) / g.d_cols;

    g.f_y0 = g.pad + S(26);
    g.d_y0 = g.f_y0 + g.f_rows * (g.f_card_h + g.gap) + S(10) + S(26);
    g.summary_y0 = g.d_y0 + g.d_rows * (g.d_card_h + g.gap) + S(10);
    g.summary_h  = S(52);
    g.content_h  = g.summary_y0 + g.summary_h + g.pad;
    return g;
}

void ExplorerWindow::paint_this_pc(HDC hdc, const RECT& rc) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    int saved = SaveDC(hdc);
    IntersectClipRect(hdc, rc.left, rc.top, rc.right, rc.bottom);

    const auto& tab = cur_tab();
    const ThisPcGrid g = compute_this_pc_grid(rc);
    const int slide_y = static_cast<int>(std::lround(nav_slide_spring_.value));
    const int base_y = rc.top - tab.scroll_y + slide_y;

    // Folders section header
    RECT fh{ rc.left + g.pad, base_y + g.pad, rc.left + g.pad + g.avail_w, base_y + g.pad + S(22) };
    draw_text_clipped(hdc, font_ui_bold_, L"Folders (" + std::to_wstring(known_folders_.size()) + L")",
                      fh, theme_.text_primary, DT_LEFT | DT_VCENTER);

    // Gliding Liquid Glass hover lens behind the active hovered card.
    if (!dragging_marquee_ && list_hover_glass_.alpha.value > 0.02f) {
        RECT hr = list_hover_glass_.current_rect();
        hr.top += slide_y;
        hr.bottom += slide_y;
        glass_.draw_pill(hdc, hr, cursor_pt_, glass_style_hover(),
                         list_hover_glass_.alpha.value, list_hover_glass_.speed_norm());
    }

    for (int i = 0; i < static_cast<int>(known_folders_.size()); ++i) {
        int col = i % g.f_cols;
        int row = i / g.f_cols;
        int x0 = rc.left + g.pad + col * (g.f_card_w + g.gap);
        int x1 = (col + 1 == g.f_cols) ? (rc.left + g.pad + g.avail_w) : (x0 + g.f_card_w);
        int y0 = base_y + g.f_y0 + row * (g.f_card_h + g.gap);
        RECT cr{ x0, y0, x1, y0 + g.f_card_h };

        bool sel = (i < static_cast<int>(tab.selected.size()) && tab.selected[i]) ||
                   (drop_zone_ == DropZone::ListItem && drop_index_ == i);
        if (sel) {
            glass_.draw_pill(hdc, cr, cursor_pt_, glass_style_selected(), window_active_ ? 1.0f : 0.65f, 0.0f);
        } else if (i != hover_list_) {
            glass_.draw_pill(hdc, cr, cursor_pt_, glass_style_tab(), theme_.dark ? 0.48f : 0.72f, 0.0f);
        }

        icons_.draw_sys_icon(hdc, known_folders_[i].icon_index, cr.left + S(12), cr.top + (g.f_card_h - S(28)) / 2, S(28), false);
        RECT lr{ cr.left + S(48), cr.top + S(7), cr.right - S(10), cr.top + S(27) };
        draw_text_clipped(hdc, font_ui_bold_, known_folders_[i].name, lr,
                          sel ? theme_.text_on_selected : theme_.text_primary, DT_LEFT | DT_VCENTER);
        RECT pr{ cr.left + S(48), cr.top + S(27), cr.right - S(10), cr.bottom - S(6) };
        draw_text_clipped(hdc, font_ui_small_, known_folders_[i].path, pr,
                          sel ? theme_.text_on_selected : theme_.text_secondary, DT_LEFT | DT_VCENTER);

        if (keyboard_focus_visible_ && focus_zone_ == FocusZone::FileList && tab.focus_index == i) {
            draw_focus_rect_ring(hdc, cr, theme_.focus_ring, 2, S(14));
        }
    }

    // Devices and drives section header
    RECT dh{ rc.left + g.pad, base_y + g.d_y0 - S(28), rc.left + g.pad + g.avail_w, base_y + g.d_y0 - S(6) };
    draw_text_clipped(hdc, font_ui_bold_, L"Devices and drives (" + std::to_wstring(drives_.size()) + L")",
                      dh, theme_.text_primary, DT_LEFT | DT_VCENTER);

    int base_idx = static_cast<int>(known_folders_.size());
    uint64_t sum_total = 0, sum_used = 0;

    for (int i = 0; i < static_cast<int>(drives_.size()); ++i) {
        int vis_i = base_idx + i;
        int col = i % g.d_cols;
        int row = i / g.d_cols;
        int x0 = rc.left + g.pad + col * (g.d_card_w + g.gap);
        int x1 = (col + 1 == g.d_cols) ? (rc.left + g.pad + g.avail_w) : (x0 + g.d_card_w);
        int y0 = base_y + g.d_y0 + row * (g.d_card_h + g.gap);
        RECT cr{ x0, y0, x1, y0 + g.d_card_h };

        const auto& d = drives_[i];
        bool sel = (vis_i < static_cast<int>(tab.selected.size()) && tab.selected[vis_i]) ||
                   (drop_zone_ == DropZone::ListItem && drop_index_ == vis_i);
        if (sel) {
            glass_.draw_pill(hdc, cr, cursor_pt_, glass_style_selected(), window_active_ ? 1.0f : 0.65f, 0.0f);
        } else if (vis_i != hover_list_) {
            glass_.draw_pill(hdc, cr, cursor_pt_, glass_style_tab(), theme_.dark ? 0.52f : 0.76f, 0.0f);
        }

        icons_.draw_sys_icon(hdc, d.icon_index, cr.left + S(14), cr.top + (g.d_card_h - S(48)) / 2, S(48), false);

        if (d.ready && d.total_bytes > 0) {
            uint64_t used = (d.total_bytes >= d.free_bytes) ? (d.total_bytes - d.free_bytes) : 0;
            sum_total += d.total_bytes;
            sum_used  += used;
            double ratio = static_cast<double>(used) / static_cast<double>(d.total_bytes);

            RECT nr{ cr.left + S(72), cr.top + S(12), cr.right - S(72), cr.top + S(32) };
            draw_text_clipped(hdc, font_ui_bold_, d.display_name, nr,
                              sel ? theme_.text_on_selected : theme_.text_primary, DT_LEFT | DT_VCENTER);

            wchar_t pct_s[24];
            swprintf_s(pct_s, L"%.0f%% used", ratio * 100.0);
            RECT pct_r{ cr.right - S(72), cr.top + S(12), cr.right - S(14), cr.top + S(32) };
            draw_text_clipped(hdc, font_ui_small_, pct_s, pct_r,
                              sel ? theme_.text_on_selected : (ratio >= 0.90 ? theme_.drive_fill_high : theme_.text_secondary),
                              DT_RIGHT | DT_VCENTER);

            RECT bar{ cr.left + S(72), cr.top + S(39), cr.right - S(14), cr.top + S(49) };
            draw_round_box(hdc, bar, S(5), theme_.drive_track, theme_.border_subtle, false);
            int fill_w = std::max(S(6), static_cast<int>(std::round(ratio * (bar.right - bar.left))));
            RECT fill{ bar.left, bar.top, std::min(bar.right, bar.left + fill_w), bar.bottom };
            draw_round_box(hdc, fill, S(5), (ratio >= 0.90) ? theme_.drive_fill_high : theme_.drive_fill, theme_.border_subtle, false);

            std::wstring cap = format_file_size(d.free_bytes) + L" free of " + format_file_size(d.total_bytes);
            RECT sr{ cr.left + S(72), cr.top + S(54), cr.right - S(14), cr.bottom - S(8) };
            draw_text_clipped(hdc, font_ui_small_, cap, sr,
                              sel ? theme_.text_on_selected : theme_.text_secondary, DT_LEFT | DT_VCENTER);
        } else {
            RECT nr{ cr.left + S(72), cr.top + S(12), cr.right - S(14), cr.top + S(32) };
            draw_text_clipped(hdc, font_ui_bold_, d.display_name, nr,
                              sel ? theme_.text_on_selected : theme_.text_primary, DT_LEFT | DT_VCENTER);
            RECT sr{ cr.left + S(72), cr.top + S(38), cr.right - S(14), cr.bottom - S(10) };
            draw_text_clipped(hdc, font_ui_small_, L"Not ready", sr,
                              sel ? theme_.text_on_selected : theme_.text_secondary, DT_LEFT | DT_VCENTER);
        }

        if (keyboard_focus_visible_ && focus_zone_ == FocusZone::FileList && tab.focus_index == vis_i) {
            draw_focus_rect_ring(hdc, cr, theme_.focus_ring, 2, S(14));
        }
    }

    // Dynamic full-width Storage Overview & Quick Disk Analyzer card utilizing lower canvas cleanly.
    thispc_action_btns_.clear();
    RECT scard{ rc.left + g.pad, base_y + g.summary_y0, rc.left + g.pad + g.avail_w, base_y + g.summary_y0 + g.summary_h };
    glass_.draw_pill(hdc, scard, cursor_pt_, glass_style_tab(), theme_.dark ? 0.44f : 0.68f, 0.0f);

    RECT sir{ scard.left + S(12), scard.top, scard.left + S(42), scard.bottom };
    draw_glyph(hdc, font_icon_, Icons::Storage, sir, theme_.accent);

    int bx = scard.right - S(12);
    int by = scard.top + (g.summary_h - S(28)) / 2;
    for (int i = static_cast<int>(drives_.size()) - 1; i >= 0 && thispc_action_btns_.size() < 4; --i) {
        if (!drives_[i].ready) continue;
        std::wstring lbl = L"Analyze " + drives_[i].root.substr(0, 2);
        SIZE sz{};
        HGDIOBJ of = SelectObject(hdc, font_ui_small_);
        GetTextExtentPoint32W(hdc, lbl.c_str(), static_cast<int>(lbl.size()), &sz);
        SelectObject(hdc, of);
        int bw = S(30) + sz.cx;
        if (bx - bw < scard.left + S(210)) break;
        RECT br{ bx - bw, by, bx, by + S(28) };
        int idx = static_cast<int>(thispc_action_btns_.size());
        thispc_action_btns_.push_back({ idx, br, lbl, drives_[i].root, false, Icons::Storage });
        bool hov = (hover_thispc_btn_ == idx);
        glass_.draw_pill(hdc, br, cursor_pt_, hov ? glass_style_selected() : glass_style_hover(), hov ? 0.96f : 0.78f, 0.0f);
        draw_glyph(hdc, font_icon_sm_, Icons::Storage, { br.left + S(6), br.top, br.left + S(22), br.bottom }, hov ? theme_.text_on_selected : theme_.accent);
        draw_text_clipped(hdc, font_ui_small_, lbl, { br.left + S(24), br.top, br.right - S(6), br.bottom },
                          hov ? theme_.text_on_selected : theme_.text_primary, DT_LEFT | DT_VCENTER);
        bx -= bw + S(6);
    }

    RECT st_t{ scard.left + S(48), scard.top + S(8), bx - S(10), scard.top + S(28) };
    draw_text_clipped(hdc, font_ui_bold_, L"Storage & Disk Analyzer", st_t, theme_.text_primary, DT_LEFT | DT_VCENTER);
    std::wstring sub = format_file_size(sum_used) + L" used of " + format_file_size(sum_total);
    if (mft_.is_ready()) sub += L"  |  " + std::to_wstring(mft_.total_indexed()) + L" files indexed";
    RECT st_s{ scard.left + S(48), scard.top + S(28), bx - S(10), scard.bottom - S(8) };
    draw_text_clipped(hdc, font_ui_small_, sub, st_s, theme_.text_secondary, DT_LEFT | DT_VCENTER);

    int view_h = rc.bottom - rc.top;
    if (g.content_h > view_h) {
        RECT track{ rc.right - S(12), rc.top, rc.right, rc.bottom };
        paint_scrollbar(hdc, track, g.content_h, view_h, tab.scroll_y, hover_scrollbar_);
    }

    RestoreDC(hdc, saved);
}

void ExplorerWindow::paint_details_view(HDC hdc, const RECT& list_rc) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    const auto& tab = cur_tab();
    const auto& snap = tab.snapshot;

    RECT outer_clip{};
    GetClipBox(hdc, &outer_clip);

    const bool is_search = snap.is_search_result;
    const bool is_recycle = snap.is_recycle_bin;
    int col_x[4];
    int col_px[4];
    {
        int x = rc_header_.left + S(8);
        for (int c = 0; c < 4; ++c) {
            col_x[c] = x;
            col_px[c] = S(col_w_[c]);
            x += col_px[c];
        }
    }

    // Column header (skip entirely when dirty rect only touches list rows).
    if (rects_intersect(outer_clip, rc_header_)) {
        fill_solid(hdc, rc_header_, theme_.header_bg);
        const wchar_t* col_names[4] = {
            L"Name",
            is_recycle ? L"Original Location" : (is_search ? L"Folder" : L"Date modified"),
            is_recycle ? L"Date deleted" : L"Type",
            L"Size"
        };
        for (int c = 0; c < 4; ++c) {
            RECT hr{ col_x[c], rc_header_.top, std::min<int>(rc_header_.right - S(12), col_x[c] + col_px[c]), rc_header_.bottom };
            if (c == hover_col_) fill_solid(hdc, hr, theme_.hover_bg);

            RECT tr = hr;
            tr.left += S(6);
            tr.right -= S(18);
            draw_text_clipped(hdc, font_ui_small_, col_names[c], tr, theme_.text_secondary,
                              (c == 3 ? DT_RIGHT : DT_LEFT) | DT_VCENTER);

            if (static_cast<int>(tab.sort_col) == c) {
                RECT sr{ hr.right - S(18), hr.top, hr.right - S(4), hr.bottom };
                draw_glyph(hdc, font_icon_sm_, tab.sort_asc ? Icons::ChevronUp : Icons::ChevronDown, sr, theme_.text_primary);
            }

            // Column divider
            RECT div{ hr.right - 1, hr.top + S(6), hr.right, hr.bottom - S(6) };
            fill_solid(hdc, div, theme_.border_subtle);
        }
        RECT hsep{ rc_header_.left, rc_header_.bottom - 1, rc_header_.right, rc_header_.bottom };
        fill_solid(hdc, hsep, theme_.border_subtle);
    }

    if (!rects_intersect(outer_clip, list_rc)) return;

    // Virtualized + dirty-rect culled rows (paints only rows overlapping clip_rc, 0 heap allocs).
    int saved = SaveDC(hdc);
    IntersectClipRect(hdc, list_rc.left, list_rc.top, list_rc.right, list_rc.bottom);
    RECT clip_rc{};
    GetClipBox(hdc, &clip_rc);

    const int row_h = S(28);
    const int sb_w = S(12);
    const int count = static_cast<int>(snap.view_indices.size());
    const int content_h = count * row_h + S(8);
    const int view_h = list_rc.bottom - list_rc.top;
    const bool has_sb = content_h > view_h;
    const int row_right = list_rc.right - (has_sb ? sb_w + S(4) : S(8));

    int first_vis = std::max(0, tab.scroll_y / row_h);
    int last_vis  = std::min(count, (tab.scroll_y + view_h) / row_h + 2);
    const int ico = S(16);
    const int slide_y = static_cast<int>(std::lround(nav_slide_spring_.value));

    if (!dragging_marquee_ && list_hover_glass_.alpha.value > 0.02f) {
        RECT hr = list_hover_glass_.current_rect();
        hr.top += slide_y;
        hr.bottom += slide_y;
        hr.right = std::min<LONG>(hr.right, row_right);
        if (rects_intersect(hr, clip_rc)) {
            glass_.draw_pill(hdc, hr, cursor_pt_, glass_style_hover(),
                             list_hover_glass_.alpha.value, list_hover_glass_.speed_norm());
        }
    }

    wchar_t time_buf[32];
    wchar_t size_buf[48];
    for (int vi = first_vis; vi < last_vis; ++vi) {
        int y = list_rc.top + vi * row_h - tab.scroll_y + slide_y;
        RECT rr{ list_rc.left + S(6), y + 1, row_right, y + row_h - 1 };
        if (rr.bottom <= clip_rc.top || rr.top >= clip_rc.bottom || !RectVisible(hdc, &rr)) continue;

        const FileEntry& e = snap.entries[snap.view_indices[vi]];
        bool sel = (vi < static_cast<int>(tab.selected.size()) && tab.selected[vi]) ||
                   (drop_zone_ == DropZone::ListItem && drop_index_ == vi);
        bool cut = (e.flags & ENTRY_FLAG_CUT_DIMMED) != 0;

        if (sel) {
            glass_.draw_pill(hdc, rr, cursor_pt_, glass_style_selected(), window_active_ ? 1.0f : 0.62f, 0.0f);
        }

        int iy = rr.top + ((rr.bottom - rr.top) - ico) / 2;
        icons_.draw_sys_icon(hdc, e.icon_index, col_x[0] + S(6), iy, ico, cut);

        COLORREF fg_main = sel ? theme_.text_on_selected : (cut ? theme_.text_disabled : theme_.text_primary);
        COLORREF fg_sub  = sel ? theme_.text_on_selected : theme_.text_secondary;

        std::wstring_view disp = strip_extension_for_display(snap.name_of(e), e.attributes, show_extensions_);
        RECT r0{ col_x[0] + S(28), rr.top, std::min(row_right, col_x[0] + col_px[0] - S(6)), rr.bottom };
        draw_text_clipped(hdc, font_ui_, disp, r0, fg_main, DT_LEFT | DT_VCENTER);

        if (col_x[1] < row_right) {
            RECT r1{ col_x[1] + S(6), rr.top, std::min(row_right, col_x[1] + col_px[1] - S(6)), rr.bottom };
            if ((is_search || is_recycle) && e.dir_offset != DIR_OFFSET_LOCAL) {
                std::wstring_view folder_sv(snap.arena.data() + e.dir_offset, e.dir_len);
                draw_text_clipped(hdc, font_ui_small_, folder_sv, r1, fg_sub, DT_LEFT | DT_VCENTER);
            } else {
                draw_text_fast(hdc, font_ui_small_, format_file_time_buf(e.last_write, time_buf), r1, fg_sub, false);
            }
        }
        if (col_x[2] < row_right) {
            RECT r2{ col_x[2] + S(6), rr.top, std::min(row_right, col_x[2] + col_px[2] - S(6)), rr.bottom };
            if (is_recycle) {
                draw_text_fast(hdc, font_ui_small_, format_file_time_buf(e.last_write, time_buf), r2, fg_sub, false);
            } else {
                draw_text_clipped(hdc, font_ui_small_, icons_.type_name(e.type_id), r2, fg_sub, DT_LEFT | DT_VCENTER);
            }
        }
        if (col_x[3] < row_right && !(e.attributes & FILE_ATTRIBUTE_DIRECTORY) && (!is_search || e.size > 0)) {
            RECT r3{ col_x[3] + S(6), rr.top, std::min(row_right, col_x[3] + col_px[3] - S(8)), rr.bottom };
            draw_text_fast(hdc, font_ui_small_, format_file_size_buf(e.size, size_buf), r3, fg_sub, true);
        }

        if (keyboard_focus_visible_ && focus_zone_ == FocusZone::FileList && tab.focus_index == vi) {
            draw_focus_rect_ring(hdc, rr, theme_.focus_ring, 2, S(16));
        }
    }

    if (has_sb) {
        RECT track{ list_rc.right - sb_w, list_rc.top, list_rc.right, list_rc.bottom };
        if (rects_intersect(track, clip_rc)) {
            paint_scrollbar(hdc, track, content_h, view_h, tab.scroll_y, hover_scrollbar_);
        }
    }

    RestoreDC(hdc, saved);
}

void ExplorerWindow::paint_list_view(HDC hdc, const RECT& list_rc) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    const auto& tab = cur_tab();
    const auto& snap = tab.snapshot;

    int saved = SaveDC(hdc);
    IntersectClipRect(hdc, list_rc.left, list_rc.top, list_rc.right, list_rc.bottom);

    const int pad = S(8);
    const int min_cw = S(210);
    const int cell_h = S(26);
    const int sb_w = S(12);
    const int avail_w = std::max<int>(min_cw, (list_rc.right - list_rc.left) - pad * 2 - sb_w);
    const int cols = std::max(1, avail_w / min_cw);
    const int cell_w = avail_w / cols;
    const int count = static_cast<int>(snap.view_indices.size());
    const int total_rows = (count + cols - 1) / cols;
    const int content_h = total_rows * cell_h + pad * 2;
    const int view_h = list_rc.bottom - list_rc.top;

    int first_row = std::max(0, (tab.scroll_y - pad) / cell_h);
    int last_row  = std::min(total_rows, (tab.scroll_y + view_h) / cell_h + 2);
    const int ico = S(16);
    const int slide_y = static_cast<int>(std::lround(nav_slide_spring_.value));

    if (!dragging_marquee_ && list_hover_glass_.alpha.value > 0.02f) {
        RECT hr = list_hover_glass_.current_rect();
        hr.top += slide_y;
        hr.bottom += slide_y;
        glass_.draw_pill(hdc, hr, cursor_pt_, glass_style_hover(),
                         list_hover_glass_.alpha.value, list_hover_glass_.speed_norm());
    }

    for (int r = first_row; r < last_row; ++r) {
        for (int c = 0; c < cols; ++c) {
            int vi = r * cols + c;
            if (vi >= count) break;
            RECT cr{
                list_rc.left + pad + c * cell_w,
                list_rc.top + pad + r * cell_h - tab.scroll_y + slide_y,
                list_rc.left + pad + (c + 1) * cell_w - S(6),
                list_rc.top + pad + (r + 1) * cell_h - tab.scroll_y + slide_y - S(2)
            };
            const FileEntry& e = snap.entries[snap.view_indices[vi]];
            bool sel = (vi < static_cast<int>(tab.selected.size()) && tab.selected[vi]) ||
                   (drop_zone_ == DropZone::ListItem && drop_index_ == vi);
            bool cut = (e.flags & ENTRY_FLAG_CUT_DIMMED) != 0;

            if (sel) glass_.draw_pill(hdc, cr, cursor_pt_, glass_style_selected(), window_active_ ? 1.0f : 0.62f, 0.0f);

            int iy = cr.top + ((cr.bottom - cr.top) - ico) / 2;
            icons_.draw_sys_icon(hdc, e.icon_index, cr.left + S(6), iy, ico, cut);
            RECT lr{ cr.left + S(28), cr.top, cr.right - S(6), cr.bottom };
            std::wstring_view disp = strip_extension_for_display(snap.name_of(e), e.attributes, show_extensions_);
            draw_text_clipped(hdc, font_ui_, disp, lr, sel ? theme_.text_on_selected : theme_.text_primary, DT_LEFT | DT_VCENTER);

            if (keyboard_focus_visible_ && focus_zone_ == FocusZone::FileList && tab.focus_index == vi) {
                draw_focus_rect_ring(hdc, cr, theme_.focus_ring, 2, S(16));
            }
        }
    }

    if (content_h > view_h) {
        RECT track{ list_rc.right - sb_w, list_rc.top, list_rc.right, list_rc.bottom };
        paint_scrollbar(hdc, track, content_h, view_h, tab.scroll_y, hover_scrollbar_);
    }

    RestoreDC(hdc, saved);
}

void ExplorerWindow::paint_icon_view(HDC hdc, const RECT& list_rc) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    const auto& tab = cur_tab();
    const auto& snap = tab.snapshot;

    int saved = SaveDC(hdc);
    IntersectClipRect(hdc, list_rc.left, list_rc.top, list_rc.right, list_rc.bottom);

    RECT clip_rc{};
    GetClipBox(hdc, &clip_rc);

    const IconGridMetrics g = compute_icon_grid(tab, list_rc);
    const int count = static_cast<int>(snap.view_indices.size());
    const int total_rows = (count + g.cols - 1) / g.cols;
    const int content_h = total_rows * (g.cell_h + g.gap) + g.pad * 2;
    const int view_h = list_rc.bottom - list_rc.top;

    int first_row = std::max(0, (tab.scroll_y - g.pad) / (g.cell_h + g.gap));
    int last_row  = std::min(total_rows, (tab.scroll_y + view_h) / (g.cell_h + g.gap) + 2);
    uint64_t gen = nav_generation_.load(std::memory_order_relaxed);
    const int slide_y = static_cast<int>(std::lround(nav_slide_spring_.value));

    if (!dragging_marquee_ && list_hover_glass_.alpha.value > 0.02f) {
        RECT hr = list_hover_glass_.current_rect();
        hr.top += slide_y;
        hr.bottom += slide_y;
        if (rects_intersect(hr, clip_rc)) {
            glass_.draw_pill(hdc, hr, cursor_pt_, glass_style_hover(),
                             list_hover_glass_.alpha.value, list_hover_glass_.speed_norm());
        }
    }

    if (!thumb_blit_dc_) thumb_blit_dc_ = CreateCompatibleDC(hdc);
    HGDIOBJ old_font = SelectObject(hdc, font_ui_small_);
    SetBkMode(hdc, TRANSPARENT);
    HPEN border_pen = CreatePen(PS_SOLID, 1, theme_.border_subtle);
    HGDIOBJ null_br = GetStockObject(NULL_BRUSH);

    for (int r = first_row; r < last_row; ++r) {
        int row_y = list_rc.top + g.pad + r * (g.cell_h + g.gap) - tab.scroll_y + slide_y;
        if (row_y + g.cell_h < clip_rc.top || row_y > clip_rc.bottom) continue;

        for (int c = 0; c < g.cols; ++c) {
            int vi = r * g.cols + c;
            if (vi >= count) break;
            int x = list_rc.left + g.pad + c * (g.cell_w + g.gap);
            RECT cr{ x, row_y, x + g.cell_w, row_y + g.cell_h };
            if (!rects_intersect(cr, clip_rc)) continue;

            const FileEntry& e = snap.entries[snap.view_indices[vi]];
            bool sel = (vi < static_cast<int>(tab.selected.size()) && tab.selected[vi]) ||
                       (drop_zone_ == DropZone::ListItem && drop_index_ == vi);
            bool cut = (e.flags & ENTRY_FLAG_CUT_DIMMED) != 0;

            if (sel) {
                glass_.draw_pill(hdc, cr, cursor_pt_, glass_style_selected(), window_active_ ? 1.0f : 0.62f, 0.0f);
            }

            int ix = cr.left + (g.cell_w - g.ico_px) / 2;
            int iy = cr.top + S(8);

            ShellIconCache::CachedThumb ct{};
            if (!(e.attributes & FILE_ATTRIBUTE_DIRECTORY) && g.ico_px >= S(40)) {
                std::wstring full = snap.full_path_of(e);
                bool exact = false;
                ct = icons_.get_cached_thumbnail(full, g.ico_px, &exact);
                if (!exact) icons_.request_thumbnail(gen, full, g.ico_px);
            }

            if (ct.bmp && ct.w > 0 && ct.h > 0 && thumb_blit_dc_) {
                double sc = std::min(static_cast<double>(g.ico_px) / ct.w,
                                     static_cast<double>(g.ico_px) / ct.h);
                int dw = std::max(1, static_cast<int>(std::lround(ct.w * sc)));
                int dh = std::max(1, static_cast<int>(std::lround(ct.h * sc)));
                int dx = ix + (g.ico_px - dw) / 2;
                int dy = iy + (g.ico_px - dh) / 2;

                HGDIOBJ old_b = SelectObject(thumb_blit_dc_, ct.bmp);
                if (ct.w == dw && ct.h == dh) {
                    BitBlt(hdc, dx, dy, dw, dh, thumb_blit_dc_, 0, 0, SRCCOPY);
                } else {
                    SetStretchBltMode(hdc, COLORONCOLOR);
                    StretchBlt(hdc, dx, dy, dw, dh, thumb_blit_dc_, 0, 0, ct.w, ct.h, SRCCOPY);
                }
                SelectObject(thumb_blit_dc_, old_b);

                // Subtle 1px frame keeps dark screenshots cleanly bounded against dark theme canvas.
                HGDIOBJ old_p = SelectObject(hdc, border_pen);
                HGDIOBJ old_br = SelectObject(hdc, null_br);
                Rectangle(hdc, dx, dy, dx + dw, dy + dh);
                SelectObject(hdc, old_br);
                SelectObject(hdc, old_p);
            } else {
                icons_.draw_sys_icon(hdc, e.icon_index, ix, iy, g.ico_px, cut);
            }

            RECT lr{ cr.left + S(4), iy + g.ico_px + S(6), cr.right - S(4), cr.bottom - S(4) };
            std::wstring_view disp = strip_extension_for_display(snap.name_of(e), e.attributes, show_extensions_);
            SetTextColor(hdc, sel ? theme_.text_on_selected : theme_.text_primary);
            DrawTextW(hdc, disp.data(), static_cast<int>(disp.size()), &lr,
                      DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX);

            if (keyboard_focus_visible_ && focus_zone_ == FocusZone::FileList && tab.focus_index == vi) {
                draw_focus_rect_ring(hdc, cr, theme_.focus_ring, 2, S(16));
            }
        }
    }

    DeleteObject(border_pen);
    SelectObject(hdc, old_font);

    if (content_h > view_h) {
        RECT track{ list_rc.right - g.sb_w, list_rc.top, list_rc.right, list_rc.bottom };
        if (rects_intersect(track, clip_rc)) {
            paint_scrollbar(hdc, track, content_h, view_h, tab.scroll_y, hover_scrollbar_);
        }
    }

    RestoreDC(hdc, saved);
}

void ExplorerWindow::paint_detail_pane(HDC hdc) {
    if (rc_detailpane_.right <= rc_detailpane_.left) return;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };

    fill_solid(hdc, rc_detailpane_, theme_.detailpane_bg);
    RECT border{ rc_detailpane_.left, rc_detailpane_.top, rc_detailpane_.left + 1, rc_detailpane_.bottom };
    fill_solid(hdc, border, theme_.border_subtle);

    int saved = SaveDC(hdc);
    IntersectClipRect(hdc, rc_detailpane_.left + 1, rc_detailpane_.top, rc_detailpane_.right, rc_detailpane_.bottom);

    const int pad = S(16);
    int y = rc_detailpane_.top + pad;
    const int x = rc_detailpane_.left + pad;
    const int r = rc_detailpane_.right - pad;

    if (tabs_.empty() || is_this_pc_view(cur_tab())) {
        RECT tr{ x, y, r, y + S(24) };
        draw_text_clipped(hdc, font_ui_bold_, L"This PC", tr, theme_.text_primary, DT_LEFT | DT_VCENTER);
        RECT sr{ x, y + S(28), r, y + S(52) };
        draw_text_clipped(hdc, font_ui_small_, std::to_wstring(drives_.size()) + L" drives available", sr, theme_.text_secondary, DT_LEFT | DT_VCENTER);
        RestoreDC(hdc, saved);
        return;
    }

    const auto& tab = cur_tab();
    const auto& snap = tab.snapshot;
    size_t sel_n = selected_count();

    if (sel_n == 0) {
        RECT tr{ x, y, r, y + S(24) };
        draw_text_clipped(hdc, font_ui_bold_, tab.title, tr, theme_.text_primary, DT_LEFT | DT_VCENTER);
        RECT sr{ x, y + S(28), r, y + S(50) };
        draw_text_clipped(hdc, font_ui_small_, std::to_wstring(snap.view_indices.size()) + L" items in folder", sr, theme_.text_secondary, DT_LEFT | DT_VCENTER);
        RECT hr{ x, y + S(60), r, y + S(84) };
        draw_text_clipped(hdc, font_ui_small_, L"Select a file to view details or preview.", hr, theme_.text_secondary, DT_LEFT | DT_VCENTER);
        RestoreDC(hdc, saved);
        return;
    }

    if (sel_n > 1) {
        RECT tr{ x, y, r, y + S(24) };
        draw_text_clipped(hdc, font_ui_bold_, std::to_wstring(sel_n) + L" items selected", tr, theme_.text_primary, DT_LEFT | DT_VCENTER);
        RECT sr{ x, y + S(28), r, y + S(50) };
        draw_text_clipped(hdc, font_ui_small_, L"Total size: " + format_bytes_exact(selected_total_bytes()), sr, theme_.text_secondary, DT_LEFT | DT_VCENTER);
        RestoreDC(hdc, saved);
        return;
    }

    // Single selected item.
    int sel_vi = -1;
    for (int i = 0; i < static_cast<int>(tab.selected.size()); ++i) {
        if (tab.selected[i]) { sel_vi = i; break; }
    }
    if (sel_vi < 0 || sel_vi >= static_cast<int>(snap.view_indices.size())) {
        RestoreDC(hdc, saved);
        return;
    }
    const FileEntry& e = snap.entries[snap.view_indices[sel_vi]];
    std::wstring full = snap.full_path_of(e);

    int ico_sz = S(48);
    bool exact_thumb = false;
    ShellIconCache::CachedThumb ct{};
    if (!(e.attributes & FILE_ATTRIBUTE_DIRECTORY)) {
        ct = icons_.get_cached_thumbnail(full, S(144), &exact_thumb);
        if (!exact_thumb) {
            icons_.request_thumbnail(nav_generation_.load(std::memory_order_relaxed), full, S(144));
        }
    }
    if (ct.bmp && ct.w > 0 && ct.h > 0) {
        if (!thumb_blit_dc_) thumb_blit_dc_ = CreateCompatibleDC(hdc);
        int max_w = r - x;
        int max_h = S(104);
        double sc = std::min(static_cast<double>(max_w) / ct.w, static_cast<double>(max_h) / ct.h);
        int dw = std::max(1, static_cast<int>(std::lround(ct.w * sc)));
        int dh = std::max(1, static_cast<int>(std::lround(ct.h * sc)));
        HGDIOBJ old_b = SelectObject(thumb_blit_dc_, ct.bmp);
        if (ct.w == dw && ct.h == dh) {
            BitBlt(hdc, x + (max_w - dw) / 2, y, dw, dh, thumb_blit_dc_, 0, 0, SRCCOPY);
        } else {
            SetStretchBltMode(hdc, HALFTONE);
            StretchBlt(hdc, x + (max_w - dw) / 2, y, dw, dh, thumb_blit_dc_, 0, 0, ct.w, ct.h, SRCCOPY);
        }
        SelectObject(thumb_blit_dc_, old_b);
        y += dh + S(10);
    } else {
        icons_.draw_sys_icon(hdc, e.icon_index, x + ((r - x) - ico_sz) / 2, y, ico_sz, false);
        y += ico_sz + S(10);
    }

    RECT nr{ x, y, r, y + S(22) };
    draw_text_clipped(hdc, font_ui_bold_, snap.name_of(e), nr, theme_.text_primary, DT_LEFT | DT_VCENTER);
    y += S(24);

    auto draw_kv = [&](const wchar_t* k, const std::wstring& v) {
        RECT kr{ x, y, r, y + S(15) };
        draw_text_clipped(hdc, font_ui_small_, k, kr, theme_.text_secondary, DT_LEFT | DT_VCENTER);
        y += S(15);
        RECT vr{ x, y, r, y + S(18) };
        draw_text_clipped(hdc, font_ui_, v, vr, theme_.text_primary, DT_LEFT | DT_VCENTER);
        y += S(21);
    };

    draw_kv(L"Type", std::wstring(icons_.type_name(e.type_id)));
    if (!(e.attributes & FILE_ATTRIBUTE_DIRECTORY)) {
        draw_kv(L"Size", format_bytes_exact(e.size));
    }
    draw_kv(L"Date modified", format_file_time(e.last_write));
    draw_kv(L"Date created", format_file_time(e.creation_time));
    draw_kv(L"Attributes", format_attributes_text(e.attributes));

    if (preview_path_ == full && !preview_text_.empty() && y + S(60) < rc_detailpane_.bottom) {
        y += S(4);
        RECT sep{ x, y, r, y + 1 };
        fill_solid(hdc, sep, theme_.border_subtle);
        y += S(8);
        RECT hdr{ x, y, r, y + S(18) };
        draw_text_clipped(hdc, font_ui_small_, L"Text preview", hdr, theme_.text_secondary, DT_LEFT | DT_VCENTER);
        y += S(22);

        RECT pr{ x, y, r, rc_detailpane_.bottom - S(12) };
        draw_round_box(hdc, pr, S(4), theme_.list_bg, theme_.border_subtle, true);
        RECT inner{ pr.left + S(8), pr.top + S(6), pr.right - S(8), pr.bottom - S(6) };
        HGDIOBJ old_f = SelectObject(hdc, font_mono_);
        SetTextColor(hdc, theme_.text_primary);
        SetBkMode(hdc, TRANSPARENT);
        DrawTextW(hdc, preview_text_.c_str(), static_cast<int>(preview_text_.size()), &inner,
                  DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX);
        SelectObject(hdc, old_f);
    }

    RestoreDC(hdc, saved);
}

void ExplorerWindow::paint_statusbar(HDC hdc) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    fill_solid(hdc, rc_statusbar_, theme_.statusbar_bg);
    RECT sep{ rc_statusbar_.left, rc_statusbar_.top, rc_statusbar_.right, rc_statusbar_.top + 1 };
    fill_solid(hdc, sep, theme_.border_subtle);

    if (!tabs_.empty()) {
        const auto& tab = cur_tab();
        std::wstring info;
        if (is_disk_analyzer_view(tab)) {
            if (disk_engine_.is_scanning()) {
                info = L"Scanning " + disk_target_path_ + L"...  |  " +
                       std::to_wstring(disk_engine_.scanned_files()) + L" items  (" +
                       format_file_size(disk_engine_.scanned_bytes()) + L")";
            } else if (disk_scan_ && !disk_scan_->nodes.empty()) {
                const auto& r = disk_scan_->nodes[0];
                info = std::to_wstring(r.file_count) + L" files, " + std::to_wstring(r.folder_count) +
                       L" folders   |   Allocated: " + format_file_size(r.allocated);
            } else {
                info = L"Disk Space Analyzer ready";
            }
        } else if (is_this_pc_view(tab)) {
            info = std::to_wstring(known_folders_.size() + drives_.size()) + L" items";

        } else {
            size_t shown = tab.snapshot.view_indices.size();
            if (tab.deep_search_active && tab.search_matches > shown) {
                info = std::to_wstring(shown) + L" of " + std::to_wstring(tab.search_matches) + L" matches";
            } else {
                info = std::to_wstring(shown) + (shown == 1 ? L" item" : L" items");
            }
            size_t sel = selected_count();
            if (sel > 0) {
                info += L"   |   " + std::to_wstring(sel) + (sel == 1 ? L" item selected" : L" items selected");
                const uint64_t bytes = selected_total_bytes();
                info += L"   |   " + format_file_size(bytes);
            }
        }
        int info_right = status_buttons_.empty() ? (rc_statusbar_.right - S(12))
                                                 : (status_buttons_.front().rc.left - S(10));
        RECT tr{ rc_statusbar_.left + S(12), rc_statusbar_.top, std::max<int>(rc_statusbar_.left + S(40), info_right), rc_statusbar_.bottom };
        draw_text_clipped(hdc, font_ui_small_, info, tr, theme_.text_secondary, DT_LEFT | DT_VCENTER);
    }

    for (int i = 0; i < static_cast<int>(status_buttons_.size()); ++i) {
        const auto& b = status_buttons_[i];
        if (b.active) {
            glass_.draw_pill(hdc, b.rc, cursor_pt_, glass_style_selected(), 0.96f, 0.0f);
        } else if (i == hover_status_) {
            glass_.draw_pill(hdc, b.rc, cursor_pt_, glass_style_hover(), 0.92f, 0.0f);
        }
        if (b.glyph != 0) {
            draw_glyph(hdc, font_icon_sm_, b.glyph, b.rc, b.active ? theme_.text_on_selected : theme_.text_primary);
        } else if (!b.label.empty()) {
            draw_text_clipped(hdc, font_ui_small_, b.label, b.rc,
                              b.active ? theme_.text_on_selected : theme_.text_secondary,
                              DT_CENTER | DT_VCENTER);
        }
        if (keyboard_focus_visible_ && focus_zone_ == FocusZone::StatusBar && focus_btn_idx_ == i) {
            draw_focus_rect_ring(hdc, b.rc, theme_.focus_ring, 2);
        }
    }
}

void ExplorerWindow::paint_scrollbar(HDC hdc, const RECT& track, int content_h, int view_h, int scroll_y, bool hovered) {
    if (content_h <= view_h || view_h <= 0) return;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    int track_h = track.bottom - track.top;
    int thumb_h = std::max(S(28), MulDiv(track_h, view_h, content_h));
    int max_scroll = std::max(1, content_h - view_h);
    int thumb_y = track.top + MulDiv(track_h - thumb_h, scroll_y, max_scroll);
    int inset = hovered ? S(2) : S(3);
    RECT thumb{ track.left + inset, thumb_y, track.right - inset, thumb_y + thumb_h };
    COLORREF c = hovered ? theme_.text_secondary : theme_.border_interactive;
    draw_round_box(hdc, thumb, S(4), c, c, false);
}

// Navigation and Tabs

int ExplorerWindow::open_new_tab(const std::wstring& path, bool switch_to) {
    TabState t;
    tabs_.push_back(std::move(t));
    int idx = static_cast<int>(tabs_.size()) - 1;
    if (switch_to) {
        active_tab_ = idx;
        navigate_to(path, true);
    } else {
        int prev = active_tab_;
        active_tab_ = idx;
        navigate_to(path, true);
        active_tab_ = prev;
        watcher_.watch(cur_tab().path);
    }
    layout();
    sync_tab_glass_target(tabs_.size() <= 1);
    sync_sidebar_glass_target(tabs_.size() <= 1);
    save_session_state();
    InvalidateRect(hwnd_, nullptr, FALSE);
    return idx;
}

void ExplorerWindow::close_tab(int idx) {
    if (idx < 0 || idx >= static_cast<int>(tabs_.size())) return;
    if (tabs_.size() == 1) {
        PostMessageW(hwnd_, WM_CLOSE, 0, 0);
        return;
    }
    cancel_deep_search();
    tabs_.erase(tabs_.begin() + idx);
    if (active_tab_ >= static_cast<int>(tabs_.size())) active_tab_ = static_cast<int>(tabs_.size()) - 1;
    watcher_.watch(cur_tab().path);
    SetWindowTextW(hwnd_search_edit_, cur_tab().filter_text.c_str());
    SetWindowTextW(hwnd_, (cur_tab().title + L" - MyExplorer").c_str());
    layout();
    scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
    zoom_spring_.snap(cur_tab().zoom_ico_dip);
    sync_tab_glass_target(false);
    sync_sidebar_glass_target(false);
    save_session_state();
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::switch_tab(int idx) {
    if (idx < 0 || idx >= static_cast<int>(tabs_.size()) || idx == active_tab_) return;
    if (media_viewer_.is_open()) media_viewer_.close();
    cancel_deep_search();
    if (editing_rename_) commit_inline_rename(false);
    if (editing_address_) end_address_edit(false);
    active_tab_ = idx;
    watcher_.watch(cur_tab().settings_view ? L"" : cur_tab().path);
    SetWindowTextW(hwnd_search_edit_, cur_tab().settings_view ? L"" : cur_tab().filter_text.c_str());
    std::wstring cue = L"Search " + cur_tab().title;
    SendMessageW(hwnd_search_edit_, EM_SETCUEBANNER, TRUE, reinterpret_cast<LPARAM>(cue.c_str()));
    SetWindowTextW(hwnd_, (cur_tab().title + L" - MyExplorer").c_str());
    layout();
    scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
    zoom_spring_.snap(cur_tab().zoom_ico_dip);
    sync_tab_glass_target(false);
    sync_sidebar_glass_target(false);
    if (!reduced_motion_ && IsWindowVisible(hwnd_)) {
        nav_slide_spring_.snap(static_cast<float>(dpi_scale(8, dpi_)));
        nav_slide_spring_.set_target(0.0f, false);
        ensure_anim_running();
    }
    queue_visible_icons();
    if (show_detail_pane_) request_preview_for_selection();
    save_session_state();
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::navigate_to(const std::wstring& raw_path, bool push_history) {
    if (tabs_.empty()) return;
    cancel_deep_search();
    if (editing_rename_) commit_inline_rename(false);
    if (editing_address_) end_address_edit(false);

    std::wstring path = raw_path.empty() ? L"" : normalize_dir_path(raw_path);
    auto& tab = cur_tab();
    const bool was_disk = is_disk_analyzer_view(tab);
    const bool going_disk = (_wcsicmp(path.c_str(), DISK_ANALYZER_PATH) == 0);
    if (was_disk && !going_disk && !disk_engine_.is_scanning()) {
        // Release heavy Disk Analyzer tree & treemap surface immediately when returning to normal Explorer.
        disk_scan_.reset();
        disk_rows_.clear();
        disk_expanded_.clear();
        treemap_.release();
        schedule_idle_trim(600);
    }
    if (path.empty()) {
        icons_.clear_thumbnails();
        schedule_idle_trim(600);
    }
    tab.path = path;
    load_folder_view_preferences(tab);
    tab.filter_text.clear();
    tab.deep_searching = false;
    tab.deep_search_active = false;
    tab.scroll_y = 0;
    tab.focus_index = -1;
    tab.anchor_index = -1;

    if (hwnd_search_edit_) SetWindowTextW(hwnd_search_edit_, L"");

    if (push_history) {
        if (tab.history_pos + 1 < static_cast<int>(tab.history.size())) {
            tab.history.resize(tab.history_pos + 1);
        }
        if (tab.history.empty() || _wcsicmp(tab.history.back().c_str(), path.c_str()) != 0) {
            tab.history.push_back(path);
            tab.history_pos = static_cast<int>(tab.history.size()) - 1;
        }
    }

    uint64_t gen = ++nav_generation_;
    icons_.set_active_generation(gen);

    if (path.empty()) {
        tab.title = L"This PC";
        tab.icon_index = get_stock_icon_index(SIID_DESKTOPPC);
        tab.snapshot = DirectorySnapshot{};
        drives_ = enumerate_drives();
        for (auto& d : drives_) d.icon_index = get_drive_sys_icon(d.root);
        tab.selected.assign(known_folders_.size() + drives_.size(), 0);
        watcher_.watch(L"");
    } else if (_wcsicmp(path.c_str(), RECYCLE_BIN_PATH) == 0) {
        tab.path = RECYCLE_BIN_PATH;
        tab.title = L"Recycle Bin";
        tab.icon_index = get_stock_icon_index(SIID_RECYCLER);
        tab.sort_col = SortColumn::Type; // Column 2 = Date deleted in Recycle Bin
        tab.sort_asc = false;            // Newest deleted first
        enumerate_recycle_bin(tab.snapshot);
        icons_.populate_fast(tab.snapshot);
        apply_sort_and_filter();
        watcher_.watch(RECYCLE_BIN_PATH);
    } else if (_wcsicmp(path.c_str(), DISK_ANALYZER_PATH) == 0) {
        tab.path = DISK_ANALYZER_PATH;
        tab.title = L"Disk Analyzer";
        tab.icon_index = -1;
        tab.snapshot = DirectorySnapshot{};
        tab.selected.clear();
        watcher_.watch(L"");
        if (!disk_scan_ && !disk_scan_pending_) {
            std::wstring initial_drv = !disk_target_path_.empty() ? disk_target_path_
                                     : (!drives_.empty() ? drives_[0].root : L"C:\\");
            start_disk_scan(initial_drv);
        }
    } else {
        // Default Downloads folder to Date modified descending (newest first), matching Windows 11 Explorer.
        bool is_downloads = false;
        for (const auto& kf : known_folders_) {
            if (_wcsicmp(kf.name.c_str(), L"Downloads") == 0 &&
                _wcsicmp(kf.path.c_str(), path.c_str()) == 0) {
                is_downloads = true;
                break;
            }
        }
        if (is_downloads) {
            tab.sort_col = SortColumn::DateModified;
            tab.sort_asc = false;
        } else if (tab.snapshot.is_recycle_bin) {
            tab.sort_col = SortColumn::Name;
            tab.sort_asc = true;
        }
        size_t sl = path.find_last_of(L'\\');
        if (path.size() <= 3 && path.size() >= 2 && path[1] == L':') {
            tab.title = path.substr(0, 2);
            for (const auto& d : drives_) {
                if (_wcsicmp(d.root.c_str(), path.c_str()) == 0) { tab.title = d.display_name; break; }
            }
            tab.icon_index = get_drive_sys_icon(path);
        } else {
            tab.title = (sl != std::wstring::npos && sl + 1 < path.size()) ? path.substr(sl + 1) : path;
            tab.icon_index = icons_.folder_icon_index();
        }

        if (nt_enumerate_directory(path, show_hidden_, tab.snapshot)) {
            icons_.populate_fast(tab.snapshot);
            update_cut_dimming();
            apply_sort_and_filter();
            watcher_.watch(path);
        } else {
            tab.selected.clear();
            watcher_.watch(L"");
        }
    }

    if (hwnd_search_edit_) {
        std::wstring cue = L"Search " + tab.title;
        SendMessageW(hwnd_search_edit_, EM_SETCUEBANNER, TRUE, reinterpret_cast<LPARAM>(cue.c_str()));
    }
    SetWindowTextW(hwnd_, (tab.title + L" - MyExplorer").c_str());

    layout();
    scroll_spring_.snap(0.0f);
    list_hover_glass_.alpha.snap(0.0f);
    sync_sidebar_glass_target(!IsWindowVisible(hwnd_));
    if (!reduced_motion_ && IsWindowVisible(hwnd_)) {
        nav_slide_spring_.snap(static_cast<float>(dpi_scale(10, dpi_)));
        nav_slide_spring_.set_target(0.0f, false);
        ensure_anim_running();
    } else {
        nav_slide_spring_.snap(0.0f);
    }
    (void)gen;
    queue_visible_icons();
    if (show_detail_pane_) request_preview_for_selection();
    save_folder_view_preferences(tab);
    save_session_state();
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::navigate_back() {
    auto& tab = cur_tab();
    if (tab.history_pos > 0) {
        --tab.history_pos;
        navigate_to(tab.history[tab.history_pos], false);
    }
}

void ExplorerWindow::navigate_forward() {
    auto& tab = cur_tab();
    if (tab.history_pos + 1 < static_cast<int>(tab.history.size())) {
        ++tab.history_pos;
        navigate_to(tab.history[tab.history_pos], false);
    }
}

void ExplorerWindow::navigate_up() {
    if (cur_tab().path.empty()) return;
    navigate_to(parent_dir_path(cur_tab().path), true);
}

void ExplorerWindow::refresh_current(bool preserve_selection) {
    if (tabs_.empty()) return;
    std::unordered_set<std::wstring> prev_sel;
    int prev_scroll = cur_tab().scroll_y;
    if (preserve_selection && !cur_tab().path.empty()) {
        for (const auto& name : selected_names()) prev_sel.insert(name);
    }

    if (cur_tab().path.empty()) {
        drives_ = enumerate_drives();
        for (auto& d : drives_) d.icon_index = get_drive_sys_icon(d.root);
        rebuild_sidebar();
        cur_tab().selected.assign(known_folders_.size() + drives_.size(), 0);
    } else if (is_recycle_bin_view(cur_tab())) {
        icons_.set_active_generation(++nav_generation_);
        enumerate_recycle_bin(cur_tab().snapshot);
        icons_.populate_fast(cur_tab().snapshot);
        apply_sort_and_filter();
    } else if (!cur_tab().deep_search_active) {
        icons_.set_active_generation(++nav_generation_);
        if (nt_enumerate_directory(cur_tab().path, show_hidden_, cur_tab().snapshot)) {
            icons_.populate_fast(cur_tab().snapshot);
            update_cut_dimming();
            apply_sort_and_filter();
            if (!prev_sel.empty()) {
                for (size_t vi = 0; vi < cur_tab().snapshot.view_indices.size(); ++vi) {
                    const auto& e = cur_tab().snapshot.entries[cur_tab().snapshot.view_indices[vi]];
                    if (prev_sel.count(std::wstring(cur_tab().snapshot.name_of(e)))) {
                        cur_tab().selected[vi] = 1;
                    }
                }
            }
        }
    }
    cur_tab().scroll_y = prev_scroll;
    layout();
    scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
    sync_sidebar_glass_target(true);
    queue_visible_icons();
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::apply_sort_and_filter() {
    auto& tab = cur_tab();
    sort_and_filter_snapshot(
        tab.snapshot, tab.sort_col, tab.sort_asc,
        tab.deep_search_active ? std::wstring_view{} : std::wstring_view(tab.filter_text),
        [this](uint32_t id) { return icons_.type_name(id); }
    );
    tab.selected.assign(tab.snapshot.view_indices.size(), 0);
    if (tab.focus_index >= static_cast<int>(tab.snapshot.view_indices.size())) {
        tab.focus_index = static_cast<int>(tab.snapshot.view_indices.size()) - 1;
    }
}

void ExplorerWindow::update_cut_dimming() {
    if (tabs_.empty() || cur_tab().path.empty()) return;
    auto& snap = cur_tab().snapshot;
    for (auto& e : snap.entries) {
        if (!cut_paths_.empty() && cut_paths_.count(snap.full_path_of(e))) {
            e.flags |= ENTRY_FLAG_CUT_DIMMED;
        } else {
            e.flags &= static_cast<uint16_t>(~ENTRY_FLAG_CUT_DIMMED);
        }
    }
}

void ExplorerWindow::queue_visible_icons() {
    if (tabs_.empty() || is_this_pc_view(cur_tab())) return;
    const auto& tab = cur_tab();
    if (tab.snapshot.view_indices.empty()) return;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    int row_h = S(28);
    int view_h = std::max<int>(S(100), rc_list_.bottom - rc_list_.top);
    uint32_t first = static_cast<uint32_t>(std::max(0, tab.scroll_y / std::max(1, row_h)));
    uint32_t count_vis = static_cast<uint32_t>((view_h / std::max(1, row_h)) * 4 + 40);
    icons_.queue_unique_icons(nav_generation_.load(std::memory_order_relaxed),
                              tab.snapshot, first, first + count_vis);
}

// Sidebar

void ExplorerWindow::rebuild_sidebar() {
    sidebar_nodes_.clear();

    sidebar_nodes_.push_back({ SidebarNode::Kind::Header, L"Quick access", L"", -1, 0, false, false, false });
    for (const auto& kf : known_folders_) {
        sidebar_nodes_.push_back({ SidebarNode::Kind::KnownFolder, kf.name, kf.path, kf.icon_index, 0, false, false, false });
    }
    HKEY key = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, kQuickAccessRegKey, 0, KEY_QUERY_VALUE, &key) == ERROR_SUCCESS) {
        DWORD longest = 0;
        std::vector<std::wstring> paths;
        if (RegQueryInfoKeyW(key, nullptr, nullptr, nullptr, nullptr, nullptr, nullptr,
                             nullptr, &longest, nullptr, nullptr, nullptr) == ERROR_SUCCESS) {
            std::wstring name(longest + 1, L'\0');
            for (DWORD index = 0; ;) {
                DWORD length = static_cast<DWORD>(name.size());
                LSTATUS status = RegEnumValueW(key, index, name.data(), &length, nullptr, nullptr, nullptr, nullptr);
                if (status == ERROR_MORE_DATA) {
                    name.resize(name.size() * 2);
                    continue;
                }
                if (status != ERROR_SUCCESS) break;
                if (length) paths.emplace_back(name.data(), length);
                ++index;
            }
        }
        RegCloseKey(key);
        std::sort(paths.begin(), paths.end(), [](const auto& a, const auto& b) {
            return _wcsicmp(a.c_str(), b.c_str()) < 0;
        });
        for (const auto& path : paths) {
            if (std::any_of(known_folders_.begin(), known_folders_.end(), [&](const auto& kf) {
                return _wcsicmp(kf.path.c_str(), path.c_str()) == 0;
            })) continue;
            const auto slash = path.find_last_of(L'\\');
            const auto label = slash != std::wstring::npos && slash + 1 < path.size() ? path.substr(slash + 1) : path;
            sidebar_nodes_.push_back({ SidebarNode::Kind::PinnedFolder, label, path, icons_.folder_icon_index(),
                0, false, false, false });
        }
    }

    sidebar_nodes_.push_back({ SidebarNode::Kind::Header, L"Computer", L"", -1, 0, false, false, false });
    sidebar_nodes_.push_back({ SidebarNode::Kind::ThisPC, L"This PC", L"", get_stock_icon_index(SIID_DESKTOPPC), 0, true, false, true });
    for (const auto& d : drives_) {
        sidebar_nodes_.push_back({ SidebarNode::Kind::Drive, d.display_name, d.root, d.icon_index, 1, false, d.ready, false });
    }
    sidebar_nodes_.push_back({ SidebarNode::Kind::RecycleBin, L"Recycle Bin", L"", get_stock_icon_index(SIID_RECYCLER), 0, false, false, false });
    sidebar_nodes_.push_back({ SidebarNode::Kind::DiskAnalyzer, L"Disk Analyzer", DISK_ANALYZER_PATH, -1, 0, false, false, false });
}

std::optional<bool> ExplorerWindow::quick_access_pin_state(const std::wstring& path) const {
    if (path.empty()) return std::nullopt;
    DWORD pinned = 0, bytes = sizeof(pinned);
    if (RegGetValueW(HKEY_CURRENT_USER, kQuickAccessRegKey, path.c_str(), RRF_RT_REG_DWORD,
                     nullptr, &pinned, &bytes) == ERROR_SUCCESS) return pinned != 0;
    const DWORD attrs = GetFileAttributesW(path.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES || !(attrs & FILE_ATTRIBUTE_DIRECTORY)) return std::nullopt;
    return false;
}

void ExplorerWindow::set_quick_access_pin(const std::wstring& path, bool pin) {
    HKEY key = nullptr;
    LSTATUS status = pin
        ? RegCreateKeyExW(HKEY_CURRENT_USER, kQuickAccessRegKey, 0, nullptr, 0, KEY_SET_VALUE, nullptr, &key, nullptr)
        : RegOpenKeyExW(HKEY_CURRENT_USER, kQuickAccessRegKey, 0, KEY_SET_VALUE, &key);
    if (status == ERROR_SUCCESS) {
        const DWORD value = 1;
        status = pin ? RegSetValueExW(key, path.c_str(), 0, REG_DWORD,
            reinterpret_cast<const BYTE*>(&value), sizeof(value)) : RegDeleteValueW(key, path.c_str());
        RegCloseKey(key);
    }
    if (status != ERROR_SUCCESS && (pin || status != ERROR_FILE_NOT_FOUND)) {
        MessageBoxW(hwnd_, L"The Quick access change could not be saved.", L"Quick access", MB_OK | MB_ICONERROR);
        return;
    }
    rebuild_sidebar();
    hover_sidebar_ = -1;
    if (focus_zone_ == FocusZone::Sidebar) focus_btn_idx_ = 0;
    clamp_scroll();
    sync_sidebar_glass_target(true);
    InvalidateRect(hwnd_, &rc_sidebar_, FALSE);
}

void ExplorerWindow::show_sidebar_context_menu(int index, POINT client_pt) {
    if (index < 0 || index >= static_cast<int>(sidebar_nodes_.size())) return;
    const auto node = sidebar_nodes_[index];
    if (node.kind == SidebarNode::Kind::Header || node.kind == SidebarNode::Kind::ThisPC ||
        node.kind == SidebarNode::Kind::RecycleBin || node.kind == SidebarNode::Kind::DiskAnalyzer ||
        node.path.empty() || _wcsicmp(node.path.c_str(), DISK_ANALYZER_PATH) == 0) return;
    const DWORD attrs = GetFileAttributesW(node.path.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES || !(attrs & FILE_ATTRIBUTE_DIRECTORY)) return;
    const auto pin_state = quick_access_pin_state(node.path);
    ClientToScreen(hwnd_, &client_pt);
    const std::vector<LiquidMenuItem> items = {
        { 1, L"Open", L"Enter", Icons::FolderOpen, false, true, false },
        { 2, L"Open in new tab", L"Ctrl+Enter", Icons::Plus, false, true, false },
        { 0, L"", L"", 0, false, false, true },
        { 3, pin_state.value_or(false) ? L"Unpin from Quick access" : L"Pin to Quick access",
          L"", Icons::Pin, false, true, false },
        { 4, L"Open in Terminal", L"", Icons::Terminal, false, true, false },
        { 0, L"", L"", 0, false, false, true },
        { 5, L"Properties", L"Alt+Enter", Icons::InfoPane, false, true, false },
        { 6, L"More Windows options", L"", Icons::More, false, true, false }
    };
    const UINT cmd = show_liquid_popup_menu(hwnd_, client_pt, items, theme_, dpi_, reduced_motion_);
    if (cmd == 1) navigate_to(node.path, true);
    else if (cmd == 2) open_new_tab(node.path, true);
    else if (cmd == 3) set_quick_access_pin(node.path, !pin_state.value_or(false));
    else if (cmd == 4) shell_open_terminal(node.path);
    else if (cmd == 5) shell_show_properties(hwnd_, { node.path });
    else if (cmd == 6) {
        std::wstring ignored;
        const std::wstring parent = parent_dir_path(node.path);
        const size_t slash = node.path.find_last_of(L'\\');
        if (parent.empty() || (slash == node.path.size() - 1))
            show_shell_context_menu(hwnd_, node.path, {}, client_pt, ignored, false);
        else
            show_shell_context_menu(hwnd_, parent, { node.path.substr(slash + 1) }, client_pt, ignored, false);
    }
}

void ExplorerWindow::toggle_sidebar_node(int idx) {
    if (idx < 0 || idx >= static_cast<int>(sidebar_nodes_.size())) return;
    auto& node = sidebar_nodes_[idx];
    if (!node.expandable) return;

    if (node.expanded) {
        node.expanded = false;
        int base_depth = node.depth;
        int end = idx + 1;
        while (end < static_cast<int>(sidebar_nodes_.size()) && sidebar_nodes_[end].depth > base_depth) {
            ++end;
        }
        sidebar_nodes_.erase(sidebar_nodes_.begin() + idx + 1, sidebar_nodes_.begin() + end);
    } else {
        auto subs = nt_enumerate_subdirs(node.path, show_hidden_);
        node.expanded = true;
        node.loaded_children = true;
        if (subs.empty()) {
            node.expandable = false;
        } else {
            std::vector<SidebarNode> children;
            children.reserve(subs.size());
            std::wstring base = node.path;
            if (!base.empty() && base.back() != L'\\') base.push_back(L'\\');
            int folder_ico = icons_.folder_icon_index();
            for (const auto& name : subs) {
                children.push_back({ SidebarNode::Kind::SubDir, name, base + name, folder_ico, node.depth + 1, false, true, false });
            }
            sidebar_nodes_.insert(sidebar_nodes_.begin() + idx + 1, children.begin(), children.end());
        }
    }
    InvalidateRect(hwnd_, &rc_sidebar_, FALSE);
}

int ExplorerWindow::sidebar_row_height() const {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    int view_h = std::max(0, static_cast<int>(rc_sidebar_.bottom - rc_sidebar_.top) - S(12));
    int n = std::max(1, static_cast<int>(sidebar_nodes_.size()));
    if (view_h > 0 && n <= 16) {
        return std::clamp(view_h / n, S(24), S(30));
    }
    return S(28);
}

int ExplorerWindow::sidebar_hit_test(POINT pt, bool& on_chevron) const {
    on_chevron = false;
    if (!pt_in(rc_sidebar_, pt)) return -1;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    int row_h = sidebar_row_height();
    int idx = (pt.y - (rc_sidebar_.top + S(6)) + sidebar_scroll_y_) / row_h;
    if (idx < 0 || idx >= static_cast<int>(sidebar_nodes_.size())) return -1;
    if (sidebar_nodes_[idx].kind == SidebarNode::Kind::Header) return -1;
    int chev_l = rc_sidebar_.left + S(14) + sidebar_nodes_[idx].depth * S(14);
    if (sidebar_nodes_[idx].expandable && pt.x >= chev_l && pt.x <= chev_l + S(18)) {
        on_chevron = true;
    }
    return idx;
}

// Selection and list metrics

ExplorerWindow::IconGridMetrics ExplorerWindow::compute_icon_grid(const TabState& tab, const RECT& list_rc) const {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    IconGridMetrics g;
    float dip = std::clamp(tab.zoom_ico_dip, ZOOM_MIN_DIP, ZOOM_MAX_DIP);
    g.ico_px = std::clamp(dpi_scale(static_cast<int>(std::lround(dip)), dpi_), S(40), S(280));
    g.pad = S(14);
    g.gap = S(8);
    g.sb_w = S(12);
    g.label_h = std::max(S(28), font_small_line_h_ * 2 + S(6));
    int base_w = std::max(S(88), g.ico_px + S(28));
    int avail_w = std::max<int>(base_w, (list_rc.right - list_rc.left) - g.pad * 2 - g.sb_w);
    g.cols = std::max(1, (avail_w + g.gap) / (base_w + g.gap));
    g.cell_w = std::min(base_w + S(44), (avail_w - g.gap * (g.cols - 1)) / g.cols);
    g.cell_h = S(8) + g.ico_px + S(6) + g.label_h + S(6);
    return g;
}

int ExplorerWindow::current_zoom_percent() const {
    if (tabs_.empty()) return 100;
    const auto& tab = cur_tab();
    if (!is_icon_view_mode(tab.view_mode)) return 100;
    return std::clamp(static_cast<int>(std::lround((tab.zoom_ico_dip / ZOOM_DEFAULT_DIP) * 100.0f)), 45, 275);
}

void ExplorerWindow::set_icon_zoom_dip(float dip, bool animate) {
    if (tabs_.empty() || is_this_pc_view(cur_tab()) || is_disk_analyzer_view(cur_tab())) return;
    auto& tab = cur_tab();
    float target = std::clamp(dip, ZOOM_MIN_DIP, ZOOM_MAX_DIP);
    bool was_icon = is_icon_view_mode(tab.view_mode);
    if (target < 68.0f) tab.view_mode = ViewMode::MediumIcons;
    else if (target < 132.0f) tab.view_mode = ViewMode::LargeIcons;
    else tab.view_mode = ViewMode::ExtraLargeIcons;

    if (!was_icon) {
        layout();
        zoom_spring_.snap(animate ? std::max(ZOOM_MIN_DIP, target * 0.85f) : target);
    }
    if (!animate || reduced_motion_) {
        tab.zoom_ico_dip = target;
        save_folder_view_preferences(tab);
        zoom_spring_.snap(target);
        clamp_scroll();
        scroll_spring_.snap(static_cast<float>(tab.scroll_y));
        layout_chrome_buttons();
        InvalidateRect(hwnd_, &rc_content_, FALSE);
        InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
    } else {
        if (!zoom_spring_.initialized) zoom_spring_.snap(tab.zoom_ico_dip);
        zoom_spring_.set_target(target, false);
        DWORD mode = static_cast<DWORD>(tab.view_mode);
        DWORD zoom = static_cast<DWORD>(std::lround(target * 100.0f));
        const auto key = folder_view_registry_key(tab.path);
        RegSetKeyValueW(HKEY_CURRENT_USER, key.c_str(), L"ViewMode", REG_DWORD, &mode, sizeof(mode));
        RegSetKeyValueW(HKEY_CURRENT_USER, key.c_str(), L"Zoom100", REG_DWORD, &zoom, sizeof(zoom));
        layout_chrome_buttons();
        ensure_anim_running();
        InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
    }
}

void ExplorerWindow::apply_zoom_steps(float steps) {
    if (tabs_.empty() || is_this_pc_view(cur_tab()) || is_disk_analyzer_view(cur_tab())) return;
    auto& tab = cur_tab();
    // Weber-Fechner logarithmic perceptual scaling: 6 steps = exact 2x linear size.
    if (!is_icon_view_mode(tab.view_mode)) {
        if (steps > 0.0f) {
            float target = 56.0f * std::pow(2.0f, std::max(0.0f, steps - 1.0f) / 6.0f);
            set_icon_zoom_dip(target, true);
        } else if (steps < 0.0f && tab.view_mode == ViewMode::List) {
            tab.view_mode = ViewMode::Details;
            save_folder_view_preferences(tab);
            layout();
            InvalidateRect(hwnd_, nullptr, FALSE);
        }
        return;
    }

    float base = zoom_spring_.initialized ? zoom_spring_.target : tab.zoom_ico_dip;
    float next = base * std::pow(2.0f, steps / 6.0f);
    if (steps < 0.0f && next < ZOOM_MIN_DIP - 1.5f) {
        tab.view_mode = ViewMode::Details;
        tab.zoom_ico_dip = ZOOM_DEFAULT_DIP;
        save_folder_view_preferences(tab);
        zoom_spring_.snap(ZOOM_DEFAULT_DIP);
        layout();
        InvalidateRect(hwnd_, nullptr, FALSE);
        return;
    }
    set_icon_zoom_dip(next, true);
}

void ExplorerWindow::reset_zoom() {
    if (tabs_.empty() || is_this_pc_view(cur_tab()) || is_disk_analyzer_view(cur_tab())) return;
    set_icon_zoom_dip(ZOOM_DEFAULT_DIP, true);
}

int ExplorerWindow::list_item_count() const {
    if (tabs_.empty()) return 0;
    if (is_this_pc_view(cur_tab())) return static_cast<int>(known_folders_.size() + drives_.size());
    return static_cast<int>(cur_tab().snapshot.view_indices.size());
}

int ExplorerWindow::list_content_height() const {
    if (tabs_.empty()) return 0;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    const auto& tab = cur_tab();

    if (is_this_pc_view(tab)) {
        return compute_this_pc_grid(rc_content_).content_h;
    }

    int count = static_cast<int>(tab.snapshot.view_indices.size());
    if (tab.view_mode == ViewMode::Details) return count * S(28) + S(8);
    if (tab.view_mode == ViewMode::List) {
        int avail_w = std::max<int>(S(210), (rc_list_.right - rc_list_.left) - S(28));
        int cols = std::max(1, avail_w / S(210));
        int rows = (count + cols - 1) / cols;
        return rows * S(26) + S(16);
    }
    const IconGridMetrics g = compute_icon_grid(tab, rc_list_);
    int rows = (count + g.cols - 1) / g.cols;
    return rows * (g.cell_h + g.gap) + g.pad * 2;
}

RECT ExplorerWindow::list_item_rect(int vis_idx) const {
    RECT r{};
    if (tabs_.empty() || vis_idx < 0) return r;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    const auto& tab = cur_tab();

    if (is_this_pc_view(tab)) {
        const ThisPcGrid g = compute_this_pc_grid(rc_content_);
        int base_y = rc_content_.top - tab.scroll_y;
        if (vis_idx < static_cast<int>(known_folders_.size())) {
            int col = vis_idx % g.f_cols, row = vis_idx / g.f_cols;
            int x0 = rc_content_.left + g.pad + col * (g.f_card_w + g.gap);
            int x1 = (col + 1 == g.f_cols) ? (rc_content_.left + g.pad + g.avail_w) : (x0 + g.f_card_w);
            int y0 = base_y + g.f_y0 + row * (g.f_card_h + g.gap);
            return { x0, y0, x1, y0 + g.f_card_h };
        }
        int d_idx = vis_idx - static_cast<int>(known_folders_.size());
        int col = d_idx % g.d_cols, row = d_idx / g.d_cols;
        int x0 = rc_content_.left + g.pad + col * (g.d_card_w + g.gap);
        int x1 = (col + 1 == g.d_cols) ? (rc_content_.left + g.pad + g.avail_w) : (x0 + g.d_card_w);
        int y0 = base_y + g.d_y0 + row * (g.d_card_h + g.gap);
        return { x0, y0, x1, y0 + g.d_card_h };
    }

    int list_top = rc_list_.top + (tab.deep_searching ? S(30) : 0);
    if (tab.view_mode == ViewMode::Details) {
        int row_h = S(28);
        int y = list_top + vis_idx * row_h - tab.scroll_y;
        return { rc_list_.left + S(6), y + 1, rc_list_.right - S(16), y + row_h - 1 };
    }
    if (tab.view_mode == ViewMode::List) {
        int pad = S(8), min_cw = S(210), ch = S(26);
        int avail_w = std::max<int>(min_cw, (rc_list_.right - rc_list_.left) - pad * 2 - S(12));
        int cols = std::max(1, avail_w / min_cw);
        int cw = avail_w / cols;
        int row = vis_idx / cols, col = vis_idx % cols;
        return { rc_list_.left + pad + col * cw, list_top + pad + row * ch - tab.scroll_y,
                 rc_list_.left + pad + (col + 1) * cw - S(6), list_top + pad + (row + 1) * ch - tab.scroll_y - S(2) };
    }
    const IconGridMetrics g = compute_icon_grid(tab, rc_list_);
    int row = vis_idx / g.cols, col = vis_idx % g.cols;
    int x = rc_list_.left + g.pad + col * (g.cell_w + g.gap);
    int y = list_top + g.pad + row * (g.cell_h + g.gap) - tab.scroll_y;
    return { x, y, x + g.cell_w, y + g.cell_h };
}

int ExplorerWindow::list_hit_test(POINT pt) const {
    if (tabs_.empty()) return -1;
    const auto& tab = cur_tab();
    RECT active_rc = is_this_pc_view(tab) ? rc_content_ : rc_list_;
    if (!pt_in(active_rc, pt)) return -1;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    if (pt.x >= active_rc.right - S(12)) return -1; // Scrollbar area

    int count = list_item_count();
    if (is_this_pc_view(tab)) {
        for (int i = 0; i < count; ++i) {
            if (pt_in(list_item_rect(i), pt)) return i;
        }
        return -1;
    }

    int list_top = rc_list_.top + (tab.deep_searching ? S(30) : 0);
    if (pt.y < list_top) return -1;

    if (tab.view_mode == ViewMode::Details) {
        int cols_right = rc_list_.left + S(8) + S(col_w_[0]) + S(col_w_[1]) + S(col_w_[2]) + S(col_w_[3]);
        if (pt.x < rc_list_.left + S(10) || pt.x > cols_right) return -1;
        int vi = (pt.y - list_top + tab.scroll_y) / S(28);
        return (vi >= 0 && vi < count) ? vi : -1;
    }
    if (tab.view_mode == ViewMode::List) {
        int pad = S(8), min_cw = S(210), ch = S(26);
        int avail_w = std::max<int>(min_cw, (rc_list_.right - rc_list_.left) - pad * 2 - S(12));
        int cols = std::max(1, avail_w / min_cw);
        int cw = avail_w / cols;
        int rx = pt.x - (rc_list_.left + pad);
        int ry = pt.y - (list_top + pad) + tab.scroll_y;
        if (rx < 0 || ry < 0) return -1;
        int col = rx / cw;
        int row = ry / ch;
        if (col >= cols || (rx % cw) > cw - S(6) || (ry % ch) > ch - S(2)) return -1;
        int vi = row * cols + col;
        return (vi >= 0 && vi < count) ? vi : -1;
    }
    const IconGridMetrics g = compute_icon_grid(tab, rc_list_);
    int rx = pt.x - (rc_list_.left + g.pad);
    int ry = pt.y - (list_top + g.pad) + tab.scroll_y;
    if (rx < 0 || ry < 0) return -1;
    int col = rx / (g.cell_w + g.gap);
    int row = ry / (g.cell_h + g.gap);
    if (col >= g.cols || (rx % (g.cell_w + g.gap)) > g.cell_w || (ry % (g.cell_h + g.gap)) > g.cell_h) return -1;
    int vi = row * g.cols + col;
    return (vi >= 0 && vi < count) ? vi : -1;
}

bool ExplorerWindow::is_on_item_drag_handle(int vis_idx, POINT pt) const {
    if (tabs_.empty() || vis_idx < 0) return false;
    const auto& tab = cur_tab();
    if (is_this_pc_view(tab)) return true;
    if (tab.view_mode != ViewMode::Details && tab.view_mode != ViewMode::List) return true;
    if (vis_idx >= static_cast<int>(tab.snapshot.view_indices.size())) return false;

    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    const FileEntry& e = tab.snapshot.entries[tab.snapshot.view_indices[vis_idx]];
    std::wstring_view disp = strip_extension_for_display(tab.snapshot.name_of(e), e.attributes, show_extensions_);

    int text_w = 0;
    if (hwnd_ && font_ui_ && !disp.empty()) {
        HDC hdc = GetDC(hwnd_);
        if (hdc) {
            HGDIOBJ old_f = SelectObject(hdc, font_ui_);
            SIZE sz{};
            if (GetTextExtentPoint32W(hdc, disp.data(), static_cast<int>(disp.size()), &sz)) {
                text_w = sz.cx;
            }
            SelectObject(hdc, old_f);
            ReleaseDC(hwnd_, hdc);
        }
    }

    if (tab.view_mode == ViewMode::Details) {
        int col0_x = rc_list_.left + S(8);
        int max_r = col0_x + S(col_w_[0]) - S(6);
        int label_r = std::min(max_r, col0_x + S(28) + text_w + S(6));
        return pt.x >= col0_x + S(4) && pt.x <= label_r;
    }

    RECT cr = list_item_rect(vis_idx);
    int label_r = std::min<int>(cr.right - S(4), cr.left + S(28) + text_w + S(6));
    return pt.x >= cr.left + S(4) && pt.x <= label_r;
}

RECT ExplorerWindow::current_marquee_rect() const {
    int scroll = tabs_.empty() ? 0 : cur_tab().scroll_y;
    int sy = marquee_start_content_.y - scroll;
    return {
        std::min<LONG>(marquee_start_content_.x, marquee_cur_.x),
        std::min<LONG>(sy, marquee_cur_.y),
        std::max<LONG>(marquee_start_content_.x, marquee_cur_.x),
        std::max<LONG>(sy, marquee_cur_.y)
    };
}

void ExplorerWindow::begin_marquee(POINT start_client_pt, bool ctrl, bool shift) {
    dragging_marquee_ = true;
    marquee_ctrl_ = ctrl;
    marquee_shift_ = shift;
    marquee_start_content_ = { start_client_pt.x, start_client_pt.y + (tabs_.empty() ? 0 : cur_tab().scroll_y) };
    marquee_cur_ = start_client_pt;
    marquee_base_sel_ = tabs_.empty() ? std::vector<uint8_t>{} : cur_tab().selected;
    list_hover_glass_.alpha.snap(0.0f);
    hover_list_ = -1;
}

void ExplorerWindow::update_marquee_selection() {
    if (tabs_.empty()) return;
    RECT mr = current_marquee_rect();
    if (mr.right == mr.left) mr.right = mr.left + 1;
    if (mr.bottom == mr.top) mr.bottom = mr.top + 1;

    auto& tab = cur_tab();
    int n = list_item_count();
    if (static_cast<int>(tab.selected.size()) != n) tab.selected.assign(n, 0);

    int last_hit = -1;
    for (int i = 0; i < n; ++i) {
        RECT ir = list_item_rect(i);
        bool hit = rects_intersect(mr, ir);
        if (marquee_ctrl_) {
            uint8_t base = (i < static_cast<int>(marquee_base_sel_.size())) ? marquee_base_sel_[i] : 0;
            tab.selected[i] = hit ? static_cast<uint8_t>(base ^ 1) : base;
        } else if (marquee_shift_) {
            uint8_t base = (i < static_cast<int>(marquee_base_sel_.size())) ? marquee_base_sel_[i] : 0;
            tab.selected[i] = (base || hit) ? 1 : 0;
        } else {
            tab.selected[i] = hit ? 1 : 0;
        }
        if (hit) last_hit = i;
    }
    if (last_hit >= 0) {
        tab.focus_index = last_hit;
        if (tab.anchor_index < 0) tab.anchor_index = last_hit;
    }
    layout_chrome_buttons();
    InvalidateRect(hwnd_, &rc_content_, FALSE);
    InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
    InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
    if (show_detail_pane_) InvalidateRect(hwnd_, &rc_detailpane_, FALSE);
}

void ExplorerWindow::clamp_scroll() {
    if (tabs_.empty()) return;
    auto& tab = cur_tab();
    RECT active_rc = is_this_pc_view(tab) ? rc_content_ : rc_list_;
    int view_h = std::max(1, static_cast<int>(active_rc.bottom - active_rc.top));
    int max_y = std::max(0, list_content_height() - view_h);
    tab.scroll_y = std::clamp(tab.scroll_y, 0, max_y);

    int sb_content = static_cast<int>(sidebar_nodes_.size()) * sidebar_row_height() + dpi_scale(12, dpi_);
    int sb_view = std::max(1, static_cast<int>(rc_sidebar_.bottom - rc_sidebar_.top));
    sidebar_scroll_y_ = std::clamp(sidebar_scroll_y_, 0, std::max(0, sb_content - sb_view));
}

void ExplorerWindow::ensure_visible(int vis_idx) {
    if (vis_idx < 0 || vis_idx >= list_item_count()) return;
    RECT ir = list_item_rect(vis_idx);
    RECT active_rc = is_this_pc_view(cur_tab()) ? rc_content_ : rc_list_;
    if (ir.top < active_rc.top) {
        cur_tab().scroll_y -= (active_rc.top - ir.top);
    } else if (ir.bottom > active_rc.bottom) {
        cur_tab().scroll_y += (ir.bottom - active_rc.bottom);
    }
    clamp_scroll();
    scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
}

void ExplorerWindow::clear_selection() {
    if (tabs_.empty()) return;
    std::fill(cur_tab().selected.begin(), cur_tab().selected.end(), 0);
}

void ExplorerWindow::select_single(int vis_idx) {
    clear_selection();
    if (vis_idx >= 0 && vis_idx < static_cast<int>(cur_tab().selected.size())) {
        cur_tab().selected[vis_idx] = 1;
        cur_tab().focus_index = vis_idx;
        cur_tab().anchor_index = vis_idx;
    }
    layout_chrome_buttons();
    if (show_detail_pane_) request_preview_for_selection();
}

void ExplorerWindow::toggle_select(int vis_idx) {
    if (vis_idx >= 0 && vis_idx < static_cast<int>(cur_tab().selected.size())) {
        cur_tab().selected[vis_idx] ^= 1;
        cur_tab().focus_index = vis_idx;
        cur_tab().anchor_index = vis_idx;
    }
    layout_chrome_buttons();
    if (show_detail_pane_) request_preview_for_selection();
}

void ExplorerWindow::select_range(int from_idx, int to_idx) {
    if (tabs_.empty()) return;
    int n = static_cast<int>(cur_tab().selected.size());
    if (n == 0) return;
    from_idx = std::clamp(from_idx, 0, n - 1);
    to_idx = std::clamp(to_idx, 0, n - 1);
    clear_selection();
    int lo = std::min(from_idx, to_idx), hi = std::max(from_idx, to_idx);
    for (int i = lo; i <= hi; ++i) cur_tab().selected[i] = 1;
    cur_tab().focus_index = to_idx;
    layout_chrome_buttons();
    if (show_detail_pane_) request_preview_for_selection();
}

void ExplorerWindow::select_all() {
    if (tabs_.empty()) return;
    std::fill(cur_tab().selected.begin(), cur_tab().selected.end(), 1);
    layout_chrome_buttons();
    InvalidateRect(hwnd_, &rc_content_, FALSE);
    InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
    InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
}

std::vector<std::wstring> ExplorerWindow::selected_full_paths() const {
    std::vector<std::wstring> out;
    if (tabs_.empty() || is_this_pc_view(cur_tab())) return out;
    const auto& tab = cur_tab();
    const auto& snap = tab.snapshot;
    for (size_t i = 0; i < tab.selected.size() && i < snap.view_indices.size(); ++i) {
        if (tab.selected[i]) {
            uint32_t idx = snap.view_indices[i];
            if (snap.is_recycle_bin && idx < snap.recycle_meta.size()) {
                out.push_back(snap.recycle_meta[idx].r_path);
            } else {
                out.push_back(snap.full_path_of(snap.entries[idx]));
            }
        }
    }
    return out;
}

std::vector<std::wstring> ExplorerWindow::selected_names() const {
    std::vector<std::wstring> out;
    if (tabs_.empty() || is_this_pc_view(cur_tab())) return out;
    const auto& tab = cur_tab();
    const auto& snap = tab.snapshot;
    for (size_t i = 0; i < tab.selected.size() && i < snap.view_indices.size(); ++i) {
        if (tab.selected[i]) out.emplace_back(snap.name_of(snap.entries[snap.view_indices[i]]));
    }
    return out;
}

std::vector<RecycleItemMeta> ExplorerWindow::selected_recycle_items(bool all_if_none) const {
    std::vector<RecycleItemMeta> out;
    if (tabs_.empty() || !cur_tab().snapshot.is_recycle_bin) return out;
    const auto& tab = cur_tab();
    const auto& snap = tab.snapshot;
    for (size_t i = 0; i < tab.selected.size() && i < snap.view_indices.size(); ++i) {
        if (tab.selected[i]) {
            uint32_t idx = snap.view_indices[i];
            if (idx < snap.recycle_meta.size()) out.push_back(snap.recycle_meta[idx]);
        }
    }
    if (out.empty() && all_if_none) {
        for (uint32_t idx : snap.view_indices) {
            if (idx < snap.recycle_meta.size()) out.push_back(snap.recycle_meta[idx]);
        }
    }
    return out;
}

size_t ExplorerWindow::selected_count() const {
    if (tabs_.empty()) return 0;
    size_t c = 0;
    for (uint8_t s : cur_tab().selected) c += s ? 1 : 0;
    return c;
}

uint64_t ExplorerWindow::selected_total_bytes() const {
    if (tabs_.empty() || is_this_pc_view(cur_tab())) return 0;
    uint64_t total = 0;
    const auto& tab = cur_tab();
    const auto& snap = tab.snapshot;
    for (size_t i = 0; i < tab.selected.size() && i < snap.view_indices.size(); ++i) {
        if (tab.selected[i]) {
            const auto& e = snap.entries[snap.view_indices[i]];
            if (!(e.attributes & FILE_ATTRIBUTE_DIRECTORY)) total += e.size;
        }
    }
    return total;
}

// Commands & Shell actions

void ExplorerWindow::execute_command(int cmd_id) {
    auto btn_screen_bottom = [&](int id) -> POINT {
        for (const auto& b : cmd_buttons_) {
            if (b.id == id) {
                POINT pt{ b.rc.left, b.rc.bottom + 2 };
                ClientToScreen(hwnd_, &pt);
                return pt;
            }
        }
        POINT pt{};
        GetCursorPos(&pt);
        return pt;
    };

    switch (cmd_id) {
        case CMD_BACK: navigate_back(); break;
        case CMD_FORWARD: navigate_forward(); break;
        case CMD_UP: navigate_up(); break;
        case CMD_REFRESH:
            if (!tabs_.empty() && is_disk_analyzer_view(cur_tab())) {
                start_disk_scan(disk_target_path_.empty() ? L"C:\\" : disk_target_path_);
            } else {
                icons_.clear_ext_cache();
                refresh_current(true);
            }
            break;
        case CMD_NEW: show_new_menu(btn_screen_bottom(CMD_NEW)); break;
        case CMD_CUT: do_cut_copy(true); break;
        case CMD_COPY: do_cut_copy(false); break;
        case CMD_PASTE: do_paste(); break;
        case CMD_RENAME: begin_inline_rename(); break;
        case CMD_COPY_PATH: do_copy_path(); break;
        case CMD_DELETE: do_delete((GetKeyState(VK_SHIFT) < 0)); break;
        case CMD_EMPTY_RECYCLE: do_recycle_empty(); break;
        case CMD_RESTORE_RECYCLE: do_recycle_restore(); break;
        case CMD_SORT: show_sort_menu(btn_screen_bottom(CMD_SORT)); break;
        case CMD_VIEW: show_view_menu(btn_screen_bottom(CMD_VIEW)); break;
        case CMD_SETTINGS: show_settings_menu(btn_screen_bottom(CMD_SETTINGS)); break;
        case CMD_TERMINAL: shell_open_terminal(cur_tab().path); break;
        case CMD_DETAIL_PANE:
            show_detail_pane_ = !show_detail_pane_;
            layout();
            if (show_detail_pane_) request_preview_for_selection();
            InvalidateRect(hwnd_, nullptr, FALSE);
            break;
        case CMD_STATUS_DETAILS:
            if (!tabs_.empty() && is_disk_analyzer_view(cur_tab())) {
                navigate_back();
            } else {
                cur_tab().view_mode = ViewMode::Details;
                save_folder_view_preferences(cur_tab());
                icons_.clear_thumbnails();
                layout();
                InvalidateRect(hwnd_, nullptr, FALSE);
                schedule_idle_trim(500);
            }
            break;
        case CMD_STATUS_LARGE_ICONS:
            if (!tabs_.empty() && is_disk_analyzer_view(cur_tab())) {
                navigate_back();
            } else {
                set_icon_zoom_dip(ZOOM_DEFAULT_DIP, true);
            }
            break;
        case CMD_ZOOM_OUT:
            apply_zoom_steps(-1.0f);
            break;
        case CMD_ZOOM_RESET:
            reset_zoom();
            break;
        case CMD_ZOOM_IN:
            apply_zoom_steps(1.0f);
            break;
        case CMD_DISK_ANALYZER:
            if (!tabs_.empty() && is_disk_analyzer_view(cur_tab())) {
                if (cur_tab().history_pos > 0) navigate_back();
                else navigate_to(L"", true);
            } else {
                std::wstring tgt = (!tabs_.empty() && !cur_tab().path.empty() && !is_recycle_bin_view(cur_tab()))
                                   ? cur_tab().path : L"";
                open_disk_analyzer(tgt);
            }
            break;
    }
}

void ExplorerWindow::open_focused_item() {
    if (tabs_.empty()) return;
    auto& tab = cur_tab();
    int vi = tab.focus_index;
    if (vi < 0) {
        for (int i = 0; i < static_cast<int>(tab.selected.size()); ++i) {
            if (tab.selected[i]) { vi = i; break; }
        }
    }
    if (vi < 0) return;

    if (is_this_pc_view(tab)) {
        if (vi < static_cast<int>(known_folders_.size())) {
            navigate_to(known_folders_[vi].path, true);
        } else {
            int di = vi - static_cast<int>(known_folders_.size());
            if (di >= 0 && di < static_cast<int>(drives_.size())) {
                navigate_to(drives_[di].root, true);
            }
        }
        return;
    }

    if (vi >= static_cast<int>(tab.snapshot.view_indices.size())) return;
    if (tab.snapshot.is_recycle_bin) {
        uint32_t idx = tab.snapshot.view_indices[vi];
        if (idx < tab.snapshot.recycle_meta.size()) {
            shell_show_properties(hwnd_, { tab.snapshot.recycle_meta[idx].r_path });
        }
        return;
    }
    const FileEntry& e = tab.snapshot.entries[tab.snapshot.view_indices[vi]];
    std::wstring full = tab.snapshot.full_path_of(e);
    if (e.attributes & FILE_ATTRIBUTE_DIRECTORY) {
        navigate_to(full, true);
    } else if (classify_media_file(full) != MediaKind::None) {
        open_media_file(full);
    } else {
        shell_open_item(hwnd_, full);
    }
}

bool ExplorerWindow::open_media_file(const std::wstring& full_path) {
    if (classify_media_file(full_path) == MediaKind::None) return false;
    std::vector<std::wstring> playlist;
    int start_idx = -1;
    if (!tabs_.empty() && !is_this_pc_view(cur_tab()) && !is_disk_analyzer_view(cur_tab())) {
        const auto& snap = cur_tab().snapshot;
        playlist.reserve(snap.view_indices.size());
        for (uint32_t ei : snap.view_indices) {
            const auto& e = snap.entries[ei];
            if (e.attributes & FILE_ATTRIBUTE_DIRECTORY) continue;
            std::wstring p = snap.full_path_of(e);
            if (classify_media_file(p) != MediaKind::None) {
                if (start_idx < 0 && _wcsicmp(p.c_str(), full_path.c_str()) == 0) {
                    start_idx = static_cast<int>(playlist.size());
                }
                playlist.push_back(std::move(p));
            }
        }
    }
    if (start_idx < 0) {
        start_idx = static_cast<int>(playlist.size());
        playlist.push_back(full_path);
    }
    if (editing_rename_) commit_inline_rename(false);
    if (editing_address_) end_address_edit(false);
    if (!media_viewer_.open(std::move(playlist), start_idx, reduced_motion_)) return false;
    layout();
    InvalidateRect(hwnd_, nullptr, FALSE);
    return true;
}

void ExplorerWindow::set_media_fullscreen(bool fs) {
    if (!hwnd_ || media_viewer_.is_fullscreen() == fs) return;
    if (fs) {
        saved_fs_maximized_ = (IsZoomed(hwnd_) != FALSE);
        saved_fs_style_ = static_cast<DWORD>(GetWindowLongPtrW(hwnd_, GWL_STYLE));
        GetWindowRect(hwnd_, &saved_fs_rect_);
        MONITORINFO mi{};
        mi.cbSize = sizeof(mi);
        GetMonitorInfoW(MonitorFromWindow(hwnd_, MONITOR_DEFAULTTONEAREST), &mi);
        media_viewer_.set_fullscreen_state(true);
        SetWindowLongPtrW(hwnd_, GWL_STYLE,
                          (saved_fs_style_ & ~(WS_OVERLAPPEDWINDOW | WS_MAXIMIZE)) | WS_POPUP | WS_VISIBLE);
        SetWindowPos(hwnd_, HWND_TOP,
                     mi.rcMonitor.left, mi.rcMonitor.top,
                     mi.rcMonitor.right - mi.rcMonitor.left,
                     mi.rcMonitor.bottom - mi.rcMonitor.top,
                     SWP_FRAMECHANGED | SWP_NOOWNERZORDER);
    } else {
        media_viewer_.set_fullscreen_state(false);
        DWORD restore_style = saved_fs_style_
                            ? (saved_fs_style_ & ~WS_MAXIMIZE)
                            : (WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE);
        SetWindowLongPtrW(hwnd_, GWL_STYLE, restore_style);
        if (saved_fs_maximized_) {
            ShowWindow(hwnd_, SW_MAXIMIZE);
            SetWindowPos(hwnd_, nullptr, 0, 0, 0, 0,
                         SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOOWNERZORDER);
        } else {
            SetWindowPos(hwnd_, nullptr,
                         saved_fs_rect_.left, saved_fs_rect_.top,
                         saved_fs_rect_.right - saved_fs_rect_.left,
                         saved_fs_rect_.bottom - saved_fs_rect_.top,
                         SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOOWNERZORDER);
        }
    }
    layout();
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::begin_inline_rename() {
    if (tabs_.empty() || is_this_pc_view(cur_tab()) || !hwnd_rename_edit_) return;
    int vi = -1;
    for (int i = 0; i < static_cast<int>(cur_tab().selected.size()); ++i) {
        if (cur_tab().selected[i]) { vi = i; break; }
    }
    if (vi < 0 || vi >= static_cast<int>(cur_tab().snapshot.view_indices.size())) return;

    ensure_visible(vi);
    const FileEntry& e = cur_tab().snapshot.entries[cur_tab().snapshot.view_indices[vi]];
    std::wstring name(cur_tab().snapshot.name_of(e));
    RECT ir = list_item_rect(vi);
    auto S = [&](int px) { return dpi_scale(px, dpi_); };

    if (cur_tab().view_mode == ViewMode::Details) {
        ir.left = rc_list_.left + S(32);
        ir.right = std::min(rc_list_.right - S(20), rc_list_.left + S(col_w_[0]) + S(4));
    } else if (cur_tab().view_mode != ViewMode::List) {
        ir.top = ir.bottom - S(28);
    }

    editing_rename_ = true;
    rename_start_tick_ = GetTickCount64();
    rename_vis_index_ = vi;
    SetWindowTextW(hwnd_rename_edit_, name.c_str());
    MoveWindow(hwnd_rename_edit_, ir.left, ir.top + 1, std::max(S(80), static_cast<int>(ir.right - ir.left)),
               std::max(S(22), static_cast<int>(ir.bottom - ir.top - 2)), TRUE);
    ShowWindow(hwnd_rename_edit_, SW_SHOW);
    SetForegroundWindow(hwnd_);
    SetFocus(hwnd_rename_edit_);

    // Select filename stem without extension, matching Windows File Explorer.
    size_t sel_end = name.size();
    if (!(e.attributes & FILE_ATTRIBUTE_DIRECTORY)) {
        size_t dot = name.find_last_of(L'.');
        if (dot != std::wstring::npos && dot > 0) sel_end = dot;
    }
    SendMessageW(hwnd_rename_edit_, EM_SETSEL, 0, static_cast<LPARAM>(sel_end));
}

void ExplorerWindow::commit_inline_rename(bool commit) {
    if (!editing_rename_) return;
    editing_rename_ = false;
    ShowWindow(hwnd_rename_edit_, SW_HIDE);

    int vi = rename_vis_index_;
    rename_vis_index_ = -1;
    SetFocus(hwnd_);

    auto flush_deferred = [&]() {
        if (deferred_dir_refresh_) {
            deferred_dir_refresh_ = false;
            refresh_current(true);
        }
    };

    if (!commit || vi < 0 || tabs_.empty() || vi >= static_cast<int>(cur_tab().snapshot.view_indices.size())) {
        flush_deferred();
        return;
    }
    int len = GetWindowTextLengthW(hwnd_rename_edit_);
    if (len <= 0) { flush_deferred(); return; }
    std::wstring new_name(len, L'\0');
    GetWindowTextW(hwnd_rename_edit_, new_name.data(), len + 1);

    const FileEntry& e = cur_tab().snapshot.entries[cur_tab().snapshot.view_indices[vi]];
    std::wstring old_name(cur_tab().snapshot.name_of(e));
    if (new_name == old_name) { flush_deferred(); return; }

    std::wstring full = cur_tab().snapshot.full_path_of(e);
    if (shell_file_rename(hwnd_, full, new_name)) {
        deferred_dir_refresh_ = false;
        refresh_current(false);
        for (int i = 0; i < static_cast<int>(cur_tab().snapshot.view_indices.size()); ++i) {
            const auto& entry = cur_tab().snapshot.entries[cur_tab().snapshot.view_indices[i]];
            if (_wcsicmp(std::wstring(cur_tab().snapshot.name_of(entry)).c_str(), new_name.c_str()) == 0) {
                select_single(i);
                ensure_visible(i);
                break;
            }
        }
        InvalidateRect(hwnd_, nullptr, FALSE);
    }
}

void ExplorerWindow::begin_address_edit() {
    if (!hwnd_addr_edit_ || tabs_.empty()) return;
    editing_address_ = true;
    std::wstring txt = cur_tab().path.empty() ? L"This PC" : cur_tab().path;
    SetWindowTextW(hwnd_addr_edit_, txt.c_str());
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    int eh = S(18);
    int ey = rc_addr_.top + ((rc_addr_.bottom - rc_addr_.top) - eh) / 2;
    MoveWindow(hwnd_addr_edit_, rc_addr_.left + S(28), ey,
               std::max(20, static_cast<int>((rc_addr_.right - rc_addr_.left) - S(34))), eh, TRUE);
    ShowWindow(hwnd_addr_edit_, SW_SHOW);
    SetFocus(hwnd_addr_edit_);
    SendMessageW(hwnd_addr_edit_, EM_SETSEL, 0, -1);
    InvalidateRect(hwnd_, &rc_navbar_, FALSE);
}

void ExplorerWindow::end_address_edit(bool commit) {
    if (!editing_address_) return;
    editing_address_ = false;
    ShowWindow(hwnd_addr_edit_, SW_HIDE);
    if (commit) {
        int len = GetWindowTextLengthW(hwnd_addr_edit_);
        std::wstring raw(len, L'\0');
        if (len > 0) GetWindowTextW(hwnd_addr_edit_, raw.data(), len + 1);
        std::wstring target = expand_user_path(raw);
        if (target.empty()) {
            navigate_to(L"", true);
        } else {
            DWORD attrs = GetFileAttributesW(target.c_str());
            if (attrs != INVALID_FILE_ATTRIBUTES && !(attrs & FILE_ATTRIBUTE_DIRECTORY)) {
                shell_open_item(hwnd_, target);
            } else {
                navigate_to(target, true);
            }
        }
    }
    SetFocus(hwnd_);
    InvalidateRect(hwnd_, &rc_navbar_, FALSE);
}

void ExplorerWindow::begin_search_focus() {
    if (!hwnd_search_edit_) return;
    if (!mft_.is_ready() && !mft_.is_building()) {
        mft_.start_background_build(hwnd_);
    }
    SetFocus(hwnd_search_edit_);
    SendMessageW(hwnd_search_edit_, EM_SETSEL, 0, -1);
    InvalidateRect(hwnd_, &rc_navbar_, FALSE);
}

void ExplorerWindow::on_search_text_changed() {
    if (tabs_.empty() || !hwnd_search_edit_) return;
    int len = GetWindowTextLengthW(hwnd_search_edit_);
    std::wstring q(len, L'\0');
    if (len > 0) GetWindowTextW(hwnd_search_edit_, q.data(), len + 1);

    auto& tab = cur_tab();
    if (tab.filter_text == q) return;
    tab.filter_text = std::move(q);

    if (is_disk_analyzer_view(tab)) {
        disk_scroll_y_ = 0;
        rebuild_disk_rows();
        InvalidateRect(hwnd_, &rc_navbar_, FALSE);
        InvalidateRect(hwnd_, &rc_content_, FALSE);
        return;
    }

    if (tab.filter_text.empty()) {
        cancel_deep_search();
        if (mft_.is_ready() && hwnd_) {
            SetTimer(hwnd_, MFT_RECLAIM_TIMER_ID, 60000, nullptr);
        }
        if (tab.deep_search_active) {
            tab.deep_search_active = false;
            tab.snapshot.is_search_result = false;
            tab.search_matches = 0;
            refresh_current(false);
            return;
        }
        if (!tab.path.empty()) {
            tab.scroll_y = 0;
            apply_sort_and_filter();
        }
        layout();
        InvalidateRect(hwnd_, nullptr, FALSE);
        return;
    }

    if (hwnd_) KillTimer(hwnd_, MFT_RECLAIM_TIMER_ID);
    if (!mft_.is_ready() && !mft_.is_building()) {
        mft_.start_background_build(hwnd_);
    }

    // Use the in-memory NTFS MFT index for instant (< 10 ms) live search on This PC and NTFS folders.
    if (mft_.is_ready()) {
        run_instant_mft_search();
        return;
    }

    if (tab.path.empty()) {
        // Fallback while MFT builds or on non-admin sessions: parallel NtQuery across drives on 2+ chars.
        if (tab.filter_text.size() >= 2) {
            start_deep_search();
        } else {
            InvalidateRect(hwnd_, &rc_navbar_, FALSE);
            InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
        }
        return;
    }

    if (tab.deep_search_active) {
        cancel_deep_search();
        tab.deep_search_active = false;
        tab.snapshot.is_search_result = false;
        nt_enumerate_directory(tab.path, show_hidden_, tab.snapshot);
        icons_.populate_fast(tab.snapshot);
    }

    tab.scroll_y = 0;
    apply_sort_and_filter();
    InvalidateRect(hwnd_, &rc_navbar_, FALSE);
    InvalidateRect(hwnd_, &rc_content_, FALSE);
    InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
}

void ExplorerWindow::run_instant_mft_search() {
    if (tabs_.empty() || cur_tab().filter_text.empty() || !mft_.is_ready()) return;
    cancel_deep_search();

    auto& tab = cur_tab();
    auto report = mft_.search(tab.filter_text, tab.path, show_hidden_, 1500);

    tab.deep_searching = false;
    tab.deep_search_active = true;
    tab.search_matches = report.total_matches;
    tab.scroll_y = 0;
    tab.focus_index = -1;
    tab.anchor_index = -1;

    auto& snap = tab.snapshot;
    snap.arena.clear();
    snap.entries.clear();
    snap.view_indices.clear();
    snap.error_code = ERROR_SUCCESS;
    snap.error_message.clear();
    snap.is_search_result = true;
    snap.enum_ms = report.query_ms;

    snap.entries.reserve(report.hits.size());
    snap.arena.reserve(report.hits.size() * 64);

    for (const auto& h : report.hits) {
        uint32_t dir_off = static_cast<uint32_t>(snap.arena.size());
        snap.arena.insert(snap.arena.end(), h.parent_dir.begin(), h.parent_dir.end());
        snap.arena.push_back(L'\0');

        uint32_t name_off = static_cast<uint32_t>(snap.arena.size());
        snap.arena.insert(snap.arena.end(), h.name.begin(), h.name.end());
        snap.arena.push_back(L'\0');

        uint16_t len16 = static_cast<uint16_t>(std::min<size_t>(h.name.size(), 0xFFFF));
        uint16_t ext_off = len16;
        if (!h.is_dir) {
            size_t dot = h.name.find_last_of(L'.');
            if (dot != std::wstring::npos && dot > 0 && dot < len16) ext_off = static_cast<uint16_t>(dot);
        }

        FileEntry e{};
        e.name_offset = name_off;
        e.name_len = len16;
        e.ext_offset = ext_off;
        e.attributes = (h.is_dir ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_NORMAL) |
                       (h.is_hidden ? FILE_ATTRIBUTE_HIDDEN : 0);
        e.icon_index = -1;
        e.dir_offset = dir_off;
        e.dir_len = static_cast<uint16_t>(std::min<size_t>(h.parent_dir.size(), 0xFFFF));
        snap.entries.push_back(e);
    }

    icons_.populate_fast(snap);
    apply_sort_and_filter();
    layout();
    queue_visible_icons();
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::start_deep_search() {
    if (tabs_.empty() || cur_tab().filter_text.empty()) return;
    if (mft_.is_ready()) {
        run_instant_mft_search();
        return;
    }
    cancel_deep_search();

    auto& tab = cur_tab();
    tab.deep_searching = true;
    tab.deep_search_active = true;
    tab.search_matches = 0;
    tab.snapshot.arena.clear();
    tab.snapshot.entries.clear();
    tab.snapshot.view_indices.clear();
    tab.snapshot.error_code = ERROR_SUCCESS;
    tab.snapshot.error_message.clear();
    tab.snapshot.is_search_result = true;
    tab.selected.clear();
    tab.scroll_y = 0;

    uint64_t tok = ++search_token_;
    std::vector<std::wstring> roots;
    if (!tab.path.empty()) {
        roots.push_back(tab.path);
    } else {
        // Prioritize User known folders first so common searches return hits in milliseconds.
        for (const auto& kf : known_folders_) {
            if (!kf.path.empty()) roots.push_back(kf.path);
        }
        for (const auto& d : drives_) {
            if (d.ready) roots.push_back(d.root);
        }
    }
    std::wstring query = tab.filter_text;
    bool hidden = show_hidden_;

    search_thread_ = std::thread([this, roots = std::move(roots), query, hidden, tok]() {
        set_current_thread_eco_qos();
        ULONGLONG last_flush = GetTickCount64();
        std::vector<PendingMatch> local;
        local.reserve(64);

        auto flush = [&]() {
            if (local.empty()) return;
            {
                std::lock_guard<std::mutex> lk(search_mutex_);
                pending_matches_.insert(pending_matches_.end(),
                                        std::make_move_iterator(local.begin()),
                                        std::make_move_iterator(local.end()));
            }
            local.clear();
            PostMessageW(hwnd_, WM_APP_SEARCH_BATCH, static_cast<WPARAM>(tok), 0);
        };

        for (const auto& root : roots) {
            if (search_token_.load(std::memory_order_relaxed) != tok) break;
            nt_recursive_search(root, query, hidden, search_token_, tok,
                [&](const std::wstring& parent_dir, std::wstring_view name, uint32_t attrs,
                    uint64_t size, int64_t wt, int64_t ct) {
                    local.push_back({ parent_dir, std::wstring(name), attrs, size, wt, ct });
                    ULONGLONG now = GetTickCount64();
                    if (local.size() >= 64 || (now - last_flush) >= 40) {
                        last_flush = now;
                        flush();
                    }
                });
        }
        flush();
        PostMessageW(hwnd_, WM_APP_SEARCH_DONE, static_cast<WPARAM>(tok), 0);
    });

    layout();
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::cancel_deep_search() {
    ++search_token_;
    if (search_thread_.joinable()) search_thread_.join();
    {
        std::lock_guard<std::mutex> lk(search_mutex_);
        pending_matches_.clear();
    }
    if (!tabs_.empty()) cur_tab().deep_searching = false;
}

void ExplorerWindow::show_new_menu(POINT screen_pt) {
    std::vector<LiquidMenuItem> items = {
        { 1, L"Folder", L"Ctrl+Shift+N", Icons::NewFolder, false, true, false },
        { 2, L"Text Document", L"", Icons::Document, false, true, false }
    };
    UINT cmd = show_liquid_popup_menu(hwnd_, screen_pt, items, theme_, dpi_, reduced_motion_);
    if (cmd == 1) do_create_folder();
    else if (cmd == 2) do_create_text_file();
}

void ExplorerWindow::show_sort_menu(POINT screen_pt) {
    auto& tab = cur_tab();
    std::vector<LiquidMenuItem> items = {
        { 1, L"Name", L"", 0, tab.sort_col == SortColumn::Name, true, false },
        { 2, L"Date modified", L"", 0, tab.sort_col == SortColumn::DateModified, true, false },
        { 3, L"Type", L"", 0, tab.sort_col == SortColumn::Type, true, false },
        { 4, L"Size", L"", 0, tab.sort_col == SortColumn::Size, true, false },
        { 0, L"", L"", 0, false, false, true },
        { 10, L"Ascending", L"", 0, tab.sort_asc, true, false },
        { 11, L"Descending", L"", 0, !tab.sort_asc, true, false }
    };

    UINT cmd = show_liquid_popup_menu(hwnd_, screen_pt, items, theme_, dpi_, reduced_motion_);
    if (cmd >= 1 && cmd <= 4) {
        SortColumn target = static_cast<SortColumn>(cmd - 1);
        if (tab.sort_col != target) {
            tab.sort_col = target;
            bool newest_first = (target == SortColumn::Size) ||
                                (!tab.snapshot.is_recycle_bin && target == SortColumn::DateModified) ||
                                (tab.snapshot.is_recycle_bin && target == SortColumn::Type);
            tab.sort_asc = !newest_first;
        }
    } else if (cmd == 10) tab.sort_asc = true;
    else if (cmd == 11) tab.sort_asc = false;
    else return;

    apply_sort_and_filter();
    InvalidateRect(hwnd_, &rc_content_, FALSE);
    InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
}

void ExplorerWindow::show_view_menu(POINT screen_pt) {
    auto& tab = cur_tab();
    bool in_disk = is_disk_analyzer_view(tab);
    std::vector<LiquidMenuItem> items = {
        { 1, L"Extra large icons", L"", Icons::ViewGrid, !in_disk && tab.view_mode == ViewMode::ExtraLargeIcons, true, false },
        { 2, L"Large icons", L"", Icons::ViewGrid, !in_disk && tab.view_mode == ViewMode::LargeIcons, true, false },
        { 3, L"Medium icons", L"", Icons::ViewGrid, !in_disk && tab.view_mode == ViewMode::MediumIcons, true, false },
        { 4, L"List", L"", Icons::ViewDetails, !in_disk && tab.view_mode == ViewMode::List, true, false },
        { 5, L"Details", L"", Icons::ViewDetails, !in_disk && tab.view_mode == ViewMode::Details, true, false },
        { 0, L"", L"", 0, false, false, true },
        { 10, L"Hidden items", L"Ctrl+H", 0, show_hidden_, true, false },
        { 11, L"File name extensions", L"", 0, show_extensions_, true, false },
        { 12, L"Details pane", L"Alt+P", Icons::InfoPane, show_detail_pane_, true, false },
        { 13, L"Disk Space Analyzer (WizTree)", L"Ctrl+Shift+D", Icons::Storage, in_disk, true, false },
        { 14, L"Liquid animations", L"", Icons::Theme, liquid_anim_enabled_, true, false },
        { 0, L"", L"", 0, false, false, true },
        { 20, L"Theme: Default", L"", Icons::Theme, theme_pref_ == ThemePreference::Default, true, false },
        { 21, L"Theme: Dark", L"", Icons::Theme, theme_pref_ == ThemePreference::Dark, true, false },
        { 22, L"Theme: Light", L"", Icons::Theme, theme_pref_ == ThemePreference::Light, true, false }
    };

    UINT cmd = show_liquid_popup_menu(hwnd_, screen_pt, items, theme_, dpi_, reduced_motion_);
    switch (cmd) {
        case 1:
            if (in_disk && cur_tab().history_pos > 0) navigate_back();
            set_icon_zoom_dip(156.0f, true);
            return;
        case 2:
            if (in_disk && cur_tab().history_pos > 0) navigate_back();
            set_icon_zoom_dip(96.0f, true);
            return;
        case 3:
            if (in_disk && cur_tab().history_pos > 0) navigate_back();
            set_icon_zoom_dip(52.0f, true);
            return;
        case 4: tab.view_mode = ViewMode::List; icons_.clear_thumbnails(); schedule_idle_trim(500); save_folder_view_preferences(tab); break;
        case 5: tab.view_mode = ViewMode::Details; icons_.clear_thumbnails(); schedule_idle_trim(500); save_folder_view_preferences(tab); break;
        case 10: show_hidden_ = !show_hidden_; refresh_current(true); return;
        case 11: show_extensions_ = !show_extensions_; break;
        case 12: show_detail_pane_ = !show_detail_pane_; if (show_detail_pane_) request_preview_for_selection(); break;
        case 13: execute_command(CMD_DISK_ANALYZER); return;
        case 14: set_liquid_animations(!liquid_anim_enabled_, true); return;
        case 20: set_theme_preference(ThemePreference::Default); return;
        case 21: set_theme_preference(ThemePreference::Dark); return;
        case 22: set_theme_preference(ThemePreference::Light); return;
        default: return;
    }
    if (in_disk && cmd >= 1 && cmd <= 5) {
        if (cur_tab().history_pos > 0) navigate_back();
    }
    layout();
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::persist_sidebar_preferences() const {
    const DWORD width = static_cast<DWORD>(std::clamp(sidebar_w_, 140, 420));
    const DWORD scroll = static_cast<DWORD>(std::clamp(sidebar_scroll_y_, 0, 1000000));
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"SidebarWidth", REG_DWORD, &width, sizeof(width));
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"SidebarScrollY", REG_DWORD, &scroll, sizeof(scroll));
}

void ExplorerWindow::apply_window_transparency() {
    if (!hwnd_) return;
    // The tab bar, command bar, address/search fields and sidebar are painted from
    // the selected material by the Rust compositor in material_surface_color().
    // No DWM backdrop attribute or layered-window alpha is applied to the HWND, so
    // text, icons and native edit controls remain fully opaque and theme-correct.
    InvalidateRect(hwnd_, &rc_tabbar_, FALSE);
    InvalidateRect(hwnd_, &rc_navbar_, FALSE);
    InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
    InvalidateRect(hwnd_, &rc_sidebar_, FALSE);
    InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
}

void ExplorerWindow::open_settings_tab() {
    if (hwnd_ == nullptr) return;
    for (int i = 0; i < static_cast<int>(tabs_.size()); ++i) {
        if (tabs_[i].settings_view) { switch_tab(i); return; }
    }
    TabState tab;
    tab.settings_view = true;
    tab.title = L"Settings";
    tab.path.clear();
    tab.icon_index = -1;
    tabs_.push_back(std::move(tab));
    active_tab_ = static_cast<int>(tabs_.size()) - 1;
    settings_scroll_y_ = 0;
    watcher_.watch(L"");
    if (hwnd_search_edit_) SetWindowTextW(hwnd_search_edit_, L"");
    SetWindowTextW(hwnd_, L"Settings - MyExplorer");
    layout();
    save_session_state();
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::paint_settings_page(HDC hdc) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    settings_hits_.clear();
    SetBkMode(hdc, TRANSPARENT);

    const int left = rc_content_.left + S(28);
    const int right = rc_content_.right - S(28);
    const int width = std::max(S(260), std::min(S(820), right - left));
    int y = rc_content_.top + S(24);

    RECT title_rc{ left, y, left + width, y + S(36) };
    draw_text_clipped(hdc, font_ui_bold_, L"Settings", title_rc, theme_.text_primary, DT_LEFT | DT_VCENTER);
    y += S(38);
    RECT subtitle_rc{ left, y, left + width, y + S(24) };
    draw_text_clipped(hdc, font_ui_small_, L"Personalize MyExplorer with the Windows 11 Fluent design language.",
                      subtitle_rc, theme_.text_secondary, DT_LEFT | DT_VCENTER);
    y += S(30);

    const wchar_t* category_labels[] = { L"Appearance", L"Themes", L"Fonts", L"Behavior" };
    const int category_count = 4;
    const int category_gap = S(8);
    const int category_w = std::max(S(78), (width - category_gap * (category_count - 1)) / category_count);
    for (int i = 0; i < category_count; ++i) {
        RECT tab{ left + i * (category_w + category_gap), y,
                  left + i * (category_w + category_gap) + category_w, y + S(34) };
        const bool active = settings_category_ == i;
        draw_round_box(hdc, tab, S(9), active ? theme_.selected_bg : theme_.input_bg,
                       active ? theme_.accent : theme_.border_subtle, true);
        draw_text_clipped(hdc, font_ui_small_, category_labels[i], tab, theme_.text_primary, DT_CENTER | DT_VCENTER);
        settings_hits_.push_back({ 100 + i, tab });
    }
    y += S(48);
    const int body_top = y;
    RECT body_view{ left, body_top, right - S(14), rc_content_.bottom };
    const int body_save = SaveDC(hdc);
    IntersectClipRect(hdc, body_view.left, body_view.top, body_view.right, body_view.bottom);
    y -= settings_scroll_y_;

    auto heading = [&](const wchar_t* label) {
        RECT hr{ left + S(2), y, left + width, y + S(24) };
        draw_text_clipped(hdc, font_ui_bold_, label, hr, theme_.text_primary, DT_LEFT | DT_VCENTER);
        y += S(28);
    };
    auto add_hit = [&](int id, const RECT& rc) {
        RECT clipped{};
        if (IntersectRect(&clipped, &rc, &body_view)) settings_hits_.push_back({ id, clipped });
    };
    auto card = [&](int id, const wchar_t* name, const std::wstring& detail,
                    const std::wstring& value, bool active = false) {
        RECT cr{ left, y, left + width, y + S(62) };
        draw_round_box(hdc, cr, S(11), active ? theme_.selected_unfocused_bg : theme_.header_bg,
                       active ? theme_.accent : theme_.border_subtle, true);
        RECT nr{ cr.left + S(16), cr.top + S(7), cr.left + width / 2, cr.top + S(32) };
        RECT dr{ cr.left + S(16), cr.top + S(32), cr.left + width - S(190), cr.bottom - S(5) };
        draw_text_clipped(hdc, font_ui_, name, nr, theme_.text_primary, DT_LEFT | DT_VCENTER);
        draw_text_clipped(hdc, font_ui_small_, detail, dr, theme_.text_secondary, DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS);
        RECT vr{ cr.right - S(180), cr.top + S(13), cr.right - S(14), cr.bottom - S(13) };
        draw_round_box(hdc, vr, S(9), active ? theme_.selected_bg : theme_.input_bg,
                       active ? theme_.accent : theme_.border_subtle, true);
        draw_text_clipped(hdc, font_ui_, value, vr, theme_.text_primary, DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS);
        add_hit(id, cr);
        y += S(70);
    };
    auto choice_grid = [&](const wchar_t* label, const wchar_t* detail,
                           const wchar_t* const* labels, const int* ids, int count,
                           int selected, int columns) {
        RECT label_rc{ left + S(2), y, left + width, y + S(22) };
        draw_text_clipped(hdc, font_ui_, label, label_rc, theme_.text_primary, DT_LEFT | DT_VCENTER);
        y += S(22);
        if (detail && *detail) {
            RECT detail_rc{ left + S(2), y, left + width, y + S(18) };
            draw_text_clipped(hdc, font_ui_small_, detail, detail_rc, theme_.text_secondary, DT_LEFT | DT_VCENTER);
            y += S(20);
        }
        columns = std::clamp(columns, 1, count);
        const int gap = S(8);
        const int chip_w = std::max(S(48), (width - gap * (columns - 1)) / columns);
        for (int i = 0; i < count; ++i) {
            const int row = i / columns;
            const int col = i % columns;
            RECT chip{ left + col * (chip_w + gap), y + row * S(42),
                       left + col * (chip_w + gap) + chip_w, y + row * S(42) + S(34) };
            const bool active = ids[i] == selected;
            draw_round_box(hdc, chip, S(9), active ? theme_.selected_bg : theme_.input_bg,
                           active ? theme_.accent : theme_.border_subtle, true);
            draw_text_clipped(hdc, font_ui_small_, labels[i], chip, theme_.text_primary, DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS);
            add_hit(ids[i], chip);
        }
        y += ((count + columns - 1) / columns) * S(42) + S(2);
    };

    if (settings_category_ == 1) {
    heading(L"Themes");
    {
        RECT cr{ left, y, left + width, y + S(74) };
        draw_round_box(hdc, cr, S(11), theme_.header_bg, theme_.border_subtle, true);
        RECT name{ cr.left + S(16), cr.top + S(7), cr.left + S(190), cr.top + S(34) };
        RECT detail{ cr.left + S(16), cr.top + S(36), cr.left + S(190), cr.bottom - S(4) };
        draw_text_clipped(hdc, font_ui_, L"Theme", name, theme_.text_primary, DT_LEFT | DT_VCENTER);
        draw_text_clipped(hdc, font_ui_small_, L"Choose one of three fixed schemes; none follows Windows automatically", detail, theme_.text_secondary, DT_LEFT | DT_VCENTER);
        const wchar_t* labels[] = { L"Default", L"Dark", L"Light" };
        const int ids[] = { 1, 2, 3 };
        int chip_w = S(94), gap = S(8);
        int x = cr.right - (chip_w * 3 + gap * 2) - S(14);
        for (int i = 0; i < 3; ++i) {
            RECT chip{ x + i * (chip_w + gap), cr.top + S(19), x + i * (chip_w + gap) + chip_w, cr.top + S(55) };
            bool selected = static_cast<int>(theme_pref_) == i;
            draw_round_box(hdc, chip, S(9), selected ? theme_.selected_bg : theme_.input_bg,
                           selected ? theme_.accent : theme_.border_subtle, true);
            draw_text_clipped(hdc, font_ui_small_, labels[i], chip, theme_.text_primary, DT_CENTER | DT_VCENTER);
            add_hit(ids[i], chip);
        }
        y += S(82);
    }
    }
    if (settings_category_ == 0) {
    heading(L"Appearance");
    static const wchar_t* material_labels[] = { L"Solid", L"Glass", L"Acrylic" };
    static const int material_ids[] = { 40, 41, 42 };
    choice_grid(L"Surface material", L"Software-rendered surface tint; not desktop-background blur",
                material_labels, material_ids, 3, 40 + static_cast<int>(surface_material_), 3);

    card(5, L"Top bar surface tint", L"Apply the selected material to tabs and toolbar", transparent_topbar_ ? L"On" : L"Off", transparent_topbar_);
    card(6, L"Sidebar surface tint", L"Apply the selected material to navigation", transparent_sidebar_ ? L"On" : L"Off", transparent_sidebar_);

    static const wchar_t* strength_labels[] = { L"Subtle", L"Balanced", L"Strong" };
    static const int strength_ids[] = { 43, 44, 45 };
    choice_grid(L"Material strength", L"Choose the tint intensity", strength_labels, strength_ids, 3, 42 + material_strength_, 3);

    static const wchar_t* accent_names[] = { L"Blue", L"Cyan", L"Green", L"Purple", L"Red", L"Orange", L"Ocean", L"Gray" };
    static const COLORREF accent_values[] = { RGB(0,120,212), RGB(0,153,188), RGB(16,124,16), RGB(136,23,152), RGB(196,43,28), RGB(202,80,16), RGB(0,99,177), RGB(102,102,102) };
    RECT accent_title{ left + S(2), y, left + width, y + S(22) };
    draw_text_clipped(hdc, font_ui_, L"Accent color", accent_title, theme_.text_primary, DT_LEFT | DT_VCENTER);
    y += S(26);
    const int swatch_gap = S(8);
    const int swatch_w = std::max(S(28), (width - swatch_gap * 7) / 8);
    for (int i = 0; i < 8; ++i) {
        const int x = left + i * (swatch_w + swatch_gap);
        RECT swatch{ x, y, x + swatch_w, y + S(28) };
        const bool active = i == accent_color_index_;
        draw_round_box(hdc, swatch, S(8), accent_values[i], active ? theme_.text_primary : theme_.border_subtle, true);
        add_hit(30 + i, swatch);
        RECT caption{ x - S(2), swatch.bottom + S(2), x + swatch_w + S(2), swatch.bottom + S(18) };
        draw_text_clipped(hdc, font_ui_small_, accent_names[i], caption, theme_.text_secondary, DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS);
    }
    y += S(48);

    static const wchar_t* corner_labels[] = { L"Default", L"Rounded", L"Square" };
    static const int corner_ids[] = { 50, 51, 52 };
    choice_grid(L"Window and control corners", L"Default follows the platform; Rounded and Square override it",
                corner_labels, corner_ids, 3, 50 + corner_style_, 3);
    }

    if (settings_category_ == 2) {
    heading(L"Typography");
    static const wchar_t* font_faces[] = { L"Segoe UI", L"Segoe UI Variable", L"Aptos", L"Arial", L"Tahoma" };
    static const int font_face_ids[] = { 60, 61, 62, 63, 64 };
    int selected_font_id = 60;
    for (int i = 0; i < 5; ++i) {
        const wchar_t* actual_face = i == 1 ? L"Segoe UI Variable Text" : font_faces[i];
        if (_wcsicmp(font_face_.c_str(), actual_face) == 0) { selected_font_id = font_face_ids[i]; break; }
    }
    choice_grid(L"Font family", L"Choose the typeface used across the Explorer interface",
                font_faces, font_face_ids, 5, selected_font_id, 3);

    static const wchar_t* smoothing_labels[] = { L"ClearType", L"Antialiased", L"Off" };
    static const int smoothing_ids[] = { 65, 66, 67 };
    const int selected_smoothing_id = font_quality_ == CLEARTYPE_QUALITY ? 65
                                    : font_quality_ == ANTIALIASED_QUALITY ? 66 : 67;
    choice_grid(L"Font smoothing", L"Choose edge rendering for text", smoothing_labels, smoothing_ids, 3, selected_smoothing_id, 3);

    static const wchar_t* rounded_labels[] = { L"Standard", L"Rounded" };
    static const int rounded_ids[] = { 68, 69 };
    choice_grid(L"Font style", L"Rounded uses the Windows Variable Display face when available",
                rounded_labels, rounded_ids, 2, rounded_font_ ? 69 : 68, 2);

    static const wchar_t* size_labels[] = { L"90%", L"100%", L"110%", L"120%", L"130%" };
    static const int size_ids[] = { 70, 71, 72, 73, 74 };
    const int selected_size_id = 70 + std::clamp((font_size_percent_ - 90) / 10, 0, 4);
    choice_grid(L"Interface font scale", L"Scales text and controls throughout MyExplorer",
                size_labels, size_ids, 5, selected_size_id, 3);
    {
        RECT preview{ left, y, left + width, y + S(92) };
        draw_round_box(hdc, preview, S(11), theme_.header_bg, theme_.border_subtle, true);
        RECT preview_label{ preview.left + S(14), preview.top + S(6), preview.right - S(14), preview.top + S(26) };
        RECT preview_sample{ preview.left + S(14), preview.top + S(27), preview.right - S(14), preview.top + S(61) };
        RECT preview_meta{ preview.left + S(14), preview.top + S(62), preview.right - S(14), preview.bottom - S(4) };
        draw_text_clipped(hdc, font_ui_small_, L"Live type specimen · regular / semibold / numerals", preview_label, theme_.text_secondary, DT_LEFT | DT_VCENTER);
        draw_text_clipped(hdc, font_ui_bold_, L"Aa  The quick brown fox  0123456789", preview_sample, theme_.text_primary, DT_LEFT | DT_VCENTER);
        draw_text_clipped(hdc, font_ui_small_, font_face_ + L"  ·  " + std::to_wstring(font_size_percent_) + L"%  ·  Smooth text preview", preview_meta, theme_.text_secondary, DT_LEFT | DT_VCENTER);
        y += S(100);
    }
    }

    if (settings_category_ == 3) {
    heading(L"Context menu");
    card(12, L"Menu width", L"Resize the custom rounded context menu", std::to_wstring(context_menu_width_percent_) + L"%");
    card(13, L"Menu font size", L"Change context menu label and row sizing", std::to_wstring(context_menu_font_percent_) + L"%");

    heading(L"Behavior and persistence");
    card(14, L"Continue last session", L"Restore open folder tabs after restarting", continue_last_session_ ? L"On" : L"Off", continue_last_session_);
    card(15, L"Liquid animations", L"Enable or disable animated Fluent hover effects", liquid_anim_enabled_ ? L"On" : L"Off", liquid_anim_enabled_);

    heading(L"Windows integration");
    const bool is_default_file_manager = is_myexplorer_default_handler();
    card(16, L"Default file manager",
         L"Use MyExplorer for folder and drive open requests; Windows-owned surfaces may still use Explorer",
         is_default_file_manager ? L"MyExplorer (On)" : L"Not MyExplorer", is_default_file_manager);
    }

    const int virtual_bottom = y + settings_scroll_y_ + S(8);
    const int body_h = std::max(1, static_cast<int>(body_view.bottom - body_view.top));
    const int content_h = std::max(0, virtual_bottom - body_top);
    settings_scroll_max_ = std::max(0, content_h - body_h);
    const int clamped = std::clamp(settings_scroll_y_, 0, settings_scroll_max_);
    if (clamped != settings_scroll_y_) {
        settings_scroll_y_ = clamped;
        InvalidateRect(hwnd_, &rc_content_, FALSE);
    }
    RestoreDC(hdc, body_save);

    rc_settings_scroll_track_ = {};
    rc_settings_scroll_thumb_ = {};
    if (settings_scroll_max_ > 0) {
        RECT track{ rc_content_.right - S(16), body_top + S(2),
                    rc_content_.right - S(4), rc_content_.bottom - S(6) };
        const int track_h = std::max(1, static_cast<int>(track.bottom - track.top));
        const int total_h = body_h + settings_scroll_max_;
        const int thumb_h = std::clamp(MulDiv(body_h, track_h, std::max(1, total_h)), S(30), track_h);
        const int thumb_range = std::max(0, track_h - thumb_h);
        const int thumb_y = track.top + (settings_scroll_max_ ? MulDiv(thumb_range, settings_scroll_y_, settings_scroll_max_) : 0);
        RECT thumb{ track.left, thumb_y, track.right, thumb_y + thumb_h };
        HBRUSH track_brush = CreateSolidBrush(theme_.border_subtle);
        FillRect(hdc, &track, track_brush);
        DeleteObject(track_brush);
        draw_round_box(hdc, thumb, S(6), theme_.text_secondary, theme_.text_secondary, false);
        rc_settings_scroll_track_ = track;
        rc_settings_scroll_thumb_ = thumb;
    }

}

void ExplorerWindow::activate_settings_control(int id) {
    DWORD value = 0;
    if (id >= 100 && id <= 103) {
        settings_category_ = id - 100;
        settings_scroll_y_ = 0;
        value = static_cast<DWORD>(settings_category_);
        RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"SettingsCategory", REG_DWORD, &value, sizeof(value));
        value = static_cast<DWORD>(settings_scroll_y_);
        RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"SettingsScrollY", REG_DWORD, &value, sizeof(value));
        InvalidateRect(hwnd_, &rc_content_, FALSE);
        return;
    }
    switch (id) {
        case 1: set_theme_preference(ThemePreference::Default); return;
        case 2: set_theme_preference(ThemePreference::Dark); return;
        case 3: set_theme_preference(ThemePreference::Light); return;
        case 5: transparent_topbar_ = !transparent_topbar_; apply_window_transparency(); break;
        case 6: transparent_sidebar_ = !transparent_sidebar_; apply_window_transparency(); break;
        case 7: material_strength_ = material_strength_ % 3 + 1; break;
        case 60: font_face_ = L"Segoe UI"; rounded_font_ = false; update_dpi_resources(); break;
        case 61: font_face_ = L"Segoe UI Variable Text"; rounded_font_ = false; update_dpi_resources(); break;
        case 62: font_face_ = L"Aptos"; rounded_font_ = false; update_dpi_resources(); break;
        case 63: font_face_ = L"Arial"; rounded_font_ = false; update_dpi_resources(); break;
        case 64: font_face_ = L"Tahoma"; rounded_font_ = false; update_dpi_resources(); break;
        case 65: font_quality_ = CLEARTYPE_QUALITY; update_dpi_resources(); break;
        case 66: font_quality_ = ANTIALIASED_QUALITY; update_dpi_resources(); break;
        case 67: font_quality_ = NONANTIALIASED_QUALITY; update_dpi_resources(); break;
        case 68: rounded_font_ = false; update_dpi_resources(); break;
        case 69: rounded_font_ = true; update_dpi_resources(); break;
        case 70: case 71: case 72: case 73: case 74:
            font_size_percent_ = 90 + (id - 70) * 10;
            update_dpi_resources();
            break;
        case 12: context_menu_width_percent_ = context_menu_width_percent_ >= 140 ? 90 : context_menu_width_percent_ + 10; set_liquid_menu_preferences(context_menu_width_percent_, context_menu_font_percent_); break;
        case 13: context_menu_font_percent_ = context_menu_font_percent_ >= 140 ? 85 : context_menu_font_percent_ + 10; set_liquid_menu_preferences(context_menu_width_percent_, context_menu_font_percent_); break;
        case 14: continue_last_session_ = !continue_last_session_; break;
        case 15: set_liquid_animations(!liquid_anim_enabled_, true); break;
        case 16: {
            const bool was_default = is_myexplorer_default_handler();
            const bool ok = was_default
                ? restore_windows_explorer_default_handler()
                : set_myexplorer_default_handler();
            if (!ok) {
                MessageBoxW(hwnd_,
                    was_default
                        ? L"MyExplorer could not restore the per-user folder and drive handlers."
                        : L"MyExplorer could not register itself as the per-user folder and drive handler.",
                    L"MyExplorer - Default file manager", MB_OK | MB_ICONERROR);
                return;
            }
            MessageBoxW(hwnd_,
                was_default
                    ? L"The previous per-user folder and drive handlers have been restored."
                    : L"MyExplorer is now the per-user handler for folder and drive open requests.\n\n"
                      L"Windows-owned surfaces such as the Taskbar, Desktop, Start menu, and Win+E may continue to open Windows File Explorer.",
                L"MyExplorer - Default file manager", MB_OK | MB_ICONINFORMATION);
            break;
        }
        case 30: case 31: case 32: case 33: case 34: case 35: case 36: case 37:
            accent_color_index_ = id - 30;
            apply_accent_palette(theme_, accent_color_index_);
            value = static_cast<DWORD>(accent_color_index_);
            RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"AccentColor", REG_DWORD, &value, sizeof(value));
            break;
        case 40: surface_material_ = SurfaceMaterial::Solid; break;
        case 41: surface_material_ = SurfaceMaterial::Glass; break;
        case 42: surface_material_ = SurfaceMaterial::Acrylic; break;
        case 43: material_strength_ = 1; break;
        case 44: material_strength_ = 2; break;
        case 45: material_strength_ = 3; break;
        case 50: case 51: case 52:
            corner_style_ = id - 50;
            g_myexplorer_corner_style = corner_style_;
            apply_window_theme(hwnd_, theme_.dark, corner_style_);
            break;
        default: return;
    }
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"SurfaceMaterial", REG_DWORD, &(value = static_cast<DWORD>(surface_material_)), sizeof(value));
    value = static_cast<DWORD>(material_strength_); RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"MaterialStrength", REG_DWORD, &value, sizeof(value));
    value = transparent_topbar_ ? 1u : 0u; RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"TransparentTopBar", REG_DWORD, &value, sizeof(value));
    value = transparent_sidebar_ ? 1u : 0u; RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"TransparentSidebar", REG_DWORD, &value, sizeof(value));
    value = static_cast<DWORD>(font_size_percent_); RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"FontSizePercent", REG_DWORD, &value, sizeof(value));
    value = static_cast<DWORD>(corner_style_); RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"CornerStyle", REG_DWORD, &value, sizeof(value));
    value = static_cast<DWORD>(context_menu_width_percent_); RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"ContextMenuWidthPercent", REG_DWORD, &value, sizeof(value));
    value = static_cast<DWORD>(context_menu_font_percent_); RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"ContextMenuFontPercent", REG_DWORD, &value, sizeof(value));
    value = continue_last_session_ ? 1u : 0u; RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"ContinueLastSession", REG_DWORD, &value, sizeof(value));
    value = static_cast<DWORD>(font_quality_ == NONANTIALIASED_QUALITY ? 0 : font_quality_ == ANTIALIASED_QUALITY ? 1 : 2);
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"FontQuality", REG_DWORD, &value, sizeof(value));
    value = rounded_font_ ? 1u : 0u; RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"RoundedFont", REG_DWORD, &value, sizeof(value));
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"FontFace", REG_SZ, font_face_.c_str(),
                    static_cast<DWORD>((font_face_.size() + 1) * sizeof(wchar_t)));
    layout();
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::show_settings_menu(POINT screen_pt) {
    // Settings is a first-class workspace tab, not a transient popup menu.
    (void)screen_pt;
    open_settings_tab();
}

void ExplorerWindow::show_appearance_menu(POINT screen_pt) {
    const std::vector<LiquidMenuItem> items = {
        { 1, L"Glass", L"Subtle translucent tint", Icons::Theme, surface_material_ == SurfaceMaterial::Glass, true, false },
        { 2, L"Acrylic", L"Soft, frosted tint", Icons::Theme, surface_material_ == SurfaceMaterial::Acrylic, true, false },
        { 3, L"Solid", L"No material tint", Icons::Theme, surface_material_ == SurfaceMaterial::Solid, true, false },
        { 0, L"", L"", 0, false, false, true },
        { 10, L"Top bar transparency", L"Tabs, address and command bars", 0, transparent_topbar_, true, false },
        { 11, L"Sidebar transparency", L"Quick access and navigation", 0, transparent_sidebar_, true, false },
        { 0, L"", L"", 0, false, false, true },
        { 20, L"Subtle strength", L"", 0, material_strength_ == 1, true, false },
        { 21, L"Balanced strength", L"", 0, material_strength_ == 2, true, false },
        { 22, L"Strong tint", L"", 0, material_strength_ == 3, true, false }
    };
    const UINT cmd = show_liquid_popup_menu(hwnd_, screen_pt, items, theme_, dpi_, reduced_motion_);
    if (cmd == 1) surface_material_ = SurfaceMaterial::Glass;
    else if (cmd == 2) surface_material_ = SurfaceMaterial::Acrylic;
    else if (cmd == 3) surface_material_ = SurfaceMaterial::Solid;
    else if (cmd == 10) transparent_topbar_ = !transparent_topbar_;
    else if (cmd == 11) transparent_sidebar_ = !transparent_sidebar_;
    else if (cmd >= 20 && cmd <= 22) material_strength_ = static_cast<int>(cmd - 19);
    else return;

    DWORD material = static_cast<DWORD>(surface_material_);
    DWORD strength = static_cast<DWORD>(material_strength_);
    DWORD top = transparent_topbar_ ? 1u : 0u;
    DWORD side = transparent_sidebar_ ? 1u : 0u;
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"SurfaceMaterial", REG_DWORD, &material, sizeof(material));
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"MaterialStrength", REG_DWORD, &strength, sizeof(strength));
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"TransparentTopBar", REG_DWORD, &top, sizeof(top));
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"TransparentSidebar", REG_DWORD, &side, sizeof(side));
    apply_window_transparency();
    InvalidateRect(hwnd_, &rc_tabbar_, FALSE);
    InvalidateRect(hwnd_, &rc_navbar_, FALSE);
    InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
    InvalidateRect(hwnd_, &rc_sidebar_, FALSE);
}

void ExplorerWindow::show_font_menu(POINT screen_pt) {
    const std::vector<LiquidMenuItem> items = {
        { 1, L"Segoe UI", L"Windows default", Icons::Font, !rounded_font_ && font_face_ == L"Segoe UI", true, false },
        { 2, L"Segoe UI Variable", L"Modern UI", Icons::Font, !rounded_font_ && font_face_ == L"Segoe UI Variable Text", true, false },
        { 3, L"Aptos", L"", Icons::Font, !rounded_font_ && font_face_ == L"Aptos", true, false },
        { 4, L"Arial", L"", Icons::Font, !rounded_font_ && font_face_ == L"Arial", true, false },
        { 5, L"Tahoma", L"", Icons::Font, !rounded_font_ && font_face_ == L"Tahoma", true, false },
        { 0, L"", L"", 0, false, false, true },
        { 10, L"Smooth (ClearType)", L"", 0, font_quality_ == CLEARTYPE_QUALITY, true, false },
        { 11, L"Clear (anti-aliased)", L"", 0, font_quality_ == ANTIALIASED_QUALITY, true, false },
        { 12, L"Solid (no smoothing)", L"", 0, font_quality_ == NONANTIALIASED_QUALITY, true, false },
        { 0, L"", L"", 0, false, false, true },
        { 13, L"Rounded font style", L"Segoe UI Variable Display", Icons::Font, rounded_font_, true, false }
    };
    const UINT cmd = show_liquid_popup_menu(hwnd_, screen_pt, items, theme_, dpi_, reduced_motion_);
    if (cmd >= 1 && cmd <= 5) {
        static const wchar_t* faces[] = { L"Segoe UI", L"Segoe UI Variable Text", L"Aptos", L"Arial", L"Tahoma" };
        font_face_ = faces[cmd - 1];
        rounded_font_ = false;
    } else if (cmd == 10) font_quality_ = CLEARTYPE_QUALITY;
    else if (cmd == 11) font_quality_ = ANTIALIASED_QUALITY;
    else if (cmd == 12) font_quality_ = NONANTIALIASED_QUALITY;
    else if (cmd == 13) rounded_font_ = !rounded_font_;
    else return;

    DWORD quality = font_quality_ == NONANTIALIASED_QUALITY ? 0u
                  : font_quality_ == ANTIALIASED_QUALITY ? 1u : 2u;
    DWORD rounded = rounded_font_ ? 1u : 0u;
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"FontFace", REG_SZ,
                    font_face_.c_str(), static_cast<DWORD>((font_face_.size() + 1) * sizeof(wchar_t)));
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"FontQuality", REG_DWORD, &quality, sizeof(quality));
    RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"RoundedFont", REG_DWORD, &rounded, sizeof(rounded));
    update_dpi_resources();
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::show_breadcrumb_subdirs(int seg_idx) {
    if (seg_idx < 0 || seg_idx >= static_cast<int>(breadcrumbs_.size())) return;
    const auto& seg = breadcrumbs_[seg_idx];
    POINT pt{ seg.chev_rc.left, seg.chev_rc.bottom + 2 };
    ClientToScreen(hwnd_, &pt);

    std::vector<LiquidMenuItem> items;
    std::vector<std::wstring> targets;

    if (seg.path.empty()) {
        for (const auto& d : drives_) {
            targets.push_back(d.root);
            items.push_back({ static_cast<UINT>(targets.size()), d.display_name, L"", Icons::Drive, false, true, false });
        }
    } else if (_wcsicmp(seg.path.c_str(), DISK_ANALYZER_PATH) == 0) {
        for (const auto& d : drives_) {
            targets.push_back(d.root);
            items.push_back({ static_cast<UINT>(targets.size()), L"Analyze " + d.display_name, L"", Icons::Storage, false, true, false });
        }
    } else {
        auto subs = nt_enumerate_subdirs(seg.path, show_hidden_);
        std::wstring base = seg.path;
        if (!base.empty() && base.back() != L'\\') base.push_back(L'\\');
        for (size_t i = 0; i < subs.size() && i < 22; ++i) {
            targets.push_back(base + subs[i]);
            items.push_back({ static_cast<UINT>(targets.size()), subs[i], L"", Icons::Folder, false, true, false });
        }
    }

    if (targets.empty()) {
        items.push_back({ 0, L"(No subfolders)", L"", 0, false, false, false });
    }

    UINT cmd = show_liquid_popup_menu(hwnd_, pt, items, theme_, dpi_, reduced_motion_);
    if (cmd >= 1 && cmd <= targets.size()) {
        if (_wcsicmp(seg.path.c_str(), DISK_ANALYZER_PATH) == 0) {
            open_disk_analyzer(targets[cmd - 1]);
        } else {
            navigate_to(targets[cmd - 1], true);
        }
    }
}

void ExplorerWindow::show_context_menu_at(POINT client_pt) {
    if (tabs_.empty()) return;
    POINT screen_pt = client_pt;
    ClientToScreen(hwnd_, &screen_pt);

    if (is_this_pc_view(cur_tab())) {
        int hit = list_hit_test(client_pt);
        if (hit >= 0) {
            std::wstring target_path;
            if (hit < static_cast<int>(known_folders_.size())) {
                target_path = known_folders_[hit].path;
            } else {
                int di = hit - static_cast<int>(known_folders_.size());
                if (di >= 0 && di < static_cast<int>(drives_.size())) target_path = drives_[di].root;
            }
            if (!target_path.empty()) {
                const auto pin_state = quick_access_pin_state(target_path);
                std::vector<LiquidMenuItem> items = {
                    { 1, L"Open", L"", Icons::FolderOpen, false, true, false },
                    { 2, L"Open in new tab", L"", Icons::Plus, false, true, false },
                    { 0, L"", L"", 0, false, false, true },
                    { 5, pin_state.value_or(false) ? L"Unpin from Quick access" : L"Pin to Quick access", L"", Icons::Pin, false, true, false },
                    { 3, L"Analyze disk space (WizTree)", L"Ctrl+Shift+D", Icons::Storage, false, true, false },
                    { 0, L"", L"", 0, false, false, true },
                    { 4, L"Properties", L"Alt+Enter", Icons::InfoPane, false, true, false },
                    { 6, L"More options (Send to, WinRAR, archive actions)", L"", Icons::More, false, true, false }
                };
                UINT cmd = show_liquid_popup_menu(hwnd_, screen_pt, items, theme_, dpi_, reduced_motion_);
                if (cmd == 1) navigate_to(target_path, true);
                else if (cmd == 2) open_new_tab(target_path, true);
                else if (cmd == 3) open_disk_analyzer(target_path);
                else if (cmd == 4) shell_show_properties(hwnd_, { target_path });
                else if (cmd == 5) set_quick_access_pin(target_path, !pin_state.value_or(false));
                else if (cmd == 6) {
                    std::wstring ignored;
                    const std::wstring parent = parent_dir_path(target_path);
                    const size_t slash = target_path.find_last_of(L'\\');
                    if (parent.empty() || (slash == target_path.size() - 1))
                        show_shell_context_menu(hwnd_, target_path, {}, screen_pt, ignored, false);
                    else
                        show_shell_context_menu(hwnd_, parent, { target_path.substr(slash + 1) },
                                                screen_pt, ignored, false);
                }
            }
        }
        return;
    }

    if (is_recycle_bin_view(cur_tab())) {
        bool has_sel = selected_count() > 0;
        bool has_any = !cur_tab().snapshot.entries.empty();
        std::vector<LiquidMenuItem> items;
        if (has_sel) {
            items.push_back({ 1, L"Restore", L"", Icons::Refresh, false, true, false });
            items.push_back({ 2, L"Delete permanently", L"Del", Icons::Delete, false, true, false });
            items.push_back({ 0, L"", L"", 0, false, false, true });
        }
        items.push_back({ 3, L"Empty Recycle Bin", L"", Icons::Delete, false, has_any, false });
        items.push_back({ 4, L"Restore all items", L"", Icons::Refresh, false, has_any, false });
        items.push_back({ 0, L"", L"", 0, false, false, true });
        items.push_back({ 5, L"Refresh", L"F5", Icons::Refresh, false, true, false });

        UINT cmd = show_liquid_popup_menu(hwnd_, screen_pt, items, theme_, dpi_, reduced_motion_);
        if (cmd == 1) do_recycle_restore();
        else if (cmd == 2) do_delete(true);
        else if (cmd == 3) do_recycle_empty();
        else if (cmd == 4) { clear_selection(); do_recycle_restore(); }
        else if (cmd == 5) refresh_current(false);
        return;
    }

    const auto paths = selected_full_paths();
    const bool from_search = cur_tab().deep_search_active && !paths.empty();
    std::wstring dir = cur_tab().path;
    if (dir.empty()) return;
    std::vector<std::wstring> names;
    if (from_search) {
        dir = parent_dir_path(paths.front());
        for (const auto& path : paths) {
            if (_wcsicmp(parent_dir_path(path).c_str(), dir.c_str()) != 0) break;
            names.push_back(path.substr(path.find_last_of(L'\\') + 1));
        }
    } else {
        names = selected_names();
    }
    std::wstring target_path;
    const auto quick_menu = [&]() {
        constexpr UINT open_id = 101, props_id = 102, more_id = 103, pin_id = 104, open_with_id = 105;
        constexpr UINT extract_id = 106, compress_id = 107, send_to_id = 108;
        std::vector<LiquidMenuItem> items;
        auto add = [&](ShellMenuAction id, const wchar_t* title, const wchar_t* key = L"") {
            wchar_t glyph = 0;
            switch (id) {
                case ShellMenuAction::Rename: glyph = Icons::Rename; break;
                case ShellMenuAction::OpenInNewTab: glyph = Icons::Plus; break;
                case ShellMenuAction::OpenFileLocation: glyph = Icons::FolderOpen; break;
                case ShellMenuAction::Cut: glyph = Icons::Cut; break;
                case ShellMenuAction::Copy: glyph = Icons::Copy; break;
                case ShellMenuAction::Paste: glyph = Icons::Paste; break;
                case ShellMenuAction::Delete: glyph = Icons::Delete; break;
                case ShellMenuAction::NewFolder: glyph = Icons::NewFolder; break;
                case ShellMenuAction::NewTextFile: glyph = Icons::Document; break;
                case ShellMenuAction::Refresh: glyph = Icons::Refresh; break;
                case ShellMenuAction::CopyPath: glyph = Icons::Link; break;
                case ShellMenuAction::OpenTerminal: glyph = Icons::Terminal; break;
                default: break;
            }
            items.push_back({ static_cast<UINT>(id), title, key, glyph, false, true, false });
        };
        const bool shell_selection_supported = names.size() == paths.size();
        auto show_native = [&]() {
            return show_shell_context_menu(hwnd_, dir, names, screen_pt, target_path, from_search);
        };
        if (shell_selection_supported && GetKeyState(VK_SHIFT) < 0) return show_native();
        std::optional<bool> pinned;
        if (paths.empty()) {
            add(ShellMenuAction::Refresh, L"Refresh", L"F5");
            add(ShellMenuAction::Paste, L"Paste", L"Ctrl+V");
            add(ShellMenuAction::NewFolder, L"New folder", L"Ctrl+Shift+N");
            add(ShellMenuAction::NewTextFile, L"New text document");
            add(ShellMenuAction::OpenTerminal, L"Open in Terminal");
            const DWORD current_attrs = GetFileAttributesW(dir.c_str());
            if (current_attrs != INVALID_FILE_ATTRIBUTES && (current_attrs & FILE_ATTRIBUTE_DIRECTORY)) {
                pinned = quick_access_pin_state(dir);
                if (pinned) items.push_back({ pin_id, *pinned ? L"Unpin current folder from Quick access" : L"Pin current folder to Quick access",
                    L"", Icons::Pin, false, true, false });
            }
        } else {
            if (paths.size() == 1) {
                items.push_back({ open_id, L"Open", L"Enter", Icons::FolderOpen, false, true, false });
                const DWORD attrs = GetFileAttributesW(paths.front().c_str());
                const bool is_folder = attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY);
                target_path = paths.front();
                if (is_folder) {
                    target_path = normalize_dir_path(target_path);
                    add(ShellMenuAction::OpenInNewTab, L"Open in new tab");
                    pinned = quick_access_pin_state(target_path);
                    if (pinned) items.push_back({ pin_id, *pinned ? L"Unpin from Quick access" : L"Pin to Quick access",
                        L"", Icons::Pin, false, true, false });
                } else {
                    items.push_back({ open_with_id, L"Open with...", L"", Icons::OpenWith, false, true, false });
                }
                add(ShellMenuAction::Rename, L"Rename", L"F2");
                if (from_search) add(ShellMenuAction::OpenFileLocation, L"Open file location");
            }
            add(ShellMenuAction::Cut, L"Cut", L"Ctrl+X");
            add(ShellMenuAction::Copy, L"Copy", L"Ctrl+C");
            add(ShellMenuAction::CopyPath, L"Copy as path");
            add(ShellMenuAction::Delete, L"Delete", L"Del");
            bool has_zip = false;
            for (const auto& path : paths) {
                const size_t dot = path.find_last_of(L'.');
                if (dot != std::wstring::npos && _wcsicmp(path.c_str() + dot, L".zip") == 0) { has_zip = true; break; }
            }
            if (has_zip) items.push_back({ extract_id, L"Extract here", L"", Icons::FolderOpen, false, true, false });
            items.push_back({ compress_id, L"Compress to ZIP", L"", Icons::Package, false, true, false });
        }
        items.push_back({ props_id, L"Properties", L"Alt+Enter", Icons::InfoPane, false, true, false });
        if (shell_selection_supported) {
            items.push_back({ 0, L"", L"", 0, false, false, true });
            items.push_back({ send_to_id, L"Send to...", L"", Icons::Share, false, true, false });
            items.push_back({ more_id, L"More options...", L"Shift+F10", Icons::More, false, true, false });
        }
        const UINT cmd = show_liquid_popup_menu(hwnd_, screen_pt, items, theme_, dpi_, reduced_motion_);
        if (cmd == more_id) return show_native();
        if (cmd == send_to_id && !paths.empty()) {
            constexpr UINT send_bluetooth_id = 1, send_zip_id = 2, send_desktop_id = 3;
            const std::vector<LiquidMenuItem> send_items = {
                { send_bluetooth_id, L"Bluetooth", L"Windows Bluetooth File Transfer", Icons::Share, false, true, false },
                { send_zip_id, L"Compress into ZIP", L"Create an archive beside the selected items", Icons::Package, false, true, false },
                { send_desktop_id, L"Desktop (create shortcut)", L"Create a shortcut for each selected item", Icons::Link, false, true, false }
            };
            const UINT send_cmd = show_liquid_popup_menu(hwnd_, screen_pt, send_items, theme_, dpi_, reduced_motion_);
            if (send_cmd == send_bluetooth_id) {
                // Build command line with selected file paths for Bluetooth send
                std::wstring cmd_line = L"fsquirt.exe -send";
                for (size_t i = 0; i < paths.size(); ++i) {
                    if (i == 0) cmd_line += L" ";
                    cmd_line += L"\"";
                    cmd_line += powershell_quote(paths[i]);
                    cmd_line += L"\"";
                }
                HINSTANCE launched = ShellExecuteW(hwnd_, L"open", L"fsquirt.exe", cmd_line.c_str(), nullptr, SW_SHOWNORMAL);
                if (reinterpret_cast<INT_PTR>(launched) <= 32) {
                    MessageBoxW(hwnd_, L"The Windows Bluetooth File Transfer utility is unavailable on this PC.",
                                L"MyExplorer - Bluetooth", MB_OK | MB_ICONINFORMATION);
                }
            } else if (send_cmd == send_zip_id) {
                const std::wstring destination = dir + (dir.back() == L'\\' ? L"" : L"\\") + L"MyExplorer_" + timestamp_suffix() + L".zip";
                std::wstring script = L"$ErrorActionPreference='Stop'\ntry {\n$items=@(";
                for (size_t i = 0; i < paths.size(); ++i) {
                    if (i) script += L",";
                    script += powershell_quote(paths[i]);
                }
                script += L")\nCompress-Archive -LiteralPath $items -DestinationPath " + powershell_quote(destination) + L" -Force\n";
                script += L"} catch { Add-Type -AssemblyName PresentationFramework; [System.Windows.MessageBox]::Show($_.Exception.Message,'MyExplorer - Compress to ZIP') | Out-Null }\n";
                if (!launch_powershell_script(script)) MessageBoxW(hwnd_, L"Could not start Windows PowerShell to create the ZIP archive.", L"MyExplorer", MB_OK | MB_ICONERROR);
            } else if (send_cmd == send_desktop_id) {
                PWSTR desktop_path = nullptr;
                if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_Desktop, 0, nullptr, &desktop_path)) && desktop_path) {
                    const bool ok = shell_create_shortcuts(paths, desktop_path);
                    CoTaskMemFree(desktop_path);
                    if (!ok) MessageBoxW(hwnd_, L"Windows could not create one or more Desktop shortcuts.",
                                         L"MyExplorer - Create shortcut", MB_OK | MB_ICONERROR);
                } else {
                    MessageBoxW(hwnd_, L"The current user's Desktop folder could not be resolved.",
                                L"MyExplorer - Create shortcut", MB_OK | MB_ICONERROR);
                }
            }
            return ShellMenuAction::None;
        }
        if (cmd == extract_id && !paths.empty()) {
            std::wstring script = L"$ErrorActionPreference='Stop'\ntry {\n";
            for (const auto& path : paths) {
                const size_t dot = path.find_last_of(L'.');
                if (dot == std::wstring::npos || _wcsicmp(path.c_str() + dot, L".zip") != 0) continue;
                const std::wstring parent = parent_dir_path(path);
                script += L"Expand-Archive -LiteralPath " + powershell_quote(path) + L" -DestinationPath " + powershell_quote(parent) + L" -Force\n";
            }
            script += L"} catch { Add-Type -AssemblyName PresentationFramework; [System.Windows.MessageBox]::Show($_.Exception.Message,'MyExplorer - Extract here') | Out-Null }\n";
            if (!launch_powershell_script(script)) MessageBoxW(hwnd_, L"Could not start Windows PowerShell to extract the selected archive.", L"MyExplorer", MB_OK | MB_ICONERROR);
            return ShellMenuAction::None;
        }
        if (cmd == compress_id && !paths.empty()) {
            const std::wstring destination = dir + (dir.back() == L'\\' ? L"" : L"\\") + L"MyExplorer_" + timestamp_suffix() + L".zip";
            std::wstring script = L"$ErrorActionPreference='Stop'\ntry {\n$items=@(";
            for (size_t i = 0; i < paths.size(); ++i) {
                if (i) script += L",";
                script += powershell_quote(paths[i]);
            }
            script += L")\nCompress-Archive -LiteralPath $items -DestinationPath " + powershell_quote(destination) + L" -Force\n";
            script += L"} catch { Add-Type -AssemblyName PresentationFramework; [System.Windows.MessageBox]::Show($_.Exception.Message,'MyExplorer - Compress to ZIP') | Out-Null }\n";
            if (!launch_powershell_script(script)) MessageBoxW(hwnd_, L"Could not start Windows PowerShell to create the ZIP archive.", L"MyExplorer", MB_OK | MB_ICONERROR);
            return ShellMenuAction::None;
        }
        if (cmd == pin_id && pinned) {
            const std::wstring& pin_target = paths.empty() ? dir : target_path;
            set_quick_access_pin(pin_target, !*pinned);
            return ShellMenuAction::None;
        }
        if (cmd == open_with_id && paths.size() == 1) { shell_open_with_dialog(hwnd_, paths.front()); return ShellMenuAction::None; }
        if (cmd == open_id) open_focused_item();
        if (cmd == props_id) shell_show_properties(hwnd_, paths.empty() ? std::vector<std::wstring>{dir} : paths);
        return cmd < open_id ? static_cast<ShellMenuAction>(cmd) : ShellMenuAction::None;
    };
    switch (quick_menu()) {
        case ShellMenuAction::OpenFolder:
            if (!target_path.empty()) navigate_to(target_path, true);
            break;
        case ShellMenuAction::OpenInNewTab:
            if (!target_path.empty()) open_new_tab(target_path, true);
            break;
        case ShellMenuAction::OpenFileLocation: {
            navigate_to(dir, true);
            const auto& snapshot = cur_tab().snapshot;
            for (size_t i = 0; i < snapshot.view_indices.size(); ++i) {
                const auto& entry = snapshot.entries[snapshot.view_indices[i]];
                if (_wcsicmp(std::wstring(snapshot.name_of(entry)).c_str(), names.front().c_str()) != 0) continue;
                select_single(static_cast<int>(i));
                ensure_visible(static_cast<int>(i));
                InvalidateRect(hwnd_, nullptr, FALSE);
                break;
            }
            break;
        }
        case ShellMenuAction::Rename: PostMessageW(hwnd_, WM_APP_BEGIN_RENAME, 0, 0); break;
        case ShellMenuAction::Cut: do_cut_copy(true); break;
        case ShellMenuAction::Copy: do_cut_copy(false); break;
        case ShellMenuAction::Paste: do_paste(); break;
        case ShellMenuAction::Delete: do_delete(false); break;
        case ShellMenuAction::NewFolder: do_create_folder(); break;
        case ShellMenuAction::NewTextFile: do_create_text_file(); break;
        case ShellMenuAction::Refresh: refresh_current(true); break;
        case ShellMenuAction::CopyPath: do_copy_path(); break;
        case ShellMenuAction::OpenTerminal: shell_open_terminal(cur_tab().path); break;
        case ShellMenuAction::HandledByShell: refresh_current(true); break;
        default: break;
    }
}

void ExplorerWindow::do_cut_copy(bool is_cut) {
    auto paths = selected_full_paths();
    if (paths.empty()) return;
    if (clipboard_copy_files(hwnd_, paths, is_cut)) {
        cut_paths_.clear();
        if (is_cut) {
            for (const auto& p : paths) cut_paths_.insert(p);
        }
        update_cut_dimming();
        layout_chrome_buttons();
        InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
        InvalidateRect(hwnd_, &rc_content_, FALSE);
    }
}

void ExplorerWindow::do_paste() {
    if (tabs_.empty() || cur_tab().path.empty()) return;
    std::vector<std::wstring> src;
    bool is_cut = false;
    if (!clipboard_get_files(src, is_cut)) return;
    if (shell_file_copy_move(hwnd_, src, cur_tab().path, is_cut)) {
        if (is_cut) cut_paths_.clear();
        refresh_current(false);
    }
}

void ExplorerWindow::do_delete(bool permanent) {
    if (!tabs_.empty() && is_recycle_bin_view(cur_tab())) {
        auto items = selected_recycle_items(false);
        if (items.empty()) return;
        std::wstring msg = (items.size() == 1)
            ? (L"Permanently delete \"" + items[0].original_path + L"\" from Recycle Bin? This cannot be undone.")
            : (L"Permanently delete " + std::to_wstring(items.size()) + L" items from Recycle Bin? This cannot be undone.");
        if (MessageBoxW(hwnd_, msg.c_str(), L"Delete Permanently", MB_YESNO | MB_ICONWARNING) != IDYES) return;
        if (shell_recycle_delete_permanent(hwnd_, items)) {
            refresh_current(false);
        }
        return;
    }
    auto paths = selected_full_paths();
    if (paths.empty()) return;
    if (permanent) {
        std::wstring msg = (paths.size() == 1)
            ? (L"Permanently delete \"" + paths[0] + L"\"? This cannot be undone.")
            : (L"Permanently delete " + std::to_wstring(paths.size()) + L" items? This cannot be undone.");
        if (MessageBoxW(hwnd_, msg.c_str(), L"Delete Permanently", MB_YESNO | MB_ICONWARNING) != IDYES) return;
    }
    if (shell_file_delete(hwnd_, paths, permanent)) {
        refresh_current(false);
    }
}

void ExplorerWindow::do_recycle_restore() {
    auto items = selected_recycle_items(true);
    if (items.empty()) return;
    if (shell_recycle_restore(hwnd_, items)) {
        refresh_current(false);
    }
}

void ExplorerWindow::do_recycle_empty() {
    if (tabs_.empty() || cur_tab().snapshot.entries.empty()) return;
    if (shell_recycle_empty(hwnd_)) {
        refresh_current(false);
    }
}

void ExplorerWindow::do_copy_path() {
    auto paths = selected_full_paths();
    std::wstring text;
    if (paths.empty()) {
        text = cur_tab().path;
    } else {
        for (size_t i = 0; i < paths.size(); ++i) {
            if (i > 0) text += L"\r\n";
            text += L"\"" + paths[i] + L"\"";
        }
    }
    if (!text.empty()) clipboard_copy_text(hwnd_, text);
}

void ExplorerWindow::do_create_folder() {
    if (tabs_.empty() || cur_tab().path.empty()) return;
    std::wstring name = shell_create_new_folder(hwnd_, cur_tab().path);
    if (name.empty()) return;
    refresh_current(false);
    for (int i = 0; i < static_cast<int>(cur_tab().snapshot.view_indices.size()); ++i) {
        const auto& e = cur_tab().snapshot.entries[cur_tab().snapshot.view_indices[i]];
        if (_wcsicmp(std::wstring(cur_tab().snapshot.name_of(e)).c_str(), name.c_str()) == 0) {
            select_single(i);
            ensure_visible(i);
            InvalidateRect(hwnd_, &rc_content_, FALSE);
            // Defer inline rename past modal menu teardown so EN_KILLFOCUS never auto-commits "New folder"!
            PostMessageW(hwnd_, WM_APP_BEGIN_RENAME, 0, 0);
            break;
        }
    }
}

void ExplorerWindow::do_create_text_file() {
    if (tabs_.empty() || cur_tab().path.empty()) return;
    std::wstring name = shell_create_new_text_file(hwnd_, cur_tab().path);
    if (name.empty()) return;
    refresh_current(false);
    for (int i = 0; i < static_cast<int>(cur_tab().snapshot.view_indices.size()); ++i) {
        const auto& e = cur_tab().snapshot.entries[cur_tab().snapshot.view_indices[i]];
        if (_wcsicmp(std::wstring(cur_tab().snapshot.name_of(e)).c_str(), name.c_str()) == 0) {
            select_single(i);
            ensure_visible(i);
            InvalidateRect(hwnd_, &rc_content_, FALSE);
            // Defer inline rename past modal menu teardown so EN_KILLFOCUS never auto-commits "New folder"!
            PostMessageW(hwnd_, WM_APP_BEGIN_RENAME, 0, 0);
            break;
        }
    }
}

void ExplorerWindow::resolve_drop_target(POINT pt, DropZone& out_zone, int& out_idx, std::wstring& out_dest, bool& out_recycle) const {
    out_zone = DropZone::None;
    out_idx = -1;
    out_dest.clear();
    out_recycle = false;
    if (tabs_.empty()) return;

    // 1. Tabs (drop into tab's folder, or spring-loaded hover switch).
    if (pt_in(rc_tabbar_, pt)) {
        for (int i = 0; i < static_cast<int>(tab_rects_.size()) && i < static_cast<int>(tabs_.size()); ++i) {
            if (pt_in(tab_rects_[i], pt)) {
                out_zone = DropZone::Tab;
                out_idx = i;
                out_dest = tabs_[i].path;
                return;
            }
        }
        return;
    }

    // 2. Address bar breadcrumb segments.
    if (!editing_address_ && pt_in(rc_addr_, pt)) {
        for (int i = 0; i < static_cast<int>(breadcrumbs_.size()); ++i) {
            if (pt_in(breadcrumbs_[i].text_rc, pt) && !breadcrumbs_[i].path.empty()) {
                out_zone = DropZone::Breadcrumb;
                out_idx = i;
                out_dest = breadcrumbs_[i].path;
                return;
            }
        }
        return;
    }

    // 3. Sidebar destinations (Known Folders, Drives, Subdirs, Recycle Bin).
    if (pt_in(rc_sidebar_, pt)) {
        bool dummy = false;
        int sb = sidebar_hit_test(pt, dummy);
        if (sb >= 0 && sb < static_cast<int>(sidebar_nodes_.size())) {
            const auto& nd = sidebar_nodes_[sb];
            if (nd.kind == SidebarNode::Kind::RecycleBin) {
                out_zone = DropZone::Sidebar;
                out_idx = sb;
                out_recycle = true;
                return;
            }
            if (!nd.path.empty()) {
                out_zone = DropZone::Sidebar;
                out_idx = sb;
                out_dest = nd.path;
                return;
            }
        }
        return;
    }

    // 4. File pane items (subfolders / This PC folders & drives) or current folder background.
    if (pt_in(rc_content_, pt)) {
        const auto& tab = cur_tab();
        if (is_recycle_bin_view(tab)) {
            out_zone = DropZone::ListBg;
            out_idx = -1;
            out_recycle = true;
            return;
        }
        int hit = list_hit_test(pt);
        if (is_disk_analyzer_view(tab)) return;
        if (is_this_pc_view(tab)) {
            if (hit >= 0) {
                if (hit < static_cast<int>(known_folders_.size())) {
                    out_zone = DropZone::ListItem;
                    out_idx = hit;
                    out_dest = known_folders_[hit].path;
                    return;
                }
                int di = hit - static_cast<int>(known_folders_.size());
                if (di >= 0 && di < static_cast<int>(drives_.size()) && drives_[di].ready) {
                    out_zone = DropZone::ListItem;
                    out_idx = hit;
                    out_dest = drives_[di].root;
                    return;
                }
            }
            return;
        }

        if (hit >= 0 && hit < static_cast<int>(tab.snapshot.view_indices.size())) {
            const auto& e = tab.snapshot.entries[tab.snapshot.view_indices[hit]];
            if (e.attributes & FILE_ATTRIBUTE_DIRECTORY) {
                out_zone = DropZone::ListItem;
                out_idx = hit;
                out_dest = tab.snapshot.full_path_of(e);
                return;
            }
        }
        if (!tab.path.empty() && tab.snapshot.error_code == ERROR_SUCCESS) {
            out_zone = DropZone::ListBg;
            out_idx = -1;
            out_dest = tab.path;
        }
    }
}

void ExplorerWindow::clear_drop_highlight() {
    DropZone old_z = drop_zone_;
    drop_zone_ = DropZone::None;
    drop_index_ = -1;
    drag_hover_tab_ = -1;
    drag_hover_tab_tick_ = 0;
    drag_scroll_tick_ = 0;
    if (old_z != DropZone::None && hwnd_) {
        InvalidateRect(hwnd_, nullptr, FALSE);
    }
}

DWORD ExplorerWindow::on_ole_drag_over(POINT client_pt, DWORD key_state, DWORD allowed_effects,
                                       const std::vector<std::wstring>& files, bool has_virtual_files) {
    cursor_pt_ = client_pt;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };

    // Quadratic edge auto-scroll: v(d) = vmax * (1 - d/zone)^2 for smooth drag traversal.
    if (!tabs_.empty() && pt_in(rc_content_, client_pt)) {
        RECT active_rc = is_this_pc_view(cur_tab()) ? rc_content_ : rc_list_;
        int zone = S(36);
        int view_h = std::max(1, static_cast<int>(active_rc.bottom - active_rc.top));
        int max_y = std::max(0, list_content_height() - view_h);
        if (max_y > 0) {
            int d_top = client_pt.y - active_rc.top;
            int d_bot = active_rc.bottom - client_pt.y;
            float dir = 0.0f;
            float u = 0.0f;
            if (d_top >= 0 && d_top < zone) { dir = -1.0f; u = 1.0f - static_cast<float>(d_top) / zone; }
            else if (d_bot >= 0 && d_bot < zone) { dir = 1.0f; u = 1.0f - static_cast<float>(d_bot) / zone; }
            if (dir != 0.0f) {
                ULONGLONG now = GetTickCount64();
                float dt = (drag_scroll_tick_ > 0) ? std::min(0.05f, static_cast<float>(now - drag_scroll_tick_) * 0.001f) : 0.016f;
                drag_scroll_tick_ = now;
                float delta = dir * (u * u) * static_cast<float>(S(540)) * dt;
                if (!scroll_spring_.initialized) scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
                float tgt = std::clamp(scroll_spring_.target + delta, 0.0f, static_cast<float>(max_y));
                scroll_spring_.set_target(tgt, reduced_motion_);
                if (reduced_motion_) {
                    cur_tab().scroll_y = static_cast<int>(std::lround(tgt));
                    InvalidateRect(hwnd_, &rc_content_, FALSE);
                } else {
                    ensure_anim_running();
                }
            } else {
                drag_scroll_tick_ = 0;
            }
        }
    } else {
        drag_scroll_tick_ = 0;
    }

    DropZone new_zone = DropZone::None;
    int new_idx = -1;
    std::wstring dest;
    bool is_recycle = false;
    resolve_drop_target(client_pt, new_zone, new_idx, dest, is_recycle);

    // Spring-loaded tab auto-switch after 450 ms hover over an inactive tab.
    if (new_zone == DropZone::Tab && new_idx >= 0 && new_idx != active_tab_) {
        ULONGLONG now = GetTickCount64();
        if (drag_hover_tab_ != new_idx) {
            drag_hover_tab_ = new_idx;
            drag_hover_tab_tick_ = now;
        } else if (now - drag_hover_tab_tick_ >= 450) {
            switch_tab(new_idx);
            drag_hover_tab_ = -1;
        }
    } else {
        drag_hover_tab_ = -1;
    }

    DWORD eff = DROPEFFECT_NONE;
    if (is_recycle) {
        eff = (!files.empty() && (allowed_effects & DROPEFFECT_MOVE)) ? DROPEFFECT_MOVE : DROPEFFECT_NONE;
    } else if (!dest.empty()) {
        if (files.empty() && has_virtual_files) {
            // Virtual file streams from browsers/chat/archive apps (CFSTR_FILEDESCRIPTORW + CFSTR_FILECONTENTS).
            eff = (allowed_effects & DROPEFFECT_COPY) ? DROPEFFECT_COPY : DROPEFFECT_NONE;
        } else {
            bool ctrl  = (key_state & MK_CONTROL) != 0;
            bool shift = (key_state & MK_SHIFT) != 0;
            bool alt   = (key_state & MK_ALT) != 0;

            if ((alt || (ctrl && shift)) && (allowed_effects & DROPEFFECT_LINK)) {
                if (is_valid_drop_destination(files, dest, false)) eff = DROPEFFECT_LINK;
            } else if (ctrl && (allowed_effects & DROPEFFECT_COPY)) {
                if (is_valid_drop_destination(files, dest, false)) eff = DROPEFFECT_COPY;
            } else if (shift && (allowed_effects & DROPEFFECT_MOVE)) {
                if (is_valid_drop_destination(files, dest, true)) eff = DROPEFFECT_MOVE;
            } else {
                bool same_vol = (!files.empty() && files[0].size() >= 2 && dest.size() >= 2 &&
                                 files[0][1] == L':' && dest[1] == L':' &&
                                 towlower(files[0][0]) == towlower(dest[0]));
                if (same_vol && (allowed_effects & DROPEFFECT_MOVE)) {
                    if (is_valid_drop_destination(files, dest, true)) eff = DROPEFFECT_MOVE;
                } else if (allowed_effects & DROPEFFECT_COPY) {
                    if (is_valid_drop_destination(files, dest, false)) eff = DROPEFFECT_COPY;
                }
            }
        }
    }

    if (eff == DROPEFFECT_NONE && new_zone != DropZone::Tab) {
        new_zone = DropZone::None;
        new_idx = -1;
    }

    if (new_zone != drop_zone_ || new_idx != drop_index_) {
        drop_zone_ = new_zone;
        drop_index_ = new_idx;
        InvalidateRect(hwnd_, nullptr, FALSE);
    }
    return eff;
}

void ExplorerWindow::on_ole_drag_leave() {
    clear_drop_highlight();
}

void ExplorerWindow::on_ole_drop(POINT client_pt, DWORD effect, const std::vector<std::wstring>& files,
                                 IDataObject* raw_data_obj) {
    DropZone z = DropZone::None;
    int idx = -1;
    std::wstring dest;
    bool is_recycle = false;
    resolve_drop_target(client_pt, z, idx, dest, is_recycle);
    clear_drop_highlight();

    if (effect == DROPEFFECT_NONE) return;

    bool ok = false;
    if (files.empty()) {
        if (!is_recycle && !dest.empty() && raw_data_obj) {
            ok = shell_save_virtual_drop_files(raw_data_obj, dest);
        }
    } else if (is_recycle) {
        ok = shell_file_delete(hwnd_, files, false);
    } else if (!dest.empty()) {
        if (effect == DROPEFFECT_LINK) {
            ok = shell_create_shortcuts(files, dest);
        } else {
            bool is_move = (effect == DROPEFFECT_MOVE);
            if (is_valid_drop_destination(files, dest, is_move)) {
                ok = shell_file_copy_move(hwnd_, files, dest, is_move);
            }
        }
    }
    if (ok) {
        refresh_current(false);
    }
}

void ExplorerWindow::request_preview_for_selection() {
    preview_path_.clear();
    preview_text_.clear();
    if (!show_detail_pane_ || tabs_.empty() || is_this_pc_view(cur_tab()) || selected_count() != 1) return;

    auto paths = selected_full_paths();
    if (paths.empty() || !is_text_previewable(paths[0])) return;

    std::wstring target = paths[0];
    uint64_t tok = ++preview_token_;
    std::thread([this, target, tok]() {
        set_current_thread_eco_qos();
        HANDLE hf = CreateFileW(target.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                                nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (hf == INVALID_HANDLE_VALUE) return;
        LARGE_INTEGER sz{};
        GetFileSizeEx(hf, &sz);
        if (sz.QuadPart <= 0 || sz.QuadPart > 2 * 1024 * 1024) { CloseHandle(hf); return; }

        char buf[4096];
        DWORD rd = 0;
        ReadFile(hf, buf, sizeof(buf) - 1, &rd, nullptr);
        CloseHandle(hf);
        if (rd == 0) return;

        int wlen = MultiByteToWideChar(CP_UTF8, 0, buf, static_cast<int>(rd), nullptr, 0);
        if (wlen <= 0) return;
        std::wstring text(wlen, L'\0');
        MultiByteToWideChar(CP_UTF8, 0, buf, static_cast<int>(rd), text.data(), wlen);

        if (preview_token_.load(std::memory_order_relaxed) != tok) return;
        auto* payload = new std::pair<std::wstring, std::wstring>(target, std::move(text));
        PostMessageW(hwnd_, WM_APP_PREVIEW_READY, static_cast<WPARAM>(tok), reinterpret_cast<LPARAM>(payload));
    }).detach();
}

// Input handling

LRESULT ExplorerWindow::on_nchittest(POINT screen_pt) {
    if (media_viewer_.is_open() && media_viewer_.is_fullscreen()) return HTCLIENT;
    POINT pt = screen_pt;
    ScreenToClient(hwnd_, &pt);
    auto S = [&](int px) { return dpi_scale(px, dpi_); };

    if (!IsZoomed(hwnd_)) {
        const int b = S(6);
        bool left = pt.x < b, right = pt.x >= rc_client_.right - b;
        bool top  = pt.y < b, bot   = pt.y >= rc_client_.bottom - b;
        if (top && left)  return HTTOPLEFT;
        if (top && right) return HTTOPRIGHT;
        if (bot && left)  return HTBOTTOMLEFT;
        if (bot && right) return HTBOTTOMRIGHT;
        if (left)  return HTLEFT;
        if (right) return HTRIGHT;
        if (top)   return HTTOP;
        if (bot)   return HTBOTTOM;
    }

    // Returning HTMAXBUTTON enables Windows 11 native Snap Layouts on hover.
    if (pt_in(rc_cap_max_, pt)) return HTMAXBUTTON;
    if (pt_in(rc_cap_min_, pt) || pt_in(rc_cap_close_, pt)) return HTCLIENT;

    if (pt_in(rc_tabbar_, pt)) {
        for (const auto& tr : tab_rects_) {
            if (pt_in(tr, pt)) return HTCLIENT;
        }
        if (pt_in(rc_new_tab_, pt)) return HTCLIENT;
        return HTCAPTION;
    }
    return HTCLIENT;
}

void ExplorerWindow::on_mouse_move(POINT pt) {
    mark_user_active();
    cursor_pt_ = pt;
    if (!anim_timer_on_) {
        ULONGLONG now_tick = GetTickCount64();
        if (now_tick - last_idle_arm_tick_ >= 500) {
            last_idle_arm_tick_ = now_tick;
            schedule_idle_trim(2500);
        }
    }
    if (!tracking_mouse_) {
        TRACKMOUSEEVENT tme{ sizeof(tme), TME_LEAVE, hwnd_, 0 };
        TrackMouseEvent(&tme);
        tracking_mouse_ = true;
    }
    if (media_viewer_.is_open() && (media_viewer_.is_fullscreen() || !pt_in(rc_tabbar_, pt))) {
        media_viewer_.on_mouse_move(pt);
        update_tooltip_text(media_viewer_.hover_tooltip());
        return;
    }
    auto S = [&](int px) { return dpi_scale(px, dpi_); };

    if (dragging_settings_scrollbar_) {
        const int thumb_h = std::max(1, static_cast<int>(rc_settings_scroll_thumb_.bottom - rc_settings_scroll_thumb_.top));
        const int track_h = std::max(1, static_cast<int>(rc_settings_scroll_track_.bottom - rc_settings_scroll_track_.top));
        const int travel = std::max(1, track_h - thumb_h);
        const int top = std::clamp(pt.y - settings_scroll_drag_offset_,
                                   rc_settings_scroll_track_.top,
                                   rc_settings_scroll_track_.bottom - thumb_h);
        settings_scroll_y_ = std::clamp(MulDiv(top - rc_settings_scroll_track_.top,
                                               settings_scroll_max_, travel),
                                        0, settings_scroll_max_);
        InvalidateRect(hwnd_, &rc_content_, FALSE);
        return;
    }

    if (pending_file_drag_) {
        int dx = pt.x - drag_down_pt_.x;
        int dy = pt.y - drag_down_pt_.y;
        int r = std::max(4, GetSystemMetricsForDpi(SM_CXDRAG, dpi_));
        if (dx * dx + dy * dy >= r * r) {
            KillTimer(hwnd_, RENAME_HOLD_TIMER_ID);
            rename_hold_hit_ = -1;
            int hit_idx = pending_drag_hit_;
            pending_file_drag_ = false;
            pending_deselect_others_ = false;
            pending_ctrl_toggle_ = false;
            pending_drag_hit_ = -1;
            ReleaseCapture();

            std::vector<std::wstring> paths;
            if (!tabs_.empty() && is_this_pc_view(cur_tab())) {
                if (hit_idx >= 0 && hit_idx < static_cast<int>(known_folders_.size())) {
                    paths.push_back(known_folders_[hit_idx].path);
                } else {
                    int di = hit_idx - static_cast<int>(known_folders_.size());
                    if (di >= 0 && di < static_cast<int>(drives_.size()) && drives_[di].ready) {
                        paths.push_back(drives_[di].root);
                    }
                }
            } else {
                paths = selected_full_paths();
            }

            if (!paths.empty()) {
                if (hwnd_tooltip_) SendMessageW(hwnd_tooltip_, TTM_POP, 0, 0);
                DWORD eff = shell_begin_file_drag(hwnd_, paths);
                if (eff == DROPEFFECT_MOVE) {
                    refresh_current(false);
                }
            }
        }
        return;
    }

    if (pending_marquee_) {
        int dx = pt.x - drag_down_pt_.x;
        int dy = pt.y - drag_down_pt_.y;
        int r = std::max(4, GetSystemMetricsForDpi(SM_CXDRAG, dpi_));
        if (dx * dx + dy * dy >= r * r) {
            WPARAM down_wp = pending_marquee_wp_;
            pending_marquee_ = false;
            pending_marquee_hit_ = -1;
            pending_marquee_wp_ = 0;
            bool ctrl  = (down_wp & MK_CONTROL) != 0;
            bool shift = (down_wp & MK_SHIFT) != 0;
            begin_marquee(drag_down_pt_, ctrl, shift);
            marquee_cur_ = pt;
            update_marquee_selection();
            ensure_anim_running();
        }
        return;
    }

    if (dragging_disk_split_) {
        int top_y = rc_disk_summary_.bottom + S(4);
        int avail = std::max(S(160), static_cast<int>(rc_content_.bottom - top_y));
        disk_split_ratio_ = std::clamp(static_cast<float>(pt.y - top_y) / static_cast<float>(avail), 0.25f, 0.80f);
        layout_disk_analyzer();
        invalidate_treemap();
        InvalidateRect(hwnd_, &rc_content_, FALSE);
        return;
    }
    if (dragging_splitter_) {
        int dx = pt.x - drag_start_x_;
        sidebar_w_ = std::clamp(drag_start_val_ + MulDiv(dx, 96, static_cast<int>(dpi_)), 140, 420);
        persist_sidebar_preferences();
        layout();
        sync_tab_glass_target(true);
        sync_sidebar_glass_target(true);
        InvalidateRect(hwnd_, nullptr, FALSE);
        return;
    }
    if (dragging_col_ >= 0) {
        int dx = pt.x - drag_start_x_;
        col_w_[dragging_col_] = std::clamp(drag_start_val_ + MulDiv(dx, 96, static_cast<int>(dpi_)), 70, 720);
        user_resized_cols_ = true;
        InvalidateRect(hwnd_, &rc_content_, FALSE);
        return;
    }
    if (dragging_sidebar_scrollbar_) {
        const int sb_content = static_cast<int>(sidebar_nodes_.size()) * sidebar_row_height() + S(12);
        const int sb_view = std::max(1, static_cast<int>(rc_sidebar_.bottom - rc_sidebar_.top));
        const int thumb_h = std::max(S(28), MulDiv(sb_view, sb_view, std::max(1, sb_content)));
        const int max_track = std::max(1, sb_view - thumb_h);
        const int rel_y = std::clamp(static_cast<int>(pt.y - rc_sidebar_.top - sidebar_scroll_drag_offset_), 0, max_track);
        sidebar_scroll_y_ = MulDiv(rel_y, std::max(0, sb_content - sb_view), max_track);
        clamp_scroll();
        persist_sidebar_preferences();
        InvalidateRect(hwnd_, &rc_sidebar_, FALSE);
        return;
    }
    if (dragging_scrollbar_) {
        RECT active_rc = is_this_pc_view(cur_tab()) ? rc_content_ : rc_list_;
        int view_h = std::max(1, static_cast<int>(active_rc.bottom - active_rc.top));
        int content_h = list_content_height();
        int thumb_h = std::max(S(28), MulDiv(view_h, view_h, std::max(1, content_h)));
        int max_track = std::max(1, view_h - thumb_h);
        int rel_y = std::clamp(static_cast<int>(pt.y - active_rc.top - scrollbar_drag_offset_), 0, max_track);
        cur_tab().scroll_y = MulDiv(rel_y, std::max(0, content_h - view_h), max_track);
        clamp_scroll();
        scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
        queue_visible_icons();
        InvalidateRect(hwnd_, &active_rc, FALSE);
        return;
    }
    if (dragging_marquee_) {
        marquee_cur_ = pt;
        update_marquee_selection();
        RECT active_rc = is_this_pc_view(cur_tab()) ? rc_content_ : rc_list_;
        int zone = S(28);
        if (pt.y < active_rc.top + zone || pt.y > active_rc.bottom - zone) {
            ensure_anim_running();
        }
        return;
    }

    int old_tab = hover_tab_, old_tc = hover_tab_close_, old_cap = hover_cap_;
    bool old_nt = hover_new_tab_;
    int old_nav = hover_nav_, old_cmd = hover_cmd_, old_st = hover_status_;
    int old_cr = hover_crumb_, old_cc = hover_crumb_chev_;
    int old_sb = hover_sidebar_, old_li = hover_list_, old_col = hover_col_, old_tpb = hover_thispc_btn_;
    bool old_sc = hover_scrollbar_;

    hover_tab_ = hover_tab_close_ = -1;
    hover_new_tab_ = false;
    hover_cap_ = 0;
    hover_nav_ = hover_cmd_ = hover_status_ = -1;
    hover_crumb_ = hover_crumb_chev_ = -1;
    hover_sidebar_ = hover_list_ = hover_col_ = hover_thispc_btn_ = -1;
    hover_scrollbar_ = false;

    std::wstring tip;

    if (pt_in(rc_cap_min_, pt)) { hover_cap_ = 1; tip = L"Minimize"; }
    else if (pt_in(rc_cap_max_, pt)) { hover_cap_ = 2; tip = IsZoomed(hwnd_) ? L"Restore" : L"Maximize"; }
    else if (pt_in(rc_cap_close_, pt)) { hover_cap_ = 3; tip = L"Close"; }
    else if (pt_in(rc_new_tab_, pt)) { hover_new_tab_ = true; tip = L"New tab (Ctrl+T)"; }
    else if (pt_in(rc_tabbar_, pt)) {
        for (int i = 0; i < static_cast<int>(tab_rects_.size()); ++i) {
            if (pt_in(tab_close_rects_[i], pt)) { hover_tab_ = i; hover_tab_close_ = i; tip = L"Close tab (Ctrl+W)"; break; }
            if (pt_in(tab_rects_[i], pt)) { hover_tab_ = i; tip = tabs_[i].path.empty() ? L"This PC" : tabs_[i].path; break; }
        }
    } else if (pt_in(rc_navbar_, pt)) {
        for (int i = 0; i < static_cast<int>(nav_buttons_.size()); ++i) {
            if (pt_in(nav_buttons_[i].rc, pt)) { hover_nav_ = i; tip = nav_buttons_[i].tooltip; break; }
        }
        if (hover_nav_ < 0 && pt_in(rc_addr_, pt) && !editing_address_) {
            for (int i = 0; i < static_cast<int>(breadcrumbs_.size()); ++i) {
                if (pt_in(breadcrumbs_[i].text_rc, pt)) { hover_crumb_ = i; break; }
                if (breadcrumbs_[i].has_chevron && pt_in(breadcrumbs_[i].chev_rc, pt)) { hover_crumb_chev_ = i; break; }
            }
        }
    } else if (pt_in(rc_commandbar_, pt)) {
        for (int i = 0; i < static_cast<int>(cmd_buttons_.size()); ++i) {
            if (pt_in(cmd_buttons_[i].rc, pt)) { hover_cmd_ = i; tip = cmd_buttons_[i].tooltip; break; }
        }
    } else if (pt_in(rc_statusbar_, pt)) {
        for (int i = 0; i < static_cast<int>(status_buttons_.size()); ++i) {
            if (pt_in(status_buttons_[i].rc, pt)) { hover_status_ = i; tip = status_buttons_[i].tooltip; break; }
        }
    } else if (pt_in(rc_sidebar_, pt)) {
        bool dummy = false;
        hover_sidebar_ = sidebar_hit_test(pt, dummy);
    } else if (pt_in(rc_header_, pt) && (!tabs_.empty() && !is_disk_analyzer_view(cur_tab()))) {
        int x = rc_header_.left + S(8);
        for (int c = 0; c < 4; ++c) {
            int cw = S(col_w_[c]);
            if (pt.x >= x && pt.x < x + cw) { hover_col_ = c; break; }
            x += cw;
        }
    } else if (pt_in(rc_content_, pt)) {
        if (!tabs_.empty() && is_disk_analyzer_view(cur_tab())) {
            disk_on_mouse_move(pt);
        } else {
            if (!tabs_.empty() && is_this_pc_view(cur_tab())) {
                for (int i = 0; i < static_cast<int>(thispc_action_btns_.size()); ++i) {
                    if (pt_in(thispc_action_btns_[i].rc, pt)) { hover_thispc_btn_ = i; tip = L"Open WizTree Disk Analyzer on " + thispc_action_btns_[i].arg; break; }
                }
            }
            RECT active_rc = is_this_pc_view(cur_tab()) ? rc_content_ : rc_list_;
            if (hover_thispc_btn_ < 0) {
                if (pt.x >= active_rc.right - S(14)) hover_scrollbar_ = true;
                else hover_list_ = list_hit_test(pt);
            }
        }
    }

    update_tooltip_text(tip);

    // Update gliding Liquid Glass hover lenses when hovered item changes.
    if (hover_nav_ != old_nav) {
        if (hover_nav_ >= 0 && hover_nav_ < static_cast<int>(nav_buttons_.size()) &&
            nav_buttons_[hover_nav_].enabled) {
            nav_hover_glass_.set_target(nav_buttons_[hover_nav_].rc, 1.0f, reduced_motion_);
        } else {
            nav_hover_glass_.alpha.set_target(0.0f, reduced_motion_);
        }
        ensure_anim_running();
    }
    if (hover_cmd_ != old_cmd) {
        if (hover_cmd_ >= 0 && hover_cmd_ < static_cast<int>(cmd_buttons_.size()) &&
            cmd_buttons_[hover_cmd_].enabled && !cmd_buttons_[hover_cmd_].active) {
            cmd_hover_glass_.set_target(cmd_buttons_[hover_cmd_].rc, 1.0f, reduced_motion_);
        } else {
            cmd_hover_glass_.alpha.set_target(0.0f, reduced_motion_);
        }
        ensure_anim_running();
    }
    if (hover_sidebar_ != old_sb) {
        bool hover_is_active = false;
        if (hover_sidebar_ >= 0 && hover_sidebar_ < static_cast<int>(sidebar_nodes_.size()) && !tabs_.empty()) {
            const auto& nd = sidebar_nodes_[hover_sidebar_];
            const std::wstring& cur_p = cur_tab().path;
            hover_is_active = (nd.kind == SidebarNode::Kind::ThisPC && cur_p.empty()) ||
                              (nd.kind == SidebarNode::Kind::RecycleBin && _wcsicmp(cur_p.c_str(), RECYCLE_BIN_PATH) == 0) ||
                              (nd.kind == SidebarNode::Kind::DiskAnalyzer && _wcsicmp(cur_p.c_str(), DISK_ANALYZER_PATH) == 0) ||
                              (!nd.path.empty() && !cur_p.empty() && _wcsicmp(nd.path.c_str(), cur_p.c_str()) == 0);
        }
        if (hover_sidebar_ >= 0 && hover_sidebar_ < static_cast<int>(sidebar_nodes_.size()) && !hover_is_active) {
            const int row_h = sidebar_row_height();
            const int sb_w = S(10);
            const int content_h = static_cast<int>(sidebar_nodes_.size()) * row_h + S(12);
            const int view_h = rc_sidebar_.bottom - rc_sidebar_.top;
            const bool has_sb = content_h > view_h;
            const int right_edge = rc_sidebar_.right - (has_sb ? sb_w + S(4) : S(6));
            int y = rc_sidebar_.top + S(6) + hover_sidebar_ * row_h - sidebar_scroll_y_;
            RECT row_r{ rc_sidebar_.left + S(6), y + S(1), right_edge, y + row_h - S(1) };
            sidebar_hover_glass_.set_target(row_r, 1.0f, reduced_motion_);
        } else {
            sidebar_hover_glass_.alpha.set_target(0.0f, reduced_motion_);
        }
        ensure_anim_running();
    }
    RECT old_li_rc = (old_li >= 0) ? list_item_rect(old_li) : RECT{};
    RECT new_li_rc = (hover_list_ >= 0) ? list_item_rect(hover_list_) : RECT{};
    if (hover_list_ != old_li) {
        bool hover_is_sel = (!tabs_.empty() && hover_list_ >= 0 &&
                             hover_list_ < static_cast<int>(cur_tab().selected.size()) &&
                             cur_tab().selected[hover_list_] != 0);
        if (hover_list_ >= 0 && !hover_is_sel) {
            list_hover_glass_.set_target(new_li_rc, 1.0f, reduced_motion_);
        } else {
            list_hover_glass_.alpha.set_target(0.0f, reduced_motion_);
        }
        prev_list_glass_rc_ = list_hover_glass_.current_rect();
        last_list_light_pt_ = pt;
        ensure_anim_running();
    }

    // Spatial + temporal specular deadband (>= 12 px and >= 24 ms) eliminates 1000 Hz mouse-move repaint storms.
    auto allow_light_repaint = [&](POINT& last_pt, int min_px) -> bool {
        if (reduced_motion_) return false;
        int dx = pt.x - last_pt.x;
        int dy = pt.y - last_pt.y;
        if (dx * dx + dy * dy < min_px * min_px) return false;
        ULONGLONG now_ms = GetTickCount64();
        if (now_ms - last_light_tick_ < 24) return false;
        last_pt = pt;
        last_light_tick_ = now_ms;
        return true;
    };

    if (hover_tab_ != old_tab || hover_tab_close_ != old_tc || hover_new_tab_ != old_nt || hover_cap_ != old_cap) {
        InvalidateRect(hwnd_, &rc_tabbar_, FALSE);
    } else if (hover_tab_ >= 0 && hover_tab_ < static_cast<int>(tab_rects_.size()) && allow_light_repaint(last_chrome_light_pt_, S(12))) {
        invalidate_clamped(hwnd_, tab_rects_[hover_tab_], rc_tabbar_, S(6));
    }

    if (hover_nav_ != old_nav || hover_crumb_ != old_cr || hover_crumb_chev_ != old_cc)
        InvalidateRect(hwnd_, &rc_navbar_, FALSE);

    if (hover_cmd_ != old_cmd) {
        InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
    } else if (hover_cmd_ >= 0 && hover_cmd_ < static_cast<int>(cmd_buttons_.size()) && allow_light_repaint(last_chrome_light_pt_, S(12))) {
        invalidate_clamped(hwnd_, cmd_buttons_[hover_cmd_].rc, rc_commandbar_, S(6));
    }

    if (hover_status_ != old_st)
        InvalidateRect(hwnd_, &rc_statusbar_, FALSE);

    if (hover_sidebar_ != old_sb) {
        const int row_h = sidebar_row_height();
        auto sb_row_rc = [&](int idx) -> RECT {
            if (idx < 0) return {};
            int y = rc_sidebar_.top + S(6) + idx * row_h - sidebar_scroll_y_;
            return { rc_sidebar_.left, y, rc_sidebar_.right, y + row_h };
        };
        if (reduced_motion_) {
            invalidate_clamped(hwnd_, sb_row_rc(old_sb), rc_sidebar_, S(4));
            invalidate_clamped(hwnd_, sb_row_rc(hover_sidebar_), rc_sidebar_, S(4));
        } else {
            RECT u = rect_union_nonempty(sb_row_rc(old_sb), sb_row_rc(hover_sidebar_));
            u = rect_union_nonempty(u, sidebar_hover_glass_.current_rect());
            invalidate_clamped(hwnd_, u, rc_sidebar_, S(6));
        }
    } else if (hover_sidebar_ >= 0 && allow_light_repaint(last_chrome_light_pt_, S(12))) {
        RECT sb_pill = (sidebar_hover_glass_.alpha.value > 0.05f) ? sidebar_hover_glass_.current_rect() : sidebar_active_glass_.current_rect();
        invalidate_clamped(hwnd_, sb_pill, rc_sidebar_, S(6));
    }

    if (hover_col_ != old_col || hover_scrollbar_ != old_sc || hover_thispc_btn_ != old_tpb) {
        InvalidateRect(hwnd_, &rc_content_, FALSE);
    } else if (hover_thispc_btn_ >= 0 && hover_thispc_btn_ < static_cast<int>(thispc_action_btns_.size()) &&
               allow_light_repaint(last_chrome_light_pt_, S(12))) {
        invalidate_clamped(hwnd_, thispc_action_btns_[hover_thispc_btn_].rc, rc_content_, S(6));
    } else if (hover_list_ != old_li) {
        if (reduced_motion_) {
            invalidate_clamped(hwnd_, old_li_rc, rc_content_, S(4));
            invalidate_clamped(hwnd_, new_li_rc, rc_content_, S(4));
        } else {
            RECT u = rect_union_nonempty(old_li_rc, new_li_rc);
            u = rect_union_nonempty(u, list_hover_glass_.current_rect());
            invalidate_clamped(hwnd_, u, rc_content_, S(8));
        }
    } else if (hover_list_ >= 0) {
        int thresh = (!tabs_.empty() && is_icon_view_mode(cur_tab().view_mode)) ? S(16) : S(12);
        if (allow_light_repaint(last_list_light_pt_, thresh)) {
            invalidate_clamped(hwnd_, new_li_rc, rc_content_, S(6));
        }
    }
}

void ExplorerWindow::on_lbutton_down(POINT pt, WPARAM wp) {
    SetFocus(hwnd_);
    if (media_viewer_.is_open() && media_viewer_.is_fullscreen()) {
        media_viewer_.on_lbutton_down(pt, wp);
        return;
    }
    if (keyboard_focus_visible_) {
        keyboard_focus_visible_ = false;
        InvalidateRect(hwnd_, nullptr, FALSE);
    }
    if (editing_rename_) commit_inline_rename(true);
    if (editing_address_ && !pt_in(rc_addr_, pt)) end_address_edit(false);

    auto S = [&](int px) { return dpi_scale(px, dpi_); };

    if (pt_in(rc_cap_min_, pt)) { ShowWindow(hwnd_, SW_MINIMIZE); return; }
    if (pt_in(rc_cap_close_, pt)) { PostMessageW(hwnd_, WM_CLOSE, 0, 0); return; }
    if (pt_in(rc_new_tab_, pt)) {
        if (media_viewer_.is_open()) media_viewer_.close();
        open_new_tab(L"", true);
        return;
    }

    if (pt_in(rc_tabbar_, pt)) {
        for (int i = 0; i < static_cast<int>(tab_rects_.size()); ++i) {
            if (pt_in(tab_close_rects_[i], pt)) {
                if (media_viewer_.is_open()) media_viewer_.close();
                close_tab(i);
                return;
            }
            if (pt_in(tab_rects_[i], pt)) { switch_tab(i); return; }
        }
        return;
    }

    if (media_viewer_.is_open()) {
        media_viewer_.on_lbutton_down(pt, wp);
        return;
    }

    if (pt_in(rc_navbar_, pt)) {
        for (int i = 0; i < static_cast<int>(nav_buttons_.size()); ++i) {
            if (pt_in(nav_buttons_[i].rc, pt) && nav_buttons_[i].enabled) {
                pressed_nav_ = i;
                execute_command(nav_buttons_[i].id);
                pressed_nav_ = -1;
                return;
            }
        }
        if (pt_in(rc_search_clear_, pt) && !tabs_.empty() && !cur_tab().filter_text.empty()) {
            SetWindowTextW(hwnd_search_edit_, L"");
            on_search_text_changed();
            return;
        }
        if (pt_in(rc_addr_, pt)) {
            for (int i = 0; i < static_cast<int>(breadcrumbs_.size()); ++i) {
                if (pt_in(breadcrumbs_[i].text_rc, pt)) {
                    navigate_to(breadcrumbs_[i].path, true);
                    return;
                }
                if (breadcrumbs_[i].has_chevron && pt_in(breadcrumbs_[i].chev_rc, pt)) {
                    show_breadcrumb_subdirs(i);
                    return;
                }
            }
            begin_address_edit();
            return;
        }
        return;
    }

    if (pt_in(rc_commandbar_, pt)) {
        for (int i = 0; i < static_cast<int>(cmd_buttons_.size()); ++i) {
            if (pt_in(cmd_buttons_[i].rc, pt) && cmd_buttons_[i].enabled) {
                pressed_cmd_ = i;
                InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
                execute_command(cmd_buttons_[i].id);
                pressed_cmd_ = -1;
                InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
                return;
            }
        }
        return;
    }

    if (pt_in(rc_statusbar_, pt)) {
        for (int i = 0; i < static_cast<int>(status_buttons_.size()); ++i) {
            if (pt_in(status_buttons_[i].rc, pt)) {
                execute_command(status_buttons_[i].id);
                return;
            }
        }
        return;
    }

    if (pt_in(rc_splitter_, pt)) {
        dragging_splitter_ = true;
        drag_start_x_ = pt.x;
        drag_start_val_ = sidebar_w_;
        SetCapture(hwnd_);
        return;
    }

    if (pt_in(rc_sidebar_, pt)) {
        focus_zone_ = FocusZone::Sidebar;
        const int sb_content = static_cast<int>(sidebar_nodes_.size()) * sidebar_row_height() + S(12);
        const int sb_view = std::max(1, static_cast<int>(rc_sidebar_.bottom - rc_sidebar_.top));
        if (sb_content > sb_view && pt.x >= rc_sidebar_.right - S(14)) {
            const int thumb_h = std::max(S(28), MulDiv(sb_view, sb_view, sb_content));
            const int max_scroll = std::max(1, sb_content - sb_view);
            const int thumb_y = rc_sidebar_.top + MulDiv(sb_view - thumb_h, sidebar_scroll_y_, max_scroll);
            if (pt.y >= thumb_y && pt.y <= thumb_y + thumb_h) {
                sidebar_scroll_drag_offset_ = pt.y - thumb_y;
            } else {
                sidebar_scroll_drag_offset_ = thumb_h / 2;
                const int rel = std::clamp(static_cast<int>(pt.y - rc_sidebar_.top - sidebar_scroll_drag_offset_), 0,
                                           std::max(1, sb_view - thumb_h));
                sidebar_scroll_y_ = MulDiv(rel, max_scroll, std::max(1, sb_view - thumb_h));
            }
            dragging_sidebar_scrollbar_ = true;
            SetCapture(hwnd_);
            persist_sidebar_preferences();
            InvalidateRect(hwnd_, &rc_sidebar_, FALSE);
            return;
        }
        bool on_chev = false;
        int idx = sidebar_hit_test(pt, on_chev);
        if (idx >= 0) {
            focus_btn_idx_ = idx;
            if (on_chev) {
                toggle_sidebar_node(idx);
            } else if (sidebar_nodes_[idx].kind == SidebarNode::Kind::RecycleBin) {
                navigate_to(RECYCLE_BIN_PATH, true);
            } else if (sidebar_nodes_[idx].kind == SidebarNode::Kind::DiskAnalyzer) {
                open_disk_analyzer();
            } else if (sidebar_nodes_[idx].kind == SidebarNode::Kind::ThisPC) {
                navigate_to(L"", true);
            } else if (!sidebar_nodes_[idx].path.empty()) {
                navigate_to(sidebar_nodes_[idx].path, true);
            }
        }
        return;
    }

    // The settings scrollbar is a real draggable control (not just a painted thumb).
    if (!tabs_.empty() && cur_tab().settings_view && !IsRectEmpty(&rc_settings_scroll_track_) &&
        pt_in(rc_settings_scroll_track_, pt)) {
        const int thumb_h = std::max(1, static_cast<int>(rc_settings_scroll_thumb_.bottom - rc_settings_scroll_thumb_.top));
        const int track_h = std::max(1, static_cast<int>(rc_settings_scroll_track_.bottom - rc_settings_scroll_track_.top));
        const int body_h = std::max(1, static_cast<int>(rc_content_.bottom - rc_settings_scroll_track_.top));
        if (pt_in(rc_settings_scroll_thumb_, pt)) {
            settings_scroll_drag_offset_ = pt.y - rc_settings_scroll_thumb_.top;
        } else {
            settings_scroll_y_ = std::clamp(settings_scroll_y_ + (pt.y < rc_settings_scroll_thumb_.top ? -body_h : body_h),
                                            0, settings_scroll_max_);
            settings_scroll_drag_offset_ = thumb_h / 2;
        }
        dragging_settings_scrollbar_ = true;
        SetCapture(hwnd_);
        InvalidateRect(hwnd_, &rc_content_, FALSE);
        return;
    }

    // Settings controls have explicit hit targets inside their own workspace tab.
    if (!tabs_.empty() && cur_tab().settings_view && pt_in(rc_content_, pt)) {
        for (const auto& hit : settings_hits_) {
            if (pt_in(hit.rc, pt)) { activate_settings_control(hit.id); return; }
        }
        return;
    }

    // Route Disk Analyzer pane interactions before standard list header/item logic.
    if (!tabs_.empty() && is_disk_analyzer_view(cur_tab()) && pt_in(rc_content_, pt)) {
        focus_zone_ = FocusZone::FileList;
        disk_on_lbutton_down(pt, wp);
        return;
    }

    // Actionable buttons in Empty / Error / Search states.
    if (pt_in(rc_search_stop_, pt)) { cancel_deep_search(); InvalidateRect(hwnd_, &rc_content_, FALSE); return; }
    if (pt_in(rc_error_retry_, pt)) { refresh_current(false); return; }
    if (pt_in(rc_error_thispc_, pt)) { navigate_to(L"", true); return; }
    if (pt_in(rc_empty_cta_, pt)) {
        if (!cur_tab().filter_text.empty()) {
            SetWindowTextW(hwnd_search_edit_, L"");
            on_search_text_changed();
        } else {
            do_create_folder();
        }
        return;
    }

    // Column header click (sort) or divider drag (resize).
    if (pt_in(rc_header_, pt)) {
        int x = rc_header_.left + S(8);
        for (int c = 0; c < 4; ++c) {
            int cw = S(col_w_[c]);
            if (std::abs(pt.x - (x + cw)) <= S(5)) {
                dragging_col_ = c;
                drag_start_x_ = pt.x;
                drag_start_val_ = col_w_[c];
                SetCapture(hwnd_);
                return;
            }
            if (pt.x >= x && pt.x < x + cw) {
                auto& tab = cur_tab();
                SortColumn target = static_cast<SortColumn>(c);
                if (tab.sort_col == target) tab.sort_asc = !tab.sort_asc;
                else {
                    tab.sort_col = target;
                    // Match Windows 11 Explorer: Date modified / Date deleted / Size default to descending (newest/largest first).
                    bool newest_first = (target == SortColumn::Size) ||
                                        (!tab.snapshot.is_recycle_bin && target == SortColumn::DateModified) ||
                                        (tab.snapshot.is_recycle_bin && target == SortColumn::Type);
                    tab.sort_asc = !newest_first;
                }
                apply_sort_and_filter();
                InvalidateRect(hwnd_, &rc_content_, FALSE);
                InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
                return;
            }
            x += cw;
        }
        return;
    }

    // Scrollbar drag or list selection / marquee.
    if (pt_in(rc_content_, pt)) {
        focus_zone_ = FocusZone::FileList;
        if (!tabs_.empty() && is_this_pc_view(cur_tab())) {
            for (const auto& b : thispc_action_btns_) {
                if (pt_in(b.rc, pt)) {
                    open_disk_analyzer(b.arg);
                    return;
                }
            }
        }
        RECT active_rc = is_this_pc_view(cur_tab()) ? rc_content_ : rc_list_;
        int content_h = list_content_height();
        int view_h = std::max(1, static_cast<int>(active_rc.bottom - active_rc.top));
        if (content_h > view_h && pt.x >= active_rc.right - S(14)) {
            int thumb_h = std::max(S(28), MulDiv(view_h, view_h, content_h));
            int max_scroll = std::max(1, content_h - view_h);
            int thumb_y = active_rc.top + MulDiv(view_h - thumb_h, cur_tab().scroll_y, max_scroll);
            if (pt.y >= thumb_y && pt.y <= thumb_y + thumb_h) {
                scrollbar_drag_offset_ = pt.y - thumb_y;
            } else {
                scrollbar_drag_offset_ = thumb_h / 2;
                int rel_y = std::clamp(static_cast<int>(pt.y - active_rc.top - scrollbar_drag_offset_), 0, std::max(1, view_h - thumb_h));
                cur_tab().scroll_y = MulDiv(rel_y, max_scroll, std::max(1, view_h - thumb_h));
                clamp_scroll();
                scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
            }
            dragging_scrollbar_ = true;
            SetCapture(hwnd_);
            InvalidateRect(hwnd_, &active_rc, FALSE);
            return;
        }

        int hit = list_hit_test(pt);
        bool ctrl  = (wp & MK_CONTROL) != 0;
        bool shift = (wp & MK_SHIFT) != 0;
        if (hit >= 0) {
            bool already_sel = (hit < static_cast<int>(cur_tab().selected.size()) && cur_tab().selected[hit] != 0);
            bool on_handle   = is_on_item_drag_handle(hit, pt);

            if (shift && !ctrl) {
                int anchor = (cur_tab().anchor_index >= 0) ? cur_tab().anchor_index : hit;
                select_range(anchor, hit);
            } else if (already_sel && !ctrl) {
                // Already-selected row: dragging anywhere on the row moves/copies all selected items.
                pending_deselect_others_ = (selected_count() > 1);
                pending_ctrl_toggle_ = false;
                pending_file_drag_ = true;
                pending_drag_hit_ = hit;
                drag_down_pt_ = pt;
                rename_hold_hit_ = hit;
                SetTimer(hwnd_, RENAME_HOLD_TIMER_ID, 300, nullptr);
                SetCapture(hwnd_);
            } else if (already_sel && ctrl && on_handle) {
                // Ctrl+down on selected label: click deselects it, drag copies all selected items.
                pending_deselect_others_ = false;
                pending_ctrl_toggle_ = true;
                pending_file_drag_ = true;
                pending_drag_hit_ = hit;
                drag_down_pt_ = pt;
                SetCapture(hwnd_);
            } else if (on_handle && !ctrl) {
                // Unselected item grabbed on icon/filename label: select immediately + arm OLE file drag.
                select_single(hit);
                pending_deselect_others_ = false;
                pending_ctrl_toggle_ = false;
                pending_file_drag_ = true;
                pending_drag_hit_ = hit;
                drag_down_pt_ = pt;
                rename_hold_hit_ = hit;
                SetTimer(hwnd_, RENAME_HOLD_TIMER_ID, 300, nullptr);
                SetCapture(hwnd_);
            } else {
                // Unselected row sub-columns (Date modified/Type/Size), trailing whitespace, or Ctrl+down:
                // Click selects/toggles the row; dragging beyond threshold starts marquee box selection.
                pending_marquee_ = true;
                pending_marquee_hit_ = hit;
                pending_marquee_wp_ = wp;
                drag_down_pt_ = pt;
                SetCapture(hwnd_);
            }
        } else {
            begin_marquee(pt, ctrl, shift);
            if (!ctrl && !shift) {
                clear_selection();
                layout_chrome_buttons();
            }
            SetCapture(hwnd_);
        }
        InvalidateRect(hwnd_, &rc_content_, FALSE);
        InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
        InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
        if (show_detail_pane_) InvalidateRect(hwnd_, &rc_detailpane_, FALSE);
    }
}

void ExplorerWindow::on_lbutton_up(POINT pt, WPARAM /*wp*/) {
    if (dragging_settings_scrollbar_) {
        dragging_settings_scrollbar_ = false;
        ReleaseCapture();
        const DWORD saved_scroll = static_cast<DWORD>(settings_scroll_y_);
        RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"SettingsScrollY", REG_DWORD,
                        &saved_scroll, sizeof(saved_scroll));
        return;
    }
    KillTimer(hwnd_, RENAME_HOLD_TIMER_ID);
    rename_hold_hit_ = -1;
    if (media_viewer_.is_open()) {
        media_viewer_.on_lbutton_up(pt);
        return;
    }
    if (pending_file_drag_) {
        pending_file_drag_ = false;
        int hit = pending_drag_hit_;
        bool deselect = pending_deselect_others_;
        bool ctrl_tog = pending_ctrl_toggle_;
        pending_deselect_others_ = false;
        pending_ctrl_toggle_ = false;
        pending_drag_hit_ = -1;
        ReleaseCapture();
        if (hit >= 0) {
            if (ctrl_tog) toggle_select(hit);
            else if (deselect) select_single(hit);
            if (ctrl_tog || deselect) {
                InvalidateRect(hwnd_, &rc_content_, FALSE);
                InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
                InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
                if (show_detail_pane_) InvalidateRect(hwnd_, &rc_detailpane_, FALSE);
            }
        }
        return;
    }
    if (pending_marquee_) {
        int hit = pending_marquee_hit_;
        WPARAM down_wp = pending_marquee_wp_;
        pending_marquee_ = false;
        pending_marquee_hit_ = -1;
        pending_marquee_wp_ = 0;
        ReleaseCapture();
        if (hit >= 0) {
            if (down_wp & MK_CONTROL) {
                toggle_select(hit);
            } else if (down_wp & MK_SHIFT) {
                int anchor = (cur_tab().anchor_index >= 0) ? cur_tab().anchor_index : hit;
                select_range(anchor, hit);
            } else {
                select_single(hit);
            }
            InvalidateRect(hwnd_, &rc_content_, FALSE);
            InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
            InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
            if (show_detail_pane_) InvalidateRect(hwnd_, &rc_detailpane_, FALSE);
        }
        return;
    }
    if (dragging_disk_split_ || dragging_splitter_ || dragging_col_ >= 0 || dragging_scrollbar_ || dragging_sidebar_scrollbar_ || dragging_marquee_) {
        dragging_disk_split_ = false;
        dragging_splitter_ = false;
        dragging_col_ = -1;
        dragging_scrollbar_ = false;
        dragging_sidebar_scrollbar_ = false;
        persist_sidebar_preferences();
        bool was_marquee = dragging_marquee_;
        dragging_marquee_ = false;
        marquee_base_sel_.clear();
        ReleaseCapture();
        if (was_marquee) {
            if (show_detail_pane_) {
                request_preview_for_selection();
                InvalidateRect(hwnd_, &rc_detailpane_, FALSE);
            }
            if (deferred_dir_refresh_) {
                deferred_dir_refresh_ = false;
                refresh_current(true);
            } else {
                InvalidateRect(hwnd_, &rc_content_, FALSE);
                InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
                InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
            }
        }
    }
}

void ExplorerWindow::on_lbutton_dblclk(POINT pt) {
    KillTimer(hwnd_, RENAME_HOLD_TIMER_ID);
    rename_hold_hit_ = -1;
    if (media_viewer_.is_open()) {
        media_viewer_.on_lbutton_dblclk(pt);
        return;
    }
    // Rapid clicks on navbar (Back/Forward/Up), commandbar, statusbar (Zoom +/-), or tab controls
    // must fire every click instead of getting swallowed by WM_LBUTTONDBLCLK.
    if (pt_in(rc_navbar_, pt) || pt_in(rc_commandbar_, pt) || pt_in(rc_statusbar_, pt)) {
        on_lbutton_down(pt, 0);
        return;
    }
    if (pt_in(rc_tabbar_, pt)) {
        if (pt_in(rc_new_tab_, pt) || pt_in(rc_cap_min_, pt) || pt_in(rc_cap_close_, pt)) {
            on_lbutton_down(pt, 0);
            return;
        }
        for (const auto& cr : tab_close_rects_) {
            if (pt_in(cr, pt)) { on_lbutton_down(pt, 0); return; }
        }
    }
    if (pending_file_drag_ || pending_marquee_) {
        pending_file_drag_ = false;
        pending_deselect_others_ = false;
        pending_ctrl_toggle_ = false;
        pending_drag_hit_ = -1;
        pending_marquee_ = false;
        pending_marquee_hit_ = -1;
        pending_marquee_wp_ = 0;
        ReleaseCapture();
    }
    if (pt_in(rc_content_, pt)) {
        if (!tabs_.empty() && is_disk_analyzer_view(cur_tab())) {
            disk_on_lbutton_dblclk(pt);
            return;
        }
        int hit = list_hit_test(pt);
        if (hit >= 0) {
            select_single(hit);
            open_focused_item();
        }
    }
}

void ExplorerWindow::on_mbutton_down(POINT pt) {
    if (pt_in(rc_tabbar_, pt)) {
        for (int i = 0; i < static_cast<int>(tab_rects_.size()); ++i) {
            if (pt_in(tab_rects_[i], pt)) { close_tab(i); return; }
        }
    }
    bool dummy = false;
    int sb = sidebar_hit_test(pt, dummy);
    if (sb >= 0) {
        if (sidebar_nodes_[sb].kind == SidebarNode::Kind::RecycleBin) {
            open_new_tab(RECYCLE_BIN_PATH, false);
            return;
        }
        if (sidebar_nodes_[sb].kind == SidebarNode::Kind::DiskAnalyzer) {
            open_new_tab(DISK_ANALYZER_PATH, false);
            return;
        }
        if (!sidebar_nodes_[sb].path.empty()) {
            open_new_tab(sidebar_nodes_[sb].path, false);
            return;
        }
    }
    int hit = list_hit_test(pt);
    if (hit >= 0 && !tabs_.empty()) {
        if (is_this_pc_view(cur_tab())) {
            if (hit < static_cast<int>(known_folders_.size())) open_new_tab(known_folders_[hit].path, false);
            else {
                int di = hit - static_cast<int>(known_folders_.size());
                if (di >= 0 && di < static_cast<int>(drives_.size())) open_new_tab(drives_[di].root, false);
            }
        } else if (hit < static_cast<int>(cur_tab().snapshot.view_indices.size())) {
            const auto& e = cur_tab().snapshot.entries[cur_tab().snapshot.view_indices[hit]];
            if (e.attributes & FILE_ATTRIBUTE_DIRECTORY) {
                open_new_tab(cur_tab().snapshot.full_path_of(e), false);
            }
        }
    }
}

void ExplorerWindow::on_rbutton_up(POINT pt) {
    if (media_viewer_.is_open() && (media_viewer_.is_fullscreen() || !pt_in(rc_tabbar_, pt))) {
        media_viewer_.on_rbutton_up(pt);
        return;
    }
    if (keyboard_focus_visible_) {
        keyboard_focus_visible_ = false;
        InvalidateRect(hwnd_, nullptr, FALSE);
    }
    if (pt_in(rc_sidebar_, pt)) {
        bool on_chevron = false;
        show_sidebar_context_menu(sidebar_hit_test(pt, on_chevron), pt);
        return;
    }
    if (pt_in(rc_content_, pt)) {
        if (!tabs_.empty() && is_disk_analyzer_view(cur_tab())) {
            disk_on_rbutton_up(pt);
            return;
        }
        int hit = list_hit_test(pt);
        if (hit >= 0) {
            if (hit >= static_cast<int>(cur_tab().selected.size()) || !cur_tab().selected[hit]) {
                select_single(hit);
                InvalidateRect(hwnd_, &rc_content_, FALSE);
                InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
                InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
            }
        } else {
            clear_selection();
            InvalidateRect(hwnd_, &rc_content_, FALSE);
        }
        show_context_menu_at(pt);
    }
}

void ExplorerWindow::on_mouse_wheel(int delta, WPARAM wp, POINT pt) {
    if (media_viewer_.is_open()) {
        media_viewer_.on_mouse_wheel(delta, wp, pt);
        return;
    }
    if (delta == 0) return;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    // Precision Touchpad pinch-to-zoom sets MK_CONTROL in WPARAM without physical VK_CONTROL.
    const bool pinch_ctrl = ((GET_KEYSTATE_WPARAM(wp) & MK_CONTROL) != 0) || (GetKeyState(VK_CONTROL) < 0);
    if (pinch_ctrl && !tabs_.empty() &&
        !is_this_pc_view(cur_tab()) && !is_disk_analyzer_view(cur_tab())) {
        float steps = static_cast<float>(delta) / static_cast<float>(WHEEL_DELTA);
        if (steps != 0.0f) apply_zoom_steps(steps);
        return;
    }

    // Exact fractional scroll accumulator for Windows Precision Touchpad high-res wheel deltas.
    float fstep = -(static_cast<float>(delta) / static_cast<float>(WHEEL_DELTA)) * static_cast<float>(S(84));
    wheel_scroll_accum_ += fstep;
    int step = static_cast<int>(std::trunc(wheel_scroll_accum_));
    if (step == 0) return;
    wheel_scroll_accum_ -= static_cast<float>(step);

    if (!tabs_.empty() && cur_tab().settings_view && pt_in(rc_content_, pt)) {
        settings_scroll_y_ = std::clamp(settings_scroll_y_ + step, 0, settings_scroll_max_);
        const DWORD saved_scroll = static_cast<DWORD>(settings_scroll_y_);
        RegSetKeyValueW(HKEY_CURRENT_USER, kSettingsRegKey, L"SettingsScrollY", REG_DWORD,
                        &saved_scroll, sizeof(saved_scroll));
        InvalidateRect(hwnd_, &rc_content_, FALSE);
    } else if (pt_in(rc_sidebar_, pt)) {
        sidebar_scroll_y_ += step;
        clamp_scroll();
        persist_sidebar_preferences();
        sync_sidebar_glass_target(true);
        InvalidateRect(hwnd_, &rc_sidebar_, FALSE);
    } else if (!tabs_.empty() && is_disk_analyzer_view(cur_tab())) {
        disk_on_mouse_wheel(delta, pt);
    } else if (!tabs_.empty()) {
        RECT active_rc = is_this_pc_view(cur_tab()) ? rc_content_ : rc_list_;
        int view_h = std::max(1, static_cast<int>(active_rc.bottom - active_rc.top));
        int max_y = std::max(0, list_content_height() - view_h);
        if (dragging_marquee_ || reduced_motion_ || std::abs(delta) < WHEEL_DELTA) {
            // Precision Touchpad sends 60-120Hz smooth fractional deltas directly; apply 1:1 with zero lag.
            cur_tab().scroll_y = std::clamp(cur_tab().scroll_y + step, 0, max_y);
            scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
            queue_visible_icons();
            if (dragging_marquee_) update_marquee_selection();
            else InvalidateRect(hwnd_, &rc_content_, FALSE);
        } else {
            if (!scroll_spring_.initialized) {
                scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
            }
            float target = std::clamp(scroll_spring_.target + static_cast<float>(step), 0.0f, static_cast<float>(max_y));
            scroll_spring_.set_target(target, false);
            ensure_anim_running();
        }
    }
}

void ExplorerWindow::on_key_down(WPARAM vk) {
    if (media_viewer_.is_open()) {
        media_viewer_.on_key_down(vk);
        return;
    }
    if (tabs_.empty()) return;
    const bool ctrl  = (GetKeyState(VK_CONTROL) < 0);
    const bool shift = (GetKeyState(VK_SHIFT) < 0);
    const bool alt   = (GetKeyState(VK_MENU) < 0);

    if (vk == VK_APPS || (vk == VK_F10 && shift)) {
        if (focus_zone_ == FocusZone::Sidebar) {
            const int top = rc_sidebar_.top + dpi_scale(6, dpi_) + focus_btn_idx_ * sidebar_row_height();
            show_sidebar_context_menu(focus_btn_idx_, {rc_sidebar_.left + dpi_scale(24, dpi_),
                std::clamp<int>(top + sidebar_row_height() - sidebar_scroll_y_, rc_sidebar_.top, rc_sidebar_.bottom)});
        } else if (focus_zone_ == FocusZone::FileList && !is_disk_analyzer_view(cur_tab())) {
            POINT pt{rc_list_.left + dpi_scale(12, dpi_), rc_list_.top + dpi_scale(12, dpi_)};
            if (cur_tab().focus_index >= 0) {
                ensure_visible(cur_tab().focus_index);
                const RECT item = list_item_rect(cur_tab().focus_index);
                pt = {item.left + dpi_scale(12, dpi_), item.bottom};
            }
            show_context_menu_at(pt);
        }
        return;
    }

    // Global Windows 11 File Explorer shortcuts.
    if (alt) {
        if (vk == VK_LEFT)   { navigate_back(); return; }
        if (vk == VK_RIGHT)  { navigate_forward(); return; }
        if (vk == VK_UP)     { navigate_up(); return; }
        if (vk == 'D')       { begin_address_edit(); return; }
        if (vk == 'P')       { execute_command(CMD_DETAIL_PANE); return; }
        if (vk == VK_RETURN) {
            auto paths = selected_full_paths();
            if (paths.empty() && !cur_tab().path.empty()) paths.push_back(cur_tab().path);
            shell_show_properties(hwnd_, paths);
            return;
        }
    }

    if (ctrl) {
        if (vk == 'T') { open_new_tab(L"", true); return; }
        if (vk == 'W') { close_tab(active_tab_); return; }
        if (vk == VK_TAB) {
            int n = static_cast<int>(tabs_.size());
            if (n > 1) switch_tab((active_tab_ + (shift ? n - 1 : 1)) % n);
            return;
        }
        if (vk >= '1' && vk <= '9') {
            int idx = static_cast<int>(vk - '1');
            if (idx < static_cast<int>(tabs_.size())) switch_tab(idx);
            return;
        }
        if (vk == 'L') { begin_address_edit(); return; }
        if (vk == 'F' || vk == 'E') { begin_search_focus(); return; }
        if (vk == 'R') { icons_.clear_ext_cache(); refresh_current(true); return; }
        if (vk == 'A') { select_all(); return; }
        if (vk == 'X') { do_cut_copy(true); return; }
        if (vk == 'C' && shift) { do_copy_path(); return; }
        if (vk == 'C') { do_cut_copy(false); return; }
        if (vk == 'V') { do_paste(); return; }
        if (vk == 'N' && shift) { do_create_folder(); return; }
        if (vk == 'D' && shift) { execute_command(CMD_DISK_ANALYZER); return; }
        if (vk == 'H') { show_hidden_ = !show_hidden_; refresh_current(true); return; }
        if (vk == VK_OEM_PLUS || vk == VK_ADD) { apply_zoom_steps(1.0f); return; }
        if (vk == VK_OEM_MINUS || vk == VK_SUBTRACT) { apply_zoom_steps(-1.0f); return; }
        if (vk == '0' || vk == VK_NUMPAD0) { reset_zoom(); return; }
    }

    if (vk == VK_F5) {
        if (is_disk_analyzer_view(cur_tab())) {
            start_disk_scan(disk_target_path_.empty() ? L"C:\\" : disk_target_path_);
        } else {
            icons_.clear_ext_cache();
            refresh_current(true);
        }
        return;
    }
    if (is_disk_analyzer_view(cur_tab()) && focus_zone_ == FocusZone::FileList) {
        if (disk_on_key_down(vk)) return;
    }
    if (vk == VK_F2) { begin_inline_rename(); return; }
    if (vk == VK_DELETE) { do_delete(shift); return; }
    if (vk == VK_BACK) { navigate_up(); return; }

    // Zone traversal via Tab / Shift+Tab (keyboard accessibility R-32).
    if (vk == VK_TAB) {
        keyboard_focus_visible_ = true;
        static const FocusZone order[] = {
            FocusZone::TabBar, FocusZone::NavBar, FocusZone::CommandBar,
            FocusZone::Sidebar, FocusZone::FileList, FocusZone::StatusBar
        };
        int cur = 0;
        for (int i = 0; i < 6; ++i) if (order[i] == focus_zone_) { cur = i; break; }
        cur = (cur + (shift ? 5 : 1)) % 6;
        focus_zone_ = order[cur];
        focus_btn_idx_ = 0;
        if (focus_zone_ == FocusZone::FileList && cur_tab().focus_index < 0 && list_item_count() > 0) {
            select_single(0);
        }
        InvalidateRect(hwnd_, nullptr, FALSE);
        return;
    }

    if (vk == VK_ESCAPE) {
        if (dragging_marquee_ || pending_marquee_) {
            bool was_dragging = dragging_marquee_;
            dragging_marquee_ = false;
            pending_marquee_ = false;
            pending_marquee_hit_ = -1;
            pending_marquee_wp_ = 0;
            if (was_dragging) {
                if (marquee_base_sel_.size() == cur_tab().selected.size()) {
                    cur_tab().selected = marquee_base_sel_;
                } else {
                    clear_selection();
                }
            }
            marquee_base_sel_.clear();
            ReleaseCapture();
            layout_chrome_buttons();
            InvalidateRect(hwnd_, &rc_content_, FALSE);
            InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
            InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
            return;
        }
        if (!cur_tab().filter_text.empty()) {
            SetWindowTextW(hwnd_search_edit_, L"");
            on_search_text_changed();
        } else {
            clear_selection();
            focus_zone_ = FocusZone::FileList;
            InvalidateRect(hwnd_, nullptr, FALSE);
        }
        return;
    }

    // Keyboard activation inside toolbar/sidebar/status zones.
    if (focus_zone_ == FocusZone::CommandBar) {
        int n = static_cast<int>(cmd_buttons_.size());
        if (vk == VK_RIGHT && n > 0) focus_btn_idx_ = (focus_btn_idx_ + 1) % n;
        else if (vk == VK_LEFT && n > 0) focus_btn_idx_ = (focus_btn_idx_ + n - 1) % n;
        else if ((vk == VK_RETURN || vk == VK_SPACE) && focus_btn_idx_ >= 0 && focus_btn_idx_ < n && cmd_buttons_[focus_btn_idx_].enabled) {
            execute_command(cmd_buttons_[focus_btn_idx_].id);
        }
        InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
        return;
    }
    if (focus_zone_ == FocusZone::NavBar) {
        int n = static_cast<int>(nav_buttons_.size());
        if (vk == VK_RIGHT && n > 0) focus_btn_idx_ = (focus_btn_idx_ + 1) % n;
        else if (vk == VK_LEFT && n > 0) focus_btn_idx_ = (focus_btn_idx_ + n - 1) % n;
        else if ((vk == VK_RETURN || vk == VK_SPACE) && focus_btn_idx_ >= 0 && focus_btn_idx_ < n && nav_buttons_[focus_btn_idx_].enabled) {
            execute_command(nav_buttons_[focus_btn_idx_].id);
        }
        InvalidateRect(hwnd_, &rc_navbar_, FALSE);
        return;
    }
    if (focus_zone_ == FocusZone::StatusBar) {
        int n = static_cast<int>(status_buttons_.size());
        if ((vk == VK_RIGHT || vk == VK_LEFT) && n > 0) focus_btn_idx_ = (focus_btn_idx_ + 1) % n;
        else if ((vk == VK_RETURN || vk == VK_SPACE) && focus_btn_idx_ >= 0 && focus_btn_idx_ < n) {
            execute_command(status_buttons_[focus_btn_idx_].id);
        }
        InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
        return;
    }
    if (focus_zone_ == FocusZone::Sidebar) {
        int n = static_cast<int>(sidebar_nodes_.size());
        if (vk == VK_DOWN && n > 0) {
            do { focus_btn_idx_ = (focus_btn_idx_ + 1) % n; } while (sidebar_nodes_[focus_btn_idx_].kind == SidebarNode::Kind::Header);
        } else if (vk == VK_UP && n > 0) {
            do { focus_btn_idx_ = (focus_btn_idx_ + n - 1) % n; } while (sidebar_nodes_[focus_btn_idx_].kind == SidebarNode::Kind::Header);
        } else if (vk == VK_RIGHT && focus_btn_idx_ >= 0 && focus_btn_idx_ < n && sidebar_nodes_[focus_btn_idx_].expandable && !sidebar_nodes_[focus_btn_idx_].expanded) {
            toggle_sidebar_node(focus_btn_idx_);
        } else if (vk == VK_LEFT && focus_btn_idx_ >= 0 && focus_btn_idx_ < n && sidebar_nodes_[focus_btn_idx_].expanded) {
            toggle_sidebar_node(focus_btn_idx_);
        } else if ((vk == VK_RETURN || vk == VK_SPACE) && focus_btn_idx_ >= 0 && focus_btn_idx_ < n) {
            const auto& nd = sidebar_nodes_[focus_btn_idx_];
            if (nd.kind == SidebarNode::Kind::ThisPC) navigate_to(L"", true);
            else if (nd.kind == SidebarNode::Kind::RecycleBin) navigate_to(RECYCLE_BIN_PATH, true);
            else if (nd.kind == SidebarNode::Kind::DiskAnalyzer) open_disk_analyzer();
            else if (!nd.path.empty()) navigate_to(nd.path, true);
        }
        InvalidateRect(hwnd_, &rc_sidebar_, FALSE);
        return;
    }

    // FileList navigation & Space Quick Look for media files.
    if (vk == VK_SPACE && !is_this_pc_view(cur_tab()) && !is_disk_analyzer_view(cur_tab()) && !cur_tab().snapshot.is_recycle_bin) {
        int vi = cur_tab().focus_index;
        if (vi < 0) {
            for (int i = 0; i < static_cast<int>(cur_tab().selected.size()); ++i) {
                if (cur_tab().selected[i]) { vi = i; break; }
            }
        }
        if (vi >= 0 && vi < static_cast<int>(cur_tab().snapshot.view_indices.size())) {
            const auto& e = cur_tab().snapshot.entries[cur_tab().snapshot.view_indices[vi]];
            if (!(e.attributes & FILE_ATTRIBUTE_DIRECTORY)) {
                std::wstring full = cur_tab().snapshot.full_path_of(e);
                if (classify_media_file(full) != MediaKind::None) {
                    open_media_file(full);
                    return;
                }
            }
        }
    }
    if (vk == VK_RETURN) {
        if (!cur_tab().path.empty() && cur_tab().snapshot.error_code != ERROR_SUCCESS) {
            refresh_current(false);
        } else {
            open_focused_item();
        }
        return;
    }

    int count = list_item_count();
    if (count == 0) return;

    auto& tab = cur_tab();
    int cur = (tab.focus_index >= 0) ? tab.focus_index : 0;
    int next = cur;

    int cols = 1;
    if (!is_this_pc_view(tab) && tab.view_mode != ViewMode::Details) {
        auto S = [&](int px) { return dpi_scale(px, dpi_); };
        if (tab.view_mode == ViewMode::List) {
            int avail_w = std::max<int>(S(210), (rc_list_.right - rc_list_.left) - S(28));
            cols = std::max(1, avail_w / S(210));
        } else {
            cols = compute_icon_grid(tab, rc_list_).cols;
        }
    }

    switch (vk) {
        case VK_DOWN:  next = std::min(count - 1, cur + cols); break;
        case VK_UP:    next = std::max(0, cur - cols); break;
        case VK_RIGHT: next = std::min(count - 1, cur + 1); break;
        case VK_LEFT:  next = std::max(0, cur - 1); break;
        case VK_HOME:  next = 0; break;
        case VK_END:   next = count - 1; break;
        case VK_NEXT:  next = std::min(count - 1, cur + 15 * cols); break;
        case VK_PRIOR: next = std::max(0, cur - 15 * cols); break;
        default: return;
    }
    keyboard_focus_visible_ = true;

    if (shift) {
        int anchor = (tab.anchor_index >= 0) ? tab.anchor_index : cur;
        select_range(anchor, next);
    } else {
        select_single(next);
    }
    ensure_visible(next);
    queue_visible_icons();
    InvalidateRect(hwnd_, &rc_content_, FALSE);
    InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
    InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
    if (show_detail_pane_) InvalidateRect(hwnd_, &rc_detailpane_, FALSE);
}

void ExplorerWindow::on_char(wchar_t ch) {
    if (focus_zone_ != FocusZone::FileList || tabs_.empty() || is_this_pc_view(cur_tab())) return;
    if (ch < 32 || (GetKeyState(VK_CONTROL) < 0) || (GetKeyState(VK_MENU) < 0)) return;

    ULONGLONG now = GetTickCount64();
    if (now - typeahead_tick_ > 800) typeahead_.clear();
    typeahead_tick_ = now;
    typeahead_.push_back(static_cast<wchar_t>(towlower(ch)));

    const auto& snap = cur_tab().snapshot;
    int count = static_cast<int>(snap.view_indices.size());
    for (int i = 0; i < count; ++i) {
        auto nm = snap.name_of(snap.entries[snap.view_indices[i]]);
        if (nm.size() >= typeahead_.size()) {
            bool match = true;
            for (size_t k = 0; k < typeahead_.size(); ++k) {
                if (towlower(nm[k]) != typeahead_[k]) { match = false; break; }
            }
            if (match) {
                select_single(i);
                ensure_visible(i);
                InvalidateRect(hwnd_, &rc_content_, FALSE);
                InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
                InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
                if (show_detail_pane_) InvalidateRect(hwnd_, &rc_detailpane_, FALSE);
                return;
            }
        }
    }
}

// Subclassed EDIT controls

LRESULT CALLBACK ExplorerWindow::edit_subclass_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR uid, DWORD_PTR ref) {
    auto* self = reinterpret_cast<ExplorerWindow*>(ref);
    if (msg == WM_KEYDOWN) {
        if (uid == IDC_ADDR_EDIT) {
            if (wp == VK_RETURN) { self->end_address_edit(true); return 0; }
            if (wp == VK_ESCAPE) { self->end_address_edit(false); return 0; }
        } else if (uid == IDC_SEARCH_EDIT) {
            if (wp == VK_RETURN) { self->start_deep_search(); return 0; }
            if (wp == VK_ESCAPE) {
                SetWindowTextW(hwnd, L"");
                self->on_search_text_changed();
                SetFocus(self->hwnd_);
                return 0;
            }
        } else if (uid == IDC_RENAME_EDIT) {
            if (wp == VK_RETURN) { self->commit_inline_rename(true); return 0; }
            if (wp == VK_ESCAPE) { self->commit_inline_rename(false); return 0; }
        }
    }
    return DefSubclassProc(hwnd, msg, wp, lp);
}

// Main WndProc

LRESULT CALLBACK ExplorerWindow::wnd_proc_static(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    ExplorerWindow* self = nullptr;
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
        self = static_cast<ExplorerWindow*>(cs->lpCreateParams);
        self->hwnd_ = hwnd;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    } else {
        self = reinterpret_cast<ExplorerWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    }
    if (self) return self->wnd_proc(msg, wp, lp);
    return DefWindowProcW(hwnd, msg, wp, lp);
}

LRESULT ExplorerWindow::wnd_proc(UINT msg, WPARAM wp, LPARAM lp) {
    LRESULT cm_res = 0;
    if (handle_active_context_menu_msg(hwnd_, msg, wp, lp, cm_res)) {
        return cm_res;
    }

    switch (msg) {
        case WM_NCCALCSIZE:
            if (wp == TRUE) {
                if (IsZoomed(hwnd_) && !media_viewer_.is_fullscreen()) {
                    auto* params = reinterpret_cast<NCCALCSIZE_PARAMS*>(lp);
                    int pad = GetSystemMetricsForDpi(SM_CXFRAME, dpi_) +
                              GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi_);
                    params->rgrc[0].left   += pad;
                    params->rgrc[0].top    += pad;
                    params->rgrc[0].right  -= pad;
                    params->rgrc[0].bottom -= pad;
                }
                return 0;
            }
            break;

        case WM_NCHITTEST:
            return on_nchittest({ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) });

        case WM_NCMOUSEMOVE:
            if (wp == HTMAXBUTTON && hover_cap_ != 2) {
                hover_cap_ = 2;
                InvalidateRect(hwnd_, &rc_tabbar_, FALSE);
            }
            return 0;

        case WM_NCLBUTTONDOWN:
            if (wp == HTMAXBUTTON) return 0;
            break;

        case WM_NCLBUTTONUP:
            if (wp == HTMAXBUTTON) {
                ShowWindow(hwnd_, IsZoomed(hwnd_) ? SW_RESTORE : SW_MAXIMIZE);
                return 0;
            }
            break;

        case WM_ACTIVATE: {
            bool active = (LOWORD(wp) != WA_INACTIVE);
            window_active_ = active;
            if (active) {
                mark_user_active();
            } else {
                schedule_idle_trim(300);
            }
            InvalidateRect(hwnd_, &rc_tabbar_, FALSE);
            if (!tabs_.empty() && selected_count() > 0) {
                InvalidateRect(hwnd_, &rc_content_, FALSE);
            }
            return 0;
        }

        case WM_ERASEBKGND:
            return 1;

        case WM_PAINT: {
            PAINTSTRUCT ps{};
            HDC hdc = BeginPaint(hwnd_, &ps);
            paint(hdc, ps.rcPaint);
            EndPaint(hwnd_, &ps);
            return 0;
        }

        case WM_SIZE:
            if (wp == SIZE_MINIMIZED) {
                // Free GDI backbuffer + scratch glass + thumbnail cache while minimized (~4-14 MB saved).
                release_idle_buffers();
                treemap_.release();
                icons_.clear_thumbnails();
                if (!idle_eco_active_) {
                    idle_eco_active_ = true;
                    set_process_idle_eco_qos(true);
                }
                set_process_idle_ws_cap(true);
                return 0;
            }
            mark_user_active();
            layout();
            apply_window_theme(hwnd_, theme_.dark, corner_style_);
            sync_tab_glass_target(true);
            sync_sidebar_glass_target(true);
            if (!tabs_.empty()) scroll_spring_.snap(static_cast<float>(cur_tab().scroll_y));
            queue_visible_icons();
            InvalidateRect(hwnd_, nullptr, FALSE);
            schedule_idle_trim(900);
            return 0;

        case WM_GETMINMAXINFO: {
            auto* mmi = reinterpret_cast<MINMAXINFO*>(lp);
            mmi->ptMinTrackSize.x = dpi_scale(540, dpi_);
            mmi->ptMinTrackSize.y = dpi_scale(360, dpi_);
            HMONITOR mon = MonitorFromWindow(hwnd_, MONITOR_DEFAULTTONEAREST);
            MONITORINFO mi{};
            mi.cbSize = sizeof(mi);
            if (mon && GetMonitorInfoW(mon, &mi)) {
                mmi->ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                mmi->ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                mmi->ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                mmi->ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
            }
            return 0;
        }

        case WM_DISPLAYCHANGE:
            anim_interval_ms_ = LiquidMath::query_display_anim_interval_ms();
            if (!media_viewer_.is_fullscreen()) {
                clamp_window_to_work_area(hwnd_, false, 0, 0, false);
            }
            return 0;

        case WM_DPICHANGED: {
            dpi_ = HIWORD(wp);
            anim_interval_ms_ = LiquidMath::query_display_anim_interval_ms();
            update_dpi_resources();
            auto* sug = reinterpret_cast<RECT*>(lp);
            SetWindowPos(hwnd_, nullptr, sug->left, sug->top,
                         sug->right - sug->left, sug->bottom - sug->top,
                         SWP_NOZORDER | SWP_NOACTIVATE);
            layout();
            sync_tab_glass_target(true);
            sync_sidebar_glass_target(true);
            InvalidateRect(hwnd_, nullptr, FALSE);
            return 0;
        }

        case WM_SYSCOMMAND: {
                // Handle taskbar clicks: minimize/restore when user clicks the app icon in the taskbar
                if (wp == SC_MINIMIZE || wp == SC_RESTORE) {
                    if (IsIconic(hwnd_)) {
                        ShowWindow(hwnd_, SW_RESTORE);
                    } else {
                        ShowWindow(hwnd_, SW_MINIMIZE);
                    }
                    return 0;
                }
                break;
            }
            case WM_TIMER:
            if (wp == RENAME_HOLD_TIMER_ID) {
                KillTimer(hwnd_, RENAME_HOLD_TIMER_ID);
                const int hit = rename_hold_hit_;
                rename_hold_hit_ = -1;
                if (pending_file_drag_ && hit >= 0 && hit == pending_drag_hit_) {
                    pending_file_drag_ = false;
                    pending_deselect_others_ = false;
                    pending_ctrl_toggle_ = false;
                    pending_drag_hit_ = -1;
                    ReleaseCapture();
                    select_single(hit);
                    begin_inline_rename();
                    InvalidateRect(hwnd_, &rc_content_, FALSE);
                    return 0;
                }
                return 0;
            }
            if (wp == ANIM_TIMER_ID) {
                on_anim_tick();
                return 0;
            }
            if (wp == MEDIA_TIMER_ID) {
                media_viewer_.on_media_timer();
                return 0;
            }
            if (wp == MEDIA_HUD_TIMER_ID) {
                media_viewer_.on_hud_idle_timer();
                return 0;
            }
            if (wp == IDLE_TRIM_TIMER_ID) {
                KillTimer(hwnd_, IDLE_TRIM_TIMER_ID);
                if (!anim_timer_on_ && !dragging_marquee_ && !disk_engine_.is_scanning() && !media_viewer_.is_actively_playing()) {
                    release_idle_buffers();
                    if (!idle_eco_active_) {
                        idle_eco_active_ = true;
                        set_process_idle_eco_qos(true);
                    }
                    set_process_idle_ws_cap(true);
                }
                return 0;
            }
            if (wp == MFT_RECLAIM_TIMER_ID) {
                KillTimer(hwnd_, MFT_RECLAIM_TIMER_ID);
                bool any_searching = false;
                for (const auto& t : tabs_) {
                    if (!t.filter_text.empty() || t.deep_search_active) { any_searching = true; break; }
                }
                if (!any_searching) {
                    mft_.release_memory();
                    trim_process_working_set();
                    InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
                }
                return 0;
            }
            break;

        case WM_COPYDATA: {
            const auto* cds = reinterpret_cast<const COPYDATASTRUCT*>(lp);
            if (cds && cds->dwData == MYEXPLORER_IPC_MAGIC) {
                mark_user_active();
                std::wstring req_path;
                if (cds->lpData && cds->cbData >= sizeof(wchar_t)) {
                    size_t wlen = cds->cbData / sizeof(wchar_t);
                    const auto* wptr = static_cast<const wchar_t*>(cds->lpData);
                    while (wlen > 0 && wptr[wlen - 1] == L'\0') --wlen;
                    req_path.assign(wptr, wlen);
                }
                if (IsIconic(hwnd_)) ShowWindow(hwnd_, SW_RESTORE);
                SetForegroundWindow(hwnd_);
                if (!req_path.empty()) {
                    DWORD attr = GetFileAttributesW(req_path.c_str());
                    if (attr != INVALID_FILE_ATTRIBUTES && !(attr & FILE_ATTRIBUTE_DIRECTORY) &&
                        classify_media_file(req_path) != MediaKind::None) {
                        open_new_tab(parent_dir_path(req_path), true);
                        open_media_file(req_path);
                    } else {
                        open_new_tab(req_path, true);
                    }
                } else {
                    open_new_tab(L"", true);
                }
                schedule_idle_trim(900);
                return TRUE;
            }
            break;
        }

        case WM_SETTINGCHANGE:
            if (wp == SPI_SETWORKAREA && !media_viewer_.is_fullscreen()) {
                clamp_window_to_work_area(hwnd_, false, 0, 0, false);
                return 0;
            }
            os_reduced_motion_ = LiquidMath::is_windows_reduced_motion();
            sync_motion_preference();
            // Refresh extension icons cleanly whenever Windows file associations change (e.g. .zip -> WinRAR).
            icons_.clear_ext_cache();
            if (!tabs_.empty() && !is_this_pc_view(cur_tab())) {
                icons_.populate_fast(cur_tab().snapshot);
                InvalidateRect(hwnd_, &rc_content_, FALSE);
            }
            return 0;

        case WM_DEVICECHANGE:
            if (wp == 0x8000 /* DBT_DEVICEARRIVAL */ || wp == 0x8004 /* DBT_DEVICEREMOVECOMPLETE */) {
                drives_ = enumerate_drives();
                for (auto& d : drives_) d.icon_index = get_drive_sys_icon(d.root);
                rebuild_sidebar();
                sync_sidebar_glass_target(true);
                if (!tabs_.empty() && is_this_pc_view(cur_tab())) {
                    cur_tab().selected.assign(known_folders_.size() + drives_.size(), 0);
                }
                InvalidateRect(hwnd_, nullptr, FALSE);
            }
            return TRUE;

        case WM_CTLCOLOREDIT: {
            HDC hdc = reinterpret_cast<HDC>(wp);
            SetTextColor(hdc, theme_.text_primary);
            SetBkColor(hdc, theme_.input_bg);
            return reinterpret_cast<LRESULT>(brush_input_bg_);
        }

        case WM_COMMAND: {
            int id = LOWORD(wp);
            int code = HIWORD(wp);
            if (id == IDC_SEARCH_EDIT && code == EN_CHANGE) {
                on_search_text_changed();
            } else if (id == IDC_SEARCH_EDIT && code == EN_SETFOCUS) {
                if (!mft_.is_ready() && !mft_.is_building()) {
                    mft_.start_background_build(hwnd_);
                }
                InvalidateRect(hwnd_, &rc_navbar_, FALSE);
            } else if (id == IDC_SEARCH_EDIT && code == EN_KILLFOCUS) {
                InvalidateRect(hwnd_, &rc_navbar_, FALSE);
            } else if (id == IDC_ADDR_EDIT && code == EN_KILLFOCUS && editing_address_) {
                end_address_edit(false);
            } else if (id == IDC_RENAME_EDIT && code == EN_KILLFOCUS && editing_rename_) {
                // Ignore transient focus bounce during context/toolbar menu dismissal; keep rename box active!
                if (GetTickCount64() - rename_start_tick_ < 180) {
                    SetFocus(hwnd_rename_edit_);
                } else {
                    commit_inline_rename(true);
                }
            }
            return 0;
        }

        case WM_SETCURSOR:
            if (LOWORD(lp) == HTCLIENT) {
                POINT pt{};
                GetCursorPos(&pt);
                ScreenToClient(hwnd_, &pt);
                if (media_viewer_.is_open() && media_viewer_.on_set_cursor(pt)) {
                    return TRUE;
                }
                auto S = [&](int px) { return dpi_scale(px, dpi_); };

                if (pt_in(rc_splitter_, pt)) { SetCursor(LoadCursorW(nullptr, IDC_SIZEWE)); return TRUE; }
                if (!tabs_.empty() && is_disk_analyzer_view(cur_tab())) {
                    if (disk_show_treemap_ && pt_in(rc_disk_hsplit_, pt)) {
                        SetCursor(LoadCursorW(nullptr, IDC_SIZENS));
                        return TRUE;
                    }
                    if (disk_hover_chip_ >= 0 || pt_in(rc_disk_reset_zoom_, pt) || pt_in(rc_disk_cancel_scan_, pt)) {
                        SetCursor(LoadCursorW(nullptr, IDC_HAND));
                        return TRUE;
                    }
                }
                if (pt_in(rc_header_, pt) && (!tabs_.empty() && !is_disk_analyzer_view(cur_tab()))) {
                    int x = rc_header_.left + S(8);
                    for (int c = 0; c < 4; ++c) {
                        x += S(col_w_[c]);
                        if (std::abs(pt.x - x) <= S(5)) { SetCursor(LoadCursorW(nullptr, IDC_SIZEWE)); return TRUE; }
                    }
                    SetCursor(LoadCursorW(nullptr, IDC_HAND));
                    return TRUE;
                }
                if (hover_nav_ >= 0 && nav_buttons_[hover_nav_].enabled) { SetCursor(LoadCursorW(nullptr, IDC_HAND)); return TRUE; }
                if (hover_cmd_ >= 0 && cmd_buttons_[hover_cmd_].enabled) { SetCursor(LoadCursorW(nullptr, IDC_HAND)); return TRUE; }
                if (hover_status_ >= 0 || hover_tab_ >= 0 || hover_new_tab_ || hover_cap_ > 0 ||
                    hover_crumb_ >= 0 || hover_crumb_chev_ >= 0 || hover_sidebar_ >= 0 || hover_thispc_btn_ >= 0 ||
                    pt_in(rc_empty_cta_, pt) || pt_in(rc_error_retry_, pt) || pt_in(rc_error_thispc_, pt) ||
                    pt_in(rc_search_stop_, pt)) {
                    SetCursor(LoadCursorW(nullptr, IDC_HAND));
                    return TRUE;
                }
                SetCursor(LoadCursorW(nullptr, IDC_ARROW));
                return TRUE;
            }
            break;

        case WM_MOUSEMOVE:
            on_mouse_move({ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) });
            return 0;

        case WM_MOUSELEAVE: {
            bool had_tab = (hover_tab_ >= 0 || hover_tab_close_ >= 0 || hover_new_tab_ || hover_cap_ > 0);
            bool had_nav = (hover_nav_ >= 0 || hover_crumb_ >= 0 || hover_crumb_chev_ >= 0);
            bool had_cmd = (hover_cmd_ >= 0);
            bool had_st  = (hover_status_ >= 0);
            bool had_sb  = (hover_sidebar_ >= 0);
            bool had_full_cnt = (hover_col_ >= 0 || hover_scrollbar_ || hover_thispc_btn_ >= 0 ||
                                 disk_hover_row_ >= 0 || disk_hover_ext_ >= 0 || disk_hover_chip_ >= 0 ||
                                 disk_hover_treemap_node_ != DISK_NODE_NONE);
            RECT old_li_r = (hover_list_ >= 0) ? list_item_rect(hover_list_) : RECT{};
            bool had_li = (hover_list_ >= 0);
            tracking_mouse_ = false;
            hover_tab_ = hover_tab_close_ = hover_nav_ = hover_cmd_ = hover_status_ = -1;
            hover_crumb_ = hover_crumb_chev_ = hover_sidebar_ = hover_list_ = hover_col_ = hover_thispc_btn_ = -1;
            hover_new_tab_ = hover_scrollbar_ = false;
            hover_cap_ = 0;
            sidebar_hover_glass_.alpha.set_target(0.0f, reduced_motion_);
            nav_hover_glass_.alpha.set_target(0.0f, reduced_motion_);
            cmd_hover_glass_.alpha.set_target(0.0f, reduced_motion_);
            list_hover_glass_.alpha.set_target(0.0f, reduced_motion_);
            disk_hover_row_ = disk_hover_ext_ = disk_hover_chip_ = -1;
            disk_hover_treemap_node_ = DISK_NODE_NONE;
            if (had_tab) InvalidateRect(hwnd_, &rc_tabbar_, FALSE);
            if (had_nav) InvalidateRect(hwnd_, &rc_navbar_, FALSE);
            if (had_cmd) InvalidateRect(hwnd_, &rc_commandbar_, FALSE);
            if (had_st)  InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
            if (had_sb)  InvalidateRect(hwnd_, &rc_sidebar_, FALSE);
            if (had_full_cnt) {
                InvalidateRect(hwnd_, &rc_content_, FALSE);
            } else if (had_li && reduced_motion_) {
                invalidate_clamped(hwnd_, old_li_r, rc_content_, dpi_scale(8, dpi_));
            }
            if (had_sb || had_nav || had_cmd || had_li || had_full_cnt) ensure_anim_running();
            if (!anim_timer_on_) schedule_idle_trim(500);
            return 0;
        }

        case WM_CAPTURECHANGED:
            pending_file_drag_ = false;
            pending_deselect_others_ = false;
            pending_ctrl_toggle_ = false;
            pending_drag_hit_ = -1;
            pending_marquee_ = false;
            pending_marquee_hit_ = -1;
            pending_marquee_wp_ = 0;
            dragging_disk_split_ = false;
            dragging_splitter_ = false;
            dragging_col_ = -1;
            dragging_scrollbar_ = false;
            dragging_sidebar_scrollbar_ = false;
            dragging_settings_scrollbar_ = false;
            KillTimer(hwnd_, RENAME_HOLD_TIMER_ID);
            rename_hold_hit_ = -1;
            if (dragging_marquee_) {
                dragging_marquee_ = false;
                marquee_base_sel_.clear();
                InvalidateRect(hwnd_, &rc_content_, FALSE);
            }
            return 0;

        case WM_LBUTTONDOWN:
            mark_user_active();
            on_lbutton_down({ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) }, wp);
            return 0;

        case WM_LBUTTONUP:
            on_lbutton_up({ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) }, wp);
            if (!anim_timer_on_) schedule_idle_trim(900);
            return 0;

        case WM_LBUTTONDBLCLK:
            mark_user_active();
            on_lbutton_dblclk({ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) });
            return 0;

        case WM_MBUTTONDOWN:
            mark_user_active();
            on_mbutton_down({ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) });
            return 0;

        case WM_RBUTTONUP:
            mark_user_active();
            on_rbutton_up({ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) });
            schedule_idle_trim(900);
            return 0;

        case WM_CONTEXTMENU: {
            mark_user_active();
            POINT pt{ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) };
            if (pt.x == -1 && pt.y == -1) {
                // Shift+F10 / Menu key: anchor the menu to the focused row when possible.
                pt = { rc_list_.left + dpi_scale(36, dpi_), rc_list_.top + dpi_scale(18, dpi_) };
                if (!tabs_.empty() && cur_tab().focus_index >= 0 && !is_this_pc_view(cur_tab())) {
                    RECT row = list_item_rect(cur_tab().focus_index);
                    pt = { (row.left + row.right) / 2, (row.top + row.bottom) / 2 };
                }
                if (!PtInRect(&rc_client_, pt)) pt = { rc_content_.left + dpi_scale(24, dpi_), rc_content_.top + dpi_scale(24, dpi_) };
            } else {
                ScreenToClient(hwnd_, &pt);
            }
            if (pt_in(rc_sidebar_, pt)) {
                bool on_chev = false;
                show_sidebar_context_menu(sidebar_hit_test(pt, on_chev), pt);
            } else if (pt_in(rc_content_, pt)) {
                show_context_menu_at(pt);
            }
            return 0;
        }

        case WM_XBUTTONDOWN:
            mark_user_active();
            if (HIWORD(wp) == XBUTTON1) navigate_back();
            else if (HIWORD(wp) == XBUTTON2) navigate_forward();
            return TRUE;

        case WM_MOUSEWHEEL: {
            mark_user_active();
            POINT pt{ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) };
            ScreenToClient(hwnd_, &pt);
            on_mouse_wheel(GET_WHEEL_DELTA_WPARAM(wp), wp, pt);
            if (!anim_timer_on_) schedule_idle_trim(900);
            return 0;
        }

        case WM_MOUSEHWHEEL: {
            mark_user_active();
            POINT pt{ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) };
            ScreenToClient(hwnd_, &pt);
            if (media_viewer_.is_open()) {
                media_viewer_.on_mouse_hwheel(GET_WHEEL_DELTA_WPARAM(wp), pt);
            }
            return 0;
        }

        case WM_KEYDOWN:
            mark_user_active();
            on_key_down(wp);
            if (!anim_timer_on_) schedule_idle_trim(900);
            return 0;

        case WM_CHAR:
            mark_user_active();
            on_char(static_cast<wchar_t>(wp));
            return 0;

        case WM_APP_ICON_READY: {
            bool changed = false;
            if (!tabs_.empty() && icons_.consume_ext_cache_dirty()) {
                icons_.populate_fast(cur_tab().snapshot, false);
                changed = true;
            }
            auto ready = icons_.take_ready_icons();
            uint64_t gen = nav_generation_.load(std::memory_order_relaxed);
            if (!tabs_.empty()) {
                auto& entries = cur_tab().snapshot.entries;
                for (const auto& r : ready) {
                    if (r.generation == gen && r.entry_index < entries.size()) {
                        entries[r.entry_index].icon_index = r.icon_index;
                        entries[r.entry_index].flags &= static_cast<uint16_t>(~ENTRY_FLAG_UNIQUE_ICON);
                        changed = true;
                    }
                }
            }
            if (changed) InvalidateRect(hwnd_, &rc_content_, FALSE);
            if (!anim_timer_on_) schedule_idle_trim(850);
            return 0;
        }

        case WM_APP_THUMB_READY:
            icons_.consume_thumb_ready();
            InvalidateRect(hwnd_, &rc_content_, FALSE);
            if (show_detail_pane_) InvalidateRect(hwnd_, &rc_detailpane_, FALSE);
            if (!anim_timer_on_) schedule_idle_trim(850);
            return 0;

        case WM_APP_BEGIN_RENAME:
            begin_inline_rename();
            return 0;

        case WM_APP_DIR_CHANGED:
            if (!tabs_.empty() && !cur_tab().path.empty() && !cur_tab().deep_search_active) {
                if (editing_rename_ || dragging_marquee_) {
                    deferred_dir_refresh_ = true;
                } else {
                    refresh_current(true);
                    if (!anim_timer_on_) schedule_idle_trim(850);
                }
            }
            return 0;

        case WM_APP_SEARCH_BATCH: {
            if (static_cast<uint64_t>(wp) != search_token_.load(std::memory_order_relaxed)) return 0;
            std::vector<PendingMatch> batch;
            {
                std::lock_guard<std::mutex> lk(search_mutex_);
                batch.swap(pending_matches_);
            }
            if (!tabs_.empty() && !batch.empty()) {
                auto& snap = cur_tab().snapshot;
                for (const auto& m : batch) {
                    uint32_t dir_off = static_cast<uint32_t>(snap.arena.size());
                    snap.arena.insert(snap.arena.end(), m.parent_dir.begin(), m.parent_dir.end());
                    snap.arena.push_back(L'\0');

                    uint32_t name_off = static_cast<uint32_t>(snap.arena.size());
                    snap.arena.insert(snap.arena.end(), m.name.begin(), m.name.end());
                    snap.arena.push_back(L'\0');

                    uint16_t len16 = static_cast<uint16_t>(std::min<size_t>(m.name.size(), 0xFFFF));
                    uint16_t ext_off = len16;
                    if (!(m.attrs & FILE_ATTRIBUTE_DIRECTORY)) {
                        size_t dot = m.name.find_last_of(L'.');
                        if (dot != std::wstring::npos && dot > 0 && dot < len16) ext_off = static_cast<uint16_t>(dot);
                    }

                    FileEntry e{};
                    e.name_offset = name_off;
                    e.name_len = len16;
                    e.ext_offset = ext_off;
                    e.attributes = m.attrs;
                    e.icon_index = -1;
                    e.size = m.size;
                    e.last_write = m.write_time;
                    e.creation_time = m.create_time;
                    e.dir_offset = dir_off;
                    e.dir_len = static_cast<uint16_t>(std::min<size_t>(m.parent_dir.size(), 0xFFFF));
                    snap.entries.push_back(e);
                }
                icons_.populate_fast(snap);
                apply_sort_and_filter();
                InvalidateRect(hwnd_, &rc_content_, FALSE);
                InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
            }
            return 0;
        }

        case WM_APP_SEARCH_DONE:
            if (static_cast<uint64_t>(wp) == search_token_.load(std::memory_order_relaxed) && !tabs_.empty()) {
                cur_tab().deep_searching = false;
                InvalidateRect(hwnd_, &rc_content_, FALSE);
                InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
            }
            return 0;

        case WM_APP_PREVIEW_READY: {
            auto* payload = reinterpret_cast<std::pair<std::wstring, std::wstring>*>(lp);
            if (payload) {
                if (static_cast<uint64_t>(wp) == preview_token_.load(std::memory_order_relaxed)) {
                    preview_path_ = std::move(payload->first);
                    preview_text_ = std::move(payload->second);
                    if (show_detail_pane_) InvalidateRect(hwnd_, &rc_detailpane_, FALSE);
                }
                delete payload;
            }
            return 0;
        }

        case WM_APP_MFT_READY:
            if (!tabs_.empty() && !cur_tab().filter_text.empty()) {
                run_instant_mft_search();
            } else {
                SetTimer(hwnd_, MFT_RECLAIM_TIMER_ID, 60000, nullptr);
                InvalidateRect(hwnd_, &rc_statusbar_, FALSE);
            }
            return 0;

        case WM_APP_DISK_SCAN_DONE:
            if (static_cast<uint64_t>(wp) == disk_engine_.scan_token()) {
                disk_scan_pending_ = false;
                auto res = disk_engine_.take_result();
                if (res && !res->cancelled) {
                    disk_scan_ = std::move(res);
                    disk_expanded_.clear();
                    disk_expanded_.insert(0);
                    disk_treemap_root_ = 0;
                    disk_selected_node_ = 0;
                    disk_hover_treemap_node_ = DISK_NODE_NONE;
                    disk_filter_ext_ = DISK_EXT_NONE;
                    disk_scroll_y_ = 0;
                    disk_ext_scroll_y_ = 0;
                    rebuild_disk_rows();
                    layout_disk_analyzer();
                    invalidate_treemap();
                }
                InvalidateRect(hwnd_, nullptr, FALSE);
            }
            return 0;

        case WM_APP_MEDIA_READY:
            media_viewer_.on_media_ready();
            return 0;

        case WM_APP_MEDIA_EVENT:
            media_viewer_.on_media_event(wp, lp);
            return 0;

        case WM_DESTROY:
            save_session_state();
            shell_revoke_drop_target(hwnd_);
            KillTimer(hwnd_, IDLE_TRIM_TIMER_ID);
            KillTimer(hwnd_, MFT_RECLAIM_TIMER_ID);
            stop_anim_timer();
            media_viewer_.shutdown();
            cancel_deep_search();
            disk_engine_.cancel();
            treemap_.release();
            mft_.shutdown();
            watcher_.stop();
            icons_.shutdown();
            glass_.release();
            PostQuitMessage(0);
            return 0;
    }

    return DefWindowProcW(hwnd_, msg, wp, lp);
}
