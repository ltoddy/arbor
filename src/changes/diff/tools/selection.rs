use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::diff::{DiffLinePosition, DiffLineRange, DiffSide};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::{AppContext as _, Context, Styled as _, Window};

use crate::changes::diff::tools::{
    ToolError, ToolScope, ToolSnapshot, action_label, endpoint, index_action, preferred_line,
};
use crate::changes::diff::{DiffChangeApplied, DiffView};
use crate::repository::{
    ChangeBlock, ChangeGroup, DiffAction, DiffPatch, DiffRequest, LineSelection, PatchScope,
};
use crate::{i18n, theme};

#[cfg(test)]
mod tests;

impl DiffView {
    pub fn selection_changed(&mut self, cx: &mut Context<Self>) {
        if self.split_entity().is_none() {
            let range = self.state.read(cx).selected_lines();
            self.update_line_selection(range, cx);
        }
    }

    pub fn update_line_selection(
        &mut self,
        selection: Option<DiffLineRange>,
        cx: &mut Context<Self>,
    ) {
        if self.selection_snapshot == selection {
            return;
        }
        self.selection_snapshot = selection.clone();
        self.selected_scope = None;
        self.selected_count = 0;
        let Some(range) = selection else {
            return;
        };
        if !self.state.read(cx).files().first().is_some_and(|file| file.path() == range.path()) {
            return;
        }
        let Some(model) = &self.model else {
            return;
        };
        let result = (|| -> Result<PatchScope, ToolError> {
            let anchor = endpoint(range.side(), range.start())?;
            let head = endpoint(range.end_side(), range.end())?;
            let selection = LineSelection::from_endpoints(model, anchor, head)?;
            Ok(PatchScope::lines(selection))
        })();
        if let Ok(scope) = result {
            self.selected_count = model.selected_changed_line_count(&scope).unwrap_or(0);
            if self.selected_count > 0 {
                self.selected_scope = Some(scope);
            }
            let position =
                DiffLinePosition::new(range.path().clone(), range.end_side(), range.end());
            self.set_location(position, cx);
        }
    }

    pub fn set_location(&mut self, position: DiffLinePosition, cx: &mut Context<Self>) {
        self.current_block = self.block_at(&position);
        self.location = Some(position);
        cx.notify();
    }

    pub fn block_at(&self, position: &DiffLinePosition) -> Option<usize> {
        block_at_line(self.model.as_ref()?, position.side(), position.line())
    }

    pub fn scope_patch(&self, scope: ToolScope) -> Option<PatchScope> {
        match scope {
            ToolScope::File => Some(PatchScope::file()),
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
        snapshot.available[1] = block.is_some()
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
                                this.request_change(action, scope, window, cx);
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
        _window: &mut Window,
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
        let revision = self.revision;
        let destination = match (&patch_scope, action) {
            (PatchScope::Block(index), DiffAction::Stage) => {
                self.destination_after_stage(*index, cx)
            },
            _ => None,
        };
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
        let task = cx.background_spawn(async move { request.execute() });
        self.write_task = Some(cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.write_task = None;
                match result {
                    Ok(()) => {
                        if this.revision == revision {
                            this.pending_stage_destination = destination;
                        }
                        cx.emit(DiffChangeApplied::new(root, target.path, group, action));
                        cx.notify();
                    },
                    Err(error) => {
                        this.tool_error = Some(error.to_string());
                        cx.notify();
                    },
                }
            });
        }));
        cx.notify();
    }

    fn destination_after_stage(
        &self,
        index: usize,
        cx: &Context<Self>,
    ) -> Option<DiffLinePosition> {
        let model = self.model.as_ref()?;
        let next = model.blocks().get(index + 1)?;
        let path = self.state.read(cx).files().first()?.path().clone();
        let (side, line) = if let Some(line) = next.modified() {
            (DiffSide::Modified, line)
        } else {
            let staged = model.blocks().get(index)?;
            let shift = model
                .source_lines()
                .iter()
                .filter(|line| staged.contains(line.position()))
                .map(|line| i64::from(line.origin() == '+') - i64::from(line.origin() == '-'))
                .sum::<i64>();
            (DiffSide::Original, u32::try_from(i64::from(next.original()?) + shift).ok()?)
        };
        Some(DiffLinePosition::new(path, side, line as usize))
    }

    pub fn choose_block(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else {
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
        let Some(file) = self.state.read(cx).files().first().cloned() else {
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

    pub fn marker_action(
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
            self.request_change(action, ToolScope::block(), window, cx);
        }
    }
}

fn block_at_line(model: &DiffPatch, side: DiffSide, line: usize) -> Option<usize> {
    let source = model.source_position(endpoint(side, line).ok()?)?;
    model.blocks().iter().find(|block| block.contains(source)).map(ChangeBlock::index)
}
