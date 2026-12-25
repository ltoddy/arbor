use std::path::PathBuf;

use gpui_kit::{
    App, AppContext as _, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

use crate::workspace::WorkspaceView;

pub fn open(explicit_path: Option<PathBuf>, restore_path: Option<PathBuf>, cx: &mut App) {
    let restore_path = restore_path.filter(|_| explicit_path.is_none());
    gpui_kit::open_window(options(cx), cx, move |window, cx| {
        cx.new(|cx| {
            let mut workspace = WorkspaceView::new(explicit_path, window, cx);
            if let Some(path) = restore_path {
                workspace.restore_repository(path, window, cx);
            }
            workspace
        })
    })
    .detach_and_log_err(cx);
}

fn options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(1120.), px(720.)), cx)),
        window_min_size: Some(size(px(760.), px(420.))),
        titlebar: Some(TitlebarOptions { title: Some("Arbor".into()), ..Default::default() }),
        ..Default::default()
    }
}
