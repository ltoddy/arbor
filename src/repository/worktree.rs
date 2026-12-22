use std::path::{Path, PathBuf};

use git2::{Repository, RepositoryOpenFlags};

use crate::repository::error::RepositoryError;

pub fn check_worktree(path: impl AsRef<Path>) -> Result<(), RepositoryError> {
    discover_worktree(path).map(|_| ())
}

pub fn discover_worktree(path: impl AsRef<Path>) -> Result<(Repository, PathBuf), RepositoryError> {
    let path = absolute_path(path)?;
    let repository = Repository::open_ext(&path, RepositoryOpenFlags::CROSS_FS, [] as [&Path; 0])
        .map_err(|source| RepositoryError::discovery(&path, source))?;
    let root = repository.workdir().ok_or_else(|| RepositoryError::no_worktree(&path))?.to_owned();
    Ok((repository, root))
}

pub fn absolute_path(path: impl AsRef<Path>) -> Result<PathBuf, RepositoryError> {
    std::path::absolute(path.as_ref())
        .map_err(|source| RepositoryError::absolute(path.as_ref(), source))
}
