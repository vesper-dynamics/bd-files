//! Safe archive inspection, virtual folder projection, extraction, creation,
//! atomic rewrite updates, and integrity verification backed by system `libarchive`.
//!
//! All filesystem opens use safe Rust descriptors (`O_NOFOLLOW | O_CLOEXEC`).
//! Inspection is strictly read-only. Extraction validates every entry path,
//! rejects traversal, absolute paths, links, and special files, bounds expanded
//! bytes and entry counts, and never silently overwrites existing files.
use crate::catalog::{Kind, Stamp};
use libarchive_ffi::{EntryKind, Reader, WriteFormat, Writer};
use rustix::fs::{Mode, OFlags};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::fd::AsRawFd,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// Hard safety cap on archive entries inspected, extracted, or written.
pub const MAX_ARCHIVE_ENTRIES: usize = 100_000;
/// Hard safety cap on total expanded bytes (8 GiB) to mitigate zip bombs.
pub const MAX_EXPANDED_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const CHUNK_SIZE: usize = 64 * 1024;

/// Writable archive formats supported via installed `libarchive`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarBzip2,
    TarZstd,
    SevenZip,
}

impl ArchiveFormat {
    /// All writable formats presented in the Create Archive dialog.
    pub const ALL: [Self; 7] = [
        Self::Zip,
        Self::TarGz,
        Self::TarZstd,
        Self::TarXz,
        Self::TarBzip2,
        Self::Tar,
        Self::SevenZip,
    ];

    /// Human-readable label for menus and dialogs.
    pub fn label(self) -> &'static str {
        match self {
            Self::Zip => "ZIP (.zip)",
            Self::Tar => "TAR (.tar)",
            Self::TarGz => "TAR + Gzip (.tar.gz)",
            Self::TarXz => "TAR + XZ (.tar.xz)",
            Self::TarBzip2 => "TAR + Bzip2 (.tar.bz2)",
            Self::TarZstd => "TAR + Zstd (.tar.zst)",
            Self::SevenZip => "7-Zip (.7z)",
        }
    }

    /// Canonical filename suffix for this format.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => ".zip",
            Self::Tar => ".tar",
            Self::TarGz => ".tar.gz",
            Self::TarXz => ".tar.xz",
            Self::TarBzip2 => ".tar.bz2",
            Self::TarZstd => ".tar.zst",
            Self::SevenZip => ".7z",
        }
    }

    /// Whether libarchive supports password encryption when creating this format.
    pub fn supports_encryption(self) -> bool {
        self == Self::Zip
    }

    fn to_ffi(self) -> WriteFormat {
        match self {
            Self::Zip => WriteFormat::Zip,
            Self::Tar => WriteFormat::Tar,
            Self::TarGz => WriteFormat::TarGz,
            Self::TarXz => WriteFormat::TarXz,
            Self::TarBzip2 => WriteFormat::TarBzip2,
            Self::TarZstd => WriteFormat::TarZstd,
            Self::SevenZip => WriteFormat::SevenZip,
        }
    }

    /// Infer a writable format from an existing archive's filename, if supported.
    pub fn from_path(path: &Path) -> Option<Self> {
        let lower = path.file_name()?.to_string_lossy().to_ascii_lowercase();
        if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
            Some(Self::TarGz)
        } else if lower.ends_with(".tar.xz") || lower.ends_with(".txz") {
            Some(Self::TarXz)
        } else if lower.ends_with(".tar.bz2") || lower.ends_with(".tbz2") {
            Some(Self::TarBzip2)
        } else if lower.ends_with(".tar.zst") || lower.ends_with(".tzst") {
            Some(Self::TarZstd)
        } else if lower.ends_with(".tar") {
            Some(Self::Tar)
        } else if lower.ends_with(".zip") {
            Some(Self::Zip)
        } else if lower.ends_with(".7z") {
            Some(Self::SevenZip)
        } else {
            None
        }
    }
}

/// Whether `path` has a recognized archive filename extension.
pub fn is_archive_path(path: &Path) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    let lower = name.to_string_lossy().to_ascii_lowercase();
    [
        ".zip", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tbz2", ".tar.zst",
        ".tzst", ".7z", ".rar", ".cpio", ".iso", ".jar", ".whl",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

/// Strip a known archive extension (including compound `.tar.gz`, `.tar.zst`, etc.)
/// to suggest a clean default extraction folder name.
pub fn archive_stem(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".into());
    let lower = name.to_ascii_lowercase();
    for ext in [
        ".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst", ".tgz", ".txz", ".tbz2", ".tzst", ".zip",
        ".tar", ".7z", ".rar", ".cpio", ".iso", ".jar", ".whl",
    ] {
        if lower.ends_with(ext) && name.len() > ext.len() {
            return name[..name.len() - ext.len()].to_owned();
        }
    }
    name
}

/// Installed system libarchive version string.
pub fn backend_version() -> String {
    libarchive_ffi::version()
}

/// Progress snapshot reported off the UI thread during long archive operations.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub done_entries: usize,
    pub total_entries: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub current: String,
}

