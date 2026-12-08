#include "nt_enum.hpp"

#include <sddl.h>

#include <algorithm>
#include <cstring>
#include <array>
#include <cstdio>
#include <cwctype>
#include <deque>
#include <memory>

namespace {

using NTSTATUS = LONG;

struct IO_STATUS_BLOCK_LOCAL {
    union {
        NTSTATUS Status;
        PVOID Pointer;
    };
    ULONG_PTR Information;
};

#pragma pack(push, 8)
struct FILE_ID_BOTH_DIR_INFO_LOCAL {
    ULONG NextEntryOffset;
    ULONG FileIndex;
    LARGE_INTEGER CreationTime;
    LARGE_INTEGER LastAccessTime;
    LARGE_INTEGER LastWriteTime;
    LARGE_INTEGER ChangeTime;
    LARGE_INTEGER EndOfFile;
    LARGE_INTEGER AllocationSize;
    ULONG FileAttributes;
    ULONG FileNameLength;
    ULONG EaSize;
    CCHAR ShortNameLength;
    WCHAR ShortName[12];
    LARGE_INTEGER FileId;
    WCHAR FileName[1];
};
#pragma pack(pop)

constexpr ULONG FILE_ID_BOTH_DIRECTORY_INFORMATION_CLASS = 37;
constexpr ULONG SL_RESTART_SCAN_FLAG = 0x00000001;
constexpr NTSTATUS STATUS_NO_MORE_FILES_LOCAL = static_cast<NTSTATUS>(0x80000006L);

using NtQueryDirectoryFileExFn = NTSTATUS(NTAPI*)(
    HANDLE FileHandle,
    HANDLE Event,
    PVOID ApcRoutine,
    PVOID ApcContext,
    IO_STATUS_BLOCK_LOCAL* IoStatusBlock,
    PVOID FileInformation,
    ULONG Length,
    ULONG FileInformationClass,
    ULONG QueryFlags,
    PVOID FileName
);

using NtQueryDirectoryFileFn = NTSTATUS(NTAPI*)(
    HANDLE FileHandle,
    HANDLE Event,
    PVOID ApcRoutine,
    PVOID ApcContext,
    IO_STATUS_BLOCK_LOCAL* IoStatusBlock,
    PVOID FileInformation,
    ULONG Length,
    ULONG FileInformationClass,
    BOOLEAN ReturnSingleEntry,
    PVOID FileName,
    BOOLEAN RestartScan
);

using RtlNtStatusToDosErrorFn = ULONG(NTAPI*)(NTSTATUS Status);

struct NtApi {
    NtQueryDirectoryFileExFn query_ex = nullptr;
    NtQueryDirectoryFileFn query = nullptr;
    RtlNtStatusToDosErrorFn to_dos = nullptr;

    NtApi() {
        HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
        if (ntdll) {
            query_ex = reinterpret_cast<NtQueryDirectoryFileExFn>(reinterpret_cast<void*>(GetProcAddress(ntdll, "NtQueryDirectoryFileEx")));
            query    = reinterpret_cast<NtQueryDirectoryFileFn>(reinterpret_cast<void*>(GetProcAddress(ntdll, "NtQueryDirectoryFile")));
            to_dos   = reinterpret_cast<RtlNtStatusToDosErrorFn>(reinterpret_cast<void*>(GetProcAddress(ntdll, "RtlNtStatusToDosError")));
        }
    }
};

const NtApi& nt_api() {
    static NtApi api;
    return api;
}

// Reusable 256 KB buffer per thread keeps NtQueryDirectoryFileEx in a single kernel call for most folders.
constexpr ULONG NT_DIR_BUF_SIZE = 256 * 1024;

uint8_t* thread_dir_buffer() {
    thread_local std::unique_ptr<uint8_t[]> buf(new uint8_t[NT_DIR_BUF_SIZE]);
    return buf.get();
}

inline wchar_t ascii_tolower(wchar_t c) noexcept {
    return (c >= L'A' && c <= L'Z') ? static_cast<wchar_t>(c + 32) : c;
}

inline bool is_ascii_digit(wchar_t c) noexcept {
    return c >= L'0' && c <= L'9';
}

inline uint16_t find_extension_offset(const wchar_t* name, uint16_t len, uint32_t attrs) noexcept {
    if ((attrs & FILE_ATTRIBUTE_DIRECTORY) || len == 0) return len;
    for (int i = static_cast<int>(len) - 1; i > 0; --i) {
        if (name[i] == L'.') return static_cast<uint16_t>(i);
    }
    return len;
}

inline bool has_unique_file_icon(std::wstring_view ext, uint32_t attrs) noexcept {
    if (attrs & FILE_ATTRIBUTE_DIRECTORY) {
        return (attrs & (FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_READONLY)) != 0;
    }
    if (ext.size() < 4 || ext.size() > 5) return false;
    wchar_t buf[6];
    for (size_t i = 0; i < ext.size(); ++i) buf[i] = ascii_tolower(ext[i]);
    std::wstring_view low(buf, ext.size());
    return low == L".exe" || low == L".lnk" || low == L".ico" || low == L".url" ||
           low == L".cur" || low == L".ani" || low == L".msi" || low == L".scr" ||
           low == L".png" || low == L".jpg" || low == L".jpeg" || low == L".webp" ||
           low == L".bmp" || low == L".gif";
}

std::wstring to_nt_open_path(const std::wstring& dir_path) {
    if (dir_path.size() >= 4 && dir_path[0] == L'\\' && dir_path[1] == L'\\' &&
        dir_path[2] == L'?' && dir_path[3] == L'\\') {
        return dir_path;
    }
    if (dir_path.size() >= 2 && dir_path[0] == L'\\' && dir_path[1] == L'\\') {
        return L"\\\\?\\UNC\\" + dir_path.substr(2);
    }
    if (dir_path.size() >= 2 && dir_path[1] == L':') {
        std::wstring out = L"\\\\?\\" + dir_path;
        if (out.back() != L'\\') out.push_back(L'\\');
        return out;
    }
    return dir_path;
}

} // namespace

