//! Route explicit media-file activation to Baby Dragon Viewer when present.
use std::{
    io,
    path::{Path, PathBuf},
    process::{Child, Command},
};
pub fn supported(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "pdf")
    )
}
fn sibling_candidate(exe: &Path) -> Option<PathBuf> {
    let profile = exe.parent()?;
    let target = profile.parent()?;
    let repo = target.parent()?;
    if !matches!(profile.file_name()?.to_str()?, "debug" | "release")
        || target.file_name()? != "target"
        || repo.file_name()? != "bd-files"
        || exe.file_name()? != "bd-files"
    {
        return None;
    }
    Some(
        repo.parent()?
            .join("bd-viewer")
            .join("target")
            .join(profile.file_name()?)
            .join("bd-viewer"),
    )
}
fn spawn_viewer(program: &Path, path: &Path) -> io::Result<Child> {
    Command::new(program)
        .arg(path)
        .env_remove("BD_CONTROL_SOCKET")
        .env_remove("BD_CONTROL_TOKEN")
        .env_remove("BD_PRIVATE_BUS")
        .spawn()
}
pub fn open(path: &Path) -> io::Result<bool> {
    if !supported(path) {
        return Ok(false);
    }
    let child = match spawn_viewer(Path::new("bd-viewer"), path) {
        Ok(child) => child,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let Some(candidate) = std::env::current_exe()
                .ok()
                .and_then(|p| sibling_candidate(&p))
            else {
                return Ok(false);
            };
            match spawn_viewer(&candidate, path) {
                Ok(child) => child,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
                Err(error) => return Err(error),
            }
        }
        Err(error) => return Err(error),
    };
    // Reap the explicit child without blocking the file manager.
    let mut child = child;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supported_formats_and_dev_resolution() {
        assert!(supported(Path::new("Mixed.JpG")));
        assert!(supported(Path::new("File.pdf")));
        assert!(supported(Path::new("Animation.GIF")));
        assert!(!supported(Path::new("File.sh")));
        assert_eq!(
            sibling_candidate(Path::new("/synthetic/bd-files/target/debug/bd-files")).unwrap(),
            PathBuf::from("/synthetic/bd-viewer/target/debug/bd-viewer")
        );
        assert!(sibling_candidate(Path::new("/usr/bin/bd-files")).is_none());
    }
    #[test]
    fn passes_one_literal_file_argument() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let program = root.path().join("test-viewer");
        std::fs::write(
            &program,
            b"#!/bin/sh\nprintf '%s' \"$1\" > \"$(dirname \"$0\")/receipt\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let media = root.path().join("literal ; $file.png");
        assert!(
            spawn_viewer(&program, &media)
                .unwrap()
                .wait()
                .unwrap()
                .success()
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("receipt")).unwrap(),
            media.to_str().unwrap()
        );
    }
}
