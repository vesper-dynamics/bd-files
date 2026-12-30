//! Shared Baby Dragon controls, responsive split panes, virtual archive rows,
//! drag-and-drop, and contextual menus.
use super::{ContextMenu, Dialog, FilesView, PreviewView, Review};
use bd_files::{
    archive::{ConflictMode, is_archive_path},
    catalog::{Entry, Kind, bytes},
    navigation::{Sort, Visit},
    operations::{BatchEffect, Effect},
};
use bd_gui::{
    ActionAvailability, ButtonVariant, Icon, Role, action_button, button_variant, col, color,
    divider_h, divider_v, drag_spacer, header_menu_dropdown, header_menu_group_button, icon_button,
    icon_view, keyboard_group, progress_bar, resize_grips, row, section_label, titlebar_shell,
};
use gpui::{
    AnyElement, Context, Div, IntoElement, MouseButton, SharedString, Window, div, prelude::*, px,
};

#[derive(Clone)]
struct FileDrag {
    entries: Vec<Entry>,
    label: String,
}

struct FileDragPreview(String);
impl gpui::Render for FileDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(color(Role::Accent))
            .bg(color(Role::Panel))
            .text_color(color(Role::Body))
            .child(self.0.clone())
    }
}

fn available(ok: bool) -> ActionAvailability {
    if ok {
        ActionAvailability::Ready
    } else {
        ActionAvailability::Disabled
    }
}
pub(super) fn muted(text: impl Into<SharedString>) -> Div {
    div()
        .text_color(color(Role::Muted))
        .text_size(px(12.))
        .child(text.into())
}

