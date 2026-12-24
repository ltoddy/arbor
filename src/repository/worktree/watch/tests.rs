use std::fs;
use std::path::Path;

use notify::event::{
    AccessKind, CreateKind, Flag, MetadataKind, ModifyKind, RemoveKind, RenameMode,
};
use notify::{Event, EventKind};

use crate::repository::ChangeGroup;
use crate::repository::worktree::tests::Fixture;
use crate::repository::worktree::watch::{WatchChanges, WatchPaths, WorkdirFilter};

#[test]
fn ordinary_metadata_is_already_covered_by_recursive_worktree_watch() {
    Fixture::with(|fixture| {
        let paths = WatchPaths::new(&fixture.worktree()).expect("resolve worktree watch paths");
        assert_eq!(paths.roots().collect::<Vec<_>>(), [fixture.root()]);
    });
}

#[test]
fn linked_watch_adds_the_common_directory_but_not_its_nested_admin_directory() {
    Fixture::with(|fixture| {
        fixture.commit("Root");
        let linked_path = fixture.sibling("linked");
        fixture
            .repository()
            .worktree("linked", &linked_path, None)
            .expect("create linked worktree");
        let linked = crate::repository::Worktree::open(&linked_path).expect("open linked worktree");
        let paths = WatchPaths::new(&linked).expect("resolve linked watch paths");
        assert_eq!(
            paths.roots().collect::<Vec<_>>(),
            [linked_path.as_path(), paths.common_dir.as_path()]
        );
        assert!(paths.git_dir.starts_with(paths.common_dir.join("worktrees")));
    });
}

#[test]
fn metadata_events_invalidate_only_the_relevant_views() {
    Fixture::with(|fixture| {
        let paths = WatchPaths::new(&fixture.worktree()).expect("resolve watch paths");
        for (relative, diff, history) in [
            ("HEAD", true, true),
            ("packed-refs", true, true),
            ("refs/heads/topic", true, true),
            ("index", true, false),
            ("config.worktree", true, false),
            ("config", true, false),
            ("info/attributes", true, false),
            ("info/exclude", true, false),
            ("worktrees/other/HEAD", false, true),
            ("refs/heads/topic.lock", false, false),
            ("index.lock", false, false),
            ("worktrees/other/locked.lock", false, false),
            ("objects/11/object", false, false),
        ] {
            let mut changes = WatchChanges::default();
            let event = Event::new(EventKind::Modify(ModifyKind::Any))
                .add_path(paths.git_dir.join(relative));
            paths.record(&event, &mut changes);
            assert_eq!((changes.diff, changes.affects_history()), (diff, history), "{relative}");
            assert!(
                changes.paths.is_empty(),
                "metadata path {relative} was stored as a worktree path"
            );
        }
    });
}

#[test]
fn pathless_non_access_events_and_rescans_request_full_refresh() {
    Fixture::with(|fixture| {
        let paths = WatchPaths::new(&fixture.worktree()).expect("resolve watch paths");
        for (event, refresh) in [
            (Event::new(EventKind::Any), true),
            (Event::new(EventKind::Access(AccessKind::Read)), false),
            (
                Event::new(EventKind::Access(AccessKind::Read))
                    .add_path(paths.git_dir.join("HEAD")),
                false,
            ),
            (
                Event::new(EventKind::Other)
                    .set_flag(Flag::Rescan)
                    .add_path(paths.root.join("file")),
                true,
            ),
        ] {
            let mut changes = WatchChanges::default();
            paths.record(&event, &mut changes);
            assert_eq!((changes.diff, changes.affects_history()), (refresh, refresh), "{event:?}");
            assert_eq!(changes.is_empty(), !refresh, "{event:?}");
        }
    });
}

#[test]
fn rename_event_paths_are_relative_and_duplicates_are_coalesced() {
    Fixture::with(|fixture| {
        let paths = WatchPaths::new(&fixture.worktree()).expect("resolve watch paths");
        let rename = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
            .add_path(paths.root.join("before.txt"))
            .add_path(paths.root.join("after.txt"))
            .add_path(fixture.sibling("unrelated"));
        let mut changes = WatchChanges::default();
        paths.record(&rename, &mut changes);
        paths.record(&rename, &mut changes);
        assert_eq!(changes.paths.len(), 2);
        assert!(changes.paths.contains(Path::new("before.txt")));
        assert!(changes.paths.contains(Path::new("after.txt")));
        assert!(!changes.diff);
        assert!(!changes.affects_history());
    });
}

#[test]
fn path_limit_upgrades_to_diff_invalidation_without_marking_history() {
    let mut changes = WatchChanges::default();
    for index in 0..WatchChanges::PATH_LIMIT {
        changes.add_path(format!("file-{index}"));
    }
    assert_eq!(changes.paths.len(), WatchChanges::PATH_LIMIT);
    assert!(!changes.diff);
    changes.add_path("overflow");
    changes.add_path("later");
    assert!(changes.diff);
    assert!(changes.paths.is_empty());
    assert!(!changes.affects_history());
}

