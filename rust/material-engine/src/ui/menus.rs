//! Menus: "New", "Sort", "View", "..." and context menus (items, background).

use crate::app::{App, Cmd};
use crate::i18n::t;
use crate::model::{FileKind, Location, SortColumn, ViewMode};
use crate::ui::icons;
use crate::ui::widgets::{self, menu_check, menu_item, menu_radio, menu_separator};
use egui::Ui;

pub fn new_menu(app: &mut App, ui: &mut Ui) {
    widgets::menu_frame(ui, 230.0);
    let can = app.tab().loc.target_dir().is_some();
    if menu_item(ui, Some(icons::filled(icons::ICON_CREATE_NEW_FOLDER)), t("Folder"), Some("Ctrl+Shift+N"), can).clicked() {
        app.cmds.push(Cmd::NewFolder);
    }
    menu_separator(ui);
    if menu_item(ui, Some(icons::ICON_NOTE_ADD), t("Text Document"), None, can).clicked() {
        app.cmds.push(Cmd::NewTextFile);
    }
}

pub fn sort_menu(app: &mut App, ui: &mut Ui) {
    widgets::menu_frame(ui, 230.0);
    let t_ = app.tab();
    let sort = t_.sort;
    let mut cols = vec![SortColumn::Name, SortColumn::Modified, SortColumn::Type, SortColumn::Size, SortColumn::Created];
    match t_.loc {
        Location::RecycleBin => cols = vec![SortColumn::Name, SortColumn::Location, SortColumn::Deleted, SortColumn::Size, SortColumn::Type],
        Location::Search { .. } | Location::Gallery => cols.push(SortColumn::Location),
        _ => {}
    }
    for c in cols {
        if menu_radio(ui, sort.column == c, None, c.label()).clicked()
            && sort.column != c {
                app.cmds.push(Cmd::SetSort(c));
            }
    }
    menu_separator(ui);
    if menu_radio(ui, sort.ascending, Some(icons::ICON_ARROW_UPWARD), t("Ascending")).clicked() {
        app.cmds.push(Cmd::SetSortAscending(true));
    }
    if menu_radio(ui, !sort.ascending, Some(icons::ICON_ARROW_DOWNWARD), t("Descending")).clicked() {
        app.cmds.push(Cmd::SetSortAscending(false));
    }
}

pub fn view_icon(m: ViewMode) -> icons::Icon {
    match m {
        ViewMode::ExtraLargeIcons => icons::ICON_PHOTO,
        ViewMode::LargeIcons => icons::ICON_GRID_VIEW,
        ViewMode::MediumIcons => icons::ICON_VIEW_MODULE,
        ViewMode::SmallIcons => icons::ICON_VIEW_COMPACT,
        ViewMode::List => icons::ICON_VIEW_LIST,
        ViewMode::Details => icons::ICON_VIEW_HEADLINE,
        ViewMode::Tiles => icons::ICON_VIEW_AGENDA,
        ViewMode::Content => icons::ICON_CALENDAR_VIEW_MONTH,
    }
}

pub fn view_menu(app: &mut App, ui: &mut Ui) {
    widgets::menu_frame(ui, 290.0);
    let mode = app.tab().mode;
    for (i, m) in ViewMode::ALL.iter().enumerate() {
        let sc = format!("Ctrl+Shift+{}", i + 1);
        let r = menu_row_radio(ui, mode == *m, view_icon(*m), m.label(), &sc);
        if r.clicked() {
            app.cmds.push(Cmd::SetView(*m));
        }
    }
    menu_separator(ui);
    if menu_check(ui, app.s.compact, t("Compact view"), None).clicked() {
        app.cmds.push(Cmd::ToggleCompact);
    }
    ui.menu_button(format!("      {}", t("Show")), |ui| show_submenu(app, ui));
}

fn menu_row_radio(ui: &mut Ui, selected: bool, icon: icons::Icon, label: &str, shortcut: &str) -> egui::Response {
    let r = menu_item(ui, Some(icon), label, Some(shortcut), true);
    if selected {
        let p = widgets::pal();
        ui.painter().circle_filled(egui::pos2(r.rect.min.x + 6.0, r.rect.center().y), 3.0, p.primary);
    }
    r
}

