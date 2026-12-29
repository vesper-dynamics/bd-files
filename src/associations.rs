//! Desktop MIME association lookup via GIO, with explicit targeted application choice.
use crate::catalog::{Entry, Kind, Stamp};
use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
fn bad(s: &str) -> io::Error {
    io::Error::other(s)
}
fn gio(args: &[&OsStr]) -> io::Result<String> {
    let output = Command::new("/usr/bin/timeout")
        .args(["12s", "/usr/bin/gio"])
        .args(args)
        .env("LC_ALL", "C")
        .env_remove("BD_CONTROL_TOKEN")
        .env_remove("BD_CONTROL_SOCKET")
        .env_remove("BD_PRIVATE_BUS")
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() {
        return Err(bad(&format!(
            "GIO request failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    if output.stdout.len() > 1024 * 1024 {
        return Err(bad("GIO response too large"));
    }
    String::from_utf8(output.stdout).map_err(io::Error::other)
}
fn valid_id(s: &str) -> bool {
    s.len() <= 255
        && s.ends_with(".desktop")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn valid_mime(s: &str) -> bool {
    s.len() <= 160
        && s.split_once('/')
            .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains('/'))
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/.+_-".contains(&b))
}
fn dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(p) = crate::trash::user_data() {
        dirs.push(p);
    }
    dirs.extend(
        std::env::split_paths(
            &std::env::var_os("XDG_DATA_DIRS")
                .unwrap_or_else(|| "/usr/local/share:/usr/share".into()),
        )
        .filter(|p| p.is_absolute()),
    );
    dirs
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Application {
    pub id: String,
    pub path: PathBuf,
    stamp: Stamp,
}
fn resolve(id: &str) -> Option<Application> {
    if !valid_id(id) {
        return None;
    }
    for dir in dirs() {
        let path = dir.join("applications").join(id);
        if let Ok(stamp) = Stamp::at(&path) {
            if !std::fs::symlink_metadata(&path).ok()?.is_file() {
                return None;
            }
            return Some(Application {
                id: id.into(),
                path,
                stamp,
            });
        }
    }
    None
}
#[derive(Clone, Debug)]
pub struct Choices {
    pub entry: Entry,
    pub mime: String,
    pub default: Option<String>,
    pub apps: Vec<Application>,
}
impl Choices {
    pub fn load(entry: &Entry) -> io::Result<Self> {
        if entry.kind != Kind::File || Stamp::at(&entry.path)? != entry.stamp {
            return Err(bad("Select an unchanged regular file"));
        }
        let info = gio(&[
            OsStr::new("info"),
            OsStr::new("-a"),
            OsStr::new("standard::content-type"),
            OsStr::new("--"),
            entry.path.as_os_str(),
        ])?;
        let mime = info
            .lines()
            .find_map(|l| l.trim().strip_prefix("standard::content-type: "))
            .filter(|s| valid_mime(s))
            .ok_or_else(|| bad("MIME type unavailable"))?
            .to_owned();
        let answer = gio(&[OsStr::new("mime"), OsStr::new(&mime)])?;
        let default = answer
            .lines()
            .find_map(|l| {
                l.strip_prefix("Default application for ")
                    .and_then(|s| s.rsplit_once(": ").map(|(_, id)| id))
            })
            .filter(|s| valid_id(s))
            .map(str::to_owned);
        let mut ids: Vec<String> = answer
            .lines()
            .filter(|l| l.starts_with('\t'))
            .map(str::trim)
            .filter(|s| valid_id(s))
            .map(str::to_owned)
            .collect();
        if let Some(id) = &default {
            ids.push(id.clone());
        }
        ids.sort();
        ids.dedup();
        let apps = ids.iter().filter_map(|id| resolve(id)).take(128).collect();
        Ok(Self {
            entry: entry.clone(),
            mime,
            default,
            apps,
        })
    }
    pub fn plan(&self, app: &Application, set_default: bool) -> io::Result<OpenPlan> {
        if !self.apps.contains(app) {
            return Err(bad("Unknown reviewed application"));
        }
        Ok(OpenPlan {
            choices: self.clone(),
            app: app.clone(),
            set_default,
        })
    }
}
#[derive(Clone, Debug)]
pub struct OpenPlan {
    choices: Choices,
    app: Application,
    set_default: bool,
}
impl OpenPlan {
    pub fn choices(&self) -> &Choices {
        &self.choices
    }
    pub fn app(&self) -> &Application {
        &self.app
    }
    pub fn set_default(&self) -> bool {
        self.set_default
    }
    pub fn execute(self) -> io::Result<String> {
        let now = Choices::load(&self.choices.entry)?;
        if now.mime != self.choices.mime
            || now.default != self.choices.default
            || !now.apps.contains(&self.app)
        {
            return Err(bad("File or application association changed; review again"));
        }
        if self.set_default {
            gio(&[
                OsStr::new("mime"),
                OsStr::new(&now.mime),
                OsStr::new(&self.app.id),
            ])?;
            let current = Choices::load(&self.choices.entry)?;
            if current.default.as_deref() != Some(&self.app.id) {
                return Err(bad("Default request was not verified"));
            }
            Ok(format!("Default for {} is now {}", now.mime, self.app.id))
        } else {
            gio(&[
                OsStr::new("launch"),
                self.app.path.as_os_str(),
                self.choices.entry.path.as_os_str(),
            ])?;
            Ok(format!("Opened with {}", self.app.id))
        }
    }
}
pub fn selected_path(plan: &OpenPlan) -> &Path {
    &plan.choices.entry.path
}

pub fn open_default(entry: &Entry) -> io::Result<bool> {
    let choices = Choices::load(entry)?;
    if choices.default.is_none() {
        return Ok(false);
    }
    gio(&[OsStr::new("open"), OsStr::new("--"), entry.path.as_os_str()])?;
    Ok(true)
}
