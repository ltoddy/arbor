use std::fs::{self, Metadata, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};

use git2::{
    FileMode, Index, IndexEntryExtendedFlag, ObjectType, Oid, Repository, RepositoryOpenFlags,
};

use crate::repository::git_worktree::{CommandError, GitWorktree};
use crate::repository::worktree::{FileChange, change_statuses, delta_path};

#[derive(Debug)]
pub struct DiscardSnapshot {
    root: PathBuf,
    file: FileChange,
    index: (Oid, u32),
    worktree: Option<WorktreeContent>,
}

impl DiscardSnapshot {
    fn new(
        root: impl Into<PathBuf>,
        file: FileChange,
        index: (Oid, u32),
        worktree: Option<WorktreeContent>,
    ) -> Self {
        let root = root.into();
        Self { root, file, index, worktree }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct WorktreeContent {
    blob: Oid,
    permissions: fs::Permissions,
    symlink: bool,
}

impl WorktreeContent {
    fn read(path: impl AsRef<Path>, metadata: &Metadata) -> Result<Self, CommandError> {
        let path = path.as_ref();
        let symlink = metadata.is_symlink();
        let blob = if symlink {
            let target = fs::read_link(path)
                .map_err(|source| CommandError::io("read the symlink target", path, source))?;
            Oid::hash_object(ObjectType::Blob, target.as_os_str().as_encoded_bytes())
        } else if metadata.is_file() {
            Oid::hash_file(ObjectType::Blob, path)
        } else {
            return Err(unsafe_worktree_path(path));
        }
        .map_err(|source| {
            CommandError::invalid(format!("cannot hash '{}': {source}", path.display()))
        })?;
        Ok(Self { blob, permissions: metadata.permissions(), symlink })
    }
}

impl GitWorktree {
    pub fn prepare_discard(&self, file: &FileChange) -> Result<DiscardSnapshot, CommandError> {
        let repository = self.discard_repository()?;
        let (index, worktree) = self.inspect_discard(&repository, file)?;
        Ok(DiscardSnapshot::new(self.root.clone(), file.clone(), index, worktree))
    }

    pub fn discard_confirmed(&self, snapshot: &DiscardSnapshot) -> Result<(), CommandError> {
        let file = &snapshot.file;
        let path = file.path();
        if self.root != snapshot.root || Self::resolve_root(&self.requested_root)? != self.root {
            return Err(stale_change(path));
        }
        let repository = self.discard_repository()?;
        let lock = repository.path().join("index.lock");
        OpenOptions::new().write(true).create_new(true).open(&lock).map_err(|source| {
            CommandError::io("lock the index before discarding", &lock, source)
        })?;
        let _lock = tempfile::TempPath::try_from_path(&lock)
            .map_err(|source| CommandError::io("guard the index lock", &lock, source))?;
        let (index, worktree) = self.inspect_discard(&repository, file)?;
        if index != snapshot.index || worktree != snapshot.worktree {
            return Err(stale_change(path));
        }
        let restore_path = file.previous_path().unwrap_or(path);
        if let Some(expected) = &worktree {
            self.replace_worktree_path(restore_path, path, expected)
        } else {
            self.restore_worktree_path(restore_path)
        }
    }

    fn discard_repository(&self) -> Result<Repository, CommandError> {
        self.check_root()?;
        Repository::open_ext(&self.root, RepositoryOpenFlags::NO_SEARCH, [] as [&Path; 0])
            .map_err(|source| CommandError::invalid(format!("cannot open the worktree: {source}")))
    }

    fn inspect_discard(
        &self,
        repository: &Repository,
        file: &FileChange,
    ) -> Result<((Oid, u32), Option<WorktreeContent>), CommandError> {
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

        let statuses = change_statuses(repository).map_err(|source| {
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
        let index = validate_discard_index(&index, restore_path, previous.map(|_| path))?;
        let worktree = self
            .inspect_discard_path(path)?
            .map(|metadata| {
                if !self.has_exact_name(path)? {
                    return Err(unsafe_worktree_path(path));
                }
                WorktreeContent::read(self.root.join(path), &metadata)
            })
            .transpose()?;
        if (file.status() == git2::Delta::Deleted) != worktree.is_none() {
            return Err(stale_change(path));
        }
        Ok((index, worktree))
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
        self.has_exact_path_name(path, name, "inspect the path spelling")
    }

    fn restore_worktree_path(&self, path: impl AsRef<Path>) -> Result<(), CommandError> {
        let path = path.as_ref();
        self.checked(
            "restore the selected worktree path from the index",
            self.command().args(["checkout-index", "--"]).arg(path),
        )?;
        Ok(())
    }

    fn replace_worktree_path(
        &self,
        previous: impl AsRef<Path>,
        destination: impl AsRef<Path>,
        expected: &WorktreeContent,
    ) -> Result<(), CommandError> {
        let previous = previous.as_ref();
        let destination = destination.as_ref();
        let full_destination = self.root.join(destination);
        let parent = full_destination.parent().ok_or_else(|| unsafe_worktree_path(destination))?;
        let backup = tempfile::Builder::new()
            .prefix(".arbor-discard-")
            .tempdir_in(parent)
            .map_err(|source| CommandError::io("create a worktree backup", parent, source))?;
        let saved = backup.path().join("destination");
        fs::rename(&full_destination, &saved).map_err(|source| {
            CommandError::io("back up the worktree file", &full_destination, source)
        })?;

        let restore = (|| {
            let metadata = worktree_metadata(&saved)?.ok_or_else(|| stale_change(destination))?;
            if WorktreeContent::read(&saved, &metadata)? != *expected {
                return Err(stale_change(destination));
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
                fs::hard_link(&saved, &full_destination).map_err(|source| {
                    CommandError::io("put the worktree file back", &full_destination, source)
                })
            });
            if let Err(rollback_error) = rollback {
                let backup_path = backup.keep();
                return Err(CommandError::invalid(format!(
                    "{restore_error}; {rollback_error}; the worktree file was saved at '{}'",
                    backup_path.join("destination").display()
                )));
            }
            return Err(restore_error);
        }
        let unchanged = worktree_metadata(&saved)
            .and_then(|metadata| {
                let metadata = metadata.ok_or_else(|| stale_change(destination))?;
                WorktreeContent::read(&saved, &metadata)
            })
            .is_ok_and(|actual| actual == *expected);
        if !unchanged {
            let backup_path = backup.keep().join("destination");
            return Err(CommandError::invalid(format!(
                "the worktree file changed during discard; it was saved at '{}'",
                backup_path.display()
            )));
        }
        let backup_path = backup.path().to_owned();
        backup
            .close()
            .map_err(|source| CommandError::io("remove the worktree backup", backup_path, source))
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
) -> Result<(Oid, u32), CommandError> {
    let restore_path = restore_path.as_ref();
    const STAGE_MASK: u16 = 0x3000;
    let restore = restore_path.as_os_str().as_encoded_bytes();
    let destination = destination.map(|path| path.as_os_str().as_encoded_bytes());
    let mut tracked = None;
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
        if tracked.is_some()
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
        tracked = Some((entry.id, entry.mode));
    }
    tracked.ok_or_else(|| {
        CommandError::invalid(format!(
            "'{}' is no longer present in the index",
            restore_path.display()
        ))
    })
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
