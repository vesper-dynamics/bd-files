//! Native GPUI state, background I/O and explicit command routing.
mod actions;
mod archives;
mod extensions;
mod render;
mod render_dialogs;
mod render_extensions;
use bd_files::{
    archive::{
        self, ArchiveFormat, ArchiveListing, ConflictMode, CreatePlan, ExtractPlan, Progress,
        UpdatePlan,
    },
    bookmarks::{Bookmark, Store as BookmarkStore},
    catalog::{Entry, Kind},
    navigation::{Sort, Tab, Visit},
    operations::{BatchEffect, BatchPlan, BulkRenamePlan, Effect, Plan, Properties},
    preview::{self, ImageKind, Preview},
    trash::TrashPlan,
};
use bd_gui::{
    ModalScope, TextField,
    ui::{
        AppContext, Context, Entity, FocusHandle, Focusable, Image, ImageFormat, KeyDownEvent,
        Pixels, Point, ScrollStrategy, SharedString, UniformListScrollHandle, Window,
    },
};
use std::{
    ffi::OsStr,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicBool},
};

#[derive(Clone)]
pub(super) struct Clipboard {
    pub(super) effect: BatchEffect,
    pub(super) entries: Vec<Entry>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BulkMode {
    Replace,
    Prefix,
    Suffix,
    Numbered,
}

#[derive(Clone)]
pub(super) struct ContextMenu {
    pub(super) position: Point<Pixels>,
}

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
    Batch {
        plan: BatchPlan,
        entries: Vec<Entry>,
        destination: PathBuf,
    },
    Trash(TrashPlan),
    TrashBatch(Vec<TrashPlan>),
    Restore(bd_files::trash_restore::RestorePlan),
    Open(bd_files::associations::OpenPlan),
    Drive(bd_files::drives::DrivePlan),
    ArchiveExtract {
        plan: ExtractPlan,
        passphrase: Option<String>,
    },
    ArchiveCreate {
        plan: CreatePlan,
        passphrase: Option<String>,
    },
    ArchiveUpdate(UpdatePlan),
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
    ExtractArchive {
        listing: ArchiveListing,
        selected: Vec<String>,
        extract_here: bool,
        conflict: ConflictMode,
    },
    CreateArchive {
        sources: Vec<PathBuf>,
        parent: PathBuf,
        format: ArchiveFormat,
    },
    BulkRename {
        entries: Vec<Entry>,
        parent: PathBuf,
        mode: BulkMode,
        plan: BulkRenamePlan,
    },
    Properties(Properties),
}

