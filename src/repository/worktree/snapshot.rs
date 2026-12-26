use std::collections::HashSet;
use std::path::{Path, PathBuf};

use git2::{Delta, Diff, DiffDelta, DiffFindOptions, DiffOptions, ErrorCode, FileMode, Oid};

use crate::repository::git_worktree::IndexIdentity;
use crate::repository::worktree::diff_bundle::{
    DISPLAY_CONTEXT_LINES, DiffBundle, FileDiff, MAX_DIFF_FILE_BYTES, PatchSource,
};
use crate::repository::worktree::{
    BranchKind, LineStats, PATCH_CONTEXT_LINES, RepositoryError, Worktree, delta_path, status_label,
};

#[derive(Debug, PartialEq, Eq)]
pub struct RepositorySnapshot {
    root: PathBuf,
    branch: BranchKind,
    head_id: Option<Oid>,
    index_identity: IndexIdentity,
    changes: Vec<FileChange>,
}

impl RepositorySnapshot {
    fn new(
        root: impl Into<PathBuf>,
        branch: BranchKind,
        head_id: Option<Oid>,
        index_identity: IndexIdentity,
        changes: Vec<FileChange>,
    ) -> Self {
        let root = root.into();
        Self { root, branch, head_id, index_identity, changes }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn branch(&self) -> &BranchKind {
        &self.branch
    }

    pub fn has_commit(&self) -> bool {
        self.head_id.is_some()
    }

    pub fn head_id(&self) -> Option<Oid> {
        self.head_id
    }

    pub fn index_identity(&self) -> IndexIdentity {
        self.index_identity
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
    is_gitlink: bool,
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
        let path = delta_path(delta)?;
        let is_gitlink = [delta.old_file(), delta.new_file()]
            .into_iter()
            .any(|file| file.mode() == FileMode::Commit);
        Some(Self { path: path.to_owned(), group, status, previous_path, is_gitlink })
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

    pub fn is_discardable(&self) -> bool {
        self.group == ChangeGroup::Unstaged
            && !self.is_gitlink
            && matches!(
                self.status,
                Delta::Modified | Delta::Deleted | Delta::Typechange | Delta::Renamed
            )
    }

    pub fn previous_path(&self) -> Option<&Path> {
        self.previous_path.as_deref()
    }
}

impl Worktree {
    pub fn snapshot_with_line_totals_until(
        &self,
        publish: impl FnOnce(RepositorySnapshot),
        cancelled: impl FnMut() -> bool,
    ) -> Result<Option<LineStats>, RepositoryError> {
        let head = self
            .repository
            .find_reference("HEAD")
            .map_err(|source| RepositoryError::git("read HEAD", &self.root, source))?;
        let branch = BranchKind::from_head(&head);
        let commit = match head.resolve().and_then(|resolved| resolved.peel_to_commit()) {
            Ok(commit) => Some(commit),
            Err(error)
                if error.code() == ErrorCode::NotFound
                    && head.symbolic_target_bytes().is_some() =>
            {
                None
            },
            Err(source) => return Err(RepositoryError::git("resolve HEAD", &self.root, source)),
        };
        let tree = commit
            .as_ref()
            .map(git2::Commit::tree)
            .transpose()
            .map_err(|source| RepositoryError::git("read HEAD tree", &self.root, source))?;
        let mut index = self
            .repository
            .index()
            .map_err(|source| RepositoryError::git("read index", &self.root, source))?;
        index
            .read(false)
            .map_err(|source| RepositoryError::git("reload index", &self.root, source))?;
        let index_identity = IndexIdentity::from_index(&index)
            .map_err(|source| RepositoryError::git("identify index", &self.root, source))?;
        let (staged, unstaged) = self.change_deltas(&index, tree.as_ref())?;
        let changes = Self::snapshot_changes(&staged, &unstaged);
        publish(RepositorySnapshot::new(
            self.root.clone(),
            branch,
            commit.as_ref().map(git2::Commit::id),
            index_identity,
            changes,
        ));
        self.diff_line_totals(&[&staged, &unstaged], cancelled)
    }

    fn snapshot_changes(staged: &Diff<'_>, unstaged: &Diff<'_>) -> Vec<FileChange> {
        let mut changes = Vec::with_capacity(staged.deltas().len() + unstaged.deltas().len());
        let mut conflicts = HashSet::new();
        for delta in unstaged.deltas() {
            if delta.status() == Delta::Conflicted {
                conflicts.extend(delta.old_file().path());
            }
            changes.extend(FileChange::from_delta(ChangeGroup::Unstaged, &delta));
        }
        for delta in staged.deltas() {
            if delta.new_file().path().is_some_and(|path| conflicts.contains(path)) {
                continue;
            }
            let group = if delta.status() == Delta::Conflicted {
                ChangeGroup::Unstaged
            } else {
                ChangeGroup::Staged
            };
            changes.extend(FileChange::from_delta(group, &delta));
        }
        changes.sort_unstable_by(|a, b| {
            a.group().cmp(&b.group()).then_with(|| a.path().cmp(b.path()))
        });
        changes
    }

    fn change_deltas(
        &self,
        index: &git2::Index,
        head: Option<&git2::Tree<'_>>,
    ) -> Result<(Diff<'_>, Diff<'_>), RepositoryError> {
        let mut options = DiffOptions::new();
        options.context_lines(0).max_size(-1).include_typechange(true).update_index(false);
        let mut staged = self
            .repository
            .diff_tree_to_index(head, Some(index), Some(&mut options))
            .map_err(|source| RepositoryError::git("read staged changes", &self.root, source))?;
        options.recurse_untracked_dirs(true).show_untracked_content(true).include_unreadable(true);
        let mut unstaged =
            self.repository.diff_index_to_workdir(Some(index), Some(&mut options)).map_err(
                |source| RepositoryError::git("read unstaged changes", &self.root, source),
            )?;
        let mut find = DiffFindOptions::new();
        find.renames(true);
        staged
            .find_similar(Some(&mut find))
            .map_err(|source| RepositoryError::git("detect staged renames", &self.root, source))?;
        unstaged.find_similar(Some(find.for_untracked(true))).map_err(|source| {
            RepositoryError::git("detect unstaged renames", &self.root, source)
        })?;
        Ok((staged, unstaged))
    }

    pub fn change_diff(&self, change: &FileChange) -> Result<FileDiff, RepositoryError> {
        let error_path = || self.root.join(change.path());
        check_diff_status(change.status, error_path)?;
        let operation_diff = self.operation_diff(change)?;
        let deltas = operation_diff.deltas().enumerate().filter_map(|(index, delta)| {
            if delta_path(&delta) != Some(change.path()) {
                return None;
            }
            let status = delta.status();
            if let Err(error) = check_diff_status(status, error_path) {
                return Some(Err(error));
            }
            if let Some(previous_path) = change.previous_path()
                && (status != Delta::Renamed || delta.old_file().path() != Some(previous_path))
            {
                return None;
            }
            Some(Ok((index, delta)))
        });
        let deltas = deltas.collect::<Result<Vec<_>, _>>()?;
        let index = match deltas.as_slice() {
            [] => None,
            [(index, _)] => Some(*index),
            _ => {
                return Err(RepositoryError::git(
                    "read diff",
                    error_path(),
                    git2::Error::from_str("multiple deltas for the selected file"),
                ));
            },
        };
        self.collect_change_diff(change, &operation_diff, index)
    }

    pub fn refresh_modified_diff(
        &self,
        change: &FileChange,
    ) -> Result<Option<FileDiff>, RepositoryError> {
        if change.status() != Delta::Modified {
            return Ok(None);
        }
        let diff = self.operation_diff(change)?;
        let mut deltas = diff.deltas();
        let Some(delta) = deltas.next() else { return Ok(None) };
        if deltas.next().is_some()
            || delta.old_file().path() != Some(change.path())
            || delta.new_file().path() != Some(change.path())
            || !matches!(delta.old_file().mode(), FileMode::Blob | FileMode::BlobExecutable)
            || delta.old_file().mode() != delta.new_file().mode()
            || FileChange::from_delta(change.group(), &delta).as_ref() != Some(change)
        {
            return Ok(None);
        }
        self.collect_change_diff(change, &diff, Some(0)).map(Some)
    }

    fn operation_diff(&self, change: &FileChange) -> Result<Diff<'_>, RepositoryError> {
        self.diff_change(change, PATCH_CONTEXT_LINES).map_err(|source| {
            RepositoryError::git("read diff", self.root.join(change.path()), source)
        })
    }

    fn collect_change_diff(
        &self,
        change: &FileChange,
        operation_diff: &Diff<'_>,
        index: Option<usize>,
    ) -> Result<FileDiff, RepositoryError> {
        if let Some(delta) = index.and_then(|index| operation_diff.get_delta(index))
            && let Some(images) = self.image_diff(&delta, Some(change.group()))
        {
            return Ok(images.into());
        }
        let source = match change.group() {
            ChangeGroup::Staged => PatchSource::staged(),
            ChangeGroup::Unstaged => PatchSource::unstaged(),
        };
        let root = self.root.clone();
        let selected = change.clone();
        DiffBundle::collect(
            &self.repository,
            operation_diff,
            index,
            source,
            || self.root.join(change.path()),
            move |check| {
                let worktree = Worktree::open(&root)?;
                let error_path = || root.join(selected.path());
                let display_diff =
                    worktree.diff_change(&selected, DISPLAY_CONTEXT_LINES).map_err(|source| {
                        RepositoryError::git("read full diff", error_path(), source)
                    })?;
                check.read(&worktree.repository, &display_diff, error_path)
            },
        )
        .map(FileDiff::from)
    }

    fn diff_change(
        &self,
        change: &FileChange,
        context_lines: u32,
    ) -> Result<Diff<'_>, git2::Error> {
        let mut options = DiffOptions::new();
        options
            .context_lines(context_lines)
            .max_size(MAX_DIFF_FILE_BYTES)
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
