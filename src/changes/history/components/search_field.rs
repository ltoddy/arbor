use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _};
use gpui_kit::{App, Div, Entity, ParentElement as _, Styled as _, div};

pub fn search_field(label: &'static str, input: &Entity<InputState>, cx: &App) -> Div {
    div().flex_shrink_0().min_w_0().px_3().py_1().child(
        Input::new(input)
            .small()
            .aria_label(label)
            .cleanable(true)
            .prefix(Icon::new(IconName::Search).small().text_color(cx.theme().muted_foreground)),
    )
}
