use std::path::PathBuf;

use crate::i18n;
use crate::repository::{self, CommitMode, Upstream};

pub fn commit_then_push(
    root: PathBuf,
    message: String,
    mode: CommitMode,
    target: Option<Upstream>,
) -> Result<Option<String>, repository::CommandError> {
    if let Some(target) = &target {
        repository::validate_upstream(&root, target)?;
    }
    repository::commit(&root, &message, mode)?;
    Ok(target.and_then(|target| {
        repository::push(&root, &target)
            .err()
            .map(|error| i18n::commit_push_failed(error.to_string()))
    }))
}