/// Explicit collision handling policy for extraction and transfers (never silent overwrite).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConflictMode {
    /// Abort before writing if any destination path already exists.
    #[default]
    Fail,
    /// Skip entries whose destination path already exists.
    Skip,
    /// Choose a non-colliding sibling name (`name (2).ext`) when a destination exists.
    KeepBoth,
}

impl ConflictMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fail => "Stop on conflict",
            Self::Skip => "Skip existing",
            Self::KeepBoth => "Keep both",
        }
    }
}

/// One validated entry inside an archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveEntry {
    /// Normalized forward-slash relative path inside the archive (e.g. `docs/readme.txt`).
    pub virtual_path: String,
    /// File, Folder, Link, or Other.
    pub kind: Kind,
    /// Reported uncompressed size in bytes.
    pub size: u64,
    /// Reported modification timestamp (Unix seconds).
    pub modified: i64,
    /// Unix permission bits (masked to 0o777).
    pub mode: u32,
    /// Whether this entry is marked encrypted.
    pub encrypted: bool,
    /// Whether this entry can be safely extracted (false for symlinks, hardlinks, special files).
    pub extractable: bool,
}

/// Read-only listing of an inspected archive.
#[derive(Clone, Debug)]
pub struct ArchiveListing {
    pub archive_path: PathBuf,
    pub stamp: Stamp,
    pub format_name: String,
    pub encrypted: bool,
    pub entries: Vec<ArchiveEntry>,
    pub unsafe_skipped: usize,
    pub total_bytes: u64,
    pub writable_format: Option<ArchiveFormat>,
}

/// One row shown when browsing a virtual folder inside an archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VirtualItem {
    pub name: String,
    pub virtual_path: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: i64,
    pub encrypted: bool,
    pub extractable: bool,
}

impl ArchiveListing {
    /// Project the immediate children of virtual directory `inner` (empty string for root).
    /// Synthesizes implicit parent folders when an archive stores only leaf file paths.
    pub fn list_dir(&self, inner: &str) -> Vec<VirtualItem> {
        let prefix = inner.trim_matches('/');
        let mut by_name: BTreeMap<String, VirtualItem> = BTreeMap::new();
        for entry in &self.entries {
            let rest = if prefix.is_empty() {
                entry.virtual_path.as_str()
            } else if let Some(after) = entry.virtual_path.strip_prefix(prefix) {
                match after.strip_prefix('/') {
                    Some(tail) if !tail.is_empty() => tail,
                    _ => continue,
                }
            } else {
                continue;
            };
            if let Some((head, _)) = rest.split_once('/') {
                let folder_path = if prefix.is_empty() {
                    head.to_owned()
                } else {
                    format!("{prefix}/{head}")
                };
                by_name
                    .entry(head.to_owned())
                    .and_modify(|item| {
                        item.size = item.size.saturating_add(entry.size);
                        item.encrypted |= entry.encrypted;
                    })
                    .or_insert_with(|| VirtualItem {
                        name: head.to_owned(),
                        virtual_path: folder_path,
                        kind: Kind::Folder,
                        size: entry.size,
                        modified: entry.modified,
                        encrypted: entry.encrypted,
                        extractable: true,
                    });
            } else {
                let item = VirtualItem {
                    name: rest.to_owned(),
                    virtual_path: entry.virtual_path.clone(),
                    kind: entry.kind,
                    size: entry.size,
                    modified: entry.modified,
                    encrypted: entry.encrypted,
                    extractable: entry.extractable,
                };
                // Prefer an explicit directory or file entry over a synthesized placeholder.
                by_name.insert(rest.to_owned(), item);
            }
        }
        let mut items: Vec<VirtualItem> = by_name.into_values().collect();
        items.sort_by_cached_key(|e| {
            (
                e.kind != Kind::Folder,
                e.name.to_lowercase(),
                e.name.clone(),
            )
        });
        items
    }
}

