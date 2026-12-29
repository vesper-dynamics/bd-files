//! Freedesktop home Trash listing and no-overwrite restoration.
use crate::{catalog::Stamp, operations::valid_name};
use rustix::fs::{Mode, OFlags, RenameFlags};
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read},
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::{Path, PathBuf},
};
fn bad(s: &str) -> io::Error {
    io::Error::other(s)
}
fn private(path: &Path) -> io::Result<fs::File> {
    let fd = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let file = fs::File::from(fd);
    let m = file.metadata()?;
    if m.uid() != rustix::process::geteuid().as_raw() || m.mode() & 0o077 != 0 {
        return Err(bad("Trash directory is not private"));
    }
    Ok(file)
}
fn identity(f: &fs::File) -> io::Result<(u64, u64)> {
    let m = f.metadata()?;
    Ok((m.dev(), m.ino()))
}
fn decode(value: &str) -> io::Result<PathBuf> {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let part = bytes
                .get(i + 1..i + 3)
                .and_then(|p| std::str::from_utf8(p).ok())
                .ok_or_else(|| bad("Invalid trash path encoding"))?;
            out.push(u8::from_str_radix(part, 16).map_err(|_| bad("Invalid trash path encoding"))?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    if out.contains(&0) || out.split(|b| *b == b'/').any(|s| s == b"." || s == b"..") {
        return Err(bad("Unsafe original path"));
    }
    let p = PathBuf::from(OsString::from_vec(out));
    if !p.is_absolute() || !p.file_name().is_some_and(valid_name) {
        return Err(bad("Expected absolute original path"));
    }
    Ok(p)
}
#[derive(Clone, Debug)]
pub struct Item {
    pub stored: PathBuf,
    pub original: PathBuf,
    pub deleted: String,
    stamp: Stamp,
    meta: Stamp,
    data: PathBuf,
    dirs: [(u64, u64); 3],
}
fn read_item(data: &Path, name: &OsStr) -> io::Result<Item> {
    if !valid_name(name) {
        return Err(bad("Invalid trash name"));
    }
    let root = data.join("Trash");
    let dirs = [
        private(&root)?,
        private(&root.join("files"))?,
        private(&root.join("info"))?,
    ];
    let mut metadata_name = name.to_owned();
    metadata_name.push(".trashinfo");
    let fd = rustix::fs::openat(
        &dirs[2],
        &metadata_name,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let meta = fs::File::from(fd);
    let mm = meta.metadata()?;
    if !mm.is_file() || mm.uid() != rustix::process::geteuid().as_raw() || mm.len() > 65536 {
        return Err(bad("Invalid trash metadata"));
    }
    let mut text = String::new();
    (&meta).take(65537).read_to_string(&mut text)?;
    if text.len() > 65536 || Stamp::from_metadata(&meta.metadata()?) != Stamp::from_metadata(&mm) {
        return Err(bad("Trash metadata changed"));
    }
    let mut lines = text.lines();
    if lines.next() != Some("[Trash Info]") {
        return Err(bad("Invalid trash metadata"));
    }
    let mut original = None;
    let mut deleted = String::new();
    for line in lines {
        if let Some(p) = line.strip_prefix("Path=") {
            if original.is_some() {
                return Err(bad("Duplicate trash path"));
            }
            original = Some(decode(p)?);
        } else if let Some(d) = line.strip_prefix("DeletionDate=") {
            deleted = crate::catalog::display(d);
        }
    }
    let original = original.ok_or_else(|| bad("Missing trash path"))?;
    if original.starts_with(&root) || root.starts_with(&original) {
        return Err(bad("Cannot restore into Trash or its ancestors"));
    }
    let stored = root.join("files").join(name);
    let stamp = Stamp::at(&stored)?;
    Ok(Item {
        stored,
        original,
        deleted,
        stamp,
        meta: Stamp::from_metadata(&mm),
        data: data.to_owned(),
        dirs: [
            identity(&dirs[0])?,
            identity(&dirs[1])?,
            identity(&dirs[2])?,
        ],
    })
}
pub fn list(data: &Path) -> io::Result<Vec<Item>> {
    if !data.is_absolute() {
        return Err(bad("Expected absolute XDG data directory"));
    }
    let root = data.join("Trash");
    match private(&root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
        Ok(_) => {}
    }
    private(&root.join("files"))?;
    private(&root.join("info"))?;
    let mut items = Vec::new();
    for (i, row) in fs::read_dir(root.join("files"))?.enumerate() {
        if i >= crate::catalog::MAX_ENTRIES {
            return Err(bad("Trash listing too large"));
        }
        if let Ok(row) = row
            && let Ok(item) = read_item(data, &row.file_name())
        {
            items.push(item);
        }
    }
    items.sort_by(|a, b| b.deleted.cmp(&a.deleted).then(a.original.cmp(&b.original)));
    Ok(items)
}
#[derive(Clone, Debug)]
pub struct RestorePlan {
    item: Item,
    parent: PathBuf,
    parent_id: (u64, u64),
}
impl RestorePlan {
    pub fn prepare(item: &Item) -> io::Result<Self> {
        let fresh = read_item(
            &item.data,
            item.stored
                .file_name()
                .ok_or_else(|| bad("Invalid stored name"))?,
        )?;
        if fresh.stamp != item.stamp
            || fresh.meta != item.meta
            || fresh.dirs != item.dirs
            || fresh.original != item.original
        {
            return Err(bad("Trash item changed; refresh"));
        }
        let parent = item
            .original
            .parent()
            .ok_or_else(|| bad("Missing destination parent"))?
            .to_owned();
        if fs::canonicalize(&parent)? != parent {
            return Err(bad("Destination parent changed or contains symlinks"));
        }
        let f = fs::File::open(&parent)?;
        if !f.metadata()?.is_dir() {
            return Err(bad("Destination parent is not a folder"));
        }
        if fs::symlink_metadata(&item.original).is_ok() {
            return Err(bad("Destination exists; nothing overwritten"));
        }
        Ok(Self {
            item: item.clone(),
            parent,
            parent_id: identity(&f)?,
        })
    }
    pub fn source(&self) -> &Path {
        &self.item.stored
    }
    pub fn destination(&self) -> &Path {
        &self.item.original
    }
    pub fn execute(self) -> io::Result<PathBuf> {
        let current = Self::prepare(&self.item)?;
        if current.parent_id != self.parent_id {
            return Err(bad("Destination parent changed"));
        }
        let root = self.item.data.join("Trash");
        let files = private(&root.join("files"))?;
        let info = private(&root.join("info"))?;
        let target = fs::File::from(rustix::fs::open(
            &self.parent,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        if identity(&files)? != self.item.dirs[1]
            || identity(&info)? != self.item.dirs[2]
            || identity(&target)? != self.parent_id
        {
            return Err(bad("Reviewed directories changed"));
        }
        let source = self
            .item
            .stored
            .file_name()
            .ok_or_else(|| bad("Invalid source"))?;
        let dest = self
            .item
            .original
            .file_name()
            .ok_or_else(|| bad("Invalid destination"))?;
        let mut meta_name = source.to_owned();
        meta_name.push(".trashinfo");
        let stamp_at = |dir: &fs::File, name: &OsStr| -> io::Result<Stamp> {
            let fd = rustix::fs::openat(
                dir,
                name,
                OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            Ok(Stamp::from_metadata(&fs::File::from(fd).metadata()?))
        };
        if stamp_at(&files, source)? != self.item.stamp
            || stamp_at(&info, &meta_name)? != self.item.meta
        {
            return Err(bad("Trash item changed before restore"));
        }
        rustix::fs::renameat_with(&files, source, &target, dest, RenameFlags::NOREPLACE)?;
        // Item is safely restored even if metadata cleanup fails. Never delete a replaced metadata file.
        if stamp_at(&info, &meta_name).ok() != Some(self.item.meta)
            || rustix::fs::unlinkat(&info, &meta_name, rustix::fs::AtFlags::empty()).is_err()
        {
            return Err(bad(
                "File restored, but Trash metadata could not be cleaned up",
            ));
        }
        Ok(self.item.original)
    }
}
