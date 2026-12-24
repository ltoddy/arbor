use crate::repository::diff_patch::{
    DiffPatch, LineEndpoint, LineSelection, PartialPatchError, PatchDirection, PatchError,
    PatchScope, SourceSide,
};

const PATCH: &str = concat!(
    "diff --git a/file.txt b/file.txt\n",
    "index 1111111..2222222 100644\n",
    "--- a/file.txt\n+++ b/file.txt\n",
    "@@ -2,6 +2,6 @@ nearby\n",
    " lead\n-old one\n-old two\n+new one\n+new two\n+new three\n pivot\n-remove\n tail\n",
    "@@ -20 +20,2 @@ distant\n",
    " distant\n+added\n",
);
const TEXT_HEADER: &str = "diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n";
const ADDED: &str = concat!(
    "diff --git a/file.txt b/file.txt\n",
    "new file mode 100755\nindex 0000000..2222222\n",
    "--- /dev/null\n+++ b/file.txt\n",
    "@@ -0,0 +1,2 @@\n+first\n+second\n",
);
const DELETED: &str = concat!(
    "diff --git a/file.txt b/file.txt\n",
    "deleted file mode 100644\nindex 1111111..0000000\n",
    "--- a/file.txt\n+++ /dev/null\n",
    "@@ -1,2 +0,0 @@\n-first\n-second\n",
);
const EMPTY_ADDED: &str = concat!(
    "diff --git a/file.txt b/file.txt\n",
    "new file mode 100755\nindex 0000000..e69de29\n",
    "--- /dev/null\n+++ b/file.txt\n",
);
const EMPTY_DELETED: &str = concat!(
    "diff --git a/file.txt b/file.txt\n",
    "deleted file mode 100755\nindex e69de29..0000000\n",
    "--- a/file.txt\n+++ /dev/null\n",
);
const MODE_CHANGE: &str = "diff --git a/file.txt b/file.txt\nold mode 100644\nnew mode 100755\n";
const BINARY: &str = concat!(
    "diff --git a/file.bin b/file.bin\n",
    "index 1111111..2222222 100644\n",
    "Binary files a/file.bin and b/file.bin differ\n",
);
const NO_NEWLINE: &str = concat!(
    "@@ -1 +1 @@\n",
    "-old\n\\ No newline at end of file\n",
    "+new\n\\ No newline at end of file\n",
);

fn line_scope(
    patch: &DiffPatch,
    anchor_side: SourceSide,
    anchor_line: u32,
    head_side: SourceSide,
    head_line: u32,
) -> PatchScope {
    let anchor = LineEndpoint::new(anchor_side, anchor_line).expect("build selection anchor");
    let head = LineEndpoint::new(head_side, head_line).expect("build selection head");
    PatchScope::lines(
        LineSelection::from_endpoints(patch, anchor, head).expect("resolve selection endpoints"),
    )
}

#[test]
fn parses_source_positions_and_coordinates_across_hunks() {
    let patch = DiffPatch::parse(PATCH).expect("parse two-hunk patch");
    let coordinates: Vec<_> = patch
        .source_lines()
        .iter()
        .map(|line| (line.position(), line.origin(), line.original_line(), line.modified_line()))
        .collect();
    assert_eq!(
        coordinates,
        [
            (5, ' ', Some(2), Some(2)),
            (6, '-', Some(3), None),
            (7, '-', Some(4), None),
            (8, '+', None, Some(3)),
            (9, '+', None, Some(4)),
            (10, '+', None, Some(5)),
            (11, ' ', Some(5), Some(6)),
            (12, '-', Some(6), None),
            (13, ' ', Some(7), Some(7)),
            (15, ' ', Some(20), Some(20)),
            (16, '+', None, Some(21)),
        ],
    );
    assert_eq!(patch.partial_error(), None);
    assert!(patch.is_block_discardable());
}

#[test]
fn splits_blocks_at_context_and_hunk_boundaries() {
    let raw = format!(
        "{TEXT_HEADER}@@ -2,3 +2 @@\n-first\n middle\n-last\n@@ -10 +8,2 @@\n-old\n+new\n+extra\n"
    );
    let patch =
        DiffPatch::parse(raw.as_str()).expect("parse changes separated by context and headers");
    let blocks = patch.blocks();
    let coordinates: Vec<_> = blocks
        .iter()
        .map(|block| (block.index(), block.original(), block.modified(), block.count()))
        .collect();
    assert_eq!(
        coordinates,
        [(0, Some(2), None, 1), (1, Some(4), None, 1), (2, Some(10), Some(8), 3)]
    );
    assert!(!blocks[2].contains(7));
    assert!(blocks[2].contains(8));
    assert!(blocks[2].contains(10));
    assert!(!blocks[2].contains(11));
    assert_eq!(
        patch.selected_changed_line_count(&blocks[2].scope()).expect("count final block"),
        3
    );
}