pub fn show_submenu(app: &mut App, ui: &mut Ui) {
    widgets::menu_frame(ui, 300.0);
    if menu_check(ui, app.s.nav_pane, t("Navigation pane"), None).clicked() {
        app.cmds.push(Cmd::ToggleNavPane);
    }
    if menu_check(ui, app.s.details_pane, t("Details pane"), Some("Alt+Shift+P")).clicked() {
        app.cmds.push(Cmd::ToggleDetails);
    }
    if menu_check(ui, app.s.preview_pane, t("Preview pane"), Some("Alt+P")).clicked() {
        app.cmds.push(Cmd::TogglePreview);
    }
    if menu_check(ui, app.s.fav_bar, t("Favorites bar"), None).clicked() {
        app.cmds.push(Cmd::ToggleFavBar);
    }
    menu_separator(ui);
    if menu_check(ui, app.s.checkboxes, t("Item check boxes"), None).clicked() {
        app.cmds.push(Cmd::ToggleCheckboxes);
    }
    if menu_check(ui, app.s.show_extensions, t("File name extensions"), None).clicked() {
        app.cmds.push(Cmd::ToggleExtensions);
    }
    if menu_check(ui, app.s.show_hidden, t("Hidden items"), None).clicked() {
        app.cmds.push(Cmd::ToggleHidden);
    }
}

pub fn more_menu(app: &mut App, ui: &mut Ui) {
    widgets::menu_frame(ui, 320.0);
    let has_sel = app.tab().sel_count > 0;
    let browsing = !matches!(app.tab().loc, Location::Home | Location::ThisPc);
    if menu_item(ui, Some(icons::ICON_UNDO), t("Undo"), Some("Ctrl+Z"), crate::fs::ops::can_undo()).clicked() {
        app.cmds.push(Cmd::Undo);
    }
    menu_separator(ui);
    let pin_target = app
        .tab()
        .single_selected()
        .filter(|e| e.is_dir)
        .map(|e| e.path.clone())
        .or_else(|| app.tab().loc.path().map(|p| p.to_path_buf()));
    if let Some(p) = pin_target {
        let pinned = app.pins.iter().any(|x| crate::util::paths_equal(x, &p));
        if pinned {
            if menu_item(ui, Some(icons::ICON_PUSH_PIN), t("Unpin from Quick access"), None, true).clicked() {
                app.cmds.push(Cmd::Unpin(p));
            }
        } else if menu_item(ui, Some(icons::ICON_PUSH_PIN), t("Pin to Quick access"), None, true).clicked() {
            app.cmds.push(Cmd::Pin(p));
        }
    }
    if menu_item(ui, Some(icons::ICON_LINK), t("Copy as path"), Some("Ctrl+Shift+C"), true).clicked() {
        app.cmds.push(Cmd::CopyPath);
    }
    menu_separator(ui);
    if menu_item(ui, Some(icons::ICON_SELECT_ALL), t("Select all"), Some("Ctrl+A"), browsing).clicked() {
        app.cmds.push(Cmd::SelectAll);
    }
    if menu_item(ui, Some(icons::ICON_DESELECT), t("Select none"), None, has_sel).clicked() {
        app.cmds.push(Cmd::SelectNone);
    }
    if menu_item(ui, Some(icons::ICON_FLIP), t("Invert selection"), None, browsing).clicked() {
        app.cmds.push(Cmd::InvertSelection);
    }
    menu_separator(ui);
    if let Some(dir) = app.tab().loc.target_dir().map(|p| p.to_path_buf()) {
        if menu_item(ui, Some(icons::ICON_TERMINAL), t("Open in Terminal"), None, true).clicked() {
            app.cmds.push(Cmd::OpenTerminal(dir));
        }
    }
    if let Some(dir) = app.tab().loc.target_dir().map(|p| p.to_path_buf()) {
        if menu_item(ui, Some(icons::ICON_STORAGE), t("Analyze folder"), None, true).clicked() {
            app.cmds.push(Cmd::AnalyzeFolder(dir));
        }
    }
    if menu_item(ui, Some(icons::ICON_INFO), t("Properties"), Some("Alt+Enter"), true).clicked() {
        app.cmds.push(Cmd::Properties(app.tab().selected_paths()));
    }
    if menu_item(ui, Some(icons::ICON_TUNE), t("Options"), None, true).clicked() {
        app.cmds.push(Cmd::Options);
    }
    if menu_item(ui, Some(icons::ICON_HELP), t("Keyboard shortcuts"), None, true).clicked() {
        app.dialog = Some(crate::app::Dialog::Shortcuts);
    }
}

