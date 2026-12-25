use std::path::{Path, PathBuf};

use git2::{
    Delta, Diff, DiffDelta, ErrorCode, Patch, Reference, Repository, RepositoryOpenFlags,
    StatusOptions, Statuses,
};
use gpui_kit::component::diff::DiffParseError;
use thiserror::Error;

mod diff_bundle;
mod history;
mod image_diff;
mod snapshot;
mod watcher;

pub use self::diff_bundle::{DISPLAY_CONTEXT_LINES, DiffBundle, DiffExtent, FileDiff, FullDiff};
pub use self::history::{CommitDetails, CommitEntry, CommitFile, History, RefEntry, WorktreeEntry};
pub use self::image_diff::{ImageDiff, ImageSide};
pub use self::snapshot::{ChangeGroup, FileChange, RepositorySnapshot};
pub use self::watcher::{RepositoryWatch, WatchChanges};

const PATCH_CONTEXT_LINES: u32 = 3;

pub struct Worktree {
    repository: Repository,
    root: PathBuf,
}

impl Worktree {
    fn new(repository: Repository, root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self { repository, root }
    }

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
        let path = path.as_ref();
        let mut path = absolute_path(path)?;
        let repository =
            Repository::open_ext(&path, RepositoryOpenFlags::CROSS_FS, [] as [&Path; 0])
                .map_err(|source| RepositoryError::discovery(std::mem::take(&mut path), source))?;
        let root =
            repository.workdir().ok_or_else(|| RepositoryError::no_worktree(path))?.to_owned();
        Ok(Self::new(repository, root))
    }

    pub fn open(root: impl AsRef<Path>) -> Result<Self, RepositoryError> {
        let root = root.as_ref();
        let mut root = absolute_path(root)?;
        let repository =
            Repository::open_ext(&root, RepositoryOpenFlags::NO_SEARCH, [] as [&Path; 0]).map_err(
                |source| RepositoryError::git("open repository", std::mem::take(&mut root), source),
            )?;
        let workdir = repository.workdir().ok_or_else(|| RepositoryError::no_worktree(&root))?;
        if workdir
            .canonicalize()
            .ok()
            .zip(root.canonicalize().ok())
            .is_none_or(|(actual, requested)| actual != requested)
        {
            return Err(RepositoryError::NotRepository(root));
        }
        Ok(Self::new(repository, root))
    }
}

pub fn check_worktree(path: impl AsRef<Path>) -> Result<(), RepositoryError> {
    let path = path.as_ref();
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

    fn plus(self, other: Self) -> Self {
        Self::new(self.additions + other.additions, self.deletions + other.deletions)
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

impl Worktree {
    fn diff_line_totals(
        &self,
        diffs: &[&Diff<'_>],
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Option<LineStats>, RepositoryError> {
        let deltas = diffs.iter().flat_map(|&diff| {
            diff.deltas().enumerate().map(move |(index, delta)| (diff, index, delta))
        });
        let mut totals = LineStats::default();
        for (diff, index, delta) in deltas {
            if cancelled() {
                return Ok(None);
            }
            let error_path = || {
                delta_path(&delta).map_or_else(|| self.root.clone(), |path| self.root.join(path))
            };
            match delta.status() {
                Delta::Conflicted => return Err(RepositoryError::conflict(error_path())),
                Delta::Unreadable => return Err(RepositoryError::unreadable(error_path())),
                Delta::Unmodified | Delta::Ignored => continue,
                _ => {},
            }
            let patch = Patch::from_diff(diff, index).map_err(|source| {
                RepositoryError::git("count changed lines", error_path(), source)
            })?;
            if let Some(patch) = patch {
                let (_, additions, deletions) = patch.line_stats().map_err(|source| {
                    RepositoryError::git("count changed lines", error_path(), source)
                })?;
                totals = totals.plus(LineStats::new(additions, deletions));
            }
        }
        Ok((!cancelled()).then_some(totals))
    }
}

#[derive(Debug, Error)]
pub enum RepositoryError {
    #[error("cannot resolve path '{path}': {source}")]
    Absolute {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot {action} at '{path}': {source}")]
    Git {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: git2::Error,
    },
    #[error("'{0}' is not in a Git repository")]
    NotRepository(PathBuf),
    #[error("'{0}' has no Git working tree")]
    NoWorktree(PathBuf),
    #[error("'{0}' has unresolved merge conflicts and cannot be shown as a two-way diff")]
    Conflict(PathBuf),
    #[error("cannot read '{0}' from the working tree")]
    Unreadable(PathBuf),
    #[error("cannot parse the patch for '{path}': {source}")]
    Patch {
        path: PathBuf,
        #[source]
        source: DiffParseError,
    },
}

impl RepositoryError {
    fn discovery(path: impl Into<PathBuf>, source: git2::Error) -> Self {
        let path = path.into();
        if source.code() == ErrorCode::NotFound {
            Self::NotRepository(path)
        } else {
            Self::git("discover repository", path, source)
        }
    }

    fn absolute(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        let path = path.into();
        Self::Absolute { path, source }
    }

    fn git(action: &'static str, path: impl Into<PathBuf>, source: git2::Error) -> Self {
        let path = path.into();
        Self::Git { action, path, source }
    }

    fn no_worktree(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        Self::NoWorktree(path)
    }

    fn conflict(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        Self::Conflict(path)
    }

    fn unreadable(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        Self::Unreadable(path)
    }

    fn patch(path: impl Into<PathBuf>, source: DiffParseError) -> Self {
        let path = path.into();
        Self::Patch { path, source }
    }
}
