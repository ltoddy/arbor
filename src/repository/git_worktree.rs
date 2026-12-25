use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::{fmt, fs, io, str};

use git2::{
    ErrorCode, Index, IndexEntryExtendedFlag, ObjectType, Oid, Repository, RepositoryOpenFlags,
};
use thiserror::Error;

use crate::repository::worktree::{BranchKind, RepositorySnapshot};

mod discard;
mod staging;

#[derive(Debug)]
pub struct GitWorktree {
    root: PathBuf,
    requested_root: PathBuf,
}

impl GitWorktree {
    fn new(root: impl Into<PathBuf>, requested_root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let requested_root = requested_root.into();
        Self { root, requested_root }
    }

    pub fn open(root: impl Into<PathBuf>) -> Result<Self, CommandError> {
        let requested_root = root.into();
        let root = Self::resolve_root(&requested_root)?;
        let git = Self::new(root, requested_root);
        git.check_root()?;
        Ok(git)
    }

    pub fn commit(
        &self,
        message: impl AsRef<str>,
        mode: CommitMode,
        expected: &CommitState,
    ) -> Result<(), CommandError> {
        let message = message.as_ref();
        self.run_commit(message, mode, expected, None)
    }

    fn run_commit(
        &self,
        message: impl AsRef<str>,
        mode: CommitMode,
        expected: &CommitState,
        marker: Option<&str>,
    ) -> Result<(), CommandError> {
        let message = message.as_ref();
        if message.trim().is_empty() || message.contains('\0') {
            return Err(CommandError::invalid(
                "enter a nonempty commit message without NUL characters",
            ));
        }
        let mut command = self.command();
        if let Some(marker) = marker {
            command.env("GIT_REFLOG_ACTION", marker).args(["-c", "core.logAllRefUpdates=always"]);
        }
        command.arg("commit");
        if mode == CommitMode::Amend {
            command.arg("--amend");
        }
        self.validate_commit_state(expected)?;
        self.checked("commit staged changes", command.args(["-m", message]))?;
        Ok(())
    }

    fn validate_commit_state(&self, expected: &CommitState) -> Result<(), CommandError> {
        let git_error = |action, source: git2::Error| {
            CommandError::invalid(format!("cannot {action} at '{}': {source}", self.root.display()))
        };
        let repository =
            Repository::open_ext(&self.root, RepositoryOpenFlags::NO_SEARCH, [] as [&Path; 0])
                .map_err(|source| git_error("open the repository", source))?;
        let index = repository.index().map_err(|source| git_error("read the index", source))?;
        let index_identity = IndexIdentity::from_index(&index)
            .map_err(|source| git_error("identify the index", source))?;
        if index_identity != expected.index_identity {
            return Err(CommandError::invalid(
                "the staged changes have changed; review them before committing again",
            ));
        }
        let head =
            repository.find_reference("HEAD").map_err(|source| git_error("read HEAD", source))?;
        let symbolic = head.symbolic_target_bytes();
        let same_branch = match &expected.branch {
            BranchKind::Named(name) => {
                symbolic.and_then(|reference| reference.strip_prefix(b"refs/heads/"))
                    == Some(name.as_bytes())
            },
            BranchKind::DetachedHead | BranchKind::DetachedAt(_) => symbolic.is_none(),
            BranchKind::Unknown => false,
        };
        let head_id = if let Some(id) = head.target() {
            Some(id)
        } else {
            match head.resolve() {
                Ok(reference) => Some(reference.target().ok_or_else(|| {
                    CommandError::invalid("HEAD did not resolve to a direct reference")
                })?),
                Err(error) if symbolic.is_some() && error.code() == ErrorCode::NotFound => None,
                Err(source) => return Err(git_error("resolve HEAD", source)),
            }
        };
        if !same_branch || head_id != expected.head_id {
            return Err(CommandError::invalid(
                "HEAD has changed; review the branch and staged changes before committing again",
            ));
        }
        Ok(())
    }