/// Validate and normalize a raw archive entry pathname.
/// Rejects traversal (`..`), absolute paths, backslashes, NUL/control characters,
/// and Windows drive prefixes.
pub fn validate_entry_path(raw: &[u8]) -> Result<String, &'static str> {
    if raw.is_empty() || raw.len() > 4096 || raw.contains(&0) {
        return Err("Invalid or oversized archive path");
    }
    let text = std::str::from_utf8(raw).map_err(|_| "Archive path is not valid UTF-8")?;
    if text.starts_with('/') || text.starts_with('\\') || text.contains('\\') {
        return Err("Absolute or backslash archive paths are rejected");
    }
    if text.len() >= 2 && text.as_bytes()[1] == b':' {
        return Err("Drive-prefixed archive paths are rejected");
    }
    if text
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return Err("Control characters in archive path are rejected");
    }
    let mut parts = Vec::new();
    for part in text.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.len() > 255 {
            return Err("Path traversal or oversized filename in archive");
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return Err("Empty normalized archive path");
    }
    Ok(parts.join("/"))
}

fn open_readonly_regular(path: &Path) -> io::Result<(File, Stamp)> {
    let fd = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let file: File = fd.into();
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other("Archive path is not a regular file"));
    }
    Ok((file, Stamp::from_metadata(&meta)))
}

/// Inspect an archive read-only and return its validated virtual entry listing.
/// Never writes to disk or extracts entries.
pub fn inspect(path: &Path, passphrase: Option<&str>) -> io::Result<ArchiveListing> {
    let archive_path = fs::canonicalize(path)?;
    let (file, stamp) = open_readonly_regular(&archive_path)?;
    let mut reader = Reader::open_fd(file.as_raw_fd(), passphrase)?;
    let mut entries = Vec::new();
    let mut seen_lower = BTreeSet::new();
    let mut unsafe_skipped = 0usize;
    let mut total_bytes = 0u64;
    let mut encrypted = false;

    while let Some(raw) = reader.next_entry()? {
        if entries.len() >= MAX_ARCHIVE_ENTRIES {
            return Err(io::Error::other(
                "Archive exceeds 100,000-entry safety limit",
            ));
        }
        encrypted |= raw.encrypted;
        let Ok(virtual_path) = validate_entry_path(&raw.pathname) else {
            unsafe_skipped += 1;
            reader.skip_data()?;
            continue;
        };
        let lower = virtual_path.to_ascii_lowercase();
        if !seen_lower.insert(lower) {
            unsafe_skipped += 1;
            reader.skip_data()?;
            continue;
        }
        let (kind, extractable) = match raw.kind {
            EntryKind::File => (Kind::File, true),
            EntryKind::Directory => (Kind::Folder, true),
            EntryKind::Symlink | EntryKind::Hardlink => (Kind::Link, false),
            EntryKind::Special => (Kind::Other, false),
        };
        total_bytes = total_bytes.saturating_add(raw.size);
        entries.push(ArchiveEntry {
            virtual_path,
            kind,
            size: raw.size,
            modified: raw.mtime,
            mode: if raw.mode == 0 {
                if kind == Kind::Folder { 0o755 } else { 0o644 }
            } else {
                raw.mode
            },
            encrypted: raw.encrypted,
            extractable,
        });
        reader.skip_data()?;
    }

    encrypted |= reader.has_encrypted_entries();
    let format_name = reader.format_name();
    let writable_format = ArchiveFormat::from_path(&archive_path);
    Ok(ArchiveListing {
        archive_path,
        stamp,
        format_name,
        encrypted,
        entries,
        unsafe_skipped,
        total_bytes,
        writable_format,
    })
}

/// Verified result of an archive integrity test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntegrityReport {
    pub format_name: String,
    pub verified_entries: usize,
    pub verified_bytes: u64,
    pub unsafe_entries: usize,
}

