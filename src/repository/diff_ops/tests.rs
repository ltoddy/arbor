use std::fs;
use std::path::{Path, PathBuf};

use git2::{Repository, RepositoryInitOptions, Signature, Time};
use tempfile::TempDir;

use crate::repository::ChangeGroup;
use crate::repository::diff_ops::{
    DiffAction, DiffRequest, GitOperationError, hunk_has_offset, read_file_patch, repository_root,
    run_apply,
};
use crate::repository::diff_patch::{
    DiffPatch, LineEndpoint, LineSelection, PatchScope, SourceSide,
};

const FILE: &str = "file.txt";
const ORIGINAL: &[u8] = b"top\nold one\nmiddle one\nmiddle two\nold two\nbottom\n";
const MODIFIED: &[u8] = b"top\nnew one\nmiddle one\nmiddle two\nnew two\nbottom\n";
const APPLY_PATCH: &str = concat!(
    "diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n",
    "@@ -2,3 +2,3 @@\n before\n-old\n+new\n after\n",
);

struct Fixture {
    repository: Repository,
    root: PathBuf,
    _directory: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("create temporary worktree");
        let mut options = RepositoryInitOptions::new();
        options.external_template(false);
        let repository =
            Repository::init_opts(directory.path(), &options).expect("initialize worktree");
        let mut config = repository.config().expect("open fixture config");
        config.set_bool("core.autocrlf", false).expect("preserve fixture line endings");
        let root = repository_root(&repository).expect("resolve fixture worktree");
        Self { repository, root, _directory: directory }
    }

    fn committed(contents: &[u8]) -> Self {
        let fixture = Self::new();
        fixture.write(contents);
        let mut index = fixture.repository.index().expect("open fixture index");
        index.add_path(Path::new(FILE)).expect("stage baseline");
        index.write().expect("write baseline index");
        let tree = fixture
            .repository
            .find_tree(index.write_tree().expect("write baseline tree"))
            .expect("read baseline tree");
        let signature =
            Signature::new("Arbor Test", "arbor@example.invalid", &Time::new(1_700_000_000, 0))
                .expect("create fixture signature");
        fixture
            .repository
            .commit(Some("HEAD"), &signature, &signature, "Baseline", &tree, &[])
            .expect("commit baseline");
        drop(tree);
        fixture
    }

    fn write(&self, contents: &[u8]) {
        fs::write(self.root.join(FILE), contents).expect("write fixture worktree file");
    }

    fn patch(&self, group: ChangeGroup) -> String {
        read_file_patch(&self.root, FILE, group).expect("read current fixture diff")
    }

    fn request(
        &self,
        group: ChangeGroup,
        patch: String,
        scope: PatchScope,
        action: DiffAction,
    ) -> DiffRequest {
        DiffRequest::new(self.root.as_path(), FILE, group, patch, scope, action)
    }

    fn assert_contents(&self, indexed: Option<&[u8]>, worktree: &[u8]) {
        let mut index = self.repository.index().expect("open fixture index");
        index.read(true).expect("reload index after Git operation");
        let blob = index
            .get_path(Path::new(FILE), 0)
            .map(|entry| self.repository.find_blob(entry.id).expect("read indexed blob"));
        assert_eq!(blob.as_ref().map(git2::Blob::content), indexed, "index contents");
        assert_eq!(
            fs::read(self.root.join(FILE)).expect("read worktree file"),
            worktree,
            "worktree contents"
        );
    }
}

fn unstaged_group() -> ChangeGroup {
    ChangeGroup::Unstaged
}

fn staged_group() -> ChangeGroup {
    ChangeGroup::Staged
}

#[test]
fn stages_selected_lines_and_unstages_the_result_without_changing_worktree() {
    let fixture = Fixture::committed(ORIGINAL);
    fixture.write(MODIFIED);
    let unstaged = fixture.patch(unstaged_group());
    let patch = DiffPatch::parse(unstaged.as_str()).expect("parse current unstaged diff");
    let anchor = LineEndpoint::new(SourceSide::original(), 2).expect("select first removed line");
    let head = LineEndpoint::new(SourceSide::modified(), 2).expect("select first replacement");
    let selection =
        LineSelection::from_endpoints(&patch, anchor, head).expect("select first replacement pair");
    fixture
        .request(unstaged_group(), unstaged, PatchScope::lines(selection), DiffAction::stage())
        .execute()
        .expect("stage only first replacement");
    fixture.assert_contents(
        Some(b"top\nnew one\nmiddle one\nmiddle two\nold two\nbottom\n"),
        MODIFIED,
    );

    let staged = fixture.patch(staged_group());
    fixture
        .request(staged_group(), staged, PatchScope::block(0), DiffAction::unstage())
        .execute()
        .expect("unstage first replacement block");
    fixture.assert_contents(Some(ORIGINAL), MODIFIED);
}

#[test]
fn stages_and_unstages_a_new_file_on_an_unborn_branch() {
    let fixture = Fixture::new();
    let contents = b"untracked text\n";
    fixture.write(contents);
    let patch = fixture.patch(unstaged_group());
    fixture
        .request(unstaged_group(), patch, PatchScope::file(), DiffAction::stage())
        .execute()
        .expect("stage untracked file");
    fixture.assert_contents(Some(contents), contents);

    let patch = fixture.patch(staged_group());
    fixture
        .request(staged_group(), patch, PatchScope::file(), DiffAction::unstage())
        .execute()
        .expect("unstage file on unborn branch");
    fixture.assert_contents(None, contents);
}

