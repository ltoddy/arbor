mod store;
mod view;

use std::path::PathBuf;

use gpui_kit::component::dialog::DialogId;
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode, WindowExt as _};
use gpui_kit::{
    App, AppContext as _, Context, Global, ParentElement as _, SharedString, Styled as _, Window,
    WindowAppearance, px,
};

use self::store::{Appearance, Preferences, Store};
use self::view::FontFields;
use crate::changes::RefreshChanges;
use crate::i18n::{self, Language};
use crate::{desktop_commands, theme};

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
    if !cx.has_global::<Settings>() {
        return;
    }
    let preferences = {
        let settings = cx.global_mut::<Settings>();
        if settings.preferences.last_repository().is_some_and(|current| current == path.as_path()) {
            return;
        }
        settings.preferences.set_last_repository(Some(path));
        settings.preferences.clone()
    };
    cx.global::<Settings>().store.save_in_background(preferences, cx).detach();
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
                if cancel.read(cx).saving {
                    return false;
                }
                Settings::discard_preview(cx);
                true
            })
            .child(view.clone())
    });
    view.update(cx, |view, _| view.dialog = Some(id));
}

struct SettingsView {
    dialog: Option<DialogId>,
    draft: Preferences,
    fonts: FontFields,
    saving: bool,
    message: Option<String>,
}

impl SettingsView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = cx.global::<Settings>();
        let draft = settings.preferences.clone();
        let message = settings.load_error.as_ref().map(i18n::load_settings_failed);
        let fonts = FontFields::new(&draft, window, cx);
        Self { dialog: None, draft, fonts, saving: false, message }
    }

    fn snapshot(&self, cx: &App) -> Preferences {
        let mut preferences = self.draft.clone();
        self.fonts.read_into(&mut preferences, cx);
        preferences
    }

    fn preview(&self, cx: &mut App) {
        if !self.saving {
            Settings::preview(self.snapshot(cx), cx);
        }
    }

    fn change_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        self.draft.set_appearance(appearance);
        self.preview(cx);
        cx.notify();
    }

    fn change_wrap(&mut self, wrap_diff_lines: bool, cx: &mut Context<Self>) {
        self.draft.set_wrap_diff_lines(wrap_diff_lines);
        self.preview(cx);
        cx.notify();
    }

    fn change_language(&mut self, language: Language, window: &Window, cx: &mut Context<Self>) {
        if self.draft.language() == language {
            return;
        }
        self.draft.set_language(language);
        let preferences = self.snapshot(cx);
        Settings::preview(preferences.clone(), cx);
        Self::persist(preferences, SaveKind::language_change(), window, cx);
    }

    fn save(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let preferences = self.snapshot(cx);
        self.saving = true;
        self.message = None;
        Self::persist(preferences, SaveKind::explicit(), window, cx);
        cx.notify();
    }

    fn cancel(&self, window: &mut Window, cx: &mut App) {
        if let Some(id) = self.dialog {
            Settings::discard_preview(cx);
            window.close_dialog_by_id(id, cx);
        }
    }

    fn persist(preferences: Preferences, kind: SaveKind, window: &Window, cx: &mut Context<Self>) {
        let write = cx.global::<Settings>().store.save_in_background(preferences, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = write.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let is_explicit = matches!(kind, SaveKind::Explicit);
                if is_explicit {
                    this.saving = false;
                }
                match result {
                    Ok(preferences) => {
                        let language_changed = Settings::commit(preferences, cx);
                        if is_explicit && let Some(id) = this.dialog {
                            window.close_dialog_by_id(id, cx);
                        }
                        if language_changed {
                            cx.dispatch_action(&RefreshChanges::new());
                        }
                    },
                    Err(error) => {
                        this.message = Some(i18n::save_settings_failed(error));
                    },
                }
                cx.notify();
            });
        })
        .detach();
    }
}

enum SaveKind {
    LanguageChange,
    Explicit,
}

impl SaveKind {
    fn language_change() -> Self {
        Self::LanguageChange
    }

    fn explicit() -> Self {
        Self::Explicit
    }
}
