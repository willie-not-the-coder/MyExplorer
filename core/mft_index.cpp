#include "mft_index.hpp"
#include "nt_enum.hpp"
#include "shell_bridge.hpp"

#include <emmintrin.h>
#include <winioctl.h>
#include <algorithm>
#include <cstring>
#include <memory>

namespace {

constexpr uint8_t MFT_FLAG_DIR     = 0x01;
constexpr uint8_t MFT_FLAG_HIDDEN  = 0x02;
constexpr uint8_t MFT_FLAG_DELETED = 0x04;
constexpr uint32_t DIR_IDX_ROOT    = 0x1FFFFFFFu;
constexpr uint32_t DIR_IDX_MISSING = 0x1FFFFFFEu;

inline uint16_t arena_name_len(const char* arena, uint32_t name_off) noexcept {
    uint8_t b = static_cast<uint8_t>(arena[name_off - 1]);
    if (b != 0xFFu) return b;
    return static_cast<uint16_t>(
        static_cast<uint8_t>(arena[name_off - 3]) |
        (static_cast<uint16_t>(static_cast<uint8_t>(arena[name_off - 2])) << 8)
    );
}

constexpr auto make_lower_table() {
    struct Table { uint8_t lut[256]; } t{};
    for (int i = 0; i < 256; ++i) {
        t.lut[i] = (i >= 'A' && i <= 'Z') ? static_cast<uint8_t>(i + 32) : static_cast<uint8_t>(i);
    }
    return t;
}
constexpr auto kLowerLut = make_lower_table();

inline bool is_ascii_letter_lower(char c) noexcept {
    return c >= 'a' && c <= 'z';
}

inline bool eq_icase_bytes(const char* a, const char* b_low, size_t len) noexcept {
    for (size_t i = 0; i < len; ++i) {
        if (kLowerLut.lut[static_cast<uint8_t>(a[i])] != static_cast<uint8_t>(b_low[i])) return false;
    }
    return true;
}

inline bool contains_icase_bytes(const char* hay, uint16_t hay_len, const char* needle_low, size_t nlen) noexcept {
    if (nlen == 0) return true;
    if (nlen > hay_len) return false;
    const uint8_t first = static_cast<uint8_t>(needle_low[0]);
    const size_t limit = static_cast<size_t>(hay_len) - nlen;
    for (size_t i = 0; i <= limit; ++i) {
        if (kLowerLut.lut[static_cast<uint8_t>(hay[i])] == first &&
            eq_icase_bytes(hay + i + 1, needle_low + 1, nlen - 1)) {
            return true;
        }
    }
    return false;
}

inline uint32_t append_utf16_as_utf8(std::vector<char>& arena, const wchar_t* src, uint32_t wchars, uint16_t& out_len) {
    bool ascii = true;
    for (uint32_t i = 0; i < wchars; ++i) {
        if (src[i] >= 0x80) { ascii = false; break; }
    }
    uint16_t len = 0;
    if (ascii) {
        len = static_cast<uint16_t>(std::min<uint32_t>(wchars, 0xFFFE));
    } else {
        int need = WideCharToMultiByte(CP_UTF8, 0, src, static_cast<int>(wchars), nullptr, 0, nullptr, nullptr);
        if (need <= 0 || need > 0xFFFE) {
            out_len = 0;
            return static_cast<uint32_t>(arena.size());
        }
        len = static_cast<uint16_t>(need);
    }

    // Store inline 1-byte length prefix right before name bytes (0 extra bytes vs null terminator).
    const size_t prefix_bytes = (len < 255u) ? 1u : 3u;
    const size_t base = arena.size();
    arena.resize(base + prefix_bytes + len);
    if (len < 255u) {
        arena[base] = static_cast<char>(static_cast<uint8_t>(len));
    } else {
        arena[base]     = static_cast<char>(static_cast<uint8_t>(len & 0xFFu));
        arena[base + 1] = static_cast<char>(static_cast<uint8_t>(len >> 8));
        arena[base + 2] = static_cast<char>(0xFFu);
    }
    const uint32_t name_off = static_cast<uint32_t>(base + prefix_bytes);
    char* dst = arena.data() + name_off;
    if (ascii) {
        for (uint16_t i = 0; i < len; ++i) dst[i] = static_cast<char>(src[i]);
    } else {
        WideCharToMultiByte(CP_UTF8, 0, src, static_cast<int>(wchars), dst, len, nullptr, nullptr);
    }
    out_len = len;
    return name_off;
}

std::wstring utf8_to_wide(const char* s, size_t len) {
    if (len == 0) return {};
    bool ascii = true;
    for (size_t i = 0; i < len; ++i) {
        if (static_cast<unsigned char>(s[i]) >= 0x80) { ascii = false; break; }
    }
    if (ascii) {
        std::wstring out(len, L'\0');
        for (size_t i = 0; i < len; ++i) out[i] = static_cast<wchar_t>(static_cast<unsigned char>(s[i]));
        return out;
    }
    int need = MultiByteToWideChar(CP_UTF8, 0, s, static_cast<int>(len), nullptr, 0);
    if (need <= 0) return {};
    std::wstring out(need, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s, static_cast<int>(len), out.data(), need);
    return out;
}

std::string wide_to_utf8_lower(std::wstring_view w) {
    if (w.empty()) return {};
    int need = WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), nullptr, 0, nullptr, nullptr);
    if (need <= 0) return {};
    std::string out(need, '\0');
    WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), out.data(), need, nullptr, nullptr);
    for (char& c : out) c = static_cast<char>(kLowerLut.lut[static_cast<uint8_t>(c)]);
    return out;
}

