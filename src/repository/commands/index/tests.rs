use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use git2::Delta;

use crate::repository::worktree::tests::Fixture;
use crate::repository::{ChangeGroup, CommandError, GitWorktree};

#[test]
fn stage_and_unstage_only_the_literal_paths_selected_on_an_unborn_branch() {
    Fixture::with(|fixture| {
        let selected = "file[1].txt";
        let other = "file1.txt";
        fixture.write(selected, b"stage this literal file\n");
        fixture.write(other, b"do not stage this matched filename\n");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let change = fixture.change(selected, ChangeGroup::Unstaged);
        git.set_included([&change, &change], ChangeGroup::Staged)
            .expect("stage a literal path once");
        let index = fixture.index();
        let entry = index.get_path(Path::new(selected), 0).expect("find selected file in index");
        assert_eq!(
            fixture.repository().find_blob(entry.id).expect("read staged file").content(),
            b"stage this literal file\n"
        );
        assert!(index.get_path(Path::new(other), 0).is_none());
        let staged = fixture.change(selected, ChangeGroup::Staged);
        git.set_included([&staged], ChangeGroup::Unstaged).expect("unstage the same literal path");
        assert!(fixture.index().is_empty());
        assert_eq!(
            fs::read(fixture.root().join(selected)).expect("read unchanged worktree file"),
            b"stage this literal file\n"
        );
    });
}

#[test]
fn unstage_a_rename_restores_both_index_paths_without_reverting_the_worktree() {
    Fixture::with(|fixture| {
        fixture.write("old.txt", b"renamed contents\n");
        fixture.stage("old.txt");
        fixture.commit("Base");
        fs::rename(fixture.root().join("old.txt"), fixture.root().join("new.txt"))
            .expect("rename fixture file");
        fixture.remove_from_index("old.txt");
        fixture.stage("new.txt");
        fixture.write("other.txt", b"unrelated staged contents\n");
        fixture.stage("other.txt");
        let rename = fixture.change("new.txt", ChangeGroup::Staged);
        assert_eq!(rename.previous_path(), Some(Path::new("old.txt")));
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        git.set_included([&rename], ChangeGroup::Unstaged).expect("unstage both sides of rename");
        let index = fixture.index();
        assert!(index.get_path(Path::new("old.txt"), 0).is_some());
        assert!(index.get_path(Path::new("new.txt"), 0).is_none());
        assert!(index.get_path(Path::new("other.txt"), 0).is_some());
        assert!(!fixture.root().join("old.txt").exists());
        assert_eq!(
            fs::read(fixture.root().join("new.txt")).expect("read renamed file"),
            b"renamed contents\n"
        );
    });
}

#[test]
fn stage_and_unstage_a_deletion_leave_the_worktree_file_missing() {
    Fixture::with(|fixture| {
        fixture.write("removed.txt", b"tracked contents\n");
        fixture.stage("removed.txt");
        fixture.commit("Base");
        fs::remove_file(fixture.root().join("removed.txt")).expect("remove tracked file");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let removed = fixture.change("removed.txt", ChangeGroup::Unstaged);
        assert_eq!(removed.status(), Delta::Deleted);
        git.set_included([&removed], ChangeGroup::Staged).expect("stage deletion");
        assert!(fixture.index().get_path(Path::new("removed.txt"), 0).is_none());
        let staged = fixture.change("removed.txt", ChangeGroup::Staged);
        git.set_included([&staged], ChangeGroup::Unstaged).expect("unstage deletion");
        assert!(fixture.index().get_path(Path::new("removed.txt"), 0).is_some());
        assert!(!fixture.root().join("removed.txt").exists());
    });
}

