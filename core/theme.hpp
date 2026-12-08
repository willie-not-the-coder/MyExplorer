#pragma once

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

enum class ThemePreference {
    Default = 0,
    Dark = 1,
    Light = 2
};

// Shared corner policy for custom-drawn controls and popup windows.
// 0 = platform default, 1 = explicitly rounded, 2 = square.
inline int g_myexplorer_corner_style = 0;

inline bool myexplorer_is_windows_11_or_later() noexcept {
    static const bool value = []() noexcept {
        using RtlGetVersionFn = LONG (WINAPI*)(OSVERSIONINFOW*);
        HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
        auto fn = ntdll ? reinterpret_cast<RtlGetVersionFn>(GetProcAddress(ntdll, "RtlGetVersion")) : nullptr;
        OSVERSIONINFOW version{};
        version.dwOSVersionInfoSize = sizeof(version);
        return fn && fn(&version) == 0 && version.dwBuildNumber >= 22000;
    }();
    return value;
}

inline int myexplorer_effective_corner_radius(int requested_radius_px) noexcept {
    if (g_myexplorer_corner_style == 2) return 0;
    if (g_myexplorer_corner_style == 1) return requested_radius_px < 14 ? 14 : requested_radius_px;
    return myexplorer_is_windows_11_or_later() ? requested_radius_px : 0;
}

// Windows 11-inspired Fluent palette. Semantic error and warning colors remain distinct.
struct ThemeColors {
    bool dark;
    COLORREF titlebar_bg;
    COLORREF tab_active_bg;
    COLORREF tab_hover_bg;
    COLORREF commandbar_bg;
    COLORREF navbar_bg;
    COLORREF input_bg;
    COLORREF sidebar_bg;
    COLORREF list_bg;
    COLORREF header_bg;
    COLORREF statusbar_bg;
    COLORREF detailpane_bg;
    COLORREF hover_bg;
    COLORREF pressed_bg;
    COLORREF selected_bg;
    COLORREF selected_unfocused_bg;
    COLORREF text_primary;
    COLORREF text_secondary;
    COLORREF text_disabled;
    COLORREF text_on_selected;
    COLORREF accent;
    COLORREF focus_ring;
    COLORREF border_subtle;
    COLORREF border_interactive;
    COLORREF close_hover_bg;
    COLORREF close_hover_fg;
    COLORREF error_text;
    COLORREF drive_track;
    COLORREF drive_fill;
    COLORREF drive_fill_high;
    COLORREF marquee_border;
};

