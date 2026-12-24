use std::fs;
use std::path::Path;

use git2::Delta;

use crate::repository::worktree::tests::{BRANCH, Fixture};
use crate::repository::{BranchKind, ChangeGroup, FileChange, LineStats, RepositoryError};

#[test]
fn snapshot_preserves_the_branch_name_and_empty_state_before_the_first_commit() {
    Fixture::with(|fixture| {
        let snapshot = fixture.snapshot();
        assert_eq!(snapshot.root(), fixture.root());
        assert!(matches!(snapshot.branch(), BranchKind::Named(name) if name == BRANCH));
        assert!(!snapshot.has_commit());
        assert!(snapshot.changes().is_empty());
    });
}

#[test]
fn staged_addition_on_an_unborn_branch_has_an_applicable_diff() {
    Fixture::with(|fixture| {
        fixture.write("new.txt", b"first\nsecond\n");
        fixture.stage("new.txt");
        let change = fixture.change("new.txt", ChangeGroup::Staged);
        assert_eq!(change.status(), Delta::Added);
        assert_eq!(change.stats(), LineStats::new(2, 0));
        let diff = fixture.worktree().change_diff_bundle(&change).expect("diff against empty tree");
        assert_eq!(diff.files().len(), 1);
        assert!(diff.operation_patch().contains("--- /dev/null\n+++ b/new.txt\n"));
        assert!(diff.operation_patch().contains("+first\n+second\n"));
    });
}

#[test]
fn snapshot_displays_the_short_oid_for_a_detached_head() {
    Fixture::with(|fixture| {
        let id = fixture.commit("empty root");
        fixture.repository().set_head_detached(id).expect("detach fixture HEAD");
        let snapshot = fixture.snapshot();
        assert!(snapshot.has_commit());
        assert!(
            matches!(snapshot.branch(), BranchKind::DetachedAt(short) if short == &id.to_string()[..7])
        );
        assert!(snapshot.changes().is_empty());
    });
}

#[test]
fn snapshot_separates_index_and_worktree_edits_and_sorts_each_group() {
    Fixture::with(|fixture| {
        fixture.write("z.txt", b"baseline\n");
        fixture.write("remove.txt", b"obsolete\n");
        fixture.stage("z.txt");
        fixture.stage("remove.txt");
        fixture.commit("base");

        fixture.write("z.txt", b"indexed\nextra\n");
        fixture.stage("z.txt");
        fixture.write("a.txt", b"new staged file\n");
        fixture.stage("a.txt");
        fixture.write("z.txt", b"worktree\n");
        fixture.write("nested/untracked.txt", b"one\ntwo\nthree\n");
        fixture.write("nested/ignored.tmp", b"not a change\n");
        fs::write(fixture.repository().path().join("info/exclude"), b"*.tmp\n")
            .expect("exclude fixture temporaries");
        fs::remove_file(fixture.root().join("remove.txt")).expect("remove a tracked file");

        let snapshot = fixture.snapshot();
        let changes: Vec<_> = snapshot
            .changes()
            .iter()
            .map(|change| (change.group(), change.path(), change.status(), change.stats()))
            .collect();
        assert_eq!(
            changes,
            [
                (ChangeGroup::Staged, Path::new("a.txt"), Delta::Added, LineStats::new(1, 0)),
                (ChangeGroup::Staged, Path::new("z.txt"), Delta::Modified, LineStats::new(2, 1)),
                (
                    ChangeGroup::Unstaged,
                    Path::new("nested/untracked.txt"),
                    Delta::Untracked,
                    LineStats::new(3, 0)
                ),
                (
                    ChangeGroup::Unstaged,
                    Path::new("remove.txt"),
                    Delta::Deleted,
                    LineStats::new(0, 1)
                ),
                (ChangeGroup::Unstaged, Path::new("z.txt"), Delta::Modified, LineStats::new(1, 2)),
            ]
        );
        assert!(!snapshot.changes()[1].is_discardable(), "cannot discard a staged edit");
        assert!(!snapshot.changes()[2].is_discardable(), "cannot discard an untracked file");
        assert!(snapshot.changes()[3].is_discardable(), "can restore a tracked deletion");
    });
}

#[test]
fn staged_rename_keeps_the_previous_path_and_has_no_line_edits() {
    Fixture::with(|fixture| {
        fixture.write("old.txt", b"same contents\n");
        fixture.stage("old.txt");
        fixture.commit("base");
        fs::rename(fixture.root().join("old.txt"), fixture.root().join("new.txt"))
            .expect("rename fixture file");
        fixture.remove_from_index("old.txt");
        fixture.stage("new.txt");

        let snapshot = fixture.snapshot();
        let [change] = snapshot.changes() else { panic!("expected one rename: {snapshot:?}") };
        assert_eq!(change.path(), Path::new("new.txt"));
        assert_eq!(change.previous_path(), Some(Path::new("old.txt")));
        assert_eq!(change.status(), Delta::Renamed);
        assert_eq!(change.group(), ChangeGroup::Staged);
        assert_eq!(change.stats(), LineStats::default());
        let diff = fixture.worktree().change_diff_bundle(change).expect("diff rename");
        assert!(diff.operation_patch().contains("rename from old.txt\nrename to new.txt\n"));
    });
}

