use std::path::{Path, PathBuf};

use git2::{Delta, StatusOptions};

use crate::repository::branch::BranchKind;
use crate::repository::change::{ChangeGroup, FileChange};
use crate::repository::error::RepositoryError;
use crate::repository::worktree::discover_worktree;

#[derive(Debug)]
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

    pub fn read(path: impl AsRef<Path>) -> Result<Self, RepositoryError> {
        let (repository, root) = discover_worktree(path)?;
        let head = repository
            .find_reference("HEAD")
            .map_err(|source| RepositoryError::git("read HEAD", &root, source))?;
        let branch = BranchKind::from_head(&head);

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
        changes.sort_unstable_by(|a, b| {
            a.group().cmp(&b.group()).then_with(|| a.path().cmp(b.path()))
        });
        Ok(Self::new(root, branch, head.resolve().is_ok(), changes))
    }
}
