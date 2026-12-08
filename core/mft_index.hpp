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
#include <string>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <vector>

constexpr UINT WM_APP_MFT_READY = WM_APP + 7;

struct MftSearchHit {
    std::wstring parent_dir;
    std::wstring name;
    bool is_dir = false;
    bool is_hidden = false;
};

struct MftSearchReport {
    std::vector<MftSearchHit> hits;
    size_t total_matches = 0;
    double query_ms = 0.0;
};

// Direct NTFS Master File Table (FSCTL_ENUM_USN_DATA) in-memory search engine.
// Stores all filenames in a flat UTF-8 arena + 12-byte compact records for < 10 ms whole-PC search.
class NtfsMftIndex {
public:
    NtfsMftIndex();
    ~NtfsMftIndex();

    // Starts parallel background indexing of all fixed NTFS drives (non-blocking, lazy on demand).
    void start_background_build(HWND notify_hwnd);
    // Synchronous build for CLI benchmarking.
    bool build_sync();
    // Releases all MFT index RAM back to the OS when search is idle.
    void release_memory();
    void shutdown();

    bool is_ready() const noexcept { return ready_.load(std::memory_order_acquire); }
    bool is_building() const noexcept { return building_.load(std::memory_order_acquire); }
    bool is_available() const noexcept { return available_.load(std::memory_order_acquire); }
    size_t total_indexed() const noexcept { return total_entries_.load(std::memory_order_relaxed); }
    double build_ms() const noexcept { return build_ms_.load(std::memory_order_relaxed); }

    // Searches all indexed drives (scope_path empty = This PC) or restricted to scope_path subtree.
    MftSearchReport search(std::wstring_view query, std::wstring_view scope_path, bool show_hidden, size_t max_hits = 2000);

    // Pulls new/renamed/deleted USN records since the last sync (< 1 ms typically).
    void sync_usn_deltas();

private:
    static constexpr uint32_t DIR_PARENT_MASK = 0x1FFFFFFFu; // 29-bit parent dir index (up to 536M dirs)
    static constexpr uint32_t DIR_IDX_ROOT    = 0x1FFFFFFFu; // Sentinel for volume root

    // 8-byte cache-packed records (33.3% smaller than 12-byte layout; length stored inline in name_arena).
    struct DirNode {
        uint32_t name_off;
        uint32_t parent_dir_idx; // DIR_IDX_ROOT = volume root
    };
    static_assert(sizeof(DirNode) == 8, "DirNode must remain 8 bytes");

    struct CompactEntry {
        uint32_t name_off;
        uint32_t parent_and_flags; // [0..28] parent_dir_idx, [29..31] flags (dir/hidden/deleted)

        uint32_t parent_dir_idx() const noexcept { return parent_and_flags & DIR_PARENT_MASK; }
        uint8_t flags() const noexcept { return static_cast<uint8_t>(parent_and_flags >> 29); }
        static CompactEntry make(uint32_t off, uint32_t pdir, uint8_t fl) noexcept {
            return { off, (pdir & DIR_PARENT_MASK) | (static_cast<uint32_t>(fl & 0x7u) << 29) };
        }
    };
    static_assert(sizeof(CompactEntry) == 8, "CompactEntry must remain 8 bytes");

    struct VolumeIndex {
        wchar_t drive_letter = L'C';
        std::string root_utf8; // e.g. "C:"
        uint64_t journal_id = 0;
        int64_t next_usn = 0;
        uint64_t root_frn = 5; // Standard NTFS root directory FRN is 5
        std::vector<char> name_arena;
        std::vector<DirNode> dirs;
        std::vector<CompactEntry> entries;
        // Flat sorted (frn -> dir_idx) avoids 160K+ std::unordered_map heap allocations.
        std::vector<std::pair<uint64_t, uint32_t>> frn_to_dir;
    };

    bool index_single_volume(wchar_t drive_letter, VolumeIndex& vol);
    std::wstring reconstruct_dir_path(const VolumeIndex& vol, uint32_t dir_idx) const;
    bool dir_is_under_scope(const VolumeIndex& vol, uint32_t dir_idx, uint32_t scope_dir_idx,
                            std::vector<int8_t>& memo) const;
    uint32_t find_scope_dir_idx(const VolumeIndex& vol, std::wstring_view scope_path) const;

    HWND notify_hwnd_ = nullptr;
    mutable SRWLOCK lock_ = SRWLOCK_INIT;
    std::vector<VolumeIndex> volumes_;

    std::atomic<bool> stop_{false};
    std::atomic<bool> building_{false};
    std::atomic<bool> ready_{false};
    std::atomic<bool> available_{false};
    std::atomic<size_t> total_entries_{0};
    std::atomic<double> build_ms_{0.0};
    std::thread build_thread_;
    ULONGLONG last_sync_tick_ = 0;
};
