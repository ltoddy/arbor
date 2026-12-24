use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::diff::{DiffLinePosition, DiffSide};
use thiserror::Error;

use crate::changes::diff::{DiffTarget, DiffView};
use crate::i18n;
use crate::repository::{ChangeGroup, DiffAction, LineEndpoint, PatchError, SourceSide};

mod render;
mod search;
mod selection;

#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, ToolError>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToolScope {
    File,
    Block,
    Lines,
}

impl ToolScope {
    pub fn file() -> Self {
        Self::File
    }

    pub fn block() -> Self {
        Self::Block
    }

    pub fn lines() -> Self {
        Self::Lines
    }
}

#[derive(Clone)]
pub struct ToolSnapshot {
    root: PathBuf,
    target: Option<DiffTarget>,
    revision: u64,
    patch: Arc<String>,
    range: Option<gpui_kit::component::diff::DiffLineRange>,
    block: Option<usize>,
    location: Option<DiffLinePosition>,
    available: [bool; 3],
}

impl ToolSnapshot {
    pub fn new(view: &DiffView) -> Self {
        Self {
            root: view.root.clone(),
            target: view.target.clone(),
            revision: view.revision,
            patch: view.patch.clone(),
            range: view.selection_snapshot.clone(),
            block: view.current_block,
            location: view.location.clone(),
            available: [
                view.scope_available(ToolScope::file()),
                view.scope_available(ToolScope::block()),
                view.scope_available(ToolScope::lines()),
            ],
        }
    }

    pub fn scope_available(&self, scope: ToolScope) -> bool {
        self.available[match scope {
            ToolScope::File => 0,
            ToolScope::Block => 1,
            ToolScope::Lines => 2,
        }]
    }

    pub fn is_current(&self, view: &DiffView) -> bool {
        self.root == view.root
            && self.target == view.target
            && self.revision == view.revision
            && Arc::ptr_eq(&self.patch, &view.patch)
    }
}

impl DiffView {
    pub fn tool_snapshot(&self) -> ToolSnapshot {
        ToolSnapshot::new(self)
    }

    pub fn restore_tool_snapshot(
        &mut self,
        snapshot: &ToolSnapshot,
        cx: &mut gpui_kit::Context<Self>,
    ) -> bool {
        if !snapshot.is_current(self) {
            return false;
        }
        if self.split_entity().is_none() {
            self.state.update(cx, |state, cx| {
                state.set_selected_lines(snapshot.range.clone(), cx);
            });
        }
        self.update_line_selection(snapshot.range.clone(), cx);
        self.current_block = snapshot.block;
        self.location = snapshot.location.clone();
        cx.notify();
        true
    }

    pub fn clear_search_results(&mut self) {
        self.search_revision = self.search_revision.wrapping_add(1);
        self.search_task = None;
        self.matches.clear();
        self.match_index = None;
    }

    pub fn writes_busy(&self) -> bool {
        self.writes_blocked || self.write_task.is_some()
    }

    pub fn set_writes_blocked(&mut self, blocked: bool, cx: &mut gpui_kit::Context<Self>) {
        if self.writes_blocked != blocked {
            self.writes_blocked = blocked;
            cx.notify();
        }
    }

    pub fn scope_available(&self, scope: ToolScope) -> bool {
        if self.read_only() || self.patch.is_empty() {
            return false;
        }
        if scope == ToolScope::File {
            return true;
        }
        self.model.as_ref().is_some_and(|model| model.partial_error().is_none())
            && self.scope_patch(scope).is_some()
    }
}

pub fn endpoint(side: DiffSide, line: usize) -> Result<LineEndpoint> {
    Ok(LineEndpoint::new(
        match side {
            DiffSide::Original => SourceSide::original(),
            DiffSide::Modified => SourceSide::modified(),
        },
        u32::try_from(line).map_err(|source| ToolError::line_number(line, source))?,
    )?)
}

fn action_label(action: DiffAction) -> &'static str {
    match action {
        DiffAction::Stage => i18n::stage_block(),
        DiffAction::Unstage => i18n::unstage_block(),
        DiffAction::DiscardBlock => i18n::discard_block(),
    }
}

fn index_action(group: ChangeGroup) -> DiffAction {
    match group {
        ChangeGroup::Unstaged => DiffAction::stage(),
        ChangeGroup::Staged => DiffAction::unstage(),
    }
}

fn preferred_line(modified: Option<u32>, original: Option<u32>) -> Option<(DiffSide, u32)> {
    modified
        .map(|line| (DiffSide::Modified, line))
        .or_else(|| original.map(|line| (DiffSide::Original, line)))
}

#[derive(Debug, Error)]
pub enum ToolError {
    #[error(transparent)]
    Patch { source: PatchError },
    #[error("{}", i18n::line_out_of_range(*line))]
    LineNumber { line: usize, source: std::num::TryFromIntError },
}

impl ToolError {
    fn line_number(line: usize, source: std::num::TryFromIntError) -> Self {
        Self::LineNumber { line, source }
    }
}

impl From<PatchError> for ToolError {
    fn from(source: PatchError) -> Self {
        Self::Patch { source }
    }
}
