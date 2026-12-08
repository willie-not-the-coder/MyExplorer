#include "media_viewer.hpp"

#include <mfplay.h>
#include <propvarutil.h>
#include <wincodec.h>
#include <windowsx.h>

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <cwctype>

#include "nt_enum.hpp"
#include "shell_bridge.hpp"

namespace {

static constexpr GUID kMfpPos100ns = { 0, 0, 0, { 0, 0, 0, 0, 0, 0, 0, 0 } };
static constexpr GUID kIidMfpCallback = {
    0x766c8ffb, 0x5fdb, 0x4fea, { 0xa2, 0x8d, 0xb9, 0x12, 0x99, 0x6f, 0x51, 0xbd }
};

enum ViewerBtnId : int {
    VBTN_CLOSE = 1,
    VBTN_PREV,
    VBTN_NEXT,
    VBTN_ZOOM_OUT,
    VBTN_ZOOM_TOGGLE,
    VBTN_ZOOM_IN,
    VBTN_ROTATE,
    VBTN_FLIP,
    VBTN_COPY,
    VBTN_DELETE,
    VBTN_INFO,
    VBTN_HIDE_UI,
    VBTN_FULLSCREEN,
    VBTN_PLAY_PAUSE,
    VBTN_SEEK_BACK,
    VBTN_SEEK_FWD,
    VBTN_MUTE,
    VBTN_SPEED,
    VBTN_LOOP
};

constexpr float IMG_ZOOM_MIN = 0.10f;
constexpr float IMG_ZOOM_MAX = 16.0f;

inline bool pt_in(const RECT& r, POINT p) noexcept {
    return PtInRect(&r, p) != FALSE;
}

inline bool rects_intersect(const RECT& a, const RECT& b) noexcept {
    return !(a.right <= b.left || a.left >= b.right || a.bottom <= b.top || a.top >= b.bottom);
}

inline void fill_solid(HDC hdc, const RECT& r, COLORREF c) {
    if (r.right <= r.left || r.bottom <= r.top) return;
    HBRUSH br = CreateSolidBrush(c);
    FillRect(hdc, &r, br);
    DeleteObject(br);
}

inline void draw_round_rect(HDC hdc, const RECT& r, int rad, COLORREF fill, COLORREF border, bool has_border) {
    if (r.right <= r.left || r.bottom <= r.top) return;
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

inline void draw_glyph_centered(HDC hdc, HFONT font, wchar_t glyph, const RECT& r, COLORREF color) {
    if (!glyph || r.right <= r.left || r.bottom <= r.top) return;
    HGDIOBJ old_f = SelectObject(hdc, font);
    SetTextColor(hdc, color);
    SetBkMode(hdc, TRANSPARENT);
    RECT rr = r;
    DrawTextW(hdc, &glyph, 1, &rr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(hdc, old_f);
}

inline void draw_text_line(HDC hdc, HFONT font, std::wstring_view text, const RECT& r, COLORREF color, UINT flags) {
    if (text.empty() || r.right <= r.left || r.bottom <= r.top) return;
    HGDIOBJ old_f = SelectObject(hdc, font);
    SetTextColor(hdc, color);
    SetBkMode(hdc, TRANSPARENT);
    RECT rr = r;
    DrawTextW(hdc, text.data(), static_cast<int>(text.size()), &rr,
              flags | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
    SelectObject(hdc, old_f);
}

std::wstring format_mmss(int64_t t_100ns) {
    if (t_100ns < 0) t_100ns = 0;
    int64_t total_sec = t_100ns / 10000000LL;
    int64_t hrs = total_sec / 3600;
    int64_t mins = (total_sec % 3600) / 60;
    int64_t secs = total_sec % 60;
    wchar_t buf[32];
    if (hrs > 0) {
        swprintf_s(buf, L"%lld:%02lld:%02lld", static_cast<long long>(hrs),
                   static_cast<long long>(mins), static_cast<long long>(secs));
    } else {
        swprintf_s(buf, L"%02lld:%02lld", static_cast<long long>(mins), static_cast<long long>(secs));
    }
    return buf;
}

inline bool propvar_to_i64(const PROPVARIANT& pv, int64_t& out) noexcept {
    switch (pv.vt) {
        case VT_I8:   out = pv.hVal.QuadPart; return true;
        case VT_UI8:  out = static_cast<int64_t>(pv.uhVal.QuadPart); return true;
        case VT_I4:   out = pv.lVal; return true;
        case VT_UI4:  out = pv.ulVal; return true;
        case VT_INT:  out = pv.intVal; return true;
        case VT_UINT: out = pv.uintVal; return true;
        default:      return false;
    }
}

std::wstring filename_from_path(std::wstring_view path) {
    size_t sl = path.find_last_of(L"\\/");
    if (sl == std::wstring_view::npos) return std::wstring(path);
    return std::wstring(path.substr(sl + 1));
}

LRESULT CALLBACK video_host_wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* self = reinterpret_cast<MediaViewerOverlay*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    switch (msg) {
        case WM_ERASEBKGND: {
            RECT rc{};
            GetClientRect(hwnd, &rc);
            COLORREF bg = (self && self->is_fullscreen() && self->is_hud_hidden())
                        ? RGB(0x00, 0x00, 0x00)
                        : RGB(0x0B, 0x0B, 0x0D);
            fill_solid(reinterpret_cast<HDC>(wp), rc, bg);
            return 1;
        }
        case WM_MOUSEMOVE:
            if (self) {
                HWND parent = GetParent(hwnd);
                POINT pt{ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) };
                if (parent) MapWindowPoints(hwnd, parent, &pt, 1);
                self->on_mouse_move(pt);
            }
            return 0;
        case WM_SETCURSOR:
            if (self && LOWORD(lp) == HTCLIENT) {
                HWND parent = GetParent(hwnd);
                POINT pt{};
                GetCursorPos(&pt);
                if (parent) ScreenToClient(parent, &pt);
                if (self->on_set_cursor(pt)) return TRUE;
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        case WM_LBUTTONDOWN:
            if (self) {
                HWND parent = GetParent(hwnd);
                if (parent) SetFocus(parent);
                self->on_key_down(VK_SPACE);
            }
            return 0;
        case WM_RBUTTONUP:
            if (self) {
                HWND parent = GetParent(hwnd);
                if (parent) SetFocus(parent);
                POINT pt{ GET_X_LPARAM(lp), GET_Y_LPARAM(lp) };
                if (parent) MapWindowPoints(hwnd, parent, &pt, 1);
                self->on_rbutton_up(pt);
            }
            return 0;
        case WM_LBUTTONDBLCLK:
            if (self) {
                self->on_key_down('F');
            }
            return 0;
        case WM_MOUSEWHEEL: {
            HWND parent = GetParent(hwnd);
            if (parent) SendMessageW(parent, WM_MOUSEWHEEL, wp, lp);
            return 0;
        }
        case WM_MOUSEHWHEEL: {
            HWND parent = GetParent(hwnd);
            if (parent) SendMessageW(parent, WM_MOUSEHWHEEL, wp, lp);
            return 0;
        }
        case WM_KEYDOWN: {
            HWND parent = GetParent(hwnd);
            if (parent) SendMessageW(parent, WM_KEYDOWN, wp, lp);
            return 0;
        }
        default:
            return DefWindowProcW(hwnd, msg, wp, lp);
    }
}

} // namespace

// COM callback for Media Foundation MFPlay events (posts safely back to UI thread).
class MediaPlayerCallback final : public IMFPMediaPlayerCallback {
public:
    explicit MediaPlayerCallback(HWND notify_hwnd) : ref_(1), hwnd_(notify_hwnd) {}

    void detach() noexcept { hwnd_.store(nullptr, std::memory_order_release); }

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppv) override {
        if (!ppv) return E_POINTER;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, kIidMfpCallback)) {
            *ppv = static_cast<IMFPMediaPlayerCallback*>(this);
            AddRef();
            return S_OK;
        }
        *ppv = nullptr;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return static_cast<ULONG>(++ref_); }
    ULONG STDMETHODCALLTYPE Release() override {
        ULONG n = static_cast<ULONG>(--ref_);
        if (n == 0) delete this;
        return n;
    }

    void STDMETHODCALLTYPE OnMediaPlayerEvent(MFP_EVENT_HEADER* pEventHeader) override {
        if (!pEventHeader) return;
        HWND h = hwnd_.load(std::memory_order_acquire);
        if (!h) return;
        PostMessageW(h, WM_APP_MEDIA_EVENT,
                     static_cast<WPARAM>(pEventHeader->eEventType),
                     static_cast<LPARAM>(pEventHeader->hrEvent));
    }

private:
    std::atomic<LONG> ref_;
    std::atomic<HWND> hwnd_;
};

// Pure helpers

MediaKind classify_media_file(std::wstring_view path) noexcept {
    size_t dot = path.find_last_of(L'.');
    size_t slash = path.find_last_of(L"\\/");
    if (dot == std::wstring_view::npos) return MediaKind::None;
    if (slash != std::wstring_view::npos && dot < slash) return MediaKind::None;

    wchar_t ext[16]{};
    size_t n = 0;
    for (size_t i = dot; i < path.size() && n + 1 < 16; ++i) {
        ext[n++] = static_cast<wchar_t>(towlower(path[i]));
    }
    ext[n] = L'\0';

    static const wchar_t* const kImages[] = {
        L".png", L".jpg", L".jpeg", L".webp", L".bmp", L".gif",
        L".ico", L".tif", L".tiff", L".jfif", L".dib"
    };
    for (const wchar_t* e : kImages) {
        if (wcscmp(ext, e) == 0) return MediaKind::Image;
    }

    static const wchar_t* const kVideos[] = {
        L".mp4", L".m4v", L".mov", L".mkv", L".webm", L".avi",
        L".wmv", L".asf", L".mpg", L".mpeg", L".3gp"
    };
    for (const wchar_t* e : kVideos) {
        if (wcscmp(ext, e) == 0) return MediaKind::Video;
    }

    static const wchar_t* const kAudio[] = {
        L".mp3", L".wav", L".m4a", L".aac", L".flac", L".ogg", L".wma"
    };
    for (const wchar_t* e : kAudio) {
        if (wcscmp(ext, e) == 0) return MediaKind::Audio;
    }
    return MediaKind::None;
}

ZoomPanState zoom_at_anchor(ZoomPanState cur, float new_zoom,
                            float cursor_x, float cursor_y,
                            float view_cx, float view_cy) noexcept {
    float z0 = std::max(0.001f, cur.zoom);
    float z1 = std::clamp(new_zoom, IMG_ZOOM_MIN, IMG_ZOOM_MAX);
    float ratio = z1 / z0;
    float dx = cursor_x - view_cx;
    float dy = cursor_y - view_cy;
    return ZoomPanState{
        z1,
        cur.pan_x * ratio + dx * (1.0f - ratio),
        cur.pan_y * ratio + dy * (1.0f - ratio)
    };
}

MediaViewerOverlay::DecodedImage::~DecodedImage() {
    for (auto& f : frames) {
        if (f.bmp) { DeleteObject(f.bmp); f.bmp = nullptr; }
    }
}

// MediaViewerOverlay lifecycle

MediaViewerOverlay::MediaViewerOverlay() = default;

MediaViewerOverlay::~MediaViewerOverlay() {
    shutdown();
}

void MediaViewerOverlay::init(HWND parent, HINSTANCE hinst, UINT dpi, const ThemeColors& theme) {
    parent_ = parent;
    hinst_ = hinst;
    dpi_ = dpi;
    theme_ = theme;
    // Little's Law: spawn 0 threads and load 0 WIC/MediaFoundation DLLs until Media Viewer is opened.
}

void MediaViewerOverlay::ensure_decode_worker() {
    if (!blit_dc_) blit_dc_ = CreateCompatibleDC(nullptr);
    if (decode_worker_.joinable()) return;
    worker_stop_ = false;
    decode_worker_ = std::thread([this]() { decode_worker_loop(); });
}