double qpc_now_ms() noexcept {
    static const double inv_freq_ms = []() {
        LARGE_INTEGER f{};
        QueryPerformanceFrequency(&f);
        return f.QuadPart > 0 ? 1000.0 / static_cast<double>(f.QuadPart) : 0.0;
    }();
    LARGE_INTEGER now{};
    QueryPerformanceCounter(&now);
    return static_cast<double>(now.QuadPart) * inv_freq_ms;
}

int fast_natural_compare(std::wstring_view a, std::wstring_view b) noexcept {
    size_t i = 0, j = 0;
    const size_t na = a.size(), nb = b.size();
    while (i < na && j < nb) {
        wchar_t ca = a[i];
        wchar_t cb = b[j];
        if (is_ascii_digit(ca) && is_ascii_digit(cb)) {
            size_t ia0 = i, ib0 = j;
            while (i < na && a[i] == L'0') ++i;
            while (j < nb && b[j] == L'0') ++j;
            size_t ia1 = i, ib1 = j;
            while (i < na && is_ascii_digit(a[i])) ++i;
            while (j < nb && is_ascii_digit(b[j])) ++j;
            size_t len_a = i - ia1;
            size_t len_b = j - ib1;
            if (len_a != len_b) return len_a < len_b ? -1 : 1;
            for (size_t k = 0; k < len_a; ++k) {
                if (a[ia1 + k] != b[ib1 + k]) return a[ia1 + k] < b[ib1 + k] ? -1 : 1;
            }
            size_t zeros_a = ia1 - ia0;
            size_t zeros_b = ib1 - ib0;
            if (zeros_a != zeros_b) return zeros_a < zeros_b ? -1 : 1;
            continue;
        }
        wchar_t la = (ca < 128) ? ascii_tolower(ca) : static_cast<wchar_t>(towlower(ca));
        wchar_t lb = (cb < 128) ? ascii_tolower(cb) : static_cast<wchar_t>(towlower(cb));
        if (la != lb) return la < lb ? -1 : 1;
        ++i;
        ++j;
    }
    if (i == na && j == nb) return 0;
    return i == na ? -1 : 1;
}

bool fast_contains_icase(std::wstring_view haystack, std::wstring_view needle) noexcept {
    if (needle.empty()) return true;
    if (needle.size() > haystack.size()) return false;
    const wchar_t first = (needle[0] < 128) ? ascii_tolower(needle[0]) : static_cast<wchar_t>(towlower(needle[0]));
    const size_t limit = haystack.size() - needle.size();
    for (size_t i = 0; i <= limit; ++i) {
        wchar_t hc = (haystack[i] < 128) ? ascii_tolower(haystack[i]) : static_cast<wchar_t>(towlower(haystack[i]));
        if (hc != first) continue;
        bool ok = true;
        for (size_t j = 1; j < needle.size(); ++j) {
            wchar_t a = (haystack[i + j] < 128) ? ascii_tolower(haystack[i + j]) : static_cast<wchar_t>(towlower(haystack[i + j]));
            wchar_t b = (needle[j] < 128) ? ascii_tolower(needle[j]) : static_cast<wchar_t>(towlower(needle[j]));
            if (a != b) { ok = false; break; }
        }
        if (ok) return true;
    }
    return false;
}

