use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogFooter, DialogId};
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::searchable_list::SearchableListDelegate;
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

use crate::i18n::{self, Language};
use crate::settings::Settings;
use crate::settings::store::{
    Appearance, DEFAULT_DIFF_SIZE, DEFAULT_INTERFACE_SIZE, DIFF_SIZES, INTERFACE_SIZES, Preferences,
};
use crate::workspace::RefreshWorkspaceLocale;
use crate::{desktop_commands, theme};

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
    appearance: Appearance,
    language: Language,
    wrap_diff_lines: bool,
    last_repository: Option<PathBuf>,
    fonts: FontFields,
    saving: bool,
    message: Option<String>,
}

impl SettingsView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = cx.global::<Settings>();
        let preferences = &settings.preferences;
        Self {
            dialog: None,
            appearance: preferences.appearance(),
            language: preferences.language(),
            wrap_diff_lines: preferences.wrap_diff_lines(),
            last_repository: preferences.last_repository().map(PathBuf::from),
            saving: false,
            message: settings.load_error.as_ref().map(i18n::load_settings_failed),
            fonts: FontFields::new(window, cx),
        }
    }

    fn snapshot(&self, cx: &App) -> Preferences {
        Preferences::new(
            self.appearance,
            self.language,
            self.fonts.interface_selection(cx),
            self.fonts.diff_selection(cx),
            self.wrap_diff_lines,
            self.last_repository.clone(),
        )
    }

    fn preview(&self, cx: &mut App) {
        if !self.saving {
            Settings::preview(self.snapshot(cx), cx);
        }
    }

    fn change_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        self.appearance = appearance;
        self.preview(cx);
        cx.notify();
    }

    fn change_wrap(&mut self, wrap_diff_lines: bool, cx: &mut Context<Self>) {
        self.wrap_diff_lines = wrap_diff_lines;
        self.preview(cx);
        cx.notify();
    }

    fn change_language(&mut self, language: Language, window: &Window, cx: &mut Context<Self>) {
        if self.language == language {
            return;
        }
        self.language = language;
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
                            window.dispatch_action(Box::new(RefreshWorkspaceLocale), cx);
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

struct FontFields {
    interface_font: Entity<FontSelect>,
    interface_size: Entity<FontSizeSelect>,
    diff_font: Entity<FontSelect>,
    diff_size: Entity<FontSizeSelect>,
    _subscriptions: [Subscription; 4],
}

impl FontFields {
    fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let fonts = cx.text_system().all_font_names();
        let choices: Vec<_> = std::iter::once(FontChoice::new(None))
            .chain(
                fonts
                    .into_iter()
                    .filter(|name| !name.starts_with('.'))
                    .map(|name| FontChoice::new(Some(name))),
            )
            .collect();
        let preferences = &cx.global::<Settings>().preferences;
        let interface = font_index(&choices, preferences.interface_font());
        let diff = font_index(&choices, preferences.diff_font());
        let interface_size = preferences.interface_font_size();
        let diff_size = preferences.diff_font_size();
        let interface_font = font_select(choices.clone(), interface, window, cx);
        let diff_font = font_select(choices, diff, window, cx);
        let interface_size = font_size_select(&INTERFACE_SIZES, interface_size, window, cx);
        let diff_size = font_size_select(&DIFF_SIZES, diff_size, window, cx);
        let subscriptions = [
            Self::subscribe_to_preview(&interface_font, cx),
            Self::subscribe_to_preview(&interface_size, cx),
            Self::subscribe_to_preview(&diff_font, cx),
            Self::subscribe_to_preview(&diff_size, cx),
        ];
        Self { interface_font, interface_size, diff_font, diff_size, _subscriptions: subscriptions }
    }

    fn interface_selection(&self, cx: &App) -> (Option<String>, u8) {
        (
            self.interface_font.read(cx).selected_value().cloned().flatten(),
            self.interface_size
                .read(cx)
                .selected_value()
                .copied()
                .unwrap_or(DEFAULT_INTERFACE_SIZE),
        )
    }

    fn diff_selection(&self, cx: &App) -> (Option<String>, u8) {
        (
            self.diff_font.read(cx).selected_value().cloned().flatten(),
            self.diff_size.read(cx).selected_value().copied().unwrap_or(DEFAULT_DIFF_SIZE),
        )
    }

    fn subscribe_to_preview<D: SearchableListDelegate>(
        select: &Entity<SelectState<D>>,
        cx: &mut Context<SettingsView>,
    ) -> Subscription {
        cx.subscribe(select, |this, _, _: &SelectEvent<D>, cx| this.preview(cx))
    }
}

