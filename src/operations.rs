//! Reviewable mutations, no overwrite, no permanent delete. A plan is bound
//! to source metadata and destination directory identity; the UI applies it once.
use crate::{
    archive::{ConflictMode, Progress, unique_sibling},
    catalog::{Entry, Kind, Stamp},
};
use rustix::fs::{CWD, Mode, OFlags, RenameFlags};
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs::{self, OpenOptions},
    io,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const MAX_RECURSIVE_ITEMS: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    CreateFolder,
    CreateFile,
    Rename,
    Move,
    Copy,
}
#[derive(Clone, Debug)]
pub struct Plan {
    effect: Effect,
    source: Option<PathBuf>,
    destination: PathBuf,
    source_stamp: Option<Stamp>,
    parent: PathBuf,
    parent_identity: (u64, u64),
}
fn bad(msg: &str) -> io::Error {
    io::Error::other(msg)
}
fn absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Destination exists; nothing overwritten",
        )),
    }
}
pub fn valid_name(name: &OsStr) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 255
        && b != b"."
        && b != b".."
        && !b.contains(&b'/')
        && !b.contains(&0)
}
impl Plan {
    /// The immutable effect that was prepared for review.
    pub fn effect(&self) -> Effect {
        self.effect
    }
    /// Display the exact source bound to the review.
    pub fn source(&self) -> Option<&Path> {
        self.source.as_deref()
    }
    /// Display the exact destination bound to the review.
    pub fn destination(&self) -> &Path {
        &self.destination
    }
    pub fn create(parent: &Path, name: &OsStr) -> io::Result<Self> {
        Self::prepare(Effect::CreateFolder, None, parent, name)
    }
    pub fn create_file(parent: &Path, name: &OsStr) -> io::Result<Self> {
        Self::prepare(Effect::CreateFile, None, parent, name)
    }
    pub fn for_entry(
        effect: Effect,
        entry: &Entry,
        parent: &Path,
        name: &OsStr,
    ) -> io::Result<Self> {
        if matches!(effect, Effect::CreateFolder | Effect::CreateFile) {
            return Err(bad("Invalid source operation"));
        }
        if effect == Effect::Copy && entry.kind != Kind::File {
            return Err(bad(
                "Use recursive batch copy for folders; single-item Copy handles regular files",
            ));
        }
        if entry.kind == Kind::Other {
            return Err(bad("Special file operations are disabled"));
        }
        Self::prepare(effect, Some(entry), parent, name)
    }
    fn prepare(
        effect: Effect,
        entry: Option<&Entry>,
        parent: &Path,
        name: &OsStr,
    ) -> io::Result<Self> {
        if !valid_name(name) {
            return Err(bad("Enter one valid file or folder name, not a path"));
        }
        let parent = fs::canonicalize(parent)?;
        if !parent.is_dir() {
            return Err(bad("Destination parent is not a folder"));
        }
        let parent_stamp = Stamp::at(&parent)?;
        let destination = parent.join(name);
        absent(&destination)?;
        if let Some(entry) = entry {
            if Stamp::at(&entry.path)? != entry.stamp {
                return Err(bad("Source changed; refresh and review again"));
            }
            if entry.kind == Kind::Folder && parent.starts_with(&entry.path) {
                return Err(bad("Cannot move a folder into itself"));
            }
        }
        Ok(Self {
            effect,
            source: entry.map(|e| e.path.clone()),
            destination,
            source_stamp: entry.map(|e| e.stamp),
            parent,
            parent_identity: (parent_stamp.dev, parent_stamp.ino),
        })
    }
    pub fn execute(self) -> io::Result<PathBuf> {
        let parent = Stamp::at(&self.parent)?;
        if (parent.dev, parent.ino) != self.parent_identity {
            return Err(bad("Destination folder changed"));
        }
        absent(&self.destination)?;
        if let (Some(src), Some(stamp)) = (&self.source, self.source_stamp)
            && Stamp::at(src)? != stamp
        {
            return Err(bad("Source changed; operation cancelled"));
        }
        match self.effect {
            Effect::CreateFolder => fs::create_dir(&self.destination)?,
            Effect::CreateFile => {
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .custom_flags(OFlags::NOFOLLOW.bits() as i32)
                    .mode(0o644)
                    .open(&self.destination)?;
            }
            Effect::Rename | Effect::Move => {
                let source = self.source.as_ref().ok_or_else(|| bad("Missing source"))?;
                rustix::fs::renameat_with(
                    CWD,
                    source,
                    CWD,
                    &self.destination,
                    RenameFlags::NOREPLACE,
                )
                .map_err(io::Error::from)?;
            }
            Effect::Copy => {
                let source = self.source.as_ref().ok_or_else(|| bad("Missing source"))?;
                let fd = rustix::fs::open(
                    source,
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                    Mode::empty(),
                )?;
                let mut file: fs::File = fd.into();
                let before = Stamp::from_metadata(&file.metadata()?);
                if Some(before) != self.source_stamp || !file.metadata()?.is_file() {
                    return Err(bad("Source changed"));
                }
                let mut temp = tempfile::NamedTempFile::new_in(&self.parent)?;
                io::copy(&mut file, &mut temp)?;
                if Stamp::from_metadata(&file.metadata()?) != before {
                    return Err(bad("Source changed while copying"));
                }
                temp.as_file()
                    .set_permissions(fs::Permissions::from_mode(before.mode & 0o777))?;
                temp.as_file().sync_all()?;
                temp.persist_noclobber(&self.destination)
                    .map_err(|e| e.error)?;
            }
        }
        Ok(self.destination)
    }
}

