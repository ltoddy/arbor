use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogFooter, DialogId};
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IndexPath, WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div,
};

use crate::settings::store::{
    Appearance, DEFAULT_DIFF_SIZE, DEFAULT_INTERFACE_SIZE, DIFF_SIZES, INTERFACE_SIZES,
    Preferences, StoreError,
};
use crate::settings::{Settings, commit, discard_preview, preview};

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
        self.family.as_ref().map_or_else(|| "Default".into(), |family| family.clone().into())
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

pub struct SettingsView {
    dialog: Option<DialogId>,
    appearance: Appearance,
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
        let message = settings
            .load_error
            .as_ref()
            .map(|error| format!("Couldn’t load settings. Defaults are in use. {error}"));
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
                        commit(preferences, cx);
                        if let Some(id) = this.dialog {
                            window.close_dialog_by_id(id, cx);
                        }
                    },
                    Err(error) => {
                        this.message = Some(format!("Couldn’t save settings. {error}"));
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
        let selected = Appearance::ALL.iter().position(|mode| *mode == self.appearance);
        v_flex()
            .gap_4()
            .child(field(
                "Theme",
                RadioGroup::horizontal("theme")
                    .selected_index(selected)
                    .disabled(self.saving)
                    .children(Appearance::ALL.map(|mode| Radio::new(mode.id()).label(mode.label())))
                    .on_change(cx.listener(|this, ix: &usize, _, cx| {
                        if let Some(mode) = Appearance::ALL.get(*ix) {
                            this.appearance = *mode;
                            this.preview(cx);
                            cx.notify();
                        }
                    })),
            ))
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_3()
                    .child(field(
                        "Interface font",
                        Select::new(&self.interface_font)
                            .id("interface-font")
                            .accessibility_label("Interface font")
                            .disabled(self.saving)
                            .w_full(),
                    ))
                    .child(field(
                        "Interface font size",
                        Select::new(&self.interface_size)
                            .id("interface-font-size")
                            .accessibility_label("Interface font size")
                            .disabled(self.saving)
                            .w_full(),
                    )),
            )
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_3()
                    .child(field(
                        "Diff font",
                        Select::new(&self.diff_font)
                            .id("diff-font")
                            .accessibility_label("Diff font")
                            .disabled(self.saving)
                            .w_full(),
                    ))
                    .child(field(
                        "Diff font size",
                        Select::new(&self.diff_size)
                            .id("diff-font-size")
                            .accessibility_label("Diff font size")
                            .disabled(self.saving)
                            .w_full(),
                    )),
            )
            .child(
                Switch::new("wrap-diff-lines")
                    .label("Wrap long lines in diffs")
                    .checked(self.wrap_diff_lines)
                    .disabled(self.saving)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        this.wrap_diff_lines = *checked;
                        this.preview(cx);
                        cx.notify();
                    })),
            )
            .children(self.message.as_ref().map(|message| {
                div().text_sm().text_color(cx.theme().danger).child(message.clone())
            }))
            .child(
                DialogFooter::new()
                    .gap_2()
                    .child(
                        Button::new("cancel-settings")
                            .label("Cancel")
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
                            .label(if self.saving { "Saving…" } else { "Save" })
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

fn font_index(choices: &[FontChoice], family: Option<&str>) -> IndexPath {
    let ix = choices.iter().position(|choice| choice.family.as_deref() == family).unwrap_or(0);
    IndexPath::default().row(ix)
}

fn field(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    v_flex().min_w_0().gap_1().child(div().text_sm().child(label)).child(control)
}
