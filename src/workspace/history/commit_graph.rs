use std::collections::HashSet;
use std::rc::Rc;

use git2::Oid;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    Bounds, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder, Pixels,
    Point, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, fill, point,
    relative, rems, size,
};

use crate::repository::CommitEntry;
use crate::theme;
use crate::workspace::history::messages;

const LANE_WIDTH: f32 = 0.70;
const OVERFLOW_WIDTH: f32 = 0.50;
const MAX_GUTTER_FRACTION: f32 = 0.33;

#[derive(Debug, Default)]
pub struct CommitGraph {
    rows: Vec<Rc<GraphRow>>,
    active: ActiveLanes,
}

impl CommitGraph {
    pub fn new<'a>(commits: impl Iterator<Item = &'a CommitEntry> + Clone) -> Self {
        let visible_ids: HashSet<_> = commits.clone().map(CommitEntry::id).collect();
        let mut graph = Self::default();
        graph.extend(commits, |id| visible_ids.contains(id));
        graph
    }

    pub fn extend<'a>(
        &mut self,
        commits: impl Iterator<Item = &'a CommitEntry>,
        includes: impl Fn(&Oid) -> bool,
    ) {
        self.rows.extend(commits.map(|commit| Rc::new(self.active.advance(commit, &includes))));
    }

    pub fn has_open_lanes(&self) -> bool {
        !self.active.lanes.is_empty()
    }

    pub fn gutter(&self, ix: usize) -> impl IntoElement + use<> {
        let row = self.rows.get(ix).cloned();
        let columns = row.as_ref().map_or(0, |row| row.columns);
        let drawing = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                if let Some(row) = &row
                    && bounds.size.width > Pixels::ZERO
                {
                    let drawing = GraphDrawing::new(bounds, window.rem_size(), row.columns);
                    row.paint(
                        &drawing,
                        theme::commit_graph_colors(cx),
                        cx.theme().foreground,
                        cx.theme().muted_foreground,
                        window,
                    );
                }
            },
        )
        .size_full();
        let gutter = div()
            .w(rems(columns as f32 * LANE_WIDTH + OVERFLOW_WIDTH))
            .max_w(relative(MAX_GUTTER_FRACTION))
            .overflow_hidden()
            .flex_shrink_0()
            .self_stretch()
            .child(drawing);
        if columns > 1 {
            gutter
                .id("commit-graph")
                .tooltip(|window, cx| Tooltip::new(messages::graph_overflow()).build(window, cx))
                .into_any_element()
        } else {
            gutter.into_any_element()
        }
    }
}

#[derive(Debug)]
struct Lane {
    id: Oid,
    color: u8,
}

impl Lane {
    fn new(id: Oid, color: u8) -> Self {
        Self { id, color }
    }
}

#[derive(Debug, Default)]
struct ActiveLanes {
    lanes: Vec<Lane>,
    colors: Rc<[u8]>,
    parents: Vec<Oid>,
    inserted: Vec<Lane>,
    next_color: u8,
}

impl ActiveLanes {
    fn advance(&mut self, commit: &CommitEntry, includes: impl Fn(&Oid) -> bool) -> GraphRow {
        let node = self.index(commit.id()).unwrap_or(self.lanes.len());
        let incoming = self.colors.clone();
        let removed = usize::from(node < incoming.len());
        let color = incoming.get(node).copied().unwrap_or_else(|| self.take_color());
        self.parents.extend(commit.parents().iter().copied().filter(includes));
        for i in 0..self.parents.len() {
            let id = self.parents[i];
            if self.index(id).is_none() && !self.inserted.iter().any(|lane| lane.id == id) {
                let parent_color = if i == 0 { color } else { self.take_color() };
                self.inserted.push(Lane::new(id, parent_color));
            }
        }
        let inserted = self.inserted.len();
        let colors_changed =
            removed != inserted || (removed == 1 && self.inserted[0].color != color);
        self.lanes.splice(node..node + removed, self.inserted.drain(..));
        if colors_changed {
            self.colors = self.lanes.iter().map(|lane| lane.color).collect();
        }
        let parents = self
            .parents
            .iter()
            .filter_map(|&id| self.index(id))
            .map(|index| ParentTrack::new(index, self.lanes[index].color))
            .collect();
        self.parents.clear();
        GraphRow::new(node, incoming, parents, inserted, !commit.parents().is_empty())
    }

    fn index(&self, id: Oid) -> Option<usize> {
        self.lanes.iter().position(|lane| lane.id == id)
    }

    fn take_color(&mut self) -> u8 {
        let color = self.next_color;
        self.next_color = self.next_color.wrapping_add(1);
        color
    }
}

#[derive(Debug)]
struct ParentTrack {
    index: usize,
    color: u8,
}

impl ParentTrack {
    fn new(index: usize, color: u8) -> Self {
        Self { index, color }
    }
}

#[derive(Debug)]
struct GraphRow {
    node: usize,
    columns: usize,
    incoming: Rc<[u8]>,
    parents: Box<[ParentTrack]>,
    inserted: usize,
    continues: bool,
}

impl GraphRow {
    fn new(
        node: usize,
        incoming: Rc<[u8]>,
        parents: Box<[ParentTrack]>,
        inserted: usize,
        has_parents: bool,
    ) -> Self {
        let replaced = usize::from(node < incoming.len());
        let outgoing = incoming.len() - replaced + inserted;
        let columns = incoming.len().max(outgoing).max(node + 1);
        let continues = parents.is_empty() && has_parents;
        Self { node, columns, incoming, parents, inserted, continues }
    }

