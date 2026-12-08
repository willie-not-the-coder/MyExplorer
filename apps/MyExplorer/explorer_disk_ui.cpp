#include "explorer_window.hpp"

#include <shobjidl.h>
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cwctype>

namespace {

enum DiskChipId : int {
    CHIP_DRIVE_BASE = 1000,
    CHIP_PICK_FOLDER = 2001,
    CHIP_RESCAN = 2002,
    CHIP_VIEW_TREE = 2010,
    CHIP_VIEW_LARGEST = 2011,
    CHIP_VIEW_STALE = 2012,
    CHIP_VIEW_TYPES = 2013,
    CHIP_TOGGLE_MAP = 2014,
    CHIP_AGE_30 = 2020,
    CHIP_AGE_90 = 2021,
    CHIP_AGE_180 = 2022,
    CHIP_AGE_365 = 2023,
    CHIP_SZ_1M = 2030,
    CHIP_SZ_10M = 2031,
    CHIP_SZ_100M = 2032,
    CHIP_CLEAR_EXT = 2040
};

inline bool pt_in_r(const RECT& r, POINT p) noexcept {
    return PtInRect(&r, p) != FALSE;
}

void fill_solid_r(HDC hdc, const RECT& r, COLORREF c) {
    HBRUSH br = CreateSolidBrush(c);
    FillRect(hdc, &r, br);
    DeleteObject(br);
}

void draw_round_r(HDC hdc, const RECT& r, int rad, COLORREF fill, COLORREF border, bool has_border) {
    HBRUSH br = CreateSolidBrush(fill);
    HPEN pen = has_border ? CreatePen(PS_SOLID, 1, border) : static_cast<HPEN>(GetStockObject(NULL_PEN));
    HGDIOBJ ob = SelectObject(hdc, br);
    HGDIOBJ op = SelectObject(hdc, pen);
    const int effective = myexplorer_effective_corner_radius(rad);
    if (effective <= 0) Rectangle(hdc, r.left, r.top, r.right, r.bottom);
    else RoundRect(hdc, r.left, r.top, r.right, r.bottom, effective, effective);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br);
    if (has_border) DeleteObject(pen);
}

void draw_glyph_r(HDC hdc, HFONT f, wchar_t g, const RECT& r, COLORREF c) {
    HGDIOBJ of = SelectObject(hdc, f);
    SetTextColor(hdc, c);
    SetBkMode(hdc, TRANSPARENT);
    RECT rr = r;
    DrawTextW(hdc, &g, 1, &rr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(hdc, of);
}

void draw_text_r(HDC hdc, HFONT f, std::wstring_view t, const RECT& r, COLORREF c, UINT flags) {
    if (t.empty() || r.right <= r.left || r.bottom <= r.top) return;
    HGDIOBJ of = SelectObject(hdc, f);
    SetTextColor(hdc, c);
    SetBkMode(hdc, TRANSPARENT);
    RECT rr = r;
    DrawTextW(hdc, t.data(), static_cast<int>(t.size()), &rr,
              flags | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
    SelectObject(hdc, of);
}

int64_t now_filetime_u() noexcept {
    FILETIME ft{};
    GetSystemTimeAsFileTime(&ft);
    return (static_cast<int64_t>(ft.dwHighDateTime) << 32) | ft.dwLowDateTime;
}

std::wstring pick_folder_dialog(HWND owner, const std::wstring& initial) {
    IFileOpenDialog* dlg = nullptr;
    if (FAILED(CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&dlg))) || !dlg) {
        return {};
    }
    DWORD opts = 0;
    if (SUCCEEDED(dlg->GetOptions(&opts))) {
        dlg->SetOptions(opts | FOS_PICKFOLDERS | FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM);
    }
    dlg->SetTitle(L"Select folder to analyze");
    if (!initial.empty()) {
        IShellItem* init_item = nullptr;
        if (SUCCEEDED(SHCreateItemFromParsingName(initial.c_str(), nullptr, IID_PPV_ARGS(&init_item))) && init_item) {
            dlg->SetFolder(init_item);
            init_item->Release();
        }
    }
    std::wstring chosen;
    if (SUCCEEDED(dlg->Show(owner))) {
        IShellItem* res = nullptr;
        if (SUCCEEDED(dlg->GetResult(&res)) && res) {
            PWSTR p = nullptr;
            if (SUCCEEDED(res->GetDisplayName(SIGDN_FILESYSPATH, &p)) && p) {
                chosen = p;
                CoTaskMemFree(p);
            }
            res->Release();
        }
    }
    dlg->Release();
    return chosen;
}

} // namespace

void ExplorerWindow::open_disk_analyzer(const std::wstring& target_path) {
    if (tabs_.empty()) return;
    std::wstring resolved = target_path;
    if (resolved.empty()) {
        if (!disk_target_path_.empty()) resolved = disk_target_path_;
        else if (!drives_.empty()) resolved = drives_[0].root;
        else resolved = L"C:\\";
    }
    resolved = normalize_dir_path(resolved);

    const bool need_scan = (!disk_scan_ && !disk_scan_pending_) ||
                           _wcsicmp(disk_target_path_.c_str(), resolved.c_str()) != 0;
    if (need_scan) start_disk_scan(resolved);
    navigate_to(DISK_ANALYZER_PATH, true);
    if (!need_scan) {
        rebuild_disk_rows();
        layout_disk_analyzer();
        invalidate_treemap();
        InvalidateRect(hwnd_, nullptr, FALSE);
    }
}

void ExplorerWindow::start_disk_scan(const std::wstring& target_path) {
    auto resolved = normalize_dir_path(target_path);
    if (resolved.empty()) resolved = L"C:\\";
    if (disk_scan_pending_ && _wcsicmp(disk_target_path_.c_str(), resolved.c_str()) == 0) {
        return;
    }
    disk_target_path_ = std::move(resolved);
    disk_scan_.reset();
    disk_rows_.clear();
    disk_expanded_.clear();
    disk_selected_node_ = DISK_NODE_NONE;
    disk_hover_treemap_node_ = DISK_NODE_NONE;
    disk_treemap_root_ = 0;
    disk_filter_ext_ = DISK_EXT_NONE;
    disk_scroll_y_ = 0;
    disk_ext_scroll_y_ = 0;
    treemap_.release();
    treemap_dirty_ = true;

    build_breadcrumbs();
    layout_disk_analyzer();
    disk_scan_pending_ = true;
    disk_engine_.start_scan(hwnd_, disk_target_path_);
    ensure_anim_running();
    InvalidateRect(hwnd_, nullptr, FALSE);
}

void ExplorerWindow::invalidate_treemap() {
    treemap_dirty_ = true;
}

void ExplorerWindow::ensure_treemap_rendered() {
    if (!disk_scan_ || !disk_show_treemap_ || disk_scan_->nodes.empty()) return;
    int w = rc_disk_treemap_.right - rc_disk_treemap_.left;
    int h = rc_disk_treemap_.bottom - rc_disk_treemap_.top;
    if (w <= 8 || h <= 8) return;
    if (!treemap_dirty_ && treemap_.bmp && treemap_.width == w && treemap_.height == h &&
        treemap_.root_idx == disk_treemap_root_ && treemap_.highlight_ext == disk_filter_ext_ &&
        treemap_.dark == theme_.dark) {
        return;
    }
    render_squarified_cushion_treemap(*disk_scan_, disk_treemap_root_, w, h, theme_.dark, disk_filter_ext_, treemap_);
    treemap_dirty_ = false;
}

