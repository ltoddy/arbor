use std::fs;
use std::path::Path;

use git2::{Repository, RepositoryInitOptions};

use crate::repository::commands::{
    CommandError, CommitMode, GitWorktree, nul_records, parse_git_text,
};
use crate::repository::worktree::tests::{BRANCH, Fixture};

#[test]
fn command_worktree_must_be_opened_at_the_root() {
    Fixture::with(|fixture| {
        fixture.write("nested/file", b"fixture\n");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree at root");
        assert_eq!(git.root, fixture.root());
        let nested = fixture.root().join("nested");
        let result = GitWorktree::open(nested);
        assert!(
            matches!(result, Err(CommandError::Invalid(detail)) if detail.contains("is not the Git worktree root"))
        );
    });
}

#[test]
fn invalid_commit_messages_leave_head_and_index_unchanged() {
    Fixture::with(|fixture| {
        let previous = fixture.commit("Previous commit");
        fixture.write("staged.txt", b"pending commit\n");
        fixture.stage("staged.txt");
        let expected =
            fixture.index().get_path(Path::new("staged.txt"), 0).expect("read staged entry").id;
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        for message in ["", " \t\n", "contains\0nul"] {
            let result = git.commit(message, CommitMode::Create);
            assert!(
                matches!(result, Err(CommandError::Invalid(detail)) if detail.contains("nonempty commit message")),
                "invalid message {message:?} was not rejected"
            );
        }
        assert_eq!(
            fixture.repository().head().expect("read unchanged HEAD").target(),
            Some(previous)
        );
        assert_eq!(
            fixture
                .index()
                .get_path(Path::new("staged.txt"), 0)
                .expect("read unchanged index entry")
                .id,
            expected
        );
    });
}

#[test]
fn commit_from_an_unborn_branch_includes_the_index_but_not_worktree_edits() {
    Fixture::with(|fixture| {
        fixture.write("file.txt", b"indexed contents\n");
        fixture.stage("file.txt");
        fixture.write("file.txt", b"newer worktree contents\n");
        fixture.write("untracked.txt", b"must not be committed\n");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        git.commit("Initial subject\n\nBody", CommitMode::Create).expect("create initial commit");

        let repository = fixture.repository();
        let commit = repository
            .head()
            .expect("read first HEAD")
            .peel_to_commit()
            .expect("read initial commit");
        assert_eq!(commit.parent_count(), 0);
        assert_eq!(commit.message().expect("read initial message"), "Initial subject\n\nBody\n");
        let tree = commit.tree().expect("read first commit tree");
        let entry = tree.get_path(Path::new("file.txt")).expect("find committed file");
        assert_eq!(
            repository.find_blob(entry.id()).expect("read committed blob").content(),
            b"indexed contents\n"
        );
        assert!(tree.get_path(Path::new("untracked.txt")).is_err());
        assert_eq!(
            fs::read(fixture.root().join("file.txt")).expect("read worktree file"),
            b"newer worktree contents\n"
        );
    });
}

#[test]
fn amend_replaces_the_tip_and_keeps_its_parent() {
    Fixture::with(|fixture| {
        let base = fixture.commit("Base");
        fixture.write("file.txt", b"tip contents\n");
        fixture.stage("file.txt");
        let original = fixture.commit("Original tip");
        fixture.write("file.txt", b"amended contents\n");
        fixture.stage("file.txt");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        git.commit("Amended tip", CommitMode::Amend).expect("amend tip");

        let repository = fixture.repository();
        let commit = repository
            .head()
            .expect("read amended HEAD")
            .peel_to_commit()
            .expect("read amended commit");
        assert_ne!(commit.id(), original);
        assert_eq!(commit.parent_ids().collect::<Vec<_>>(), [base]);
        assert_eq!(commit.summary().expect("read amended summary"), Some("Amended tip"));
        let tree = commit.tree().expect("read amended tree");
        let entry = tree.get_path(Path::new("file.txt")).expect("find amended file");
        assert_eq!(
            repository.find_blob(entry.id()).expect("read amended blob").content(),
            b"amended contents\n"
        );
    });
}

#[test]
fn empty_index_commit_reports_git_failure_without_moving_head() {
    Fixture::with(|fixture| {
        let base = fixture.commit("Base");
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let result = git.commit("No staged edits", CommitMode::Create);
        assert!(
            matches!(result, Err(CommandError::Git { action: "commit staged changes", status, detail }) if !status.success() && !detail.is_empty())
        );
        assert_eq!(fixture.repository().head().expect("read unchanged HEAD").target(), Some(base));
    });
}

