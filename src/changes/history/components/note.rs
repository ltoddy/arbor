use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Div, ParentElement as _, SharedString, Styled as _, div};

pub fn note(message: impl Into<SharedString>, cx: &App) -> Div {
    div().px_3().py_2().text_sm().text_color(cx.theme().muted_foreground).child(message.into())
}
