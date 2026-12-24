use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::{fmt, fs, io};

use thiserror::Error;

mod discard;
mod staging;

#[derive(Debug)]
pub struct GitWorktree {
    root: PathBuf,
    requested_root: PathBuf,
}

impl GitWorktree {
    fn new(root: PathBuf, requested_root: PathBuf) -> Self {
        Self { root, requested_root }
    }

    pub fn open(root: impl Into<PathBuf>) -> Result<Self, CommandError> {
        let requested_root = root.into();
        let root = Self::resolve_root(&requested_root)?;
        let git = Self::new(root, requested_root);
        git.check_root()?;
        Ok(git)
    }

    pub fn commit(&self, message: impl AsRef<str>, mode: CommitMode) -> Result<(), CommandError> {
        let message = message.as_ref();
        if message.trim().is_empty() || message.contains('\0') {
            return Err(CommandError::invalid(
                "enter a nonempty commit message without NUL characters",
            ));
        }
        let mut command = self.command();
        command.arg("commit");
        if mode == CommitMode::Amend {
            command.arg("--amend");
        }
        self.checked("commit staged changes", command.args(["-m", message]))?;
        Ok(())
    }

    pub fn commit_and_push(
        &self,
        message: impl AsRef<str>,
        target: &Upstream,
    ) -> Result<Option<CommandError>, CommandError> {
        self.validate_upstream(target)?;
        self.commit(message, CommitMode::Create)?;
        Ok(self.push(target).err())
    }

    pub fn upstream(&self) -> Result<Upstream, CommandError> {
        let Some(mut branch) = self.checked_optional(
            "read the current branch",
            self.command().args(["symbolic-ref", "--quiet", "HEAD"]),
        )?
        else {
            return Err(CommandError::invalid(
                "cannot push from a detached HEAD; check out a branch first",
            ));
        };
        branch.truncate(without_newline(&branch).len());
        let branch = parse_git_text(branch)?;
        let name = branch
            .strip_prefix("refs/heads/")
            .ok_or_else(|| CommandError::invalid("HEAD does not point to a local branch"))?;
        if self
            .checked_optional(
                "resolve the current branch commit",
                self.command().args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]),
            )?
            .is_none()
        {
            return Err(CommandError::invalid("the current branch has no commit to push"));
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
        let configured_urls = match self.config_values(format!("remote.{remote}.pushurl"))? {
            Some(values) => Some(values),
            None => self.config_values(format!("remote.{remote}.url"))?,
        };
        if configured_urls.as_deref().is_none_or(|values| nul_records(values).next().is_none()) {
            return Err(CommandError::invalid(format!(
                "remote '{remote}' has no configured push URL"
            )));
        }
        let mut url = self.checked(
            "read the upstream remote's push URL",
            self.command().args(["remote", "get-url", "--push", "--all", "--", &remote]),
        )?;
        url.truncate(without_newline(&url).len());
        if url.is_empty() || url.contains(&b'\n') {
            return Err(CommandError::invalid(format!(
                "remote '{remote}' must have exactly one push URL"
            )));
        }
        Ok(Upstream::new(self.root.clone(), branch, remote, destination, url))
    }

    fn validate_upstream(&self, target: &Upstream) -> Result<(), CommandError> {
        if self.root != target.root || self.upstream()? != *target {
            return Err(CommandError::upstream_changed());
        }
        Ok(())
    }

    fn push(&self, target: &Upstream) -> Result<(), CommandError> {
        if Self::resolve_root(&self.requested_root)? != self.root {
            return Err(CommandError::upstream_changed());
        }
        self.check_root()?;
        self.validate_upstream(target)?;
        let refspec = format!("{}:{}", target.branch, target.destination);
        let mirror = format!("remote.{}.mirror=false", target.remote);
        self.checked(
            "push the current branch",
            self.command()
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

    fn resolve_root(root: impl AsRef<Path>) -> Result<PathBuf, CommandError> {
        let root = root.as_ref();
        root.canonicalize()
            .map_err(|source| CommandError::io("resolve repository root", root, source))
    }

    fn check_root(&self) -> Result<(), CommandError> {
        let output = self.checked(
            "locate the worktree",
            self.command().args(["rev-parse", "--show-toplevel"]),
        )?;
        if without_newline(&output) != self.root.as_os_str().as_encoded_bytes() {
            return Err(CommandError::invalid(format!(
                "'{}' is not the Git worktree root",
                self.root.display()
            )));
        }
        Ok(())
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

    fn has_exact_path_name(
        &self,
        path: impl AsRef<Path>,
        name: &OsStr,
        action: &'static str,
    ) -> Result<bool, CommandError> {
        let path = path.as_ref();
        let parent = self.root.join(path.parent().unwrap_or_else(|| Path::new("")));
        let entries =
            fs::read_dir(&parent).map_err(|source| CommandError::io(action, &parent, source))?;
        for entry in entries {
            let entry = entry.map_err(|source| CommandError::io(action, &parent, source))?;
            if entry.file_name() == name {
                return Ok(true);
            }
        }
        Ok(false)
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

    fn upstream_config(
        &self,
        branch: impl AsRef<str>,
        field: impl AsRef<str>,
    ) -> Result<String, CommandError> {
        let branch = branch.as_ref();
        let field = field.as_ref();
        let key = format!("branch.{branch}.{field}");
        let mut value = self.config_values(key)?.ok_or_else(|| {
            CommandError::invalid(format!("branch '{branch}' has no configured upstream"))
        })?;
        if value.last() == Some(&0) {
            value.pop();
        }
        if value.is_empty() || value.iter().any(|byte| matches!(byte, 0 | b'\n' | b'\r')) {
            return Err(CommandError::invalid(format!(
                "branch '{branch}' has an invalid or ambiguous upstream {field}"
            )));
        }
        parse_git_text(value)
    }

    fn config_values(&self, key: impl AsRef<str>) -> Result<Option<Vec<u8>>, CommandError> {
        let key = key.as_ref();
        self.checked_optional(
            "read the upstream configuration",
            self.command().args(["config", "--null", "--get-all", key]),
        )
    }

    fn checked_optional(
        &self,
        action: &'static str,
        command: &mut Command,
    ) -> Result<Option<Vec<u8>>, CommandError> {
        let output = self.run(action, command)?;
        if output.status.success() {
            Ok(Some(output.stdout))
        } else if output.status.code() == Some(1) && output.stderr.is_empty() {
            Ok(None)
        } else {
            Err(CommandError::git(action, output))
        }
    }
}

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
    fn io(action: &'static str, path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io { action, path: path.into(), source }
    }

    fn start_git(action: &'static str, path: impl AsRef<Path>, source: io::Error) -> Self {
        Self::StartGit { action, path: path.as_ref().to_owned(), source }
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

    fn upstream_changed() -> Self {
        Self::invalid("the branch or upstream changed; confirm the push again")
    }
}

fn nul_records(output: &[u8]) -> impl Iterator<Item = &[u8]> {
    output.split(|&b| b == 0).filter(|record| !record.is_empty())
}

fn without_newline(output: &[u8]) -> &[u8] {
    output.strip_suffix(b"\n").unwrap_or(output)
}

fn parse_git_text(output: Vec<u8>) -> Result<String, CommandError> {
    String::from_utf8(output).map_err(|_| {
        CommandError::invalid("the current branch or upstream name is not valid UTF-8")
    })
}
