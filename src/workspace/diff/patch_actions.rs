use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::diff::{DiffLinePosition, DiffLineRange, DiffSide};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::{App, AppContext as _, Bounds, Context, Pixels, Styled as _, Window};
use thiserror::Error;

use crate::repository::{
    ChangeBlock, ChangeGroup, DiffAction, DiffPatch, DiffRequest, LineEndpoint, LineSelection,
    PatchError, PatchScope, SourceSide,
};
use crate::workspace::diff::block_feedback::{BlockFeedback, BlockFeedbackShape};
use crate::workspace::diff::split::SplitSelection;
use crate::workspace::diff::{DiffChangeApplied, DiffTarget, DiffView};
use crate::{i18n, theme};

type Result<T> = std::result::Result<T, ToolError>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolScope {
    Block,
    Lines,
}

impl ToolScope {
    fn block() -> Self {
        Self::Block
    }

    fn lines() -> Self {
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
    block_available: bool,
    lines_available: bool,
}

impl ToolSnapshot {
    fn new(view: &DiffView) -> Self {
        Self {
            root: view.root.clone(),
            target: view.target.clone(),
            revision: view.revision,
            patch: view.patch.clone(),
            range: view.selection_snapshot.clone(),
            block: view.current_block,
            location: view.location.clone(),
            block_available: view.scope_available(ToolScope::block()),
            lines_available: view.scope_available(ToolScope::lines()),
        }
    }

