//! State of one Explorer tab: location, history, entries, sorted view,
//! selection and transient UI state (rename, marquee, type-ahead...).

use crate::model::{FileEntry, Location, SortColumn, SortSpec, ViewMode};
use crate::util::natural_cmp;
use rayon::prelude::*;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const NONE: u32 = u32::MAX;
pub const LONG_PRESS_RENAME_DELAY: Duration = Duration::from_millis(700);
pub const SLOW_CLICK_RENAME_MIN: Duration = Duration::from_millis(550);
pub const SLOW_CLICK_RENAME_MAX: Duration = Duration::from_secs(3);

pub struct Rename {
    pub idx: u32,
    pub path: PathBuf,
    pub text: String,
    pub init: bool,
    /// Last non-empty character selection, retained while the editor context
    /// menu temporarily takes pointer/keyboard focus.
    pub selection: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Default)]
pub struct LayoutInfo {
    pub cols: usize,
    pub rows_per_page: usize,
    pub column_major: bool,
}

pub struct Marquee {
    pub start: egui::Pos2,
    pub cur: egui::Pos2,
    pub base: Option<Vec<bool>>,
}

pub struct Tab {
    pub id: u64,
    pub loc: Location,
    pub back: Vec<Location>,
    pub forward: Vec<Location>,

    pub entries: Vec<FileEntry>,
    pub view: Vec<u32>,
    pub pos_of: Vec<u32>,
    pub sel: Vec<bool>,
    pub sel_count: usize,
    pub anchor: Option<u32>,
    pub focus: Option<u32>,
    pub trash: Vec<trash::TrashItem>,

    pub req: u64,
    pub cancel: Arc<AtomicBool>,
    pub loading: bool,
    pub snapshot: bool,
    pub pending: Vec<FileEntry>,
    pub error: Option<String>,
    pub view_dirty: bool,
    pub last_rebuild: Instant,
    pub from_index: bool,
    pub load_started: Instant,

    pub mode: ViewMode,
    pub sort: SortSpec,

    pub search_text: String,
    pub search_changed: Option<Instant>,
    pub address_edit: Option<String>,
    pub address_focus_pending: bool,
    pub rename: Option<Rename>,
    pub last_item_click: Option<(PathBuf, Instant)>,
    pub rename_press: Option<(PathBuf, egui::Pos2, Instant)>,
    pub scroll_to_focus: bool,
    pub reset_scroll: bool,
    pub typeahead: String,
    pub typeahead_at: Instant,
    pub select_after_load: Vec<PathBuf>,
    pub layout: LayoutInfo,
    pub marquee: Option<Marquee>,
    /// "Hidden items" setting used by the last view rebuild.
    pub show_hidden: bool,
    /// Ctrl+F find bar: `Some` while open; filters the current view.
    pub find: Option<String>,
    pub find_focus: bool,
    /// Put the caret at the end instead of selecting all when focusing.
    pub find_caret_end: bool,
    /// Progress of the running deep search.
    pub search_progress: Option<crate::deepsearch::Progress>,
}

impl Tab {
    pub fn new(id: u64, loc: Location) -> Tab {
        Tab {
            id,
            loc,
            back: Vec::new(),
            forward: Vec::new(),
            entries: Vec::new(),
            view: Vec::new(),
            pos_of: Vec::new(),
            sel: Vec::new(),
            sel_count: 0,
            anchor: None,
            focus: None,
            trash: Vec::new(),
            req: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            loading: false,
            snapshot: false,
            pending: Vec::new(),
            error: None,
            view_dirty: false,
            last_rebuild: Instant::now(),
            from_index: false,
            load_started: Instant::now(),
            mode: ViewMode::Details,
            sort: SortSpec::default(),
            search_text: String::new(),
            search_changed: None,
            address_edit: None,
            address_focus_pending: false,
            rename: None,
            last_item_click: None,
            rename_press: None,
            scroll_to_focus: false,
            reset_scroll: true,
            typeahead: String::new(),
            typeahead_at: Instant::now(),
            select_after_load: Vec::new(),
            layout: LayoutInfo::default(),
            marquee: None,
            show_hidden: false,
            find: None,
            find_focus: false,
            find_caret_end: false,
            search_progress: None,
        }
    }

