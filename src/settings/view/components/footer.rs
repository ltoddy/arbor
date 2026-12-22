use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{Disableable as _, WindowExt as _};
use gpui_kit::{Context, IntoElement, ParentElement as _, Styled as _};

use crate::i18n;
use crate::settings::discard_preview;
use crate::settings::view::SettingsView;

pub fn footer(view: &SettingsView, cx: &mut Context<SettingsView>) -> impl IntoElement {
    DialogFooter::new()
        .gap_2()
        .child(Button::new("cancel-settings").label(i18n::cancel()).disabled(view.saving).on_click(
            cx.listener(|this, _, window, cx| {
                if let Some(id) = this.dialog {
                    discard_preview(cx);
                    window.close_dialog_by_id(id, cx);
                }
            }),
        ))
        .child(
            Button::new("save-settings")
                .primary()
                .label(if view.saving { i18n::saving() } else { i18n::save() })
                .disabled(view.saving)
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
        )
}