    fn paint(
        &self,
        drawing: &GraphDrawing,
        colors: [Hsla; 5],
        foreground: Hsla,
        muted: Hsla,
        window: &mut Window,
    ) {
        let color = |index: u8| colors[usize::from(index) % colors.len()];
        let top = drawing.bounds.top();
        let center = drawing.bounds.center().y;
        let bottom = drawing.bounds.bottom();
        let node = drawing.x(self.node);
        for (index, &ink) in self.incoming.iter().enumerate().take(drawing.limit + 1) {
            let x = drawing.x(index);
            if index == self.node {
                if index < drawing.limit {
                    drawing.line(x, top, center, color(ink), window);
                }
                continue;
            }
            let target = if index < self.node { index } else { index - 1 + self.inserted };
            if index >= drawing.limit && target >= drawing.limit {
                continue;
            }
            if index == target {
                drawing.line(x, top, bottom, color(ink), window);
            } else {
                if index < drawing.limit {
                    drawing.line(x, top, center, color(ink), window);
                }
                drawing.stroke_path(
                    &[point(x, center), point(drawing.x(target), bottom)],
                    color(ink),
                    window,
                );
            }
        }
        if self.continues && self.node < drawing.limit {
            let half = bottom - center;
            drawing.line(node, center, center + half * 0.35, muted, window);
            drawing.line(node, center + half * 0.55, center + half * 0.83, muted, window);
        }
        for parent in self.parents.iter().rev() {
            if self.node >= drawing.limit && parent.index >= drawing.limit {
                continue;
            }
            drawing.branch(self.node, parent.index, center, bottom, color(parent.color), window);
        }
        if self.node < drawing.limit {
            drawing.dot(point(node, center), drawing.step * 0.28, foreground, window);
            if self.columns > drawing.limit {
                drawing.ellipsis(center, muted, window);
            }
        } else {
            drawing.dot(
                point(drawing.overflow_x(), center),
                drawing.overflow_radius(),
                muted,
                window,
            );
        }
    }
}

struct GraphDrawing {
    bounds: Bounds<Pixels>,
    step: Pixels,
    stroke: Pixels,
    limit: usize,
}

impl GraphDrawing {
    fn new(bounds: Bounds<Pixels>, rem: Pixels, columns: usize) -> Self {
        let step = rem * LANE_WIDTH;
        let capacity = ((bounds.size.width - step * 0.5) / step).floor();
        let limit = (capacity.max(0.) as usize).min(columns);
        let stroke = rem * 0.085;
        Self { bounds, step, stroke, limit }
    }

    fn x(&self, index: usize) -> Pixels {
        self.bounds.left() + self.step * (index as f32 + 0.5)
    }

    fn overflow_x(&self) -> Pixels {
        (self.bounds.left() + self.step * self.limit as f32 + self.bounds.right()) * 0.5
    }

    fn overflow_radius(&self) -> Pixels {
        (self.bounds.right() - self.overflow_x()).min(self.step * 0.28) * 0.8
    }

    fn line(&self, x: Pixels, top: Pixels, bottom: Pixels, color: Hsla, window: &mut Window) {
        if x < self.bounds.right() {
            let bounds =
                Bounds::new(point(x - self.stroke * 0.5, top), size(self.stroke, bottom - top));
            window.paint_quad(fill(bounds, color));
        }
    }

    fn branch(
        &self,
        from: usize,
        to: usize,
        top: Pixels,
        bottom: Pixels,
        color: Hsla,
        window: &mut Window,
    ) {
        if from == to {
            self.line(self.x(to), top, bottom, color, window);
            return;
        }
        let start = if from < self.limit { self.x(from) } else { self.overflow_x() };
        let end = self.x(to);
        let elbow = if from < to {
            (end - self.step).max(start).min(self.bounds.right())
        } else {
            (end + self.step).min(start)
        };
        if elbow == start {
            self.stroke_path(&[point(start, top), point(end, bottom)], color, window);
        } else {
            self.stroke_path(
                &[point(start, top), point(elbow, top), point(end, bottom)],
                color,
                window,
            );
        }
    }

    fn stroke_path(&self, points: &[Point<Pixels>], color: Hsla, window: &mut Window) {
        let Some((&start, rest)) = points.split_first() else { return };
        let mut path = PathBuilder::stroke(self.stroke);
        path.move_to(start);
        for &point in rest {
            path.line_to(point);
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }

    fn dot(&self, at: Point<Pixels>, radius: Pixels, color: Hsla, window: &mut Window) {
        let bounds =
            Bounds::new(point(at.x - radius, at.y - radius), size(radius * 2., radius * 2.));
        window.paint_quad(fill(bounds, color).corner_radii(radius));
    }

    fn ellipsis(&self, y: Pixels, color: Hsla, window: &mut Window) {
        let x = self.overflow_x();
        let radius = self.overflow_radius();
        let dot = self.stroke.min(radius * 0.4);
        for offset in [-radius, Pixels::ZERO, radius] {
            let bounds = Bounds::new(point(x + offset - dot * 0.5, y - dot * 0.5), size(dot, dot));
            window.paint_quad(fill(bounds, color));
        }
    }
}