impl SettingsView {
    fn render_language(&self, cx: &Context<Self>) -> impl IntoElement {
        let selected = Language::ALL.iter().position(|language| *language == self.language);
        field(
            i18n::language(),
            RadioGroup::horizontal("settings-language")
                .selected_index(selected)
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
                        this.change_appearance(*mode, cx);
                    }
                })),
        )
    }

    fn render_interface_grid(&self) -> impl IntoElement {
        font_grid(
            self.render_font_field(
                "interface-font",
                i18n::interface_font(),
                &self.fonts.interface_font,
            ),
            self.render_font_field(
                "interface-font-size",
                i18n::interface_font_size(),
                &self.fonts.interface_size,
            ),
        )
    }

    fn render_diff_grid(&self) -> impl IntoElement {
        font_grid(
            self.render_font_field("diff-font", i18n::diff_font(), &self.fonts.diff_font),
            self.render_font_field("diff-font-size", i18n::diff_font_size(), &self.fonts.diff_size),
        )
    }

    fn render_font_field<D: SearchableListDelegate>(
        &self,
        id: &'static str,
        label: &'static str,
        state: &Entity<SelectState<D>>,
    ) -> impl IntoElement {
        field(
            label,
            Select::new(state).id(id).accessibility_label(label).disabled(self.saving).w_full(),
        )
    }

    fn render_wrap_switch(&self, cx: &Context<Self>) -> impl IntoElement {
        Switch::new("wrap-diff-lines")
            .label(i18n::wrap_diff_lines())
            .checked(self.wrap_diff_lines)
            .disabled(self.saving)
            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                this.change_wrap(*checked, cx);
            }))
    }

    fn render_shortcuts(window: &Window, cx: &App) -> impl IntoElement {
        v_flex()
            .gap_1p5()
            .pt_2p5()
            .border_t_1()
            .border_color(cx.theme().border)
            .text_sm()
            .child(div().font_semibold().child(i18n::keyboard_shortcuts()))
            .children(desktop_commands::shortcuts(window).map(|(label, key)| {
                h_flex().gap_3().justify_between().child(div().min_w_0().child(label)).child(key)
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
                    .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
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

fn font_grid(family: impl IntoElement, size: impl IntoElement) -> impl IntoElement {
    div().grid().grid_cols(2).gap_3().child(family).child(size)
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
type FontSizeSelect = SelectState<Vec<FontSize>>;

fn font_select(
    choices: Vec<FontChoice>,
    selected: IndexPath,
    window: &mut Window,
    cx: &mut App,
) -> Entity<FontSelect> {
    cx.new(|cx| {
        SelectState::new(SearchableVec::new(choices), Some(selected), window, cx).searchable(true)
    })
}

fn font_size_select(
    sizes: &[u8],
    selected: u8,
    window: &mut Window,
    cx: &mut App,
) -> Entity<FontSizeSelect> {
    let index =
        sizes.iter().position(|size| *size == selected).map(|ix| IndexPath::default().row(ix));
    let choices = sizes.iter().copied().map(FontSize::new).collect::<Vec<_>>();
    cx.new(|cx| SelectState::new(choices, index, window, cx))
}

fn font_index(choices: &[FontChoice], family: Option<&str>) -> IndexPath {
    let ix = choices.iter().position(|choice| choice.family.as_deref() == family).unwrap_or(0);
    IndexPath::default().row(ix)
}