impl FilesView {
    fn chrome(&self, window: &Window, cx: &mut Context<Self>, navigation: bool) -> Div {
        let client = matches!(
            window.window_decorations(),
            gpui::Decorations::Client { .. }
        );
        let menu_expanded = self.header_menu.is_expanded() && !self.modal.is_open();
        let brand = row()
            .h_full()
            .px_1()
            .gap_1()
            .flex_none()
            .child(icon_view(Icon::Files, 18., Role::Accent))
            .when(!navigation && !menu_expanded, |d| d.child("Files"))
            .when(client, |d| {
                d.on_mouse_down(gpui::MouseButton::Left, |e, w, _| {
                    if e.click_count == 2 {
                        w.zoom_window()
                    } else {
                        w.start_window_move()
                    }
                })
                .on_mouse_down(gpui::MouseButton::Right, |e, w, _| {
                    w.show_window_menu(e.position)
                })
            });
        titlebar_shell()
            .when(
                client && !window.is_maximized() && !window.is_fullscreen(),
                |d| d.rounded_t_xl(),
            )
            .when(!self.modal.is_open(), |d| d.child(self.more_button(cx)))
            .when(menu_expanded, |d| d.child(self.header_menu_bar(cx)))
            .when(!menu_expanded, |d| d.child(brand))
            .when(navigation, |d| d.child(self.navigation(cx)))
            .child(drag_spacer(client).min_w(px(72.)))
            .when(client, |d| {
                d.child(bd_gui::header_window_buttons(window, |_, w, _| {
                    w.remove_window()
                }))
            })
    }
    fn more_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        icon_button("more", Icon::Menu, "Menu", self.header_menu.is_expanded()).on_click(
            cx.listener(|v, _, w, cx| {
                v.header_menu.toggle();
                if !v.header_menu.is_expanded() {
                    w.focus(&v.focus, cx);
                }
                cx.notify()
            }),
        )
    }
    fn header_menu_bar(&self, cx: &mut Context<Self>) -> Div {
        let active = self.header_menu.active_group;
        let mut bar = row().flex_none().gap_1().items_center().px_1();
        for (index, label) in ["File", "Edit", "View", "Go"].into_iter().enumerate() {
            bar = bar.child(
                header_menu_group_button(
                    ("header-menu-group", index),
                    label,
                    active == Some(index),
                )
                .on_hover(cx.listener(move |v, hovered: &bool, _, cx| {
                    if *hovered {
                        v.header_menu.hover_group(index);
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.header_menu.toggle_group(index);
                    cx.notify();
                })),
            );
        }
        bar
    }
    fn navigation(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tab().busy;
        let ready = !busy && !self.effect_busy;
        let can_back = !busy && self.tab().cursor > 0;
        let can_up = !busy && (self.tab().in_archive() || self.tab().path.parent().is_some());
        row()
            .flex_1()
            .min_w(px(0.))
            .max_w(px(560.))
            .gap_1()
            .items_center()
            .child(
                icon_button("back", Icon::Back, "Back · Alt+Left", false).when(can_back, |d| {
                    d.on_click(cx.listener(|v, _, _, cx| v.history(Visit::Back, cx)))
                }),
            )
            .child(
                icon_button("up", Icon::ArrowUp, "Up one folder · Alt+Up", false)
                    .when(can_up, |d| d.on_click(cx.listener(|v, _, _, cx| v.up(cx)))),
            )
            .child(div().flex_1().min_w(px(140.)).child(self.address.clone()))
            .child(
                icon_button(
                    "new-folder",
                    Icon::NewFolder,
                    "New folder · Ctrl+Shift+N",
                    false,
                )
                .when(ready && self.tab().directory.is_some(), |d| {
                    d.on_click(
                        cx.listener(|v, _, w, cx| v.name_dialog(Effect::CreateFolder, w, cx)),
                    )
                }),
            )
            .child(
                icon_button("new-tab", Icon::Plus, "New tab · Ctrl+T", false)
                    .on_click(cx.listener(|v, _, _, cx| v.new_tab(cx))),
            )
    }
    fn filter_bar(&self, cx: &mut Context<Self>) -> Div {
        row()
            .flex_none()
            .w_full()
            .px_3()
            .py_1()
            .gap_2()
            .items_center()
            .bg(color(Role::Panel))
            .border_b_1()
            .border_color(color(Role::Border).opacity(0.45))
            .child(icon_view(Icon::Search, 16., Role::Muted))
            .child(div().flex_1().max_w(px(320.)).child(self.filter.clone()))
            .child(
                icon_button("close-filter", Icon::Close, "Close filter · Esc", false)
                    .on_click(cx.listener(|v, _, w, cx| v.dismiss_filter(w, cx))),
            )
    }
    fn more(&self, group: usize, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = !self.tab().busy && !self.effect_busy;
        let in_archive = self.tab().in_archive();
        let selected_entries = self.tab().selected_entries();
        let sel_count = selected_entries.len();
        let selected = (sel_count == 1).then(|| &selected_entries[0]);
        let is_archive = selected.is_some_and(|e| e.kind == Kind::File && is_archive_path(&e.path));
        let ghost = ButtonVariant::Ghost;
        let other_ready = self.split && !self.panes[1 - self.active].tab().busy;
        let bookmarked = self.bookmarks.iter().any(|b| b.path == self.tab().path);
        let dismiss = |v: &mut Self, w: &mut Window, cx: &mut Context<Self>| {
            v.header_menu.dismiss();
            w.focus(&v.focus, cx);
            cx.notify()
        };
        let left_offset = match group {
            0 => px(44.),
            1 => px(88.),
            2 => px(134.),
            _ => px(184.),
        };
        let mut menu = header_menu_dropdown()
            .id("files-more")
            .absolute()
            .top(px(bd_gui::HEADER_HEIGHT + 2.))
            .left(left_offset)
            .w(px(235.))
            .max_h((window.viewport_size().height - px(95.)).max(px(100.)))
            .overflow_y_scroll()
            .occlude();

        match group {
            // File
            0 => {
                if !in_archive && let Some(sel) = selected {
                    menu = menu.child(action_button(
                        "open",
                        if is_archive { "Open archive" } else { "Open" },
                        ghost,
                        available(ready),
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, w, cx);
                            v.open_selected(cx)
                        }),
                    ));
                    if sel.kind == Kind::File {
                        menu = menu.child(action_button(
                            "open-with",
                            "Open with…",
                            ghost,
                            available(ready),
                            cx.listener(move |v, _, w, cx| {
                                dismiss(v, w, cx);
                                v.open_with(w, cx)
                            }),
                        ));
                        if bd_files::open_viewer::supported(&sel.path) {
                            menu = menu.child(action_button(
                                "viewer",
                                "Open in Viewer",
                                ghost,
                                available(ready),
                                cx.listener(move |v, _, w, cx| {
                                    dismiss(v, w, cx);
                                    v.open_viewer(cx)
                                }),
                            ));
                        }
                    }
                    if is_archive {
                        menu = menu
                            .child(action_button(
                                "more-extract-here",
                                "Extract here…",
                                ghost,
                                available(ready),
                                cx.listener(move |v, _, w, cx| {
                                    dismiss(v, w, cx);
                                    v.start_extract(true, w, cx)
                                }),
                            ))
                            .child(action_button(
                                "more-extract-to",
                                "Extract to…",
                                ghost,
                                available(ready),
                                cx.listener(move |v, _, w, cx| {
                                    dismiss(v, w, cx);
                                    v.start_extract(false, w, cx)
                                }),
                            ))
                            .child(action_button(
                                "more-test-archive",
                                "Test archive integrity",
                                ghost,
                                available(ready),
                                cx.listener(move |v, _, w, cx| {
                                    dismiss(v, w, cx);
                                    v.test_archive_integrity(None, cx)
                                }),
                            ));
                    }
                    menu = menu.child(divider_h());
                }
                if !in_archive {
                    let target_dir = selected
                        .as_ref()
                        .filter(|e| e.kind == Kind::Folder)
                        .map(|e| e.path.clone())
                        .unwrap_or_else(|| self.tab().path.clone());
                    menu = menu
                        .child(action_button(
                            "new-file",
                            "New file…",
                            ghost,
                            available(ready && self.tab().directory.is_some()),
                            cx.listener(move |v, _, w, cx| {
                                dismiss(v, w, cx);
                                v.name_dialog(Effect::CreateFile, w, cx)
                            }),
                        ))
                        .child(action_button(
                            "menu-new-folder",
                            "New folder…",
                            ghost,
                            available(ready && self.tab().directory.is_some()),
                            cx.listener(move |v, _, w, cx| {
                                dismiss(v, w, cx);
                                v.name_dialog(Effect::CreateFolder, w, cx)
                            }),
                        ))
                        .child(action_button(
                            "more-open-terminal",
                            "Open Terminal Here",
                            ghost,
                            available(ready),
                            cx.listener(move |v, _, w, cx| {
                                dismiss(v, w, cx);
                                v.open_terminal_here(target_dir.clone(), cx);
                            }),
                        ));
                    if sel_count > 0 {
                        menu = menu
                            .child(divider_h())
                            .child(action_button(
                                "more-compress",
                                "Compress to archive…",
                                ghost,
                                available(ready),
                                cx.listener(move |v, _, w, cx| {
                                    dismiss(v, w, cx);
                                    v.open_create_archive(w, cx)
                                }),
                            ))
                            .child(action_button(
                                "more-props",
                                "Properties",
                                ghost,
                                available(ready),
                                cx.listener(move |v, _, w, cx| {
                                    dismiss(v, w, cx);
                                    v.open_properties(w, cx)
                                }),
                            ));
                    }
                    menu = menu.child(divider_h());
                }
                menu = menu.child(action_button(
                    "close-tab",
                    "Close tab",
                    ghost,
                    available(self.panes[self.active].tabs.len() > 1),
                    cx.listener(move |v, _, w, cx| {
                        dismiss(v, w, cx);
                        v.close_tab(cx)
                    }),
                ));
            }
            // Edit
            1 => {
                menu = menu
                    .child(action_button(
                        "more-copy",
                        "Copy",
                        ghost,
                        available(ready && !in_archive && sel_count > 0),
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, w, cx);
                            v.set_clipboard(BatchEffect::Copy, cx)
                        }),
                    ))
                    .child(action_button(
                        "more-cut",
                        "Cut",
                        ghost,
                        available(ready && !in_archive && sel_count > 0),
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, w, cx);
                            v.set_clipboard(BatchEffect::Move, cx)
                        }),
                    ))
                    .child(action_button(
                        "more-paste",
                        "Paste here…",
                        ghost,
                        available(ready && !in_archive && self.clipboard.is_some()),
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, w, cx);
                            v.paste_clipboard(w, cx)
                        }),
                    ));
                if other_ready && !in_archive && sel_count > 0 {
                    menu = menu
                        .child(divider_h())
                        .child(action_button(
                            "copy",
                            "Copy to other pane",
                            ghost,
                            available(ready),
                            cx.listener(move |v, _, w, cx| {
                                dismiss(v, w, cx);
                                v.transfer(BatchEffect::Copy, w, cx)
                            }),
                        ))
                        .child(action_button(
                            "move",
                            "Move to other pane",
                            ghost,
                            available(ready),
                            cx.listener(move |v, _, w, cx| {
                                dismiss(v, w, cx);
                                v.transfer(BatchEffect::Move, w, cx)
                            }),
                        ));
                }
                menu = menu
                    .child(divider_h())
                    .child(action_button(
                        "rename",
                        if sel_count > 1 {
                            "Bulk rename…"
                        } else {
                            "Rename"
                        },
                        ghost,
                        available(ready && !in_archive && sel_count > 0),
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, w, cx);
                            v.rename_or_bulk(w, cx)
                        }),
                    ))
                    .child(action_button(
                        "trash",
                        "Move to Trash",
                        ghost,
                        available(ready && !in_archive && sel_count > 0),
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, w, cx);
                            v.trash(w, cx)
                        }),
                    ));
            }
            // View
            2 => {
                menu = menu
                    .child(action_button(
                        "split",
                        if self.split {
                            "Single pane"
                        } else {
                            "Split view"
                        },
                        ghost,
                        ActionAvailability::Ready,
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, w, cx);
                            v.toggle_split(cx)
                        }),
                    ))
                    .child(action_button(
                        "preview",
                        if self.preview_on {
                            "Hide preview"
                        } else {
                            "Show preview"
                        },
                        ghost,
                        ActionAvailability::Ready,
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, w, cx);
                            v.toggle_preview(cx)
                        }),
                    ))
                    .child(action_button(
                        "hidden",
                        if self.tab().hidden {
                            "Hide hidden files"
                        } else {
                            "Show hidden files"
                        },
                        ghost,
                        ActionAvailability::Ready,
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, w, cx);
                            v.toggle_hidden(cx)
                        }),
                    ));
            }
            // Go
            _ => {
                if !in_archive {
                    menu = menu
                        .child(action_button(
                            "bookmark-folder",
                            if bookmarked {
                                "Remove bookmark"
                            } else {
                                "Bookmark this folder"
                            },
                            ghost,
                            available(ready && self.bookmark_store.is_some()),
                            cx.listener(move |v, _, w, cx| {
                                dismiss(v, w, cx);
                                v.toggle_bookmark_current(cx)
                            }),
                        ))
                        .child(divider_h());
                }
                menu = menu
                    .child(action_button(
                        "trash-list",
                        "Trash",
                        ghost,
                        available(ready),
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, w, cx);
                            v.browse_trash(w, cx)
                        }),
                    ))
                    .child(action_button(
                        "drives",
                        "Drives",
                        ghost,
                        available(ready),
                        cx.listener(move |v, _, w, cx| {
                            dismiss(v, w, cx);
                            v.browse_drives(w, cx)
                        }),
                    ));
            }
        }
        menu
    }
    fn places(&self, cx: &mut Context<Self>) -> Div {
        let ready = !self.tab().busy && !self.effect_busy;
        let mut places = col()
            .w(px(168.))
            .flex_none()
            .gap_1()
            .p_3()
            .bg(color(Role::Panel))
            .child(section_label("Places"));
        if let Some(home) = &self.home {
            for (index, (label, icon, path)) in [
                ("Home", Icon::Home, home.clone()),
                ("Documents", Icon::Document, home.join("Documents")),
                ("Downloads", Icon::Download, home.join("Downloads")),
                ("Pictures", Icon::Image, home.join("Pictures")),
                ("Music", Icon::Music, home.join("Music")),
                ("Root", Icon::HardDrive, std::path::PathBuf::from("/")),
            ]
            .into_iter()
            .enumerate()
            {
                let active = self.tab().path == path;
                places = places.child(
                    row()
                        .id(("place", index))
                        .cursor_pointer()
                        .rounded(bd_gui::Shape::sm())
                        .px_2()
                        .py(px(6.))
                        .gap_2()
                        .items_center()
                        .when(active, |d| d.bg(color(Role::Focus)))
                        .when(!active, |d| d.hover(|h| h.bg(color(Role::Hover))))
                        .child(icon_view(
                            icon,
                            16.,
                            if active { Role::Accent } else { Role::Muted },
                        ))
                        .child(div().truncate().child(label))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.visit(v.active, path.clone(), Visit::Push, cx)
                        })),
                );
            }
        } else {
            places = places.child(
                button_variant("root", "Root", ButtonVariant::Secondary).on_click(cx.listener(
                    |v, _, _, cx| v.visit(v.active, std::path::PathBuf::from("/"), Visit::Push, cx),
                )),
            );
        }
        places = places
            .child(divider_h())
            .child(
                row()
                    .id("place-trash")
                    .cursor_pointer()
                    .rounded(bd_gui::Shape::sm())
                    .px_2()
                    .py(px(6.))
                    .gap_2()
                    .items_center()
                    .hover(|d| d.bg(color(Role::Hover)))
                    .child(icon_view(Icon::Trash, 16., Role::Muted))
                    .child("Trash")
                    .when(ready, |d| {
                        d.on_click(cx.listener(|v, _, w, cx| v.browse_trash(w, cx)))
                    }),
            )
            .child(
                row()
                    .id("place-drives")
                    .cursor_pointer()
                    .rounded(bd_gui::Shape::sm())
                    .px_2()
                    .py(px(6.))
                    .gap_2()
                    .items_center()
                    .hover(|d| d.bg(color(Role::Hover)))
                    .child(icon_view(Icon::HardDrive, 16., Role::Muted))
                    .child("Drives")
                    .when(ready, |d| {
                        d.on_click(cx.listener(|v, _, w, cx| v.browse_drives(w, cx)))
                    }),
            );
        if !self.bookmarks.is_empty() {
            places = places.child(divider_h()).child(section_label("Bookmarks"));
            for (index, bm) in self.bookmarks.iter().enumerate() {
                let open_path = bm.path.clone();
                let drop_path = bm.path.clone();
                let rm_path = bm.path.clone();
                let active = self.tab().path == bm.path;
                places = places.child(
                    row()
                        .id(("bookmark", index))
                        .rounded(bd_gui::Shape::sm())
                        .px_2()
                        .py_1()
                        .gap_2()
                        .items_center()
                        .when(active, |d| d.bg(color(Role::Focus)))
                        .when(!active, |d| d.hover(|h| h.bg(color(Role::Hover))))
                        .drag_over::<FileDrag>(|s, _, _, _| {
                            s.border_1().border_color(color(Role::Accent))
                        })
                        .on_drop(cx.listener(move |v, drag: &FileDrag, w, cx| {
                            v.open_batch_review(
                                BatchEffect::Move,
                                drag.entries.clone(),
                                drop_path.clone(),
                                ConflictMode::Fail,
                                w,
                                cx,
                            );
                        }))
                        .child(icon_view(
                            Icon::Bookmark,
                            15.,
                            if active { Role::Accent } else { Role::Muted },
                        ))
                        .child(
                            div()
                                .id(("bookmark-open", index))
                                .flex_1()
                                .truncate()
                                .cursor_pointer()
                                .child(bm.label.clone())
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.visit(v.active, open_path.clone(), Visit::Push, cx)
                                })),
                        )
                        .child(
                            div()
                                .id(("bookmark-rm", index))
                                .cursor_pointer()
                                .text_size(px(11.))
                                .text_color(color(Role::Muted))
                                .child("×")
                                .on_click(
                                    cx.listener(move |v, _, _, cx| v.remove_bookmark(&rm_path, cx)),
                                ),
                        ),
                );
            }
        }
        places
            .child(divider_h())
            .child(action_button(
                "places-trash",
                "Trash",
                ButtonVariant::Ghost,
                available(!self.effect_busy),
                cx.listener(|v, _, w, cx| v.browse_trash(w, cx)),
            ))
            .child(action_button(
                "places-drives",
                "Drives",
                ButtonVariant::Ghost,
                available(!self.effect_busy),
                cx.listener(|v, _, w, cx| v.browse_drives(w, cx)),
            ))
            .child(div().flex_1())
    }
    fn pane(&self, index: usize, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let pane = &self.panes[index];
        let tab = pane.tab();
        let is_active = index == self.active;
        let mut tabs = row().gap_1().overflow_hidden();
        for (tab_index, t) in pane.tabs.iter().enumerate() {
            let label = Self::label(&t.path);
            tabs = tabs.child(
                div()
                    .id((if index == 0 { "left-tab" } else { "right-tab" }, tab_index))
                    .cursor_pointer()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .max_w(px(140.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .when(tab_index == pane.active, |d| {
                        d.bg(color(Role::Focus)).text_color(color(Role::Accent))
                    })
                    .when(tab_index != pane.active, |d| d.bg(color(Role::Raised)))
                    .child(label)
                    .on_click(cx.listener(move |v, _, _, cx| v.switch_tab(index, tab_index, cx))),
            );
        }
        let host = cx.entity();
        let show_type = !self.split;
        let in_archive = tab.in_archive();
        let row_count = if let Some(arch) = &tab.archive {
            arch.visible.len()
        } else {
            tab.visible.len()
        };
        let list = bd_gui::interaction::virtual_list(
            if index == 0 {
                "left-files"
            } else {
                "right-files"
            },
            row_count,
            &pane.scroll,
            move |row_index, _, cx| {
                let v = host.read(cx);
                let tab = v.panes[index].tab();
                if let Some(arch) = &tab.archive {
                    let Some(item) = arch.row(row_index) else {
                        return div().h(px(34.)).into_any_element();
                    };
                    let selected = arch.selected.contains(&item.virtual_path);
                    let label = item.name.clone();
                    let kind = item.kind;
                    let size = item.size;
                    let encrypted = item.encrypted;
                    let clicked = host.clone();
                    let rclicked = host.clone();
                    return bd_gui::list_row(
                        (
                            if index == 0 {
                                "left-arch-entry"
                            } else {
                                "right-arch-entry"
                            },
                            row_index,
                        ),
                        selected,
                    )
                    .w_full()
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(if kind == Kind::Folder {
                        icon_view(Icon::Files, 18., Role::Accent).into_any_element()
                    } else {
                        div()
                            .w(px(18.))
                            .text_color(color(Role::Muted))
                            .child(if encrypted {
                                "🔒"
                            } else if kind == Kind::Link {
                                "↗"
                            } else {
                                "▤"
                            })
                            .into_any_element()
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(label),
                    )
                    .child(div().w(px(85.)).text_color(color(Role::Muted)).child(
                        if kind == Kind::File {
                            bytes(size)
                        } else {
                            "—".into()
                        },
                    ))
                    .when(show_type, |d| {
                        d.child(
                            div()
                                .w(px(65.))
                                .text_color(color(Role::Muted))
                                .child(if encrypted { "Locked" } else { kind.label() }),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        move |e: &gpui::MouseDownEvent, w, cx| {
                            rclicked.update(cx, |v, cx| {
                                if !v.panes[index].tab().archive.as_ref().is_some_and(|a| {
                                    a.row(row_index)
                                        .is_some_and(|it| a.selected.contains(&it.virtual_path))
                                }) {
                                    v.select_click(index, row_index, false, false, w, cx);
                                }
                                v.context_menu = Some(ContextMenu {
                                    position: e.position,
                                });
                                cx.notify();
                            });
                        },
                    )
                    .on_click(move |event, w, cx| {
                        let mods = event.modifiers();
                        clicked.update(cx, |v, cx| {
                            v.select_click(index, row_index, mods.control, mods.shift, w, cx);
                            if event.click_count() >= 2 {
                                v.open_selected(cx)
                            }
                        })
                    })
                    .into_any_element();
                }

                let Some(e) = tab.row(row_index) else {
                    return div().h(px(34.)).into_any_element();
                };
                let selected = tab.is_selected(&e.path);
                let label = e.display();
                let kind = e.kind;
                let is_arch = kind == Kind::File && is_archive_path(&e.path);
                let entry_path = e.path.clone();
                let drag_entries = if selected {
                    tab.selected_entries()
                } else {
                    vec![e.clone()]
                };
                let drag_label = if drag_entries.len() > 1 {
                    format!("{} items", drag_entries.len())
                } else {
                    label.clone()
                };
                let clicked = host.clone();
                let rclicked = host.clone();
                let drop_host = host.clone();
                bd_gui::list_row(
                    (
                        if index == 0 {
                            "left-entry"
                        } else {
                            "right-entry"
                        },
                        row_index,
                    ),
                    selected,
                )
                .w_full()
                .h(px(34.))
                .flex()
                .items_center()
                .gap_2()
                .child(if kind == Kind::Folder {
                    icon_view(Icon::Files, 18., Role::Accent).into_any_element()
                } else if is_arch {
                    div()
                        .w(px(18.))
                        .text_color(color(Role::Accent))
                        .child("◫")
                        .into_any_element()
                } else {
                    div()
                        .w(px(18.))
                        .text_color(color(Role::Muted))
                        .child(match kind {
                            Kind::Link => "↗",
                            Kind::File => "▤",
                            _ => "◇",
                        })
                        .into_any_element()
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(label),
                )
                .child(div().w(px(85.)).text_color(color(Role::Muted)).child(
                    if kind == Kind::File {
                        bytes(e.size)
                    } else {
                        "—".into()
                    },
                ))
                .when(show_type, |d| {
                    d.child(
                        div()
                            .w(px(65.))
                            .text_color(color(Role::Muted))
                            .child(if is_arch { "Archive" } else { kind.label() }),
                    )
                })
                .on_drag(
                    FileDrag {
                        entries: drag_entries,
                        label: drag_label,
                    },
                    |drag, _, _, cx| {
                        let text = drag.label.clone();
                        cx.new(|_| FileDragPreview(text))
                    },
                )
                .when(kind == Kind::Folder, |d| {
                    d.drag_over::<FileDrag>(|s, _, _, _| {
                        s.border_1().border_color(color(Role::Accent))
                    })
                    .on_drop(move |drag: &FileDrag, w, cx| {
                        drop_host.update(cx, |v, cx| {
                            v.open_batch_review(
                                BatchEffect::Move,
                                drag.entries.clone(),
                                entry_path.clone(),
                                ConflictMode::Fail,
                                w,
                                cx,
                            );
                        });
                    })
                })
                .on_mouse_down(
                    MouseButton::Right,
                    move |e: &gpui::MouseDownEvent, w, cx| {
                        rclicked.update(cx, |v, cx| {
                            if !v.panes[index]
                                .tab()
                                .row(row_index)
                                .is_some_and(|it| v.panes[index].tab().is_selected(&it.path))
                            {
                                v.select_click(index, row_index, false, false, w, cx);
                            }
                            v.context_menu = Some(ContextMenu {
                                position: e.position,
                            });
                            cx.notify();
                        });
                    },
                )
                .on_click(move |event, w, cx| {
                    let mods = event.modifiers();
                    clicked.update(cx, |v, cx| {
                        v.select_click(index, row_index, mods.control, mods.shift, w, cx);
                        if event.click_count() >= 2 {
                            v.open_selected(cx)
                        }
                    })
                })
                .into_any_element()
            },
        );
        let empty = if tab.busy {
            "Loading…"
        } else if in_archive {
            if tab.filter.is_empty() {
                "Empty archive folder"
            } else {
                "No matching archive entries"
            }
        } else if tab.directory.is_none() {
            "No folder loaded"
        } else if tab.filter.is_empty() {
            "Empty folder"
        } else {
            "No matching files"
        };
        let (sel_count, sel_bytes) = tab.selected_summary();
        let total_items = if let Some(arch) = &tab.archive {
            arch.items.len()
        } else {
            tab.directory.as_ref().map_or(0, |d| d.entries.len())
        };
        let archive_bar = tab.archive.as_ref().map(|arch| {
            let name = arch
                .listing
                .archive_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Archive".into());
            let loc = if arch.inner.is_empty() {
                format!("{name} ({})", arch.listing.format_name)
            } else {
                format!("{name} / {}", arch.inner)
            };
            let writable = arch.listing.writable_format.is_some() && !arch.listing.encrypted;
            let has_sel = !arch.selected.is_empty();
            let ready = !tab.busy && !self.effect_busy;
            row()
                .px_2()
                .py_1()
                .gap_1()
                .rounded_md()
                .bg(color(Role::Raised))
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(color(Role::Accent))
                        .child(loc),
                )
                .child(action_button(
                    "arch-extract-here",
                    if has_sel {
                        "Extract selected"
                    } else {
                        "Extract here"
                    },
                    ButtonVariant::Primary,
                    available(ready),
                    cx.listener(|v, _, w, cx| v.start_extract(true, w, cx)),
                ))
                .child(action_button(
                    "arch-extract-to",
                    "Extract to…",
                    ButtonVariant::Secondary,
                    available(ready),
                    cx.listener(|v, _, w, cx| v.start_extract(false, w, cx)),
                ))
                .child(action_button(
                    "arch-test",
                    "Test",
                    ButtonVariant::Ghost,
                    available(ready),
                    cx.listener(|v, _, _, cx| v.test_archive_integrity(None, cx)),
                ))
                .when(writable && self.clipboard.is_some(), |r| {
                    r.child(action_button(
                        "arch-add-clip",
                        "Add copied",
                        ButtonVariant::Ghost,
                        available(ready),
                        cx.listener(|v, _, w, cx| v.add_clipboard_to_archive(w, cx)),
                    ))
                })
                .when(writable && has_sel, |r| {
                    r.child(action_button(
                        "arch-rm-sel",
                        "Remove",
                        ButtonVariant::Ghost,
                        available(ready),
                        cx.listener(|v, _, w, cx| v.remove_selected_from_archive(w, cx)),
                    ))
                })
                .child(action_button(
                    "arch-exit",
                    "Exit",
                    ButtonVariant::Ghost,
                    ActionAvailability::Ready,
                    cx.listener(|v, _, _, cx| {
                        v.tab_mut().archive = None;
                        v.tab_mut().rebuild();
                        v.sync_fields(cx);
                        cx.notify();
                    }),
                ))
        });
        let pane_dest = tab.path.clone();
        col()
            .id(if index == 0 {
                "left-pane"
            } else {
                "right-pane"
            })
            .flex_1()
            .min_w(px(150.))
            .min_h(px(0.))
            .gap_1()
            .border_1()
            .border_color(if self.split && is_active {
                color(Role::Accent).opacity(0.70)
            } else {
                color(Role::Border).opacity(0.30)
            })
            .rounded_xl()
            .p_2()
            .when(!in_archive, |d| {
                d.drag_over::<FileDrag>(|s, _, _, _| s.border_color(color(Role::Accent)))
                    .on_drop(cx.listener(move |v, drag: &FileDrag, w, cx| {
                        v.open_batch_review(
                            BatchEffect::Copy,
                            drag.entries.clone(),
                            pane_dest.clone(),
                            ConflictMode::Fail,
                            w,
                            cx,
                        );
                    }))
            })
            .when(self.split || pane.tabs.len() > 1, |d| d.child(tabs))
            .when_some(archive_bar, |d, bar| d.child(bar))
            .when(self.split && !in_archive, |d| {
                d.child(
                    div()
                        .id(if index == 0 {
                            "left-path"
                        } else {
                            "right-path"
                        })
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(color(if is_active { Role::Accent } else { Role::Muted }))
                        .child(tab.path.to_string_lossy().into_owned())
                        .on_click(cx.listener(move |v, _, _, cx| v.set_active(index, cx))),
                )
            })
            .child(
                row()
                    .px_2()
                    .gap_2()
                    .child(
                        div()
                            .id(if index == 0 {
                                "left-name-sort"
                            } else {
                                "right-name-sort"
                            })
                            .flex_1()
                            .cursor_pointer()
                            .child(if tab.sort == Sort::Name {
                                "Name ▾"
                            } else {
                                "Name"
                            })
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.set_active(index, cx);
                                v.sort(Sort::Name, cx)
                            })),
                    )
                    .child(
                        div()
                            .id(if index == 0 {
                                "left-size-sort"
                            } else {
                                "right-size-sort"
                            })
                            .w(px(85.))
                            .cursor_pointer()
                            .child(if tab.sort == Sort::Size {
                                "Size ▾"
                            } else {
                                "Size"
                            })
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.set_active(index, cx);
                                v.sort(Sort::Size, cx)
                            })),
                    )
                    .when(show_type, |d| {
                        d.child(
                            div()
                                .id(if index == 0 {
                                    "left-mod-sort"
                                } else {
                                    "right-mod-sort"
                                })
                                .w(px(65.))
                                .cursor_pointer()
                                .child(if tab.sort == Sort::Modified {
                                    "Type · M"
                                } else {
                                    "Type"
                                })
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    v.set_active(index, cx);
                                    v.sort(Sort::Modified, cx)
                                })),
                        )
                    }),
            )
            .child(divider_h())
            .when_some(tab.error.as_ref(), |d, e| {
                d.child(bd_gui::banner(e.clone(), Role::Error))
            })
            .child(
                div()
                    .id(if index == 0 {
                        "left-list-area"
                    } else {
                        "right-list-area"
                    })
                    .flex_1()
                    .min_h(px(60.))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                            v.set_active(index, cx);
                            if v.context_menu.is_none() {
                                v.tab_mut().clear_selection();
                                v.context_menu = Some(ContextMenu {
                                    position: e.position,
                                });
                                cx.notify();
                            }
                        }),
                    )
                    .when_else(
                        row_count == 0,
                        |d| {
                            d.child(
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(muted(empty)),
                            )
                        },
                        |d| d.child(list.size_full()),
                    ),
            )
            .child(muted(format!(
                "{row_count} of {total_items} items{}{}{}",
                if sel_count > 0 {
                    format!(" · {sel_count} selected ({})", bytes(sel_bytes))
                } else {
                    String::new()
                },
                if tab.busy { " · loading" } else { "" },
                tab.directory
                    .as_ref()
                    .filter(|d| !in_archive && d.skipped > 0)
                    .map_or(String::new(), |d| format!(" · {} unreadable", d.skipped))
            )))
    }
    fn preview_panel(&self) -> Div {
        let selected = self.tab().selected();
        let contents: AnyElement = match &self.preview {
            PreviewView::Message(msg) => muted(msg.clone()).into_any_element(),
            PreviewView::Text(text) => div()
                .id("preview-text")
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .text_size(px(12.))
                .font_family("Noto Sans Mono")
                .child(text.clone())
                .into_any_element(),
            PreviewView::Image(image, dimensions) => col()
                .gap_2()
                .child(
                    gpui::img(image.clone())
                        .w_full()
                        .max_h(px(300.))
                        .object_fit(gpui::ObjectFit::Contain),
                )
                .child(muted(dimensions.clone()))
                .into_any_element(),
        };
        col()
            .w(px(270.))
            .flex_none()
            .min_h(px(0.))
            .p_3()
            .gap_2()
            .bg(color(Role::Panel))
            .child(section_label("Preview"))
            .when_some(selected, |d, e| {
                d.child(div().text_size(px(15.)).child(e.display()))
                    .child(muted(format!(
                        "{} · {}",
                        e.kind.label(),
                        if e.kind == Kind::File {
                            bytes(e.size)
                        } else {
                            "—".into()
                        }
                    )))
            })
            .child(divider_h())
            .child(div().flex_1().min_h(px(0.)).child(contents))
    }
    fn dialog(&self, cx: &mut Context<Self>) -> Div {
        let (title, body) = match &self.dialog {
            Some(Dialog::Name { title, parent, .. }) => (
                *title,
                col()
                    .gap_3()
                    .child(muted(format!("In {}", parent.display())))
                    .child(self.name.clone())
                    .child(
                        row()
                            .justify_end()
                            .child(action_button(
                                "cancel-name",
                                "Cancel",
                                ButtonVariant::Secondary,
                                ActionAvailability::Ready,
                                cx.listener(|v, _, w, cx| v.cancel(w, cx)),
                            ))
                            .child(action_button(
                                "review-name",
                                "Review",
                                ButtonVariant::Primary,
                                ActionAvailability::Ready,
                                cx.listener(|v, _, _, cx| v.review_name(cx)),
                            )),
                    ),
            ),
            Some(Dialog::Review(review)) => {
                let batch_conflict = match review {
                    Review::Batch { plan, .. } => Some(plan.conflict),
                    _ => None,
                };
                let (effect, source, destination) = match review {
                    Review::File(p) => (
                        format!("{:?}", p.effect()),
                        p.source().map(|p| p.display().to_string()),
                        p.destination().display().to_string(),
                    ),
                    Review::Batch { plan, .. } => (
                        format!(
                            "{} {} item(s) ({})",
                            match plan.effect {
                                BatchEffect::Copy => "Recursive copy",
                                BatchEffect::Move => "Move",
                            },
                            plan.items.len(),
                            plan.conflict.label()
                        ),
                        Some(
                            plan.items
                                .iter()
                                .take(4)
                                .map(|i| {
                                    i.source
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default()
                                })
                                .collect::<Vec<_>>()
                                .join(", "),
                        ),
                        plan.destination_dir.display().to_string(),
                    ),
                    Review::Restore(p) => (
                        "Restore from Trash".into(),
                        Some(p.source().display().to_string()),
                        p.destination().display().to_string(),
                    ),
                    Review::Open(p) => (
                        if p.set_default() {
                            format!("Set default for {}", p.choices().mime)
                        } else {
                            "Open once".into()
                        },
                        Some(p.choices().entry.path.display().to_string()),
                        p.app().path.display().to_string(),
                    ),
                    Review::Drive(p) => (
                        if p.mount() {
                            "Mount removable filesystem".into()
                        } else {
                            "Unmount removable filesystem".into()
                        },
                        Some(format!(
                            "{} · {} · {}",
                            p.drive().device.display(),
                            p.drive().uuid,
                            p.drive().label
                        )),
                        if p.mount() {
                            "UDisks2-selected mount directory".into()
                        } else {
                            p.drive()
                                .mounts
                                .iter()
                                .map(|m| m.display().to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        },
                    ),
                    Review::Trash(p) => (
                        "Move to Trash".into(),
                        Some(p.source().display().to_string()),
                        "Private home Trash (same filesystem only)".into(),
                    ),
                    Review::TrashBatch(plans) => (
                        format!("Move {} item(s) to Trash", plans.len()),
                        Some(
                            plans
                                .iter()
                                .take(4)
                                .map(|p| {
                                    p.source()
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default()
                                })
                                .collect::<Vec<_>>()
                                .join(", "),
                        ),
                        "Private home Trash (same filesystem only)".into(),
                    ),
                    Review::ArchiveExtract { plan, .. } => (
                        format!(
                            "Extract archive ({} entries, {}, {})",
                            plan.total_entries,
                            bytes(plan.total_bytes),
                            plan.conflict.label()
                        ),
                        Some(plan.archive_path.display().to_string()),
                        plan.destination.display().to_string(),
                    ),
                    Review::ArchiveCreate { plan, passphrase } => (
                        format!(
                            "Create {} ({} source item(s){})",
                            plan.format.label(),
                            plan.sources.len(),
                            if passphrase.is_some() {
                                ", encrypted"
                            } else {
                                ""
                            }
                        ),
                        Some(
                            plan.sources
                                .iter()
                                .take(4)
                                .map(|p| {
                                    p.file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default()
                                })
                                .collect::<Vec<_>>()
                                .join(", "),
                        ),
                        plan.destination.display().to_string(),
                    ),
                    Review::ArchiveUpdate(plan) => (
                        format!(
                            "Atomic archive rewrite (+{} / -{})",
                            plan.add_sources.len(),
                            plan.remove_paths.len()
                        ),
                        Some(plan.archive_path.display().to_string()),
                        format!(
                            "{} (sibling temp file -> atomic replace)",
                            plan.archive_path.display()
                        ),
                    ),
                };
                (
                    "Review file operation",
                    col()
                        .gap_3()
                        .child(format!("Action: {effect}"))
                        .when_some(source, |d, s| d.child(section_label("Source")).child(s))
                        .child(section_label("Destination"))
                        .child(destination)
                        .when_some(batch_conflict, |d, cur| {
                            d.child(section_label("Conflict policy")).child(
                                row().gap_1().children(
                                    [ConflictMode::Fail, ConflictMode::Skip, ConflictMode::KeepBoth]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(i, mode)| {
                                            div().id(("batch-conflict", i)).child(action_button(
                                                "mode",
                                                mode.label(),
                                                if cur == mode {
                                                    ButtonVariant::Primary
                                                } else {
                                                    ButtonVariant::Secondary
                                                },
                                                ActionAvailability::Ready,
                                                cx.listener(move |v, _, _, cx| {
                                                    v.set_batch_conflict(mode, cx)
                                                }),
                                            ))
                                        }),
                                ),
                            )
                        })
                        .child(muted(
                            "Apply is explicit; existing destinations are never silently overwritten.",
                        ))
                        .child(
                            row()
                                .justify_end()
                                .child(action_button(
                                    "cancel-review",
                                    "Cancel",
                                    ButtonVariant::Secondary,
                                    ActionAvailability::Ready,
                                    cx.listener(|v, _, w, cx| v.cancel(w, cx)),
                                ))
                                .child(action_button(
                                    "apply-review",
                                    "Apply",
                                    ButtonVariant::Primary,
                                    ActionAvailability::Ready,
                                    cx.listener(|v, _, w, cx| v.apply(w, cx)),
                                )),
                        ),
                )
            }
            Some(Dialog::Loading(title)) => (
                *title,
                col().child(if self.dialog_error.is_some() {
                    "Unavailable"
                } else {
                    "Loading…"
                }),
            ),
            Some(Dialog::TrashList(items)) => (
                "Home Trash",
                super::render_extensions::trash_list(items, cx),
            ),
            Some(Dialog::OpenWith(choices)) => (
                "Open With",
                super::render_extensions::open_with(choices, cx),
            ),
            Some(Dialog::Drives(items)) => (
                "Removable drives",
                super::render_extensions::drives(items, cx),
            ),
            Some(Dialog::ExtractArchive { .. }) => (
                "Extract archive",
                super::render_dialogs::extract_archive(self, cx),
            ),
            Some(Dialog::CreateArchive { .. }) => (
                "Create archive",
                super::render_dialogs::create_archive(self, cx),
            ),
            Some(Dialog::BulkRename { mode, plan, .. }) => (
                "Bulk rename",
                super::render_dialogs::bulk_rename(self, *mode, plan, cx),
            ),
            Some(Dialog::Properties(props)) => {
                ("Properties", super::render_dialogs::properties(props, cx))
            }
            None => ("File operation", col()),
        };
        let body = body.when_some(self.dialog_error.as_ref(), |d, e| {
            d.child(bd_gui::banner(e.clone(), Role::Error))
        });
        self.modal
            .dialog(
                title,
                640.,
                body,
                cx.listener(|v, _, w, cx| v.cancel(w, cx)),
            )
            .bg(bd_gui::canvas_bg())
    }
}
impl gpui::Render for FilesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.modal.is_open() {
            return div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .bg(bd_gui::canvas_bg())
                .text_color(color(Role::Body))
                .child(self.chrome(window, cx, false))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h(px(0.))
                        .child(self.dialog(cx)),
                )
                .children(resize_grips(window))
                .into_any_element();
        }
        let wide = window.viewport_size().width >= px(970.);
        let merged = window.viewport_size().width >= px(1040.);
        let preview = self.preview_on
            && window.viewport_size().width >= px(if self.split { 1120. } else { 750. });
        let root = keyboard_group(div().relative())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .when(
                matches!(
                    window.window_decorations(),
                    gpui::Decorations::Client { .. }
                ) && !window.is_maximized()
                    && !window.is_fullscreen(),
                |d| d.rounded_xl().overflow_hidden(),
            )
            .flex()
            .flex_col()
            .bg(bd_gui::canvas_bg())
            .text_color(color(Role::Body))
            .child(self.chrome(window, cx, merged))
            .when(!merged, |d| {
                d.child(
                    div()
                        .id("compact-navigation")
                        .overflow_x_scroll()
                        .child(self.navigation(cx).min_w(px(420.)).px_2().py_1()),
                )
            })
            .when(self.filter_open, |d| d.child(self.filter_bar(cx)))
            .when(self.header_menu.is_expanded(), |d| {
                d.child(gpui::deferred(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(bd_gui::HEADER_HEIGHT + 1.))
                        .bottom_0()
                        .occlude()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|v, _, w, cx| {
                                v.header_menu.dismiss();
                                w.focus(&v.focus, cx);
                                cx.notify()
                            }),
                        ),
                ))
                .when_some(self.header_menu.active_group, |d, group| {
                    d.child(gpui::deferred(self.more(group, window, cx)).with_priority(1))
                })
            })
            .when_some(self.context_menu.clone(), |d, menu| {
                d.child(gpui::deferred(
                    div().absolute().inset_0().occlude().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, _, w, cx| {
                            v.context_menu = None;
                            w.focus(&v.focus, cx);
                            cx.notify()
                        }),
                    ),
                ))
                .child(
                    gpui::deferred(super::render_dialogs::context_menu(self, &menu, window, cx))
                        .with_priority(1),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .gap_2()
                    .p_2()
                    .when(wide, |d| d.child(self.places(cx)).child(divider_v()))
                    .child(self.pane(0, cx))
                    .when(self.split, |d| d.child(self.pane(1, cx)))
                    .when(preview, |d| {
                        d.child(divider_v()).child(self.preview_panel())
                    }),
            )
            .when(
                !self.status.is_empty() || self.effect_busy || self.clipboard.is_some(),
                |d| {
                    let prog = self.progress.lock().unwrap().clone();
                    d.child(divider_h()).child(
                        row()
                            .px_3()
                            .py_1()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(color(Role::Muted))
                                    .child(if let Some(p) = &prog {
                                        format!(
                                            "{} ({}/{}) · {}",
                                            self.status, p.done_entries, p.total_entries, p.current
                                        )
                                    } else {
                                        self.status.clone()
                                    }),
                            )
                            .when_some(self.clipboard.as_ref(), |r, clip| {
                                r.child(muted(format!(
                                    "{} {}",
                                    clip.entries.len(),
                                    match clip.effect {
                                        BatchEffect::Copy => "copied",
                                        BatchEffect::Move => "cut",
                                    }
                                )))
                            })
                            .when(self.effect_busy, |r| {
                                let frac = prog.as_ref().map_or(0.3, |p| {
                                    if p.total_entries > 0 {
                                        (p.done_entries as f32 / p.total_entries as f32)
                                            .clamp(0.05, 1.0)
                                    } else {
                                        0.3
                                    }
                                });
                                r.child(div().w(px(120.)).child(progress_bar(frac, Role::Accent)))
                                    .when(self.cancel_flag.is_some(), |r| {
                                        r.child(action_button(
                                            "cancel-op",
                                            "Cancel",
                                            ButtonVariant::Secondary,
                                            ActionAvailability::Ready,
                                            cx.listener(|v, _, _, cx| {
                                                v.cancel_active_operation(cx)
                                            }),
                                        ))
                                    })
                            }),
                    )
                },
            );
        root.children(resize_grips(window)).into_any_element()
    }
}
