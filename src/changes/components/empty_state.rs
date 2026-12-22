use gpui_kit::component::{ActiveTheme as _, StyledExt as _, v_flex};
use gpui_kit::{App, Div, ParentElement as _, SharedString, Styled as _, div};

pub fn message_panel(title: &'static str, message: impl Into<SharedString>, cx: &App) -> Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .p_6()
        .text_center()
        .child(div().font_semibold().child(title))
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(message.into()))
}
