use std::path::PathBuf;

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
    pub fn discovery(path: impl Into<PathBuf>, source: git2::Error) -> Self {
        if source.code() == ErrorCode::NotFound {
            Self::NotRepository(path.into())
        } else {
            Self::git("discover repository", path, source)
        }
    }

    pub fn absolute(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Absolute { path: path.into(), source }
    }

    pub fn git(action: &'static str, path: impl Into<PathBuf>, source: git2::Error) -> Self {
        Self::Git { action, path: path.into(), source }
    }

    pub fn no_worktree(path: impl Into<PathBuf>) -> Self {
        Self::NoWorktree(path.into())
    }

    pub fn conflict(path: impl Into<PathBuf>) -> Self {
        Self::Conflict(path.into())
    }

    pub fn unreadable(path: impl Into<PathBuf>) -> Self {
        Self::Unreadable(path.into())
    }

    pub fn patch(path: impl Into<PathBuf>, source: DiffParseError) -> Self {
        Self::Patch { path: path.into(), source }
    }
}
