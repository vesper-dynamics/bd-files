//! Tabs maintain independent directory or virtual archive state, multi-selection,
//! query, sort, and history. An async completion must match the tab and generation
//! that requested it.
use crate::{
    archive::{ArchiveListing, VirtualItem},
    catalog::{Directory, Entry, Kind},
};
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visit {
    Push,
    Back,
    Forward,
    Refresh,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Name,
    Size,
    Modified,
}

/// Active virtual-folder view inside an opened archive.
#[derive(Clone, Debug)]
pub struct ArchiveTab {
    pub listing: ArchiveListing,
    /// Relative directory inside the archive (`""` for archive root).
    pub inner: String,
    /// Immediate virtual children of `inner`.
    pub items: Vec<VirtualItem>,
    /// Filtered/sorted row indices into `items`.
    pub visible: Vec<usize>,
    /// Selected virtual paths inside the current virtual folder.
    pub selected: BTreeSet<String>,
    /// Focused virtual path for keyboard stepping and range anchor.
    pub focus: Option<String>,
    pub anchor: Option<String>,
}

impl ArchiveTab {
    pub fn new(listing: ArchiveListing) -> Self {
        let mut tab = Self {
            listing,
            inner: String::new(),
            items: Vec::new(),
            visible: Vec::new(),
            selected: BTreeSet::new(),
            focus: None,
            anchor: None,
        };
        tab.enter(String::new(), "", false, Sort::Name);
        tab
    }

    pub fn enter(&mut self, inner: String, filter: &str, hidden: bool, sort: Sort) {
        self.inner = inner.trim_matches('/').to_owned();
        self.items = self.listing.list_dir(&self.inner);
        self.selected.clear();
        self.focus = None;
        self.anchor = None;
        let _ = self.rebuild(filter, hidden, sort);
    }

    pub fn rebuild(&mut self, filter: &str, hidden: bool, sort: Sort) -> Option<String> {
        self.visible.clear();
        let query = match bd_search::Query::parse(filter) {
            Ok(q) => q,
            Err(e) => {
                self.selected.clear();
                self.focus = None;
                return Some(e.to_string());
            }
        };
        let mut hits = Vec::new();
        for (i, item) in self.items.iter().enumerate() {
            if !hidden && item.name.starts_with('.') {
                continue;
            }
            if let Some(m) = query.find(&item.name) {
                hits.push((i, m.cost));
            }
        }
        if filter.is_empty() {
            match sort {
                Sort::Name => {}
                Sort::Size => hits.sort_by_key(|(i, _)| {
                    (
                        self.items[*i].kind != Kind::Folder,
                        std::cmp::Reverse(self.items[*i].size),
                        *i,
                    )
                }),
                Sort::Modified => hits.sort_by_key(|(i, _)| {
                    (
                        self.items[*i].kind != Kind::Folder,
                        std::cmp::Reverse(self.items[*i].modified),
                        *i,
                    )
                }),
            }
        } else {
            hits.sort_by_key(|(i, cost)| (*cost, *i));
        }
        self.visible = hits.into_iter().map(|(i, _)| i).collect();
        let visible_paths: BTreeSet<&str> = self
            .visible
            .iter()
            .map(|&i| self.items[i].virtual_path.as_str())
            .collect();
        self.selected.retain(|p| visible_paths.contains(p.as_str()));
        if self
            .focus
            .as_ref()
            .is_some_and(|p| !visible_paths.contains(p.as_str()))
        {
            self.focus = self.selected.iter().next().cloned();
        }
        None
    }

    pub fn row(&self, row: usize) -> Option<&VirtualItem> {
        self.items.get(*self.visible.get(row)?)
    }