    pub fn title(&self) -> String {
        self.loc.title()
    }

    pub fn clear_contents(&mut self) {
        self.search_progress = None;
        self.entries.clear();
        self.view.clear();
        self.pos_of.clear();
        self.sel.clear();
        self.sel_count = 0;
        self.anchor = None;
        self.focus = None;
        self.trash.clear();
        self.pending.clear();
        self.snapshot = false;
        self.error = None;
        self.rename = None;
        self.last_item_click = None;
        self.rename_press = None;
        self.marquee = None;
        self.reset_scroll = true;
        self.from_index = false;
        self.find = None;
        self.view_dirty = true;
    }

    pub fn append(&mut self, mut batch: Vec<FileEntry>) {
        self.sel.extend(std::iter::repeat_n(false, batch.len()));
        self.entries.append(&mut batch);
        self.view_dirty = true;
    }

    /// Replaces all entries, keeping selection/focus by path.
    pub fn replace_entries(&mut self, new: Vec<FileEntry>) {
        let selected: HashSet<PathBuf> = self.selected_paths().into_iter().collect();
        let focus = self.focus.and_then(|f| self.entries.get(f as usize)).map(|e| e.path.clone());
        let anchor = self.anchor.and_then(|f| self.entries.get(f as usize)).map(|e| e.path.clone());
        let rename_path = self.rename.as_ref().map(|r| r.path.clone());
        self.entries = new;
        self.sel = self.entries.iter().map(|e| selected.contains(&e.path)).collect();
        self.sel_count = self.sel.iter().filter(|s| **s).count();
        let find = |p: &Option<PathBuf>, entries: &[FileEntry]| {
            p.as_ref()
                .and_then(|p| entries.iter().position(|e| &e.path == p))
                .map(|i| i as u32)
        };
        self.focus = find(&focus, &self.entries);
        self.anchor = find(&anchor, &self.entries);
        if let Some(r) = &mut self.rename {
            match find(&rename_path, &self.entries) {
                Some(i) => r.idx = i,
                None => self.rename = None,
            }
        }
        // The old view indexes the old entries: rebuild right away.
        self.rebuild_view(self.show_hidden);
    }

    pub fn rebuild_view(&mut self, show_hidden: bool) {
        self.show_hidden = show_hidden;
        let entries = &self.entries;
        let finder = self
            .find
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(crate::search::Matcher::parse)
            .filter(|m| !m.is_empty());
        let show_protected = crate::model::show_protected_os();
        let mut v: Vec<u32> = (0..entries.len() as u32)
            .filter(|&i| {
                let e = &entries[i as usize];
                (show_hidden || !e.is_hidden())
                    && (show_protected || !e.is_protected())
                    && finder.as_ref().is_none_or(|m| m.matches(&e.name.to_lowercase(), e.is_dir))
            })
            .collect();
        let col = self.sort.column;
        let asc = self.sort.ascending;
        let type_keys: Option<HashMap<&str, String>> = if col == SortColumn::Type {
            let mut m = HashMap::new();
            for e in entries.iter() {
                if !e.is_dir {
                    m.entry(&*e.ext).or_insert_with(|| e.type_name().to_lowercase());
                }
            }
            Some(m)
        } else {
            None
        };
        let cmp = |a: &u32, b: &u32| -> Ordering {
            let ea = &entries[*a as usize];
            let eb = &entries[*b as usize];
            let o = match col {
                SortColumn::Name => Ordering::Equal,
                SortColumn::Modified => ea.modified.cmp(&eb.modified),
                SortColumn::Created => ea.created.cmp(&eb.created),
                SortColumn::Size => ea.size.cmp(&eb.size),
                SortColumn::Type => match &type_keys {
                    Some(m) => {
                        let ka = m.get(&*ea.ext).map(String::as_str).unwrap_or("");
                        let kb = m.get(&*eb.ext).map(String::as_str).unwrap_or("");
                        ka.cmp(kb)
                    }
                    None => Ordering::Equal,
                },
                SortColumn::Location => {
                    let la = ea.extra.as_ref().map(|x| x.location.as_str()).unwrap_or("");
                    let lb = eb.extra.as_ref().map(|x| x.location.as_str()).unwrap_or("");
                    natural_cmp(la, lb)
                }
                SortColumn::Deleted => {
                    let la = ea.extra.as_ref().map(|x| x.deleted).unwrap_or(0);
                    let lb = eb.extra.as_ref().map(|x| x.deleted).unwrap_or(0);
                    la.cmp(&lb)
                }
            };
            let o = o.then_with(|| natural_cmp(&ea.name, &eb.name));
            if asc {
                o
            } else {
                o.reverse()
            }
        };
        if v.len() > 4000 {
            v.par_sort_by(cmp);
        } else {
            v.sort_by(cmp);
        }
        let mut pos_of = vec![NONE; entries.len()];
        for (pos, &i) in v.iter().enumerate() {
            pos_of[i as usize] = pos as u32;
        }
        // Hidden entries can't stay selected.
        for (i, s) in self.sel.iter_mut().enumerate() {
            if *s && pos_of[i] == NONE {
                *s = false;
            }
        }

        self.sel_count = self.sel.iter().filter(|s| **s).count();
        self.view = v;
        self.pos_of = pos_of;
        self.view_dirty = false;
        self.last_rebuild = Instant::now();
    }

