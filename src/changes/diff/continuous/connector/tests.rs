use std::ops::Range;

use git2::Diff;
use gpui_kit::{Bounds, Pixels, point, px, size};

use crate::changes::diff::continuous::connector::{clipped_band, visible_changes};
use crate::changes::diff::continuous::document::ContinuousDocument;

fn document() -> ContinuousDocument {
    let patch = concat!(
        "diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n",
        "@@ -1,8 +1,9 @@\n",
        " head\n-first\n+replacement\n next\n pivot\n+added\n middle\n more\n-last\n+final\n tail\n",
    );
    let diff = Diff::from_buffer(patch.as_bytes()).expect("parse connector diff fixture");
    ContinuousDocument::from_diff(&diff).expect("build connector bands from full source")
}

fn bounds(top: f32, bottom: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(10.), px(top)), size(px(20.), px(bottom - top)))
}

fn span(top: f32, bottom: f32) -> Range<Pixels> {
    px(top)..px(bottom)
}

#[test]
fn keeps_a_change_visible_in_either_pane() {
    let doc = document();
    let changes = doc.changes();
    assert_eq!(changes.len(), 3);
    assert_eq!(visible_changes(changes, 3..5, 5..6), &changes[1..2]);
    assert_eq!(visible_changes(changes, 8..9, 3..5), &changes[1..]);
    assert_eq!(visible_changes(changes, 3..5, 9..10), &changes[1..]);
}

#[test]
fn keeps_connector_at_viewport_boundaries_including_zero_width_sides() {
    let doc = document();
    let changes = doc.changes();
    assert_eq!(visible_changes(changes, 2..4, 2..4), &changes[..2]);
    assert_eq!(visible_changes(changes, 4..5, 5..6), &changes[1..2]);
    assert!(visible_changes(changes, 9..10, 9..10).is_empty());
}

#[test]
fn omits_bands_outside_or_only_touching_the_vertical_clip() {
    let track = bounds(0., 100.);
    let clip = bounds(30., 70.);
    assert!(clipped_band(track, clip, span(10., 25.), span(15., 30.)).is_none());
    assert!(clipped_band(track, clip, span(70., 85.), span(75., 90.)).is_none());
    assert!(clipped_band(track, clip, span(40., 40.), span(55., 55.)).is_none());
}

#[test]
fn keeps_a_connector_crossing_the_clip_even_when_both_ends_are_outside() {
    let track = bounds(0., 100.);
    let clip = bounds(30., 70.);
    assert!(clipped_band(track, clip, span(10., 20.), span(80., 95.)).is_some());
    assert!(clipped_band(track, clip, span(80., 95.), span(10., 20.)).is_some());
}

#[test]
fn permits_a_single_zero_width_side_for_additions_and_deletions() {
    let track = bounds(0., 100.);
    let clip = bounds(30., 70.);
    assert!(clipped_band(track, clip, span(42., 42.), span(40., 58.)).is_some());
    assert!(clipped_band(track, clip, span(40., 58.), span(42., 42.)).is_some());
}
