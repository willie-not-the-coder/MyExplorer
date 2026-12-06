#pragma once

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <commoncontrols.h>

#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <list>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include "nt_enum.hpp"
#include "theme.hpp"

// Custom application messages posted from EcoQoS workers to the UI thread.
constexpr UINT WM_APP_ICON_READY   = WM_APP + 1;
constexpr UINT WM_APP_THUMB_READY  = WM_APP + 2;
constexpr UINT WM_APP_DIR_CHANGED  = WM_APP + 3;
constexpr UINT WM_APP_SEARCH_BATCH = WM_APP + 4;
constexpr UINT WM_APP_SEARCH_DONE  = WM_APP + 5;
constexpr UINT WM_APP_PREVIEW_READY = WM_APP + 6;

namespace mysearch_start {
    constexpr wchar_t window_class[] = L"MySearchPopupClass";
    constexpr wchar_t open_property[] = L"MySearch.PopupOpen";
    constexpr UINT show = WM_APP + 50;
    constexpr UINT hide = WM_APP + 60;
}

// Reverse-engineered uxtheme.dll + DWM Windows 11 helpers.
bool is_system_dark_mode();
void init_uxtheme_dark_mode(ThemePreference pref);
void apply_window_theme(HWND hwnd, bool dark, int corner_style = 0);
void set_current_thread_eco_qos();
void set_process_idle_eco_qos(bool idle) noexcept;
void set_process_idle_ws_cap(bool enable) noexcept;
void trim_process_working_set() noexcept;
HICON extract_explorer_app_icon(bool small_icon);

// Known folders and path expansion.
std::vector<KnownFolderItem> get_known_folders();
std::wstring expand_user_path(const std::wstring& raw);
int get_drive_sys_icon(const std::wstring& root);
int get_folder_sys_icon(const std::wstring& path);
int get_stock_icon_index(SHSTOCKICONID siid);

// Clipboard and native IFileOperation wrappers.
bool clipboard_copy_files(HWND owner, const std::vector<std::wstring>& paths, bool is_cut);
bool clipboard_has_files();
bool clipboard_get_files(std::vector<std::wstring>& out_paths, bool& out_is_cut);
bool clipboard_copy_text(HWND owner, const std::wstring& text);

bool shell_file_copy_move(HWND owner, const std::vector<std::wstring>& sources, const std::wstring& dest_dir, bool is_move);
bool shell_create_shortcuts(const std::vector<std::wstring>& sources, const std::wstring& dest_dir);
bool shell_file_delete(HWND owner, const std::vector<std::wstring>& paths, bool permanent);
bool shell_file_rename(HWND owner, const std::wstring& full_path, const std::wstring& new_name);
std::wstring shell_create_new_folder(HWND owner, const std::wstring& dir_path);
std::wstring shell_create_new_text_file(HWND owner, const std::wstring& dir_path);

// Per-user (HKCU) default File Explorer registration & instant restore (no admin/reboot needed).
bool is_myexplorer_default_handler();
bool set_myexplorer_default_handler(const std::wstring& exe_path = L"");
bool restore_windows_explorer_default_handler();
bool shell_open_item(HWND owner, const std::wstring& full_path);
bool shell_open_with_dialog(HWND owner, const std::wstring& full_path);
std::vector<std::wstring> shell_get_quick_access_paths();
bool shell_show_properties(HWND owner, const std::vector<std::wstring>& paths);
bool shell_open_terminal(const std::wstring& dir_path);
bool shell_open_recycle_bin();
bool shell_recycle_restore(HWND owner, const std::vector<RecycleItemMeta>& items);
bool shell_recycle_delete_permanent(HWND owner, const std::vector<RecycleItemMeta>& items);
bool shell_recycle_empty(HWND owner);

