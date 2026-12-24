use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{
    Diff, DiffChangeIndicator, DiffGutterMarker, DiffHoverHighlight, DiffHunkSeparator,
    DiffLinePosition, DiffSide,
};
use gpui_kit::component::menu::{
    ContextMenuExt, DropdownMenu as _, PopupMenuItem, ShowContextMenu,
};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, Styled as _, div, relative,
};

use crate::changes::diff::DiffView;
use crate::changes::diff::continuous::ContinuousSelection;
use crate::changes::diff::tools::{ToolSnapshot, action_label, index_action, preferred_line};
use crate::repository::DiffAction;
use crate::{i18n, settings};

impl DiffView {
    fn change_markers(&self, cx: &App) -> Vec<DiffGutterMarker> {
        let Some(group) = self.target.as_ref().and_then(|target| target.group) else {
            return Vec::new();
        };
        let Some(model) = self.model.as_ref().filter(|model| model.partial_error().is_none())
        else {
            return Vec::new();
        };
        let Some(file) = self.state.read(cx).files().first() else {
            return Vec::new();
        };
        let path = file.path().clone();
        let apply_label = action_label(index_action(group));
        let mut markers = Vec::new();
        for block in model.blocks() {
            let Some((side, line)) = preferred_line(block.modified(), block.original()) else {
                continue;
            };
            let position = DiffLinePosition::new(path.clone(), side, line as usize);
            markers.push(
                DiffGutterMarker::new(("diff-apply", block.index()), position)
                    .with_label(apply_label),
            );
        }
        markers
    }