/// Recursive multi-item copy or move effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchEffect {
    Copy,
    Move,
}

/// One validated source item bound to its stamp for a reviewed batch transfer.
#[derive(Clone, Debug)]
pub struct BatchItem {
    pub source: PathBuf,
    pub stamp: Stamp,
    pub kind: Kind,
    pub destination: PathBuf,
    pub collides: bool,
}

/// Reviewed multi-item recursive copy or move plan with explicit conflict policy.
#[derive(Clone, Debug)]
pub struct BatchPlan {
    pub effect: BatchEffect,
    pub destination_dir: PathBuf,
    pub destination_identity: (u64, u64),
    pub items: Vec<BatchItem>,
    pub conflict: ConflictMode,
    pub conflicts: usize,
}

/// Summary of a completed batch transfer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatchSummary {
    pub transferred_files: usize,
    pub transferred_dirs: usize,
    pub skipped: usize,
    pub bytes: u64,
}

impl BatchPlan {
    /// Prepare a reviewed batch copy/move plan for one or more selected entries.
    pub fn prepare(
        effect: BatchEffect,
        entries: &[Entry],
        destination_dir: &Path,
        conflict: ConflictMode,
    ) -> io::Result<Self> {
        if entries.is_empty() {
            return Err(bad("Select at least one item"));
        }
        let dest_dir = fs::canonicalize(destination_dir)?;
        if !dest_dir.is_dir() {
            return Err(bad("Destination is not a folder"));
        }
        let dest_stamp = Stamp::at(&dest_dir)?;
        let mut items = Vec::with_capacity(entries.len());
        let mut conflicts = 0usize;

        for entry in entries {
            if entry.kind == Kind::Other {
                return Err(bad("Special file operations are disabled"));
            }
            if Stamp::at(&entry.path)? != entry.stamp {
                return Err(bad("Source changed; refresh and review again"));
            }
            if entry.kind == Kind::Folder && dest_dir.starts_with(&entry.path) {
                return Err(bad("Cannot copy or move a folder into itself"));
            }
            let target = dest_dir.join(&entry.name);
            let collides = fs::symlink_metadata(&target).is_ok();
            if collides {
                conflicts += 1;
                if conflict == ConflictMode::Fail {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!(
                            "Destination \"{}\" already exists; nothing overwritten",
                            entry.display()
                        ),
                    ));
                }
            }
            items.push(BatchItem {
                source: entry.path.clone(),
                stamp: entry.stamp,
                kind: entry.kind,
                destination: target,
                collides,
            });
        }
        Ok(Self {
            effect,
            destination_dir: dest_dir,
            destination_identity: (dest_stamp.dev, dest_stamp.ino),
            items,
            conflict,
            conflicts,
        })
    }

    /// Execute the reviewed batch plan off the UI thread with progress and cancellation.
    pub fn execute(
        self,
        cancel: &Arc<AtomicBool>,
        mut on_progress: impl FnMut(Progress),
    ) -> io::Result<BatchSummary> {
        let dest_stamp = Stamp::at(&self.destination_dir)?;
        if (dest_stamp.dev, dest_stamp.ino) != self.destination_identity {
            return Err(bad("Destination folder changed"));
        }
        let mut summary = BatchSummary::default();
        let total_entries = self.items.len();

        for (idx, item) in self.items.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Operation cancelled",
                ));
            }
            if Stamp::at(&item.source)? != item.stamp {
                return Err(bad("Source changed; remaining items cancelled"));
            }
            let target = if fs::symlink_metadata(&item.destination).is_ok() {
                match self.conflict {
                    ConflictMode::Fail => {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            "Destination exists; nothing overwritten",
                        ));
                    }
                    ConflictMode::Skip => {
                        summary.skipped += 1;
                        continue;
                    }
                    ConflictMode::KeepBoth => unique_sibling(&item.destination)?,
                }
            } else {
                item.destination
            };

            match self.effect {
                BatchEffect::Move => {
                    rustix::fs::renameat_with(
                        CWD,
                        &item.source,
                        CWD,
                        &target,
                        RenameFlags::NOREPLACE,
                    )
                    .map_err(|e| {
                        let io_err = io::Error::from(e);
                        if io_err.kind() == io::ErrorKind::CrossesDevices {
                            bad("Cross-filesystem move is disabled; use Copy then Move to Trash")
                        } else {
                            io_err
                        }
                    })?;
                    if item.kind == Kind::Folder {
                        summary.transferred_dirs += 1;
                    } else {
                        summary.transferred_files += 1;
                    }
                }
                BatchEffect::Copy => {
                    let mut count = 0usize;
                    copy_tree_recursive(
                        &item.source,
                        &target,
                        self.conflict,
                        cancel,
                        &mut count,
                        &mut summary,
                    )?;
                }
            }
            on_progress(Progress {
                done_entries: idx + 1,
                total_entries,
                done_bytes: summary.bytes,
                total_bytes: summary.bytes,
                current: target
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            });
        }
        Ok(summary)
    }
}

