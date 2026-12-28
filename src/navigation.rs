//! Tabs maintain independent directory, selection, query and history state.
//! An async completion must match the tab and generation that requested it.
use crate::catalog::{Directory, Entry};
use std::path::PathBuf;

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
#[derive(Debug)]
pub struct Tab {
    pub id: u64,
    pub path: PathBuf,
    pub directory: Option<Directory>,
    pub history: Vec<PathBuf>,
    pub cursor: usize,
    pub filter: String,
    pub hidden: bool,
    pub sort: Sort,
    pub visible: Vec<usize>,
    pub selection: Option<PathBuf>,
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
            history: vec![path],
            cursor: 0,
            filter: String::new(),
            hidden: false,
            sort: Sort::Name,
            visible: vec![],
            selection: None,
            generation: 0,
            busy: false,
            error: None,
        }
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
                    self.selection = None;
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
        self.visible.clear();
        let query = match bd_search::Query::parse(&self.filter) {
            Ok(q) => q,
            Err(e) => {
                self.error = Some(e.into());
                self.selection = None;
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
                        directory.entries[*i].kind != crate::catalog::Kind::Folder,
                        std::cmp::Reverse(directory.entries[*i].size),
                        *i,
                    )
                }),
                Sort::Modified => hits.sort_by_key(|(i, _)| {
                    (
                        directory.entries[*i].kind != crate::catalog::Kind::Folder,
                        std::cmp::Reverse(directory.entries[*i].modified),
                        *i,
                    )
                }),
            }
        } else {
            hits.sort_by_key(|(i, cost)| (*cost, *i));
        }
        self.visible = hits.into_iter().map(|(i, _)| i).collect();
        if self.selection.as_ref().is_some_and(|p| {
            !self
                .visible
                .iter()
                .any(|i| directory.entries[*i].path == *p)
        }) {
            self.selection = None;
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
    pub fn select(&mut self, row: usize) {
        self.selection = self.row(row).map(|e| e.path.clone())
    }
    pub fn step(&mut self, next: bool) -> Option<usize> {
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
        self.select(row);
        Some(row)
    }
}
