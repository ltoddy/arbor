use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{Context, Div, ParentElement as _, Styled as _, Window, div};

use super::super::events::HistoryEvent;
use super::super::view::HistoryView;
use super::list_panel;
use crate::i18n;

pub fn render_worktrees(view: &HistoryView, window: &Window, cx: &Context<HistoryView>) -> Div {
    v_flex()
        .flex_1()
        .min_h_0()
        .child(
            h_flex()
                .flex_shrink_0()
                .justify_between()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(div().text_sm().font_semibold().child(i18n::worktrees()))
                .child(
                    Button::new("open-worktree")
                        .small()
                        .ghost()
                        .label(i18n::open_worktree())
                        .disabled(view.selected_worktree(cx).is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(path) = this.selected_worktree(cx).cloned() {
                                cx.emit(HistoryEvent::open_worktree(path));
                            }
                        })),
                ),
        )
        .child(list_panel("history-worktrees", &view.worktrees, window, cx))
}