void ExplorerWindow::layout_disk_analyzer() {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    const int L = rc_content_.left;
    const int T = rc_content_.top;
    const int R = rc_content_.right;
    const int B = rc_content_.bottom;
    const int W = std::max(0, R - L);

    rc_disk_toolbar_ = { L, T, R, T + S(38) };
    rc_disk_summary_ = { L, rc_disk_toolbar_.bottom, R, rc_disk_toolbar_.bottom + S(30) };

    // Build responsive Liquid Glass toolbar chips.
    disk_chips_.clear();
    HDC hdc = hwnd_ ? GetDC(hwnd_) : nullptr;
    HGDIOBJ old_f = (hdc && font_ui_small_) ? SelectObject(hdc, font_ui_small_) : nullptr;
    auto meas_w = [&](const std::wstring& s) -> int {
        if (!hdc || s.empty()) return S(24);
        SIZE sz{};
        GetTextExtentPoint32W(hdc, s.c_str(), static_cast<int>(s.size()), &sz);
        return sz.cx;
    };

    const int cy = rc_disk_toolbar_.top + S(5);
    const int ch = S(28);
    int lx = L + S(10);

    // Left group: Drives + Folder picker + Rescan (generous padding so text never clips at 150% DPI).
    for (int i = 0; i < static_cast<int>(drives_.size()) && i < 6; ++i) {
        std::wstring lbl = drives_[i].root.substr(0, 2);
        bool act = (_wcsicmp(disk_target_path_.c_str(), drives_[i].root.c_str()) == 0);
        int bw = S(32) + meas_w(lbl);
        disk_chips_.push_back({ CHIP_DRIVE_BASE + i, { lx, cy, lx + bw, cy + ch }, lbl, drives_[i].root, act, Icons::Drive });
        lx += bw + S(4);
    }
    {
        std::wstring lbl = L"Folder";
        bool custom_folder = (!disk_target_path_.empty() && disk_target_path_.size() > 3);
        int bw = S(32) + meas_w(lbl);
        disk_chips_.push_back({ CHIP_PICK_FOLDER, { lx, cy, lx + bw, cy + ch }, lbl, L"", custom_folder, Icons::Folder });
        lx += bw + S(4);
    }
    {
        std::wstring lbl = L"Rescan";
        int bw = S(32) + meas_w(lbl);
        disk_chips_.push_back({ CHIP_RESCAN, { lx, cy, lx + bw, cy + ch }, lbl, L"", false, Icons::Refresh });
        lx += bw + S(8);
    }

    // Right group: Sub-views (Tree, Largest, Rarely Used, Types, Map toggle).
    struct RightDef { int id; const wchar_t* lbl; bool act; wchar_t g; };
    RightDef rdefs[] = {
        { CHIP_TOGGLE_MAP,   L"Map",    disk_show_treemap_,                Icons::ViewGrid },
        { CHIP_VIEW_TYPES,   L"Types",  disk_view_ == DiskSubView::FileTypes,  Icons::Filter },
        { CHIP_VIEW_STALE,   L"Unused", disk_view_ == DiskSubView::RarelyUsed, Icons::Clock },
        { CHIP_VIEW_LARGEST, L"Top",    disk_view_ == DiskSubView::Largest,    Icons::Sort },
        { CHIP_VIEW_TREE,    L"Tree",   disk_view_ == DiskSubView::Tree,       Icons::Storage }
    };
    int rx = R - S(10);
    for (const auto& rd : rdefs) {
        std::wstring lbl(rd.lbl);
        int bw = S(32) + meas_w(lbl);
        if (rx - bw < lx + S(2)) break;
        disk_chips_.push_back({ rd.id, { rx - bw, cy, rx, cy + ch }, lbl, L"", rd.act, rd.g });
        rx -= bw + S(4);
    }

    // Summary row interactive chips (Stale age/size filters OR Clear Extension Filter pill).
    const int sy = rc_disk_summary_.top + S(4);
    const int sh = S(22);
    if (disk_view_ == DiskSubView::RarelyUsed) {
        int sx = L + S(10);
        auto add_s = [&](int id, const wchar_t* lbl, bool act) {
            std::wstring s(lbl);
            int bw = S(16) + meas_w(s);
            if (sx + bw < R - S(190)) {
                disk_chips_.push_back({ id, { sx, sy, sx + bw, sy + sh }, s, L"", act, 0 });
                sx += bw + S(4);
            }
        };
        add_s(CHIP_AGE_30,  L"> 30d",  disk_stale_days_ == 30);
        add_s(CHIP_AGE_90,  L"> 90d",  disk_stale_days_ == 90);
        add_s(CHIP_AGE_180, L"> 180d", disk_stale_days_ == 180);
        add_s(CHIP_AGE_365, L"> 1y",   disk_stale_days_ == 365);
        sx += S(6);
        add_s(CHIP_SZ_1M,   L"1M+",   disk_stale_min_bytes_ == 1ULL * 1024 * 1024);
        add_s(CHIP_SZ_10M,  L"10M+",  disk_stale_min_bytes_ == 10ULL * 1024 * 1024);
        add_s(CHIP_SZ_100M, L"100M+", disk_stale_min_bytes_ == 100ULL * 1024 * 1024);
    }

    if (disk_filter_ext_ != DISK_EXT_NONE && disk_scan_ && disk_filter_ext_ < disk_scan_->ext_stats.size()) {
        std::wstring lbl = L"Ext: " + disk_scan_->ext_stats[disk_filter_ext_].ext + L"  ×";
        int bw = S(18) + meas_w(lbl);
        disk_chips_.push_back({ CHIP_CLEAR_EXT, { R - S(10) - bw, sy, R - S(10), sy + sh }, lbl, L"", true, 0 });
    }

    if (old_f) SelectObject(hdc, old_f);
    if (hdc) ReleaseDC(hwnd_, hdc);

    // Split vertical body into Top (Table + responsive File Types panel) and Bottom (Cushion Treemap).
    int body_top = rc_disk_summary_.bottom;
    int body_h = std::max(0, B - body_top);
    int top_bottom = B;
    if (disk_show_treemap_ && body_h >= S(220)) {
        int split_y = body_top + static_cast<int>(std::lround(body_h * disk_split_ratio_));
        split_y = std::clamp(split_y, body_top + S(110), B - S(96));
        top_bottom = split_y;
        rc_disk_hsplit_ = { L, split_y, R, split_y + S(5) };
        rc_disk_treemap_bar_ = { L, rc_disk_hsplit_.bottom, R, rc_disk_hsplit_.bottom + S(24) };
        rc_disk_treemap_ = { L, rc_disk_treemap_bar_.bottom, R, B };
        rc_disk_reset_zoom_ = (disk_treemap_root_ != 0)
            ? RECT{ R - S(94), rc_disk_treemap_bar_.top + S(2), R - S(8), rc_disk_treemap_bar_.bottom - S(2) }
            : RECT{};
    } else {
        rc_disk_hsplit_ = {};
        rc_disk_treemap_bar_ = {};
        rc_disk_treemap_ = {};
        rc_disk_reset_zoom_ = {};
    }

    bool show_ext_side = (W >= S(740) && disk_view_ != DiskSubView::FileTypes);
    int ext_w = show_ext_side ? S(224) : 0;
    rc_disk_table_hdr_ = { L, body_top, R - ext_w, body_top + S(26) };
    rc_disk_table_     = { L, rc_disk_table_hdr_.bottom, R - ext_w, top_bottom };
    rc_disk_extpane_   = show_ext_side ? RECT{ R - ext_w, body_top, R, top_bottom } : RECT{};
}

void ExplorerWindow::rebuild_disk_rows() {
    disk_rows_.clear();
    if (!disk_scan_ || disk_scan_->nodes.empty()) return;

    const std::wstring filter = tabs_.empty() ? L"" : cur_tab().filter_text;

    if (disk_view_ == DiskSubView::Tree) {
        std::wstring q_low = filter;
        for (auto& c : q_low) c = static_cast<wchar_t>(towlower(c));

        // Iterative DFS so deeply nested directories never overflow the stack.
        struct Frame { uint32_t node; int depth; };
        std::vector<Frame> st;
        st.reserve(256);
        st.push_back({ 0, 0 });

        std::vector<uint32_t> rev_kids;
        rev_kids.reserve(128);

        while (!st.empty() && disk_rows_.size() < 25000) {
            Frame f = st.back();
            st.pop_back();
            const auto& nd = disk_scan_->nodes[f.node];
            if (nd.flags & DISK_FLAG_DELETED) continue;
            if (!show_hidden_ && f.node != 0 && (nd.flags & DISK_FLAG_HIDDEN)) continue;

            bool is_dir = (nd.flags & DISK_FLAG_DIR) != 0;
            bool has_kids = false;
            if (is_dir) {
                for (uint32_t c = nd.first_child; c != DISK_NODE_NONE; c = disk_scan_->nodes[c].next_sibling) {
                    if (!(disk_scan_->nodes[c].flags & DISK_FLAG_DELETED)) { has_kids = true; break; }
                }
            }
            bool exp = is_dir && (disk_expanded_.count(f.node) > 0);

            bool match_ext = (disk_filter_ext_ == DISK_EXT_NONE) || is_dir || (nd.ext_id == disk_filter_ext_);
            bool match_q = q_low.empty() || f.node == 0 || is_dir;
            if (!match_q) {
                std::wstring nm = disk_scan_->node_name(f.node);
                for (auto& c : nm) c = static_cast<wchar_t>(towlower(c));
                match_q = (nm.find(q_low) != std::wstring::npos);
            }

            if (match_ext && match_q) {
                disk_rows_.push_back({ f.node, f.depth, has_kids, exp });
            }

            if (exp && has_kids) {
                rev_kids.clear();
                for (uint32_t c = nd.first_child; c != DISK_NODE_NONE; c = disk_scan_->nodes[c].next_sibling) {
                    if (!(disk_scan_->nodes[c].flags & DISK_FLAG_DELETED)) rev_kids.push_back(c);
                }
                for (size_t k = rev_kids.size(); k-- > 0;) {
                    st.push_back({ rev_kids[k], f.depth + 1 });
                }
            }
        }
    } else if (disk_view_ == DiskSubView::Largest) {
        auto hits = disk_scan_->query_largest_files(filter, disk_filter_ext_, 2000);
        disk_rows_.reserve(hits.size());
        for (uint32_t id : hits) disk_rows_.push_back({ id, 0, false, false });
    } else if (disk_view_ == DiskSubView::RarelyUsed) {
        auto hits = disk_scan_->query_rarely_used_files(disk_stale_days_, disk_stale_min_bytes_, filter, disk_filter_ext_, 2000);
        disk_rows_.reserve(hits.size());
        for (uint32_t id : hits) disk_rows_.push_back({ id, 0, false, false });
    } else if (disk_view_ == DiskSubView::FileTypes) {
        std::wstring q_low = filter;
        for (auto& c : q_low) c = static_cast<wchar_t>(towlower(c));
        for (uint32_t i = 0; i < static_cast<uint32_t>(disk_scan_->ext_stats.size()); ++i) {
            const auto& es = disk_scan_->ext_stats[i];
            if (es.file_count == 0) continue;
            if (!q_low.empty()) {
                std::wstring ex = es.ext;
                for (auto& c : ex) c = static_cast<wchar_t>(towlower(c));
                if (ex.find(q_low) == std::wstring::npos) continue;
            }
            disk_rows_.push_back({ i, 0, false, false }); // node_idx holds ext_id in FileTypes view
        }
    }

    int row_h = dpi_scale(26, dpi_);
    int view_h = std::max(1, static_cast<int>(rc_disk_table_.bottom - rc_disk_table_.top));
    int max_sc = std::max(0, static_cast<int>(disk_rows_.size()) * row_h - view_h + dpi_scale(8, dpi_));
    disk_scroll_y_ = std::clamp(disk_scroll_y_, 0, max_sc);
}