std::vector<std::string> split_query_tokens(const std::string& q_low) {
    std::vector<std::string> tokens;
    size_t i = 0, n = q_low.size();
    while (i < n) {
        while (i < n && q_low[i] == ' ') ++i;
        size_t start = i;
        while (i < n && q_low[i] != ' ') ++i;
        if (i > start) tokens.push_back(q_low.substr(start, i - start));
    }
    return tokens;
}

uint64_t get_root_frn(wchar_t drive_letter) {
    wchar_t root[4] = { drive_letter, L':', L'\\', L'\0' };
    HANDLE h = CreateFileW(root, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                           nullptr, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, nullptr);
    if (h == INVALID_HANDLE_VALUE) return 5;
    BY_HANDLE_FILE_INFORMATION info{};
    uint64_t frn = 5;
    if (GetFileInformationByHandle(h, &info)) {
        frn = (static_cast<uint64_t>(info.nFileIndexHigh) << 32) | info.nFileIndexLow;
    }
    CloseHandle(h);
    return frn;
}

std::vector<wchar_t> list_ntfs_fixed_drives() {
    // Note: This function lists drives for NTFS MFT indexing.
    // For general drive enumeration (including FAT32/exFAT removable), see enumerate_drives() in nt_enum.cpp.
    std::vector<wchar_t> out;
    DWORD mask = GetLogicalDrives();
    DWORD old_err = SetErrorMode(SEM_FAILCRITICALERRORS);
    for (int i = 0; i < 26; ++i) {
        if (!(mask & (1u << i))) continue;
        wchar_t letter = static_cast<wchar_t>(L'A' + i);
        wchar_t root[4] = { letter, L':', L'\\', L'\0' };
        UINT dtype = GetDriveTypeW(root);
        if (dtype != DRIVE_FIXED && dtype != DRIVE_REMOVABLE) continue;
        // Include all fixed/removable drives for MFT indexing; filesystem check done during indexing
        out.push_back(letter);
    }
    SetErrorMode(old_err);
    return out;
}

inline uint32_t lookup_frn_dir(const std::vector<std::pair<uint64_t, uint32_t>>& sorted_map, uint64_t frn) noexcept {
    auto it = std::lower_bound(sorted_map.begin(), sorted_map.end(), frn,
                               [](const std::pair<uint64_t, uint32_t>& kv, uint64_t key) { return kv.first < key; });
    return (it != sorted_map.end() && it->first == frn) ? it->second : DIR_IDX_ROOT;
}

} // namespace

NtfsMftIndex::NtfsMftIndex() = default;

NtfsMftIndex::~NtfsMftIndex() {
    shutdown();
}

void NtfsMftIndex::start_background_build(HWND notify_hwnd) {
    notify_hwnd_ = notify_hwnd;
    if (ready_.load(std::memory_order_acquire)) return;
    if (building_.exchange(true)) return;
    if (build_thread_.joinable()) build_thread_.join();
    stop_.store(false);
    build_thread_ = std::thread([this]() {
        set_current_thread_eco_qos();
        build_sync();
        if (!stop_.load(std::memory_order_relaxed) && notify_hwnd_) {
            PostMessageW(notify_hwnd_, WM_APP_MFT_READY, 0, 0);
        }
    });
}

