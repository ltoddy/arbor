use std::borrow::Cow;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};

use git2::{Buf, Delta, Diff, Patch};
use gpui_kit::component::diff::DiffFile;

use crate::repository::worktree::{ImageDiff, RepositoryError};

pub const DISPLAY_CONTEXT_LINES: u32 = 1_000_000;

pub enum FileDiff {
    Text(DiffBundle),
    Images(ImageDiff),
}

impl From<DiffBundle> for FileDiff {
    fn from(bundle: DiffBundle) -> Self {
        Self::Text(bundle)
    }
}

impl From<ImageDiff> for FileDiff {
    fn from(images: ImageDiff) -> Self {
        Self::Images(images)
    }
}

#[derive(Clone)]
pub struct DiffBundle {
    files: Vec<DiffFile>,
    display_patch: String,
    operation_patch: String,
    fingerprint: Option<u64>,
}

impl DiffBundle {
    fn new(
        files: Vec<DiffFile>,
        display_patch: String,
        operation_patch: String,
        fingerprint: Option<u64>,
    ) -> Self {
        Self { files, display_patch, operation_patch, fingerprint }
    }

    pub fn collect(
        operation_diff: &Diff<'_>,
        display_diff: &Diff<'_>,
        deltas: impl IntoIterator<Item = Result<(usize, Delta), RepositoryError>>,
        mut source: PatchSource,
        error_path: impl Fn() -> PathBuf,
    ) -> Result<Self, RepositoryError> {
        let mut files = Vec::new();
        let mut operation_patch = String::new();
        let mut display_patch = String::new();
        for delta in deltas {
            let (index, status) = delta?;
            let Some(operation) = patch_buffer(operation_diff, index, Some(status), &error_path)?
            else {
                continue;
            };
            append_text(&mut operation_patch, source.patch_text(&operation));

            let Some(display) = patch_buffer(display_diff, index, None, &error_path)? else {
                continue;
            };
            let display = source.patch_text(&display);
            let parsed = DiffFile::parse(display.as_ref())
                .map_err(|source| RepositoryError::patch(error_path(), source))?;
            append_text(&mut display_patch, display);
            if files.is_empty() {
                files = parsed;
            } else {
                files.extend(parsed);
            }
        }
        Ok(Self::new(files, display_patch, operation_patch, source.fingerprint()))
    }

    pub fn files(&self) -> &[DiffFile] {
        &self.files
    }

    pub fn fingerprint(&self) -> Option<u64> {
        self.fingerprint
    }

    pub fn into_parts(self) -> (Vec<DiffFile>, String, String) {
        (self.files, self.display_patch, self.operation_patch)
    }
}

pub enum PatchSource {
    Changes(DefaultHasher),
    Commit,
    CommitWithNonUtf8Path,
}

impl PatchSource {
    pub fn changes() -> Self {
        Self::Changes(DefaultHasher::new())
    }

    pub fn commit(path: impl AsRef<Path>, previous_path: Option<&Path>) -> Self {
        let path = path.as_ref();
        if path.to_str().is_none() || previous_path.is_some_and(|path| path.to_str().is_none()) {
            Self::CommitWithNonUtf8Path
        } else {
            Self::Commit
        }
    }

    fn patch_text<'a>(&mut self, buffer: &'a [u8]) -> Cow<'a, str> {
        if matches!(self, Self::CommitWithNonUtf8Path) {
            let decoded = decode_patch_path_bytes(buffer);
            return Cow::Owned(String::from_utf8_lossy(&decoded).into_owned());
        }
        let text = String::from_utf8_lossy(buffer);
        if let Self::Changes(hasher) = self {
            text.hash(hasher);
        }
        text
    }

    fn fingerprint(&self) -> Option<u64> {
        match self {
            Self::Changes(hasher) => Some(hasher.finish()),
            _ => None,
        }
    }
}

fn append_text(target: &mut String, text: Cow<'_, str>) {
    if target.is_empty() {
        *target = text.into_owned();
    } else {
        target.push_str(&text);
    }
}

fn patch_buffer(
    diff: &Diff<'_>,
    index: usize,
    operation_status: Option<Delta>,
    error_path: impl Fn() -> PathBuf,
) -> Result<Option<Buf>, RepositoryError> {
    let (build, format) = if operation_status.is_some() {
        ("build patch", "format patch")
    } else {
        ("build full patch", "format full patch")
    };
    let Some(mut patch) = Patch::from_diff(diff, index)
        .map_err(|source| RepositoryError::git(build, error_path(), source))?
    else {
        return Ok(None);
    };
    if operation_status == Some(Delta::Typechange) && patch.num_hunks() == 0 {
        return Ok(None);
    }
    patch.to_buf().map(Some).map_err(|source| RepositoryError::git(format, error_path(), source))
}

fn decode_patch_path_bytes(patch: &[u8]) -> Vec<u8> {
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
