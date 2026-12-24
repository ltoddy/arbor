use gpui_kit::component::IndexPath;

use crate::settings::view::{FontChoice, font_index};

#[test]
fn font_index_prefers_an_exact_family_name() {
    let choices = [
        FontChoice::new(None),
        FontChoice::new(Some("JetBrains Mono NL".into())),
        FontChoice::new(Some("JetBrains Mono".into())),
    ];

    assert_eq!(font_index(&choices, Some("JetBrains Mono")), IndexPath::new(2));
}

#[test]
fn font_index_falls_back_when_a_previously_selected_family_is_missing() {
    let choices = [FontChoice::new(None), FontChoice::new(Some("DejaVu Sans Mono".into()))];

    assert_eq!(font_index(&choices, Some("Removed Font")), IndexPath::new(0));
}