void NtfsMftIndex::release_memory() {
    if (building_.load(std::memory_order_acquire)) return;
    if (!ready_.exchange(false, std::memory_order_acq_rel)) return;
    AcquireSRWLockExclusive(&lock_);
    std::vector<VolumeIndex>().swap(volumes_);
    ReleaseSRWLockExclusive(&lock_);
    total_entries_.store(0, std::memory_order_relaxed);
    available_.store(false, std::memory_order_release);
}

void NtfsMftIndex::shutdown() {
    stop_.store(true);
    if (build_thread_.joinable()) build_thread_.join();
    AcquireSRWLockExclusive(&lock_);
    std::vector<VolumeIndex>().swap(volumes_);
    ReleaseSRWLockExclusive(&lock_);
    ready_.store(false, std::memory_order_release);
    building_.store(false, std::memory_order_release);
}

bool NtfsMftIndex::index_single_volume(wchar_t drive_letter, VolumeIndex& vol) {
    wchar_t dev_path[8] = { L'\\', L'\\', L'.', L'\\', drive_letter, L':', L'\0' };
    HANDLE hvol = CreateFileW(
        dev_path,
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        nullptr,
        OPEN_EXISTING,
        0,
        nullptr
    );
    if (hvol == INVALID_HANDLE_VALUE) return false;

    USN_JOURNAL_DATA jdata{};
    DWORD br = 0;
    int64_t high_usn = INT64_MAX;
    if (DeviceIoControl(hvol, FSCTL_QUERY_USN_JOURNAL, nullptr, 0, &jdata, sizeof(jdata), &br, nullptr)) {
        vol.journal_id = jdata.UsnJournalID;
        vol.next_usn = jdata.NextUsn;
        high_usn = jdata.NextUsn;
    }

    vol.drive_letter = drive_letter;
    vol.root_utf8 = { static_cast<char>(drive_letter), ':' };
    vol.root_frn = get_root_frn(drive_letter);

    struct RawRec {
        uint64_t frn;
        uint64_t parent_frn;
        uint32_t name_off;
        uint16_t name_len;
        uint8_t  flags;
    };

    std::vector<RawRec> raw;
    raw.reserve(250000);
    vol.name_arena.reserve(8 * 1024 * 1024);

    // 1 MB buffer minimizes kernel transitions when enumerating the entire NTFS MFT.
    constexpr DWORD BUF_SIZE = 1024 * 1024;
    std::unique_ptr<uint8_t[]> buf(new uint8_t[BUF_SIZE]);

    MFT_ENUM_DATA med{};
    med.StartFileReferenceNumber = 0;
    med.LowUsn = 0;
    med.HighUsn = high_usn;

    while (!stop_.load(std::memory_order_relaxed)) {
        DWORD bytes = 0;
        if (!DeviceIoControl(hvol, FSCTL_ENUM_USN_DATA, &med, sizeof(med), buf.get(), BUF_SIZE, &bytes, nullptr)) {
            break;
        }
        if (bytes <= sizeof(USN)) break;

        uint64_t next_start = 0;
        memcpy(&next_start, buf.get(), sizeof(uint64_t));

        DWORD off = sizeof(USN);
        while (off + sizeof(USN_RECORD) <= bytes) {
            const auto* rec = reinterpret_cast<const USN_RECORD*>(buf.get() + off);
            if (rec->RecordLength == 0 || off + rec->RecordLength > bytes) break;

            if (rec->MajorVersion == 2 && rec->FileNameLength > 0) {
                const wchar_t* wname = reinterpret_cast<const wchar_t*>(
                    reinterpret_cast<const uint8_t*>(rec) + rec->FileNameOffset);
                uint32_t wchars = rec->FileNameLength / sizeof(WCHAR);

                if (!(wchars > 0 && wname[0] == L'$')) {
                    uint16_t u8_len = 0;
                    uint32_t name_off = append_utf16_as_utf8(vol.name_arena, wname, wchars, u8_len);
                    if (u8_len > 0) {
                        uint8_t fl = 0;
                        if (rec->FileAttributes & FILE_ATTRIBUTE_DIRECTORY) fl |= MFT_FLAG_DIR;
                        if (rec->FileAttributes & FILE_ATTRIBUTE_HIDDEN)    fl |= MFT_FLAG_HIDDEN;
                        raw.push_back({ rec->FileReferenceNumber, rec->ParentFileReferenceNumber, name_off, u8_len, fl });
                    }
                }
            }
            off += rec->RecordLength;
        }
        med.StartFileReferenceNumber = next_start;
    }

    CloseHandle(hvol);
    if (stop_.load(std::memory_order_relaxed)) return false;

    // Pad 16 trailing zero bytes so SSE2 unaligned 16-byte loads near the end never read out of bounds.
    vol.name_arena.resize(vol.name_arena.size() + 16, '\0');
    vol.name_arena.shrink_to_fit();

    // Pass 1: build flat sorted (frn -> dir_idx) vector with zero per-node heap overhead.
    vol.dirs.clear();
    vol.frn_to_dir.clear();
    vol.dirs.reserve(raw.size() / 6 + 64);
    vol.frn_to_dir.reserve(raw.size() / 6 + 64);

    for (const auto& r : raw) {
        if (r.flags & MFT_FLAG_DIR) {
            uint32_t did = static_cast<uint32_t>(vol.dirs.size());
            vol.frn_to_dir.emplace_back(r.frn, did);
            vol.dirs.push_back({ r.name_off, DIR_IDX_ROOT });
        }
    }
    std::sort(vol.frn_to_dir.begin(), vol.frn_to_dir.end(),
              [](const auto& a, const auto& b) { return a.first < b.first; });
    vol.dirs.shrink_to_fit();
    vol.frn_to_dir.shrink_to_fit();

    // Pass 2: resolve parent_dir_idx for all directories and 8-byte bit-packed file entries.
    auto resolve_parent = [&](uint64_t pfrn) -> uint32_t {
        if (pfrn == vol.root_frn || (pfrn & 0x0000FFFFFFFFFFFFULL) == 5ULL) return DIR_IDX_ROOT;
        return lookup_frn_dir(vol.frn_to_dir, pfrn);
    };

    vol.entries.clear();
    vol.entries.reserve(raw.size());
    for (const auto& r : raw) {
        uint32_t pdir = resolve_parent(r.parent_frn);
        if (r.flags & MFT_FLAG_DIR) {
            uint32_t did = lookup_frn_dir(vol.frn_to_dir, r.frn);
            if (did != DIR_IDX_ROOT) vol.dirs[did].parent_dir_idx = pdir;
        }
        vol.entries.push_back(CompactEntry::make(r.name_off, pdir, r.flags));
    }
    vol.entries.shrink_to_fit();
    return true;
}