#[test]
fn conflict_appears_once_and_is_ineligible_for_actions_or_two_way_diff() {
    Fixture::with(|fixture| {
        fixture.write("conflicted.txt", b"base\n");
        fixture.stage("conflicted.txt");
        fixture.commit("base");
        fixture.set_conflict("conflicted.txt");
        fixture.write("conflicted.txt", b"<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\n");

        let snapshot = fixture.snapshot();
        let [change] = snapshot.changes() else { panic!("expected one conflict: {snapshot:?}") };
        assert_eq!(change.status(), Delta::Conflicted);
        assert_eq!(change.group(), ChangeGroup::Unstaged);
        assert!(!change.is_includable());
        assert!(!change.is_discardable());
        assert!(
            matches!(fixture.worktree().change_diff_bundle(change), Err(RepositoryError::Conflict(path)) if path == fixture.root().join("conflicted.txt"))
        );
    });
}

#[test]
fn bundle_has_full_display_context_but_only_nearby_operation_context() {
    Fixture::with(|fixture| {
        let baseline: String = (0..20).map(|number| format!("context {number:02}\n")).collect();
        fixture.write("file.txt", baseline.as_bytes());
        fixture.stage("file.txt");
        fixture.commit("base");
        let current = baseline.replace("context 10", "changed line 10");
        fixture.write("file.txt", current.as_bytes());
        let change = fixture.change("file.txt", ChangeGroup::Unstaged);
        let worktree = fixture.worktree();
        let bundle = worktree.change_diff_bundle(&change).expect("diff fixture file");
        assert_eq!(bundle.files().len(), 1);
        for patch in [bundle.operation_patch(), bundle.display_patch()] {
            assert!(patch.contains("-context 10\n+changed line 10\n"), "{patch}");
        }
        assert!(bundle.display_patch().contains(" context 00\n"));
        assert!(bundle.display_patch().contains(" context 19\n"));
        assert!(!bundle.operation_patch().contains(" context 00\n"));
        assert!(!bundle.operation_patch().contains(" context 19\n"));
    });
}

#[test]
fn worktree_fingerprint_is_repeatable_but_changes_with_the_selected_diff() {
    Fixture::with(|fixture| {
        let baseline: String = (0..20).map(|number| format!("context {number:02}\n")).collect();
        fixture.write("file.txt", baseline.as_bytes());
        fixture.stage("file.txt");
        fixture.commit("base");
        let index = baseline.replace("context 10", "indexed 10");
        fixture.write("file.txt", index.as_bytes());
        fixture.stage("file.txt");
        let change = fixture.change("file.txt", ChangeGroup::Staged);
        let read = |file: &FileChange| {
            fixture.worktree().change_diff_bundle(file).expect("read staged diff")
        };
        let first = read(&change);
        assert!(first.fingerprint().is_some());
        assert_eq!(first.fingerprint(), read(&change).fingerprint());

        let baseline = baseline.replace("context 00", "different far away context");
        fixture.write("file.txt", baseline.as_bytes());
        fixture.stage("file.txt");
        fixture.commit("new baseline");
        let index = baseline.replace("context 10", "indexed 10");
        fixture.write("file.txt", index.as_bytes());
        fixture.stage("file.txt");
        let second = read(&change);
        let hunk = |patch: &str| patch[patch.find("@@").expect("find operation hunk")..].to_owned();
        assert_eq!(hunk(first.operation_patch()), hunk(second.operation_patch()));
        assert_ne!(first.display_patch(), second.display_patch());
        assert_ne!(first.fingerprint(), second.fingerprint());
    });
}

#[test]
fn staged_and_unstaged_bundles_compare_against_the_correct_baseline() {
    Fixture::with(|fixture| {
        fixture.write("file.txt", b"commit\n");
        fixture.stage("file.txt");
        fixture.commit("base");
        fixture.write("file.txt", b"staged contents\n");
        fixture.stage("file.txt");
        fixture.write("file.txt", b"worktree contents\n");
        let worktree = fixture.worktree();
        for (group, expected, excluded) in [
            (ChangeGroup::Staged, "-commit\n+staged contents\n", "+worktree contents"),
            (ChangeGroup::Unstaged, "-staged contents\n+worktree contents\n", "-commit\n"),
        ] {
            let change = fixture.change("file.txt", group);
            let diff = worktree.change_diff_bundle(&change).expect("diff selected group");
            assert_eq!(diff.files().len(), 1);
            assert!(
                diff.operation_patch().contains(expected),
                "{group:?}: {}",
                diff.operation_patch()
            );
            assert!(
                !diff.operation_patch().contains(excluded),
                "{group:?}: {}",
                diff.operation_patch()
            );
        }
    });
}
