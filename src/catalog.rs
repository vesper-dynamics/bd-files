//! Only list the requested directory. Retain raw paths, never derive them from
//! lossy display strings. Links are listed as links, not walked recursively.
use std::{
    ffi::OsString,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
pub const MAX_ENTRIES: usize = 200_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    Link,
    Other,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::File => "File",
            Self::Link => "Link",
            Self::Other => "Special",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub dev: u64,
    pub ino: u64,
    pub mode: u32,
    pub len: u64,
    pub mtime: i64,
    pub mtime_nsec: i64,
}
impl Stamp {
    pub fn from_metadata(m: &fs::Metadata) -> Self {
        Self {
            dev: m.dev(),
            ino: m.ino(),
            mode: m.mode(),
            len: m.len(),
            mtime: m.mtime(),
            mtime_nsec: m.mtime_nsec(),
        }
    }
    pub fn at(path: &Path) -> io::Result<Self> {
        fs::symlink_metadata(path).map(|m| Self::from_metadata(&m))
    }
}
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: OsString,
    pub path: PathBuf,
    pub kind: Kind,
    pub size: u64,
    pub modified: i64,
    pub stamp: Stamp,
}
impl Entry {
    pub fn display(&self) -> String {
        display(&self.name.to_string_lossy())
    }
    pub fn hidden(&self) -> bool {
        self.name.as_encoded_bytes().first() == Some(&b'.')
    }
}
pub fn display(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                '�'
            } else {
                c
            }
        })
        .collect()
}
#[derive(Clone, Debug)]
pub struct Directory {
    pub path: PathBuf,
    pub entries: Vec<Entry>,
    pub skipped: usize,
}
impl Directory {
    pub fn scan(path: &Path) -> io::Result<Self> {
        let path = fs::canonicalize(path)?;
        let mut entries = Vec::new();
        let mut skipped = 0;
        for (index, item) in fs::read_dir(&path)?.enumerate() {
            if index >= MAX_ENTRIES {
                return Err(io::Error::other(
                    "Folder exceeds 200,000-entry safety limit",
                ));
            }
            let Ok(item) = item else {
                skipped += 1;
                continue;
            };
            let Ok(m) = fs::symlink_metadata(item.path()) else {
                skipped += 1;
                continue;
            };
            let ft = m.file_type();
            let kind = if ft.is_symlink() {
                Kind::Link
            } else if ft.is_dir() {
                Kind::Folder
            } else if ft.is_file() {
                Kind::File
            } else {
                Kind::Other
            };
            entries.push(Entry {
                name: item.file_name(),
                path: item.path(),
                kind,
                size: m.len(),
                modified: m.mtime(),
                stamp: Stamp::from_metadata(&m),
            });
        }
        // Sort once; query filtering does not touch the filesystem.
        entries.sort_by_cached_key(|e| {
            (
                e.kind != Kind::Folder,
                e.display().to_lowercase(),
                e.name.clone(),
            )
        });
        Ok(Self {
            path,
            entries,
            skipped,
        })
    }
}
pub fn bytes(n: u64) -> String {
    for (unit, k) in [
        ("TiB", 1u64 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ] {
        if n >= k {
            return format!("{:.1} {unit}", n as f64 / k as f64);
        }
    }
    format!("{n} B")
}
