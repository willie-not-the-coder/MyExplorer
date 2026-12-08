#pragma once

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <vector>

#include "liquid_math.hpp"
#include "theme.hpp"

// Custom messages posted from WIC / Media Foundation callbacks to the UI thread.
constexpr UINT WM_APP_MEDIA_READY = WM_APP + 10;
constexpr UINT WM_APP_MEDIA_EVENT = WM_APP + 11;
constexpr UINT_PTR MEDIA_TIMER_ID = 102;
constexpr UINT_PTR MEDIA_HUD_TIMER_ID = 105;

enum class MediaKind : uint8_t {
    None = 0,
    Image,
    Video,
    Audio
};

// Pure extension classifier for native Photo & Video Viewer routing.
MediaKind classify_media_file(std::wstring_view path) noexcept;

// Exact cursor-anchored zoom invariant: image point beneath (cursor_x, cursor_y) stays pinned.
struct ZoomPanState {
    float zoom = 1.0f;
    float pan_x = 0.0f;
    float pan_y = 0.0f;
};

ZoomPanState zoom_at_anchor(ZoomPanState cur, float new_zoom,
                            float cursor_x, float cursor_y,
                            float view_cx, float view_cy) noexcept;

struct IMFPMediaPlayer;
class MediaPlayerCallback;

class MediaViewerOverlay {
public:
    MediaViewerOverlay();
    ~MediaViewerOverlay();

    void init(HWND parent, HINSTANCE hinst, UINT dpi, const ThemeColors& theme);
    void shutdown();
    void set_resources(const ThemeColors& theme, UINT dpi,
                       HFONT font_ui, HFONT font_bold, HFONT font_small,
                       HFONT font_icon, HFONT font_icon_sm);
    void set_bounds(const RECT& bounds);

    bool open(std::vector<std::wstring> playlist, int start_index, bool reduced_motion);
    void close();

    bool is_open() const noexcept { return open_; }
    bool is_fullscreen() const noexcept { return fullscreen_; }
    bool is_hud_hidden() const noexcept { return hud_hidden_; }
    bool is_actively_playing() const noexcept { return media_timer_on_; }
    void set_fullscreen_state(bool fs);
    void toggle_hud_hidden();
    std::wstring current_path() const;
    std::wstring hover_tooltip() const;

    bool needs_anim_tick() const noexcept;
    bool step_anim(float dt);
    void on_media_ready();
    void on_media_event(WPARAM ev_type, LPARAM hr_val);
    void on_media_timer();
    void on_hud_idle_timer();

    void paint(HDC hdc, const RECT& dirty, LiquidMath::LiquidGlassRenderer& glass);

    bool on_mouse_move(POINT pt);
    bool on_lbutton_down(POINT pt, WPARAM wp);
    bool on_lbutton_up(POINT pt);
    bool on_lbutton_dblclk(POINT pt);
    bool on_rbutton_up(POINT pt);
    bool on_mouse_wheel(int delta, WPARAM wp, POINT pt);
    bool on_mouse_hwheel(int delta, POINT pt);
    bool on_key_down(WPARAM vk);
    bool on_set_cursor(POINT pt);

    // Host callbacks
    std::function<void()> on_closed;
    std::function<void(bool)> on_toggle_fullscreen;
    std::function<void(const std::wstring&)> on_file_deleted;
    std::function<void()> on_request_anim;

private:
    struct DecodedFrame {
        HBITMAP bmp = nullptr;
        int w = 0;
        int h = 0;
        int delay_ms = 100;
    };

    struct DecodedImage {
        std::wstring path;
        int orig_w = 0;
        int orig_h = 0;
        uint64_t file_bytes = 0;
        std::vector<DecodedFrame> frames;
        bool failed = false;

        ~DecodedImage();
    };

    struct HudBtn {
        int id = 0;
        RECT rc{};
        wchar_t glyph = 0;
        std::wstring label;
        std::wstring tooltip;
        bool active = false;
        bool enabled = true;
    };

    // Playlist & media loading
    void ensure_decode_worker();
    void stop_decode_worker();
    void load_current_item();
    void step_item(int delta);
    void request_decode_async(const std::wstring& path, bool high_priority);
    std::shared_ptr<DecodedImage> find_cached_image(const std::wstring& path);
    void trim_image_cache();
    void decode_worker_loop();
    static std::shared_ptr<DecodedImage> decode_image_wic(const std::wstring& path, void* wic_factory);

    // Image transforms & fast viewport caching
    void clear_transform_and_scaled_cache();
    void ensure_transformed_frame();
    HBITMAP active_source_bitmap(int& out_w, int& out_h);
    float compute_fit_zoom(int img_w, int img_h) const noexcept;
    void apply_zoom(float target_zoom, POINT anchor_pt, bool animate);
    void reset_fit(bool animate);
    void clamp_pan_targets();
    void copy_current_image_to_clipboard();
    void delete_current_file(bool permanent);

    // Media Foundation (mfplay.dll) hardware video/audio engine
    void ensure_video_host();
    void open_video_item(const std::wstring& path);
    void close_video_player();
    void sync_video_host_rect();
    void video_toggle_play();
    void video_seek_to_100ns(int64_t pos_100ns);
    void video_seek_relative_sec(double delta_sec);
    void video_set_volume(float vol);
    void video_toggle_mute();
    void video_cycle_rate();
    void poll_video_progress();
    void update_media_timer();

