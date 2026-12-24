use git2::Delta;
use gpui_kit::Hsla;
use gpui_kit::component::highlighter::HighlightThemeStyle;
use gpui_kit::component::{ThemeConfig, ThemeMode, try_parse_color};

use crate::theme::palette::Palette;

#[test]
fn file_status_colors_group_related_changes_without_merging_distinct_categories() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let palette = Palette::for_mode(mode);
        let categories = [
            Delta::Added,
            Delta::Modified,
            Delta::Deleted,
            Delta::Untracked,
            Delta::Conflicted,
            Delta::Unreadable,
            Delta::Unmodified,
        ];
        for (index, &category) in categories.iter().enumerate() {
            for &other in &categories[index + 1..] {
                assert_ne!(
                    palette.file_status(category),
                    palette.file_status(other),
                    "{mode:?}: {category:?} and {other:?} need distinct colors"
                );
            }
        }
        for (status, category) in [
            (Delta::Copied, Delta::Added),
            (Delta::Renamed, Delta::Modified),
            (Delta::Typechange, Delta::Modified),
            (Delta::Ignored, Delta::Unmodified),
        ] {
            assert_eq!(
                palette.file_status(status),
                palette.file_status(category),
                "{mode:?}: {status:?}"
            );
        }
    }
}

#[test]
fn unreadable_files_use_the_warning_color_and_inactive_files_use_muted_text() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let palette = Palette::for_mode(mode);
        let config = palette.config(&ThemeConfig::default());

        let warning = config.colors.warning.as_deref().expect("palette defines a warning color");
        let muted = config.colors.muted_foreground.as_deref().expect("palette defines muted text");
        for (status, color) in [(Delta::Unreadable, warning), (Delta::Unmodified, muted)] {
            let expected = try_parse_color(color).expect("palette emits valid color tokens");
            assert_eq!(palette.file_status(status), expected, "{mode:?}: {status:?}");
        }
    }
}

#[test]
fn both_modes_share_brand_and_selection_roles_but_not_surface_colors() {
    let base = ThemeConfig::default();
    let light = Palette::for_mode(ThemeMode::Light).config(&base);
    let dark = Palette::for_mode(ThemeMode::Dark).config(&base);

    assert_eq!(light.mode, ThemeMode::Light);
    assert_eq!(dark.mode, ThemeMode::Dark);
    assert_ne!(light.colors.background, dark.colors.background);
    assert_ne!(light.colors.foreground, dark.colors.foreground);
    assert_eq!(light.colors.primary, dark.colors.primary);
    for config in [light, dark] {
        let colors = config.colors;
        assert!(colors.primary.is_some(), "{:?} needs a brand color", config.mode);
        assert_eq!(colors.ring, colors.primary, "{:?}", config.mode);
        assert_eq!(colors.drag_border, colors.ring, "{:?}", config.mode);
        assert!(colors.selection.is_some(), "{:?} needs a selection color", config.mode);
        assert_eq!(colors.list_active, colors.selection, "{:?}", config.mode);
        assert_eq!(colors.accent, colors.selection, "{:?}", config.mode);
        assert_ne!(colors.tab_active, colors.selection, "{:?}", config.mode);
    }
}

#[test]
fn palette_preserves_base_syntax_but_replaces_base_editor_colors() {
    let mut base = ThemeConfig::default();
    let source: HighlightThemeStyle = serde_json::from_str(
        r##"{"editor.background":"#112233","editor.foreground":"#445566","syntax":{"keyword":{"color":"#ff00aa"}}}"##,
    )
    .expect("load a base highlight theme with a custom keyword color");
    assert!(source.syntax.style("keyword").is_some(), "fixture must define a keyword style");
    base.highlight = Some(source.clone());

    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let palette = Palette::for_mode(mode);
        let config = palette.config(&base);
        let sidebar = config.colors.sidebar.as_deref().expect("Arbor supplies a sidebar color");
        let sidebar = try_parse_color(sidebar).expect("sidebar color token parses");
        let highlight = config.highlight.expect("Arbor supplies editor colors");

        assert_eq!(highlight.syntax, source.syntax, "{mode:?}");
        assert_eq!(highlight.editor_background, Some(sidebar), "{mode:?}");
        assert_ne!(highlight.editor_background, source.editor_background, "{mode:?}");
        assert!(highlight.editor_foreground.is_some(), "{mode:?} needs an editor foreground");
        assert_ne!(highlight.editor_foreground, source.editor_foreground, "{mode:?}");
    }
}

#[test]
fn dark_theme_keeps_idle_buttons_transparent_and_interaction_states_visible() {
    let config = Palette::for_mode(ThemeMode::Dark).config(&ThemeConfig::default());
    let colors = config.colors;

    let [idle, hover, active] =
        [colors.button, colors.button_hover, colors.button_active].map(|color| {
            let token = color.as_deref().expect("button state has a color");
            try_parse_color(token).expect("button color token parses")
        });

    assert_eq!(idle, Hsla::transparent_black());
    assert!(
        idle.a < hover.a && hover.a < active.a,
        "idle: {idle:?}, hover: {hover:?}, active: {active:?}"
    );
}
