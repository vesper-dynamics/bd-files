//! Narrow, reviewed FFI adapter over the installed system `libarchive` library.
//!
//! All filesystem opens happen in safe Rust (`O_NOFOLLOW | O_CLOEXEC`); this crate
//! operates strictly on borrowed file descriptors and in-memory buffers so
//! `libarchive` never performs path resolution or disk extraction on our behalf.
use std::{
    ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_void},
    io,
    os::fd::RawFd,
    ptr,
};

const ARCHIVE_EOF: c_int = 1;
const ARCHIVE_OK: c_int = 0;
const ARCHIVE_WARN: c_int = -20;

const AE_IFMT: u32 = 0o170000;
const AE_IFREG: u32 = 0o100000;
const AE_IFDIR: u32 = 0o040000;
const AE_IFLNK: u32 = 0o120000;

#[repr(C)]
struct Archive {
    _private: [u8; 0],
}

#[repr(C)]
struct ArchiveEntry {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn archive_version_string() -> *const c_char;
    fn archive_error_string(a: *mut Archive) -> *const c_char;
    fn archive_format_name(a: *mut Archive) -> *const c_char;

    fn archive_read_new() -> *mut Archive;
    fn archive_read_support_filter_all(a: *mut Archive) -> c_int;
    fn archive_read_support_format_all(a: *mut Archive) -> c_int;
    fn archive_read_add_passphrase(a: *mut Archive, passphrase: *const c_char) -> c_int;
    fn archive_read_open_fd(a: *mut Archive, fd: c_int, block_size: usize) -> c_int;
    fn archive_read_next_header(a: *mut Archive, entry: *mut *mut ArchiveEntry) -> c_int;
    fn archive_read_data(a: *mut Archive, buff: *mut c_void, len: usize) -> isize;
    fn archive_read_data_skip(a: *mut Archive) -> c_int;
    fn archive_read_has_encrypted_entries(a: *mut Archive) -> c_int;
    fn archive_read_free(a: *mut Archive) -> c_int;

    fn archive_write_new() -> *mut Archive;
    fn archive_write_set_format_zip(a: *mut Archive) -> c_int;
    fn archive_write_set_format_pax_restricted(a: *mut Archive) -> c_int;
    fn archive_write_set_format_7zip(a: *mut Archive) -> c_int;
    fn archive_write_add_filter_none(a: *mut Archive) -> c_int;
    fn archive_write_add_filter_gzip(a: *mut Archive) -> c_int;
    fn archive_write_add_filter_xz(a: *mut Archive) -> c_int;
    fn archive_write_add_filter_bzip2(a: *mut Archive) -> c_int;
    fn archive_write_add_filter_zstd(a: *mut Archive) -> c_int;
    fn archive_write_set_options(a: *mut Archive, opts: *const c_char) -> c_int;
    fn archive_write_set_passphrase(a: *mut Archive, passphrase: *const c_char) -> c_int;
    fn archive_write_open_fd(a: *mut Archive, fd: c_int) -> c_int;
    fn archive_write_header(a: *mut Archive, entry: *mut ArchiveEntry) -> c_int;
    fn archive_write_data(a: *mut Archive, buff: *const c_void, len: usize) -> isize;
    fn archive_write_close(a: *mut Archive) -> c_int;
    fn archive_write_free(a: *mut Archive) -> c_int;

    fn archive_entry_new() -> *mut ArchiveEntry;
    fn archive_entry_free(entry: *mut ArchiveEntry);
    fn archive_entry_pathname(entry: *mut ArchiveEntry) -> *const c_char;
    fn archive_entry_pathname_utf8(entry: *mut ArchiveEntry) -> *const c_char;
    fn archive_entry_filetype(entry: *mut ArchiveEntry) -> c_uint;
    fn archive_entry_perm(entry: *mut ArchiveEntry) -> c_uint;
    fn archive_entry_size(entry: *mut ArchiveEntry) -> i64;
    fn archive_entry_mtime(entry: *mut ArchiveEntry) -> i64;
    fn archive_entry_hardlink(entry: *mut ArchiveEntry) -> *const c_char;
    fn archive_entry_symlink(entry: *mut ArchiveEntry) -> *const c_char;
    fn archive_entry_is_encrypted(entry: *mut ArchiveEntry) -> c_int;

