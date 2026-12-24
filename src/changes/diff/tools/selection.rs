use gpui_kit::component::diff::{DiffLinePosition, DiffLineRange, DiffSide};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{AppContext as _, Context, Window};

use crate::changes::diff::tools::{
    ToolError, ToolScope, ToolSnapshot, endpoint, index_action, preferred_line,
};
use crate::changes::diff::{DiffView, DiffViewEvent};
use crate::i18n;
use crate::repository::{
    ChangeBlock, DiffAction, DiffPatch, DiffRequest, LineSelection, PatchScope,
};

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
        self.current_block = self
            .model
            .as_ref()
            .and_then(|model| block_at_line(model, position.side(), position.line()));
        self.location = Some(position);
        cx.notify();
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
            let label = match action {
                DiffAction::Stage => i18n::stage_scope(name),
                DiffAction::Unstage => i18n::unstage_scope(name),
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
        menu
    }

    pub fn request_change(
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
        if action != index_action(group) {
            return;
        }
        let Some(patch_scope) = self.scope_patch(scope) else {
            return;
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
                        cx.emit(DiffViewEvent::index_changed(root, target.path, group));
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
        if current != action {
            return;
        }
        self.current_block = Some(index);
        self.location = Some(position);
        self.request_change(action, ToolScope::block(), window, cx);
    }
}

fn block_at_line(model: &DiffPatch, side: DiffSide, line: usize) -> Option<usize> {
    let source = model.source_position(endpoint(side, line).ok()?)?;
    model.blocks().iter().find(|block| block.contains(source)).map(ChangeBlock::index)
}
