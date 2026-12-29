//! Explicit GUI entry point, or a synthetic headless paint smoke.
mod view;
use gpui::{App, AppContext};
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let mut headless = false;
    let mut services = false;
    let mut start = None;
    for arg in args.by_ref() {
        if arg == "--help" || arg == "-h" {
            println!(
                "bd-files [FOLDER]\nNative Baby Dragon folder browser. File mutations require explicit review and apply."
            );
            return;
        }
        if arg == "--headless-services-check" {
            services = true;
            headless = true;
            continue;
        }
        if arg == "--headless-check" {
            headless = true;
            continue;
        }
        if start.is_some() {
            eprintln!("Usage: bd-files [FOLDER]");
            std::process::exit(2)
        }
        start = Some(PathBuf::from(arg));
    }
    // A headless test must be explicitly rooted at a synthetic fixture.
    if headless && start.is_none() {
        eprintln!("--headless-check requires a fixture folder");
        std::process::exit(2)
    }
    let start = start
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/"));
    let app = if headless {
        gpui_platform::headless()
    } else {
        bd_gui::application()
    };
    let passed = std::rc::Rc::new(std::cell::Cell::new(false));
    let result = passed.clone();
    app.run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        bd_gui::start_theme_sync(cx, bd_gui::DesktopTheme::Vesper, None);
        let Ok(spec) = bd_gui::AppWindowSpec::standard("org.babydragon.files") else {
            cx.quit();
            return;
        };
        let mut options = spec.options(cx, None);
        #[cfg(target_os = "linux")]
        {
            options.window_background = gpui::WindowBackgroundAppearance::Transparent;
        }
        let opened = cx.open_window(options, move |window, cx| {
            window.set_window_title("Baby Dragon Files");
            cx.new(|cx| view::FilesView::new(start, window, cx))
        });
        cx.spawn(async move |cx| {
            match opened.await {
                Ok(window) => {
                    cx.update(|cx| cx.activate(true));
                    if headless {
                        // Wait for the background catalog, then paint a real frame.
                        let mut phase = 0;
                        for _ in 0..200 {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(25))
                                .await;
                            let ready = cx.update(|app| {
                                window
                                    .update(app, |view, w, cx| {
                                        if services {
                                            view.smoke_services(&mut phase, w, cx)
                                        } else {
                                            view.smoke_ready()
                                        }
                                    })
                                    .unwrap_or(false)
                            });
                            if ready {
                                result.set(true);
                                break;
                            }
                        }
                        cx.update(|cx| cx.quit());
                    }
                }
                Err(e) => {
                    eprintln!("Cannot open Files: {e}");
                    cx.update(|cx| cx.quit());
                }
            }
        })
        .detach();
    });
    if headless && !passed.get() {
        eprintln!("File browser smoke did not load fixture");
        std::process::exit(1)
    }
    if headless {
        println!(
            "{}",
            if services {
                "PASS headless Open With and Trash review surfaces; cancelled both"
            } else {
                "PASS headless file browser window loaded fixture"
            }
        )
    }
}
