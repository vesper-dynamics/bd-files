//! Scrollable picker dialogs: choices stay tied to the reviewed model.
use super::{FilesView, render::muted};
use bd_files::{associations::Choices, catalog::bytes, drives::Drive, trash_restore::Item};
use bd_gui::{ButtonVariant, button_variant, col, row};
use bd_gui::{
    prelude::*,
    ui::{Context, Div, div, px},
};

pub(super) fn trash_list(items: &[Item], cx: &mut Context<FilesView>) -> Div {
    col()
        .gap_2()
        .child(muted(
            "Restore to the original location only; no overwrites. Invalid metadata is omitted.",
        ))
        .child(
            div()
                .id("trash-scroll")
                .max_h(px(350.))
                .overflow_y_scroll()
                .children(items.iter().enumerate().take(500).map(|(i, item)| {
                    row()
                        .id(("trash-item", i))
                        .gap_2()
                        .child(
                            col()
                                .flex_1()
                                .min_w(px(0.))
                                .child(item.original.display().to_string())
                                .child(muted(item.deleted.clone())),
                        )
                        .child(
                            button_variant("restore", "Review restore", ButtonVariant::Secondary)
                                .on_click(cx.listener(move |v, _, _, cx| v.review_restore(i, cx))),
                        )
                })),
        )
        .when(items.len() > 500, |d| {
            d.child(muted("Showing the 500 most recent recoverable items."))
        })
        .when(items.is_empty(), |d| {
            d.child(muted("Trash is empty or no recoverable items."))
        })
}
pub(super) fn open_with(choices: &Choices, cx: &mut Context<FilesView>) -> Div {
    col()
        .gap_2()
        .child(format!("{} · {}", choices.entry.display(), choices.mime))
        .child(muted(format!(
            "Current default: {}",
            choices.default.as_deref().unwrap_or("None")
        )))
        .child(
            div()
                .id("apps-scroll")
                .max_h(px(350.))
                .overflow_y_scroll()
                .children(choices.apps.iter().enumerate().map(|(i, app)| {
                    let open = app.clone();
                    let default = app.clone();
                    row()
                        .id(("mime-app", i))
                        .gap_2()
                        .child(div().flex_1().min_w(px(0.)).child(app.id.clone()))
                        .child(
                            button_variant("app-open", "Open once", ButtonVariant::Secondary)
                                .on_click(
                                    cx.listener(move |v, _, _, cx| v.review_app(&open, false, cx)),
                                ),
                        )
                        .child(
                            button_variant("app-default", "Set default", ButtonVariant::Secondary)
                                .on_click(
                                    cx.listener(move |v, _, _, cx| {
                                        v.review_app(&default, true, cx)
                                    }),
                                ),
                        )
                })),
        )
        .when(choices.apps.is_empty(), |d| {
            d.child(muted("No registered applications."))
        })
}
pub(super) fn drives(items: &[Drive], cx: &mut Context<FilesView>) -> Div {
    col()
        .gap_2()
        .child(muted(
            "Only removable filesystems. Mount and unmount require Apply.",
        ))
        .child(
            div()
                .id("drives-scroll")
                .max_h(px(350.))
                .overflow_y_scroll()
                .children(items.iter().enumerate().map(|(i, item)| {
                    col()
                        .id(("drive-row", i))
                        .gap_1()
                        .child(
                            row()
                                .gap_2()
                                .child(
                                    col()
                                        .flex_1()
                                        .child(format!("{} {}", item.device.display(), item.label))
                                        .child(muted(bytes(item.size))),
                                )
                                .child(
                                    button_variant(
                                        "drive-effect",
                                        if item.mounts.is_empty() {
                                            "Mount…"
                                        } else {
                                            "Unmount…"
                                        },
                                        ButtonVariant::Secondary,
                                    )
                                    .on_click(
                                        cx.listener(move |v, _, _, cx| v.review_drive(i, cx)),
                                    ),
                                ),
                        )
                        .children(item.mounts.iter().enumerate().map(|(j, p)| {
                            div().id(("mount", j)).child(
                                button_variant(
                                    "mount-path",
                                    format!("Browse {}", p.display()),
                                    ButtonVariant::Secondary,
                                )
                                .on_click(
                                    cx.listener(move |v, _, w, cx| v.browse_mount(i, j, w, cx)),
                                ),
                            )
                        }))
                })),
        )
        .when(items.is_empty(), |d| {
            d.child(muted("No removable filesystems."))
        })
}
