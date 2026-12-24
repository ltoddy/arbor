use std::path::PathBuf;

use thiserror::Error;

use crate::i18n;
use crate::repository::diff_patch::PatchError;

pub type Result<T> = std::result::Result<T, GitOperationError>;

#[derive(Debug, Error)]
pub enum GitOperationError {
    #[error("{}", i18n::ambiguous_changes())]
    AmbiguousFileChanges,
    #[error("{}", i18n::wrong_change_group())]
    InvalidActionGroup,
    #[error("{}", i18n::patch_failed())]
    InvalidDiscardScope,
    #[error("{}", i18n::stale_diff())]
    StaleDiff,
    #[error("{}", i18n::changed_before_apply())]
    DiffChangedBeforeApply,
    #[error("{}", i18n::single_file_patch())]
    ExpectedOneFilePatch,
    #[error("{}", i18n::binary_write())]
    BinaryWriteUnsupported,
    #[error("{}", i18n::unsupported_delta())]
    UnsupportedDelta,
    #[error("{}", i18n::unsupported_file_mode())]
    UnsupportedFileMode,
    #[error("{}", i18n::unsupported_metadata())]
    UnsupportedMetadata,
    #[error("{}", i18n::traversal())]
    InvalidRelativePath,
    #[error("{}", i18n::traversal())]
    PathTraversal,
    #[error("{}", i18n::metadata_path())]
    MetadataPath,
    #[error("{}", i18n::metadata_target())]
    MetadataTarget,
    #[error("{}", i18n::symlink_target())]
    SymlinkTarget,
    #[error("{}", i18n::nondirectory_ancestor())]
    NonDirectoryAncestor,
    #[error("{}", i18n::nested_repo())]
    NestedRepository,
    #[error("{}", i18n::special_file())]
    SpecialFileTarget,
    #[error("{}", i18n::unsupported_file_mode())]
    UnsupportedIndexMode,
    #[error("{}", i18n::conflict_first())]
    ConflictedFile,
    #[error("{}", i18n::unsupported_status())]
    UnsupportedStatus,
    #[error("{}", i18n::partial_rename())]
    PartialRenameUnsupported,
    #[error("{}", i18n::git_write_lock())]
    WriteLockPoisoned,
    #[error("{}", i18n::patch_unavailable())]
    PatchUnavailable,
    #[error("{}", i18n::missing_delta())]
    MissingFileDelta,
    #[error("{}", i18n::no_worktree_title())]
    NoWorkdir,
    #[error("{}", i18n::apply_stdin())]
    ApplyStdinUnavailable,
    #[error("{}", i18n::non_utf8_patch())]
    NonUtf8WritePatch { source: std::string::FromUtf8Error },
    #[error("{}: {source}", i18n::git_io_failed())]
    ResolvingRepositoryWorkdir { source: std::io::Error },
    #[error("{}: {source}", i18n::repo_failed())]
    IndexPathIsNotUtf8 { source: std::str::Utf8Error },
    #[error("{}", i18n::start_apply())]
    StartingGitApply { source: std::io::Error },
    #[error("{action} '{path}': {source}")]
    Git { action: String, path: PathBuf, source: git2::Error },
    #[error("{action} '{path}': {source}")]
    Io { action: String, path: PathBuf, source: std::io::Error },
    #[error("{}", i18n::patch_failed())]
    Patch { source: PatchError },
    #[error("{}", i18n::index_patch_failed())]
    ApplyingPartialIndexPatch { source: Box<GitOperationError> },
    #[error("{}", i18n::wait_apply(apply_phase(*check)))]
    WaitApply { check: bool, source: std::io::Error },
    #[error("{}", i18n::send_apply(apply_phase(*check)))]
    SendPatch { check: bool, source: Box<GitOperationError> },
    #[error("{}", i18n::apply_failed(status, apply_phase(*check), stderr))]
    ApplyFailed { check: bool, status: std::process::ExitStatus, stderr: String },
    #[error("{}: {stderr}", offset_diagnostic(*check))]
    ApplyOffset { check: bool, stderr: String },
}

impl GitOperationError {
    pub fn ambiguous_file_changes() -> Self {
        Self::AmbiguousFileChanges
    }

    pub fn invalid_action_group() -> Self {
        Self::InvalidActionGroup
    }

