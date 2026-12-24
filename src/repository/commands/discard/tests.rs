use std::fs;
use std::path::Path;

use git2::{Delta, IndexEntryExtendedFlag};

use crate::repository::commands::discard::{
    paths_overlap, validate_discard_index, validate_discard_path,
};
use crate::repository::worktree::tests::Fixture;
use crate::repository::{ChangeGroup, CommandError, GitWorktree};

#[test]
fn discard_restores_the_index_version_and_leaves_other_worktree_edits_alone() {
    Fixture::with(|fixture| {
        fixture.write("file.txt", b"baseline\n");
        fixture.write("other.txt", b"other baseline\n");
        fixture.stage("file.txt");
        fixture.stage("other.txt");
        fixture.commit("Base");
        fixture.write("file.txt", b"staged version\n");
        fixture.stage("file.txt");
        let before =
            fixture.index().get_path(Path::new("file.txt"), 0).expect("read staged version").id;
        fixture.write("file.txt", b"unstaged version\n");
        fixture.write("other.txt", b"other unstaged edit\n");
        let change = fixture.change("file.txt", ChangeGroup::Unstaged);
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        git.discard_unstaged(&change).expect("restore selected file from index");
        assert_eq!(
            fs::read(fixture.root().join("file.txt")).expect("read restored file"),
            b"staged version\n"
        );
        assert_eq!(
            fs::read(fixture.root().join("other.txt")).expect("read unrelated edit"),
            b"other unstaged edit\n"
        );
        assert_eq!(
            fixture
                .index()
                .get_path(Path::new("file.txt"), 0)
                .expect("read unchanged index entry")
                .id,
            before
        );
        assert_eq!(fixture.change("file.txt", ChangeGroup::Staged).status(), Delta::Modified);
    });
}

#[test]
fn discard_recovers_a_deleted_nested_file_and_creates_its_missing_parent() {
    Fixture::with(|fixture| {
        fixture.write("folder/file.txt", b"indexed contents\n");
        fixture.stage("folder/file.txt");
        fixture.commit("Base");
        fs::remove_dir_all(fixture.root().join("folder")).expect("remove tracked file and parent");
        let change = fixture.change("folder/file.txt", ChangeGroup::Unstaged);
        assert_eq!(change.status(), Delta::Deleted);
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        git.discard_unstaged(&change).expect("recover tracked deletion");
        assert_eq!(
            fs::read(fixture.root().join("folder/file.txt")).expect("read restored nested file"),
            b"indexed contents\n"
        );
        assert!(fixture.snapshot().changes().is_empty());
    });
}

#[test]
fn discard_rejects_untracked_and_staged_files_without_touching_them() {
    Fixture::with(|fixture| {
        fixture.write("staged.txt", b"staged contents\n");
        fixture.stage("staged.txt");
        fixture.write("untracked.txt", b"untracked contents\n");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        for (path, group, expected) in [
            ("staged.txt", ChangeGroup::Staged, b"staged contents\n".as_slice()),
            ("untracked.txt", ChangeGroup::Unstaged, b"untracked contents\n"),
        ] {
            let change = fixture.change(path, group);
            let result = git.discard_unstaged(&change);
            assert!(
                matches!(result, Err(CommandError::Invalid(detail)) if detail.contains("cannot discard") && detail.contains(path))
            );
            assert_eq!(fs::read(fixture.root().join(path)).expect("read preserved file"), expected);
        }
        assert_eq!(fixture.index().len(), 1);
    });
}

#[test]
fn discard_rejects_a_deletion_snapshot_after_the_file_reappears_with_edits() {
    Fixture::with(|fixture| {
        fixture.write("file.txt", b"baseline\n");
        fixture.stage("file.txt");
        fixture.commit("Base");
        fs::remove_file(fixture.root().join("file.txt")).expect("remove tracked file");
        let deleted = fixture.change("file.txt", ChangeGroup::Unstaged);
        assert_eq!(deleted.status(), Delta::Deleted);
        fixture.write("file.txt", b"new worktree contents\n");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let result = git.discard_unstaged(&deleted);
        assert!(
            matches!(result, Err(CommandError::Invalid(detail)) if detail.contains("is stale"))
        );
        assert_eq!(
            fs::read(fixture.root().join("file.txt")).expect("read unsuspected new edits"),
            b"new worktree contents\n"
        );
    });
}

#[test]
fn discard_rejects_a_directory_that_has_replaced_the_selected_file() {
    Fixture::with(|fixture| {
        fixture.write("file", b"baseline\n");
        fixture.stage("file");
        fixture.commit("Base");
        fixture.write("file", b"modified contents\n");
        let change = fixture.change("file", ChangeGroup::Unstaged);
        fs::remove_file(fixture.root().join("file")).expect("remove selected file");
        fixture.write("file/child", b"keep this child\n");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let result = git.discard_unstaged(&change);
        assert!(
            matches!(result, Err(CommandError::Invalid(detail)) if detail.contains("not a safe worktree path"))
        );
        assert_eq!(
            fs::read(fixture.root().join("file/child")).expect("read preserved child"),
            b"keep this child\n"
        );
    });
}

