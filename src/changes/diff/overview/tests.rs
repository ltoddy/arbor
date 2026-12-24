use git2::Diff;
use gpui_kit::component::diff::DiffSide;

use crate::changes::diff::overview::UnifiedOverview;

const HEADER: &str = "diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n";

#[test]
fn merges_only_adjacent_rows_with_the_same_change_side() {
    let patch = format!(
        "{HEADER}@@ -1,6 +1,5 @@\n lead\n-old one\n-old two\n+first\n+second\n between\n-gone\n end\n"
    );
    let diff = Diff::from_buffer(patch.as_bytes()).expect("parse addition/deletion pairs");
    let overview = UnifiedOverview::from_diff(&diff).expect("overview for textual changes");
    assert_eq!(overview.rows, 8);
    assert_eq!(
        overview.changes,
        [(DiffSide::Original, 1..3), (DiffSide::Modified, 3..5), (DiffSide::Original, 6..7)]
    );
}

#[test]
fn uses_patch_row_order_not_source_line_numbers_and_excludes_eof_markers() {
    let patch = format!(
        "{HEADER}@@ -2 +2 @@\n-old\n+new\n@@ -30 +30 @@\n-last old\n\\ No newline at end of file\n+last new\n\\ No newline at end of file\n"
    );
    let diff = Diff::from_buffer(patch.as_bytes()).expect("parse two hunks with EOF markers");
    let overview = UnifiedOverview::from_diff(&diff).expect("overview for separated hunks");
    assert_eq!(overview.rows, 4);
    assert_eq!(
        overview.changes,
        [
            (DiffSide::Original, 0..1),
            (DiffSide::Modified, 1..2),
            (DiffSide::Original, 2..3),
            (DiffSide::Modified, 3..4),
        ]
    );
}

#[test]
fn omits_overview_for_metadata_and_binary_diffs_without_text_changes() {
    for patch in [
        "diff --git a/file.txt b/file.txt\nold mode 100644\nnew mode 100755\n",
        "diff --git a/file.bin b/file.bin\nindex 1111111..2222222 100644\nBinary files a/file.bin and b/file.bin differ\n",
    ] {
        let diff = Diff::from_buffer(patch.as_bytes()).expect("parse a diff without text rows");
        assert!(UnifiedOverview::from_diff(&diff).is_none(), "{patch:?}");
    }
}
