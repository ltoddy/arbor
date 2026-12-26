use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};
use std::thread;

use async_channel::{Receiver, Sender};
use git2::string_array::StringArray;
use git2::{
    Commit, Delta, Diff, DiffDelta, DiffFindOptions, DiffOptions, ErrorCode, Oid, Repository,
    Revwalk, Sort,
};

use crate::repository::change_diff::PATCH_CONTEXT_LINES;
use crate::repository::worktree::diff_bundle::{
    DISPLAY_CONTEXT_LINES, MAX_DIFF_FILE_BYTES, PatchSource,
};
use crate::repository::worktree::{
    BranchKind, DiffBundle, FileDiff, LineStats, RepositoryError, Worktree, delta_path,
    status_label,
};

const HISTORY_PAGE_SIZE: usize = 150;
const REMOTE_REF_PREFIX: &[u8] = b"refs/remotes/";
type PageResult = Result<HistoryPage, RepositoryError>;
type HistoryReply = Sender<PageResult>;

#[derive(Debug)]
pub struct History {
    requests: Sender<HistoryReply>,
    refs: Vec<RefEntry>,
    root: PathBuf,
    in_flight: Option<Receiver<PageResult>>,
    exhausted: bool,
}

impl History {
    fn new(requests: Sender<HistoryReply>, refs: Vec<RefEntry>, root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self { requests, refs, root, in_flight: None, exhausted: false }
    }

    pub fn refs(&self) -> &[RefEntry] {
        &self.refs
    }

    pub fn is_resumable(&self) -> bool {
        !self.requests.is_closed()
    }

    pub async fn next_page(&mut self) -> Result<(Vec<CommitEntry>, bool), RepositoryError> {
        if self.exhausted {
            return Ok((Vec::new(), false));
        }
        let receiver = match &self.in_flight {
            Some(receiver) => receiver,
            None => {
                let (reply, receiver) = async_channel::bounded(1);
                self.requests.try_send(reply).map_err(|_| self.closed_error())?;
                self.in_flight.insert(receiver)
            },
        };
        let received = receiver.recv().await;
        self.in_flight = None;
        let page = received.map_err(|_| self.closed_error())??;
        self.exhausted = !page.has_more;
        Ok((page.commits, page.has_more))
    }

    fn closed_error(&self) -> RepositoryError {
        RepositoryError::git(
            "read history",
            &self.root,
            git2::Error::from_str("history walk closed"),
        )
    }
}

struct HistoryPage {
    commits: Vec<CommitEntry>,
    has_more: bool,
}

impl HistoryPage {
    fn new(commits: Vec<CommitEntry>, has_more: bool) -> Self {
        Self { commits, has_more }
    }
}