void ExplorerWindow::reveal_disk_node(uint32_t node_idx) {
    if (!disk_scan_ || node_idx >= disk_scan_->nodes.size()) return;
    disk_selected_node_ = node_idx;
    if (disk_view_ == DiskSubView::Tree) {
        uint32_t cur = disk_scan_->nodes[node_idx].parent_idx;
        while (cur != DISK_NODE_NONE && cur < disk_scan_->nodes.size()) {
            disk_expanded_.insert(cur);
            if (cur == 0) break;
            cur = disk_scan_->nodes[cur].parent_idx;
        }
        rebuild_disk_rows();
        int row_h = dpi_scale(26, dpi_);
        int view_h = std::max(1, static_cast<int>(rc_disk_table_.bottom - rc_disk_table_.top));
        for (int i = 0; i < static_cast<int>(disk_rows_.size()); ++i) {
            if (disk_rows_[i].node_idx == node_idx) {
                int ry = i * row_h;
                if (ry < disk_scroll_y_ || ry + row_h > disk_scroll_y_ + view_h) {
                    disk_scroll_y_ = std::max(0, ry - view_h / 3);
                }
                break;
            }
        }
    }
    InvalidateRect(hwnd_, &rc_content_, FALSE);
}

void ExplorerWindow::paint_disk_analyzer(HDC hdc) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    rc_disk_cancel_scan_ = {};

    // 1. Top Toolbar with Liquid Glass pills.
    fill_solid_r(hdc, rc_disk_toolbar_, theme_.header_bg);
    for (int i = 0; i < static_cast<int>(disk_chips_.size()); ++i) {
        const auto& c = disk_chips_[i];
        if (!pt_in_r(rc_disk_toolbar_, { (c.rc.left + c.rc.right) / 2, (c.rc.top + c.rc.bottom) / 2 })) continue;
        if (c.active) {
            glass_.draw_pill(hdc, c.rc, cursor_pt_, glass_style_selected(), 0.96f, 0.0f);
        } else if (i == disk_hover_chip_) {
            glass_.draw_pill(hdc, c.rc, cursor_pt_, glass_style_hover(), 0.92f, 0.0f);
        } else {
            glass_.draw_pill(hdc, c.rc, cursor_pt_, glass_style_tab(), theme_.dark ? 0.36f : 0.62f, 0.0f);
        }
        COLORREF fg = c.active ? theme_.text_on_selected : theme_.text_primary;
        if (c.glyph != 0) {
            RECT gr{ c.rc.left + S(5), c.rc.top, c.rc.left + S(23), c.rc.bottom };
            draw_glyph_r(hdc, font_icon_sm_, c.glyph, gr, (c.id == CHIP_RESCAN || c.active) ? fg : theme_.accent);
            RECT lr{ c.rc.left + S(23), c.rc.top, c.rc.right - S(5), c.rc.bottom };
            draw_text_r(hdc, font_ui_small_, c.label, lr, fg, DT_LEFT | DT_VCENTER);
        } else {
            draw_text_r(hdc, font_ui_small_, c.label, c.rc, fg, DT_CENTER | DT_VCENTER);
        }
    }
    fill_solid_r(hdc, { rc_disk_toolbar_.left, rc_disk_toolbar_.bottom - 1, rc_disk_toolbar_.right, rc_disk_toolbar_.bottom }, theme_.border_subtle);

    // 2. Summary / Stale filter strip.
    fill_solid_r(hdc, rc_disk_summary_, theme_.navbar_bg);
    for (int i = 0; i < static_cast<int>(disk_chips_.size()); ++i) {
        const auto& c = disk_chips_[i];
        if (!pt_in_r(rc_disk_summary_, { (c.rc.left + c.rc.right) / 2, (c.rc.top + c.rc.bottom) / 2 })) continue;
        if (c.active) {
            glass_.draw_pill(hdc, c.rc, cursor_pt_, glass_style_selected(), 0.95f, 0.0f);
        } else if (i == disk_hover_chip_) {
            glass_.draw_pill(hdc, c.rc, cursor_pt_, glass_style_hover(), 0.90f, 0.0f);
        } else {
            draw_round_r(hdc, c.rc, S(5), theme_.header_bg, theme_.border_subtle, true);
        }
        COLORREF fg = c.active ? theme_.text_on_selected : theme_.text_secondary;
        draw_text_r(hdc, font_ui_small_, c.label, c.rc, fg, DT_CENTER | DT_VCENTER);
    }

    if (disk_view_ == DiskSubView::RarelyUsed && disk_scan_) {
        uint64_t reclaim = 0;
        for (const auto& row : disk_rows_) {
            if (row.node_idx < disk_scan_->nodes.size()) {
                const auto& nd = disk_scan_->nodes[row.node_idx];
                reclaim += (nd.allocated > 0) ? nd.allocated : nd.size;
            }
        }
        int left_lim = rc_disk_summary_.left + S(10);
        for (const auto& c : disk_chips_) {
            if (c.id != CHIP_CLEAR_EXT && pt_in_r(rc_disk_summary_, { (c.rc.left + c.rc.right) / 2, (c.rc.top + c.rc.bottom) / 2 })) {
                left_lim = std::max<int>(left_lim, c.rc.right + S(10));
            }
        }
        int right_lim = (disk_filter_ext_ != DISK_EXT_NONE) ? rc_disk_summary_.right - S(130) : rc_disk_summary_.right - S(12);
        std::wstring s = std::to_wstring(disk_rows_.size()) + L" stale  |  " + format_file_size(reclaim) + L" reclaimable";
        if (right_lim > left_lim + S(40)) {
            draw_text_r(hdc, font_ui_small_, s, { left_lim, rc_disk_summary_.top, right_lim, rc_disk_summary_.bottom },
                        theme_.accent, DT_RIGHT | DT_VCENTER);
        }
    } else if (disk_scan_ && !disk_scan_->nodes.empty()) {
        const auto& r0 = disk_scan_->nodes[0];
        wchar_t buf[256];
        double sec = disk_scan_->scan_ms * 0.001;
        if (disk_scan_->volume_total_bytes > 0) {
            double pct = (100.0 * static_cast<double>(r0.allocated)) / static_cast<double>(disk_scan_->volume_total_bytes);
            swprintf_s(buf, L"%ls  |  %ls allocated of %ls (%.1f%%)  |  %u files, %u folders  |  %.2f s (%ls)",
                       disk_scan_->target_path.c_str(),
                       format_file_size(r0.allocated).c_str(),
                       format_file_size(disk_scan_->volume_total_bytes).c_str(),
                       std::min(100.0, pct), r0.file_count, r0.folder_count, sec, disk_scan_->method_label.c_str());
        } else {
            swprintf_s(buf, L"%ls  |  %ls allocated (%ls logical)  |  %u files, %u folders  |  %.2f s (%ls)",
                       disk_scan_->target_path.c_str(),
                       format_file_size(r0.allocated).c_str(),
                       format_file_size(r0.size).c_str(),
                       r0.file_count, r0.folder_count, sec, disk_scan_->method_label.c_str());
        }
        int right_lim = (disk_filter_ext_ != DISK_EXT_NONE) ? rc_disk_summary_.right - S(140) : rc_disk_summary_.right - S(12);
        draw_text_r(hdc, font_ui_small_, buf, { rc_disk_summary_.left + S(12), rc_disk_summary_.top, right_lim, rc_disk_summary_.bottom },
                    theme_.text_secondary, DT_LEFT | DT_VCENTER);
    } else if (disk_engine_.is_scanning()) {
        std::wstring s = L"Scanning " + disk_target_path_ + L"...  " +
                         std::to_wstring(disk_engine_.scanned_files()) + L" records  (" +
                         format_file_size(disk_engine_.scanned_bytes()) + L")";
        draw_text_r(hdc, font_ui_small_, s, { rc_disk_summary_.left + S(12), rc_disk_summary_.top, rc_disk_summary_.right - S(12), rc_disk_summary_.bottom },
                    theme_.accent, DT_LEFT | DT_VCENTER);
    }
    fill_solid_r(hdc, { rc_disk_summary_.left, rc_disk_summary_.bottom - 1, rc_disk_summary_.right, rc_disk_summary_.bottom }, theme_.border_subtle);

    // 3. Scanning progress state.
    if (disk_engine_.is_scanning()) {
        int cx = (rc_content_.left + rc_content_.right) / 2;
        int cy = (rc_disk_summary_.bottom + rc_content_.bottom) / 2 - S(20);
        RECT card{ cx - S(210), cy - S(62), cx + S(210), cy + S(74) };
        glass_.draw_pill(hdc, card, cursor_pt_, glass_style_tab(), 0.92f, 0.0f);

        draw_text_r(hdc, font_ui_bold_, L"Analyzing " + disk_target_path_,
                    { card.left + S(16), card.top + S(14), card.right - S(16), card.top + S(38) },
                    theme_.text_primary, DT_CENTER | DT_VCENTER);

        std::wstring sub = std::to_wstring(disk_engine_.scanned_files()) + L" entries read  |  " +
                           format_file_size(disk_engine_.scanned_bytes());
        draw_text_r(hdc, font_ui_small_, sub,
                    { card.left + S(16), card.top + S(40), card.right - S(16), card.top + S(60) },
                    theme_.text_secondary, DT_CENTER | DT_VCENTER);

        // Smooth indeterminate sliding progress pill.
        RECT track{ card.left + S(28), card.top + S(68), card.right - S(28), card.top + S(76) };
        draw_round_r(hdc, track, S(4), theme_.drive_track, theme_.border_subtle, false);
        double phase = std::fmod(qpc_now_ms() * 0.0012, 1.0);
        int tw = track.right - track.left;
        int pw = std::max(S(48), tw / 3);
        int px = track.left + static_cast<int>(phase * (tw + pw)) - pw;
        RECT bar{ std::max<LONG>(track.left, px), track.top, std::min<LONG>(track.right, px + pw), track.bottom };
        if (bar.right > bar.left) draw_round_r(hdc, bar, S(4), theme_.accent, theme_.accent, false);

        rc_disk_cancel_scan_ = { cx - S(52), card.top + S(90), cx + S(52), card.top + S(118) };
        glass_.draw_pill(hdc, rc_disk_cancel_scan_, cursor_pt_, glass_style_hover(), 0.95f, 0.0f);
        draw_text_r(hdc, font_ui_small_, L"Cancel", rc_disk_cancel_scan_, theme_.text_primary, DT_CENTER | DT_VCENTER);
        return;
    }

    if (!disk_scan_ || disk_scan_->nodes.empty()) {
        std::wstring msg = (disk_scan_ && !disk_scan_->error_message.empty())
            ? disk_scan_->error_message
            : L"Select a drive or folder above to analyze disk space.";
        draw_text_r(hdc, font_ui_, msg, { rc_content_.left + S(24), rc_disk_summary_.bottom + S(80), rc_content_.right - S(24), rc_disk_summary_.bottom + S(110) },
                    theme_.text_secondary, DT_CENTER | DT_VCENTER);
        return;
    }

    // 4. Table column header.
    fill_solid_r(hdc, rc_disk_table_hdr_, theme_.header_bg);
    const int tl = rc_disk_table_.left;
    const int tr = rc_disk_table_.right - S(14);
    const int tw = std::max(S(320), tr - tl);

    // Responsive column layout depending on active sub-view.
    int c_x[7]{};
    int c_w[7]{};
    int ncols = 0;
    const wchar_t* hdrs[7]{};
    bool right_align[7]{};

    if (disk_view_ == DiskSubView::Tree) {
        const bool compact = (tw < S(680));
        ncols = compact ? 6 : 7;
        if (compact) {
            c_w[5] = S(64);  // Unused
            c_w[4] = S(98);  // Modified
            c_w[3] = S(58);  // Files
            c_w[2] = S(78);  // Allocated
            c_w[1] = S(116); // % of Parent
            c_w[0] = std::max(S(140), tw - (c_w[1] + c_w[2] + c_w[3] + c_w[4] + c_w[5]) - S(12));
            const wchar_t* h[] = { L"Folder / File", L"% of Parent", L"Allocated", L"Files", L"Modified", L"Unused" };
            bool ra[] = { false, false, true, true, false, true };
            for (int i = 0; i < ncols; ++i) { hdrs[i] = h[i]; right_align[i] = ra[i]; }
        } else {
            c_w[6] = S(66);  // Unused
            c_w[5] = S(102); // Modified
            c_w[4] = S(60);  // Files
            c_w[3] = S(74);  // Size
            c_w[2] = S(80);  // Allocated
            c_w[1] = S(122); // % of Parent
            c_w[0] = std::max(S(150), tw - (c_w[1] + c_w[2] + c_w[3] + c_w[4] + c_w[5] + c_w[6]) - S(12));
            const wchar_t* h[] = { L"Folder / File", L"% of Parent", L"Allocated", L"Size", L"Files", L"Modified", L"Unused" };
            bool ra[] = { false, false, true, true, true, false, true };
            for (int i = 0; i < ncols; ++i) { hdrs[i] = h[i]; right_align[i] = ra[i]; }
        }
    } else if (disk_view_ == DiskSubView::FileTypes) {
        ncols = 5;
        c_w[4] = S(86);  // Files
        c_w[3] = S(96);  // Size
        c_w[2] = S(104); // Allocated
        c_w[1] = S(160); // % Share
        c_w[0] = std::max(S(130), tw - (c_w[1] + c_w[2] + c_w[3] + c_w[4]) - S(12));
        const wchar_t* h[] = { L"Extension", L"% of Scan", L"Allocated", L"Size", L"Files" };
        bool ra[] = { false, false, true, true, true };
        for (int i = 0; i < ncols; ++i) { hdrs[i] = h[i]; right_align[i] = ra[i]; }
    } else {
        ncols = 6;
        c_w[5] = S(72);  // Unused
        c_w[4] = S(112); // Modified
        c_w[3] = S(76);  // Size
        c_w[2] = S(82);  // Allocated
        int rem = std::max(S(240), tw - (c_w[2] + c_w[3] + c_w[4] + c_w[5]) - S(12));
        c_w[0] = (rem * 44) / 100;
        c_w[1] = rem - c_w[0];
        const wchar_t* h[] = { L"File", L"Folder", L"Allocated", L"Size", L"Modified", L"Unused" };
        bool ra[] = { false, false, true, true, false, true };
        for (int i = 0; i < ncols; ++i) { hdrs[i] = h[i]; right_align[i] = ra[i]; }
    }
    int cx = tl + S(8);
    for (int i = 0; i < ncols; ++i) {
        c_x[i] = cx;
        RECT hr{ cx + S(4), rc_disk_table_hdr_.top, std::min(tr, cx + c_w[i] - S(4)), rc_disk_table_hdr_.bottom };
        draw_text_r(hdc, font_ui_small_, hdrs[i], hr, theme_.text_secondary, (right_align[i] ? DT_RIGHT : DT_LEFT) | DT_VCENTER);
        fill_solid_r(hdc, { cx + c_w[i] - 1, rc_disk_table_hdr_.top + S(5), cx + c_w[i], rc_disk_table_hdr_.bottom - S(5) }, theme_.border_subtle);
        cx += c_w[i];
    }
    fill_solid_r(hdc, { rc_disk_table_hdr_.left, rc_disk_table_hdr_.bottom - 1, rc_disk_table_hdr_.right, rc_disk_table_hdr_.bottom }, theme_.border_subtle);

    // 5. Virtualized table rows.
    int saved_tbl = SaveDC(hdc);
    IntersectClipRect(hdc, rc_disk_table_.left, rc_disk_table_.top, rc_disk_table_.right, rc_disk_table_.bottom);

    const int row_h = S(26);
    const int n_rows = static_cast<int>(disk_rows_.size());
    const int view_h = std::max(1, static_cast<int>(rc_disk_table_.bottom - rc_disk_table_.top));
    const int content_h = n_rows * row_h + S(8);
    const bool has_sb = content_h > view_h;
    const int row_right = rc_disk_table_.right - (has_sb ? S(14) : S(6));
    const int first_vis = std::max(0, disk_scroll_y_ / row_h);
    const int last_vis  = std::min(n_rows, (disk_scroll_y_ + view_h) / row_h + 2);
    const int64_t now_ft = now_filetime_u();
    const uint64_t root_alloc = std::max<uint64_t>(1, disk_scan_->nodes[0].allocated > 0 ? disk_scan_->nodes[0].allocated : disk_scan_->nodes[0].size);

    for (int i = first_vis; i < last_vis; ++i) {
        const auto& row = disk_rows_[i];
        int y = rc_disk_table_.top + i * row_h - disk_scroll_y_;
        RECT rr{ rc_disk_table_.left + S(4), y + 1, row_right, y + row_h - 1 };

        bool sel = (disk_view_ == DiskSubView::FileTypes)
            ? (disk_filter_ext_ == static_cast<uint16_t>(row.node_idx))
            : (row.node_idx == disk_selected_node_);
        if (sel) {
            glass_.draw_pill(hdc, rr, cursor_pt_, glass_style_selected(), 0.96f, 0.0f);
        } else if (i == disk_hover_row_) {
            glass_.draw_pill(hdc, rr, cursor_pt_, glass_style_hover(), 0.85f, 0.0f);
        }

        COLORREF fg_main = sel ? theme_.text_on_selected : theme_.text_primary;
        COLORREF fg_sub  = sel ? theme_.text_on_selected : theme_.text_secondary;

        if (disk_view_ == DiskSubView::FileTypes) {
            const auto& es = disk_scan_->ext_stats[row.node_idx];
            double pct = (100.0 * static_cast<double>(es.total_allocated > 0 ? es.total_allocated : es.total_size)) / static_cast<double>(root_alloc);
            RECT sw{ c_x[0] + S(6), rr.top + S(6), c_x[0] + S(18), rr.bottom - S(6) };
            draw_round_r(hdc, sw, S(3), es.color, es.color, false);
            draw_text_r(hdc, font_ui_, es.ext, { c_x[0] + S(24), rr.top, c_x[0] + c_w[0] - S(4), rr.bottom }, fg_main, DT_LEFT | DT_VCENTER);

            // Share bar.
            int bw = std::max(S(24), c_w[1] - S(52));
            RECT trk{ c_x[1] + S(4), rr.top + S(8), c_x[1] + S(4) + bw, rr.bottom - S(8) };
            draw_round_r(hdc, trk, S(3), theme_.drive_track, theme_.border_subtle, false);
            int fw = std::max(2, static_cast<int>(std::round(std::min(1.0, pct * 0.01) * bw)));
            draw_round_r(hdc, { trk.left, trk.top, trk.left + fw, trk.bottom }, S(3), es.color, es.color, false);
            wchar_t pb[24];
            swprintf_s(pb, L"%.1f%%", std::min(100.0, pct));
            draw_text_r(hdc, font_ui_small_, pb, { trk.right + S(4), rr.top, c_x[1] + c_w[1] - S(4), rr.bottom }, fg_sub, DT_RIGHT | DT_VCENTER);

            draw_text_r(hdc, font_ui_small_, format_file_size(es.total_allocated), { c_x[2] + S(4), rr.top, c_x[2] + c_w[2] - S(4), rr.bottom }, fg_main, DT_RIGHT | DT_VCENTER);
            draw_text_r(hdc, font_ui_small_, format_file_size(es.total_size),      { c_x[3] + S(4), rr.top, c_x[3] + c_w[3] - S(4), rr.bottom }, fg_sub, DT_RIGHT | DT_VCENTER);
            draw_text_r(hdc, font_ui_small_, std::to_wstring(es.file_count),       { c_x[4] + S(4), rr.top, c_x[4] + c_w[4] - S(6), rr.bottom }, fg_sub, DT_RIGHT | DT_VCENTER);
            continue;
        }

        const auto& nd = disk_scan_->nodes[row.node_idx];
        bool is_dir = (nd.flags & DISK_FLAG_DIR) != 0;
        std::wstring nm = disk_scan_->node_name(row.node_idx);
        int age_d = disk_scan_->node_age_days(row.node_idx, now_ft);
        COLORREF fg_age = sel ? theme_.text_on_selected
                        : (age_d >= 180 ? (theme_.dark ? RGB(240, 176, 98) : RGB(176, 92, 18)) : fg_sub);

        if (disk_view_ == DiskSubView::Tree) {
            int indent = S(4) + std::min(row.visual_depth, 10) * S(14);
            if (row.has_children) {
                RECT cr{ c_x[0] + indent, rr.top, c_x[0] + indent + S(14), rr.bottom };
                draw_glyph_r(hdc, font_icon_sm_, row.expanded ? Icons::ChevronDown : Icons::ChevronRight, cr, fg_sub);
            }
            int ix = c_x[0] + indent + S(16);
            int ico = S(15);
            int iy = rr.top + ((rr.bottom - rr.top) - ico) / 2;
            if (is_dir) {
                icons_.draw_sys_icon(hdc, icons_.folder_icon_index(), ix, iy, ico, false);
            } else {
                COLORREF dot_c = (nd.ext_id != DISK_EXT_NONE && nd.ext_id < disk_scan_->ext_stats.size())
                    ? disk_scan_->ext_stats[nd.ext_id].color : theme_.accent;
                draw_round_r(hdc, { ix + S(2), iy + S(2), ix + ico - S(2), iy + ico - S(2) }, S(3), dot_c, dot_c, false);
            }
            draw_text_r(hdc, is_dir ? font_ui_ : font_ui_small_, nm,
                        { ix + ico + S(6), rr.top, c_x[0] + c_w[0] - S(4), rr.bottom }, fg_main, DT_LEFT | DT_VCENTER);

            // % of Parent bar.
            uint64_t denom = root_alloc;
            if (row.node_idx != 0 && nd.parent_idx < disk_scan_->nodes.size()) {
                const auto& pn = disk_scan_->nodes[nd.parent_idx];
                denom = std::max<uint64_t>(1, pn.allocated > 0 ? pn.allocated : pn.size);
            }
            uint64_t val = (nd.allocated > 0) ? nd.allocated : nd.size;
            double pct = (row.node_idx == 0) ? 100.0 : std::min(100.0, (100.0 * static_cast<double>(val)) / static_cast<double>(denom));

            int bar_w = std::max(S(24), c_w[1] - S(56));
            RECT trk{ c_x[1] + S(4), rr.top + S(8), c_x[1] + S(4) + bar_w, rr.bottom - S(8) };
            draw_round_r(hdc, trk, S(3), theme_.drive_track, theme_.border_subtle, false);
            int fw = std::max(2, static_cast<int>(std::round((pct * 0.01) * bar_w)));
            COLORREF bar_c = (pct >= 65.0) ? RGB(0xD4, 0x72, 0x52)
                           : (pct >= 30.0) ? RGB(0xCE, 0x9C, 0x42) : theme_.drive_fill;
            draw_round_r(hdc, { trk.left, trk.top, trk.left + fw, trk.bottom }, S(3), bar_c, bar_c, false);
            wchar_t pb[24];
            swprintf_s(pb, L"%.1f%%", pct);
            draw_text_r(hdc, font_ui_small_, pb, { trk.right + S(2), rr.top, c_x[1] + c_w[1] - S(4), rr.bottom }, fg_sub, DT_RIGHT | DT_VCENTER);

            draw_text_r(hdc, font_ui_small_, format_file_size(nd.allocated), { c_x[2] + S(4), rr.top, c_x[2] + c_w[2] - S(4), rr.bottom }, fg_main, DT_RIGHT | DT_VCENTER);
            if (ncols == 7) {
                draw_text_r(hdc, font_ui_small_, format_file_size(nd.size),      { c_x[3] + S(4), rr.top, c_x[3] + c_w[3] - S(4), rr.bottom }, fg_sub, DT_RIGHT | DT_VCENTER);
                draw_text_r(hdc, font_ui_small_, is_dir ? std::to_wstring(nd.file_count) : L"1",
                            { c_x[4] + S(4), rr.top, c_x[4] + c_w[4] - S(4), rr.bottom }, fg_sub, DT_RIGHT | DT_VCENTER);
                draw_text_r(hdc, font_ui_small_, format_file_time(nd.last_write), { c_x[5] + S(4), rr.top, c_x[5] + c_w[5] - S(4), rr.bottom }, fg_sub, DT_LEFT | DT_VCENTER);
                draw_text_r(hdc, font_ui_small_, format_age_short(age_d), { c_x[6] + S(4), rr.top, c_x[6] + c_w[6] - S(6), rr.bottom }, fg_age, DT_RIGHT | DT_VCENTER);
            } else {
                draw_text_r(hdc, font_ui_small_, is_dir ? std::to_wstring(nd.file_count) : L"1",
                            { c_x[3] + S(4), rr.top, c_x[3] + c_w[3] - S(4), rr.bottom }, fg_sub, DT_RIGHT | DT_VCENTER);
                draw_text_r(hdc, font_ui_small_, format_file_time(nd.last_write), { c_x[4] + S(4), rr.top, c_x[4] + c_w[4] - S(4), rr.bottom }, fg_sub, DT_LEFT | DT_VCENTER);
                draw_text_r(hdc, font_ui_small_, format_age_short(age_d), { c_x[5] + S(4), rr.top, c_x[5] + c_w[5] - S(6), rr.bottom }, fg_age, DT_RIGHT | DT_VCENTER);
            }
        } else {
            // Largest / Rarely Used flat file list.
            COLORREF dot_c = (nd.ext_id != DISK_EXT_NONE && nd.ext_id < disk_scan_->ext_stats.size())
                ? disk_scan_->ext_stats[nd.ext_id].color : theme_.accent;
            draw_round_r(hdc, { c_x[0] + S(6), rr.top + S(7), c_x[0] + S(16), rr.bottom - S(7) }, S(3), dot_c, dot_c, false);
            draw_text_r(hdc, font_ui_, nm, { c_x[0] + S(22), rr.top, c_x[0] + c_w[0] - S(4), rr.bottom }, fg_main, DT_LEFT | DT_VCENTER);

            std::wstring pdir = (nd.parent_idx < disk_scan_->nodes.size()) ? disk_scan_->node_full_path(nd.parent_idx) : disk_scan_->target_path;
            draw_text_r(hdc, font_ui_small_, pdir, { c_x[1] + S(4), rr.top, c_x[1] + c_w[1] - S(4), rr.bottom }, fg_sub, DT_LEFT | DT_VCENTER);
            draw_text_r(hdc, font_ui_small_, format_file_size(nd.allocated), { c_x[2] + S(4), rr.top, c_x[2] + c_w[2] - S(4), rr.bottom }, fg_main, DT_RIGHT | DT_VCENTER);
            draw_text_r(hdc, font_ui_small_, format_file_size(nd.size),      { c_x[3] + S(4), rr.top, c_x[3] + c_w[3] - S(4), rr.bottom }, fg_sub, DT_RIGHT | DT_VCENTER);
            draw_text_r(hdc, font_ui_small_, format_file_time(nd.last_write), { c_x[4] + S(4), rr.top, c_x[4] + c_w[4] - S(4), rr.bottom }, fg_sub, DT_LEFT | DT_VCENTER);
            draw_text_r(hdc, font_ui_small_, format_age_short(age_d), { c_x[5] + S(4), rr.top, c_x[5] + c_w[5] - S(6), rr.bottom }, fg_age, DT_RIGHT | DT_VCENTER);
        }
    }

    if (has_sb) {
        paint_scrollbar(hdc, { rc_disk_table_.right - S(12), rc_disk_table_.top, rc_disk_table_.right, rc_disk_table_.bottom },
                        content_h, view_h, disk_scroll_y_, false);
    }
    RestoreDC(hdc, saved_tbl);

    // 6. Responsive Right-side File Types Breakdown panel.
    if (rc_disk_extpane_.right > rc_disk_extpane_.left) {
        fill_solid_r(hdc, rc_disk_extpane_, theme_.detailpane_bg);
        fill_solid_r(hdc, { rc_disk_extpane_.left, rc_disk_extpane_.top, rc_disk_extpane_.left + 1, rc_disk_extpane_.bottom }, theme_.border_subtle);
        RECT eh{ rc_disk_extpane_.left + 1, rc_disk_extpane_.top, rc_disk_extpane_.right, rc_disk_table_hdr_.bottom };
        fill_solid_r(hdc, eh, theme_.header_bg);
        draw_text_r(hdc, font_ui_small_, L"File Types (click to filter)", { eh.left + S(8), eh.top, eh.right - S(8), eh.bottom }, theme_.text_secondary, DT_LEFT | DT_VCENTER);
        fill_solid_r(hdc, { eh.left, eh.bottom - 1, eh.right, eh.bottom }, theme_.border_subtle);

        int sv_ext = SaveDC(hdc);
        RECT er_body{ rc_disk_extpane_.left + 1, eh.bottom, rc_disk_extpane_.right, rc_disk_extpane_.bottom };
        IntersectClipRect(hdc, er_body.left, er_body.top, er_body.right, er_body.bottom);

        int eh_row = S(24);
        int ext_n = static_cast<int>(disk_scan_->ext_stats.size());
        int ev_h = std::max(1, static_cast<int>(er_body.bottom - er_body.top));
        int e_first = std::max(0, disk_ext_scroll_y_ / eh_row);
        int e_last  = std::min(ext_n, (disk_ext_scroll_y_ + ev_h) / eh_row + 2);
        for (int i = e_first; i < e_last; ++i) {
            const auto& es = disk_scan_->ext_stats[i];
            if (es.file_count == 0) continue;
            int y = er_body.top + i * eh_row - disk_ext_scroll_y_;
            RECT rr{ er_body.left + S(4), y + 1, er_body.right - S(6), y + eh_row - 1 };
            bool act = (disk_filter_ext_ == static_cast<uint16_t>(i));
            if (act) glass_.draw_pill(hdc, rr, cursor_pt_, glass_style_selected(), 0.96f, 0.0f);
            else if (i == disk_hover_ext_) glass_.draw_pill(hdc, rr, cursor_pt_, glass_style_hover(), 0.85f, 0.0f);

            COLORREF fg = act ? theme_.text_on_selected : theme_.text_primary;
            COLORREF fg2 = act ? theme_.text_on_selected : theme_.text_secondary;
            draw_round_r(hdc, { rr.left + S(5), rr.top + S(6), rr.left + S(15), rr.bottom - S(6) }, S(3), es.color, es.color, false);
            draw_text_r(hdc, font_ui_small_, es.ext, { rr.left + S(20), rr.top, rr.right - S(72), rr.bottom }, fg, DT_LEFT | DT_VCENTER);
            draw_text_r(hdc, font_ui_small_, format_file_size(es.total_allocated > 0 ? es.total_allocated : es.total_size),
                        { rr.right - S(72), rr.top, rr.right - S(6), rr.bottom }, fg2, DT_RIGHT | DT_VCENTER);
        }
        RestoreDC(hdc, sv_ext);
    }

    // 7. Draggable Horizontal Splitter + Squarified Cushion Treemap.
    if (disk_show_treemap_ && rc_disk_treemap_.bottom > rc_disk_treemap_.top) {
        fill_solid_r(hdc, rc_disk_hsplit_, theme_.header_bg);
        fill_solid_r(hdc, { rc_disk_hsplit_.left, rc_disk_hsplit_.top, rc_disk_hsplit_.right, rc_disk_hsplit_.top + 1 }, theme_.border_subtle);
        fill_solid_r(hdc, { rc_disk_hsplit_.left, rc_disk_hsplit_.bottom - 1, rc_disk_hsplit_.right, rc_disk_hsplit_.bottom }, theme_.border_subtle);

        fill_solid_r(hdc, rc_disk_treemap_bar_, theme_.navbar_bg);
        uint32_t info_node = (disk_hover_treemap_node_ != DISK_NODE_NONE) ? disk_hover_treemap_node_
                           : ((disk_selected_node_ != DISK_NODE_NONE) ? disk_selected_node_ : disk_treemap_root_);
        std::wstring bar_txt;
        if (info_node < disk_scan_->nodes.size()) {
            const auto& in = disk_scan_->nodes[info_node];
            uint64_t sz = (in.allocated > 0) ? in.allocated : in.size;
            double pct = (100.0 * static_cast<double>(sz)) / static_cast<double>(root_alloc);
            wchar_t pb[24];
            swprintf_s(pb, L"%.1f%%", std::min(100.0, pct));
            bar_txt = disk_scan_->node_full_path(info_node) + L"   |   " + format_file_size(sz) +
                      L" (" + pb + L")   |   Unused: " + format_age_short(disk_scan_->node_age_days(info_node, now_ft));
        }
        int bar_r = (rc_disk_reset_zoom_.right > rc_disk_reset_zoom_.left) ? rc_disk_reset_zoom_.left - S(8) : rc_disk_treemap_bar_.right - S(8);
        draw_text_r(hdc, font_ui_small_, bar_txt, { rc_disk_treemap_bar_.left + S(10), rc_disk_treemap_bar_.top, bar_r, rc_disk_treemap_bar_.bottom },
                    theme_.text_secondary, DT_LEFT | DT_VCENTER);

        if (rc_disk_reset_zoom_.right > rc_disk_reset_zoom_.left) {
            glass_.draw_pill(hdc, rc_disk_reset_zoom_, cursor_pt_, glass_style_tab(), 0.90f, 0.0f);
            draw_text_r(hdc, font_ui_small_, L"Reset Zoom", rc_disk_reset_zoom_, theme_.text_primary, DT_CENTER | DT_VCENTER);
        }

        ensure_treemap_rendered();
        if (treemap_.dc && treemap_.bmp) {
            int mw = rc_disk_treemap_.right - rc_disk_treemap_.left;
            int mh = rc_disk_treemap_.bottom - rc_disk_treemap_.top;
            BitBlt(hdc, rc_disk_treemap_.left, rc_disk_treemap_.top, mw, mh, treemap_.dc, 0, 0, SRCCOPY);

            // Crisp highlight outline over selected and hovered treemap blocks (zero re-shading).
            auto draw_block_frame = [&](uint32_t nid, COLORREF col, int width_px) {
                if (nid == DISK_NODE_NONE) return;
                for (const auto& blk : treemap_.blocks) {
                    if (blk.node_idx == nid) {
                        HPEN pen = CreatePen(PS_SOLID, width_px, col);
                        HGDIOBJ op = SelectObject(hdc, pen);
                        HGDIOBJ ob = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                        Rectangle(hdc, rc_disk_treemap_.left + blk.rc.left, rc_disk_treemap_.top + blk.rc.top,
                                  rc_disk_treemap_.left + blk.rc.right, rc_disk_treemap_.top + blk.rc.bottom);
                        SelectObject(hdc, op);
                        SelectObject(hdc, ob);
                        DeleteObject(pen);
                        break;
                    }
                }
            };
            draw_block_frame(disk_selected_node_, theme_.accent, 2);
            if (disk_hover_treemap_node_ != disk_selected_node_) {
                draw_block_frame(disk_hover_treemap_node_, theme_.dark ? RGB(232, 244, 255) : theme_.accent, 2);
            }
        }
    }
}

