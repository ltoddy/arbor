use gpui_kit::component::list::List;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{Context, Div, ParentElement as _, Styled as _, div};

use crate::changes::ChangesView;
use crate::i18n;

impl ChangesView {
    pub fn sidebar(&self, cx: &Context<Self>) -> Div {
        let count = self.repository.as_ref().map_or(0, |repo| repo.changes().len());
        let sidebar = v_flex()
            .size_full()
            .min_h_0()
            .flex_shrink_0()
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().sidebar_foreground)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().font_semibold().text_sm().child(i18n::commit()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(i18n::changes_count(count)),
                    ),
            );
        let files = if count == 0 {
            div().flex_1().min_h_0().child(
                div().px_3().py_2().text_sm().text_color(cx.theme().muted_foreground).child(
                    if self.repository.is_some() {
                        i18n::no_changed_files()
                    } else {
                        i18n::no_repository_open()
                    },
                ),
            )
        } else {
            div().flex_1().min_h_0().child(List::new(&self.files).small())
        };
        sidebar.child(files).child(self.commit_controls(cx))
    }
}