inline ThemeColors make_theme_base(bool dark) {
    if (dark) {
        return ThemeColors{
            true,
            RGB(0x20, 0x20, 0x20), // titlebar_bg
            RGB(0x2B, 0x2B, 0x2B), // tab_active_bg
            RGB(0x33, 0x33, 0x33), // tab_hover_bg
            RGB(0x20, 0x20, 0x20), // commandbar_bg
            RGB(0x20, 0x20, 0x20), // navbar_bg
            RGB(0x2B, 0x2B, 0x2B), // input_bg
            RGB(0x20, 0x20, 0x20), // sidebar_bg
            RGB(0x1C, 0x1C, 0x1C), // list_bg
            RGB(0x25, 0x25, 0x25), // header_bg
            RGB(0x25, 0x25, 0x25), // statusbar_bg
            RGB(0x25, 0x25, 0x25), // detailpane_bg
            RGB(0x38, 0x38, 0x38), // hover_bg
            RGB(0x3F, 0x3F, 0x3F), // pressed_bg
            RGB(0x2A, 0x4B, 0x69), // selected_bg
            RGB(0x30, 0x3A, 0x44), // selected_unfocused_bg
            RGB(0xF3, 0xF3, 0xF3), // text_primary
            RGB(0xC5, 0xC5, 0xC5), // text_secondary
            RGB(0x8A, 0x8A, 0x8A), // text_disabled
            RGB(0xF3, 0xF3, 0xF3), // text_on_selected
            RGB(0x60, 0xCD, 0xFF), // accent
            RGB(0x60, 0xCD, 0xFF), // focus_ring
            RGB(0x4A, 0x50, 0x58), // border_subtle
            RGB(0x6D, 0x6C, 0x69), // border_interactive
            RGB(0xA5, 0x3B, 0x30), // close_hover_bg
            RGB(0xF3, 0xF3, 0xF3), // close_hover_fg
            RGB(0xFF, 0x9C, 0x92), // error_text
            RGB(0x3F, 0x3F, 0x3F), // drive_track
            RGB(0xC5, 0xC5, 0xC5), // drive_fill
            RGB(0xFF, 0x8A, 0x80), // drive_fill_high
            RGB(0xC5, 0xC5, 0xC5), // marquee_border
        };
    }
    return ThemeColors{
        false,
        RGB(0xF3, 0xF3, 0xF3), // titlebar_bg
        RGB(0xF3, 0xF3, 0xF3), // tab_active_bg
        RGB(0xF3, 0xF3, 0xF3), // tab_hover_bg
        RGB(0xF3, 0xF3, 0xF3), // commandbar_bg
        RGB(0xF3, 0xF3, 0xF3), // navbar_bg
        RGB(0xFA, 0xFA, 0xFA), // input_bg
        RGB(0xF3, 0xF3, 0xF3), // sidebar_bg
        RGB(0xFA, 0xFA, 0xFA), // list_bg
        RGB(0xF3, 0xF3, 0xF3), // header_bg
        RGB(0xF3, 0xF3, 0xF3), // statusbar_bg
        RGB(0xF3, 0xF3, 0xF3), // detailpane_bg
        RGB(0xF3, 0xF3, 0xF3), // hover_bg
        RGB(0xE5, 0xE5, 0xE5), // pressed_bg
        RGB(0xDC, 0xEB, 0xFA), // selected_bg
        RGB(0xEA, 0xF3, 0xFB), // selected_unfocused_bg
        RGB(0x20, 0x20, 0x20), // text_primary
        RGB(0x5C, 0x5C, 0x5C), // text_secondary
        RGB(0x8A, 0x8A, 0x8A), // text_disabled
        RGB(0x20, 0x20, 0x20), // text_on_selected
        RGB(0x00, 0x78, 0xD4), // accent
        RGB(0x00, 0x78, 0xD4), // focus_ring
        RGB(0xB0, 0xBA, 0xC6), // border_subtle (clear on every light surface)
        RGB(0x6F, 0x7B, 0x88), // border_interactive
        RGB(0xA5, 0x3B, 0x30), // close_hover_bg
        RGB(0xFA, 0xFA, 0xFA), // close_hover_fg
        RGB(0xA5, 0x3B, 0x30), // error_text
        RGB(0xE5, 0xE5, 0xE5), // drive_track
        RGB(0x5C, 0x5C, 0x5C), // drive_fill
        RGB(0xA5, 0x3B, 0x30), // drive_fill_high
        RGB(0x5C, 0x5C, 0x5C), // marquee_border
    };
}

inline ThemeColors make_theme(ThemePreference preference) {
    if (preference == ThemePreference::Dark) return make_theme_base(true);
    ThemeColors theme = make_theme_base(false);
    if (preference == ThemePreference::Default) {
        theme.titlebar_bg = RGB(0xEF, 0xF2, 0xF6);
        theme.tab_active_bg = RGB(0xF7, 0xF9, 0xFC);
        theme.tab_hover_bg = RGB(0xE8, 0xED, 0xF3);
        theme.commandbar_bg = RGB(0xF0, 0xF3, 0xF7);
        theme.navbar_bg = RGB(0xF0, 0xF3, 0xF7);
        theme.sidebar_bg = RGB(0xF0, 0xF3, 0xF7);
        theme.list_bg = RGB(0xFB, 0xFC, 0xFE);
        theme.header_bg = RGB(0xF1, 0xF4, 0xF8);
        theme.statusbar_bg = RGB(0xF1, 0xF4, 0xF8);
        theme.detailpane_bg = RGB(0xF1, 0xF4, 0xF8);
        theme.input_bg = RGB(0xFF, 0xFF, 0xFF);
        theme.text_primary = RGB(0x1B, 0x22, 0x2B);
        theme.text_secondary = RGB(0x4E, 0x5B, 0x6A);
        theme.border_subtle = RGB(0xB8, 0xC2, 0xCE);
        theme.border_interactive = RGB(0x6E, 0x7E, 0x8E);
        theme.accent = RGB(0x2F, 0x78, 0xC5);
        theme.focus_ring = theme.accent;
    } else {
        // The Light scheme uses clean near-white surfaces but keeps separators and
        // secondary text substantially darker than the previous low-contrast build.
        theme.border_subtle = RGB(0xA9, 0xB4, 0xC0);
        theme.border_interactive = RGB(0x65, 0x72, 0x80);
        theme.text_primary = RGB(0x18, 0x1C, 0x22);
        theme.text_secondary = RGB(0x4B, 0x55, 0x60);
    }
    return theme;
}