void ExplorerWindow::disk_on_mouse_move(POINT pt) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    int old_chip = disk_hover_chip_;
    int old_row  = disk_hover_row_;
    int old_ext  = disk_hover_ext_;
    uint32_t old_tm = disk_hover_treemap_node_;

    disk_hover_chip_ = -1;
    disk_hover_row_ = -1;
    disk_hover_ext_ = -1;
    disk_hover_treemap_node_ = DISK_NODE_NONE;

    for (int i = 0; i < static_cast<int>(disk_chips_.size()); ++i) {
        if (pt_in_r(disk_chips_[i].rc, pt)) { disk_hover_chip_ = i; break; }
    }
    if (disk_hover_chip_ < 0 && pt_in_r(rc_disk_table_, pt)) {
        int idx = (pt.y - rc_disk_table_.top + disk_scroll_y_) / S(26);
        if (idx >= 0 && idx < static_cast<int>(disk_rows_.size())) disk_hover_row_ = idx;
    } else if (disk_hover_chip_ < 0 && pt_in_r(rc_disk_extpane_, pt) && pt.y >= rc_disk_table_hdr_.bottom && disk_scan_) {
        int idx = (pt.y - rc_disk_table_hdr_.bottom + disk_ext_scroll_y_) / S(24);
        if (idx >= 0 && idx < static_cast<int>(disk_scan_->ext_stats.size())) disk_hover_ext_ = idx;
    } else if (disk_show_treemap_ && pt_in_r(rc_disk_treemap_, pt)) {
        disk_hover_treemap_node_ = treemap_.hit_test(pt.x - rc_disk_treemap_.left, pt.y - rc_disk_treemap_.top);
    }

    if (disk_hover_chip_ != old_chip || disk_hover_row_ != old_row ||
        disk_hover_ext_ != old_ext || disk_hover_treemap_node_ != old_tm ||
        disk_hover_chip_ >= 0 || disk_hover_row_ >= 0 || disk_hover_ext_ >= 0) {
        InvalidateRect(hwnd_, &rc_content_, FALSE);
    }
}

