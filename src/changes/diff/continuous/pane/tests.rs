use std::sync::Arc;

use git2::Diff;
use gpui_kit::component::Theme;
use gpui_kit::component::diff::{DiffLinePosition, DiffSide};
use gpui_kit::component::input::{FoldRange, LineDecoration};

use crate::changes::diff::continuous::document::ContinuousDocument;
use crate::changes::diff::continuous::pane::{ContextFolds, PaneRows, SearchRows};

fn position(line: usize) -> DiffLinePosition {
    DiffLinePosition::new("main.rs", DiffSide::Modified, line)
}

fn project(position: &DiffLinePosition) -> Option<usize> {
    let path: &str = position.path();
    (position.side() == DiffSide::Modified && path == "main.rs").then(|| position.line() - 1)
}

#[test]
fn projects_search_hits_in_row_order_without_duplicates_or_the_active_row() {
    let positions = [
        position(5),
        DiffLinePosition::new("other.rs", DiffSide::Modified, 4),
        position(1),
        position(3),
        position(5),
        DiffLinePosition::new("main.rs", DiffSide::Original, 7),
        position(3),
    ];
    let rows = SearchRows::new(&positions, Some(&position(3)), project);
    assert_eq!(rows.hits, [0, 4]);
    assert_eq!(rows.active, Some(2));
}

#[test]
fn unprojectable_active_match_does_not_hide_a_valid_row_at_the_same_line() {
    let positions = [position(2), position(4)];
    let active = DiffLinePosition::new("main.rs", DiffSide::Original, 2);
    let rows = SearchRows::new(&positions, Some(&active), project);
    assert_eq!(rows.hits, [1, 3]);
    assert_eq!(rows.active, None);
}

#[test]
fn retains_the_active_match_even_if_not_in_the_projected_hits() {
    let rows = SearchRows::new(&[], Some(&position(1)), project);
    assert_eq!(rows.active, Some(0));
    assert!(rows.hits.is_empty());
}

#[test]
fn search_highlights_keep_nonactive_matches_at_the_limit() {
    let positions: Vec<_> = (1..=128).map(position).collect();
    let rows = SearchRows::new(&positions, Some(&positions[127]), project);
    assert_eq!(rows.hits, (0..127).collect::<Vec<_>>());
    assert_eq!(rows.active, Some(127));
}

#[test]
fn search_highlight_limit_applies_before_projection() {
    let mut positions = vec![DiffLinePosition::new("other.rs", DiffSide::Modified, 1); 128];
    positions.push(position(2));
    assert!(SearchRows::new(&positions, None, project).hits.is_empty());
    let rows = SearchRows::new(&positions, Some(&positions[128]), project);
    assert!(rows.hits.is_empty());
    assert_eq!(rows.active, Some(1));
}

#[test]
fn detects_missing_context_folds_and_changed_endpoints_after_syntax_refresh() {
    let mut folds = ContextFolds::default();
    folds.custom.extend([FoldRange::new(2, 5), FoldRange::new(8, 12)]);
    let original = [FoldRange::new(1, 6), FoldRange::new(2, 5), FoldRange::new(8, 12)];
    let changed = [FoldRange::new(1, 6), FoldRange::new(2, 5), FoldRange::new(8, 11)];
    assert!(!folds.missing_from(&original));
    assert!(folds.missing_from(&original[..2]));
    assert!(folds.missing_from(&changed));
    assert!(!ContextFolds::default().missing_from(&[]));
}

#[test]
fn provides_context_and_syntax_folds_together() {
    let mut folds = ContextFolds::default();
    folds.custom.push(FoldRange::new(5, 9));
    folds.syntax.extend([FoldRange::new(0, 2), FoldRange::new(5, 7)]);
    assert_eq!(
        folds.candidates(),
        [FoldRange::new(5, 9), FoldRange::new(0, 2), FoldRange::new(5, 7)]
    );
}

#[test]
fn clips_change_rows_and_search_highlights_to_the_visible_range() {
    let patch = concat!(
        "diff --git a/main.rs b/main.rs\n--- a/main.rs\n+++ b/main.rs\n",
        "@@ -1,4 +1,6 @@\n lead\n-old\n+first\n+second\n+third\n gap\n-original\n+replacement\n",
    );
    let diff = Diff::from_buffer(patch.as_bytes()).expect("parse separated change bands");
    let document = ContinuousDocument::from_diff(&diff).expect("build pane document");
    let rows = PaneRows::new(DiffSide::Modified, Arc::new(document));
    rows.search.replace(SearchRows::new(
        &[position(1), position(3), position(5), position(6)],
        Some(&position(5)),
        project,
    ));
    let theme = Theme::default();
    let decorated: Vec<_> =
        rows.decorations(2..5, &theme).iter().map(LineDecoration::row).collect();
    assert_eq!(decorated, [2, 3, 2, 4]);
    assert!(rows.decorations(4..4, &theme).is_empty());
}
