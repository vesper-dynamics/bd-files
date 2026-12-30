//! Archive UI workflows: read-only virtual browsing, password prompts (never
//! persisted), Extract Here / Extract To, Create Archive, atomic Add/Remove
//! rewrite, and integrity verification — all executed off the UI thread.
use super::{Dialog, FilesView, Review};
use bd_files::{
    archive::{
        self, ArchiveFormat, ArchiveListing, ConflictMode, CreatePlan, ExtractPlan, UpdatePlan,
    },
    navigation::Visit,
};
use gpui::{Context, Focusable, Window};
use std::{
    ffi::OsStr,
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

impl FilesView {
    /// Open an archive directly in the active tab as a read-only virtual folder.
    pub(super) fn open_archive_file(
        &mut self,
        path: PathBuf,
        passphrase: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let pane = self.active;
        let id = self.panes[pane].tab().id;
        let generation = self.panes[pane].tab_mut().begin();
        let task = cx
            .background_executor()
            .spawn(async move { archive::inspect(&path, passphrase.as_deref()) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |v, cx| {
                if let Some(tab) = v.panes[pane].tabs.iter_mut().find(|t| t.id == id) {
                    if tab.generation != generation {
                        return;
                    }
                    tab.busy = false;
                    match result {
                        Ok(listing) => {
                            let label = listing
                                .archive_path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "Archive".into());
                            let count = listing.entries.len();
                            let enc = if listing.encrypted {
                                " · encrypted"
                            } else {
                                ""
                            };
                            let uns = if listing.unsafe_skipped > 0 {
                                format!(" · {} unsafe skipped", listing.unsafe_skipped)
                            } else {
                                String::new()
                            };
                            tab.enter_archive(listing);
                            v.status = format!("Opened {label} ({count} entries{enc}{uns})");
                            v.panes[pane]
                                .scroll
                                .scroll_to_item(0, gpui::ScrollStrategy::Top);
                            v.sync_fields(cx);
                        }
                        Err(e) => {
                            v.status = format!("Could not open archive: {e}");
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Resolve the active archive listing (either currently open virtual archive,
    /// or inspect the single selected archive file asynchronously).
    fn active_archive_target(&self) -> Option<(PathBuf, Option<ArchiveListing>, Vec<String>)> {
        if let Some(arch) = &self.tab().archive {
            return Some((
                arch.listing.archive_path.clone(),
                Some(arch.listing.clone()),
                arch.selected_paths(),
            ));
        }
        let entry = self.tab().selected()?;
        if entry.kind == bd_files::catalog::Kind::File && archive::is_archive_path(&entry.path) {
            return Some((entry.path.clone(), None, Vec::new()));
        }
        None
    }

    /// Open the Extract Here or Extract To dialog (inspecting first if not already open).
    pub(super) fn start_extract(
        &mut self,
        extract_here: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.effect_busy || self.tab().busy {
            return;
        }
        let Some((archive_path, existing, selected)) = self.active_archive_target() else {
            return;
        };
        if let Some(listing) = existing {
            self.open_extract_dialog(listing, selected, extract_here, window, cx);
            return;
        }
        self.dialog_generation = self.dialog_generation.wrapping_add(1);
        let generation = self.dialog_generation;
        self.dialog = Some(Dialog::Loading("Inspecting archive…"));
        self.dialog_error = None;
        self.modal.open(window, cx);
        let task = cx
            .background_executor()
            .spawn(async move { archive::inspect(&archive_path, None) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |v, cx| {
                if v.dialog_generation != generation {
                    return;
                }
                match result {
                    Ok(listing) => {
                        let default_dest = if extract_here {
                            listing
                                .archive_path
                                .parent()
                                .map(|p| p.join(archive::archive_stem(&listing.archive_path)))
                                .unwrap_or_else(|| v.tab().path.clone())
                        } else {
                            v.tab().path.clone()
                        };
                        v.archive_dest.update(cx, |f, cx| {
                            let _ = f.set_text(default_dest.to_string_lossy().into_owned(), cx);
                        });
                        v.archive_pass.update(cx, |f, cx| {
                            let _ = f.set_text(String::new(), cx);
                        });
                        v.dialog = Some(Dialog::ExtractArchive {
                            listing,
                            selected,
                            extract_here,
                            conflict: ConflictMode::Fail,
                        });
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

    fn open_extract_dialog(
        &mut self,
        listing: ArchiveListing,
        selected: Vec<String>,
        extract_here: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let default_dest = if extract_here {
            listing
                .archive_path
                .parent()
                .map(|p| p.join(archive::archive_stem(&listing.archive_path)))
                .unwrap_or_else(|| self.tab().path.clone())
        } else {
            self.tab().path.clone()
        };
        self.archive_dest.update(cx, |f, cx| {
            let _ = f.set_text(default_dest.to_string_lossy().into_owned(), cx);
        });
        self.archive_pass.update(cx, |f, cx| {
            let _ = f.set_text(String::new(), cx);
        });
        self.dialog = Some(Dialog::ExtractArchive {
            listing,
            selected,
            extract_here,
            conflict: ConflictMode::Fail,
        });
        self.dialog_error = None;
        self.modal.open(window, cx);
        window.focus(&self.archive_dest.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn review_extract(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::ExtractArchive {
            listing,
            selected,
            extract_here,
            conflict,
        }) = &self.dialog
        else {
            return;
        };
        let dest_text = self.archive_dest.read(cx).text().trim().to_owned();
        let dest = PathBuf::from(&dest_text);
        let plan = if *extract_here && dest_text.is_empty() {
            ExtractPlan::extract_here(listing, selected.clone(), *conflict)
        } else if !dest.is_absolute() {
            Err(std::io::Error::other("Enter an absolute destination path"))
        } else {
            ExtractPlan::extract_to(listing, dest, selected.clone(), *conflict)
        };
        let pass = self.archive_pass.read(cx).text().to_owned();
        let passphrase = (!pass.is_empty()).then_some(pass);
        match plan {
            Ok(plan) => {
                self.dialog = Some(Dialog::Review(Review::ArchiveExtract { plan, passphrase }));
                self.dialog_error = None;
            }
            Err(e) => self.dialog_error = Some(e.to_string()),
        }
        cx.notify();
    }

    /// Open the Create Archive dialog for the currently selected files/folders.
    pub(super) fn open_create_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.effect_busy || self.tab().busy || self.tab().in_archive() {
            return;
        }
        let entries = self.tab().selected_entries();
        if entries.is_empty() {
            self.status = "Select one or more files or folders to compress".into();
            cx.notify();
            return;
        }
        let stem = if entries.len() == 1 {
            entries[0].display()
        } else {
            self.tab()
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "archive".into())
        };
        let format = ArchiveFormat::Zip;
        self.name.update(cx, |f, cx| {
            let _ = f.set_text(format!("{stem}{}", format.extension()), cx);
        });
        self.archive_pass.update(cx, |f, cx| {
            let _ = f.set_text(String::new(), cx);
        });
        self.dialog = Some(Dialog::CreateArchive {
            sources: entries.into_iter().map(|e| e.path).collect(),
            parent: self.tab().path.clone(),
            format,
        });
        self.dialog_error = None;
        self.modal.open(window, cx);
        window.focus(&self.name.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn set_create_archive_format(
        &mut self,
        format: ArchiveFormat,
        cx: &mut Context<Self>,
    ) {
        let Some(Dialog::CreateArchive {
            format: current, ..
        }) = &mut self.dialog
        else {
            return;
        };
        let old_ext = current.extension();
        *current = format;
        let current_name = self.name.read(cx).text().to_owned();
        let base = current_name.strip_suffix(old_ext).unwrap_or(&current_name);
        let updated = format!("{base}{}", format.extension());
        self.name.update(cx, |f, cx| {
            let _ = f.set_text(updated, cx);
        });
        cx.notify();
    }

    pub(super) fn review_create_archive(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::CreateArchive {
            sources,
            parent,
            format,
        }) = &self.dialog
        else {
            return;
        };
        let name = self.name.read(cx).text().to_owned();
        let pass = self.archive_pass.read(cx).text().to_owned();
        let passphrase = (format.supports_encryption() && !pass.is_empty()).then_some(pass);
        match CreatePlan::prepare(sources.clone(), parent, OsStr::new(&name), *format) {
            Ok(plan) => {
                self.dialog = Some(Dialog::Review(Review::ArchiveCreate { plan, passphrase }));
                self.dialog_error = None;
            }
            Err(e) => self.dialog_error = Some(e.to_string()),
        }
        cx.notify();
    }

    /// Run a read-only archive integrity test off the UI thread with progress & cancellation.
    pub(super) fn test_archive_integrity(
        &mut self,
        passphrase: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.effect_busy {
            return;
        }
        let Some((archive_path, _, _)) = self.active_archive_target() else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_flag = Some(cancel.clone());
        self.effect_busy = true;
        self.status = "Testing archive integrity…".into();
        let progress_slot = self.progress.clone();
        *progress_slot.lock().unwrap() = None;
        cx.notify();

        let task = cx.background_executor().spawn(async move {
            archive::test_integrity(&archive_path, passphrase.as_deref(), &cancel, |p| {
                *progress_slot.lock().unwrap() = Some(p);
            })
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |v, cx| {
                v.effect_busy = false;
                v.cancel_flag = None;
                *v.progress.lock().unwrap() = None;
                v.status = match result {
                    Ok(r) => format!(
                        "Integrity OK ({}): {} entries, {}{}",
                        r.format_name,
                        r.verified_entries,
                        bd_files::catalog::bytes(r.verified_bytes),
                        if r.unsafe_skipped_msg() {
                            format!(" · {} unsafe skipped", r.unsafe_entries)
                        } else {
                            String::new()
                        }
                    ),
                    Err(e) => format!("Integrity test failed: {e}"),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Prepare a reviewed atomic archive rewrite removing the selected virtual entries.
    pub(super) fn remove_selected_from_archive(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.effect_busy {
            return;
        }
        let Some(arch) = &self.tab().archive else {
            return;
        };
        let selected = arch.selected_paths();
        if selected.is_empty() {
            return;
        }
        match UpdatePlan::prepare(&arch.listing, selected, Vec::new(), arch.inner.clone()) {
            Ok(plan) => {
                self.dialog = Some(Dialog::Review(Review::ArchiveUpdate(plan)));
                self.dialog_error = None;
                self.modal.open(window, cx);
            }
            Err(e) => self.status = e.to_string(),
        }
        cx.notify();
    }

    /// Prepare a reviewed atomic archive rewrite adding copied clipboard items into the open archive.
    pub(super) fn add_clipboard_to_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.effect_busy {
            return;
        }
        let Some(arch) = &self.tab().archive else {
            return;
        };
        let Some(clip) = &self.clipboard else {
            self.status = "Copy files first to add them to this archive".into();
            cx.notify();
            return;
        };
        let sources: Vec<PathBuf> = clip.entries.iter().map(|e| e.path.clone()).collect();
        match UpdatePlan::prepare(&arch.listing, Vec::new(), sources, arch.inner.clone()) {
            Ok(plan) => {
                self.dialog = Some(Dialog::Review(Review::ArchiveUpdate(plan)));
                self.dialog_error = None;
                self.modal.open(window, cx);
            }
            Err(e) => self.status = e.to_string(),
        }
        cx.notify();
    }

    /// Refresh open archive listing after an atomic update completes.
    pub(super) fn refresh_after_archive_update(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self
            .tab()
            .archive
            .as_ref()
            .is_some_and(|a| a.listing.archive_path == path)
        {
            self.open_archive_file(path, None, cx);
        } else {
            self.visit(0, self.panes[0].tab().path.clone(), Visit::Refresh, cx);
        }
    }
}

trait ReportExt {
    fn unsafe_skipped_msg(&self) -> bool;
}
impl ReportExt for archive::IntegrityReport {
    fn unsafe_skipped_msg(&self) -> bool {
        self.unsafe_entries > 0
    }
}
