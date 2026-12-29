//! Native GPUI state, background I/O and explicit command routing.
mod extensions;
mod render;
mod render_extensions;
use bd_files::{
    catalog::{Entry, Kind},
    navigation::{Sort, Tab, Visit},
    operations::{Effect, Plan},
    preview::{self, ImageKind, Preview},
    trash::{self, TrashPlan},
};
use bd_gui::{TextField, interaction::ModalScope};
use gpui::{
    AppContext, Context, Entity, FocusHandle, Focusable, Image, ImageFormat, SharedString,
    UniformListScrollHandle, Window,
};
use std::{ffi::OsStr, path::PathBuf, sync::Arc};

struct Pane {
    tabs: Vec<Tab>,
    active: usize,
    scroll: UniformListScrollHandle,
}
impl Pane {
    fn new(tab: Tab) -> Self {
        Self {
            tabs: vec![tab],
            active: 0,
            scroll: UniformListScrollHandle::new(),
        }
    }
    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
}
enum PreviewView {
    Message(String),
    Text(String),
    Image(Arc<Image>, String),
}
enum Review {
    File(Plan),
    Trash(TrashPlan),
    Restore(bd_files::trash_restore::RestorePlan),
    Open(bd_files::associations::OpenPlan),
    Drive(bd_files::drives::DrivePlan),
}
enum Dialog {
    Name {
        title: &'static str,
        effect: Effect,
        source: Option<Entry>,
        parent: PathBuf,
    },
    Review(Review),
    Loading(&'static str),
    TrashList(Vec<bd_files::trash_restore::Item>),
    OpenWith(bd_files::associations::Choices),
    Drives(Vec<bd_files::drives::Drive>),
}

pub struct FilesView {
    panes: [Pane; 2],
    active: usize,
    split: bool,
    preview_on: bool,
    more_open: bool,
    next_id: u64,
    address: Entity<TextField>,
    filter: Entity<TextField>,
    name: Entity<TextField>,
    focus: FocusHandle,
    modal: ModalScope,
    dialog: Option<Dialog>,
    dialog_error: Option<String>,
    preview: PreviewView,
    preview_generation: u64,
    status: String,
    effect_busy: bool,
    dialog_generation: u64,
    home: Option<PathBuf>,
}
impl FilesView {
    pub fn new(start: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path = start.to_string_lossy().into_owned();
        let address = cx.new(|cx| {
            TextField::new("Location", "Absolute folder path", path, 16384, cx)
                .expect("valid location")
        });
        let filter = cx.new(|cx| {
            TextField::new("Filter", "Filter files…", "", 2048, cx).expect("valid filter")
        });
        let name = cx.new(|cx| {
            TextField::new("Name", "File or folder name…", "", 1024, cx).expect("valid name")
        });
        cx.observe(&filter, |view, field, cx| {
            let text = field.read(cx).text().to_owned();
            if view.tab().filter != text {
                view.tab_mut().filter = text;
                view.tab_mut().rebuild();
                view.panes[view.active]
                    .scroll
                    .scroll_to_item(0, gpui::ScrollStrategy::Top);
                view.refresh_preview(cx);
                cx.notify();
            }
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut view = Self {
            panes: [
                Pane::new(Tab::new(1, start.clone())),
                Pane::new(Tab::new(2, start.clone())),
            ],
            active: 0,
            split: false,
            preview_on: false,
            more_open: false,
            next_id: 3,
            address,
            filter,
            name,
            focus,
            modal: ModalScope::new(cx),
            dialog: None,
            dialog_error: None,
            preview: PreviewView::Message("Select a file to preview".into()),
            preview_generation: 0,
            status: String::new(),
            effect_busy: false,
            dialog_generation: 0,
            home: std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute()),
        };
        view.visit(0, start, Visit::Refresh, cx);
        view
    }
    pub fn smoke_ready(&self) -> bool {
        self.tab().directory.is_some() && !self.tab().busy
    }
    fn tab(&self) -> &Tab {
        self.panes[self.active].tab()
    }
    fn tab_mut(&mut self) -> &mut Tab {
        self.panes[self.active].tab_mut()
    }
    fn sync_fields(&mut self, cx: &mut Context<Self>) {
        let path = self.tab().path.to_string_lossy().into_owned();
        let filter = self.tab().filter.clone();
        self.address.update(cx, |f, cx| {
            let _ = f.set_text(path, cx);
        });
        self.filter.update(cx, |f, cx| {
            let _ = f.set_text(filter, cx);
        });
        self.refresh_preview(cx);
    }
    fn visit(&mut self, pane: usize, path: PathBuf, visit: Visit, cx: &mut Context<Self>) {
        let tab = self.panes[pane].tab_mut();
        let id = tab.id;
        let generation = tab.begin();
        let task = cx
            .background_executor()
            .spawn(async move { bd_files::catalog::Directory::scan(&path) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                let current = view.panes[pane].tab().id == id;
                if let Some(tab) = view.panes[pane].tabs.iter_mut().find(|tab| tab.id == id)
                    && tab.finish(generation, visit, result)
                {
                    if current {
                        view.panes[pane]
                            .scroll
                            .scroll_to_item(0, gpui::ScrollStrategy::Top);
                        if view.active == pane {
                            view.sync_fields(cx);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    fn go(&mut self, cx: &mut Context<Self>) {
        let path = PathBuf::from(self.address.read(cx).text());
        if !path.is_absolute() {
            self.status = "Enter an absolute folder path".into();
            cx.notify();
            return;
        }
        self.visit(self.active, path, Visit::Push, cx)
    }
    fn up(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.tab().path.parent().map(|p| p.to_owned()) {
            self.visit(self.active, path, Visit::Push, cx)
        }
    }
    fn history(&mut self, visit: Visit, cx: &mut Context<Self>) {
        if let Some(path) = self.tab().target(visit) {
            self.visit(self.active, path, visit, cx)
        }
    }
    fn set_active(&mut self, pane: usize, cx: &mut Context<Self>) {
        if self.active != pane {
            self.active = pane;
            self.sync_fields(cx);
            cx.notify();
        }
    }
    fn select(&mut self, pane: usize, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.set_active(pane, cx);
        self.tab_mut().select(row);
        window.focus(&self.focus, cx);
        self.refresh_preview(cx);
        cx.notify();
    }
    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if self.tab().busy {
            return;
        }
        let Some(entry) = self.tab().selected().cloned() else {
            return;
        };
        match entry.kind {
            Kind::Folder | Kind::Link => self.visit(self.active, entry.path, Visit::Push, cx),
            Kind::File => self.open_default(entry, cx),
            Kind::Other => {
                self.status = "Special files cannot be opened".into();
                cx.notify();
            }
        }
    }
    fn new_tab(&mut self, cx: &mut Context<Self>) {
        if self.panes[self.active].tabs.len() >= 24 {
            return;
        }
        let path = self.tab().path.clone();
        let id = self.next_id;
        self.next_id += 1;
        let pane = &mut self.panes[self.active];
        pane.tabs.push(Tab::new(id, path.clone()));
        pane.active = pane.tabs.len() - 1;
        self.sync_fields(cx);
        self.visit(self.active, path, Visit::Refresh, cx);
    }
    fn close_tab(&mut self, cx: &mut Context<Self>) {
        let pane = &mut self.panes[self.active];
        if pane.tabs.len() <= 1 {
            return;
        }
        pane.tabs.remove(pane.active);
        pane.active = pane.active.min(pane.tabs.len() - 1);
        self.sync_fields(cx);
        cx.notify()
    }
    fn switch_tab(&mut self, pane: usize, index: usize, cx: &mut Context<Self>) {
        if index >= self.panes[pane].tabs.len() {
            return;
        }
        self.active = pane;
        self.panes[pane].active = index;
        self.panes[pane]
            .scroll
            .scroll_to_item(0, gpui::ScrollStrategy::Top);
        self.sync_fields(cx);
        cx.notify()
    }
    fn toggle_split(&mut self, cx: &mut Context<Self>) {
        self.split = !self.split;
        if self.split {
            if self.panes[1].tab().directory.is_none() && !self.panes[1].tab().busy {
                self.visit(1, self.panes[0].tab().path.clone(), Visit::Refresh, cx);
            }
        } else {
            self.active = 0;
            self.sync_fields(cx)
        }
        cx.notify()
    }
    fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        let tab = self.tab_mut();
        tab.hidden = !tab.hidden;
        tab.rebuild();
        self.refresh_preview(cx);
        cx.notify();
    }
    fn sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        self.tab_mut().sort = sort;
        self.tab_mut().rebuild();
        cx.notify();
    }
    fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_generation = self.preview_generation.wrapping_add(1);
        let generation = self.preview_generation;
        if !self.preview_on {
            self.preview = PreviewView::Message("Preview disabled".into());
            return;
        }
        let Some(entry) = self.tab().selected().cloned() else {
            self.preview = PreviewView::Message("Select a file to preview".into());
            return;
        };
        self.preview = PreviewView::Message("Loading preview…".into());
        let task = cx
            .background_executor()
            .spawn(async move { preview::load(&entry) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |v, cx| {
                if v.preview_generation != generation {
                    return;
                }
                v.preview = match result {
                    Preview::Message(msg) => PreviewView::Message(msg),
                    Preview::Text {
                        contents,
                        truncated,
                    } => PreviewView::Text(if truncated {
                        format!("{contents}\n\n… preview limited to 32 KiB")
                    } else {
                        contents
                    }),
                    Preview::Image {
                        kind,
                        bytes,
                        width,
                        height,
                    } => PreviewView::Image(
                        Arc::new(Image::from_bytes(
                            match kind {
                                ImageKind::Png => ImageFormat::Png,
                                ImageKind::Jpeg => ImageFormat::Jpeg,
                                ImageKind::Webp => ImageFormat::Webp,
                            },
                            bytes,
                        )),
                        format!("{width} × {height}"),
                    ),
                };
                cx.notify();
            });
        })
        .detach();
    }
    fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_on = !self.preview_on;
        self.refresh_preview(cx);
        cx.notify()
    }
    fn name_dialog(&mut self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) {
        if self.effect_busy || self.tab().busy {
            return;
        }
        let source = if effect == Effect::Rename {
            self.tab().selected().cloned()
        } else {
            None
        };
        if effect == Effect::Rename && source.is_none() {
            return;
        }
        let initial = source
            .as_ref()
            .and_then(|e| e.name.to_str())
            .unwrap_or("")
            .to_owned();
        self.name.update(cx, |f, cx| {
            let _ = f.set_text(initial, cx);
        });
        self.dialog = Some(Dialog::Name {
            title: if effect == Effect::Rename {
                "Rename item"
            } else {
                "New folder"
            },
            effect,
            source,
            parent: self.tab().path.clone(),
        });
        self.dialog_error = None;
        self.modal.open(window, cx);
        window.focus(&self.name.read(cx).focus_handle(cx), cx);
        cx.notify();
    }
    fn review_name(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Name {
            effect,
            source,
            parent,
            ..
        }) = &self.dialog
        else {
            return;
        };
        let name = self.name.read(cx).text();
        let result = if let Some(entry) = source {
            Plan::for_entry(*effect, entry, parent, OsStr::new(name))
        } else {
            Plan::create(parent, OsStr::new(name))
        };
        match result {
            Ok(plan) => {
                self.dialog = Some(Dialog::Review(Review::File(plan)));
                self.dialog_error = None
            }
            Err(e) => self.dialog_error = Some(e.to_string()),
        }
        cx.notify();
    }
    fn transfer(&mut self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) {
        if self.effect_busy
            || !self.split
            || self.tab().busy
            || self.panes[1 - self.active].tab().busy
        {
            return;
        }
        let Some(entry) = self.tab().selected() else {
            return;
        };
        let parent = &self.panes[1 - self.active].tab().path;
        match Plan::for_entry(effect, entry, parent, &entry.name) {
            Ok(plan) => {
                self.dialog = Some(Dialog::Review(Review::File(plan)));
                self.dialog_error = None;
                self.modal.open(window, cx)
            }
            Err(e) => self.status = e.to_string(),
        }
        cx.notify();
    }
    fn trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.effect_busy || self.tab().busy {
            return;
        }
        let Some(entry) = self.tab().selected() else {
            return;
        };
        let Some(data) = trash::user_data() else {
            self.status = "No XDG data directory".into();
            cx.notify();
            return;
        };
        match TrashPlan::prepare(entry, &data) {
            Ok(plan) => {
                self.dialog = Some(Dialog::Review(Review::Trash(plan)));
                self.dialog_error = None;
                self.modal.open(window, cx)
            }
            Err(e) => self.status = e.to_string(),
        }
        cx.notify();
    }
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog_generation = self.dialog_generation.wrapping_add(1);
        self.dialog = None;
        self.dialog_error = None;
        self.modal.close(window, cx);
        cx.notify();
    }
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.effect_busy {
            return;
        }
        let Some(Dialog::Review(review)) = self.dialog.take() else {
            return;
        };
        self.modal.close(window, cx);
        self.effect_busy = true;
        self.status = "Applying reviewed operation…".into();
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            match review {
                Review::File(p) => p
                    .execute()
                    .map(|p| format!("Completed: {}", p.display()))
                    .map_err(|e| e.to_string()),
                Review::Trash(p) => p
                    .execute()
                    .map(|p| format!("Completed: {}", p.display()))
                    .map_err(|e| e.to_string()),
                Review::Restore(p) => p
                    .execute()
                    .map(|p| format!("Restored: {}", p.display()))
                    .map_err(|e| e.to_string()),
                Review::Open(p) => p.execute().map_err(|e| e.to_string()),
                Review::Drive(p) => p.execute().map_err(|e| e.to_string()),
            }
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |v, cx| {
                v.effect_busy = false;
                v.status = match result {
                    Ok(message) => message,
                    Err(e) => format!("Operation failed: {e}"),
                };
                v.visit(0, v.panes[0].tab().path.clone(), Visit::Refresh, cx);
                if v.split {
                    v.visit(1, v.panes[1].tab().path.clone(), Visit::Refresh, cx)
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if window.default_prevented()
            || self.filter.read(cx).is_composing()
            || self.address.read(cx).is_composing()
        {
            return;
        }
        let k = &event.keystroke;
        let m = &k.modifiers;
        if k.key == "escape" && self.more_open {
            self.more_open = false;
            window.focus(&self.focus, cx);
        } else if m.control && !m.alt && !m.platform && !m.shift {
            match k.key.as_str() {
                "l" => window.focus(&self.address.read(cx).focus_handle(cx), cx),
                "f" => window.focus(&self.filter.read(cx).focus_handle(cx), cx),
                "t" => self.new_tab(cx),
                "w" => self.close_tab(cx),
                "r" => self.history(Visit::Refresh, cx),
                _ => return,
            }
        } else if m.alt && !m.control && !m.platform {
            match k.key.as_str() {
                "left" => self.history(Visit::Back, cx),
                "right" => self.history(Visit::Forward, cx),
                "up" => self.up(cx),
                _ => return,
            }
        } else if !(m.control || m.alt || m.shift || m.platform || m.function) {
            let address = self.address.read(cx).focus_handle(cx).is_focused(window);
            let filter = self.filter.read(cx).focus_handle(cx).is_focused(window);
            match k.key.as_str() {
                "enter" if address => self.go(cx),
                "enter" if filter || self.focus.is_focused(window) => self.open_selected(cx),
                "up" | "down" if filter || self.focus.is_focused(window) => {
                    if let Some(row) = self.tab_mut().step(k.key == "down") {
                        self.panes[self.active]
                            .scroll
                            .scroll_to_item(row, gpui::ScrollStrategy::Nearest);
                        self.refresh_preview(cx);
                    }
                }
                "f2" if !address && !filter => self.name_dialog(Effect::Rename, window, cx),
                "f5" if !address && !filter => self.history(Visit::Refresh, cx),
                _ => return,
            }
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
    fn label(path: &std::path::Path) -> SharedString {
        path.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "/".into())
            .into()
    }
}
