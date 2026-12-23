use std::time::{Duration, Instant};

use gpui_kit::{App, Window};

pub struct FrameRateIndicator {
    sampled_at: Instant,
    presented_frames: u64,
    displayed_fps: Option<u64>,
}

impl FrameRateIndicator {
    const UPDATE_INTERVAL: Duration = Duration::from_secs(1);
    pub const INITIAL_TITLE: &str = "Arbor · — FPS";

    pub fn new(window: &Window) -> Self {
        Self {
            sampled_at: Instant::now(),
            presented_frames: Self::presented_frames(window),
            displayed_fps: None,
        }
    }

    pub fn start(mut self, window: &Window, cx: &App) {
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
