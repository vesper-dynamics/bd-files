//! Shared Baby Dragon controls, responsive split panes and virtual directory rows.
use super::{Dialog, FilesView, PreviewView, Review};
use bd_files::{
    catalog::{Kind, bytes},
    navigation::{Sort, Visit},
    operations::Effect,
};
use bd_gui::{
    ActionAvailability, ButtonVariant, Icon, Role, action_button, button_variant, col, color,
    divider_h, divider_v, drag_spacer, icon_button, icon_view, keyboard_group, resize_grips, row,
    section_label, titlebar_shell,
};
use gpui::{AnyElement, Context, Div, IntoElement, SharedString, Window, div, prelude::*, px};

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
    fn chrome(&self, window: &Window) -> Div {
        let client = matches!(
            window.window_decorations(),
            gpui::Decorations::Client { .. }
        );
        let controls = window.window_controls();
        let maximized = window.is_maximized();
        let brand = row()
            .h_full()
            .px_2()
            .gap_2()
            .child(icon_view(Icon::Files, 18., Role::Accent))
            .child(
                div()
                    .text_color(color(Role::Body))
                    .child("Baby Dragon Files"),
            )
            .when(client, |d| {
                d.on_mouse_down(gpui::MouseButton::Left, |event, window, _| {
                    if event.click_count == 2 {
                        window.zoom_window();
                    } else {
                        window.start_window_move();
                    }
                })
                .on_mouse_down(gpui::MouseButton::Right, |event, window, _| {
                    window.show_window_menu(event.position)
                })
            });
        titlebar_shell()
            .child(brand)
            .child(drag_spacer(client))
            .when(client, |d| {
                d.when(controls.minimize, |d| {
                    d.child(
                        icon_button("win-min", Icon::Minimize, "Minimize", false)
                            .on_click(|_, w, _| w.minimize_window()),
                    )
                })
                .when(controls.maximize, |d| {
                    d.child(
                        icon_button(
                            "win-max",
                            if maximized {
                                Icon::Restore
                            } else {
                                Icon::Maximize
                            },
                            if maximized { "Restore" } else { "Maximize" },
                            false,
                        )
                        .on_click(|_, w, _| w.zoom_window()),
                    )
                })
                .child(
                    icon_button("win-close", Icon::Close, "Close window", false)
                        .on_click(|_, w, _| w.remove_window()),
                )
            })
    }
    fn top(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tab().busy;
        let ready = !busy && !self.effect_busy;
        let selected = self.tab().selected();
        let split = self.split;
        let other_ready = split && !self.panes[1 - self.active].tab().busy;
        let primary = ButtonVariant::Primary;
        let secondary = ButtonVariant::Secondary;
        col()
            .p_3()
            .gap_2()
            .bg(color(Role::Panel))
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_color(color(Role::Muted))
                            .child("Browse folders"),
                    )
                    .child(action_button(
                        "new-tab",
                        "+ Tab",
                        secondary,
                        available(true),
                        cx.listener(|v, _, _, cx| v.new_tab(cx)),
                    ))
                    .child(action_button(
                        "close-tab",
                        "Close tab",
                        secondary,
                        available(self.panes[self.active].tabs.len() > 1),
                        cx.listener(|v, _, _, cx| v.close_tab(cx)),
                    ))
                    .child(
                        button_variant(
                            "split",
                            if split { "Single pane" } else { "Split" },
                            if split { primary } else { secondary },
                        )
                        .on_click(cx.listener(|v, _, _, cx| v.toggle_split(cx))),
                    )
                    .child(
                        button_variant(
                            "preview",
                            if self.preview_on {
                                "Hide preview"
                            } else {
                                "Preview"
                            },
                            secondary,
                        )
                        .on_click(cx.listener(|v, _, _, cx| v.toggle_preview(cx))),
                    ),
            )
            .child(
                row()
                    .gap_1()
                    .child(action_button(
                        "back",
                        "←",
                        secondary,
                        available(!busy && self.tab().cursor > 0),
                        cx.listener(|v, _, _, cx| v.history(Visit::Back, cx)),
                    ))
                    .child(action_button(
                        "forward",
                        "→",
                        secondary,
                        available(!busy && self.tab().cursor + 1 < self.tab().history.len()),
                        cx.listener(|v, _, _, cx| v.history(Visit::Forward, cx)),
                    ))
                    .child(action_button(
                        "up",
                        "↑",
                        secondary,
                        available(!busy && self.tab().path.parent().is_some()),
                        cx.listener(|v, _, _, cx| v.up(cx)),
                    ))
                    .child(action_button(
                        "refresh",
                        "↻",
                        secondary,
                        available(!busy),
                        cx.listener(|v, _, _, cx| v.history(Visit::Refresh, cx)),
                    ))
                    .child(div().flex_1().min_w(px(100.)).child(self.address.clone()))
                    .child(action_button(
                        "go",
                        "Go",
                        primary,
                        available(!busy),
                        cx.listener(|v, _, _, cx| v.go(cx)),
                    ))
                    .child(div().w(px(210.)).child(self.filter.clone())),
            )
            .child(
                row()
                    .gap_1()
                    .flex_wrap()
                    .child(action_button(
                        "new-folder",
                        "New folder",
                        secondary,
                        available(ready && self.tab().directory.is_some()),
                        cx.listener(|v, _, w, cx| v.name_dialog(Effect::CreateFolder, w, cx)),
                    ))
                    .child(action_button(
                        "open",
                        "Open",
                        secondary,
                        available(ready && selected.is_some()),
                        cx.listener(|v, _, _, cx| v.open_selected(cx)),
                    ))
                    .when(
                        selected.is_some_and(|e| {
                            e.kind == Kind::File && bd_files::open_viewer::supported(&e.path)
                        }),
                        |d| {
                            d.child(action_button(
                                "viewer",
                                "Viewer",
                                secondary,
                                available(ready),
                                cx.listener(|v, _, _, cx| v.open_viewer(cx)),
                            ))
                        },
                    )
                    .child(action_button(
                        "open-with",
                        "Open With…",
                        secondary,
                        available(ready && selected.is_some_and(|e| e.kind == Kind::File)),
                        cx.listener(|v, _, w, cx| v.open_with(w, cx)),
                    ))
                    .child(action_button(
                        "trash-list",
                        "Trash",
                        secondary,
                        available(ready),
                        cx.listener(|v, _, w, cx| v.browse_trash(w, cx)),
                    ))
                    .child(action_button(
                        "drives",
                        "Drives",
                        secondary,
                        available(ready),
                        cx.listener(|v, _, w, cx| v.browse_drives(w, cx)),
                    ))
                    .child(action_button(
                        "rename",
                        "Rename",
                        secondary,
                        available(ready && selected.is_some()),
                        cx.listener(|v, _, w, cx| v.name_dialog(Effect::Rename, w, cx)),
                    ))
                    .child(action_button(
                        "copy",
                        "Copy to other pane",
                        secondary,
                        available(
                            ready && other_ready && selected.is_some_and(|e| e.kind == Kind::File),
                        ),
                        cx.listener(|v, _, w, cx| v.transfer(Effect::Copy, w, cx)),
                    ))
                    .child(action_button(
                        "move",
                        "Move to other pane",
                        secondary,
                        available(ready && other_ready && selected.is_some()),
                        cx.listener(|v, _, w, cx| v.transfer(Effect::Move, w, cx)),
                    ))
                    .child(action_button(
                        "trash",
                        "Move to Trash",
                        secondary,
                        available(ready && selected.is_some()),
                        cx.listener(|v, _, w, cx| v.trash(w, cx)),
                    ))
                    .child(div().flex_1())
                    .child(
                        button_variant(
                            "hidden",
                            if self.tab().hidden {
                                "Hide hidden"
                            } else {
                                "Show hidden"
                            },
                            secondary,
                        )
                        .on_click(cx.listener(|v, _, _, cx| v.toggle_hidden(cx))),
                    ),
            )
    }
    fn places(&self, cx: &mut Context<Self>) -> Div {
        let mut places = col()
            .w(px(158.))
            .flex_none()
            .gap_1()
            .p_3()
            .bg(color(Role::Panel))
            .child(section_label("Places"));
        if let Some(home) = &self.home {
            for (index, (label, path)) in [
                ("Home", home.clone()),
                ("Documents", home.join("Documents")),
                ("Downloads", home.join("Downloads")),
                ("Pictures", home.join("Pictures")),
                ("Music", home.join("Music")),
                ("Root", std::path::PathBuf::from("/")),
            ]
            .into_iter()
            .enumerate()
            {
                places = places.child(
                    div()
                        .id(("place", index))
                        .cursor_pointer()
                        .rounded_md()
                        .px_2()
                        .py_2()
                        .hover(|d| d.bg(color(Role::Hover)))
                        .when(self.tab().path == path, |d| d.bg(color(Role::Focus)))
                        .child(label)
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
        places
            .child(div().flex_1())
            .child(muted("Ctrl+L  Location"))
            .child(muted("Ctrl+F  Filter"))
            .child(muted("Ctrl+T  New tab"))
            .child(muted("F2  Rename"))
    }
    fn pane(&self, index: usize, cx: &mut Context<Self>) -> Div {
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
        let list = bd_gui::interaction::virtual_list(
            if index == 0 {
                "left-files"
            } else {
                "right-files"
            },
            tab.visible.len(),
            &pane.scroll,
            move |row_index, _, cx| {
                let v = host.read(cx);
                let tab = v.panes[index].tab();
                let Some(e) = tab.row(row_index) else {
                    return div().h(px(34.)).into_any_element();
                };
                let selected = tab.selection.as_ref() == Some(&e.path);
                let label = e.display();
                let kind = e.kind;
                let clicked = host.clone();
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
                            .child(kind.label()),
                    )
                })
                .on_click(move |event, w, cx| {
                    clicked.update(cx, |v, cx| {
                        v.select(index, row_index, w, cx);
                        if event.click_count() >= 2 {
                            v.open_selected(cx)
                        }
                    })
                })
                .into_any_element()
            },
        );
        let empty = if tab.busy {
            "Loading folder…"
        } else if tab.directory.is_none() {
            "No folder loaded"
        } else if tab.filter.is_empty() {
            "Empty folder"
        } else {
            "No matching files"
        };
        col()
            .flex_1()
            .min_w(px(150.))
            .min_h(px(0.))
            .gap_1()
            .border_1()
            .border_color(color(if is_active {
                Role::Accent
            } else {
                Role::Border
            }))
            .rounded_md()
            .p_2()
            .child(tabs)
            .child(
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
                            .child("Name")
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
                            .child("Size")
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.set_active(index, cx);
                                v.sort(Sort::Size, cx)
                            })),
                    )
                    .when(show_type, |d| d.child(div().w(px(65.)).child("Type"))),
            )
            .child(divider_h())
            .when_some(tab.error.as_ref(), |d, e| {
                d.child(bd_gui::banner(e.clone(), Role::Error))
            })
            .child(div().flex_1().min_h(px(60.)).when_else(
                tab.visible.is_empty(),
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
            ))
            .child(muted(format!(
                "{} of {} items{}{}",
                tab.visible.len(),
                tab.directory.as_ref().map_or(0, |d| d.entries.len()),
                if tab.busy { " · loading" } else { "" },
                tab.directory
                    .as_ref()
                    .filter(|d| d.skipped > 0)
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
                let (effect, source, destination) = match review {
                    Review::File(p) => (
                        format!("{:?}", p.effect()),
                        p.source().map(|p| p.display().to_string()),
                        p.destination().display().to_string(),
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
                };
                (
                    "Review file operation",
                    col()
                        .gap_3()
                        .child(format!("Action: {effect}"))
                        .when_some(source, |d, s| d.child(section_label("Source")).child(s))
                        .child(section_label("Destination"))
                        .child(destination)
                        .child(muted(
                            "Apply is explicit; existing destinations are never overwritten.",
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
                .child(self.chrome(window))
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
        let preview = self.preview_on
            && window.viewport_size().width >= px(if self.split { 1120. } else { 750. });
        let root = keyboard_group(div().relative())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .flex()
            .flex_col()
            .bg(bd_gui::canvas_bg())
            .text_color(color(Role::Body))
            .child(self.chrome(window))
            .child(self.top(cx))
            .child(divider_h())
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
            .child(divider_h())
            .child(
                row()
                    .px_3()
                    .py_1()
                    .child(div().flex_1().text_color(color(Role::Muted)).child(
                        if self.status.is_empty() {
                            format!(
                                "{} pane active · read-only until Apply",
                                if self.active == 0 { "Left" } else { "Right" }
                            )
                        } else {
                            self.status.clone()
                        },
                    ))
                    .child(muted(if self.effect_busy {
                        "Working…"
                    } else {
                        "Baby Dragon"
                    })),
            );
        root.children(resize_grips(window)).into_any_element()
    }
}
