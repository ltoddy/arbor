use gpui_kit::component::diff::DiffSide;

use crate::changes::diff::tools::selection::block_at_line;
use crate::repository::DiffPatch;

const PATCH: &str = concat!(
    "diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n",
    "@@ -2,5 +2,5 @@\n lead\n-old\n+first\n+second\n divider\n-deleted\n tail\n",
    "@@ -12 +12,2 @@\n distant\n+added\n",
);

#[test]
fn selection_finds_the_same_block_from_both_sides_of_a_replacement() {
    let model = DiffPatch::parse(PATCH).expect("parse selection fixture");
    assert_eq!(block_at_line(&model, DiffSide::Original, 3), Some(0));
    assert_eq!(block_at_line(&model, DiffSide::Modified, 3), Some(0));
    assert_eq!(block_at_line(&model, DiffSide::Modified, 4), Some(0));
    assert_eq!(block_at_line(&model, DiffSide::Original, 5), Some(1));
    assert_eq!(block_at_line(&model, DiffSide::Modified, 5), None);
}

#[test]
fn selection_resolves_later_hunks_without_selecting_context_or_gaps() {
    let model = DiffPatch::parse(PATCH).expect("parse selection fixture");
    assert_eq!(block_at_line(&model, DiffSide::Modified, 13), Some(2));
    for line in [0, 1, 2, 6, 7, 11, 12, 14, usize::MAX] {
        assert_eq!(block_at_line(&model, DiffSide::Modified, line), None, "line {line}");
    }
    assert_eq!(block_at_line(&model, DiffSide::Original, 13), None);
}
