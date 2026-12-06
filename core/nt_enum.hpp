#pragma once

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>
#include <atomic>
#include <functional>

enum class SortColumn : uint8_t {
    Name = 0,
    DateModified = 1,
    Type = 2,
    Size = 3
};

// Compact 48-byte entry; names live in a single contiguous wchar_t arena to avoid per-item heap churn.
struct FileEntry {
    uint32_t name_offset;
    uint16_t name_len;
    uint16_t ext_offset; // Offset relative to name_offset (or name_len if no extension)
    uint32_t attributes;
    int32_t  icon_index;
    uint64_t size;
    int64_t  last_write; // FILETIME ticks (100ns since 1601)
    int64_t  creation_time;
    uint32_t type_id;    // Index into DirectorySnapshot::type_strings or external type cache
    uint32_t dir_offset; // For recursive search results: parent path offset in arena (0xFFFFFFFF = current dir)
    uint16_t dir_len;
    uint16_t flags;      // bit0: per-file icon pending, bit1: cut dimmed
};

constexpr uint16_t ENTRY_FLAG_UNIQUE_ICON = 0x0001;
constexpr uint16_t ENTRY_FLAG_CUT_DIMMED  = 0x0002;
constexpr uint32_t DIR_OFFSET_LOCAL       = 0xFFFFFFFFu;
inline constexpr const wchar_t* RECYCLE_BIN_PATH   = L"shell:RecycleBinFolder";
inline constexpr const wchar_t* DISK_ANALYZER_PATH = L"shell:DiskAnalyzer";

struct RecycleItemMeta {
    std::wstring r_path;        // Backing $Rxxxxxx file/folder path on volume
    std::wstring i_path;        // Metadata $Ixxxxxx file path
    std::wstring original_path; // Full path prior to deletion
};

struct DirectorySnapshot {
    std::wstring path;
    std::vector<wchar_t> arena;
    std::vector<FileEntry> entries;
    std::vector<uint32_t> view_indices; // Filtered + sorted indices into entries
    std::vector<RecycleItemMeta> recycle_meta; // Parallel to entries when is_recycle_bin == true
    DWORD error_code = ERROR_SUCCESS;
    std::wstring error_message;
    double enum_ms = 0.0;
    double sort_ms = 0.0;
    bool is_search_result = false;
    bool is_recycle_bin = false;

    std::wstring_view name_of(const FileEntry& e) const noexcept {
        return std::wstring_view(arena.data() + e.name_offset, e.name_len);
    }

    std::wstring_view ext_of(const FileEntry& e) const noexcept {
        if (e.ext_offset >= e.name_len) return {};
        return std::wstring_view(arena.data() + e.name_offset + e.ext_offset, e.name_len - e.ext_offset);
    }

    std::wstring full_path_of(const FileEntry& e) const {
        std::wstring_view base = (e.dir_offset == DIR_OFFSET_LOCAL)
            ? std::wstring_view(path)
            : std::wstring_view(arena.data() + e.dir_offset, e.dir_len);
        std::wstring_view name = name_of(e);
        std::wstring out;
        out.reserve(base.size() + 1 + name.size());
        out.append(base);
        if (!out.empty() && out.back() != L'\\' && out.back() != L'/') out.push_back(L'\\');
        out.append(name);
        return out;
    }
};

struct DriveInfo {
    std::wstring root;         // e.g. L"C:\\"
    std::wstring label;        // e.g. L"Local Disk"
    std::wstring display_name; // e.g. L"Local Disk (C:)"
    std::wstring fs_name;      // e.g. L"NTFS"
    UINT drive_type = DRIVE_FIXED;
    uint64_t total_bytes = 0;
    uint64_t free_bytes = 0;
    int icon_index = -1;
    bool ready = false;
};

struct KnownFolderItem {
    std::wstring name;
    std::wstring path;
    int icon_index = -1;
};

// Fast branchless-ASCII natural comparator matching Windows Explorer ordering (file2 < file10).
int fast_natural_compare(std::wstring_view a, std::wstring_view b) noexcept;

// Case-insensitive substring match optimized for ASCII hot path.
bool fast_contains_icase(std::wstring_view haystack, std::wstring_view needle) noexcept;

// Enumerates a directory via direct ntdll!NtQueryDirectoryFileEx into a contiguous arena.
// Reuses a thread-local 256 KB aligned buffer to minimize page faults and Working Set growth.
bool nt_enumerate_directory(const std::wstring& dir_path, bool show_hidden, DirectorySnapshot& out);

// Enumerates immediate subdirectories only (for sidebar tree expansion and breadcrumb chevrons).
std::vector<std::wstring> nt_enumerate_subdirs(const std::wstring& dir_path, bool show_hidden);

// Filters and sorts snapshot.view_indices in place; returns elapsed milliseconds.
double sort_and_filter_snapshot(
    DirectorySnapshot& snap,
    SortColumn col,
    bool ascending,
    std::wstring_view filter_query,
    const std::function<std::wstring_view(uint32_t)>& type_lookup
);

// Async cancellable deep recursive search using NtQueryDirectoryFileEx.
void nt_recursive_search(
    const std::wstring& root_path,
    const std::wstring& query,
    bool show_hidden,
    const std::atomic<uint64_t>& cancel_token,
    uint64_t my_token,
    std::function<void(const std::wstring& parent_dir, std::wstring_view name, uint32_t attrs, uint64_t size, int64_t write_time, int64_t create_time)> on_match
);

std::vector<DriveInfo> enumerate_drives();
bool parse_recycle_i_metadata(const uint8_t* data, size_t len, uint64_t& out_size, int64_t& out_del_time, std::wstring& out_orig_path);
bool enumerate_recycle_bin(DirectorySnapshot& out);
std::wstring_view format_file_size_buf(uint64_t bytes, wchar_t (&buf)[48]) noexcept;
std::wstring_view format_file_time_buf(int64_t filetime_ticks, wchar_t (&buf)[32]) noexcept;
std::wstring format_file_size(uint64_t bytes);
std::wstring format_file_time(int64_t filetime_ticks);
std::wstring format_win32_error(DWORD code);
std::wstring normalize_dir_path(std::wstring_view raw);
std::wstring parent_dir_path(std::wstring_view path);
double qpc_now_ms() noexcept;
