use std::path::{Path, PathBuf};

use git2::{Commit, Delta, DiffDelta, Oid, Patch, Repository};
use gpui_kit::component::diff::DiffFile;

use crate::repository::history::detail::{commit_author, commit_diff, decode_patch_path_bytes};
use crate::repository::history::read::{read_commits_and_refs, read_worktrees};
use crate::repository::{BranchKind, RepositoryError, delta_path, discover_worktree};

#[derive(Clone, Debug)]
pub struct History {
    commits: Vec<CommitEntry>,
    refs: Vec<RefEntry>,
    worktrees: Vec<WorktreeEntry>,
}

impl History {
    pub fn read(root: impl AsRef<Path>) -> Result<Self, RepositoryError> {
        let (repository, root) = discover_worktree(root)?;
        let (commits, refs) = read_commits_and_refs(&repository)
            .map_err(|source| RepositoryError::git("read history", &root, source))?;
        let worktrees = read_worktrees(&repository)
            .map_err(|source| RepositoryError::git("list worktrees", &root, source))?;
        Ok(Self { commits, refs, worktrees })
    }

    pub fn commits(&self) -> &[CommitEntry] {
        &self.commits
    }

    pub fn refs(&self) -> &[RefEntry] {
        &self.refs
    }

    pub fn worktrees(&self) -> &[WorktreeEntry] {
        &self.worktrees
    }
}

#[derive(Clone, Debug)]
pub struct CommitEntry {
    id: Oid,
    summary: String,
    author: String,
    time: i64,
    parents: Vec<Oid>,
}

impl CommitEntry {
    pub fn from_commit(commit: &Commit<'_>) -> Self {
        Self {
            id: commit.id(),
            summary: String::from_utf8_lossy(commit.summary_bytes().unwrap_or_default())
                .into_owned(),
            author: commit_author(commit),
            time: commit.time().seconds(),
            parents: commit.parent_ids().collect(),
        }
    }

    pub fn id(&self) -> Oid {
        self.id
    }

    pub fn summary(&self) -> &str {
        &self.summary
    }

    pub fn author(&self) -> &str {
        &self.author
    }

    pub fn time(&self) -> i64 {
        self.time
    }

    pub fn parents(&self) -> &[Oid] {
        &self.parents
    }
}

#[derive(Clone, Debug)]
pub struct RefEntry {
    name: String,
    id: Oid,
    kind: &'static str,
}

impl RefEntry {
    pub fn new(name: &[u8], id: Oid, kind: &'static str) -> Self {
        Self { name: String::from_utf8_lossy(name).into_owned(), id, kind }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn id(&self) -> Oid {
        self.id
    }

    pub fn kind(&self) -> &'static str {
        self.kind
    }
}

#[derive(Clone, Debug)]
pub struct WorktreeEntry {
    path: PathBuf,
    branch: BranchKind,
}

impl WorktreeEntry {
    pub fn from_repository(repository: &Repository) -> Option<Self> {
        let path = repository.workdir()?.to_owned();
        let branch = match repository.find_reference("HEAD") {
            Ok(head) => BranchKind::from_head(&head),
            Err(_) => BranchKind::Unknown,
        };
        Some(Self { path, branch })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn branch(&self) -> &BranchKind {
        &self.branch
    }
}

#[derive(Clone, Debug)]
pub struct CommitDetails {
    message: String,
    author: String,
    time: i64,
    files: Vec<CommitFile>,
}

impl CommitDetails {
    pub fn read(root: impl AsRef<Path>, id: Oid) -> Result<Self, RepositoryError> {
        let (repository, root) = discover_worktree(root)?;
        let commit = repository
            .find_commit(id)
            .map_err(|source| RepositoryError::git("read commit", &root, source))?;
        let diff = commit_diff(&repository, &commit, None)
            .map_err(|source| RepositoryError::git("read commit changes", &root, source))?;
        let files = diff.deltas().filter_map(CommitFile::from_delta).collect();
        Ok(Self {
            message: String::from_utf8_lossy(commit.message_bytes()).into_owned(),
            author: commit_author(&commit),
            time: commit.time().seconds(),
            files,
        })
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn author(&self) -> &str {
        &self.author
    }

    pub fn time(&self) -> i64 {
        self.time
    }

    pub fn files(&self) -> &[CommitFile] {
        &self.files
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitFile {
    path: PathBuf,
    previous_path: Option<PathBuf>,
    status: Delta,
}

impl CommitFile {
    fn from_delta(delta: DiffDelta<'_>) -> Option<Self> {
        let status = delta.status();
        let previous_path = match status {
            Delta::Renamed | Delta::Copied => Some(delta.old_file().path()?.to_owned()),
            _ => None,
        };
        Some(Self { path: delta_path(&delta)?.to_owned(), previous_path, status })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn previous_path(&self) -> Option<&Path> {
        self.previous_path.as_deref()
    }

    pub fn status_label(&self) -> &'static str {
        match self.status {
            Delta::Added => "Added",
            Delta::Deleted => "Deleted",
            Delta::Modified => "Modified",
            Delta::Renamed => "Renamed",
            Delta::Copied => "Copied",
            Delta::Typechange => "Type",
            Delta::Untracked => "Untracked",
            Delta::Unreadable => "Unreadable",
            Delta::Conflicted => "Conflict",
            Delta::Ignored => "Ignored",
            Delta::Unmodified => "Unmodified",
        }
    }

    pub fn read_diff(
        &self,
        root: impl AsRef<Path>,
        id: Oid,
    ) -> Result<Vec<DiffFile>, RepositoryError> {
        let (repository, root) = discover_worktree(root)?;
        let file = root.join(self.path());
        let commit = repository
            .find_commit(id)
            .map_err(|source| RepositoryError::git("read commit", &root, source))?;
        let diff = commit_diff(&repository, &commit, Some(self))
            .map_err(|source| RepositoryError::git("read commit diff", &file, source))?;
        let Some(ix) = diff.deltas().position(|delta| {
            delta.status() == self.status
                && delta_path(&delta) == Some(self.path())
                && self
                    .previous_path()
                    .is_none_or(|previous| delta.old_file().path() == Some(previous))
        }) else {
            return Ok(Vec::new());
        };
        let Some(mut patch) = Patch::from_diff(&diff, ix)
            .map_err(|source| RepositoryError::git("build patch", &file, source))?
        else {
            return Ok(Vec::new());
        };
        if self.status == Delta::Typechange && patch.num_hunks() == 0 {
            return Ok(Vec::new());
        }
        let buffer =
            patch.to_buf().map_err(|source| RepositoryError::git("format patch", &file, source))?;
        let display_bytes;
        let bytes = if self.path().to_str().is_none()
            || self.previous_path().is_some_and(|path| path.to_str().is_none())
        {
            display_bytes = decode_patch_path_bytes(&buffer);
            &display_bytes[..]
        } else {
            &buffer[..]
        };
        DiffFile::parse(&String::from_utf8_lossy(bytes))
            .map_err(|source| RepositoryError::patch(&file, source))
    }
}
