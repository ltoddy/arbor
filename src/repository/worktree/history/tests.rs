use std::fs;
use std::path::Path;

use git2::{Delta, ErrorCode, Oid};

use crate::repository::worktree::history::decode_patch_path_bytes;
use crate::repository::worktree::tests::{AUTHOR, BRANCH, COMMIT_TIME, Fixture};
use crate::repository::{BranchKind, LineStats, RepositoryError, Worktree};

#[test]
fn unborn_history_has_no_commits_or_refs_but_lists_the_primary_worktree() {
    Fixture::with(|fixture| {
        let history = fixture.worktree().history().expect("read unborn history");
        assert!(history.commits().is_empty());
        assert!(history.refs().is_empty());
        let [worktree] = history.worktrees() else {
            panic!("expected only the primary worktree: {history:?}")
        };
        assert_eq!(worktree.path(), fixture.root());
        assert!(matches!(worktree.branch(), BranchKind::Named(name) if name == BRANCH));
    });
}

#[test]
fn history_classifies_and_sorts_refs_and_walks_commits_not_reachable_from_head() {
    Fixture::with(|fixture| {
        let root = fixture.commit("Root");
        let tip =
            fixture.commit_with_parents(Some("HEAD"), "Main tip\n\nBody", COMMIT_TIME + 1, &[root]);
        let remote = fixture.commit_with_parents(
            Some("refs/remotes/mirror/topic"),
            "Remote tip",
            COMMIT_TIME + 2,
            &[root],
        );
        let repository = fixture.repository();
        let root_object = repository.find_object(root, None).expect("read root commit object");
        let tagger =
            git2::Signature::new(AUTHOR, "arbor@example.invalid", &git2::Time::new(COMMIT_TIME, 0))
                .expect("create fixture tagger");
        repository.tag("v1", &root_object, &tagger, "annotated", false).expect("tag root commit");
        let blob = repository.blob(b"not a commit").expect("write blob for non-commit ref");
        repository
            .reference("refs/tags/not-a-commit", blob, false, "tag a blob")
            .expect("create blob tag");
        repository
            .reference("refs/heads/archive", root, false, "add local branch")
            .expect("create local branch");

        let history = fixture.worktree().history().expect("read branch history");
        let commits: Vec<_> = history.commits().iter().map(|entry| entry.id()).collect();
        assert_eq!(commits, [remote, tip, root]);
        let entry = &history.commits()[1];
        assert_eq!(entry.summary(), "Main tip");
        assert_eq!(entry.author(), AUTHOR);
        assert_eq!(entry.time(), COMMIT_TIME + 1);
        assert_eq!(entry.parents(), &[root]);
        assert!(history.commits()[2].parents().is_empty());
        let refs: Vec<_> =
            history.refs().iter().map(|entry| (entry.kind(), entry.name(), entry.id())).collect();
        assert_eq!(
            refs,
            [
                ("HEAD", "HEAD", tip),
                ("Local", "archive", root),
                ("Local", BRANCH, tip),
                ("Remote", "mirror/topic", remote),
                ("Tags", "v1", root)
            ]
        );
    });
}

#[test]
fn history_keeps_a_detached_commit_even_without_a_branch_pointing_to_it() {
    Fixture::with(|fixture| {
        let root = fixture.commit("Root");
        let detached = fixture.commit_with_parents(None, "Detached", COMMIT_TIME + 1, &[root]);
        fixture.repository().set_head_detached(detached).expect("detach HEAD at unreferenced tip");
        let history = fixture.worktree().history().expect("read detached history");
        let refs: Vec<_> = history.refs().iter().map(|entry| (entry.name(), entry.id())).collect();
        assert_eq!(refs, [("HEAD", detached), (BRANCH, root)]);
        assert_eq!(history.commits()[0].id(), detached);
    });
}

#[test]
fn linked_history_lists_the_primary_first_then_linked_worktrees_by_path() {
    Fixture::with(|fixture| {
        fixture.commit("Root");
        for name in ["topic-z", "topic-a"] {
            fixture
                .repository()
                .worktree(name, &fixture.sibling(name), None)
                .expect("create linked worktree");
        }
        let first = fixture.sibling("topic-a");
        let second = fixture.sibling("topic-z");
        let linked = Worktree::open(&second).expect("open linked worktree");
        let history = linked.history().expect("read history from linked worktree");
        let entries = history.worktrees();
        assert_eq!(entries.len(), 3);
        for (entry, (path, branch)) in entries.iter().zip([
            (fixture.root(), BRANCH),
            (first.as_path(), "topic-a"),
            (second.as_path(), "topic-z"),
        ]) {
            assert_eq!(entry.path(), path);
            assert!(matches!(entry.branch(), BranchKind::Named(name) if name == branch));
        }
    });
}

