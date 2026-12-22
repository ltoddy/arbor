use gpui_kit::component::IndexPath;
use gpui_kit::component::select::{SearchableVec, Select, SelectItem, SelectState};
use gpui_kit::{IntoElement, ParentElement as _, SharedString, Styled as _, div};

use crate::i18n;
use crate::settings::view::SettingsView;
use crate::settings::view::components::field::field;

#[derive(Clone)]
pub struct FontChoice {
    family: Option<String>,
}

impl FontChoice {
    pub fn new(family: Option<String>) -> Self {
        Self { family }
    }
}

impl SelectItem for FontChoice {
    type Value = Option<String>;

    fn title(&self) -> SharedString {
        self.family
            .as_ref()
            .map_or_else(|| i18n::default_font().into(), |family| family.clone().into())
    }

    fn value(&self) -> &Self::Value {
        &self.family
    }
}

#[derive(Clone)]
pub struct FontSize(u8);

impl FontSize {
    pub fn new(size: u8) -> Self {
        Self(size)
    }
}

impl SelectItem for FontSize {
    type Value = u8;

    fn title(&self) -> SharedString {
        format!("{} px", self.0).into()
    }

    fn value(&self) -> &Self::Value {
        &self.0
    }
}

pub type FontSelect = SelectState<SearchableVec<FontChoice>>;

pub fn font_index(choices: &[FontChoice], family: Option<impl AsRef<str>>) -> IndexPath {
    let family: Option<&str> = family.as_ref().map(|value| value.as_ref());
    let ix = choices.iter().position(|choice| choice.family.as_deref() == family).unwrap_or(0);
    IndexPath::default().row(ix)
}

pub fn interface_grid(view: &SettingsView) -> impl IntoElement {
    div()
        .grid()
        .grid_cols(2)
        .gap_3()
        .child(field(
            i18n::interface_font(),
            Select::new(&view.interface_font)
                .id("interface-font")
                .accessibility_label(i18n::interface_font())
                .disabled(view.saving)
                .w_full(),
        ))
        .child(field(
            i18n::interface_font_size(),
            Select::new(&view.interface_size)
                .id("interface-font-size")
                .accessibility_label(i18n::interface_font_size())
                .disabled(view.saving)
                .w_full(),
        ))
}

pub fn diff_grid(view: &SettingsView) -> impl IntoElement {
    div()
        .grid()
        .grid_cols(2)
        .gap_3()
        .child(field(
            i18n::diff_font(),
            Select::new(&view.diff_font)
                .id("diff-font")
                .accessibility_label(i18n::diff_font())
                .disabled(view.saving)
                .w_full(),
        ))
        .child(field(
            i18n::diff_font_size(),
            Select::new(&view.diff_size)
                .id("diff-font-size")
                .accessibility_label(i18n::diff_font_size())
                .disabled(view.saving)
                .w_full(),
        ))
}
