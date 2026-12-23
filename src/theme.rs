use std::rc::Rc;

use git2::Delta;
use gpui_kit::base::{ResizeHandleRenderer, ResizeHandleState};
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::resizable::resize_handle_appearance;
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, v_flex};
use gpui_kit::{App, Div, ElementId, Hsla, IntoElement as _, Rems, Styled as _, div, px, rems};

mod palette;

use self::palette::Palette;

pub const PANEL_HALF_GAP: Rems = rems(0.125);

pub const ISLAND_RADIUS: f32 = 16.;

pub fn install(cx: &mut App) {
    let light = Rc::new(Palette::for_mode(ThemeMode::Light).config(&cx.theme().light_theme));
    let dark = Rc::new(Palette::for_mode(ThemeMode::Dark).config(&cx.theme().dark_theme));
    let active = if cx.theme().is_dark() { dark.clone() } else { light.clone() };
    Theme::update(cx, |theme| {
        theme.light_theme = light;
        theme.dark_theme = dark;
        theme.apply_config(&active);
    });
}

pub fn panel(fill: Hsla) -> Div {
    v_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .rounded(px(ISLAND_RADIUS))
        .border_1()
        .border_color(fill)
        .bg(fill)
}

pub fn toolbar_button(id: impl Into<ElementId>, cx: &App) -> Button {
    Button::new(id).custom(
        ButtonCustomVariant::new(cx)
            .hover(cx.theme().button_hover)
            .active(cx.theme().button_active),
    )
}

pub fn dialog_surface(cx: &App) -> Hsla {
    Palette::for_mode(cx.theme().mode).dialog()
}

pub fn popup_surface(cx: &App) -> Hsla {
    Palette::for_mode(cx.theme().mode).popup()
}

pub fn error_surface(cx: &App) -> Hsla {
    Palette::for_mode(cx.theme().mode).error_surface()
}

pub fn error_border(cx: &App) -> Hsla {
    Palette::for_mode(cx.theme().mode).error_border()
}

pub fn diff_toolbar_surface(cx: &App) -> Hsla {
    Palette::for_mode(cx.theme().mode).diff_toolbar()
}

pub fn tab_selected_border(cx: &App) -> Hsla {
    Palette::for_mode(cx.theme().mode).tab_selected_border()
}

pub fn disabled_input_surface(cx: &App) -> Hsla {
    Palette::for_mode(cx.theme().mode).disabled_input()
}

pub fn editor_surface(cx: &App) -> Hsla {
    editor_surface_theme(cx.theme())
}

pub fn editor_surface_theme(theme: &Theme) -> Hsla {
    theme.highlight_theme.style.editor_background.unwrap_or(theme.background)
}

pub fn editor_foreground(cx: &App) -> Hsla {
    cx.theme().highlight_theme.style.editor_foreground.unwrap_or(cx.theme().foreground)
}

pub fn panel_resize_handle() -> ResizeHandleRenderer {
    let themed = resize_handle_appearance();
    Rc::new(move |handle, window, cx| {
        if handle.state() == ResizeHandleState::Idle {
            Some(div().into_any_element())
        } else {
            themed(handle, window, cx)
        }
    })
}

pub fn file_status_color(status: Delta, cx: &App) -> Hsla {
    Palette::for_mode(cx.theme().mode).file_status(status)
}

pub fn moved_accent(cx: &App) -> Hsla {
    moved_accent_theme(cx.theme())
}

pub fn moved_accent_theme(theme: &Theme) -> Hsla {
    Palette::for_mode(theme.mode).moved()
}

pub fn moved_background(cx: &App) -> Hsla {
    moved_background_theme(cx.theme())
}

pub fn moved_background_theme(theme: &Theme) -> Hsla {
    editor_surface_theme(theme).blend(moved_accent_theme(theme).opacity(0.22))
}