void ExplorerWindow::disk_on_lbutton_down(POINT pt, WPARAM /*wp*/) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };

    if (disk_engine_.is_scanning() && pt_in_r(rc_disk_cancel_scan_, pt)) {
        disk_engine_.cancel();
        disk_scan_pending_ = false;
        InvalidateRect(hwnd_, nullptr, FALSE);
        return;
    }

    // Toolbar & filter chips.
    for (const auto& c : disk_chips_) {
        if (!pt_in_r(c.rc, pt)) continue;
        if (c.id >= CHIP_DRIVE_BASE && c.id < CHIP_DRIVE_BASE + 32) {
            start_disk_scan(c.arg);
        } else if (c.id == CHIP_PICK_FOLDER) {
            std::wstring picked = pick_folder_dialog(hwnd_, disk_target_path_);
            if (!picked.empty()) start_disk_scan(picked);
        } else if (c.id == CHIP_RESCAN) {
            start_disk_scan(disk_target_path_.empty() ? L"C:\\" : disk_target_path_);
        } else if (c.id == CHIP_VIEW_TREE) {
            disk_view_ = DiskSubView::Tree; disk_scroll_y_ = 0; layout_disk_analyzer(); rebuild_disk_rows();
        } else if (c.id == CHIP_VIEW_LARGEST) {
            disk_view_ = DiskSubView::Largest; disk_scroll_y_ = 0; layout_disk_analyzer(); rebuild_disk_rows();
        } else if (c.id == CHIP_VIEW_STALE) {
            disk_view_ = DiskSubView::RarelyUsed; disk_scroll_y_ = 0; layout_disk_analyzer(); rebuild_disk_rows();
        } else if (c.id == CHIP_VIEW_TYPES) {
            disk_view_ = DiskSubView::FileTypes; disk_scroll_y_ = 0; layout_disk_analyzer(); rebuild_disk_rows();
        } else if (c.id == CHIP_TOGGLE_MAP) {
            disk_show_treemap_ = !disk_show_treemap_; layout_disk_analyzer(); invalidate_treemap();
        } else if (c.id == CHIP_AGE_30)  { disk_stale_days_ = 30;  disk_scroll_y_ = 0; layout_disk_analyzer(); rebuild_disk_rows(); }
        else if (c.id == CHIP_AGE_90)    { disk_stale_days_ = 90;  disk_scroll_y_ = 0; layout_disk_analyzer(); rebuild_disk_rows(); }
        else if (c.id == CHIP_AGE_180)   { disk_stale_days_ = 180; disk_scroll_y_ = 0; layout_disk_analyzer(); rebuild_disk_rows(); }
        else if (c.id == CHIP_AGE_365)   { disk_stale_days_ = 365; disk_scroll_y_ = 0; layout_disk_analyzer(); rebuild_disk_rows(); }
        else if (c.id == CHIP_SZ_1M)     { disk_stale_min_bytes_ = 1ULL * 1024 * 1024;   disk_scroll_y_ = 0; layout_disk_analyzer(); rebuild_disk_rows(); }
        else if (c.id == CHIP_SZ_10M)    { disk_stale_min_bytes_ = 10ULL * 1024 * 1024;  disk_scroll_y_ = 0; layout_disk_analyzer(); rebuild_disk_rows(); }
        else if (c.id == CHIP_SZ_100M)   { disk_stale_min_bytes_ = 100ULL * 1024 * 1024; disk_scroll_y_ = 0; layout_disk_analyzer(); rebuild_disk_rows(); }
        else if (c.id == CHIP_CLEAR_EXT) {
            disk_filter_ext_ = DISK_EXT_NONE;
            layout_disk_analyzer();
            rebuild_disk_rows();
            invalidate_treemap();
        }
        InvalidateRect(hwnd_, &rc_content_, FALSE);
        return;
    }

    if (disk_show_treemap_ && pt_in_r(rc_disk_hsplit_, pt)) {
        dragging_disk_split_ = true;
        SetCapture(hwnd_);
        return;
    }

    if (pt_in_r(rc_disk_reset_zoom_, pt)) {
        disk_treemap_root_ = 0;
        layout_disk_analyzer();
        invalidate_treemap();
        InvalidateRect(hwnd_, &rc_content_, FALSE);
        return;
    }

    // Main table click.
    if (pt_in_r(rc_disk_table_, pt) && disk_scan_) {
        int idx = (pt.y - rc_disk_table_.top + disk_scroll_y_) / S(26);
        if (idx >= 0 && idx < static_cast<int>(disk_rows_.size())) {
            const auto& row = disk_rows_[idx];
            if (disk_view_ == DiskSubView::FileTypes) {
                uint16_t eid = static_cast<uint16_t>(row.node_idx);
                disk_filter_ext_ = (disk_filter_ext_ == eid) ? DISK_EXT_NONE : eid;
                layout_disk_analyzer();
                invalidate_treemap();
                InvalidateRect(hwnd_, &rc_content_, FALSE);
                return;
            }
            disk_selected_node_ = row.node_idx;
            if (disk_view_ == DiskSubView::Tree && row.has_children) {
                int chev_l = rc_disk_table_.left + S(8) + S(4) + std::min(row.visual_depth, 10) * S(14);
                if (pt.x >= chev_l - S(4) && pt.x <= chev_l + S(18)) {
                    if (disk_expanded_.count(row.node_idx)) disk_expanded_.erase(row.node_idx);
                    else disk_expanded_.insert(row.node_idx);
                    rebuild_disk_rows();
                }
            }
            InvalidateRect(hwnd_, &rc_content_, FALSE);
        }
        return;
    }

    // Right File Types panel click -> toggle extension filter + treemap highlight.
    if (pt_in_r(rc_disk_extpane_, pt) && pt.y >= rc_disk_table_hdr_.bottom && disk_scan_) {
        int idx = (pt.y - rc_disk_table_hdr_.bottom + disk_ext_scroll_y_) / S(24);
        if (idx >= 0 && idx < static_cast<int>(disk_scan_->ext_stats.size())) {
            uint16_t eid = static_cast<uint16_t>(idx);
            disk_filter_ext_ = (disk_filter_ext_ == eid) ? DISK_EXT_NONE : eid;
            layout_disk_analyzer();
            rebuild_disk_rows();
            invalidate_treemap();
            InvalidateRect(hwnd_, &rc_content_, FALSE);
        }
        return;
    }

    // Treemap click -> select & reveal node in Tree view.
    if (disk_show_treemap_ && pt_in_r(rc_disk_treemap_, pt)) {
        uint32_t nid = treemap_.hit_test(pt.x - rc_disk_treemap_.left, pt.y - rc_disk_treemap_.top);
        if (nid != DISK_NODE_NONE) reveal_disk_node(nid);
    }
}