/// Stream and verify every readable entry in the archive without writing to disk.
pub fn test_integrity(
    path: &Path,
    passphrase: Option<&str>,
    cancel: &Arc<AtomicBool>,
    mut on_progress: impl FnMut(Progress),
) -> io::Result<IntegrityReport> {
    let listing = inspect(path, passphrase)?;
    let (file, stamp) = open_readonly_regular(&listing.archive_path)?;
    if stamp != listing.stamp {
        return Err(io::Error::other("Archive changed during integrity test"));
    }
    let mut reader = Reader::open_fd(file.as_raw_fd(), passphrase)?;
    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut done_entries = 0usize;
    let mut done_bytes = 0u64;
    let mut unsafe_entries = 0usize;

    while let Some(raw) = reader.next_entry()? {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Integrity test cancelled",
            ));
        }
        let name = match validate_entry_path(&raw.pathname) {
            Ok(p) => p,
            Err(_) => {
                unsafe_entries += 1;
                reader.skip_data()?;
                continue;
            }
        };
        if raw.kind == EntryKind::File {
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "Integrity test cancelled",
                    ));
                }
                let n = reader.read_data(&mut buf)?;
                if n == 0 {
                    break;
                }
                done_bytes = done_bytes.saturating_add(n as u64);
                if done_bytes > MAX_EXPANDED_BYTES {
                    return Err(io::Error::other(
                        "Archive exceeds 8 GiB expanded safety limit",
                    ));
                }
            }
        } else {
            reader.skip_data()?;
        }
        done_entries += 1;
        on_progress(Progress {
            done_entries,
            total_entries: listing.entries.len(),
            done_bytes,
            total_bytes: listing.total_bytes,
            current: name,
        });
    }

    Ok(IntegrityReport {
        format_name: listing.format_name,
        verified_entries: done_entries,
        verified_bytes: done_bytes,
        unsafe_entries,
    })
}

/// Reviewed archive extraction plan bound to source archive stamp and destination identity.
#[derive(Clone, Debug)]
pub struct ExtractPlan {
    pub archive_path: PathBuf,
    pub archive_stamp: Stamp,
    pub destination: PathBuf,
    pub create_destination: bool,
    pub parent: PathBuf,
    pub parent_identity: (u64, u64),
    /// Empty means extract the entire archive; otherwise extract matching virtual paths/subtrees.
    pub selected: Vec<String>,
    pub conflict: ConflictMode,
    pub total_entries: usize,
    pub total_bytes: u64,
    pub encrypted: bool,
}

/// Summary returned after an extraction completes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtractSummary {
    pub extracted_files: usize,
    pub extracted_dirs: usize,
    pub skipped_existing: usize,
    pub skipped_unsafe: usize,
    pub written_bytes: u64,
    pub destination: PathBuf,
}

fn matches_selection(entry_path: &str, selected: &[String]) -> bool {
    if selected.is_empty() {
        return true;
    }
    selected.iter().any(|sel| {
        let sel = sel.trim_matches('/');
        entry_path == sel
            || entry_path
                .strip_prefix(sel)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// Pick a non-colliding sibling path (`name (2).ext`, `name (3).ext`, …) for `ConflictMode::KeepBoth`.
pub fn unique_sibling(path: &Path) -> io::Result<PathBuf> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Path has no parent"))?;
    let file_name = path
        .file_name()
        .ok_or_else(|| io::Error::other("Path has no filename"))?
        .to_string_lossy();
    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_owned(), format!(".{e}")),
        _ => (file_name.into_owned(), String::new()),
    };
    for n in 2..=9999 {
        let candidate = parent.join(format!("{stem} ({n}){ext}"));
        if fs::symlink_metadata(&candidate).is_err() {
            return Ok(candidate);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "Could not allocate unique destination filename",
    ))
}

