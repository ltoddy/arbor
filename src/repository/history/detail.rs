use git2::{Commit, Diff, DiffFindOptions, DiffOptions, Repository};

use crate::repository::history::model::CommitFile;

pub fn commit_author(commit: &Commit<'_>) -> String {
    String::from_utf8_lossy(commit.author().name_bytes()).into_owned()
}

pub fn commit_diff<'repo>(
    repository: &'repo Repository,
    commit: &Commit<'repo>,
    file: Option<&CommitFile>,
) -> Result<Diff<'repo>, git2::Error> {
    let tree = commit.tree()?;
    let parent_tree =
        if commit.parent_count() == 0 { None } else { Some(commit.parent(0)?.tree()?) };
    let mut options = DiffOptions::new();
    options.include_typechange(true).old_prefix("a/")?.new_prefix("b/")?;
    if let Some(file) = file {
        options.disable_pathspec_match(true).pathspec(file.path())?;
        if let Some(previous) = file.previous_path() {
            options.pathspec(previous)?;
        }
    }
    let mut diff =
        repository.diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), Some(&mut options))?;
    if file.is_none_or(|file| file.previous_path().is_some()) {
        let mut find = DiffFindOptions::new();
        diff.find_similar(Some(find.renames(true)))?;
    }
    Ok(diff)
}

pub fn decode_patch_path_bytes(patch: &[u8]) -> Vec<u8> {
    let header_end =
        patch.windows(4).position(|bytes| bytes == b"\n@@ ").map_or(patch.len(), |ix| ix + 1);
    let (mut header, hunks) = patch.split_at(header_end);
    let mut decoded = Vec::with_capacity(patch.len());
    while let Some((&byte, rest)) = header.split_first() {
        header = rest;
        if byte == b'\\' {
            if let [a @ b'2'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', tail @ ..] = rest {
                decoded.push((*a - b'0') * 64 + (*b - b'0') * 8 + (*c - b'0'));
                header = tail;
                continue;
            }
            if let Some((&escaped, tail)) = rest.split_first() {
                decoded.extend([byte, escaped]);
                header = tail;
                continue;
            }
        }
        decoded.push(byte);
    }
    decoded.extend_from_slice(hunks);
    decoded
}