    // Layout & painting helpers
    void layout_hud();
    void apply_hud_visibility(bool hidden, bool locked);
    void schedule_hud_idle_timer();
    void cancel_hud_idle_timer();
    bool is_pt_in_reveal_edge(POINT pt) const noexcept;
    void execute_hud_action(int id);
    void invalidate_all();
    void invalidate_hud_only();

    HWND parent_ = nullptr;
    HINSTANCE hinst_ = nullptr;
    HWND video_host_ = nullptr;
    UINT dpi_ = 96;
    ThemeColors theme_ = make_theme(ThemePreference::Default);
    HFONT font_ui_ = nullptr;
    HFONT font_bold_ = nullptr;
    HFONT font_small_ = nullptr;
    HFONT font_icon_ = nullptr;
    HFONT font_icon_sm_ = nullptr;

    RECT bounds_{};
    RECT rc_topbar_{};
    RECT rc_viewport_{};
    RECT rc_bottombar_{};
    RECT rc_prev_btn_{};
    RECT rc_next_btn_{};
    RECT rc_seek_track_{};
    RECT rc_vol_track_{};

    bool open_ = false;
    bool fullscreen_ = false;
    bool hud_hidden_ = false;
    bool hud_locked_hidden_ = false;
    bool cursor_hidden_ = false;
    bool reduced_motion_ = false;
    bool show_info_pill_ = false;
    POINT last_move_pt_{ -1, -1 };

    std::vector<std::wstring> playlist_;
    int cur_index_ = -1;
    MediaKind cur_kind_ = MediaKind::None;
    uint64_t cur_file_bytes_ = 0;
    std::wstring status_error_;

    // WIC async decode worker & bounded 3-slot cache
    std::thread decode_worker_;
    std::mutex decode_mtx_;
    std::condition_variable decode_cv_;
    bool worker_stop_ = false;
    std::deque<std::wstring> decode_queue_;
    std::unordered_map<std::wstring, std::shared_ptr<DecodedImage>> img_cache_;
    std::deque<std::wstring> img_lru_;
    std::shared_ptr<DecodedImage> cur_img_;
    size_t cur_frame_idx_ = 0;

    // Image view state (transform + analytical springs + cached scaled bitmap)
    int rot_steps_ = 0; // 0, 1, 2, 3 (x90 deg CW)
    bool flip_h_ = false;
    bool fit_mode_ = true;
    LiquidMath::LiquidSpring zoom_spring_{ 100.0f, 0.0f, 100.0f, 24.0f, 1.0f, false }; // Stored in % (10..1600) for ODE precision
    LiquidMath::LiquidSpring pan_x_spring_{ 0.0f, 0.0f, 0.0f, 24.0f, 1.0f, false };
    LiquidMath::LiquidSpring pan_y_spring_{ 0.0f, 0.0f, 0.0f, 24.0f, 1.0f, false };

    HDC blit_dc_ = nullptr;
    HBITMAP xform_bmp_ = nullptr;
    int xform_w_ = 0;
    int xform_h_ = 0;
    int xform_rot_ = 0;
    bool xform_flip_ = false;
    size_t xform_frame_idx_ = 0;

    HBITMAP scaled_bmp_ = nullptr;
    int scaled_w_ = 0;
    int scaled_h_ = 0;
    HBITMAP scaled_src_ = nullptr;

    // Drag/pan/scrub state
    bool panning_ = false;
    POINT pan_start_pt_{};
    float pan_start_x_ = 0.0f;
    float pan_start_y_ = 0.0f;
    bool scrubbing_seek_ = false;
    bool scrubbing_vol_ = false;

    // Media Foundation video/audio state (mfplay.dll loaded lazily on first video/audio)
    HMODULE mfplay_mod_ = nullptr;
    IMFPMediaPlayer* mp_ = nullptr;
    MediaPlayerCallback* mp_cb_ = nullptr;
    bool video_ready_ = false;
    bool video_playing_ = false;
    bool video_has_visual_ = false;
    bool video_muted_ = false;
    bool video_loop_ = true;
    float video_volume_ = 0.85f;
    float video_rate_ = 1.0f;
    int video_native_w_ = 0;
    int video_native_h_ = 0;
    int64_t video_pos_100ns_ = 0;
    int64_t video_dur_100ns_ = 0;
    bool media_timer_on_ = false;
    UINT media_timer_ms_ = 0;

    // HUD buttons & hover tracking
    std::vector<HudBtn> hud_btns_;
    int hover_btn_ = -1;
    bool hover_prev_ = false;
    bool hover_next_ = false;
    bool hover_seek_ = false;
    POINT cursor_pt_{};

    // Precision Touchpad gesture state (leaky accumulator + swipe cooldown + nav guard)
    float hwheel_accum_ = 0.0f;
    ULONGLONG last_hwheel_tick_ = 0;
    ULONGLONG last_hswipe_tick_ = 0;
    ULONGLONG last_nav_tick_ = 0;
};