#[test]
fn mixed_selection_with_a_file_already_in_the_target_group_is_rejected_atomically() {
    Fixture::with(|fixture| {
        fixture.write("staged.txt", b"already staged\n");
        fixture.stage("staged.txt");
        fixture.write("pending.txt", b"not yet staged\n");
        let staged = fixture.change("staged.txt", ChangeGroup::Staged);
        let pending = fixture.change("pending.txt", ChangeGroup::Unstaged);
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let result = git.set_included([&pending, &staged], ChangeGroup::Staged);
        assert!(
            matches!(result, Err(CommandError::Invalid(detail)) if detail.contains("staged.txt"))
        );
        assert!(fixture.index().get_path(Path::new("pending.txt"), 0).is_none());
        assert!(fixture.index().get_path(Path::new("staged.txt"), 0).is_some());
    });
}

#[test]
fn staging_refuses_a_file_that_has_become_a_directory() {
    Fixture::with(|fixture| {
        fixture.write("selected", b"regular file\n");
        let selected = fixture.change("selected", ChangeGroup::Unstaged);
        fs::remove_file(fixture.root().join("selected")).expect("remove former file");
        fixture.write("selected/child", b"must not stage a directory recursively\n");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let result = git.set_included([&selected], ChangeGroup::Staged);
        assert!(
            matches!(result, Err(CommandError::Invalid(detail)) if detail.contains("is a directory"))
        );
        assert!(fixture.index().is_empty());
    });
}

#[test]
fn staging_refuses_a_selection_that_would_replace_an_indexed_ancestor() {
    Fixture::with(|fixture| {
        fixture.write("folder", b"tracked as a file\n");
        fixture.stage("folder");
        fixture.commit("Base");
        fs::remove_file(fixture.root().join("folder")).expect("remove fixture file");
        fixture.write("folder/selected", b"do not stage over tracked ancestor\n");
        let selected = fixture.change("folder/selected", ChangeGroup::Unstaged);
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let result = git.set_included([&selected], ChangeGroup::Staged);
        assert!(
            matches!(result, Err(CommandError::Invalid(detail)) if detail.contains("overlaps indexed path 'folder'"))
        );
        assert!(fixture.index().get_path(Path::new("folder"), 0).is_some());
        assert!(fixture.index().get_path(Path::new("folder/selected"), 0).is_none());
    });
}

#[test]
fn index_check_rejects_conflict_stages_even_for_a_stale_preconflict_selection() {
    Fixture::with(|fixture| {
        fixture.write("file.txt", b"baseline\n");
        fixture.stage("file.txt");
        fixture.commit("Base");
        fixture.write("file.txt", b"working contents\n");
        let change = fixture.change("file.txt", ChangeGroup::Unstaged);
        fixture.set_conflict("file.txt");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let result = git.set_included([&change], ChangeGroup::Staged);
        assert!(
            matches!(result, Err(CommandError::Invalid(detail)) if detail.contains("unresolved conflicts"))
        );
        let index = fixture.index();
        assert!(index.get_path(Path::new("file.txt"), 0).is_none());
        for stage in 1..=3 {
            assert!(
                index.get_path(Path::new("file.txt"), stage).is_some(),
                "missing index stage {stage}"
            );
        }
    });
}

#[test]
fn index_check_recognizes_gitlinks_and_does_not_treat_prefix_siblings_as_overlaps() {
    Fixture::with(|fixture| {
        let id = fixture.commit("Commit for gitlink target");
        fixture.write("link-other", b"prefix sibling\n");
        fixture.stage("link-other");
        let mut index = fixture.index();
        let mut entry =
            index.get_path(Path::new("link-other"), 0).expect("read template index entry");
        entry.path = b"link".to_vec();
        entry.id = id;
        entry.mode = 0o160000;
        index.add(&entry).expect("add fixture gitlink");
        index.write().expect("write fixture index");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let gitlinks = git
            .check_index_paths([Path::new("link")], &BTreeSet::from([b"link".as_slice()]))
            .expect("check selected gitlink");
        assert_eq!(gitlinks, BTreeSet::from([b"link".as_slice()]));
    });
}
