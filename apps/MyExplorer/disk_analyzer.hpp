#pragma once

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <atomic>
#include <cstdint>
#include <functional>
#include <memory>
#include <string>
#include <string_view>
#include <thread>
#include <vector>

constexpr UINT WM_APP_DISK_SCAN_PROGRESS = WM_APP + 8;
constexpr UINT WM_APP_DISK_SCAN_DONE     = WM_APP + 9;

constexpr uint32_t DISK_NODE_NONE = 0xFFFFFFFFu;
constexpr uint16_t DISK_EXT_NONE  = 0xFFFFu;

constexpr uint8_t DISK_FLAG_DIR     = 0x01;
constexpr uint8_t DISK_FLAG_HIDDEN  = 0x02;
constexpr uint8_t DISK_FLAG_DELETED = 0x04;

// Cache-line-aligned (64-byte) compact node for 1M+ file trees in minimal RAM.
struct alignas(64) DiskNode {
    uint64_t size = 0;           // Logical size (cumulative for dirs)
    uint64_t allocated = 0;      // Allocated on-disk size (cumulative for dirs)
    int64_t  last_write = 0;     // FILETIME (max of subtree for dirs)
    int64_t  last_access = 0;    // FILETIME (max of subtree for dirs)
    uint32_t name_off = 0;       // Byte offset into name_arena (UTF-8, null-terminated)
    uint32_t parent_idx = DISK_NODE_NONE;
    uint32_t first_child = DISK_NODE_NONE;
    uint32_t next_sibling = DISK_NODE_NONE;
    uint32_t file_count = 0;     // Cumulative files in subtree (1 for a file)
    uint32_t folder_count = 0;   // Cumulative subfolders in subtree
    uint16_t name_len = 0;
    uint16_t ext_id = DISK_EXT_NONE;
    uint8_t  flags = 0;
    uint8_t  depth = 0;
    uint16_t pad = 0;
};
static_assert(sizeof(DiskNode) == 64, "DiskNode should stay 64 bytes (1 cache line)");

struct DiskExtStat {
    std::wstring ext;            // Lowercase with dot, e.g. L".mp4", or L"(no ext)"
    uint64_t total_size = 0;
    uint64_t total_allocated = 0;
    uint32_t file_count = 0;
    COLORREF color = RGB(110, 140, 170);
};

struct NtfsDataRun {
    uint64_t lcn = 0;
    uint64_t cluster_count = 0;
};

struct DiskScanResult {
    std::wstring target_path;    // e.g. L"C:\\" or L"C:\\Users\\Administrator\\Downloads"
    std::wstring method_label;   // L"NTFS $MFT" or L"NtQuery"
    bool used_raw_mft = false;
    bool cancelled = false;
    std::wstring error_message;

    uint64_t volume_total_bytes = 0;
    uint64_t volume_free_bytes = 0;
    double scan_ms = 0.0;

    std::vector<char> name_arena;
    std::vector<DiskNode> nodes;      // Index 0 is always root
    std::vector<DiskExtStat> ext_stats;

    std::wstring node_name(uint32_t idx) const;
    std::wstring node_full_path(uint32_t idx) const;
    int64_t node_effective_touch_time(uint32_t idx) const noexcept;
    int node_age_days(uint32_t idx, int64_t now_ft) const noexcept;

    // Live O(depth) update after deleting a node from disk (avoids full rescan).
    void mark_deleted(uint32_t idx);

    // Fast filtered queries for Largest Files & Rarely Used (Stale) Files views.
    std::vector<uint32_t> query_largest_files(
        std::wstring_view filter_text,
        uint16_t filter_ext_id,
        size_t max_results = 2000
    ) const;

    std::vector<uint32_t> query_rarely_used_files(
        int min_age_days,
        uint64_t min_bytes,
        std::wstring_view filter_text,
        uint16_t filter_ext_id,
        size_t max_results = 2000
    ) const;
};

struct TreemapBlock {
    RECT rc{};
    uint32_t node_idx = DISK_NODE_NONE;
    uint16_t ext_id = DISK_EXT_NONE;
    COLORREF base_color = RGB(90, 120, 150);
};

struct TreemapSurface {
    HBITMAP bmp = nullptr;
    HDC dc = nullptr;
    int width = 0;
    int height = 0;
    uint32_t root_idx = DISK_NODE_NONE;
    uint16_t highlight_ext = DISK_EXT_NONE;
    bool dark = true;
    std::vector<TreemapBlock> blocks;

    ~TreemapSurface() { release(); }
    void release();
    uint32_t hit_test(int x, int y) const noexcept;
};

// Decodes NTFS non-resident attribute Mapping Pairs (Data Runs). Exposed for self-tests.
bool decode_ntfs_data_runs(const uint8_t* runs, size_t max_bytes, std::vector<NtfsDataRun>& out);

// Returns deterministic, high-contrast muted categorical color for an extension.
COLORREF disk_ext_color(std::wstring_view ext_lower) noexcept;

// Formats age in human form (e.g. L"Today", L"14d ago", L"8mo ago", L"2.1y ago").
std::wstring format_age_short(int age_days);

// Synchronous full scan (used by background worker and CLI --analyze benchmark).
std::shared_ptr<DiskScanResult> run_disk_scan_sync(
    const std::wstring& target_path,
    const std::atomic<bool>& cancel_flag,
    std::atomic<uint64_t>* progress_files = nullptr,
    std::atomic<uint64_t>* progress_bytes = nullptr
);

// Lays out and renders a Bruls-Huizing-van Wijk Squarified Cushion Treemap into surface.
void render_squarified_cushion_treemap(
    const DiskScanResult& scan,
    uint32_t root_idx,
    int width,
    int height,
    bool dark,
    uint16_t highlight_ext,
    TreemapSurface& surface
);

// Background non-blocking scanner wrapper for ExplorerWindow.
class DiskAnalyzerEngine {
public:
    DiskAnalyzerEngine() = default;
    ~DiskAnalyzerEngine();

    void start_scan(HWND notify_hwnd, const std::wstring& target_path);
    void cancel();

    bool is_scanning() const noexcept { return scanning_.load(std::memory_order_acquire); }
    uint64_t scanned_files() const noexcept { return progress_files_.load(std::memory_order_relaxed); }
    uint64_t scanned_bytes() const noexcept { return progress_bytes_.load(std::memory_order_relaxed); }
    uint64_t scan_token() const noexcept { return token_.load(std::memory_order_relaxed); }
    std::shared_ptr<DiskScanResult> take_result();

private:
    std::thread worker_;
    std::atomic<bool> cancel_{false};
    std::atomic<bool> scanning_{false};
    std::atomic<uint64_t> token_{0};
    std::atomic<uint64_t> progress_files_{0};
    std::atomic<uint64_t> progress_bytes_{0};
    SRWLOCK result_lock_ = SRWLOCK_INIT;
    std::shared_ptr<DiskScanResult> ready_result_;
};
