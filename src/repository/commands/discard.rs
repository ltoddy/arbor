use std::fs::{self, Metadata};
use std::io;
use std::path::{Component, Path, PathBuf};

use git2::{FileMode, Index, IndexEntryExtendedFlag, Repository, RepositoryOpenFlags};

use crate::repository::commands::GitWorktree;
use crate::repository::worktree::{change_statuses, delta_path};
use crate::repository::{CommandError, FileChange};

#[cfg(test)]
mod tests;

impl GitWorktree {
    pub fn discard_unstaged(&self, file: &FileChange) -> Result<(), CommandError> {
        let path = file.path();
        if !file.is_discardable() {
            return Err(CommandError::invalid(format!(
                "cannot discard '{}' ({}) from the worktree",
                path.display(),
                file.status_label()
            )));
        }
        validate_discard_path(path)?;
        let previous = file.previous_path();
        if let Some(previous) = previous {
            validate_discard_path(previous)?;
        }
        let restore_path = previous.unwrap_or(path);
        self.check_root()?;
        let repository =
            Repository::open_ext(&self.root, RepositoryOpenFlags::NO_SEARCH, [] as [&Path; 0])
                .map_err(|source| {
                    CommandError::invalid(format!("cannot open the worktree: {source}"))
                })?;
        for git_dir in [repository.path(), repository.commondir()] {
            let git_dir = git_dir.canonicalize().map_err(|source| {
                CommandError::io("resolve Git metadata directory", git_dir, source)
            })?;
            if self.root.join(path).starts_with(&git_dir)
                || self.root.join(restore_path).starts_with(&git_dir)
            {
                return Err(CommandError::invalid("cannot discard changes inside Git metadata"));
            }
        }

        let metadata = self.inspect_discard_path(path)?;
        if let Some(metadata) = &metadata
            && (!(metadata.is_file() || metadata.is_symlink()) || !self.has_exact_name(path)?)
        {
            return Err(unsafe_worktree_path(path));
        }
        if let Some(previous) = previous {
            if metadata.is_none() {
                return Err(stale_change(path));
            }
            if self.inspect_discard_path(previous)?.is_some() && self.has_exact_name(previous)? {
                return Err(occupied_path(previous));
            }
        }

        let statuses = change_statuses(&repository).map_err(|source| {
            CommandError::invalid(format!("cannot read worktree status: {source}"))
        })?;
        let is_current = statuses.iter().any(|entry| {
            !entry.status().is_conflicted()
                && entry.index_to_workdir().is_some_and(|delta| {
                    delta.status() == file.status()
                        && delta_path(&delta) == Some(path)
                        && previous.is_none_or(|old_path| delta.old_file().path() == Some(old_path))
                        && delta.new_file().mode() != FileMode::Commit
                })
        });
        if !is_current {
            return Err(stale_change(path));
        }
        let index = repository
            .index()
            .map_err(|source| CommandError::invalid(format!("cannot read the index: {source}")))?;
        validate_discard_index(&index, restore_path, previous.map(|_| path))?;

        if let Some(previous) = previous {
            self.discard_worktree_rename(previous, path)
        } else {
            self.restore_worktree_path(path)
        }
    }

    fn inspect_discard_path(
        &self,
        path: impl AsRef<Path>,
    ) -> Result<Option<Metadata>, CommandError> {
        let path = path.as_ref();
        let mut relative = PathBuf::new();
        let mut components = path.components().peekable();
        while let Some(component) = components.next() {
            relative.push(component);
            let full_path = self.root.join(&relative);
            let Some(metadata) = worktree_metadata(&full_path)? else { return Ok(None) };
            if components.peek().is_none() {
                return Ok(Some(metadata));
            }
            if !metadata.is_dir()
                || !self.has_exact_name(&relative)?
                || worktree_metadata(full_path.join(".git"))?.is_some()
            {
                return Err(unsafe_worktree_path(relative));
            }
        }
        Ok(None)
    }