/// Windows 11 style quick action row at the top of item context menus.
fn quick_row(app: &mut App, ui: &mut Ui, can_rename: bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(4.0);
        if widgets::icon_button(ui, icons::ICON_CONTENT_CUT, t("Cut"), true).clicked() {
            app.cmds.push(Cmd::Cut);
            ui.close();
        }
        if widgets::icon_button(ui, icons::ICON_CONTENT_COPY, t("Copy"), true).clicked() {
            app.cmds.push(Cmd::Copy);
            ui.close();
        }
        if widgets::icon_button(ui, icons::ICON_DRIVE_FILE_RENAME_OUTLINE, t("Rename"), can_rename).clicked() {
            app.cmds.push(Cmd::Rename);
            ui.close();
        }
        if widgets::icon_button(ui, icons::ICON_LINK, t("Copy as path"), true).clicked() {
            app.cmds.push(Cmd::CopyPath);
            ui.close();
        }
        if widgets::icon_button(ui, icons::ICON_DELETE, t("Delete"), true).clicked() {
            app.cmds.push(Cmd::Delete { permanent: false });
            ui.close();
        }
    });
    menu_separator(ui);
}

pub fn item_menu(app: &mut App, ui: &mut Ui) {
    widgets::menu_frame(ui, 300.0);
    let tab = app.tab();
    let sel: Vec<crate::model::FileEntry> = tab.selected_entries().into_iter().cloned().collect();
    if sel.is_empty() {
        ui.close();
        return;
    }
    if matches!(tab.loc, Location::RecycleBin) {
        if menu_item(ui, Some(icons::ICON_RESTORE_FROM_TRASH), t("Restore"), None, true).clicked() {
            app.cmds.push(Cmd::RestoreSelected);
        }
        menu_separator(ui);
        if menu_item(ui, Some(icons::ICON_DELETE_FOREVER), t("Delete permanently"), Some("Del"), true).clicked() {
            app.cmds.push(Cmd::Delete { permanent: true });
        }
        menu_separator(ui);
        if menu_item(ui, Some(icons::ICON_INFO), t("Properties"), Some("Alt+Enter"), true).clicked() {
            app.cmds.push(Cmd::OpenSelected { new_tab: false });
        }
        return;
    }
    let single = sel.len() == 1;
    let first = sel[0].clone();
    let all_dirs = sel.iter().all(|e| e.is_dir);
    let in_search = tab.loc.is_search() || matches!(tab.loc, Location::Gallery);
    if let Location::Archive { archive, .. } = tab.loc.clone() {
        // Inside an archive: read-only actions.
        if menu_item(ui, Some(icons::ICON_OPEN_IN_NEW), t("Open"), Some("Enter"), true).clicked() {
            app.cmds.push(Cmd::OpenSelected { new_tab: false });
        }
        if all_dirs && menu_item(ui, Some(icons::ICON_TAB), t("Open in new tab"), None, true).clicked() {
            app.cmds.push(Cmd::OpenSelected { new_tab: true });
        }
        menu_separator(ui);
        if menu_item(ui, Some(icons::ICON_CONTENT_COPY), t("Copy"), Some("Ctrl+C"), true).clicked() {
            app.cmds.push(Cmd::Copy);
        }
        if menu_item(ui, Some(icons::ICON_LINK), t("Copy as path"), Some("Ctrl+Shift+C"), true).clicked() {
            app.cmds.push(Cmd::CopyPath);
        }
        menu_separator(ui);
        if menu_item(ui, Some(icons::ICON_UNARCHIVE), t("Extract all"), None, true).clicked() {
            app.cmds.push(Cmd::ExtractAll(archive));
        }
        if menu_item(ui, Some(icons::ICON_INFO), t("Properties"), Some("Alt+Enter"), true).clicked() {
            app.cmds.push(Cmd::Properties(sel.iter().map(|e| e.path.clone()).collect()));
        }
        return;
    }
    quick_row(app, ui, single);

    if menu_item(ui, Some(icons::ICON_LINK), t("Copy as path"), Some("Ctrl+Shift+C"), true).clicked() {
        app.cmds.push(Cmd::CopyPath);
    }
    menu_separator(ui);
    if menu_item(ui, Some(icons::ICON_OPEN_IN_NEW), t("Open"), Some("Enter"), true).clicked() {
        app.cmds.push(Cmd::OpenSelected { new_tab: false });
    }
    if all_dirs {
        if menu_item(ui, Some(icons::ICON_TAB), t("Open in new tab"), None, true).clicked() {
            app.cmds.push(Cmd::OpenSelected { new_tab: true });
        }
        if single && menu_item(ui, Some(icons::ICON_WEB_ASSET), t("Open in new window"), None, true).clicked() {
            app.cmds.push(Cmd::NewWindow(Some(first.path.clone())));
        }
    } else if single {
        if menu_item(ui, Some(icons::ICON_APPS), t("Open with..."), None, true).clicked() {
            app.cmds.push(Cmd::OpenWith(first.path.clone()));
        }
        if cfg!(windows) && matches!(first.kind(), FileKind::Executable) && menu_item(ui, Some(icons::ICON_SHIELD), t("Run as administrator"), None, true).clicked() {
            app.cmds.push(Cmd::RunAsAdmin(first.path.clone()));
        }
    }
    if in_search && single && menu_item(ui, Some(icons::ICON_FOLDER_OPEN), t("Open file location"), None, true).clicked() {
        app.cmds.push(Cmd::OpenLocation(first.path.clone()));
    }
    if single && !first.is_dir && crate::archive::is_archive(&first.path)
        && menu_item(ui, Some(icons::ICON_UNARCHIVE), t("Extract all"), None, true).clicked() {
            app.cmds.push(Cmd::ExtractAll(first.path.clone()));
        }
    menu_separator(ui);
    if single && first.is_dir {
        let pinned = app.pins.iter().any(|x| crate::util::paths_equal(x, &first.path));
        if pinned {
            if menu_item(ui, Some(icons::ICON_PUSH_PIN), t("Unpin from Quick access"), None, true).clicked() {
                app.cmds.push(Cmd::Unpin(first.path.clone()));
            }
        } else if menu_item(ui, Some(icons::ICON_PUSH_PIN), t("Pin to Quick access"), None, true).clicked() {
            app.cmds.push(Cmd::Pin(first.path.clone()));
        }
        let paste_ok = app.clip.is_some() || app.clipboard_has_files;
        if menu_item(ui, Some(icons::ICON_CONTENT_PASTE), t("Paste"), None, paste_ok).clicked() {
            app.cmds.push(Cmd::PasteInto(first.path.clone()));
        }
        if menu_item(ui, Some(icons::ICON_TERMINAL), t("Open in Terminal"), None, true).clicked() {
            app.cmds.push(Cmd::OpenTerminal(first.path.clone()));
        }
        menu_separator(ui);
    }
    // Explicit Send to destinations: Bluetooth, ZIP and Desktop shortcut.
    if !sel.iter().any(|e| e.is_virtual()) {
        let paths: Vec<std::path::PathBuf> = sel.iter().map(|e| e.path.clone()).collect();
        ui.menu_button(format!("      {}", t("Send to")), |ui| {
            widgets::menu_frame(ui, 260.0);
            if menu_item(ui, Some(icons::ICON_BLUETOOTH), t("Bluetooth"), None, cfg!(windows)).clicked() {
                app.cmds.push(Cmd::SendBluetooth(paths.clone()));
                ui.close();
            }
            if menu_item(ui, Some(icons::ICON_FOLDER_ZIP), t("Compress into ZIP"), None, true).clicked() {
                app.cmds.push(Cmd::Compress { paths: paths.clone(), quick: Some(crate::compress::Format::ZipDeflate) });
                ui.close();
            }
            if menu_item(ui, Some(icons::ICON_DESKTOP_WINDOWS), t("Desktop (create shortcut)"), None, cfg!(windows)).clicked() {
                app.cmds.push(Cmd::CreateDesktopShortcuts(paths.clone()));
                ui.close();
            }
        });
    }
    // Compress to... (additional archive formats; not for items inside an archive).
    if !sel.iter().any(|e| e.is_virtual()) {
        let paths: Vec<std::path::PathBuf> = sel.iter().map(|e| e.path.clone()).collect();
        ui.menu_button(format!("      {}", t("Compress to")), |ui| {
            widgets::menu_frame(ui, 250.0);
            if menu_item(ui, Some(icons::ICON_FOLDER_ZIP), t("ZIP file"), None, true).clicked() {
                app.cmds.push(Cmd::Compress { paths: paths.clone(), quick: Some(crate::compress::Format::ZipDeflate) });
            }
            if menu_item(ui, Some(icons::ICON_FOLDER_ZIP), t("7z file"), None, true).clicked() {
                app.cmds.push(Cmd::Compress { paths: paths.clone(), quick: Some(crate::compress::Format::SevenZ) });
            }
            menu_separator(ui);
            if menu_item(ui, Some(icons::ICON_TUNE), t("Advanced options..."), None, true).clicked() {
                app.cmds.push(Cmd::Compress { paths: paths.clone(), quick: None });
            }
        });
    }
    let fav_paths: Vec<std::path::PathBuf> = sel.iter().map(|e| e.path.clone()).collect();
    if menu_item(ui, Some(icons::ICON_STAR), t("Add to favorites"), None, true).clicked() {
        app.cmds.push(Cmd::AddFavorites(fav_paths));
    }
    let dirs: Vec<std::path::PathBuf> = sel.iter().filter(|e| e.is_dir && !e.is_virtual()).map(|e| e.path.clone()).collect();
    if !dirs.is_empty() && menu_item(ui, Some(icons::ICON_MANAGE_SEARCH), t("Index this folder"), None, true).clicked() {
        app.cmds.push(Cmd::IndexFolders(dirs));
    }
    if menu_item(ui, Some(icons::ICON_INFO), t("Properties"), Some("Alt+Enter"), true).clicked() {
        app.cmds.push(Cmd::Properties(sel.iter().map(|e| e.path.clone()).collect()));
    }
    if crate::platform::has_native_context_menu() {
        menu_separator(ui);
        if menu_item(ui, Some(icons::ICON_OPEN_IN_NEW_DOWN), t("Show more options"), Some("Shift+F10"), true).clicked() {
            app.cmds.push(Cmd::NativeMenu(sel.iter().map(|e| e.path.clone()).collect()));
            ui.close();
        }
    }
}