void ExplorerWindow::disk_on_lbutton_dblclk(POINT pt) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    if (!disk_scan_) return;

    if (pt_in_r(rc_disk_table_, pt)) {
        int idx = (pt.y - rc_disk_table_.top + disk_scroll_y_) / S(26);
        if (idx >= 0 && idx < static_cast<int>(disk_rows_.size())) {
            const auto& row = disk_rows_[idx];
            if (disk_view_ == DiskSubView::FileTypes) {
                disk_filter_ext_ = static_cast<uint16_t>(row.node_idx);
                disk_view_ = DiskSubView::Largest;
                disk_scroll_y_ = 0;
                layout_disk_analyzer();
                rebuild_disk_rows();
                invalidate_treemap();
                InvalidateRect(hwnd_, &rc_content_, FALSE);
                return;
            }
            const auto& nd = disk_scan_->nodes[row.node_idx];
            if (nd.flags & DISK_FLAG_DIR) {
                if (disk_view_ == DiskSubView::Tree) {
                    if (disk_expanded_.count(row.node_idx)) disk_expanded_.erase(row.node_idx);
                    else disk_expanded_.insert(row.node_idx);
                    disk_treemap_root_ = row.node_idx;
                    rebuild_disk_rows();
                    layout_disk_analyzer();
                    invalidate_treemap();
                    InvalidateRect(hwnd_, &rc_content_, FALSE);
                } else {
                    open_new_tab(disk_scan_->node_full_path(row.node_idx), true);
                }
            } else {
                // Double-clicking a file opens its parent folder in a new tab right away.
                std::wstring parent = (nd.parent_idx < disk_scan_->nodes.size())
                    ? disk_scan_->node_full_path(nd.parent_idx) : disk_scan_->target_path;
                open_new_tab(parent, true);
            }
        }
        return;
    }

    if (disk_show_treemap_ && pt_in_r(rc_disk_treemap_, pt)) {
        uint32_t nid = treemap_.hit_test(pt.x - rc_disk_treemap_.left, pt.y - rc_disk_treemap_.top);
        if (nid != DISK_NODE_NONE && nid < disk_scan_->nodes.size()) {
            const auto& nd = disk_scan_->nodes[nid];
            if ((nd.flags & DISK_FLAG_DIR) && nd.first_child != DISK_NODE_NONE) {
                disk_treemap_root_ = nid;
            } else if (nd.parent_idx < disk_scan_->nodes.size() && nd.parent_idx != disk_treemap_root_) {
                disk_treemap_root_ = nd.parent_idx;
            }
            layout_disk_analyzer();
            invalidate_treemap();
            InvalidateRect(hwnd_, &rc_content_, FALSE);
        }
    }
}

