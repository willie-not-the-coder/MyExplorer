#include "disk_analyzer.hpp"
#include "explorer_window.hpp"
#include "liquid_math.hpp"
#include "media_viewer.hpp"
#include "mft_index.hpp"
#include "nt_enum.hpp"
#include "shell_bridge.hpp"

#include <commctrl.h>
#include <ole2.h>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

namespace {

struct ShellArgResult {
    std::wstring path;
    bool forward_to_explorer = false;
};

ShellArgResult classify_shell_arg(std::wstring raw) {
    while (!raw.empty() && (raw.back() == L'"' || raw.back() == L' ')) raw.pop_back();
    while (!raw.empty() && (raw.front() == L'"' || raw.front() == L' ')) raw.erase(raw.begin());
    if (raw.empty()) return { L"", false };

    // Map "This PC" and Windows 11 "Home" CLSIDs straight to MyExplorer's This PC view.
    if (_wcsicmp(raw.c_str(), L"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}") == 0 ||
        _wcsicmp(raw.c_str(), L"::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}") == 0 ||
        _wcsicmp(raw.c_str(), L"shell:MyComputerFolder") == 0) {
        return { L"", false };
    }

    // Map Recycle Bin and Disk Analyzer URIs straight to MyExplorer native views.
    if (_wcsicmp(raw.c_str(), L"::{645FF040-5081-101B-9F08-00AA002F954E}") == 0 ||
        _wcsicmp(raw.c_str(), RECYCLE_BIN_PATH) == 0) {
        return { RECYCLE_BIN_PATH, false };
    }
    if (_wcsicmp(raw.c_str(), DISK_ANALYZER_PATH) == 0) {
        return { DISK_ANALYZER_PATH, false };
    }

    // Forward other virtual Shell namespaces (Control Panel, Network, Printers)
    // directly to explorer.exe so Windows system screens never break when MyExplorer is default.
    if (raw.rfind(L"::", 0) == 0 || _wcsnicmp(raw.c_str(), L"shell:", 6) == 0) {
        return { std::move(raw), true };
    }

    // Recover drive roots after Windows "%1" trailing-backslash quote escape (e.g., "C:\"" -> "C:").
    if (raw.size() == 2 && raw[1] == L':') raw.push_back(L'\\');
    return { std::move(raw), false };
}

void forward_virtual_to_explorer(const std::wstring& target) {
    wchar_t win_dir[MAX_PATH]{};
    GetWindowsDirectoryW(win_dir, MAX_PATH);
    std::wstring exe = std::wstring(win_dir) + L"\\explorer.exe";
    std::wstring cmd = L"\"" + exe + L"\" \"" + target + L"\"";
    STARTUPINFOW si{};
    si.cb = sizeof(si);
    PROCESS_INFORMATION pi{};
    if (CreateProcessW(exe.c_str(), cmd.data(), nullptr, nullptr, FALSE, 0, nullptr, nullptr, &si, &pi)) {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
}

int run_benchmark(const std::wstring& target_path) {
    HANDLE h_out = GetStdHandle(STD_OUTPUT_HANDLE);
    DWORD file_type = h_out ? GetFileType(h_out) : FILE_TYPE_UNKNOWN;
    if (file_type == FILE_TYPE_UNKNOWN && AttachConsole(ATTACH_PARENT_PROCESS)) {
        FILE* f = nullptr;
        freopen_s(&f, "CONOUT$", "w", stdout);
    }
    setvbuf(stdout, nullptr, _IONBF, 0);

    std::wstring dir = target_path.empty() ? L"C:\\Windows\\System32" : expand_user_path(target_path);
    ShellIconCache cache;
    cache.init(nullptr);

    // Self-check core natural comparator and path helpers before benchmarking.
    auto assert_eq = [](bool cond, const char* msg) {
        if (!cond) {
            printf("SELF-TEST FAIL: %s\n", msg);
            return false;
        }
        return true;
    };
    bool ok = true;
    ok &= assert_eq(fast_natural_compare(L"file2.txt", L"file10.txt") < 0, "natural sort 2 < 10");
    ok &= assert_eq(fast_natural_compare(L"IMG_001.png", L"img_1.png") > 0, "leading zero tiebreak");
    ok &= assert_eq(fast_natural_compare(L"Alpha", L"alpha") == 0, "case insensitive compare");
    ok &= assert_eq(fast_contains_icase(L"MyExplorer.exe", L"explorer"), "icase substring");
    ok &= assert_eq(normalize_dir_path(L"c:/Windows/System32/") == L"C:\\Windows\\System32", "normalize path");
    ok &= assert_eq(parent_dir_path(L"C:\\Windows\\System32") == L"C:\\Windows", "parent subdir");
    ok &= assert_eq(parent_dir_path(L"C:\\") == L"", "parent drive root -> This PC");

    // Self-check analytical Liquid Glass math kernels (Pade [3/3], Horner trig, Newton-Raphson rsqrt, exact ODE).
    ok &= assert_eq(std::fabs(LiquidMath::fast_inv_sqrt(4.0f) - 0.5f) < 0.002f, "fast_inv_sqrt(4)");
    ok &= assert_eq(std::fabs(LiquidMath::fast_exp_neg(1.5f) - std::exp(-1.5f)) < 1e-4f, "fast_exp_neg Pade [3/3]");
    float sn = 0.0f, cs = 0.0f;
    LiquidMath::fast_sin_cos(1.1f, sn, cs);
    ok &= assert_eq(std::fabs(sn - std::sin(1.1f)) < 1e-4f && std::fabs(cs - std::cos(1.1f)) < 1e-4f, "fast_sin_cos Horner");
    LiquidMath::LiquidSpring sp{ 0.0f, 0.0f, 0.0f, 26.0f, 0.80f, false };
    sp.snap(0.0f);
    sp.set_target(100.0f, false);
    for (int k = 0; k < 60; ++k) sp.step(0.008f, false);
    ok &= assert_eq(sp.is_settled() && std::fabs(sp.value - 100.0f) < 0.15f, "LiquidSpring under-damped ODE equilibrium");

    auto a_drive = classify_shell_arg(L"C:\"");
    auto a_thispc = classify_shell_arg(L"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}");
    auto a_recycle = classify_shell_arg(L"::{645FF040-5081-101B-9F08-00AA002F954E}");
    auto a_ctrl = classify_shell_arg(L"::{26EE0668-A00A-44D7-9371-BEB064C98683}");
    ok &= assert_eq(!a_drive.forward_to_explorer && a_drive.path == L"C:\\", "drive quote escape recovery");
    ok &= assert_eq(!a_thispc.forward_to_explorer && a_thispc.path.empty(), "This PC CLSID -> MyExplorer");
    ok &= assert_eq(!a_recycle.forward_to_explorer && a_recycle.path == RECYCLE_BIN_PATH, "Recycle Bin CLSID -> native view");
    ok &= assert_eq(a_ctrl.forward_to_explorer, "Control Panel CLSID -> explorer.exe handoff");

    // Self-check Windows 10/11 $Recycle.Bin $I v2 binary header parser.
    {
        std::wstring sample = L"C:\\Users\\Test\\notes.txt";
        uint32_t chars = static_cast<uint32_t>(sample.size() + 1);
        std::vector<uint8_t> raw(28 + chars * 2, 0);
        int64_t ver = 2, fsz = 4096, dtm = 133800000000000000LL;
        std::memcpy(raw.data(), &ver, 8);
        std::memcpy(raw.data() + 8, &fsz, 8);
        std::memcpy(raw.data() + 16, &dtm, 8);
        std::memcpy(raw.data() + 24, &chars, 4);
        std::memcpy(raw.data() + 28, sample.c_str(), chars * 2);
        uint64_t ps = 0; int64_t pt = 0; std::wstring pp;
        ok &= assert_eq(parse_recycle_i_metadata(raw.data(), raw.size(), ps, pt, pp) &&
                        ps == 4096 && pt == dtm && pp == sample, "Recycle Bin $I v2 binary parser");
    }

    // Self-check DateModified descending sort (newest date/hour/minute first).
    {
        DirectorySnapshot ds;
        auto push_f = [&](const wchar_t* nm, int64_t wt) {
            uint32_t off = static_cast<uint32_t>(ds.arena.size());
            size_t len = wcslen(nm);
            ds.arena.insert(ds.arena.end(), nm, nm + len);
            ds.arena.push_back(L'\0');
            FileEntry e{};
            e.name_offset = off;
            e.name_len = static_cast<uint16_t>(len);
            e.ext_offset = static_cast<uint16_t>(len);
            e.attributes = FILE_ATTRIBUTE_NORMAL;
            e.last_write = wt;
            e.dir_offset = DIR_OFFSET_LOCAL;
            ds.entries.push_back(e);
        };
        push_f(L"old.txt", 133800000100000000LL);
        push_f(L"newest.txt", 133800009900000000LL);
        push_f(L"mid.txt", 133800005000000000LL);
        sort_and_filter_snapshot(ds, SortColumn::DateModified, false, L"", nullptr);
        ok &= assert_eq(ds.view_indices.size() == 3 &&
                        ds.name_of(ds.entries[ds.view_indices[0]]) == L"newest.txt" &&
                        ds.name_of(ds.entries[ds.view_indices[1]]) == L"mid.txt" &&
                        ds.name_of(ds.entries[ds.view_indices[2]]) == L"old.txt",
                        "DateModified descending newest-first sort");
    }

    // Self-check OLE drag-and-drop cycle guard + real COM IDataObject (CF_HDROP + Shell IDList Array).
    ok &= assert_eq(!is_valid_drop_destination({ L"C:\\Work\\Proj" }, L"C:\\Work\\Proj", true), "reject self-drop");
    ok &= assert_eq(!is_valid_drop_destination({ L"C:\\Work\\Proj" }, L"C:\\Work\\Proj\\Sub", false), "reject descendant drop");
    ok &= assert_eq(!is_valid_drop_destination({ L"C:\\Work\\a.txt" }, L"C:\\Work", true), "reject same-folder move");
    ok &= assert_eq(is_valid_drop_destination({ L"C:\\Work\\a.txt" }, L"C:\\Work", false), "allow same-folder Ctrl-copy");

    {
        wchar_t self_exe[MAX_PATH]{};
        GetModuleFileNameW(nullptr, self_exe, MAX_PATH);
        IDataObject* pdo = shell_create_file_data_object(nullptr, { self_exe });
        ok &= assert_eq(pdo != nullptr, "shell_create_file_data_object returns IDataObject");
        if (pdo) {
            FORMATETC fmt_hdrop{ CF_HDROP, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL };
            STGMEDIUM stg{};
            bool got_hdrop = SUCCEEDED(pdo->GetData(&fmt_hdrop, &stg)) && stg.hGlobal != nullptr;
            bool path_match = false;
            if (got_hdrop) {
                auto hd = static_cast<HDROP>(GlobalLock(stg.hGlobal));
                if (hd && DragQueryFileW(hd, 0xFFFFFFFF, nullptr, 0) == 1) {
                    wchar_t out_p[MAX_PATH]{};
                    DragQueryFileW(hd, 0, out_p, MAX_PATH);
                    path_match = (_wcsicmp(out_p, self_exe) == 0);
                }
                if (hd) GlobalUnlock(stg.hGlobal);
                ReleaseStgMedium(&stg);
            }
            UINT cf_ida = RegisterClipboardFormatW(CFSTR_SHELLIDLIST);
            FORMATETC fmt_ida{ static_cast<CLIPFORMAT>(cf_ida), nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL };
            auto extracted = shell_extract_drop_files(pdo);
            ok &= assert_eq(got_hdrop && path_match, "IDataObject exposes exact CF_HDROP path");
            ok &= assert_eq(SUCCEEDED(pdo->QueryGetData(&fmt_ida)), "IDataObject exposes Shell IDList Array");
            ok &= assert_eq(extracted.size() == 1 && _wcsicmp(extracted[0].c_str(), self_exe) == 0,
                            "shell_extract_drop_files parses DROPFILES struct");
            pdo->Release();
        }
    }

    // Disk Analyzer self-tests: NTFS data-run signed decoding, treemap bounds, and live O(depth) deletion.
    {
        const uint8_t runs_raw[] = { 0x31, 0x04, 0x00, 0x01, 0x00, 0x21, 0x02, 0xF0, 0xFF, 0x00 };
        std::vector<NtfsDataRun> decoded;
        bool dr_ok = decode_ntfs_data_runs(runs_raw, sizeof(runs_raw), decoded);
        ok &= assert_eq(dr_ok && decoded.size() == 2 &&
                        decoded[0].lcn == 256 && decoded[0].cluster_count == 4 &&
                        decoded[1].lcn == 240 && decoded[1].cluster_count == 2,
                        "decode_ntfs_data_runs decodes positive & negative LCN deltas");

        DiskScanResult syn;
        syn.target_path = L"C:\\";
        const char* names[] = { "C:\\", "big.iso", "old.zip" };
        for (int i = 0; i < 3; ++i) {
            uint32_t off = static_cast<uint32_t>(syn.name_arena.size());
            size_t len = std::strlen(names[i]);
            syn.name_arena.insert(syn.name_arena.end(), names[i], names[i] + len + 1);
            DiskNode nd{};
            nd.name_off = off;
            nd.name_len = static_cast<uint16_t>(len);
            if (i == 0) { nd.flags = DISK_FLAG_DIR; nd.first_child = 1; nd.size = 3000; nd.allocated = 3000; nd.file_count = 2; }
            else if (i == 1) { nd.parent_idx = 0; nd.next_sibling = 2; nd.size = 2000; nd.allocated = 2000; nd.file_count = 1; }
            else { nd.parent_idx = 0; nd.size = 1000; nd.allocated = 1000; nd.file_count = 1; }
            syn.nodes.push_back(nd);
        }
        TreemapSurface tm;
        render_squarified_cushion_treemap(syn, 0, 400, 200, true, DISK_EXT_NONE, tm);
        bool tm_bounds = (tm.blocks.size() == 2);
        for (const auto& b : tm.blocks) {
            tm_bounds &= (b.rc.left >= 0 && b.rc.top >= 0 && b.rc.right <= 400 && b.rc.bottom <= 200);
        }
        ok &= assert_eq(tm_bounds && tm.hit_test(10, 10) != DISK_NODE_NONE,
                        "squarified cushion treemap lays out in-bounds hit-testable blocks");

        syn.mark_deleted(1);
        ok &= assert_eq(syn.nodes[0].allocated == 1000 && syn.nodes[0].file_count == 1,
                        "DiskScanResult::mark_deleted propagates O(depth) subtraction");
        ok &= assert_eq(format_age_short(0) == L"Today" && format_age_short(45) == L"45d ago",
                        "format_age_short renders compact age labels");
    }

    // Thumbnail mip-bucket quantization, cursor-anchored zoom invariance, and media classifier self-tests.
    {
        ok &= assert_eq(ShellIconCache::thumb_mip_bucket(48) == 64 &&
                        ShellIconCache::thumb_mip_bucket(96) == 96 &&
                        ShellIconCache::thumb_mip_bucket(120) == 144 &&
                        ShellIconCache::thumb_mip_bucket(180) == 224 &&
                        ShellIconCache::thumb_mip_bucket(300) == 320,
                        "ShellIconCache::thumb_mip_bucket quantizes continuous zoom");

        ZoomPanState z0{ 1.25f, -40.0f, 25.0f };
        const float cx = 640.0f, cy = 400.0f, mx = 810.0f, my = 290.0f;
        ZoomPanState z1 = zoom_at_anchor(z0, 3.0f, mx, my, cx, cy);
        float u0 = (mx - (cx + z0.pan_x)) / z0.zoom;
        float v0 = (my - (cy + z0.pan_y)) / z0.zoom;
        float u1 = (mx - (cx + z1.pan_x)) / z1.zoom;
        float v1 = (my - (cy + z1.pan_y)) / z1.zoom;
        ok &= assert_eq(std::fabs(u0 - u1) < 1e-4f && std::fabs(v0 - v1) < 1e-4f,
                        "zoom_at_anchor preserves image coordinate under cursor");

        ok &= assert_eq(classify_media_file(L"C:\\Shots\\a.png") == MediaKind::Image &&
                        classify_media_file(L"C:\\Shots\\B.WEBP") == MediaKind::Image &&
                        classify_media_file(L"C:\\Clips\\vid.mp4") == MediaKind::Video &&
                        classify_media_file(L"C:\\Clips\\clip.MKV") == MediaKind::Video &&
                        classify_media_file(L"C:\\Audio\\song.mp3") == MediaKind::Audio &&
                        classify_media_file(L"C:\\Bin\\app.exe") == MediaKind::None &&
                        classify_media_file(L"C:\\Arc\\pack.zip") == MediaKind::None,
                        "classify_media_file routes images, video, audio, and non-media");

        LiquidMath::LiquidGlassRenderer flat_glass;
        flat_glass.set_enabled(false);
        ok &= assert_eq(!flat_glass.is_enabled(), "LiquidGlassRenderer::set_enabled(false) disables glass DIB");

        wchar_t tbuf[32]{};
        wchar_t sbuf[48]{};
        auto tsv = format_file_time_buf(133800000000000000LL, tbuf);
        auto ssv = format_file_size_buf(1536ULL, sbuf);
        UINT aim = LiquidMath::query_display_anim_interval_ms();
        ok &= assert_eq(tsv.size() == 16 && tsv[4] == L'-' && tsv[13] == L':', "format_file_time_buf zero-alloc ISO minute");
        ok &= assert_eq(ssv == L"1.5 KB", "format_file_size_buf zero-alloc formatting");
        ok &= assert_eq(aim >= 8 && aim <= 16, "query_display_anim_interval_ms within [8,16]");

        // Media viewer presentation mode (clean fullscreen + manual hide/show HUD) self-test.
        MediaViewerOverlay mv;
        mv.set_bounds({ 0, 0, 1920, 1080 });
        bool mv_open = mv.open({ L"C:\\nonexistent_presentation_test.png" }, 0, true);
        bool fs_hides = false, tab_toggles = false, esc_restores = false, exit_fs_shows = false;
        if (mv_open) {
            mv.set_fullscreen_state(true);
            fs_hides = mv.is_fullscreen() && mv.is_hud_hidden();
            mv.on_key_down(VK_TAB); // reveal HUD in fullscreen
            bool shown_in_fs = !mv.is_hud_hidden();
            mv.on_key_down('U');    // lock-hide HUD again
            tab_toggles = shown_in_fs && mv.is_hud_hidden();
            mv.set_fullscreen_state(false);
            exit_fs_shows = !mv.is_fullscreen() && !mv.is_hud_hidden();
            mv.toggle_hud_hidden(); // hide in windowed mode
            bool hidden_win = mv.is_hud_hidden();
            mv.on_key_down(VK_ESCAPE); // Esc restores hidden HUD before closing
            esc_restores = hidden_win && mv.is_open() && !mv.is_hud_hidden();
            mv.close();
        }
        ok &= assert_eq(fs_hides && tab_toggles && exit_fs_shows && esc_restores,
                        "MediaViewerOverlay fullscreen hides HUD, U/Tab toggles, Esc restores");
    }

    if (!ok) {
        cache.shutdown();
        return 2;
    }
    printf("Self-tests: PASS (37/37 assertions)\n");

    // Micro-benchmark Liquid Glass SDF + Schlick Fresnel + Blinn-Phong renderer (280x36 pill).
    {
        HDC scr = GetDC(nullptr);
        HDC dst_dc = CreateCompatibleDC(scr);
        HBITMAP dst_bmp = CreateCompatibleBitmap(scr, 320, 64);
        HGDIOBJ old_b = SelectObject(dst_dc, dst_bmp);
        LiquidMath::LiquidGlassRenderer glass;
        LiquidMath::LiquidGlassStyle st{ RGB(43, 84, 126), RGB(158, 226, 255), RGB(76, 152, 224), 0.88f, 0.36f, 10.5f, 2.0f, true };
        RECT pr{ 10, 10, 290, 46 };
        POINT lpt{ 150, 20 };
        glass.draw_pill(dst_dc, pr, lpt, st, 1.0f, 0.3f); // Warm up DIB
        constexpr int ITERS = 500;
        double tg0 = qpc_now_ms();
        for (int k = 0; k < ITERS; ++k) {
            lpt.x = 40 + (k % 220);
            glass.draw_pill(dst_dc, pr, lpt, st, 1.0f, 0.25f);
        }
        double glass_us = ((qpc_now_ms() - tg0) * 1000.0) / ITERS;
        printf("Liquid Glass SDF+Fresnel+BlinnPhong pill (280x36): %.1f us/pill (%.3f ms)\n", glass_us, glass_us * 0.001);
        glass.release();
        SelectObject(dst_dc, old_b);
        DeleteObject(dst_bmp);
        DeleteDC(dst_dc);
        ReleaseDC(nullptr, scr);
    }

    DirectorySnapshot snap;
    double best_total = 1e9;
    double avg_enum = 0.0, avg_icon = 0.0, avg_sort = 0.0;
    constexpr int RUNS = 5;

    auto to_utf8 = [](const std::wstring& w) {
        if (w.empty()) return std::string();
        int n = WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), nullptr, 0, nullptr, nullptr);
        std::string s(n, '\0');
        WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), s.data(), n, nullptr, nullptr);
        return s;
    };
    std::string dir_u8 = to_utf8(dir);

    for (int i = 0; i < RUNS; ++i) {
        if (!nt_enumerate_directory(dir, false, snap)) {
            printf("Benchmark error on %s: %s\n", dir_u8.c_str(), to_utf8(snap.error_message).c_str());
            cache.shutdown();
            return 1;
        }
        double ti0 = qpc_now_ms();
        cache.populate_fast(snap);
        double icon_ms = qpc_now_ms() - ti0;
        double sort_ms = sort_and_filter_snapshot(snap, SortColumn::Name, true, L"",
            [&](uint32_t id) { return cache.type_name(id); });
        double total = snap.enum_ms + icon_ms + sort_ms;
        if (total < best_total) best_total = total;
        avg_enum += snap.enum_ms;
        avg_icon += icon_ms;
        avg_sort += sort_ms;
        printf("Run %d [%s]: %zu items | NtQuery=%.3f ms | FastIcons=%.3f ms | NaturalSort=%.3f ms | Total=%.3f ms\n",
               i + 1, dir_u8.c_str(), snap.entries.size(), snap.enum_ms, icon_ms, sort_ms, total);
    }

    // Also measure live in-memory filter latency.
    double tf0 = qpc_now_ms();
    sort_and_filter_snapshot(snap, SortColumn::Name, true, L"dll",
        [&](uint32_t id) { return cache.type_name(id); });
    double filter_ms = qpc_now_ms() - tf0;

    printf("Average (%d runs): NtQuery=%.3f ms | FastIcons=%.3f ms | NaturalSort=%.3f ms | BestTotal=%.3f ms\n",
           RUNS, avg_enum / RUNS, avg_icon / RUNS, avg_sort / RUNS, best_total);
    printf("In-memory filter ('dll' -> %zu matches): %.3f ms\n", snap.view_indices.size(), filter_ms);

    cache.shutdown();
    return 0;
}

