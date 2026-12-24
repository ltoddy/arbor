mod changes;
mod desktop_commands;
mod frame_rate_indicator;
mod i18n;
mod repository;
mod settings;
mod theme;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use gpui_kit::{
    App, AppContext as _, QuitMode, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, px,
    size,
};

use crate::changes::ChangesView;
use crate::frame_rate_indicator::FrameRateIndicator;
use crate::repository::check_worktree;

fn new_window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(1120.), px(720.)), cx)),
        window_min_size: Some(size(px(760.), px(420.))),
        titlebar: Some(TitlebarOptions {
            title: Some(FrameRateIndicator::INITIAL_TITLE.into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let path = args.next();
    if path.as_deref().is_some_and(|arg| arg == "--check-repository") {
        let Some(path) = args.next() else {
            eprintln!("arbor: missing repository path");
            return ExitCode::FAILURE;
        };
        return match check_worktree(path) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("arbor: {error}");
                ExitCode::FAILURE
            },
        };
    }
    let path = path.map(PathBuf::from);
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::install(cx);
            settings::init(cx);
            let path = match path {
                Some(path) => Some(path),
                None => settings::last_repository(cx).filter(|path| check_worktree(path).is_ok()),
            };
            desktop_commands::register(cx);
            desktop_commands::rebuild_menus(cx);
            gpui_kit::open_window(new_window_options(cx), cx, move |window, cx| {
                FrameRateIndicator::new(window).start(window, cx);
                cx.new(|cx| ChangesView::new(path, window, cx))
            })
            .detach_and_log_err(cx);
        });
    ExitCode::SUCCESS
}
