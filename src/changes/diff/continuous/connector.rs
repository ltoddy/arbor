use std::ops::Range;
use std::sync::Arc;

use gpui_kit::component::ActiveTheme;
use gpui_kit::component::diff::DiffSide;
use gpui_kit::component::input::EditorState;
use gpui_kit::{
    Bounds, Entity, IntoElement, Path, PathBuilder, Pixels, Styled, canvas, fill, point, px, size,
};

use crate::changes::diff::continuous::document::{ChangeBand, ContinuousDocument};
use crate::repository::MoveBlock;

pub fn connector(
    document: Arc<ContinuousDocument>,
    moves: Arc<Vec<MoveBlock>>,
    original: Entity<EditorState>,
    modified: Entity<EditorState>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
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

            let theme = cx.theme();
            let move_color = crate::theme::moved_accent_theme(theme);
            let move_left: Vec<Range<usize>> =
                moves.iter().map(|m| move_range(m.original_start(), m.original_end())).collect();
            let move_right: Vec<Range<usize>> =
                moves.iter().map(|m| move_range(m.modified_start(), m.modified_end())).collect();

            window.with_content_mask(Some(mask), |window| {
                for block in moves.iter() {
                    let left_rows = move_range(block.original_start(), block.original_end());
                    let right_rows = move_range(block.modified_start(), block.modified_end());
                    let (Some(left_y), Some(right_y)) =
                        (band_y(original, left_rows), band_y(modified, right_rows))
                    else {
                        continue;
                    };
                    if let Some(path) = move_curve_path(bounds, left_y, right_y) {
                        window.paint_path(path, move_color.opacity(0.42));
                    }
                }

                let changes = visible_changes(document.changes(), left, right);
                for change in changes {
                    let old = change.rows(DiffSide::Original);
                    let new = change.rows(DiffSide::Modified);
                    if ranges_overlap_any(&old, &move_left) || ranges_overlap_any(&new, &move_right)
                    {
                        continue;
                    }
                    let color = if old.is_empty() {
                        theme.success
                    } else if new.is_empty() {
                        theme.danger
                    } else {
                        theme.info
                    };
                    let (Some(left), Some(right)) = (band_y(original, old), band_y(modified, new))
                    else {
                        continue;
                    };
                    if let Some(path) = clipped_band(bounds, mask.bounds, left, right) {
                        window.paint_path(path, color.opacity(0.24));
                    }
                }
            });
        },
    )
    .w_16()
    .flex_shrink_0()
    .h_full()
}

fn move_range(start: u32, end: u32) -> Range<usize> {
    (start.saturating_sub(1) as usize)..(end as usize)
}

fn ranges_overlap_any(range: &Range<usize>, others: &[Range<usize>]) -> bool {
    others.iter().any(|other| range.start < other.end && other.start < range.end)
}

fn move_curve_path(
    bounds: Bounds<Pixels>,
    left: Range<Pixels>,
    right: Range<Pixels>,
) -> Option<Path> {
    let x0 = f32::from(bounds.left());
    let x1 = f32::from(bounds.right());
    let y0 = f32::from((left.start + left.end) * 0.5);
    let y1 = f32::from((right.start + right.end) * 0.5);
    let cx = (x0 + x1) * 0.5;
    const SAMPLES: usize = 28;
    let mut center = Vec::with_capacity(SAMPLES + 1);
    for i in 0..=SAMPLES {
        let t = i as f32 / SAMPLES as f32;
        let mt = 1.0 - t;
        let mt2 = mt * mt;
        let t2 = t * t;
        let x = mt2 * mt * x0 + 3.0 * mt2 * t * cx + 3.0 * mt * t2 * cx + t2 * t * x1;
        let y = mt2 * mt * y0 + 3.0 * mt2 * t * y0 + 3.0 * mt * t2 * y1 + t2 * t * y1;
        center.push((x, y));
    }
    let half_width = 1.1;
    let mut upper = Vec::with_capacity(center.len());
    let mut lower = Vec::with_capacity(center.len());
    for i in 0..center.len() {
        let prev = center[i.saturating_sub(1)];
        let next = center[(i + 1).min(center.len() - 1)];
        let dx = next.0 - prev.0;
        let dy = next.1 - prev.1;
        let len = dx.hypot(dy).max(0.001);
        let nx = -dy / len * half_width;
        let ny = dx / len * half_width;
        let (x, y) = center[i];
        upper.push(point(px(x + nx), px(y + ny)));
        lower.push(point(px(x - nx), px(y - ny)));
    }
    let mut builder = PathBuilder::fill();
    builder.move_to(upper[0]);
    for p in &upper[1..] {
        builder.line_to(*p);
    }
    for p in lower.iter().rev() {
        builder.line_to(*p);
    }
    builder.close();
    builder.build().ok()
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
            let height = px(1.);
            if clip.is_empty() || clip.size.height < height {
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
                    let top = (y - height * 0.5).clamp(clip.top(), clip.bottom() - height);
                    let line = Bounds::new(point(clip.left(), top), size(clip.size.width, height));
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

fn band_y(editor: &EditorState, rows: Range<usize>) -> Option<Range<Pixels>> {
    let start = row_boundary_y(editor, rows.start)?;
    let end = if rows.is_empty() { start } else { row_boundary_y(editor, rows.end)? };
    Some(start..end)
}

fn visible_changes(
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
    if left.end.max(right.end) <= top
        || left.start.min(right.start) >= bottom
        || (left.is_empty() && right.is_empty())
    {
        return None;
    }
    let corners = [
        point(bounds.left(), left.start),
        point(bounds.right(), right.start),
        point(bounds.right(), right.end),
        point(bounds.left(), left.end),
    ];
    let mut path = PathBuilder::fill();
    let mut started = false;
    let mut vertex = |p| {
        if started {
            path.line_to(p);
        } else {
            path.move_to(p);
            started = true;
        }
    };
    let mut from = corners[3];
    for to in corners {
        let edges = if from.y < to.y { [top, bottom] } else { [bottom, top] };
        for y in edges {
            if from.y.min(to.y) < y && y < from.y.max(to.y) {
                let t = (y - from.y) / (to.y - from.y);
                vertex(point(from.x + (to.x - from.x) * t, y));
            }
        }
        if (top..=bottom).contains(&to.y) {
            vertex(to);
        }
        from = to;
    }
    path.close();
    path.build().ok()
}