fn copy_tree_recursive(
    src: &Path,
    dst: &Path,
    conflict: ConflictMode,
    cancel: &Arc<AtomicBool>,
    seen: &mut usize,
    summary: &mut BatchSummary,
) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "Copy cancelled"));
    }
    *seen += 1;
    if *seen > MAX_RECURSIVE_ITEMS {
        return Err(bad("Recursive copy exceeds 100,000-item safety limit"));
    }
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() || (!meta.is_file() && !meta.is_dir()) {
        // Never follow symlinks or copy special device/FIFO nodes.
        summary.skipped += 1;
        return Ok(());
    }
    if meta.is_dir() {
        if fs::symlink_metadata(dst).is_err() {
            fs::create_dir(dst)?;
            summary.transferred_dirs += 1;
        } else if !fs::symlink_metadata(dst)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Cannot copy folder over existing file",
            ));
        }
        let mut children: Vec<_> = fs::read_dir(src)?
            .filter_map(|e| e.ok().map(|e| (e.file_name(), e.path())))
            .collect();
        children.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, child_src) in children {
            let child_dst = dst.join(&name);
            copy_tree_recursive(&child_src, &child_dst, conflict, cancel, seen, summary)?;
        }
    } else {
        let final_dst = if fs::symlink_metadata(dst).is_ok() {
            match conflict {
                ConflictMode::Fail => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "Destination file exists; nothing overwritten",
                    ));
                }
                ConflictMode::Skip => {
                    summary.skipped += 1;
                    return Ok(());
                }
                ConflictMode::KeepBoth => unique_sibling(dst)?,
            }
        } else {
            dst.to_path_buf()
        };
        let parent = final_dst
            .parent()
            .ok_or_else(|| bad("Destination has no parent folder"))?;
        let fd = rustix::fs::open(
            src,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let mut file: fs::File = fd.into();
        let before = Stamp::from_metadata(&file.metadata()?);
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        let copied = io::copy(&mut file, &mut temp)?;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(before.mode & 0o777))?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(&final_dst).map_err(|e| e.error)?;
        summary.transferred_files += 1;
        summary.bytes = summary.bytes.saturating_add(copied);
    }
    Ok(())
}

