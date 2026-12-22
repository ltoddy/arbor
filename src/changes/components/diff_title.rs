use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex};
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};

use crate::changes::ChangesView;
use crate::i18n;

impl ChangesView {
    pub fn diff_title(&self, path: impl Into<SharedString>, cx: &Context<Self>) -> Div {
        let path: SharedString = path.into();
        let source = if self.historical_diff.is_some() { i18n::commit() } else { i18n::changes() };
        h_flex()
            .flex_shrink_0()
            .min_w_0()
            .gap_2()
            .px_3()
            .py_1()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(source),
            )
            .child(
                div()
                    .id("diff-path")
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_start()
                    .font_semibold()
                    .text_sm()
                    .child(path.clone())
                    .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx)),
            )
    }
}
