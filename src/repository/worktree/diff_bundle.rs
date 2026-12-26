use std::borrow::Cow;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use git2::{Delta, Diff, DiffDelta, FileMode, ObjectType, Oid, Patch, Repository};
use gpui_kit::component::diff::{DiffFile, DiffParseOptions};

use crate::repository::worktree::{ImageDiff, RepositoryError};

pub const DISPLAY_CONTEXT_LINES: u32 = 1_000_000;
pub const MAX_DIFF_FILE_BYTES: i64 = 4 * 1024 * 1024;
const AUTO_SOURCE_BYTES: u64 = 256 * 1024;
const FULL_SOURCE_BYTES: u64 = 2 * 1024 * 1024;
const PREVIEW_BYTES: usize = 256 * 1024;
const PREVIEW_ROWS: usize = 4_000;
const FULL_PATCH_BYTES: usize = 2 * 1024 * 1024;
const FULL_PATCH_ROWS: usize = 24_000;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiffExtent {
    Regular,
    Preview,
    Truncated,
    TooLarge,
}

type FullDiffReader = dyn Fn() -> Result<Option<String>, RepositoryError> + Send + Sync;

#[derive(Clone)]
pub struct FullDiff(Arc<FullDiffReader>);

impl FullDiff {
    fn new(
        read: impl Fn() -> Result<Option<String>, RepositoryError> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(read))
    }

    pub fn read(&self) -> Result<Option<String>, RepositoryError> {
        (self.0)()
    }
}

#[derive(Clone)]
pub struct DiffBundle {
    files: Vec<DiffFile>,
    display_patch: String,
    operation_patch: String,
    fingerprint: Option<u64>,
    extent: DiffExtent,
    full: Option<FullDiff>,
}

impl DiffBundle {
    fn new(
        files: Vec<DiffFile>,
        display_patch: String,
        operation_patch: String,
        fingerprint: Option<u64>,
        extent: DiffExtent,
        full: Option<FullDiff>,
    ) -> Self {
        Self { files, display_patch, operation_patch, fingerprint, extent, full }
    }

    fn empty(extent: DiffExtent) -> Self {
        Self::new(Vec::new(), String::new(), String::new(), None, extent, None)
    }

    pub fn collect(
        repository: &Repository,
        diff: &Diff<'_>,
        index: Option<usize>,
        source: PatchSource,
        error_path: impl Fn() -> PathBuf,
        read_full: impl Fn(&FullDiffCheck) -> Result<Option<String>, RepositoryError>
        + Send
        + Sync
        + 'static,
    ) -> Result<Self, RepositoryError> {
        let Some(index) = index else { return Ok(Self::empty(DiffExtent::Regular)) };
        let Some(delta) = diff.get_delta(index) else {
            return Ok(Self::empty(DiffExtent::Regular));
        };
        let Some(size) = source_size(repository, &delta, source)
            .map_err(|source| RepositoryError::git("read diff sizes", error_path(), source))?
        else {
            return Ok(Self::empty(DiffExtent::TooLarge));
        };
        let Some(mut patch) = Patch::from_diff(diff, index)
            .map_err(|source| RepositoryError::git("build patch", error_path(), source))?
        else {
            return Ok(Self::empty(DiffExtent::Regular));
        };
        let delta = patch.delta();
        if patch.num_hunks() == 0 && delta.status() == Delta::Typechange {
            return Ok(Self::empty(DiffExtent::Regular));
        }
        if [delta.old_file(), delta.new_file()]
            .iter()
            .any(|file| file.size() > MAX_DIFF_FILE_BYTES as u64)
        {
            return Ok(Self::empty(DiffExtent::TooLarge));
        }
        if patch.num_hunks() == 0
            && let Some(bundle) = Self::unchanged_rename(repository, &delta, source)
                .map_err(|source| RepositoryError::git("read renamed file", error_path(), source))?
        {
            return Ok(bundle);
        }
        let formatted = BoundedPatch::print(&mut patch)
            .map_err(|source| RepositoryError::git("format patch", error_path(), source))?;
        let check = if !formatted.truncated && size <= FULL_SOURCE_BYTES && patch.num_hunks() > 0 {
            FullDiffCheck::new(&patch, &formatted.bytes, source)
        } else {
            None
        };
        let regular = !formatted.truncated && size <= AUTO_SOURCE_BYTES && formatted.fits_preview();
        let (extent, display, full) = if regular {
            let display = match check.as_ref() {
                Some(check) => read_full(check)?,
                None => None,
            };
            if let Some(display) = display {
                (DiffExtent::Regular, display, None)
            } else if check.is_some() {
                (DiffExtent::Preview, source.text(&formatted.bytes).into_owned(), None)
            } else {
                (DiffExtent::Regular, source.text(&formatted.bytes).into_owned(), None)
            }
        } else {
            let extent =
                if formatted.fits_preview() { DiffExtent::Preview } else { DiffExtent::Truncated };
            let display = source.text(&formatted.bytes[..formatted.preview_end]).into_owned();
            let full = check.map(|check| FullDiff::new(move || read_full(&check)));
            (extent, display, full)
        };
        let files = DiffFile::parse_with(
            &display,
            DiffParseOptions::new().truncated_hunks(extent == DiffExtent::Truncated),
        )
        .map_err(|source| RepositoryError::patch(error_path(), source))?;
        let fingerprint = (source.is_worktree() && !formatted.truncated).then(|| {
            let mut hasher = DefaultHasher::new();
            DeltaIdentity::new(&patch.delta()).hash(&mut hasher);
            formatted.bytes.hash(&mut hasher);
            extent.hash(&mut hasher);
            full.is_some().hash(&mut hasher);
            hasher.finish()
        });
        let operation_patch = if extent == DiffExtent::Regular {
            String::from_utf8(formatted.bytes).unwrap_or_default()
        } else {
            String::new()
        };
        Ok(Self::new(files, display, operation_patch, fingerprint, extent, full))
    }

