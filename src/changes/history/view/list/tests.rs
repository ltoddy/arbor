use std::path::{Path, PathBuf};

use gpui_kit::component::IndexPath;

use crate::changes::history::view::list::{DockList, RefKey, Row};
use crate::changes::tests::TestWorktree;
use crate::repository::{History, RefEntry};

#[test]
fn filtering_keeps_source_order_and_reindexes_visible_rows() {
    let mut list = DockList::new(
        [
            Row::new("other", 1, "Unrelated"),
            Row::new("z", 2, "Fix Z"),
            Row::new("excluded", 3, "Feature"),
            Row::new("a", 4, "Fix A"),
        ],
        "No history",
    );
    list.filter(|row| row.matches_query("fix"), "No matching commits");

    assert_eq!(list.index_of(&2), Some(IndexPath::new(0)));
    assert_eq!(list.index_of(&4), Some(IndexPath::new(1)));
    assert_eq!(list.row(IndexPath::new(0)).map(Row::value), Some(&2));
    assert_eq!(list.row(IndexPath::new(1)).map(Row::value), Some(&4));
    assert_eq!(list.index_of(&3), None, "filtered rows cannot be selected");
    assert!(list.row(IndexPath::new(2)).is_none(), "the visible list ends after two matches");
}

#[test]
fn replacing_a_filter_can_restore_hidden_rows_after_an_empty_result() {
    let mut list =
        DockList::new([Row::new("one", "one", "One"), Row::new("two", "two", "Two")], "No rows");
    list.filter(|row| row.matches_query("not found"), "No matches");
    assert!(list.row(IndexPath::new(0)).is_none(), "no match should leave no visible row");
    assert_eq!(list.empty, "No matches");

    list.filter(|row| row.matches_query("two"), "No matching rows");
    assert_eq!(list.index_of(&"two"), Some(IndexPath::new(0)));
    assert_eq!(list.index_of(&"one"), None);

    list.filter(|row| row.matches_query(""), "No rows");
    assert_eq!(list.index_of(&"one"), Some(IndexPath::new(0)));
    assert_eq!(list.index_of(&"two"), Some(IndexPath::new(1)));
}

#[test]
fn lookup_uses_the_first_visible_duplicate_and_accepts_a_borrowed_path() {
    let path = Path::new("workspace/topic");
    let mut list = DockList::new(
        [
            Row::new("other", PathBuf::from("workspace/other"), "Other"),
            Row::new("old", path.to_owned(), "Old checkout"),
            Row::new("current", path.to_owned(), "Current checkout"),
        ],
        "No worktrees",
    );
    assert_eq!(list.index_of(path), Some(IndexPath::new(1)));

    list.filter(|row| row.matches_query("current"), "No matching worktrees");
    assert_eq!(list.index_of(path), Some(IndexPath::new(0)));
    assert_eq!(
        list.row(IndexPath::new(0)).expect("show the current checkout").title.as_str(),
        "Current checkout"
    );
}

#[test]
fn row_search_uses_lowercase_display_text_but_not_the_internal_key() {
    let row = Row::new("internal-id", (), "ÉTAT").subtitle("DOCS/用户").trailing("RENAMED");

    for query in ["état", "docs/用户", "renamed", "état docs", "用户 renamed"] {
        assert!(row.matches_query(query), "expected to match {query:?}");
    }
    assert!(!row.matches_query("internal-id"), "the synthetic row key is not display text");
}

#[test]
fn accessibility_label_adds_only_the_secondary_parts_that_exist() {
    let row = || Row::new("key", (), "Title");
    for (row, expected) in [
        (row(), "Title"),
        (row().subtitle("Branch"), "Title, Branch"),
        (row().trailing("Status"), "Title, Status"),
        (row().subtitle("Branch").trailing("Status"), "Title, Branch, Status"),
    ] {
        assert_eq!(row.accessibility_label().as_str(), expected);
    }
}

fn reference(history: &History, kind: impl AsRef<str>, name: impl AsRef<str>) -> &RefEntry {
    let kind = kind.as_ref();
    let name = name.as_ref();
    history
        .refs()
        .iter()
        .find(|entry| entry.kind() == kind && entry.name() == name)
        .unwrap_or_else(|| panic!("missing reference {kind}:{name}"))
}