bool nt_enumerate_directory(const std::wstring& dir_path, bool show_hidden, DirectorySnapshot& out) {
    const double t0 = qpc_now_ms();
    out.path = normalize_dir_path(dir_path);
    out.arena.clear();
    out.entries.clear();
    out.view_indices.clear();
    out.recycle_meta.clear();
    out.error_code = ERROR_SUCCESS;
    out.error_message.clear();
    out.is_search_result = false;
    out.is_recycle_bin = false;
    out.sort_ms = 0.0;

    std::wstring open_path = to_nt_open_path(out.path);
    HANDLE hdir = CreateFileW(
        open_path.c_str(),
        FILE_LIST_DIRECTORY | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS,
        nullptr
    );

    if (hdir == INVALID_HANDLE_VALUE) {
        out.error_code = GetLastError();
        out.error_message = format_win32_error(out.error_code);
        out.enum_ms = qpc_now_ms() - t0;
        return false;
    }

    const auto& api = nt_api();
    uint8_t* buf = thread_dir_buffer();
    out.entries.reserve(256);
    out.arena.reserve(8192);

    bool first_call = true;
    for (;;) {
        IO_STATUS_BLOCK_LOCAL iosb{};
        NTSTATUS st = 0;
        if (api.query_ex) {
            st = api.query_ex(
                hdir, nullptr, nullptr, nullptr, &iosb,
                buf, NT_DIR_BUF_SIZE,
                FILE_ID_BOTH_DIRECTORY_INFORMATION_CLASS,
                first_call ? SL_RESTART_SCAN_FLAG : 0,
                nullptr
            );
        } else if (api.query) {
            st = api.query(
                hdir, nullptr, nullptr, nullptr, &iosb,
                buf, NT_DIR_BUF_SIZE,
                FILE_ID_BOTH_DIRECTORY_INFORMATION_CLASS,
                FALSE, nullptr, first_call ? TRUE : FALSE
            );
        } else {
            CloseHandle(hdir);
            out.error_code = ERROR_CALL_NOT_IMPLEMENTED;
            out.error_message = L"NtQueryDirectoryFile is unavailable.";
            out.enum_ms = qpc_now_ms() - t0;
            return false;
        }
        first_call = false;

        if (st == STATUS_NO_MORE_FILES_LOCAL) break;
        if (st < 0) {
            DWORD dos = api.to_dos ? api.to_dos(st) : ERROR_READ_FAULT;
            if (dos != ERROR_NO_MORE_FILES) {
                out.error_code = dos;
                out.error_message = format_win32_error(dos);
                CloseHandle(hdir);
                out.enum_ms = qpc_now_ms() - t0;
                return false;
            }
            break;
        }

        const uint8_t* ptr = buf;
        for (;;) {
            const auto* info = reinterpret_cast<const FILE_ID_BOTH_DIR_INFO_LOCAL*>(ptr);
            const uint32_t chars = info->FileNameLength / sizeof(WCHAR);
            const wchar_t* name = info->FileName;

            bool skip = (chars == 1 && name[0] == L'.') ||
                        (chars == 2 && name[0] == L'.' && name[1] == L'.');
            if (!skip && !show_hidden && (info->FileAttributes & FILE_ATTRIBUTE_HIDDEN)) {
                skip = true;
            }

            if (!skip && chars <= 0xFFFF) {
                uint32_t off = static_cast<uint32_t>(out.arena.size());
                out.arena.insert(out.arena.end(), name, name + chars);
                out.arena.push_back(L'\0');

                uint16_t len16 = static_cast<uint16_t>(chars);
                uint16_t ext_off = find_extension_offset(name, len16, info->FileAttributes);
                std::wstring_view ext_sv = (ext_off < len16) ? std::wstring_view(name + ext_off, len16 - ext_off) : std::wstring_view{};

                FileEntry e{};
                e.name_offset = off;
                e.name_len = len16;
                e.ext_offset = ext_off;
                e.attributes = info->FileAttributes;
                e.icon_index = -1;
                e.size = (info->FileAttributes & FILE_ATTRIBUTE_DIRECTORY) ? 0ULL : static_cast<uint64_t>(info->EndOfFile.QuadPart);
                e.last_write = info->LastWriteTime.QuadPart;
                e.creation_time = info->CreationTime.QuadPart;
                e.type_id = 0;
                e.dir_offset = DIR_OFFSET_LOCAL;
                e.dir_len = 0;
                e.flags = has_unique_file_icon(ext_sv, info->FileAttributes) ? ENTRY_FLAG_UNIQUE_ICON : 0;
                out.entries.push_back(e);
            }

            if (info->NextEntryOffset == 0) break;
            ptr += info->NextEntryOffset;
        }
    }

    CloseHandle(hdir);
    out.enum_ms = qpc_now_ms() - t0;
    return true;
}

