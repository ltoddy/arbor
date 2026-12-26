use std::borrow::Borrow;
use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::diff::{
    Diff, DiffChangeIndicator, DiffGutterMarker, DiffHoverHighlight, DiffHunkSeparator,
    DiffLinePosition, DiffSide,
};
use gpui_kit::component::menu::{
    ContextMenuExt, DropdownMenu as _, PopupMenuItem, ShowContextMenu,
};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IconName, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, Pixels, SharedString, Styled as _, WeakEntity, Window, div,
};

use crate::repository::DiffAction;
use crate::workspace::diff::DiffView;
use crate::workspace::diff::patch_actions::{
    ToolSnapshot, action_label, index_action, preferred_line,
};
use crate::workspace::diff::split::SplitDiff;
use crate::{i18n, settings};

impl DiffView {
    fn block_controls(&self, cx: &App) -> Option<(Vec<DiffGutterMarker>, DiffAction, bool)> {
        let action = index_action(self.target.as_ref()?.group?);
        let model = self.model.as_ref().filter(|model| model.partial_error().is_none())?;
        let path = self.state.read(cx).files().first()?.path();
        let markers: Vec<_> = model
            .blocks()
            .iter()
            .filter_map(|block| {
                let (side, line) = preferred_line(block.modified(), block.original())?;
                let position = DiffLinePosition::new(path.clone(), side, line as usize);
                Some(DiffGutterMarker::new(("diff-apply", block.index()), position))
            })
            .collect();
        (!markers.is_empty()).then(|| (markers, action, self.writes_busy()))
    }

    fn render_split_block_controls(
        &self,
        split: &SplitDiff,
        snapshot: ToolSnapshot,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (markers, action, busy) = self.block_controls(cx)?;
        let discardable = action == DiffAction::Stage
            && self.model.as_ref().is_some_and(|model| model.is_block_discardable());
        let view = cx.weak_entity();
        let snapshot = Rc::new(snapshot);
        let label = SharedString::new_static(action_label(action));
        let discard = DiffAction::discard_block();
        let discard_label = discardable.then(|| SharedString::new_static(action_label(discard)));
        Some(split.block_controls(markers, move |marker, cx| {
            let hover = cx.theme().accent;
            let checkbox = Checkbox::new(marker.id().clone())
                .xsmall()
                .size_full()
                .items_center()
                .justify_center()
                .accessibility_label(label.clone())
                .tooltip(label.clone())
                .checked(action == DiffAction::Unstage)
                .disabled(busy)
                .when(!busy, |checkbox| checkbox.hover(move |style| style.bg(hover)))
                .on_change(on_marker_action(&view, &snapshot, marker, action, None));
            let mut row = h_flex().size_full().justify_center().gap_0p5();
            row = row.child(div().w_5().h_full().block_mouse_except_scroll().child(checkbox));
            if let Some(label) = &discard_label {
                row = row.child(
                    div().w_5().h_full().block_mouse_except_scroll().child(
                        Button::new((marker.id().clone(), "discard"))
                            .xsmall()
                            .ghost()
                            .size_full()
                            .icon(action_icon(discard))
                            .accessibility_label(label.clone())
                            .tooltip(label.clone())
                            .disabled(busy)
                            .on_click(on_marker_action(&view, &snapshot, marker, discard, None)),
                    ),
                );
            }
            row.into_any_element()
        }))
    }

    fn render_unified(&self, snapshot: ToolSnapshot, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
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
            .decorations(self.line_decorations(cx))
            .on_line_click(move |position, _, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.set_location(position.clone(), cx);
                });
            });
        if let Some((markers, action, busy)) = self.block_controls(cx) {
            let view = cx.weak_entity();
            let label = SharedString::new_static(action_label(action));
            diff = diff.gutter_markers(markers).render_gutter_marker(move |marker, _, _| {
                let bounds = Rc::new(Cell::new(None));
                let on_click =
                    on_marker_action(&view, &snapshot, marker, action, Some(bounds.clone()));
                div()
                    .child(
                        Button::new(marker.id().clone())
                            .xsmall()
                            .icon(action_icon(action))
                            .accessibility_label(label.clone())
                            .tooltip(label.clone())
                            .disabled(busy)
                            .on_click(on_click)
                            .ghost(),
                    )
                    .on_children_prepainted(move |children, _, _| {
                        bounds.set(children.first().copied())
                    })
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
            let controls = self.render_split_block_controls(split.read(cx), snapshot.clone(), cx);
            let right = pending.clone();
            let left = pending.clone();
            surface
                .id(("git-diff-selection-menu", split.entity_id()))
                .relative()
                .overflow_hidden()
                .child(split.clone())
                .children(controls)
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
            .when_some(self.block_feedback.clone(), |surface, feedback| {
                surface.child(div().absolute().inset_0().child(feedback))
            })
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
                let diff = view.read(cx);
                if let Some(model) = &diff.model {
                    for block in model.blocks() {
                        let index = block.index();
                        let item_view = view.clone();
                        let item = PopupMenuItem::new(i18n::block_lines(index + 1, block.count()))
                            .on_click(move |_, _, cx| {
                                item_view.update(cx, |this, cx| {
                                    this.choose_block(index, cx);
                                });
                            });
                        menu = menu.item(item.checked(diff.current_block == Some(index)));
                    }
                }
                view.update(cx, |this, cx| this.with_block_discard(menu, this.tool_snapshot(), cx))
                    .scrollable(true)
            })
            .into_any_element()
    }
}

fn action_icon(action: DiffAction) -> IconName {
    match action {
        DiffAction::Stage => IconName::ChevronLeft,
        DiffAction::Unstage => IconName::ChevronRight,
        DiffAction::DiscardBlock => IconName::Undo2,
    }
}

fn on_marker_action<E, S: Borrow<ToolSnapshot> + Clone + 'static>(
    view: &WeakEntity<DiffView>,
    snapshot: &S,
    marker: &DiffGutterMarker,
    action: DiffAction,
    bounds: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
) -> impl Fn(&E, &mut Window, &mut App) + 'static + use<E, S> {
    let view = view.clone();
    let snapshot = snapshot.clone();
    let position = marker.position().clone();
    move |_, window, cx| {
        let _ = view.update(cx, |this, cx| {
            let bounds = bounds.as_ref().and_then(|bounds| bounds.get());
            this.apply_marker_action(
                snapshot.borrow(),
                position.clone(),
                action,
                bounds,
                window,
                cx,
            );
        });
    }
}