impl ExtractPlan {
    /// Prepare an `Extract Here` plan targeting a fresh subfolder named after the archive stem.
    pub fn extract_here(
        listing: &ArchiveListing,
        selected: Vec<String>,
        conflict: ConflictMode,
    ) -> io::Result<Self> {
        let parent = listing
            .archive_path
            .parent()
            .ok_or_else(|| io::Error::other("Archive has no parent folder"))?;
        let stem = archive_stem(&listing.archive_path);
        let candidate = parent.join(&stem);
        let destination = if fs::symlink_metadata(&candidate).is_ok() {
            match conflict {
                ConflictMode::Fail => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("Folder \"{stem}\" already exists; nothing overwritten"),
                    ));
                }
                ConflictMode::KeepBoth => unique_sibling(&candidate)?,
                ConflictMode::Skip => candidate,
            }
        } else {
            candidate
        };
        Self::prepare(listing, destination, true, selected, conflict)
    }

    /// Prepare an `Extract To` plan targeting an explicitly chosen directory.
    pub fn extract_to(
        listing: &ArchiveListing,
        destination: PathBuf,
        selected: Vec<String>,
        conflict: ConflictMode,
    ) -> io::Result<Self> {
        let create = fs::symlink_metadata(&destination).is_err();
        Self::prepare(listing, destination, create, selected, conflict)
    }

    fn prepare(
        listing: &ArchiveListing,
        destination: PathBuf,
        create_destination: bool,
        selected: Vec<String>,
        conflict: ConflictMode,
    ) -> io::Result<Self> {
        if Stamp::at(&listing.archive_path)? != listing.stamp {
            return Err(io::Error::other(
                "Archive changed; refresh and review again",
            ));
        }
        let (parent, final_dest) = if create_destination {
            let p = destination
                .parent()
                .ok_or_else(|| io::Error::other("Destination has no parent folder"))?;
            let canon_p = fs::canonicalize(p)?;
            if !canon_p.is_dir() {
                return Err(io::Error::other("Destination parent is not a folder"));
            }
            let name = destination
                .file_name()
                .ok_or_else(|| io::Error::other("Invalid destination folder name"))?;
            if !crate::operations::valid_name(name) {
                return Err(io::Error::other("Invalid destination folder name"));
            }
            (canon_p.clone(), canon_p.join(name))
        } else {
            let canon = fs::canonicalize(&destination)?;
            if !canon.is_dir() {
                return Err(io::Error::other("Destination is not a folder"));
            }
            (canon.clone(), canon)
        };
        let parent_stamp = Stamp::at(&parent)?;

        let mut total_entries = 0usize;
        let mut total_bytes = 0u64;
        for entry in &listing.entries {
            if !matches_selection(&entry.virtual_path, &selected) || !entry.extractable {
                continue;
            }
            total_entries += 1;
            total_bytes = total_bytes.saturating_add(entry.size);
            if conflict == ConflictMode::Fail && !create_destination {
                let target = final_dest.join(&entry.virtual_path);
                if entry.kind == Kind::File && fs::symlink_metadata(&target).is_ok() {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!(
                            "Destination file \"{}\" already exists; nothing overwritten",
                            entry.virtual_path
                        ),
                    ));
                }
            }
        }
        if total_bytes > MAX_EXPANDED_BYTES {
            return Err(io::Error::other(
                "Archive exceeds 8 GiB expanded safety limit",
            ));
        }

        Ok(Self {
            archive_path: listing.archive_path.clone(),
            archive_stamp: listing.stamp,
            destination: final_dest,
            create_destination,
            parent,
            parent_identity: (parent_stamp.dev, parent_stamp.ino),
            selected,
            conflict,
            total_entries,
            total_bytes,
            encrypted: listing.encrypted,
        })
    }

    /// Execute the reviewed extraction plan off the UI thread with progress and cancellation.
    pub fn execute(
        self,
        passphrase: Option<&str>,
        cancel: &Arc<AtomicBool>,
        mut on_progress: impl FnMut(Progress),
    ) -> io::Result<ExtractSummary> {
        let parent_stamp = Stamp::at(&self.parent)?;
        if (parent_stamp.dev, parent_stamp.ino) != self.parent_identity {
            return Err(io::Error::other("Destination folder changed"));
        }
        let (file, stamp) = open_readonly_regular(&self.archive_path)?;
        if stamp != self.archive_stamp {
            return Err(io::Error::other("Archive changed; extraction cancelled"));
        }
        if self.create_destination && fs::symlink_metadata(&self.destination).is_err() {
            fs::create_dir(&self.destination)?;
        }
        let dest_root = fs::canonicalize(&self.destination)?;
        let mut reader = Reader::open_fd(file.as_raw_fd(), passphrase)?;
        let mut buf = vec![0u8; CHUNK_SIZE];
        let mut summary = ExtractSummary {
            destination: dest_root.clone(),
            ..Default::default()
        };
        let mut seen_entries = 0usize;

        while let Some(raw) = reader.next_entry()? {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Extraction cancelled",
                ));
            }
            let Ok(vpath) = validate_entry_path(&raw.pathname) else {
                summary.skipped_unsafe += 1;
                reader.skip_data()?;
                continue;
            };
            if !matches_selection(&vpath, &self.selected) {
                reader.skip_data()?;
                continue;
            }
            if matches!(
                raw.kind,
                EntryKind::Symlink | EntryKind::Hardlink | EntryKind::Special
            ) {
                summary.skipped_unsafe += 1;
                reader.skip_data()?;
                continue;
            }
            seen_entries += 1;
            if seen_entries > MAX_ARCHIVE_ENTRIES {
                return Err(io::Error::other(
                    "Archive exceeds 100,000-entry safety limit",
                ));
            }

            let target = dest_root.join(&vpath);
            // Ensure every parent component inside dest_root exists as a real directory (no symlink).
            if let Some(parent_dir) = target.parent() {
                ensure_real_dirs(&dest_root, parent_dir)?;
            }

            match raw.kind {
                EntryKind::Directory => {
                    if fs::symlink_metadata(&target).is_err() {
                        fs::create_dir(&target)?;
                        summary.extracted_dirs += 1;
                    } else if !fs::symlink_metadata(&target)?.is_dir() {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            format!("Cannot create folder over existing file \"{vpath}\""),
                        ));
                    }
                    reader.skip_data()?;
                }
                EntryKind::File => {
                    let final_target = if fs::symlink_metadata(&target).is_ok() {
                        match self.conflict {
                            ConflictMode::Fail => {
                                return Err(io::Error::new(
                                    io::ErrorKind::AlreadyExists,
                                    format!("Destination exists: \"{vpath}\""),
                                ));
                            }
                            ConflictMode::Skip => {
                                summary.skipped_existing += 1;
                                reader.skip_data()?;
                                continue;
                            }
                            ConflictMode::KeepBoth => unique_sibling(&target)?,
                        }
                    } else {
                        target
                    };
                    let mut out = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
                        .mode(if raw.mode == 0 {
                            0o644
                        } else {
                            raw.mode & 0o777
                        })
                        .open(&final_target)?;
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            drop(out);
                            let _ = fs::remove_file(&final_target);
                            return Err(io::Error::new(
                                io::ErrorKind::Interrupted,
                                "Extraction cancelled",
                            ));
                        }
                        let n = reader.read_data(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        summary.written_bytes = summary.written_bytes.saturating_add(n as u64);
                        if summary.written_bytes > MAX_EXPANDED_BYTES {
                            drop(out);
                            let _ = fs::remove_file(&final_target);
                            return Err(io::Error::other(
                                "Archive exceeds 8 GiB expanded safety limit",
                            ));
                        }
                        out.write_all(&buf[..n])?;
                    }
                    summary.extracted_files += 1;
                }
                _ => unreachable!(),
            }
            on_progress(Progress {
                done_entries: seen_entries,
                total_entries: self.total_entries.max(seen_entries),
                done_bytes: summary.written_bytes,
                total_bytes: self.total_bytes.max(summary.written_bytes),
                current: vpath,
            });
        }
        Ok(summary)
    }
}