std::vector<std::wstring> nt_enumerate_subdirs(const std::wstring& dir_path, bool show_hidden) {
    std::vector<std::wstring> subdirs;
    DirectorySnapshot snap;
    if (!nt_enumerate_directory(dir_path, show_hidden, snap)) return subdirs;
    for (const auto& e : snap.entries) {
        if (e.attributes & FILE_ATTRIBUTE_DIRECTORY) {
            subdirs.emplace_back(snap.name_of(e));
        }
    }
    std::sort(subdirs.begin(), subdirs.end(), [](const std::wstring& a, const std::wstring& b) {
        return fast_natural_compare(a, b) < 0;
    });
    return subdirs;
}

double sort_and_filter_snapshot(
    DirectorySnapshot& snap,
    SortColumn col,
    bool ascending,
    std::wstring_view filter_query,
    const std::function<std::wstring_view(uint32_t)>& type_lookup
) {
    const double t0 = qpc_now_ms();
    snap.view_indices.clear();
    snap.view_indices.reserve(snap.entries.size());

    if (filter_query.empty()) {
        for (uint32_t i = 0; i < snap.entries.size(); ++i) snap.view_indices.push_back(i);
    } else {
        for (uint32_t i = 0; i < snap.entries.size(); ++i) {
            if (fast_contains_icase(snap.name_of(snap.entries[i]), filter_query)) {
                snap.view_indices.push_back(i);
            }
        }
    }

    auto cmp = [&](uint32_t ia, uint32_t ib) -> bool {
        const FileEntry& a = snap.entries[ia];
        const FileEntry& b = snap.entries[ib];
        const bool da = (a.attributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
        const bool db = (b.attributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
        if (da != db) return da; // Windows Explorer always groups folders before files.

        int res = 0;
        switch (col) {
            case SortColumn::Name:
                res = fast_natural_compare(snap.name_of(a), snap.name_of(b));
                break;
            case SortColumn::DateModified:
                if (snap.is_recycle_bin) {
                    std::wstring_view da_s = (a.dir_offset != DIR_OFFSET_LOCAL) ? std::wstring_view(snap.arena.data() + a.dir_offset, a.dir_len) : std::wstring_view{};
                    std::wstring_view db_s = (b.dir_offset != DIR_OFFSET_LOCAL) ? std::wstring_view(snap.arena.data() + b.dir_offset, b.dir_len) : std::wstring_view{};
                    res = fast_natural_compare(da_s, db_s);
                    if (res == 0) res = fast_natural_compare(snap.name_of(a), snap.name_of(b));
                } else {
                    if (a.last_write != b.last_write) res = (a.last_write < b.last_write) ? -1 : 1;
                    else res = fast_natural_compare(snap.name_of(a), snap.name_of(b));
                }
                break;
            case SortColumn::Type: {
                if (snap.is_recycle_bin) {
                    if (a.last_write != b.last_write) res = (a.last_write < b.last_write) ? -1 : 1;
                    else res = fast_natural_compare(snap.name_of(a), snap.name_of(b));
                } else {
                    auto ta = type_lookup ? type_lookup(a.type_id) : snap.ext_of(a);
                    auto tb = type_lookup ? type_lookup(b.type_id) : snap.ext_of(b);
                    res = fast_natural_compare(ta, tb);
                    if (res == 0) res = fast_natural_compare(snap.name_of(a), snap.name_of(b));
                }
                break;
            }
            case SortColumn::Size:
                if (a.size != b.size) res = (a.size < b.size) ? -1 : 1;
                else res = fast_natural_compare(snap.name_of(a), snap.name_of(b));
                break;
        }
        return ascending ? (res < 0) : (res > 0);
    };

    std::sort(snap.view_indices.begin(), snap.view_indices.end(), cmp);
    snap.sort_ms = qpc_now_ms() - t0;
    return snap.sort_ms;
}

void nt_recursive_search(
    const std::wstring& root_path,
    const std::wstring& query,
    bool show_hidden,
    const std::atomic<uint64_t>& cancel_token,
    uint64_t my_token,
    std::function<void(const std::wstring&, std::wstring_view, uint32_t, uint64_t, int64_t, int64_t)> on_match
) {
    if (query.empty()) return;
    std::deque<std::wstring> queue;
    queue.push_back(normalize_dir_path(root_path));

    const auto& api = nt_api();
    uint8_t* buf = thread_dir_buffer();
    constexpr size_t MAX_MATCHES = 10000;
    size_t match_count = 0;

    while (!queue.empty() && match_count < MAX_MATCHES) {
        if (cancel_token.load(std::memory_order_relaxed) != my_token) return;

        std::wstring cur = std::move(queue.front());
        queue.pop_front();

        std::wstring open_path = to_nt_open_path(cur);
        HANDLE hdir = CreateFileW(
            open_path.c_str(),
            FILE_LIST_DIRECTORY | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            nullptr
        );
        if (hdir == INVALID_HANDLE_VALUE) continue;

        bool first_call = true;
        for (;;) {
            if (cancel_token.load(std::memory_order_relaxed) != my_token) {
                CloseHandle(hdir);
                return;
            }
            IO_STATUS_BLOCK_LOCAL iosb{};
            NTSTATUS st = api.query_ex
                ? api.query_ex(hdir, nullptr, nullptr, nullptr, &iosb, buf, NT_DIR_BUF_SIZE,
                               FILE_ID_BOTH_DIRECTORY_INFORMATION_CLASS,
                               first_call ? SL_RESTART_SCAN_FLAG : 0, nullptr)
                : api.query(hdir, nullptr, nullptr, nullptr, &iosb, buf, NT_DIR_BUF_SIZE,
                            FILE_ID_BOTH_DIRECTORY_INFORMATION_CLASS, FALSE, nullptr,
                            first_call ? TRUE : FALSE);
            first_call = false;
            if (st < 0 || st == STATUS_NO_MORE_FILES_LOCAL) break;

            const uint8_t* ptr = buf;
            for (;;) {
                const auto* info = reinterpret_cast<const FILE_ID_BOTH_DIR_INFO_LOCAL*>(ptr);
                const uint32_t chars = info->FileNameLength / sizeof(WCHAR);
                const wchar_t* name = info->FileName;
                bool dot = (chars == 1 && name[0] == L'.') ||
                           (chars == 2 && name[0] == L'.' && name[1] == L'.');
                bool hidden_skip = !show_hidden && (info->FileAttributes & FILE_ATTRIBUTE_HIDDEN);

                if (!dot && !hidden_skip) {
                    std::wstring_view name_sv(name, chars);
                    if (fast_contains_icase(name_sv, query)) {
                        uint64_t sz = (info->FileAttributes & FILE_ATTRIBUTE_DIRECTORY)
                            ? 0ULL : static_cast<uint64_t>(info->EndOfFile.QuadPart);
                        on_match(cur, name_sv, info->FileAttributes, sz,
                                 info->LastWriteTime.QuadPart, info->CreationTime.QuadPart);
                        if (++match_count >= MAX_MATCHES) {
                            CloseHandle(hdir);
                            return;
                        }
                    }
                    // Avoid reparse loops (junctions/symlinks) during recursive descent.
                    if ((info->FileAttributes & FILE_ATTRIBUTE_DIRECTORY) &&
                        !(info->FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)) {
                        std::wstring child;
                        child.reserve(cur.size() + 1 + chars);
                        child.append(cur);
                        if (!child.empty() && child.back() != L'\\') child.push_back(L'\\');
                        child.append(name, chars);
                        queue.push_back(std::move(child));
                    }
                }
                if (info->NextEntryOffset == 0) break;
                ptr += info->NextEntryOffset;
            }
        }
        CloseHandle(hdir);
    }
}

std::vector<DriveInfo> enumerate_drives() {
    std::vector<DriveInfo> drives;
    DWORD mask = GetLogicalDrives();
    for (int i = 0; i < 26; ++i) {
        if (!(mask & (1u << i))) continue;
        DriveInfo d;
        wchar_t letter = static_cast<wchar_t>(L'A' + i);
        d.root = {letter, L':', L'\\'};
        d.drive_type = GetDriveTypeW(d.root.c_str());

        wchar_t vol[MAX_PATH] = {};
        wchar_t fs[64] = {};
        DWORD old_mode = SetErrorMode(SEM_FAILCRITICALERRORS);
        if (GetVolumeInformationW(d.root.c_str(), vol, MAX_PATH, nullptr, nullptr, nullptr, fs, 64)) {
            d.label = vol;
            d.fs_name = fs;
            d.ready = true;
        }
        ULARGE_INTEGER avail{}, total{}, free_b{};
        if (GetDiskFreeSpaceExW(d.root.c_str(), &avail, &total, &free_b)) {
            d.total_bytes = total.QuadPart;
            d.free_bytes = avail.QuadPart;
            d.ready = true;
        }
        SetErrorMode(old_mode);

        if (d.label.empty()) {
            switch (d.drive_type) {
                case DRIVE_REMOVABLE: d.label = L"Removable Disk"; break;
                case DRIVE_REMOTE:    d.label = L"Network Drive"; break;
                case DRIVE_CDROM:     d.label = L"CD Drive"; break;
                case DRIVE_RAMDISK:   d.label = L"RAM Disk"; break;
                default:              d.label = L"Local Disk"; break;
            }
        }
        d.display_name = d.label + L" (" + letter + L":)";
        drives.push_back(std::move(d));
    }
    return drives;
}

std::wstring_view format_file_size_buf(uint64_t bytes, wchar_t (&buf)[48]) noexcept {
    int n = 0;
    if (bytes < 1024ULL) {
        n = swprintf_s(buf, L"%llu B", static_cast<unsigned long long>(bytes));
    } else if (bytes < 1024ULL * 1024ULL) {
        n = swprintf_s(buf, L"%.1f KB", static_cast<double>(bytes) / 1024.0);
    } else if (bytes < 1024ULL * 1024ULL * 1024ULL) {
        n = swprintf_s(buf, L"%.2f MB", static_cast<double>(bytes) / (1024.0 * 1024.0));
    } else {
        n = swprintf_s(buf, L"%.2f GB", static_cast<double>(bytes) / (1024.0 * 1024.0 * 1024.0));
    }
    return (n > 0) ? std::wstring_view(buf, static_cast<size_t>(n)) : std::wstring_view{};
}

std::wstring_view format_file_time_buf(int64_t filetime_ticks, wchar_t (&buf)[32]) noexcept {
    if (filetime_ticks <= 0) return {};
    FILETIME ft{};
    ft.dwLowDateTime = static_cast<DWORD>(filetime_ticks & 0xFFFFFFFFULL);
    ft.dwHighDateTime = static_cast<DWORD>((static_cast<uint64_t>(filetime_ticks) >> 32) & 0xFFFFFFFFULL);
    FILETIME local_ft{};
    SYSTEMTIME st{};
    if (!FileTimeToLocalFileTime(&ft, &local_ft) || !FileTimeToSystemTime(&local_ft, &st)) return {};
    // Direct branchless ASCII formatting ("YYYY-MM-DD HH:MM"): avoids swprintf_s locale lock + format parser.
    auto put2 = [](wchar_t* p, WORD v) noexcept {
        p[0] = static_cast<wchar_t>(L'0' + (v / 10) % 10);
        p[1] = static_cast<wchar_t>(L'0' + (v % 10));
    };
    buf[0]  = static_cast<wchar_t>(L'0' + (st.wYear / 1000) % 10);
    buf[1]  = static_cast<wchar_t>(L'0' + (st.wYear / 100) % 10);
    buf[2]  = static_cast<wchar_t>(L'0' + (st.wYear / 10) % 10);
    buf[3]  = static_cast<wchar_t>(L'0' + (st.wYear % 10));
    buf[4]  = L'-';
    put2(buf + 5, st.wMonth);
    buf[7]  = L'-';
    put2(buf + 8, st.wDay);
    buf[10] = L' ';
    put2(buf + 11, st.wHour);
    buf[13] = L':';
    put2(buf + 14, st.wMinute);
    buf[16] = L'\0';
    return std::wstring_view(buf, 16);
}

std::wstring format_file_size(uint64_t bytes) {
    wchar_t buf[48];
    return std::wstring(format_file_size_buf(bytes, buf));
}

std::wstring format_file_time(int64_t filetime_ticks) {
    wchar_t buf[32];
    return std::wstring(format_file_time_buf(filetime_ticks, buf));
}

std::wstring format_win32_error(DWORD code) {
    wchar_t* msg = nullptr;
    DWORD len = FormatMessageW(
        FORMAT_MESSAGE_ALLOCATE_BUFFER | FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
        nullptr, code, 0, reinterpret_cast<LPWSTR>(&msg), 0, nullptr
    );
    std::wstring out;
    if (len > 0 && msg) {
        out.assign(msg, len);
        while (!out.empty() && (out.back() == L'\r' || out.back() == L'\n' || out.back() == L' ')) {
            out.pop_back();
        }
        LocalFree(msg);
    } else {
        out = L"System error " + std::to_wstring(code);
    }
    return out;
}

std::wstring normalize_dir_path(std::wstring_view raw) {
    std::wstring s(raw);
    for (wchar_t& c : s) {
        if (c == L'/') c = L'\\';
    }
    while (s.size() > 3 && s.back() == L'\\') {
        s.pop_back();
    }
    if (s.size() == 2 && s[1] == L':') {
        s.push_back(L'\\');
    }
    if (!s.empty() && s.size() >= 2 && s[1] == L':' && s[0] >= L'a' && s[0] <= L'z') {
        s[0] = static_cast<wchar_t>(s[0] - 32);
    }
    return s;
}

std::wstring parent_dir_path(std::wstring_view path) {
    std::wstring s = normalize_dir_path(path);
    if (s.empty()) return L"";
    if (s.size() <= 3 && s.size() >= 2 && s[1] == L':') return L""; // Root drive -> This PC
    size_t pos = s.find_last_of(L'\\');
    if (pos == std::wstring::npos) return L"";
    if (pos == 2 && s[1] == L':') return s.substr(0, 3);
    if (pos <= 1 && s.size() >= 2 && s[0] == L'\\' && s[1] == L'\\') return L"";
    return s.substr(0, pos);
}

bool parse_recycle_i_metadata(const uint8_t* data, size_t len, uint64_t& out_size, int64_t& out_del_time, std::wstring& out_orig_path) {
    out_size = 0;
    out_del_time = 0;
    out_orig_path.clear();
    if (!data || len < 28) return false;

    int64_t ver = 0;
    int64_t fsz = 0;
    int64_t dtime = 0;
    std::memcpy(&ver, data, 8);
    std::memcpy(&fsz, data + 8, 8);
    std::memcpy(&dtime, data + 16, 8);

    if (fsz < 0) fsz = 0;
    out_size = static_cast<uint64_t>(fsz);
    out_del_time = dtime;

    if (ver == 2) {
        uint32_t char_count = 0;
        std::memcpy(&char_count, data + 24, 4);
        if (char_count == 0 || char_count > 32768) return false;
        size_t avail_chars = (len - 28) / sizeof(wchar_t);
        size_t count = std::min<size_t>(char_count, avail_chars);
        const auto* wptr = reinterpret_cast<const wchar_t*>(data + 28);
        size_t actual = 0;
        while (actual < count && wptr[actual] != L'\0') ++actual;
        out_orig_path.assign(wptr, actual);
        return !out_orig_path.empty();
    }
    if (ver == 1) {
        size_t avail_chars = (len - 24) / sizeof(wchar_t);
        size_t count = std::min<size_t>(260, avail_chars);
        const auto* wptr = reinterpret_cast<const wchar_t*>(data + 24);
        size_t actual = 0;
        while (actual < count && wptr[actual] != L'\0') ++actual;
        out_orig_path.assign(wptr, actual);
        return !out_orig_path.empty();
    }
    return false;
}

static std::wstring current_user_sid_string() {
    HANDLE tok = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) return L"";
    DWORD needed = 0;
    GetTokenInformation(tok, TokenUser, nullptr, 0, &needed);
    std::wstring result;
    if (needed > 0) {
        std::vector<uint8_t> buf(needed);
        if (GetTokenInformation(tok, TokenUser, buf.data(), needed, &needed)) {
            const auto* tu = reinterpret_cast<const TOKEN_USER*>(buf.data());
            LPWSTR sid_str = nullptr;
            if (ConvertSidToStringSidW(tu->User.Sid, &sid_str) && sid_str) {
                result = sid_str;
                LocalFree(sid_str);
            }
        }
    }
    CloseHandle(tok);
    return result;
}

bool enumerate_recycle_bin(DirectorySnapshot& out) {
    const double t0 = qpc_now_ms();
    out.path = RECYCLE_BIN_PATH;
    out.entries.clear();
    out.view_indices.clear();
    out.recycle_meta.clear();
    out.arena.clear();
    out.error_code = ERROR_SUCCESS;
    out.error_message.clear();
    out.is_search_result = false;
    out.is_recycle_bin = true;

    std::wstring sid = current_user_sid_string();
    if (sid.empty()) {
        out.enum_ms = qpc_now_ms() - t0;
        return true;
    }

    DWORD mask = GetLogicalDrives();
    uint8_t header_buf[4096];

    for (int i = 0; i < 26; ++i) {
        if (!(mask & (1u << i))) continue;
        wchar_t root[4] = { static_cast<wchar_t>(L'A' + i), L':', L'\\', L'\0' };
        UINT dtype = GetDriveTypeW(root);
        if (dtype != DRIVE_FIXED && dtype != DRIVE_REMOVABLE) continue;

        std::wstring rb_dir = std::wstring(root) + L"$Recycle.Bin\\" + sid;
        DirectorySnapshot raw;
        if (!nt_enumerate_directory(rb_dir, true, raw)) continue;

        for (const auto& re : raw.entries) {
            auto rname = raw.name_of(re);
            if (rname.size() < 3 || rname[0] != L'$' || (rname[1] != L'I' && rname[1] != L'i')) continue;

            std::wstring suffix(rname.substr(2));
            std::wstring i_path = rb_dir + L"\\" + std::wstring(rname);
            std::wstring r_path = rb_dir + L"\\$R" + suffix;

            DWORD r_attrs = GetFileAttributesW(r_path.c_str());
            if (r_attrs == INVALID_FILE_ATTRIBUTES) continue; // Skip orphaned $I metadata without $R payload.

            HANDLE hf = CreateFileW(i_path.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                    nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
            if (hf == INVALID_HANDLE_VALUE) continue;
            DWORD rd = 0;
            BOOL ok_rd = ReadFile(hf, header_buf, sizeof(header_buf), &rd, nullptr);
            CloseHandle(hf);
            if (!ok_rd || rd < 28) continue;

            uint64_t fsz = 0;
            int64_t del_time = 0;
            std::wstring orig_path;
            if (!parse_recycle_i_metadata(header_buf, rd, fsz, del_time, orig_path)) continue;

            std::wstring orig_dir = parent_dir_path(orig_path);
            size_t sl = orig_path.find_last_of(L'\\');
            std::wstring orig_name = (sl != std::wstring::npos && sl + 1 < orig_path.size())
                ? orig_path.substr(sl + 1) : orig_path;

            uint32_t dir_off = static_cast<uint32_t>(out.arena.size());
            out.arena.insert(out.arena.end(), orig_dir.begin(), orig_dir.end());
            out.arena.push_back(L'\0');

            uint32_t name_off = static_cast<uint32_t>(out.arena.size());
            out.arena.insert(out.arena.end(), orig_name.begin(), orig_name.end());
            out.arena.push_back(L'\0');

            uint16_t len16 = static_cast<uint16_t>(std::min<size_t>(orig_name.size(), 0xFFFF));
            uint16_t ext_off = len16;
            if (!(r_attrs & FILE_ATTRIBUTE_DIRECTORY)) {
                size_t dot = orig_name.find_last_of(L'.');
                if (dot != std::wstring::npos && dot > 0 && dot < len16) ext_off = static_cast<uint16_t>(dot);
            }

            FileEntry e{};
            e.name_offset = name_off;
            e.name_len = len16;
            e.ext_offset = ext_off;
            e.attributes = r_attrs;
            e.icon_index = -1;
            e.size = fsz;
            e.last_write = del_time;
            e.creation_time = re.creation_time;
            e.dir_offset = dir_off;
            e.dir_len = static_cast<uint16_t>(std::min<size_t>(orig_dir.size(), 0xFFFF));
            out.entries.push_back(e);
            out.recycle_meta.push_back({ std::move(r_path), std::move(i_path), std::move(orig_path) });
        }
    }

    out.view_indices.resize(out.entries.size());
    for (size_t i = 0; i < out.entries.size(); ++i) out.view_indices[i] = static_cast<uint32_t>(i);
    out.enum_ms = qpc_now_ms() - t0;
    return true;
}
