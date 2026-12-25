mod dialog;
mod store;

use std::path::{Path, PathBuf};

use async_channel::Sender;
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::{App, Global, SharedString, WindowAppearance, px};

pub use self::dialog::open;
use self::store::{Preferences, RepositoryHistory, Store};
use crate::desktop_commands;

gpui_kit::actions!(arbor, [OpenSettings]);

impl OpenSettings {
    pub fn new() -> Self {
        Self
    }
}

struct Settings {
    store: Store,
    preferences: Preferences,
    repository_history: RepositoryHistory,
    history_writer: Sender<RepositoryHistory>,
    preview: Option<Preferences>,
    load_error: Option<String>,
    default_interface: SharedString,
    default_diff: SharedString,
}

impl Global for Settings {}

impl Settings {
    fn load(cx: &App) -> Self {
        let store = Store::new();
        let (preferences, load_error) = match store.load() {
            Ok(preferences) => (preferences, None),
            Err(error) => (Preferences::default(), Some(error.to_string())),
        };
        let repository_history =
            store.load_repository_history(preferences.last_repository()).unwrap_or_else(|error| {
                eprintln!("arbor: could not load recent repositories: {error}");
                RepositoryHistory::from_last_repository(preferences.last_repository())
            });
        let history_writer = store.repository_history_writer(cx);
        Self {
            store,
            preferences,
            repository_history,
            history_writer,
            preview: None,
            load_error,
            default_interface: cx.theme().font_family.clone(),
            default_diff: cx.theme().mono_font_family.clone(),
        }
    }

    fn active_preferences(&self) -> &Preferences {
        self.preview.as_ref().unwrap_or(&self.preferences)
    }

    fn preview(preferences: Preferences, cx: &mut App) {
        let settings = cx.global_mut::<Self>();
        if settings.active_preferences() != &preferences {
            settings.preview = (preferences != settings.preferences).then_some(preferences);
            apply(cx);
        }
    }

    fn discard_preview(cx: &mut App) {
        if cx.global_mut::<Self>().preview.take().is_some() {
            apply(cx);
        }
    }

    fn commit(preferences: Preferences, cx: &mut App) -> bool {
        let settings = cx.global_mut::<Self>();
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
            language.activate();
            desktop_commands::rebuild_menus(cx);
            cx.refresh_windows();
        }
        language_changed
    }
}

pub fn init(cx: &mut App) {
    let settings = Settings::load(cx);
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

pub fn recent_repositories(cx: &App) -> &[PathBuf] {
    cx.try_global::<Settings>().map_or(&[], |settings| settings.repository_history.paths())
}

pub fn last_repository(cx: &App) -> Option<PathBuf> {
    recent_repositories(cx).first().cloned()
}

pub fn remember_repository(path: impl AsRef<Path>, cx: &mut App) {
    let path = path.as_ref();
    let settings = cx.global_mut::<Settings>();
    if settings.repository_history.remember(path) {
        let _ = settings.history_writer.force_send(settings.repository_history.clone());
    }
}
