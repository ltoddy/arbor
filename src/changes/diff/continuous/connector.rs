use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::ActiveTheme;
use gpui_kit::component::diff::DiffSide;
use gpui_kit::component::input::EditorState;
use gpui_kit::{
    Bounds, Entity, IntoElement, Path, PathBuilder, Pixels, Point, Styled, canvas, fill, point, px,
    size,
};

use crate::changes::diff::continuous::LINE_TINT_OPACITY;
use crate::changes::diff::continuous::document::{ChangeBand, ContinuousDocument};

#[cfg(test)]
mod tests;

const BOUNDARY_HEIGHT: Pixels = px(1.);

pub fn connector(
    document: Arc<ContinuousDocument>,
    original: Entity<EditorState>,
    modified: Entity<EditorState>,
    splitter: Rc<Cell<Bounds<Pixels>>>,
) -> impl IntoElement {
    canvas(
        move |bounds, _, _| splitter.set(bounds),
        move |bounds, (), window, cx| {
            let original = original.read(cx);
            let modified = modified.read(cx);
            let (Some(left), Some(right)) =
                (original.visible_row_range(), modified.visible_row_range())
            else {
                return;
            };
            let mut mask = window.content_mask();
            mask.bounds = bounds.intersect(&mask.bounds);
            if mask.bounds.is_empty() {
                return;
            }

            let changes = visible_changes(document.changes(), left, right);
            let theme = cx.theme();
            let base = crate::theme::editor_surface_theme(theme);
            let [removed, added, changed] = [theme.danger, theme.success, theme.info]
                .map(|tint| base.blend(tint.opacity(LINE_TINT_OPACITY)));
            window.with_content_mask(Some(mask), |window| {
                let clip = mask.bounds;
                let mut paint = |left, right, color| {
                    if let Some(path) = clipped_band(bounds, clip, left, right) {
                        window.paint_path(path, color);
                    }
                };
                for change in changes {
                    let old = change.rows(DiffSide::Original);
                    let new = change.rows(DiffSide::Modified);
                    let (Some(left), Some(right)) =
                        (band_y(original, &old, clip), band_y(modified, &new, clip))
                    else {
                        continue;
                    };
                    if old.is_empty() {
                        paint(left, right, added);
                    } else if new.is_empty() {
                        paint(left, right, removed);
                    } else {
                        let (left_end, right_end) = (left.end, right.end);
                        paint(left, right, changed);
                        if old.len() > new.len()
                            && let Some(split) = row_boundary_y(original, old.start + new.len())
                        {
                            paint(split..left_end, right_end..right_end, removed);
                        } else if new.len() > old.len()
                            && let Some(split) = row_boundary_y(modified, new.start + old.len())
                        {
                            paint(left_end..left_end, split..right_end, added);
                        }
                    }
                }
            });
        },
    )
    .size_full()
}