// Compatibility overload for consumers that only have a dark/light flag.
inline ThemeColors make_theme(bool dark) {
    return make_theme(dark ? ThemePreference::Dark : ThemePreference::Light);
}

// Segoe MDL2 Assets codepoints (available on supported Windows 10/11 builds).
namespace Icons {
    constexpr wchar_t Back         = L'\uE72B';
    constexpr wchar_t Forward      = L'\uE72A';
    constexpr wchar_t Up           = L'\uE74A';
    constexpr wchar_t Refresh      = L'\uE72C';
    constexpr wchar_t Plus         = L'\uE710';
    constexpr wchar_t Close        = L'\uE8BB';
    constexpr wchar_t Minimize     = L'\uE921';
    constexpr wchar_t Maximize     = L'\uE922';
    constexpr wchar_t Restore      = L'\uE923';
    constexpr wchar_t Cut          = L'\uE8C6';
    constexpr wchar_t Copy         = L'\uE8C8';
    constexpr wchar_t Paste        = L'\uE77F';
    constexpr wchar_t Rename       = L'\uE8AC';
    constexpr wchar_t Link         = L'\uE71B';
    constexpr wchar_t Delete       = L'\uE74D';
    constexpr wchar_t Sort         = L'\uE8CB';
    constexpr wchar_t ViewDetails  = L'\uE8FD';
    constexpr wchar_t ViewGrid     = L'\uF0E2';
    constexpr wchar_t Search       = L'\uE721';
    constexpr wchar_t Clear        = L'\uE711';
    constexpr wchar_t ChevronRight = L'\uE76C';
    constexpr wchar_t ChevronDown  = L'\uE70D';
    constexpr wchar_t ChevronUp    = L'\uE70E';
    constexpr wchar_t Home         = L'\uE80F';
    constexpr wchar_t ThisPC       = L'\uE7F4';
    constexpr wchar_t Folder       = L'\uE8B7';
    constexpr wchar_t Drive        = L'\uEDA2';
    constexpr wchar_t InfoPane     = L'\uE946';
    constexpr wchar_t Theme        = L'\uE793';
    constexpr wchar_t Settings     = L'\uE713';
    constexpr wchar_t Pin          = L'\uE718';
    constexpr wchar_t OpenWith     = L'\uE7AC';
    constexpr wchar_t Share        = L'\uE72D';
    constexpr wchar_t Font         = L'\uE8D2';
    constexpr wchar_t Import       = L'\uE8B5';
    constexpr wchar_t FolderOpen   = L'\uE838';
    constexpr wchar_t Package      = L'\uE7B8';
    constexpr wchar_t More         = L'\uE712';
    constexpr wchar_t Warning      = L'\uE7BA';
    constexpr wchar_t Terminal     = L'\uE756';
    constexpr wchar_t Storage      = L'\uE9D2';
    constexpr wchar_t Clock        = L'\uE81C';
    constexpr wchar_t Document     = L'\uE8A5';
    constexpr wchar_t NewFolder    = L'\uE8F4';
    constexpr wchar_t Check        = L'\uE73E';
    constexpr wchar_t Filter       = L'\uE71C';
    constexpr wchar_t Minus        = L'\uE738';
    constexpr wchar_t ZoomIn       = L'\uE8A3';
    constexpr wchar_t ZoomOut      = L'\uE71F';
    constexpr wchar_t ChevronLeft  = L'\uE76B';
    constexpr wchar_t Play         = L'\uE768';
    constexpr wchar_t Pause        = L'\uE769';
    constexpr wchar_t Volume       = L'\uE767';
    constexpr wchar_t Mute         = L'\uE74F';
    constexpr wchar_t Rotate       = L'\uE7AD';
    constexpr wchar_t Flip         = L'\uE8AB';
    constexpr wchar_t FullScreen   = L'\uE740';
    constexpr wchar_t ExitFull     = L'\uE73F';
    constexpr wchar_t Repeat       = L'\uE8EE';
    constexpr wchar_t FitScreen    = L'\uE9A6';
    constexpr wchar_t Photo        = L'\uEB9F';
    constexpr wchar_t Video        = L'\uE714';
    constexpr wchar_t HideUI       = L'\uED1A';
}