#[test]
fn rejects_empty_invalid_and_multiple_file_patches() {
    assert!(matches!(DiffPatch::parse(""), Err(PatchError::PatchIsEmpty)));
    assert!(matches!(
        DiffPatch::parse("diff --git a/file.txt b/file.txt\ninvalid header\n"),
        Err(PatchError::Git { .. })
    ));
    let second = PATCH.replace("file.txt", "other.txt");
    assert!(matches!(DiffPatch::parse(format!("{PATCH}{second}")), Err(PatchError::MultipleFiles)));
}

#[test]
fn malformed_text_body_is_reported_without_accepting_an_incomplete_hunk() {
    let truncated = format!("{TEXT_HEADER}@@ -1,2 +1,2 @@\n-old\n+new\n");
    assert!(matches!(DiffPatch::parse(truncated.as_str()), Err(PatchError::Git { .. })));
    let unprefixed_context = format!("{TEXT_HEADER}@@ -1,2 +1,2 @@\n\n-old\n+new\n");
    assert!(matches!(
        DiffPatch::parse(unprefixed_context.as_str()),
        Err(PatchError::UnsupportedPatchBody)
    ));
}

#[test]
fn classifies_mode_changes_as_metadata_but_preserves_whole_forward_patch() {
    let patch = DiffPatch::parse(MODE_CHANGE).expect("parse mode-only patch");
    assert!(matches!(patch.partial_error, Some(PartialPatchError::Metadata)));
    assert!(!patch.is_block_discardable());
    assert_eq!(
        patch
            .selected_patch(&PatchScope::file(), PatchDirection::forward())
            .expect("keep raw mode patch"),
        MODE_CHANGE,
    );
    assert!(matches!(
        patch.selected_patch(&PatchScope::file(), PatchDirection::reverse()),
        Err(PatchError::MetadataReverseUnsupported)
    ));
}

#[test]
fn binary_patches_have_no_text_blocks_and_cannot_be_reversed() {
    let patch = DiffPatch::parse(BINARY).expect("parse binary diff summary");
    assert!(patch.partial_error().is_some());
    assert!(patch.blocks().is_empty());
    assert!(!patch.is_block_discardable());
    assert!(matches!(
        patch.selected_patch(&PatchScope::file(), PatchDirection::reverse()),
        Err(PatchError::BinaryReverseUnsupported)
    ));
}

#[test]
fn endpoint_validation_distinguishes_anchor_head_and_zero() {
    let patch = DiffPatch::parse(PATCH).expect("parse endpoint fixture");
    let present =
        LineEndpoint::new(SourceSide::modified(), 5).expect("last added line in first run");
    let gap = LineEndpoint::new(SourceSide::original(), 8).expect("positive line outside hunks");
    assert_eq!(patch.source_position(present), Some(10));
    assert_eq!(patch.source_position(gap), None);
    assert!(matches!(
        LineEndpoint::new(SourceSide::original(), 0),
        Err(PatchError::InvalidLineNumber)
    ));
    assert!(matches!(
        LineSelection::from_endpoints(&patch, gap, present),
        Err(PatchError::SelectionAnchorIsOutsideThePatch)
    ));
    assert!(matches!(
        LineSelection::from_endpoints(&patch, present, gap),
        Err(PatchError::SelectionHeadIsOutsideThePatch)
    ));
}

#[test]
fn same_side_selection_normalizes_drag_order_and_only_selects_that_side() {
    let patch = DiffPatch::parse(PATCH).expect("parse selection fixture");
    let scope = line_scope(&patch, SourceSide::original(), 6, SourceSide::original(), 3);
    assert_eq!(patch.selected_changed_line_count(&scope).expect("count only removals"), 3);
    assert_eq!(
        patch.selected_patch(&scope, PatchDirection::forward()).expect("render removes only"),
        format!(
            "{TEXT_HEADER}@@ -2,6 +2,3 @@ nearby\n lead\n-old one\n-old two\n pivot\n-remove\n tail\n"
        ),
    );
}

