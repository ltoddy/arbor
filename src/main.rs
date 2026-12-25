mod assets;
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

use crate::assets::AppAssets;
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
    let explicit_path = path.map(PathBuf::from);
    gpui_kit::application()
        .with_assets(AppAssets::new())
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::install(cx);
            settings::init(cx);
            let restore_path =
                if explicit_path.is_none() { settings::last_repository(cx) } else { None };
            desktop_commands::register(cx);
            desktop_commands::rebuild_menus(cx);
            window::open(explicit_path, restore_path, cx);
        });
    ExitCode::SUCCESS
}