    fn has_exact_name(&self, path: impl AsRef<Path>) -> Result<bool, CommandError> {
        let path = path.as_ref();
        let Some(name) = path.file_name() else { return Err(unsafe_worktree_path(path)) };
        let parent = self.root.join(path.parent().unwrap_or_else(|| Path::new("")));
        let entries = fs::read_dir(&parent)
            .map_err(|source| CommandError::io("inspect the path spelling", &parent, source))?;
        for entry in entries {
            let entry = entry
                .map_err(|source| CommandError::io("inspect the path spelling", &parent, source))?;
            if entry.file_name() == name {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn restore_worktree_path(&self, path: impl AsRef<Path>) -> Result<(), CommandError> {
        let path = path.as_ref();
        self.checked(
            "restore the selected worktree path from the index",
            self.command()
                .args([
                    "--literal-pathspecs",
                    "restore",
                    "--worktree",
                    "--overlay",
                    "--no-recurse-submodules",
                    "--",
                ])
                .arg(path),
        )?;
        Ok(())
    }

    fn discard_worktree_rename(
        &self,
        previous: impl AsRef<Path>,
        destination: impl AsRef<Path>,
    ) -> Result<(), CommandError> {
        let previous = previous.as_ref();
        let destination = destination.as_ref();
        let full_destination = self.root.join(destination);
        let parent = full_destination.parent().ok_or_else(|| unsafe_worktree_path(destination))?;
        let backup = tempfile::Builder::new()
            .prefix(".arbor-discard-")
            .tempdir_in(parent)
            .map_err(|source| CommandError::io("create a rename backup", parent, source))?;
        let saved = backup.path().join("destination");
        fs::rename(&full_destination, &saved).map_err(|source| {
            CommandError::io("back up the renamed file", &full_destination, source)
        })?;

        let restore = (|| {
            let metadata = worktree_metadata(&saved)?.ok_or_else(|| stale_change(destination))?;
            if !metadata.is_file() && !metadata.is_symlink() {
                return Err(unsafe_worktree_path(destination));
            }
            if self.inspect_discard_path(previous)?.is_some() {
                return Err(occupied_path(previous));
            }
            self.restore_worktree_path(previous)
        })();
        if let Err(restore_error) = restore {
            let rollback = self.inspect_discard_path(destination).and_then(|metadata| {
                if metadata.is_some() {
                    return Err(occupied_path(destination));
                }
                fs::rename(&saved, &full_destination).map_err(|source| {
                    CommandError::io("put the renamed file back", &full_destination, source)
                })
            });
            if let Err(rollback_error) = rollback {
                let backup_path = backup.keep();
                return Err(CommandError::invalid(format!(
                    "{restore_error}; {rollback_error}; the renamed file was saved at '{}'",
                    backup_path.join("destination").display()
                )));
            }
            return Err(restore_error);
        }
        let backup_path = backup.path().to_owned();
        backup
            .close()
            .map_err(|source| CommandError::io("remove the rename backup", backup_path, source))
    }
}

fn validate_discard_path(path: impl AsRef<Path>) -> Result<(), CommandError> {
    let path = path.as_ref();
    let name = path.as_os_str().as_encoded_bytes();
    if path.components().any(|component| !matches!(component, Component::Normal(_)))
        || name.contains(&0)
        || (cfg!(windows) && name.iter().any(|&b| matches!(b, b'\\' | b':')))
        || name
            .split(|&b| b == b'/')
            .any(|part| matches!(part, b"" | b"." | b"..") || part.eq_ignore_ascii_case(b".git"))
    {
        return Err(CommandError::invalid(format!("invalid Git path '{}'", path.display())));
    }
    Ok(())
}

fn validate_discard_index(
    index: &Index,
    restore_path: impl AsRef<Path>,
    destination: Option<&Path>,
) -> Result<(), CommandError> {
    const STAGE_MASK: u16 = 0x3000;
    let restore_path = restore_path.as_ref();
    let restore = restore_path.as_os_str().as_encoded_bytes();
    let destination = destination.map(|path| path.as_os_str().as_encoded_bytes());
    let mut tracked = false;
    for entry in index.iter() {
        let name = entry.path.as_slice();
        if destination.is_some_and(|path| paths_overlap(path, name))
            || (name != restore && paths_overlap(restore, name))
        {
            return Err(CommandError::invalid(format!(
                "the discard overlaps indexed path '{}'",
                String::from_utf8_lossy(name)
            )));
        }
        if name != restore {
            continue;
        }
        let flags = IndexEntryExtendedFlag::from_bits_retain(entry.flags_extended);
        if tracked
            || entry.flags & STAGE_MASK != 0
            || !matches!(entry.mode, 0o100644 | 0o100755 | 0o120000)
            || flags.intersects(
                IndexEntryExtendedFlag::INTENT_TO_ADD | IndexEntryExtendedFlag::SKIP_WORKTREE,
            )
        {
            return Err(CommandError::invalid(format!(
                "'{}' is not a restorable staged file",
                restore_path.display()
            )));
        }
        tracked = true;
    }
    if !tracked {
        return Err(CommandError::invalid(format!(
            "'{}' is no longer present in the index",
            restore_path.display()
        )));
    }
    Ok(())
}

fn paths_overlap(a: &[u8], b: &[u8]) -> bool {
    a == b
        || a.strip_prefix(b).is_some_and(|suffix| suffix.starts_with(b"/"))
        || b.strip_prefix(a).is_some_and(|suffix| suffix.starts_with(b"/"))
}

fn worktree_metadata(path: impl AsRef<Path>) -> Result<Option<Metadata>, CommandError> {
    let path = path.as_ref();
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(CommandError::io("inspect the worktree path", path, source)),
    }
}

fn unsafe_worktree_path(path: impl AsRef<Path>) -> CommandError {
    let path = path.as_ref();
    CommandError::invalid(format!("'{}' is not a safe worktree path to discard", path.display()))
}

fn occupied_path(path: impl AsRef<Path>) -> CommandError {
    let path = path.as_ref();
    CommandError::invalid(format!("'{}' is occupied in the worktree", path.display()))
}

fn stale_change(path: impl AsRef<Path>) -> CommandError {
    let path = path.as_ref();
    CommandError::invalid(format!(
        "the change at '{}' is stale; refresh the changes",
        path.display()
    ))
}
