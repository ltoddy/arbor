use std::fs;
use std::path::Path;

use git2::{Config, Oid, Repository, RepositoryInitOptions, Signature, Time};
use tempfile::TempDir;

use crate::repository::Worktree;

pub struct TestWorktree {
    repository: Repository,
    directory: TempDir,
}

impl TestWorktree {
    pub fn new(branch: impl AsRef<str>) -> Self {
        let branch = branch.as_ref();
        let directory = tempfile::tempdir().expect("create temporary worktree");
        let mut options = RepositoryInitOptions::new();
        options.external_template(false).initial_head(branch).expect("set fixture branch");
        let repository =
            Repository::init_opts(directory.path(), &options).expect("initialize fixture worktree");
        let mut config = Config::open(&repository.path().join("config"))
            .expect("open repository-local configuration");
        config.set_bool("core.autocrlf", false).expect("disable line-ending conversion");
        for (key, filename) in
            [("core.excludesFile", "test-excludes"), ("core.attributesFile", "test-attributes")]
        {
            let path = repository.path().join(filename);
            fs::write(&path, b"").expect("create empty fixture path rules");
            config
                .set_str(key, path.to_str().expect("encode fixture config path"))
                .expect("set isolated fixture path rules");
        }
        Self { repository, directory }
    }

    pub fn repository(&self) -> &Repository {
        &self.repository
    }

    pub fn worktree(&self) -> Worktree {
        Worktree::open(self.directory.path()).expect("open fixture worktree")
    }

    pub fn write(&self, path: impl AsRef<Path>, contents: &[u8]) {
        let path = path.as_ref();
        let path = self.directory.path().join(path);
        fs::create_dir_all(path.parent().expect("fixture file has a parent"))
            .expect("create fixture file parent");
        fs::write(path, contents).expect("write fixture file");
    }

    pub fn stage(&self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        let mut index = self.repository.index().expect("open fixture index");
        index.add_path(path).expect("stage fixture file");
        index.write().expect("save fixture index");
    }

    pub fn unstage(&self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        let mut index = self.repository.index().expect("open fixture index");
        index.remove_path(path).expect("remove fixture file from the index");
        index.write().expect("save fixture index");
    }

    pub fn commit(
        &self,
        reference: Option<&str>,
        message: impl AsRef<str>,
        parents: &[Oid],
    ) -> Oid {
        let message = message.as_ref();
        let mut index = self.repository.index().expect("open fixture index");
        let tree = self
            .repository
            .find_tree(index.write_tree().expect("write fixture tree"))
            .expect("read fixture tree");
        let parents: Vec<_> = parents
            .iter()
            .map(|id| self.repository.find_commit(*id).expect("read fixture parent"))
            .collect();
        let parents: Vec<_> = parents.iter().collect();
        let author =
            Signature::new("Zoë Tester", "arbor@example.invalid", &Time::new(1_700_000_000, 0))
                .expect("create fixed fixture signature");
        self.repository
            .commit(reference, &author, &author, message, &tree, &parents)
            .expect("write fixture commit")
    }
}
