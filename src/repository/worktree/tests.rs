use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, thread};

use git2::{Config, Index, Oid, Repository, RepositoryInitOptions, Signature, Time};
use tempfile::TempDir;

use crate::repository::{
    ChangeGroup, FileChange, RepositoryError, RepositorySnapshot, Worktree, check_worktree,
};

pub const BRANCH: &str = "fixture-main";
pub const AUTHOR: &str = "Arbor Test";
pub const COMMIT_TIME: i64 = 1_700_000_000;
const FIXTURE_HOME: &str = "ARBOR_TEST_FIXTURE_HOME";

pub struct Fixture {
    repository: Repository,
    root: PathBuf,
    _directory: TempDir,
}

impl Fixture {
    pub fn with(test: impl FnOnce(Self)) {
        if let Some(home) = env::var_os(FIXTURE_HOME) {
            test(Self::new(Path::new(&home)));
            return;
        }

        let home = tempfile::tempdir().expect("create isolated Git home");
        let thread = thread::current();
        let test_name = thread.name().expect("read test harness thread name");
        let mut command = Command::new(env::current_exe().expect("locate test harness"));
        for (key, _) in env::vars_os().filter(|(key, _)| key.to_string_lossy().starts_with("GIT_"))
        {
            command.env_remove(key);
        }
        let output = command
            .args(["--exact", test_name, "--nocapture"])
            .current_dir(home.path())
            .env(FIXTURE_HOME, home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("XDG_CONFIG_HOME", home.path().join("xdg"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("GIT_AUTHOR_DATE", "1700000000 +0000")
            .env("GIT_COMMITTER_DATE", "1700000000 +0000")
            .output()
            .expect("run fixture test with isolated Git environment");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{test_name}:\n{stdout}\n{stderr}"
        );
    }

    fn new(home: impl AsRef<Path>) -> Self {
        let home = home.as_ref();
        let directory = tempfile::tempdir_in(home).expect("create temporary Git fixture");
        let root = directory.path().join("worktree");
        let mut options = RepositoryInitOptions::new();
        options.external_template(false).initial_head(BRANCH).expect("set fixture branch");
        let repository = Repository::init_opts(&root, &options).expect("initialize worktree");
        let config_path = repository.path().join("config");
        let mut config = Config::open(&config_path).expect("open repository-local config");
        for (key, value) in [
            ("user.name", AUTHOR),
            ("user.email", "arbor@example.invalid"),
            ("core.autocrlf", "false"),
            ("commit.gpgSign", "false"),
            ("commit.cleanup", "strip"),
        ] {
            config.set_str(key, value).expect("configure fixture repository");
        }
        for (key, name) in [
            ("core.hooksPath", "empty-hooks"),
            ("core.attributesFile", "empty-attributes"),
            ("core.excludesFile", "empty-excludes"),
        ] {
            let path = directory.path().join(name);
            config
                .set_str(key, path.to_str().expect("encode fixture config path"))
                .expect("isolate fixture Git hooks and path rules");
        }
        let root = root.canonicalize().expect("resolve fixture worktree");
        Self { repository, root, _directory: directory }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn repository(&self) -> &Repository {
        &self.repository
    }

    pub fn config(&self) -> Config {
        Config::open(&self.repository.path().join("config")).expect("open repository-local config")
    }

    pub fn sibling(&self, name: impl AsRef<Path>) -> PathBuf {
        let name = name.as_ref();
        self.root.parent().expect("fixture has a parent").join(name)
    }

    pub fn write(&self, path: impl AsRef<Path>, contents: impl AsRef<[u8]>) {
        let path = path.as_ref();
        let full_path = self.root.join(path);
        fs::create_dir_all(full_path.parent().expect("fixture file has a parent"))
            .expect("create fixture file directories");
        fs::write(&full_path, contents).expect("write fixture file");
    }

    pub fn index(&self) -> Index {
        let mut index = self.repository.index().expect("open index");
        index.read(true).expect("reload fixture index");
        index
    }

    pub fn stage(&self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        let mut index = self.index();
        index.add_path(path).expect("stage fixture file");
        index.write().expect("write fixture index");
    }

    pub fn remove_from_index(&self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        let mut index = self.index();
        index.remove_path(path).expect("remove fixture index entry");
        index.write().expect("write fixture index");
    }

    pub fn set_conflict(&self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        let mut index = self.index();
        let mut entry = index.get_path(path, 0).expect("read original fixture index entry");
        index.remove_path(path).expect("remove stage zero before writing conflict");
        for (stage, content) in [(1, b"base\n".as_slice()), (2, b"ours\n"), (3, b"theirs\n")] {
            entry.flags = (entry.flags & !0x3000) | (stage << 12);
            entry.id = self.repository.blob(content).expect("write conflict blob");
            index.add(&entry).expect("write conflict stage");
        }
        index.write().expect("write conflicted index");
    }

    pub fn commit(&self, message: impl AsRef<str>) -> Oid {
        let message = message.as_ref();
        let parent =
            self.repository.head().ok().map(|head| head.peel_to_commit().expect("read parent"));
        let parents: Vec<_> = parent.iter().map(git2::Commit::id).collect();
        self.commit_with_parents(Some("HEAD"), message, COMMIT_TIME, &parents)
    }

    pub fn commit_with_parents(
        &self,
        reference: Option<&str>,
        message: impl AsRef<str>,
        time: i64,
        parents: &[Oid],
    ) -> Oid {
        let message = message.as_ref();
        let mut index = self.index();
        let tree = self
            .repository
            .find_tree(index.write_tree().expect("write fixture tree"))
            .expect("read fixture tree");
        let parents: Vec<_> = parents
            .iter()
            .map(|id| self.repository.find_commit(*id).expect("read fixture parent"))
            .collect();
        let parents: Vec<_> = parents.iter().collect();
        let signature = Signature::new(AUTHOR, "arbor@example.invalid", &Time::new(time, 0))
            .expect("create fixed fixture signature");
        self.repository
            .commit(reference, &signature, &signature, message, &tree, &parents)
            .expect("write fixture commit")
    }

    pub fn worktree(&self) -> Worktree {
        Worktree::open(&self.root).expect("open fixture worktree")
    }

    pub fn snapshot(&self) -> RepositorySnapshot {
        self.worktree().into_snapshot().expect("read fixture snapshot")
    }

    pub fn change(&self, path: impl AsRef<Path>, group: ChangeGroup) -> FileChange {
        let path = path.as_ref();
        let snapshot = self.snapshot();
        snapshot
            .changes()
            .iter()
            .find(|file| file.path() == path && file.group() == group)
            .unwrap_or_else(|| panic!("missing {group:?} change for {path:?}: {snapshot:?}"))
            .clone()
    }
}

#[test]
fn discovers_the_worktree_from_a_subdirectory_but_open_does_not_search() {
    Fixture::with(|fixture| {
        fixture.write("nested/deeper/file", b"contents\n");
        let nested = fixture.root().join("nested/deeper");
        let worktree = Worktree::discover(&nested).expect("discover enclosing worktree");
        assert_eq!(worktree.root(), fixture.root());
        check_worktree(&nested).expect("validate enclosing worktree");
        assert!(
            matches!(Worktree::open(&nested), Err(RepositoryError::Git { action: "open repository", path, .. }) if path == nested)
        );
    });
}

#[test]
fn distinguishes_missing_repositories_and_bare_repositories() {
    Fixture::with(|fixture| {
        let missing = fixture.sibling("plain-directory");
        fs::create_dir(&missing).expect("create directory outside worktree");
        assert!(
            matches!(check_worktree(&missing), Err(RepositoryError::NotRepository(path)) if path == missing)
        );

        let bare = fixture.sibling("bare.git");
        let mut options = RepositoryInitOptions::new();
        options.external_template(false).bare(true);
        Repository::init_opts(&bare, &options).expect("initialize bare fixture");
        assert!(
            matches!(check_worktree(&bare), Err(RepositoryError::NoWorktree(path)) if path == bare)
        );
    });
}