#[cfg(unix)]
#[test]
fn discard_rejects_a_symlink_parent_without_touching_its_target() {
    use std::os::unix::fs::symlink;

    Fixture::with(|fixture| {
        fixture.write("folder/file", b"baseline\n");
        fixture.stage("folder/file");
        fixture.commit("Base");
        fixture.write("folder/file", b"worktree edit\n");
        let change = fixture.change("folder/file", ChangeGroup::Unstaged);
        fs::remove_dir_all(fixture.root().join("folder")).expect("remove selected parent");
        let outside = fixture.sibling("outside");
        fs::create_dir(&outside).expect("create symlink target outside the fixture worktree");
        fs::write(outside.join("file"), b"outside file\n").expect("write outside file");
        symlink(&outside, fixture.root().join("folder")).expect("replace parent with symlink");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let result = git.discard_unstaged(&change);
        assert!(
            matches!(result, Err(CommandError::Invalid(detail)) if detail.contains("not a safe worktree path"))
        );
        assert_eq!(
            fs::read(outside.join("file")).expect("read preserved symlink target"),
            b"outside file\n"
        );
    });
}

#[test]
fn rename_restore_recovers_the_old_path_and_removes_the_rename_backup() {
    Fixture::with(|fixture| {
        fixture.write("old.txt", b"indexed contents\n");
        fixture.stage("old.txt");
        fixture.commit("Base");
        fs::rename(fixture.root().join("old.txt"), fixture.root().join("new.txt"))
            .expect("rename fixture file");
        let renamed = fixture.change("new.txt", ChangeGroup::Unstaged);
        assert_eq!(renamed.status(), Delta::Renamed);
        assert_eq!(renamed.previous_path(), Some(Path::new("old.txt")));
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        git.discard_unstaged(&renamed).expect("restore rename from index");
        assert_eq!(
            fs::read(fixture.root().join("old.txt")).expect("read restored original"),
            b"indexed contents\n"
        );
        assert!(!fixture.root().join("new.txt").exists());
        assert!(fixture.snapshot().changes().is_empty(), "no rename backup in worktree");
    });
}

#[test]
fn rename_restore_rolls_back_when_the_old_name_is_occupied() {
    Fixture::with(|fixture| {
        fixture.write("old.txt", b"indexed contents\n");
        fixture.stage("old.txt");
        fixture.commit("Base");
        fs::rename(fixture.root().join("old.txt"), fixture.root().join("new.txt"))
            .expect("rename fixture file");
        fixture.write("old.txt", b"new occupant\n");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let result = git.discard_worktree_rename("old.txt", "new.txt");
        assert!(
            matches!(result, Err(CommandError::Invalid(detail)) if detail.contains("is occupied"))
        );
        assert_eq!(
            fs::read(fixture.root().join("old.txt")).expect("read old path occupant"),
            b"new occupant\n"
        );
        assert_eq!(
            fs::read(fixture.root().join("new.txt"))
                .expect("read rename destination after rollback"),
            b"indexed contents\n"
        );
        assert_eq!(fixture.snapshot().changes().len(), 2, "no rename backup in worktree");
    });
}

#[test]
fn discard_path_validation_rejects_non_normal_and_metadata_components() {
    for unsafe_path in [
        "",
        "/absolute",
        "./file",
        "a/./file",
        "../file",
        "a/../file",
        "a//file",
        "a/",
        ".git",
        "nested/.GiT/file",
        "file\0suffix",
    ] {
        assert!(
            matches!(validate_discard_path(unsafe_path), Err(CommandError::Invalid(_))),
            "accepted {unsafe_path:?}"
        );
    }
    for safe_path in ["-leading-dash", "nested/file[1].txt", "dir.git/file"] {
        validate_discard_path(safe_path).expect("accept normal literal relative path");
    }
}

#[test]
fn discard_index_validation_checks_overlap_and_requires_a_restorable_entry() {
    Fixture::with(|fixture| {
        fixture.write("restore.txt", b"restorable\n");
        fixture.stage("restore.txt");
        fixture.write("occupied/child", b"indexed descendant\n");
        fixture.stage("occupied/child");
        let mut index = fixture.index();
        let path = Path::new("restore.txt");
        validate_discard_index(&index, path, Some(Path::new("occupied-other")))
            .expect("component prefix is not an overlap");
        assert!(
            matches!(validate_discard_index(&index, path, Some(Path::new("occupied"))), Err(CommandError::Invalid(detail)) if detail.contains("overlaps indexed path 'occupied/child'"))
        );
        assert!(
            matches!(validate_discard_index(&index, "missing", None), Err(CommandError::Invalid(detail)) if detail.contains("no longer present"))
        );
        for flag in [IndexEntryExtendedFlag::INTENT_TO_ADD, IndexEntryExtendedFlag::SKIP_WORKTREE] {
            let mut entry = index.get_path(path, 0).expect("read restorable index entry");
            entry.flags_extended = flag.bits();
            index.add(&entry).expect("set special index entry flags");
            assert!(
                matches!(validate_discard_index(&index, path, None), Err(CommandError::Invalid(detail)) if detail.contains("not a restorable staged file")),
                "flag: {flag:?}"
            );
        }
    });
}

#[test]
fn index_overlap_respects_path_component_boundaries_in_both_directions() {
    assert!(paths_overlap(b"dir", b"dir"));
    assert!(paths_overlap(b"dir", b"dir/file"));
    assert!(paths_overlap(b"dir/file", b"dir"));
    assert!(!paths_overlap(b"dir", b"directory/file"));
    assert!(!paths_overlap(b"dir/file", b"dir/other"));
}
