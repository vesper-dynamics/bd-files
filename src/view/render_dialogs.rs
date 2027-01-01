//! Dialog views for archive extraction/creation, bulk rename preview,
//! properties inspection, and right-click context menus.
use super::{BulkMode, ContextMenu, Dialog, FilesView, render::muted};
use bd_files::{
    archive::{ArchiveFormat, ConflictMode, is_archive_path},
    catalog::{Kind, bytes},
    operations::{BatchEffect, BulkRenamePlan, Effect, Properties},
};
use bd_gui::{
    ActionAvailability, ButtonVariant, Role, action_button, card, col, color, divider_h, row,
    section_label,
};
use bd_gui::{
    prelude::*,
    ui::{Context, Div, FontWeight, Stateful, Window, div, px},
};

fn avail(ok: bool) -> ActionAvailability {
    if ok {
        ActionAvailability::Ready
    } else {
        ActionAvailability::Disabled
    }
}

pub(super) fn extract_archive(view: &FilesView, cx: &mut Context<FilesView>) -> Div {
    let Some(Dialog::ExtractArchive {
        listing,
        selected,
        conflict,
        ..
    }) = &view.dialog
    else {
        return col();
    };
    let scope = if selected.is_empty() {
        format!(
            "All {} entries ({})",
            listing.entries.len(),
            bytes(listing.total_bytes)
        )
    } else {
        format!("{} selected item(s)", selected.len())
    };
    let encrypted = listing.encrypted;
    let conflict = *conflict;
    col()
        .gap_3()
        .child(muted(format!(
            "{} · {}",
            listing.archive_path.display(),
            listing.format_name
        )))
        .child(div().text_size(px(13.)).child(format!("Scope: {scope}")))
        .child(section_label("Destination folder"))
        .child(view.archive_dest.clone())
        .child(section_label("If destination exists"))
        .child(
            row().gap_1().children(
                [
                    ConflictMode::Fail,
                    ConflictMode::Skip,
                    ConflictMode::KeepBoth,
                ]
                .into_iter()
                .enumerate()
                .map(|(i, mode)| {
                    div().id(("extract-conflict", i)).child(action_button(
                        "mode",
                        mode.label(),
                        if conflict == mode {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        },
                        ActionAvailability::Ready,
                        cx.listener(move |v, _, _, cx| {
                            if let Some(Dialog::ExtractArchive {
                                conflict: current, ..
                            }) = &mut v.dialog
                            {
                                *current = mode;
                            }
                            cx.notify();
                        }),
                    ))
                }),
            ),
        )
        .when(encrypted, |d| {
            d.child(section_label("Archive password (never saved)"))
                .child(view.archive_pass.clone())
        })
        .child(
            row()
                .justify_end()
                .gap_2()
                .child(action_button(
                    "cancel-extract",
                    "Cancel",
                    ButtonVariant::Secondary,
                    ActionAvailability::Ready,
                    cx.listener(|v, _, w, cx| v.cancel(w, cx)),
                ))
                .child(action_button(
                    "review-extract",
                    "Review",
                    ButtonVariant::Primary,
                    ActionAvailability::Ready,
                    cx.listener(|v, _, _, cx| v.review_extract(cx)),
                )),
        )
}

pub(super) fn create_archive(view: &FilesView, cx: &mut Context<FilesView>) -> Div {
    let Some(Dialog::CreateArchive {
        sources,
        parent,
        format,
    }) = &view.dialog
    else {
        return col();
    };
    let format = *format;
    col()
        .gap_3()
        .child(muted(format!(
            "Compressing {} item(s) into {}",
            sources.len(),
            parent.display()
        )))
        .child(section_label("Archive name"))
        .child(view.name.clone())
        .child(section_label("Format"))
        .child(
            row()
                .flex_wrap()
                .gap_1()
                .children(ArchiveFormat::ALL.into_iter().enumerate().map(|(i, fmt)| {
                    div().id(("archive-fmt", i)).child(action_button(
                        "fmt",
                        fmt.label(),
                        if format == fmt {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        },
                        ActionAvailability::Ready,
                        cx.listener(move |v, _, _, cx| v.set_create_archive_format(fmt, cx)),
                    ))
                })),
        )
        .when(format.supports_encryption(), |d| {
            d.child(section_label(
                "Optional password (AES-256 ZIP, never saved)",
            ))
            .child(view.archive_pass.clone())
        })
        .child(
            row()
                .justify_end()
                .gap_2()
                .child(action_button(
                    "cancel-create-archive",
                    "Cancel",
                    ButtonVariant::Secondary,
                    ActionAvailability::Ready,
                    cx.listener(|v, _, w, cx| v.cancel(w, cx)),
                ))
                .child(action_button(
                    "review-create-archive",
                    "Review",
                    ButtonVariant::Primary,
                    ActionAvailability::Ready,
                    cx.listener(|v, _, _, cx| v.review_create_archive(cx)),
                )),
        )
}