bool NtfsMftIndex::build_sync() {
    const double t0 = qpc_now_ms();
    auto drives = list_ntfs_fixed_drives();
    if (drives.empty()) {
        building_.store(false);
        return false;
    }

    std::vector<VolumeIndex> built(drives.size());
    std::vector<uint8_t> ok_flags(drives.size(), 0);
    std::vector<std::thread> workers;
    workers.reserve(drives.size());

    for (size_t i = 0; i < drives.size(); ++i) {
        workers.emplace_back([this, drv = drives[i], &built, &ok_flags, i]() {
            if (index_single_volume(drv, built[i])) ok_flags[i] = 1;
        });
    }
    for (auto& th : workers) th.join();

    if (stop_.load(std::memory_order_relaxed)) {
        building_.store(false);
        return false;
    }

    std::vector<VolumeIndex> valid;
    size_t total = 0;
    for (size_t i = 0; i < built.size(); ++i) {
        if (ok_flags[i]) {
            total += built[i].entries.size();
            valid.push_back(std::move(built[i]));
        }
    }

    AcquireSRWLockExclusive(&lock_);
    volumes_ = std::move(valid);
    last_sync_tick_ = GetTickCount64();
    ReleaseSRWLockExclusive(&lock_);

    total_entries_.store(total, std::memory_order_relaxed);
    build_ms_.store(qpc_now_ms() - t0, std::memory_order_relaxed);
    bool any = total > 0;
    available_.store(any, std::memory_order_release);
    ready_.store(any, std::memory_order_release);
    building_.store(false, std::memory_order_release);
    return any;
}