void MediaViewerOverlay::stop_decode_worker() {
    {
        std::lock_guard<std::mutex> lk(decode_mtx_);
        worker_stop_ = true;
        decode_queue_.clear();
    }
    decode_cv_.notify_all();
    if (decode_worker_.joinable()) decode_worker_.join();
}

void MediaViewerOverlay::shutdown() {
    close();
    stop_decode_worker();

    if (video_host_) {
        DestroyWindow(video_host_);
        video_host_ = nullptr;
    }
    if (blit_dc_) {
        DeleteDC(blit_dc_);
        blit_dc_ = nullptr;
    }
    if (mfplay_mod_) {
        FreeLibrary(mfplay_mod_);
        mfplay_mod_ = nullptr;
    }
}

void MediaViewerOverlay::set_resources(const ThemeColors& theme, UINT dpi,
                                       HFONT font_ui, HFONT font_bold, HFONT font_small,
                                       HFONT font_icon, HFONT font_icon_sm) {
    theme_ = theme;
    dpi_ = dpi;
    font_ui_ = font_ui;
    font_bold_ = font_bold;
    font_small_ = font_small;
    font_icon_ = font_icon;
    font_icon_sm_ = font_icon_sm;
    if (open_) {
        layout_hud();
        sync_video_host_rect();
    }
}

void MediaViewerOverlay::set_bounds(const RECT& bounds) {
    bounds_ = bounds;
    if (open_) {
        layout_hud();
        sync_video_host_rect();
        if (cur_kind_ == MediaKind::Image && fit_mode_ && cur_img_ && !cur_img_->frames.empty()) {
            reset_fit(false);
        }
    }
}

void MediaViewerOverlay::set_fullscreen_state(bool fs) {
    fullscreen_ = fs;
    if (fs) {
        // Enter fullscreen directly in clean presentation view (edge-to-edge, no bars/text).
        hud_hidden_ = true;
        hud_locked_hidden_ = false;
        cursor_hidden_ = false;
        hover_btn_ = -1;
        hover_prev_ = hover_next_ = hover_seek_ = false;
    } else {
        hud_hidden_ = false;
        hud_locked_hidden_ = false;
        cursor_hidden_ = false;
        cancel_hud_idle_timer();
    }
    if (open_) {
        layout_hud();
        sync_video_host_rect();
        if (cur_kind_ == MediaKind::Image && fit_mode_ && cur_img_ && !cur_img_->frames.empty()) {
            reset_fit(false);
        }
        if (fullscreen_) schedule_hud_idle_timer();
        invalidate_all();
    }
}

void MediaViewerOverlay::toggle_hud_hidden() {
    if (!open_) return;
    if (hud_hidden_) {
        apply_hud_visibility(false, false);
    } else {
        apply_hud_visibility(true, true);
    }
}

std::wstring MediaViewerOverlay::current_path() const {
    if (!open_ || cur_index_ < 0 || cur_index_ >= static_cast<int>(playlist_.size())) return L"";
    return playlist_[cur_index_];
}

std::wstring MediaViewerOverlay::hover_tooltip() const {
    if (!open_ || hud_hidden_) return L"";
    if (hover_btn_ >= 0 && hover_btn_ < static_cast<int>(hud_btns_.size())) {
        return hud_btns_[hover_btn_].tooltip;
    }
    return L"";
}

bool MediaViewerOverlay::open(std::vector<std::wstring> playlist, int start_index, bool reduced_motion) {
    if (playlist.empty()) return false;
    playlist_ = std::move(playlist);
    cur_index_ = std::clamp(start_index, 0, static_cast<int>(playlist_.size()) - 1);
    reduced_motion_ = reduced_motion;
    open_ = true;
    hud_hidden_ = false;
    hud_locked_hidden_ = false;
    cursor_hidden_ = false;
    last_move_pt_ = { -1, -1 };
    hover_btn_ = -1;
    hover_prev_ = hover_next_ = hover_seek_ = false;
    panning_ = scrubbing_seek_ = scrubbing_vol_ = false;
    layout_hud();
    load_current_item();
    invalidate_all();
    return true;
}

void MediaViewerOverlay::close() {
    if (!open_) return;
    bool was_fs = fullscreen_;
    open_ = false;
    fullscreen_ = false;
    hud_hidden_ = false;
    hud_locked_hidden_ = false;
    cursor_hidden_ = false;
    cancel_hud_idle_timer();
    close_video_player();
    update_media_timer();
    clear_transform_and_scaled_cache();
    cur_img_.reset();
    stop_decode_worker();
    {
        std::lock_guard<std::mutex> lk(decode_mtx_);
        decode_queue_.clear();
        img_cache_.clear();
        img_lru_.clear();
    }
    if (blit_dc_) {
        DeleteDC(blit_dc_);
        blit_dc_ = nullptr;
    }
    playlist_.clear();
    cur_index_ = -1;
    cur_kind_ = MediaKind::None;
    status_error_.clear();
    panning_ = scrubbing_seek_ = scrubbing_vol_ = false;
    if (was_fs && on_toggle_fullscreen) on_toggle_fullscreen(false);
    if (on_closed) on_closed();
}

void MediaViewerOverlay::clear_transform_and_scaled_cache() {
    if (xform_bmp_) { DeleteObject(xform_bmp_); xform_bmp_ = nullptr; }
    xform_w_ = xform_h_ = 0;
    if (scaled_bmp_) { DeleteObject(scaled_bmp_); scaled_bmp_ = nullptr; }
    scaled_w_ = scaled_h_ = 0;
    scaled_src_ = nullptr;
}

void MediaViewerOverlay::load_current_item() {
    if (!open_ || cur_index_ < 0 || cur_index_ >= static_cast<int>(playlist_.size())) return;

    close_video_player();
    clear_transform_and_scaled_cache();
    cur_img_.reset();
    cur_frame_idx_ = 0;
    rot_steps_ = 0;
    flip_h_ = false;
    fit_mode_ = true;
    status_error_.clear();
    cur_file_bytes_ = 0;

    const std::wstring& path = playlist_[cur_index_];
    WIN32_FILE_ATTRIBUTE_DATA fad{};
    if (GetFileAttributesExW(path.c_str(), GetFileExInfoStandard, &fad)) {
        ULARGE_INTEGER li{};
        li.LowPart = fad.nFileSizeLow;
        li.HighPart = fad.nFileSizeHigh;
        cur_file_bytes_ = li.QuadPart;
    }

    cur_kind_ = classify_media_file(path);
    layout_hud();

    if (cur_kind_ == MediaKind::Image) {
        auto cached = find_cached_image(path);
        if (cached) {
            cur_img_ = cached;
            if (cur_img_->failed || cur_img_->frames.empty()) {
                status_error_ = L"Unable to decode this image file.";
            } else {
                reset_fit(false);
            }
        } else {
            request_decode_async(path, true);
        }
        // Prefetch immediate neighbors so Left/Right flick through 500+ screenshots in < 1 ms.
        if (playlist_.size() > 1) {
            int next_i = (cur_index_ + 1) % static_cast<int>(playlist_.size());
            if (classify_media_file(playlist_[next_i]) == MediaKind::Image && !find_cached_image(playlist_[next_i])) {
                request_decode_async(playlist_[next_i], false);
            }
            if (playlist_.size() > 2) {
                int prev_i = (cur_index_ + static_cast<int>(playlist_.size()) - 1) % static_cast<int>(playlist_.size());
                if (classify_media_file(playlist_[prev_i]) == MediaKind::Image && !find_cached_image(playlist_[prev_i])) {
                    request_decode_async(playlist_[prev_i], false);
                }
            }
        }
        update_media_timer();
    } else if (cur_kind_ == MediaKind::Video || cur_kind_ == MediaKind::Audio) {
        open_video_item(path);
    } else {
        status_error_ = L"Unsupported media format.";
        update_media_timer();
    }
    invalidate_all();
}

void MediaViewerOverlay::step_item(int delta) {
    if (!open_ || playlist_.size() <= 1) return;
    int n = static_cast<int>(playlist_.size());
    cur_index_ = (cur_index_ + delta % n + n) % n;
    last_nav_tick_ = GetTickCount64();
    load_current_item();
}

std::shared_ptr<MediaViewerOverlay::DecodedImage> MediaViewerOverlay::find_cached_image(const std::wstring& path) {
    std::lock_guard<std::mutex> lk(decode_mtx_);
    auto it = img_cache_.find(path);
    return (it != img_cache_.end()) ? it->second : nullptr;
}

void MediaViewerOverlay::request_decode_async(const std::wstring& path, bool high_priority) {
    ensure_decode_worker();
    {
        std::lock_guard<std::mutex> lk(decode_mtx_);
        if (img_cache_.count(path)) return;
        for (auto it = decode_queue_.begin(); it != decode_queue_.end(); ++it) {
            if (*it == path) {
                if (high_priority && it != decode_queue_.begin()) {
                    decode_queue_.erase(it);
                    decode_queue_.push_front(path);
                }
                return;
            }
        }
        if (high_priority) {
            // Drop stale prefetches during rapid flipping so the active image decodes immediately.
            if (decode_queue_.size() > 2) decode_queue_.resize(2);
            decode_queue_.push_front(path);
        } else {
            decode_queue_.push_back(path);
        }
        while (decode_queue_.size() > 6) decode_queue_.pop_back();
    }
    decode_cv_.notify_one();
}

void MediaViewerOverlay::trim_image_cache() {
    // Keep current + prev + next (max 3 decoded bitmaps in RAM).
    constexpr size_t MAX_SLOTS = 3;
    while (img_lru_.size() > MAX_SLOTS) {
        std::wstring victim = std::move(img_lru_.front());
        img_lru_.pop_front();
        if (cur_img_ && cur_img_->path == victim) {
            img_lru_.push_back(std::move(victim));
            if (img_lru_.size() <= MAX_SLOTS + 1) break;
            continue;
        }
        img_cache_.erase(victim);
    }
}

void MediaViewerOverlay::decode_worker_loop() {
    set_current_thread_eco_qos();
    HRESULT hr_co = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    IWICImagingFactory* factory = nullptr;
    if (SUCCEEDED(hr_co) || hr_co == RPC_E_CHANGED_MODE) {
        CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                         IID_PPV_ARGS(&factory));
    }

    for (;;) {
        std::wstring path;
        {
            std::unique_lock<std::mutex> lk(decode_mtx_);
            decode_cv_.wait(lk, [&]() { return worker_stop_ || !decode_queue_.empty(); });
            if (worker_stop_) break;
            path = std::move(decode_queue_.front());
            decode_queue_.pop_front();
            if (img_cache_.count(path)) continue;
        }

        auto decoded = decode_image_wic(path, factory);

        bool notify = false;
        {
            std::lock_guard<std::mutex> lk(decode_mtx_);
            if (!worker_stop_) {
                img_cache_[path] = decoded;
                img_lru_.push_back(path);
                trim_image_cache();
                notify = true;
            }
        }
        if (notify && parent_) {
            PostMessageW(parent_, WM_APP_MEDIA_READY, 0, 0);
        }
    }

    if (factory) factory->Release();
    if (SUCCEEDED(hr_co)) CoUninitialize();
}

