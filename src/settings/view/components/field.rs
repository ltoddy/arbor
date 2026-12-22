use gpui_kit::component::v_flex;
use gpui_kit::{IntoElement, ParentElement as _, Styled as _, div};

pub fn field(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    v_flex().min_w_0().gap_1().child(div().text_sm().child(label)).child(control)
}
