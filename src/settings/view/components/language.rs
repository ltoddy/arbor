use gpui_kit::component::Sizable as _;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::{Context, IntoElement};

use crate::i18n::{self, Language};
use crate::settings::view::SettingsView;
use crate::settings::view::components::field::field;

pub fn language_section(view: &SettingsView, cx: &mut Context<SettingsView>) -> impl IntoElement {
    let language_selected = Language::ALL.iter().position(|language| *language == view.language);
    field(
        i18n::language(),
        RadioGroup::horizontal("settings-language")
            .selected_index(language_selected)
            .children(
                Language::ALL.map(|language| {
                    Radio::new(language.id()).small().label(language.native_name())
                }),
            )
            .on_change(cx.listener(|this, ix: &usize, window, cx| {
                if let Some(language) = Language::ALL.get(*ix) {
                    this.change_language(*language, window, cx);
                }
            })),
    )
}