pub(super) fn bulk_rename(
    view: &FilesView,
    mode: BulkMode,
    plan: &BulkRenamePlan,
    cx: &mut Context<FilesView>,
) -> Div {
    let modes = [
        (BulkMode::Replace, "Replace"),
        (BulkMode::Prefix, "Prefix"),
        (BulkMode::Suffix, "Suffix"),
        (BulkMode::Numbered, "Numbered"),
    ];
    let ready = plan.ready();
    col()
        .gap_2()
        .child(
            row()
                .gap_1()
                .children(modes.into_iter().enumerate().map(|(i, (m, label))| {
                    div().id(("bulk-mode", i)).child(action_button(
                        "mode",
                        label,
                        if mode == m {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        },
                        ActionAvailability::Ready,
                        cx.listener(move |v, _, _, cx| {
                            if let Some(Dialog::BulkRename { mode: cur, .. }) = &mut v.dialog {
                                *cur = m;
                            }
                            v.refresh_bulk_rename(cx);
                        }),
                    ))
                })),
        )
        .child(
            row()
                .gap_2()
                .child(div().flex_1().child(view.bulk_find.clone()))
                .when(
                    matches!(mode, BulkMode::Replace | BulkMode::Numbered),
                    |r| r.child(div().flex_1().child(view.bulk_replace.clone())),
                ),
        )
        .child(section_label("Preview"))
        .child(
            div()
                .id("bulk-preview")
                .max_h(px(220.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1()
                .children(plan.items.iter().enumerate().map(|(i, item)| {
                    row()
                        .id(("bulk-row", i))
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(color(Role::Raised))
                        .gap_2()
                        .child(div().flex_1().truncate().child(item.old_name.clone()))
                        .child(muted("→"))
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .text_color(if item.error.is_some() {
                                    color(Role::Error)
                                } else {
                                    color(Role::Accent)
                                })
                                .child(item.new_name.clone()),
                        )
                        .when_some(item.error.as_ref(), |r, err| {
                            r.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(color(Role::Error))
                                    .child(err.clone()),
                            )
                        })
                })),
        )
        .child(
            row()
                .justify_end()
                .gap_2()
                .child(action_button(
                    "cancel-bulk",
                    "Cancel",
                    ButtonVariant::Secondary,
                    ActionAvailability::Ready,
                    cx.listener(|v, _, w, cx| v.cancel(w, cx)),
                ))
                .child(action_button(
                    "apply-bulk",
                    "Apply rename",
                    ButtonVariant::Primary,
                    avail(ready),
                    cx.listener(|v, _, w, cx| v.apply_bulk_rename(w, cx)),
                )),
        )
}

pub(super) fn properties(props: &Properties, cx: &mut Context<FilesView>) -> Div {
    let size_line = if props.kind == Kind::Folder {
        format!(
            "{} · {} file(s), {} folder(s){}",
            bytes(props.size),
            props.child_files,
            props.child_dirs,
            if props.truncated { " (capped)" } else { "" }
        )
    } else {
        bytes(props.size)
    };
    col()
        .gap_2()
        .child(
            div()
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(props.name.clone()),
        )
        .child(muted(props.path.display().to_string()))
        .child(divider_h())
        .child(prop_row("Type", props.kind.label().into()))
        .child(prop_row("Size", size_line))
        .child(prop_row("Permissions", props.permissions.clone()))
        .when_some(props.symlink_target.as_ref(), |d, target| {
            d.child(prop_row("Link target", target.clone()))
        })
        .when_some(props.archive_format.as_ref(), |d, fmt| {
            d.child(prop_row("Archive", fmt.clone()))
        })
        .child(row().justify_end().child(action_button(
            "close-props",
            "Close",
            ButtonVariant::Primary,
            ActionAvailability::Ready,
            cx.listener(|v, _, w, cx| v.cancel(w, cx)),
        )))
}