    fn unchanged_rename(
        repository: &Repository,
        delta: &DiffDelta<'_>,
        source: PatchSource,
    ) -> Result<Option<Self>, git2::Error> {
        let old = delta.old_file();
        let new = delta.new_file();
        if delta.status() != Delta::Renamed
            || delta.flags().is_binary()
            || old.id().is_zero()
            || old.id() != new.id()
            || ![&old, &new].into_iter().all(|file| {
                file.exists()
                    && matches!(
                        file.mode(),
                        FileMode::Blob | FileMode::BlobExecutable | FileMode::BlobGroupWritable
                    )
            })
        {
            return Ok(None);
        }
        let Some(path) = new.path() else { return Ok(None) };
        let blob = repository.find_blob(old.id())?;
        if blob.is_binary() || blob.content().contains(&0) {
            return Ok(None);
        }
        if blob.size() > FULL_PATCH_BYTES {
            return Ok(Some(Self::empty(DiffExtent::TooLarge)));
        }
        let text = String::from_utf8_lossy(blob.content());
        if text.len() > FULL_PATCH_BYTES
            || text.split_terminator('\n').nth(FULL_PATCH_ROWS).is_some()
        {
            return Ok(Some(Self::empty(DiffExtent::TooLarge)));
        }
        let fingerprint = source.is_worktree().then(|| {
            let mut hasher = DefaultHasher::new();
            DeltaIdentity::new(delta).hash(&mut hasher);
            hasher.finish()
        });
        let file = DiffFile::unchanged(path.to_string_lossy().into_owned(), &text);
        Ok(Some(Self::new(
            vec![file],
            String::new(),
            String::new(),
            fingerprint,
            DiffExtent::Regular,
            None,
        )))
    }

    pub fn files(&self) -> &[DiffFile] {
        &self.files
    }

    pub fn fingerprint(&self) -> Option<u64> {
        self.fingerprint
    }

    pub fn extent(&self) -> DiffExtent {
        self.extent
    }

    pub fn display_patch(&self) -> &str {
        self.display_patch.as_str()
    }

    pub fn into_parts(self) -> (Vec<DiffFile>, String, String, Option<FullDiff>) {
        (self.files, self.display_patch, self.operation_patch, self.full)
    }
}

#[derive(Clone, Copy)]
pub enum PatchSource {
    Staged,
    Unstaged,
    Commit,
    CommitWithNonUtf8Path,
}

impl PatchSource {
    pub fn staged() -> Self {
        Self::Staged
    }

    pub fn unstaged() -> Self {
        Self::Unstaged
    }

    pub fn commit(path: impl AsRef<Path>, previous_path: Option<&Path>) -> Self {
        let path = path.as_ref();
        if path.to_str().is_none() || previous_path.is_some_and(|path| path.to_str().is_none()) {
            Self::CommitWithNonUtf8Path
        } else {
            Self::Commit
        }
    }

