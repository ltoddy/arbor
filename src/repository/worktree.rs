use std::path::{Path, PathBuf};

use git2::{Delta, DiffDelta, Reference, Repository, RepositoryOpenFlags};

use crate::repository::error::RepositoryError;

mod changes;
mod history;
mod watch;

pub use self::changes::{ChangeGroup, DiffBundle, FileChange, RepositorySnapshot};
pub use self::history::{CommitDetails, CommitEntry, CommitFile, History, RefEntry, WorktreeEntry};
pub use self::watch::{RepositoryWatch, WatchChanges};

pub struct Worktree {
    repository: Repository,
    root: PathBuf,
}

impl Worktree {
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn discover(path: impl AsRef<Path>) -> Result<Self, RepositoryError> {
        let mut path = absolute_path(path)?;
        let repository =
            Repository::open_ext(&path, RepositoryOpenFlags::CROSS_FS, [] as [&Path; 0])
                .map_err(|source| RepositoryError::discovery(std::mem::take(&mut path), source))?;
        let root =
            repository.workdir().ok_or_else(|| RepositoryError::no_worktree(path))?.to_owned();
        Ok(Self { repository, root })
    }

    pub fn open(root: impl AsRef<Path>) -> Result<Self, RepositoryError> {
        let mut root = absolute_path(root)?;
        let repository =
            Repository::open_ext(&root, RepositoryOpenFlags::NO_SEARCH, [] as [&Path; 0]).map_err(
                |source| RepositoryError::git("open repository", std::mem::take(&mut root), source),
            )?;
        Ok(Self { repository, root })
    }
}

pub fn check_worktree(path: impl AsRef<Path>) -> Result<(), RepositoryError> {
    Worktree::discover(path).map(|_| ())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchKind {
    Named(String),
    DetachedHead,
    DetachedAt(String),
    Unknown,
}

impl BranchKind {
    fn from_head(head: &Reference<'_>) -> Self {
        match head.symbolic_target_bytes() {
            Some(target) => Self::Named(
                String::from_utf8_lossy(target.strip_prefix(b"refs/heads/").unwrap_or(target))
                    .into_owned(),
            ),
            None => head.target().map_or(Self::DetachedHead, |id| {
                let id = id.to_string();
                Self::DetachedAt(id[..7].to_owned())
            }),
        }
    }

    fn unknown() -> Self {
        Self::Unknown
    }
}

fn absolute_path(path: impl AsRef<Path>) -> Result<PathBuf, RepositoryError> {
    let path = path.as_ref();
    std::path::absolute(path).map_err(|source| RepositoryError::absolute(path, source))
}

fn delta_path<'a>(delta: &DiffDelta<'a>) -> Option<&'a Path> {
    match delta.status() {
        Delta::Deleted => delta.old_file().path(),
        _ => delta.new_file().path().or_else(|| delta.old_file().path()),
    }
}

fn status_label(status: Delta) -> &'static str {
    match status {
        Delta::Added => "Added",
        Delta::Deleted => "Deleted",
        Delta::Modified => "Modified",
        Delta::Renamed => "Renamed",
        Delta::Copied => "Copied",
        Delta::Untracked => "Untracked",
        Delta::Typechange => "Type",
        Delta::Unreadable => "Unreadable",
        Delta::Conflicted => "Conflict",
        Delta::Ignored => "Ignored",
        Delta::Unmodified => "Unmodified",
    }
}