    fn render_unified(&self, marker_snapshot: ToolSnapshot, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        let click_view = view.clone();
        let markers = self.change_markers(cx);
        let marked = !markers.is_empty();
        let text_patch = self
            .state
            .read(cx)
            .files()
            .iter()
            .any(|file| file.additions() > 0 || file.deletions() > 0);
        let mut diff = Diff::new(&self.state)
            .header_visible(!text_patch)
            .soft_wrap(settings::wrap_diff_lines(cx))
            .hunk_separator(DiffHunkSeparator::LineInfo)
            .change_indicator(DiffChangeIndicator::Bars)
            .hover_highlight(DiffHoverHighlight::LineNumber)
            .gutter_markers(markers)
            .decorations(self.line_decorations(cx))
            .on_line_click(move |position, _, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.set_location(position.clone(), cx);
                });
            });
        if marked {
            diff = diff.render_gutter_marker(move |marker, _, cx| {
                let Some(view) = click_view.upgrade() else {
                    return div().into_any_element();
                };
                let position = marker.position().clone();
                let this = view.read(cx);
                let id = marker.id().clone();
                if let Some((_, action)) = this.marker_action(&marker_snapshot, &position) {
                    block_arrow(id, action_icon(action), action_label(action))
                        .disabled(this.writes_busy())
                        .on_click({
                            let snapshot = marker_snapshot.clone();
                            move |_, window, cx| {
                                view.update(cx, |this, cx| {
                                    this.apply_marker_action(
                                        &snapshot,
                                        position.clone(),
                                        action,
                                        window,
                                        cx,
                                    );
                                });
                            }
                        })
                        .into_any_element()
                } else {
                    let icon = match position.side() {
                        DiffSide::Original => IconName::ChevronsRight,
                        DiffSide::Modified => IconName::ChevronsLeft,
                    };
                    block_arrow(id, icon, i18n::this_block()).disabled(true).into_any_element()
                }
            });
        }
        diff.size_full().into_any_element()
    }

    pub fn render_document(&self, cx: &mut Context<Self>) -> AnyElement {
        let surface = div().size_full().min_w_0().min_h_0();
        let view = cx.weak_entity();
        let snapshot = self.tool_snapshot();
        let split_id = self.split_entity().map(Entity::entity_id);
        let pending = Rc::new(Cell::new(None));
        let surface = if let Some(split) = self.split_entity() {
            let split = split.clone();
            let apply_view = view.clone();
            let apply_snapshot = snapshot.clone();
            let available = self.target.as_ref().and_then(|target| target.group).map(index_action);
            let busy = self.writes_busy();
            let controls = split.read(cx).gutter_controls(self.change_markers(cx), move |marker| {
                let arrow = |id: &'static str, action| {
                    let enabled = !busy && Some(action) == available;
                    block_arrow(id, action_icon(action), action_label(action))
                        .w(relative(0.5))
                        .h_full()
                        .tab_stop(enabled)
                        .disabled(!enabled)
                        .on_click({
                            let view = apply_view.clone();
                            let snapshot = apply_snapshot.clone();
                            let position = marker.position().clone();
                            move |_, window, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.apply_marker_action(
                                        &snapshot,
                                        position.clone(),
                                        action,
                                        window,
                                        cx,
                                    );
                                });
                            }
                        })
                };
                div()
                    .id(marker.id().clone())
                    .flex()
                    .size_full()
                    .child(arrow("stage-block", DiffAction::stage()))
                    .child(arrow("unstage-block", DiffAction::unstage()))
                    .into_any_element()
            });
            let right = pending.clone();
            let left = pending.clone();
            surface
                .id(("git-diff-selection-menu", split.entity_id()))
                .relative()
                .overflow_hidden()
                .child(split.clone())
                .child(controls)
                .capture_any_mouse_down(move |event, _, cx| {
                    if event.button == MouseButton::Right {
                        right.set(Some((
                            event.button,
                            split.read(cx).selection_at(event.position, cx),
                        )));
                    }
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        let Some(split) =
                            this.split_entity().filter(|split| Some(split.entity_id()) == split_id)
                        else {
                            return;
                        };
                        let split = split.read(cx);
                        if event.click_count != 1
                            || split.icon_position_at(event.position, cx).is_none()
                            || this.writes_busy()
                            || this
                                .model
                                .as_ref()
                                .is_none_or(|model| model.partial_error().is_some())
                        {
                            return;
                        }
                        let Some(selection) = split.selection_at(event.position, cx) else {
                            return;
                        };
                        left.set(Some((event.button, Some(selection))));
                        if !split.is_focused(window, cx) {
                            this.focus(window, cx);
                        }
                        window.dispatch_action(Box::new(ShowContextMenu), cx);
                        cx.stop_propagation();
                    }),
                )
        } else {
            surface
                .id("git-diff-selection-menu")
                .relative()
                .child(self.render_unified(snapshot.clone(), cx))
                .children(self.overview.clone().map(|overview| overview.ruler()))
        };
        surface
            .context_menu(move |menu, _, cx| {
                let Some(view) = view.upgrade() else {
                    return menu;
                };
                view.update(cx, |this, cx| {
                    if !snapshot.is_current(this)
                        || this.split_entity().map(Entity::entity_id) != split_id
                    {
                        return menu;
                    }
                    if let Some((button, selection)) = pending.take() {
                        this.set_split_selection(selection.as_ref(), cx);
                        if button == MouseButton::Left
                            && (this.writes_busy() || this.selected_scope.is_none())
                        {
                            return menu;
                        }
                    }
                    this.selection_menu(menu, cx)
                })
            })
            .occlude(true)
            .into_any_element()
    }

    pub fn selection_status_text(&self) -> Option<String> {
        let position = self.location.as_ref()?;
        let location = if position.side() == DiffSide::Original {
            i18n::original_line(position.line())
        } else {
            i18n::modified_line(position.line())
        };
        Some(i18n::selection_status(self.selected_count, location))
    }

    pub fn block_selector(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.block_count();
        let label = i18n::block_position(
            self.current_block
                .map(|index| (index + 1).to_string())
                .unwrap_or_else(|| "—".to_string()),
            count,
        );
        let view = cx.weak_entity();
        Button::new("diff-block-selector")
            .small()
            .ghost()
            .compact()
            .font_family(cx.theme().mono_font_family.clone())
            .label(label)
            .dropdown_caret(true)
            .disabled(count == 0)
            .dropdown_menu(move |mut menu, _, cx| {
                let Some(view) = view.upgrade() else {
                    return menu;
                };
                let blocks = view.read(cx).model.as_ref().map(|model| model.blocks().to_vec());
                if let Some(blocks) = blocks {
                    for block in blocks {
                        let index = block.index();
                        let item_view = view.clone();
                        let item = PopupMenuItem::new(i18n::block_lines(index + 1, block.count()))
                            .on_click(move |_, _, cx| {
                                item_view.update(cx, |this, cx| {
                                    this.choose_block(index, cx);
                                });
                            });
                        menu = menu.item(item.checked(view.read(cx).current_block == Some(index)));
                    }
                }
                menu.scrollable(true)
            })
            .into_any_element()
    }
}

fn block_arrow(id: impl Into<ElementId>, icon: IconName, label: &'static str) -> Button {
    Button::new(id).xsmall().ghost().compact().icon(icon).accessibility_label(label).tooltip(label)
}

fn action_icon(action: DiffAction) -> IconName {
    match action {
        DiffAction::Stage => IconName::ChevronsLeft,
        DiffAction::Unstage => IconName::ChevronsRight,
    }
}

impl DiffView {
    pub fn set_split_selection(
        &mut self,
        selection: Option<&ContinuousSelection>,
        cx: &mut Context<Self>,
    ) {
        self.update_line_selection(selection.and_then(ContinuousSelection::lines).cloned(), cx);
        if let Some(selection) = selection {
            self.set_location(selection.position().clone(), cx);
        } else {
            self.current_block = None;
            self.location = None;
            cx.notify();
        }
    }
}
