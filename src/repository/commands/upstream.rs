use std::path::Path;

use crate::repository::commands::model::{CommandError, Upstream};
use crate::repository::commands::runner::GitWorktree;

pub fn upstream(root: impl AsRef<Path>) -> Result<Upstream, CommandError> {
    GitWorktree::open(root)?.upstream()
}

pub fn validate_upstream(root: impl AsRef<Path>, target: &Upstream) -> Result<(), CommandError> {
    validate_push(root, target).map(|_| ())
}

pub fn validate_push(
    root: impl AsRef<Path>,
    target: &Upstream,
) -> Result<GitWorktree, CommandError> {
    let git = GitWorktree::open(root)?;
    if git.root != target.root || git.upstream()? != *target {
        return Err(CommandError::invalid(
            "the branch or upstream changed; confirm the push again",
        ));
    }
    Ok(git)
}