fn prop_row(label: &'static str, value: String) -> Div {
    row()
        .gap_3()
        .child(
            div()
                .w(px(110.))
                .text_color(color(Role::Muted))
                .text_size(px(12.))
                .child(label),
        )
        .child(div().flex_1().text_size(px(13.)).child(value))
}

/// Anchored right-click context menu for folder items, empty space, and virtual archive entries.
pub(super) fn context_menu(
    view: &FilesView,
    menu: &ContextMenu,
    window: &Window,
    cx: &mut Context<FilesView>,
) -> Stateful<Div> {
    let vp = window.viewport_size();
    let x = f32::from(menu.position.x).clamp(8., (f32::from(vp.width) - 236.).max(8.));
    let y = f32::from(menu.position.y).clamp(
        bd_gui::HEADER_HEIGHT + 4.,
        (f32::from(vp.height) - 340.).max(bd_gui::HEADER_HEIGHT + 4.),
    );
    let ghost = ButtonVariant::Ghost;
    let ready = !view.tab().busy && !view.effect_busy;
    let dismiss = |v: &mut FilesView, cx: &mut Context<FilesView>| {
        v.context_menu = None;
        cx.notify();
    };

    let mut box_el = card()
        .id("files-context-menu")
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(228.))
        .occlude()
        .shadow_lg()
        .p_2()
        .flex()
        .flex_col()
        .gap_1();

    if let Some(arch) = &view.tab().archive {
        let has_sel = !arch.selected.is_empty();
        let writable = arch.listing.writable_format.is_some() && !arch.listing.encrypted;
        box_el = box_el
            .child(action_button(
                "ctx-arch-extract-here",
                if has_sel {
                    "Extract selected here…"
                } else {
                    "Extract all here…"
                },
                ghost,
                avail(ready),
                cx.listener(move |v, _, w, cx| {
                    dismiss(v, cx);
                    v.start_extract(true, w, cx);
                }),
            ))
            .child(action_button(
                "ctx-arch-extract-to",
                "Extract to…",
                ghost,
                avail(ready),
                cx.listener(move |v, _, w, cx| {
                    dismiss(v, cx);
                    v.start_extract(false, w, cx);
                }),
            ))
            .child(action_button(
                "ctx-arch-test",
                "Test integrity",
                ghost,
                avail(ready),
                cx.listener(move |v, _, _, cx| {
                    dismiss(v, cx);
                    v.test_archive_integrity(None, cx);
                }),
            ))
            .when(writable && view.clipboard.is_some(), |d| {
                d.child(action_button(
                    "ctx-arch-add",
                    "Add copied files here…",
                    ghost,
                    avail(ready),
                    cx.listener(move |v, _, w, cx| {
                        dismiss(v, cx);
                        v.add_clipboard_to_archive(w, cx);
                    }),
                ))
            })
            .when(writable && has_sel, |d| {
                d.child(action_button(
                    "ctx-arch-remove",
                    "Remove from archive…",
                    ghost,
                    avail(ready),
                    cx.listener(move |v, _, w, cx| {
                        dismiss(v, cx);
                        v.remove_selected_from_archive(w, cx);
                    }),
                ))
            });
        return box_el;
    }

    let entries = view.tab().selected_entries();
    let count = entries.len();
    let single = (count == 1).then(|| &entries[0]);
    let is_archive = single.is_some_and(|e| e.kind == Kind::File && is_archive_path(&e.path));

    if count > 0 {
        box_el = box_el
            .when(single.is_some(), |d| {
                d.child(action_button(
                    "ctx-open",
                    if is_archive { "Open archive" } else { "Open" },
                    ghost,
                    avail(ready),
                    cx.listener(move |v, _, _, cx| {
                        dismiss(v, cx);
                        v.open_selected(cx);
                    }),
                ))
            })
            .when(single.is_some_and(|e| e.kind == Kind::Folder), |d| {
                let target_dir = single.map(|e| e.path.clone());
                d.child(action_button(
                    "ctx-open-terminal",
                    "Open Terminal Here",
                    ghost,
                    avail(ready),
                    cx.listener(move |v, _, _, cx| {
                        dismiss(v, cx);
                        let dir = target_dir.clone().unwrap_or_else(|| v.tab().path.clone());
                        v.open_terminal_here(dir, cx);
                    }),
                ))
            })
            .when(single.is_some_and(|e| e.kind == Kind::File), |d| {
                d.child(action_button(
                    "ctx-open-with",
                    "Open with…",
                    ghost,
                    avail(ready),
                    cx.listener(move |v, _, w, cx| {
                        dismiss(v, cx);
                        v.open_with(w, cx);
                    }),
                ))
            })
            .when(is_archive, |d| {
                d.child(divider_h())
                    .child(action_button(
                        "ctx-extract-here",
                        "Extract here…",
                        ghost,
                        avail(ready),
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, cx);
                            v.start_extract(true, w, cx);
                        }),
                    ))
                    .child(action_button(
                        "ctx-extract-to",
                        "Extract to…",
                        ghost,
                        avail(ready),
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, cx);
                            v.start_extract(false, w, cx);
                        }),
                    ))
                    .child(action_button(
                        "ctx-test-archive",
                        "Test archive integrity",
                        ghost,
                        avail(ready),
                        cx.listener(move |v, _, _, cx| {
                            dismiss(v, cx);
                            v.test_archive_integrity(None, cx);
                        }),
                    ))
            })
            .child(divider_h())
            .child(action_button(
                "ctx-copy",
                "Copy",
                ghost,
                avail(ready),
                cx.listener(move |v, _, _, cx| {
                    dismiss(v, cx);
                    v.set_clipboard(BatchEffect::Copy, cx);
                }),
            ))
            .child(action_button(
                "ctx-cut",
                "Cut",
                ghost,
                avail(ready),
                cx.listener(move |v, _, _, cx| {
                    dismiss(v, cx);
                    v.set_clipboard(BatchEffect::Move, cx);
                }),
            ))
            .child(action_button(
                "ctx-compress",
                "Compress to archive…",
                ghost,
                avail(ready),
                cx.listener(move |v, _, w, cx| {
                    dismiss(v, cx);
                    v.open_create_archive(w, cx);
                }),
            ))
            .child(action_button(
                "ctx-rename",
                if count > 1 {
                    "Bulk rename…"
                } else {
                    "Rename"
                },
                ghost,
                avail(ready),
                cx.listener(move |v, _, w, cx| {
                    dismiss(v, cx);
                    v.rename_or_bulk(w, cx);
                }),
            ))
            .child(action_button(
                "ctx-trash",
                "Move to Trash",
                ghost,
                avail(ready),
                cx.listener(move |v, _, w, cx| {
                    dismiss(v, cx);
                    v.trash_selected(w, cx);
                }),
            ))
            .child(divider_h())
            .child(action_button(
                "ctx-props",
                "Properties",
                ghost,
                avail(ready),
                cx.listener(move |v, _, w, cx| {
                    dismiss(v, cx);
                    v.open_properties(w, cx);
                }),
            ));
    } else {
        box_el = box_el
            .when(view.clipboard.is_some(), |d| {
                d.child(action_button(
                    "ctx-paste",
                    "Paste here…",
                    ghost,
                    avail(ready),
                    cx.listener(move |v, _, w, cx| {
                        dismiss(v, cx);
                        v.paste_clipboard(w, cx);
                    }),
                ))
                .child(divider_h())
            })
            .child(action_button(
                "ctx-new-folder",
                "New folder…",
                ghost,
                avail(ready),
                cx.listener(move |v, _, w, cx| {
                    dismiss(v, cx);
                    v.name_dialog(Effect::CreateFolder, w, cx);
                }),
            ))
            .child(action_button(
                "ctx-new-file",
                "New file…",
                ghost,
                avail(ready),
                cx.listener(move |v, _, w, cx| {
                    dismiss(v, cx);
                    v.name_dialog(Effect::CreateFile, w, cx);
                }),
            ))
            .child(action_button(
                "ctx-bookmark",
                "Bookmark this folder",
                ghost,
                avail(ready),
                cx.listener(move |v, _, _, cx| {
                    dismiss(v, cx);
                    v.toggle_bookmark_current(cx);
                }),
            ))
            .child(action_button(
                "ctx-folder-props",
                "Folder properties",
                ghost,
                avail(ready),
                cx.listener(move |v, _, w, cx| {
                    dismiss(v, cx);
                    v.open_properties(w, cx);
                }),
            ));
    }
    box_el
}
