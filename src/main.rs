mod changes;
mod frame_rate_indicator;
mod i18n;
mod repository;
mod settings;
mod theme;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use gpui_kit::{
    App, AppContext as _, KeyBinding, QuitMode, TaskExt as _, TitlebarOptions, WindowBounds,
    WindowOptions, px, size,
};

use crate::changes::{
    ChangesView, OpenRepository, RefreshChanges, ToggleChangesSidebar, ToggleHistoryPanel,
};
use crate::frame_rate_indicator::FrameRateIndicator;
use crate::repository::check_worktree;
use crate::settings::OpenSettings;

#[cfg(target_os = "macos")]
gpui_kit::actions!(arbor, [Quit]);

#[cfg(target_os = "macos")]
impl Quit {
    fn new() -> Self {
        Self
    }
}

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

#[cfg(target_os = "macos")]
pub fn setup_app_menu(cx: &mut App) {
    use gpui_kit::{Menu, MenuItem};

    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.bind_keys([KeyBinding::new("cmd-q", Quit::new(), None)]);
    cx.set_menus([
        Menu::new("Arbor").items([
            MenuItem::action(crate::i18n::menu_settings(), OpenSettings::new()),
            MenuItem::separator(),
            MenuItem::action(crate::i18n::quit_arbor(), Quit::new()),
        ]),
        Menu::new(crate::i18n::menu_file()).items([
            MenuItem::action(crate::i18n::open_repository_menu(), OpenRepository::new()),
            MenuItem::action(crate::i18n::refresh_changes_menu(), RefreshChanges::new()),
        ]),
        Menu::new(crate::i18n::menu_view()).items([
            MenuItem::action(crate::i18n::toggle_changes_sidebar(), ToggleChangesSidebar::new()),
            MenuItem::action(crate::i18n::toggle_history_panel(), ToggleHistoryPanel::new()),
        ]),
    ]);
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
            let (open, refresh, preferences, sidebar, history) = if cfg!(target_os = "macos") {
                ("cmd-o", "cmd-r", "cmd-,", "cmd-shift-b", "cmd-shift-h")
            } else {
                ("ctrl-o", "ctrl-r", "ctrl-,", "ctrl-shift-b", "ctrl-shift-h")
            };
            cx.bind_keys([
                KeyBinding::new(open, OpenRepository::new(), None),
                KeyBinding::new(refresh, RefreshChanges::new(), None),
                KeyBinding::new(preferences, OpenSettings::new(), None),
                KeyBinding::new(sidebar, ToggleChangesSidebar::new(), None),
                KeyBinding::new(history, ToggleHistoryPanel::new(), None),
            ]);
            #[cfg(target_os = "macos")]
            setup_app_menu(cx);
            gpui_kit::open_window(new_window_options(cx), cx, move |window, cx| {
                FrameRateIndicator::new(window).start(window, cx);
                cx.new(|cx| ChangesView::new(path, window, cx))
            })
            .detach_and_log_err(cx);
        });
    ExitCode::SUCCESS
}
