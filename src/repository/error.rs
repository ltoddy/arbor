use std::path::{Path, PathBuf};

use git2::ErrorCode;
use gpui_kit::component::diff::DiffParseError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RepositoryError {
    #[error("cannot resolve path '{path}': {source}")]
    Absolute {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot {action} at '{path}': {source}")]
    Git {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: git2::Error,
    },
    #[error("'{0}' is not in a Git repository")]
    NotRepository(PathBuf),
    #[error("'{0}' has no Git working tree")]
    NoWorktree(PathBuf),
    #[error("'{0}' has unresolved merge conflicts and cannot be shown as a two-way diff")]
    Conflict(PathBuf),
    #[error("cannot read '{0}' from the working tree")]
    Unreadable(PathBuf),
    #[error("cannot parse the patch for '{path}': {source}")]
    Patch {
        path: PathBuf,
        #[source]
        source: DiffParseError,
    },
}

impl RepositoryError {
    pub fn discovery(path: impl AsRef<Path>, source: git2::Error) -> Self {
        let path = path.as_ref();
        if source.code() == ErrorCode::NotFound {
            Self::NotRepository(path.to_owned())
        } else {
            Self::git("discover repository", path, source)
        }
    }

    pub fn absolute(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Absolute { path: path.as_ref().to_owned(), source }
    }

    pub fn git(action: &'static str, path: impl AsRef<Path>, source: git2::Error) -> Self {
        Self::Git { action, path: path.as_ref().to_owned(), source }
    }

    pub fn no_worktree(path: impl AsRef<Path>) -> Self {
        Self::NoWorktree(path.as_ref().to_owned())
    }

    pub fn conflict(path: impl AsRef<Path>) -> Self {
        Self::Conflict(path.as_ref().to_owned())
    }

    pub fn unreadable(path: impl AsRef<Path>) -> Self {
        Self::Unreadable(path.as_ref().to_owned())
    }

    pub fn patch(path: impl AsRef<Path>, source: DiffParseError) -> Self {
        Self::Patch { path: path.as_ref().to_owned(), source }
    }
}
