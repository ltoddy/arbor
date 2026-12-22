use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _};
use gpui_kit::{Context, IntoElement, ParentElement as _, Styled as _, div};

use crate::i18n;
use crate::settings::view::SettingsView;

pub fn wrap_switch(view: &SettingsView, cx: &mut Context<SettingsView>) -> impl IntoElement {
    Switch::new("wrap-diff-lines")
        .label(i18n::wrap_diff_lines())
        .checked(view.wrap_diff_lines)
        .disabled(view.saving)
        .on_change(cx.listener(|this, checked: &bool, _, cx| {
            this.wrap_diff_lines = *checked;
            this.preview(cx);
            cx.notify();
        }))
}

pub fn error_message(
    view: &SettingsView,
    cx: &mut Context<SettingsView>,
) -> Option<impl IntoElement> {
    view.message
        .as_ref()
        .map(|message| div().text_sm().text_color(cx.theme().danger).child(message.clone()))
}
