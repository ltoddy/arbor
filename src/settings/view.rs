mod components;

use gpui_kit::component::dialog::DialogId;
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::component::{IndexPath, WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window,
};

use self::components::{
    FontChoice, FontSelect, FontSize, appearance_section, diff_grid, error_message, font_index,
    footer, interface_grid, language_section, wrap_switch,
};
use crate::changes::RefreshChanges;
use crate::i18n::{self, Language};
use crate::settings::store::{
    Appearance, DEFAULT_DIFF_SIZE, DEFAULT_INTERFACE_SIZE, DIFF_SIZES, INTERFACE_SIZES,
    Preferences, StoreError,
};
use crate::settings::{Settings, commit, preview};

pub struct SettingsView {
    dialog: Option<DialogId>,
    appearance: Appearance,
    language: Language,
    interface_font: Entity<FontSelect>,
    interface_size: Entity<SelectState<Vec<FontSize>>>,
    diff_font: Entity<FontSelect>,
    diff_size: Entity<SelectState<Vec<FontSize>>>,
    _subscriptions: [Subscription; 4],
    wrap_diff_lines: bool,
    saving: bool,
    message: Option<String>,
}

impl SettingsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = cx.global::<Settings>();
        let preferences = settings.preferences.clone();
        let message = settings.load_error.as_ref().map(i18n::load_settings_failed);
        let fonts = cx.text_system().all_font_names();
        let choices: Vec<_> = std::iter::once(FontChoice::new(None))
            .chain(
                fonts
                    .into_iter()
                    .filter(|name| !name.starts_with('.'))
                    .map(|name| FontChoice::new(Some(name))),
            )
            .collect();
        let interface = font_index(&choices, preferences.interface_font());
        let diff = font_index(&choices, preferences.diff_font());
        let interface_font = cx.new(|cx| {
            SelectState::new(SearchableVec::new(choices.clone()), Some(interface), window, cx)
                .searchable(true)
        });
        let diff_font = cx.new(|cx| {
            SelectState::new(SearchableVec::new(choices), Some(diff), window, cx).searchable(true)
        });
        let interface_size_index =
            INTERFACE_SIZES.iter().position(|size| *size == preferences.interface_font_size());
        let interface_size = cx.new(|cx| {
            SelectState::new(
                INTERFACE_SIZES.into_iter().map(FontSize::new).collect::<Vec<_>>(),
                interface_size_index.map(|ix| IndexPath::default().row(ix)),
                window,
                cx,
            )
        });
        let size = DIFF_SIZES.iter().position(|size| *size == preferences.diff_font_size());
        let diff_size = cx.new(|cx| {
            SelectState::new(
                DIFF_SIZES.into_iter().map(FontSize::new).collect::<Vec<_>>(),
                size.map(|ix| IndexPath::default().row(ix)),
                window,
                cx,
            )
        });
        let subscriptions = [
            cx.subscribe(&interface_font, |this, _, _: &SelectEvent<_>, cx| this.preview(cx)),
            cx.subscribe(&interface_size, |this, _, _: &SelectEvent<_>, cx| this.preview(cx)),
            cx.subscribe(&diff_font, |this, _, _: &SelectEvent<_>, cx| this.preview(cx)),
            cx.subscribe(&diff_size, |this, _, _: &SelectEvent<_>, cx| this.preview(cx)),
        ];
        Self {
            dialog: None,
            appearance: preferences.appearance(),
            language: preferences.language(),
            interface_font,
            interface_size,
            diff_font,
            diff_size,
            _subscriptions: subscriptions,
            wrap_diff_lines: preferences.wrap_diff_lines(),
            saving: false,
            message,
        }
    }

    pub fn set_dialog(&mut self, dialog: DialogId) {
        self.dialog = Some(dialog);
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    fn preferences(&self, cx: &App) -> Preferences {
        Preferences::new(
            self.appearance,
            self.language,
            self.interface_font.read(cx).selected_value().cloned().flatten(),
            self.interface_size
                .read(cx)
                .selected_value()
                .copied()
                .unwrap_or(DEFAULT_INTERFACE_SIZE),
            self.diff_font.read(cx).selected_value().cloned().flatten(),
            self.diff_size.read(cx).selected_value().copied().unwrap_or(DEFAULT_DIFF_SIZE),
            self.wrap_diff_lines,
        )
    }

    fn preview(&self, cx: &mut Context<Self>) {
        if !self.saving {
            preview(self.preferences(cx), cx);
        }
    }

    fn change_language(&mut self, language: Language, window: &Window, cx: &mut Context<Self>) {
        if self.language == language {
            return;
        }
        self.language = language;
        let preferences = self.preferences(cx);
        preview(preferences.clone(), cx);
        let store = cx.global::<Settings>().store.clone();
        let write = cx.background_spawn(async move {
            store.save(&preferences)?;
            Ok(preferences)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result: Result<_, StoreError> = write.await;
            let _ = this.update_in(cx, |this, _window, cx| {
                match result {
                    Ok(preferences) => {
                        let language_changed = commit(preferences, cx);
                        if language_changed {
                            cx.dispatch_action(&RefreshChanges::new());
                        }
                    },
                    Err(error) => {
                        this.message = Some(i18n::save_settings_failed(error.to_string()));
                    },
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let preferences = self.preferences(cx);
        self.saving = true;
        self.message = None;
        let store = cx.global::<Settings>().store.clone();
        let write = cx.background_spawn(async move {
            store.save(&preferences)?;
            Ok(preferences)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result: Result<_, StoreError> = write.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(preferences) => {
                        let language_changed = commit(preferences, cx);
                        if let Some(id) = this.dialog {
                            window.close_dialog_by_id(id, cx);
                        }
                        if language_changed {
                            cx.dispatch_action(&RefreshChanges::new());
                        }
                    },
                    Err(error) => {
                        this.message = Some(i18n::save_settings_failed(error.to_string()));
                    },
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_4()
            .child(language_section(self, cx))
            .child(appearance_section(self, cx))
            .child(interface_grid(self))
            .child(diff_grid(self))
            .child(wrap_switch(self, cx))
            .children(error_message(self, cx))
            .child(footer(self, cx))
    }
}
