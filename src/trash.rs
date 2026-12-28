//! Freedesktop home trash, same filesystem only. No permanent-delete fallback.
use crate::catalog::{Entry, Kind, Stamp};
use rustix::fs::{CWD, RenameFlags};
use std::{
    fs,
    io::{self, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};
fn invalid(message: &str) -> io::Error {
    io::Error::other(message)
}
fn private_dir(path: &Path) -> io::Result<()> {
    if !path.exists() {
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        match builder.create(path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != rustix::process::geteuid().as_raw() || m.mode() & 0o077 != 0 {
        return Err(invalid("Trash directory is not an owned private directory"));
    }
    Ok(())
}
fn encoded_path(path: &Path) -> String {
    let mut s = String::new();
    for b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(b) {
            s.push(char::from(*b))
        } else {
            use std::fmt::Write;
            let _ = write!(s, "%{b:02X}");
        }
    }
    s
}
#[derive(Clone, Debug)]
pub struct TrashPlan {
    source: PathBuf,
    stamp: Stamp,
    data: PathBuf,
    name: std::ffi::OsString,
}
impl TrashPlan {
    /// Display the exact source bound to the review.
    pub fn source(&self) -> &Path {
        &self.source
    }
    pub fn prepare(entry: &Entry, data: &Path) -> io::Result<Self> {
        if !data.is_absolute() {
            return Err(invalid("Trash data directory must be absolute"));
        }
        if entry.kind == Kind::Other {
            return Err(invalid("Special files cannot be trashed"));
        }
        if Stamp::at(&entry.path)? != entry.stamp {
            return Err(invalid("Source changed; review again"));
        }
        if entry.kind == Kind::Folder && data.starts_with(&entry.path) {
            return Err(invalid(
                "Cannot trash a folder containing the Trash directory",
            ));
        }
        if entry.path.starts_with(data.join("Trash")) {
            return Err(invalid("Already inside trash"));
        }
        Ok(Self {
            source: entry.path.clone(),
            stamp: entry.stamp,
            data: data.into(),
            name: entry.name.clone(),
        })
    }
    pub fn execute(self) -> io::Result<PathBuf> {
        if Stamp::at(&self.source)? != self.stamp {
            return Err(invalid("Source changed; cancelled"));
        }
        fs::create_dir_all(&self.data)?;
        let trash = self.data.join("Trash");
        private_dir(&trash)?;
        let files = trash.join("files");
        let info = trash.join("info");
        private_dir(&files)?;
        private_dir(&info)?;
        if fs::metadata(&files)?.dev() != self.stamp.dev {
            return Err(invalid(
                "Cross-filesystem trash is not enabled; no file removed",
            ));
        }
        // Do not mutate source before a unique info file was created successfully.
        for n in 0..10_000 {
            // Leave space for the recovery file suffix, including collision
            // digits. Preserve raw Unix bytes; original Path remains in the
            // .trashinfo file even when the stored basename needs shortening.
            let suffix = if n == 0 {
                String::new()
            } else {
                format!(".{n}")
            };
            let capacity = 255 - ".trashinfo".len() - suffix.len();
            let bytes = self.name.as_bytes();
            let mut name =
                std::ffi::OsString::from_vec(bytes[..bytes.len().min(capacity)].to_vec());
            name.push(suffix);
            let destination = files.join(&name);
            match fs::symlink_metadata(&destination) {
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            let mut info_name = name;
            info_name.push(".trashinfo");
            let meta = info.join(info_name);
            let mut f = match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&meta)
            {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            let result = (|| -> io::Result<()> {
                writeln!(
                    f,
                    "[Trash Info]\nPath={}\nDeletionDate={}",
                    encoded_path(&self.source),
                    jiff::Zoned::now().strftime("%Y-%m-%dT%H:%M:%S")
                )?;
                f.sync_all()?;
                if Stamp::at(&self.source)? != self.stamp {
                    return Err(invalid("Source changed"));
                }
                rustix::fs::renameat_with(
                    CWD,
                    &self.source,
                    CWD,
                    &destination,
                    RenameFlags::NOREPLACE,
                )?;
                Ok(())
            })();
            if let Err(e) = result {
                drop(f);
                let _ = fs::remove_file(&meta);
                return Err(e);
            }
            return Ok(destination);
        }
        Err(invalid("Cannot allocate a unique trash name"))
    }
}
pub fn user_data() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local/share"))
        })
}
