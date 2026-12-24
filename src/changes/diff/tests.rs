use gpui_kit::component::diff::DiffFile;

use crate::changes::diff::requires_unified_view;

#[test]
fn requires_unified_view_for_added_deleted_and_binary_files() {
    for patch in [
        "diff --git a/new b/new\nnew file mode 100644\n--- /dev/null\n+++ b/new\n@@ -0,0 +1 @@\n+added\n",
        "diff --git a/old b/old\ndeleted file mode 100644\n--- a/old\n+++ /dev/null\n@@ -1 +0,0 @@\n-deleted\n",
        "diff --git a/pic b/pic\nBinary files a/pic and b/pic differ\n",
    ] {
        let files = DiffFile::parse(patch).expect("parse one-sided or binary diff");
        assert!(requires_unified_view(&files[0]), "{patch:?}");
    }
}

#[test]
fn requires_unified_view_for_unchanged_and_conflicted_source() {
    let unchanged = DiffFile::unchanged("main.rs", "shared\n");
    let conflicted = DiffFile::parse_conflicts(
        "main.rs",
        "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> branch\n",
    )
    .expect("parse unresolved conflict");
    assert!(requires_unified_view(&unchanged));
    assert!(requires_unified_view(&conflicted));
}

#[test]
fn does_not_rule_out_split_view_for_two_sided_text_changes() {
    for patch in [
        "diff --git a/file b/file\n--- a/file\n+++ b/file\n@@ -1 +1 @@\n-old\n+new\n",
        "diff --git a/from b/to\nsimilarity index 50%\nrename from from\nrename to to\n--- a/from\n+++ b/to\n@@ -1 +1 @@\n-old\n+new\n",
        "diff --git a/from b/to\nsimilarity index 50%\ncopy from from\ncopy to to\n--- a/from\n+++ b/to\n@@ -1 +1 @@\n-old\n+new\n",
    ] {
        let files = DiffFile::parse(patch).expect("parse two-sided textual diff");
        assert!(!requires_unified_view(&files[0]), "{patch:?}");
    }
}