void NtfsMftIndex::sync_usn_deltas() {
    if (!ready_.load(std::memory_order_acquire)) return;
    ULONGLONG now = GetTickCount64();
    if (now - last_sync_tick_ < 3000) return;

    AcquireSRWLockExclusive(&lock_);
    if (now - last_sync_tick_ < 3000) {
        ReleaseSRWLockExclusive(&lock_);
        return;
    }
    last_sync_tick_ = now;

    constexpr DWORD BUF_SIZE = 64 * 1024;
    std::unique_ptr<uint8_t[]> buf(new uint8_t[BUF_SIZE]);

    for (auto& vol : volumes_) {
        if (vol.journal_id == 0) continue;
        wchar_t dev_path[8] = { L'\\', L'\\', L'.', L'\\', vol.drive_letter, L':', L'\0' };
        HANDLE hvol = CreateFileW(dev_path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                                  nullptr, OPEN_EXISTING, 0, nullptr);
        if (hvol == INVALID_HANDLE_VALUE) continue;

        READ_USN_JOURNAL_DATA rjd{};
        rjd.StartUsn = vol.next_usn;
        rjd.ReasonMask = USN_REASON_FILE_CREATE | USN_REASON_RENAME_NEW_NAME;
        rjd.UsnJournalID = vol.journal_id;

        bool dir_map_dirty = false;
        // Strip the 16-byte SSE2 padding before appending new names, then re-pad after.
        size_t orig_size = vol.name_arena.size();
        if (orig_size >= 16) vol.name_arena.resize(orig_size - 16);

        for (int loops = 0; loops < 8; ++loops) {
            DWORD bytes = 0;
            if (!DeviceIoControl(hvol, FSCTL_READ_USN_JOURNAL, &rjd, sizeof(rjd), buf.get(), BUF_SIZE, &bytes, nullptr)) {
                break;
            }
            if (bytes <= sizeof(USN)) break;

            int64_t next_u = 0;
            memcpy(&next_u, buf.get(), sizeof(int64_t));
            vol.next_usn = next_u;
            rjd.StartUsn = next_u;

            DWORD off = sizeof(USN);
            while (off + sizeof(USN_RECORD) <= bytes) {
                const auto* rec = reinterpret_cast<const USN_RECORD*>(buf.get() + off);
                if (rec->RecordLength == 0 || off + rec->RecordLength > bytes) break;

                if (rec->MajorVersion == 2 && rec->FileNameLength > 0 &&
                    (rec->Reason & (USN_REASON_FILE_CREATE | USN_REASON_RENAME_NEW_NAME))) {
                    const wchar_t* wname = reinterpret_cast<const wchar_t*>(
                        reinterpret_cast<const uint8_t*>(rec) + rec->FileNameOffset);
                    uint32_t wchars = rec->FileNameLength / sizeof(WCHAR);
                    if (!(wchars > 0 && wname[0] == L'$')) {
                        uint16_t u8_len = 0;
                        uint32_t name_off = append_utf16_as_utf8(vol.name_arena, wname, wchars, u8_len);
                        if (u8_len > 0) {
                            uint32_t pdir = lookup_frn_dir(vol.frn_to_dir, rec->ParentFileReferenceNumber);
                            uint8_t fl = 0;
                            if (rec->FileAttributes & FILE_ATTRIBUTE_DIRECTORY) fl |= MFT_FLAG_DIR;
                            if (rec->FileAttributes & FILE_ATTRIBUTE_HIDDEN)    fl |= MFT_FLAG_HIDDEN;
                            vol.entries.push_back(CompactEntry::make(name_off, pdir, fl));
                            if (fl & MFT_FLAG_DIR) {
                                uint32_t did = static_cast<uint32_t>(vol.dirs.size());
                                vol.dirs.push_back({ name_off, pdir });
                                vol.frn_to_dir.emplace_back(rec->FileReferenceNumber, did);
                                dir_map_dirty = true;
                            }
                        }
                    }
                }
                off += rec->RecordLength;
            }
        }
        vol.name_arena.resize(vol.name_arena.size() + 16, '\0');
        if (dir_map_dirty) {
            std::sort(vol.frn_to_dir.begin(), vol.frn_to_dir.end(),
                      [](const auto& a, const auto& b) { return a.first < b.first; });
        }
        CloseHandle(hvol);
    }

    ReleaseSRWLockExclusive(&lock_);
}

