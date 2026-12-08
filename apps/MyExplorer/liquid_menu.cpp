#include "liquid_menu.hpp"
#include "liquid_math.hpp"
#include "nt_enum.hpp"

#include <dwmapi.h>
#include <windowsx.h>

#include <algorithm>
#include <cmath>
#include <algorithm>

namespace {

constexpr UINT_PTR MENU_ANIM_TIMER = 202;
constexpr wchar_t kMenuClassName[] = L"MyExplorerLiquidMenu";
int g_menu_width_percent = 100;
int g_menu_font_percent = 100;


struct MenuPopupState {
    HWND hwnd = nullptr;
    HWND owner = nullptr;
    const std::vector<LiquidMenuItem>* items = nullptr;
    ThemeColors theme{};
    UINT dpi = 96;
    bool reduced_motion = false;

    HFONT font_ui = nullptr;
    HFONT font_small = nullptr;
    HFONT font_icon = nullptr;
    HDC back_dc = nullptr;
    HBITMAP back_bmp = nullptr;
    int width = 0;
    int height = 0;

    std::vector<RECT> item_rects;
    int hover_idx = -1;
    POINT cursor_pt{ 60, 20 };
    bool tracking = false;
    bool done = false;
    UINT chosen_id = 0;

    LiquidMath::LiquidGlassRenderer glass;
    LiquidMath::LiquidRectSpring hover_glass;
    bool timer_on = false;
    double last_ms = 0.0;
    UINT anim_interval_ms = 16;
    POINT last_light_pt{ -9999, -9999 };
    ULONGLONG last_light_tick = 0;

    int S(int px) const noexcept { return dpi_scale(px, dpi); }
    int SP(int px, int percent) const noexcept { return MulDiv(S(px), percent, 100); }
    float corner_radius(int dip) const noexcept {
        return static_cast<float>(myexplorer_effective_corner_radius(S(dip)));
    }

    LiquidMath::LiquidGlassStyle panel_style() const noexcept {
        if (theme.dark) {
            return { RGB(34, 38, 46), RGB(164, 218, 255), RGB(62, 108, 154), 0.96f, 0.28f, corner_radius(10), 2.0f, true };
        }
        return { RGB(248, 251, 255), RGB(255, 255, 255), RGB(154, 194, 236), 0.97f, 0.22f, corner_radius(10), 2.0f, false };
    }

    LiquidMath::LiquidGlassStyle hover_style() const noexcept {
        if (theme.dark) {
            return { RGB(52, 86, 124), RGB(166, 224, 255), RGB(76, 146, 214), 0.72f, 0.26f, corner_radius(6), 1.6f, true };
        }
        return { RGB(204, 228, 252), RGB(255, 255, 255), RGB(130, 186, 240), 0.80f, 0.22f, corner_radius(6), 1.6f, false };
    }

    LiquidMath::LiquidGlassStyle checked_style() const noexcept {
        if (theme.dark) {
            return { RGB(42, 68, 98), RGB(150, 216, 255), RGB(66, 126, 188), 0.50f, 0.16f, corner_radius(6), 1.5f, true };
        }
        return { RGB(220, 236, 252), RGB(255, 255, 255), RGB(144, 194, 242), 0.62f, 0.14f, corner_radius(6), 1.5f, false };
    }

    void ensure_timer() {
        if (reduced_motion || !hwnd) return;
        if (!timer_on) {
            last_ms = qpc_now_ms();
            SetTimer(hwnd, MENU_ANIM_TIMER, anim_interval_ms, nullptr);
            timer_on = true;
        }
    }

    void stop_timer() {
        if (timer_on && hwnd) {
            KillTimer(hwnd, MENU_ANIM_TIMER);
            timer_on = false;
        }
    }

    void set_hover(int idx, bool snap = false) {
        if (idx == hover_idx && !snap) return;
        hover_idx = idx;
        if (idx >= 0 && idx < static_cast<int>(item_rects.size()) &&
            !(*items)[idx].is_separator && (*items)[idx].enabled) {
            if (snap) hover_glass.snap(item_rects[idx], 1.0f);
            else hover_glass.set_target(item_rects[idx], 1.0f, reduced_motion);
        } else {
            hover_glass.alpha.set_target(0.0f, reduced_motion);
        }
        ensure_timer();
        if (hwnd) InvalidateRect(hwnd, nullptr, FALSE);
    }

