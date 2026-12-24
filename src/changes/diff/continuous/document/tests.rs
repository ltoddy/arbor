use git2::Diff;
use gpui_kit::component::diff::DiffSide;

use crate::changes::diff::continuous::document::{ContinuousDocument, SourceText, inline_ranges};

const HEADER: &str = "diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n";
const UNEQUAL_BANDS: &str = concat!(
    "@@ -1,11 +1,12 @@\n",
    " head\n lead\n-old\n+new one\n+new two\n+new three\n",
    " mid-a\n mid-b\n mid-c\n mid-d\n-gone one\n-gone two\n+replacement\n",
    " tail-a\n tail-b\n",
);

fn document(hunks: impl AsRef<str>) -> ContinuousDocument {
    let hunks = hunks.as_ref();
    let patch = format!("{HEADER}{hunks}");
    let diff = Diff::from_buffer(patch.as_bytes()).expect("parse continuous diff fixture");
    ContinuousDocument::from_diff(&diff).expect("reconstruct both sources from complete diff")
}

#[test]
fn reconstructs_contiguous_sources_and_separates_bands_at_context() {
    let doc = document(UNEQUAL_BANDS);
    assert_eq!(
        doc.text(DiffSide::Original),
        "head\nlead\nold\nmid-a\nmid-b\nmid-c\nmid-d\ngone one\ngone two\ntail-a\ntail-b\n"
    );
    assert_eq!(
        doc.text(DiffSide::Modified),
        "head\nlead\nnew one\nnew two\nnew three\nmid-a\nmid-b\nmid-c\nmid-d\nreplacement\ntail-a\ntail-b\n"
    );
    let bands: Vec<_> = doc
        .changes()
        .iter()
        .map(|band| (band.rows(DiffSide::Original), band.rows(DiffSide::Modified)))
        .collect();
    assert_eq!(bands, [(2..3, 2..5), (7..9, 9..10)]);
    assert_eq!(doc.row_count(DiffSide::Original), 11);
    assert_eq!(doc.row_count(DiffSide::Modified), 12);
}

#[test]
fn maps_fractional_rows_across_unequal_bands_and_context() {
    let doc = document(UNEQUAL_BANDS);
    for (original, modified) in [
        (0.5, 0.5),
        (2., 2.),
        (2.5, 3.5),
        (3., 5.),
        (5.5, 7.5),
        (8., 9.5),
        (9., 10.),
        (10.5, 11.5),
        (11., 12.),
    ] {
        assert_eq!(doc.opposite_row(DiffSide::Original, original), modified, "old row {original}");
        assert_eq!(doc.opposite_row(DiffSide::Modified, modified), original, "new row {modified}");
    }
    assert_eq!(doc.opposite_row(DiffSide::Original, -5.), 0.);
    assert_eq!(doc.opposite_row(DiffSide::Modified, 50.), 11.);
}

#[test]
fn maps_insertions_and_deletions_to_the_opposite_boundary() {
    let doc = document("@@ -1,4 +1,4 @@\n lead\n+insert\n bridge\n-remove\n tail\n");
    let [insertion, deletion] = doc.changes() else { panic!("expected two separated bands") };
    assert_eq!(insertion.rows(DiffSide::Original), 1..1);
    assert_eq!(insertion.rows(DiffSide::Modified), 1..2);
    assert_eq!(deletion.rows(DiffSide::Original), 2..3);
    assert_eq!(deletion.rows(DiffSide::Modified), 3..3);
    assert_eq!(doc.opposite_row(DiffSide::Modified, 1.5), 1.);
    assert_eq!(doc.opposite_row(DiffSide::Original, 1.), 2.);
    assert_eq!(doc.opposite_row(DiffSide::Original, 2.5), 3.);
    assert_eq!(doc.opposite_row(DiffSide::Modified, 3.), 3.);
}

