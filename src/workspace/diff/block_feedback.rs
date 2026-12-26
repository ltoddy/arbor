use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::diff::DiffSide;
use gpui_kit::component::input::{EditorState, RopeExt as _};
use gpui_kit::{
    App, Bounds, Context, Empty, Hsla, Instant, IntoElement, ParentElement as _, Pixels, Render,
    ShapedLine, Styled as _, TextAlign, TextRun, WeakEntity, Window, canvas, div, fill, font,
    point, px, size,
};

use crate::repository::DiffAction;
use crate::workspace::diff::LINE_TINT_OPACITY;
use crate::workspace::diff::split_connector::{band_y, clipped_band};
use crate::workspace::diff::split_pane::PANE_TAB_WIDTH;

const FADE_DURATION: Duration = Duration::from_millis(160);
const FADE_OPACITY: f32 = 0.36;
const TRANSFER_DURATION: Duration = Duration::from_millis(220);
const DEPARTURE_DURATION: Duration = Duration::from_millis(180);
const TRAVEL_END: f32 = 0.78;
const MAX_PREVIEW_ROWS: usize = 48;
const MAX_PREVIEW_BYTES: usize = 8 * 1024;

#[derive(Clone, Debug)]
pub enum BlockFeedbackShape {
    Marker(Bounds<Pixels>),
    Connector { bounds: Bounds<Pixels>, left: Range<Pixels>, right: Range<Pixels> },
    StageTransfer(Rc<StageTransfer>),
}

impl BlockFeedbackShape {
    pub fn marker(bounds: Bounds<Pixels>) -> Self {
        Self::Marker(bounds)
    }

    pub fn connector(bounds: Bounds<Pixels>, left: Range<Pixels>, right: Range<Pixels>) -> Self {
        Self::Connector { bounds, left, right }
    }

    pub fn stage_transfer(
        fallback: Self,
        endpoints: [TransferEndpoint; 2],
        source: &EditorState,
        window: &Window,
        cx: &App,
    ) -> Self {
        Self::stage_slide(fallback, endpoints, source, TRANSFER_DURATION, window, cx)
    }

    pub fn stage_departure(
        fallback: Self,
        endpoints: [TransferEndpoint; 2],
        source: &EditorState,
        window: &Window,
        cx: &App,
    ) -> Self {
        Self::stage_slide(fallback, endpoints, source, DEPARTURE_DURATION, window, cx)
    }

    fn stage_slide(
        fallback: Self,
        endpoints: [TransferEndpoint; 2],
        source: &EditorState,
        duration: Duration,
        window: &Window,
        cx: &App,
    ) -> Self {
        match CodePreview::new(source, &endpoints[1].rows, window, cx) {
            Some(preview) => Self::StageTransfer(Rc::new(StageTransfer::new(
                endpoints, preview, fallback, duration,
            ))),
            None => fallback,
        }
    }

    fn duration(&self) -> Duration {
        match self {
            Self::StageTransfer(transfer) => transfer.duration,
            _ => FADE_DURATION,
        }
    }

    fn paint(
        &self,
        clip: Bounds<Pixels>,
        progress: f32,
        color: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) {
        match self {
            Self::Marker(bounds) => {
                let marker = bounds.intersect(&clip);
                if !marker.is_empty() {
                    window.paint_quad(fill(marker, color.opacity(fade_opacity(progress))));
                }
            },
            Self::Connector { bounds, left, right } => {
                if let Some(path) =
                    clipped_band(*bounds, bounds.intersect(&clip), left.clone(), right.clone())
                {
                    window.paint_path(path, color.opacity(fade_opacity(progress)));
                }
            },
            Self::StageTransfer(transfer) => transfer.paint(clip, progress, color, window, cx),
        }
    }
}

#[derive(Debug)]
pub struct TransferEndpoint {
    editor: WeakEntity<EditorState>,
    rows: Range<usize>,
}

impl TransferEndpoint {
    pub fn new(editor: WeakEntity<EditorState>, rows: Range<usize>) -> Self {
        Self { editor, rows }
    }

    fn bounds(
        &self,
        side: DiffSide,
        height: Pixels,
        clip: Bounds<Pixels>,
        cx: &App,
    ) -> Option<Bounds<Pixels>> {
        let editor = self.editor.upgrade()?;
        let editor = editor.read(cx);
        let pane = editor.input_bounds().intersect(&clip);
        let x =
            editor.text_bounds()?.left() + editor.text_origin_offset()? + editor.scroll_offset().x;
        let y = if self.rows.is_empty() {
            band_y(editor, &self.rows, pane)?.start
        } else {
            let first = editor.row_bounds(self.rows.start)?;
            let last = editor.row_bounds(self.rows.end - 1)?;
            let map = editor.display_map();
            if self.rows.clone().any(|row| map.is_buffer_line_hidden(row))
                || last.bottom() > pane.bottom()
            {
                return None;
            }
            first.top()
        };
        let right = pane.right().min(
            editor.input_bounds().right()
                - if side == DiffSide::Original { editor.line_number_width() } else { px(0.) },
        );
        (x >= pane.left() && right > x && y >= pane.top() && y + height <= pane.bottom())
            .then(|| Bounds::new(point(x, y), size(right - x, height)))
    }
}

#[derive(Debug)]
pub struct StageTransfer {
    endpoints: [TransferEndpoint; 2],
    preview: CodePreview,
    fallback: BlockFeedbackShape,
    duration: Duration,
}

