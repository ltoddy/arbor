use std::path::PathBuf;

use git2::Oid;

use crate::repository::CommitFile;

#[derive(Debug)]
pub enum HistoryEvent {
    OpenWorktree(PathBuf),
    OpenDiff(Oid, CommitFile),
}

impl HistoryEvent {
    pub fn open_worktree(path: PathBuf) -> Self {
        Self::OpenWorktree(path)
    }

    pub fn open_diff(id: Oid, file: CommitFile) -> Self {
        Self::OpenDiff(id, file)
    }
}
