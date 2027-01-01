//! Explicit picker surfaces and review binding for optional desktop services.
use super::{Dialog, FilesView, Review};
use bd_files::{
    associations::{self, Application},
    catalog::{Entry, Stamp},
    drives::{self, DrivePlan},
    trash,
    trash_restore::{self, RestorePlan},
};
use bd_gui::ui::{Context, Window};

impl FilesView {
    pub(super) fn load_dialog(
        &mut self,
        title: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        load: impl FnOnce() -> Result<Dialog, String> + Send + 'static,
    ) {
        if self.effect_busy || self.tab().busy {
            return;
        }
        self.dialog_generation = self.dialog_generation.wrapping_add(1);
        let generation = self.dialog_generation;
        self.dialog = Some(Dialog::Loading(title));
        self.dialog_error = None;
        self.modal.open(window, cx);
        cx.notify();
        let task = cx.background_executor().spawn(async move { load() });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |v, cx| {
                if v.dialog_generation != generation {
                    return;
                }
                match result {
                    Ok(dialog) => v.dialog = Some(dialog),
                    Err(e) => v.dialog_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn browse_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_dialog("Home Trash", window, cx, || {
            let data = trash::user_data().ok_or("No XDG data directory")?;
            trash_restore::list(&data)
                .map(Dialog::TrashList)
                .map_err(|e| e.to_string())
        });
    }
    pub(super) fn review_restore(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(Dialog::TrashList(items)) = &self.dialog else {
            return;
        };
        let Some(item) = items.get(i) else {
            return;
        };
        match RestorePlan::prepare(item) {
            Ok(p) => {
                self.dialog = Some(Dialog::Review(Review::Restore(p)));
                self.dialog_error = None;
            }
            Err(e) => self.dialog_error = Some(e.to_string()),
        }
        cx.notify();
    }
    pub(super) fn browse_drives(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_dialog("Removable drives", window, cx, || {
            drives::list()
                .map(Dialog::Drives)
                .map_err(|e| e.to_string())
        });
    }
    pub(super) fn review_drive(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(Dialog::Drives(items)) = &self.dialog else {
            return;
        };
        let Some(item) = items.get(i) else {
            return;
        };
        match DrivePlan::prepare(item, item.mounts.is_empty()) {
            Ok(p) => {
                self.dialog = Some(Dialog::Review(Review::Drive(p)));
                self.dialog_error = None;
            }
            Err(e) => self.dialog_error = Some(e.to_string()),
        }
        cx.notify();
    }
    pub(super) fn browse_mount(
        &mut self,
        i: usize,
        mount: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Dialog::Drives(items)) = &self.dialog else {
            return;
        };
        let Some(path) = items
            .get(i)
            .and_then(|item| item.mounts.get(mount))
            .cloned()
        else {
            return;
        };
        self.cancel(window, cx);
        self.visit(self.active, path, super::Visit::Push, cx);
    }
    pub(super) fn open_with(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.tab().selected().cloned() else {
            return;
        };
        self.load_dialog("Open With", window, cx, move || {
            associations::Choices::load(&entry)
                .map(Dialog::OpenWith)
                .map_err(|e| e.to_string())
        });
    }
    pub(super) fn review_app(&mut self, app: &Application, default: bool, cx: &mut Context<Self>) {
        let Some(Dialog::OpenWith(choices)) = &self.dialog else {
            return;
        };
        match choices.plan(app, default) {
            Ok(p) => {
                self.dialog = Some(Dialog::Review(Review::Open(p)));
                self.dialog_error = None;
            }
            Err(e) => self.dialog_error = Some(e.to_string()),
        }
        cx.notify();
    }
    pub(super) fn open_viewer(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.tab().selected() else {
            return;
        };
        self.status = if Stamp::at(&entry.path).ok() != Some(entry.stamp) {
            "File changed; refresh first".into()
        } else {
            match bd_files::open_viewer::open(&entry.path) {
                Ok(true) => "Started Baby Dragon Viewer".into(),
                Ok(false) => "Baby Dragon Viewer is unavailable".into(),
                Err(e) => format!("Cannot open Viewer: {e}"),
            }
        };
        cx.notify();
    }
    /// Launch Ember (`bd-ember`) with its working directory set to `dir` using
    /// literal argv (never via a shell).
    pub(super) fn open_terminal_here(&mut self, dir: std::path::PathBuf, cx: &mut Context<Self>) {
        if !dir.is_dir() {
            self.status = format!("Cannot open terminal: {} is not a folder", dir.display());
            cx.notify();
            return;
        }
        let program = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("bd-ember")))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| std::path::PathBuf::from("bd-ember"));
        match std::process::Command::new(&program)
            .arg("--working-directory")
            .arg(&dir)
            .spawn()
        {
            Ok(_) => {
                self.status = format!("Opened Ember in {}", dir.display());
            }
            Err(err) => {
                self.status = format!("Cannot launch bd-ember: {err}");
            }
        }
        cx.notify();
    }

    pub(super) fn open_default(&mut self, entry: Entry, cx: &mut Context<Self>) {
        if self.effect_busy {
            return;
        }
        self.effect_busy = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            if Stamp::at(&entry.path).ok() != Some(entry.stamp) {
                return Err("File changed; refresh first".to_string());
            }
            match associations::open_default(&entry) {
                Ok(true) => Ok("Opened default application".into()),
                Ok(false) => match bd_files::open_viewer::open(&entry.path) {
                    Ok(true) => Ok("Started Baby Dragon Viewer (no MIME default)".into()),
                    Ok(false) => Err("No registered default application; use Open With".into()),
                    Err(e) => Err(e.to_string()),
                },
                Err(e) => Err(e.to_string()),
            }
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |v, cx| {
                v.effect_busy = false;
                v.status = result.unwrap_or_else(|e| format!("Cannot open: {e}"));
                cx.notify()
            });
        })
        .detach();
    }
}
impl FilesView {
    /// Headless fixture path: visit actual picker and review surfaces, then cancel.
    pub fn smoke_services(
        &mut self,
        phase: &mut u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match *phase {
            0 if self.smoke_ready() => {
                if let Some(row) = (0..self.tab().visible.len())
                    .find(|row| self.tab().row(*row).is_some_and(|e| e.name == "sample.txt"))
                {
                    self.select(self.active, row, window, cx);
                    self.open_with(window, cx);
                    *phase = 1;
                }
            }
            1 => {
                if let Some(Dialog::OpenWith(choices)) = &self.dialog
                    && let Some(app) = choices.apps.first().cloned()
                {
                    self.review_app(&app, true, cx);
                    *phase = 2;
                }
            }
            2 if matches!(self.dialog, Some(Dialog::Review(Review::Open(_)))) => {
                self.cancel(window, cx);
                self.browse_trash(window, cx);
                *phase = 3;
            }
            3 if matches!(&self.dialog,Some(Dialog::TrashList(items)) if !items.is_empty()) => {
                self.review_restore(0, cx);
                *phase = 4;
            }
            4 if matches!(self.dialog, Some(Dialog::Review(Review::Restore(_)))) => {
                self.cancel(window, cx);
                return true;
            }
            _ => {}
        }
        false
    }
}
