use std::path::Path;
use std::process::{Command, Output};
use std::{env, fs};

use git2::{Repository, RepositoryInitOptions};

fn check_repository(path: impl AsRef<Path>) -> Output {
    let path = path.as_ref();
    let mut command = Command::new(env!("CARGO_BIN_EXE_arbor"));
    for (key, _) in env::vars_os().filter(|(key, _)| key.to_string_lossy().starts_with("GIT_")) {
        command.env_remove(key);
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .arg("--check-repository")
        .arg(path)
        .output()
        .expect("run Arbor repository check")
}

#[test]
fn accepts_a_subdirectory_of_a_git_worktree() {
    let directory = tempfile::tempdir().expect("create temporary worktree");
    let mut options = RepositoryInitOptions::new();
    options.external_template(false);
    Repository::init_opts(directory.path(), &options).expect("initialize Git worktree");
    let nested = directory.path().join("nested/deeper");
    fs::create_dir_all(&nested).expect("create nested worktree directory");

    let output = check_repository(&nested);

    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn distinguishes_non_repositories_from_bare_repositories() {
    let directory = tempfile::tempdir().expect("create directory outside a Git worktree");
    let bare = directory.path().join("bare.git");
    let mut options = RepositoryInitOptions::new();
    options.external_template(false).bare(true);
    Repository::init_opts(&bare, &options).expect("initialize bare Git repository");

    for (path, message) in [
        (directory.path(), "is not in a Git repository"),
        (bare.as_path(), "has no Git working tree"),
    ] {
        let output = check_repository(path);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "repository check unexpectedly accepted {path:?}");
        assert!(stderr.contains(message), "expected {message:?} for {path:?}, got {stderr:?}");
    }
}