void ExplorerWindow::disk_on_rbutton_up(POINT pt) {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    if (!disk_scan_) return;

    uint32_t target = DISK_NODE_NONE;
    if (pt_in_r(rc_disk_table_, pt) && disk_view_ != DiskSubView::FileTypes) {
        int idx = (pt.y - rc_disk_table_.top + disk_scroll_y_) / S(26);
        if (idx >= 0 && idx < static_cast<int>(disk_rows_.size())) {
            target = disk_rows_[idx].node_idx;
            disk_selected_node_ = target;
            InvalidateRect(hwnd_, &rc_content_, FALSE);
        }
    } else if (disk_show_treemap_ && pt_in_r(rc_disk_treemap_, pt)) {
        target = treemap_.hit_test(pt.x - rc_disk_treemap_.left, pt.y - rc_disk_treemap_.top);
        if (target != DISK_NODE_NONE) {
            disk_selected_node_ = target;
            InvalidateRect(hwnd_, &rc_content_, FALSE);
        }
    }
    if (target != DISK_NODE_NONE && target < disk_scan_->nodes.size()) {
        disk_show_context_menu(target, pt);
    }
}

void ExplorerWindow::disk_show_context_menu(uint32_t node_idx, POINT client_pt) {
    if (!disk_scan_ || node_idx >= disk_scan_->nodes.size()) return;
    const auto& nd = disk_scan_->nodes[node_idx];
    bool is_dir = (nd.flags & DISK_FLAG_DIR) != 0;
    std::wstring full = disk_scan_->node_full_path(node_idx);
    std::wstring folder = is_dir ? full : ((nd.parent_idx < disk_scan_->nodes.size()) ? disk_scan_->node_full_path(nd.parent_idx) : disk_scan_->target_path);

    POINT sp = client_pt;
    ClientToScreen(hwnd_, &sp);

    std::vector<LiquidMenuItem> items;
    items.push_back({ 1, is_dir ? L"Open folder in new tab" : L"Open containing folder", L"", Icons::Folder, false, true, false });
    if (!is_dir) {
        items.push_back({ 2, L"Open file", L"", Icons::Document, false, true, false });
    }
    if (is_dir && nd.first_child != DISK_NODE_NONE) {
        items.push_back({ 3, L"Zoom Treemap into folder", L"", Icons::Storage, false, true, false });
    }
    items.push_back({ 4, L"Copy full path", L"", Icons::Link, false, true, false });
    if (node_idx != 0) {
        items.push_back({ 0, L"", L"", 0, false, false, true });
        items.push_back({ 5, L"Delete to Recycle Bin", L"Del", Icons::Delete, false, true, false });
        items.push_back({ 6, L"Delete permanently", L"Shift+Del", Icons::Delete, false, true, false });
    }
    items.push_back({ 0, L"", L"", 0, false, false, true });
    items.push_back({ 7, L"Properties", L"", Icons::InfoPane, false, true, false });

    UINT cmd = show_liquid_popup_menu(hwnd_, sp, items, theme_, dpi_, reduced_motion_);
    if (cmd == 1) open_new_tab(folder, true);
    else if (cmd == 2) shell_open_item(hwnd_, full);
    else if (cmd == 3) {
        disk_treemap_root_ = node_idx;
        layout_disk_analyzer();
        invalidate_treemap();
        InvalidateRect(hwnd_, &rc_content_, FALSE);
    } else if (cmd == 4) {
        clipboard_copy_text(hwnd_, L"\"" + full + L"\"");
    } else if (cmd == 5) {
        disk_delete_node(node_idx, false);
    } else if (cmd == 6) {
        disk_delete_node(node_idx, true);
    } else if (cmd == 7) {
        shell_show_properties(hwnd_, { full });
    }
}