inline int dpi_scale(int px, UINT dpi) {
    return MulDiv(px, static_cast<int>(dpi), 96);
}

// Clamps a top-level window strictly inside its monitor's work area (never
// overlapping or sliding behind the taskbar). When `center` is true, positions
// a normal window centered inside `mi.rcWork`.
inline void clamp_window_to_work_area(HWND hwnd, bool center = false, int desired_w = 0, int desired_h = 0, bool standard_frame = false) {
    if (!hwnd || !IsWindow(hwnd) || IsIconic(hwnd)) return;
    HMONITOR mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (!mon || !GetMonitorInfoW(mon, &mi)) return;
    const RECT& work = mi.rcWork;
    const int work_w = (work.right - work.left) > 320 ? (work.right - work.left) : 320;
    const int work_h = (work.bottom - work.top) > 240 ? (work.bottom - work.top) : 240;

    if (IsZoomed(hwnd)) {
        int pad_x = 0;
        int pad_y = 0;
        if (standard_frame) {
            UINT dpi = GetDpiForWindow(hwnd);
            if (dpi == 0) dpi = 96;
            int border = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            pad_x = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + border;
            pad_y = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + border;
        }
        SetWindowPos(hwnd, nullptr, work.left - pad_x, work.top - pad_y,
                     work_w + pad_x * 2, work_h + pad_y * 2,
                     SWP_NOZORDER | SWP_NOACTIVATE);
        return;
    }

    RECT r{};
    if (!GetWindowRect(hwnd, &r)) return;
    int w = desired_w > 0 ? desired_w : (r.right - r.left);
    int h = desired_h > 0 ? desired_h : (r.bottom - r.top);
    if (w > work_w) w = work_w;
    if (h > work_h) h = work_h;

    int x = center ? (work.left + (work_w - w) / 2) : r.left;
    int y = center ? (work.top + (work_h - h) / 2) : r.top;
    if (x + w > work.right) x = work.right - w;
    if (y + h > work.bottom) y = work.bottom - h;
    if (x < work.left) x = work.left;
    if (y < work.top) y = work.top;

    if (x != r.left || y != r.top || w != (r.right - r.left) || h != (r.bottom - r.top)) {
        SetWindowPos(hwnd, nullptr, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

// Applies monitor work-area maximize bounds in WM_GETMINMAXINFO so borderless
// and custom-chrome Fast apps never maximize over the taskbar.
inline void apply_work_area_minmax(HWND hwnd, MINMAXINFO* mmi, int min_w, int min_h, bool standard_frame = false) {
    if (!mmi) return;
    if (min_w > 0) mmi->ptMinTrackSize.x = min_w;
    if (min_h > 0) mmi->ptMinTrackSize.y = min_h;
    HMONITOR mon = hwnd ? MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) : nullptr;
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (!mon || !GetMonitorInfoW(mon, &mi)) return;
    int pad_x = 0;
    int pad_y = 0;
    if (standard_frame) {
        UINT dpi = hwnd ? GetDpiForWindow(hwnd) : 96;
        if (dpi == 0) dpi = 96;
        int border = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        pad_x = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + border;
        pad_y = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + border;
    }
    mmi->ptMaxPosition.x = (mi.rcWork.left - mi.rcMonitor.left) - pad_x;
    mmi->ptMaxPosition.y = (mi.rcWork.top - mi.rcMonitor.top) - pad_y;
    mmi->ptMaxSize.x = (mi.rcWork.right - mi.rcWork.left) + pad_x * 2;
    mmi->ptMaxSize.y = (mi.rcWork.bottom - mi.rcWork.top) + pad_y * 2;
}