#[test]
fn maps_to_zero_when_either_file_side_has_no_rows() {
    let cases = [
        (
            DiffSide::Original,
            "new file mode 100644\n--- /dev/null\n+++ b/file.txt\n@@ -0,0 +1,2 @@\n+one\n+two\n",
        ),
        (
            DiffSide::Modified,
            "deleted file mode 100644\n--- a/file.txt\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-one\n-two\n",
        ),
    ];
    for (empty, body) in cases {
        let patch = format!("diff --git a/file.txt b/file.txt\n{body}");
        let diff = Diff::from_buffer(patch.as_bytes()).expect("parse whole-file change");
        let doc = ContinuousDocument::from_diff(&diff).expect("reconstruct whole-file change");
        assert_eq!(doc.row_count(empty), 0);
        assert!(doc.context_folds(empty, 0).is_empty());
        for side in [DiffSide::Original, DiffSide::Modified] {
            assert_eq!(doc.opposite_row(side, 1.5), 0., "empty {empty:?}, source {side:?}");
        }
    }
}

#[test]
fn folds_only_context_outside_each_band_and_merges_touching_context_windows() {
    let doc = document(UNEQUAL_BANDS);
    assert_eq!(doc.context_folds(DiffSide::Original, 0), [0..2, 3..7, 9..11]);
    assert_eq!(doc.context_folds(DiffSide::Modified, 0), [0..2, 5..9, 10..12]);
    assert_eq!(doc.context_folds(DiffSide::Original, 1), [0..1, 4..6, 10..11]);
    assert_eq!(doc.context_folds(DiffSide::Modified, 1), [0..1, 6..8, 11..12]);
    assert!(doc.context_folds(DiffSide::Original, 2).is_empty());
    assert!(doc.context_folds(DiffSide::Modified, usize::MAX).is_empty());
}

#[test]
fn preserves_shared_context_around_a_zero_width_change() {
    let doc = document("@@ -1,3 +1,4 @@\n before\n+insert\n after\n tail\n");
    assert_eq!(doc.context_folds(DiffSide::Original, 0), [0..1, 1..3]);
    assert_eq!(doc.context_folds(DiffSide::Original, 1).as_slice(), std::slice::from_ref(&(2..3)));
    assert_eq!(doc.context_folds(DiffSide::Modified, 1).as_slice(), std::slice::from_ref(&(3..4)));
}

#[test]
fn records_utf8_inline_spans_as_absolute_source_bytes() {
    let doc =
        document(concat!("@@ -1,3 +1,4 @@\n", " é\n-前🙂尾\n-行尾\n+前界尾\n+行é尾\n+unpaired\n",));
    let [band] = doc.changes() else { panic!("expected one replacement band") };
    let old = doc.text(DiffSide::Original);
    let new = doc.text(DiffSide::Modified);
    let original_spans = band.inline_spans(DiffSide::Original);
    let modified_spans = band.inline_spans(DiffSide::Modified);
    assert_eq!(original_spans.len(), 1, "an empty old-side span is not painted");
    assert_eq!(original_spans[0], 6..10);
    assert_eq!(&old[original_spans[0].clone()], "🙂");
    assert_eq!(modified_spans, [6..9, 16..18]);
    assert_eq!(&new[modified_spans[0].clone()], "界");
    assert_eq!(&new[modified_spans[1].clone()], "é");
}

#[test]
fn inline_spans_keep_multibyte_prefixes_and_suffixes_whole() {
    assert_eq!(inline_ranges("é🙂尾\r\n", "éδ尾\n"), Some([2..6, 2..4]));
    assert_eq!(inline_ranges("汉尾", "汉🙂尾"), Some([3..3, 3..7]));
    assert_eq!(inline_ranges("汉🙂尾", "汉尾"), Some([3..7, 3..3]));
    assert_eq!(inline_ranges("aaa", "aaaa"), Some([3..3, 3..4]));
}

#[test]
fn inline_spans_ignore_lf_and_crlf_but_not_a_literal_carriage_return() {
    assert_eq!(inline_ranges("é\r\n", "é"), Some([2..2, 2..2]));
    assert_eq!(inline_ranges("é\r", "é\n"), Some([2..3, 2..2]));
    assert_eq!(inline_ranges("\n", "\r\n"), Some([0..0, 0..0]));
}

