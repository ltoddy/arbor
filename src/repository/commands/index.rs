use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::{fs, io, iter};

use crate::repository::commands::{CommandError, GitWorktree, nul_records};
use crate::repository::{ChangeGroup, FileChange};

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
        let gitlinks = self.check_index_paths(paths.iter().copied())?;
        match group {
            ChangeGroup::Staged => {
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
                        Ok(_) => self.check_path_spelling(path)?,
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
                let selected: BTreeSet<_> =
                    paths.iter().map(|path| path.as_os_str().as_encoded_bytes()).collect();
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

    fn literal_command(&self) -> Command {
        let mut command = self.command();
        command.arg("--literal-pathspecs");
        command
    }

    fn check_path_spelling(&self, path: impl AsRef<Path>) -> Result<(), CommandError> {
        let path = path.as_ref();
        for entry in path.ancestors() {
            let Some(name) = entry.file_name() else {
                break;
            };
            let parent = self.root.join(entry.parent().unwrap_or_else(|| Path::new("")));
            let entries = fs::read_dir(&parent)
                .map_err(|source| CommandError::io("inspect selected path", &parent, source))?;
            let mut exact = false;
            for entry in entries {
                let entry = entry
                    .map_err(|source| CommandError::io("inspect selected path", &parent, source))?;
                if entry.file_name() == name {
                    exact = true;
                    break;
                }
            }
            if !exact {
                return Err(CommandError::invalid(format!(
                    "'{}' no longer matches the worktree path spelling; refresh the changes",
                    path.display()
                )));
            }
        }
        Ok(())
    }

    fn check_index_paths<'path>(
        &self,
        paths: impl IntoIterator<Item = &'path Path>,
    ) -> Result<BTreeSet<&'path [u8]>, CommandError> {
        let mut selected = BTreeSet::new();
        let mut parents = BTreeSet::new();
        for path in paths {
            selected.insert(path.as_os_str().as_encoded_bytes());
            parents
                .extend(path.ancestors().skip(1).map(|path| path.as_os_str().as_encoded_bytes()));
        }
        let index =
            self.checked("read the index", self.command().args(["ls-files", "--stage", "-z"]))?;
        let mut gitlinks = BTreeSet::new();
        for record in nul_records(&index) {
            let Some(tab) = record.iter().position(|&b| b == b'\t') else {
                return Err(CommandError::invalid("Git returned a malformed index entry"));
            };
            let (status, path) = (&record[..tab], &record[tab + 1..]);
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
