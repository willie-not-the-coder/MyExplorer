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
#include <mutex>
#include <optional>
#include <string>
#include <thread>
#include <unordered_set>
#include <vector>

#include "disk_analyzer.hpp"
#include "liquid_math.hpp"
#include "liquid_menu.hpp"
#include "media_viewer.hpp"
#include "mft_index.hpp"
#include "nt_enum.hpp"
#include "shell_bridge.hpp"
#include "theme.hpp"

enum class ViewMode : uint8_t {
    Details = 0,
    List = 1,
    MediumIcons = 2,
    LargeIcons = 3,
    ExtraLargeIcons = 4
};

enum class SurfaceMaterial : uint8_t { Solid = 0, Glass = 1, Acrylic = 2 };

enum class FocusZone : uint8_t {
    FileList = 0,
    Sidebar = 1,
    CommandBar = 2,
    NavBar = 3,
    TabBar = 4,
    StatusBar = 5
};

struct TabState {
    bool settings_view = false;
    std::wstring path; // Empty string represents "This PC"
    std::wstring title = L"This PC";
    int icon_index = -1;
    DirectorySnapshot snapshot;

    std::vector<std::wstring> history;
    int history_pos = -1;

    std::vector<uint8_t> selected; // Indexed by view_indices position
    int focus_index = -1;
    int anchor_index = -1;
    int scroll_y = 0;

    SortColumn sort_col = SortColumn::Name;
    bool sort_asc = true;
    ViewMode view_mode = ViewMode::Details;
    float zoom_ico_dip = 96.0f; // Continuous perceptual icon scale (44..260 DIP)
    std::wstring filter_text;
    bool deep_searching = false;
    bool deep_search_active = false;
    size_t search_matches = 0;
};

struct SidebarNode {
    enum class Kind : uint8_t { Header, ThisPC, KnownFolder, Drive, SubDir, RecycleBin, DiskAnalyzer, PinnedFolder };
    Kind kind = Kind::SubDir;
    std::wstring label;
    std::wstring path;
    int icon_index = -1;
    int depth = 0;
    bool expanded = false;
    bool expandable = false;
    bool loaded_children = false;
};

struct HitButton {
    int id = 0;
    RECT rc{};
    bool enabled = true;
    bool active = false;
    std::wstring label;
    std::wstring tooltip;
    wchar_t glyph = 0;
    bool has_chevron = false;
};

struct BreadcrumbSeg {
    std::wstring label;
    std::wstring path;
    RECT text_rc{};
    RECT chev_rc{};
    bool has_chevron = false;
};

constexpr ULONG_PTR MYEXPLORER_IPC_MAGIC = 0x46455850u; // 'FEXP' single-instance WM_COPYDATA magic

class ExplorerWindow : public IDropTargetHost {
public:
    ExplorerWindow();
    ~ExplorerWindow() override;

    bool create(HINSTANCE hinst, const std::wstring& initial_path, int nCmdShow);
    bool open_media_file(const std::wstring& full_path);
    void set_liquid_animations(bool enabled, bool persist = true);
    bool liquid_animations_enabled() const noexcept { return liquid_anim_enabled_; }
    HWND hwnd() const noexcept { return hwnd_; }
    void set_theme_preference(ThemePreference pref);