void ExplorerWindow::disk_delete_node(uint32_t node_idx, bool permanent) {
    if (!disk_scan_ || node_idx == 0 || node_idx >= disk_scan_->nodes.size()) return;
    std::wstring full = disk_scan_->node_full_path(node_idx);
    if (permanent) {
        std::wstring msg = L"Permanently delete \"" + full + L"\"? This cannot be undone.";
        if (MessageBoxW(hwnd_, msg.c_str(), L"Delete Permanently", MB_YESNO | MB_ICONWARNING) != IDYES) return;
    }
    if (shell_file_delete(hwnd_, { full }, permanent)) {
        disk_scan_->mark_deleted(node_idx);
        if (disk_selected_node_ == node_idx) disk_selected_node_ = DISK_NODE_NONE;
        if (disk_treemap_root_ == node_idx) disk_treemap_root_ = 0;
        rebuild_disk_rows();
        layout_disk_analyzer();
        invalidate_treemap();
        InvalidateRect(hwnd_, nullptr, FALSE);
    }
}

void ExplorerWindow::disk_on_mouse_wheel(int delta, POINT pt) {
    if (delta == 0) return;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    int step = static_cast<int>(std::lround(-(static_cast<float>(delta) / static_cast<float>(WHEEL_DELTA)) * S(78)));
    if (step == 0) step = (delta > 0) ? -1 : 1;

    if (pt_in_r(rc_disk_extpane_, pt) && disk_scan_) {
        int eh = S(24);
        int view_h = std::max(1, static_cast<int>(rc_disk_extpane_.bottom - rc_disk_table_hdr_.bottom));
        int max_y = std::max(0, static_cast<int>(disk_scan_->ext_stats.size()) * eh - view_h + S(8));
        disk_ext_scroll_y_ = std::clamp(disk_ext_scroll_y_ + step, 0, max_y);
        InvalidateRect(hwnd_, &rc_disk_extpane_, FALSE);
        return;
    }
    int rh = S(26);
    int view_h = std::max(1, static_cast<int>(rc_disk_table_.bottom - rc_disk_table_.top));
    int max_y = std::max(0, static_cast<int>(disk_rows_.size()) * rh - view_h + S(8));
    disk_scroll_y_ = std::clamp(disk_scroll_y_ + step, 0, max_y);
    InvalidateRect(hwnd_, &rc_content_, FALSE);
}

bool ExplorerWindow::disk_on_key_down(WPARAM vk) {
    if (!disk_scan_ || disk_rows_.empty()) return false;
    bool shift = (GetKeyState(VK_SHIFT) < 0);
    int row_h = dpi_scale(26, dpi_);
    int view_h = std::max(1, static_cast<int>(rc_disk_table_.bottom - rc_disk_table_.top));

    if (vk == VK_DELETE && disk_selected_node_ != DISK_NODE_NONE && disk_selected_node_ != 0 && disk_view_ != DiskSubView::FileTypes) {
        disk_delete_node(disk_selected_node_, shift);
        return true;
    }

    int cur = -1;
    for (int i = 0; i < static_cast<int>(disk_rows_.size()); ++i) {
        if (disk_rows_[i].node_idx == disk_selected_node_) { cur = i; break; }
    }
    if (vk == VK_DOWN || vk == VK_UP || vk == VK_NEXT || vk == VK_PRIOR) {
        int step = (vk == VK_DOWN) ? 1 : (vk == VK_UP) ? -1 : (vk == VK_NEXT) ? 12 : -12;
        int next = std::clamp((cur < 0 ? 0 : cur) + step, 0, static_cast<int>(disk_rows_.size()) - 1);
        disk_selected_node_ = disk_rows_[next].node_idx;
        int y = next * row_h;
        if (y < disk_scroll_y_) disk_scroll_y_ = y;
        else if (y + row_h > disk_scroll_y_ + view_h) disk_scroll_y_ = y + row_h - view_h;
        InvalidateRect(hwnd_, &rc_content_, FALSE);
        return true;
    }
    if (disk_view_ == DiskSubView::Tree && cur >= 0 && cur < static_cast<int>(disk_rows_.size())) {
        const auto& r = disk_rows_[cur];
        if (vk == VK_RIGHT && r.has_children && !r.expanded) {
            disk_expanded_.insert(r.node_idx);
            rebuild_disk_rows();
            InvalidateRect(hwnd_, &rc_content_, FALSE);
            return true;
        }
        if (vk == VK_LEFT && r.expanded) {
            disk_expanded_.erase(r.node_idx);
            rebuild_disk_rows();
            InvalidateRect(hwnd_, &rc_content_, FALSE);
            return true;
        }
        if (vk == VK_RETURN) {
            const auto& nd = disk_scan_->nodes[r.node_idx];
            if (nd.flags & DISK_FLAG_DIR) open_new_tab(disk_scan_->node_full_path(r.node_idx), true);
            else shell_open_item(hwnd_, disk_scan_->node_full_path(r.node_idx));
            return true;
        }
    }
    return false;
}