    int hit_test(POINT pt) const noexcept {
        for (int i = 0; i < static_cast<int>(item_rects.size()); ++i) {
            if ((*items)[i].is_separator || !(*items)[i].enabled) continue;
            if (PtInRect(&item_rects[i], pt)) return i;
        }
        return -1;
    }

    void step_keyboard(int dir) {
        int n = static_cast<int>(items->size());
        if (n == 0) return;
        int cur = hover_idx;
        for (int k = 0; k < n; ++k) {
            cur = (cur < 0) ? (dir > 0 ? 0 : n - 1) : ((cur + dir + n) % n);
            if (!(*items)[cur].is_separator && (*items)[cur].enabled) {
                set_hover(cur);
                cursor_pt = { (item_rects[cur].left + item_rects[cur].right) / 2,
                              (item_rects[cur].top + item_rects[cur].bottom) / 2 };
                return;
            }
        }
    }

    void paint(HDC hdc) {
        if (!back_dc || !back_bmp) return;
        RECT full{ 0, 0, width, height };
        HBRUSH bg_br = CreateSolidBrush(theme.dark ? RGB(24, 27, 33) : RGB(242, 246, 252));
        FillRect(back_dc, &full, bg_br);
        DeleteObject(bg_br);

        // Analytical Liquid Glass surface over the menu chassis.
        glass.draw_pill(back_dc, full, cursor_pt, panel_style(), 1.0f, 0.0f);

        // Subtle checked pills behind active options (not currently hovered).
        for (int i = 0; i < static_cast<int>(items->size()); ++i) {
            const auto& it = (*items)[i];
            if (!it.is_separator && it.checked && i != hover_idx) {
                glass.draw_pill(back_dc, item_rects[i], cursor_pt, checked_style(), 1.0f, 0.0f);
            }
        }

        // Gliding Liquid Glass hover lens.
        if (hover_glass.alpha.value > 0.02f) {
            glass.draw_pill(back_dc, hover_glass.current_rect(), cursor_pt, hover_style(),
                            hover_glass.alpha.value, hover_glass.speed_norm());
        }

        SetBkMode(back_dc, TRANSPARENT);
        for (int i = 0; i < static_cast<int>(items->size()); ++i) {
            const auto& it = (*items)[i];
            const RECT& r = item_rects[i];
            if (it.is_separator) {
                int sy = (r.top + r.bottom) / 2;
                RECT sr{ r.left + S(10), sy, r.right - S(10), sy + 1 };
                HBRUSH sb = CreateSolidBrush(theme.dark ? RGB(66, 74, 86) : RGB(212, 220, 232));
                FillRect(back_dc, &sr, sb);
                DeleteObject(sb);
                continue;
            }

            bool is_hov = (i == hover_idx);
            COLORREF fg = !it.enabled ? theme.text_disabled
                        : (is_hov ? theme.text_on_selected : theme.text_primary);
            COLORREF fg_sub = !it.enabled ? theme.text_disabled
                            : (is_hov ? theme.text_on_selected : theme.text_secondary);

            // Checkmark or item glyph on the left gutter.
            wchar_t left_glyph = it.checked ? L'\uE73E' : it.glyph;
            if (left_glyph != 0) {
                RECT gr{ r.left + S(6), r.top, r.left + S(30), r.bottom };
                HGDIOBJ old_f = SelectObject(back_dc, font_icon);
                SetTextColor(back_dc, it.checked ? theme.accent : fg);
                DrawTextW(back_dc, &left_glyph, 1, &gr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                SelectObject(back_dc, old_f);
            }

            // Label text.
            RECT lr{ r.left + S(34), r.top, r.right - S(12), r.bottom };
            if (!it.shortcut.empty()) lr.right -= S(78);
            HGDIOBJ old_f = SelectObject(back_dc, font_ui);
            SetTextColor(back_dc, fg);
            DrawTextW(back_dc, it.label.c_str(), static_cast<int>(it.label.size()), &lr,
                      DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
            SelectObject(back_dc, old_f);

            // Right-aligned keyboard shortcut hint.
            if (!it.shortcut.empty()) {
                RECT kr{ r.right - S(92), r.top, r.right - S(12), r.bottom };
                HGDIOBJ old_sf = SelectObject(back_dc, font_small);
                SetTextColor(back_dc, fg_sub);
                DrawTextW(back_dc, it.shortcut.c_str(), static_cast<int>(it.shortcut.size()), &kr,
                          DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                SelectObject(back_dc, old_sf);
            }
        }

        BitBlt(hdc, 0, 0, width, height, back_dc, 0, 0, SRCCOPY);
    }

    static LRESULT CALLBACK wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
        auto* st = reinterpret_cast<MenuPopupState*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        if (msg == WM_NCCREATE) {
            auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
            st = static_cast<MenuPopupState*>(cs->lpCreateParams);
            st->hwnd = hwnd;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(st));
            return TRUE;
        }
        if (!st) return DefWindowProcW(hwnd, msg, wp, lp);

        switch (msg) {
            case WM_ERASEBKGND:
                return 1;

            case WM_PAINT: {
                PAINTSTRUCT ps{};
                HDC hdc = BeginPaint(hwnd, &ps);
                st->paint(hdc);
                EndPaint(hwnd, &ps);
                return 0;
            }

            case WM_TIMER:
                if (wp == MENU_ANIM_TIMER) {
                    double now = qpc_now_ms();
                    float dt = static_cast<float>((now - st->last_ms) * 0.001);
                    st->last_ms = now;
                    if (dt < 0.001f) dt = 0.008f;
                    if (dt > 0.04f) dt = 0.04f;
                    bool moving = st->hover_glass.step(dt, st->reduced_motion);
                    InvalidateRect(hwnd, nullptr, FALSE);
                    if (!moving) st->stop_timer();
                    return 0;
                }
                break;

            case WM_MOUSEMOVE: {
                POINT pt{ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) };
                st->cursor_pt = pt;
                if (!st->tracking) {
                    TRACKMOUSEEVENT tme{ sizeof(tme), TME_LEAVE, hwnd, 0 };
                    TrackMouseEvent(&tme);
                    st->tracking = true;
                }
                int h = st->hit_test(pt);
                if (h != st->hover_idx) {
                    st->last_light_pt = pt;
                    st->last_light_tick = GetTickCount64();
                    st->set_hover(h);
                } else if (h >= 0 && !st->reduced_motion) {
                    int dx = pt.x - st->last_light_pt.x;
                    int dy = pt.y - st->last_light_pt.y;
                    ULONGLONG now = GetTickCount64();
                    if (dx * dx + dy * dy >= 144 && now - st->last_light_tick >= 24) {
                        st->last_light_pt = pt;
                        st->last_light_tick = now;
                        InvalidateRect(hwnd, &st->item_rects[h], FALSE);
                    }
                }
                return 0;
            }

            case WM_MOUSELEAVE:
                st->tracking = false;
                st->set_hover(-1);
                return 0;

            case WM_LBUTTONUP: {
                POINT pt{ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) };
                int h = st->hit_test(pt);
                if (h >= 0) {
                    st->chosen_id = (*st->items)[h].id;
                    st->done = true;
                } else if (pt.x < 0 || pt.y < 0 || pt.x >= st->width || pt.y >= st->height) {
                    st->done = true;
                }
                return 0;
            }

            case WM_LBUTTONDOWN:
            case WM_RBUTTONDOWN: {
                POINT pt{ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) };
                if (pt.x < 0 || pt.y < 0 || pt.x >= st->width || pt.y >= st->height) {
                    st->done = true;
                }
                return 0;
            }