/// Create missing directories under `root` up to `target`, refusing any symlink component.
fn ensure_real_dirs(root: &Path, target: &Path) -> io::Result<()> {
    let rel = target
        .strip_prefix(root)
        .map_err(|_| io::Error::other("Path escapes extraction destination"))?;
    let mut current = root.to_path_buf();
    for comp in rel.components() {
        current.push(comp);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_dir() => {}
            Ok(_) => {
                return Err(io::Error::other(
                    "Refused to traverse symlink or non-directory inside destination",
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&current)?;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Reviewed archive creation plan bound to destination directory and source paths.
#[derive(Clone, Debug)]
pub struct CreatePlan {
    pub sources: Vec<PathBuf>,
    pub destination: PathBuf,
    pub parent: PathBuf,
    pub parent_identity: (u64, u64),
    pub format: ArchiveFormat,
}

impl CreatePlan {
    /// Prepare a reviewed archive creation plan; destination must not already exist.
    pub fn prepare(
        sources: Vec<PathBuf>,
        parent: &Path,
        name: &OsStr,
        format: ArchiveFormat,
    ) -> io::Result<Self> {
        if sources.is_empty() {
            return Err(io::Error::other("Select at least one file or folder"));
        }
        if !crate::operations::valid_name(name) {
            return Err(io::Error::other(
                "Enter one valid archive filename, not a path",
            ));
        }
        let parent = fs::canonicalize(parent)?;
        if !parent.is_dir() {
            return Err(io::Error::other("Destination is not a folder"));
        }
        let parent_stamp = Stamp::at(&parent)?;
        let destination = parent.join(name);
        if fs::symlink_metadata(&destination).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Destination archive already exists; nothing overwritten",
            ));
        }
        Ok(Self {
            sources,
            destination,
            parent,
            parent_identity: (parent_stamp.dev, parent_stamp.ino),
            format,
        })
    }

    /// Execute archive creation into an exclusive sibling temp file and publish atomically.
    pub fn execute(
        self,
        passphrase: Option<&str>,
        cancel: &Arc<AtomicBool>,
        mut on_progress: impl FnMut(Progress),
    ) -> io::Result<PathBuf> {
        let parent_stamp = Stamp::at(&self.parent)?;
        if (parent_stamp.dev, parent_stamp.ino) != self.parent_identity {
            return Err(io::Error::other("Destination folder changed"));
        }
        if fs::symlink_metadata(&self.destination).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Destination archive already exists; nothing overwritten",
            ));
        }
        let mut items = Vec::new();
        let mut total_bytes = 0u64;
        for src in &self.sources {
            collect_source_items(src, "", &mut items, &mut total_bytes, cancel)?;
        }
        let total_entries = items.len();

        let temp = tempfile::NamedTempFile::new_in(&self.parent)?;
        let mut writer =
            Writer::open_fd(temp.as_file().as_raw_fd(), self.format.to_ffi(), passphrase)?;
        let mut buf = vec![0u8; CHUNK_SIZE];
        let mut done_bytes = 0u64;

        for (idx, item) in items.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Archive creation cancelled",
                ));
            }
            if item.is_dir {
                writer.write_directory(&item.archive_path, item.mode, item.mtime)?;
            } else {
                let (mut file, _) = open_readonly_regular(&item.disk_path)?;
                let len = file.metadata()?.len();
                writer.write_file_header(&item.archive_path, len, item.mode, item.mtime)?;
                let mut remaining = len;
                while remaining > 0 {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(io::Error::new(
                            io::ErrorKind::Interrupted,
                            "Archive creation cancelled",
                        ));
                    }
                    let want = (remaining as usize).min(buf.len());
                    let n = file.read(&mut buf[..want])?;
                    if n == 0 {
                        break;
                    }
                    writer.write_data(&buf[..n])?;
                    remaining -= n as u64;
                    done_bytes = done_bytes.saturating_add(n as u64);
                }
            }
            on_progress(Progress {
                done_entries: idx + 1,
                total_entries,
                done_bytes,
                total_bytes,
                current: item.archive_path,
            });
        }
        writer.finish()?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(&self.destination)
            .map_err(|e| e.error)?;
        Ok(self.destination)
    }
}

