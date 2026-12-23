mod store;
mod view;

use std::path::PathBuf;

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, WindowExt as _};
use gpui_kit::{
    App, AppContext as _, Global, ParentElement as _, SharedString, Styled as _, Window,
    WindowAppearance, px,
};

use self::store::{Preferences, Store};
use self::view::SettingsView;
use crate::{i18n, theme};

gpui_kit::actions!(arbor, [OpenSettings]);

impl OpenSettings {
    pub fn new() -> Self {
        Self
    }
}

struct Settings {
    store: Store,
    preferences: Preferences,
    preview: Option<Preferences>,
    load_error: Option<String>,
    default_interface: SharedString,
    default_diff: SharedString,
}

impl Global for Settings {}

impl Settings {
    fn load(theme: &Theme) -> Self {
        let store = Store::new();
        let (preferences, load_error) = match store.load() {
            Ok(preferences) => (preferences, None),
            Err(error) => (Preferences::default(), Some(error.to_string())),
        };
        Self {
            store,
            preferences,
            preview: None,
            load_error,
            default_interface: theme.font_family.clone(),
            default_diff: theme.mono_font_family.clone(),
        }
    }

    fn active_preferences(&self) -> &Preferences {
        self.preview.as_ref().unwrap_or(&self.preferences)
    }
}

pub fn init(cx: &mut App) {
    let settings = Settings::load(cx.theme());
    cx.set_global(settings);
    apply(cx);
}

fn apply(cx: &mut App) {
    let language = cx.global::<Settings>().active_preferences().language();
    language.activate();
    let appearance = cx.global::<Settings>().active_preferences().appearance().native();
    cx.set_window_appearance(appearance);
    update_theme_mode(appearance.unwrap_or_else(|| cx.window_appearance()), cx);
    apply_fonts(cx);
}

fn apply_fonts(cx: &mut App) {
    let settings = cx.global::<Settings>();
    let preferences = settings.active_preferences();
    let installed = (preferences.interface_font().is_some() || preferences.diff_font().is_some())
        .then(|| cx.text_system().all_font_names());
    let font = |requested: Option<&str>, default: &SharedString| {
        requested
            .filter(|name| {
                installed.as_ref().is_some_and(|fonts| fonts.iter().any(|font| font == name))
            })
            .map_or_else(|| default.clone(), |name| name.to_owned().into())
    };
    let interface = font(preferences.interface_font(), &settings.default_interface);
    let diff = font(preferences.diff_font(), &settings.default_diff);
    let interface_size = px(f32::from(preferences.interface_font_size()));
    let diff_size = px(f32::from(preferences.diff_font_size()));
    Theme::update(cx, |theme| {
        theme.font_family = interface;
        theme.font_size = interface_size;
        theme.mono_font_family = diff;
        theme.mono_font_size = diff_size;
    });
}

pub fn sync_appearance(appearance: WindowAppearance, cx: &mut App) {
    if cx
        .try_global::<Settings>()
        .is_some_and(|settings| settings.active_preferences().appearance().native().is_none())
        && update_theme_mode(appearance, cx)
    {
        apply_fonts(cx);
    }
}

fn update_theme_mode(appearance: WindowAppearance, cx: &mut App) -> bool {
    let mode = ThemeMode::from(appearance);
    if cx.theme().mode == mode {
        return false;
    }
    Theme::change(mode, None, cx);
    true
}

pub fn wrap_diff_lines(cx: &App) -> bool {
    cx.try_global::<Settings>()
        .is_some_and(|settings| settings.active_preferences().wrap_diff_lines())
}

pub fn last_repository(cx: &App) -> Option<PathBuf> {
    cx.try_global::<Settings>()
        .and_then(|settings| settings.preferences.last_repository().map(|path| path.to_path_buf()))
}

pub fn remember_repository(path: PathBuf, cx: &mut App) {
    let Some(store) = cx.try_global::<Settings>().map(|settings| settings.store.clone()) else {
        return;
    };
    let preferences = {
        let settings = cx.global_mut::<Settings>();
        if settings.preferences.last_repository().is_some_and(|current| current == path.as_path()) {
            return;
        }
        settings.preferences.set_last_repository(Some(path));
        settings.preferences.clone()
    };
    cx.background_spawn(async move {
        let _ = store.save(&preferences);
    })
    .detach();
}

pub fn open(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) || !cx.has_global::<Settings>() {
        return;
    }
    let view = cx.new(|cx| SettingsView::new(window, cx));
    let body = view.clone();
    let id = window.open_dialog(cx, move |dialog, _, cx| {
        let view = &body;
        let save = view.clone();
        let cancel = view.clone();
        dialog
            .bg(theme::dialog_surface(cx))
            .title(i18n::settings_title())
            .centered()
            .overlay_closable(false)
            .close_button(false)
            .on_ok(move |_, window, cx| {
                save.update(cx, |view, cx| view.save(window, cx));
                false
            })
            .on_cancel(move |_, _, cx| {
                if cancel.read(cx).is_saving() {
                    return false;
                }
                discard_preview(cx);
                true
            })
            .child(view.clone())
    });
    view.update(cx, |view, _| view.set_dialog(id));
}

fn preview(preferences: Preferences, cx: &mut App) {
    let settings = cx.global_mut::<Settings>();
    if settings.active_preferences() != &preferences {
        settings.preview = (preferences != settings.preferences).then_some(preferences);
        apply(cx);
    }
}

fn discard_preview(cx: &mut App) {
    if cx.global_mut::<Settings>().preview.take().is_some() {
        apply(cx);
    }
}

pub fn commit(preferences: Preferences, cx: &mut App) -> bool {
    let settings = cx.global_mut::<Settings>();
    let language = preferences.language();
    let language_changed = settings.preferences.language() != language;
    let changed = settings.active_preferences() != &preferences;
    settings.preferences = preferences;
    settings.preview = None;
    settings.load_error = None;
    if changed {
        apply(cx);
    }
    if language_changed {
        i18n::apply(language, cx);
    }
    language_changed
}
