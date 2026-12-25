use std::fs;
use std::path::{Component, Path, PathBuf};

use git2::{
    Delta, DiffDelta, FileMode, Index, IndexEntryExtendedFlag, Repository, Status, StatusOptions,
};

use crate::i18n;
use crate::repository::patch_write::error::{GitOperationError, Result};

pub fn validate_patch_for_write(delta: &DiffDelta<'_>, raw: impl AsRef<str>) -> Result<()> {
    let raw = raw.as_ref();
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
    let bytes = path.as_os_str().as_encoded_bytes();
    if bytes.contains(&0)
        || bytes.split(|&byte| byte == b'/').any(|part| matches!(part, b"" | b"." | b".."))
        || (cfg!(windows) && bytes.iter().any(|&byte| matches!(byte, b'\\' | b':')))
    {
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
    index: &Index,
    root: impl AsRef<Path>,
    path: impl AsRef<Path>,
) -> Result<bool> {
    let root = root.as_ref();
    let path = path.as_ref();
    validate_target_path(repository, index, root, path)?;
    if ordinary_tracked_file(repository, index, root, path)? {
        return Ok(true);
    }
    validate_target_status(repository, path, false)?;
    Ok(false)
}

fn validate_target_path(
    repository: &Repository,
    index: &Index,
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
    for ancestor in path.ancestors().take_while(|path| !path.as_os_str().is_empty()) {
        if (0..=3).any(|stage| {
            index
                .get_path(ancestor, stage)
                .is_some_and(|entry| matches!(entry.mode & 0o170000, 0o120000 | 0o160000))
        }) {
            return Err(GitOperationError::unsupported_index_mode());
        }
    }
    if (1..=3).any(|stage| index.get_path(path, stage).is_some()) {
        return Err(GitOperationError::conflicted_file());
    }
    Ok(())
}

fn ordinary_tracked_file(
    repository: &Repository,
    index: &Index,
    root: impl AsRef<Path>,
    path: impl AsRef<Path>,
) -> Result<bool> {
    let root = root.as_ref();
    let path = path.as_ref();
    let Some(entry) = index.get_path(path, 0) else { return Ok(false) };
    if entry.path != path.as_os_str().as_encoded_bytes()
        || !matches!(entry.mode, 0o100644 | 0o100755)
        || IndexEntryExtendedFlag::from_bits_retain(entry.flags_extended).intersects(
            IndexEntryExtendedFlag::INTENT_TO_ADD | IndexEntryExtendedFlag::SKIP_WORKTREE,
        )
        || !fs::symlink_metadata(root.join(path)).is_ok_and(|metadata| metadata.is_file())
    {
        return Ok(false);
    }
    let config = repository
        .config()
        .map_err(|source| GitOperationError::git(i18n::read_target_status(), path, source))?;
    match config.get_bool("core.ignorecase") {
        Ok(true) => return Ok(false),
        Ok(false) => {},
        Err(error) if error.code() == git2::ErrorCode::NotFound => {},
        Err(source) => {
            return Err(GitOperationError::git(i18n::read_target_status(), path, source));
        },
    }
    validate_target_status(repository, path, true)
}

fn validate_target_status(
    repository: &Repository,
    path: impl AsRef<Path>,
    scoped: bool,
) -> Result<bool> {
    let path = path.as_ref();
    let mut options = StatusOptions::new();
    options
        .update_index(false)
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .renames_head_to_index(!scoped)
        .renames_index_to_workdir(!scoped);
    if scoped {
        options
            .disable_pathspec_match(true)
            .pathspec(path)
            .map_err(|source| GitOperationError::git(i18n::read_target_status(), path, source))?;
    }
    let statuses = repository
        .statuses(Some(&mut options))
        .map_err(|source| GitOperationError::git(i18n::read_target_status(), path, source))?;
    let mut ordinary = false;
    for entry in statuses.iter() {
        if scoped {
            let mut deltas =
                [entry.head_to_index(), entry.index_to_workdir()].into_iter().flatten().peekable();
            if deltas.peek().is_none()
                || !deltas.all(|delta| {
                    delta.status() == Delta::Modified
                        && delta.old_file().path() == Some(path)
                        && delta.new_file().path() == Some(path)
                        && matches!(
                            delta.old_file().mode(),
                            FileMode::Blob | FileMode::BlobExecutable
                        )
                        && delta.old_file().mode() == delta.new_file().mode()
                })
                || entry.status().intersects(
                    Status::CONFLICTED | Status::INDEX_TYPECHANGE | Status::WT_TYPECHANGE,
                )
            {
                return Ok(false);
            }
            ordinary = true;
            continue;
        }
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
    Ok(ordinary)
}