#[test]
fn path_and_rules_invalidate_only_unstaged_diffs_beneath_the_affected_directory() {
    Fixture::with(|fixture| {
        fixture.write("folder/staged", b"staged contents\n");
        fixture.stage("folder/staged");
        fixture.write("folder/file", b"unstaged contents\n");
        fixture.write("folder-other/file", b"outside\n");
        let unstaged = fixture.change("folder/file", ChangeGroup::Unstaged);
        let staged = fixture.change("folder/staged", ChangeGroup::Staged);
        let outside = fixture.change("folder-other/file", ChangeGroup::Unstaged);
        for path in ["folder/file", "folder", "folder/.gitattributes", "folder/.gitignore"] {
            let mut changes = WatchChanges::default();
            changes.add_path(path);
            assert!(changes.affects_diff(&unstaged), "{path}");
            assert!(!changes.affects_diff(&staged), "{path}");
            assert!(!changes.affects_diff(&outside), "{path}");
        }
        let paths = WatchPaths::new(&fixture.worktree()).expect("resolve watch paths");
        let index =
            Event::new(EventKind::Modify(ModifyKind::Any)).add_path(paths.git_dir.join("index"));
        let mut changes = WatchChanges::default();
        paths.record(&index, &mut changes);
        assert!(changes.affects_diff(&staged));
        assert!(changes.affects_diff(&outside));
    });
}

#[test]
fn changes_at_a_renamed_file_previous_path_invalidate_its_unstaged_diff() {
    Fixture::with(|fixture| {
        fixture.write("before/file", b"renamed contents\n");
        fixture.stage("before/file");
        fixture.commit("Base");
        fs::create_dir(fixture.root().join("after")).expect("create destination directory");
        fs::rename(fixture.root().join("before/file"), fixture.root().join("after/file"))
            .expect("move file to another directory");
        let change = fixture.change("after/file", ChangeGroup::Unstaged);
        assert_eq!(change.previous_path(), Some(Path::new("before/file")));
        let mut changes = WatchChanges::default();
        changes.add_path("before/.gitignore");
        assert!(changes.affects_diff(&change));
    });
}

#[test]
fn filter_retains_tracked_paths_inside_ignored_directories() {
    Fixture::with(|fixture| {
        fixture.write("ignored/tracked", b"tracked\n");
        fixture.stage("ignored/tracked");
        fixture.write("ignored/local", b"untracked\n");
        fixture.write("ignored/subdir/untracked", b"untracked\n");
        fixture.write(".gitignore", b"ignored/\n.gitignore\n.gitattributes\n");
        fixture.write(".gitattributes", b"*.txt text\n");
        let paths = WatchPaths::new(&fixture.worktree()).expect("resolve watch paths");
        let mut filter = WorkdirFilter::new(paths);
        let mut changed = Event::new(EventKind::Modify(ModifyKind::Any));
        for path in ["ignored/local", "ignored/tracked", ".gitignore", ".gitattributes"] {
            changed = changed.add_path(fixture.root().join(path));
        }
        assert!(filter.retain_relevant_paths(&mut changed));
        assert_eq!(
            changed.paths,
            [
                fixture.root().join("ignored/tracked"),
                fixture.root().join(".gitignore"),
                fixture.root().join(".gitattributes")
            ]
        );
        for kind in [EventKind::Create(CreateKind::Folder), EventKind::Remove(RemoveKind::Folder)] {
            let mut folder = Event::new(kind)
                .add_path(fixture.root().join("ignored/subdir"))
                .add_path(fixture.root().join("ignored"));
            assert!(filter.retain_relevant_paths(&mut folder));
            assert_eq!(folder.paths, [fixture.root().join("ignored")]);
        }
    });
}

#[test]
fn directory_timestamp_changes_and_accesses_are_filtered_out() {
    Fixture::with(|fixture| {
        fixture.write("nested/file", b"file\n");
        let paths = WatchPaths::new(&fixture.worktree()).expect("resolve watch paths");
        let mut filter = WorkdirFilter::new(paths);
        let mut time = Event::new(EventKind::Modify(ModifyKind::Metadata(MetadataKind::WriteTime)))
            .add_path(fixture.root().join("nested"))
            .add_path(fixture.root().join("nested/file"));
        assert!(filter.retain_relevant_paths(&mut time));
        assert_eq!(time.paths, [fixture.root().join("nested/file")]);
        let mut access = Event::new(EventKind::Access(AccessKind::Read))
            .add_path(fixture.root().join("nested/file"));
        assert!(!filter.retain_relevant_paths(&mut access));
    });
}

#[test]
fn config_events_and_rescan_clear_the_cached_repository() {
    Fixture::with(|fixture| {
        let paths = WatchPaths::new(&fixture.worktree()).expect("resolve watch paths");
        let mut filter = WorkdirFilter::new(paths.clone());
        for mut invalidate in [
            Event::new(EventKind::Modify(ModifyKind::Any))
                .add_path(paths.common_dir.join("config")),
            Event::new(EventKind::Modify(ModifyKind::Any))
                .add_path(paths.git_dir.join("config.worktree")),
            Event::new(EventKind::Other).set_flag(Flag::Rescan),
        ] {
            let mut ordinary =
                Event::new(EventKind::Modify(ModifyKind::Any)).add_path(paths.root.join("file"));
            assert!(filter.retain_relevant_paths(&mut ordinary));
            assert!(filter.repository.is_some());
            assert!(filter.retain_relevant_paths(&mut invalidate));
            assert!(filter.repository.is_none(), "{invalidate:?}");
        }
    });
}

#[test]
fn filter_falls_back_to_reporting_worktree_paths_if_the_repository_disappears() {
    Fixture::with(|fixture| {
        let paths = WatchPaths::new(&fixture.worktree()).expect("resolve watch paths");
        fs::rename(&paths.git_dir, fixture.sibling("moved-metadata"))
            .expect("move fixture metadata out of worktree");
        let mut filter = WorkdirFilter::new(paths);
        let mut event =
            Event::new(EventKind::Modify(ModifyKind::Any)).add_path(fixture.root().join("file"));
        assert!(filter.retain_relevant_paths(&mut event));
        assert!(filter.repository.is_none());
    });
}
