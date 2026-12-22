use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::repository::commands::model::{CommandError, Upstream};
use crate::repository::commands::parse::{
    nul_records, output_line, parse_git_text, without_newline,
};

pub struct GitWorktree {
    pub root: PathBuf,
}

impl GitWorktree {
    fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn open(root: impl AsRef<Path>) -> Result<Self, CommandError> {
        let root = root
            .as_ref()
            .canonicalize()
            .map_err(|source| CommandError::io("resolve repository root", root.as_ref(), source))?;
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

    pub fn command(&self) -> Command {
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

    pub fn literal_command(&self) -> Command {
        let mut command = self.command();
        command.arg("--literal-pathspecs");
        command
    }

    fn run(&self, action: &'static str, command: &mut Command) -> Result<Output, CommandError> {
        command.output().map_err(|source| CommandError::start_git(action, &self.root, source))
    }

    pub fn checked(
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

    pub fn upstream(&self) -> Result<Upstream, CommandError> {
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
        let configured_urls = match self.config_values(format!("remote.{remote}.pushurl"))? {
            Some(values) => Some(values),
            None => self.config_values(format!("remote.{remote}.url"))?,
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

    fn upstream_config(
        &self,
        branch: impl AsRef<str>,
        field: impl AsRef<str>,
    ) -> Result<String, CommandError> {
        let branch = branch.as_ref();
        let field = field.as_ref();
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

    fn config_values(&self, key: impl AsRef<str>) -> Result<Option<Vec<u8>>, CommandError> {
        let key = key.as_ref();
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