struct SourceItem {
    disk_path: PathBuf,
    archive_path: String,
    is_dir: bool,
    mode: u32,
    mtime: i64,
}

fn collect_source_items(
    path: &Path,
    prefix: &str,
    out: &mut Vec<SourceItem>,
    total_bytes: &mut u64,
    cancel: &Arc<AtomicBool>,
) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Archive creation cancelled",
        ));
    }
    if out.len() >= MAX_ARCHIVE_ENTRIES {
        return Err(io::Error::other(
            "Source selection exceeds 100,000-entry safety limit",
        ));
    }
    let meta = fs::symlink_metadata(path)?;
    // Skip symlinks and special files rather than dereferencing unexpected targets.
    if meta.file_type().is_symlink() || (!meta.is_file() && !meta.is_dir()) {
        return Ok(());
    }
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("Source path has no filename"))?
        .to_string_lossy();
    let archive_path = if prefix.is_empty() {
        name.into_owned()
    } else {
        format!("{prefix}/{name}")
    };
    let stamp = Stamp::from_metadata(&meta);
    if meta.is_dir() {
        out.push(SourceItem {
            disk_path: path.to_path_buf(),
            archive_path: archive_path.clone(),
            is_dir: true,
            mode: stamp.mode & 0o777,
            mtime: stamp.mtime,
        });
        let mut children: Vec<PathBuf> = fs::read_dir(path)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        children.sort();
        for child in children {
            collect_source_items(&child, &archive_path, out, total_bytes, cancel)?;
        }
    } else {
        *total_bytes = total_bytes.saturating_add(stamp.len);
        if *total_bytes > MAX_EXPANDED_BYTES {
            return Err(io::Error::other(
                "Source selection exceeds 8 GiB archive safety limit",
            ));
        }
        out.push(SourceItem {
            disk_path: path.to_path_buf(),
            archive_path,
            is_dir: false,
            mode: stamp.mode & 0o777,
            mtime: stamp.mtime,
        });
    }
    Ok(())
}

/// Reviewed atomic rewrite plan to add or remove entries in an existing writable archive.
/// Writes to a sibling temp file and replaces the original only on full completion.
#[derive(Clone, Debug)]
pub struct UpdatePlan {
    pub archive_path: PathBuf,
    pub archive_stamp: Stamp,
    pub format: ArchiveFormat,
    pub remove_paths: Vec<String>,
    pub add_sources: Vec<PathBuf>,
    pub target_inner: String,
}

