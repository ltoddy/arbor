use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogFooter, DialogId};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, StyledExt as _, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div,
};

#[cfg(target_os = "macos")]
use crate::Quit;
use crate::changes::{OpenRepository, RefreshChanges, ToggleChangesSidebar, ToggleHistoryPanel};
use crate::i18n::{self, Language};
use crate::settings::store::{
    Appearance, DEFAULT_DIFF_SIZE, DEFAULT_INTERFACE_SIZE, DIFF_SIZES, INTERFACE_SIZES,
    Preferences, StoreError,
};
use crate::settings::{OpenSettings, Settings, commit, discard_preview, preview};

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
    last_repository: Option<PathBuf>,
    saving: bool,
    message: Option<String>,
}

impl SettingsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fonts = cx.text_system().all_font_names();
        let choices: Vec<_> = std::iter::once(FontChoice::new(None))
            .chain(
                fonts
                    .into_iter()
                    .filter(|name| !name.starts_with('.'))
                    .map(|name| FontChoice::new(Some(name))),
            )
            .collect();
        let settings = cx.global::<Settings>();
        let preferences = &settings.preferences;
        let message = settings.load_error.as_ref().map(i18n::load_settings_failed);
        let interface = font_index(&choices, preferences.interface_font());
        let diff = font_index(&choices, preferences.diff_font());
        let interface_size_index =
            INTERFACE_SIZES.iter().position(|size| *size == preferences.interface_font_size());
        let diff_size_index =
            DIFF_SIZES.iter().position(|size| *size == preferences.diff_font_size());
        let appearance = preferences.appearance();
        let language = preferences.language();
        let wrap_diff_lines = preferences.wrap_diff_lines();
        let last_repository = preferences.last_repository().map(|path| path.to_path_buf());
        let interface_font = cx.new(|cx| {
            SelectState::new(SearchableVec::new(choices.clone()), Some(interface), window, cx)
                .searchable(true)
        });
        let diff_font = cx.new(|cx| {
            SelectState::new(SearchableVec::new(choices), Some(diff), window, cx).searchable(true)
        });
        let interface_size = cx.new(|cx| {
            SelectState::new(
                INTERFACE_SIZES.into_iter().map(FontSize::new).collect::<Vec<_>>(),
                interface_size_index.map(|ix| IndexPath::default().row(ix)),
                window,
                cx,
            )
        });
        let diff_size = cx.new(|cx| {
            SelectState::new(
                DIFF_SIZES.into_iter().map(FontSize::new).collect::<Vec<_>>(),
                diff_size_index.map(|ix| IndexPath::default().row(ix)),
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
            appearance,
            language,
            interface_font,
            interface_size,
            diff_font,
            diff_size,
            _subscriptions: subscriptions,
            wrap_diff_lines,
            last_repository,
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
        let mut preferences = Preferences::new(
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
        );
        preferences.set_last_repository(self.last_repository.clone());
        preferences
    }

    fn preview(&self, cx: &mut App) {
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
                        this.message = Some(i18n::save_settings_failed(error));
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
                        this.message = Some(i18n::save_settings_failed(error));
                    },
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn render_language(&self, cx: &Context<Self>) -> impl IntoElement {
        let language_selected =
            Language::ALL.iter().position(|language| *language == self.language);
        field(
            i18n::language(),
            RadioGroup::horizontal("settings-language")
                .selected_index(language_selected)
                .children(Language::ALL.map(|language| {
                    Radio::new(language.id()).small().label(language.native_name())
                }))
                .on_change(cx.listener(|this, ix: &usize, window, cx| {
                    if let Some(language) = Language::ALL.get(*ix) {
                        this.change_language(*language, window, cx);
                    }
                })),
        )
    }

    fn render_appearance(&self, cx: &Context<Self>) -> impl IntoElement {
        let selected = Appearance::ALL.iter().position(|mode| *mode == self.appearance);
        field(
            i18n::theme(),
            RadioGroup::horizontal("theme")
                .selected_index(selected)
                .disabled(self.saving)
                .children(
                    Appearance::ALL.map(|mode| Radio::new(mode.id()).label(theme_label(mode))),
                )
                .on_change(cx.listener(|this, ix: &usize, _, cx| {
                    if let Some(mode) = Appearance::ALL.get(*ix) {
                        this.appearance = *mode;
                        this.preview(cx);
                        cx.notify();
                    }
                })),
        )
    }

    fn render_interface_grid(&self) -> impl IntoElement {
        div()
            .grid()
            .grid_cols(2)
            .gap_3()
            .child(field(
                i18n::interface_font(),
                Select::new(&self.interface_font)
                    .id("interface-font")
                    .accessibility_label(i18n::interface_font())
                    .disabled(self.saving)
                    .w_full(),
            ))
            .child(field(
                i18n::interface_font_size(),
                Select::new(&self.interface_size)
                    .id("interface-font-size")
                    .accessibility_label(i18n::interface_font_size())
                    .disabled(self.saving)
                    .w_full(),
            ))
    }

    fn render_diff_grid(&self) -> impl IntoElement {
        div()
            .grid()
            .grid_cols(2)
            .gap_3()
            .child(field(
                i18n::diff_font(),
                Select::new(&self.diff_font)
                    .id("diff-font")
                    .accessibility_label(i18n::diff_font())
                    .disabled(self.saving)
                    .w_full(),
            ))
            .child(field(
                i18n::diff_font_size(),
                Select::new(&self.diff_size)
                    .id("diff-font-size")
                    .accessibility_label(i18n::diff_font_size())
                    .disabled(self.saving)
                    .w_full(),
            ))
    }

    fn render_wrap_switch(&self, cx: &Context<Self>) -> impl IntoElement {
        Switch::new("wrap-diff-lines")
            .label(i18n::wrap_diff_lines())
            .checked(self.wrap_diff_lines)
            .disabled(self.saving)
            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                this.wrap_diff_lines = *checked;
                this.preview(cx);
                cx.notify();
            }))
    }

    fn render_shortcuts(window: &Window, cx: &App) -> impl IntoElement {
        let shortcuts = [
            (
                i18n::open_repository_menu(),
                Kbd::global_binding_for_action(&OpenRepository::new(), window),
            ),
            (
                i18n::refresh_changes_menu(),
                Kbd::global_binding_for_action(&RefreshChanges::new(), window),
            ),
            (i18n::menu_settings(), Kbd::global_binding_for_action(&OpenSettings::new(), window)),
            (
                i18n::toggle_changes_sidebar(),
                Kbd::global_binding_for_action(&ToggleChangesSidebar::new(), window),
            ),
            (
                i18n::toggle_history_panel(),
                Kbd::global_binding_for_action(&ToggleHistoryPanel::new(), window),
            ),
            #[cfg(target_os = "macos")]
            (i18n::quit_arbor(), Kbd::global_binding_for_action(&Quit::new(), window)),
        ];
        v_flex()
            .gap_1p5()
            .pt_2p5()
            .border_t_1()
            .border_color(cx.theme().border)
            .text_sm()
            .child(div().font_semibold().child(i18n::keyboard_shortcuts()))
            .children(shortcuts.into_iter().filter_map(|(label, binding)| {
                binding.map(|key| {
                    h_flex()
                        .gap_3()
                        .justify_between()
                        .child(div().min_w_0().child(label))
                        .child(key)
                })
            }))
    }

    fn render_error(&self, cx: &App) -> Option<impl IntoElement> {
        self.message
            .as_ref()
            .map(|message| div().text_sm().text_color(cx.theme().danger).child(message.clone()))
    }

    fn render_footer(&self, cx: &Context<Self>) -> impl IntoElement {
        DialogFooter::new()
            .gap_2()
            .child(
                Button::new("cancel-settings")
                    .label(i18n::cancel())
                    .disabled(self.saving)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(id) = this.dialog {
                            discard_preview(cx);
                            window.close_dialog_by_id(id, cx);
                        }
                    })),
            )
            .child(
                Button::new("save-settings")
                    .primary()
                    .label(if self.saving { i18n::saving() } else { i18n::save() })
                    .disabled(self.saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(self.render_language(cx))
            .child(self.render_appearance(cx))
            .child(self.render_interface_grid())
            .child(self.render_diff_grid())
            .child(self.render_wrap_switch(cx))
            .child(Self::render_shortcuts(window, cx))
            .children(self.render_error(cx))
            .child(self.render_footer(cx))
    }
}

fn field(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    v_flex().min_w_0().gap_1().child(div().text_sm().child(label)).child(control)
}

fn theme_label(appearance: Appearance) -> &'static str {
    match appearance {
        Appearance::System => i18n::theme_system(),
        Appearance::Light => i18n::theme_light(),
        Appearance::Dark => i18n::theme_dark(),
    }
}

#[derive(Clone)]
struct FontChoice {
    family: Option<String>,
}

impl FontChoice {
    fn new(family: Option<String>) -> Self {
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
struct FontSize(u8);

impl FontSize {
    fn new(size: u8) -> Self {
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

type FontSelect = SelectState<SearchableVec<FontChoice>>;

fn font_index(choices: &[FontChoice], family: Option<&str>) -> IndexPath {
    let ix = choices.iter().position(|choice| choice.family.as_deref() == family).unwrap_or(0);
    IndexPath::default().row(ix)
}