            case WM_KEYDOWN:
                if (wp == VK_ESCAPE) { st->done = true; return 0; }
                if (wp == VK_DOWN)   { st->step_keyboard(+1); return 0; }
                if (wp == VK_UP)     { st->step_keyboard(-1); return 0; }
                if (wp == VK_RETURN || wp == VK_SPACE) {
                    if (st->hover_idx >= 0 && st->hover_idx < static_cast<int>(st->items->size())) {
                        st->chosen_id = (*st->items)[st->hover_idx].id;
                        st->done = true;
                    }
                    return 0;
                }
                break;

            case WM_ACTIVATE:
                if (LOWORD(wp) == WA_INACTIVE) {
                    st->done = true;
                }
                return 0;

            case WM_DESTROY:
                st->stop_timer();
                return 0;
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
};

} // namespace

void set_liquid_menu_preferences(int width_percent, int font_percent) {
    g_menu_width_percent = std::clamp(width_percent, 90, 140);
    g_menu_font_percent = std::clamp(font_percent, 85, 140);
}

UINT show_liquid_popup_menu(
    HWND owner,
    POINT screen_pt,
    const std::vector<LiquidMenuItem>& items,
    const ThemeColors& theme,
    UINT dpi,
    bool reduced_motion
) {
    if (items.empty()) return 0;

    static bool class_reg = false;
    if (!class_reg) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW;
        wc.lpfnWndProc = MenuPopupState::wnd_proc;
        wc.hInstance = GetModuleHandleW(nullptr);
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kMenuClassName;
        if (RegisterClassExW(&wc) || GetLastError() == ERROR_CLASS_ALREADY_EXISTS) {
            class_reg = true;
        }
    }

    MenuPopupState st;
    st.owner = owner;
    st.items = &items;
    st.theme = theme;
    st.dpi = dpi;
    st.reduced_motion = reduced_motion;
    st.glass.set_enabled(!reduced_motion);
    st.anim_interval_ms = LiquidMath::query_display_anim_interval_ms();
    st.hover_glass.configure(28.0f, 0.84f);

    auto make_font = [&](const wchar_t* face, int pt, int weight) {
        return CreateFontW(-MulDiv(MulDiv(pt, g_menu_font_percent, 100), static_cast<int>(dpi), 72), 0, 0, 0, weight,
                           FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
                           CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH, face);
    };
    st.font_ui    = make_font(L"Segoe UI", 10, FW_NORMAL);
    st.font_small = make_font(L"Segoe UI", 9, FW_NORMAL);
    st.font_icon  = make_font(L"Segoe MDL2 Assets", 10, FW_NORMAL);

    // Measure item widths and compute total popup dimensions.
    HDC scr = GetDC(nullptr);
    HGDIOBJ old_f = SelectObject(scr, st.font_ui);
    int max_lbl = st.S(116);
    int max_key = 0;
    for (const auto& it : items) {
        if (it.is_separator) continue;
        SIZE sz{};
        if (!it.label.empty() && GetTextExtentPoint32W(scr, it.label.c_str(), static_cast<int>(it.label.size()), &sz)) {
            max_lbl = std::max<int>(max_lbl, sz.cx);
        }
        if (!it.shortcut.empty()) {
            SelectObject(scr, st.font_small);
            SIZE ksz{};
            if (GetTextExtentPoint32W(scr, it.shortcut.c_str(), static_cast<int>(it.shortcut.size()), &ksz)) {
                max_key = std::max<int>(max_key, ksz.cx);
            }
            SelectObject(scr, st.font_ui);
        }
    }
    SelectObject(scr, old_f);
    ReleaseDC(nullptr, scr);

    const int pad_x = st.S(6);
    const int pad_y = st.S(6);
    const int row_h = st.SP(34, g_menu_font_percent);
    const int sep_h = st.SP(10, g_menu_font_percent);

    const int natural_width = st.S(52) + max_lbl + (max_key > 0 ? max_key + st.S(26) : 0);
    st.width = std::clamp(MulDiv(natural_width, g_menu_width_percent, 100), st.S(180), st.S(520));
    int y = pad_y;
    st.item_rects.resize(items.size());
    for (size_t i = 0; i < items.size(); ++i) {
        int h = items[i].is_separator ? sep_h : row_h;
        st.item_rects[i] = { pad_x, y, st.width - pad_x, y + h };
        y += h;
    }
    st.height = y + pad_y;

    // Clamp popup cleanly inside the target monitor's work area.
    HMONITOR hmon = MonitorFromPoint(screen_pt, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    int x = screen_pt.x;
    int py = screen_pt.y;
    if (GetMonitorInfoW(hmon, &mi)) {
        if (x + st.width > mi.rcWork.right)  x = std::max<int>(mi.rcWork.left, mi.rcWork.right - st.width);
        if (py + st.height > mi.rcWork.bottom) py = std::max<int>(mi.rcWork.top, screen_pt.y - st.height);
        if (x < mi.rcWork.left) x = mi.rcWork.left;
        if (py < mi.rcWork.top) py = mi.rcWork.top;
    }

    HWND hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
        kMenuClassName,
        L"",
        WS_POPUP | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
        x, py, st.width, st.height,
        owner, nullptr, GetModuleHandleW(nullptr), &st
    );

    if (hwnd) {
        // Subtle 95.5% translucent Liquid Glass surface + Windows 11 native DWM rounded corners.
        SetLayeredWindowAttributes(hwnd, 0, 244, LWA_ALPHA);
        BOOL dark_val = theme.dark ? TRUE : FALSE;
        DwmSetWindowAttribute(hwnd, 20 /* DWMWA_USE_IMMERSIVE_DARK_MODE */, &dark_val, sizeof(dark_val));
        DWORD corner = g_myexplorer_corner_style == 1 ? 2u : g_myexplorer_corner_style == 2 ? 1u : 0u;
        const HRESULT corner_result = DwmSetWindowAttribute(hwnd, 33 /* DWMWA_WINDOW_CORNER_PREFERENCE */, &corner, sizeof(corner));
        if (g_myexplorer_corner_style == 1 && FAILED(corner_result) && !myexplorer_is_windows_11_or_later()) {
            HRGN rounded = CreateRoundRectRgn(0, 0, st.width + 1, st.height + 1, st.S(20), st.S(20));
            if (rounded) SetWindowRgn(hwnd, rounded, TRUE);
        } else {
            SetWindowRgn(hwnd, nullptr, TRUE);
        }
        COLORREF border_col = theme.dark ? RGB(74, 92, 114) : RGB(176, 194, 214);
        DwmSetWindowAttribute(hwnd, 34 /* DWMWA_BORDER_COLOR */, &border_col, sizeof(border_col));

        HDC wdc = GetDC(hwnd);
        st.back_dc = CreateCompatibleDC(wdc);
        st.back_bmp = CreateCompatibleBitmap(wdc, st.width, st.height);
        SelectObject(st.back_dc, st.back_bmp);
        ReleaseDC(hwnd, wdc);

        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        UpdateWindow(hwnd);

        // Modal message pump that exits immediately on selection, Escape, or click outside.
        MSG msg{};
        while (!st.done && GetMessageW(&msg, nullptr, 0, 0) > 0) {
            if ((msg.message == WM_LBUTTONDOWN || msg.message == WM_RBUTTONDOWN ||
                 msg.message == WM_NCLBUTTONDOWN || msg.message == WM_NCRBUTTONDOWN) &&
                msg.hwnd != hwnd) {
                st.done = true;
                // Re-post clicks outside so the owner window receives them seamlessly.
                PostMessageW(msg.hwnd, msg.message, msg.wParam, msg.lParam);
                break;
            }
            if (msg.message == WM_MOUSEWHEEL && msg.hwnd != hwnd) {
                st.done = true;
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if (st.back_dc) DeleteDC(st.back_dc);
        if (st.back_bmp) DeleteObject(st.back_bmp);
        st.glass.release();
        DestroyWindow(hwnd);
        if (owner && IsWindow(owner)) SetForegroundWindow(owner);
    }

    if (st.font_ui) DeleteObject(st.font_ui);
    if (st.font_small) DeleteObject(st.font_small);
    if (st.font_icon) DeleteObject(st.font_icon);
    return st.chosen_id;
}
