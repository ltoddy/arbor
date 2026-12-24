use std::fs;
use std::io::Write;
use std::path::Path;

use git2::{IndexEntryExtendedFlag, Repository};

use crate::i18n;
use crate::repository::ChangeGroup;
use crate::repository::diff_ops::{GitOperationError, Result, read_file_patch, validate_target};
use crate::repository::diff_patch::{DiffPatch, PatchScope};

pub fn discard_block(
    repository: &Repository,
    root: impl AsRef<Path>,
    path: impl AsRef<Path>,
    model: &DiffPatch,
    scope: &PatchScope,
    current_patch: impl AsRef<str>,
) -> Result<()> {
    let root = root.as_ref();
    let path = path.as_ref();
    let current_patch = current_patch.as_ref();
    if !model.is_block_discardable() {
        return Err(GitOperationError::patch_unavailable());
    }
    model.selected_changed_line_count(scope).map_err(GitOperationError::from)?;
    validate_index_entry(repository, path)?;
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
    validate_target(repository, root, path)?;
    validate_index_entry(repository, path)?;
    if read_file_patch(root, path, ChangeGroup::Unstaged)? != current_patch
        || fs::read(&target).map_err(read_error)? != current
        || fs::symlink_metadata(&target).map_err(read_error)?.permissions()
            != metadata.permissions()
    {
        return Err(GitOperationError::diff_changed_before_apply());
    }
    replacement.persist(&target).map_err(|error| write_error(error.error))?;
    Ok(())
}

fn validate_index_entry(repository: &Repository, path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    let index = repository
        .index()
        .map_err(|source| GitOperationError::git(i18n::open_index(), path, source))?;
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
