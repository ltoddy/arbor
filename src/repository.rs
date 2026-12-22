mod commands;
mod history;

use std::path::{self, Path, PathBuf};

use git2::{
    Delta, Diff, DiffDelta, DiffFindOptions, DiffOptions, ErrorCode, Patch, Repository,
    RepositoryOpenFlags, StatusOptions,
};
use gpui_kit::component::diff::{DiffFile, DiffParseError};
use thiserror::Error;

pub use self::commands::{
    CommandError, CommitMode, Upstream, commit, push, set_included, upstream, validate_upstream,
};
pub use self::history::{CommitDetails, CommitEntry, CommitFile, History, RefEntry, WorktreeEntry};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChangeGroup {
    Staged,
    Unstaged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    path: PathBuf,
    group: ChangeGroup,
    status: Delta,
    previous_path: Option<PathBuf>,
}

impl FileChange {
    fn from_delta(group: ChangeGroup, delta: DiffDelta<'_>) -> Option<Self> {
        let status = delta.status();
        if matches!(status, Delta::Unmodified | Delta::Ignored) {
            return None;
        }
        let previous_path = match status {
            Delta::Renamed => Some(delta.old_file().path()?.to_owned()),
            _ => None,
        };
        Some(Self { path: delta_path(&delta)?.to_owned(), group, status, previous_path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn group(&self) -> ChangeGroup {
        self.group
    }

    pub fn status_label(&self) -> &'static str {
        match self.status {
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

    pub fn is_includable(&self) -> bool {
        !matches!(self.status, Delta::Conflicted | Delta::Unreadable)
    }

    pub fn previous_path(&self) -> Option<&Path> {
        self.previous_path.as_deref()
    }

    pub fn read_diff(&self, root: &Path) -> Result<Vec<DiffFile>, RepositoryError> {
        let root = absolute_path(root)?;
        let file = root.join(self.path());
        Self::check_diff_status(self.status, &file)?;
        let repository =
            Repository::open_ext(&root, RepositoryOpenFlags::NO_SEARCH, [] as [&Path; 0])
                .map_err(|source| RepositoryError::git("open repository", &root, source))?;
        let diff = self
            .diff(&repository)
            .map_err(|source| RepositoryError::git("read diff", &file, source))?;
        let mut files = Vec::new();
        for (ix, delta) in diff.deltas().enumerate() {
            if delta_path(&delta) != Some(self.path()) {
                continue;
            }
            let status = delta.status();
            Self::check_diff_status(status, &file)?;
            if let Some(previous_path) = self.previous_path()
                && (status != Delta::Renamed || delta.old_file().path() != Some(previous_path))
            {
                continue;
            }
            let Some(mut patch) = Patch::from_diff(&diff, ix)
                .map_err(|source| RepositoryError::git("build patch", &file, source))?
            else {
                continue;
            };
            if status == Delta::Typechange && patch.num_hunks() == 0 {
                continue;
            }
            let buffer = patch
                .to_buf()
                .map_err(|source| RepositoryError::git("format patch", &file, source))?;
            files.extend(
                DiffFile::parse(&String::from_utf8_lossy(&buffer))
                    .map_err(|source| RepositoryError::patch(&file, source))?,
            );
        }
        Ok(files)
    }

    fn check_diff_status(status: Delta, file: &Path) -> Result<(), RepositoryError> {
        match status {
            Delta::Conflicted => Err(RepositoryError::conflict(file)),
            Delta::Unreadable => Err(RepositoryError::unreadable(file)),
            _ => Ok(()),
        }
    }

    fn diff<'repo>(&self, repository: &'repo Repository) -> Result<Diff<'repo>, git2::Error> {
        let mut options = DiffOptions::new();
        options
            .update_index(false)
            .include_typechange(true)
            .disable_pathspec_match(true)
            .old_prefix("a/")?
            .new_prefix("b/")?
            .pathspec(self.path())?;
        if let Some(previous_path) = self.previous_path() {
            options.pathspec(previous_path)?;
        }
        let mut diff = match self.group() {
            ChangeGroup::Staged => {
                let tree = match repository.head() {
                    Ok(head) => Some(head.peel_to_tree()?),
                    Err(error) if error.code() == ErrorCode::UnbornBranch => None,
                    Err(error) => return Err(error),
                };
                repository.diff_tree_to_index(tree.as_ref(), None, Some(&mut options))?
            },
            ChangeGroup::Unstaged => {
                options
                    .recurse_untracked_dirs(true)
                    .show_untracked_content(true)
                    .include_unreadable(true);
                repository.diff_index_to_workdir(None, Some(&mut options))?
            },
        };
        if self.previous_path().is_some() {
            let mut find = DiffFindOptions::new();
            diff.find_similar(Some(find.renames(true).for_untracked(true)))?;
        }
        Ok(diff)
    }
}

#[derive(Debug)]
pub struct RepositorySnapshot {
    root: PathBuf,
    branch: String,
    has_commit: bool,
    changes: Vec<FileChange>,
}

impl RepositorySnapshot {
    fn new(root: PathBuf, branch: String, has_commit: bool, changes: Vec<FileChange>) -> Self {
        Self { root, branch, has_commit, changes }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn branch(&self) -> &str {
        &self.branch
    }

    pub fn has_commit(&self) -> bool {
        self.has_commit
    }

    pub fn changes(&self) -> &[FileChange] {
        &self.changes
    }

    pub fn read(path: &Path) -> Result<Self, RepositoryError> {
        let (repository, root) = discover_worktree(path)?;
        let head = repository
            .find_reference("HEAD")
            .map_err(|source| RepositoryError::git("read HEAD", &root, source))?;
        let branch = match head.symbolic_target_bytes() {
            Some(target) => {
                String::from_utf8_lossy(target.strip_prefix(b"refs/heads/").unwrap_or(target))
                    .into_owned()
            },
            None => head.target().map_or_else(
                || "Detached HEAD".to_owned(),
                |commit| format!("Detached at {:.7}", commit.to_string()),
            ),
        };

        let mut options = StatusOptions::new();
        options
            .update_index(false)
            .include_untracked(true)
            .include_unreadable(true)
            .recurse_untracked_dirs(true)
            .renames_head_to_index(true)
            .renames_index_to_workdir(true);
        let statuses = repository
            .statuses(Some(&mut options))
            .map_err(|source| RepositoryError::git("read status", &root, source))?;
        let mut changes = Vec::with_capacity(statuses.len());
        for entry in statuses.iter() {
            let staged = entry.head_to_index();
            let unstaged = entry.index_to_workdir();
            if entry.status().is_conflicted() {
                changes.extend(
                    unstaged
                        .into_iter()
                        .chain(staged)
                        .find(|delta| delta.status() == Delta::Conflicted)
                        .and_then(|delta| FileChange::from_delta(ChangeGroup::Unstaged, delta)),
                );
                continue;
            }
            changes.extend(
                staged.and_then(|delta| FileChange::from_delta(ChangeGroup::Staged, delta)),
            );
            changes.extend(
                unstaged.and_then(|delta| FileChange::from_delta(ChangeGroup::Unstaged, delta)),
            );
        }
        changes.sort_unstable_by(|a, b| a.group.cmp(&b.group).then_with(|| a.path.cmp(&b.path)));
        Ok(Self::new(root, branch, head.resolve().is_ok(), changes))
    }
}

pub fn check_worktree(path: &Path) -> Result<(), RepositoryError> {
    discover_worktree(path).map(|_| ())
}

fn discover_worktree(path: &Path) -> Result<(Repository, PathBuf), RepositoryError> {
    let path = absolute_path(path)?;
    let repository = Repository::open_ext(&path, RepositoryOpenFlags::CROSS_FS, [] as [&Path; 0])
        .map_err(|source| RepositoryError::discovery(&path, source))?;
    let root = repository.workdir().ok_or_else(|| RepositoryError::no_worktree(&path))?.to_owned();
    Ok((repository, root))
}

fn absolute_path(path: &Path) -> Result<PathBuf, RepositoryError> {
    path::absolute(path).map_err(|source| RepositoryError::absolute(path, source))
}

fn delta_path<'a>(delta: &DiffDelta<'a>) -> Option<&'a Path> {
    match delta.status() {
        Delta::Deleted => delta.old_file().path(),
        _ => delta.new_file().path().or_else(|| delta.old_file().path()),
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
    fn discovery(path: &Path, source: git2::Error) -> Self {
        if source.code() == ErrorCode::NotFound {
            Self::NotRepository(path.to_owned())
        } else {
            Self::git("discover repository", path, source)
        }
    }

    fn absolute(path: &Path, source: std::io::Error) -> Self {
        Self::Absolute { path: path.to_owned(), source }
    }

    fn git(action: &'static str, path: &Path, source: git2::Error) -> Self {
        Self::Git { action, path: path.to_owned(), source }
    }

    fn no_worktree(path: &Path) -> Self {
        Self::NoWorktree(path.to_owned())
    }

    fn conflict(path: &Path) -> Self {
        Self::Conflict(path.to_owned())
    }

    fn unreadable(path: &Path) -> Self {
        Self::Unreadable(path.to_owned())
    }

    fn patch(path: &Path, source: DiffParseError) -> Self {
        Self::Patch { path: path.to_owned(), source }
    }
}