int run_search_benchmark(const std::wstring& query) {
    HANDLE h_out = GetStdHandle(STD_OUTPUT_HANDLE);
    DWORD file_type = h_out ? GetFileType(h_out) : FILE_TYPE_UNKNOWN;
    if (file_type == FILE_TYPE_UNKNOWN && AttachConsole(ATTACH_PARENT_PROCESS)) {
        FILE* f = nullptr;
        freopen_s(&f, "CONOUT$", "w", stdout);
    }
    setvbuf(stdout, nullptr, _IONBF, 0);

    std::wstring q = query.empty() ? L"rust" : query;
    NtfsMftIndex mft;
    if (!mft.build_sync()) {
        printf("MFT index unavailable (requires NTFS volume read access).\n");
        return 1;
    }
    printf("MFT parallel build: %zu total entries in %.1f ms\n", mft.total_indexed(), mft.build_ms());

    for (int i = 0; i < 3; ++i) {
        auto rep = mft.search(q, L"", false, 1500);
        printf("Run %d [This PC whole-PC search]: %zu total matches (returned %zu) in %.3f ms\n",
               i + 1, rep.total_matches, rep.hits.size(), rep.query_ms);
    }
    auto scoped = mft.search(q, L"C:\\Users\\Administrator", false, 1500);
    printf("Scoped [C:\\Users\\Administrator]: %zu total matches (returned %zu) in %.3f ms\n",
           scoped.total_matches, scoped.hits.size(), scoped.query_ms);
    mft.shutdown();
    return 0;
}