std::shared_ptr<MediaViewerOverlay::DecodedImage> MediaViewerOverlay::decode_image_wic(
    const std::wstring& path, void* wic_factory_ptr) {
    auto res = std::make_shared<DecodedImage>();
    res->path = path;

    WIN32_FILE_ATTRIBUTE_DATA fad{};
    if (GetFileAttributesExW(path.c_str(), GetFileExInfoStandard, &fad)) {
        ULARGE_INTEGER li{};
        li.LowPart = fad.nFileSizeLow;
        li.HighPart = fad.nFileSizeHigh;
        res->file_bytes = li.QuadPart;
    }

    auto* factory = static_cast<IWICImagingFactory*>(wic_factory_ptr);
    if (!factory) { res->failed = true; return res; }

    IWICBitmapDecoder* decoder = nullptr;
    HRESULT hr = factory->CreateDecoderFromFilename(
        path.c_str(), nullptr, GENERIC_READ, WICDecodeMetadataCacheOnDemand, &decoder);
    if (FAILED(hr) || !decoder) {
        res->failed = true;
        return res;
    }

    UINT frame_count = 1;
    decoder->GetFrameCount(&frame_count);
    if (frame_count == 0) frame_count = 1;
    // Cap animated GIF frame count to bound memory on huge GIFs.
    const bool is_animated = (frame_count > 1);
    const UINT max_frames = is_animated ? std::min<UINT>(frame_count, 120) : 1;
    const UINT max_edge = is_animated ? 1600 : 4096;

    for (UINT fi = 0; fi < max_frames; ++fi) {
        IWICBitmapFrameDecode* frame = nullptr;
        if (FAILED(decoder->GetFrame(fi, &frame)) || !frame) continue;

        UINT sw = 0, sh = 0;
        frame->GetSize(&sw, &sh);
        if (sw == 0 || sh == 0) { frame->Release(); continue; }
        if (fi == 0) {
            res->orig_w = static_cast<int>(sw);
            res->orig_h = static_cast<int>(sh);
        }

        int delay_ms = 80;
        if (is_animated) {
            IWICMetadataQueryReader* mqr = nullptr;
            if (SUCCEEDED(frame->GetMetadataQueryReader(&mqr)) && mqr) {
                PROPVARIANT pv{};
                PropVariantInit(&pv);
                if (SUCCEEDED(mqr->GetMetadataByName(L"/grctlext/Delay", &pv))) {
                    if (pv.vt == VT_UI2) delay_ms = std::max(20, static_cast<int>(pv.uiVal) * 10);
                }
                PropVariantClear(&pv);
                mqr->Release();
            }
        }

        UINT dw = sw, dh = sh;
        if (sw > max_edge || sh > max_edge) {
            double sc = std::min(static_cast<double>(max_edge) / sw, static_cast<double>(max_edge) / sh);
            dw = std::max<UINT>(1, static_cast<UINT>(std::lround(sw * sc)));
            dh = std::max<UINT>(1, static_cast<UINT>(std::lround(sh * sc)));
        }

        IWICBitmapSource* src = frame;
        IWICBitmapScaler* scaler = nullptr;
        if (dw != sw || dh != sh) {
            if (SUCCEEDED(factory->CreateBitmapScaler(&scaler)) && scaler &&
                SUCCEEDED(scaler->Initialize(frame, dw, dh, WICBitmapInterpolationModeFant))) {
                src = scaler;
            }
        }

        IWICFormatConverter* conv = nullptr;
        if (SUCCEEDED(factory->CreateFormatConverter(&conv)) && conv &&
            SUCCEEDED(conv->Initialize(src, GUID_WICPixelFormat32bppBGR,
                                       WICBitmapDitherTypeNone, nullptr, 0.0, WICBitmapPaletteTypeCustom))) {
            BITMAPINFO bmi{};
            bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
            bmi.bmiHeader.biWidth = static_cast<LONG>(dw);
            bmi.bmiHeader.biHeight = -static_cast<LONG>(dh); // top-down DIB
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;
            void* bits = nullptr;
            HBITMAP bmp = CreateDIBSection(nullptr, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
            if (bmp && bits) {
                const UINT stride = dw * 4;
                if (SUCCEEDED(conv->CopyPixels(nullptr, stride, stride * dh, static_cast<BYTE*>(bits)))) {
                    res->frames.push_back({ bmp, static_cast<int>(dw), static_cast<int>(dh), delay_ms });
                } else {
                    DeleteObject(bmp);
                }
            }
        }
        if (conv) conv->Release();
        if (scaler) scaler->Release();
        frame->Release();
    }

    decoder->Release();
    if (res->frames.empty()) res->failed = true;
    return res;
}

void MediaViewerOverlay::on_media_ready() {
    if (!open_ || cur_kind_ != MediaKind::Image || cur_index_ < 0 || cur_index_ >= static_cast<int>(playlist_.size())) return;
    if (cur_img_) return;

    auto cached = find_cached_image(playlist_[cur_index_]);
    if (!cached) return;

    cur_img_ = cached;
    cur_frame_idx_ = 0;
    if (cur_img_->failed || cur_img_->frames.empty()) {
        status_error_ = L"Unable to decode this image file.";
    } else {
        reset_fit(false);
        update_media_timer();
    }
    invalidate_all();
}

// Transform & viewport math

void MediaViewerOverlay::ensure_transformed_frame() {
    if (!cur_img_ || cur_img_->frames.empty()) return;
    if (rot_steps_ == 0 && !flip_h_) {
        if (xform_bmp_) { DeleteObject(xform_bmp_); xform_bmp_ = nullptr; }
        return;
    }
    size_t fi = cur_frame_idx_ % cur_img_->frames.size();
    if (xform_bmp_ && xform_rot_ == rot_steps_ && xform_flip_ == flip_h_ && xform_frame_idx_ == fi) {
        return;
    }
    if (xform_bmp_) { DeleteObject(xform_bmp_); xform_bmp_ = nullptr; }

    const auto& src = cur_img_->frames[fi];
    BITMAP bm{};
    if (!GetObjectW(src.bmp, sizeof(bm), &bm) || !bm.bmBits) return;
    const auto* sp = static_cast<const uint32_t*>(bm.bmBits);
    const int sw = src.w;
    const int sh = src.h;
    const bool swap_wh = (rot_steps_ == 1 || rot_steps_ == 3);
    const int dw = swap_wh ? sh : sw;
    const int dh = swap_wh ? sw : sh;

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = dw;
    bmi.bmiHeader.biHeight = -dh;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    void* dbits = nullptr;
    xform_bmp_ = CreateDIBSection(nullptr, &bmi, DIB_RGB_COLORS, &dbits, nullptr, 0);
    if (!xform_bmp_ || !dbits) return;

    auto* dp = static_cast<uint32_t*>(dbits);
    for (int y = 0; y < sh; ++y) {
        const uint32_t* row = sp + static_cast<size_t>(y) * sw;
        for (int x = 0; x < sw; ++x) {
            int fx = flip_h_ ? (sw - 1 - x) : x;
            int dx = 0, dy = 0;
            switch (rot_steps_ & 3) {
                case 0: dx = fx;          dy = y;           break;
                case 1: dx = sh - 1 - y;  dy = fx;          break;
                case 2: dx = sw - 1 - fx; dy = sh - 1 - y;  break;
                case 3: dx = y;           dy = sw - 1 - fx; break;
            }
            dp[static_cast<size_t>(dy) * dw + dx] = row[x];
        }
    }
    xform_w_ = dw;
    xform_h_ = dh;
    xform_rot_ = rot_steps_;
    xform_flip_ = flip_h_;
    xform_frame_idx_ = fi;
    scaled_src_ = nullptr; // force scaled cache rebuild
}

HBITMAP MediaViewerOverlay::active_source_bitmap(int& out_w, int& out_h) {
    out_w = out_h = 0;
    if (!cur_img_ || cur_img_->frames.empty()) return nullptr;
    size_t fi = cur_frame_idx_ % cur_img_->frames.size();
    if (rot_steps_ != 0 || flip_h_) {
        ensure_transformed_frame();
        if (xform_bmp_) {
            out_w = xform_w_;
            out_h = xform_h_;
            return xform_bmp_;
        }
    }
    out_w = cur_img_->frames[fi].w;
    out_h = cur_img_->frames[fi].h;
    return cur_img_->frames[fi].bmp;
}

float MediaViewerOverlay::compute_fit_zoom(int img_w, int img_h) const noexcept {
    if (img_w <= 0 || img_h <= 0) return 1.0f;
    int pad = dpi_scale(28, dpi_);
    float vw = static_cast<float>(std::max<int>(64, (rc_viewport_.right - rc_viewport_.left) - pad * 2));
    float vh = static_cast<float>(std::max<int>(64, (rc_viewport_.bottom - rc_viewport_.top) - pad * 2));
    float z = std::min(vw / static_cast<float>(img_w), vh / static_cast<float>(img_h));
    // Never upscale small images beyond 100% in Fit mode (crisp native pixels).
    return std::clamp(std::min(1.0f, z), IMG_ZOOM_MIN, IMG_ZOOM_MAX);
}

void MediaViewerOverlay::reset_fit(bool animate) {
    int iw = 0, ih = 0;
    if (!active_source_bitmap(iw, ih)) return;
    fit_mode_ = true;
    float fz_pct = compute_fit_zoom(iw, ih) * 100.0f;
    if (!animate || reduced_motion_) {
        zoom_spring_.snap(fz_pct);
        pan_x_spring_.snap(0.0f);
        pan_y_spring_.snap(0.0f);
    } else {
        zoom_spring_.set_target(fz_pct, false);
        pan_x_spring_.set_target(0.0f, false);
        pan_y_spring_.set_target(0.0f, false);
        if (on_request_anim) on_request_anim();
    }
    invalidate_all();
}

void MediaViewerOverlay::clamp_pan_targets() {
    int iw = 0, ih = 0;
    if (!active_source_bitmap(iw, ih)) return;
    float z = std::clamp(zoom_spring_.target * 0.01f, IMG_ZOOM_MIN, IMG_ZOOM_MAX);
    float dw = static_cast<float>(iw) * z;
    float dh = static_cast<float>(ih) * z;
    float vw = static_cast<float>(std::max<int>(1, rc_viewport_.right - rc_viewport_.left));
    float vh = static_cast<float>(std::max<int>(1, rc_viewport_.bottom - rc_viewport_.top));
    float max_px = std::max(0.0f, (dw - vw) * 0.5f + dpi_scale(24, dpi_));
    float max_py = std::max(0.0f, (dh - vh) * 0.5f + dpi_scale(24, dpi_));
    if (dw <= vw) max_px = 0.0f;
    if (dh <= vh) max_py = 0.0f;
    pan_x_spring_.target = std::clamp(pan_x_spring_.target, -max_px, max_px);
    pan_y_spring_.target = std::clamp(pan_y_spring_.target, -max_py, max_py);
}

void MediaViewerOverlay::apply_zoom(float target_zoom, POINT anchor_pt, bool animate) {
    int iw = 0, ih = 0;
    if (!active_source_bitmap(iw, ih)) return;
    float vcx = 0.5f * static_cast<float>(rc_viewport_.left + rc_viewport_.right);
    float vcy = 0.5f * static_cast<float>(rc_viewport_.top + rc_viewport_.bottom);
    ZoomPanState cur{
        (zoom_spring_.initialized ? zoom_spring_.target : zoom_spring_.value) * 0.01f,
        pan_x_spring_.initialized ? pan_x_spring_.target : pan_x_spring_.value,
        pan_y_spring_.initialized ? pan_y_spring_.target : pan_y_spring_.value
    };
    ZoomPanState nxt = zoom_at_anchor(cur, target_zoom,
                                      static_cast<float>(anchor_pt.x),
                                      static_cast<float>(anchor_pt.y),
                                      vcx, vcy);
    fit_mode_ = false;
    if (!animate || reduced_motion_) {
        zoom_spring_.snap(nxt.zoom * 100.0f);
        pan_x_spring_.snap(nxt.pan_x);
        pan_y_spring_.snap(nxt.pan_y);
        clamp_pan_targets();
        pan_x_spring_.snap(pan_x_spring_.target);
        pan_y_spring_.snap(pan_y_spring_.target);
    } else {
        zoom_spring_.set_target(nxt.zoom * 100.0f, false);
        pan_x_spring_.set_target(nxt.pan_x, false);
        pan_y_spring_.set_target(nxt.pan_y, false);
        clamp_pan_targets();
        if (on_request_anim) on_request_anim();
    }
    invalidate_all();
}

void MediaViewerOverlay::copy_current_image_to_clipboard() {
    int iw = 0, ih = 0;
    HBITMAP bmp = active_source_bitmap(iw, ih);
    if (!bmp || iw <= 0 || ih <= 0 || !parent_) return;

    const size_t row_bytes = static_cast<size_t>(iw) * 4;
    const size_t img_bytes = row_bytes * static_cast<size_t>(ih);
    HGLOBAL hmem = GlobalAlloc(GMEM_MOVEABLE, sizeof(BITMAPINFOHEADER) + img_bytes);
    if (!hmem) return;

    auto* dst = static_cast<BYTE*>(GlobalLock(hmem));
    if (!dst) { GlobalFree(hmem); return; }

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = iw;
    bmi.bmiHeader.biHeight = ih; // bottom-up DIB for maximum CF_DIB app compatibility
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    std::memcpy(dst, &bmi.bmiHeader, sizeof(BITMAPINFOHEADER));

    HDC screen_dc = GetDC(nullptr);
    int got = GetDIBits(screen_dc, bmp, 0, static_cast<UINT>(ih),
                        dst + sizeof(BITMAPINFOHEADER), &bmi, DIB_RGB_COLORS);
    ReleaseDC(nullptr, screen_dc);
    GlobalUnlock(hmem);

    if (got == 0 || !OpenClipboard(parent_)) {
        GlobalFree(hmem);
        return;
    }
    EmptyClipboard();
    if (!SetClipboardData(CF_DIB, hmem)) {
        GlobalFree(hmem);
    }
    CloseClipboard();
}

void MediaViewerOverlay::delete_current_file(bool permanent) {
    if (!open_ || cur_index_ < 0 || cur_index_ >= static_cast<int>(playlist_.size())) return;
    std::wstring target = playlist_[cur_index_];
    // Close active video handle before deleting so file is not locked.
    if (cur_kind_ == MediaKind::Video || cur_kind_ == MediaKind::Audio) {
        close_video_player();
    }
    if (!shell_file_delete(parent_, { target }, permanent)) {
        if (cur_kind_ == MediaKind::Video || cur_kind_ == MediaKind::Audio) {
            open_video_item(target);
        }
        return;
    }
    {
        std::lock_guard<std::mutex> lk(decode_mtx_);
        img_cache_.erase(target);
    }
    playlist_.erase(playlist_.begin() + cur_index_);
    if (on_file_deleted) on_file_deleted(target);
    if (playlist_.empty()) {
        close();
        return;
    }
    if (cur_index_ >= static_cast<int>(playlist_.size())) {
        cur_index_ = static_cast<int>(playlist_.size()) - 1;
    }
    load_current_item();
}

// Media Foundation hardware video/audio engine

void MediaViewerOverlay::ensure_video_host() {
    if (video_host_ || !parent_) return;
    static bool reg = false;
    if (!reg) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_DBLCLKS;
        wc.lpfnWndProc = video_host_wnd_proc;
        wc.hInstance = hinst_;
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = L"MyExplorerVideoHost";
        RegisterClassExW(&wc);
        reg = true;
    }
    video_host_ = CreateWindowExW(
        0, L"MyExplorerVideoHost", L"",
        WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
        0, 0, 100, 100, parent_, nullptr, hinst_, nullptr);
    if (video_host_) {
        SetWindowLongPtrW(video_host_, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
    }
}

void MediaViewerOverlay::open_video_item(const std::wstring& path) {
    close_video_player();
    ensure_video_host();
    if (!video_host_) {
        status_error_ = L"Failed to create native video surface.";
        return;
    }
    video_ready_ = false;
    video_playing_ = false;
    video_has_visual_ = (cur_kind_ == MediaKind::Video);
    video_native_w_ = video_native_h_ = 0;
    video_pos_100ns_ = 0;
    video_dur_100ns_ = 0;
    sync_video_host_rect();

    mp_cb_ = new MediaPlayerCallback(parent_);
    if (!mfplay_mod_) {
        mfplay_mod_ = LoadLibraryW(L"mfplay.dll");
    }
    using FnMfpCreate = HRESULT(STDAPICALLTYPE*)(LPCWSTR, BOOL, MFP_CREATION_OPTIONS,
                                                 IMFPMediaPlayerCallback*, HWND, IMFPMediaPlayer**);
    FnMfpCreate fn_create = nullptr;
    if (mfplay_mod_) {
        FARPROC fp = GetProcAddress(mfplay_mod_, "MFPCreateMediaPlayer");
        if (fp) std::memcpy(&fn_create, &fp, sizeof(fn_create));
    }
    HRESULT hr = fn_create
        ? fn_create(path.c_str(), TRUE /*fStartPlayback*/, MFP_OPTION_NONE,
                    mp_cb_, (cur_kind_ == MediaKind::Video) ? video_host_ : nullptr, &mp_)
        : E_FAIL;
    if (FAILED(hr) || !mp_) {
        close_video_player();
        status_error_ = L"Cannot play this media file (unsupported codec or unreadable file).";
        invalidate_all();
        return;
    }
    if (cur_kind_ == MediaKind::Video) {
        mp_->SetBorderColor(RGB(0x0B, 0x0B, 0x0D));
        ShowWindow(video_host_, SW_SHOWNOACTIVATE);
    } else {
        ShowWindow(video_host_, SW_HIDE);
    }
    video_playing_ = true;
    update_media_timer();
}

void MediaViewerOverlay::close_video_player() {
    if (mp_cb_) {
        mp_cb_->detach();
        mp_cb_->Release();
        mp_cb_ = nullptr;
    }
    if (mp_) {
        mp_->Shutdown();
        mp_->Release();
        mp_ = nullptr;
    }
    if (video_host_) {
        ShowWindow(video_host_, SW_HIDE);
    }
    video_ready_ = false;
    video_playing_ = false;
    video_has_visual_ = false;
    video_pos_100ns_ = 0;
    video_dur_100ns_ = 0;
    update_media_timer();
}

void MediaViewerOverlay::sync_video_host_rect() {
    if (!video_host_) return;
    if (open_ && cur_kind_ == MediaKind::Video && mp_) {
        int vx = rc_viewport_.left;
        int vy = rc_viewport_.top;
        int vw = std::max<int>(1, rc_viewport_.right - rc_viewport_.left);
        int vh = std::max<int>(1, rc_viewport_.bottom - rc_viewport_.top);
        MoveWindow(video_host_, vx, vy, vw, vh, TRUE);
        ShowWindow(video_host_, SW_SHOWNOACTIVATE);
        mp_->UpdateVideo();
    } else {
        ShowWindow(video_host_, SW_HIDE);
    }
}

void MediaViewerOverlay::on_media_event(WPARAM ev_type, LPARAM hr_val) {
    if (!open_ || !mp_) return;
    HRESULT hr = static_cast<HRESULT>(hr_val);
    auto et = static_cast<MFP_EVENT_TYPE>(ev_type);

    if (FAILED(hr) && (et == MFP_EVENT_TYPE_ERROR || et == MFP_EVENT_TYPE_MEDIAITEM_CREATED ||
                       et == MFP_EVENT_TYPE_MEDIAITEM_SET)) {
        status_error_ = L"Media playback error (codec missing or unsupported format).";
        video_playing_ = false;
        if (video_host_) ShowWindow(video_host_, SW_HIDE);
        update_media_timer();
        invalidate_all();
        return;
    }

    switch (et) {
        case MFP_EVENT_TYPE_MEDIAITEM_SET: {
            video_ready_ = true;
            PROPVARIANT pv{};
            PropVariantInit(&pv);
            int64_t dur = 0;
            if (SUCCEEDED(mp_->GetDuration(kMfpPos100ns, &pv)) && propvar_to_i64(pv, dur) && dur > 0) {
                video_dur_100ns_ = dur;
            }
            PropVariantClear(&pv);

            SIZE sz{}, ar{};
            if (SUCCEEDED(mp_->GetNativeVideoSize(&sz, &ar)) && sz.cx > 0 && sz.cy > 0) {
                video_native_w_ = sz.cx;
                video_native_h_ = sz.cy;
                video_has_visual_ = true;
            }
            mp_->SetVolume(video_volume_);
            mp_->SetMute(video_muted_ ? TRUE : FALSE);
            if (std::fabs(video_rate_ - 1.0f) > 0.01f) mp_->SetRate(video_rate_);
            video_playing_ = true;
            layout_hud();
            sync_video_host_rect();
            poll_video_progress();
            update_media_timer();
            invalidate_all();
            break;
        }
        case MFP_EVENT_TYPE_PLAY:
            video_ready_ = true;
            video_playing_ = true;
            poll_video_progress();
            layout_hud();
            update_media_timer();
            invalidate_hud_only();
            break;
        case MFP_EVENT_TYPE_PAUSE:
        case MFP_EVENT_TYPE_STOP:
            video_playing_ = false;
            layout_hud();
            update_media_timer();
            invalidate_hud_only();
            break;
        case MFP_EVENT_TYPE_PLAYBACK_ENDED:
            if (video_loop_) {
                video_seek_to_100ns(0);
                mp_->Play();
                video_playing_ = true;
            } else {
                video_playing_ = false;
                video_pos_100ns_ = video_dur_100ns_;
            }
            layout_hud();
            update_media_timer();
            invalidate_hud_only();
            break;
        default:
            break;
    }
}

void MediaViewerOverlay::video_toggle_play() {
    if (!mp_) return;
    if (video_playing_) {
        mp_->Pause();
        video_playing_ = false;
    } else {
        if (video_dur_100ns_ > 0 && video_pos_100ns_ >= video_dur_100ns_ - 2000000LL) {
            video_seek_to_100ns(0);
        }
        mp_->Play();
        video_playing_ = true;
    }
    layout_hud();
    update_media_timer();
    invalidate_hud_only();
}

void MediaViewerOverlay::video_seek_to_100ns(int64_t pos_100ns) {
    if (!mp_ || video_dur_100ns_ <= 0) return;
    int64_t clamped = std::clamp<int64_t>(pos_100ns, 0, video_dur_100ns_);
    PROPVARIANT pv{};
    PropVariantInit(&pv);
    pv.vt = VT_I8;
    pv.hVal.QuadPart = clamped;
    mp_->SetPosition(kMfpPos100ns, &pv);
    PropVariantClear(&pv);
    video_pos_100ns_ = clamped;
    invalidate_hud_only();
}

void MediaViewerOverlay::video_seek_relative_sec(double delta_sec) {
    video_seek_to_100ns(video_pos_100ns_ + static_cast<int64_t>(delta_sec * 10000000.0));
}

void MediaViewerOverlay::video_set_volume(float vol) {
    video_volume_ = std::clamp(vol, 0.0f, 1.0f);
    if (video_volume_ > 0.001f) video_muted_ = false;
    if (mp_) {
        mp_->SetVolume(video_volume_);
        mp_->SetMute(video_muted_ ? TRUE : FALSE);
    }
    invalidate_hud_only();
}

void MediaViewerOverlay::video_toggle_mute() {
    video_muted_ = !video_muted_;
    if (mp_) mp_->SetMute(video_muted_ ? TRUE : FALSE);
    layout_hud();
    invalidate_hud_only();
}

void MediaViewerOverlay::video_cycle_rate() {
    if (video_rate_ < 0.75f) video_rate_ = 1.0f;
    else if (video_rate_ < 1.25f) video_rate_ = 1.5f;
    else if (video_rate_ < 1.75f) video_rate_ = 2.0f;
    else video_rate_ = 0.5f;
    if (mp_) mp_->SetRate(video_rate_);
    layout_hud();
    invalidate_hud_only();
}

void MediaViewerOverlay::poll_video_progress() {
    if (!mp_ || scrubbing_seek_) return;
    if (video_dur_100ns_ <= 0) {
        PROPVARIANT dvar{};
        PropVariantInit(&dvar);
        int64_t dur = 0;
        if (SUCCEEDED(mp_->GetDuration(kMfpPos100ns, &dvar)) && propvar_to_i64(dvar, dur) && dur > 0) {
            video_dur_100ns_ = dur;
            video_ready_ = true;
        }
        PropVariantClear(&dvar);
    }
    PROPVARIANT pv{};
    PropVariantInit(&pv);
    int64_t pos = 0;
    if (SUCCEEDED(mp_->GetPosition(kMfpPos100ns, &pv)) && propvar_to_i64(pv, pos) && pos >= 0) {
        video_pos_100ns_ = pos;
    }
    PropVariantClear(&pv);
}

void MediaViewerOverlay::update_media_timer() {
    if (!parent_) return;
    UINT want_ms = 0;
    if (open_) {
        if (cur_kind_ == MediaKind::Image && cur_img_ && cur_img_->frames.size() > 1) {
            size_t fi = cur_frame_idx_ % cur_img_->frames.size();
            want_ms = static_cast<UINT>(std::clamp(cur_img_->frames[fi].delay_ms, 20, 2000));
        } else if ((cur_kind_ == MediaKind::Video || cur_kind_ == MediaKind::Audio) && video_playing_) {
            want_ms = 100;
        }
    }
    if (want_ms == 0) {
        if (media_timer_on_) {
            KillTimer(parent_, MEDIA_TIMER_ID);
            media_timer_on_ = false;
            media_timer_ms_ = 0;
        }
    } else if (!media_timer_on_ || media_timer_ms_ != want_ms) {
        SetTimer(parent_, MEDIA_TIMER_ID, want_ms, nullptr);
        media_timer_on_ = true;
        media_timer_ms_ = want_ms;
    }
}

void MediaViewerOverlay::on_media_timer() {
    if (!open_) {
        update_media_timer();
        return;
    }
    if (cur_kind_ == MediaKind::Image && cur_img_ && cur_img_->frames.size() > 1) {
        cur_frame_idx_ = (cur_frame_idx_ + 1) % cur_img_->frames.size();
        scaled_src_ = nullptr;
        update_media_timer();
        if (parent_) InvalidateRect(parent_, &rc_viewport_, FALSE);
    } else if ((cur_kind_ == MediaKind::Video || cur_kind_ == MediaKind::Audio) && video_playing_) {
        poll_video_progress();
        invalidate_hud_only();
    } else {
        update_media_timer();
    }
}

// Animation ticking (reuses ExplorerWindow's single spring timer -> 0 ms idle CPU)

bool MediaViewerOverlay::needs_anim_tick() const noexcept {
    if (!open_ || cur_kind_ != MediaKind::Image) return false;
    return !zoom_spring_.is_settled() || !pan_x_spring_.is_settled() || !pan_y_spring_.is_settled();
}

bool MediaViewerOverlay::step_anim(float dt) {
    if (!open_ || cur_kind_ != MediaKind::Image) return false;
    bool m = zoom_spring_.step(dt, reduced_motion_) |
             pan_x_spring_.step(dt, reduced_motion_) |
             pan_y_spring_.step(dt, reduced_motion_);
    if (m && parent_) {
        InvalidateRect(parent_, &bounds_, FALSE);
    }
    return m;
}

// HUD layout & painting

void MediaViewerOverlay::schedule_hud_idle_timer() {
    if (!parent_ || !open_ || !fullscreen_) return;
    SetTimer(parent_, MEDIA_HUD_TIMER_ID, 1800, nullptr);
}

void MediaViewerOverlay::cancel_hud_idle_timer() {
    if (parent_) KillTimer(parent_, MEDIA_HUD_TIMER_ID);
}

bool MediaViewerOverlay::is_pt_in_reveal_edge(POINT pt) const noexcept {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    int top_zone = S(48);
    int bot_zone = (cur_kind_ == MediaKind::Video || cur_kind_ == MediaKind::Audio) ? S(88) : S(64);
    return pt.y <= bounds_.top + top_zone || pt.y >= bounds_.bottom - bot_zone;
}

void MediaViewerOverlay::apply_hud_visibility(bool hidden, bool locked) {
    bool changed = (hud_hidden_ != hidden);
    hud_hidden_ = hidden;
    hud_locked_hidden_ = locked;
    if (hidden) {
        hover_btn_ = -1;
        hover_prev_ = hover_next_ = hover_seek_ = false;
    } else {
        cursor_hidden_ = false;
    }
    if (changed) {
        layout_hud();
        sync_video_host_rect();
        if (cur_kind_ == MediaKind::Image && fit_mode_ && cur_img_ && !cur_img_->frames.empty()) {
            reset_fit(false);
        }
        invalidate_all();
    }
    if (fullscreen_) {
        schedule_hud_idle_timer();
    } else {
        cancel_hud_idle_timer();
    }
}

void MediaViewerOverlay::on_hud_idle_timer() {
    cancel_hud_idle_timer();
    if (!open_ || !fullscreen_) return;
    if (panning_ || scrubbing_seek_ || scrubbing_vol_) {
        schedule_hud_idle_timer();
        return;
    }
    POINT pt{};
    GetCursorPos(&pt);
    if (parent_) ScreenToClient(parent_, &pt);

    // Keep controls open while pointer rests directly on top or bottom bar.
    if (!hud_hidden_ && (pt_in(rc_topbar_, pt) || pt_in(rc_bottombar_, pt))) {
        return;
    }
    if (!hud_hidden_) {
        apply_hud_visibility(true, false);
    }
    if (parent_ && GetForegroundWindow() == parent_ && pt_in(bounds_, pt)) {
        cursor_hidden_ = true;
        SetCursor(nullptr);
    }
}

void MediaViewerOverlay::layout_hud() {
    auto S = [&](int px) { return dpi_scale(px, dpi_); };
    const int L = bounds_.left;
    const int T = bounds_.top;
    const int R = bounds_.right;
    const int B = bounds_.bottom;
    const int W = std::max(1, R - L);
    const int H = std::max(1, B - T);

    hud_btns_.clear();
    rc_seek_track_ = {};
    rc_vol_track_ = {};

    if (hud_hidden_) {
        rc_topbar_ = {};
        rc_bottombar_ = {};
        rc_prev_btn_ = {};
        rc_next_btn_ = {};
        rc_viewport_ = bounds_;
        return;
    }

    const int top_h = S(44);
    const int bot_h = (cur_kind_ == MediaKind::Video || cur_kind_ == MediaKind::Audio) ? S(82) : S(56);

    rc_topbar_ = { L, T, R, T + top_h };
    rc_bottombar_ = { L, std::max<int>(rc_topbar_.bottom, B - bot_h), R, B };
    rc_viewport_ = { L, rc_topbar_.bottom, R, rc_bottombar_.top };

    // Left / right floating navigation chevrons for multi-file browsing.
    int nav_w = S(38), nav_h = S(58);
    int nav_y = rc_viewport_.top + std::max<int>(0, (rc_viewport_.bottom - rc_viewport_.top - nav_h) / 2);
    if (playlist_.size() > 1 && cur_kind_ != MediaKind::Video) {
        rc_prev_btn_ = { L + S(12), nav_y, L + S(12) + nav_w, nav_y + nav_h };
        rc_next_btn_ = { R - S(12) - nav_w, nav_y, R - S(12), nav_y + nav_h };
    } else {
        rc_prev_btn_ = {};
        rc_next_btn_ = {};
    }

    // Top-right buttons: Info, Hide UI, Fullscreen, Close
    int tb_sz = S(30);
    int tb_y = T + (top_h - tb_sz) / 2;
    int rx = R - S(10);
    hud_btns_.push_back({ VBTN_CLOSE, { rx - tb_sz, tb_y, rx, tb_y + tb_sz },
                          Icons::Close, L"", L"Close viewer (Esc)", false, true });
    rx -= tb_sz + S(4);
    hud_btns_.push_back({ VBTN_FULLSCREEN, { rx - tb_sz, tb_y, rx, tb_y + tb_sz },
                          fullscreen_ ? Icons::ExitFull : Icons::FullScreen, L"",
                          fullscreen_ ? L"Exit fullscreen (F)" : L"Fullscreen presentation (F)", fullscreen_, true });
    rx -= tb_sz + S(4);
    hud_btns_.push_back({ VBTN_HIDE_UI, { rx - tb_sz, tb_y, rx, tb_y + tb_sz },
                          Icons::HideUI, L"", L"Hide UI for presentation (U / Tab / Right-click)", false, true });
    rx -= tb_sz + S(4);
    hud_btns_.push_back({ VBTN_INFO, { rx - tb_sz, tb_y, rx, tb_y + tb_sz },
                          Icons::InfoPane, L"", L"Media info (I)", show_info_pill_, true });

    const bool multi = playlist_.size() > 1;

    if (cur_kind_ == MediaKind::Video || cur_kind_ == MediaKind::Audio) {
        // Timeline scrub bar along upper half of rc_bottombar_.
        int pad_x = S(22);
        int time_w = S(56);
        int tr_y = rc_bottombar_.top + S(12);
        int tr_h = S(16);
        rc_seek_track_ = { L + pad_x + time_w, tr_y, std::max(L + pad_x + time_w + S(60), R - pad_x - time_w), tr_y + tr_h };

        // Centered transport controls below timeline.
        int by = rc_bottombar_.top + S(36);
        int bh = S(34);
        int bw = S(34);
        int spd_w = S(44);
        int vol_w = S(72);
        int gap = S(4);
        wchar_t rbuf[16];
        swprintf_s(rbuf, L"%.1fx", video_rate_);

        int total_w = bw * 7 + spd_w + vol_w + gap * 10;
        int cx = L + std::max(S(10), (W - total_w) / 2);

        auto push_b = [&](int id, wchar_t g, const std::wstring& lbl, const wchar_t* tip, int w, bool act, bool en) {
            hud_btns_.push_back({ id, { cx, by, cx + w, by + bh }, g, lbl, tip, act, en });
            cx += w + gap;
        };
        push_b(VBTN_PREV, Icons::ChevronLeft, L"", L"Previous media (PgUp)", bw, false, multi);
        push_b(VBTN_SEEK_BACK, Icons::Back, L"", L"Seek -5s (Left)", bw, false, video_ready_);
        push_b(VBTN_PLAY_PAUSE, video_playing_ ? Icons::Pause : Icons::Play, L"", L"Play / Pause (Space)", bw, true, true);
        push_b(VBTN_SEEK_FWD, Icons::Forward, L"", L"Seek +5s (Right)", bw, false, video_ready_);
        push_b(VBTN_NEXT, Icons::ChevronRight, L"", L"Next media (PgDn)", bw, false, multi);
        cx += S(6);
        push_b(VBTN_MUTE, video_muted_ ? Icons::Mute : Icons::Volume, L"", L"Mute / Unmute (M)", bw, video_muted_, true);
        rc_vol_track_ = { cx, by + S(9), cx + vol_w, by + bh - S(9) };
        cx += vol_w + gap + S(6);
        push_b(VBTN_SPEED, 0, rbuf, L"Playback speed", spd_w, std::fabs(video_rate_ - 1.0f) > 0.01f, true);
        push_b(VBTN_LOOP, Icons::Repeat, L"", L"Loop playback (L)", bw, video_loop_, true);
        push_b(VBTN_DELETE, Icons::Delete, L"", L"Delete to Recycle Bin (Del)", bw, false, true);
    } else {
        // Centered Liquid Glass floating pill for Image mode.
        int bw = S(32);
        int pct_w = S(58);
        int bh = S(34);
        int gap = S(4);
        int total_w = bw * 8 + pct_w + gap * 8;
        int cx = L + std::max(S(10), (W - total_w) / 2);
        int by = rc_bottombar_.top + (H > S(100) ? (rc_bottombar_.bottom - rc_bottombar_.top - bh) / 2 : S(8));

        auto push_b = [&](int id, wchar_t g, const std::wstring& lbl, const wchar_t* tip, int w, bool act, bool en) {
            hud_btns_.push_back({ id, { cx, by, cx + w, by + bh }, g, lbl, tip, act, en });
            cx += w + gap;
        };
        int pct = std::clamp(static_cast<int>(std::lround(zoom_spring_.value)), 10, 1600);
        std::wstring pct_lbl = std::to_wstring(pct) + L"%";
        push_b(VBTN_PREV, Icons::ChevronLeft, L"", L"Previous (Left)", bw, false, multi);
        push_b(VBTN_ZOOM_OUT, Icons::ZoomOut, L"", L"Zoom out (-)", bw, false, true);
        push_b(VBTN_ZOOM_TOGGLE, 0, pct_lbl, L"Toggle Fit / 100% (0)", pct_w, !fit_mode_, true);
        push_b(VBTN_ZOOM_IN, Icons::ZoomIn, L"", L"Zoom in (+)", bw, false, true);
        push_b(VBTN_ROTATE, Icons::Rotate, L"", L"Rotate 90 deg (R)", bw, rot_steps_ != 0, true);
        push_b(VBTN_FLIP, Icons::Flip, L"", L"Flip horizontal (H)", bw, flip_h_, true);
        push_b(VBTN_COPY, Icons::Copy, L"", L"Copy image (Ctrl+C)", bw, false, true);
        push_b(VBTN_DELETE, Icons::Delete, L"", L"Delete to Recycle Bin (Del)", bw, false, true);
        push_b(VBTN_NEXT, Icons::ChevronRight, L"", L"Next (Right)", bw, false, multi);
    }
}

void MediaViewerOverlay::paint(HDC hdc, const RECT& dirty, LiquidMath::LiquidGlassRenderer& glass) {
    if (!open_) return;
    auto S = [&](int px) { return dpi_scale(px, dpi_); };

    int saved = SaveDC(hdc);
    IntersectClipRect(hdc, bounds_.left, bounds_.top, bounds_.right, bounds_.bottom);

    const COLORREF canvas_bg = (fullscreen_ && hud_hidden_)
                             ? RGB(0x00, 0x00, 0x00)
                             : (theme_.dark ? RGB(0x0E, 0x0F, 0x12) : RGB(0xF0, 0xF2, 0xF5));
    const COLORREF bar_bg    = theme_.dark ? RGB(0x16, 0x18, 0x1D) : RGB(0xF8, 0xF9, 0xFB);

    // 1. Paint canvas viewport
    if (rects_intersect(dirty, rc_viewport_)) {
        fill_solid(hdc, rc_viewport_, canvas_bg);

        if (!status_error_.empty()) {
            RECT er = rc_viewport_;
            draw_text_line(hdc, font_ui_, status_error_, er, theme_.error_text, DT_CENTER | DT_VCENTER);
        } else if (cur_kind_ == MediaKind::Image) {
            int iw = 0, ih = 0;
            HBITMAP bmp = active_source_bitmap(iw, ih);
            if (bmp && iw > 0 && ih > 0 && blit_dc_) {
                float z = std::clamp(zoom_spring_.value * 0.01f, IMG_ZOOM_MIN, IMG_ZOOM_MAX);
                int dw = std::max(1, static_cast<int>(std::lround(iw * z)));
                int dh = std::max(1, static_cast<int>(std::lround(ih * z)));
                float vcx = 0.5f * static_cast<float>(rc_viewport_.left + rc_viewport_.right);
                float vcy = 0.5f * static_cast<float>(rc_viewport_.top + rc_viewport_.bottom);
                int dx = static_cast<int>(std::lround(vcx + pan_x_spring_.value - dw * 0.5f));
                int dy = static_cast<int>(std::lround(vcy + pan_y_spring_.value - dh * 0.5f));

                int sv = SaveDC(hdc);
                IntersectClipRect(hdc, rc_viewport_.left, rc_viewport_.top, rc_viewport_.right, rc_viewport_.bottom);

                // Fast paths: 1:1 BitBlt, cached HALFTONE scaled DIB when settled, COLORONCOLOR during spring motion.
                if (dw == iw && dh == ih) {
                    HGDIOBJ old_b = SelectObject(blit_dc_, bmp);
                    BitBlt(hdc, dx, dy, dw, dh, blit_dc_, 0, 0, SRCCOPY);
                    SelectObject(blit_dc_, old_b);
                } else if (zoom_spring_.is_settled() && !panning_ && z < 3.0f && dw <= 3840 && dh <= 2160) {
                    if (scaled_src_ != bmp || scaled_w_ != dw || scaled_h_ != dh || !scaled_bmp_) {
                        if (scaled_bmp_) { DeleteObject(scaled_bmp_); scaled_bmp_ = nullptr; }
                        HDC dst_dc = CreateCompatibleDC(hdc);
                        scaled_bmp_ = CreateCompatibleBitmap(hdc, dw, dh);
                        if (dst_dc && scaled_bmp_) {
                            HGDIOBJ od = SelectObject(dst_dc, scaled_bmp_);
                            HGDIOBJ os = SelectObject(blit_dc_, bmp);
                            SetStretchBltMode(dst_dc, HALFTONE);
                            SetBrushOrgEx(dst_dc, 0, 0, nullptr);
                            StretchBlt(dst_dc, 0, 0, dw, dh, blit_dc_, 0, 0, iw, ih, SRCCOPY);
                            SelectObject(blit_dc_, os);
                            SelectObject(dst_dc, od);
                            scaled_src_ = bmp;
                            scaled_w_ = dw;
                            scaled_h_ = dh;
                        }
                        if (dst_dc) DeleteDC(dst_dc);
                    }
                    if (scaled_bmp_) {
                        HGDIOBJ ob = SelectObject(blit_dc_, scaled_bmp_);
                        BitBlt(hdc, dx, dy, dw, dh, blit_dc_, 0, 0, SRCCOPY);
                        SelectObject(blit_dc_, ob);
                    }
                } else {
                    HGDIOBJ ob = SelectObject(blit_dc_, bmp);
                    SetStretchBltMode(hdc, COLORONCOLOR);
                    StretchBlt(hdc, dx, dy, dw, dh, blit_dc_, 0, 0, iw, ih, SRCCOPY);
                    SelectObject(blit_dc_, ob);
                }

                // Subtle 1px crisp image frame (omitted in clean hidden-UI presentation mode)
                if (!hud_hidden_) {
                    HPEN fp = CreatePen(PS_SOLID, 1, theme_.border_subtle);
                    HGDIOBJ op = SelectObject(hdc, fp);
                    HGDIOBJ obr = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                    Rectangle(hdc, dx, dy, dx + dw, dy + dh);
                    SelectObject(hdc, obr);
                    SelectObject(hdc, op);
                    DeleteObject(fp);
                }

                RestoreDC(hdc, sv);
            } else {
                draw_text_line(hdc, font_ui_, L"Loading image...", rc_viewport_, theme_.text_secondary, DT_CENTER | DT_VCENTER);
            }
        } else if (cur_kind_ == MediaKind::Audio) {
            int cx = (rc_viewport_.left + rc_viewport_.right) / 2;
            int cy = (rc_viewport_.top + rc_viewport_.bottom) / 2;
            RECT card{ cx - S(160), cy - S(64), cx + S(160), cy + S(64) };
            draw_round_rect(hdc, card, S(14), bar_bg, theme_.border_subtle, true);
            RECT ico_r{ card.left, card.top + S(14), card.right, card.top + S(58) };
            draw_glyph_centered(hdc, font_icon_, Icons::Volume, ico_r, theme_.accent);
            RECT ttl_r{ card.left + S(16), card.top + S(62), card.right - S(16), card.top + S(90) };
            draw_text_line(hdc, font_bold_, filename_from_path(current_path()), ttl_r, theme_.text_primary, DT_CENTER | DT_VCENTER);
            RECT sub_r{ card.left + S(16), card.top + S(90), card.right - S(16), card.bottom - S(10) };
            std::wstring st = video_playing_ ? L"Playing audio" : L"Paused";
            draw_text_line(hdc, font_small_, st, sub_r, theme_.text_secondary, DT_CENTER | DT_VCENTER);
        }

        // Floating prev/next Liquid Glass chevrons for images
        auto style_glass = [&](bool hot) {
            return LiquidMath::LiquidGlassStyle{
                hot ? theme_.hover_bg : bar_bg,
                theme_.dark ? RGB(0xD8, 0xEC, 0xFF) : RGB(0xFF, 0xFF, 0xFF),
                theme_.accent,
                hot ? 0.86f : 0.62f,
                hot ? 0.34f : 0.16f,
                static_cast<float>(S(10)),
                static_cast<float>(S(2)),
                theme_.dark
            };
        };
        if (rc_prev_btn_.right > rc_prev_btn_.left) {
            glass.draw_pill(hdc, rc_prev_btn_, cursor_pt_, style_glass(hover_prev_), 1.0f, 0.0f);
            draw_glyph_centered(hdc, font_icon_, Icons::ChevronLeft, rc_prev_btn_, theme_.text_primary);
        }
        if (rc_next_btn_.right > rc_next_btn_.left) {
            glass.draw_pill(hdc, rc_next_btn_, cursor_pt_, style_glass(hover_next_), 1.0f, 0.0f);
            draw_glyph_centered(hdc, font_icon_, Icons::ChevronRight, rc_next_btn_, theme_.text_primary);
        }

        // Optional compact info overlay pill (toggle with I)
        if (show_info_pill_ && !hud_hidden_) {
            RECT ir{ rc_viewport_.left + S(16), rc_viewport_.top + S(14),
                     std::min<LONG>(rc_viewport_.right - S(16), rc_viewport_.left + S(330)),
                     rc_viewport_.top + S(116) };
            draw_round_rect(hdc, ir, S(10), bar_bg, theme_.border_subtle, true);
            int y = ir.top + S(10);
            auto row = [&](const std::wstring& k, const std::wstring& v) {
                RECT kr{ ir.left + S(12), y, ir.left + S(96), y + S(18) };
                RECT vr{ ir.left + S(98), y, ir.right - S(12), y + S(18) };
                draw_text_line(hdc, font_small_, k, kr, theme_.text_secondary, DT_LEFT | DT_VCENTER);
                draw_text_line(hdc, font_small_, v, vr, theme_.text_primary, DT_LEFT | DT_VCENTER);
                y += S(21);
            };
            row(L"File", filename_from_path(current_path()));
            if (cur_kind_ == MediaKind::Image && cur_img_ && cur_img_->orig_w > 0) {
                std::wstring dim = std::to_wstring(cur_img_->orig_w) + L" x " + std::to_wstring(cur_img_->orig_h) + L" px";
                if (cur_img_->frames.size() > 1) dim += L" (" + std::to_wstring(cur_img_->frames.size()) + L" frames)";
                row(L"Dimensions", dim);
            } else if (video_native_w_ > 0) {
                row(L"Resolution", std::to_wstring(video_native_w_) + L" x " + std::to_wstring(video_native_h_) + L" px");
            }
            row(L"Size", format_file_size(cur_file_bytes_));
            row(L"Position", std::to_wstring(cur_index_ + 1) + L" of " + std::to_wstring(playlist_.size()));
        }
    }

    // 2. Top bar
    if (rects_intersect(dirty, rc_topbar_)) {
        fill_solid(hdc, rc_topbar_, bar_bg);
        RECT sep{ rc_topbar_.left, rc_topbar_.bottom - 1, rc_topbar_.right, rc_topbar_.bottom };
        fill_solid(hdc, sep, theme_.border_subtle);

        int lx = rc_topbar_.left + S(14);
        int right_lim = rc_topbar_.right - S(150);
        wchar_t kind_ico = (cur_kind_ == MediaKind::Video) ? Icons::Video
                         : (cur_kind_ == MediaKind::Audio) ? Icons::Volume : Icons::Photo;
        RECT ki_r{ lx, rc_topbar_.top, lx + S(22), rc_topbar_.bottom };
        draw_glyph_centered(hdc, font_icon_, kind_ico, ki_r, theme_.accent);
        lx += S(26);

        std::wstring title = filename_from_path(current_path());
        std::wstring meta = L"   " + std::to_wstring(cur_index_ + 1) + L" / " + std::to_wstring(playlist_.size());
        if (cur_kind_ == MediaKind::Image && cur_img_ && cur_img_->orig_w > 0) {
            meta += L"   |   " + std::to_wstring(cur_img_->orig_w) + L" x " + std::to_wstring(cur_img_->orig_h);
        } else if (video_native_w_ > 0) {
            meta += L"   |   " + std::to_wstring(video_native_w_) + L" x " + std::to_wstring(video_native_h_);
        }
        if (cur_file_bytes_ > 0) meta += L"   |   " + format_file_size(cur_file_bytes_);

        SIZE tsz{};
        HGDIOBJ of = SelectObject(hdc, font_bold_);
        GetTextExtentPoint32W(hdc, title.c_str(), static_cast<int>(title.size()), &tsz);
        SelectObject(hdc, of);
        int max_title_w = std::max(S(80), (right_lim - lx) * 58 / 100);
        int tw = std::min<int>(tsz.cx + S(8), max_title_w);
        RECT tr{ lx, rc_topbar_.top, lx + tw, rc_topbar_.bottom };
        draw_text_line(hdc, font_bold_, title, tr, theme_.text_primary, DT_LEFT | DT_VCENTER);

        RECT mr{ lx + tw, rc_topbar_.top, right_lim, rc_topbar_.bottom };
        draw_text_line(hdc, font_small_, meta, mr, theme_.text_secondary, DT_LEFT | DT_VCENTER);
    }

    // 3. Bottom HUD bar
    if (rects_intersect(dirty, rc_bottombar_)) {
        fill_solid(hdc, rc_bottombar_, bar_bg);
        RECT sep{ rc_bottombar_.left, rc_bottombar_.top, rc_bottombar_.right, rc_bottombar_.top + 1 };
        fill_solid(hdc, sep, theme_.border_subtle);

        // Video timeline + volume sliders
        if (rc_seek_track_.right > rc_seek_track_.left) {
            RECT tl{ rc_bottombar_.left + S(14), rc_seek_track_.top, rc_seek_track_.left - S(8), rc_seek_track_.bottom };
            RECT tr{ rc_seek_track_.right + S(8), rc_seek_track_.top, rc_bottombar_.right - S(14), rc_seek_track_.bottom };
            draw_text_line(hdc, font_small_, format_mmss(video_pos_100ns_), tl, theme_.text_secondary, DT_RIGHT | DT_VCENTER);
            draw_text_line(hdc, font_small_, format_mmss(video_dur_100ns_), tr, theme_.text_secondary, DT_LEFT | DT_VCENTER);

            int cy = (rc_seek_track_.top + rc_seek_track_.bottom) / 2;
            int bar_h = (hover_seek_ || scrubbing_seek_) ? S(6) : S(4);
            RECT track{ rc_seek_track_.left, cy - bar_h / 2, rc_seek_track_.right, cy + bar_h / 2 };
            draw_round_rect(hdc, track, bar_h, theme_.drive_track, theme_.drive_track, false);

            double frac = (video_dur_100ns_ > 0)
                        ? std::clamp(static_cast<double>(video_pos_100ns_) / static_cast<double>(video_dur_100ns_), 0.0, 1.0)
                        : 0.0;
            int fill_x = track.left + static_cast<int>(std::lround((track.right - track.left) * frac));
            if (fill_x > track.left) {
                RECT filled{ track.left, track.top, fill_x, track.bottom };
                draw_round_rect(hdc, filled, bar_h, theme_.accent, theme_.accent, false);
            }
            int kr = (hover_seek_ || scrubbing_seek_) ? S(6) : S(5);
            HBRUSH kbr = CreateSolidBrush(theme_.text_primary);
            HPEN kp = CreatePen(PS_SOLID, 1, theme_.accent);
            HGDIOBJ ob = SelectObject(hdc, kbr);
            HGDIOBJ op = SelectObject(hdc, kp);
            Ellipse(hdc, fill_x - kr, cy - kr, fill_x + kr, cy + kr);
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            DeleteObject(kbr);
            DeleteObject(kp);
        }

        if (rc_vol_track_.right > rc_vol_track_.left) {
            int cy = (rc_vol_track_.top + rc_vol_track_.bottom) / 2;
            int bar_h = S(4);
            RECT vt{ rc_vol_track_.left, cy - bar_h / 2, rc_vol_track_.right, cy + bar_h / 2 };
            draw_round_rect(hdc, vt, bar_h, theme_.drive_track, theme_.drive_track, false);
            float v = video_muted_ ? 0.0f : video_volume_;
            int vx = vt.left + static_cast<int>(std::lround((vt.right - vt.left) * v));
            if (vx > vt.left) {
                RECT vf{ vt.left, vt.top, vx, vt.bottom };
                draw_round_rect(hdc, vf, bar_h, theme_.accent, theme_.accent, false);
            }
            int kr = S(4);
            HBRUSH kbr = CreateSolidBrush(theme_.text_primary);
            HGDIOBJ ob = SelectObject(hdc, kbr);
            HGDIOBJ op = SelectObject(hdc, GetStockObject(NULL_PEN));
            Ellipse(hdc, vx - kr, cy - kr, vx + kr, cy + kr);
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            DeleteObject(kbr);
        }
    }

    // 4. Paint all HUD buttons (Liquid Glass pills)
    for (int i = 0; i < static_cast<int>(hud_btns_.size()); ++i) {
        const auto& b = hud_btns_[i];
        if (!rects_intersect(dirty, b.rc)) continue;

        bool hot = (i == hover_btn_) && b.enabled;
        if (b.active || hot) {
            LiquidMath::LiquidGlassStyle st{};
            st.dark = theme_.dark;
            st.radius_px = static_cast<float>(S(8));
            st.bevel_px = static_cast<float>(S(2));
            st.rim_specular = theme_.dark ? RGB(0xD8, 0xEC, 0xFF) : RGB(0xFF, 0xFF, 0xFF);
            if (b.id == VBTN_CLOSE && hot) {
                st.base_tint = theme_.close_hover_bg;
                st.bounce_tint = theme_.close_hover_bg;
                st.base_alpha = 0.94f;
                st.rim_strength = 0.22f;
            } else if (b.active) {
                st.base_tint = theme_.selected_bg;
                st.bounce_tint = theme_.accent;
                st.base_alpha = 0.90f;
                st.rim_strength = 0.36f;
            } else {
                st.base_tint = theme_.hover_bg;
                st.bounce_tint = theme_.border_interactive;
                st.base_alpha = 0.84f;
                st.rim_strength = 0.28f;
            }
            glass.draw_pill(hdc, b.rc, cursor_pt_, st, 1.0f, 0.0f);
        }

        COLORREF fg = !b.enabled ? theme_.text_disabled
                    : (b.id == VBTN_CLOSE && hot) ? theme_.close_hover_fg
                    : b.active ? theme_.text_on_selected : theme_.text_primary;

        if (b.id == VBTN_ZOOM_TOGGLE) {
            int pct = std::clamp(static_cast<int>(std::lround(zoom_spring_.value)), 10, 1600);
            std::wstring lbl = std::to_wstring(pct) + L"%";
            draw_text_line(hdc, font_small_, lbl, b.rc, fg, DT_CENTER | DT_VCENTER);
        } else if (b.glyph != 0) {
            draw_glyph_centered(hdc, font_icon_, b.glyph, b.rc, fg);
        } else if (!b.label.empty()) {
            draw_text_line(hdc, font_small_, b.label, b.rc, fg, DT_CENTER | DT_VCENTER);
        }
    }

    RestoreDC(hdc, saved);
}

// Input handlers

void MediaViewerOverlay::execute_hud_action(int id) {
    POINT center{ (rc_viewport_.left + rc_viewport_.right) / 2,
                  (rc_viewport_.top + rc_viewport_.bottom) / 2 };
    switch (id) {
        case VBTN_CLOSE: close(); break;
        case VBTN_PREV: step_item(-1); break;
        case VBTN_NEXT: step_item(1); break;
        case VBTN_ZOOM_OUT:
            apply_zoom((zoom_spring_.target * 0.01f) / 1.25f, center, true);
            break;
        case VBTN_ZOOM_IN:
            apply_zoom((zoom_spring_.target * 0.01f) * 1.25f, center, true);
            break;
        case VBTN_ZOOM_TOGGLE:
            if (fit_mode_) apply_zoom(1.0f, center, true);
            else reset_fit(true);
            break;
        case VBTN_ROTATE:
            rot_steps_ = (rot_steps_ + 1) & 3;
            scaled_src_ = nullptr;
            reset_fit(false);
            break;
        case VBTN_FLIP:
            flip_h_ = !flip_h_;
            scaled_src_ = nullptr;
            invalidate_all();
            break;
        case VBTN_COPY:
            copy_current_image_to_clipboard();
            break;
        case VBTN_DELETE:
            delete_current_file((GetKeyState(VK_SHIFT) < 0));
            break;
        case VBTN_INFO:
            show_info_pill_ = !show_info_pill_;
            layout_hud();
            invalidate_all();
            break;
        case VBTN_HIDE_UI:
            toggle_hud_hidden();
            break;
        case VBTN_FULLSCREEN:
            if (on_toggle_fullscreen) on_toggle_fullscreen(!fullscreen_);
            break;
        case VBTN_PLAY_PAUSE:
            video_toggle_play();
            break;
        case VBTN_SEEK_BACK:
            video_seek_relative_sec(-5.0);
            break;
        case VBTN_SEEK_FWD:
            video_seek_relative_sec(5.0);
            break;
        case VBTN_MUTE:
            video_toggle_mute();
            break;
        case VBTN_SPEED:
            video_cycle_rate();
            break;
        case VBTN_LOOP:
            video_loop_ = !video_loop_;
            layout_hud();
            invalidate_hud_only();
            break;
        default: break;
    }
}

bool MediaViewerOverlay::on_mouse_move(POINT pt) {
    if (!open_) return false;
    bool moved = (pt.x != last_move_pt_.x || pt.y != last_move_pt_.y);
    last_move_pt_ = pt;
    cursor_pt_ = pt;

    if (moved && fullscreen_) {
        if (cursor_hidden_) {
            cursor_hidden_ = false;
            on_set_cursor(pt);
        }
        if (hud_hidden_ && !hud_locked_hidden_ && is_pt_in_reveal_edge(pt)) {
            apply_hud_visibility(false, false);
        }
        schedule_hud_idle_timer();
    }

    if (scrubbing_seek_ && rc_seek_track_.right > rc_seek_track_.left) {
        double frac = std::clamp(static_cast<double>(pt.x - rc_seek_track_.left) /
                                 static_cast<double>(rc_seek_track_.right - rc_seek_track_.left), 0.0, 1.0);
        video_seek_to_100ns(static_cast<int64_t>(std::llround(frac * static_cast<double>(video_dur_100ns_))));
        return true;
    }
    if (scrubbing_vol_ && rc_vol_track_.right > rc_vol_track_.left) {
        float frac = std::clamp(static_cast<float>(pt.x - rc_vol_track_.left) /
                                static_cast<float>(rc_vol_track_.right - rc_vol_track_.left), 0.0f, 1.0f);
        video_set_volume(frac);
        return true;
    }
    if (panning_) {
        pan_x_spring_.snap(pan_start_x_ + static_cast<float>(pt.x - pan_start_pt_.x));
        pan_y_spring_.snap(pan_start_y_ + static_cast<float>(pt.y - pan_start_pt_.y));
        fit_mode_ = false;
        if (parent_) InvalidateRect(parent_, &rc_viewport_, FALSE);
        return true;
    }

    int old_b = hover_btn_;
    bool old_p = hover_prev_, old_n = hover_next_, old_s = hover_seek_;
    hover_btn_ = -1;
    hover_prev_ = pt_in(rc_prev_btn_, pt);
    hover_next_ = pt_in(rc_next_btn_, pt);
    hover_seek_ = pt_in(rc_seek_track_, pt);
    for (int i = 0; i < static_cast<int>(hud_btns_.size()); ++i) {
        if (pt_in(hud_btns_[i].rc, pt)) { hover_btn_ = i; break; }
    }
    if (hover_btn_ != old_b || hover_prev_ != old_p || hover_next_ != old_n || hover_seek_ != old_s) {
        invalidate_hud_only();
        if (hover_prev_ != old_p && parent_) InvalidateRect(parent_, &rc_prev_btn_, FALSE);
        if (hover_next_ != old_n && parent_) InvalidateRect(parent_, &rc_next_btn_, FALSE);
    }
    return pt_in(bounds_, pt);
}

bool MediaViewerOverlay::on_lbutton_down(POINT pt, WPARAM) {
    if (!open_ || !pt_in(bounds_, pt)) return false;

    if (pt_in(rc_prev_btn_, pt)) { step_item(-1); return true; }
    if (pt_in(rc_next_btn_, pt)) { step_item(1); return true; }

    for (const auto& b : hud_btns_) {
        if (pt_in(b.rc, pt) && b.enabled) {
            execute_hud_action(b.id);
            return true;
        }
    }

    if (rc_seek_track_.right > rc_seek_track_.left && pt_in(rc_seek_track_, pt)) {
        scrubbing_seek_ = true;
        SetCapture(parent_);
        on_mouse_move(pt);
        return true;
    }
    if (rc_vol_track_.right > rc_vol_track_.left && pt_in(rc_vol_track_, pt)) {
        scrubbing_vol_ = true;
        SetCapture(parent_);
        on_mouse_move(pt);
        return true;
    }

    if (cur_kind_ == MediaKind::Image && pt_in(rc_viewport_, pt)) {
        panning_ = true;
        pan_start_pt_ = pt;
        pan_start_x_ = pan_x_spring_.value;
        pan_start_y_ = pan_y_spring_.value;
        SetCapture(parent_);
        return true;
    }
    return true;
}

bool MediaViewerOverlay::on_lbutton_up(POINT) {
    if (!open_) return false;
    if (panning_ || scrubbing_seek_ || scrubbing_vol_) {
        ReleaseCapture();
        if (panning_) {
            panning_ = false;
            clamp_pan_targets();
            pan_x_spring_.set_target(pan_x_spring_.target, reduced_motion_);
            pan_y_spring_.set_target(pan_y_spring_.target, reduced_motion_);
            if (on_request_anim) on_request_anim();
            invalidate_all();
        }
        scrubbing_seek_ = false;
        scrubbing_vol_ = false;
        return true;
    }
    return true;
}

bool MediaViewerOverlay::on_lbutton_dblclk(POINT pt) {
    if (!open_ || !pt_in(bounds_, pt)) return false;

    // Rapid clicks on Prev/Next chevrons, HUD buttons, or sliders must act as normal rapid clicks,
    // never falling through to canvas double-click zoom or getting swallowed.
    if (pt_in(rc_prev_btn_, pt) || pt_in(rc_next_btn_, pt) ||
        pt_in(rc_topbar_, pt) || pt_in(rc_bottombar_, pt)) {
        return on_lbutton_down(pt, 0);
    }

    if (cur_kind_ == MediaKind::Image && pt_in(rc_viewport_, pt)) {
        // Guard against accidental stray zoom right after a rapid slide transition.
        if (GetTickCount64() - last_nav_tick_ < 180) return true;
        if (fit_mode_) {
            float target = (zoom_spring_.value < 95.0f) ? 1.0f : 2.0f;
            apply_zoom(target, pt, true);
        } else {
            reset_fit(true);
        }
        return true;
    }
    return true;
}

bool MediaViewerOverlay::on_rbutton_up(POINT pt) {
    if (!open_ || !pt_in(bounds_, pt)) return false;
    toggle_hud_hidden();
    return true;
}

bool MediaViewerOverlay::on_mouse_wheel(int delta, WPARAM wp, POINT pt) {
    if (!open_ || delta == 0) return false;
    const float steps = static_cast<float>(delta) / static_cast<float>(WHEEL_DELTA);
    const bool pinch_ctrl = ((GET_KEYSTATE_WPARAM(wp) & MK_CONTROL) != 0) || (GetKeyState(VK_CONTROL) < 0);
    const bool fine_touchpad = (std::abs(delta) < WHEEL_DELTA);

    if (cur_kind_ == MediaKind::Image) {
        // When zoomed in and scrolling vertically with two fingers (no Ctrl/pinch), pan smoothly.
        if (!pinch_ctrl && fine_touchpad && !fit_mode_) {
            float dy = steps * static_cast<float>(dpi_scale(140, dpi_));
            pan_y_spring_.set_target(pan_y_spring_.target + dy, reduced_motion_);
            clamp_pan_targets();
            if (on_request_anim) on_request_anim();
            invalidate_all();
            return true;
        }
        // Precision Touchpad pinch (MK_CONTROL) or mouse wheel: Weber-Fechner zoom anchored under cursor.
        float divisor = pinch_ctrl ? 2.6f : 3.5f;
        float target = (zoom_spring_.target * 0.01f) * std::pow(2.0f, steps / divisor);
        apply_zoom(target, pt, true);
        return true;
    }
    if (cur_kind_ == MediaKind::Video || cur_kind_ == MediaKind::Audio) {
        video_set_volume(video_volume_ + steps * 0.08f);
        return true;
    }
    return true;
}

bool MediaViewerOverlay::on_mouse_hwheel(int delta, POINT /*pt*/) {
    if (!open_ || delta == 0) return false;
    const float steps = static_cast<float>(delta) / static_cast<float>(WHEEL_DELTA);

    // When zoomed in on an image, two-finger horizontal swipe pans horizontally.
    if (cur_kind_ == MediaKind::Image && !fit_mode_) {
        float dx = -steps * static_cast<float>(dpi_scale(140, dpi_));
        pan_x_spring_.set_target(pan_x_spring_.target + dx, reduced_motion_);
        clamp_pan_targets();
        if (on_request_anim) on_request_anim();
        invalidate_all();
        return true;
    }

    // In Fit mode (images) or on Video/Audio: Precision Touchpad 2-finger horizontal swipe flips media!
    // Leaky accumulator + 240 ms cooldown guarantees 1 swipe = 1 clean step with zero inertia overshoot.
    if (playlist_.size() <= 1) return true;
    ULONGLONG now = GetTickCount64();
    if (now - last_hswipe_tick_ < 240) {
        hwheel_accum_ = 0.0f;
        last_hwheel_tick_ = now;
        return true;
    }
    if (now - last_hwheel_tick_ > 260) {
        hwheel_accum_ = 0.0f;
    }
    last_hwheel_tick_ = now;
    hwheel_accum_ += static_cast<float>(delta);

    constexpr float kSwipeThreshold = 105.0f;
    if (hwheel_accum_ >= kSwipeThreshold) {
        hwheel_accum_ = 0.0f;
        last_hswipe_tick_ = now;
        step_item(1);
    } else if (hwheel_accum_ <= -kSwipeThreshold) {
        hwheel_accum_ = 0.0f;
        last_hswipe_tick_ = now;
        step_item(-1);
    }
    return true;
}

bool MediaViewerOverlay::on_key_down(WPARAM vk) {
    if (!open_) return false;
    bool ctrl = (GetKeyState(VK_CONTROL) < 0);
    bool shift = (GetKeyState(VK_SHIFT) < 0);
    POINT center{ (rc_viewport_.left + rc_viewport_.right) / 2,
                  (rc_viewport_.top + rc_viewport_.bottom) / 2 };

    if (vk == VK_ESCAPE) {
        if (fullscreen_ && on_toggle_fullscreen) on_toggle_fullscreen(false);
        else if (hud_hidden_) apply_hud_visibility(false, false);
        else close();
        return true;
    }
    if (vk == 'F' || vk == VK_F11) {
        if (on_toggle_fullscreen) on_toggle_fullscreen(!fullscreen_);
        return true;
    }
    if (vk == 'U' || vk == VK_TAB) {
        toggle_hud_hidden();
        return true;
    }
    if (vk == 'I') {
        execute_hud_action(VBTN_INFO);
        return true;
    }
    if (vk == VK_DELETE) {
        delete_current_file(shift);
        return true;
    }
    if (vk == VK_PRIOR) { step_item(-1); return true; }
    if (vk == VK_NEXT)  { step_item(1); return true; }

    if (cur_kind_ == MediaKind::Image) {
        if (vk == VK_SPACE) { close(); return true; }
        if (vk == VK_LEFT)  { step_item(-1); return true; }
        if (vk == VK_RIGHT) { step_item(1); return true; }
        if (vk == VK_OEM_PLUS || vk == VK_ADD) { apply_zoom((zoom_spring_.target * 0.01f) * 1.25f, center, true); return true; }
        if (vk == VK_OEM_MINUS || vk == VK_SUBTRACT) { apply_zoom((zoom_spring_.target * 0.01f) / 1.25f, center, true); return true; }
        if (vk == '0' || vk == VK_NUMPAD0) { reset_fit(true); return true; }
        if (vk == '1') { apply_zoom(1.0f, center, true); return true; }
        if (vk == 'R') { execute_hud_action(VBTN_ROTATE); return true; }
        if (vk == 'H') { execute_hud_action(VBTN_FLIP); return true; }
        if (ctrl && vk == 'C') { copy_current_image_to_clipboard(); return true; }
        return true;
    }

    // Video / Audio controls
    if (vk == VK_SPACE || vk == 'K') { video_toggle_play(); return true; }
    if (vk == VK_LEFT || vk == 'J')  { video_seek_relative_sec(-5.0); return true; }
    if (vk == VK_RIGHT || vk == 'L') {
        if (vk == 'L') { execute_hud_action(VBTN_LOOP); }
        else { video_seek_relative_sec(5.0); }
        return true;
    }
    if (vk == VK_UP)   { video_set_volume(video_volume_ + 0.1f); return true; }
    if (vk == VK_DOWN) { video_set_volume(video_volume_ - 0.1f); return true; }
    if (vk == 'M')     { video_toggle_mute(); return true; }
    return true;
}

bool MediaViewerOverlay::on_set_cursor(POINT pt) {
    if (!open_ || !pt_in(bounds_, pt)) return false;
    if (cursor_hidden_ && fullscreen_ && hud_hidden_) {
        SetCursor(nullptr);
        return true;
    }
    if (panning_) {
        SetCursor(LoadCursorW(nullptr, IDC_SIZEALL));
        return true;
    }
    if (hover_btn_ >= 0 || hover_prev_ || hover_next_ || hover_seek_ || pt_in(rc_vol_track_, pt)) {
        SetCursor(LoadCursorW(nullptr, IDC_HAND));
        return true;
    }
    SetCursor(LoadCursorW(nullptr, IDC_ARROW));
    return true;
}

void MediaViewerOverlay::invalidate_all() {
    if (parent_) InvalidateRect(parent_, &bounds_, FALSE);
}

void MediaViewerOverlay::invalidate_hud_only() {
    if (!parent_ || hud_hidden_) return;
    InvalidateRect(parent_, &rc_topbar_, FALSE);
    InvalidateRect(parent_, &rc_bottombar_, FALSE);
}
