use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::diff::{
    DiffFile, DiffGutterMarker, DiffLinePosition, DiffLineRange, DiffSide,
};
use gpui_kit::component::input::EditorState;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Div, DragMoveEvent, EmptyView,
    Entity, EntityId, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Pixels, Rems, Render, Role,
    ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled, Subscription,
    TestSupportExt as _, Window, canvas, div, point, px, rems, size,
};

use self::connector::{band_y, boundary_lines, connector, visible_changes};
use self::document::ContinuousDocument;
use self::interaction::SelectionState;
use self::pane::Pane;
use self::scroll::ScrollLink;

mod connector;
pub mod document;
mod interaction;
mod pane;
mod scroll;

const SIDES: [DiffSide; 2] = [DiffSide::Original, DiffSide::Modified];
const CONNECTOR_WIDTH: Rems = rems(2.75);
const PANE_BASE_WIDTH: Rems = rems(6.);
const BLOCK_CONTROL_SIZE: Rems = rems(1.25);
const BLOCK_CONTROL_INSET: Rems = rems(0.125);
const LINE_TINT_OPACITY: f32 = 0.12;
pub const CENTERED_SPLIT: f32 = 0.5;

fn index(side: DiffSide) -> usize {
    match side {
        DiffSide::Original => 0,
        DiffSide::Modified => 1,
    }
}

