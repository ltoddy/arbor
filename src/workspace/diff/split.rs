use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::diff::{
    DiffFile, DiffGutterMarker, DiffLinePosition, DiffLineRange, DiffSide,
};
use gpui_kit::component::input::{EditorState, GutterColumn, InputHitArea, Position, RopeExt};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Div, DragMoveEvent, EmptyView,
    Entity, EntityId, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Point, Rems, Render, Role, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Window, canvas, div, point, px, rems, size,
};

use crate::workspace::diff::block_feedback::{BlockFeedbackShape, TransferEndpoint};
use crate::workspace::diff::split_connector::{band_y, boundary_lines, connector, visible_changes};
use crate::workspace::diff::split_document::{ChangeBand, SplitDocument};
use crate::workspace::diff::split_pane::SplitPane;
use crate::workspace::diff::split_scroll::{Viewport, clamp_y, display_at, source_at};
use crate::workspace::diff::viewport::split_anchor;
use crate::workspace::diff::{SIDES, side_index, side_opposite};

const CONNECTOR_WIDTH: Rems = rems(2.75);
const PANE_BASE_WIDTH: Rems = rems(6.);
const BLOCK_CONTROL_SIZE: Rems = rems(1.25);
const BLOCK_CONTROL_INSET: Rems = rems(0.125);
const SCROLL_EPSILON: f64 = 0.01;
pub const CENTERED_SPLIT: f32 = 0.5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitSelection {
    position: DiffLinePosition,
    lines: Option<DiffLineRange>,
}