    // -----------------------------------------------------------------------
    // Selection

    pub fn is_selected(&self, idx: u32) -> bool {
        self.sel.get(idx as usize).copied().unwrap_or(false)
    }

    pub fn selected_indices(&self) -> Vec<u32> {
        self.view
            .iter()
            .copied()
            .filter(|&i| self.sel[i as usize])
            .collect()
    }

    pub fn selected_entries(&self) -> Vec<&FileEntry> {
        self.selected_indices()
            .into_iter()
            .map(|i| &self.entries[i as usize])
            .collect()
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected_entries().into_iter().map(|e| e.path.clone()).collect()
    }

    pub fn single_selected(&self) -> Option<&FileEntry> {
        if self.sel_count == 1 {
            self.selected_entries().into_iter().next()
        } else {
            None
        }
    }

    pub fn clear_selection(&mut self) {
        if self.sel_count > 0 {
            self.sel.iter_mut().for_each(|s| *s = false);
            self.sel_count = 0;
        }
    }

    pub fn set_selected(&mut self, idx: u32, on: bool) {
        if let Some(s) = self.sel.get_mut(idx as usize) {
            if *s != on {
                *s = on;
                if on {
                    self.sel_count += 1;
                } else {
                    self.sel_count -= 1;
                }
            }
        }
    }

    pub fn select_only(&mut self, idx: u32) {
        self.clear_selection();
        self.set_selected(idx, true);
        self.focus = Some(idx);
        self.anchor = Some(idx);
    }

    pub fn toggle(&mut self, idx: u32) {
        let on = !self.is_selected(idx);
        self.set_selected(idx, on);
        self.focus = Some(idx);
        self.anchor = Some(idx);
    }

    pub fn select_all(&mut self) {
        for &i in &self.view {
            self.sel[i as usize] = true;
        }
        self.sel_count = self.view.len();
    }

    pub fn invert_selection(&mut self) {
        for &i in &self.view {
            self.sel[i as usize] = !self.sel[i as usize];
        }
        self.sel_count = self.sel.iter().filter(|s| **s).count();
    }

    pub fn pos(&self, idx: u32) -> Option<usize> {
        self.pos_of
            .get(idx as usize)
            .copied()
            .filter(|&p| p != NONE)
            .map(|p| p as usize)
    }

    pub fn focus_pos(&self) -> Option<usize> {
        self.focus.and_then(|f| self.pos(f))
    }

    /// Selects the range between the anchor and `to_pos` (view positions).
    pub fn select_range_to(&mut self, to_pos: usize, additive: bool) {
        let from = self.anchor.and_then(|a| self.pos(a)).unwrap_or(0);
        if !additive {
            self.clear_selection();
        }
        let (a, b) = if from <= to_pos { (from, to_pos) } else { (to_pos, from) };
        for p in a..=b.min(self.view.len().saturating_sub(1)) {
            let i = self.view[p];
            self.set_selected(i, true);
        }
        if let Some(&i) = self.view.get(to_pos) {
            self.focus = Some(i);
        }
    }

