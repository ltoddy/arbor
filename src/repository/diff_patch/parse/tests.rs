use crate::repository::diff_patch::parse::{change_prefix, parse_hunk_header};
use crate::repository::diff_patch::{DiffPatch, PatchError, PatchHunk, SourceLine};

#[test]
fn hunk_header_reads_implicit_counts_zero_counts_and_label_whitespace() {
    assert_eq!(
        parse_hunk_header("@@ -0,0 +1 @@  label  \n").expect("parse start-of-file insertion"),
        ((0, 0), (1, 1), "  label  ".to_owned()),
    );
    assert_eq!(
        parse_hunk_header("@@ -4,2 +3,0 @@\n").expect("parse deletion header without label"),
        ((4, 2), (3, 0), String::new()),
    );
}

#[test]
fn rejects_incomplete_hunk_headers_at_the_missing_component() {
    assert!(matches!(parse_hunk_header("@@ +4 @@\n"), Err(PatchError::InvalidHunkHeader)));
    assert!(matches!(parse_hunk_header("@@ -4 @@\n"), Err(PatchError::InvalidHunkCoordinates)));
    assert!(matches!(parse_hunk_header("@@ -4 +4\n"), Err(PatchError::InvalidHunkLabel)));
    assert!(matches!(
        parse_hunk_header("@@ -1 +2, @@\n"),
        Err(PatchError::Coordinate { value, .. }) if value.is_empty()
    ));
}

#[test]
fn validates_hunk_counts_independently_for_each_side() {
    let lines = [
        SourceLine::new(0, 0, ' ', (Some(1), Some(1)), "context\n".to_owned()),
        SourceLine::new(1, 0, '-', (Some(2), None), "old\n".to_owned()),
        SourceLine::new(2, 0, '+', (None, Some(2)), "new\n".to_owned()),
        SourceLine::new(3, 0, '+', (None, Some(3)), "extra\n".to_owned()),
    ];
    let hunk = PatchHunk::new(0, String::new(), (1, 2), (1, 3), 0);
    DiffPatch::validate_hunk(&hunk, &lines).expect("accept counts for both sides");
    for (old, new) in [(3, 3), (2, 2)] {
        let hunk = PatchHunk::new(0, String::new(), (1, old), (1, new), 0);
        assert!(
            matches!(DiffPatch::validate_hunk(&hunk, &lines), Err(PatchError::HunkCountMismatch)),
            "declared counts {old} and {new}"
        );
    }
}

#[test]
fn rewrites_plain_and_quoted_path_prefixes_without_touching_path_bytes() {
    assert_eq!(change_prefix("b/docs/a.txt", 'a').expect("rewrite plain prefix"), "a/docs/a.txt");
    assert_eq!(
        change_prefix(r#""a/caf\303\251.txt""#, 'b').expect("rewrite quoted prefix"),
        r#""b/caf\303\251.txt""#,
    );
    assert!(matches!(change_prefix("docs/file.txt", 'a'), Err(PatchError::UnsupportedPathQuoting)));
}