impl SplitSelection {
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

pub struct SplitDiff {
    document: Arc<SplitDocument>,
    path: SharedString,
    panes: [SplitPane; 2],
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

impl SplitDiff {
    pub fn new(
        document: Arc<SplitDocument>,
        file: &DiffFile,
        split_ratio: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let path = file.path().clone();
        let panes = SIDES.map(|side| {
            SplitPane::new(side, document.clone(), path.clone(), file.language(), window, cx)
        });
        let rows = SIDES.map(|side| document.row_count(side));
        let active = if rows[1] == 0 { DiffSide::Original } else { DiffSide::Modified };
        let observations = SIDES.map(|side| {
            cx.observe_in(panes[side_index(side)].editor(), window, move |this, _, window, cx| {
                this.observe_selection(side, window, cx);
                this.observe_scroll(side, cx);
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
        self.panes[side_index(side)].editor()
    }

    pub fn search_document(&self) -> (Arc<SplitDocument>, SharedString) {
        (self.document.clone(), self.path.clone())
    }

    fn visible_band(&self, marker: &DiffLinePosition, cx: &App) -> Option<&ChangeBand> {
        if marker.path() != &self.path {
            return None;
        }
        let [original, modified] = SIDES.map(|side| self.editor(side).read(cx));
        let bands = visible_changes(
            self.document.changes(),
            original.visible_row_range()?,
            modified.visible_row_range()?,
        );
        bands.iter().find(|band| {
            let new = band.rows(DiffSide::Modified);
            let (side, row) = if new.is_empty() {
                (DiffSide::Original, band.rows(DiffSide::Original).start)
            } else {
                (DiffSide::Modified, new.start)
            };
            marker.side() == side && marker.line() == row + 1
        })
    }

    pub fn block_feedback_shape(
        &self,
        marker: &DiffLinePosition,
        cx: &App,
    ) -> Option<BlockFeedbackShape> {
        self.band_feedback(self.visible_band(marker, cx)?, cx)
    }

    fn band_feedback(&self, band: &ChangeBand, cx: &App) -> Option<BlockFeedbackShape> {
        let bounds = self.splitter_bounds.get();
        let [left, right] =
            SIDES.map(|side| band_y(self.editor(side).read(cx), &band.rows(side), bounds));
        Some(BlockFeedbackShape::connector(bounds, left?, right?))
    }

    pub fn stage_departure(
        &self,
        marker: &DiffLinePosition,
        window: &Window,
        cx: &App,
    ) -> Option<BlockFeedbackShape> {
        let band = self.visible_band(marker, cx)?;
        let endpoints =
            SIDES.map(|side| TransferEndpoint::new(self.editor(side).downgrade(), band.rows(side)));
        Some(BlockFeedbackShape::stage_departure(
            self.band_feedback(band, cx)?,
            endpoints,
            self.editor(DiffSide::Modified).read(cx),
            window,
            cx,
        ))
    }

    pub fn stage_transfer_from(
        &self,
        old: &Self,
        marker: &DiffLinePosition,
        window: &Window,
        cx: &App,
    ) -> Option<BlockFeedbackShape> {
        let band = old.visible_band(marker, cx)?;
        let fallback = old.band_feedback(band, cx)?;
        let right = band.rows(DiffSide::Modified);
        let left = self.document.context_on_original(&right)?;
        let source = old.editor(DiffSide::Modified).read(cx);
        if self.path != old.path
            || right.is_empty()
            || left.start != band.rows(DiffSide::Original).start
            || source.text().slice_lines(right.clone())
                != self.editor(DiffSide::Original).read(cx).text().slice_lines(left.clone())
        {
            return Some(fallback);
        }
        let endpoints = [
            TransferEndpoint::new(self.editor(DiffSide::Original).downgrade(), left),
            TransferEndpoint::new(self.editor(DiffSide::Modified).downgrade(), right),
        ];
        Some(BlockFeedbackShape::stage_transfer(fallback, endpoints, source, window, cx))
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

#[derive(Default)]
struct SelectionState {
    observed: [(Range<usize>, bool); 2],
    gutter_drag: Option<GutterDrag>,
}

#[derive(Clone, Copy)]
struct GutterDrag {
    side: DiffSide,
    anchor: usize,
    x: Pixels,
}

impl GutterDrag {
    fn new(side: DiffSide, anchor: usize, x: Pixels) -> Self {
        Self { side, anchor, x }
    }
}

fn hit_row(editor: &EditorState, at: Point<Pixels>, count: usize) -> Option<(usize, InputHitArea)> {
    if !editor.input_bounds().contains(&at) {
        return None;
    }
    let hit = editor.hit_test(at)?;
    let row = hit.row?;
    if hit.spacer || row >= count {
        return None;
    }
    let bounds = editor.row_bounds(row)?;
    (bounds.top()..bounds.bottom()).contains(&at.y).then_some((row, hit.area))
}

impl SplitDiff {
    fn hit(&self, at: Point<Pixels>, cx: &App) -> Option<(DiffSide, usize, InputHitArea)> {
        SIDES.into_iter().find_map(|side| {
            let (row, area) = hit_row(self.editor(side).read(cx), at, self.rows[side_index(side)])?;
            match area {
                InputHitArea::Text { .. }
                | InputHitArea::Gutter { column: Some(GutterColumn::LineNumbers), .. } => {
                    Some((side, row, area))
                },
                InputHitArea::Gutter { column: Some(GutterColumn::Icons), .. } => {
                    let changes = self.document.changes();
                    let ix = changes.partition_point(|band| band.rows(side).end <= row);
                    changes.get(ix)?.rows(side).contains(&row).then_some((side, row, area))
                },
                _ => None,
            }
        })
    }

    fn position(&self, side: DiffSide, row: usize) -> DiffLinePosition {
        DiffLinePosition::new(self.path.clone(), side, row + 1)
    }

    pub fn icon_position_at(&self, at: Point<Pixels>, cx: &App) -> Option<DiffLinePosition> {
        let (side, row, InputHitArea::Gutter { column: Some(GutterColumn::Icons), .. }) =
            self.hit(at, cx)?
        else {
            return None;
        };
        Some(self.position(side, row))
    }

    fn native_selection(&self, side: DiffSide, cx: &App) -> Option<SplitSelection> {
        let state = self.editor(side).read(cx);
        let range = state.selected_range();
        let text = state.text();
        let first = text.offset_to_point(range.start).row;
        if first >= self.rows[side_index(side)] {
            return None;
        }
        if range.is_empty() {
            return Some(SplitSelection::new(self.position(side, first), None));
        }
        let last = text.offset_to_point(range.end - 1).row;
        let (anchor, head) =
            if state.is_selection_reversed() { (last, first) } else { (first, last) };
        let lines = DiffLineRange::new(self.path.clone(), side, anchor + 1, head + 1);
        Some(SplitSelection::new(self.position(side, head), Some(lines)))
    }

    pub fn selection_at(&self, at: Point<Pixels>, cx: &App) -> Option<SplitSelection> {
        let (side, row, area) = self.hit(at, cx)?;
        if self.active == side
            && let Some(selection) = self.native_selection(side, cx)
            && let Some(lines) = selection.lines()
        {
            let selected = match area {
                InputHitArea::Text { offset, .. } => {
                    self.editor(side).read(cx).selected_range().contains(&offset)
                },
                InputHitArea::Gutter { column: Some(GutterColumn::LineNumbers), .. } => {
                    (lines.start().min(lines.end())..=lines.start().max(lines.end()))
                        .contains(&(row + 1))
                },
                _ => false,
            };
            if selected {
                return Some(SplitSelection::new(self.position(side, row), Some(lines.clone())));
            }
        }
        let lines = DiffLineRange::new(self.path.clone(), side, row + 1, row + 1);
        Some(SplitSelection::new(self.position(side, row), Some(lines)))
    }

    fn publish(&mut self, side: DiffSide, cx: &mut Context<Self>) {
        let state = self.editor(side).read(cx);
        self.selection.observed[side_index(side)] =
            (state.selected_range(), state.is_selection_reversed());
        cx.emit(self.native_selection(side, cx));
    }

    fn select_rows(&mut self, side: DiffSide, anchor: usize, head: usize, cx: &mut Context<Self>) {
        let state = self.editor(side).read(cx);
        let text = state.text();
        let range =
            text.line_start_offset(anchor.min(head))..text.line_start_offset(anchor.max(head) + 1);
        let reversed = head < anchor;
        if range != state.selected_range() || reversed != state.is_selection_reversed() {
            self.editor(side).update(cx, |state, cx| {
                state.set_selected_range_with_direction(range, reversed, cx)
            });
        }
        self.publish(side, cx);
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.selection.gutter_drag = None;
        if event.button != MouseButton::Left {
            return;
        }
        let Some((side, row, InputHitArea::Gutter { column: Some(GutterColumn::LineNumbers), .. })) =
            self.hit(event.position, cx)
        else {
            return;
        };
        let anchor = if event.modifiers.shift && side == self.active {
            self.native_selection(side, cx)
                .map(|s| s.lines().map_or(s.position().line(), DiffLineRange::start) - 1)
                .unwrap_or(row)
        } else {
            row
        };
        self.active = side;
        self.selection.gutter_drag = Some(GutterDrag::new(side, anchor, event.position.x));
        self.editor(side).focus_handle(cx).focus(window, cx);
        self.select_rows(side, anchor, row, cx);
        window.prevent_default();
        cx.stop_propagation();
    }

    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.selection.gutter_drag else { return };
        let state = self.editor(drag.side).read(cx);
        let Some((row, _)) = hit_row(state, point(drag.x, at.y), self.rows[side_index(drag.side)])
        else {
            return;
        };
        if self
            .native_selection(drag.side, cx)
            .is_none_or(|selection| selection.position().line() != row + 1)
        {
            self.select_rows(drag.side, drag.anchor, row, cx);
        }
    }

    fn observe_selection(&mut self, side: DiffSide, window: &Window, cx: &mut Context<Self>) {
        let state = self.editor(side).read(cx);
        let current = (state.selected_range(), state.is_selection_reversed());
        let focused = state.focus_handle(cx).is_focused(window);
        if focused {
            self.active = side;
        }
        let seen = &mut self.selection.observed[side_index(side)];
        if *seen != current {
            *seen = current;
            if focused {
                cx.emit(self.native_selection(side, cx));
            }
        }
    }

    fn bind_selection(body: Div, cx: &Context<Self>) -> Div {
        body.capture_any_mouse_down(cx.listener(Self::mouse_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    if let Some((side, _, InputHitArea::Text { .. })) = view.hit(event.position, cx)
                        && view.editor(side).focus_handle(cx).is_focused(window)
                    {
                        view.active = side;
                        view.publish(side, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                if event.dragging() {
                    view.drag_to(event.position, cx);
                } else {
                    view.selection.gutter_drag = None;
                }
            }))
            .capture_any_mouse_up(cx.listener(|view, event: &MouseUpEvent, _, cx| {
                if event.button == MouseButton::Left {
                    view.drag_to(event.position, cx);
                    view.selection.gutter_drag = None;
                }
            }))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _, _, _| view.selection.gutter_drag = None),
            )
    }
}

struct ScrollLink {
    offsets: [f64; 2],
    layouts: [Option<Viewport>; 2],
    leader: DiffSide,
    reveal: Option<[f64; 2]>,
    reveal_if_hidden: Option<DiffLinePosition>,
    restore: Option<[Option<PaneAnchor>; 2]>,
    settling_restore: bool,
}

impl ScrollLink {
    fn new(leader: DiffSide) -> Self {
        Self {
            offsets: [0.; 2],
            layouts: [None; 2],
            leader,
            reveal: None,
            reveal_if_hidden: None,
            restore: None,
            settling_restore: false,
        }
    }
}

#[derive(Clone, Copy)]
struct PaneAnchor {
    row: usize,
    x: Pixels,
    y: Pixels,
}

impl PaneAnchor {
    fn new(row: usize, x: Pixels, y: Pixels) -> Self {
        Self { row, x, y }
    }

    fn apply(
        self,
        display: usize,
        height: Pixels,
        state: &mut EditorState,
        cx: &mut Context<EditorState>,
    ) {
        let y = f64::from(f32::from(self.y)) - f64::from(f32::from(height)) * display as f64;
        state.set_scroll_offset(point(self.x, px(0.)), cx);
        state.set_scroll_y_f64(y, cx);
    }
}

impl SplitDiff {
    pub fn has_position(&self, position: &DiffLinePosition) -> bool {
        position.path() == &self.path
            && (1..=self.rows[side_index(position.side())]).contains(&position.line())
    }

    fn visible_lines(&self, side: DiffSide, cx: &App) -> Vec<(usize, Pixels)> {
        let editor = self.editor(side).read(cx);
        let bounds = editor.input_bounds();
        let map = editor.display_map();
        let Some(viewport) = Viewport::new(editor) else { return Vec::new() };
        let first = (-editor.scroll_y_f64() / viewport.line_height()).max(0.).floor() as usize;
        let mut lines = Vec::new();
        for display_row in first..map.display_row_count() {
            if map.is_spacer_row(display_row) {
                continue;
            }
            let row = map.display_row_to_buffer_line(display_row);
            if row >= self.rows[side_index(side)] {
                break;
            }
            let Some(line) = editor.row_bounds(row) else { break };
            if line.top() >= bounds.bottom() {
                break;
            }
            if line.bottom() > bounds.top() {
                lines.push((row, line.top() - bounds.top()));
            }
        }
        lines
    }

    pub fn top_visible_line(&self, cx: &App) -> Option<DiffLinePosition> {
        let side = self.scroll.leader;
        let (row, _) = *self.visible_lines(side, cx).first()?;
        Some(self.position(side, row))
    }

    pub fn restore_viewport(
        &mut self,
        old: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DiffLinePosition> {
        let old = old.read(cx);
        if self.path != old.path {
            return None;
        }
        let (active, leader) = (old.active, old.scroll.leader);
        let splitter_focused = old.splitter_focus.is_focused(window);
        let pane_focused =
            SIDES.into_iter().find(|side| old.editor(*side).focus_handle(cx).is_focused(window));
        let measured = SIDES.map(|side| {
            let editor = old.editor(side).read(cx);
            let visible = old.visible_lines(side, cx);
            let x = editor.scroll_offset().x;
            let height = editor.line_height()?;
            let (row, y) =
                split_anchor(old.document.text(side), self.document.text(side), &visible)?;
            Some((PaneAnchor::new(row, x, y), height))
        });
        self.active = pane_focused.unwrap_or(active);
        if splitter_focused {
            self.splitter_focus.focus(window, cx);
        } else if pane_focused.is_some() {
            self.focus_handle(cx).focus(window, cx);
        }
        self.scroll.leader =
            if measured[side_index(leader)].is_some() { leader } else { side_opposite(leader) };
        let (primary, _) = measured[side_index(self.scroll.leader)]?;
        self.scroll.restore =
            Some(measured.map(|measurement| measurement.map(|(anchor, _)| anchor)));
        for (side, measurement) in SIDES.into_iter().zip(measured) {
            if let Some((anchor, height)) = measurement {
                self.editor(side)
                    .update(cx, |state, cx| anchor.apply(anchor.row, height, state, cx));
            }
        }
        Some(self.position(self.scroll.leader, primary.row))
    }

    fn schedule_viewport_restore(&self, window: &mut Window, cx: &Context<Self>) {
        if self.scroll.restore.is_none() {
            return;
        }
        cx.on_next_frame(window, |view, window, cx| {
            let Some(anchors) = view.scroll.restore.take() else { return };
            view.scroll.settling_restore = true;
            for (side, anchor) in SIDES.into_iter().zip(anchors) {
                let Some(anchor) = anchor else { continue };
                view.editor(side).update(cx, |state, cx| {
                    let Some(height) = state.line_height() else { return };
                    if state.display_map().is_buffer_line_hidden(anchor.row)
                        && let Ok(line) = u32::try_from(anchor.row)
                    {
                        state.unfold_at(Position::new(line, 0), cx);
                    }
                    let display = state.display_map().buffer_line_to_display_row(anchor.row);
                    anchor.apply(display, height, state, cx);
                });
            }
            cx.on_next_frame(window, |view, _, cx| {
                if view.scroll.settling_restore {
                    view.scroll.settling_restore = false;
                    view.scroll.offsets =
                        SIDES.map(|side| view.editor(side).read(cx).scroll_y_f64());
                    view.scroll.layouts =
                        SIDES.map(|side| Viewport::new(view.editor(side).read(cx)));
                    if view.scroll.reveal_if_hidden.is_some() {
                        cx.notify();
                    }
                }
            });
        });
    }

    fn observe_scroll(&mut self, side: DiffSide, cx: &mut Context<Self>) {
        let i = side_index(side);
        let state = self.editor(side).read(cx);
        let geometry = Viewport::new(state);
        let y = state.scroll_y_f64();
        if self.scroll.restore.is_some() || self.scroll.settling_restore {
            self.scroll.layouts[i] = geometry;
            self.scroll.offsets[i] = y;
            return;
        }
        let previous = self.scroll.offsets[i];
        let moved = (y - previous).abs() > SCROLL_EPSILON;
        let resized = geometry != self.scroll.layouts[i];
        if !moved && !resized {
            return;
        }
        self.scroll.layouts[i] = geometry;
        if moved {
            if (y - clamp_y(state, previous)).abs() > SCROLL_EPSILON {
                self.scroll.reveal = None;
            }
            self.scroll.offsets[i] = y;
            if self.scroll.reveal.is_none() {
                self.scroll.leader = side;
            }
        }
        if self.scroll.reveal.is_none() && (moved || self.scroll.offsets != [0.; 2]) {
            let source = self.scroll.leader;
            let target = side_opposite(source);
            let from = self.editor(source).read(cx);
            let to = self.editor(target).read(cx);
            if let (Some(source_view), Some(target_view)) = (Viewport::new(from), Viewport::new(to))
            {
                let top = (-from.scroll_y_f64() / source_view.line_height()).max(0.);
                let anchor = source_at(from.display_map(), top, self.rows[side_index(source)]);
                let mapped = self.document.opposite_row(source, anchor);
                let target_y = -display_at(to.display_map(), mapped, self.rows[side_index(target)])
                    * target_view.line_height();
                self.set_scroll_offset(target, target_y, cx);
            }
        }
        cx.notify();
    }

    fn set_scroll_offset(&mut self, side: DiffSide, y: f64, cx: &mut Context<Self>) {
        let editor = self.editor(side);
        let state = editor.read(cx);
        let delta = clamp_y(state, y) - state.scroll_y_f64();
        if delta.abs() > SCROLL_EPSILON {
            let applied = editor.update(cx, |state, cx| {
                state.scroll_by_y_f64(delta, cx);
                state.scroll_y_f64()
            });
            self.scroll.offsets[side_index(side)] = applied;
        }
    }

    pub fn reveal(&mut self, pos: &DiffLinePosition, cx: &mut Context<Self>) {
        let side = pos.side();
        if !self.has_position(pos) {
            return;
        }
        self.scroll.restore = None;
        self.scroll.settling_restore = false;
        self.scroll.reveal_if_hidden = None;
        let center = (pos.line() - 1) as f64 + 0.5;
        let mapped = self.document.opposite_row(side, center);
        let targets = SIDES.map(|s| if s == side { center } else { mapped });
        self.scroll.leader = side;
        self.scroll.offsets = SIDES.map(|s| self.editor(s).read(cx).scroll_y_f64());
        self.scroll.reveal = Some(targets);
        cx.notify();
    }

    pub fn reveal_after_layout(&mut self, position: DiffLinePosition, cx: &mut Context<Self>) {
        self.scroll.reveal_if_hidden = Some(position);
        cx.notify();
    }

    fn schedule_reveal_if_hidden(&self, window: &mut Window, cx: &Context<Self>) {
        if self.scroll.reveal_if_hidden.is_none()
            || self.scroll.restore.is_some()
            || self.scroll.settling_restore
        {
            return;
        }
        cx.on_next_frame(window, |view, _, cx| {
            let Some(position) = view.scroll.reveal_if_hidden.take() else { return };
            let editor = view.editor(position.side()).read(cx);
            let viewport = editor.input_bounds();
            let visible = editor.row_bounds(position.line() - 1).is_some_and(|row| {
                row.top() >= viewport.top() && row.bottom() <= viewport.bottom()
            });
            if !visible {
                view.reveal(&position, cx);
            }
        });
    }

    fn schedule_reveal(&self, window: &mut Window, cx: &Context<Self>) {
        let Some(targets) = self.scroll.reveal else { return };
        cx.on_next_frame(window, move |view, _, cx| {
            if view.scroll.reveal != Some(targets) {
                return;
            }
            for side in SIDES {
                view.observe_scroll(side, cx);
                if view.scroll.reveal.is_none() {
                    return;
                }
            }
            let mut unfolded = false;
            for side in SIDES {
                let i = side_index(side);
                let row = targets[i].floor() as usize;
                let editor = view.editor(side);
                let map = editor.read(cx).display_map();
                if row < view.rows[i]
                    && row < map.buffer_line_count()
                    && map.is_buffer_line_hidden(row)
                    && let Ok(line) = u32::try_from(row)
                {
                    unfolded |=
                        editor.update(cx, |state, cx| state.unfold_at(Position::new(line, 0), cx));
                }
            }
            if unfolded {
                cx.notify();
                return;
            }
            let offsets = SIDES.map(|side| {
                let i = side_index(side);
                let state = view.editor(side).read(cx);
                let viewport = Viewport::new(state)?;
                let row = display_at(state.display_map(), targets[i], view.rows[i]);
                Some((viewport, viewport.centered_offset(row)))
            });
            if let [Some(left), Some(right)] = offsets {
                view.scroll.reveal = None;
                for (side, (viewport, y)) in SIDES.into_iter().zip([left, right]) {
                    view.scroll.layouts[side_index(side)] = Some(viewport);
                    view.set_scroll_offset(side, y, cx);
                }
            }
        });
    }
}

impl EventEmitter<Option<SplitSelection>> for SplitDiff {}
impl EventEmitter<SplitChanged> for SplitDiff {}

impl Focusable for SplitDiff {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor(self.active).focus_handle(cx)
    }
}

impl Render for SplitDiff {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.schedule_reveal(window, cx);
        self.schedule_viewport_restore(window, cx);
        self.schedule_reveal_if_hidden(window, cx);
        let panel = |side| {
            let pane = &self.panes[side_index(side)];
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
        Self::bind_selection(body, cx)
    }
}