    pub fn select_click(&mut self, row: usize, ctrl: bool, shift: bool) {
        let Some(item) = self.row(row).cloned() else {
            return;
        };
        if shift
            && let Some(anchor_path) = &self.anchor
            && let Some(anchor_row) = self
                .visible
                .iter()
                .position(|&i| self.items[i].virtual_path == *anchor_path)
        {
            let (lo, hi) = if anchor_row <= row {
                (anchor_row, row)
            } else {
                (row, anchor_row)
            };
            if !ctrl {
                self.selected.clear();
            }
            for r in lo..=hi {
                if let Some(it) = self.row(r) {
                    self.selected.insert(it.virtual_path.clone());
                }
            }
            self.focus = Some(item.virtual_path);
            return;
        }
        if ctrl {
            if !self.selected.remove(&item.virtual_path) {
                self.selected.insert(item.virtual_path.clone());
            }
            self.focus = Some(item.virtual_path.clone());
            self.anchor = Some(item.virtual_path);
        } else {
            self.selected.clear();
            self.selected.insert(item.virtual_path.clone());
            self.focus = Some(item.virtual_path.clone());
            self.anchor = Some(item.virtual_path);
        }
    }

    pub fn select_all(&mut self) {
        self.selected = self
            .visible
            .iter()
            .map(|&i| self.items[i].virtual_path.clone())
            .collect();
        if self.focus.is_none() {
            self.focus = self.row(0).map(|i| i.virtual_path.clone());
        }
    }

    pub fn step(&mut self, next: bool, extend: bool) -> Option<usize> {
        if self.visible.is_empty() {
            return None;
        }
        let current = self.focus.as_ref().and_then(|p| {
            self.visible
                .iter()
                .position(|&i| self.items[i].virtual_path == *p)
        });
        let row = match (current, next) {
            (Some(i), true) => (i + 1).min(self.visible.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
            (None, true) => 0,
            (None, false) => self.visible.len() - 1,
        };
        if extend {
            if self.anchor.is_none() {
                self.anchor = self
                    .focus
                    .clone()
                    .or_else(|| self.row(row).map(|i| i.virtual_path.clone()));
            }
            self.select_click(row, false, true);
        } else {
            self.select_click(row, false, false);
        }
        Some(row)
    }

    pub fn selected_paths(&self) -> Vec<String> {
        self.selected.iter().cloned().collect()
    }

    pub fn focused_item(&self) -> Option<&VirtualItem> {
        let p = self.focus.as_ref()?;
        self.items.iter().find(|i| i.virtual_path == *p)
    }
}

#[derive(Debug)]
pub struct Tab {
    pub id: u64,
    pub path: PathBuf,
    pub directory: Option<Directory>,
    pub archive: Option<ArchiveTab>,
    pub history: Vec<PathBuf>,
    pub cursor: usize,
    pub filter: String,
    pub hidden: bool,
    pub sort: Sort,
    pub visible: Vec<usize>,
    /// Focused/primary selected path (kept in sync with `selected` for single-item callers).
    pub selection: Option<PathBuf>,
    /// Full multi-selection set of real paths in the current directory.
    pub selected: BTreeSet<PathBuf>,
    /// Range-selection anchor for Shift+Click and Shift+Arrow.
    pub anchor: Option<PathBuf>,
    pub generation: u64,
    pub busy: bool,
    pub error: Option<String>,
}

impl Tab {
    pub fn new(id: u64, path: PathBuf) -> Self {
        Self {
            id,
            path: path.clone(),
            directory: None,
            archive: None,
            history: vec![path],
            cursor: 0,
            filter: String::new(),
            hidden: false,
            sort: Sort::Name,
            visible: vec![],
            selection: None,
            selected: BTreeSet::new(),
            anchor: None,
            generation: 0,
            busy: false,
            error: None,
        }
    }

    /// Whether this tab is currently browsing inside an opened archive.
    pub fn in_archive(&self) -> bool {
        self.archive.is_some()
    }

    /// Enter a read-only virtual archive view while preserving the parent folder history.
    pub fn enter_archive(&mut self, listing: ArchiveListing) {
        self.filter.clear();
        self.error = None;
        let mut view = ArchiveTab::new(listing);
        self.error = view.rebuild(&self.filter, self.hidden, self.sort);
        self.archive = Some(view);
    }

    /// Navigate up one level inside an archive; returns `true` if handled within the archive
    /// (including exiting from archive root back to its parent folder).
    pub fn archive_up(&mut self) -> bool {
        let Some(arch) = &mut self.archive else {
            return false;
        };
        if arch.inner.is_empty() {
            self.archive = None;
            self.filter.clear();
            self.rebuild();
        } else {
            let parent = match arch.inner.rsplit_once('/') {
                Some((head, _)) => head.to_owned(),
                None => String::new(),
            };
            self.filter.clear();
            arch.enter(parent, "", self.hidden, self.sort);
        }
        true
    }