#[test]
fn ref_identity_survives_a_tip_change_but_distinguishes_names_and_kinds() {
    let fixture = TestWorktree::new("topic");
    let root = fixture.commit(Some("HEAD"), "Initial commit", &[]);
    let worktree = fixture.worktree();
    let before = worktree.history().expect("read the original ref list");
    let original = reference(&before, "Local", "topic");
    let original_key = RefKey::new(original);

    let tip = fixture.commit(Some("HEAD"), "Updated topic", &[root]);
    for name in ["refs/heads/other", "refs/tags/topic"] {
        fixture.repository().reference(name, tip, false, "create test ref").expect("write ref");
    }
    let after = worktree.history().expect("read the updated ref list");
    let updated = reference(&after, "Local", "topic");
    assert_ne!(original.id(), updated.id(), "fixture needs a changed tip");
    assert!(original_key.matches(updated), "moving the tip does not change ref identity");
    assert!(!original_key.matches(reference(&after, "Local", "other")));
    let tag = reference(&after, "Tags", "topic");
    assert!(!original_key.matches(tag), "same-name branch and tag have different identities");
    assert_ne!(Row::reference(updated).key, Row::reference(tag).key);
}

#[test]
fn commit_rows_find_subject_author_and_full_hash_without_indexing_the_message_body() {
    let fixture = TestWorktree::new("main");
    let id = fixture.commit(Some("HEAD"), "Publish Release\n\nHidden message body", &[]);
    let history = fixture.worktree().history().expect("read commit metadata");
    let [entry] = history.commits() else { panic!("expected a single fixture commit") };
    let row = Row::commit(entry);
    let hash = id.to_string();

    for query in ["publish release", "zoë tester", hash.as_str()] {
        assert!(row.matches_query(query), "expected commit search to find {query:?}");
    }
    assert!(!row.matches_query("hidden message body"), "commit search uses the subject only");
    assert!(row.accessibility_label().starts_with("Publish Release, Zoë Tester, "));
}

#[test]
fn a_commit_without_a_subject_has_a_localized_title_and_is_still_searchable_by_hash() {
    let fixture = TestWorktree::new("main");
    let id = fixture.commit(Some("HEAD"), "", &[]);
    let history = fixture.worktree().history().expect("read a commit with an empty subject");
    let [entry] = history.commits() else { panic!("expected a single fixture commit") };
    let row = Row::commit(entry);

    assert!(["（无提交说明）", "(No subject)"].contains(&row.title.as_str()));
    assert!(row.matches_query(id.to_string()), "an empty subject must not hide the hash");
}

#[test]
fn only_merge_tooltips_include_the_merge_marker() {
    let fixture = TestWorktree::new("main");
    let first = fixture.commit(Some("HEAD"), "First", &[]);
    let second = fixture.commit(None, "Second", &[]);
    let merge = fixture.commit(Some("HEAD"), "Join branches", &[first, second]);
    let history = fixture.worktree().history().expect("read the merge fixture");

    for (id, subject, is_merge) in [(first, "First", false), (merge, "Join branches", true)] {
        let entry =
            history.commits().iter().find(|entry| entry.id() == id).expect("find fixture commit");
        let row = Row::commit(entry);
        let metadata = row.commit.as_ref().expect("commit row has tooltip metadata");
        let tooltip = metadata.tooltip(row.title.as_str(), row.key.as_str());
        let lines: Vec<_> = tooltip.lines().collect();
        assert_eq!(lines.len(), 3, "tooltip for {id}: {tooltip:?}");
        assert_eq!(lines[0], subject);
        assert_eq!(lines[2], id.to_string());
        let stamp = format!("Zoë Tester · {} ({})", metadata.date, metadata.relative);
        if is_merge {
            let marker = lines[1].strip_prefix(&stamp).expect("keep the author and dates");
            assert!([" · 合并", " · Merge"].contains(&marker), "merge tooltip: {tooltip:?}");
        } else {
            assert_eq!(lines[1], stamp);
        }
    }
}

#[test]
fn worktree_rows_find_the_branch_without_losing_the_path_used_for_selection() {
    let fixture = TestWorktree::new("Feature/Topic");
    let history = fixture.worktree().history().expect("read fixture worktrees");
    let [entry] = history.worktrees() else { panic!("expected the primary worktree only") };
    let row = Row::worktree(entry);
    assert!(row.matches_query("feature/topic"), "worktree search includes its branch");
    assert!(row.accessibility_label().ends_with(", Feature/Topic"));

    let list = DockList::new([row], "No worktrees");
    assert_eq!(list.index_of(entry.path()), Some(IndexPath::new(0)));
}
