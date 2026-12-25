use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::{fs, io, iter};

use crate::repository::git_worktree::{CommandError, GitWorktree, nul_records};
use crate::repository::worktree::{ChangeGroup, FileChange};

impl GitWorktree {
    pub fn set_included<'file>(
        &self,
        files: impl IntoIterator<Item = &'file FileChange>,
        group: ChangeGroup,
    ) -> Result<(), CommandError> {
        let mut paths = BTreeSet::new();
        for file in files {
            if file.group() == group || !file.is_includable() {
                return Err(CommandError::invalid(format!(
                    "cannot move '{}' ({}) to the requested change group",
                    file.path().display(),
                    file.status_label()
                )));
            }
            for path in iter::once(file.path()).chain(file.previous_path()) {
                let name = path.as_os_str().as_encoded_bytes();
                if path.is_absolute()
                    || name.contains(&0)
                    || name.split(|&b| b == b'/').any(|part| matches!(part, b"" | b"." | b".."))
                {
                    return Err(CommandError::invalid(format!(
                        "invalid Git path '{}'",
                        path.display()
                    )));
                }
                paths.insert(path);
            }
        }

        if paths.is_empty() {
            return Ok(());
        }
        let selected = paths.iter().map(|path| path.as_os_str().as_encoded_bytes()).collect();
        let gitlinks = self.check_index_paths(&paths, &selected)?;
        match group {
            ChangeGroup::Staged => {
                let mut names_by_parent = BTreeMap::new();
                for path in &paths {
                    let full_path = self.root.join(path);
                    match fs::symlink_metadata(&full_path) {
                        Ok(metadata)
                            if metadata.is_dir()
                                && !gitlinks.contains(path.as_os_str().as_encoded_bytes()) =>
                        {
                            return Err(CommandError::invalid(format!(
                                "'{}' is a directory; refresh the changes and select its files",
                                path.display()
                            )));
                        },
                        Ok(_) => {
                            for entry in path.ancestors() {
                                let (Some(parent), Some(name)) =
                                    (entry.parent(), entry.file_name())
                                else {
                                    break;
                                };
                                names_by_parent
                                    .entry(parent)
                                    .or_insert_with(BTreeSet::new)
                                    .insert(name);
                            }
                        },
                        Err(error)
                            if matches!(
                                error.kind(),
                                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                            ) => {},
                        Err(error) => {
                            return Err(CommandError::io(
                                "inspect selected path",
                                full_path,
                                error,
                            ));
                        },
                    }
                }
                for (parent, names) in names_by_parent {
                    self.check_path_spellings(parent, names)?;
                }
                self.checked(
                    "stage selected files",
                    self.literal_command()
                        .args(["-c", "core.ignoreCase=false", "add", "--no-ignore-errors", "--"])
                        .args(paths),
                )?;
            },
            ChangeGroup::Unstaged => {
                let deleted = self.checked(
                    "check paths removed from the index",
                    self.literal_command()
                        .args([
                            "diff",
                            "--cached",
                            "--name-only",
                            "-z",
                            "--no-renames",
                            "--no-ext-diff",
                            "--ignore-submodules=none",
                            "--diff-filter=D",
                            "--",
                        ])
                        .args(&paths),
                )?;
                if nul_records(&deleted).any(|path| !selected.contains(path)) {
                    return Err(CommandError::invalid(
                        "unstaging would restore paths outside the selection",
                    ));
                }
                self.checked(
                    "unstage selected files",
                    self.literal_command().args(["reset", "-q", "--no-refresh", "--"]).args(paths),
                )?;
            },
        }
        Ok(())
    }

    fn check_path_spellings(
        &self,
        parent: impl AsRef<Path>,
        mut names: BTreeSet<&OsStr>,
    ) -> Result<(), CommandError> {
        let parent = parent.as_ref();
        let full_parent = self.root.join(parent);
        let read_error = |source| CommandError::io("inspect selected path", &full_parent, source);
        for entry in fs::read_dir(&full_parent).map_err(read_error)? {
            names.remove(entry.map_err(read_error)?.file_name().as_os_str());
            if names.is_empty() {
                return Ok(());
            }
        }
        let missing =
            names.first().ok_or_else(|| CommandError::invalid("missing path spelling"))?;
        Err(CommandError::invalid(format!(
            "'{}' no longer matches the worktree path spelling; refresh the changes",
            parent.join(missing).display()
        )))
    }

    fn check_index_paths<'path>(
        &self,
        paths: &BTreeSet<&'path Path>,
        selected: &BTreeSet<&'path [u8]>,
    ) -> Result<BTreeSet<&'path [u8]>, CommandError> {
        let parents: BTreeSet<_> = paths
            .iter()
            .flat_map(|path| path.ancestors().skip(1))
            .filter(|path| !path.as_os_str().is_empty())
            .collect();
        let mut command = self.command();
        command.args(["ls-files", "--stage", "-z", "--"]);
        command.args(paths.iter().map(literal_pathspec));
        command.args(
            parents
                .iter()
                .filter(|path| !selected.contains(path.as_os_str().as_encoded_bytes()))
                .map(ancestor_pathspec),
        );
        let index = self.checked("read the selected index paths", &mut command)?;
        let parents: BTreeSet<_> =
            parents.iter().map(|path| path.as_os_str().as_encoded_bytes()).collect();
        let mut gitlinks = BTreeSet::new();
        for record in nul_records(&index) {
            let mut fields = record.splitn(2, |&b| b == b'\t');
            let (Some(status), Some(path)) = (fields.next(), fields.next()) else {
                return Err(CommandError::invalid("Git returned a malformed index entry"));
            };
            if let Some(&selected_path) = selected.get(path) {
                if !status.ends_with(b" 0") {
                    return Err(CommandError::invalid(format!(
                        "'{}' has unresolved conflicts",
                        String::from_utf8_lossy(path)
                    )));
                }
                if status.starts_with(b"160000 ") {
                    gitlinks.insert(selected_path);
                }
            } else if parents.contains(path)
                || path.iter().enumerate().any(|(i, &b)| b == b'/' && selected.contains(&path[..i]))
            {
                return Err(CommandError::invalid(format!(
                    "the selection overlaps indexed path '{}'",
                    String::from_utf8_lossy(path)
                )));
            }
        }
        Ok(gitlinks)
    }
}

fn literal_pathspec(path: impl AsRef<Path>) -> OsString {
    let path = path.as_ref();
    let mut spec = OsString::from(":(top,literal)");
    spec.push(path);
    spec
}

fn ancestor_pathspec(path: impl AsRef<Path>) -> OsString {
    let path = path.as_ref();
    let Some(text) = path.to_str() else { return literal_pathspec(path) };
    let Some(last) = text.chars().next_back().filter(char::is_ascii) else {
        return literal_pathspec(path);
    };
    let mut spec = String::from(":(top,glob)");
    for ch in text[..text.len() - last.len_utf8()].chars() {
        if matches!(ch, '\\' | '*' | '?' | '[' | ']') {
            spec.push('\\');
        }
        spec.push(ch);
    }
    spec.push('?');
    spec.into()
}
