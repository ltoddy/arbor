use std::fs;
use std::path::{Component, Path, PathBuf};

use git2::{
    Delta, DiffDelta, FileMode, Index, IndexEntryExtendedFlag, Repository, Status, StatusOptions,
};

use crate::i18n;
use crate::repository::change_diff::{is_regular_file_mode, rename_paths};
use crate::repository::patch_write::DiffAction;
use crate::repository::patch_write::error::{GitOperationError, Result};

pub fn validate_patch_for_write(
    repository: &Repository,
    index: &Index,
    root: impl AsRef<Path>,
    path: impl AsRef<Path>,
    patch: (&DiffDelta<'_>, impl AsRef<str>),
    action: DiffAction,
) -> Result<()> {
    let root = root.as_ref();
    let path = path.as_ref();
    let (delta, raw) = patch;
    let raw = raw.as_ref();
    if delta.flags().is_binary() || raw.as_bytes().contains(&0) {
        return Err(GitOperationError::binary_write_unsupported());
    }
    let renamed = delta.status() == Delta::Renamed;
    if !matches!(
        delta.status(),
        Delta::Added | Delta::Deleted | Delta::Modified | Delta::Untracked | Delta::Renamed
    ) {
        return Err(GitOperationError::unsupported_delta());
    }
    let old_mode = delta.old_file().mode();
    let new_mode = delta.new_file().mode();
    if [old_mode, new_mode]
        .into_iter()
        .any(|mode| mode != FileMode::Unreadable && !is_regular_file_mode(mode))
        || (renamed && (!is_regular_file_mode(old_mode) || old_mode != new_mode))
    {
        return Err(GitOperationError::unsupported_file_mode());
    }
    if raw.lines().take_while(|line| !line.starts_with("@@ ")).any(|line| {
        line.starts_with("old mode ")
            || line.starts_with("new mode ")
            || (!renamed && (line.starts_with("rename ") || line.starts_with("similarity ")))
    }) {
        return Err(GitOperationError::unsupported_metadata());
    }
    if !renamed {
        return Ok(());
    }
    let (old, new) = rename_paths(delta).ok_or_else(GitOperationError::ambiguous_file_changes)?;
    if new != path {
        return Err(GitOperationError::ambiguous_file_changes());
    }
    validate_target_path(repository, index, root, old)?;
    let (indexed, absent, expected) = match action {
        DiffAction::Stage => (old, new, delta.old_file()),
        DiffAction::Unstage => (new, old, delta.new_file()),
        DiffAction::DiscardBlock => return Err(GitOperationError::partial_rename_unsupported()),
    };
    let entry = index.get_path(indexed, 0).ok_or_else(GitOperationError::stale_diff)?;
    if index.get_path(absent, 0).is_some()
        || entry.path != indexed.as_os_str().as_encoded_bytes()
        || entry.mode != i32::from(expected.mode()) as u32
        || entry.id != expected.id()
        || has_extended_flags(entry.flags_extended)
    {
        return Err(GitOperationError::unsupported_status());
    }
    Ok(())
}

fn has_extended_flags(flags: u16) -> bool {
    IndexEntryExtendedFlag::from_bits_retain(flags)
        .intersects(IndexEntryExtendedFlag::INTENT_TO_ADD | IndexEntryExtendedFlag::SKIP_WORKTREE)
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
    action: DiffAction,
) -> Result<bool> {
    let root = root.as_ref();
    let path = path.as_ref();
    validate_target_path(repository, index, root, path)?;
    if ordinary_tracked_file(repository, index, root, path)? {
        return Ok(true);
    }
    validate_target_status(repository, path, action)?;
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
        || has_extended_flags(entry.flags_extended)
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
    scoped_status_is_ordinary(repository, path)
}

fn validate_target_status(
    repository: &Repository,
    path: impl AsRef<Path>,
    action: DiffAction,
) -> Result<()> {
    let path = path.as_ref();
    let mut options = status_options();
    options.renames_head_to_index(true).renames_index_to_workdir(true);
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
            if action == DiffAction::DiscardBlock
                && entry.status().intersects(Status::INDEX_RENAMED | Status::WT_RENAMED)
            {
                return Err(GitOperationError::partial_rename_unsupported());
            }
        }
    }
    Ok(())
}

fn scoped_status_is_ordinary(repository: &Repository, path: impl AsRef<Path>) -> Result<bool> {
    let path = path.as_ref();
    let mut options = status_options();
    let read_error = |source| GitOperationError::git(i18n::read_target_status(), path, source);
    options.disable_pathspec_match(true).pathspec(path).map_err(read_error)?;
    let statuses = repository.statuses(Some(&mut options)).map_err(read_error)?;
    Ok(!statuses.is_empty()
        && statuses.iter().all(|entry| {
            let mut deltas =
                [entry.head_to_index(), entry.index_to_workdir()].into_iter().flatten().peekable();
            !entry
                .status()
                .intersects(Status::CONFLICTED | Status::INDEX_TYPECHANGE | Status::WT_TYPECHANGE)
                && deltas.peek().is_some()
                && deltas.all(|delta| {
                    delta.status() == Delta::Modified
                        && delta.old_file().path() == Some(path)
                        && delta.new_file().path() == Some(path)
                        && is_regular_file_mode(delta.old_file().mode())
                        && delta.old_file().mode() == delta.new_file().mode()
                })
        }))
}

fn status_options() -> StatusOptions {
    let mut options = StatusOptions::new();
    options.update_index(false).include_untracked(true).recurse_untracked_dirs(true);
    options
}