pub fn boundary_lines(
    document: Arc<ContinuousDocument>,
    side: DiffSide,
    editor: Entity<EditorState>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            let editor = editor.read(cx);
            let Some(visible) = editor.visible_row_range() else { return };
            let clip =
                bounds.intersect(&editor.input_bounds()).intersect(&window.content_mask().bounds);
            if clip.is_empty() || clip.size.height < BOUNDARY_HEIGHT {
                return;
            }
            let (other, color) = match side {
                DiffSide::Original => (DiffSide::Modified, cx.theme().success),
                DiffSide::Modified => (DiffSide::Original, cx.theme().danger),
            };
            let changes = document.changes();
            let first = changes.partition_point(|band| band.rows(side).start < visible.start);
            for band in &changes[first..] {
                let rows = band.rows(side);
                if rows.start > visible.end {
                    break;
                }
                if !rows.is_empty() || band.rows(other).is_empty() {
                    continue;
                }
                let Some(y) = painted_boundary_y(editor, rows.start) else { continue };
                if (clip.top()..=clip.bottom()).contains(&y) {
                    let span = boundary_span(y, clip.top()..clip.bottom());
                    let line = Bounds::new(
                        point(clip.left(), span.start),
                        size(clip.size.width, BOUNDARY_HEIGHT),
                    );
                    window.paint_quad(fill(line, color.opacity(0.4)));
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

fn painted_boundary_y(editor: &EditorState, row: usize) -> Option<Pixels> {
    editor
        .row_bounds(row)
        .map(|bounds| bounds.top())
        .or_else(|| editor.row_bounds(row.checked_sub(1)?).map(|bounds| bounds.bottom()))
}

pub fn row_boundary_y(editor: &EditorState, row: usize) -> Option<Pixels> {
    let map = editor.display_map();
    if row > map.buffer_line_count() || map.display_row_count() == 0 {
        return None;
    }
    if let Some(y) = painted_boundary_y(editor, row) {
        return Some(y);
    }
    let display_boundary =
        row.checked_sub(1).map_or(0, |prev| map.buffer_line_to_display_row(prev) + 1);
    let height = f64::from(f32::from(editor.line_height()?));
    let local_y = display_boundary as f64 * height + editor.scroll_y_f64();
    Some(editor.text_bounds()?.top() + px(local_y as f32))
}

pub fn band_y(
    editor: &EditorState,
    rows: &Range<usize>,
    clip: Bounds<Pixels>,
) -> Option<Range<Pixels>> {
    let start = row_boundary_y(editor, rows.start)?;
    if rows.is_empty() {
        let input = editor.input_bounds();
        let visible = clip.top().max(input.top())..clip.bottom().min(input.bottom());
        return Some(boundary_span(start, visible));
    }
    Some(start..row_boundary_y(editor, rows.end)?)
}

fn boundary_span(y: Pixels, visible: Range<Pixels>) -> Range<Pixels> {
    let centered = y - BOUNDARY_HEIGHT * 0.5;
    let top = if visible.end - visible.start >= BOUNDARY_HEIGHT
        && (visible.start..=visible.end).contains(&y)
    {
        centered.clamp(visible.start, visible.end - BOUNDARY_HEIGHT)
    } else {
        centered
    };
    top..top + BOUNDARY_HEIGHT
}

pub fn visible_changes(
    changes: &[ChangeBand],
    original: Range<usize>,
    modified: Range<usize>,
) -> &[ChangeBand] {
    let first = changes.partition_point(|change| {
        change.rows(DiffSide::Original).end < original.start
            && change.rows(DiffSide::Modified).end < modified.start
    });
    let remaining = &changes[first..];
    let count = remaining.partition_point(|change| {
        change.rows(DiffSide::Original).start <= original.end
            || change.rows(DiffSide::Modified).start <= modified.end
    });
    &remaining[..count]
}

fn clipped_band(
    bounds: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    left: Range<Pixels>,
    right: Range<Pixels>,
) -> Option<Path> {
    let top = clip.top();
    let bottom = clip.bottom();
    if clip.is_empty()
        || left.end.max(right.end) <= top
        || left.start.min(right.start) >= bottom
        || (left.is_empty() && right.is_empty())
    {
        return None;
    }
    let x0 = bounds.left();
    let x1 = bounds.right();
    let visible = top..bottom;
    let mut path = PathBuilder::fill();
    path.move_to(point(x0, left.start.clamp(top, bottom)));
    append_clipped_edge(&mut path, point(x0, left.start), point(x1, right.start), &visible);
    path.line_to(point(x1, right.end.clamp(top, bottom)));
    append_clipped_edge(&mut path, point(x1, right.end), point(x0, left.end), &visible);
    path.close();
    path.build().ok()
}

fn append_clipped_edge(
    path: &mut PathBuilder,
    from: Point<Pixels>,
    to: Point<Pixels>,
    visible: &Range<Pixels>,
) {
    let start = from.y.clamp(visible.start, visible.end);
    let end = to.y.clamp(visible.start, visible.end);
    if start == end {
        path.line_to(point(to.x, end));
        return;
    }
    if start == from.y && end == to.y {
        let mid = from.x + (to.x - from.x) * 0.5;
        path.cubic_bezier_to(to, point(mid, start), point(mid, end));
        return;
    }

    let scalar = |value: Pixels| f64::from(f32::from(value));
    let x0 = scalar(from.x);
    let dx = scalar(to.x) - x0;
    let y0 = scalar(from.y);
    let dy = scalar(to.y) - y0;
    let parameter = |y| {
        let y_fraction = (scalar(y) - y0) / dy;
        inverse_smoothstep(y_fraction)
    };
    let first = parameter(start);
    let last = parameter(end);
    let x_at = |t: f64| x0 + dx * t * (1.5 + t * (t - 1.5));
    let endpoint = |t, y| point(px(x_at(t) as f32), y);
    let handle = |t: f64, y: Pixels, direction: f64| {
        let ease = t * (1. - t);
        let dt = (last - first) * direction / 3.;
        point(
            px((x_at(t) + dx * (1.5 - 3. * ease) * dt) as f32),
            px((scalar(y) + dy * 6. * ease * dt) as f32),
        )
    };
    if start != from.y {
        path.line_to(endpoint(first, start));
    }
    path.cubic_bezier_to(endpoint(last, end), handle(first, start, 1.), handle(last, end, -1.));
    if end != to.y {
        path.line_to(point(to.x, end));
    }
}

fn inverse_smoothstep(y: f64) -> f64 {
    0.5 + ((2. * y - 1.).clamp(-1., 1.).asin() / 3.).sin()
}