    pub fn target(&self, visit: Visit) -> Option<PathBuf> {
        match visit {
            Visit::Back => self
                .cursor
                .checked_sub(1)
                .and_then(|n| self.history.get(n))
                .cloned(),
            Visit::Forward => self.history.get(self.cursor + 1).cloned(),
            Visit::Refresh => Some(self.path.clone()),
            Visit::Push => None,
        }
    }

    pub fn begin(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.busy = true;
        self.error = None;
        self.generation
    }

    pub fn finish(
        &mut self,
        generation: u64,
        visit: Visit,
        result: std::io::Result<Directory>,
    ) -> bool {
        if generation != self.generation {
            return false;
        }
        self.busy = false;
        self.archive = None;
        match result {
            Err(e) => self.error = Some(e.to_string()),
            Ok(directory) => {
                let path = directory.path.clone();
                match visit {
                    Visit::Push if path != self.path => {
                        self.history.truncate(self.cursor + 1);
                        self.history.push(path.clone());
                        self.cursor = self.history.len() - 1;
                    }
                    Visit::Back => self.cursor = self.cursor.saturating_sub(1),
                    Visit::Forward => self.cursor = (self.cursor + 1).min(self.history.len() - 1),
                    _ => {}
                }
                if let Some(current) = self.history.get_mut(self.cursor) {
                    *current = path.clone();
                }
                if visit != Visit::Refresh {
                    self.clear_selection();
                    self.filter.clear();
                }
                self.path = path;
                self.directory = Some(directory);
                self.rebuild();
            }
        }
        true
    }

    pub fn rebuild(&mut self) {
        if let Some(arch) = &mut self.archive {
            self.error = arch.rebuild(&self.filter, self.hidden, self.sort);
            return;
        }
        self.visible.clear();
        let query = match bd_search::Query::parse(&self.filter) {
            Ok(q) => q,
            Err(e) => {
                self.error = Some(e.to_string());
                self.clear_selection();
                return;
            }
        };
        self.error = None;
        let Some(directory) = &self.directory else {
            return;
        };
        let mut hits = Vec::new();
        for (i, entry) in directory.entries.iter().enumerate() {
            if !self.hidden && entry.hidden() {
                continue;
            }
            if let Some(m) = query.find(&entry.display()) {
                hits.push((i, m.cost))
            }
        }
        if self.filter.is_empty() {
            match self.sort {
                Sort::Name => {}
                Sort::Size => hits.sort_by_key(|(i, _)| {
                    (
                        directory.entries[*i].kind != Kind::Folder,
                        std::cmp::Reverse(directory.entries[*i].size),
                        *i,
                    )
                }),
                Sort::Modified => hits.sort_by_key(|(i, _)| {
                    (
                        directory.entries[*i].kind != Kind::Folder,
                        std::cmp::Reverse(directory.entries[*i].modified),
                        *i,
                    )
                }),
            }
        } else {
            hits.sort_by_key(|(i, cost)| (*cost, *i));
        }
        self.visible = hits.into_iter().map(|(i, _)| i).collect();
        let visible_paths: BTreeSet<&PathBuf> = self
            .visible
            .iter()
            .map(|&i| &directory.entries[i].path)
            .collect();
        self.selected.retain(|p| visible_paths.contains(p));
        if self
            .selection
            .as_ref()
            .is_some_and(|p| !visible_paths.contains(p))
        {
            self.selection = self.selected.iter().next().cloned();
        }
    }

    pub fn row(&self, row: usize) -> Option<&Entry> {
        self.directory
            .as_ref()?
            .entries
            .get(*self.visible.get(row)?)
    }

    pub fn selected(&self) -> Option<&Entry> {
        let path = self.selection.as_ref()?;
        self.directory
            .as_ref()?
            .entries
            .iter()
            .find(|e| e.path == *path)
    }

    /// Return all currently selected entries in visible display order.
    pub fn selected_entries(&self) -> Vec<Entry> {
        let Some(dir) = &self.directory else {
            return Vec::new();
        };
        if self.selected.is_empty() {
            return self.selected().cloned().into_iter().collect();
        }
        self.visible
            .iter()
            .filter_map(|&i| {
                let e = &dir.entries[i];
                self.selected.contains(&e.path).then(|| e.clone())
            })
            .collect()
    }

