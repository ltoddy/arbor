use std::path::{Path, PathBuf};

use git2::{
    Commit, Delta, Diff, DiffDelta, DiffFindOptions, DiffOptions, ErrorCode, Oid, Patch,
    Repository, Sort,
};
use gpui_kit::component::diff::DiffFile;

use crate::repository::ChangeGroup;
use crate::repository::error::RepositoryError;
use crate::repository::worktree::changes::{
    DISPLAY_CONTEXT_LINES, DiffBundle, PATCH_CONTEXT_LINES,
};
use crate::repository::worktree::{BranchKind, LineStats, Worktree, delta_path, status_label};

const HISTORY_LIMIT: usize = 500;

#[derive(Clone, Debug)]
pub struct History {
    commits: Vec<CommitEntry>,
    refs: Vec<RefEntry>,
    worktrees: Vec<WorktreeEntry>,
}

impl History {
    fn new(commits: Vec<CommitEntry>, refs: Vec<RefEntry>, worktrees: Vec<WorktreeEntry>) -> Self {
        Self { commits, refs, worktrees }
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

#[derive(Clone, Debug)]
pub struct WorktreeEntry {
    path: PathBuf,
    branch: BranchKind,
}

impl WorktreeEntry {
    fn from_repository(repository: &Repository) -> Option<Self> {
        let path = repository.workdir()?.to_owned();
        let branch = match repository.find_reference("HEAD") {
            Ok(head) => BranchKind::from_head(&head),
            Err(_) => BranchKind::unknown(),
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
    fn from_commit(commit: &Commit<'_>, files: Vec<CommitFile>) -> Self {
        Self {
            message: String::from_utf8_lossy(commit.message_bytes()).into_owned(),
            author: commit_author(commit),
            time: commit.time().seconds(),
            files,
        }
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
    stats: LineStats,
}

impl CommitFile {
    fn from_delta(delta: &DiffDelta<'_>, stats: LineStats) -> Option<Self> {
        let status = delta.status();
        let previous_path = match status {
            Delta::Renamed | Delta::Copied => Some(delta.old_file().path()?.to_owned()),
            _ => None,
        };
        Some(Self { path: delta_path(delta)?.to_owned(), previous_path, status, stats })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn previous_path(&self) -> Option<&Path> {
        self.previous_path.as_deref()
    }

    pub fn status(&self) -> Delta {
        self.status
    }

    pub fn stats(&self) -> LineStats {
        self.stats
    }

    pub fn status_label(&self) -> &'static str {
        status_label(self.status)
    }
}

impl Worktree {
    pub fn history(&self) -> Result<History, RepositoryError> {
        let (commits, refs) = self
            .read_commits_and_refs()
            .map_err(|source| RepositoryError::git("read history", &self.root, source))?;
        let worktrees = self
            .read_worktrees()
            .map_err(|source| RepositoryError::git("list worktrees", &self.root, source))?;
        Ok(History::new(commits, refs, worktrees))
    }

    pub fn commit_details(&self, id: Oid) -> Result<CommitDetails, RepositoryError> {
        let commit = self.find_commit(id)?;
        let diff = self
            .commit_diff(&commit, None, PATCH_CONTEXT_LINES)
            .map_err(|source| RepositoryError::git("read commit changes", &self.root, source))?;
        let mut files = Vec::new();
        for (index, delta) in diff.deltas().enumerate() {
            let stats = Patch::from_diff(&diff, index)
                .ok()
                .flatten()
                .and_then(|patch| patch.line_stats().ok())
                .map(|(_, additions, deletions)| LineStats::new(additions, deletions))
                .unwrap_or_default();
            if let Some(file) = CommitFile::from_delta(&delta, stats) {
                files.push(file);
            }
        }
        Ok(CommitDetails::from_commit(&commit, files))
    }

    pub fn commit_file_diff_bundle(
        &self,
        id: Oid,
        entry: &CommitFile,
    ) -> Result<DiffBundle, RepositoryError> {
        let error_path = || self.root.join(entry.path());
        let commit = self.find_commit(id)?;
        let operation_diff = self
            .commit_diff(&commit, Some(entry), PATCH_CONTEXT_LINES)
            .map_err(|source| RepositoryError::git("read commit diff", error_path(), source))?;
        let display_diff =
            self.commit_diff(&commit, Some(entry), DISPLAY_CONTEXT_LINES).map_err(|source| {
                RepositoryError::git("read full commit diff", error_path(), source)
            })?;
        let Some(ix) = operation_diff.deltas().position(|delta| {
            delta.status() == entry.status
                && delta_path(&delta) == Some(entry.path())
                && entry
                    .previous_path()
                    .is_none_or(|previous| delta.old_file().path() == Some(previous))
        }) else {
            return Ok(DiffBundle::new(Vec::new(), String::new(), String::new(), None));
        };
        let Some(mut operation_patch) = Patch::from_diff(&operation_diff, ix)
            .map_err(|source| RepositoryError::git("build patch", error_path(), source))?
        else {
            return Ok(DiffBundle::new(Vec::new(), String::new(), String::new(), None));
        };
        if entry.status == Delta::Typechange && operation_patch.num_hunks() == 0 {
            return Ok(DiffBundle::new(Vec::new(), String::new(), String::new(), None));
        }
        let operation_buffer = operation_patch
            .to_buf()
            .map_err(|source| RepositoryError::git("format patch", error_path(), source))?;
        let operation_text = patch_text(&operation_buffer, entry);

        let Some(mut display_patch) = Patch::from_diff(&display_diff, ix)
            .map_err(|source| RepositoryError::git("build full patch", error_path(), source))?
        else {
            return Ok(DiffBundle::new(Vec::new(), String::new(), operation_text, None));
        };
        let display_buffer = display_patch
            .to_buf()
            .map_err(|source| RepositoryError::git("format full patch", error_path(), source))?;
        let display_text = patch_text(&display_buffer, entry);
        let display_text = match display_diff.deltas().nth(ix) {
            Some(delta) => self.rewrite_display_patch(display_text, ChangeGroup::Staged, &delta),
            None => display_text,
        };
        let files = DiffFile::parse(&display_text)
            .map_err(|source| RepositoryError::patch(error_path(), source))?;
        Ok(DiffBundle::new(files, display_text, operation_text, None))
    }

    fn find_commit(&self, id: Oid) -> Result<Commit<'_>, RepositoryError> {
        self.repository
            .find_commit(id)
            .map_err(|source| RepositoryError::git("read commit", &self.root, source))
    }

    fn commit_diff(
        &self,
        commit: &Commit<'_>,
        file: Option<&CommitFile>,
        context_lines: u32,
    ) -> Result<Diff<'_>, git2::Error> {
        let tree = commit.tree()?;
        let parent_tree =
            if commit.parent_count() == 0 { None } else { Some(commit.parent(0)?.tree()?) };
        let mut options = DiffOptions::new();
        options
            .context_lines(context_lines)
            .include_typechange(true)
            .old_prefix("a/")?
            .new_prefix("b/")?;
        if let Some(file) = file {
            options.disable_pathspec_match(true).pathspec(file.path())?;
            if let Some(previous) = file.previous_path() {
                options.pathspec(previous)?;
            }
        }
        let mut diff = self.repository.diff_tree_to_tree(
            parent_tree.as_ref(),
            Some(&tree),
            Some(&mut options),
        )?;
        if file.is_none_or(|file| file.previous_path().is_some()) {
            let mut find = DiffFindOptions::new();
            diff.find_similar(Some(find.renames(true)))?;
        }
        Ok(diff)
    }

    fn read_commits_and_refs(&self) -> Result<(Vec<CommitEntry>, Vec<RefEntry>), git2::Error> {
        let repository = &self.repository;
        let mut walk = repository.revwalk()?;
        walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
        let mut refs = Vec::new();
        match repository.head() {
            Ok(head) => {
                let id = head.peel_to_commit()?.id();
                walk.push(id)?;
                refs.push(RefEntry::new(b"HEAD", id, "HEAD"));
            },
            Err(error) if matches!(error.code(), ErrorCode::UnbornBranch | ErrorCode::NotFound) => {
            },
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
        refs.sort_unstable_by(|a, b| {
            (a.kind(), a.name(), a.id()).cmp(&(b.kind(), b.name(), b.id()))
        });
        let commits = walk
            .take(HISTORY_LIMIT)
            .map(|id| {
                let commit = repository.find_commit(id?)?;
                Ok(CommitEntry::from_commit(&commit))
            })
            .collect::<Result<Vec<_>, git2::Error>>()?;
        Ok((commits, refs))
    }

    fn read_worktrees(&self) -> Result<Vec<WorktreeEntry>, git2::Error> {
        let repository = &self.repository;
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
                self.open_linked_worktree(name).as_ref().and_then(WorktreeEntry::from_repository)
            {
                linked.push(entry);
            }
        }
        linked.sort_unstable_by(|a, b| a.path().cmp(b.path()));
        linked.dedup_by(|a, b| a.path() == b.path());
        Ok(primary.into_iter().chain(linked).collect())
    }

    fn open_linked_worktree(&self, name: &[u8]) -> Option<Repository> {
        if let Ok(name) = str::from_utf8(name) {
            let worktree = self.repository.find_worktree(name).ok()?;
            let linked = Repository::open_from_worktree(&worktree).ok()?;
            return linked.is_worktree().then_some(linked);
        }

        #[cfg(unix)]
        {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt;

            let admin = self.repository.commondir().join("worktrees").join(OsStr::from_bytes(name));
            let registered = Repository::open(admin).ok()?;
            let linked = Repository::open(registered.workdir()?).ok()?;
            (linked.path() == registered.path()).then_some(linked)
        }
        #[cfg(not(unix))]
        None
    }
}

fn commit_author(commit: &Commit<'_>) -> String {
    String::from_utf8_lossy(commit.author().name_bytes()).into_owned()
}

fn patch_text(buffer: &[u8], entry: &CommitFile) -> String {
    let decoded;
    let bytes = if entry.path().to_str().is_none()
        || entry.previous_path().is_some_and(|path| path.to_str().is_none())
    {
        decoded = decode_patch_path_bytes(buffer);
        &decoded[..]
    } else {
        buffer
    };
    String::from_utf8_lossy(bytes).into_owned()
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
