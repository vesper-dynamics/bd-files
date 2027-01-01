//! Daily-driver file actions: clipboard copy/cut/paste, multi-item Trash,
//! drag-and-drop transfer review, bulk rename with live preview, properties
//! inspection, and Places bookmarks.
use super::{Clipboard, Dialog, FilesView, Review};
use bd_files::{
    archive::ConflictMode,
    catalog::Entry,
    operations::{
        BatchEffect, BatchPlan, BulkRenamePlan, BulkRenameRule, Effect, inspect_properties,
    },
    trash::{self, TrashPlan},
};
use bd_gui::ui::{Context, Focusable, Window};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

impl FilesView {
    /// Store selected entries in the internal file clipboard for Copy or Cut.
    pub(super) fn set_clipboard(&mut self, effect: BatchEffect, cx: &mut Context<Self>) {
        if self.tab().in_archive() {
            return;
        }
        let entries = self.tab().selected_entries();
        if entries.is_empty() {
            return;
        }
        let count = entries.len();
        self.clipboard = Some(Clipboard { effect, entries });
        self.status = match effect {
            BatchEffect::Copy => format!("Copied {count} item(s) — press Ctrl+V to review paste"),
            BatchEffect::Move => format!("Cut {count} item(s) — press Ctrl+V to review move"),
        };
        cx.notify();
    }

