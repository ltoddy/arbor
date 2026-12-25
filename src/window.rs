use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::{
    App, AppContext as _, TaskExt as _, TitlebarOptions, Window, WindowBounds, WindowOptions, px,
    size,
};

use crate::workspace::WorkspaceView;

pub fn open(explicit_path: Option<PathBuf>, restore_path: Option<PathBuf>, cx: &mut App) {
    let restore_path = restore_path.filter(|_| explicit_path.is_none());
    gpui_kit::open_window(options(cx), cx, move |window, cx| {
        FrameRateIndicator::new(window).start(window, cx);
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
        titlebar: Some(TitlebarOptions {
            title: Some(FrameRateIndicator::INITIAL_TITLE.into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

struct FrameRateIndicator {
    sampled_at: Instant,
    presented_frames: u64,
    displayed_fps: Option<u64>,
}

impl FrameRateIndicator {
    const UPDATE_INTERVAL: Duration = Duration::from_secs(1);
    const INITIAL_TITLE: &str = "Arbor · — FPS";

    fn new(window: &Window) -> Self {
        Self {
            sampled_at: Instant::now(),
            presented_frames: Self::presented_frames(window),
            displayed_fps: None,
        }
    }

    fn start(mut self, window: &Window, cx: &App) {
        window
            .spawn(cx, async move |cx| {
                loop {
                    cx.background_executor().timer(Self::UPDATE_INTERVAL).await;
                    if cx.update(|window, _| self.update(window)).is_err() {
                        break;
                    }
                }
            })
            .detach();
    }

    fn update(&mut self, window: &mut Window) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.sampled_at);
        let presented_frames = Self::presented_frames(window);
        let frames = presented_frames.saturating_sub(self.presented_frames);
        self.sampled_at = now;
        self.presented_frames = presented_frames;

        let fps = (frames as f64 / elapsed.as_secs_f64()).round() as u64;
        if self.displayed_fps != Some(fps) {
            window.set_window_title(&format!("Arbor · {fps} FPS"));
            self.displayed_fps = Some(fps);
        }
    }

    fn presented_frames(window: &Window) -> u64 {
        window
            .frame_duration_snapshot()
            .by_refresh_interval
            .iter()
            .map(|frames| frames.frames_on_time + frames.frames_late + frames.frames_unmeasured)
            .sum()
    }
}
