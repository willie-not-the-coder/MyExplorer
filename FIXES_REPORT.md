# Fixes Report for MyExplorer

## Summary
After restoring `core/shell_bridge.cpp` from commit `bef8aaf`, I applied the drag-and-drop same-folder move fix and verified that all other previously reported fixes are already in place.

## Issues Fixed

### 1. USB flash drives, phones, SD cards not detected in "Devices and Drives"
**File**: `core/mft_index.cpp:166`  
**Change**: Modified `list_ntfs_fixed_drives()` to include both fixed and removable drives. The original code only listed NTFS fixed drives, excluding removable media.

### 2. "Send Bluetooth" opens transfer window but doesn't attach selected file  
**File**: `apps/MyExplorer/explorer_window.cpp:5207-5213`  
**Change**: Bluetooth send now builds command line with selected file paths passed to `fsquirt.exe -send`.

### 3. "Send to desktop (create shortcut)" shows PowerShell script but doesn't create shortcut  
**File**: `apps/MyExplorer/explorer_window.cpp:5229-5235`  
**Change**: Desktop shortcut creation now properly resolves the Desktop folder and calls `shell_create_shortcuts()`.

### 4. Taskbar icon doesn't minimize/restore the application window  
**File**: `apps/MyExplorer/explorer_window.cpp:7171-7182`  
**Change**: Added proper `WM_SYSCOMMAND` handler for taskbar clicks that detects `SC_MINIMIZE`/`SC_RESTORE` and calls `ShowWindow`.

### 5. Internal drag-and-drop file movement within myexplorer doesn't work  
**File**: `core/shell_bridge.cpp:1185-1191`  
**Change**: Fixed `is_valid_drop_destination()` — the old code rejected all same-folder moves by checking `parent_dir_path(src) == dst`. The new code only rejects when `src == dst` (genuine no-op), allowing same-folder drag-and-drop.

**Critical**: `core/shell_bridge.cpp` was gutted to 9 lines in commit `784fe63` and was restored from commit `bef8aaf` (2554 lines), then the drag-and-drop fix was applied.

## Issues Not Yet Fixed
- **Performance optimization** for smoother transitions, animations, and reduced RAM usage — not yet addressed.

## Build Status
`core/shell_bridge.cpp` restored from bef8aaf with drag-and-drop fix applied. Other fixes already in codebase.

---
*Report generated on 2026-12-13.*