    /// Open a reviewed batch paste into the active folder (or add to open archive).
    pub(super) fn paste_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.effect_busy || self.tab().busy {
            return;
        }
        if self.tab().in_archive() {
            self.add_clipboard_to_archive(window, cx);
            return;
        }
        let Some(clip) = self.clipboard.clone() else {
            return;
        };
        self.open_batch_review(
            clip.effect,
            clip.entries,
            self.tab().path.clone(),
            ConflictMode::Fail,
            window,
            cx,
        );
    }

    /// Open a reviewed batch transfer (for Paste, Split transfer, or Drag-and-Drop).
    pub(super) fn open_batch_review(
        &mut self,
        effect: BatchEffect,
        entries: Vec<Entry>,
        destination: PathBuf,
        conflict: ConflictMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.effect_busy || entries.is_empty() {
            return;
        }
        match BatchPlan::prepare(effect, &entries, &destination, conflict) {
            Ok(plan) => {
                self.dialog = Some(Dialog::Review(Review::Batch {
                    plan,
                    entries,
                    destination,
                }));
                self.dialog_error = None;
                self.modal.open(window, cx);
            }
            Err(e) => {
                // If Fail mode hit a conflict, still open the review dialog in Skip/KeepBoth-selectable
                // error state or switch to KeepBoth? Better: open BatchConflict dialog so the user
                // can explicitly choose Skip or Keep Both without silent overwrite!
                if e.kind() == std::io::ErrorKind::AlreadyExists
                    && let Ok(plan) =
                        BatchPlan::prepare(effect, &entries, &destination, ConflictMode::KeepBoth)
                {
                    self.dialog = Some(Dialog::Review(Review::Batch {
                        plan,
                        entries,
                        destination,
                    }));
                    self.dialog_error = Some(
                        "One or more items already exist at destination. Review conflict policy before applying."
                            .into(),
                    );
                    self.modal.open(window, cx);
                    cx.notify();
                    return;
                }
                self.status = e.to_string();
            }
        }
        cx.notify();
    }

    /// Re-prepare an open batch review with a newly chosen conflict policy.
    pub(super) fn set_batch_conflict(&mut self, conflict: ConflictMode, cx: &mut Context<Self>) {
        let Some(Dialog::Review(Review::Batch {
            plan,
            entries,
            destination,
        })) = &self.dialog
        else {
            return;
        };
        let effect = plan.effect;
        let entries = entries.clone();
        let destination = destination.clone();
        match BatchPlan::prepare(effect, &entries, &destination, conflict) {
            Ok(next_plan) => {
                self.dialog = Some(Dialog::Review(Review::Batch {
                    plan: next_plan,
                    entries,
                    destination,
                }));
                self.dialog_error = None;
            }
            Err(e) => self.dialog_error = Some(e.to_string()),
        }
        cx.notify();
    }

    /// Review moving one or more selected items to the private home Trash.
    pub(super) fn trash_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.effect_busy || self.tab().busy || self.tab().in_archive() {
            return;
        }
        let entries = self.tab().selected_entries();
        if entries.is_empty() {
            return;
        }
        let Some(data) = trash::user_data() else {
            self.status = "No XDG data directory".into();
            cx.notify();
            return;
        };
        if entries.len() == 1 {
            match TrashPlan::prepare(&entries[0], &data) {
                Ok(plan) => {
                    self.dialog = Some(Dialog::Review(Review::Trash(plan)));
                    self.dialog_error = None;
                    self.modal.open(window, cx);
                }
                Err(e) => self.status = e.to_string(),
            }
        } else {
            let mut plans = Vec::with_capacity(entries.len());
            for entry in &entries {
                match TrashPlan::prepare(entry, &data) {
                    Ok(p) => plans.push(p),
                    Err(e) => {
                        self.status = e.to_string();
                        cx.notify();
                        return;
                    }
                }
            }
            self.dialog = Some(Dialog::Review(Review::TrashBatch(plans)));
            self.dialog_error = None;
            self.modal.open(window, cx);
        }
        cx.notify();
    }

    /// F2 smart rename: opens single-item rename for 1 item, or Bulk Rename with preview for 2+ items.
    pub(super) fn rename_or_bulk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.effect_busy || self.tab().busy || self.tab().in_archive() {
            return;
        }
        let entries = self.tab().selected_entries();
        if entries.len() >= 2 {
            self.open_bulk_rename(entries, window, cx);
        } else if entries.len() == 1 {
            self.name_dialog(Effect::Rename, window, cx);
        }
    }

    pub(super) fn open_bulk_rename(
        &mut self,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = self.tab().path.clone();
        self.bulk_find.update(cx, |f, cx| {
            let _ = f.set_text(String::new(), cx);
        });
        self.bulk_replace.update(cx, |f, cx| {
            let _ = f.set_text(String::new(), cx);
        });
        let mode = super::BulkMode::Replace;
        let rule = BulkRenameRule::Replace {
            find: String::new(),
            replace: String::new(),
        };
        match BulkRenamePlan::preview(&parent, &entries, &rule) {
            Ok(plan) => {
                self.dialog = Some(Dialog::BulkRename {
                    entries,
                    parent,
                    mode,
                    plan,
                });
                self.dialog_error = None;
                self.modal.open(window, cx);
                window.focus(&self.bulk_find.read(cx).focus_handle(cx), cx);
            }
            Err(e) => self.status = e.to_string(),
        }
        cx.notify();
    }

    pub(super) fn refresh_bulk_rename(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::BulkRename {
            entries,
            parent,
            mode,
            plan,
        }) = &mut self.dialog
        else {
            return;
        };
        let a = self.bulk_find.read(cx).text().to_owned();
        let b = self.bulk_replace.read(cx).text().to_owned();
        let rule = match *mode {
            super::BulkMode::Replace => BulkRenameRule::Replace {
                find: a,
                replace: b,
            },
            super::BulkMode::Prefix => BulkRenameRule::Prefix(a),
            super::BulkMode::Suffix => BulkRenameRule::Suffix(a),
            super::BulkMode::Numbered => BulkRenameRule::Numbered {
                base: if a.is_empty() { "item".into() } else { a },
                start: b.parse::<usize>().unwrap_or(1),
            },
        };
        match BulkRenamePlan::preview(parent, entries, &rule) {
            Ok(next) => {
                *plan = next;
                self.dialog_error = None;
            }
            Err(e) => self.dialog_error = Some(e.to_string()),
        }
        cx.notify();
    }

    pub(super) fn apply_bulk_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::BulkRename { plan, .. }) = self.dialog.take() else {
            return;
        };
        if !plan.ready() {
            self.dialog_error = Some("Enter a valid rename rule without conflicts".into());
            cx.notify();
            return;
        }
        self.modal.close(window, cx);
        self.effect_busy = true;
        self.status = "Applying bulk rename…".into();
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { plan.execute() });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |v, cx| {
                v.effect_busy = false;
                v.status = match result {
                    Ok(n) => format!("Renamed {n} item(s)"),
                    Err(e) => format!("Bulk rename failed: {e}"),
                };
                v.visit(
                    0,
                    v.panes[0].tab().path.clone(),
                    bd_files::navigation::Visit::Refresh,
                    cx,
                );
                if v.split {
                    v.visit(
                        1,
                        v.panes[1].tab().path.clone(),
                        bd_files::navigation::Visit::Refresh,
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Inspect real properties for the selected entry (or current folder if none selected).
    pub(super) fn open_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab().in_archive() {
            return;
        }
        let target = self
            .tab()
            .selected()
            .map(|e| e.path.clone())
            .unwrap_or_else(|| self.tab().path.clone());
        self.dialog_generation = self.dialog_generation.wrapping_add(1);
        let generation = self.dialog_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_flag = Some(cancel.clone());
        self.dialog = Some(Dialog::Loading("Inspecting properties…"));
        self.dialog_error = None;
        self.modal.open(window, cx);
        let task = cx
            .background_executor()
            .spawn(async move { inspect_properties(&target, &cancel) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |v, cx| {
                if v.dialog_generation != generation {
                    return;
                }
                v.cancel_flag = None;
                match result {
                    Ok(props) => {
                        v.dialog = Some(Dialog::Properties(props));
                        v.dialog_error = None;
                    }
                    Err(e) => v.dialog_error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Bookmark or unbookmark the current folder in Places.
    pub(super) fn toggle_bookmark_current(&mut self, cx: &mut Context<Self>) {
        if self.tab().in_archive() {
            return;
        }
        let Some(store) = &self.bookmark_store else {
            return;
        };
        let path = self.tab().path.clone();
        let exists = self.bookmarks.iter().any(|b| b.path == path);
        let result = if exists {
            store.remove(&path)
        } else {
            store.add(&path)
        };
        match result {
            Ok(list) => {
                self.bookmarks = list;
                self.status = if exists {
                    "Removed folder bookmark".into()
                } else {
                    "Bookmarked folder in Places".into()
                };
            }
            Err(e) => self.status = format!("Bookmark error: {e}"),
        }
        cx.notify();
    }

    pub(super) fn remove_bookmark(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        if let Some(store) = &self.bookmark_store
            && let Ok(list) = store.remove(path)
        {
            self.bookmarks = list;
            cx.notify();
        }
    }

    /// Cancel an active background operation (extraction, compression, copy, integrity test).
    pub(super) fn cancel_active_operation(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = &self.cancel_flag {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
            self.status = "Cancelling…".into();
            cx.notify();
        }
    }
}