    fn archive_entry_set_pathname(entry: *mut ArchiveEntry, name: *const c_char);
    fn archive_entry_set_filetype(entry: *mut ArchiveEntry, filetype: c_uint);
    fn archive_entry_set_perm(entry: *mut ArchiveEntry, perm: c_uint);
    fn archive_entry_set_size(entry: *mut ArchiveEntry, size: i64);
    fn archive_entry_set_mtime(entry: *mut ArchiveEntry, sec: i64, nsec: c_long);
}

/// Installed system libarchive version string.
pub fn version() -> String {
    // SAFETY: `archive_version_string` returns a static NUL-terminated string.
    let ptr = unsafe { archive_version_string() };
    if ptr.is_null() {
        return "libarchive".into();
    }
    // SAFETY: Non-null static C string owned by libarchive.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn last_error(a: *mut Archive, fallback: &str) -> io::Error {
    // SAFETY: `a` is a valid archive handle; `archive_error_string` returns null or a C string.
    let ptr = unsafe { archive_error_string(a) };
    let message = if ptr.is_null() {
        fallback.to_owned()
    } else {
        // SAFETY: Non-null C string valid until the next libarchive call on `a`.
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    };
    let lower = message.to_ascii_lowercase();
    if lower.contains("passphrase") || lower.contains("password") || lower.contains("encrypted") {
        io::Error::new(io::ErrorKind::PermissionDenied, message)
    } else {
        io::Error::other(message)
    }
}

/// Entry kind reported by libarchive metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
    Symlink,
    Hardlink,
    Special,
}

/// Raw entry metadata read from a libarchive header before path validation.
#[derive(Clone, Debug)]
pub struct RawEntry {
    pub pathname: Vec<u8>,
    pub kind: EntryKind,
    pub size: u64,
    pub mtime: i64,
    pub mode: u32,
    pub encrypted: bool,
}

/// Streaming read-only archive reader bound to an already-opened file descriptor.
pub struct Reader {
    raw: *mut Archive,
}

impl Reader {
    /// Open a readable archive stream over `fd` (caller retains ownership of `fd`).
    pub fn open_fd(fd: RawFd, passphrase: Option<&str>) -> io::Result<Self> {
        // SAFETY: Allocates a fresh libarchive reader handle.
        let raw = unsafe { archive_read_new() };
        if raw.is_null() {
            return Err(io::Error::other("Could not allocate libarchive reader"));
        }
        let reader = Self { raw };
        // SAFETY: Valid reader handle; enabling all installed read formats and filters.
        unsafe {
            if archive_read_support_filter_all(reader.raw) < ARCHIVE_WARN {
                return Err(last_error(reader.raw, "Could not enable archive filters"));
            }
            if archive_read_support_format_all(reader.raw) < ARCHIVE_WARN {
                return Err(last_error(reader.raw, "Could not enable archive formats"));
            }
            if let Some(pass) = passphrase {
                let cpass = CString::new(pass)
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Invalid password"))?;
                if archive_read_add_passphrase(reader.raw, cpass.as_ptr()) != ARCHIVE_OK {
                    return Err(last_error(reader.raw, "Could not apply archive password"));
                }
            }
            if archive_read_open_fd(reader.raw, fd, 64 * 1024) < ARCHIVE_WARN {
                return Err(last_error(reader.raw, "Could not open archive"));
            }
        }
        Ok(reader)
    }

