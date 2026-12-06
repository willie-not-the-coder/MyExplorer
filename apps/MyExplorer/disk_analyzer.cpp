#include "disk_analyzer.hpp"
#include "liquid_math.hpp"
#include "nt_enum.hpp"
#include "shell_bridge.hpp"

#include <winioctl.h>

#include <algorithm>
#include <cmath>
#include <cstring>
#include <cwctype>
#include <deque>
#include <mutex>
#include <unordered_map>

namespace {

// Undocumented ntdll types for fast parallel directory fallback scan.
struct DA_UNICODE_STRING { USHORT Length; USHORT MaximumLength; PWSTR Buffer; };
struct DA_IO_STATUS_BLOCK {
    union { LONG Status; PVOID Pointer; };
    ULONG_PTR Information;
};
struct DA_FILE_FULL_DIR_INFORMATION {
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
    WCHAR FileName[1];
};
using PFN_NtQueryDirectoryFileEx = LONG(NTAPI*)(
    HANDLE, HANDLE, PVOID, PVOID, DA_IO_STATUS_BLOCK*, PVOID, ULONG, ULONG, ULONG, DA_UNICODE_STRING*);
using PFN_NtQueryDirectoryFile = LONG(NTAPI*)(
    HANDLE, HANDLE, PVOID, PVOID, DA_IO_STATUS_BLOCK*, PVOID, ULONG, ULONG, BOOLEAN, DA_UNICODE_STRING*, BOOLEAN);

constexpr ULONG DA_FileFullDirectoryInformation = 2;
constexpr ULONG DA_SL_RETURN_SINGLE_ENTRY = 0x00000002;
constexpr LONG  DA_STATUS_NO_MORE_FILES   = static_cast<LONG>(0x80000006L);

struct NtDirFns {
    PFN_NtQueryDirectoryFileEx ex = nullptr;
    PFN_NtQueryDirectoryFile   basic = nullptr;
    NtDirFns() {
        HMODULE h = GetModuleHandleW(L"ntdll.dll");
        if (h) {
            auto p_ex = reinterpret_cast<void*>(GetProcAddress(h, "NtQueryDirectoryFileEx"));
            auto p_bs = reinterpret_cast<void*>(GetProcAddress(h, "NtQueryDirectoryFile"));
            std::memcpy(&ex, &p_ex, sizeof(ex));
            std::memcpy(&basic, &p_bs, sizeof(basic));
        }
    }
};
const NtDirFns& nt_dir_fns() { static NtDirFns f; return f; }

inline uint32_t append_utf16_utf8(std::vector<char>& arena, const wchar_t* src, uint32_t wchars, uint16_t& out_len) {
    uint32_t off = static_cast<uint32_t>(arena.size());
    bool ascii = true;
    for (uint32_t i = 0; i < wchars; ++i) {
        if (src[i] >= 0x80) { ascii = false; break; }
    }
    if (ascii) {
        uint16_t len = static_cast<uint16_t>(std::min<uint32_t>(wchars, 0xFFFE));
        arena.resize(off + len + 1);
        char* dst = arena.data() + off;
        for (uint16_t i = 0; i < len; ++i) dst[i] = static_cast<char>(src[i]);
        dst[len] = '\0';
        out_len = len;
        return off;
    }
    int need = WideCharToMultiByte(CP_UTF8, 0, src, static_cast<int>(wchars), nullptr, 0, nullptr, nullptr);
    if (need <= 0 || need > 0xFFFE) {
        out_len = 0;
        return off;
    }
    arena.resize(off + need + 1);
    WideCharToMultiByte(CP_UTF8, 0, src, static_cast<int>(wchars), arena.data() + off, need, nullptr, nullptr);
    arena[off + need] = '\0';
    out_len = static_cast<uint16_t>(need);
    return off;
}

std::wstring utf8_to_wide_fast(const char* s, size_t len) {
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
    for (char& c : out) {
        if (c >= 'A' && c <= 'Z') c = static_cast<char>(c + 32);
    }
    return out;
}

inline bool contains_icase_ascii(const char* hay, uint16_t hlen, const std::string& needle_low) noexcept {
    size_t nlen = needle_low.size();
    if (nlen == 0) return true;
    if (nlen > hlen) return false;
    const char f = needle_low[0];
    size_t lim = static_cast<size_t>(hlen) - nlen;
    for (size_t i = 0; i <= lim; ++i) {
        char c0 = hay[i];
        if (c0 >= 'A' && c0 <= 'Z') c0 = static_cast<char>(c0 + 32);
        if (c0 != f) continue;
        bool ok = true;
        for (size_t k = 1; k < nlen; ++k) {
            char ck = hay[i + k];
            if (ck >= 'A' && ck <= 'Z') ck = static_cast<char>(ck + 32);
            if (ck != needle_low[k]) { ok = false; break; }
        }
        if (ok) return true;
    }
    return false;
}

inline std::string extract_ext_lower_utf8(const char* name, uint16_t len) {
    int dot = -1;
    for (int i = static_cast<int>(len) - 1; i > 0; --i) {
        if (name[i] == '.') { dot = i; break; }
    }
    if (dot <= 0 || static_cast<int>(len) - dot > 14) return {};
    std::string ext;
    ext.reserve(static_cast<size_t>(len - dot));
    for (int i = dot; i < static_cast<int>(len); ++i) {
        char c = name[i];
        if (c >= 'A' && c <= 'Z') c = static_cast<char>(c + 32);
        ext.push_back(c);
    }
    return ext;
}

inline int64_t current_filetime() noexcept {
    FILETIME ft{};
    GetSystemTimeAsFileTime(&ft);
    return (static_cast<int64_t>(ft.dwHighDateTime) << 32) | ft.dwLowDateTime;
}

inline uint16_t read_u16(const uint8_t* p) noexcept { uint16_t v; std::memcpy(&v, p, 2); return v; }
inline uint32_t read_u32(const uint8_t* p) noexcept { uint32_t v; std::memcpy(&v, p, 4); return v; }
inline uint64_t read_u64(const uint8_t* p) noexcept { uint64_t v; std::memcpy(&v, p, 8); return v; }
inline int64_t  read_i64(const uint8_t* p) noexcept { int64_t  v; std::memcpy(&v, p, 8); return v; }

bool apply_usa_fixup(uint8_t* rec, uint32_t rec_size, uint32_t bytes_per_sector) noexcept {
    if (rec_size < 48 || bytes_per_sector < 512) return false;
    if (read_u32(rec) != 0x454C4946u) return false; // "FILE"
    uint16_t usa_off = read_u16(rec + 4);
    uint16_t usa_cnt = read_u16(rec + 6);
    if (usa_cnt < 2 || static_cast<uint32_t>(usa_off) + static_cast<uint32_t>(usa_cnt) * 2u > rec_size) {
        return false;
    }
    uint16_t usn = read_u16(rec + usa_off);
    for (uint16_t s = 1; s < usa_cnt; ++s) {
        uint32_t sec_end = static_cast<uint32_t>(s) * bytes_per_sector - 2u;
        if (sec_end + 2u > rec_size) break;
        if (read_u16(rec + sec_end) != usn) return false;
        uint16_t orig = read_u16(rec + usa_off + static_cast<uint32_t>(s) * 2u);
        std::memcpy(rec + sec_end, &orig, 2);
    }
    return true;
}

bool read_volume_bytes(HANDLE hvol, uint64_t byte_offset, void* dst, DWORD len) {
    LARGE_INTEGER li{};
    li.QuadPart = static_cast<LONGLONG>(byte_offset);
    if (!SetFilePointerEx(hvol, li, nullptr, FILE_BEGIN)) return false;
    DWORD got = 0;
    return ReadFile(hvol, dst, len, &got, nullptr) != FALSE && got == len;
}

// Reads the complete data run list of $MFT from Record 0 (handles fragmented $MFT including $ATTRIBUTE_LIST).
bool collect_mft_runs(HANDLE hvol, const NTFS_VOLUME_DATA_BUFFER& vdata, std::vector<NtfsDataRun>& runs) {
    const uint32_t bps = vdata.BytesPerSector;
    const uint32_t bpc = vdata.BytesPerCluster;
    const uint32_t rec_sz = vdata.BytesPerFileRecordSegment;
    if (bps < 512 || bpc < 512 || rec_sz < 512 || rec_sz > 65536) return false;

    const uint32_t read_sz = std::max(bps, rec_sz);
    std::vector<uint8_t> rec0(read_sz);
    uint64_t mft0_off = static_cast<uint64_t>(vdata.MftStartLcn.QuadPart) * bpc;
    if (!read_volume_bytes(hvol, mft0_off, rec0.data(), read_sz)) return false;
    if (!apply_usa_fixup(rec0.data(), rec_sz, bps)) return false;

    auto extract_data_runs_from_record = [&](const uint8_t* rec, std::vector<std::pair<uint64_t, std::vector<NtfsDataRun>>>& segs) {
        uint32_t aoff = read_u16(rec + 0x14);
        while (aoff + 16u <= rec_sz) {
            uint32_t type = read_u32(rec + aoff);
            if (type == 0xFFFFFFFFu) break;
            uint32_t alen = read_u32(rec + aoff + 4);
            if (alen < 16u || aoff + alen > rec_sz) break;
            uint8_t non_res = rec[aoff + 8];
            uint8_t nlen = rec[aoff + 9];
            if (type == 0x80u && non_res == 1 && nlen == 0 && alen >= 0x40u) {
                uint64_t low_vcn = read_u64(rec + aoff + 0x10);
                uint16_t roff = read_u16(rec + aoff + 0x20);
                if (roff < alen) {
                    std::vector<NtfsDataRun> r;
                    if (decode_ntfs_data_runs(rec + aoff + roff, alen - roff, r)) {
                        segs.emplace_back(low_vcn, std::move(r));
                    }
                }
            }
            aoff += alen;
        }
    };

    std::vector<std::pair<uint64_t, std::vector<NtfsDataRun>>> segments;
    extract_data_runs_from_record(rec0.data(), segments);

    // If $MFT Record 0 has an $ATTRIBUTE_LIST (0x20), also collect any extension records' $DATA runs.
    uint32_t aoff = read_u16(rec0.data() + 0x14);
    while (aoff + 16u <= rec_sz) {
        uint32_t type = read_u32(rec0.data() + aoff);
        if (type == 0xFFFFFFFFu) break;
        uint32_t alen = read_u32(rec0.data() + aoff + 4);
        if (alen < 16 || aoff + alen > rec_sz) break;
        if (type == 0x20u && rec0[aoff + 8] == 0 && alen >= 24) {
            uint32_t vlen = read_u32(rec0.data() + aoff + 0x10);
            uint16_t voff = read_u16(rec0.data() + aoff + 0x14);
            if (voff + vlen <= alen) {
                const uint8_t* al = rec0.data() + aoff + voff;
                std::vector<uint64_t> ext_frns;
                uint32_t p = 0;
                while (p + 26 <= vlen) {
                    uint32_t etype = read_u32(al + p);
                    uint16_t elen = read_u16(al + p + 4);
                    if (elen < 26 || p + elen > vlen) break;
                    uint8_t enlen = al[p + 6];
                    if (etype == 0x80u && enlen == 0) {
                        uint64_t ref = read_u64(al + p + 16) & 0x0000FFFFFFFFFFFFULL;
                        if (ref != 0 && std::find(ext_frns.begin(), ext_frns.end(), ref) == ext_frns.end()) {
                            ext_frns.push_back(ref);
                        }
                    }
                    p += elen;
                }
                // Extension records of $MFT are almost always within the initial Record 0 run.
                if (!segments.empty() && !segments[0].second.empty()) {
                    for (uint64_t efrn : ext_frns) {
                        uint64_t byte_in_mft = efrn * rec_sz;
                        uint64_t cur_b = 0;
                        for (const auto& dr : segments[0].second) {
                            uint64_t span = dr.cluster_count * bpc;
                            if (byte_in_mft >= cur_b && byte_in_mft + rec_sz <= cur_b + span) {
                                uint64_t disk_off = dr.lcn * bpc + (byte_in_mft - cur_b);
                                std::vector<uint8_t> erec(read_sz);
                                if (read_volume_bytes(hvol, disk_off, erec.data(), read_sz) &&
                                    apply_usa_fixup(erec.data(), rec_sz, bps)) {
                                    extract_data_runs_from_record(erec.data(), segments);
                                }
                                break;
                            }
                            cur_b += span;
                        }
                    }
                }
            }
        }
        aoff = static_cast<uint16_t>(aoff + alen);
    }

    if (segments.empty()) return false;
    std::sort(segments.begin(), segments.end(),
              [](const auto& a, const auto& b) { return a.first < b.first; });
    for (auto& seg : segments) {
        runs.insert(runs.end(), seg.second.begin(), seg.second.end());
    }
    return !runs.empty();
}

// Finalizes O(N) bottom-up cumulative sizes, counts, timestamps, extension breakdown, and descending child sort.
void finalize_disk_tree(DiskScanResult& res) {
    const size_t n = res.nodes.size();
    if (n == 0) return;

    // 1. Build child linked lists and in-degree counts (number of children per node).
    std::vector<uint32_t> child_rem(n, 0);
    for (size_t i = 1; i < n; ++i) {
        uint32_t p = res.nodes[i].parent_idx;
        if (p >= n || p == i) {
            res.nodes[i].parent_idx = 0;
            p = 0;
        }
        res.nodes[i].next_sibling = res.nodes[p].first_child;
        res.nodes[p].first_child = static_cast<uint32_t>(i);
        ++child_rem[p];
    }

    // 2. Assign depths top-down via BFS (safe against deep nesting, zero recursion).
    std::vector<uint32_t> bfs;
    bfs.reserve(n);
    res.nodes[0].depth = 0;
    bfs.push_back(0);
    for (size_t qi = 0; qi < bfs.size(); ++qi) {
        uint32_t u = bfs[qi];
        uint8_t next_d = static_cast<uint8_t>(std::min<int>(255, res.nodes[u].depth + 1));
        for (uint32_t c = res.nodes[u].first_child; c != DISK_NODE_NONE; c = res.nodes[c].next_sibling) {
            res.nodes[c].depth = next_d;
            bfs.push_back(c);
        }
    }

    // 3. Extension statistics & initial leaf counts.
    std::unordered_map<std::string, uint16_t> ext_map;
    ext_map.reserve(512);
    res.ext_stats.clear();

    auto get_ext_id = [&](const DiskNode& nd) -> uint16_t {
        if (nd.flags & DISK_FLAG_DIR) return DISK_EXT_NONE;
        std::string ext = extract_ext_lower_utf8(res.name_arena.data() + nd.name_off, nd.name_len);
        if (ext.empty()) ext = "(no ext)";
        auto it = ext_map.find(ext);
        if (it != ext_map.end()) return it->second;
        if (res.ext_stats.size() >= 65530) return DISK_EXT_NONE;
        uint16_t id = static_cast<uint16_t>(res.ext_stats.size());
        ext_map.emplace(ext, id);
        std::wstring wext = utf8_to_wide_fast(ext.data(), ext.size());
        res.ext_stats.push_back({ wext, 0, 0, 0, disk_ext_color(wext) });
        return id;
    };

    for (size_t i = 1; i < n; ++i) {
        auto& nd = res.nodes[i];
        if (!(nd.flags & DISK_FLAG_DIR)) {
            nd.file_count = 1;
            nd.folder_count = 0;
            uint16_t eid = get_ext_id(nd);
            nd.ext_id = eid;
            if (eid != DISK_EXT_NONE) {
                auto& es = res.ext_stats[eid];
                es.total_size += nd.size;
                es.total_allocated += nd.allocated;
                es.file_count += 1;
            }
        } else {
            nd.file_count = 0;
            nd.folder_count = 0;
            nd.ext_id = DISK_EXT_NONE;
        }
    }

    // 4. Reverse-BFS bottom-up accumulation in O(N) (every child appears after its parent in bfs!).
    for (size_t k = bfs.size(); k-- > 1;) {
        uint32_t u = bfs[k];
        uint32_t p = res.nodes[u].parent_idx;
        if (p == DISK_NODE_NONE || p >= n) continue;
        const auto& cu = res.nodes[u];
        auto& cp = res.nodes[p];
        cp.size += cu.size;
        cp.allocated += cu.allocated;
        cp.file_count += cu.file_count;
        cp.folder_count += cu.folder_count + ((cu.flags & DISK_FLAG_DIR) ? 1u : 0u);
        if (cu.last_write > cp.last_write)   cp.last_write = cu.last_write;
        if (cu.last_access > cp.last_access) cp.last_access = cu.last_access;
    }

    // 5. Sort children of every folder descending by allocated (tie-break logical size).
    std::vector<uint32_t> kids;
    kids.reserve(256);
    for (size_t u = 0; u < n; ++u) {
        uint32_t fc = res.nodes[u].first_child;
        if (fc == DISK_NODE_NONE || res.nodes[fc].next_sibling == DISK_NODE_NONE) continue;
        kids.clear();
        for (uint32_t c = fc; c != DISK_NODE_NONE; c = res.nodes[c].next_sibling) {
            kids.push_back(c);
        }
        std::sort(kids.begin(), kids.end(), [&](uint32_t a, uint32_t b) {
            const auto& na = res.nodes[a];
            const auto& nb = res.nodes[b];
            if (na.allocated != nb.allocated) return na.allocated > nb.allocated;
            if (na.size != nb.size) return na.size > nb.size;
            return na.name_off < nb.name_off;
        });
        res.nodes[u].first_child = kids[0];
        for (size_t i = 0; i + 1 < kids.size(); ++i) {
            res.nodes[kids[i]].next_sibling = kids[i + 1];
        }
        res.nodes[kids.back()].next_sibling = DISK_NODE_NONE;
    }

    // 6. Sort extension stats descending by allocated size and remap node.ext_id cleanly.
    if (!res.ext_stats.empty()) {
        std::vector<uint16_t> order(res.ext_stats.size());
        for (size_t i = 0; i < order.size(); ++i) order[i] = static_cast<uint16_t>(i);
        std::sort(order.begin(), order.end(), [&](uint16_t a, uint16_t b) {
            if (res.ext_stats[a].total_allocated != res.ext_stats[b].total_allocated) {
                return res.ext_stats[a].total_allocated > res.ext_stats[b].total_allocated;
            }
            return res.ext_stats[a].total_size > res.ext_stats[b].total_size;
        });
        std::vector<uint16_t> inv(order.size());
        std::vector<DiskExtStat> sorted_ext;
        sorted_ext.reserve(order.size());
        for (size_t i = 0; i < order.size(); ++i) {
            inv[order[i]] = static_cast<uint16_t>(i);
            sorted_ext.push_back(std::move(res.ext_stats[order[i]]));
        }
        res.ext_stats = std::move(sorted_ext);
        for (size_t i = 1; i < n; ++i) {
            if (res.nodes[i].ext_id != DISK_EXT_NONE) {
                res.nodes[i].ext_id = inv[res.nodes[i].ext_id];
            }
        }
    }
}

// Raw NTFS $MFT direct bulk scanner (WizTree-grade speed: ~0.6 - 1.5s for 600K-1M records).
bool scan_volume_raw_mft(
    wchar_t drive_letter,
    DiskScanResult& res,
    const std::atomic<bool>& cancel_flag,
    std::atomic<uint64_t>* progress_files,
    std::atomic<uint64_t>* progress_bytes
) {
    wchar_t dev_path[8] = { L'\\', L'\\', L'.', L'\\', drive_letter, L':', L'\0' };
    HANDLE hvol = CreateFileW(
        dev_path,
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        nullptr,
        OPEN_EXISTING,
        FILE_FLAG_SEQUENTIAL_SCAN,
        nullptr
    );
    if (hvol == INVALID_HANDLE_VALUE) return false;

    NTFS_VOLUME_DATA_BUFFER vdata{};
    DWORD br = 0;
    if (!DeviceIoControl(hvol, FSCTL_GET_NTFS_VOLUME_DATA, nullptr, 0, &vdata, sizeof(vdata), &br, nullptr)) {
        CloseHandle(hvol);
        return false;
    }

    std::vector<NtfsDataRun> runs;
    if (!collect_mft_runs(hvol, vdata, runs)) {
        CloseHandle(hvol);
        return false;
    }

    const uint32_t bps = vdata.BytesPerSector;
    const uint32_t bpc = vdata.BytesPerCluster;
    const uint32_t rec_sz = vdata.BytesPerFileRecordSegment;
    const uint64_t mft_valid_bytes = static_cast<uint64_t>(vdata.MftValidDataLength.QuadPart);
    const uint64_t max_records = (rec_sz > 0) ? (mft_valid_bytes / rec_sz) : 0;
    if (max_records == 0 || max_records > 32000000ULL) {
        CloseHandle(hvol);
        return false;
    }

    res.volume_total_bytes = static_cast<uint64_t>(vdata.TotalClusters.QuadPart) * bpc;
    res.volume_free_bytes  = static_cast<uint64_t>(vdata.FreeClusters.QuadPart) * bpc;

    // Flat O(1) array mapping NTFS 48-bit MFT index -> DiskScanResult::nodes index.
    std::vector<uint32_t> frn_to_node(static_cast<size_t>(max_records), DISK_NODE_NONE);

    res.name_arena.clear();
    res.name_arena.reserve(static_cast<size_t>(std::min<uint64_t>(max_records * 22, 64ULL * 1024 * 1024)));
    res.nodes.clear();
    res.nodes.reserve(static_cast<size_t>(max_records / 2 + 1024));

    // Node 0 = Volume Root (FRN 5).
    std::wstring root_lbl = std::wstring{ drive_letter, L':', L'\\' };
    uint16_t rlen = 0;
    uint32_t roff = append_utf16_utf8(res.name_arena, root_lbl.c_str(), static_cast<uint32_t>(root_lbl.size()), rlen);
    DiskNode root_nd{};
    root_nd.name_off = roff;
    root_nd.name_len = rlen;
    root_nd.flags = DISK_FLAG_DIR;
    res.nodes.push_back(root_nd);
    if (5 < max_records) frn_to_node[5] = 0;

    struct ExtDataAdd { uint64_t base_frn; uint64_t logical; uint64_t alloc; };
    struct ExtNameAdd { uint64_t base_frn; uint64_t parent_frn; uint32_t name_off; uint16_t name_len; uint8_t ns; };
    std::vector<ExtDataAdd> ext_datas;
    std::vector<ExtNameAdd> ext_names;
    std::vector<uint64_t> parent_frns;
    parent_frns.reserve(res.nodes.capacity());
    parent_frns.push_back(5); // Node 0 parent placeholder

    // 4 MB cluster-aligned sequential streaming buffer maximizes NVMe/SATA throughput.
    const DWORD chunk_bytes = std::max<DWORD>(bpc, ((4u * 1024u * 1024u) / bpc) * bpc);
    std::unique_ptr<uint8_t[]> buf(new uint8_t[chunk_bytes]);

    uint64_t rec_idx = 0;
    uint64_t files_seen = 0;
    uint64_t bytes_seen = 0;

    for (const auto& dr : runs) {
        if (cancel_flag.load(std::memory_order_relaxed) || rec_idx >= max_records) break;
        uint64_t run_bytes = dr.cluster_count * bpc;
        uint64_t disk_pos = dr.lcn * bpc;
        uint64_t rem = run_bytes;

        LARGE_INTEGER li{};
        li.QuadPart = static_cast<LONGLONG>(disk_pos);
        if (!SetFilePointerEx(hvol, li, nullptr, FILE_BEGIN)) break;

        while (rem > 0 && rec_idx < max_records && !cancel_flag.load(std::memory_order_relaxed)) {
            DWORD to_read = static_cast<DWORD>(std::min<uint64_t>(rem, chunk_bytes));
            DWORD got = 0;
            if (!ReadFile(hvol, buf.get(), to_read, &got, nullptr) || got < rec_sz) break;
            rem -= got;

            uint32_t n_in_chunk = got / rec_sz;
            for (uint32_t ri = 0; ri < n_in_chunk && rec_idx < max_records; ++ri, ++rec_idx) {
                uint8_t* rec = buf.get() + static_cast<size_t>(ri) * rec_sz;
                if (read_u32(rec) != 0x454C4946u) continue; // Quick signature check
                uint16_t rflags = read_u16(rec + 0x16);
                if (!(rflags & 0x01u)) continue; // Unused / deleted MFT slot
                if (rec_idx < 16 && rec_idx != 5) continue; // Skip NTFS metadata ($MFT, $LogFile, $Bitmap...)
                if (rec_idx == 5) continue; // Root already created as node 0
                if (!apply_usa_fixup(rec, rec_sz, bps)) continue;

                uint64_t base_frn = read_u64(rec + 0x20) & 0x0000FFFFFFFFFFFFULL;
                uint32_t aoff = read_u16(rec + 0x14);

                if (base_frn != 0) {
                    // Extension MFT record: accumulate $DATA extents (lowest_vcn == 0) and any overflow $FILE_NAME.
                    uint64_t add_log = 0, add_alc = 0;
                    while (aoff + 16u <= rec_sz) {
                        uint32_t type = read_u32(rec + aoff);
                        if (type == 0xFFFFFFFFu) break;
                        uint32_t alen = read_u32(rec + aoff + 4);
                        if (alen < 16 || aoff + alen > rec_sz) break;
                        uint8_t non_res = rec[aoff + 8];
                        if (type == 0x80u) {
                            if (non_res == 0 && alen >= 24) {
                                add_log += read_u32(rec + aoff + 0x10);
                            } else if (non_res == 1 && alen >= 0x40) {
                                uint64_t low_vcn = read_u64(rec + aoff + 0x10);
                                if (low_vcn == 0) {
                                    uint16_t aflags = read_u16(rec + aoff + 0x0C);
                                    uint16_t comp_unit = read_u16(rec + aoff + 0x22);
                                    uint16_t droff = read_u16(rec + aoff + 0x20);
                                    add_log += read_u64(rec + aoff + 0x30);
                                    if (((aflags & 0x8001u) != 0 || comp_unit > 0) && droff >= 0x48 && alen >= 0x48) {
                                        add_alc += read_u64(rec + aoff + 0x40);
                                    } else {
                                        add_alc += read_u64(rec + aoff + 0x28);
                                    }
                                }
                            }
                        } else if (type == 0x30u && non_res == 0 && alen >= 24) {
                            uint32_t vlen = read_u32(rec + aoff + 0x10);
                            uint16_t voff = read_u16(rec + aoff + 0x14);
                            if (vlen >= 66 && voff + vlen <= alen) {
                                const uint8_t* fn = rec + aoff + voff;
                                uint8_t nl = fn[0x40];
                                uint8_t ns = fn[0x41];
                                if (nl > 0 && 0x42u + static_cast<uint32_t>(nl) * 2u <= vlen && ns != 2) {
                                    uint16_t u8l = 0;
                                    uint32_t noff = append_utf16_utf8(res.name_arena, reinterpret_cast<const wchar_t*>(fn + 0x42), nl, u8l);
                                    if (u8l > 0) {
                                        ext_names.push_back({ base_frn, read_u64(fn) & 0x0000FFFFFFFFFFFFULL, noff, u8l, ns });
                                    }
                                }
                            }
                        }
                        aoff = static_cast<uint16_t>(aoff + alen);
                    }
                    if (add_log > 0 || add_alc > 0) ext_datas.push_back({ base_frn, add_log, add_alc });
                    continue;
                }

                // Base MFT record: extract $STANDARD_INFORMATION, best $FILE_NAME, and all $DATA streams.
                int64_t si_write = 0, si_access = 0;
                uint32_t si_attrs = 0;
                bool has_si = false;

                uint64_t best_parent = 5;
                const wchar_t* best_name_ptr = nullptr;
                uint8_t best_name_chars = 0;
                uint8_t best_ns = 255;
                int64_t fn_write = 0, fn_access = 0;

                uint64_t total_logical = 0;
                uint64_t total_alloc = 0;

                while (aoff + 16u <= rec_sz) {
                    uint32_t type = read_u32(rec + aoff);
                    if (type == 0xFFFFFFFFu) break;
                    uint32_t alen = read_u32(rec + aoff + 4);
                    if (alen < 16 || aoff + alen > rec_sz) break;
                    uint8_t non_res = rec[aoff + 8];

                    if (type == 0x10u && non_res == 0 && alen >= 24) {
                        uint32_t vlen = read_u32(rec + aoff + 0x10);
                        uint16_t voff = read_u16(rec + aoff + 0x14);
                        if (vlen >= 36 && voff + vlen <= alen) {
                            const uint8_t* si = rec + aoff + voff;
                            si_write = read_i64(si + 0x08);
                            si_access = read_i64(si + 0x18);
                            si_attrs = read_u32(si + 0x20);
                            has_si = true;
                        }
                    } else if (type == 0x30u && non_res == 0 && alen >= 24) {
                        uint32_t vlen = read_u32(rec + aoff + 0x10);
                        uint16_t voff = read_u16(rec + aoff + 0x14);
                        if (vlen >= 66 && voff + vlen <= alen) {
                            const uint8_t* fn = rec + aoff + voff;
                            uint8_t nl = fn[0x40];
                            uint8_t ns = fn[0x41];
                            if (nl > 0 && 0x42u + static_cast<uint32_t>(nl) * 2u <= vlen) {
                                // Prefer Win32(1) / Win32&DOS(3) / POSIX(0) over DOS-only 8.3(2).
                                bool better = (best_name_ptr == nullptr) || (best_ns == 2 && ns != 2);
                                if (better) {
                                    best_parent = read_u64(fn) & 0x0000FFFFFFFFFFFFULL;
                                    best_name_ptr = reinterpret_cast<const wchar_t*>(fn + 0x42);
                                    best_name_chars = nl;
                                    best_ns = ns;
                                    fn_write = read_i64(fn + 0x10);
                                    fn_access = read_i64(fn + 0x20);
                                }
                            }
                        }
                    } else if (type == 0x80u) {
                        if (non_res == 0 && alen >= 24) {
                            total_logical += read_u32(rec + aoff + 0x10);
                        } else if (non_res == 1 && alen >= 0x40) {
                            uint64_t low_vcn = read_u64(rec + aoff + 0x10);
                            if (low_vcn == 0) {
                                uint16_t aflags = read_u16(rec + aoff + 0x0C);
                                uint16_t comp_unit = read_u16(rec + aoff + 0x22);
                                uint16_t droff = read_u16(rec + aoff + 0x20);
                                total_logical += read_u64(rec + aoff + 0x30);
                                if (((aflags & 0x8001u) != 0 || comp_unit > 0) && droff >= 0x48 && alen >= 0x48) {
                                    total_alloc += read_u64(rec + aoff + 0x40);
                                } else {
                                    total_alloc += read_u64(rec + aoff + 0x28);
                                }
                            }
                        }
                    }
                    aoff = static_cast<uint16_t>(aoff + alen);
                }

                bool is_dir = (rflags & 0x02u) != 0;
                // Skip NTFS internal metadata records under $Extend (FRN 11) etc., keeping $Recycle.Bin visible.
                if (best_parent < 16 && best_parent != 5) continue;
                if (best_name_ptr && best_name_chars > 0 && best_name_ptr[0] == L'$') {
                    if (!(best_name_chars == 12 && _wcsnicmp(best_name_ptr, L"$Recycle.Bin", 12) == 0)) {
                        continue;
                    }
                }
                uint16_t u8l = 0;
                uint32_t noff = 0;
                if (best_name_ptr && best_name_chars > 0) {
                    noff = append_utf16_utf8(res.name_arena, best_name_ptr, best_name_chars, u8l);
                }
                if (u8l == 0 && !is_dir && total_logical == 0 && total_alloc == 0) continue;

                DiskNode nd{};
                nd.name_off = noff;
                nd.name_len = u8l;
                nd.size = is_dir ? 0 : total_logical;
                nd.allocated = is_dir ? 0 : total_alloc;
                nd.last_write = has_si ? si_write : fn_write;
                nd.last_access = has_si ? si_access : fn_access;
                nd.flags = (is_dir ? DISK_FLAG_DIR : 0) | ((si_attrs & FILE_ATTRIBUTE_HIDDEN) ? DISK_FLAG_HIDDEN : 0);

                uint32_t nid = static_cast<uint32_t>(res.nodes.size());
                res.nodes.push_back(nd);
                parent_frns.push_back(best_parent);
                frn_to_node[rec_idx] = nid;

                ++files_seen;
                bytes_seen += nd.allocated;
                if ((files_seen & 0x3FFFu) == 0) {
                    if (progress_files) progress_files->store(files_seen, std::memory_order_relaxed);
                    if (progress_bytes) progress_bytes->store(bytes_seen, std::memory_order_relaxed);
                }
            }
        }
    }

    CloseHandle(hvol);
    if (cancel_flag.load(std::memory_order_relaxed)) {
        res.cancelled = true;
        return false;
    }

    // Merge overflow $DATA and $FILE_NAME from extension MFT records.
    for (const auto& ed : ext_datas) {
        if (ed.base_frn < max_records) {
            uint32_t nid = frn_to_node[ed.base_frn];
            if (nid != DISK_NODE_NONE && !(res.nodes[nid].flags & DISK_FLAG_DIR)) {
                res.nodes[nid].size += ed.logical;
                res.nodes[nid].allocated += ed.alloc;
            }
        }
    }
    for (const auto& en : ext_names) {
        if (en.base_frn < max_records) {
            uint32_t nid = frn_to_node[en.base_frn];
            if (nid != DISK_NODE_NONE && res.nodes[nid].name_len == 0) {
                res.nodes[nid].name_off = en.name_off;
                res.nodes[nid].name_len = en.name_len;
                parent_frns[nid] = en.parent_frn;
            }
        }
    }

    // Resolve parent_idx via O(1) flat table and prune unnamed orphan records.
    for (size_t i = 1; i < res.nodes.size(); ++i) {
        uint64_t pfrn = parent_frns[i];
        uint32_t pid = (pfrn < max_records) ? frn_to_node[pfrn] : 0;
        if (pid == DISK_NODE_NONE || pid == i) pid = 0;
        res.nodes[i].parent_idx = pid;
    }

    if (progress_files) progress_files->store(files_seen, std::memory_order_relaxed);
    if (progress_bytes) progress_bytes->store(bytes_seen, std::memory_order_relaxed);
    return true;
}

// Multi-threaded NtQueryDirectoryFileEx scanner for single folders, non-NTFS drives, or non-admin fallback.
bool scan_folder_parallel_ntquery(
    const std::wstring& root_path,
    DiskScanResult& res,
    const std::atomic<bool>& cancel_flag,
    std::atomic<uint64_t>* progress_files,
    std::atomic<uint64_t>* progress_bytes
) {
    res.name_arena.clear();
    res.nodes.clear();
    res.name_arena.reserve(2 * 1024 * 1024);
    res.nodes.reserve(32768);

    uint16_t rlen = 0;
    uint32_t roff = append_utf16_utf8(res.name_arena, root_path.c_str(), static_cast<uint32_t>(root_path.size()), rlen);
    DiskNode root{};
    root.name_off = roff;
    root.name_len = rlen;
    root.flags = DISK_FLAG_DIR;
    res.nodes.push_back(root);

    // Query volume space if available.
    ULARGE_INTEGER avail{}, total{}, free_b{};
    if (GetDiskFreeSpaceExW(root_path.c_str(), &avail, &total, &free_b)) {
        res.volume_total_bytes = total.QuadPart;
        res.volume_free_bytes = free_b.QuadPart;
    }

    struct WorkItem { std::wstring path; uint32_t node_idx; };
    std::mutex q_mtx;
    std::deque<WorkItem> queue;
    queue.push_back({ root_path, 0 });
    std::atomic<int> active_workers{0};
    std::atomic<uint64_t> files_seen{0};
    std::atomic<uint64_t> bytes_seen{0};

    std::mutex merge_mtx;
    const auto& fns = nt_dir_fns();

    unsigned hw = std::thread::hardware_concurrency();
    unsigned n_threads = std::clamp(hw > 1 ? hw / 2 : 2u, 2u, 6u);

    auto worker_fn = [&]() {
        set_current_thread_eco_qos();
        constexpr ULONG BUF_SZ = 64 * 1024;
        std::unique_ptr<uint8_t[]> buf(new uint8_t[BUF_SZ]);

        struct LocalEntry {
            std::wstring name;
            uint64_t size;
            uint64_t alloc;
            int64_t wt;
            int64_t at;
            uint8_t flags;
            bool recurse;
        };
        std::vector<LocalEntry> local;
        local.reserve(256);

        while (!cancel_flag.load(std::memory_order_relaxed)) {
            WorkItem wi;
            {
                std::lock_guard<std::mutex> lk(q_mtx);
                if (queue.empty()) {
                    if (active_workers.load(std::memory_order_acquire) == 0) break;
                    // Brief yield while another worker finishes pushing subdirectories.
                } else {
                    wi = std::move(queue.front());
                    queue.pop_front();
                    active_workers.fetch_add(1, std::memory_order_acq_rel);
                }
            }
            if (wi.path.empty()) {
                Sleep(1);
                continue;
            }

            std::wstring open_path = wi.path;
            if (open_path.size() >= 2 && open_path[1] == L':' && open_path.rfind(L"\\\\?\\", 0) != 0) {
                open_path = L"\\\\?\\" + open_path;
            }
            HANDLE hdir = CreateFileW(
                open_path.c_str(),
                FILE_LIST_DIRECTORY | SYNCHRONIZE,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                nullptr,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                nullptr
            );

            local.clear();
            if (hdir != INVALID_HANDLE_VALUE) {
                bool first = true;
                while (!cancel_flag.load(std::memory_order_relaxed)) {
                    DA_IO_STATUS_BLOCK iosb{};
                    LONG st = 0;
                    if (fns.ex) {
                        st = fns.ex(hdir, nullptr, nullptr, nullptr, &iosb, buf.get(), BUF_SZ,
                                    DA_FileFullDirectoryInformation, first ? 0x00000001u : 0u, nullptr);
                    } else if (fns.basic) {
                        st = fns.basic(hdir, nullptr, nullptr, nullptr, &iosb, buf.get(), BUF_SZ,
                                       DA_FileFullDirectoryInformation, FALSE, nullptr, first ? TRUE : FALSE);
                    } else {
                        break;
                    }
                    first = false;
                    if (st == DA_STATUS_NO_MORE_FILES || st < 0 || iosb.Information == 0) break;

                    size_t off = 0;
                    while (true) {
                        const auto* info = reinterpret_cast<const DA_FILE_FULL_DIR_INFORMATION*>(buf.get() + off);
                        uint32_t wchars = info->FileNameLength / sizeof(WCHAR);
                        const wchar_t* nm = info->FileName;
                        bool skip_dot = (wchars == 1 && nm[0] == L'.') || (wchars == 2 && nm[0] == L'.' && nm[1] == L'.');
                        if (!skip_dot && wchars > 0) {
                            bool is_dir = (info->FileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
                            bool is_reparse = (info->FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
                            uint8_t fl = (is_dir ? DISK_FLAG_DIR : 0) |
                                         ((info->FileAttributes & FILE_ATTRIBUTE_HIDDEN) ? DISK_FLAG_HIDDEN : 0);
                            local.push_back({
                                std::wstring(nm, wchars),
                                is_dir ? 0ULL : static_cast<uint64_t>(std::max<LONGLONG>(0, info->EndOfFile.QuadPart)),
                                is_dir ? 0ULL : static_cast<uint64_t>(std::max<LONGLONG>(0, info->AllocationSize.QuadPart)),
                                info->LastWriteTime.QuadPart,
                                info->LastAccessTime.QuadPart,
                                fl,
                                is_dir && !is_reparse
                            });
                        }
                        if (info->NextEntryOffset == 0) break;
                        off += info->NextEntryOffset;
                    }
                }
                CloseHandle(hdir);
            }

            if (!local.empty()) {
                std::vector<WorkItem> sub_dirs;
                std::wstring base = wi.path;
                if (!base.empty() && base.back() != L'\\') base.push_back(L'\\');
                uint64_t add_f = 0, add_b = 0;

                {
                    std::lock_guard<std::mutex> lk(merge_mtx);
                    for (const auto& le : local) {
                        uint16_t u8l = 0;
                        uint32_t noff = append_utf16_utf8(res.name_arena, le.name.c_str(), static_cast<uint32_t>(le.name.size()), u8l);
                        if (u8l == 0) continue;
                        DiskNode nd{};
                        nd.name_off = noff;
                        nd.name_len = u8l;
                        nd.parent_idx = wi.node_idx;
                        nd.size = le.size;
                        nd.allocated = le.alloc;
                        nd.last_write = le.wt;
                        nd.last_access = le.at;
                        nd.flags = le.flags;
                        uint32_t nid = static_cast<uint32_t>(res.nodes.size());
                        res.nodes.push_back(nd);
                        if (le.recurse) {
                            sub_dirs.push_back({ base + le.name, nid });
                        } else if (!(le.flags & DISK_FLAG_DIR)) {
                            ++add_f;
                            add_b += le.alloc;
                        }
                    }
                }

                if (!sub_dirs.empty()) {
                    std::lock_guard<std::mutex> lk(q_mtx);
                    for (auto& sd : sub_dirs) queue.push_back(std::move(sd));
                }
                uint64_t nf = files_seen.fetch_add(add_f, std::memory_order_relaxed) + add_f;
                uint64_t nb = bytes_seen.fetch_add(add_b, std::memory_order_relaxed) + add_b;
                if (progress_files) progress_files->store(nf, std::memory_order_relaxed);
                if (progress_bytes) progress_bytes->store(nb, std::memory_order_relaxed);
            }

            active_workers.fetch_sub(1, std::memory_order_acq_rel);
        }
    };

    std::vector<std::thread> pool;
    pool.reserve(n_threads);
    for (unsigned t = 0; t < n_threads; ++t) pool.emplace_back(worker_fn);
    for (auto& th : pool) th.join();

    if (cancel_flag.load(std::memory_order_relaxed)) {
        res.cancelled = true;
        return false;
    }
    return true;
}

// Cushion shading parameters (van Wijk & van de Wetering 1999).
struct CushionSurf {
    float ax = 0.0f, bx = 0.0f;
    float ay = 0.0f, by = 0.0f;
};

inline void add_cushion_ridge(CushionSurf& s, float x1, float x2, float y1, float y2, float h) noexcept {
    float dx = std::max(1.0f, x2 - x1);
    float dy = std::max(1.0f, y2 - y1);
    float hx = (4.0f * h) / (dx * dx);
    float hy = (4.0f * h) / (dy * dy);
    s.ax -= hx;
    s.bx += hx * (x1 + x2);
    s.ay -= hy;
    s.by += hy * (y1 + y2);
}

inline uint8_t clamp255(float v) noexcept {
    int i = static_cast<int>(v + 0.5f);
    return static_cast<uint8_t>(i < 0 ? 0 : (i > 255 ? 255 : i));
}

void shade_cushion_rect(
    uint32_t* pixels,
    int surf_w,
    int surf_h,
    const RECT& rc,
    COLORREF base_rgb,
    const CushionSurf& s,
    bool dimmed,
    bool dark
) noexcept {
    int x0 = std::max<int>(0, rc.left);
    int y0 = std::max<int>(0, rc.top);
    int x1 = std::min<int>(surf_w, rc.right);
    int y1 = std::min<int>(surf_h, rc.bottom);
    if (x1 <= x0 || y1 <= y0) return;

    float r0 = static_cast<float>(GetRValue(base_rgb));
    float g0 = static_cast<float>(GetGValue(base_rgb));
    float b0 = static_cast<float>(GetBValue(base_rgb));
    if (dimmed) {
        float lum = 0.299f * r0 + 0.587f * g0 + 0.114f * b0;
        float bg = dark ? 28.0f : 228.0f;
        r0 = bg + (lum - bg) * 0.26f;
        g0 = bg + (lum - bg) * 0.26f;
        b0 = bg + (lum - bg) * 0.26f;
    }

    // Studio directional light vector (normalized).
    constexpr float lx = 0.24f, ly = -0.34f, lz = 0.909f;
    const float ia = dark ? 0.30f : 0.42f;
    const float is = dark ? 0.80f : 0.66f;
    const uint32_t border_px = dark ? 0xFF141820u : 0xFFD0D8E2u;

    for (int y = y0; y < y1; ++y) {
        uint32_t* row = pixels + static_cast<size_t>(y) * surf_w;
        float fy = static_cast<float>(y) + 0.5f;
        float ny = -(2.0f * s.ay * fy + s.by);
        bool edge_y = (y == y0 && (y1 - y0) > 2);
        for (int x = x0; x < x1; ++x) {
            if (edge_y || (x == x0 && (x1 - x0) > 2)) {
                row[x] = border_px;
                continue;
            }
            float fx = static_cast<float>(x) + 0.5f;
            float nx = -(2.0f * s.ax * fx + s.bx);
            float inv_n = LiquidMath::fast_inv_sqrt(nx * nx + ny * ny + 1.0f);
            float ndotl = std::max(0.0f, (nx * lx + ny * ly + lz) * inv_n);
            float lit = ia + is * ndotl;
            uint32_t pr = clamp255(r0 * lit);
            uint32_t pg = clamp255(g0 * lit);
            uint32_t pb = clamp255(b0 * lit);
            row[x] = 0xFF000000u | (pr << 16) | (pg << 8) | pb;
        }
    }
}

struct WeightedItem {
    uint32_t node_idx;
    double area; // Scaled to target pixel area
};

double worst_aspect(const std::vector<WeightedItem>& items, size_t start, size_t count, double sum_area, double side) noexcept {
    if (count == 0 || side <= 1e-6 || sum_area <= 1e-6) return 1e18;
    double s2 = sum_area * sum_area;
    double w2 = side * side;
    double rmax = items[start].area;
    double rmin = items[start + count - 1].area;
    if (rmin <= 1e-9) return 1e18;
    return std::max((w2 * rmax) / s2, s2 / (w2 * rmin));
}

void squarify_recurse(
    const DiskScanResult& scan,
    uint32_t dir_idx,
    float x0, float y0, float x1, float y1,
    CushionSurf surf,
    float ridge_h,
    int depth,
    uint16_t highlight_ext,
    bool dark,
    uint32_t* pixels,
    int surf_w,
    int surf_h,
    std::vector<TreemapBlock>& out_blocks
) {
    float w = x1 - x0;
    float h = y1 - y0;
    if (w < 1.5f || h < 1.5f) return;

    const auto& nd = scan.nodes[dir_idx];
    if (nd.flags & DISK_FLAG_DELETED) return;

    // Collect non-empty visible children sorted descending by weight.
    // Aggregate tiny tail children (< 0.4% of dir or after 48 items) into a single clean block
    // so 100% of the viewport area is ALWAYS filled edge-to-edge without exhausting block budget.
    std::vector<WeightedItem> items;
    double total_w = 0.0;
    double tail_w = 0.0;
    uint32_t tail_rep = DISK_NODE_NONE;
    const uint64_t dir_wt = (nd.allocated > 0) ? nd.allocated : nd.size;
    const double min_child_wt = std::max(1.0, static_cast<double>(dir_wt) * (depth == 0 ? 0.0015 : 0.006));
    const size_t max_kids = (depth == 0) ? 48u : ((depth == 1) ? 28u : 16u);

    for (uint32_t c = nd.first_child; c != DISK_NODE_NONE; c = scan.nodes[c].next_sibling) {
        const auto& cn = scan.nodes[c];
        if (cn.flags & DISK_FLAG_DELETED) continue;
        uint64_t wt = (cn.allocated > 0) ? cn.allocated : cn.size;
        if (wt == 0) continue;
        total_w += static_cast<double>(wt);
        if (items.size() < max_kids && static_cast<double>(wt) >= min_child_wt) {
            items.push_back({ c, static_cast<double>(wt) });
        } else {
            tail_w += static_cast<double>(wt);
            if (tail_rep == DISK_NODE_NONE) tail_rep = c;
        }
    }
    if (tail_w > 0.0) {
        // Represent aggregated tiny siblings with the parent dir (or largest tail child).
        items.push_back({ (tail_rep != DISK_NODE_NONE && items.empty()) ? tail_rep : dir_idx, tail_w });
    }

    auto emit_leaf = [&](uint32_t idx, float lx0, float ly0, float lx1, float ly1, CushionSurf ls) {
        RECT r{
            static_cast<LONG>(std::floor(lx0)),
            static_cast<LONG>(std::floor(ly0)),
            static_cast<LONG>(std::ceil(lx1)),
            static_cast<LONG>(std::ceil(ly1))
        };
        if (r.right <= r.left || r.bottom <= r.top) return;
        const auto& ln = scan.nodes[idx];
        COLORREF col = RGB(84, 118, 152);
        if (ln.ext_id != DISK_EXT_NONE && ln.ext_id < scan.ext_stats.size()) {
            col = scan.ext_stats[ln.ext_id].color;
        } else if (ln.flags & DISK_FLAG_DIR) {
            col = dark ? RGB(72, 92, 116) : RGB(132, 162, 192);
        }
        bool dimmed = (highlight_ext != DISK_EXT_NONE && ln.ext_id != highlight_ext);
        add_cushion_ridge(ls, lx0, lx1, ly0, ly1, ridge_h);
        shade_cushion_rect(pixels, surf_w, surf_h, r, col, ls, dimmed, dark);
        out_blocks.push_back({ r, idx, ln.ext_id, col });
    };

    if (items.empty() || total_w <= 0.0 || depth >= 5 || (w < 10.0f && h < 10.0f)) {
        emit_leaf(dir_idx, x0, y0, x1, y1, surf);
        return;
    }

    if (depth > 0) {
        add_cushion_ridge(surf, x0, x1, y0, y1, ridge_h * 0.85f);
    }

    // Scale item weights into pixel-area units so row strips fill [x0, x1] x [y0, y1] 100% edge-to-edge.
    const double total_area = static_cast<double>(w) * static_cast<double>(h);
    const double scale = total_area / total_w;
    for (auto& it : items) it.area *= scale;

    float rx0 = x0, ry0 = y0, rx1 = x1, ry1 = y1;
    size_t idx = 0;
    const size_t cnt = items.size();

    while (idx < cnt && (rx1 - rx0) >= 1.0f && (ry1 - ry0) >= 1.0f) {
        float rw = rx1 - rx0;
        float rh = ry1 - ry0;
        bool vertical_strip = (rw >= rh);
        double side = static_cast<double>(vertical_strip ? rh : rw);

        // Greedily pack items into the current strip while aspect ratio improves (Bruls et al. 2000).
        size_t take = 1;
        double sum_a = items[idx].area;
        double best_w = worst_aspect(items, idx, 1, sum_a, side);

        while (idx + take < cnt) {
            double next_sum = sum_a + items[idx + take].area;
            double next_w = worst_aspect(items, idx, take + 1, next_sum, side);
            if (next_w <= best_w) {
                sum_a = next_sum;
                best_w = next_w;
                ++take;
            } else {
                break;
            }
        }

        bool is_last_strip = (idx + take >= cnt);
        float strip_thick = is_last_strip
            ? (vertical_strip ? rw : rh)
            : static_cast<float>(sum_a / std::max(1.0, side));

        if (vertical_strip) {
            strip_thick = std::min(strip_thick, rw);
            float cy = ry0;
            for (size_t k = 0; k < take; ++k) {
                float cell_h = (k + 1 == take) ? (ry1 - cy) : static_cast<float>(items[idx + k].area / std::max(1.0f, strip_thick));
                float ny = std::min(ry1, cy + cell_h);
                uint32_t cnode = items[idx + k].node_idx;
                bool is_sub = (cnode != dir_idx) && (scan.nodes[cnode].flags & DISK_FLAG_DIR) != 0 &&
                              (scan.nodes[cnode].first_child != DISK_NODE_NONE);
                if (is_sub && strip_thick >= 22.0f && (ny - cy) >= 20.0f && depth < 4) {
                    squarify_recurse(scan, cnode, rx0, cy, rx0 + strip_thick, ny, surf,
                                     ridge_h * 0.78f, depth + 1, highlight_ext, dark, pixels, surf_w, surf_h, out_blocks);
                } else {
                    emit_leaf(cnode, rx0, cy, rx0 + strip_thick, ny, surf);
                }
                cy = ny;
            }
            rx0 += strip_thick;
        } else {
            strip_thick = std::min(strip_thick, rh);
            float cx = rx0;
            for (size_t k = 0; k < take; ++k) {
                float cell_w = (k + 1 == take) ? (rx1 - cx) : static_cast<float>(items[idx + k].area / std::max(1.0f, strip_thick));
                float nx = std::min(rx1, cx + cell_w);
                uint32_t cnode = items[idx + k].node_idx;
                bool is_sub = (cnode != dir_idx) && (scan.nodes[cnode].flags & DISK_FLAG_DIR) != 0 &&
                              (scan.nodes[cnode].first_child != DISK_NODE_NONE);
                if (is_sub && (nx - cx) >= 22.0f && strip_thick >= 20.0f && depth < 4) {
                    squarify_recurse(scan, cnode, cx, ry0, nx, ry0 + strip_thick, surf,
                                     ridge_h * 0.78f, depth + 1, highlight_ext, dark, pixels, surf_w, surf_h, out_blocks);
                } else {
                    emit_leaf(cnode, cx, ry0, nx, ry0 + strip_thick, surf);
                }
                cx = nx;
            }
            ry0 += strip_thick;
        }
        idx += take;
    }
}

} // namespace

bool decode_ntfs_data_runs(const uint8_t* runs, size_t max_bytes, std::vector<NtfsDataRun>& out) {
    if (!runs || max_bytes == 0) return false;
    size_t pos = 0;
    int64_t cur_lcn = 0;
    while (pos < max_bytes) {
        uint8_t header = runs[pos++];
        if (header == 0) break;
        uint8_t len_sz = header & 0x0Fu;
        uint8_t off_sz = (header >> 4) & 0x0Fu;
        if (len_sz == 0 || len_sz > 8 || off_sz > 8 || pos + len_sz + off_sz > max_bytes) {
            return false;
        }
        uint64_t cluster_cnt = 0;
        for (uint8_t i = 0; i < len_sz; ++i) {
            cluster_cnt |= static_cast<uint64_t>(runs[pos + i]) << (i * 8u);
        }
        pos += len_sz;

        int64_t delta = 0;
        if (off_sz > 0) {
            for (uint8_t i = 0; i < off_sz; ++i) {
                delta |= static_cast<int64_t>(runs[pos + i]) << (i * 8u);
            }
            // Sign-extend relative LCN delta.
            if (runs[pos + off_sz - 1] & 0x80u) {
                for (uint8_t i = off_sz; i < 8; ++i) {
                    delta |= static_cast<int64_t>(0xFFULL) << (i * 8u);
                }
            }
            pos += off_sz;
            cur_lcn += delta;
            if (cur_lcn < 0) return false;
            out.push_back({ static_cast<uint64_t>(cur_lcn), cluster_cnt });
        }
    }
    return !out.empty();
}

COLORREF disk_ext_color(std::wstring_view ext) noexcept {
    auto eq = [&](const wchar_t* s) { return _wcsicmp(std::wstring(ext).c_str(), s) == 0; };
    if (eq(L".mp4") || eq(L".mkv") || eq(L".avi") || eq(L".mov") || eq(L".webm") || eq(L".wmv") || eq(L".m4v"))
        return RGB(0xC8, 0x6A, 0x4E); // Video (Terracotta)
    if (eq(L".zip") || eq(L".rar") || eq(L".7z") || eq(L".tar") || eq(L".gz") || eq(L".xz") || eq(L".cab") || eq(L".zst"))
        return RGB(0xC6, 0x94, 0x3E); // Archives (Amber)
    if (eq(L".iso") || eq(L".vhd") || eq(L".vhdx") || eq(L".vmdk") || eq(L".img") || eq(L".wim") || eq(L".esd"))
        return RGB(0x8D, 0x66, 0xA8); // Disk Images / VMs (Plum)
    if (eq(L".exe") || eq(L".dll") || eq(L".sys") || eq(L".msi") || eq(L".pdb") || eq(L".lib") || eq(L".ocx"))
        return RGB(0x4E, 0x88, 0xB8); // Executables / System (Steel Blue)
    if (eq(L".pak") || eq(L".bin") || eq(L".dat") || eq(L".gguf") || eq(L".safetensors") || eq(L".onnx") || eq(L".pt") || eq(L".uasset"))
        return RGB(0x3F, 0x99, 0x8C); // Models / Game Data (Teal)
    if (eq(L".png") || eq(L".jpg") || eq(L".jpeg") || eq(L".webp") || eq(L".psd") || eq(L".bmp") || eq(L".gif") || eq(L".tif") || eq(L".svg"))
        return RGB(0x5E, 0x9A, 0x64); // Images (Sage)
    if (eq(L".pdf") || eq(L".docx") || eq(L".doc") || eq(L".xlsx") || eq(L".pptx") || eq(L".txt") || eq(L".md") || eq(L".csv"))
        return RGB(0x6B, 0x80, 0xC2); // Documents (Indigo)
    if (eq(L".mp3") || eq(L".wav") || eq(L".flac") || eq(L".ogg") || eq(L".m4a") || eq(L".aac"))
        return RGB(0xB8, 0x67, 0x84); // Audio (Dusty Rose)
    if (eq(L".cpp") || eq(L".c") || eq(L".h") || eq(L".hpp") || eq(L".rs") || eq(L".py") || eq(L".js") || eq(L".ts") || eq(L".json") || eq(L".html"))
        return RGB(0x4F, 0x97, 0xB2); // Code (Slate Cyan)

    // Deterministic muted palette fallback for other extensions.
    static constexpr COLORREF kFallbacks[] = {
        RGB(0x5B, 0x84, 0x9C), RGB(0x8E, 0x7A, 0x5E), RGB(0x68, 0x8C, 0x7C),
        RGB(0x88, 0x72, 0x8C), RGB(0x76, 0x86, 0x5A), RGB(0x9C, 0x74, 0x68)
    };
    uint32_t h = 2166136261u;
    for (wchar_t c : ext) {
        h ^= static_cast<uint32_t>(towlower(c));
        h *= 16777619u;
    }
    return kFallbacks[h % (sizeof(kFallbacks) / sizeof(kFallbacks[0]))];
}

std::wstring format_age_short(int age_days) {
    if (age_days < 0) return L"-";
    if (age_days == 0) return L"Today";
    if (age_days == 1) return L"1d ago";
    if (age_days < 60) return std::to_wstring(age_days) + L"d ago";
    if (age_days < 365) return std::to_wstring(age_days / 30) + L"mo ago";
    wchar_t buf[32];
    swprintf_s(buf, L"%.1fy ago", static_cast<double>(age_days) / 365.25);
    return buf;
}

std::wstring DiskScanResult::node_name(uint32_t idx) const {
    if (idx >= nodes.size()) return {};
    const auto& nd = nodes[idx];
    if (nd.name_len == 0 || nd.name_off + nd.name_len > name_arena.size()) return {};
    return utf8_to_wide_fast(name_arena.data() + nd.name_off, nd.name_len);
}

std::wstring DiskScanResult::node_full_path(uint32_t idx) const {
    if (idx >= nodes.size()) return {};
    if (idx == 0) return target_path;
    uint32_t chain[128];
    int depth = 0;
    uint32_t cur = idx;
    while (cur != 0 && cur != DISK_NODE_NONE && cur < nodes.size() && depth < 128) {
        chain[depth++] = cur;
        cur = nodes[cur].parent_idx;
    }
    std::wstring out = target_path;
    if (!out.empty() && out.back() != L'\\') out.push_back(L'\\');
    for (int i = depth - 1; i >= 0; --i) {
        if (i < depth - 1) out.push_back(L'\\');
        out += node_name(chain[i]);
    }
    return out;
}

int64_t DiskScanResult::node_effective_touch_time(uint32_t idx) const noexcept {
    if (idx >= nodes.size()) return 0;
    const auto& nd = nodes[idx];
    return std::max(nd.last_write, nd.last_access);
}

int DiskScanResult::node_age_days(uint32_t idx, int64_t now_ft) const noexcept {
    int64_t t = node_effective_touch_time(idx);
    if (t <= 0 || t > now_ft) return (t > now_ft) ? 0 : -1;
    constexpr int64_t kTicksPerDay = 86400LL * 10000000LL;
    return static_cast<int>((now_ft - t) / kTicksPerDay);
}

void DiskScanResult::mark_deleted(uint32_t idx) {
    if (idx == 0 || idx >= nodes.size()) return;
    auto& target = nodes[idx];
    if (target.flags & DISK_FLAG_DELETED) return;

    const uint64_t sub_sz  = target.size;
    const uint64_t sub_alc = target.allocated;
    const uint32_t sub_fc  = target.file_count;
    const uint32_t sub_dc  = target.folder_count + ((target.flags & DISK_FLAG_DIR) ? 1u : 0u);

    // Mark entire subtree deleted and subtract from ext_stats.
    std::vector<uint32_t> stack{ idx };
    while (!stack.empty()) {
        uint32_t u = stack.back();
        stack.pop_back();
        auto& un = nodes[u];
        if (un.flags & DISK_FLAG_DELETED) continue;
        un.flags |= DISK_FLAG_DELETED;
        if (!(un.flags & DISK_FLAG_DIR) && un.ext_id != DISK_EXT_NONE && un.ext_id < ext_stats.size()) {
            auto& es = ext_stats[un.ext_id];
            es.total_size      = (es.total_size >= un.size) ? (es.total_size - un.size) : 0;
            es.total_allocated = (es.total_allocated >= un.allocated) ? (es.total_allocated - un.allocated) : 0;
            es.file_count      = (es.file_count > 0) ? (es.file_count - 1) : 0;
        }
        for (uint32_t c = un.first_child; c != DISK_NODE_NONE; c = nodes[c].next_sibling) {
            stack.push_back(c);
        }
    }

    // Propagate subtraction up to root in O(depth).
    uint32_t p = target.parent_idx;
    while (p != DISK_NODE_NONE && p < nodes.size()) {
        auto& pn = nodes[p];
        pn.size         = (pn.size >= sub_sz) ? (pn.size - sub_sz) : 0;
        pn.allocated    = (pn.allocated >= sub_alc) ? (pn.allocated - sub_alc) : 0;
        pn.file_count   = (pn.file_count >= sub_fc) ? (pn.file_count - sub_fc) : 0;
        pn.folder_count = (pn.folder_count >= sub_dc) ? (pn.folder_count - sub_dc) : 0;
        if (p == 0) break;
        p = pn.parent_idx;
    }
}

std::vector<uint32_t> DiskScanResult::query_largest_files(
    std::wstring_view filter_text,
    uint16_t filter_ext_id,
    size_t max_results
) const {
    std::string q = wide_to_utf8_lower(filter_text);
    std::vector<uint32_t> out;
    out.reserve(std::min<size_t>(nodes.size() / 8 + 64, 65536));

    for (uint32_t i = 1; i < static_cast<uint32_t>(nodes.size()); ++i) {
        const auto& nd = nodes[i];
        if (nd.flags & (DISK_FLAG_DIR | DISK_FLAG_DELETED)) continue;
        if (nd.allocated == 0 && nd.size == 0) continue;
        if (filter_ext_id != DISK_EXT_NONE && nd.ext_id != filter_ext_id) continue;
        if (!q.empty() && !contains_icase_ascii(name_arena.data() + nd.name_off, nd.name_len, q)) continue;
        out.push_back(i);
    }

    auto cmp = [&](uint32_t a, uint32_t b) {
        if (nodes[a].allocated != nodes[b].allocated) return nodes[a].allocated > nodes[b].allocated;
        return nodes[a].size > nodes[b].size;
    };
    if (out.size() > max_results) {
        std::nth_element(out.begin(), out.begin() + static_cast<ptrdiff_t>(max_results), out.end(), cmp);
        out.resize(max_results);
    }
    std::sort(out.begin(), out.end(), cmp);
    return out;
}

std::vector<uint32_t> DiskScanResult::query_rarely_used_files(
    int min_age_days,
    uint64_t min_bytes,
    std::wstring_view filter_text,
    uint16_t filter_ext_id,
    size_t max_results
) const {
    const int64_t now_ft = current_filetime();
    constexpr int64_t kTicksPerDay = 86400LL * 10000000LL;
    const int64_t cutoff_ft = now_ft - static_cast<int64_t>(min_age_days) * kTicksPerDay;

    std::string q = wide_to_utf8_lower(filter_text);
    std::vector<uint32_t> out;
    out.reserve(4096);

    for (uint32_t i = 1; i < static_cast<uint32_t>(nodes.size()); ++i) {
        const auto& nd = nodes[i];
        if (nd.flags & (DISK_FLAG_DIR | DISK_FLAG_DELETED)) continue;
        uint64_t sz = (nd.allocated > 0) ? nd.allocated : nd.size;
        if (sz < min_bytes) continue;
        int64_t touched = std::max(nd.last_write, nd.last_access);
        if (touched <= 0 || touched > cutoff_ft) continue;
        if (filter_ext_id != DISK_EXT_NONE && nd.ext_id != filter_ext_id) continue;
        if (!q.empty() && !contains_icase_ascii(name_arena.data() + nd.name_off, nd.name_len, q)) continue;
        out.push_back(i);
    }

    auto cmp = [&](uint32_t a, uint32_t b) {
        if (nodes[a].allocated != nodes[b].allocated) return nodes[a].allocated > nodes[b].allocated;
        return nodes[a].size > nodes[b].size;
    };
    if (out.size() > max_results) {
        std::nth_element(out.begin(), out.begin() + static_cast<ptrdiff_t>(max_results), out.end(), cmp);
        out.resize(max_results);
    }
    std::sort(out.begin(), out.end(), cmp);
    return out;
}

std::shared_ptr<DiskScanResult> run_disk_scan_sync(
    const std::wstring& target_path,
    const std::atomic<bool>& cancel_flag,
    std::atomic<uint64_t>* progress_files,
    std::atomic<uint64_t>* progress_bytes
) {
    auto res = std::make_shared<DiskScanResult>();
    res->target_path = normalize_dir_path(target_path);
    if (res->target_path.empty()) res->target_path = L"C:\\";

    const double t0 = qpc_now_ms();
    bool is_drive_root = (res->target_path.size() == 3 && res->target_path[1] == L':' && res->target_path[2] == L'\\');

    bool scanned = false;
    if (is_drive_root) {
        wchar_t fs[32]{};
        if (GetVolumeInformationW(res->target_path.c_str(), nullptr, 0, nullptr, nullptr, nullptr, fs, 32) &&
            _wcsicmp(fs, L"NTFS") == 0) {
            if (scan_volume_raw_mft(res->target_path[0], *res, cancel_flag, progress_files, progress_bytes)) {
                res->used_raw_mft = true;
                res->method_label = L"NTFS $MFT";
                scanned = true;
            }
        }
    }

    if (!scanned && !cancel_flag.load(std::memory_order_relaxed)) {
        res->used_raw_mft = false;
        res->method_label = L"NtQuery";
        scanned = scan_folder_parallel_ntquery(res->target_path, *res, cancel_flag, progress_files, progress_bytes);
    }

    if (scanned && !res->cancelled) {
        finalize_disk_tree(*res);
    } else if (!res->cancelled && res->error_message.empty()) {
        res->error_message = L"Unable to scan " + res->target_path;
    }

    res->scan_ms = qpc_now_ms() - t0;
    return res;
}

void TreemapSurface::release() {
    if (dc) { DeleteDC(dc); dc = nullptr; }
    if (bmp) { DeleteObject(bmp); bmp = nullptr; }
    width = height = 0;
    root_idx = DISK_NODE_NONE;
    blocks.clear();
}

uint32_t TreemapSurface::hit_test(int x, int y) const noexcept {
    POINT pt{ x, y };
    for (size_t i = blocks.size(); i-- > 0;) {
        if (PtInRect(&blocks[i].rc, pt)) return blocks[i].node_idx;
    }
    return DISK_NODE_NONE;
}

void render_squarified_cushion_treemap(
    const DiskScanResult& scan,
    uint32_t root_idx,
    int width,
    int height,
    bool dark,
    uint16_t highlight_ext,
    TreemapSurface& surface
) {
    if (width <= 4 || height <= 4 || root_idx >= scan.nodes.size()) {
        surface.release();
        return;
    }

    if (!surface.dc || !surface.bmp || surface.width != width || surface.height != height) {
        surface.release();
        BITMAPINFO bmi{};
        bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bmi.bmiHeader.biWidth = width;
        bmi.bmiHeader.biHeight = -height;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        HDC scr = GetDC(nullptr);
        surface.dc = CreateCompatibleDC(scr);
        void* bits = nullptr;
        surface.bmp = CreateDIBSection(scr, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
        ReleaseDC(nullptr, scr);
        if (!surface.dc || !surface.bmp || !bits) {
            surface.release();
            return;
        }
        SelectObject(surface.dc, surface.bmp);
        surface.width = width;
        surface.height = height;
    }

    DIBSECTION ds{};
    if (GetObjectW(surface.bmp, sizeof(ds), &ds) == 0 || !ds.dsBm.bmBits) return;
    auto* pixels = static_cast<uint32_t*>(ds.dsBm.bmBits);
    const uint32_t bg_px = dark ? 0xFF191919u : 0xFFF3F5F8u;
    std::fill_n(pixels, static_cast<size_t>(width) * height, bg_px);

    surface.blocks.clear();
    surface.blocks.reserve(1024);
    surface.root_idx = root_idx;
    surface.highlight_ext = highlight_ext;
    surface.dark = dark;

    CushionSurf init_surf{};
    squarify_recurse(
        scan, root_idx,
        0.0f, 0.0f, static_cast<float>(width), static_cast<float>(height),
        init_surf, 0.55f, 0, highlight_ext, dark,
        pixels, width, height, surface.blocks
    );

    // Draw clean, readable labels on large treemap blocks (>= 74x24 px) directly into the cached DIB.
    HFONT lbl_font = CreateFontW(-12, 0, 0, 0, FW_SEMIBOLD, FALSE, FALSE, FALSE,
                                 DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                                 CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Segoe UI Variable Small");
    if (lbl_font) {
        HGDIOBJ old_f = SelectObject(surface.dc, lbl_font);
        SetBkMode(surface.dc, TRANSPARENT);
        for (const auto& blk : surface.blocks) {
            int bw = blk.rc.right - blk.rc.left;
            int bh = blk.rc.bottom - blk.rc.top;
            if (bw < 74 || bh < 22 || blk.node_idx >= scan.nodes.size()) continue;
            bool dimmed = (highlight_ext != DISK_EXT_NONE && blk.ext_id != highlight_ext);
            if (dimmed) continue;
            const auto& nd = scan.nodes[blk.node_idx];
            uint64_t sz = (nd.allocated > 0) ? nd.allocated : nd.size;
            std::wstring txt = scan.node_name(blk.node_idx);
            if (bw >= 120 && sz > 0) txt += L" (" + format_file_size(sz) + L")";

            RECT sr{ blk.rc.left + 5, blk.rc.top + 3, blk.rc.right - 4, std::min<LONG>(blk.rc.bottom - 2, blk.rc.top + 20) };
            RECT sh = sr;
            OffsetRect(&sh, 1, 1);
            SetTextColor(surface.dc, RGB(12, 16, 22));
            DrawTextW(surface.dc, txt.c_str(), static_cast<int>(txt.size()), &sh,
                      DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
            SetTextColor(surface.dc, RGB(246, 249, 255));
            DrawTextW(surface.dc, txt.c_str(), static_cast<int>(txt.size()), &sr,
                      DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
        }
        SelectObject(surface.dc, old_f);
        DeleteObject(lbl_font);
    }
}

DiskAnalyzerEngine::~DiskAnalyzerEngine() {
    cancel();
}

void DiskAnalyzerEngine::cancel() {
    cancel_.store(true, std::memory_order_release);
    if (worker_.joinable()) worker_.join();
    scanning_.store(false, std::memory_order_release);
}

void DiskAnalyzerEngine::start_scan(HWND notify_hwnd, const std::wstring& target_path) {
    cancel();
    cancel_.store(false, std::memory_order_release);
    progress_files_.store(0, std::memory_order_relaxed);
    progress_bytes_.store(0, std::memory_order_relaxed);
    uint64_t tok = token_.fetch_add(1, std::memory_order_acq_rel) + 1;
    scanning_.store(true, std::memory_order_release);

    worker_ = std::thread([this, notify_hwnd, target_path, tok]() {
        set_current_thread_eco_qos();
        auto res = run_disk_scan_sync(target_path, cancel_, &progress_files_, &progress_bytes_);
        if (!cancel_.load(std::memory_order_acquire)) {
            AcquireSRWLockExclusive(&result_lock_);
            ready_result_ = std::move(res);
            ReleaseSRWLockExclusive(&result_lock_);
            scanning_.store(false, std::memory_order_release);
            if (notify_hwnd && IsWindow(notify_hwnd)) {
                PostMessageW(notify_hwnd, WM_APP_DISK_SCAN_DONE, static_cast<WPARAM>(tok), 0);
            }
        } else {
            scanning_.store(false, std::memory_order_release);
        }
    });
}

std::shared_ptr<DiskScanResult> DiskAnalyzerEngine::take_result() {
    AcquireSRWLockExclusive(&result_lock_);
    auto r = std::move(ready_result_);
    ReleaseSRWLockExclusive(&result_lock_);
    return r;
}
