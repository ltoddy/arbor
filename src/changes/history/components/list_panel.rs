use gpui_kit::component::list::List;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    App, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Window, div,
};

use super::super::list::Rows;

pub fn list_panel<T: 'static>(
    id: &'static str,
    list: &Rows<T>,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let focused = list.read(cx).focus_handle(cx).is_focused(window);
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .min_w_0()
        .border_1()
        .border_color(if focused { cx.theme().ring } else { gpui_kit::transparent_black() })
        .child(List::new(list).small())
}