pub struct FilesView {
    panes: [Pane; 2],
    active: usize,
    split: bool,
    preview_on: bool,
    header_menu: bd_gui::HeaderMenuState,
    filter_open: bool,
    next_id: u64,
    address: Entity<TextField>,
    filter: Entity<TextField>,
    name: Entity<TextField>,
    archive_dest: Entity<TextField>,
    archive_pass: Entity<TextField>,
    bulk_find: Entity<TextField>,
    bulk_replace: Entity<TextField>,
    focus: FocusHandle,
    modal: ModalScope,
    dialog: Option<Dialog>,
    dialog_error: Option<String>,
    context_menu: Option<ContextMenu>,
    clipboard: Option<Clipboard>,
    bookmark_store: Option<BookmarkStore>,
    bookmarks: Vec<Bookmark>,
    preview: PreviewView,
    preview_generation: u64,
    status: String,
    effect_busy: bool,
    progress: Arc<Mutex<Option<Progress>>>,
    cancel_flag: Option<Arc<AtomicBool>>,
    dialog_generation: u64,
    home: Option<PathBuf>,
}
impl FilesView {
    pub fn new(start: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let open_archive = start.is_file() && archive::is_archive_path(&start);
        let initial_dir = if open_archive {
            start
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/"))
        } else {
            start.clone()
        };
        let path = initial_dir.to_string_lossy().into_owned();
        let address = cx.new(|cx| {
            TextField::try_new("Location", "Absolute folder path", path, 16384, cx)
                .expect("valid location")
        });
        let filter = cx.new(|cx| {
            TextField::try_new("Filter", "Filter files…", "", 2048, cx).expect("valid filter")
        });
        let name = cx.new(|cx| {
            TextField::try_new("Name", "File or folder name…", "", 1024, cx).expect("valid name")
        });
        let archive_dest = cx.new(|cx| {
            TextField::try_new("Destination", "Absolute destination folder…", "", 16384, cx)
                .expect("valid archive dest")
        });
        let archive_pass = cx.new(|cx| {
            TextField::try_new("Password", "Optional password (never saved)…", "", 512, cx)
                .expect("valid archive pass")
        });
        let bulk_find = cx.new(|cx| {
            TextField::try_new("Find / Text", "Text, prefix, suffix or base…", "", 512, cx)
                .expect("valid bulk find")
        });
        let bulk_replace = cx.new(|cx| {
            TextField::try_new(
                "Replace / Start",
                "Replacement or start number…",
                "",
                512,
                cx,
            )
            .expect("valid bulk replace")
        });
        cx.observe(&bulk_find, |view, _, cx| view.refresh_bulk_rename(cx))
            .detach();
        cx.observe(&bulk_replace, |view, _, cx| view.refresh_bulk_rename(cx))
            .detach();
        cx.observe(&filter, |view, field, cx| {
            let text = field.read(cx).text().to_owned();
            if view.tab().filter != text {
                view.tab_mut().filter = text;
                view.tab_mut().rebuild();
                view.panes[view.active]
                    .scroll
                    .scroll_to_item(0, ScrollStrategy::Top);
                view.refresh_preview(cx);
                cx.notify();
            }
        })
        .detach();
        let bookmark_store = BookmarkStore::user();
        let bookmarks = bookmark_store
            .as_ref()
            .map(BookmarkStore::load)
            .unwrap_or_default();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut view = Self {
            panes: [
                Pane::new(Tab::new(1, initial_dir.clone())),
                Pane::new(Tab::new(2, initial_dir.clone())),
            ],
            active: 0,
            split: false,
            preview_on: false,
            header_menu: bd_gui::HeaderMenuState::default(),
            filter_open: false,
            next_id: 3,
            address,
            filter,
            name,
            archive_dest,
            archive_pass,
            bulk_find,
            bulk_replace,
            focus,
            modal: ModalScope::new(cx),
            dialog: None,
            dialog_error: None,
            context_menu: None,
            clipboard: None,
            bookmark_store,
            bookmarks,
            preview: PreviewView::Message("Select a file to preview".into()),
            preview_generation: 0,
            status: String::new(),
            effect_busy: false,
            progress: Arc::new(Mutex::new(None)),
            cancel_flag: None,
            dialog_generation: 0,
            home: std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute()),
        };
        if open_archive {
            view.open_archive_file(start, None, cx);
        } else {
            view.visit(0, initial_dir, Visit::Refresh, cx);
        }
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
                            .scroll_to_item(0, ScrollStrategy::Top);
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
        if self.tab_mut().archive_up() {
            self.panes[self.active]
                .scroll
                .scroll_to_item(0, ScrollStrategy::Top);
            self.sync_fields(cx);
            cx.notify();
            return;
        }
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
        self.select_click(pane, row, false, false, window, cx);
    }
    fn select_click(
        &mut self,
        pane: usize,
        row: usize,
        ctrl: bool,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.set_active(pane, cx);
        self.tab_mut().select_click(row, ctrl, shift);
        window.focus(&self.focus, cx);
        self.refresh_preview(cx);
        cx.notify();
    }
    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if self.tab().busy {
            return;
        }
        if let Some(arch) = &mut self.tab_mut().archive {
            if let Some(item) = arch.focused_item().cloned()
                && item.kind == Kind::Folder
            {
                let hidden = self.tab().hidden;
                let sort = self.tab().sort;
                self.tab_mut().filter.clear();
                if let Some(arch) = &mut self.tab_mut().archive {
                    arch.enter(item.virtual_path, "", hidden, sort);
                }
                self.panes[self.active]
                    .scroll
                    .scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
            return;
        }
        let Some(entry) = self.tab().selected().cloned() else {
            return;
        };
        match entry.kind {
            Kind::Folder | Kind::Link => self.visit(self.active, entry.path, Visit::Push, cx),
            Kind::File if archive::is_archive_path(&entry.path) => {
                self.open_archive_file(entry.path, None, cx)
            }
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
            .scroll_to_item(0, ScrollStrategy::Top);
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
            title: match effect {
                Effect::Rename => "Rename item",
                Effect::CreateFile => "New file",
                _ => "New folder",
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
        } else if *effect == Effect::CreateFile {
            Plan::create_file(parent, OsStr::new(name))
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
    fn transfer(&mut self, effect: BatchEffect, window: &mut Window, cx: &mut Context<Self>) {
        if self.effect_busy
            || !self.split
            || self.tab().busy
            || self.tab().in_archive()
            || self.panes[1 - self.active].tab().busy
        {
            return;
        }
        let entries = self.tab().selected_entries();
        if entries.is_empty() {
            return;
        }
        let dest = self.panes[1 - self.active].tab().path.clone();
        self.open_batch_review(effect, entries, dest, ConflictMode::Fail, window, cx);
    }
    fn trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.trash_selected(window, cx);
    }
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog_generation = self.dialog_generation.wrapping_add(1);
        if let Some(flag) = self.cancel_flag.take() {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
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
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_flag = Some(cancel.clone());
        let progress_slot = self.progress.clone();
        *progress_slot.lock().unwrap() = None;
        let updated_archive = match &review {
            Review::ArchiveUpdate(p) => Some(p.archive_path.clone()),
            _ => None,
        };
        let clear_clipboard = matches!(
            &review,
            Review::Batch {
                plan: BatchPlan {
                    effect: BatchEffect::Move,
                    ..
                },
                ..
            }
        );
        self.status = "Applying reviewed operation…".into();
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            match review {
                Review::File(p) => p
                    .execute()
                    .map(|p| format!("Completed: {}", p.display()))
                    .map_err(|e| e.to_string()),
                Review::Batch { plan, .. } => plan
                    .execute(&cancel, |p| {
                        *progress_slot.lock().unwrap() = Some(p);
                    })
                    .map(|s| {
                        format!(
                            "Transferred {} file(s), {} folder(s){}",
                            s.transferred_files,
                            s.transferred_dirs,
                            if s.skipped > 0 {
                                format!(" · {} skipped", s.skipped)
                            } else {
                                String::new()
                            }
                        )
                    })
                    .map_err(|e| e.to_string()),
                Review::Trash(p) => p
                    .execute()
                    .map(|p| format!("Moved to Trash: {}", p.display()))
                    .map_err(|e| e.to_string()),
                Review::TrashBatch(plans) => {
                    let mut moved = 0usize;
                    for p in plans {
                        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                            return Err(format!("Cancelled after moving {moved} item(s)"));
                        }
                        p.execute().map_err(|e| e.to_string())?;
                        moved += 1;
                    }
                    Ok(format!("Moved {moved} item(s) to Trash"))
                }
                Review::Restore(p) => p
                    .execute()
                    .map(|p| format!("Restored: {}", p.display()))
                    .map_err(|e| e.to_string()),
                Review::Open(p) => p.execute().map_err(|e| e.to_string()),
                Review::Drive(p) => p.execute().map_err(|e| e.to_string()),
                Review::ArchiveExtract { plan, passphrase } => plan
                    .execute(passphrase.as_deref(), &cancel, |p| {
                        *progress_slot.lock().unwrap() = Some(p);
                    })
                    .map(|s| {
                        format!(
                            "Extracted {} file(s) to {}{}",
                            s.extracted_files,
                            s.destination.display(),
                            if s.skipped_existing + s.skipped_unsafe > 0 {
                                format!(" · {} skipped", s.skipped_existing + s.skipped_unsafe)
                            } else {
                                String::new()
                            }
                        )
                    })
                    .map_err(|e| e.to_string()),
                Review::ArchiveCreate { plan, passphrase } => plan
                    .execute(passphrase.as_deref(), &cancel, |p| {
                        *progress_slot.lock().unwrap() = Some(p);
                    })
                    .map(|p| format!("Created archive: {}", p.display()))
                    .map_err(|e| e.to_string()),
                Review::ArchiveUpdate(plan) => plan
                    .execute(&cancel, |p| {
                        *progress_slot.lock().unwrap() = Some(p);
                    })
                    .map(|()| "Archive updated atomically".to_owned())
                    .map_err(|e| e.to_string()),
            }
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |v, cx| {
                v.effect_busy = false;
                v.cancel_flag = None;
                *v.progress.lock().unwrap() = None;
                if clear_clipboard && result.is_ok() {
                    v.clipboard = None;
                }
                v.status = match result {
                    Ok(message) => message,
                    Err(e) => format!("Operation failed: {e}"),
                };
                if let Some(arch_path) = updated_archive {
                    v.refresh_after_archive_update(arch_path, cx);
                } else {
                    v.visit(0, v.panes[0].tab().path.clone(), Visit::Refresh, cx);
                    if v.split {
                        v.visit(1, v.panes[1].tab().path.clone(), Visit::Refresh, cx)
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn dismiss_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_open = false;
        if !self.tab().filter.is_empty() {
            self.tab_mut().filter.clear();
            self.filter.update(cx, |f, cx| {
                let _ = f.set_text(String::new(), cx);
            });
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if window.default_prevented()
            || self.filter.read(cx).is_composing()
            || self.address.read(cx).is_composing()
        {
            return;
        }
        let k = &event.keystroke;
        let m = &k.modifiers;
        let address = self.address.read(cx).focus_handle(cx).is_focused(window);
        let filter = self.filter.read(cx).focus_handle(cx).is_focused(window);
        let in_text = address || filter;

        if k.key == "escape" {
            if self.context_menu.take().is_some() {
                window.focus(&self.focus, cx);
            } else if self.header_menu.is_expanded() {
                self.header_menu.dismiss();
                window.focus(&self.focus, cx);
            } else if self.filter_open {
                self.dismiss_filter(window, cx);
            } else if !self.tab().selected_entries().is_empty() {
                self.tab_mut().clear_selection();
                self.refresh_preview(cx);
            } else {
                return;
            }
        } else if m.control && m.shift && !m.alt && !m.platform && k.key.eq_ignore_ascii_case("n") {
            self.name_dialog(Effect::CreateFolder, window, cx);
        } else if m.control && !m.alt && !m.platform && !m.shift {
            match k.key.as_str() {
                "l" => window.focus(&self.address.read(cx).focus_handle(cx), cx),
                "f" => {
                    self.filter_open = true;
                    window.focus(&self.filter.read(cx).focus_handle(cx), cx);
                }
                "t" => self.new_tab(cx),
                "w" => self.close_tab(cx),
                "r" => self.history(Visit::Refresh, cx),
                "h" => self.toggle_hidden(cx),
                "n" if !in_text => self.name_dialog(Effect::CreateFile, window, cx),
                "a" if !in_text => {
                    self.tab_mut().select_all();
                    self.refresh_preview(cx);
                }
                "c" if !in_text => self.set_clipboard(BatchEffect::Copy, cx),
                "x" if !in_text => self.set_clipboard(BatchEffect::Move, cx),
                "v" if !in_text => self.paste_clipboard(window, cx),
                _ => return,
            }
        } else if m.alt && !m.control && !m.platform && !m.shift {
            match k.key.as_str() {
                "left" => self.history(Visit::Back, cx),
                "right" => self.history(Visit::Forward, cx),
                "up" => self.up(cx),
                "enter" if !in_text => self.open_properties(window, cx),
                _ => return,
            }
        } else if m.shift && !m.control && !m.alt && !m.platform && !in_text {
            match k.key.as_str() {
                "up" | "down" => {
                    if let Some(row) = self.tab_mut().step_extend(k.key == "down", true) {
                        self.panes[self.active]
                            .scroll
                            .scroll_to_item(row, ScrollStrategy::Nearest);
                        self.refresh_preview(cx);
                    }
                }
                _ => return,
            }
        } else if !(m.control || m.alt || m.shift || m.platform || m.function) {
            match k.key.as_str() {
                "enter" if address => self.go(cx),
                "enter" if filter || self.focus.is_focused(window) => self.open_selected(cx),
                "up" | "down" if filter || self.focus.is_focused(window) => {
                    if let Some(row) = self.tab_mut().step_extend(k.key == "down", false) {
                        self.panes[self.active]
                            .scroll
                            .scroll_to_item(row, ScrollStrategy::Nearest);
                        self.refresh_preview(cx);
                    }
                }
                "backspace" if !in_text => self.up(cx),
                "delete" if !in_text => self.trash_selected(window, cx),
                "f2" if !in_text => self.rename_or_bulk(window, cx),
                "f5" if !in_text => self.history(Visit::Refresh, cx),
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