#[test]
fn modified_side_keeps_unselected_removals_as_context_and_drops_unselected_insertions() {
    let patch = DiffPatch::parse(PATCH).expect("parse selection fixture");
    let scope = line_scope(&patch, SourceSide::modified(), 3, SourceSide::modified(), 4);
    assert_eq!(patch.selected_changed_line_count(&scope).expect("count only insertions"), 2);
    assert_eq!(
        patch.selected_patch(&scope, PatchDirection::forward()).expect("render two insertions"),
        format!(
            "{TEXT_HEADER}@@ -2,6 +2,8 @@ nearby\n lead\n old one\n old two\n+new one\n+new two\n pivot\n remove\n tail\n"
        ),
    );
}

#[test]
fn mixed_side_selection_includes_both_origins_and_shifts_the_next_hunk() {
    let patch = DiffPatch::parse(PATCH).expect("parse selection fixture");
    let scope = line_scope(&patch, SourceSide::original(), 4, SourceSide::modified(), 21);
    assert_eq!(patch.selected_changed_line_count(&scope).expect("count changes across hunks"), 6);
    assert_eq!(
        patch.selected_patch(&scope, PatchDirection::forward()).expect("render mixed selection"),
        format!(
            concat!(
                "{}@@ -2,6 +2,7 @@ nearby\n lead\n old one\n-old two\n+new one\n+new two\n+new three\n pivot\n-remove\n tail\n",
                "@@ -20,1 +21,2 @@ distant\n distant\n+added\n",
            ),
            TEXT_HEADER
        ),
    );
}

#[test]
fn invalid_scopes_and_context_only_selections_report_distinct_errors() {
    let patch = DiffPatch::parse(PATCH).expect("parse selection fixture");
    let (start, end) = (8, 7);
    let reversed = PatchScope::lines(LineSelection::new(start..=end));
    assert!(matches!(
        patch.selected_changed_line_count(&reversed),
        Err(PatchError::EmptySelection)
    ));
    let past_end = PatchScope::lines(LineSelection::new(16..=17));
    for scope in [past_end, PatchScope::block(patch.blocks().len())] {
        assert!(
            matches!(
                patch.selected_changed_line_count(&scope),
                Err(PatchError::SelectionIsOutsideThePatch)
            ),
            "scope {scope:?}"
        );
    }
    let context = line_scope(&patch, SourceSide::original(), 5, SourceSide::original(), 5);
    assert_eq!(patch.selected_changed_line_count(&context).expect("count context selection"), 0);
    assert!(matches!(
        patch.selected_patch(&context, PatchDirection::forward()),
        Err(PatchError::NoChangedLines)
    ));
    let no_hunks = DiffPatch::parse(EMPTY_ADDED).expect("parse empty added file");
    assert!(matches!(
        no_hunks.selected_changed_line_count(&context),
        Err(PatchError::PatchHasNoSourceLines)
    ));
}

#[test]
fn reversing_a_block_emits_removals_before_additions_and_skips_other_hunks() {
    let patch = DiffPatch::parse(PATCH).expect("parse two-hunk patch");
    assert_eq!(
        patch
            .selected_patch(&patch.blocks()[0].scope(), PatchDirection::reverse())
            .expect("reverse first block"),
        format!(
            "{TEXT_HEADER}@@ -2,6 +2,5 @@ nearby\n lead\n-new one\n-new two\n-new three\n+old one\n+old two\n pivot\n tail\n"
        ),
    );
}

#[test]
fn partial_file_creation_and_full_reversal_preserve_executable_mode() {
    let patch = DiffPatch::parse(ADDED).expect("parse added executable");
    assert!(!patch.is_block_discardable());
    let first = line_scope(&patch, SourceSide::modified(), 1, SourceSide::modified(), 1);
    assert_eq!(
        patch.selected_patch(&first, PatchDirection::forward()).expect("create file with one line"),
        concat!(
            "diff --git a/file.txt b/file.txt\nnew file mode 100755\n",
            "--- /dev/null\n+++ b/file.txt\n@@ -0,0 +1,1 @@\n+first\n",
        ),
    );
    assert_eq!(
        patch
            .selected_patch(&PatchScope::file(), PatchDirection::reverse())
            .expect("remove entire file"),
        concat!(
            "diff --git a/file.txt b/file.txt\ndeleted file mode 100755\n",
            "--- a/file.txt\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-first\n-second\n",
        ),
    );
}

#[test]
fn partial_file_deletion_keeps_a_regular_target_and_reverse_restores_the_file() {
    let patch = DiffPatch::parse(DELETED).expect("parse deleted file");
    let first = line_scope(&patch, SourceSide::original(), 1, SourceSide::original(), 1);
    assert_eq!(
        patch.selected_patch(&first, PatchDirection::forward()).expect("delete one line only"),
        format!("{TEXT_HEADER}@@ -1,2 +1,1 @@\n-first\n second\n"),
    );
    assert_eq!(
        patch
            .selected_patch(&PatchScope::file(), PatchDirection::reverse())
            .expect("recreate deleted file"),
        concat!(
            "diff --git a/file.txt b/file.txt\nnew file mode 100644\n",
            "--- /dev/null\n+++ b/file.txt\n@@ -0,0 +1,2 @@\n+first\n+second\n",
        ),
    );
}

