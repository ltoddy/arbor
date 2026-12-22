use std::path::{Path, PathBuf};

use git2::{
    Commit, Delta, Diff, DiffDelta, DiffFindOptions, DiffOptions, ErrorCode, Oid, Patch,
    Repository, Sort,
};
use gpui_kit::component::diff::DiffFile;

use crate::repository::{RepositoryError, delta_path, discover_worktree};

const HISTORY_LIMIT: usize = 500;

#[derive(Clone, Debug)]
pub struct History {
    commits: Vec<CommitEntry>,
    refs: Vec<RefEntry>,
    worktrees: Vec<WorktreeEntry>,
}

impl History {
    pub fn read(root: &Path) -> Result<Self, RepositoryError> {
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
    fn from_commit(commit: &Commit<'_>) -> Self {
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
    fn new(name: &[u8], id: Oid, kind: &'static str) -> Self {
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

fn read_commits_and_refs(
    repository: &Repository,
) -> Result<(Vec<CommitEntry>, Vec<RefEntry>), git2::Error> {
    let mut walk = repository.revwalk()?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    let mut refs = Vec::new();
    match repository.head() {
        Ok(head) => {
            let id = head.peel_to_commit()?.id();
            walk.push(id)?;
            refs.push(RefEntry::new(b"HEAD", id, "HEAD"));
        },
        Err(error) if matches!(error.code(), ErrorCode::UnbornBranch | ErrorCode::NotFound) => {},
        Err(error) => return Err(error),
    }
    for reference in repository.references()? {
        let reference = reference?;
        let Ok(commit) = reference.peel_to_commit() else {
            continue;
        };
        let id = commit.id();
        walk.push(id)?;
        let name = reference.name_bytes();
        for (prefix, kind) in [
            (b"refs/heads/".as_slice(), "Local"),
            (b"refs/remotes/", "Remote"),
            (b"refs/tags/", "Tags"),
        ] {
            if let Some(name) = name.strip_prefix(prefix) {
                refs.push(RefEntry::new(name, id, kind));
                break;
            }
        }
    }
    refs.sort_unstable_by(|a, b| (a.kind(), a.name(), a.id()).cmp(&(b.kind(), b.name(), b.id())));
    let commits = walk
        .take(HISTORY_LIMIT)
        .map(|id| {
            let commit = repository.find_commit(id?)?;
            Ok(CommitEntry::from_commit(&commit))
        })
        .collect::<Result<Vec<_>, git2::Error>>()?;
    Ok((commits, refs))
}

#[derive(Clone, Debug)]
pub struct WorktreeEntry {
    path: PathBuf,
    branch: String,
}

impl WorktreeEntry {
    fn from_repository(repository: &Repository) -> Option<Self> {
        let path = repository.workdir()?.to_owned();
        let branch = match repository.find_reference("HEAD") {
            Ok(head) => match head.symbolic_target_bytes() {
                Some(target) => {
                    String::from_utf8_lossy(target.strip_prefix(b"refs/heads/").unwrap_or(target))
                        .into_owned()
                },
                None => head.target().map_or_else(
                    || "Detached HEAD".to_owned(),
                    |id| format!("Detached at {id:.7}"),
                ),
            },
            Err(_) => "Unknown HEAD".to_owned(),
        };
        Some(Self { path, branch })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn branch(&self) -> &str {
        &self.branch
    }
}

fn read_worktrees(repository: &Repository) -> Result<Vec<WorktreeEntry>, git2::Error> {
    let primary = if repository.is_worktree() {
        Repository::open(repository.commondir())
            .ok()
            .as_ref()
            .and_then(WorktreeEntry::from_repository)
    } else {
        WorktreeEntry::from_repository(repository)
    };

    let names = repository.worktrees()?;
    let mut linked = Vec::with_capacity(names.len());
    for name in names.iter_bytes() {
        if let Some(entry) =
            open_linked_worktree(repository, name).as_ref().and_then(WorktreeEntry::from_repository)
        {
            linked.push(entry);
        }
    }
    linked.sort_unstable_by(|a, b| a.path().cmp(b.path()));
    linked.dedup_by(|a, b| a.path() == b.path());
    Ok(primary.into_iter().chain(linked).collect())
}

fn open_linked_worktree(repository: &Repository, name: &[u8]) -> Option<Repository> {
    if let Ok(name) = str::from_utf8(name) {
        let worktree = repository.find_worktree(name).ok()?;
        let linked = Repository::open_from_worktree(&worktree).ok()?;
        return linked.is_worktree().then_some(linked);
    }

    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let admin = repository.commondir().join("worktrees").join(OsStr::from_bytes(name));
        let registered = Repository::open(admin).ok()?;
        let linked = Repository::open(registered.workdir()?).ok()?;
        (linked.path() == registered.path()).then_some(linked)
    }
    #[cfg(not(unix))]
    None
}

#[derive(Clone, Debug)]
pub struct CommitDetails {
    message: String,
    author: String,
    time: i64,
    files: Vec<CommitFile>,
}

impl CommitDetails {
    pub fn read(root: &Path, id: Oid) -> Result<Self, RepositoryError> {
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

    pub fn read_diff(&self, root: &Path, id: Oid) -> Result<Vec<DiffFile>, RepositoryError> {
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

fn commit_author(commit: &Commit<'_>) -> String {
    String::from_utf8_lossy(commit.author().name_bytes()).into_owned()
}

fn commit_diff<'repo>(
    repository: &'repo Repository,
    commit: &Commit<'repo>,
    file: Option<&CommitFile>,
) -> Result<Diff<'repo>, git2::Error> {
    let tree = commit.tree()?;
    let parent_tree =
        if commit.parent_count() == 0 { None } else { Some(commit.parent(0)?.tree()?) };
    let mut options = DiffOptions::new();
    options.include_typechange(true).old_prefix("a/")?.new_prefix("b/")?;
    if let Some(file) = file {
        options.disable_pathspec_match(true).pathspec(file.path())?;
        if let Some(previous) = file.previous_path() {
            options.pathspec(previous)?;
        }
    }
    let mut diff =
        repository.diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), Some(&mut options))?;
    if file.is_none_or(|file| file.previous_path().is_some()) {
        let mut find = DiffFindOptions::new();
        diff.find_similar(Some(find.renames(true)))?;
    }
    Ok(diff)
}

fn decode_patch_path_bytes(patch: &[u8]) -> Vec<u8> {
    let header_end =
        patch.windows(4).position(|bytes| bytes == b"\n@@ ").map_or(patch.len(), |ix| ix + 1);
    let (mut header, hunks) = patch.split_at(header_end);
    let mut decoded = Vec::with_capacity(patch.len());
    while let Some((&byte, rest)) = header.split_first() {
        header = rest;
        if byte == b'\\' {
            if let [a @ b'2'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', tail @ ..] = rest {
                decoded.push((*a - b'0') * 64 + (*b - b'0') * 8 + (*c - b'0'));
                header = tail;
                continue;
            }
            if let Some((&escaped, tail)) = rest.split_first() {
                decoded.extend([byte, escaped]);
                header = tail;
                continue;
            }
        }
        decoded.push(byte);
    }
    decoded.extend_from_slice(hunks);
    decoded
}