fn opposite(side: DiffSide) -> DiffSide {
    SIDES[1 - index(side)]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContinuousSelection {
    position: DiffLinePosition,
    lines: Option<DiffLineRange>,
}

impl ContinuousSelection {
    fn new(position: DiffLinePosition, lines: Option<DiffLineRange>) -> Self {
        Self { position, lines }
    }

    pub fn position(&self) -> &DiffLinePosition {
        &self.position
    }

    pub fn lines(&self) -> Option<&DiffLineRange> {
        self.lines.as_ref()
    }
}

pub struct SplitChanged(f32);

impl SplitChanged {
    fn new(ratio: f32) -> Self {
        Self(ratio)
    }

    pub fn ratio(&self) -> f32 {
        self.0
    }
}

struct ResizeDiff(EntityId);

impl ResizeDiff {
    fn new(view: EntityId) -> Self {
        Self(view)
    }
}

pub struct ContinuousDiff {
    document: Arc<ContinuousDocument>,
    path: SharedString,
    panes: [Pane; 2],
    rows: [usize; 2],
    split_ratio: f32,
    splitter_focus: FocusHandle,
    splitter_bounds: Rc<Cell<Bounds<Pixels>>>,
    grab_offset: Pixels,
    active: DiffSide,
    scroll: ScrollLink,
    selection: SelectionState,
    _observations: [Subscription; 2],
}

impl ContinuousDiff {
    pub fn new(
        document: Arc<ContinuousDocument>,
        file: &DiffFile,
        split_ratio: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let path = file.path().clone();
        let panes = SIDES.map(|side| {
            Pane::new(side, document.clone(), path.clone(), file.language(), window, cx)
        });
        let rows = SIDES.map(|side| document.row_count(side));
        let active = if rows[1] == 0 { DiffSide::Original } else { DiffSide::Modified };
        let observations = SIDES.map(|side| {
            cx.observe_in(panes[index(side)].editor(), window, move |this, _, window, cx| {
                interaction::observe(this, side, window, cx);
                scroll::observe(this, side, cx);
            })
        });
        Self {
            document,
            path,
            panes,
            rows,
            split_ratio,
            splitter_focus: cx.focus_handle().tab_stop(true),
            splitter_bounds: Rc::default(),
            grab_offset: px(0.),
            active,
            scroll: ScrollLink::new(active),
            selection: SelectionState::default(),
            _observations: observations,
        }
    }

    fn editor(&self, side: DiffSide) -> &Entity<EditorState> {
        self.panes[index(side)].editor()
    }

    #[cfg(all(test, feature = "driver"))]
    pub fn text(&self, side: DiffSide) -> &str {
        self.document.text(side)
    }

    pub fn block_controls(
        &self,
        markers: Vec<DiffGutterMarker>,
        render: impl Fn(&DiffGutterMarker, &App) -> AnyElement + 'static,
    ) -> AnyElement {
        let (original, modified): (Vec<_>, Vec<_>) =
            markers.into_iter().partition(|marker| marker.position().side() == DiffSide::Original);
        let editors = SIDES.map(|side| self.editor(side).clone());
        let document = self.document.clone();
        let splitter = self.splitter_bounds.clone();
        canvas(
            move |bounds, window, cx| {
                let splitter = splitter.get();
                let viewport = bounds.intersect(&splitter).intersect(&window.content_mask().bounds);
                if viewport.is_empty() {
                    return Vec::new();
                }
                let [left, right] = editors.each_ref().map(|editor| editor.read(cx));
                let (
                    Some(original_rows),
                    Some(modified_rows),
                    Some(left_height),
                    Some(right_height),
                ) = (
                    left.visible_row_range(),
                    right.visible_row_range(),
                    left.line_height(),
                    right.line_height(),
                )
                else {
                    return Vec::new();
                };
                let height = BLOCK_CONTROL_SIZE
                    .to_pixels(window.rem_size())
                    .min(left_height)
                    .min(right_height);
                let inset = BLOCK_CONTROL_INSET.to_pixels(window.rem_size());
                let bands = visible_changes(document.changes(), original_rows, modified_rows);
                let mut controls = Vec::new();
                for band in bands {
                    let [left, right] = editors.each_ref().map(|editor| editor.read(cx));
                    let old = band.rows(DiffSide::Original);
                    let new = band.rows(DiffSide::Modified);
                    let (markers, row) = if new.is_empty() {
                        (&original, old.start)
                    } else {
                        (&modified, new.start)
                    };
                    let Ok(ix) =
                        markers.binary_search_by_key(&(row + 1), |marker| marker.position().line())
                    else {
                        continue;
                    };
                    let (Some(l), Some(r)) =
                        (band_y(left, &old, viewport), band_y(right, &new, viewport))
                    else {
                        continue;
                    };
                    let bottom = l.end.max(r.end);
                    if bottom <= viewport.top()
                        || l.start.min(r.start) >= viewport.bottom()
                        || (!Self::has_unfolded_rows(left, &old)
                            && !Self::has_unfolded_rows(right, &new))
                    {
                        continue;
                    }
                    let center = |start, empty, line_height: Pixels| {
                        if empty { start } else { start + line_height * 0.5 }
                    };
                    let y = (center(l.start, old.is_empty(), left_height)
                        + center(r.start, new.is_empty(), right_height)
                        - height)
                        * 0.5;
                    let y = y.max((viewport.top() + inset).min(bottom - height - inset));
                    if y >= viewport.bottom() || y + height <= viewport.top() {
                        continue;
                    }
                    let mut control = render(&markers[ix], cx);
                    control.prepaint_as_root(
                        point(splitter.left(), y),
                        size(splitter.size.width, height).into(),
                        window,
                        cx,
                    );
                    controls.push(control);
                }
                controls
            },
            |_, controls, window, cx| {
                for mut control in controls {
                    control.paint(window, cx);
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    fn has_unfolded_rows(editor: &EditorState, rows: &Range<usize>) -> bool {
        if rows.is_empty() {
            return false;
        }
        let map = editor.display_map();
        let first = map.buffer_line_to_display_row(rows.start)
            + usize::from(map.is_buffer_line_hidden(rows.start));
        first < map.display_row_count() && map.display_row_to_buffer_line(first) < rows.end
    }

    pub fn columns(&self, row: Div, original: Div, middle: impl IntoElement, modified: Div) -> Div {
        let column = |pane: Div, growth| {
            pane.min_w_0().flex_basis(PANE_BASE_WIDTH).flex_grow(growth).flex_shrink_1()
        };
        row.child(column(original, self.split_ratio))
            .child(div().w(CONNECTOR_WIDTH).flex_shrink_0().child(middle))
            .child(column(modified, 1. - self.split_ratio))
    }

    fn set_split_ratio(&mut self, ratio: f32, cx: &mut Context<Self>) {
        let ratio = ratio.clamp(0., 1.);
        if self.split_ratio != ratio {
            self.split_ratio = ratio;
            cx.emit(SplitChanged::new(ratio));
            cx.notify();
        }
    }

    fn resize_split(
        &mut self,
        event: &DragMoveEvent<ResizeDiff>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.drag(cx).0 != cx.entity_id() {
            return;
        }
        let viewport = event.bounds;
        let base = PANE_BASE_WIDTH.to_pixels(window.rem_size());
        let available =
            viewport.size.width - CONNECTOR_WIDTH.to_pixels(window.rem_size()) - base * 2.;
        if available > px(0.) {
            let left = event.event.position.x - viewport.left() - self.grab_offset;
            self.set_split_ratio((left - base) / available, cx);
        }
    }

    fn scroll_connector(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor(self.active);
        let Some(line_height) = editor.read(cx).line_height() else { return };
        let delta =
            event.delta.pixel_delta_for_viewport(line_height, self.splitter_bounds.get().size).y;
        if delta != px(0.) {
            editor.update(cx, |editor, cx| editor.scroll_by_y_f64(f64::from(f32::from(delta)), cx));
            cx.stop_propagation();
        }
    }

    fn splitter(&self, cx: &Context<Self>) -> impl IntoElement {
        let focus = cx.theme().ring.opacity(0.35);
        div()
            .id("diff-splitter")
            .test_support()
            .role(Role::Splitter)
            .aria_label(crate::i18n::resize_diff_columns())
            .track_focus(&self.splitter_focus)
            .cursor_col_resize()
            .focus_visible(move |style| style.bg(focus))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| {
                    this.grab_offset = event.position.x - this.splitter_bounds.get().left();
                }),
            )
            .on_scroll(cx.listener(Self::scroll_connector))
            .on_drag(ResizeDiff::new(cx.entity_id()), |_, _, _, cx| cx.new(|_| EmptyView))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.set_split_ratio(CENTERED_SPLIT, cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let ratio = match event.keystroke.key.as_str() {
                    "left" => this.split_ratio - 0.05,
                    "right" => this.split_ratio + 0.05,
                    "enter" => CENTERED_SPLIT,
                    _ => return,
                };
                this.set_split_ratio(ratio, cx);
                window.prevent_default();
                cx.stop_propagation();
            }))
            .h_full()
            .child(connector(
                self.document.clone(),
                self.panes[0].editor().clone(),
                self.panes[1].editor().clone(),
                self.splitter_bounds.clone(),
            ))
    }

    pub fn set_context(&self, context: Option<usize>, cx: &mut App) {
        for pane in &self.panes {
            pane.set_context(context, cx);
        }
    }

    pub fn highlight_matches(
        &self,
        positions: &[DiffLinePosition],
        active: Option<&DiffLinePosition>,
        cx: &mut App,
    ) {
        for pane in &self.panes {
            pane.highlight_matches(positions, active, cx);
        }
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.panes.iter().any(|pane| pane.editor().focus_handle(cx).is_focused(window))
    }
}

impl EventEmitter<Option<ContinuousSelection>> for ContinuousDiff {}
impl EventEmitter<SplitChanged> for ContinuousDiff {}

impl Focusable for ContinuousDiff {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor(self.active).focus_handle(cx)
    }
}

impl Render for ContinuousDiff {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        scroll::schedule_reveal(self, window, cx);
        let panel = |side| {
            let pane = &self.panes[index(side)];
            div()
                .relative()
                .h_full()
                .min_h_0()
                .overflow_hidden()
                .child(pane.element(cx))
                .child(boundary_lines(self.document.clone(), side, pane.editor().clone()))
        };
        let row = div()
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_row()
            .items_stretch()
            .overflow_hidden()
            .on_drag_move(cx.listener(Self::resize_split));
        let body = self.columns(
            row,
            panel(DiffSide::Original),
            self.splitter(cx),
            panel(DiffSide::Modified),
        );
        interaction::bind(body, cx)
    }
}
