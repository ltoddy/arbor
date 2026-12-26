use std::sync::Arc;

use gpui_kit::component::diff::{DiffFile, DiffFileStatus, DiffSide};

use crate::repository::{DiffBundle, DiffExtent, DiffPatch, FullDiff};
use crate::workspace::diff::PreparedDiff;
use crate::workspace::diff::split_document::SplitDocument;
use crate::workspace::diff::unified_overview::UnifiedOverview;

impl PreparedDiff {
    pub fn new(bundle: DiffBundle) -> Self {
        let fingerprint = bundle.fingerprint();
        let extent = bundle.extent();
        let display = bundle.display_patch().as_bytes();
        let overview = if extent == DiffExtent::Truncated || display.contains(&0) {
            None
        } else {
            git2::Diff::from_buffer(display)
                .ok()
                .as_ref()
                .and_then(UnifiedOverview::from_diff)
                .map(Arc::new)
        };
        let (files, display, operation, full) = bundle.into_parts();
        let (model, partial_error) = if operation.is_empty() {
            (None, None)
        } else {
            match DiffPatch::parse(operation.as_str()) {
                Ok(model) => {
                    let error = model.partial_error();
                    (Some(Arc::new(model)), error)
                },
                Err(error) => (None, Some(error.to_string())),
            }
        };
        let history_cache_bytes = (extent == DiffExtent::Regular
            && fingerprint.is_none()
            && full.is_none()
            && overview.is_some()
            && partial_error.is_none()
            && matches!(files.as_slice(), [file] if !file.is_binary() && !file.is_truncated()))
        .then(|| display.len() + operation.len());
        let split_source = match (extent, full, files.as_slice()) {
            (DiffExtent::Regular, _, [file])
                if !requires_unified_view(file) && file.additions() + file.deletions() > 0 =>
            {
                Some(SplitSource::display(display))
            },
            (_, Some(full), [file]) if !requires_unified_view(file) => {
                Some(SplitSource::deferred(full))
            },
            _ => None,
        };
        Self {
            files,
            fingerprint,
            extent,
            patch: Arc::new(operation),
            model,
            overview,
            split_source,
            partial_error,
            history_cache_bytes,
        }
    }

    pub fn is_available(&self) -> bool {
        !self.files.is_empty() || self.extent != DiffExtent::Regular
    }

    pub fn fingerprint(&self) -> Option<u64> {
        self.fingerprint
    }

    pub fn history_cache_bytes(&self) -> Option<usize> {
        self.history_cache_bytes
    }
}

#[derive(Clone)]
pub enum SplitSource {
    Display(Arc<String>),
    Deferred(FullDiff),
}

impl SplitSource {
    fn display(patch: String) -> Self {
        Self::Display(Arc::new(patch))
    }

    fn deferred(read: FullDiff) -> Self {
        Self::Deferred(read)
    }

    pub fn prepare(self) -> Option<SplitDocument> {
        let deferred;
        let text = match &self {
            Self::Display(text) => text.as_str(),
            Self::Deferred(read) => {
                deferred = read.read().ok()??;
                deferred.as_str()
            },
        };
        if text.as_bytes().contains(&0) {
            return None;
        }
        let diff = git2::Diff::from_buffer(text.as_bytes()).ok()?;
        SplitDocument::from_diff(&diff).filter(|document| {
            document.row_count(DiffSide::Original) > 0 && document.row_count(DiffSide::Modified) > 0
        })
    }
}

fn requires_unified_view(file: &DiffFile) -> bool {
    file.is_binary()
        || matches!(
            file.status(),
            DiffFileStatus::Added
                | DiffFileStatus::Deleted
                | DiffFileStatus::Conflicted
                | DiffFileStatus::Unchanged
        )
}
