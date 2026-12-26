use std::path::Path;

use git2::{
    Delta, Diff, DiffDelta, DiffFindOptions, DiffOptions, ErrorCode, FileMode, Index, Patch,
    Repository,
};
use thiserror::Error;

use crate::repository::worktree::ChangeGroup;

pub const PATCH_CONTEXT_LINES: u32 = 3;

pub fn print_patch(
    patch: &mut Patch<'_>,
    mut write: impl FnMut(&[u8], &[u8]) -> bool,
) -> Result<(), git2::Error> {
    patch.print(&mut |delta, _, line| {
        let bytes = line.content();
        match line.origin() {
            'F' => match quote_rename_header(&delta, bytes) {
                Some(header) => write(b"", &header),
                None => write(b"", bytes),
            },
            ' ' => write(b" ", bytes),
            '+' => write(b"+", bytes),
            '-' => write(b"-", bytes),
            _ => write(b"", bytes),
        }
    })
}

fn quote_rename_header(delta: &DiffDelta<'_>, header: &[u8]) -> Option<Vec<u8>> {
    if delta.status() != Delta::Renamed || delta.flags().is_binary() {
        return None;
    }
    let old = delta.old_file().path_bytes()?;
    let new = delta.new_file().path_bytes()?;
    if !old.contains(&b' ') && !new.contains(&b' ') {
        return None;
    }
    let mut quoted = Vec::with_capacity(header.len());
    for line in header.split_inclusive(|&byte| byte == b'\n') {
        if line.starts_with(b"diff --git ") {
            quoted.extend_from_slice(b"diff --git ");
            append_quoted_path(&mut quoted, b"a/", old);
            quoted.push(b' ');
            append_quoted_path(&mut quoted, b"b/", new);
        } else if line.starts_with(b"rename from ") {
            quoted.extend_from_slice(b"rename from ");
            append_quoted_path(&mut quoted, b"", old);
        } else if line.starts_with(b"rename to ") {
            quoted.extend_from_slice(b"rename to ");
            append_quoted_path(&mut quoted, b"", new);
        } else if line.starts_with(b"--- a/") || line.starts_with(b"--- \"a/") {
            quoted.extend_from_slice(b"--- ");
            append_quoted_path(&mut quoted, b"a/", old);
        } else if line.starts_with(b"+++ b/") || line.starts_with(b"+++ \"b/") {
            quoted.extend_from_slice(b"+++ ");
            append_quoted_path(&mut quoted, b"b/", new);
        } else {
            quoted.extend_from_slice(line);
            continue;
        }
        quoted.push(b'\n');
    }
    Some(quoted)
}

fn append_quoted_path(output: &mut Vec<u8>, prefix: &[u8], path: &[u8]) {
    output.push(b'"');
    output.extend_from_slice(prefix);
    for &byte in path {
        match byte {
            b'"' | b'\\' => output.extend_from_slice(&[b'\\', byte]),
            b' '..=b'~' => output.push(byte),
            _ => output.extend_from_slice(&[
                b'\\',
                b'0' + (byte >> 6),
                b'0' + ((byte >> 3) & 7),
                b'0' + (byte & 7),
            ]),
        }
    }
    output.push(b'"');
}

pub fn is_regular_file_mode(mode: FileMode) -> bool {
    matches!(mode, FileMode::Blob | FileMode::BlobExecutable)
}

pub fn rename_paths<'diff>(delta: &DiffDelta<'diff>) -> Option<(&'diff Path, &'diff Path)> {
    if delta.status() != Delta::Renamed {
        return None;
    }
    let old = delta.old_file().path()?;
    let new = delta.new_file().path()?;
    (old != new).then_some((old, new))
}

pub fn patch_options(context_lines: u32, path: Option<&Path>) -> Result<DiffOptions, git2::Error> {
    let mut options = DiffOptions::new();
    options
        .context_lines(context_lines)
        .update_index(false)
        .include_typechange(true)
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .show_untracked_content(true)
        .old_prefix("a/")?
        .new_prefix("b/")?;
    if let Some(path) = path {
        options.disable_pathspec_match(true).pathspec(path)?;
    }
    Ok(options)
}

#[derive(Debug, Error)]
pub enum ReadDiffError {
    #[error("cannot read HEAD: {0}")]
    Head(#[source] git2::Error),
    #[error("cannot read HEAD tree: {0}")]
    HeadTree(#[source] git2::Error),
    #[error("cannot read diff: {0}")]
    Diff(#[source] git2::Error),
}

impl ReadDiffError {
    fn head(source: git2::Error) -> Self {
        Self::Head(source)
    }

    fn head_tree(source: git2::Error) -> Self {
        Self::HeadTree(source)
    }

    fn diff(source: git2::Error) -> Self {
        Self::Diff(source)
    }

    pub fn into_source(self) -> git2::Error {
        match self {
            Self::Head(source) | Self::HeadTree(source) | Self::Diff(source) => source,
        }
    }
}

pub fn read_diff<'repository>(
    repository: &'repository Repository,
    index: Option<&Index>,
    group: ChangeGroup,
    options: &mut DiffOptions,
) -> Result<Diff<'repository>, ReadDiffError> {
    match group {
        ChangeGroup::Staged => {
            let tree = match repository.head() {
                Ok(head) => Some(head.peel_to_tree().map_err(ReadDiffError::head_tree)?),
                Err(error) if error.code() == ErrorCode::UnbornBranch => None,
                Err(error) => return Err(ReadDiffError::head(error)),
            };
            repository.diff_tree_to_index(tree.as_ref(), index, Some(options))
        },
        ChangeGroup::Unstaged => repository.diff_index_to_workdir(index, Some(options)),
    }
    .map_err(ReadDiffError::diff)
}

pub fn find_renames(diff: &mut Diff<'_>) -> Result<(), git2::Error> {
    let mut find = DiffFindOptions::new();
    diff.find_similar(Some(find.renames(true).for_untracked(true)))
}