    // IDropTargetHost callbacks (native OLE Drag-and-Drop)
    DWORD on_ole_drag_over(POINT client_pt, DWORD key_state, DWORD allowed_effects,
                           const std::vector<std::wstring>& files, bool has_virtual_files) override;
    void on_ole_drag_leave() override;
    void on_ole_drop(POINT client_pt, DWORD effect, const std::vector<std::wstring>& files,
                     IDataObject* raw_data_obj) override;

private:
    static LRESULT CALLBACK wnd_proc_static(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp);
    static LRESULT CALLBACK edit_subclass_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR uid, DWORD_PTR ref);
    LRESULT wnd_proc(UINT msg, WPARAM wp, LPARAM lp);

    // Layout and DPI
    void update_dpi_resources();
    void destroy_gdi_resources();
    void layout();
    void layout_chrome_buttons();
    void build_breadcrumbs();
    void update_tooltip_text(const std::wstring& text);

    // Painting (dirty-rect double-buffered)
    void paint(HDC hdc, const RECT& dirty);
    void paint_tabbar(HDC hdc);
    void paint_navbar(HDC hdc);
    void paint_commandbar(HDC hdc);
    void paint_sidebar(HDC hdc);
    void paint_file_pane(HDC hdc);
    void paint_this_pc(HDC hdc, const RECT& rc);
    void paint_details_view(HDC hdc, const RECT& rc);
    void paint_list_view(HDC hdc, const RECT& rc);
    void paint_icon_view(HDC hdc, const RECT& rc);
    void paint_detail_pane(HDC hdc);
    void paint_statusbar(HDC hdc);
    void paint_scrollbar(HDC hdc, const RECT& track, int content_h, int view_h, int scroll_y, bool hovered);
    void paint_marquee(HDC hdc, const RECT& clip_rc);

    // Built-in WizTree Disk Space Analyzer UI & actions
    void open_disk_analyzer(const std::wstring& target_path = L"");
    void start_disk_scan(const std::wstring& target_path);
    void layout_disk_analyzer();
    void rebuild_disk_rows();
    void invalidate_treemap();
    void ensure_treemap_rendered();
    void reveal_disk_node(uint32_t node_idx);
    void paint_disk_analyzer(HDC hdc);
    void disk_on_mouse_move(POINT pt);
    void disk_on_lbutton_down(POINT pt, WPARAM wp);
    void disk_on_lbutton_dblclk(POINT pt);
    void disk_on_rbutton_up(POINT pt);
    void disk_on_mouse_wheel(int delta, POINT pt);
    bool disk_on_key_down(WPARAM vk);
    void disk_show_context_menu(uint32_t node_idx, POINT client_pt);
    void disk_delete_node(uint32_t node_idx, bool permanent);

    // Navigation and tabs
    TabState& cur_tab() { return tabs_[active_tab_]; }
    const TabState& cur_tab() const { return tabs_[active_tab_]; }
    int open_new_tab(const std::wstring& path, bool switch_to = true);
    void close_tab(int idx);
    void switch_tab(int idx);
    void navigate_to(const std::wstring& path, bool push_history = true);
    void navigate_back();
    void navigate_forward();
    void navigate_up();
    void refresh_current(bool preserve_selection = true);
    void apply_sort_and_filter();

    // Sidebar
    void rebuild_sidebar();
    std::optional<bool> quick_access_pin_state(const std::wstring& path) const;
    void set_quick_access_pin(const std::wstring& path, bool pin);
    void show_sidebar_context_menu(int index, POINT client_pt);
    void toggle_sidebar_node(int idx);
    int sidebar_row_height() const;
    int sidebar_hit_test(POINT pt, bool& on_chevron) const;

    // Selection and list metrics
    struct ThisPcGrid {
        int pad = 0, gap = 0, avail_w = 0;
        int f_cols = 1, f_rows = 1, f_card_w = 180, f_card_h = 52, f_y0 = 0;
        int d_cols = 1, d_rows = 1, d_card_w = 260, d_card_h = 84, d_y0 = 0;
        int summary_y0 = 0, summary_h = 56;
        int content_h = 0;
    };
    ThisPcGrid compute_this_pc_grid(const RECT& rc) const;
    struct IconGridMetrics {
        int ico_px = 96;
        int cell_w = 124;
        int cell_h = 152;
        int label_h = 36;
        int pad = 14;
        int gap = 8;
        int sb_w = 12;
        int cols = 1;
    };
    IconGridMetrics compute_icon_grid(const TabState& tab, const RECT& list_rc) const;
    void apply_zoom_steps(float steps);
    void set_icon_zoom_dip(float dip, bool animate);
    void reset_zoom();
    int current_zoom_percent() const;
    int list_item_count() const;
    int list_content_height() const;
    int list_hit_test(POINT pt) const;
    bool is_on_item_drag_handle(int vis_idx, POINT pt) const;
    RECT list_item_rect(int vis_idx) const;
    RECT current_marquee_rect() const;
    void begin_marquee(POINT start_client_pt, bool ctrl, bool shift);
    void update_marquee_selection();
    void clamp_scroll();
    void ensure_visible(int vis_idx);
    void clear_selection();
    void select_single(int vis_idx);
    void toggle_select(int vis_idx);
    void select_range(int from_idx, int to_idx);
    void select_all();
    std::vector<std::wstring> selected_full_paths() const;
    std::vector<std::wstring> selected_names() const;
    std::vector<RecycleItemMeta> selected_recycle_items(bool all_if_none = false) const;
    size_t selected_count() const;
    uint64_t selected_total_bytes() const;

    // Commands and Shell integration
    void execute_command(int cmd_id);
    void open_focused_item();
    void set_media_fullscreen(bool fs);
    void begin_inline_rename();
    void commit_inline_rename(bool commit);
    void begin_address_edit();
    void end_address_edit(bool commit);
    void begin_search_focus();
    void on_search_text_changed();
    void run_instant_mft_search();
    void start_deep_search();
    void cancel_deep_search();
    void show_new_menu(POINT screen_pt);
    void show_sort_menu(POINT screen_pt);
    void show_view_menu(POINT screen_pt);
    void show_settings_menu(POINT screen_pt);
    void show_appearance_menu(POINT screen_pt);
    void show_font_menu(POINT screen_pt);
    void open_settings_tab();
    void paint_settings_page(HDC hdc);
    void activate_settings_control(int id);
    void persist_sidebar_preferences() const;
    void apply_window_transparency();
    void show_breadcrumb_subdirs(int seg_idx);
    void show_context_menu_at(POINT client_pt);
    void do_cut_copy(bool is_cut);
    void do_paste();
    void do_delete(bool permanent);
    void do_copy_path();
    void do_create_folder();
    void do_create_text_file();
    void do_recycle_restore();
    void do_recycle_empty();
    enum class DropZone : uint8_t { None = 0, Tab, Breadcrumb, Sidebar, ListItem, ListBg };
    void resolve_drop_target(POINT pt, DropZone& out_zone, int& out_idx, std::wstring& out_dest, bool& out_recycle) const;
    void clear_drop_highlight();
    void request_preview_for_selection();
    void update_cut_dimming();
    void queue_visible_icons();

    // Liquid Glass & spring animation helpers + Denning Working Set discipline
    void sync_motion_preference();
    void load_persisted_preferences();
    void load_folder_view_preferences(TabState& tab);
    void save_folder_view_preferences(const TabState& tab) const;
    void save_session_state();
    bool restore_session_state();
    void schedule_idle_trim(UINT delay_ms = 800);
    void release_idle_buffers();
    void mark_user_active();
    void ensure_anim_running();
    void stop_anim_timer();
    void on_anim_tick();
    void sync_tab_glass_target(bool snap_now);
    void sync_sidebar_glass_target(bool snap_now);
    LiquidMath::LiquidGlassStyle glass_style_selected() const noexcept;
    LiquidMath::LiquidGlassStyle glass_style_hover() const noexcept;
    LiquidMath::LiquidGlassStyle glass_style_tab() const noexcept;

    // Input handlers
    LRESULT on_nchittest(POINT screen_pt);
    void on_mouse_move(POINT pt);
    void on_lbutton_down(POINT pt, WPARAM wp);
    void on_lbutton_up(POINT pt, WPARAM wp);
    void on_lbutton_dblclk(POINT pt);
    void on_mbutton_down(POINT pt);
    void on_rbutton_up(POINT pt);
    void on_mouse_wheel(int delta, WPARAM wp, POINT pt);
    void on_key_down(WPARAM vk);
    void on_char(wchar_t ch);

    // Core window and DPI state
    HINSTANCE hinst_ = nullptr;
    HWND hwnd_ = nullptr;
    HWND hwnd_tooltip_ = nullptr;
    HWND hwnd_addr_edit_ = nullptr;
    HWND hwnd_search_edit_ = nullptr;
    HWND hwnd_rename_edit_ = nullptr;
    UINT dpi_ = 96;
    ThemePreference theme_pref_ = ThemePreference::Default;
    ThemeColors theme_ = make_theme(ThemePreference::Default);
    SurfaceMaterial surface_material_ = SurfaceMaterial::Glass;
    int material_strength_ = 2; // 1 subtle, 2 balanced, 3 strong
    bool transparent_topbar_ = true;
    bool transparent_sidebar_ = true;
    bool continue_last_session_ = false;
    bool restoring_session_ = false;
    std::wstring font_face_ = L"Segoe UI";
    int font_quality_ = CLEARTYPE_QUALITY;
    bool rounded_font_ = false;
    int font_size_percent_ = 100;
    int context_menu_width_percent_ = 100;
    int context_menu_font_percent_ = 100;

    // GDI resources
    HFONT font_ui_ = nullptr;
    HFONT font_ui_bold_ = nullptr;
    HFONT font_ui_small_ = nullptr;
    HFONT font_icon_ = nullptr;
    HFONT font_icon_sm_ = nullptr;
    HFONT font_mono_ = nullptr;
    HBRUSH brush_input_bg_ = nullptr;
    HBITMAP backbuf_bmp_ = nullptr;
    HDC backbuf_dc_ = nullptr;
    HDC thumb_blit_dc_ = nullptr; // Persistent scratch DC for zero-alloc thumbnail BitBlt
    int font_small_line_h_ = 16;  // Measured font_ui_small_ line height for unclipped 2-line labels
    int backbuf_w_ = 0;
    int backbuf_h_ = 0;
    HICON app_icon_sm_ = nullptr;
    HICON app_icon_lg_ = nullptr;

    // Engines
    ShellIconCache icons_;
    DirectoryWatcher watcher_;
    NtfsMftIndex mft_;
    DiskAnalyzerEngine disk_engine_;
    bool disk_scan_pending_ = false;
    MediaViewerOverlay media_viewer_;
    bool saved_fs_maximized_ = false;
    RECT saved_fs_rect_{};
    DWORD saved_fs_style_ = 0;
    std::atomic<uint64_t> nav_generation_{1};

    // Built-in WizTree Disk Space Analyzer state
    enum class DiskSubView : uint8_t { Tree = 0, Largest = 1, RarelyUsed = 2, FileTypes = 3 };
    struct DiskRowItem {
        uint32_t node_idx = DISK_NODE_NONE;
        int visual_depth = 0;
        bool has_children = false;
        bool expanded = false;
    };
    struct DiskChipBtn {
        int id = 0;
        RECT rc{};
        std::wstring label;
        std::wstring arg;
        bool active = false;
        wchar_t glyph = 0;
    };
    std::shared_ptr<DiskScanResult> disk_scan_;
    std::wstring disk_target_path_;
    DiskSubView disk_view_ = DiskSubView::Tree;
    int disk_stale_days_ = 90;
    uint64_t disk_stale_min_bytes_ = 10ULL * 1024 * 1024;
    uint16_t disk_filter_ext_ = DISK_EXT_NONE;
    uint32_t disk_treemap_root_ = 0;
    uint32_t disk_selected_node_ = DISK_NODE_NONE;
    uint32_t disk_hover_treemap_node_ = DISK_NODE_NONE;
    bool disk_show_treemap_ = true;
    float disk_split_ratio_ = 0.56f;
    bool dragging_disk_split_ = false;
    bool treemap_dirty_ = true;
    int disk_scroll_y_ = 0;
    int disk_ext_scroll_y_ = 0;
    int disk_hover_row_ = -1;
    int disk_hover_ext_ = -1;
    int disk_hover_chip_ = -1;
    std::unordered_set<uint32_t> disk_expanded_;
    std::vector<DiskRowItem> disk_rows_;
    std::vector<DiskChipBtn> disk_chips_;
    TreemapSurface treemap_;
    RECT rc_disk_toolbar_{};
    RECT rc_disk_summary_{};
    RECT rc_disk_table_hdr_{};
    RECT rc_disk_table_{};
    RECT rc_disk_extpane_{};
    RECT rc_disk_hsplit_{};
    RECT rc_disk_treemap_bar_{};
    RECT rc_disk_treemap_{};
    RECT rc_disk_reset_zoom_{};
    RECT rc_disk_cancel_scan_{};

    // Deep search background worker
    std::atomic<uint64_t> search_token_{0};
    std::thread search_thread_;
    struct PendingMatch {
        std::wstring parent_dir;
        std::wstring name;
        uint32_t attrs;
        uint64_t size;
        int64_t write_time;
        int64_t create_time;
    };
    std::mutex search_mutex_;
    std::vector<PendingMatch> pending_matches_;

    // Preview text cache for details pane
    std::wstring preview_path_;
    std::wstring preview_text_;
    std::atomic<uint64_t> preview_token_{0};

    // Cached drives and known folders
    std::vector<KnownFolderItem> known_folders_;
    std::vector<DriveInfo> drives_;
    std::vector<SidebarNode> sidebar_nodes_;
    int sidebar_scroll_y_ = 0;
    bool dragging_sidebar_scrollbar_ = false;
    int sidebar_scroll_drag_offset_ = 0;
    int settings_scroll_y_ = 0;
    int settings_scroll_max_ = 0;
    RECT rc_settings_scroll_track_{};
    RECT rc_settings_scroll_thumb_{};
    bool dragging_settings_scrollbar_ = false;
    int settings_scroll_drag_offset_ = 0;
    int corner_style_ = 0; // 0 platform default, 1 rounded, 2 square
    int settings_category_ = 0; // Appearance, Themes, Fonts, Behavior
    int accent_color_index_ = 0;
    struct SettingsHit { int id = 0; RECT rc{}; };
    std::vector<SettingsHit> settings_hits_;

    // Tabs and preferences
    std::vector<TabState> tabs_;
    int active_tab_ = 0;
    bool show_hidden_ = false;
    bool show_extensions_ = true;
    bool show_detail_pane_ = false;

    // Layout rects
    RECT rc_client_{};
    RECT rc_tabbar_{};
    RECT rc_navbar_{};
    RECT rc_addr_{};
    RECT rc_search_{};
    RECT rc_commandbar_{};
    RECT rc_sidebar_{};
    RECT rc_splitter_{};
    RECT rc_content_{};
    RECT rc_header_{};
    RECT rc_list_{};
    RECT rc_detailpane_{};
    RECT rc_statusbar_{};
    RECT rc_empty_cta_{};
    RECT rc_error_retry_{};
    RECT rc_error_thispc_{};
    RECT rc_search_stop_{};

    int sidebar_w_ = 200;
    int detailpane_w_ = 248;
    int col_w_[4] = { 250, 125, 130, 82 }; // Name, Date modified, Type, Size
    bool user_resized_cols_ = false;
    std::vector<DiskChipBtn> thispc_action_btns_;
    int hover_thispc_btn_ = -1;

    // Dynamic hit-testable UI elements
    std::vector<RECT> tab_rects_;
    std::vector<RECT> tab_close_rects_;
    RECT rc_new_tab_{};
    RECT rc_cap_min_{};
    RECT rc_cap_max_{};
    RECT rc_cap_close_{};
    std::vector<HitButton> nav_buttons_;
    std::vector<HitButton> cmd_buttons_;
    std::vector<HitButton> status_buttons_;
    std::vector<BreadcrumbSeg> breadcrumbs_;
    RECT rc_search_clear_{};

    // Interaction state
    FocusZone focus_zone_ = FocusZone::FileList;
    int focus_btn_idx_ = 0;
    bool keyboard_focus_visible_ = false;
    int hover_tab_ = -1;
    int hover_tab_close_ = -1;
    bool hover_new_tab_ = false;
    int hover_cap_ = 0; // 1=min, 2=max, 3=close
    int hover_nav_ = -1;
    int hover_cmd_ = -1;
    int hover_status_ = -1;
    int hover_crumb_ = -1;
    int hover_crumb_chev_ = -1;
    int hover_sidebar_ = -1;
    int hover_list_ = -1;
    int hover_col_ = -1;
    bool hover_scrollbar_ = false;
    bool hover_sidebar_scroll_ = false;
    int pressed_cmd_ = -1;
    int pressed_nav_ = -1;

    bool editing_address_ = false;
    bool editing_rename_ = false;
    uint64_t rename_start_tick_ = 0;
    bool deferred_dir_refresh_ = false;
    int rename_vis_index_ = -1;

    // Drag states
    bool dragging_splitter_ = false;
    int dragging_col_ = -1;
    int drag_start_x_ = 0;
    int drag_start_val_ = 0;
    bool dragging_scrollbar_ = false;
    int rename_hold_hit_ = -1;
    int scrollbar_drag_offset_ = 0;
    bool pending_marquee_ = false;
    int pending_marquee_hit_ = -1;
    WPARAM pending_marquee_wp_ = 0;
    bool dragging_marquee_ = false;
    POINT marquee_start_content_{};
    POINT marquee_cur_{};
    bool marquee_ctrl_ = false;
    bool marquee_shift_ = false;
    std::vector<uint8_t> marquee_base_sel_;

    // Native OLE Drag-and-Drop state (L2 hysteresis drag-out + live drop targets + spring-loaded tabs)
    bool pending_file_drag_ = false;
    bool pending_deselect_others_ = false;
    bool pending_ctrl_toggle_ = false;
    int pending_drag_hit_ = -1;
    POINT drag_down_pt_{};
    DropZone drop_zone_ = DropZone::None;
    int drop_index_ = -1;
    int drag_hover_tab_ = -1;
    ULONGLONG drag_hover_tab_tick_ = 0;
    ULONGLONG drag_scroll_tick_ = 0;

    // Type-ahead jump state
    std::wstring typeahead_;
    ULONGLONG typeahead_tick_ = 0;

    // Cut paths tracking for visual dimming
    std::unordered_set<std::wstring> cut_paths_;

    // Last tooltip string to avoid flicker
    std::wstring last_tooltip_;
    bool tracking_mouse_ = false;
    bool window_active_ = true;

    // Analytical Liquid Glass optics + spring physics state (auto-sleeps timer at equilibrium)
    LiquidMath::LiquidGlassRenderer glass_;
    LiquidMath::LiquidRectSpring tab_glass_;
    LiquidMath::LiquidRectSpring sidebar_active_glass_;
    LiquidMath::LiquidRectSpring sidebar_hover_glass_;
    LiquidMath::LiquidRectSpring nav_hover_glass_;
    LiquidMath::LiquidRectSpring cmd_hover_glass_;
    LiquidMath::LiquidRectSpring list_hover_glass_;
    LiquidMath::LiquidSpring scroll_spring_{ 0, 0, 0, 21.0f, 1.0f, false };
    LiquidMath::LiquidSpring nav_slide_spring_{ 0, 0, 0, 26.0f, 1.0f, false };
    LiquidMath::LiquidSpring zoom_spring_{ 96.0f, 0, 96.0f, 24.0f, 1.0f, false };
    POINT cursor_pt_{ 300, 120 };
    POINT last_list_light_pt_{ -9999, -9999 };
    POINT last_chrome_light_pt_{ -9999, -9999 };
    ULONGLONG last_light_tick_ = 0;
    ULONGLONG last_idle_arm_tick_ = 0;
    RECT prev_list_glass_rc_{};
    bool anim_timer_on_ = false;
    UINT anim_interval_ms_ = 16;
    double last_anim_ms_ = 0.0;
    float wheel_scroll_accum_ = 0.0f; // Residual fractional scroll for Precision Touchpad
    bool liquid_anim_enabled_ = false;
    bool os_reduced_motion_ = false;
    bool reduced_motion_ = true;
    bool idle_eco_active_ = false;
};
