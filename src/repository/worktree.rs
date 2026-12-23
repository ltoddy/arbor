use std::collections::HashMap;
use std::path::{Path, PathBuf};

use git2::{
    Delta, Diff, DiffDelta, FileMode, Oid, Patch, Reference, Repository, RepositoryOpenFlags,
};

use crate::repository::diff_body;
use crate::repository::error::RepositoryError;

type DiffBodySide = Option<Vec<u8>>;
type DiffBodySides = (DiffBodySide, DiffBodySide);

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

    fn diff_body_sides(&self, group: ChangeGroup, delta: &DiffDelta<'_>) -> Option<DiffBodySides> {
        if delta.flags().is_binary() {
            return None;
        }
        let old = self.diff_body_old(delta)?;
        let new = self.diff_body_new(group, delta)?;
        Some((old, new))
    }

    fn rewrite_display_patch(
        &self,
        patch: String,
        group: ChangeGroup,
        delta: &DiffDelta<'_>,
    ) -> String {
        let Some((old, new)) = self.diff_body_sides(group, delta) else {
            return patch;
        };
        diff_body::rewrite_display_patch(
            &patch,
            old.as_deref().unwrap_or_default(),
            new.as_deref().unwrap_or_default(),
            changes::DISPLAY_CONTEXT_LINES as usize,
        )
        .unwrap_or(patch)
    }

    fn diff_body_old(&self, delta: &DiffDelta<'_>) -> Option<DiffBodySide> {
        if matches!(delta.status(), Delta::Added | Delta::Untracked) {
            return Some(None);
        }
        Some(Some(self.blob_content(delta.old_file().id())?))
    }

    fn diff_body_new(&self, group: ChangeGroup, delta: &DiffDelta<'_>) -> Option<DiffBodySide> {
        if matches!(delta.status(), Delta::Deleted) {
            return Some(None);
        }
        if group == ChangeGroup::Unstaged
            && matches!(
                delta.new_file().mode(),
                FileMode::Blob | FileMode::BlobGroupWritable | FileMode::BlobExecutable
            )
            && let Some(path) = delta.new_file().path()
            && let Ok(content) = std::fs::read(self.root.join(path))
        {
            return Some(Some(content));
        }
        Some(Some(self.blob_content(delta.new_file().id())?))
    }

    fn blob_content(&self, id: Oid) -> Option<Vec<u8>> {
        self.repository.find_blob(id).ok().map(|blob| blob.content().to_vec())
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

pub fn collect_diff_stats(diff: &Diff<'_>) -> HashMap<PathBuf, LineStats> {
    let mut stats = HashMap::new();
    for (index, delta) in diff.deltas().enumerate() {
        let Some(path) = delta_path(&delta) else {
            continue;
        };
        let Ok(Some(patch)) = Patch::from_diff(diff, index) else {
            continue;
        };
        let Ok((_, additions, deletions)) = patch.line_stats() else {
            continue;
        };
        stats.insert(path.to_path_buf(), LineStats::new(additions, deletions));
    }
    stats
}
