use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, h_flex,
};
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};

use crate::changes::ChangesView;
use crate::{i18n, settings};

impl ChangesView {
    pub fn toolbar(&self, cx: &Context<Self>) -> Div {
        let busy = self.repository_busy();
        let mut bar = h_flex()
            .flex_shrink_0()
            .min_w_0()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("open-repository")
                    .small()
                    .label(i18n::open_repository_menu())
                    .disabled(busy)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.choose_repository(window, cx)),
                    ),
            );
        if let Some(repository) = &self.repository {
            let path = SharedString::from(repository.root().display().to_string());
            let name = repository
                .root()
                .file_name()
                .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned().into());
            bar = bar.child(
                h_flex()
                    .id("repository-name")
                    .min_w_0()
                    .gap_2()
                    .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
                    .child(div().min_w_0().truncate().font_semibold().text_sm().child(name))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(crate::changes::labels::branch_label(repository.branch())),
                    ),
            );
        }
        bar.child(div().flex_1())
            .children(self.loading_repository.then(Spinner::new))
            .child(
                Button::new("refresh-changes")
                    .small()
                    .ghost()
                    .label(i18n::refresh())
                    .disabled(busy || self.repository.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.refresh(window, cx))),
            )
            .child(
                Button::new("toggle-history")
                    .small()
                    .ghost()
                    .label(if self.show_history {
                        i18n::hide_git_log()
                    } else {
                        i18n::show_git_log()
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_history = !this.show_history;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("open-settings")
                    .small()
                    .ghost()
                    .label(i18n::menu_settings())
                    .on_click(|_, window, cx| settings::open(window, cx)),
            )
    }
}
