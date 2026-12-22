use std::path::Path;

use crate::repository::commands::model::{CommandError, CommitMode};
use crate::repository::commands::runner::GitWorktree;

pub fn commit(
    root: impl AsRef<Path>,
    message: impl AsRef<str>,
    mode: CommitMode,
) -> Result<(), CommandError> {
    let message = message.as_ref();
    if message.trim().is_empty() || message.contains('\0') {
        return Err(CommandError::invalid(
            "enter a nonempty commit message without NUL characters",
        ));
    }
    let git = GitWorktree::open(root)?;
    let mut command = git.command();
    command.arg("commit");
    if mode == CommitMode::Amend {
        command.arg("--amend");
    }
    git.checked("commit staged changes", command.args(["-m", message]))?;
    Ok(())
}