int run_analyze_benchmark(const std::wstring& target) {
    HANDLE h_out = GetStdHandle(STD_OUTPUT_HANDLE);
    DWORD file_type = h_out ? GetFileType(h_out) : FILE_TYPE_UNKNOWN;
    if (file_type == FILE_TYPE_UNKNOWN && AttachConsole(ATTACH_PARENT_PROCESS)) {
        FILE* f = nullptr;
        freopen_s(&f, "CONOUT$", "w", stdout);
    }
    setvbuf(stdout, nullptr, _IONBF, 0);

    std::wstring path = target.empty() ? L"C:\\" : target;
    std::atomic<bool> cancel{false};
    auto res = run_disk_scan_sync(path, cancel);
    if (!res || res->nodes.empty()) {
        printf("Disk analyze failed.\n");
        return 1;
    }
    const auto& r0 = res->nodes[0];
    printf("Disk Analyzer [%ls] via %ls: %u files, %u folders, allocated=%.2f GB, logical=%.2f GB in %.1f ms\n",
           res->target_path.c_str(), res->method_label.c_str(),
           r0.file_count, r0.folder_count,
           static_cast<double>(r0.allocated) / (1024.0 * 1024.0 * 1024.0),
           static_cast<double>(r0.size) / (1024.0 * 1024.0 * 1024.0),
           res->scan_ms);

    double tm0 = qpc_now_ms();
    TreemapSurface tm;
    render_squarified_cushion_treemap(*res, 0, 960, 320, true, DISK_EXT_NONE, tm);
    printf("Squarified Cushion Treemap (960x320, %zu blocks): %.2f ms\n", tm.blocks.size(), qpc_now_ms() - tm0);

    printf("Top 5 folders/items:\n");
    int shown = 0;
    for (uint32_t c = r0.first_child; c != DISK_NODE_NONE && shown < 5; c = res->nodes[c].next_sibling, ++shown) {
        const auto& cn = res->nodes[c];
        printf("  %d. %ls | %.2f GB | %u files\n", shown + 1, res->node_name(c).c_str(),
               static_cast<double>(cn.allocated) / (1024.0 * 1024.0 * 1024.0), cn.file_count);
    }
    auto stale = res->query_rarely_used_files(90, 10ULL * 1024 * 1024, L"", DISK_EXT_NONE, 5);
    printf("Rarely used (>90d, >=10MB): %zu+ matches (top 3 shown):\n", stale.size());
    for (size_t i = 0; i < std::min<size_t>(3, stale.size()); ++i) {
        const auto& sn = res->nodes[stale[i]];
        printf("  %zu. %ls | %.1f MB\n", i + 1, res->node_name(stale[i]).c_str(),
               static_cast<double>(sn.allocated) / (1024.0 * 1024.0));
    }
    return 0;
}

} // namespace

