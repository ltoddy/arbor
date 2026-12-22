use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::{Context, IntoElement};

use crate::i18n;
use crate::settings::store::Appearance;
use crate::settings::view::SettingsView;
use crate::settings::view::components::field::field;

pub fn appearance_section(view: &SettingsView, cx: &mut Context<SettingsView>) -> impl IntoElement {
    let selected = Appearance::ALL.iter().position(|mode| *mode == view.appearance);
    field(
        i18n::theme(),
        RadioGroup::horizontal("theme")
            .selected_index(selected)
            .disabled(view.saving)
            .children(Appearance::ALL.map(|mode| Radio::new(mode.id()).label(theme_label(mode))))
            .on_change(cx.listener(|this, ix: &usize, _, cx| {
                if let Some(mode) = Appearance::ALL.get(*ix) {
                    this.appearance = *mode;
                    this.preview(cx);
                    cx.notify();
                }
            })),
    )
}

fn theme_label(appearance: Appearance) -> &'static str {
    match appearance {
        Appearance::System => i18n::theme_system(),
        Appearance::Light => i18n::theme_light(),
        Appearance::Dark => i18n::theme_dark(),
    }
}