fn serve_pages(worktree: &Worktree, mut walk: Revwalk<'_>, requests: Receiver<HistoryReply>) {
    let mut pending = Vec::with_capacity(HISTORY_PAGE_SIZE + 1);
    let mut exhausted = false;
    while let Ok(reply) = requests.recv_blocking() {
        if reply.is_closed() {
            break;
        }
        while !exhausted && pending.len() <= HISTORY_PAGE_SIZE {
            match walk.next() {
                Some(Ok(id)) => pending.push(id),
                Some(Err(source)) => {
                    requests.close();
                    let _ = reply.send_blocking(Err(RepositoryError::git(
                        "walk history",
                        &worktree.root,
                        source,
                    )));
                    return;
                },
                None => exhausted = true,
            }
        }
        let len = pending.len().min(HISTORY_PAGE_SIZE);
        let commits = pending[..len]
            .iter()
            .map(|&id| worktree.find_commit(id).map(|commit| CommitEntry::from_commit(&commit)))
            .collect::<Result<Vec<_>, _>>();
        let has_more = pending.len() > len;
        let result = commits.map(|commits| {
            pending.drain(..len);
            HistoryPage::new(commits, has_more)
        });
        let finished = result.is_ok() && !has_more;
        if reply.send_blocking(result).is_err() || finished {
            break;
        }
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefEntry {
    name: String,
    id: Oid,
    kind: &'static str,
    remote_name: Option<String>,
    current_branch: bool,
    remote_default: bool,
    detached_head: bool,
    remote_head_alias: bool,
}

impl RefEntry {
    fn new(name: &[u8], id: Oid, kind: &'static str) -> Self {
        Self {
            name: String::from_utf8_lossy(name).into_owned(),
            id,
            kind,
            remote_name: None,
            current_branch: false,
            remote_default: false,
            detached_head: false,
            remote_head_alias: false,
        }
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

    pub fn remote_name(&self) -> Option<&str> {
        self.remote_name.as_deref()
    }

    pub fn is_current_branch(&self) -> bool {
        self.current_branch
    }

    pub fn is_remote_default(&self) -> bool {
        self.remote_default
    }

    pub fn is_detached_head(&self) -> bool {
        self.detached_head
    }

    pub fn is_remote_head_alias(&self) -> bool {
        self.remote_head_alias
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
    author_email: String,
    time: i64,
    files: Vec<CommitFile>,
}

impl CommitDetails {
    fn from_diff(commit: &Commit<'_>, diff: &Diff<'_>) -> Self {
        Self {
            message: String::from_utf8_lossy(commit.message_bytes()).into_owned(),
            author: commit_author(commit),
            author_email: String::from_utf8_lossy(commit.author().email_bytes()).into_owned(),
            time: commit.time().seconds(),
            files: diff.deltas().filter_map(|delta| CommitFile::from_delta(&delta)).collect(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn author(&self) -> &str {
        &self.author
    }

    pub fn author_email(&self) -> &str {
        &self.author_email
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
    fn from_delta(delta: &DiffDelta<'_>) -> Option<Self> {
        let status = delta.status();
        let previous_path = match status {
            Delta::Renamed | Delta::Copied => Some(delta.old_file().path()?.to_owned()),
            _ => None,
        };
        Some(Self { path: delta_path(delta)?.to_owned(), previous_path, status })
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

    pub fn status_label(&self) -> &'static str {
        status_label(self.status)
    }
}

impl Worktree {
    pub async fn commit_history(self) -> Result<History, RepositoryError> {
        let root = self.root.clone();
        let (requests, pages) = async_channel::bounded(1);
        let (ready, refs) = async_channel::bounded(1);
        thread::Builder::new()
            .name("arbor-history".into())
            .spawn(move || match self.history_walk() {
                Ok((walk, refs)) => {
                    if ready.send_blocking(Ok(refs)).is_ok() {
                        serve_pages(&self, walk, pages);
                    }
                },
                Err(source) => {
                    let _ = ready.send_blocking(Err(source));
                },
            })
            .map_err(|source| {
                RepositoryError::git(
                    "start history walk",
                    &root,
                    git2::Error::from_str(&source.to_string()),
                )
            })?;
        let refs = refs
            .recv()
            .await
            .map_err(|source| git2::Error::from_str(&source.to_string()))
            .and_then(|refs| refs)
            .map_err(|source| RepositoryError::git("read history refs", &root, source))?;
        Ok(History::new(requests, refs, root))
    }

    pub fn worktrees(&self) -> Result<Vec<WorktreeEntry>, RepositoryError> {
        self.read_worktrees()
            .map_err(|source| RepositoryError::git("list worktrees", &self.root, source))
    }

    pub fn branches_containing_commit(
        &self,
        id: Oid,
        refs: &[RefEntry],
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<String>, RepositoryError> {
        let mut branches = Vec::new();
        let mut reachability = HashMap::new();
        for reference in refs {
            if cancelled() {
                break;
            }
            if !matches!(reference.kind(), "HEAD" | "Local" | "Remote")
                || reference.is_remote_head_alias()
            {
                continue;
            }
            let tip = reference.id();
            let contains = match reachability.entry(tip) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    let contains = tip == id
                        || self.repository.graph_descendant_of(tip, id).map_err(|source| {
                            RepositoryError::git(
                                "find branches containing commit",
                                &self.root,
                                source,
                            )
                        })?;
                    *entry.insert(contains)
                },
            };
            if contains {
                branches.push(reference.name().to_owned());
            }
        }
        Ok(branches)
    }

    pub fn commit_details_with_line_totals_until(
        &self,
        id: Oid,
        publish: impl FnOnce(CommitDetails),
        cancelled: impl FnMut() -> bool,
    ) -> Result<Option<LineStats>, RepositoryError> {
        let commit = self.find_commit(id)?;
        let diff = self
            .commit_diff(&commit, None, 0)
            .map_err(|source| RepositoryError::git("read commit changes", &self.root, source))?;
        publish(CommitDetails::from_diff(&commit, &diff));
        self.diff_line_totals(&diff, cancelled)
    }

    pub fn commit_file_diff(
        &self,
        id: Oid,
        entry: &CommitFile,
    ) -> Result<FileDiff, RepositoryError> {
        let error_path = || self.root.join(entry.path());
        let commit = self.find_commit(id)?;
        let operation_diff = self
            .commit_diff(&commit, Some(entry), PATCH_CONTEXT_LINES)
            .map_err(|source| RepositoryError::git("read commit diff", error_path(), source))?;
        let index = operation_diff.deltas().position(|delta| {
            delta.status() == entry.status
                && delta_path(&delta) == Some(entry.path())
                && entry
                    .previous_path()
                    .is_none_or(|previous| delta.old_file().path() == Some(previous))
        });
        if let Some(delta) = index.and_then(|index| operation_diff.get_delta(index))
            && let Some(images) = self.image_diff(&delta, None)
        {
            return Ok(images.into());
        }
        let root = self.root.clone();
        let selected = entry.clone();
        DiffBundle::collect(
            &self.repository,
            &operation_diff,
            index,
            PatchSource::commit(entry.path(), entry.previous_path()),
            error_path,
            move |check| {
                let worktree = Worktree::open(&root)?;
                let commit = worktree.find_commit(id)?;
                let error_path = || root.join(selected.path());
                let display = worktree
                    .commit_diff(&commit, Some(&selected), DISPLAY_CONTEXT_LINES)
                    .map_err(|source| {
                        RepositoryError::git("read full commit diff", error_path(), source)
                    })?;
                check.read(&worktree.repository, &display, error_path)
            },
        )
        .map(FileDiff::from)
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
            options
                .max_size(MAX_DIFF_FILE_BYTES)
                .disable_pathspec_match(true)
                .pathspec(file.path())?;
            if let Some(previous) = file.previous_path() {
                options.pathspec(previous)?;
            }
        } else {
            options.max_size(-1);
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

    fn history_walk(&self) -> Result<(Revwalk<'_>, Vec<RefEntry>), git2::Error> {
        let repository = &self.repository;
        let mut walk = repository.revwalk()?;
        walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
        let mut refs = Vec::new();
        let head = match repository.head() {
            Ok(head) => {
                let id = head.peel_to_commit()?.id();
                walk.push(id)?;
                let mut entry = RefEntry::new(b"HEAD", id, "HEAD");
                entry.detached_head = head.name_bytes() == b"HEAD";
                refs.push(entry);
                Some(head)
            },
            Err(error) if matches!(error.code(), ErrorCode::UnbornBranch | ErrorCode::NotFound) => {
                None
            },
            Err(error) => return Err(error),
        };
        let current_branch =
            head.as_ref().filter(|head| head.is_branch()).map(|head| head.name_bytes());
        let remotes = repository.remotes().ok();
        let mut remote_branches = HashMap::new();
        let mut remote_heads = Vec::new();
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
                (REMOTE_REF_PREFIX, "Remote"),
                (b"refs/tags/", "Tags"),
            ] {
                if let Some(short_name) = name.strip_prefix(prefix) {
                    let mut entry = RefEntry::new(short_name, id, kind);
                    entry.current_branch = current_branch == Some(name);
                    if kind == "Remote" {
                        let remote = remote_name_bytes(short_name, remotes.as_ref());
                        entry.remote_name =
                            remote.map(|name| String::from_utf8_lossy(name).into_owned());
                        if let Some(target) = reference.symbolic_target_bytes() {
                            if let Some(remote) = remote
                                && short_name.strip_suffix(b"/HEAD") == Some(remote)
                                && let Some(target) = target.strip_prefix(REMOTE_REF_PREFIX)
                                && remote_name_bytes(target, remotes.as_ref()) == Some(remote)
                            {
                                remote_heads.push((refs.len(), target.to_vec()));
                            }
                        } else {
                            remote_branches.insert(short_name.to_vec(), refs.len());
                        }
                    }
                    refs.push(entry);
                    break;
                }
            }
        }
        for (alias_index, target) in remote_heads {
            if let Some(&target_index) = remote_branches.get(&target) {
                refs[alias_index].remote_head_alias = true;
                refs[target_index].remote_default = true;
            }
        }
        refs.sort_unstable_by(|a, b| {
            (a.kind(), a.name(), a.id()).cmp(&(b.kind(), b.name(), b.id()))
        });
        Ok((walk, refs))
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

fn remote_name_bytes<'a>(name: &'a [u8], remotes: Option<&'a StringArray>) -> Option<&'a [u8]> {
    remotes
        .into_iter()
        .flat_map(StringArray::iter_bytes)
        .filter(|&remote| name.strip_prefix(remote).is_some_and(|rest| rest.starts_with(b"/")))
        .max_by_key(|remote| remote.len())
        .or_else(|| name.iter().position(|&byte| byte == b'/').map(|end| &name[..end]))
}

fn commit_author(commit: &Commit<'_>) -> String {
    String::from_utf8_lossy(commit.author().name_bytes()).into_owned()
}
