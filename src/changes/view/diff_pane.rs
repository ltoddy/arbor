use std::fmt::Display;
use std::mem;
use std::path::Path;

use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariant};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::diff::{DiffMode, DiffSide};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};

use crate::changes::path::diff_path;
use crate::changes::view::ChangesView;
use crate::repository::{ChangeGroup, FileChange, GitWorktree};
use crate::{i18n, theme};

#[cfg(test)]
mod tests;

#[derive(Default)]
pub enum PatchStatus {
    #[default]
    Empty,
    Loading,
    Ready {
        fingerprint: Option<u64>,
        needs_layout_frame: bool,
    },
    Unavailable,
    Error(SharedString),
}

impl PatchStatus {
    pub fn loading() -> Self {
        Self::Loading
    }

    pub fn ready(&self, fingerprint: Option<u64>) -> Self {
        let needs_layout_frame = match self {
            Self::Ready { needs_layout_frame, .. } => *needs_layout_frame,
            _ => true,
        };
        Self::Ready { fingerprint, needs_layout_frame }
    }

    pub fn take_layout_frame(&mut self) -> bool {
        match self {
            Self::Ready { needs_layout_frame, .. } => mem::take(needs_layout_frame),
            _ => false,
        }
    }

    pub fn unavailable() -> Self {
        Self::Unavailable
    }

    pub fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    pub fn fingerprint(&self) -> Option<u64> {
        match self {
            Self::Ready { fingerprint, .. } => *fingerprint,
            _ => None,
        }
    }

    pub fn error(error: &impl Display) -> Self {
        Self::Error(error.to_string().into())
    }
}