// Native Windows OLE Drag-and-Drop (1:1 Windows Explorer SHDoDragDrop + full multi-format IDropTarget).
struct IDropTargetHost {
    virtual ~IDropTargetHost() = default;
    virtual DWORD on_ole_drag_over(POINT client_pt, DWORD key_state, DWORD allowed_effects,
                                   const std::vector<std::wstring>& files, bool has_virtual_files) = 0;
    virtual void on_ole_drag_leave() = 0;
    virtual void on_ole_drop(POINT client_pt, DWORD effect, const std::vector<std::wstring>& files,
                             IDataObject* raw_data_obj) = 0;
};

IDataObject* shell_create_file_data_object(HWND owner, const std::vector<std::wstring>& paths);
DWORD shell_begin_file_drag(HWND owner, const std::vector<std::wstring>& paths);
bool shell_save_virtual_drop_files(IDataObject* data_obj, const std::wstring& dest_dir);
bool shell_register_drop_target(HWND hwnd, IDropTargetHost* host);
void shell_revoke_drop_target(HWND hwnd);
bool is_valid_drop_destination(const std::vector<std::wstring>& sources, const std::wstring& dest_dir, bool is_move);
std::vector<std::wstring> shell_extract_drop_files(IDataObject* data_obj);

enum class ShellMenuAction {
    None = 0,
    HandledByShell,
    Rename,
    OpenFolder,
    OpenInNewTab,
    OpenFileLocation,
    Cut,
    Copy,
    Paste,
    Delete,
    NewFolder,
    NewTextFile,
    Refresh,
    CopyPath,
    OpenTerminal
};

// Shows authentic Windows Shell IContextMenu3 for items or folder background.
ShellMenuAction show_shell_context_menu(
    HWND owner,
    const std::wstring& dir_path,
    const std::vector<std::wstring>& item_names,
    POINT screen_pt,
    std::wstring& out_target_path,
    bool is_search_result = false
);

// Forwards WM_INITMENUPOPUP / WM_DRAWITEM / WM_MEASUREITEM / WM_MENUCHAR to active IContextMenu2/3.
bool handle_active_context_menu_msg(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, LRESULT& out_res);

// Fast O(1) extension icon/type cache + bounded EcoQoS async unique-icon and thumbnail worker.
class ShellIconCache {
public:
    ShellIconCache();
    ~ShellIconCache();

    void init(HWND notify_hwnd);
    void shutdown();

    // Zero-syscall pass: populates cached icon_index/type_id in < 0.2 ms and queues unseen extensions async.
    void populate_fast(DirectorySnapshot& snap, bool queue_missing = true);

    // Enqueues per-file unique icons (.exe, .lnk, .ico, custom folders) asynchronously.
    void queue_unique_icons(uint64_t generation, const DirectorySnapshot& snap, uint32_t first_vis, uint32_t last_vis);

    // Quantizes arbitrary continuous zoom pixel size into a discrete mip bucket (64/96/144/224/320).
    static int thumb_mip_bucket(int size_px) noexcept {
        if (size_px <= 64)  return 64;
        if (size_px <= 96)  return 96;
        if (size_px <= 144) return 144;
        if (size_px <= 224) return 224;
        return 320;
    }

    struct CachedThumb {
        HBITMAP bmp = nullptr;
        int w = 0;
        int h = 0;
        int bucket = 0;
    };

    // Enqueues parallel WIC / Shell thumbnails with mip-bucket dedup and LIFO viewport priority.
    void request_thumbnail(uint64_t generation, const std::wstring& full_path, int size_px);
    // Returns exact mip bucket if cached, or any cached bucket for the path as an instant placeholder.
    CachedThumb get_cached_thumbnail(const std::wstring& full_path, int size_px, bool* out_exact = nullptr);
    bool consume_thumb_ready() noexcept { return thumb_notify_pending_.exchange(false, std::memory_order_acq_rel); }
    void set_active_generation(uint64_t gen) noexcept { active_gen_.store(gen, std::memory_order_relaxed); }