impl StageTransfer {
    fn new(
        endpoints: [TransferEndpoint; 2],
        preview: CodePreview,
        fallback: BlockFeedbackShape,
        duration: Duration,
    ) -> Self {
        Self { endpoints, preview, fallback, duration }
    }

    fn paint(
        &self,
        clip: Bounds<Pixels>,
        progress: f32,
        color: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) {
        let height = self.preview.height();
        let [left, right] = &self.endpoints;
        let (Some(left), Some(right)) = (
            left.bounds(DiffSide::Original, height, clip, cx),
            right.bounds(DiffSide::Modified, height, clip, cx),
        ) else {
            self.fallback.paint(clip, progress, color, window, cx);
            return;
        };
        let t = (progress / TRAVEL_END).min(1.);
        let eased = t * t * (3. - 2. * t);
        let origin = right.origin + (left.origin - right.origin) * eased;
        let width = self.preview.width.min(left.size.width).min(right.size.width);
        let bounds = Bounds::new(origin, size(width, height));
        self.preview.paint(bounds, clip, color, window, cx);
    }
}

#[derive(Debug)]
struct CodePreview {
    lines: Vec<ShapedLine>,
    line_height: Pixels,
    width: Pixels,
}

impl CodePreview {
    fn new(editor: &EditorState, rows: &Range<usize>, window: &Window, cx: &App) -> Option<Self> {
        if rows.is_empty() || rows.len() > MAX_PREVIEW_ROWS {
            return None;
        }
        let source = editor.text();
        if source.slice_lines(rows.clone()).len() > MAX_PREVIEW_BYTES {
            return None;
        }
        let line_height = editor.line_height()?;
        let font_size = cx.theme().mono_font_size;
        let font = font(cx.theme().mono_font_family.clone());
        let foreground = crate::theme::editor_foreground(cx);
        let mut width = font_size;
        let lines = rows
            .clone()
            .map(|row| {
                let text = source.slice_line(row).to_string();
                let text = expand_tabs(text.trim_end_matches('\r'));
                let run = TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color: foreground,
                    ..TextRun::default()
                };
                let line = window.text_system().shape_line(text.into(), font_size, &[run], None);
                width = width.max(line.width() + font_size * 0.5);
                line
            })
            .collect();
        Some(Self { lines, line_height, width })
    }

    fn height(&self) -> Pixels {
        self.line_height * self.lines.len() as f32
    }

    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        clip: Bounds<Pixels>,
        color: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut mask = window.content_mask();
        mask.bounds = bounds.intersect(&clip);
        if mask.bounds.is_empty() {
            return;
        }
        let background =
            crate::theme::editor_surface(cx).blend(color.opacity(LINE_TINT_OPACITY * 2.));
        window.with_content_mask(Some(mask), |window| {
            window.paint_quad(fill(bounds, background));
            for (row, line) in self.lines.iter().enumerate() {
                let origin = point(bounds.left(), bounds.top() + self.line_height * row as f32);
                let _ = line.paint(origin, self.line_height, TextAlign::Left, None, window, cx);
            }
        });
    }
}

fn expand_tabs(text: impl AsRef<str>) -> String {
    let text = text.as_ref();
    if !text.contains('\t') {
        return text.to_owned();
    }
    let mut output = String::with_capacity(text.len());
    let mut column = 0;
    for character in text.chars() {
        if character == '\t' {
            let count = PANE_TAB_WIDTH - column % PANE_TAB_WIDTH;
            output.extend(std::iter::repeat_n(' ', count));
            column += count;
        } else {
            output.push(character);
            column += 1;
        }
    }
    output
}

fn fade_opacity(progress: f32) -> f32 {
    FADE_OPACITY * (1. - progress * progress)
}

#[derive(Debug)]
pub struct BlockFeedback {
    shape: BlockFeedbackShape,
    action: DiffAction,
    started: Instant,
}

impl BlockFeedback {
    pub fn new(shape: BlockFeedbackShape, action: DiffAction, cx: &App) -> Self {
        Self { shape, action, started: cx.background_executor().now() }
    }

    pub fn remaining(&self, cx: &App) -> Duration {
        let elapsed = cx.background_executor().now().saturating_duration_since(self.started);
        self.shape.duration().saturating_sub(elapsed)
    }
}

impl Render for BlockFeedback {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let elapsed = cx.background_executor().now().saturating_duration_since(self.started);
        let duration = self.shape.duration();
        if cx.reduce_motion() || elapsed >= duration {
            return Empty.into_any_element();
        }
        let progress = elapsed.as_secs_f32() / duration.as_secs_f32();
        let theme = cx.theme();
        let color = match self.action {
            DiffAction::Stage => theme.success,
            DiffAction::Unstage => theme.info,
            DiffAction::DiscardBlock => return Empty.into_any_element(),
        };
        let shape = self.shape.clone();
        let opacity = match shape {
            BlockFeedbackShape::StageTransfer(_) => ((1. - progress) / (1. - TRAVEL_END)).min(1.),
            _ => 1.,
        };
        div()
            .size_full()
            .opacity(opacity)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        let clip = bounds.intersect(&window.content_mask().bounds);
                        if !clip.is_empty() {
                            shape.paint(clip, progress, color, window, cx);
                            window.request_animation_frame();
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