impl ChangesView {
    pub fn diff_panel(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let surface = theme::editor_surface(cx);
        let panel = theme::panel(surface).id("diff-panel").test_support();
        let selection = if let Some((id, file)) = &self.historical_diff {
            let hash = id.to_string();
            Some((
                file.path(),
                file.previous_path(),
                i18n::parent(),
                i18n::commit_short(&hash[..8]).into(),
            ))
        } else {
            self.selected.as_ref().map(|file| {
                let (original, modified) = match file.group() {
                    ChangeGroup::Staged => ("HEAD", i18n::staging_area()),
                    ChangeGroup::Unstaged => (i18n::staging_area(), i18n::working_tree()),
                };
                (file.path(), file.previous_path(), original, SharedString::new_static(modified))
            })
        };
        let Some((path, previous_path, original, modified)) = selection else {
            let (title, message) = if self.opening.is_some() {
                (self.opening_changes_status(), "")
            } else if self.show_repository_progress() {
                (i18n::reading_repository(), "")
            } else if self.repository.is_some() {
                (i18n::no_changes_to_review(), i18n::no_changes_hint())
            } else {
                (i18n::open_git_repository(), i18n::open_repository_hint())
            };
            return panel.child(message_panel(title, message, cx));
        };
        if self.patch_status.take_layout_frame() {
            let view = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.notify());
            });
        }
        let body = match &self.patch_status {
            PatchStatus::Ready { .. } => self.diff_view.clone().into_any_element(),
            PatchStatus::Loading => {
                message_panel(i18n::reading_changes(), "", cx).into_any_element()
            },
            PatchStatus::Error(error) => {
                message_panel(i18n::couldnt_show_diff(), error.clone(), cx).into_any_element()
            },
            PatchStatus::Unavailable | PatchStatus::Empty => {
                message_panel(i18n::no_textual_diff(), i18n::refresh_file_changed(), cx)
                    .into_any_element()
            },
        };
        let status_bar = self.diff_status_bar(path, previous_path, cx);
        panel
            .child(self.diff_toolbar(cx))
            .child(self.versions(original, modified, cx))
            .child(div().flex_1().min_w_0().min_h_0().child(body))
            .child(status_bar)
    }

    fn diff_status_bar(
        &self,
        path: impl AsRef<Path>,
        previous_path: Option<&Path>,
        cx: &App,
    ) -> Div {
        let path = path.as_ref();
        let display = diff_path(path, previous_path);
        let copy = Clipboard::new(SharedString::from(format!("copy-diff-path:{path:?}")))
            .accessibility_id("copy-diff-path")
            .accessibility_label(i18n::copy_file_path())
            .tooltip(i18n::copy_file_path())
            .value(path.display().to_string());
        let source = if self.historical_diff.is_some() { i18n::commit() } else { i18n::changes() };
        let selection = self.diff_view.read(cx).selection_status_text();
        h_flex()
            .flex_shrink_0()
            .min_w_0()
            .items_center()
            .gap_2()
            .px_3()
            .py_0p5()
            .border_t_1()
            .border_color(cx.theme().border)
            .text_xs()
            .child(div().flex_shrink_0().text_color(cx.theme().muted_foreground).child(source))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .id("diff-path")
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_start()
                            .font_semibold()
                            .text_color(cx.theme().foreground)
                            .child(display.clone())
                            .tooltip(move |window, cx| {
                                Tooltip::new(display.clone()).build(window, cx)
                            }),
                    )
                    .child(copy),
            )
            .children(selection.map(|text| {
                div().flex_shrink_0().text_color(cx.theme().muted_foreground).child(text)
            }))
    }

    fn diff_toolbar(&mut self, cx: &mut Context<Self>) -> Div {
        let file_position = self.file_position(cx);
        let state = self.diff.read(cx);
        let mode = state.mode();
        let view = self.diff_view.read(cx);
        let block_count = view.block_count();
        let split_available = view.split_available();
        let differences =
            state.files().iter().map(|file| file.additions() + file.deletions()).sum::<usize>();
        let navigable = self.patch_status.is_ready() && differences > 0;
        let block_selector = self.diff_view.update(cx, |view, cx| view.block_selector(cx));
        let file_commands_busy = self.file_commands_busy(cx);
        let discard = self.discardable_file().map(|_| {
            theme::toolbar_button("discard-file", cx)
                .icon(gpui_kit::assets::IconName::Undo2)
                .accessibility_label(i18n::discard_file())
                .tooltip(i18n::discard_file())
                .disabled(file_commands_busy || self.patch_status.is_loading())
                .on_click(cx.listener(|this, _, window, cx| this.confirm_discard(window, cx)))
        });
        let file_index_button =
            self.selected.as_ref().filter(|_| self.historical_diff.is_none()).map(|file| {
                let label = match file.group() {
                    ChangeGroup::Unstaged => i18n::stage_file(),
                    ChangeGroup::Staged => i18n::unstage_file(),
                };
                let file = file.clone();
                theme::toolbar_button("diff-file-index", cx)
                    .label(label)
                    .disabled(file_commands_busy || !file.is_includable())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.historical_diff.is_none() && this.selected.as_ref() == Some(&file) {
                            this.set_included(&file, window, cx, true);
                        }
                    }))
            });
        let controls = if self.missing_diff_side().is_some() {
            div()
                .flex_shrink_0()
                .px_3()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(i18n::unified())
                .into_any_element()
        } else {
            ButtonGroup::new("diff-mode")
                .small()
                .child(
                    Button::new("split")
                        .label(i18n::split())
                        .tooltip(i18n::split_diff())
                        .selected(mode == DiffMode::Split)
                        .disabled(!split_available),
                )
                .child(
                    Button::new("unified")
                        .label(i18n::unified())
                        .tooltip(i18n::unified_diff())
                        .selected(mode == DiffMode::Unified),
                )
                .on_click(cx.listener(|this, selected: &Vec<usize>, _, cx| {
                    this.preferred_diff_mode =
                        if selected.contains(&0) { DiffMode::Split } else { DiffMode::Unified };
                    this.sync_diff_mode(cx);
                    cx.notify();
                }))
                .into_any_element()
        };
        let block_button = |id, icon, label, backwards| {
            theme::toolbar_icon_button(id, icon, label, cx).disabled(block_count == 0).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.diff_view.update(cx, |view, cx| view.move_block(backwards, cx));
                }),
            )
        };
        h_flex()
            .min_w_0()
            .flex_shrink_0()
            .mx_1p5()
            .mt_1p5()
            .h_9()
            .gap_2()
            .px_3()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(theme::diff_toolbar_surface(cx))
            .child(block_button(
                "previous-change",
                IconName::ChevronUp,
                i18n::previous_block(),
                true,
            ))
            .child(block_button("next-change", IconName::ChevronDown, i18n::next_block(), false))
            .child(block_selector)
            .child(
                theme::toolbar_button("search-diff", cx)
                    .icon(IconName::Search)
                    .accessibility_label(i18n::search_diff())
                    .tooltip(i18n::search_diff_tip())
                    .disabled(!navigable)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.diff_view.update(cx, |view, cx| view.show_search(window, cx));
                    })),
            )
            .children(file_position.map(|(position, total)| {
                let following = position + 1;
                let file_button = |id, icon, label, destination: Option<usize>| {
                    theme::toolbar_icon_button(id, icon, label, cx)
                        .disabled(destination.is_none())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(position) = destination {
                                this.select_file_at(position, window, cx);
                            }
                        }))
                };
                h_flex()
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .pl_2()
                    .child(file_button(
                        "previous-file",
                        IconName::ChevronLeft,
                        i18n::previous_file(),
                        position.checked_sub(1),
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(i18n::file_position(following, total)),
                    )
                    .child(file_button(
                        "next-file",
                        IconName::ChevronRight,
                        i18n::next_file(),
                        (following < total).then_some(following),
                    ))
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .children(navigable.then(|| i18n::changed_lines(differences))),
            )
            .children(file_index_button)
            .children(discard)
            .child(controls)
    }

    fn discardable_file(&self) -> Option<&FileChange> {
        if self.historical_diff.is_some() {
            return None;
        }
        self.selected.as_ref().filter(|file| file.is_discardable())
    }

    fn confirm_discard(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_commands_busy(cx) || self.patch_status.is_loading() {
            return;
        }
        let (Some(file), Some(repository)) = (self.discardable_file(), &self.repository) else {
            return;
        };
        let root = repository.root().to_owned();
        let description = file.previous_path().map_or_else(
            || i18n::discard_confirm_description(file.path().display()),
            |previous| i18n::discard_rename_description(file.path().display(), previous.display()),
        );
        let file = file.clone();
        let fingerprint = self.patch_status.fingerprint();
        let owner = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let owner = owner.clone();
            let root = root.clone();
            let file = file.clone();
            dialog
                .bg(theme::popup_surface(cx))
                .confirm()
                .title(i18n::discard_confirm_title())
                .description(description.clone())
                .cancel_text(i18n::cancel())
                .ok_text(i18n::discard_changes())
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if this.file_commands_busy(cx)
                            || this.patch_status.is_loading()
                            || this.patch_status.fingerprint() != fingerprint
                            || this.discardable_file() != Some(&file)
                            || this.repository.as_ref().is_none_or(|repo| repo.root() != root)
                        {
                            window.push_notification(Notification::warning(i18n::stale_diff()), cx);
                        } else {
                            this.discard_file(file.clone(), window, cx);
                        }
                    });
                    true
                })
        });
    }

    fn discard_file(&mut self, file: FileChange, window: &Window, cx: &mut Context<Self>) {
        let Some(repository) = &self.repository else { return };
        let root = repository.root().to_owned();
        let command =
            cx.background_spawn(async move { GitWorktree::open(root)?.discard_unstaged(&file) });
        self.file_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = command.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.file_task = None;
                this.refresh(window, cx);
                if let Err(error) = result {
                    window.push_notification(
                        Notification::error(error.to_string())
                            .title(i18n::discard_failed())
                            .autohide(false),
                        cx,
                    );
                }
            });
        }));
        self.notify_workspace_changed(cx);
    }

    fn versions(
        &self,
        original: impl Into<SharedString>,
        modified: impl Into<SharedString>,
        cx: &App,
    ) -> Div {
        let original: SharedString = original.into();
        let modified: SharedString = modified.into();
        let row = h_flex()
            .items_stretch()
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .border_b_1()
            .border_color(cx.theme().border);
        let version = || div().px_1p5().py_1();
        match self.missing_diff_side() {
            Some(DiffSide::Original) => row.child(version().child(modified)),
            Some(DiffSide::Modified) => row.child(version().child(original)),
            _ if self.diff.read(cx).mode() == DiffMode::Split => {
                if let Some(split) = self.diff_view.read(cx).split_entity() {
                    split.read(cx).columns(
                        row,
                        version().truncate().child(original),
                        div().id("diff-versions-divider").test_support().h_full(),
                        version().truncate().child(modified),
                    )
                } else {
                    row.child(
                        version()
                            .w_1_2()
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .child(original),
                    )
                    .child(version().w_1_2().child(modified))
                }
            },
            _ => row.child(version().child(format!("{original} → {modified}"))),
        }
    }
}

fn message_panel(title: &'static str, message: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_1p5()
        .p_4()
        .text_center()
        .child(div().font_semibold().child(title))
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(message))
}