std::wstring NtfsMftIndex::reconstruct_dir_path(const VolumeIndex& vol, uint32_t dir_idx) const {
    if (dir_idx == DIR_IDX_ROOT || dir_idx >= vol.dirs.size()) {
        return std::wstring{ vol.drive_letter, L':', L'\\' };
    }
    uint32_t chain[64];
    int depth = 0;
    uint32_t cur = dir_idx;
    while (cur != DIR_IDX_ROOT && cur < vol.dirs.size() && depth < 64) {
        chain[depth++] = cur;
        cur = vol.dirs[cur].parent_dir_idx;
    }

    const char* arena = vol.name_arena.data();
    size_t total_u8 = 2;
    for (int i = 0; i < depth; ++i) total_u8 += 1 + arena_name_len(arena, vol.dirs[chain[i]].name_off);

    std::string path_u8;
    path_u8.reserve(total_u8);
    path_u8.push_back(static_cast<char>(vol.drive_letter));
    path_u8.push_back(':');
    for (int i = depth - 1; i >= 0; --i) {
        const auto& dn = vol.dirs[chain[i]];
        uint16_t dlen = arena_name_len(arena, dn.name_off);
        path_u8.push_back('\\');
        path_u8.append(arena + dn.name_off, dlen);
    }
    return utf8_to_wide(path_u8.data(), path_u8.size());
}

