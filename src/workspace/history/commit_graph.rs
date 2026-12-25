use std::collections::HashSet;

use git2::Oid;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    Bounds, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder, Pixels,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, fill, point, quad, relative,
    rems, size, transparent_black,
};

use crate::repository::CommitEntry;
use crate::theme;
use crate::workspace::history::messages;

const LANE_WIDTH: f32 = 0.70;
const MIN_LANE_WIDTH: f32 = 0.58;
const MAX_GUTTER_FRACTION: f32 = 0.25;
const MAX_DETAILED_LANES: usize = 6;

#[derive(Default)]
pub struct CommitGraph {
    rows: Vec<GraphRow>,
    active: ActiveLanes,
    slots: usize,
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
        self.rows.extend(commits.map(|commit| {
            let row = self.active.advance(commit, &includes);
            self.slots = self.slots.max(row.slots());
            row
        }));
    }

    pub fn has_open_lanes(&self) -> bool {
        self.active.detailed.iter().any(Option::is_some) || !self.active.folded.is_empty()
    }

    pub fn gutter(&self, ix: usize) -> impl IntoElement + use<> {
        let row = self.rows.get(ix).copied();
        let slots = self.slots;
        let drawing = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                if let Some(row) = row.filter(|_| bounds.size.width > Pixels::ZERO) {
                    let layout = LaneLayout::new(bounds.size.width, window.rem_size(), slots);
                    row.paint(
                        bounds,
                        layout,
                        theme::commit_graph_colors(cx),
                        cx.theme().muted_foreground,
                        window,
                    );
                }
            },
        )
        .size_full();
        let gutter = div()
            .w(rems(slots as f32 * LANE_WIDTH))
            .max_w(relative(MAX_GUTTER_FRACTION))
            .flex_shrink_0()
            .self_stretch()
            .child(drawing);
        if row.is_some_and(GraphRow::may_show_folded_lanes) {
            gutter
                .id("commit-graph")
                .tooltip(|window, cx| {
                    Tooltip::new(messages::folded_graph_lanes()).build(window, cx)
                })
                .into_any_element()
        } else {
            gutter.into_any_element()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Lane(u8);

impl Lane {
    const FOLDED: Self = Self(MAX_DETAILED_LANES as u8);

    fn new(index: usize) -> Self {
        Self(index as u8)
    }

    fn index(self) -> usize {
        usize::from(self.0)
    }

    fn detailed_index(self) -> Option<usize> {
        (self != Self::FOLDED).then_some(self.index())
    }

    fn bit(self) -> u8 {
        1 << self.0
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct LaneSet(u8);

impl LaneSet {
    fn insert(&mut self, lane: Lane) {
        self.0 |= lane.bit();
    }

    fn contains(self, lane: Lane) -> bool {
        self.0 & lane.bit() != 0
    }

    fn below(self, limit: usize) -> impl Iterator<Item = Lane> {
        (0..limit).map(Lane::new).filter(move |&lane| self.contains(lane))
    }

    fn reaches(self, limit: usize) -> bool {
        self.0 >> limit != 0
    }

    fn is_empty(self) -> bool {
        self.0 == 0
    }
}

#[derive(Default)]
struct ActiveLanes {
    detailed: [Option<Oid>; MAX_DETAILED_LANES],
    folded: HashSet<Oid>,
}

impl ActiveLanes {
    fn advance(&mut self, commit: &CommitEntry, includes: impl Fn(&Oid) -> bool) -> GraphRow {
        let id = commit.id();
        let incoming = self.take(id);
        let node =
            incoming.filter(|&lane| lane != Lane::FOLDED).unwrap_or_else(|| self.free_lane());

        let mut passing = LaneSet::default();
        for (index, target) in self.detailed.iter().enumerate() {
            if target.is_some() {
                passing.insert(Lane::new(index));
            }
        }
        let mut parents = LaneSet::default();
        for (index, &id) in commit.parents().iter().enumerate() {
            if !includes(&id) {
                continue;
            }
            let lane = self.find(id).unwrap_or_else(|| {
                let lane = if index == 0 { node } else { self.free_lane() };
                if let Some(index) = lane.detailed_index() {
                    self.detailed[index] = Some(id);
                } else {
                    self.folded.insert(id);
                }
                lane
            });
            parents.insert(lane);
        }
        GraphRow::new(
            node,
            incoming,
            passing,
            parents,
            parents.is_empty() && !commit.parents().is_empty(),
            commit.parents().len() > 1,
        )
    }

    fn take(&mut self, id: Oid) -> Option<Lane> {
        let lane = self.find(id)?;
        if let Some(index) = lane.detailed_index() {
            self.detailed[index] = None;
        } else {
            self.folded.remove(&id);
        }
        Some(lane)
    }

    fn find(&self, id: Oid) -> Option<Lane> {
        self.detailed
            .iter()
            .position(|target| *target == Some(id))
            .map(Lane::new)
            .or_else(|| self.folded.contains(&id).then_some(Lane::FOLDED))
    }

    fn free_lane(&self) -> Lane {
        self.detailed.iter().position(Option::is_none).map_or(Lane::FOLDED, Lane::new)
    }
}

struct LaneLayout {
    step: Pixels,
    detailed: usize,
}

impl LaneLayout {
    fn new(width: Pixels, rem: Pixels, slots: usize) -> Self {
        let capacity = (width / (rem * MIN_LANE_WIDTH)).floor().max(1.) as usize;
        let shown = slots.min(capacity).max(1);
        let detailed = if shown < slots { shown - 1 } else { shown.min(MAX_DETAILED_LANES) };
        let step = (width / shown as f32).min(rem * LANE_WIDTH);
        Self { step, detailed }
    }

    fn is_folded(&self, lane: Lane) -> bool {
        lane.index() >= self.detailed
    }

    fn x(&self, left: Pixels, lane: Lane) -> Pixels {
        left + self.step * (lane.index().min(self.detailed) as f32 + 0.5)
    }
}

#[derive(Clone, Copy, Debug)]
struct GraphRow {
    node: Lane,
    incoming: Option<Lane>,
    passing: LaneSet,
    parents: LaneSet,
    continues: bool,
    merge: bool,
}

impl GraphRow {
    fn new(
        node: Lane,
        incoming: Option<Lane>,
        passing: LaneSet,
        parents: LaneSet,
        continues: bool,
        merge: bool,
    ) -> Self {
        Self { node, incoming, passing, parents, continues, merge }
    }

    fn slots(&self) -> usize {
        let lanes = self.node.bit() | self.passing.0 | self.parents.0;
        (u8::BITS - lanes.leading_zeros()) as usize
    }

    fn may_show_folded_lanes(self) -> bool {
        self.node.index() > 0 || self.parents.reaches(1) || self.incoming == Some(Lane::FOLDED)
    }

    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        layout: LaneLayout,
        colors: [Hsla; 5],
        muted: Hsla,
        window: &mut Window,
    ) {
        let rem = window.rem_size();
        let x = |lane| layout.x(bounds.left(), lane);
        let color = |lane: Lane| colors[lane.index() % colors.len()];
        let top = bounds.top();
        let center = bounds.center().y;
        let bottom = bounds.bottom();
        let stroke = (rem * 0.09).min(layout.step * 0.15);
        let node = x(self.node);
        let folded = layout.is_folded(self.node);
        let node_color = if folded { muted } else { color(self.node) };

        for lane in self.passing.below(layout.detailed) {
            paint_vertical(window, x(lane), top, bottom, stroke, color(lane));
        }
        if !folded && let Some(incoming) = self.incoming {
            if layout.is_folded(incoming) {
                paint_fold_hint(window, node, center, top, layout.step, stroke, muted);
            } else {
                paint_vertical(window, node, top, center, stroke, node_color);
            }
        }
        for lane in self.parents.below(layout.detailed) {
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
        if !folded && self.parents.reaches(layout.detailed) {
            paint_fold_hint(window, node, center, bottom, layout.step, stroke, muted);
        }
        if self.continues && !folded {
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

        let radius = (rem * if self.merge { 0.30 } else { 0.21 }).min(layout.step * 0.40);
        if !self.merge {
            let bounds =
                Bounds::new(point(node - radius, center - radius), size(radius * 2., radius * 2.));
            let dot = if folded {
                quad(bounds, radius, transparent_black(), stroke, node_color, Default::default())
            } else {
                fill(bounds, node_color).corner_radii(radius)
            };
            window.paint_quad(dot);
            return;
        }

        let mut marker = if folded { PathBuilder::stroke(stroke) } else { PathBuilder::fill() };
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
    }
}

fn paint_fold_hint(
    window: &mut Window,
    x: Pixels,
    center: Pixels,
    edge: Pixels,
    step: Pixels,
    stroke: Pixels,
    color: Hsla,
) {
    let mut hint = PathBuilder::stroke(stroke);
    for (start, end) in [(0.34, 0.54), (0.67, 0.89)] {
        let at = |t| point(x + step * 0.52 * t, center + (edge - center) * t);
        hint.move_to(at(start));
        hint.line_to(at(end));
    }
    if let Ok(path) = hint.build() {
        window.paint_path(path, color);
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