    pub fn commit_for_push(
        &self,
        message: impl AsRef<str>,
        target: &Upstream,
        expected: &CommitState,
    ) -> Result<PendingPush, CommandError> {
        let message = message.as_ref();
        if !matches!(&expected.branch, BranchKind::Named(name)
            if target.branch.strip_prefix("refs/heads/") == Some(name.as_str()))
        {
            return Err(CommandError::upstream_changed());
        }
        let marker =
            tempfile::Builder::new().prefix("arbor-commit-").tempdir().map_err(|source| {
                CommandError::io("prepare the commit identifier", std::env::temp_dir(), source)
            })?;
        let pending = PendingPush::new(marker, target.clone())?;
        self.validate_upstream(target)?;
        self.run_commit(message, CommitMode::Create, expected, Some(&pending.marker))?;
        Ok(pending)
    }

    pub fn push_committed(&self, pending: PendingPush) -> Result<(), CommandError> {
        let target = &pending.target;
        if Self::resolve_root(&self.requested_root)? != self.root || self.root != target.root {
            return Err(CommandError::upstream_changed());
        }
        self.check_root()?;
        let reflog = self.committed_reflog(&pending)?;
        let oid = committed_oid(&reflog, pending.marker.as_str())?;
        self.validate_upstream(target)?;
        self.push(target, oid)
    }

