//! Safe, bounded user folder bookmarks for the Places sidebar.
//! Reads never create files; writes use atomic replacement inside XDG_CONFIG_HOME.
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const MAX_BOOKMARKS: usize = 32;
const MAX_BYTES: usize = 16 * 1024;

/// A single bookmarked folder displayed in Places.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub label: String,
    pub path: PathBuf,
}

/// Cooperative same-user bookmark store.
#[derive(Clone, Debug)]
pub struct Store {
    path: PathBuf,
}

impl Store {
    /// Locate the user's bookmark file under `XDG_CONFIG_HOME/baby-dragon/files-bookmarks.txt`.
    pub fn user() -> Option<Self> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join(".config"))
            })?;
        Some(Self {
            path: base.join("baby-dragon/files-bookmarks.txt"),
        })
    }

    /// Construct a store at an explicit path (for isolated tests).
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    /// Load existing bookmarks without creating any files or directories.
    pub fn load(&self) -> Vec<Bookmark> {
        let Ok(meta) = fs::symlink_metadata(&self.path) else {
            return Vec::new();
        };
        if !meta.is_file() || meta.len() > MAX_BYTES as u64 {
            return Vec::new();
        }
        let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&self.path)
        else {
            return Vec::new();
        };
        let mut raw = String::new();
        if file
            .take((MAX_BYTES + 1) as u64)
            .read_to_string(&mut raw)
            .is_err()
            || raw.len() > MAX_BYTES
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        for line in raw.lines() {
            if out.len() >= MAX_BOOKMARKS {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let path = PathBuf::from(trimmed);
            if !path.is_absolute() || out.iter().any(|b: &Bookmark| b.path == path) {
                continue;
            }
            let label = bookmark_label(&path);
            out.push(Bookmark { label, path });
        }
        out
    }

    /// Persist bookmarks atomically via a sibling temporary file.
    pub fn save(&self, bookmarks: &[Bookmark]) -> io::Result<()> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("Invalid bookmark path"))?;
        fs::create_dir_all(parent)?;
        if !fs::symlink_metadata(parent)?.is_dir() {
            return Err(io::Error::other("Bookmark directory is not a folder"));
        }
        let mut body = String::new();
        for item in bookmarks.iter().take(MAX_BOOKMARKS) {
            if let Some(s) = item.path.to_str()
                && item.path.is_absolute()
                && !s.contains(['\n', '\r', '\0'])
            {
                body.push_str(s);
                body.push('\n');
            }
        }
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(body.as_bytes())?;
        temp.as_file().sync_all()?;
        temp.persist(&self.path).map_err(|e| e.error)?;
        Ok(())
    }

    /// Add `path` to bookmarks if not already present and save atomically.
    pub fn add(&self, path: &Path) -> io::Result<Vec<Bookmark>> {
        let canon = fs::canonicalize(path)?;
        if !canon.is_dir() {
            return Err(io::Error::other("Only folders can be bookmarked"));
        }
        let mut list = self.load();
        if list.iter().any(|b| b.path == canon) {
            return Ok(list);
        }
        if list.len() >= MAX_BOOKMARKS {
            return Err(io::Error::other("Bookmark limit (32) reached"));
        }
        list.push(Bookmark {
            label: bookmark_label(&canon),
            path: canon,
        });
        self.save(&list)?;
        Ok(list)
    }

    /// Remove `path` from bookmarks and save atomically.
    pub fn remove(&self, path: &Path) -> io::Result<Vec<Bookmark>> {
        let mut list = self.load();
        list.retain(|b| b.path != path);
        self.save(&list)?;
        Ok(list)
    }
}

fn bookmark_label(path: &Path) -> String {
    path.file_name()
        .map(|n| crate::catalog::display(&n.to_string_lossy()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/".into())
}