    /// Return `(selected_count, selected_file_bytes)` for status bar display.
    pub fn selected_summary(&self) -> (usize, u64) {
        if let Some(arch) = &self.archive {
            let mut count = 0usize;
            let mut bytes = 0u64;
            for item in &arch.items {
                if arch.selected.contains(&item.virtual_path) {
                    count += 1;
                    bytes = bytes.saturating_add(item.size);
                }
            }
            return (count, bytes);
        }
        let entries = self.selected_entries();
        let bytes = entries
            .iter()
            .filter(|e| e.kind == Kind::File)
            .fold(0u64, |acc, e| acc.saturating_add(e.size));
        (entries.len(), bytes)
    }

    pub fn is_selected(&self, path: &PathBuf) -> bool {
        self.selected.contains(path) || self.selection.as_ref() == Some(path)
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
        self.selected.clear();
        self.anchor = None;
        if let Some(arch) = &mut self.archive {
            arch.selected.clear();
            arch.focus = None;
            arch.anchor = None;
        }
    }

    pub fn select(&mut self, row: usize) {
        self.select_click(row, false, false);
    }

    /// Handle pointer/keyboard selection with optional Ctrl (toggle) and Shift (range).
    pub fn select_click(&mut self, row: usize, ctrl: bool, shift: bool) {
        if let Some(arch) = &mut self.archive {
            arch.select_click(row, ctrl, shift);
            return;
        }
        let Some(path) = self.row(row).map(|e| e.path.clone()) else {
            return;
        };
        if shift
            && let Some(anchor_path) = &self.anchor
            && let Some(anchor_row) = self.visible.iter().position(|&i| {
                self.directory
                    .as_ref()
                    .is_some_and(|d| d.entries[i].path == *anchor_path)
            })
        {
            let (lo, hi) = if anchor_row <= row {
                (anchor_row, row)
            } else {
                (row, anchor_row)
            };
            if !ctrl {
                self.selected.clear();
            }
            for r in lo..=hi {
                if let Some(e) = self.row(r) {
                    self.selected.insert(e.path.clone());
                }
            }
            self.selection = Some(path);
            return;
        }
        if ctrl {
            if !self.selected.remove(&path) {
                self.selected.insert(path.clone());
                self.selection = Some(path.clone());
            } else if self.selection.as_ref() == Some(&path) {
                self.selection = self.selected.iter().next().cloned();
            }
            self.anchor = Some(path);
        } else {
            self.selected.clear();
            self.selected.insert(path.clone());
            self.selection = Some(path.clone());
            self.anchor = Some(path);
        }
    }

    pub fn select_all(&mut self) {
        if let Some(arch) = &mut self.archive {
            arch.select_all();
            return;
        }
        let Some(dir) = &self.directory else {
            return;
        };
        self.selected = self
            .visible
            .iter()
            .map(|&i| dir.entries[i].path.clone())
            .collect();
        if self.selection.is_none() {
            self.selection = self.row(0).map(|e| e.path.clone());
        }
    }

    pub fn step(&mut self, next: bool) -> Option<usize> {
        self.step_extend(next, false)
    }

    pub fn step_extend(&mut self, next: bool, extend: bool) -> Option<usize> {
        if let Some(arch) = &mut self.archive {
            return arch.step(next, extend);
        }
        if self.visible.is_empty() {
            return None;
        }
        let index = self.selection.as_ref().and_then(|p| {
            self.visible.iter().position(|i| {
                self.directory
                    .as_ref()
                    .is_some_and(|d| d.entries[*i].path == *p)
            })
        });
        let row = match (index, next) {
            (Some(i), true) => (i + 1).min(self.visible.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
            (None, true) => 0,
            (None, false) => self.visible.len() - 1,
        };
        if extend {
            if self.anchor.is_none() {
                self.anchor = self
                    .selection
                    .clone()
                    .or_else(|| self.row(row).map(|e| e.path.clone()));
            }
            self.select_click(row, false, true);
        } else {
            self.select_click(row, false, false);
        }
        Some(row)
    }
}