    fn committed_reflog(&self, pending: &PendingPush) -> Result<Vec<u8>, CommandError> {
        self.checked(
            "identify the commit created by Arbor",
            self.command().args([
                "reflog",
                "show",
                "-z",
                "--format=%H%x00%gs",
                &pending.target.branch,
            ]),
        )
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

        let config = self.checked(
            "read the upstream configuration",
            self.command().args(["config", "--null", "--list"]),
        )?;
        let remote = upstream_config(&config, name, "remote")?;
        if remote == "." || remote.contains('=') {
            return Err(CommandError::invalid(format!(
                "branch '{name}' needs a named, nonlocal upstream remote"
            )));
        }
        let destination = upstream_config(&config, name, "merge")?;
        if !destination.starts_with("refs/heads/") {
            return Err(CommandError::invalid(format!(
                "upstream for '{name}' is not a remote branch"
            )));
        }
        self.checked(
            "validate the upstream branch",
            self.command().args(["check-ref-format", destination]),
        )?;
        let push_key = format!("remote.{remote}.pushurl");
        let url_key = format!("remote.{remote}.url");
        let mut urls = config_values(&config, &push_key).peekable();
        let valid_url = |value: &[u8]| {
            !value.is_empty() && !value.iter().any(|byte| matches!(byte, b'\n' | b'\r'))
        };
        let mut fallback;
        let urls: &mut dyn Iterator<Item = &[u8]> = if urls.peek().is_some() {
            &mut urls
        } else {
            fallback = config_values(&config, &url_key);
            &mut fallback
        };
        if !urls.next().is_some_and(valid_url) || urls.next().is_some() {
            return Err(CommandError::invalid(format!(
                "remote '{remote}' has no configured push URL"
            )));
        }
        let mut url = self.checked(
            "read the upstream remote's push URL",
            self.command().args(["remote", "get-url", "--push", "--all", "--", remote]),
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

    fn push(&self, target: &Upstream, oid: impl AsRef<str>) -> Result<(), CommandError> {
        let oid = oid.as_ref();
        let refspec = format!("{oid}:{}", target.destination);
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
pub struct IndexIdentity(Oid);

impl IndexIdentity {
    fn new(digest: Oid) -> Self {
        Self(digest)
    }

    pub fn from_index(index: &Index) -> Result<Self, git2::Error> {
        const STAGE_MASK: u16 = 0x3000;
        let flags = IndexEntryExtendedFlag::INTENT_TO_ADD | IndexEntryExtendedFlag::SKIP_WORKTREE;
        let mut bytes = Vec::new();
        for entry in index.iter() {
            bytes.extend_from_slice(&(entry.flags & STAGE_MASK).to_be_bytes());
            bytes.extend_from_slice(&(entry.flags_extended & flags.bits()).to_be_bytes());
            bytes.extend_from_slice(&entry.mode.to_be_bytes());
            bytes.extend_from_slice(entry.id.as_bytes());
            bytes.extend_from_slice(&entry.path);
            bytes.push(0);
        }
        Oid::hash_object(ObjectType::Blob, &bytes).map(Self::new)
    }
}

#[derive(Debug)]
pub struct CommitState {
    branch: BranchKind,
    head_id: Option<Oid>,
    index_identity: IndexIdentity,
}

impl CommitState {
    fn new(branch: BranchKind, head_id: Option<Oid>, index_identity: IndexIdentity) -> Self {
        Self { branch, head_id, index_identity }
    }
}

impl RepositorySnapshot {
    pub fn commit_state(&self) -> CommitState {
        CommitState::new(self.branch().clone(), self.head_id(), self.index_identity())
    }
}

#[derive(Debug)]
pub struct PendingPush {
    _marker_dir: tempfile::TempDir,
    marker: String,
    target: Upstream,
}

impl PendingPush {
    fn new(marker_dir: tempfile::TempDir, target: Upstream) -> Result<Self, CommandError> {
        let marker = marker_dir
            .path()
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or_else(CommandError::missing_commit_oid)?
            .to_owned();
        Ok(Self { _marker_dir: marker_dir, marker, target })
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
        root: impl Into<PathBuf>,
        branch: String,
        remote: impl Into<String>,
        destination: impl Into<String>,
        push_url: Vec<u8>,
    ) -> Self {
        let root = root.into();
        let remote = remote.into();
        let destination = destination.into();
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
        let path = path.into();
        Self::Io { action, path, source }
    }

    fn start_git(action: &'static str, path: impl Into<PathBuf>, source: io::Error) -> Self {
        let path = path.into();
        Self::StartGit { action, path, source }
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

    fn invalid_git_text() -> Self {
        Self::invalid("the current branch or upstream name is not valid UTF-8")
    }

    fn missing_commit_oid() -> Self {
        Self::invalid("could not identify the commit created by Arbor; nothing was pushed")
    }

    fn upstream_changed() -> Self {
        Self::invalid("the branch or upstream changed; confirm the push again")
    }
}

fn committed_oid(output: &[u8], marker: impl AsRef<str>) -> Result<&str, CommandError> {
    let marker = marker.as_ref();
    let mut records = output.strip_suffix(b"\0").unwrap_or(output).split(|&byte| byte == 0);
    let prefix = format!("{marker}: ");
    let mut match_oid = None;
    while let (Some(oid), Some(subject)) = (records.next(), records.next()) {
        if subject.starts_with(prefix.as_bytes()) {
            if match_oid.is_some()
                || !matches!(oid.len(), 40 | 64)
                || !oid.iter().all(u8::is_ascii_hexdigit)
            {
                return Err(CommandError::missing_commit_oid());
            }
            match_oid = Some(oid);
        }
    }
    let oid = match_oid.ok_or_else(CommandError::missing_commit_oid)?;
    str::from_utf8(oid).map_err(|_| CommandError::missing_commit_oid())
}

fn nul_records(output: &[u8]) -> impl Iterator<Item = &[u8]> {
    output.split(|&b| b == 0).filter(|record| !record.is_empty())
}

fn config_values<'a>(config: &'a [u8], key: &str) -> impl Iterator<Item = &'a [u8]> {
    nul_records(config).filter_map(move |record| {
        let mut parts = record.splitn(2, |&byte| byte == b'\n');
        (parts.next()? == key.as_bytes()).then(|| parts.next().unwrap_or_default())
    })
}

fn upstream_config(
    config: &[u8],
    branch: impl AsRef<str>,
    field: impl AsRef<str>,
) -> Result<&str, CommandError> {
    let branch = branch.as_ref();
    let field = field.as_ref();
    let key = format!("branch.{branch}.{field}");
    let mut values = config_values(config, &key);
    let value = values.next().ok_or_else(|| {
        CommandError::invalid(format!("branch '{branch}' has no configured upstream"))
    })?;
    if values.next().is_some()
        || value.is_empty()
        || value.iter().any(|byte| matches!(byte, b'\n' | b'\r'))
    {
        return Err(CommandError::invalid(format!(
            "branch '{branch}' has an invalid or ambiguous upstream {field}"
        )));
    }
    str::from_utf8(value).map_err(|_| CommandError::invalid_git_text())
}

fn without_newline(output: &[u8]) -> &[u8] {
    output.strip_suffix(b"\n").unwrap_or(output)
}

fn parse_git_text(output: Vec<u8>) -> Result<String, CommandError> {
    String::from_utf8(output).map_err(|_| CommandError::invalid_git_text())
}
