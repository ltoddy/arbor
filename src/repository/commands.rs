use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::{fmt, fs, io, str};

use git2::Delta;
use thiserror::Error;

use crate::repository::{ChangeGroup, FileChange};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitMode {
    Create,
    Amend,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Upstream {
    root: PathBuf,
    branch: String,
    remote: String,
    destination: String,
    push_url: Vec<u8>,
    label: String,
}

impl Upstream {
    fn new(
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
    fn io(action: &'static str, path: &Path, source: io::Error) -> Self {
        Self::Io { action, path: path.to_owned(), source }
    }

    fn start_git(action: &'static str, path: &Path, source: io::Error) -> Self {
        Self::StartGit { action, path: path.to_owned(), source }
    }

    fn git(action: &'static str, output: Output) -> Self {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = match (stderr.trim(), stdout.trim()) {
            ("", "") => "no diagnostic from Git".to_owned(),
            ("", text) | (text, "") => text.to_owned(),
            (stderr, stdout) => format!("{stderr}\n{stdout}"),
        };
        Self::Git { action, status: output.status, detail }
    }

    fn invalid(detail: impl Into<String>) -> Self {
        Self::Invalid(detail.into())
    }
}

pub fn set_included(
    root: &Path,
    files: &[FileChange],
    group: ChangeGroup,
) -> Result<(), CommandError> {
    if files.is_empty() {
        return Ok(());
    }
    let mut paths = BTreeSet::new();
    for file in files {
        if file.group() == group || matches!(file.status, Delta::Conflicted | Delta::Unreadable) {
            return Err(CommandError::invalid(format!(
                "cannot move '{}' ({}) to the requested change group",
                file.path().display(),
                file.status_label()
            )));
        }
        for path in std::iter::once(file.path()).chain(file.previous_path()) {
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

    let git = GitWorktree::open(root)?;
    let gitlinks = check_index_paths(&git, &paths)?;
    match group {
        ChangeGroup::Staged => {
            for path in &paths {
                let full_path = git.root.join(path);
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
                    Ok(_) => check_path_spelling(&git.root, path)?,
                    Err(error)
                        if matches!(
                            error.kind(),
                            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                        ) => {},
                    Err(error) => {
                        return Err(CommandError::io("inspect selected path", &full_path, error));
                    },
                }
            }
            git.checked(
                "stage selected files",
                git.literal_command()
                    .args(["-c", "core.ignoreCase=false", "add", "--no-ignore-errors", "--"])
                    .args(paths),
            )?;
        },
        ChangeGroup::Unstaged => {
            let deleted = git.checked(
                "check paths removed from the index",
                git.literal_command()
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
            git.checked(
                "unstage selected files",
                git.literal_command().args(["reset", "-q", "--no-refresh", "--"]).args(paths),
            )?;
        },
    }
    Ok(())
}

fn check_path_spelling(root: &Path, path: &Path) -> Result<(), CommandError> {
    for entry in path.ancestors() {
        let Some(name) = entry.file_name() else {
            break;
        };
        let parent = root.join(entry.parent().unwrap_or_else(|| Path::new("")));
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

fn check_index_paths(
    git: &GitWorktree,
    paths: &BTreeSet<&Path>,
) -> Result<BTreeSet<Vec<u8>>, CommandError> {
    let selected: BTreeSet<_> =
        paths.iter().map(|path| path.as_os_str().as_encoded_bytes()).collect();
    let parents: BTreeSet<_> = paths
        .iter()
        .flat_map(|path| path.ancestors().skip(1))
        .map(|path| path.as_os_str().as_encoded_bytes())
        .collect();
    let index = git.checked("read the index", git.command().args(["ls-files", "--stage", "-z"]))?;
    let mut gitlinks = BTreeSet::new();
    for record in nul_records(&index) {
        let Some(tab) = record.iter().position(|&b| b == b'\t') else {
            return Err(CommandError::invalid("Git returned a malformed index entry"));
        };
        let (status, path) = (&record[..tab], &record[tab + 1..]);
        if selected.contains(path) {
            if !status.ends_with(b" 0") {
                return Err(CommandError::invalid(format!(
                    "'{}' has unresolved conflicts",
                    String::from_utf8_lossy(path)
                )));
            }
            if status.starts_with(b"160000 ") {
                gitlinks.insert(path.to_vec());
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

pub fn commit(root: &Path, message: &str, mode: CommitMode) -> Result<(), CommandError> {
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

pub fn upstream(root: &Path) -> Result<Upstream, CommandError> {
    GitWorktree::open(root)?.upstream()
}

pub fn validate_upstream(root: &Path, target: &Upstream) -> Result<(), CommandError> {
    validate_push(root, target).map(|_| ())
}

fn validate_push(root: &Path, target: &Upstream) -> Result<GitWorktree, CommandError> {
    let git = GitWorktree::open(root)?;
    if git.root != target.root || git.upstream()? != *target {
        return Err(CommandError::invalid(
            "the branch or upstream changed; confirm the push again",
        ));
    }
    Ok(git)
}

pub fn push(root: &Path, target: &Upstream) -> Result<(), CommandError> {
    let git = validate_push(root, target)?;
    let refspec = format!("{}:{}", target.branch, target.destination);
    let mirror = format!("remote.{}.mirror=false", target.remote);
    git.checked(
        "push the current branch",
        git.command()
            .env_remove("GIT_ASKPASS")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .args(["-c", "core.askPass=", "-c", "credential.interactive=false", "-c", &mirror])
            .args([
                "push",
                "--no-force",
                "--no-force-with-lease",
                "--no-follow-tags",
                "--recurse-submodules=no",
                "--",
                &target.remote,
                &refspec,
            ]),
    )?;
    Ok(())
}

struct GitWorktree {
    root: PathBuf,
}

impl GitWorktree {
    fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn open(root: &Path) -> Result<Self, CommandError> {
        let root = root
            .canonicalize()
            .map_err(|source| CommandError::io("resolve repository root", root, source))?;
        let git = Self::new(root);
        let output = git
            .checked("locate the worktree", git.command().args(["rev-parse", "--show-toplevel"]))?;
        if without_newline(&output) != git.root.as_os_str().as_encoded_bytes() {
            return Err(CommandError::invalid(format!(
                "'{}' is not the Git worktree root",
                git.root.display()
            )));
        }
        Ok(git)
    }

    fn command(&self) -> Command {
        let mut command = Command::new("git");
        command.current_dir(&self.root).stdin(Stdio::null()).env("GIT_TERMINAL_PROMPT", "0");
        for key in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_IMPLICIT_WORK_TREE",
            "GIT_COMMON_DIR",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_QUARANTINE_PATH",
            "GIT_NAMESPACE",
            "GIT_PREFIX",
            "GIT_SHALLOW_FILE",
            "GIT_GRAFT_FILE",
            "GIT_NO_REPLACE_OBJECTS",
            "GIT_REPLACE_REF_BASE",
            "GIT_CONFIG",
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_SYSTEM",
            "GIT_CONFIG_NOSYSTEM",
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_PARAMETERS",
            "GIT_LITERAL_PATHSPECS",
            "GIT_GLOB_PATHSPECS",
            "GIT_NOGLOB_PATHSPECS",
            "GIT_ICASE_PATHSPECS",
        ] {
            command.env_remove(key);
        }
        command
    }

    fn literal_command(&self) -> Command {
        let mut command = self.command();
        command.arg("--literal-pathspecs");
        command
    }

    fn run(&self, action: &'static str, command: &mut Command) -> Result<Output, CommandError> {
        command.output().map_err(|source| CommandError::start_git(action, &self.root, source))
    }

    fn checked(
        &self,
        action: &'static str,
        command: &mut Command,
    ) -> Result<Vec<u8>, CommandError> {
        let output = self.run(action, command)?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(CommandError::git(action, output))
        }
    }

    fn upstream(&self) -> Result<Upstream, CommandError> {
        let action = "read the current branch";
        let output = self.run(action, self.command().args(["symbolic-ref", "--quiet", "HEAD"]))?;
        if output.status.code() == Some(1) && output.stderr.is_empty() {
            return Err(CommandError::invalid(
                "cannot push from a detached HEAD; check out a branch first",
            ));
        }
        if !output.status.success() {
            return Err(CommandError::git(action, output));
        }
        let branch = output_line(&output.stdout)?;
        let name = branch
            .strip_prefix("refs/heads/")
            .ok_or_else(|| CommandError::invalid("HEAD does not point to a local branch"))?;
        let action = "resolve the current branch commit";
        let head = self.run(
            action,
            self.command().args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]),
        )?;
        if head.status.code() == Some(1) && head.stderr.is_empty() {
            return Err(CommandError::invalid("the current branch has no commit to push"));
        }
        if !head.status.success() {
            return Err(CommandError::git(action, head));
        }

        let remote = self.upstream_config(name, "remote")?;
        if remote == "." || remote.contains('=') {
            return Err(CommandError::invalid(format!(
                "branch '{name}' needs a named, nonlocal upstream remote"
            )));
        }
        let destination = self.upstream_config(name, "merge")?;
        if !destination.starts_with("refs/heads/") {
            return Err(CommandError::invalid(format!(
                "upstream for '{name}' is not a remote branch"
            )));
        }
        self.checked(
            "validate the upstream branch",
            self.command().args(["check-ref-format", &destination]),
        )?;
        let configured_urls = match self.config_values(&format!("remote.{remote}.pushurl"))? {
            Some(values) => Some(values),
            None => self.config_values(&format!("remote.{remote}.url"))?,
        };
        if !configured_urls.as_deref().is_some_and(|values| nul_records(values).next().is_some()) {
            return Err(CommandError::invalid(format!(
                "remote '{remote}' has no configured push URL"
            )));
        }
        let urls = self.checked(
            "read the upstream remote's push URL",
            self.command().args(["remote", "get-url", "--push", "--all", "--", &remote]),
        )?;
        let url = without_newline(&urls);
        if url.is_empty() || url.contains(&b'\n') {
            return Err(CommandError::invalid(format!(
                "remote '{remote}' must have exactly one push URL"
            )));
        }
        Ok(Upstream::new(self.root.clone(), branch.to_owned(), remote, destination, url.to_vec()))
    }

    fn upstream_config(&self, branch: &str, field: &str) -> Result<String, CommandError> {
        let key = format!("branch.{branch}.{field}");
        let values = self.config_values(&key)?.ok_or_else(|| {
            CommandError::invalid(format!("branch '{branch}' has no configured upstream"))
        })?;
        let value = values.strip_suffix(&[0]).unwrap_or(&values);
        if value.is_empty() || value.iter().any(|byte| matches!(byte, 0 | b'\n' | b'\r')) {
            return Err(CommandError::invalid(format!(
                "branch '{branch}' has an invalid or ambiguous upstream {field}"
            )));
        }
        parse_git_text(value).map(str::to_owned)
    }

    fn config_values(&self, key: &str) -> Result<Option<Vec<u8>>, CommandError> {
        let action = "read the upstream configuration";
        let output =
            self.run(action, self.command().args(["config", "--null", "--get-all", key]))?;
        if output.status.success() {
            Ok(Some(output.stdout))
        } else if output.status.code() == Some(1) && output.stderr.is_empty() {
            Ok(None)
        } else {
            Err(CommandError::git(action, output))
        }
    }
}

fn nul_records(output: &[u8]) -> impl Iterator<Item = &[u8]> {
    output.split(|&b| b == 0).filter(|record| !record.is_empty())
}

fn without_newline(output: &[u8]) -> &[u8] {
    output.strip_suffix(b"\n").unwrap_or(output)
}

fn output_line(output: &[u8]) -> Result<&str, CommandError> {
    parse_git_text(without_newline(output))
}

fn parse_git_text(output: &[u8]) -> Result<&str, CommandError> {
    str::from_utf8(output).map_err(|_| {
        CommandError::invalid("the current branch or upstream name is not valid UTF-8")
    })
}