#[test]
fn push_requires_a_committed_local_branch() {
    Fixture::with(|fixture| {
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        assert!(
            matches!(git.upstream(), Err(CommandError::Invalid(detail)) if detail.contains("no commit to push"))
        );
        let id = fixture.commit("Base");
        fixture.repository().set_head_detached(id).expect("detach HEAD");
        assert!(
            matches!(git.upstream(), Err(CommandError::Invalid(detail)) if detail.contains("detached HEAD"))
        );
    });
}

fn configure_upstream(fixture: &Fixture, url: impl AsRef<Path>) {
    let url = url.as_ref();
    let mut config = fixture.config();
    for (key, value) in [
        (format!("branch.{BRANCH}.remote"), "fixture-origin"),
        (format!("branch.{BRANCH}.merge"), "refs/heads/destination"),
        ("remote.fixture-origin.url".to_owned(), url.to_str().expect("encode fixture path as URL")),
    ] {
        config.set_str(&key, value).expect("configure fixture upstream");
    }
}

#[test]
fn commit_and_push_targets_only_the_configured_branch_of_a_local_remote() {
    Fixture::with(|fixture| {
        fixture.commit("Base");
        let path = fixture.sibling("remote.git");
        let mut options = RepositoryInitOptions::new();
        options.bare(true).external_template(false);
        let remote = Repository::init_opts(&path, &options).expect("initialize local bare remote");
        configure_upstream(&fixture, &path);
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let target = git.upstream().expect("read configured upstream");
        assert_eq!(target.label(), "fixture-origin/destination");
        fixture.write("file.txt", b"push this commit\n");
        fixture.stage("file.txt");
        let push_error = git.commit_and_push("Push me", &target).expect("commit staged edits");
        assert!(push_error.is_none(), "unexpected local push failure: {push_error:?}");
        let head = fixture.repository().head().expect("read committed HEAD").target();
        assert_eq!(
            remote.find_reference("refs/heads/destination").expect("read pushed ref").target(),
            head
        );
        assert!(remote.find_reference(&format!("refs/heads/{BRANCH}")).is_err());
    });
}

#[test]
fn changed_upstream_is_rejected_before_committing() {
    Fixture::with(|fixture| {
        let base = fixture.commit("Base");
        configure_upstream(&fixture, fixture.sibling("first.git"));
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let target = git.upstream().expect("read configured upstream");
        configure_upstream(&fixture, fixture.sibling("second.git"));
        fixture.write("file.txt", b"keep staged changes\n");
        fixture.stage("file.txt");
        let result = git.commit_and_push("Should not commit", &target);
        assert!(
            matches!(result, Err(CommandError::Invalid(detail)) if detail.contains("confirm the push again"))
        );
        assert_eq!(fixture.repository().head().expect("read unchanged HEAD").target(), Some(base));
        assert!(fixture.index().get_path(Path::new("file.txt"), 0).is_some());
    });
}

#[test]
fn failed_local_push_keeps_the_new_commit() {
    Fixture::with(|fixture| {
        let base = fixture.commit("Base");
        configure_upstream(&fixture, fixture.sibling("missing.git"));
        let git = GitWorktree::open(fixture.root()).expect("open command worktree");
        let target = git.upstream().expect("read configured upstream");
        fixture.write("file.txt", b"commit locally\n");
        fixture.stage("file.txt");
        let result = git.commit_and_push("Local commit", &target);
        assert!(matches!(
            result,
            Ok(Some(CommandError::Git { action: "push the current branch", .. }))
        ));
        let commit = fixture
            .repository()
            .head()
            .expect("read local HEAD")
            .peel_to_commit()
            .expect("read local commit after push failure");
        assert_eq!(commit.summary().expect("read local summary"), Some("Local commit"));
        assert_eq!(commit.parent_ids().collect::<Vec<_>>(), [base]);
    });
}

#[test]
fn nul_records_preserve_tabs_newlines_and_non_utf8_bytes() {
    let records: Vec<_> = nul_records(b"\0a\tb\0\0line\nbreak\0\xff\0").collect();
    assert_eq!(records, [b"a\tb".as_slice(), b"line\nbreak", b"\xff"]);
    assert!(
        matches!(parse_git_text(vec![0xff]), Err(CommandError::Invalid(detail)) if detail.contains("not valid UTF-8"))
    );
}