    fn scope_available(&self, scope: ToolScope) -> bool {
        match scope {
            ToolScope::Block => self.block_available,
            ToolScope::Lines => self.lines_available,
        }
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

    fn restore_tool_snapshot(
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

    pub fn writes_busy(&self) -> bool {
        self.writes_blocked || self.write_task.is_some() || self.patch_refresh.is_some()
    }

    pub fn set_writes_blocked(&mut self, blocked: bool, cx: &mut gpui_kit::Context<Self>) {
        if self.writes_blocked != blocked {
            self.writes_blocked = blocked;
            cx.notify();
        }
    }

    fn scope_available(&self, scope: ToolScope) -> bool {
        if self.read_only() || self.patch.is_empty() {
            return false;
        }
        self.model.as_ref().is_some_and(|model| model.partial_error().is_none())
            && self.scope_patch(scope).is_some()
    }

    pub fn selection_changed(&mut self, cx: &mut Context<Self>) {
        if self.split_entity().is_none() {
            let range = self.state.read(cx).selected_lines();
            self.update_line_selection(range, cx);
        }
    }

    fn update_line_selection(&mut self, selection: Option<DiffLineRange>, cx: &mut Context<Self>) {
        if let Some(range) = self.update_selection_scope(selection, cx) {
            let position =
                DiffLinePosition::new(range.path().clone(), range.end_side(), range.end());
            self.set_location(position, cx);
        }
    }

    pub fn set_split_selection(
        &mut self,
        selection: Option<&SplitSelection>,
        cx: &mut Context<Self>,
    ) {
        self.update_selection_scope(selection.and_then(SplitSelection::lines).cloned(), cx);
        if let Some(selection) = selection {
            self.set_location(selection.position().clone(), cx);
        } else {
            self.current_block = None;
            self.location = None;
            cx.notify();
        }
    }

    fn update_selection_scope(
        &mut self,
        selection: Option<DiffLineRange>,
        cx: &App,
    ) -> Option<&DiffLineRange> {
        if self.selection_snapshot == selection {
            return None;
        }
        self.selection_snapshot = selection;
        self.selected_scope = None;
        self.selected_count = 0;
        let range = self.selection_snapshot.as_ref()?;
        if !self.state.read(cx).files().first().is_some_and(|file| file.path() == range.path()) {
            return None;
        }
        let model = self.model.as_ref()?;
        let anchor = endpoint(range.side(), range.start()).ok()?;
        let head = endpoint(range.end_side(), range.end()).ok()?;
        let scope = PatchScope::lines(LineSelection::from_endpoints(model, anchor, head).ok()?);
        self.selected_count = model.selected_changed_line_count(&scope).unwrap_or(0);
        if self.selected_count > 0 {
            self.selected_scope = Some(scope);
        }
        Some(range)
    }

    pub fn set_location(&mut self, position: DiffLinePosition, cx: &mut Context<Self>) {
        self.current_block = self.block_at(&position);
        self.location = Some(position);
        cx.notify();
    }

    pub fn block_at(&self, position: &DiffLinePosition) -> Option<usize> {
        block_at_line(self.model.as_ref()?, position.side(), position.line())
    }

    fn scope_patch(&self, scope: ToolScope) -> Option<PatchScope> {
        match scope {
            ToolScope::Block => {
                let model = self.model.as_ref()?;
                let index = self.current_block?;
                model.blocks().iter().find(|block| block.index() == index).map(ChangeBlock::scope)
            },
            ToolScope::Lines => self.selected_scope.clone(),
        }
    }

    pub fn selection_menu(&mut self, mut menu: PopupMenu, cx: &mut Context<Self>) -> PopupMenu {
        self.selection_changed(cx);
        let (Some(group), Some(range)) =
            (self.target.as_ref().and_then(|target| target.group), &self.selection_snapshot)
        else {
            return menu.item(PopupMenuItem::new(i18n::select_changed_lines()).disabled(true));
        };
        let block = self.model.as_ref().and_then(|model| {
            let start = block_at_line(model, range.side(), range.start())?;
            let end = block_at_line(model, range.end_side(), range.end())?;
            (start == end).then_some(start)
        });
        let action = index_action(group);
        let mut snapshot = self.tool_snapshot();
        snapshot.block = block;
        snapshot.block_available = block.is_some()
            && self.model.as_ref().is_some_and(|model| model.partial_error().is_none());
        let busy = self.writes_busy();
        let scopes = [
            (ToolScope::lines(), i18n::selected_line_count(self.selected_count)),
            (
                ToolScope::block(),
                block.map_or_else(
                    || i18n::select_one_block().to_owned(),
                    |index| i18n::selected_block(index + 1),
                ),
            ),
        ];
        for (scope, name) in &scopes {
            let view = cx.weak_entity();
            let snapshot = snapshot.clone();
            let scope = *scope;
            let label = match group {
                ChangeGroup::Unstaged => i18n::stage_scope(name),
                ChangeGroup::Staged => i18n::unstage_scope(name),
            };
            menu = menu.item(
                PopupMenuItem::new(label)
                    .disabled(busy || !snapshot.scope_available(scope))
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            if this.restore_tool_snapshot(&snapshot, cx) {
                                this.request_change(action, scope, None, window, cx);
                            }
                        });
                    }),
            );
        }
        self.with_block_discard(menu, snapshot, cx)
    }

    pub fn with_block_discard(
        &self,
        menu: PopupMenu,
        snapshot: ToolSnapshot,
        cx: &Context<Self>,
    ) -> PopupMenu {
        if self.discardable_block(snapshot.block).is_none() {
            return menu;
        }
        let view = cx.weak_entity();
        menu.separator().item(
            PopupMenuItem::new(action_label(DiffAction::discard_block()))
                .disabled(self.writes_busy())
                .on_click(move |_, window, cx| {
                    let view = view.clone();
                    let snapshot = snapshot.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.confirm_block_discard(snapshot, window, cx);
                        });
                    });
                }),
        )
    }

    fn discardable_block(&self, index: Option<usize>) -> Option<&ChangeBlock> {
        if self.target.as_ref()?.group != Some(ChangeGroup::Unstaged) {
            return None;
        }
        let index = index?;
        let model = self.model.as_ref().filter(|model| model.is_block_discardable())?;
        model.blocks().iter().find(|block| block.index() == index)
    }

    fn confirm_block_discard(
        &self,
        snapshot: ToolSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writes_busy() || !snapshot.is_current(self) {
            window.push_notification(Notification::warning(i18n::stale_diff()), cx);
            return;
        }
        let (Some(block), Some(target)) =
            (self.discardable_block(snapshot.block), self.target.as_ref())
        else {
            return;
        };
        let number = block.index() + 1;
        let description = i18n::discard_block_description(target.path.display(), block.count());
        let view = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let view = view.clone();
            let snapshot = snapshot.clone();
            dialog
                .bg(theme::popup_surface(cx))
                .confirm()
                .title(i18n::discard_block_title(number))
                .description(description.clone())
                .cancel_text(i18n::cancel())
                .ok_text(i18n::discard_block_confirm())
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if this.writes_busy() || !this.restore_tool_snapshot(&snapshot, cx) {
                            window.push_notification(Notification::warning(i18n::stale_diff()), cx);
                        } else {
                            this.request_change(
                                DiffAction::discard_block(),
                                ToolScope::block(),
                                None,
                                window,
                                cx,
                            );
                        }
                    });
                    true
                })
        });
    }

    fn request_change(
        &mut self,
        action: DiffAction,
        scope: ToolScope,
        marker_bounds: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writes_busy() || !self.scope_available(scope) {
            return;
        }
        let Some(target) = self.target.clone() else {
            return;
        };
        let Some(group) = target.group else {
            return;
        };
        match action {
            DiffAction::DiscardBlock => {
                if scope != ToolScope::Block || self.discardable_block(self.current_block).is_none()
                {
                    return;
                }
            },
            _ if action != index_action(group) => return,
            _ => {},
        }
        let Some(patch_scope) = self.scope_patch(scope) else {
            return;
        };
        let marker = match (action, &patch_scope) {
            (DiffAction::Stage | DiffAction::Unstage, PatchScope::Block(index)) => {
                self.block_marker(*index, cx)
            },
            _ => None,
        };
        let next_block = match (action, &patch_scope) {
            (DiffAction::Stage, PatchScope::Block(index)) => {
                self.destination_after_stage(*index, cx)
            },
            _ => None,
        };
        let is_block = matches!(patch_scope, PatchScope::Block(_));
        let revision = self.revision;
        let root = self.root.clone();
        let request = DiffRequest::new(
            root.clone(),
            target.path.clone(),
            group,
            self.patch.clone(),
            patch_scope,
            action,
        );
        self.tool_error = None;
        self.block_feedback = None;
        self.pending_stage_feedback = None;
        self.pending_stage_destination = None;
        let task = cx.background_spawn(async move {
            let started = std::time::Instant::now();
            let result = request.execute();
            crate::workspace::trace_git_phase("diff-write", started);
            result
        });
        self.write_task = Some(cx.spawn_in(window, async move |view, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |this, window, cx| {
                this.write_task = None;
                match result {
                    Ok(()) => {
                        if this.revision == revision {
                            this.pending_stage_destination = next_block;
                        }
                        if this.revision == revision
                            && !cx.reduce_motion()
                            && let Some(marker) = marker
                        {
                            if action == DiffAction::Stage
                                && let Some(split) = this.split_entity()
                            {
                                if this.block_count() > 1 {
                                    this.pending_stage_feedback = Some(marker);
                                } else {
                                    let shape = split.read(cx).stage_departure(&marker, window, cx);
                                    this.block_feedback = shape.map(|shape| {
                                        cx.new(|cx| BlockFeedback::new(shape, action, cx))
                                    });
                                }
                            } else {
                                this.show_block_fade(&marker, marker_bounds, action, cx);
                            }
                        }
                        let event = DiffChangeApplied::new(root, target.path, group, action);
                        cx.emit(if is_block { event.for_block() } else { event });
                    },
                    Err(error) if error.needs_revalidation() => {
                        window.push_notification(
                            Notification::error(error.to_string()).autohide(false),
                            cx,
                        );
                        cx.emit(DiffChangeApplied::needs_revalidation(
                            root,
                            target.path,
                            group,
                            action,
                        ));
                    },
                    Err(error) => {
                        if this.root == root && this.target.as_ref() == Some(&target) {
                            this.tool_error = Some(error.to_string().into());
                        }
                    },
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn show_block_fade(
        &mut self,
        marker: &DiffLinePosition,
        marker_bounds: Option<Bounds<Pixels>>,
        action: DiffAction,
        cx: &mut Context<Self>,
    ) {
        let shape = match self.split_entity() {
            Some(split) => split.read(cx).block_feedback_shape(marker, cx),
            None => marker_bounds.map(BlockFeedbackShape::marker),
        };
        self.block_feedback = shape.map(|shape| cx.new(|cx| BlockFeedback::new(shape, action, cx)));
    }

    pub fn choose_block(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(model) = &self.model else {
            return;
        };
        let Some(block) = model.blocks().iter().find(|block| block.index() == index) else {
            return;
        };
        let Some(line) = model
            .source_lines()
            .iter()
            .find(|line| block.contains(line.position()) && line.is_changed())
        else {
            return;
        };
        let Some(file) = self.state.read(cx).files().first() else {
            return;
        };
        let Some((side, number)) = preferred_line(line.modified_line(), line.original_line())
        else {
            return;
        };
        let position = DiffLinePosition::new(file.path().clone(), side, number as usize);
        self.current_block = Some(index);
        self.location = Some(position.clone());
        self.reveal_position(position, cx);
        cx.notify();
    }

    pub fn move_block(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let count = self.block_count();
        if count == 0 {
            return;
        }
        let next = match (self.current_block, backwards) {
            (Some(current), true) => (current + count - 1) % count,
            (Some(current), false) => (current + 1) % count,
            (None, true) => count - 1,
            (None, false) => 0,
        };
        self.choose_block(next, cx);
    }

    fn destination_after_stage(&self, index: usize, cx: &App) -> Option<DiffLinePosition> {
        let model = self.model.as_ref()?;
        let next = model.blocks().get(index + 1)?;
        let (side, line) = if let Some(line) = next.modified() {
            (DiffSide::Modified, line)
        } else {
            let staged = model.blocks().get(index)?;
            let shift: i64 = model
                .source_lines()
                .iter()
                .filter(|line| staged.contains(line.position()))
                .map(|line| i64::from(line.origin() == '+') - i64::from(line.origin() == '-'))
                .sum();
            (DiffSide::Original, u32::try_from(i64::from(next.original()?) + shift).ok()?)
        };
        let path = self.state.read(cx).files().first()?.path().clone();
        Some(DiffLinePosition::new(path, side, line as usize))
    }

    fn block_marker(&self, index: usize, cx: &App) -> Option<DiffLinePosition> {
        let block = self.model.as_ref()?.blocks().get(index)?;
        let (side, line) = preferred_line(block.modified(), block.original())?;
        let path = self.state.read(cx).files().first()?.path().clone();
        Some(DiffLinePosition::new(path, side, line as usize))
    }

    fn marker_action(
        &self,
        snapshot: &ToolSnapshot,
        position: &DiffLinePosition,
    ) -> Option<(usize, DiffAction)> {
        if !snapshot.is_current(self) {
            return None;
        }
        let group = self.target.as_ref()?.group?;
        let model = self.model.as_ref()?;
        let line = u32::try_from(position.line()).ok()?;
        let marker = Some((position.side(), line));
        let block = model
            .blocks()
            .iter()
            .find(|block| preferred_line(block.modified(), block.original()) == marker)?;
        Some((block.index(), index_action(group)))
    }

    pub fn apply_marker_action(
        &mut self,
        snapshot: &ToolSnapshot,
        position: DiffLinePosition,
        action: DiffAction,
        marker_bounds: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writes_busy() {
            return;
        }
        let Some((index, current)) = self.marker_action(snapshot, &position) else { return };
        if action == DiffAction::DiscardBlock {
            let mut snapshot = snapshot.clone();
            snapshot.block = Some(index);
            snapshot.location = Some(position);
            self.confirm_block_discard(snapshot, window, cx);
        } else if current == action {
            self.current_block = Some(index);
            self.location = Some(position);
            self.request_change(action, ToolScope::block(), marker_bounds, window, cx);
        }
    }
}

fn block_at_line(model: &DiffPatch, side: DiffSide, line: usize) -> Option<usize> {
    let source = model.source_position(endpoint(side, line).ok()?)?;
    model.blocks().iter().find(|block| block.contains(source)).map(ChangeBlock::index)
}

fn endpoint(side: DiffSide, line: usize) -> Result<LineEndpoint> {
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
        DiffAction::DiscardBlock => i18n::discard_block(),
    }
}

pub fn index_action(group: ChangeGroup) -> DiffAction {
    match group {
        ChangeGroup::Unstaged => DiffAction::stage(),
        ChangeGroup::Staged => DiffAction::unstage(),
    }
}

pub fn preferred_line(modified: Option<u32>, original: Option<u32>) -> Option<(DiffSide, u32)> {
    modified
        .map(|line| (DiffSide::Modified, line))
        .or_else(|| original.map(|line| (DiffSide::Original, line)))
}

#[derive(Debug, Error)]
enum ToolError {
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
