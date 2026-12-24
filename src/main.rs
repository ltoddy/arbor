mod desktop_commands;
mod i18n;
mod repository;
mod settings;
mod theme;
mod window;
mod workspace;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use gpui_kit::QuitMode;

use crate::repository::check_worktree;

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
            window::open(path, cx);
        });
    ExitCode::SUCCESS
}
