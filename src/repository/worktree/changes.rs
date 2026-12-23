use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};

use git2::{Delta, Diff, DiffDelta, DiffFindOptions, DiffOptions, ErrorCode, Patch, StatusOptions};
use gpui_kit::component::diff::DiffFile;

use crate::repository::error::RepositoryError;
use crate::repository::worktree::{BranchKind, Worktree, delta_path, status_label};

#[derive(Debug, PartialEq, Eq)]
pub struct RepositorySnapshot {
    root: PathBuf,
    branch: BranchKind,
    has_commit: bool,
    changes: Vec<FileChange>,
}

impl RepositorySnapshot {
    fn new(root: PathBuf, branch: BranchKind, has_commit: bool, changes: Vec<FileChange>) -> Self {
        Self { root, branch, has_commit, changes }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn branch(&self) -> &BranchKind {
        &self.branch
    }

    pub fn has_commit(&self) -> bool {
        self.has_commit
    }

    pub fn changes(&self) -> &[FileChange] {
        &self.changes
    }
}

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
    fn from_delta(group: ChangeGroup, delta: &DiffDelta<'_>) -> Option<Self> {
        let status = delta.status();
        if matches!(status, Delta::Unmodified | Delta::Ignored) {
            return None;
        }
        let previous_path = match status {
            Delta::Renamed => Some(delta.old_file().path()?.to_owned()),
            _ => None,
        };
        Some(Self { path: delta_path(delta)?.to_owned(), group, status, previous_path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn group(&self) -> ChangeGroup {
        self.group
    }

    pub fn status(&self) -> Delta {
        self.status
    }

    pub fn status_label(&self) -> &'static str {
        status_label(self.status)
    }

    pub fn is_includable(&self) -> bool {
        !matches!(self.status, Delta::Conflicted | Delta::Unreadable)
    }

    pub fn previous_path(&self) -> Option<&Path> {
        self.previous_path.as_deref()
    }
}

impl Worktree {
    pub fn into_snapshot(self) -> Result<RepositorySnapshot, RepositoryError> {
        let head = self
            .repository
            .find_reference("HEAD")
            .map_err(|source| RepositoryError::git("read HEAD", &self.root, source))?;
        let branch = BranchKind::from_head(&head);

        let mut options = StatusOptions::new();
        options
            .update_index(false)
            .include_untracked(true)
            .include_unreadable(true)
            .recurse_untracked_dirs(true)
            .renames_head_to_index(true)
            .renames_index_to_workdir(true);
        let statuses = self
            .repository
            .statuses(Some(&mut options))
            .map_err(|source| RepositoryError::git("read status", &self.root, source))?;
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
                        .and_then(|delta| FileChange::from_delta(ChangeGroup::Unstaged, &delta)),
                );
                continue;
            }
            changes.extend(
                staged.and_then(|delta| FileChange::from_delta(ChangeGroup::Staged, &delta)),
            );
            changes.extend(
                unstaged.and_then(|delta| FileChange::from_delta(ChangeGroup::Unstaged, &delta)),
            );
        }
        changes.sort_unstable_by(|a, b| {
            a.group().cmp(&b.group()).then_with(|| a.path().cmp(b.path()))
        });
        let has_commit = head.resolve().is_ok();
        Ok(RepositorySnapshot::new(self.root, branch, has_commit, changes))
    }

    pub fn change_diff(
        &self,
        change: &FileChange,
    ) -> Result<(Vec<DiffFile>, u64), RepositoryError> {
        let error_path = || self.root.join(change.path());
        check_diff_status(change.status, error_path)?;
        let diff = self
            .diff_change(change)
            .map_err(|source| RepositoryError::git("read diff", error_path(), source))?;
        let mut files = Vec::new();
        let mut fingerprint = DefaultHasher::new();
        for (ix, delta) in diff.deltas().enumerate() {
            if delta_path(&delta) != Some(change.path()) {
                continue;
            }
            let status = delta.status();
            check_diff_status(status, error_path)?;
            if let Some(previous_path) = change.previous_path()
                && (status != Delta::Renamed || delta.old_file().path() != Some(previous_path))
            {
                continue;
            }
            let Some(mut patch) = Patch::from_diff(&diff, ix)
                .map_err(|source| RepositoryError::git("build patch", error_path(), source))?
            else {
                continue;
            };
            if status == Delta::Typechange && patch.num_hunks() == 0 {
                continue;
            }
            let buffer = patch
                .to_buf()
                .map_err(|source| RepositoryError::git("format patch", error_path(), source))?;
            let patch = String::from_utf8_lossy(&buffer);
            patch.hash(&mut fingerprint);
            files.extend(
                DiffFile::parse(&patch)
                    .map_err(|source| RepositoryError::patch(error_path(), source))?,
            );
        }
        Ok((files, fingerprint.finish()))
    }

    fn diff_change(&self, change: &FileChange) -> Result<Diff<'_>, git2::Error> {
        let mut options = DiffOptions::new();
        options
            .update_index(false)
            .include_typechange(true)
            .disable_pathspec_match(true)
            .old_prefix("a/")?
            .new_prefix("b/")?
            .pathspec(change.path())?;
        if let Some(previous_path) = change.previous_path() {
            options.pathspec(previous_path)?;
        }
        let mut diff = match change.group() {
            ChangeGroup::Staged => {
                let tree = match self.repository.head() {
                    Ok(head) => Some(head.peel_to_tree()?),
                    Err(error) if error.code() == ErrorCode::UnbornBranch => None,
                    Err(error) => return Err(error),
                };
                self.repository.diff_tree_to_index(tree.as_ref(), None, Some(&mut options))?
            },
            ChangeGroup::Unstaged => {
                options
                    .recurse_untracked_dirs(true)
                    .show_untracked_content(true)
                    .include_unreadable(true);
                self.repository.diff_index_to_workdir(None, Some(&mut options))?
            },
        };
        if change.previous_path().is_some() {
            let mut find = DiffFindOptions::new();
            diff.find_similar(Some(find.renames(true).for_untracked(true)))?;
        }
        Ok(diff)
    }
}

fn check_diff_status(
    status: Delta,
    error_path: impl FnOnce() -> PathBuf,
) -> Result<(), RepositoryError> {
    match status {
        Delta::Conflicted => Err(RepositoryError::conflict(error_path())),
        Delta::Unreadable => Err(RepositoryError::unreadable(error_path())),
        _ => Ok(()),
    }
}
