use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::diff::{DiffLinePosition, DiffSide};
use thiserror::Error;

use crate::changes::diff::{DiffTarget, DiffView};
use crate::i18n;
use crate::repository::{
    ChangeBlock, ChangeGroup, DiffAction, DiffPatch, LineEndpoint, PatchError, SourceSide,
};

mod moves;
mod render;
mod search;
mod selection;

pub use self::moves::render_move_banner;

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
        self.resolve(&view.root, view.target.as_ref(), view.revision, &view.patch, || ()).is_some()
    }

    pub fn resolve<T>(
        &self,
        root: &Path,
        target: Option<&DiffTarget>,
        revision: u64,
        patch: &Arc<String>,
        resolve: impl FnOnce() -> T,
    ) -> Option<T> {
        resolve_tool_snapshot(
            (&self.root, self.target.as_ref(), self.revision, &self.patch),
            (root, target, revision, patch),
            resolve,
        )
    }
}

type ToolIdentity<'a, Target> = (&'a Path, Option<&'a Target>, u64, &'a Arc<String>);

fn resolve_tool_snapshot<Target: PartialEq, T>(
    (root, target, revision, patch): ToolIdentity<'_, Target>,
    (current_root, current_target, current_revision, current_patch): ToolIdentity<'_, Target>,
    resolve: impl FnOnce() -> T,
) -> Option<T> {
    (root == current_root
        && target == current_target
        && revision == current_revision
        && Arc::ptr_eq(patch, current_patch))
    .then(resolve)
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
        self.write_task.is_some()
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

pub fn action_label(action: DiffAction) -> &'static str {
    match action {
        DiffAction::Stage => i18n::stage_block(),
        DiffAction::Unstage => i18n::unstage_block(),
    }
}

pub fn change_action<'a>(
    model: &'a DiffPatch,
    group: ChangeGroup,
    position: &DiffLinePosition,
) -> Option<(&'a ChangeBlock, DiffAction)> {
    model.blocks().iter().find_map(|block| Some((block, block_action(block, group, position)?)))
}

fn block_action(
    block: &ChangeBlock,
    group: ChangeGroup,
    position: &DiffLinePosition,
) -> Option<DiffAction> {
    let line = u32::try_from(position.line()).ok()?;
    let apply = match group {
        ChangeGroup::Staged => DiffAction::unstage(),
        ChangeGroup::Unstaged => DiffAction::stage(),
    };
    match position.side() {
        DiffSide::Modified => (block.modified() == Some(line)).then_some(apply),
        DiffSide::Original => {
            (block.modified().is_none() && block.original() == Some(line)).then_some(apply)
        },
    }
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
