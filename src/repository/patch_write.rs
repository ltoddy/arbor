use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use git2::{
    DiffFindOptions, DiffOptions, ErrorCode, Index, IndexEntryExtendedFlag, Patch, Repository,
};

use crate::i18n;
use crate::repository::patch::{DiffPatch, PatchDirection, PatchScope};
use crate::repository::worktree::ChangeGroup;

mod error;
mod validation;

pub use self::error::{GitOperationError, Result};
use self::validation::{repository_root, validate_patch_for_write, validate_target};

static GIT_WRITE: Mutex<()> = Mutex::new(());

#[derive(Clone)]
pub struct DiffRequest {
    directory: PathBuf,
    path: PathBuf,
    group: ChangeGroup,
    patch: Arc<String>,
    scope: PatchScope,
    action: DiffAction,
}

impl DiffRequest {
    pub fn new(
        directory: impl Into<PathBuf>,
        path: impl Into<PathBuf>,
        group: ChangeGroup,
        patch: impl Into<Arc<String>>,
        scope: PatchScope,
        action: DiffAction,
    ) -> Self {
        let directory = directory.into();
        let path = path.into();
        Self { directory, path, group, patch: patch.into(), scope, action }
    }

    pub fn execute(&self) -> Result<()> {
        let _guard = GIT_WRITE.lock().map_err(|_| GitOperationError::write_lock_poisoned())?;
        execute(
            &self.directory,
            &self.path,
            self.group,
            self.patch.as_str(),
            &self.scope,
            self.action,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffAction {
    Stage,
    Unstage,
    DiscardBlock,
}

impl DiffAction {
    pub fn stage() -> Self {
        Self::Stage
    }

    pub fn unstage() -> Self {
        Self::Unstage
    }

    pub fn discard_block() -> Self {
        Self::DiscardBlock
    }
}

fn read_file_patch<'repository>(
    repository: &'repository Repository,
    index: &Index,
    root: impl AsRef<Path>,
    path: impl AsRef<Path>,
    group: ChangeGroup,
    scoped: bool,
) -> Result<Patch<'repository>> {
    let root = root.as_ref();
    let path = path.as_ref();
    let mut options = DiffOptions::new();
    options
        .update_index(false)
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .show_untracked_content(true)
        .include_typechange(true);
    options
        .old_prefix("a/")
        .and_then(|options| options.new_prefix("b/"))
        .map_err(|source| GitOperationError::git(i18n::read_patch(), path, source))?;
    if scoped {
        options
            .disable_pathspec_match(true)
            .pathspec(path)
            .map_err(|source| GitOperationError::git(i18n::read_patch(), path, source))?;
    }
    let mut diff = match group {
        ChangeGroup::Staged => {
            let tree = match repository.head() {
                Ok(head) => Some(head.peel_to_tree().map_err(|source| {
                    GitOperationError::git(i18n::read_head_tree(), root, source)
                })?),
                Err(error) if error.code() == ErrorCode::UnbornBranch => None,
                Err(error) => {
                    return Err(GitOperationError::git(i18n::read_head(), root, error));
                },
            };
            repository
                .diff_tree_to_index(tree.as_ref(), Some(index), Some(&mut options))
                .map_err(|source| GitOperationError::git(i18n::read_staged(), path, source))?
        },
        ChangeGroup::Unstaged => repository
            .diff_index_to_workdir(Some(index), Some(&mut options))
            .map_err(|source| GitOperationError::git(i18n::read_unstaged(), path, source))?,
    };
    if !scoped {
        let mut find = DiffFindOptions::new();
        find.renames(true).for_untracked(true);
        diff.find_similar(Some(&mut find))
            .map_err(|source| GitOperationError::git(i18n::find_renames(), path, source))?;
    }
    let mut matches = diff.deltas().enumerate().filter(|(_, delta)| {
        delta.old_file().path() == Some(path) || delta.new_file().path() == Some(path)
    });
    let Some((ix, _)) = matches.next() else {
        return Err(GitOperationError::ambiguous_file_changes());
    };
    if matches.next().is_some() {
        return Err(GitOperationError::ambiguous_file_changes());
    }
    Patch::from_diff(&diff, ix)
        .map_err(|source| GitOperationError::git(i18n::read_patch(), path, source))?
        .ok_or_else(GitOperationError::patch_unavailable)
}

fn execute(
    cwd: impl AsRef<Path>,
    path: impl AsRef<Path>,
    group: ChangeGroup,
    expected_patch: impl AsRef<str>,
    scope: &PatchScope,
    action: DiffAction,
) -> Result<()> {
    let cwd = cwd.as_ref();
    let path = path.as_ref();
    let expected_patch = expected_patch.as_ref();
    if !matches!(
        (group, action),
        (ChangeGroup::Unstaged, DiffAction::Stage | DiffAction::DiscardBlock)
            | (ChangeGroup::Staged, DiffAction::Unstage)
    ) {
        return Err(GitOperationError::invalid_action_group());
    }
    if action == DiffAction::DiscardBlock && !matches!(scope, PatchScope::Block(_)) {
        return Err(GitOperationError::invalid_discard_scope());
    }
    let repository = Repository::discover(cwd)
        .map_err(|source| GitOperationError::git(i18n::discover_repo(), cwd, source))?;
    let root = repository_root(&repository)?;
    let mut index = repository
        .index()
        .map_err(|source| GitOperationError::git(i18n::open_index(), &root, source))?;
    let scoped = reload_and_validate(&repository, &mut index, &root, path)?;
    let mut current = read_file_patch(&repository, &index, &root, path, group, scoped)?;
    if !patch_bytes_match(&mut current, path, expected_patch)? {
        return Err(GitOperationError::stale_diff());
    }
    validate_patch_for_write(&current.delta(), expected_patch)?;
    let model = DiffPatch::parse(expected_patch).map_err(GitOperationError::from)?;
    drop(current);
    if action == DiffAction::DiscardBlock {
        return discard_block(
            &repository,
            &mut index,
            &root,
            path,
            (&model, scope),
            expected_patch,
        );
    }
    let direction = if action == DiffAction::Stage {
        PatchDirection::forward()
    } else {
        PatchDirection::reverse()
    };
    let patch = model.selected_patch(scope, direction).map_err(GitOperationError::from)?;
    run_apply(&root, patch.as_str(), true)?;
    let scoped = reload_and_validate(&repository, &mut index, &root, path)?;
    let mut latest = read_file_patch(&repository, &index, &root, path, group, scoped)?;
    if !patch_bytes_match(&mut latest, path, expected_patch)? {
        return Err(GitOperationError::diff_changed_before_apply());
    }
    run_apply(&root, patch.as_str(), false).map_err(GitOperationError::applying_partial_index_patch)
}

fn patch_bytes_match(
    patch: &mut Patch<'_>,
    path: impl AsRef<Path>,
    expected: impl AsRef<str>,
) -> Result<bool> {
    let path = path.as_ref();
    let expected = expected.as_ref();
    let bytes = patch
        .to_buf()
        .map_err(|source| GitOperationError::git(i18n::serialize_patch(), path, source))?;
    if &bytes[..] == expected.as_bytes() {
        return Ok(true);
    }
    String::from_utf8(bytes.to_vec()).map_err(GitOperationError::non_utf8_write_patch)?;
    Ok(false)
}

fn reload_and_validate(
    repository: &Repository,
    index: &mut Index,
    root: impl AsRef<Path>,
    path: impl AsRef<Path>,
) -> Result<bool> {
    let root = root.as_ref();
    let path = path.as_ref();
    index.read(true).map_err(|source| GitOperationError::git(i18n::open_index(), root, source))?;
    validate_target(repository, index, root, path)
}

fn discard_block(
    repository: &Repository,
    index: &mut Index,
    root: impl AsRef<Path>,
    path: impl AsRef<Path>,
    (model, scope): (&DiffPatch, &PatchScope),
    current_patch: impl AsRef<str>,
) -> Result<()> {
    let root = root.as_ref();
    let path = path.as_ref();
    let current_patch = current_patch.as_ref();
    if !model.is_block_discardable() {
        return Err(GitOperationError::patch_unavailable());
    }
    model.selected_changed_line_count(scope).map_err(GitOperationError::from)?;
    validate_index_entry(index, path)?;
    let target = root.join(path);
    let parent = target.parent().ok_or_else(GitOperationError::invalid_relative_path)?;
    let read_error = |source| GitOperationError::io(i18n::check_target(), &target, source);
    let write_error = |source| GitOperationError::io(i18n::git_io_failed(), &target, source);
    let metadata = fs::symlink_metadata(&target).map_err(read_error)?;
    if !metadata.is_file() {
        return Err(GitOperationError::special_file_target());
    }
    let current = fs::read(&target).map_err(read_error)?;
    if current.contains(&0) {
        return Err(GitOperationError::binary_write_unsupported());
    }
    let updated = model
        .reverse_block(scope, &current)
        .ok_or_else(GitOperationError::diff_changed_before_apply)?;
    let mut replacement = tempfile::NamedTempFile::new_in(parent).map_err(write_error)?;
    replacement.write_all(&updated).map_err(write_error)?;
    replacement.as_file().set_permissions(metadata.permissions()).map_err(write_error)?;
    let scoped = reload_and_validate(repository, index, root, path)?;
    validate_index_entry(index, path)?;
    let mut latest = read_file_patch(repository, index, root, path, ChangeGroup::Unstaged, scoped)?;
    if !patch_bytes_match(&mut latest, path, current_patch)?
        || fs::read(&target).map_err(read_error)? != current
        || fs::symlink_metadata(&target).map_err(read_error)?.permissions()
            != metadata.permissions()
    {
        return Err(GitOperationError::diff_changed_before_apply());
    }
    replacement.persist(&target).map_err(|error| write_error(error.error))?;
    Ok(())
}

fn validate_index_entry(index: &Index, path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    let entry = index.get_path(path, 0).ok_or_else(GitOperationError::patch_unavailable)?;
    let flags = IndexEntryExtendedFlag::from_bits_retain(entry.flags_extended);
    if !matches!(entry.mode, 0o100644 | 0o100755)
        || flags.intersects(
            IndexEntryExtendedFlag::INTENT_TO_ADD | IndexEntryExtendedFlag::SKIP_WORKTREE,
        )
    {
        return Err(GitOperationError::patch_unavailable());
    }
    Ok(())
}

fn run_apply(root: impl AsRef<Path>, patch: impl AsRef<str>, check: bool) -> Result<()> {
    let root = root.as_ref();
    let patch = patch.as_ref();
    let mut command = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(key);
        }
    }
    command.env("LC_ALL", "C");
    command.arg("-C").arg(root).args([
        "-c",
        "core.autocrlf=false",
        "apply",
        "--verbose",
        "--whitespace=nowarn",
        "--cached",
    ]);
    if check {
        command.arg("--check");
    }
    command.arg("-").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(GitOperationError::starting_git_apply)?;

    let input: Result<()> = (|| {
        child
            .stdin
            .take()
            .ok_or_else(GitOperationError::apply_stdin_unavailable)?
            .write_all(patch.as_bytes())
            .map_err(|source| GitOperationError::io(i18n::send_patch(), root, source))?;
        Ok(())
    })();
    let output =
        child.wait_with_output().map_err(|source| GitOperationError::wait_apply(check, source))?;
    input.map_err(|source| GitOperationError::send_patch(check, source))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(GitOperationError::apply_failed(check, output.status, stderr.into_owned()));
    }
    if stderr.lines().any(hunk_has_offset) {
        return Err(GitOperationError::apply_offset(check, stderr.into_owned()));
    }
    Ok(())
}

fn hunk_has_offset(line: impl AsRef<str>) -> bool {
    let line = line.as_ref();
    let Some(rest) = line.strip_prefix("Hunk #") else { return false };
    let Some((number, rest)) = rest.split_once(" succeeded at ") else { return false };
    let Some((position, diagnostic)) = rest.split_once(" (offset ") else { return false };
    let Some(offset) =
        diagnostic.strip_suffix(" lines).").or_else(|| diagnostic.strip_suffix(" line)."))
    else {
        return false;
    };
    number.parse::<u32>().is_ok()
        && position.parse::<u32>().is_ok()
        && offset.parse::<i64>().is_ok()
}