int WINAPI wWinMain(HINSTANCE hInstance, HINSTANCE /*hPrevInstance*/, PWSTR /*lpCmdLine*/, int nCmdShow) {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

    INITCOMMONCONTROLSEX icc{ sizeof(icc), ICC_STANDARD_CLASSES | ICC_WIN95_CLASSES };
    InitCommonControlsEx(&icc);

    OleInitialize(nullptr);

    int argc = 0;
    LPWSTR* argv = CommandLineToArgvW(GetCommandLineW(), &argc);
    std::wstring initial_path;
    bool bench_mode = false;
    bool bench_search_mode = false;
    bool bench_analyze_mode = false;
    bool allow_new_process = false;
    int default_action = 0; // 1 = --set-default, 2 = --restore-default, 3 = --is-default
    int force_liquid = -1; // -1 = use persisted setting, 0 = off, 1 = on
    ThemePreference startup_theme = ThemePreference::Default;

    for (int i = 1; i < argc; ++i) {
        std::wstring arg = argv[i];
        if (arg == L"--bench") {
            bench_mode = true;
            if (i + 1 < argc) initial_path = argv[++i];
        } else if (arg == L"--bench-search") {
            bench_search_mode = true;
            if (i + 1 < argc) initial_path = argv[++i];
        } else if (arg == L"--bench-analyze") {
            bench_analyze_mode = true;
            if (i + 1 < argc) initial_path = argv[++i];
        } else if (arg == L"--set-default") {
            default_action = 1;
        } else if (arg == L"--restore-default") {
            default_action = 2;
        } else if (arg == L"--is-default") {
            default_action = 3;
        } else if (arg == L"--light") {
            startup_theme = ThemePreference::Light;
        } else if (arg == L"--dark") {
            startup_theme = ThemePreference::Dark;
        } else if (arg == L"--new-window") {
            allow_new_process = true;
        } else if (arg == L"--no-liquid") {
            force_liquid = 0;
        } else if (arg == L"--liquid") {
            force_liquid = 1;
        } else if (arg[0] != L'-') {
            initial_path = arg;
        }
    }
    if (argv) LocalFree(argv);

    if (default_action != 0) {
        int rc = 1;
        if (default_action == 1) rc = set_myexplorer_default_handler() ? 0 : 1;
        else if (default_action == 2) rc = restore_windows_explorer_default_handler() ? 0 : 1;
        else if (default_action == 3) rc = is_myexplorer_default_handler() ? 0 : 1;
        OleUninitialize();
        return rc;
    }

    if (bench_mode) {
        int rc = run_benchmark(initial_path);
        OleUninitialize();
        return rc;
    }
    if (bench_search_mode) {
        int rc = run_search_benchmark(initial_path);
        OleUninitialize();
        return rc;
    }
    if (bench_analyze_mode) {
        int rc = run_analyze_benchmark(initial_path);
        OleUninitialize();
        return rc;
    }

    std::wstring direct_media_file;
    std::wstring ipc_raw_path;
    if (!initial_path.empty()) {
        auto parsed = classify_shell_arg(initial_path);
        if (parsed.forward_to_explorer) {
            forward_virtual_to_explorer(parsed.path);
            OleUninitialize();
            return 0;
        }
        initial_path = std::move(parsed.path);
        ipc_raw_path = initial_path;
        DWORD attr = GetFileAttributesW(initial_path.c_str());
        if (attr != INVALID_FILE_ATTRIBUTES && !(attr & FILE_ATTRIBUTE_DIRECTORY) &&
            classify_media_file(initial_path) != MediaKind::None) {
            direct_media_file = initial_path;
            initial_path = parent_dir_path(initial_path);
        }
    }

    // Single-instance IPC: launching MyExplorer twice opens a tab in the existing process (+0.0 MB overhead).
    HANDLE single_mutex = nullptr;
    if (!allow_new_process) {
        single_mutex = CreateMutexW(nullptr, FALSE, L"Local\\MyExplorer_SingleInstance_v1");
        if (single_mutex && GetLastError() == ERROR_ALREADY_EXISTS) {
            HWND existing = FindWindowW(L"MyExplorerMainWindow", nullptr);
            if (existing) {
                DWORD pid = 0;
                GetWindowThreadProcessId(existing, &pid);
                if (pid) AllowSetForegroundWindow(pid);
                COPYDATASTRUCT cds{};
                cds.dwData = MYEXPLORER_IPC_MAGIC;
                cds.cbData = static_cast<DWORD>((ipc_raw_path.size() + 1) * sizeof(wchar_t));
                cds.lpData = const_cast<wchar_t*>(ipc_raw_path.c_str());
                DWORD_PTR res = 0;
                if (SendMessageTimeoutW(existing, WM_COPYDATA, 0, reinterpret_cast<LPARAM>(&cds),
                                        SMTO_ABORTIFHUNG, 2000, &res)) {
                    CloseHandle(single_mutex);
                    OleUninitialize();
                    return 0;
                }
            }
        }
    }

    init_uxtheme_dark_mode(startup_theme);

    ExplorerWindow win;
    win.set_theme_preference(startup_theme);
    if (!win.create(hInstance, initial_path, nCmdShow)) {
        if (single_mutex) CloseHandle(single_mutex);
        OleUninitialize();
        return 1;
    }
    if (force_liquid >= 0) {
        win.set_liquid_animations(force_liquid != 0, false);
    }
    if (!direct_media_file.empty()) {
        win.open_media_file(direct_media_file);
    }

    MSG msg{};
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    if (single_mutex) CloseHandle(single_mutex);
    OleUninitialize();
    return static_cast<int>(msg.wParam);
}