#[test]
fn inline_limit_counts_utf8_bytes_without_the_line_ending() {
    let at_limit = format!("{}\r\n", "é".repeat(2048));
    let replacement = format!("{}x\n", "é".repeat(2047));
    let over_limit = format!("{}x\n", "é".repeat(2048));
    assert_eq!(
        inline_ranges(at_limit.as_str(), replacement.as_str()),
        Some([4094..4096, 4094..4095])
    );
    assert!(inline_ranges(over_limit.as_str(), replacement.as_str()).is_none());
    assert!(inline_ranges(replacement.as_str(), over_limit.as_str()).is_none());
}

#[test]
fn eof_markers_remove_only_the_affected_source_newline() {
    for (body, original, modified) in [
        ("-old\n\\ No newline at end of file\n+new\n", "old", "new\n"),
        ("-old\n+new\n\\ No newline at end of file\n", "old\n", "new"),
        ("-old\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n", "old", "new"),
    ] {
        let doc = document(format!("@@ -1 +1 @@\n{body}"));
        assert_eq!(doc.text(DiffSide::Original), original, "{body:?}");
        assert_eq!(doc.text(DiffSide::Modified), modified, "{body:?}");
        assert_eq!(doc.row_count(DiffSide::Original), 1);
        assert_eq!(doc.row_count(DiffSide::Modified), 1);
    }
}

#[test]
fn eof_marker_on_shared_context_removes_both_newlines() {
    let doc = document("@@ -1,2 +1,2 @@\n-old\n+new\n shared\n\\ No newline at end of file\n");
    assert_eq!(doc.text(DiffSide::Original), "old\nshared");
    assert_eq!(doc.text(DiffSide::Modified), "new\nshared");
}

#[test]
fn reconstructs_adjacent_hunks_when_neither_source_has_gaps() {
    let doc = document("@@ -1 +1,2 @@\n-old\n+new\n+extra\n@@ -2 +3 @@\n-last old\n+last new\n");
    assert_eq!(doc.text(DiffSide::Original), "old\nlast old\n");
    assert_eq!(doc.text(DiffSide::Modified), "new\nextra\nlast new\n");
    assert_eq!(doc.changes().len(), 2);
    assert_eq!(doc.changes()[1].rows(DiffSide::Original), 1..2);
    assert_eq!(doc.changes()[1].rows(DiffSide::Modified), 2..3);
}

#[test]
fn rejects_missing_leading_and_inter_hunk_context() {
    for hunks in [
        "@@ -2 +2 @@\n-old\n+new\n",
        "@@ -1 +1 @@\n-old\n+new\n@@ -3 +3 @@\n-third\n+replacement\n",
    ] {
        let patch = format!("{HEADER}{hunks}");
        let diff = Diff::from_buffer(patch.as_bytes()).expect("parse incomplete source fixture");
        assert!(ContinuousDocument::from_diff(&diff).is_none(), "{hunks:?}");
    }
}

#[test]
fn rejects_multiple_files_nontext_patches_and_symlinks() {
    let first = format!("{HEADER}@@ -1 +1 @@\n-old\n+new\n");
    let second = first.replace("file.txt", "other.txt");
    for patch in [
        format!("{first}{second}"),
        "diff --git a/file.txt b/file.txt\nold mode 100644\nnew mode 100755\n".to_owned(),
        "diff --git a/link b/link\nindex 1111111..2222222 120000\n--- a/link\n+++ b/link\n@@ -1 +1 @@\n-old-target\n+new-target\n".to_owned(),
    ] {
        let diff = Diff::from_buffer(patch.as_bytes()).expect("parse unsupported diff fixture");
        assert!(ContinuousDocument::from_diff(&diff).is_none(), "{patch:?}");
    }
}

#[test]
fn rejects_invalid_utf8_in_source_lines() {
    let patch = b"diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n@@ -1 +1 @@\n-old\n+\xff\n";
    let diff = Diff::from_buffer(patch).expect("Git can represent non-UTF-8 line content");
    assert!(ContinuousDocument::from_diff(&diff).is_none());
}

#[test]
fn source_rejects_gaps_and_appends_after_an_unterminated_line() {
    let mut source = SourceText::default();
    assert_eq!(source.append(2, "skipped\n"), None);
    assert_eq!(source.append(1, "first\n"), Some(()));
    assert_eq!(source.remove_patch_newline(), Some(()));
    assert_eq!(source.append(2, "extra\n"), None);
    assert_eq!(source.text, "first");
    assert_eq!(source.rows, 1);
}