impl UpdatePlan {
    /// Prepare a reviewed atomic archive update (add and/or remove entries).
    pub fn prepare(
        listing: &ArchiveListing,
        remove_paths: Vec<String>,
        add_sources: Vec<PathBuf>,
        target_inner: String,
    ) -> io::Result<Self> {
        let Some(format) = listing.writable_format else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Updating this archive format is not supported",
            ));
        };
        if listing.encrypted {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "In-place rewrite of encrypted archives is disabled; extract and create a new archive",
            ));
        }
        if remove_paths.is_empty() && add_sources.is_empty() {
            return Err(io::Error::other("No archive changes requested"));
        }
        if Stamp::at(&listing.archive_path)? != listing.stamp {
            return Err(io::Error::other(
                "Archive changed; refresh and review again",
            ));
        }
        Ok(Self {
            archive_path: listing.archive_path.clone(),
            archive_stamp: listing.stamp,
            format,
            remove_paths,
            add_sources,
            target_inner: target_inner.trim_matches('/').to_owned(),
        })
    }

    /// Execute the atomic archive rewrite; original archive is preserved untouched on error.
    pub fn execute(
        self,
        cancel: &Arc<AtomicBool>,
        mut on_progress: impl FnMut(Progress),
    ) -> io::Result<()> {
        let parent = self
            .archive_path
            .parent()
            .ok_or_else(|| io::Error::other("Archive has no parent folder"))?;
        let (src_file, stamp) = open_readonly_regular(&self.archive_path)?;
        if stamp != self.archive_stamp {
            return Err(io::Error::other("Archive changed; update cancelled"));
        }

        let mut added = Vec::new();
        let mut add_bytes = 0u64;
        for src in &self.add_sources {
            collect_source_items(src, &self.target_inner, &mut added, &mut add_bytes, cancel)?;
        }
        let added_paths: BTreeSet<String> = added
            .iter()
            .map(|item| item.archive_path.to_ascii_lowercase())
            .collect();

        let temp = tempfile::NamedTempFile::new_in(parent)?;
        let mut writer = Writer::open_fd(temp.as_file().as_raw_fd(), self.format.to_ffi(), None)?;
        let mut reader = Reader::open_fd(src_file.as_raw_fd(), None)?;
        let mut buf = vec![0u8; CHUNK_SIZE];
        let mut done_entries = 0usize;
        let mut done_bytes = 0u64;

        // Stage 1: Copy retained entries from the original archive.
        while let Some(raw) = reader.next_entry()? {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Archive update cancelled",
                ));
            }
            let Ok(vpath) = validate_entry_path(&raw.pathname) else {
                reader.skip_data()?;
                continue;
            };
            if matches_selection(&vpath, &self.remove_paths)
                || added_paths.contains(&vpath.to_ascii_lowercase())
            {
                reader.skip_data()?;
                continue;
            }
            match raw.kind {
                EntryKind::Directory => {
                    writer.write_directory(&vpath, raw.mode, raw.mtime)?;
                    reader.skip_data()?;
                }
                EntryKind::File => {
                    writer.write_file_header(&vpath, raw.size, raw.mode, raw.mtime)?;
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            return Err(io::Error::new(
                                io::ErrorKind::Interrupted,
                                "Archive update cancelled",
                            ));
                        }
                        let n = reader.read_data(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        writer.write_data(&buf[..n])?;
                        done_bytes = done_bytes.saturating_add(n as u64);
                    }
                }
                _ => {
                    reader.skip_data()?;
                    continue;
                }
            }
            done_entries += 1;
            on_progress(Progress {
                done_entries,
                total_entries: done_entries + added.len(),
                done_bytes,
                total_bytes: done_bytes + add_bytes,
                current: vpath,
            });
        }
        drop(reader);

        // Stage 2: Append newly added files and folders.
        for item in added {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Archive update cancelled",
                ));
            }
            if item.is_dir {
                writer.write_directory(&item.archive_path, item.mode, item.mtime)?;
            } else {
                let (mut file, _) = open_readonly_regular(&item.disk_path)?;
                let len = file.metadata()?.len();
                writer.write_file_header(&item.archive_path, len, item.mode, item.mtime)?;
                let mut remaining = len;
                while remaining > 0 {
                    let want = (remaining as usize).min(buf.len());
                    let n = file.read(&mut buf[..want])?;
                    if n == 0 {
                        break;
                    }
                    writer.write_data(&buf[..n])?;
                    remaining -= n as u64;
                    done_bytes = done_bytes.saturating_add(n as u64);
                }
            }
            done_entries += 1;
            on_progress(Progress {
                done_entries,
                total_entries: done_entries,
                done_bytes,
                total_bytes: done_bytes,
                current: item.archive_path,
            });
        }

        writer.finish()?;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(self.archive_stamp.mode & 0o777))?;
        temp.as_file().sync_all()?;

        // Recheck original archive stamp immediately before atomic replacement.
        if Stamp::at(&self.archive_path)? != self.archive_stamp {
            return Err(io::Error::other(
                "Original archive changed during rewrite; original preserved",
            ));
        }
        let temp_path = temp.into_temp_path();
        temp_path.persist(&self.archive_path).map_err(|e| e.error)?;
        Ok(())
    }
}
