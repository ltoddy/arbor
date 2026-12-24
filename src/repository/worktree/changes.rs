use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};

use git2::{Delta, Diff, DiffDelta, DiffFindOptions, DiffOptions, ErrorCode, FileMode};
use gpui_kit::component::diff::DiffFile;

use crate::repository::error::RepositoryError;
use crate::repository::worktree::{
    BranchKind, LineStats, Worktree, change_statuses, collect_diff_stats, delta_path,
    display_patch_buffer, operation_patch_buffer, status_label,
};

#[cfg(test)]
mod tests;

pub const PATCH_CONTEXT_LINES: u32 = 3;
pub const DISPLAY_CONTEXT_LINES: u32 = 1_000_000;

type LineStatsMap = HashMap<PathBuf, LineStats>;

#[derive(Debug, PartialEq, Eq)]
pub struct RepositorySnapshot {
    root: PathBuf,
    branch: BranchKind,
    has_commit: bool,
    changes: Vec<FileChange>,
    line_totals: LineStats,
}

impl RepositorySnapshot {
    fn new(root: PathBuf, branch: BranchKind, has_commit: bool, changes: Vec<FileChange>) -> Self {
        let (additions, deletions) =
            changes.iter().map(FileChange::stats).fold((0, 0), |(additions, deletions), stats| {
                (additions + stats.additions(), deletions + stats.deletions())
            });
        Self {
            root,
            branch,
            has_commit,
            changes,
            line_totals: LineStats::new(additions, deletions),
        }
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

    pub fn line_totals(&self) -> LineStats {
        self.line_totals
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
    stats: LineStats,
    is_gitlink: bool,
}

#[derive(Clone)]
pub struct DiffBundle {
    files: Vec<DiffFile>,
    display_patch: String,
    operation_patch: String,
    fingerprint: Option<u64>,
}

impl DiffBundle {
    pub fn new(
        files: Vec<DiffFile>,
        display_patch: String,
        operation_patch: String,
        fingerprint: Option<u64>,
    ) -> Self {
        Self { files, display_patch, operation_patch, fingerprint }
    }

    pub fn files(&self) -> &[DiffFile] {
        &self.files
    }

    pub fn display_patch(&self) -> &str {
        &self.display_patch
    }

    pub fn operation_patch(&self) -> &str {
        &self.operation_patch
    }

    pub fn fingerprint(&self) -> Option<u64> {
        self.fingerprint
    }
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
        let stats = LineStats::default();
        let is_gitlink = [delta.old_file(), delta.new_file()]
            .into_iter()
            .any(|file| file.mode() == FileMode::Commit);
        Some(Self { path: path.to_owned(), group, status, previous_path, stats, is_gitlink })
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

    pub fn stats(&self) -> LineStats {
        self.stats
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
    pub fn into_snapshot(self) -> Result<RepositorySnapshot, RepositoryError> {
        let head = self
            .repository
            .find_reference("HEAD")
            .map_err(|source| RepositoryError::git("read HEAD", &self.root, source))?;
        let branch = BranchKind::from_head(&head);

        let statuses = change_statuses(&self.repository)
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
        let staged_count = changes.partition_point(|file| file.group() == ChangeGroup::Staged);
        let (staged, unstaged) = changes.split_at_mut(staged_count);
        if !staged.is_empty() {
            Self::apply_line_stats(staged, &self.staged_line_stats()?);
        }
        if !unstaged.is_empty() {
            Self::apply_line_stats(unstaged, &self.unstaged_line_stats()?);
        }
        let has_commit = head.resolve().is_ok();
        Ok(RepositorySnapshot::new(self.root, branch, has_commit, changes))
    }

    fn apply_line_stats(files: &mut [FileChange], stats: &LineStatsMap) {
        for file in files {
            if let Some(lines) = stats.get(file.path()) {
                file.stats = *lines;
            }
        }
    }

    fn staged_line_stats(&self) -> Result<LineStatsMap, RepositoryError> {
        let head_tree = self.repository.head().ok().and_then(|head| head.peel_to_tree().ok());
        let mut staged_options = DiffOptions::new();
        staged_options.include_typechange(true);
        let mut staged_diff = self
            .repository
            .diff_tree_to_index(head_tree.as_ref(), None, Some(&mut staged_options))
            .map_err(|source| RepositoryError::git("read staged stats", &self.root, source))?;
        let mut rename_options = DiffFindOptions::new();
        rename_options.renames(true);
        staged_diff
            .find_similar(Some(&mut rename_options))
            .map_err(|source| RepositoryError::git("detect staged renames", &self.root, source))?;
        Ok(collect_diff_stats(&staged_diff))
    }

    fn unstaged_line_stats(&self) -> Result<LineStatsMap, RepositoryError> {
        let mut unstaged_options = DiffOptions::new();
        unstaged_options
            .include_typechange(true)
            .recurse_untracked_dirs(true)
            .show_untracked_content(true)
            .include_unreadable(true);
        let mut unstaged_diff = self
            .repository
            .diff_index_to_workdir(None, Some(&mut unstaged_options))
            .map_err(|source| RepositoryError::git("read unstaged stats", &self.root, source))?;
        let mut rename_options = DiffFindOptions::new();
        rename_options.renames(true);
        unstaged_diff.find_similar(Some(&mut rename_options)).map_err(|source| {
            RepositoryError::git("detect unstaged renames", &self.root, source)
        })?;
        Ok(collect_diff_stats(&unstaged_diff))
    }

    pub fn change_diff_bundle(&self, change: &FileChange) -> Result<DiffBundle, RepositoryError> {
        let error_path = || self.root.join(change.path());
        check_diff_status(change.status, error_path)?;
        let operation_diff = self
            .diff_change(change, PATCH_CONTEXT_LINES)
            .map_err(|source| RepositoryError::git("read diff", error_path(), source))?;
        let display_diff = self
            .diff_change(change, DISPLAY_CONTEXT_LINES)
            .map_err(|source| RepositoryError::git("read full diff", error_path(), source))?;
        let mut files = Vec::new();
        let mut operation_patch = String::new();
        let mut display_patch = String::new();
        let mut fingerprint = DefaultHasher::new();
        for (ix, delta) in operation_diff.deltas().enumerate() {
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
            let Some(buffer) = operation_patch_buffer(&operation_diff, ix, status, error_path)?
            else {
                continue;
            };
            let operation_text = String::from_utf8_lossy(&buffer);
            operation_text.hash(&mut fingerprint);
            operation_patch.push_str(&operation_text);

            let Some(display_buffer) = display_patch_buffer(&display_diff, ix, error_path)? else {
                continue;
            };
            let display_text = String::from_utf8_lossy(&display_buffer);
            display_text.hash(&mut fingerprint);
            display_patch.push_str(&display_text);
            files.extend(
                DiffFile::parse(&display_text)
                    .map_err(|source| RepositoryError::patch(error_path(), source))?,
            );
        }
        Ok(DiffBundle::new(files, display_patch, operation_patch, Some(fingerprint.finish())))
    }

    fn diff_change(
        &self,
        change: &FileChange,
        context_lines: u32,
    ) -> Result<Diff<'_>, git2::Error> {
        let mut options = DiffOptions::new();
        options
            .context_lines(context_lines)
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