    pub fn invalid_discard_scope() -> Self {
        Self::InvalidDiscardScope
    }

    pub fn stale_diff() -> Self {
        Self::StaleDiff
    }

    pub fn diff_changed_before_apply() -> Self {
        Self::DiffChangedBeforeApply
    }

    pub fn expected_one_file_patch() -> Self {
        Self::ExpectedOneFilePatch
    }

    pub fn binary_write_unsupported() -> Self {
        Self::BinaryWriteUnsupported
    }

    pub fn unsupported_delta() -> Self {
        Self::UnsupportedDelta
    }

    pub fn unsupported_file_mode() -> Self {
        Self::UnsupportedFileMode
    }

    pub fn unsupported_metadata() -> Self {
        Self::UnsupportedMetadata
    }

    pub fn invalid_relative_path() -> Self {
        Self::InvalidRelativePath
    }

    pub fn path_traversal() -> Self {
        Self::PathTraversal
    }

    pub fn metadata_path() -> Self {
        Self::MetadataPath
    }

    pub fn metadata_target() -> Self {
        Self::MetadataTarget
    }

    pub fn symlink_target() -> Self {
        Self::SymlinkTarget
    }

    pub fn non_directory_ancestor() -> Self {
        Self::NonDirectoryAncestor
    }

    pub fn nested_repository() -> Self {
        Self::NestedRepository
    }

    pub fn special_file_target() -> Self {
        Self::SpecialFileTarget
    }

    pub fn unsupported_index_mode() -> Self {
        Self::UnsupportedIndexMode
    }

    pub fn conflicted_file() -> Self {
        Self::ConflictedFile
    }

    pub fn unsupported_status() -> Self {
        Self::UnsupportedStatus
    }

    pub fn partial_rename_unsupported() -> Self {
        Self::PartialRenameUnsupported
    }

    pub fn write_lock_poisoned() -> Self {
        Self::WriteLockPoisoned
    }

    pub fn patch_unavailable() -> Self {
        Self::PatchUnavailable
    }

    pub fn missing_file_delta() -> Self {
        Self::MissingFileDelta
    }

    pub fn no_workdir() -> Self {
        Self::NoWorkdir
    }

    pub fn apply_stdin_unavailable() -> Self {
        Self::ApplyStdinUnavailable
    }

    pub fn non_utf8_write_patch(source: std::string::FromUtf8Error) -> Self {
        Self::NonUtf8WritePatch { source }
    }

    pub fn resolving_repository_workdir(source: std::io::Error) -> Self {
        Self::ResolvingRepositoryWorkdir { source }
    }

    pub fn index_path_is_not_utf8(source: std::str::Utf8Error) -> Self {
        Self::IndexPathIsNotUtf8 { source }
    }

    pub fn starting_git_apply(source: std::io::Error) -> Self {
        Self::StartingGitApply { source }
    }

    pub fn git(action: impl Into<String>, path: impl Into<PathBuf>, source: git2::Error) -> Self {
        Self::Git { action: action.into(), path: path.into(), source }
    }

    pub fn io(action: impl Into<String>, path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io { action: action.into(), path: path.into(), source }
    }

    pub fn applying_partial_index_patch(source: GitOperationError) -> Self {
        Self::ApplyingPartialIndexPatch { source: Box::new(source) }
    }

    pub fn wait_apply(check: bool, source: std::io::Error) -> Self {
        Self::WaitApply { check, source }
    }

    pub fn send_patch(check: bool, source: GitOperationError) -> Self {
        Self::SendPatch { check, source: Box::new(source) }
    }

    pub fn apply_failed(check: bool, status: std::process::ExitStatus, stderr: String) -> Self {
        Self::ApplyFailed { check, status, stderr }
    }

    pub fn apply_offset(check: bool, stderr: String) -> Self {
        Self::ApplyOffset { check, stderr }
    }
}

fn apply_phase(check: bool) -> &'static str {
    if check { i18n::apply_precheck() } else { i18n::apply_write() }
}

impl From<PatchError> for GitOperationError {
    fn from(source: PatchError) -> Self {
        Self::Patch { source }
    }
}

fn offset_diagnostic(check: bool) -> &'static str {
    if check { i18n::offset_precheck() } else { i18n::offset_applied() }
}