    /// Advance to the next entry header; returns `Ok(None)` at end of archive.
    pub fn next_entry(&mut self) -> io::Result<Option<RawEntry>> {
        let mut entry: *mut ArchiveEntry = ptr::null_mut();
        // SAFETY: Valid reader handle; `entry` pointer is populated by libarchive on success.
        let rc = unsafe { archive_read_next_header(self.raw, &mut entry) };
        if rc == ARCHIVE_EOF {
            return Ok(None);
        }
        if rc < ARCHIVE_WARN || entry.is_null() {
            return Err(last_error(self.raw, "Failed to read archive header"));
        }
        // SAFETY: `entry` is valid until the next `archive_read_next_header` call.
        unsafe {
            let path_ptr = {
                let utf8 = archive_entry_pathname_utf8(entry);
                if !utf8.is_null() {
                    utf8
                } else {
                    archive_entry_pathname(entry)
                }
            };
            let pathname = if path_ptr.is_null() {
                Vec::new()
            } else {
                CStr::from_ptr(path_ptr).to_bytes().to_vec()
            };
            let has_hardlink = !archive_entry_hardlink(entry).is_null();
            let has_symlink = !archive_entry_symlink(entry).is_null();
            let ftype = archive_entry_filetype(entry) & AE_IFMT;
            let kind = if has_hardlink {
                EntryKind::Hardlink
            } else if has_symlink || ftype == AE_IFLNK {
                EntryKind::Symlink
            } else if ftype == AE_IFDIR {
                EntryKind::Directory
            } else if ftype == AE_IFREG || ftype == 0 {
                EntryKind::File
            } else {
                EntryKind::Special
            };
            let size = archive_entry_size(entry).max(0) as u64;
            let mtime = archive_entry_mtime(entry);
            let mode = archive_entry_perm(entry) & 0o777;
            let encrypted = archive_entry_is_encrypted(entry) != 0;
            Ok(Some(RawEntry {
                pathname,
                kind,
                size,
                mtime,
                mode,
                encrypted,
            }))
        }
    }

    /// Read decompressed bytes for the current entry into `buf`.
    pub fn read_data(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        // SAFETY: Valid reader handle and writable slice buffer of length `buf.len()`.
        let n = unsafe { archive_read_data(self.raw, buf.as_mut_ptr().cast(), buf.len()) };
        if n < 0 {
            return Err(last_error(self.raw, "Failed to read archive entry data"));
        }
        Ok(n as usize)
    }

    /// Skip the current entry's payload without decompressing it into user memory.
    pub fn skip_data(&mut self) -> io::Result<()> {
        // SAFETY: Valid reader handle.
        let rc = unsafe { archive_read_data_skip(self.raw) };
        if rc < ARCHIVE_WARN {
            return Err(last_error(self.raw, "Failed to skip archive entry"));
        }
        Ok(())
    }

    /// Human-readable archive format detected by libarchive (e.g. `ZIP`, `POSIX ustar`).
    pub fn format_name(&self) -> String {
        // SAFETY: Valid reader handle.
        let ptr = unsafe { archive_format_name(self.raw) };
        if ptr.is_null() {
            return "Archive".into();
        }
        // SAFETY: Non-null C string owned by libarchive.
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }

    /// Whether libarchive reports encrypted entries in this archive.
    pub fn has_encrypted_entries(&self) -> bool {
        // SAFETY: Valid reader handle.
        unsafe { archive_read_has_encrypted_entries(self.raw) > 0 }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: Owns `self.raw`; frees the handle exactly once.
        unsafe {
            let _ = archive_read_free(self.raw);
        }
    }
}

/// Supported archive creation formats backed directly by libarchive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteFormat {
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarBzip2,
    TarZstd,
    SevenZip,
}

/// Streaming archive writer bound to an already-opened exclusive temporary file descriptor.
pub struct Writer {
    raw: *mut Archive,
    closed: bool,
}