#[test]
fn root_commit_details_and_file_diff_use_the_empty_tree() {
    Fixture::with(|fixture| {
        fixture.write("file.txt", b"first\nsecond\n");
        fixture.write("another.txt", b"not the selected file\n");
        fixture.stage("file.txt");
        fixture.stage("another.txt");
        let id = fixture.commit("Subject\n\nBody\n");
        let worktree = fixture.worktree();
        let details = worktree.commit_details(id).expect("read root commit details");
        assert_eq!(details.message(), "Subject\n\nBody\n");
        assert_eq!(details.author(), AUTHOR);
        assert_eq!(details.time(), COMMIT_TIME);
        assert_eq!(details.files().len(), 2);
        let file = details
            .files()
            .iter()
            .find(|file| file.path() == Path::new("file.txt"))
            .expect("find selected file");
        assert_eq!(file.status(), Delta::Added);
        assert_eq!(file.stats(), LineStats::new(2, 0));
        let bundle =
            worktree.commit_file_diff_bundle(id, file).expect("diff selected root commit file");
        assert_eq!(bundle.files().len(), 1);
        assert_eq!(bundle.fingerprint(), None, "historical diffs are not editable");
        for patch in [bundle.operation_patch(), bundle.display_patch()] {
            assert!(patch.contains("--- /dev/null\n+++ b/file.txt\n"), "{patch}");
            assert!(!patch.contains("another.txt"), "{patch}");
        }
    });
}

#[test]
fn historical_rename_diff_matches_both_paths() {
    Fixture::with(|fixture| {
        fixture.write("old.txt", b"unique fixture contents\n");
        fixture.stage("old.txt");
        fixture.commit("Root");
        fs::rename(fixture.root().join("old.txt"), fixture.root().join("new.txt"))
            .expect("rename fixture file");
        fixture.remove_from_index("old.txt");
        fixture.stage("new.txt");
        let id = fixture.commit("Rename file");
        let worktree = fixture.worktree();
        let details = worktree.commit_details(id).expect("read rename details");
        let [file] = details.files() else { panic!("expected a single rename: {details:?}") };
        assert_eq!(file.path(), Path::new("new.txt"));
        assert_eq!(file.previous_path(), Some(Path::new("old.txt")));
        assert_eq!(file.status(), Delta::Renamed);
        assert_eq!(file.stats(), LineStats::default());
        let bundle =
            worktree.commit_file_diff_bundle(id, file).expect("read historical rename patch");
        assert!(bundle.display_patch().contains("rename from old.txt\nrename to new.txt\n"));
    });
}

#[test]
fn merge_details_compare_to_the_first_parent() {
    Fixture::with(|fixture| {
        let root = fixture.commit("Root");
        fixture.write("side.txt", b"from the side branch\n");
        fixture.stage("side.txt");
        let side = fixture.commit_with_parents(None, "Side", COMMIT_TIME + 1, &[root]);
        fixture.remove_from_index("side.txt");
        fixture.write("main.txt", b"from the first parent\n");
        fixture.stage("main.txt");
        let first = fixture.commit_with_parents(Some("HEAD"), "Main", COMMIT_TIME + 2, &[root]);
        fixture.stage("side.txt");
        let merge =
            fixture.commit_with_parents(Some("HEAD"), "Merge", COMMIT_TIME + 3, &[first, side]);
        let worktree = fixture.worktree();
        let details = worktree.commit_details(merge).expect("read merge details");
        let [file] = details.files() else {
            panic!("expected only the change from the merge: {details:?}")
        };
        assert_eq!(file.path(), Path::new("side.txt"));
        assert_eq!(file.status(), Delta::Added);
        assert_eq!(
            worktree.history().expect("read merged history").commits()[0].parents(),
            &[first, side]
        );
    });
}

#[test]
fn file_entry_from_another_commit_produces_an_empty_bundle() {
    Fixture::with(|fixture| {
        fixture.write("file.txt", b"root contents\n");
        fixture.stage("file.txt");
        let root = fixture.commit("Root");
        let second = fixture.commit("No changes");
        let worktree = fixture.worktree();
        let details = worktree.commit_details(root).expect("read original file addition");
        let bundle = worktree
            .commit_file_diff_bundle(second, &details.files()[0])
            .expect("look up absent historical change");
        assert!(bundle.files().is_empty());
        assert!(bundle.operation_patch().is_empty());
        assert!(bundle.display_patch().is_empty());
        assert!(bundle.fingerprint().is_none());
    });
}

#[test]
fn missing_commit_reports_the_lookup_context_and_path() {
    Fixture::with(|fixture| {
        let id = Oid::from_str("1122334455667788990011223344556677889900")
            .expect("parse absent commit ID");
        assert!(
            matches!(fixture.worktree().commit_details(id), Err(RepositoryError::Git { action: "read commit", path, source }) if path == fixture.root() && source.code() == ErrorCode::NotFound)
        );
    });
}

#[test]
fn patch_path_decoding_preserves_ascii_escapes_and_does_not_touch_hunks() {
    let patch = br#"diff --git "a/\377\200\177\\377" "b/\377\200\177\\377"
@@ -1 +1 @@
-\377
+\200
"#;
    let expected = b"diff --git \"a/\xff\x80\\177\\\\377\" \"b/\xff\x80\\177\\\\377\"\n@@ -1 +1 @@\n-\\377\n+\\200\n";
    assert_eq!(decode_patch_path_bytes(patch), expected);
}