#[test]
fn discards_one_worktree_block_and_preserves_the_index_and_other_block() {
    let fixture = Fixture::committed(ORIGINAL);
    fixture.write(MODIFIED);
    let patch = fixture.patch(unstaged_group());
    #[cfg(unix)]
    let original_permissions = {
        use std::os::unix::fs::PermissionsExt;

        let file = fixture.root.join(FILE);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640))
            .expect("set worktree permissions");
        fs::metadata(file).expect("read initial worktree metadata").permissions()
    };
    fixture
        .request(unstaged_group(), patch, PatchScope::block(1), DiffAction::discard_block())
        .execute()
        .expect("discard only the second worktree block");
    fixture.assert_contents(
        Some(ORIGINAL),
        b"top\nnew one\nmiddle one\nmiddle two\nold two\nbottom\n",
    );
    #[cfg(unix)]
    assert_eq!(
        fs::metadata(fixture.root.join(FILE)).expect("read replacement metadata").permissions(),
        original_permissions
    );
}

#[test]
fn rejects_discard_of_an_untracked_file_without_modifying_it() {
    let fixture = Fixture::new();
    fixture.write(MODIFIED);
    let patch = fixture.patch(unstaged_group());
    let result = fixture
        .request(unstaged_group(), patch, PatchScope::block(0), DiffAction::discard_block())
        .execute();
    assert!(matches!(result, Err(GitOperationError::PatchUnavailable)), "{result:?}");
    fixture.assert_contents(None, MODIFIED);
}

#[test]
fn rejects_stale_snapshot_without_mutating_index_or_worktree() {
    let fixture = Fixture::committed(ORIGINAL);
    fixture.write(MODIFIED);
    let stale = fixture.patch(unstaged_group());
    let current = b"top\nnewer one\nmiddle one\nmiddle two\nnew two\nbottom\n";
    fixture.write(current);
    let result = fixture
        .request(unstaged_group(), stale, PatchScope::block(0), DiffAction::stage())
        .execute();
    assert!(matches!(result, Err(GitOperationError::StaleDiff)), "{result:?}");
    fixture.assert_contents(Some(ORIGINAL), current);
}

#[test]
fn rejects_action_group_mismatches_and_nonblock_discard() {
    let fixture = Fixture::new();
    for (group, action) in [
        (staged_group(), DiffAction::stage()),
        (staged_group(), DiffAction::discard_block()),
        (unstaged_group(), DiffAction::unstage()),
    ] {
        let result = fixture.request(group, String::new(), PatchScope::file(), action).execute();
        assert!(
            matches!(result, Err(GitOperationError::InvalidActionGroup)),
            "{group:?} {action:?}: {result:?}"
        );
    }
    for scope in [PatchScope::file(), PatchScope::lines(LineSelection::new(0..=0))] {
        let result = fixture
            .request(unstaged_group(), String::new(), scope, DiffAction::discard_block())
            .execute();
        assert!(matches!(result, Err(GitOperationError::InvalidDiscardScope)), "{result:?}");
    }
}

#[test]
fn reading_a_clean_file_reports_no_matching_change() {
    let fixture = Fixture::committed(ORIGINAL);
    for group in [staged_group(), unstaged_group()] {
        let result = read_file_patch(&fixture.root, FILE, group);
        assert!(
            matches!(result, Err(GitOperationError::AmbiguousFileChanges)),
            "{group:?}: {result:?}"
        );
    }
}

#[test]
fn reading_a_legacy_encoded_worktree_diff_reports_non_utf8() {
    let fixture = Fixture::committed(ORIGINAL);
    fixture.write(b"caf\xe9\n");
    let result = read_file_patch(&fixture.root, FILE, unstaged_group());
    assert!(matches!(result, Err(GitOperationError::NonUtf8WritePatch { .. })), "{result:?}");
}

#[test]
fn apply_precheck_succeeds_without_changing_index() {
    let original = b"prefix\nbefore\nold\nafter\nsuffix\n";
    let fixture = Fixture::committed(original);
    run_apply(&fixture.root, APPLY_PATCH, true).expect("precheck matching index patch");
    fixture.assert_contents(Some(original), original);
}

#[test]
fn apply_precheck_rejects_mismatched_index_context() {
    let original = b"prefix\ndifferent\nold\nafter\nsuffix\n";
    let fixture = Fixture::committed(original);
    let result = run_apply(&fixture.root, APPLY_PATCH, true);
    assert!(
        matches!(result, Err(GitOperationError::ApplyFailed { check: true, .. })),
        "{result:?}"
    );
    fixture.assert_contents(Some(original), original);
}

#[test]
fn apply_precheck_rejects_hunks_that_git_would_relocate() {
    let original = b"prefix\nextra\nbefore\nold\nafter\nsuffix\n";
    let fixture = Fixture::committed(original);
    let result = run_apply(&fixture.root, APPLY_PATCH, true);
    assert!(
        matches!(result, Err(GitOperationError::ApplyOffset { check: true, .. })),
        "{result:?}"
    );
    fixture.assert_contents(Some(original), original);
}

#[test]
fn offset_diagnostics_recognize_signed_offsets_but_ignore_other_git_output() {
    for diagnostic in
        ["Hunk #1 succeeded at 14 (offset -1 line).", "Hunk #2 succeeded at 42 (offset 10 lines)."]
    {
        assert!(hunk_has_offset(diagnostic), "{diagnostic:?}");
    }
    for diagnostic in [
        "Checking patch file.txt...",
        "Hunk #1 FAILED at 14.",
        "Hunk #1 succeeded at 14.",
        "Hunk #1 succeeded at 14 (offset 1 line)",
        "Hunk #first succeeded at 14 (offset 1 line).",
        "Hunk #1 succeeded at end (offset 1 line).",
        "Hunk #1 succeeded at 14 (offset one line).",
    ] {
        assert!(!hunk_has_offset(diagnostic), "{diagnostic:?}");
    }
}
