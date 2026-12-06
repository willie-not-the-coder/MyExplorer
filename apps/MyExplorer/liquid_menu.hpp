#pragma once

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <string>
#include <vector>

#include "theme.hpp"

struct LiquidMenuItem {
    UINT id = 0;
    std::wstring label;
    std::wstring shortcut;
    wchar_t glyph = 0;
    bool checked = false;
    bool enabled = true;
    bool is_separator = false;
};

// Displays a native Win32 Liquid Glass floating popup menu with analytical spring-gliding
// hover refraction, DWM rounded corners, keyboard navigation, and zero idle CPU at equilibrium.
// Returns the chosen item's id, or 0 if dismissed.
void set_liquid_menu_preferences(int width_percent, int font_percent);

UINT show_liquid_popup_menu(
    HWND owner,
    POINT screen_pt,
    const std::vector<LiquidMenuItem>& items,
    const ThemeColors& theme,
    UINT dpi,
    bool reduced_motion
);