    fn text(self, buffer: &[u8]) -> Cow<'_, str> {
        if matches!(self, Self::CommitWithNonUtf8Path) {
            let decoded = decode_patch_path_bytes(buffer);
            return Cow::Owned(String::from_utf8_lossy(&decoded).into_owned());
        }
        String::from_utf8_lossy(buffer)
    }

    fn into_text(self, buffer: Vec<u8>) -> String {
        let buffer = if matches!(self, Self::CommitWithNonUtf8Path) {
            decode_patch_path_bytes(&buffer)
        } else {
            buffer
        };
        String::from_utf8(buffer)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
    }

    fn is_worktree(self) -> bool {
        matches!(self, Self::Staged | Self::Unstaged)
    }
}

fn source_size(
    repository: &Repository,
    delta: &DiffDelta<'_>,
    source: PatchSource,
) -> Result<Option<u64>, git2::Error> {
    let mut total = 0;
    for (ix, file) in [delta.old_file(), delta.new_file()].into_iter().enumerate() {
        if !file.exists() || matches!(file.mode(), FileMode::Commit | FileMode::Tree) {
            continue;
        }
        let size = if ix == 1 && matches!(source, PatchSource::Unstaged) {
            file.size()
        } else if !file.id().is_zero() {
            repository.odb()?.read_header(file.id())?.0 as u64
        } else {
            return Ok(None);
        };
        if size > MAX_DIFF_FILE_BYTES as u64 {
            return Ok(None);
        }
        total += size;
    }
    Ok(Some(total))
}

#[derive(PartialEq, Eq, Hash)]
struct SideIdentity {
    path: Option<Vec<u8>>,
    mode: i32,
    oid: Oid,
    exists: bool,
}

impl SideIdentity {
    fn new(file: git2::DiffFile<'_>) -> Self {
        Self {
            path: file.path_bytes().map(<[u8]>::to_vec),
            mode: file.mode().into(),
            oid: file.id(),
            exists: file.exists(),
        }
    }
}

#[derive(PartialEq, Eq, Hash)]
struct DeltaIdentity {
    status: u32,
    sides: [SideIdentity; 2],
}

impl DeltaIdentity {
    fn new(delta: &DiffDelta<'_>) -> Self {
        Self {
            status: delta.status() as u32,
            sides: [delta.old_file(), delta.new_file()].map(SideIdentity::new),
        }
    }

    fn matches_contents(&self, patch: &Patch<'_>) -> bool {
        let mut contents = [Vec::new(), Vec::new()];
        for hunk in 0..patch.num_hunks() {
            let Ok(count) = patch.num_lines_in_hunk(hunk) else { return false };
            for ix in 0..count {
                let Ok(line) = patch.line_in_hunk(hunk, ix) else { return false };
                match line.origin() {
                    ' ' => contents
                        .iter_mut()
                        .for_each(|bytes| bytes.extend_from_slice(line.content())),
                    '-' => contents[0].extend_from_slice(line.content()),
                    '+' => contents[1].extend_from_slice(line.content()),
                    '=' | '<' | '>' => {},
                    _ => return false,
                }
            }
        }
        self.sides.iter().zip(contents).all(|(side, bytes)| {
            Oid::hash_object_ext(ObjectType::Blob, &bytes, side.oid.object_format())
                .is_ok_and(|oid| oid == side.oid)
        })
    }

    fn matches_paths(&self, delta: &DiffDelta<'_>) -> bool {
        self.status == delta.status() as u32
            && self.sides.iter().zip([delta.old_file(), delta.new_file()]).all(
                |(identity, file)| {
                    identity.path.as_deref() == file.path_bytes()
                        && identity.mode == i32::from(file.mode())
                        && identity.exists == file.exists()
                },
            )
    }
}

pub struct FullDiffCheck {
    identity: DeltaIdentity,
    operation: Vec<u8>,
    source: PatchSource,
}

impl FullDiffCheck {
    fn new(patch: &Patch<'_>, operation: &[u8], source: PatchSource) -> Option<Self> {
        let delta = patch.delta();
        if ![delta.old_file(), delta.new_file()].iter().all(|file| {
            file.exists()
                && file.is_valid_id()
                && !file.id().is_zero()
                && matches!(
                    file.mode(),
                    FileMode::Blob | FileMode::BlobExecutable | FileMode::BlobGroupWritable
                )
        }) {
            return None;
        }
        Some(Self { identity: DeltaIdentity::new(&delta), operation: operation.to_vec(), source })
    }