pub fn background_menu(app: &mut App, ui: &mut Ui) {
    widgets::menu_frame(ui, 260.0);
    let loc = app.tab().loc.clone();
    if matches!(loc, Location::RecycleBin) {
        if menu_item(ui, Some(icons::ICON_REFRESH), t("Refresh"), Some("F5"), true).clicked() {
            app.cmds.push(Cmd::Refresh);
        }
        menu_separator(ui);
        if menu_item(ui, Some(icons::ICON_DELETE_FOREVER), t("Empty Recycle Bin"), None, !app.tab().entries.is_empty()).clicked() {
            app.cmds.push(Cmd::EmptyTrash);
        }
        return;
    }
    ui.menu_button(format!("      {}", t("View")), |ui| view_menu(app, ui));
    ui.menu_button(format!("      {}", t("Sort")), |ui| sort_menu(app, ui));
    if menu_item(ui, Some(icons::ICON_REFRESH), t("Refresh"), Some("F5"), true).clicked() {
        app.cmds.push(Cmd::Refresh);
    }
    menu_separator(ui);
    let dir = loc.target_dir().map(|p| p.to_path_buf());
    let paste_ok = dir.is_some() && (app.clip.is_some() || app.clipboard_has_files);
    if menu_item(ui, Some(icons::ICON_CONTENT_PASTE), t("Paste"), Some("Ctrl+V"), paste_ok).clicked() {
        app.cmds.push(Cmd::Paste);
    }
    if menu_item(ui, Some(icons::ICON_UNDO), t("Undo"), Some("Ctrl+Z"), crate::fs::ops::can_undo()).clicked() {
        app.cmds.push(Cmd::Undo);
    }
    if let Some(dir) = dir {
        menu_separator(ui);
        ui.menu_button(format!("      {}", t("New")), |ui| new_menu(app, ui));
        menu_separator(ui);
        if menu_item(ui, Some(icons::ICON_TERMINAL), t("Open in Terminal"), None, true).clicked() {
            app.cmds.push(Cmd::OpenTerminal(dir.clone()));
        }
        let pinned = app.pins.iter().any(|x| crate::util::paths_equal(x, &dir));
        if !pinned && menu_item(ui, Some(icons::ICON_PUSH_PIN), t("Pin to Quick access"), None, true).clicked() {
            app.cmds.push(Cmd::Pin(dir.clone()));
        }
        if menu_item(ui, Some(icons::ICON_STAR), t("Add current folder to favorites"), None, true).clicked() {
            app.cmds.push(Cmd::AddFavorite(dir.clone()));
        }
        if menu_item(ui, Some(icons::ICON_FILTER_LIST), t("Find in this folder"), Some("Ctrl+F"), true).clicked() {
            app.cmds.push(Cmd::Find);
        }
        if menu_item(ui, Some(icons::ICON_INFO), t("Properties"), None, true).clicked() {
            app.cmds.push(Cmd::Properties(vec![dir]));
        }
    }
}