uint32_t NtfsMftIndex::find_scope_dir_idx(const VolumeIndex& vol, std::wstring_view scope_path) const {
    std::wstring norm = normalize_dir_path(scope_path);
    if (norm.size() <= 3) return DIR_IDX_ROOT;

    HANDLE h = CreateFileW(norm.c_str(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                           nullptr, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, nullptr);
    if (h == INVALID_HANDLE_VALUE) return DIR_IDX_MISSING;
    BY_HANDLE_FILE_INFORMATION info{};
    bool ok = GetFileInformationByHandle(h, &info) != FALSE;
    CloseHandle(h);
    if (!ok) return DIR_IDX_MISSING;

    uint64_t frn = (static_cast<uint64_t>(info.nFileIndexHigh) << 32) | info.nFileIndexLow;
    uint32_t did = lookup_frn_dir(vol.frn_to_dir, frn);
    return (did != DIR_IDX_ROOT) ? did : DIR_IDX_MISSING;
}

bool NtfsMftIndex::dir_is_under_scope(const VolumeIndex& vol, uint32_t dir_idx, uint32_t scope_dir_idx,
                                      std::vector<int8_t>& memo) const {
    if (scope_dir_idx == DIR_IDX_ROOT) return true;
    if (dir_idx == DIR_IDX_ROOT || dir_idx >= vol.dirs.size()) return false;
    if (dir_idx == scope_dir_idx) return true;
    if (memo[dir_idx] != -1) return memo[dir_idx] == 1;

    uint32_t path_stack[64];
    int depth = 0;
    uint32_t cur = dir_idx;
    bool matched = false;
    while (cur != DIR_IDX_ROOT && cur < vol.dirs.size() && depth < 64) {
        if (cur == scope_dir_idx) { matched = true; break; }
        if (memo[cur] != -1) { matched = (memo[cur] == 1); break; }
        path_stack[depth++] = cur;
        cur = vol.dirs[cur].parent_dir_idx;
    }
    int8_t val = matched ? 1 : 0;
    for (int i = 0; i < depth; ++i) memo[path_stack[i]] = val;
    return matched;
}

MftSearchReport NtfsMftIndex::search(std::wstring_view query, std::wstring_view scope_path, bool show_hidden, size_t max_hits) {
    MftSearchReport rep;
    const double t0 = qpc_now_ms();
    std::string q_low = wide_to_utf8_lower(query);
    auto tokens = split_query_tokens(q_low);
    if (tokens.empty()) return rep;

    size_t primary_tok = 0;
    for (size_t i = 1; i < tokens.size(); ++i) {
        if (tokens[i].size() > tokens[primary_tok].size()) primary_tok = i;
    }

    sync_usn_deltas();

    AcquireSRWLockShared(&lock_);
    if (volumes_.empty()) {
        ReleaseSRWLockShared(&lock_);
        return rep;
    }

    wchar_t scope_drive = 0;
    if (scope_path.size() >= 2 && scope_path[1] == L':') {
        scope_drive = (scope_path[0] >= L'a' && scope_path[0] <= L'z')
            ? static_cast<wchar_t>(scope_path[0] - 32) : scope_path[0];
    }

    struct RawHit {
        size_t vol_idx;
        uint32_t entry_idx;
        uint8_t rank;
    };

    const char* p_str = tokens[primary_tok].data();
    const size_t p_len = tokens[primary_tok].size();

    std::vector<RawHit> all_hits;
    all_hits.reserve(std::min<size_t>(max_hits * 2, 8192));
    size_t total_matches = 0;

    for (size_t vi = 0; vi < volumes_.size(); ++vi) {
        const auto& vol = volumes_[vi];
        if (scope_drive != 0 && vol.drive_letter != scope_drive) continue;
        if (vol.entries.empty() || vol.name_arena.size() <= 16) continue;

        uint32_t scope_dir = DIR_IDX_ROOT;
        std::vector<int8_t> scope_memo;
        bool has_sub_scope = false;
        if (!scope_path.empty() && scope_path.size() > 3) {
            scope_dir = find_scope_dir_idx(vol, scope_path);
            if (scope_dir == DIR_IDX_MISSING) continue;
            has_sub_scope = (scope_dir != DIR_IDX_ROOT);
            if (has_sub_scope) scope_memo.assign(vol.dirs.size(), -1);
        }

        const size_t n = vol.entries.size();
        const size_t data_bytes = vol.name_arena.size() - 16;

        // Build contiguous entry-offset view once on stack? No, binary search directly via entries[i].name_off.
        // Fast inline SSE2 2-byte scan directly on vol.name_arena using 4 parallel threads.
        const unsigned nthreads = (data_bytes > 2 * 1024 * 1024) ? 4u : 1u;
        std::vector<std::vector<uint32_t>> part_cands(nthreads);

        // Inline helper avoiding extra allocation: binary search CompactEntry::name_off directly.
        auto scan_slice = [&](unsigned t, size_t lo_b, size_t hi_b) {
            auto& out = part_cands[t];
            out.reserve(512);
            const char* arena = vol.name_arena.data();
            const CompactEntry* entries = vol.entries.data();

            const char c0 = p_str[0];
            const bool c0_alpha = is_ascii_letter_lower(c0);
            const __m128i v_c0 = _mm_set1_epi8(c0);
            const __m128i v_c0_mask = _mm_set1_epi8(c0_alpha ? 0x20 : 0x00);

            const bool two_byte = (p_len >= 2);
            const char c1 = two_byte ? p_str[1] : '\0';
            const bool c1_alpha = two_byte && is_ascii_letter_lower(c1);
            const __m128i v_c1 = _mm_set1_epi8(c1);
            const __m128i v_c1_mask = _mm_set1_epi8(c1_alpha ? 0x20 : 0x00);

            uint32_t last_pushed = 0xFFFFFFFFu;
            size_t hint = 0;

            auto record_pos = [&](size_t mp) {
                uint32_t pos32 = static_cast<uint32_t>(mp);
                if (hint < n && entries[hint].name_off <= pos32) {
                    if (hint + 1 < n && entries[hint + 1].name_off <= pos32) {
                        size_t lo = hint, hi = n;
                        while (lo < hi) {
                            size_t mid = (lo + hi) >> 1;
                            if (entries[mid].name_off <= pos32) lo = mid + 1;
                            else hi = mid;
                        }
                        hint = lo - 1;
                    }
                } else {
                    size_t lo = 0, hi = n;
                    while (lo < hi) {
                        size_t mid = (lo + hi) >> 1;
                        if (entries[mid].name_off <= pos32) lo = mid + 1;
                        else hi = mid;
                    }
                    if (lo == 0) return;
                    hint = lo - 1;
                }
                uint32_t eid = static_cast<uint32_t>(hint);
                if (eid == last_pushed) return;
                const auto& e = entries[eid];
                const uint8_t eflags = e.flags();
                if (eflags & MFT_FLAG_DELETED) return;
                if (!show_hidden && (eflags & MFT_FLAG_HIDDEN)) return;
                const uint16_t elen = arena_name_len(arena, e.name_off);
                if (mp < e.name_off || mp + p_len > static_cast<size_t>(e.name_off) + elen) return;
                if (p_len > 2 && !eq_icase_bytes(arena + mp + 2, p_str + 2, p_len - 2)) return;
                if (tokens.size() > 1) {
                    const char* nm = arena + e.name_off;
                    for (size_t k = 0; k < tokens.size(); ++k) {
                        if (k == primary_tok) continue;
                        if (!contains_icase_bytes(nm, elen, tokens[k].data(), tokens[k].size())) return;
                    }
                }
                out.push_back(eid);
                last_pushed = eid;
            };

            size_t pos = lo_b;
            const size_t vec_end = (hi_b > 16) ? (hi_b - 16) : lo_b;
            while (pos < vec_end) {
                __m128i b0 = _mm_loadu_si128(reinterpret_cast<const __m128i*>(arena + pos));
                int bits = _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_or_si128(b0, v_c0_mask), v_c0));
                if (bits && two_byte) {
                    __m128i b1 = _mm_loadu_si128(reinterpret_cast<const __m128i*>(arena + pos + 1));
                    bits &= _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_or_si128(b1, v_c1_mask), v_c1));
                }
                while (bits) {
                    int bit = __builtin_ctz(static_cast<unsigned>(bits));
                    bits &= (bits - 1);
                    size_t mp = pos + static_cast<size_t>(bit);
                    if (c0_alpha && !is_ascii_letter_lower(static_cast<char>(arena[mp] | 0x20))) continue;
                    if (two_byte && c1_alpha && !is_ascii_letter_lower(static_cast<char>(arena[mp + 1] | 0x20))) continue;
                    record_pos(mp);
                }
                pos += 16;
            }
            while (pos + p_len <= hi_b) {
                if (kLowerLut.lut[static_cast<uint8_t>(arena[pos])] == static_cast<uint8_t>(c0) &&
                    (!two_byte || kLowerLut.lut[static_cast<uint8_t>(arena[pos + 1])] == static_cast<uint8_t>(c1))) {
                    record_pos(pos);
                }
                ++pos;
            }
        };

        if (nthreads > 1) {
            std::vector<std::thread> threads;
            threads.reserve(nthreads);
            const size_t chunk = (data_bytes + nthreads - 1) / nthreads;
            for (unsigned t = 0; t < nthreads; ++t) {
                size_t lo_b = t * chunk;
                size_t hi_b = std::min(data_bytes, lo_b + chunk);
                threads.emplace_back([&, t, lo_b, hi_b]() { scan_slice(t, lo_b, hi_b); });
            }
            for (auto& th : threads) th.join();
        } else {
            scan_slice(0, 0, data_bytes);
        }

        const char* arena = vol.name_arena.data();
        const CompactEntry* entries = vol.entries.data();
        uint32_t prev_eid = 0xFFFFFFFFu;
        for (unsigned t = 0; t < nthreads; ++t) {
            for (uint32_t idx : part_cands[t]) {
                if (idx == prev_eid) continue;
                prev_eid = idx;
                const auto& e = entries[idx];
                const uint32_t pdir = e.parent_dir_idx();
                if (has_sub_scope && !dir_is_under_scope(vol, pdir, scope_dir, scope_memo)) continue;
                ++total_matches;
                if (all_hits.size() < max_hits * 2) {
                    const uint16_t elen = arena_name_len(arena, e.name_off);
                    bool direct_child = has_sub_scope && (pdir == scope_dir);
                    bool prefix = (elen >= p_len && eq_icase_bytes(arena + e.name_off, p_str, p_len));
                    uint8_t rk = direct_child ? 0 : (prefix ? 1 : ((e.flags() & MFT_FLAG_DIR) ? 2 : 3));
                    all_hits.push_back({ vi, idx, rk });
                }
            }
        }
    }

    if (all_hits.size() > max_hits) {
        std::nth_element(all_hits.begin(), all_hits.begin() + max_hits, all_hits.end(),
                         [](const RawHit& a, const RawHit& b) { return a.rank < b.rank; });
        all_hits.resize(max_hits);
    }

    rep.hits.reserve(all_hits.size());
    for (const auto& h : all_hits) {
        const auto& vol = volumes_[h.vol_idx];
        const auto& e = vol.entries[h.entry_idx];
        const uint16_t elen = arena_name_len(vol.name_arena.data(), e.name_off);
        const uint8_t eflags = e.flags();
        MftSearchHit out;
        out.parent_dir = reconstruct_dir_path(vol, e.parent_dir_idx());
        out.name = utf8_to_wide(vol.name_arena.data() + e.name_off, elen);
        out.is_dir = (eflags & MFT_FLAG_DIR) != 0;
        out.is_hidden = (eflags & MFT_FLAG_HIDDEN) != 0;
        rep.hits.push_back(std::move(out));
    }

    ReleaseSRWLockShared(&lock_);
    rep.total_matches = total_matches;
    rep.query_ms = qpc_now_ms() - t0;
    return rep;
}
