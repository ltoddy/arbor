use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Output};
use std::{fmt, io};

use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitMode {
    Create,
    Amend,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Upstream {
    pub root: PathBuf,
    pub branch: String,
    pub remote: String,
    pub destination: String,
    push_url: Vec<u8>,
    label: String,
}

impl Upstream {
    pub fn new(
        root: PathBuf,
        branch: String,
        remote: String,
        destination: String,
        push_url: Vec<u8>,
    ) -> Self {
        let name = destination.strip_prefix("refs/heads/").unwrap_or(&destination);
        let label = format!("{remote}/{name}");
        Self { root, branch, remote, destination, push_url, label }
    }

    pub fn label(&self) -> &str {
        &self.label
    }
}

impl fmt::Debug for Upstream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Upstream")
            .field("root", &self.root)
            .field("branch", &self.branch)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Error)]
pub enum CommandError {
    #[error("cannot {action} at '{path}': {source}")]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("cannot run system Git to {action} at '{path}': {source}")]
    StartGit {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Git could not {action} ({status}): {detail}")]
    Git { action: &'static str, status: ExitStatus, detail: String },
    #[error("{0}")]
    Invalid(String),
}

impl CommandError {
    pub fn io(action: &'static str, path: impl AsRef<Path>, source: io::Error) -> Self {
        Self::Io { action, path: path.as_ref().to_owned(), source }
    }

    pub fn start_git(action: &'static str, path: impl AsRef<Path>, source: io::Error) -> Self {
        Self::StartGit { action, path: path.as_ref().to_owned(), source }
    }

    pub fn git(action: &'static str, output: Output) -> Self {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = match (stderr.trim(), stdout.trim()) {
            ("", "") => "no diagnostic from Git".to_owned(),
            ("", text) | (text, "") => text.to_owned(),
            (stderr, stdout) => format!("{stderr}\n{stdout}"),
        };
        Self::Git { action, status: output.status, detail }
    }

    pub fn invalid(detail: impl Into<String>) -> Self {
        Self::Invalid(detail.into())
    }
}
