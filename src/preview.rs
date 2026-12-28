//! Preview only the explicitly selected regular file. No links, special
//! devices, executables, embedded scripts or recursive directory scans.
use crate::catalog::{Entry, Kind, Stamp};
use rustix::fs::{Mode, OFlags};
use std::{fs::File, io::Read};
const MAX_TEXT: usize = 32 * 1024;
const MAX_IMAGE: usize = 8 * 1024 * 1024;
#[derive(Clone, Copy, Debug)]
pub enum ImageKind {
    Png,
    Jpeg,
    Webp,
}
#[derive(Debug)]
pub enum Preview {
    Message(String),
    Text {
        contents: String,
        truncated: bool,
    },
    Image {
        kind: ImageKind,
        bytes: Vec<u8>,
        width: u32,
        height: u32,
    },
}
pub fn load(entry: &Entry) -> Preview {
    if entry.kind != Kind::File {
        return Preview::Message(
            match entry.kind {
                Kind::Folder => "Folder — open to browse",
                Kind::Link => "Symbolic link — preview not followed",
                _ => "Special file — preview disabled",
            }
            .into(),
        );
    }
    let fd = match rustix::fs::open(
        &entry.path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(f) => f,
        Err(e) => return Preview::Message(format!("Cannot preview: {e}")),
    };
    let file: File = fd.into();
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && Stamp::from_metadata(&m) == entry.stamp)
    {
        return Preview::Message("File changed; refresh to preview".into());
    }
    let ext = entry
        .path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let kind = match ext.as_str() {
        "png" => Some((ImageKind::Png, image::ImageFormat::Png)),
        "jpg" | "jpeg" => Some((ImageKind::Jpeg, image::ImageFormat::Jpeg)),
        "webp" => Some((ImageKind::Webp, image::ImageFormat::WebP)),
        _ => None,
    };
    if let Some((kind, format)) = kind {
        if entry.size > MAX_IMAGE as u64 {
            return Preview::Message("Image exceeds 8 MiB preview limit".into());
        }
        let mut bytes = Vec::new();
        if file
            .take((MAX_IMAGE + 1) as u64)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() > MAX_IMAGE
        {
            return Preview::Message("Image unavailable".into());
        }
        let reader = image::ImageReader::with_format(std::io::Cursor::new(&bytes), format);
        let Ok((width, height)) = reader.into_dimensions() else {
            return Preview::Message("Unsupported or damaged image".into());
        };
        if width == 0
            || height == 0
            || width > 4096
            || height > 4096
            || u64::from(width) * u64::from(height) > 16_000_000
        {
            return Preview::Message("Image exceeds preview dimensions".into());
        }
        return Preview::Image {
            kind,
            bytes,
            width,
            height,
        };
    }
    let mut bytes = Vec::new();
    if file
        .take((MAX_TEXT + 1) as u64)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return Preview::Message("Text unavailable".into());
    }
    let truncated = bytes.len() > MAX_TEXT;
    bytes.truncate(MAX_TEXT);
    if bytes.contains(&0) {
        return Preview::Message("Binary file — no text preview".into());
    }
    // A cut UTF-8 sequence is tolerated only at a truncated boundary.
    let text = match std::str::from_utf8(&bytes) {
        Ok(s) => s,
        Err(e) if truncated && e.error_len().is_none() => {
            std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or("")
        }
        _ => return Preview::Message("Not UTF-8 text".into()),
    };
    let contents = text
        .chars()
        .map(|c| {
            if c.is_control() && !matches!(c, '\n' | '\r' | '\t') {
                '�'
            } else {
                c
            }
        })
        .collect();
    Preview::Text {
        contents,
        truncated,
    }
}