impl Writer {
    /// Open a new archive writer over `fd` (caller retains ownership of `fd`).
    pub fn open_fd(fd: RawFd, format: WriteFormat, passphrase: Option<&str>) -> io::Result<Self> {
        // SAFETY: Allocates a fresh libarchive writer handle.
        let raw = unsafe { archive_write_new() };
        if raw.is_null() {
            return Err(io::Error::other("Could not allocate libarchive writer"));
        }
        let writer = Self { raw, closed: false };
        // SAFETY: Valid writer handle; configuring format, filter, optional encryption, and fd.
        unsafe {
            let fmt_rc = match format {
                WriteFormat::Zip => archive_write_set_format_zip(writer.raw),
                WriteFormat::Tar
                | WriteFormat::TarGz
                | WriteFormat::TarXz
                | WriteFormat::TarBzip2
                | WriteFormat::TarZstd => archive_write_set_format_pax_restricted(writer.raw),
                WriteFormat::SevenZip => archive_write_set_format_7zip(writer.raw),
            };
            if fmt_rc != ARCHIVE_OK {
                return Err(last_error(
                    writer.raw,
                    "Archive format is not supported by installed libarchive",
                ));
            }
            let filter_rc = match format {
                WriteFormat::Zip | WriteFormat::Tar | WriteFormat::SevenZip => {
                    archive_write_add_filter_none(writer.raw)
                }
                WriteFormat::TarGz => archive_write_add_filter_gzip(writer.raw),
                WriteFormat::TarXz => archive_write_add_filter_xz(writer.raw),
                WriteFormat::TarBzip2 => archive_write_add_filter_bzip2(writer.raw),
                WriteFormat::TarZstd => archive_write_add_filter_zstd(writer.raw),
            };
            if filter_rc != ARCHIVE_OK {
                return Err(last_error(
                    writer.raw,
                    "Compression filter is not supported by installed libarchive",
                ));
            }
            if let Some(pass) = passphrase.filter(|p| !p.is_empty()) {
                if format != WriteFormat::Zip {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "Password encryption is only supported for ZIP archives",
                    ));
                }
                let opts = CString::new("zip:encryption=aes256").unwrap();
                if archive_write_set_options(writer.raw, opts.as_ptr()) != ARCHIVE_OK {
                    return Err(last_error(writer.raw, "Could not enable ZIP encryption"));
                }
                let cpass = CString::new(pass)
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Invalid password"))?;
                if archive_write_set_passphrase(writer.raw, cpass.as_ptr()) != ARCHIVE_OK {
                    return Err(last_error(writer.raw, "Could not set archive password"));
                }
            }
            if archive_write_open_fd(writer.raw, fd) != ARCHIVE_OK {
                return Err(last_error(writer.raw, "Could not open archive for writing"));
            }
        }
        Ok(writer)
    }

    /// Write a directory header entry.
    pub fn write_directory(&mut self, path: &str, mode: u32, mtime: i64) -> io::Result<()> {
        self.write_header(path, AE_IFDIR, 0, mode, mtime)
    }

    /// Write a regular file header entry; caller must follow with `size` bytes via `write_data`.
    pub fn write_file_header(
        &mut self,
        path: &str,
        size: u64,
        mode: u32,
        mtime: i64,
    ) -> io::Result<()> {
        let size = i64::try_from(size)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "File size too large"))?;
        self.write_header(path, AE_IFREG, size, mode, mtime)
    }

    fn write_header(
        &mut self,
        path: &str,
        filetype: u32,
        size: i64,
        mode: u32,
        mtime: i64,
    ) -> io::Result<()> {
        let cpath = CString::new(path)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Invalid archive path"))?;
        // SAFETY: Allocates, populates, writes, and immediately frees one archive entry header.
        unsafe {
            let entry = archive_entry_new();
            if entry.is_null() {
                return Err(io::Error::other("Could not allocate archive entry"));
            }
            archive_entry_set_pathname(entry, cpath.as_ptr());
            archive_entry_set_filetype(entry, filetype);
            archive_entry_set_perm(entry, mode & 0o777);
            archive_entry_set_size(entry, size);
            archive_entry_set_mtime(entry, mtime, 0);
            let rc = archive_write_header(self.raw, entry);
            archive_entry_free(entry);
            if rc < ARCHIVE_WARN {
                return Err(last_error(self.raw, "Failed to write archive entry header"));
            }
        }
        Ok(())
    }

    /// Write a chunk of file payload bytes for the current entry.
    pub fn write_data(&mut self, data: &[u8]) -> io::Result<()> {
        let mut offset = 0;
        while offset < data.len() {
            let slice = &data[offset..];
            // SAFETY: Valid writer handle and readable slice of length `slice.len()`.
            let written =
                unsafe { archive_write_data(self.raw, slice.as_ptr().cast(), slice.len()) };
            if written < 0 {
                return Err(last_error(self.raw, "Failed to write archive entry data"));
            }
            if written == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "Short write while writing archive",
                ));
            }
            offset += written as usize;
        }
        Ok(())
    }

    /// Finalize and flush the archive trailer before the caller syncs and renames the temp file.
    pub fn finish(mut self) -> io::Result<()> {
        self.closed = true;
        // SAFETY: Valid writer handle; closes trailer once.
        let rc = unsafe { archive_write_close(self.raw) };
        if rc < ARCHIVE_WARN {
            return Err(last_error(self.raw, "Failed to finalize archive"));
        }
        Ok(())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // SAFETY: Owns `self.raw`; closes if not already closed, then frees handle once.
        unsafe {
            if !self.closed {
                let _ = archive_write_close(self.raw);
            }
            let _ = archive_write_free(self.raw);
        }
    }
}