    /// Click handling with Windows semantics.
    pub fn click_select(&mut self, idx: u32, ctrl: bool, shift: bool) {
        if shift {
            if let Some(p) = self.pos(idx) {
                self.select_range_to(p, ctrl);
            }
        } else if ctrl {
            self.toggle(idx);
        } else {
            self.select_only(idx);
        }
    }

    /// Keyboard focus movement to view position `to`.
    pub fn move_focus_to(&mut self, to: usize, shift: bool, ctrl: bool) {
        if self.view.is_empty() {
            return;
        }
        let to = to.min(self.view.len() - 1);
        let idx = self.view[to];
        if shift {
            if self.anchor.is_none() {
                self.anchor = self.focus.or(Some(idx));
            }
            self.select_range_to(to, ctrl);
        } else if ctrl {
            self.focus = Some(idx);
        } else {
            self.select_only(idx);
        }
        self.scroll_to_focus = true;
    }

    pub fn select_paths(&mut self, paths: &[PathBuf]) -> bool {
        if paths.is_empty() {
            return false;
        }
        let set: HashSet<&PathBuf> = paths.iter().collect();
        let hits: Vec<u32> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| set.contains(&e.path))
            .map(|(i, _)| i as u32)
            .collect();
        let any = !hits.is_empty();
        if any {
            self.clear_selection();
        }
        for &i in &hits {
            self.set_selected(i, true);
        }
        let first = hits.first().copied();
        if let Some(f) = first {
            self.focus = Some(f);
            self.anchor = Some(f);
            self.scroll_to_focus = true;
        }
        any
    }

    /// Type-ahead: select the next item whose name starts with the typed text.
    pub fn type_ahead(&mut self, ch: char) {
        let now = Instant::now();
        if now.duration_since(self.typeahead_at).as_millis() > 1000 {
            self.typeahead.clear();
        }
        self.typeahead_at = now;
        self.typeahead.extend(ch.to_lowercase());
        let needle = self.typeahead.clone();
        let repeated = needle.chars().all(|c| needle.starts_with(c));
        let n = self.view.len();
        if n == 0 {
            return;
        }
        let start = self.focus_pos().map(|p| if repeated { p + 1 } else { p }).unwrap_or(0);
        let probe = if repeated && needle.chars().count() > 1 {
            needle.chars().next().map(String::from).unwrap_or_default()
        } else {
            needle
        };
        let found = (0..n)
            .map(|k| (start + k) % n)
            .find(|&p| self.entries[self.view[p] as usize].name.to_lowercase().starts_with(&probe));
        if let Some(p) = found {
            self.move_focus_to(p, false, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Tab;
    use crate::model::{FileEntry, Location, SortColumn, SortSpec};
    use std::path::PathBuf;

    #[test]
    fn sort_options_order_files_and_folders_by_the_selected_key() {
        let mut tab = Tab::new(0, Location::Home);
        tab.entries = vec![
            FileEntry {
                name: "z-folder".into(),
                path: PathBuf::from(r"C:\folder"),
                is_dir: true,
                size: 0,
                modified: 20,
                created: 20,
                attrs: 0,
                ext: "".into(),
                extra: Some(Box::new(crate::model::EntryExtra {
                    location: "z".into(),
                    deleted: 20,
                    ..Default::default()
                })),
            },
            FileEntry {
                name: "a-file.txt".into(),
                path: PathBuf::from(r"C:\file.txt"),
                is_dir: false,
                size: 1,
                modified: 10,
                created: 10,
                attrs: 0,
                ext: "txt".into(),
                extra: Some(Box::new(crate::model::EntryExtra {
                    location: "a".into(),
                    deleted: 10,
                    ..Default::default()
                })),
            },
        ];
        tab.sel = vec![false; tab.entries.len()];
        let cases = [
            (SortColumn::Name, vec![1, 0]),
            (SortColumn::Modified, vec![1, 0]),
            (SortColumn::Created, vec![1, 0]),
            (SortColumn::Size, vec![0, 1]),
            (SortColumn::Type, vec![0, 1]),
            (SortColumn::Location, vec![1, 0]),
            (SortColumn::Deleted, vec![1, 0]),
        ];

        for (column, expected) in cases {
            tab.sort = SortSpec { column, ascending: true };
            tab.rebuild_view(false);
            assert_eq!(tab.view, expected, "sort column: {column:?}");
        }
    }
}
