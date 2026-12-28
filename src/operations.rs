//! Reviewable mutations, no overwrite, no permanent delete. A plan is bound
//! to source metadata and destination directory identity; the UI applies it once.
use crate::catalog::{Entry, Kind, Stamp};
use rustix::fs::{CWD, Mode, OFlags, RenameFlags};
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    CreateFolder,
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
    pub fn for_entry(
        effect: Effect,
        entry: &Entry,
        parent: &Path,
        name: &OsStr,
    ) -> io::Result<Self> {
        if effect == Effect::CreateFolder {
            return Err(bad("Invalid source operation"));
        }
        if effect == Effect::Copy && entry.kind != Kind::File {
            return Err(bad(
                "Copy supports regular files only; folder copies are not enabled yet",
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
                use std::os::unix::fs::PermissionsExt;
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