/// Pure bulk-rename transformation rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BulkRenameRule {
    /// Replace every occurrence of `find` with `replace` in each filename.
    Replace { find: String, replace: String },
    /// Prepend `prefix` to each filename.
    Prefix(String),
    /// Append `suffix` before the last file extension (or at the end for folders/extensionless files).
    Suffix(String),
    /// Rename items sequentially (`base-001.ext`, `base-002.ext`, …), preserving extensions.
    Numbered { base: String, start: usize },
}

/// Preview of one item in a bulk rename operation.
#[derive(Clone, Debug)]
pub struct BulkRenameItem {
    pub source: PathBuf,
    pub stamp: Stamp,
    pub old_name: String,
    pub new_name: String,
    pub destination: PathBuf,
    pub error: Option<String>,
}

/// Reviewed bulk-rename plan; can only be applied when all items are valid and conflict-free.
#[derive(Clone, Debug)]
pub struct BulkRenamePlan {
    pub parent: PathBuf,
    pub parent_identity: (u64, u64),
    pub items: Vec<BulkRenameItem>,
}

impl BulkRenamePlan {
    /// Build a live preview of renaming `entries` according to `rule`.
    pub fn preview(parent: &Path, entries: &[Entry], rule: &BulkRenameRule) -> io::Result<Self> {
        if entries.is_empty() {
            return Err(bad("Select at least two items to bulk rename"));
        }
        let parent = fs::canonicalize(parent)?;
        let parent_stamp = Stamp::at(&parent)?;
        let source_set: BTreeSet<&Path> = entries.iter().map(|e| e.path.as_path()).collect();
        let mut seen_targets: BTreeSet<String> = BTreeSet::new();
        let width = (entries.len() + 1).to_string().len().max(2);
        let mut items = Vec::with_capacity(entries.len());

        for (idx, entry) in entries.iter().enumerate() {
            let old_name = entry.name.to_string_lossy().into_owned();
            let new_name =
                apply_rename_rule(&old_name, entry.kind == Kind::Folder, idx, width, rule);
            let destination = parent.join(&new_name);
            let mut error = None;
            if !valid_name(OsStr::new(&new_name)) {
                error = Some("Invalid filename".into());
            } else if !seen_targets.insert(new_name.clone()) {
                error = Some("Duplicate target name in batch".into());
            } else if destination != entry.path
                && !source_set.contains(destination.as_path())
                && fs::symlink_metadata(&destination).is_ok()
            {
                error = Some("Target already exists".into());
            }
            items.push(BulkRenameItem {
                source: entry.path.clone(),
                stamp: entry.stamp,
                old_name,
                new_name,
                destination,
                error,
            });
        }
        Ok(Self {
            parent,
            parent_identity: (parent_stamp.dev, parent_stamp.ino),
            items,
        })
    }

    /// Whether every item is valid, conflict-free, and at least one name actually changes.
    pub fn ready(&self) -> bool {
        self.items.iter().all(|i| i.error.is_none())
            && self.items.iter().any(|i| i.old_name != i.new_name)
    }

    /// Execute the reviewed bulk rename via `renameat2(NOREPLACE)`.
    pub fn execute(self) -> io::Result<usize> {
        if !self.ready() {
            return Err(bad("Resolve bulk rename conflicts before applying"));
        }
        let parent_stamp = Stamp::at(&self.parent)?;
        if (parent_stamp.dev, parent_stamp.ino) != self.parent_identity {
            return Err(bad("Parent folder changed"));
        }
        let mut renamed = 0usize;
        for item in self.items {
            if item.source == item.destination {
                continue;
            }
            if Stamp::at(&item.source)? != item.stamp {
                return Err(bad("Source changed during bulk rename"));
            }
            rustix::fs::renameat_with(
                CWD,
                &item.source,
                CWD,
                &item.destination,
                RenameFlags::NOREPLACE,
            )
            .map_err(io::Error::from)?;
            renamed += 1;
        }
        Ok(renamed)
    }
}