    pub fn read(
        &self,
        repository: &Repository,
        diff: &Diff<'_>,
        error_path: impl Fn() -> PathBuf,
    ) -> Result<Option<String>, RepositoryError> {
        let mut matches =
            diff.deltas().enumerate().filter(|(_, delta)| self.identity.matches_paths(delta));
        let Some((index, delta)) = matches.next() else { return Ok(None) };
        if matches.next().is_some()
            || !source_size(repository, &delta, self.source)
                .map_err(|source| {
                    RepositoryError::git("read full diff sizes", error_path(), source)
                })?
                .is_some_and(|size| size <= FULL_SOURCE_BYTES)
        {
            return Ok(None);
        }
        let Some(mut patch) = Patch::from_diff(diff, index)
            .map_err(|source| RepositoryError::git("build full patch", error_path(), source))?
        else {
            return Ok(None);
        };
        let actual = patch.delta();
        if self.identity != DeltaIdentity::new(&actual)
            || ![actual.old_file(), actual.new_file()].iter().all(|file| file.is_valid_id())
            || actual.old_file().size().saturating_add(actual.new_file().size()) > FULL_SOURCE_BYTES
        {
            return Ok(None);
        }
        let formatted = BoundedPatch::print(&mut patch)
            .map_err(|source| RepositoryError::git("format full patch", error_path(), source))?;
        if formatted.truncated {
            return Ok(None);
        }
        let Ok(operation) = Diff::from_buffer(&self.operation) else { return Ok(None) };
        let Ok(Some(operation)) = Patch::from_diff(&operation, 0) else { return Ok(None) };
        if !same_patch_lines(&operation, &patch) || !self.identity.matches_contents(&patch) {
            return Ok(None);
        }
        let text = self.source.into_text(formatted.bytes);
        Ok((text.len() <= FULL_PATCH_BYTES).then_some(text))
    }
}

fn same_patch_lines(operation: &Patch<'_>, full: &Patch<'_>) -> bool {
    let lines = |count| 0..count;
    let mut original = lines(operation.num_hunks()).flat_map(|hunk| {
        lines(operation.num_lines_in_hunk(hunk).unwrap_or_default())
            .map(move |ix| operation.line_in_hunk(hunk, ix))
    });
    let mut next = original.next();
    for hunk in 0..full.num_hunks() {
        let Ok(count) = full.num_lines_in_hunk(hunk) else { return false };
        for ix in 0..count {
            let Ok(display) = full.line_in_hunk(hunk, ix) else { return false };
            let origin = display.origin();
            let current = next.as_ref().and_then(|line| line.as_ref().ok());
            if current.is_some_and(|line| {
                line.origin() == origin
                    && line.old_lineno() == display.old_lineno()
                    && line.new_lineno() == display.new_lineno()
                    && line.content() == display.content()
            }) {
                next = original.next();
            } else if origin != ' ' && origin != '=' {
                return false;
            }
        }
    }
    next.is_none()
}

#[derive(Default)]
struct BoundedPatch {
    bytes: Vec<u8>,
    preview_end: usize,
    truncated: bool,
}

impl BoundedPatch {
    fn print(patch: &mut Patch<'_>) -> Result<Self, git2::Error> {
        let mut output = Self::default();
        let mut rows = 0;
        let result = patch.print(&mut |_, _, line| {
            let origin = line.origin();
            let prefix = matches!(origin, ' ' | '-' | '+');
            let size = output
                .bytes
                .len()
                .saturating_add(line.content().len())
                .saturating_add(usize::from(prefix));
            rows += 1;
            if size > FULL_PATCH_BYTES || rows > FULL_PATCH_ROWS {
                output.truncated = true;
                return false;
            }
            if prefix {
                output.bytes.push(origin as u8);
            }
            output.bytes.extend_from_slice(line.content());
            if size <= PREVIEW_BYTES && rows <= PREVIEW_ROWS {
                output.preview_end = size;
            }
            true
        });
        if !output.truncated {
            result?;
        }
        Ok(output)
    }

    fn fits_preview(&self) -> bool {
        !self.truncated && self.preview_end == self.bytes.len()
    }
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
