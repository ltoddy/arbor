use std::collections::HashSet;
use std::rc::Rc;

use git2::Oid;
use gpui_kit::{
    Bounds, Hsla, IntoElement, PathBuilder, Pixels, Styled as _, Window, canvas, fill, point,
    relative, rems, size,
};

use crate::repository::CommitEntry;
use crate::theme;

const LANE_WIDTH: f32 = 0.75;
const MAX_GUTTER_WIDTH: f32 = 5.;

#[derive(Default)]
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
        self.active.0.iter().any(Option::is_some)
    }

    pub fn gutter(&self, ix: usize) -> impl IntoElement + use<> {
        let row = self.rows.get(ix).cloned();
        let lanes = self.active.0.len();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                if let Some(row) = &row {
                    row.paint(bounds, lanes, theme::commit_graph_colors(cx), window);
                }
            },
        )
        .w(rems((lanes as f32 * LANE_WIDTH).min(MAX_GUTTER_WIDTH)))
        .max_w(relative(0.32))
        .flex_shrink_0()
        .self_stretch()
    }
}

#[derive(Default)]
struct ActiveLanes(Vec<Option<Oid>>);

impl ActiveLanes {
    fn advance(&mut self, commit: &CommitEntry, includes: impl Fn(&Oid) -> bool) -> GraphRow {
        let incoming = self.lane(commit.id());
        let node = incoming.unwrap_or_else(|| self.free_lane());
        self.0[node] = None;
        let passing = self.0.iter().enumerate().filter_map(|(ix, id)| id.map(|_| ix)).collect();
        let mut parents = Vec::new();
        for (ix, &id) in commit.parents().iter().enumerate() {
            if !includes(&id) {
                continue;
            }
            let lane = self.lane(id).unwrap_or_else(|| {
                let lane = if ix == 0 { node } else { self.free_lane() };
                self.0[lane] = Some(id);
                lane
            });
            if !parents.contains(&lane) {
                parents.push(lane);
            }
        }
        let continues = parents.is_empty() && !commit.parents().is_empty();
        GraphRow::new(
            node,
            incoming.is_some(),
            passing,
            parents,
            continues,
            commit.parents().len() > 1,
        )
    }

    fn lane(&self, id: Oid) -> Option<usize> {
        self.0.iter().position(|target| *target == Some(id))
    }

    fn free_lane(&mut self) -> usize {
        if let Some(ix) = self.0.iter().position(Option::is_none) {
            return ix;
        }
        self.0.push(None);
        self.0.len() - 1
    }
}

struct GraphRow {
    node: usize,
    incoming: bool,
    passing: Vec<usize>,
    parents: Vec<usize>,
    continues: bool,
    merge: bool,
}

impl GraphRow {
    fn new(
        node: usize,
        incoming: bool,
        passing: Vec<usize>,
        parents: Vec<usize>,
        continues: bool,
        merge: bool,
    ) -> Self {
        Self { node, incoming, passing, parents, continues, merge }
    }

    fn paint(&self, bounds: Bounds<Pixels>, lanes: usize, colors: [Hsla; 5], window: &mut Window) {
        let rem = window.rem_size();
        let width = bounds.size.width;
        let inset = (rem * LANE_WIDTH * 0.5).min(width * 0.5);
        let step = (width - inset * 2.) / lanes.saturating_sub(1).max(1) as f32;
        let x = |lane| bounds.left() + inset + step * lane as f32;
        let color = |lane: usize| colors[lane % colors.len()];
        let top = bounds.top();
        let center = bounds.center().y;
        let bottom = bounds.bottom();
        let stroke = rem * 0.09;
        let node = x(self.node);
        let node_color = color(self.node);

        for &lane in &self.passing {
            paint_vertical(window, x(lane), top, bottom, stroke, color(lane));
        }
        if self.incoming {
            paint_vertical(window, node, top, center, stroke, node_color);
        }
        for &lane in &self.parents {
            let target = x(lane);
            if lane == self.node {
                paint_vertical(window, node, center, bottom, stroke, node_color);
            } else {
                let mut curve = PathBuilder::stroke(stroke);
                curve.move_to(point(node, center));
                let control_y = center + (bottom - center) * 0.6;
                curve.cubic_bezier_to(
                    point(target, bottom),
                    point(node, control_y),
                    point(target, control_y),
                );
                if let Ok(path) = curve.build() {
                    window.paint_path(path, color(lane));
                }
            }
        }
        if self.continues {
            let half = bottom - center;
            for (start, end) in [(0., 0.48), (0.65, 0.84)] {
                paint_vertical(
                    window,
                    node,
                    center + half * start,
                    center + half * end,
                    stroke,
                    node_color,
                );
            }
        }

        let radius = rem * if self.merge { 0.30 } else { 0.21 };
        if self.merge {
            let mut marker = PathBuilder::fill();
            marker.add_polygon(
                &[
                    point(node, center - radius),
                    point(node + radius, center),
                    point(node, center + radius),
                    point(node - radius, center),
                ],
                true,
            );
            if let Ok(path) = marker.build() {
                window.paint_path(path, node_color);
            }
        } else {
            let bounds =
                Bounds::new(point(node - radius, center - radius), size(radius * 2., radius * 2.));
            window.paint_quad(fill(bounds, node_color).corner_radii(radius));
        }
    }
}

fn paint_vertical(
    window: &mut Window,
    x: Pixels,
    top: Pixels,
    bottom: Pixels,
    width: Pixels,
    color: Hsla,
) {
    let bounds = Bounds::new(point(x - width * 0.5, top), size(width, bottom - top));
    window.paint_quad(fill(bounds, color));
}