fn apply_rename_rule(
    old: &str,
    is_dir: bool,
    idx: usize,
    width: usize,
    rule: &BulkRenameRule,
) -> String {
    match rule {
        BulkRenameRule::Replace { find, replace } => {
            if find.is_empty() {
                old.to_owned()
            } else {
                old.replace(find, replace)
            }
        }
        BulkRenameRule::Prefix(prefix) => format!("{prefix}{old}"),
        BulkRenameRule::Suffix(suffix) => {
            if is_dir {
                format!("{old}{suffix}")
            } else if let Some((stem, ext)) = old.rsplit_once('.')
                && !stem.is_empty()
            {
                format!("{stem}{suffix}.{ext}")
            } else {
                format!("{old}{suffix}")
            }
        }
        BulkRenameRule::Numbered { base, start } => {
            let num = start.saturating_add(idx);
            let ext = if is_dir {
                None
            } else {
                old.rsplit_once('.')
                    .filter(|(s, _)| !s.is_empty())
                    .map(|(_, e)| e)
            };
            match ext {
                Some(e) => format!("{base}-{num:0width$}.{e}"),
                None => format!("{base}-{num:0width$}"),
            }
        }
    }
}

/// Real inspected file or folder properties (never invented permissions or device state).
#[derive(Clone, Debug)]
pub struct Properties {
    pub name: String,
    pub path: PathBuf,
    pub kind: Kind,
    pub size: u64,
    pub child_files: usize,
    pub child_dirs: usize,
    pub truncated: bool,
    pub permissions: String,
    pub modified: i64,
    pub symlink_target: Option<String>,
    pub archive_format: Option<String>,
}

/// Inspect real filesystem properties for `path`; for directories, computes bounded
/// recursive counts/size off the UI thread with cancellation.
pub fn inspect_properties(path: &Path, cancel: &Arc<AtomicBool>) -> io::Result<Properties> {
    let meta = fs::symlink_metadata(path)?;
    let ft = meta.file_type();
    let kind = if ft.is_symlink() {
        Kind::Link
    } else if ft.is_dir() {
        Kind::Folder
    } else if ft.is_file() {
        Kind::File
    } else {
        Kind::Other
    };
    let stamp = Stamp::from_metadata(&meta);
    let name = path
        .file_name()
        .map(|n| crate::catalog::display(&n.to_string_lossy()))
        .unwrap_or_else(|| "/".into());
    let symlink_target = if ft.is_symlink() {
        fs::read_link(path)
            .ok()
            .map(|p| crate::catalog::display(&p.to_string_lossy()))
    } else {
        None
    };
    let archive_format = if kind == Kind::File && crate::archive::is_archive_path(path) {
        crate::archive::ArchiveFormat::from_path(path)
            .map(|f| f.label().to_owned())
            .or_else(|| Some("Readable archive".into()))
    } else {
        None
    };

    let mut size = stamp.len;
    let mut child_files = 0usize;
    let mut child_dirs = 0usize;
    let mut truncated = false;
    if kind == Kind::Folder {
        size = 0;
        let mut stack = vec![path.to_path_buf()];
        while let Some(dir) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                truncated = true;
                break;
            }
            let Ok(iter) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in iter.flatten() {
                if child_files + child_dirs >= MAX_RECURSIVE_ITEMS {
                    truncated = true;
                    break;
                }
                let Ok(m) = fs::symlink_metadata(entry.path()) else {
                    continue;
                };
                if m.file_type().is_dir() {
                    child_dirs += 1;
                    stack.push(entry.path());
                } else {
                    child_files += 1;
                    size = size.saturating_add(m.len());
                }
            }
        }
    }

    Ok(Properties {
        name,
        path: path.to_path_buf(),
        kind,
        size,
        child_files,
        child_dirs,
        truncated,
        permissions: format_mode(stamp.mode),
        modified: stamp.mtime,
        symlink_target,
        archive_format,
    })
}

fn format_mode(mode: u32) -> String {
    let bits = mode & 0o777;
    let mut s = String::with_capacity(16);
    for shift in [6, 3, 0] {
        let triad = (bits >> shift) & 7;
        s.push(if triad & 4 != 0 { 'r' } else { '-' });
        s.push(if triad & 2 != 0 { 'w' } else { '-' });
        s.push(if triad & 1 != 0 { 'x' } else { '-' });
    }
    format!("{s} ({bits:04o})")
}
