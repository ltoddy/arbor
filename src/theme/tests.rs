use std::sync::Arc;

use gpui_kit::component::Theme;
use gpui_kit::{Hsla, rgba};

use crate::theme::editor_surface_theme;

#[test]
fn editor_surface_prefers_the_syntax_theme_background() {
    let mut theme = Theme::default();
    theme.background = rgba(0x1234_56ff).into();
    let editor: Hsla = rgba(0xabcd_efff).into();
    Arc::make_mut(&mut theme.highlight_theme).style.editor_background = Some(editor);

    assert_eq!(editor_surface_theme(&theme), editor);
}

#[test]
fn editor_surface_falls_back_to_the_application_background() {
    let mut theme = Theme::default();
    theme.background = rgba(0x1234_56ff).into();
    Arc::make_mut(&mut theme.highlight_theme).style.editor_background = None;

    assert_eq!(editor_surface_theme(&theme), theme.background);
}