    // Drains completed unique icon updates on the UI thread.
    struct IconResult {
        uint64_t generation;
        uint32_t entry_index;
        int32_t icon_index;
    };
    std::vector<IconResult> take_ready_icons();
    bool consume_ext_cache_dirty() noexcept { return ext_cache_dirty_.exchange(false, std::memory_order_acq_rel); }
    void clear_ext_cache();
    void clear_thumbnails();

    std::wstring_view type_name(uint32_t type_id) const;
    void draw_sys_icon(HDC hdc, int icon_index, int x, int y, int size_px, bool dimmed) const;
    int folder_icon_index() const noexcept { return folder_icon_; }
    int generic_file_icon_index() const noexcept { return file_icon_; }

private:
    struct ExtMeta {
        int32_t icon_index = -1;
        uint32_t type_id = 0;
    };

    struct IconJob {
        uint64_t generation;
        uint32_t entry_index;
        std::wstring full_path;
    };

    struct ThumbJob {
        uint64_t generation;
        std::wstring full_path;
        int size_px;
    };

    ExtMeta resolve_ext_fast(std::wstring_view ext_lower, bool is_dir);
    void ensure_icon_worker_started();
    void ensure_thumb_workers_started();
    void worker_loop();
    void thumb_worker_loop();

    HWND notify_hwnd_ = nullptr;
    IImageList* il_small_ = nullptr;              // 16px
    mutable IImageList* il_large_ = nullptr;      // 32px (lazy)
    mutable IImageList* il_extralarge_ = nullptr; // 48px (lazy)
    mutable IImageList* il_jumbo_ = nullptr;      // 256px (lazy - avoids 3+ MB jumbo sheets on startup)
    int32_t folder_icon_ = 0;
    int32_t file_icon_ = 0;
    uint32_t folder_type_id_ = 0;
    uint32_t file_type_id_ = 1;

    mutable SRWLOCK meta_lock_ = SRWLOCK_INIT;
    std::deque<std::wstring> type_names_;
    std::unordered_map<std::wstring, ExtMeta> ext_cache_;

    std::mutex thumb_mutex_;
    std::unordered_map<std::wstring, CachedThumb> thumb_cache_;
    std::unordered_map<std::wstring, std::wstring> thumb_latest_key_; // path -> most recent cached key (instant zoom fallback)
    std::list<std::wstring> thumb_lru_;
    std::unordered_set<std::wstring> thumb_inflight_;
    std::unordered_set<std::wstring> thumb_failed_;
    std::deque<ThumbJob> thumb_jobs_;
    std::condition_variable thumb_cv_;
    std::atomic<bool> thumb_notify_pending_{false};
    size_t thumb_bytes_ = 0;
    static constexpr size_t MAX_CACHED_THUMBS = 180;
    static constexpr size_t MAX_THUMB_BYTES = 10 * 1024 * 1024; // 10 MB strict Working Set budget

    std::mutex job_mutex_;
    std::deque<std::wstring> ext_jobs_;
    std::unordered_map<std::wstring, bool> ext_queued_;
    std::deque<IconJob> icon_jobs_;
    std::vector<IconResult> ready_icons_;
    std::atomic<bool> ext_cache_dirty_{false};
    HANDLE wake_event_ = nullptr;
    HANDLE done_event_ = nullptr;
    std::atomic<bool> stop_{false};
    std::atomic<bool> icon_worker_started_{false};
    std::atomic<bool> thumb_workers_started_{false};
    std::atomic<uint64_t> active_gen_{0};
    std::thread worker_;
    std::thread thumb_workers_[2];
};

// IOCP-based zero-polling ReadDirectoryChangesW watcher.
class DirectoryWatcher {
public:
    DirectoryWatcher();
    ~DirectoryWatcher();

    void start(HWND notify_hwnd);
    void watch(const std::wstring& dir_path);
    void stop();

private:
    void thread_proc();

    HWND notify_hwnd_ = nullptr;
    HANDLE iocp_ = nullptr;
    std::mutex mutex_;
    std::wstring target_path_;
    std::atomic<bool> running_{false};
    std::thread thread_;
};
