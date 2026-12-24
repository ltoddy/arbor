use std::fs;
use std::path::{Component, Path, PathBuf};

use git2::{Delta, FileMode, Repository, Status, StatusOptions};

use crate::i18n;
use crate::repository::diff_ops::error::{GitOperationError, Result};
use crate::repository::diff_patch::PatchError;

#[cfg(test)]
mod tests;

pub fn validate_patch_for_write(raw: impl AsRef<str>) -> Result<()> {
    let raw = raw.as_ref();
    let diff = git2::Diff::from_buffer(raw.as_bytes()).map_err(|source| {
        GitOperationError::from(PatchError::git(i18n::validate_patch(), source))
    })?;
    if diff.deltas().len() != 1 {
        return Err(GitOperationError::expected_one_file_patch());
    }
    let delta = diff.get_delta(0).ok_or_else(GitOperationError::missing_file_delta)?;
    if delta.flags().is_binary() {
        return Err(GitOperationError::binary_write_unsupported());
    }
    if !matches!(delta.status(), Delta::Added | Delta::Deleted | Delta::Modified | Delta::Untracked)
    {
        return Err(GitOperationError::unsupported_delta());
    }
    for mode in [delta.old_file().mode(), delta.new_file().mode()] {
        if !matches!(mode, FileMode::Unreadable | FileMode::Blob | FileMode::BlobExecutable) {
            return Err(GitOperationError::unsupported_file_mode());
        }
    }
    if raw.lines().any(|line| {
        line.starts_with("old mode ")
            || line.starts_with("new mode ")
            || line.starts_with("rename ")
            || line.starts_with("similarity ")
    }) {
        return Err(GitOperationError::unsupported_metadata());
    }
    Ok(())
}

fn validate_relative_path(path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    if path.as_os_str().is_empty() || path.as_os_str().as_encoded_bytes().ends_with(b"/") {
        return Err(GitOperationError::invalid_relative_path());
    }
    for component in path.components() {
        let Component::Normal(name) = component else {
            return Err(GitOperationError::path_traversal());
        };
        if name.eq_ignore_ascii_case(".git") {
            return Err(GitOperationError::metadata_path());
        }
    }
    Ok(())
}

pub fn repository_root(repository: &Repository) -> Result<PathBuf> {
    fs::canonicalize(repository.workdir().ok_or_else(GitOperationError::no_workdir)?)
        .map_err(GitOperationError::resolving_repository_workdir)
}

pub fn validate_target(
    repository: &Repository,
    root: impl AsRef<Path>,
    path: impl AsRef<Path>,
) -> Result<()> {
    let root = root.as_ref();
    let path = path.as_ref();
    validate_target_path(repository, root, path)?;
    validate_target_status(repository, path)
}

fn validate_target_path(
    repository: &Repository,
    root: impl AsRef<Path>,
    path: impl AsRef<Path>,
) -> Result<()> {
    let root = root.as_ref();
    let path = path.as_ref();
    validate_relative_path(path)?;
    let final_target = root.join(path);
    for directory in [repository.path(), repository.commondir()] {
        let gitdir = fs::canonicalize(directory)
            .map_err(|source| GitOperationError::io(i18n::resolve_metadata(), directory, source))?;
        if final_target.starts_with(gitdir) {
            return Err(GitOperationError::metadata_target());
        }
    }
    let mut target = root.to_owned();
    for component in path.components() {
        target.push(component);
        match fs::symlink_metadata(&target) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(GitOperationError::symlink_target());
                }
                if target != final_target {
                    if !metadata.is_dir() {
                        return Err(GitOperationError::non_directory_ancestor());
                    }
                    if target.join(".git").exists() {
                        return Err(GitOperationError::nested_repository());
                    }
                } else if !metadata.is_file() {
                    return Err(GitOperationError::special_file_target());
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
            Err(error) => {
                return Err(GitOperationError::io(i18n::check_target(), &target, error));
            },
        }
    }
    let mut index = repository
        .index()
        .map_err(|source| GitOperationError::git(i18n::open_index(), root, source))?;
    index.read(true).map_err(|source| GitOperationError::git(i18n::open_index(), root, source))?;
    for entry in index.iter() {
        let entry_path = Path::new(
            std::str::from_utf8(&entry.path).map_err(GitOperationError::index_path_is_not_utf8)?,
        );
        if path.starts_with(entry_path) && matches!(entry.mode & 0o170000, 0o120000 | 0o160000) {
            return Err(GitOperationError::unsupported_index_mode());
        }
    }
    if (1..=3).any(|stage| index.get_path(path, stage).is_some()) {
        return Err(GitOperationError::conflicted_file());
    }
    Ok(())
}

fn validate_target_status(repository: &Repository, path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    let mut options = StatusOptions::new();
    options
        .update_index(false)
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .renames_head_to_index(true)
        .renames_index_to_workdir(true);
    let statuses = repository
        .statuses(Some(&mut options))
        .map_err(|source| GitOperationError::git(i18n::read_target_status(), path, source))?;
    for entry in statuses.iter() {
        if [entry.head_to_index(), entry.index_to_workdir()].into_iter().flatten().any(|delta| {
            delta.old_file().path() == Some(path) || delta.new_file().path() == Some(path)
        }) {
            if entry
                .status()
                .intersects(Status::CONFLICTED | Status::INDEX_TYPECHANGE | Status::WT_TYPECHANGE)
            {
                return Err(GitOperationError::unsupported_status());
            }
            if entry.status().intersects(Status::INDEX_RENAMED | Status::WT_RENAMED) {
                return Err(GitOperationError::partial_rename_unsupported());
            }
        }
    }
    Ok(())
}
