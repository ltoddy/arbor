use gpui_kit::component::diff::DiffMode;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{App, Div, ParentElement as _, SharedString, Styled as _, div};

use crate::changes::ChangesView;

impl ChangesView {
    pub fn versions(
        &self,
        original: impl Into<SharedString>,
        modified: impl Into<SharedString>,
        cx: &App,
    ) -> Div {
        let original: SharedString = original.into();
        let modified: SharedString = modified.into();
        let row = h_flex()
            .items_stretch()
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .border_b_1()
            .border_color(cx.theme().border);
        if self.diff.read(cx).mode() == DiffMode::Split {
            row.child(
                div()
                    .w_1_2()
                    .px_3()
                    .py_1()
                    .border_r_1()
                    .border_color(cx.theme().border)
                    .child(original),
            )
            .child(div().w_1_2().px_3().py_1().child(modified))
        } else {
            row.child(div().px_3().py_1().child(format!("{original} → {modified}")))
        }
    }
}
