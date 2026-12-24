use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use git2::{DiffFindOptions, DiffOptions, ErrorCode, Patch, Repository};

use crate::i18n;
use crate::repository::ChangeGroup;
use crate::repository::diff_patch::{DiffPatch, PatchDirection, PatchScope};

mod discard;
mod error;
mod validate;

#[cfg(test)]
mod tests;

pub use self::error::{GitOperationError, Result};
use self::validate::{repository_root, validate_patch_for_write, validate_target};

static GIT_WRITE: Mutex<()> = Mutex::new(());

#[derive(Clone)]
pub struct DiffRequest {
    directory: PathBuf,
    path: PathBuf,
    group: ChangeGroup,
    patch: Arc<String>,
    scope: PatchScope,
    action: DiffAction,
}

impl DiffRequest {
    pub fn new(
        directory: impl Into<PathBuf>,
        path: impl Into<PathBuf>,
        group: ChangeGroup,
        patch: impl Into<Arc<String>>,
        scope: PatchScope,
        action: DiffAction,
    ) -> Self {
        Self {
            directory: directory.into(),
            path: path.into(),
            group,
            patch: patch.into(),
            scope,
            action,
        }
    }

    pub fn execute(&self) -> Result<()> {
        let _guard = GIT_WRITE.lock().map_err(|_| GitOperationError::write_lock_poisoned())?;
        execute(
            &self.directory,
            &self.path,
            self.group,
            self.patch.as_str(),
            &self.scope,
            self.action,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffAction {
    Stage,
    Unstage,
    DiscardBlock,
}

impl DiffAction {
    pub fn stage() -> Self {
        Self::Stage
    }

    pub fn unstage() -> Self {
        Self::Unstage
    }

    pub fn discard_block() -> Self {
        Self::DiscardBlock
    }
}

fn read_file_patch(
    cwd: impl AsRef<Path>,
    path: impl AsRef<Path>,
    group: ChangeGroup,
) -> Result<String> {
    let cwd = cwd.as_ref();
    let path = path.as_ref();
    let repository = Repository::discover(cwd)
        .map_err(|source| GitOperationError::git(i18n::discover_repo(), cwd, source))?;
    let mut options = DiffOptions::new();
    options
        .update_index(false)
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .show_untracked_content(true);
    let mut diff = match group {
        ChangeGroup::Staged => {
            let tree = match repository.head() {
                Ok(head) => Some(head.peel_to_tree().map_err(|source| {
                    GitOperationError::git(i18n::read_head_tree(), cwd, source)
                })?),
                Err(error) if error.code() == ErrorCode::UnbornBranch => None,
                Err(error) => {
                    return Err(GitOperationError::git(i18n::read_head(), cwd, error));
                },
            };
            repository
                .diff_tree_to_index(tree.as_ref(), None, Some(&mut options))
                .map_err(|source| GitOperationError::git(i18n::read_staged(), path, source))?
        },
        ChangeGroup::Unstaged => repository
            .diff_index_to_workdir(None, Some(&mut options))
            .map_err(|source| GitOperationError::git(i18n::read_unstaged(), path, source))?,
    };
    let mut find = DiffFindOptions::new();
    find.renames(true).for_untracked(true);
    diff.find_similar(Some(&mut find))
        .map_err(|source| GitOperationError::git(i18n::find_renames(), path, source))?;
    let mut output = Vec::new();
    let mut matches = 0;
    for (index, delta) in diff.deltas().enumerate() {
        if delta.old_file().path() != Some(path) && delta.new_file().path() != Some(path) {
            continue;
        }
        matches += 1;
        let mut patch = Patch::from_diff(&diff, index)
            .map_err(|source| GitOperationError::git(i18n::read_patch(), path, source))?
            .ok_or_else(GitOperationError::patch_unavailable)?;
        output.extend_from_slice(
            &patch
                .to_buf()
                .map_err(|source| GitOperationError::git(i18n::serialize_patch(), path, source))?,
        );
    }
    if matches != 1 {
        return Err(GitOperationError::ambiguous_file_changes());
    }
    String::from_utf8(output).map_err(GitOperationError::non_utf8_write_patch)
}

fn execute(
    cwd: impl AsRef<Path>,
    path: impl AsRef<Path>,
    group: ChangeGroup,
    expected_patch: impl AsRef<str>,
    scope: &PatchScope,
    action: DiffAction,
) -> Result<()> {
    let cwd = cwd.as_ref();
    let path = path.as_ref();
    let expected_patch = expected_patch.as_ref();
    if !matches!(
        (group, action),
        (ChangeGroup::Unstaged, DiffAction::Stage | DiffAction::DiscardBlock)
            | (ChangeGroup::Staged, DiffAction::Unstage)
    ) {
        return Err(GitOperationError::invalid_action_group());
    }
    if action == DiffAction::DiscardBlock && !matches!(scope, PatchScope::Block(_)) {
        return Err(GitOperationError::invalid_discard_scope());
    }
    let repository = Repository::discover(cwd)
        .map_err(|source| GitOperationError::git(i18n::discover_repo(), cwd, source))?;
    let root = repository_root(&repository)?;
    validate_target(&repository, &root, path)?;
    let current = read_file_patch(&root, path, group)?;
    if current != expected_patch {
        return Err(GitOperationError::stale_diff());
    }
    validate_patch_for_write(current.as_str())?;
    let model = DiffPatch::parse(current.as_str()).map_err(GitOperationError::from)?;
    if action == DiffAction::DiscardBlock {
        return discard::discard_block(&repository, &root, path, &model, scope, current.as_str());
    }
    let direction = if action == DiffAction::Stage {
        PatchDirection::forward()
    } else {
        PatchDirection::reverse()
    };
    let patch = model.selected_patch(scope, direction).map_err(GitOperationError::from)?;
    run_apply(&root, patch.as_str(), true)?;
    validate_target(&repository, &root, path)?;
    if read_file_patch(&root, path, group)? != current {
        return Err(GitOperationError::diff_changed_before_apply());
    }
    run_apply(&root, patch.as_str(), false).map_err(GitOperationError::applying_partial_index_patch)
}

fn run_apply(root: impl AsRef<Path>, patch: impl AsRef<str>, check: bool) -> Result<()> {
    let root = root.as_ref();
    let patch = patch.as_ref();
    let mut command = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(key);
        }
    }
    command.env("LC_ALL", "C");
    command.arg("-C").arg(root).args([
        "-c",
        "core.autocrlf=false",
        "apply",
        "--verbose",
        "--whitespace=nowarn",
        "--cached",
    ]);
    if check {
        command.arg("--check");
    }
    command.arg("-").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(GitOperationError::starting_git_apply)?;

    let input: Result<()> = (|| {
        child
            .stdin
            .take()
            .ok_or_else(GitOperationError::apply_stdin_unavailable)?
            .write_all(patch.as_bytes())
            .map_err(|source| GitOperationError::io(i18n::send_patch(), root, source))?;
        Ok(())
    })();
    let output =
        child.wait_with_output().map_err(|source| GitOperationError::wait_apply(check, source))?;
    input.map_err(|source| GitOperationError::send_patch(check, source))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(GitOperationError::apply_failed(check, output.status, stderr.into_owned()));
    }
    if stderr.lines().any(hunk_has_offset) {
        return Err(GitOperationError::apply_offset(check, stderr.into_owned()));
    }
    Ok(())
}

fn hunk_has_offset(line: impl AsRef<str>) -> bool {
    let line = line.as_ref();
    let Some(rest) = line.strip_prefix("Hunk #") else { return false };
    let Some((number, rest)) = rest.split_once(" succeeded at ") else { return false };
    let Some((position, diagnostic)) = rest.split_once(" (offset ") else { return false };
    let Some(offset) =
        diagnostic.strip_suffix(" lines).").or_else(|| diagnostic.strip_suffix(" line)."))
    else {
        return false;
    };
    number.parse::<u32>().is_ok()
        && position.parse::<u32>().is_ok()
        && offset.parse::<i64>().is_ok()
}