#[test]
fn reverses_empty_file_patches_by_swapping_paths_and_object_ids() {
    for (raw, expected) in [(EMPTY_ADDED, EMPTY_DELETED), (EMPTY_DELETED, EMPTY_ADDED)] {
        let patch = DiffPatch::parse(raw).expect("parse file patch without hunks");
        assert!(matches!(patch.partial_error, Some(PartialPatchError::NoTextHunks)));
        assert_eq!(
            patch
                .selected_patch(&PatchScope::file(), PatchDirection::reverse())
                .expect("reverse empty file change"),
            expected
        );
    }
}

#[test]
fn eof_markers_stay_with_their_lines_in_reverse_patch_and_reversed_bytes() {
    let patch = DiffPatch::parse(format!("{TEXT_HEADER}{NO_NEWLINE}")).expect("parse EOF markers");
    let positions: Vec<_> =
        patch.source_lines().iter().map(|line| (line.position(), line.has_no_newline())).collect();
    assert_eq!(positions, [(4, true), (6, true)]);
    let block = patch.blocks()[0].scope();
    assert_eq!(
        patch.selected_patch(&block, PatchDirection::reverse()).expect("reverse EOF replacement"),
        format!(
            "{TEXT_HEADER}@@ -1,1 +1,1 @@\n-new\n\\ No newline at end of file\n+old\n\\ No newline at end of file\n"
        ),
    );
    assert_eq!(patch.reverse_block(&block, b"new").as_deref(), Some(b"old".as_slice()));
    assert_eq!(patch.reverse_block(&block, b"new\n"), None);
}

#[test]
fn partial_selection_cannot_put_another_line_after_an_unterminated_line() {
    let patch =
        DiffPatch::parse(format!("{TEXT_HEADER}{NO_NEWLINE}")).expect("parse EOF replacement");
    let add_only = line_scope(&patch, SourceSide::modified(), 1, SourceSide::modified(), 1);
    assert!(matches!(
        patch.selected_patch(&add_only, PatchDirection::forward()),
        Err(PatchError::ModifiedEofConflict)
    ));
    let restore_only = line_scope(&patch, SourceSide::original(), 1, SourceSide::original(), 1);
    assert!(matches!(
        patch.selected_patch(&restore_only, PatchDirection::reverse()),
        Err(PatchError::ModifiedEofConflict)
    ));
}

#[test]
fn reverse_block_preserves_unselected_bytes_and_uniform_crlf_endings() {
    let patch =
        DiffPatch::parse(format!("{TEXT_HEADER}@@ -2,3 +2,3 @@\n lead\n-old\n+new\n tail\n"))
            .expect("parse block with context");
    let scope = patch.blocks()[0].scope();
    for (actual, expected) in [
        ("before\nlead\nnew\ntail\nafter\n", "before\nlead\nold\ntail\nafter\n"),
        (
            "before\r\nlead\r\nnew\r\ntail\r\nafter\r\n",
            "before\r\nlead\r\nold\r\ntail\r\nafter\r\n",
        ),
    ] {
        assert_eq!(
            patch.reverse_block(&scope, actual.as_bytes()).as_deref(),
            Some(expected.as_bytes())
        );
    }
    for actual in
        ["before\nlead\nchanged\ntail\n", "before\r\nlead\r\nnew\ntail\r\n", "before\nlead\nnew\n"]
    {
        assert_eq!(patch.reverse_block(&scope, actual.as_bytes()), None, "worktree {actual:?}");
    }
}

#[test]
fn reverse_block_restores_lines_at_zero_length_modified_hunk() {
    let patch = DiffPatch::parse(format!("{TEXT_HEADER}@@ -2 +1,0 @@\n-removed\n"))
        .expect("parse deletion without context");
    let worktree = b"lead\ntail\n";
    assert_eq!(
        patch.reverse_block(&patch.blocks()[0].scope(), worktree).as_deref(),
        Some(b"lead\nremoved\ntail\n".as_slice())
    );
    for scope in [PatchScope::file(), PatchScope::block(1)] {
        assert_eq!(patch.reverse_block(&scope, worktree), None, "scope {scope:?}");
    }
}
