use std::collections::HashMap;
use std::path::{Path, PathBuf};

use git2::{
    Buf, Delta, Diff, DiffDelta, Patch, Reference, Repository, RepositoryOpenFlags, StatusOptions,
    Statuses,
};

use crate::repository::error::RepositoryError;

mod changes;
mod history;
#[cfg(test)]
pub mod tests;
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

    pub fn branch(&self) -> Result<BranchKind, RepositoryError> {
        self.repository
            .find_reference("HEAD")
            .map(|head| BranchKind::from_head(&head))
            .map_err(|source| RepositoryError::git("read HEAD", &self.root, source))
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

pub fn change_statuses(repository: &Repository) -> Result<Statuses<'_>, git2::Error> {
    let mut options = StatusOptions::new();
    options
        .update_index(false)
        .include_untracked(true)
        .include_unreadable(true)
        .recurse_untracked_dirs(true)
        .renames_head_to_index(true)
        .renames_index_to_workdir(true);
    repository.statuses(Some(&mut options))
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

pub fn delta_path<'a>(delta: &DiffDelta<'a>) -> Option<&'a Path> {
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineStats {
    additions: usize,
    deletions: usize,
}

impl LineStats {
    pub fn new(additions: usize, deletions: usize) -> Self {
        Self { additions, deletions }
    }

    pub fn additions(self) -> usize {
        self.additions
    }

    pub fn deletions(self) -> usize {
        self.deletions
    }
}

pub fn status_letter(status: Delta) -> &'static str {
    match status {
        Delta::Added => "A",
        Delta::Deleted => "D",
        Delta::Modified => "M",
        Delta::Renamed => "R",
        Delta::Copied => "C",
        Delta::Typechange => "T",
        Delta::Untracked => "U",
        Delta::Conflicted => "!",
        Delta::Unreadable => "?",
        Delta::Ignored => "I",
        Delta::Unmodified => "·",
    }
}

fn collect_diff_stats(diff: &Diff<'_>) -> HashMap<PathBuf, LineStats> {
    let mut stats = HashMap::new();
    for (index, delta) in diff.deltas().enumerate() {
        let Some(path) = delta_path(&delta) else {
            continue;
        };
        if let Some(lines) = patch_line_stats(diff, index) {
            stats.insert(path.to_path_buf(), lines);
        }
    }
    stats
}

fn patch_line_stats(diff: &Diff<'_>, index: usize) -> Option<LineStats> {
    let patch = Patch::from_diff(diff, index).ok().flatten()?;
    let (_, additions, deletions) = patch.line_stats().ok()?;
    Some(LineStats::new(additions, deletions))
}

fn operation_patch_buffer(
    diff: &Diff<'_>,
    index: usize,
    status: Delta,
    error_path: impl Fn() -> PathBuf,
) -> Result<Option<Buf>, RepositoryError> {
    let Some(mut patch) = Patch::from_diff(diff, index)
        .map_err(|source| RepositoryError::git("build patch", error_path(), source))?
    else {
        return Ok(None);
    };
    if status == Delta::Typechange && patch.num_hunks() == 0 {
        return Ok(None);
    }
    patch
        .to_buf()
        .map(Some)
        .map_err(|source| RepositoryError::git("format patch", error_path(), source))
}

fn display_patch_buffer(
    diff: &Diff<'_>,
    index: usize,
    error_path: impl Fn() -> PathBuf,
) -> Result<Option<Buf>, RepositoryError> {
    let Some(mut patch) = Patch::from_diff(diff, index)
        .map_err(|source| RepositoryError::git("build full patch", error_path(), source))?
    else {
        return Ok(None);
    };
    patch
        .to_buf()
        .map(Some)
        .map_err(|source| RepositoryError::git("format full patch", error_path(), source))
}
