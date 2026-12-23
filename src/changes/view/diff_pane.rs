use std::fmt::Display;
use std::mem;

use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::diff::{
    Diff, DiffChangeIndicator, DiffFile, DiffHoverHighlight, DiffHunkSeparator, DiffMode, DiffSide,
    DiffState,
};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    h_flex, v_flex,
};
use gpui_kit::{
    App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};

use crate::changes::path::diff_path;
use crate::changes::view::ChangesView;
use crate::repository::ChangeGroup;
use crate::{i18n, settings, theme};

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
    pub fn diff_panel(&mut self, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let surface = theme::editor_surface(cx);
        let panel = theme::panel(surface).id("diff-panel").test_support();
        let selection: Option<(SharedString, SharedString, SharedString)> =
            if let Some((id, file)) = &self.historical_diff {
                let hash = id.to_string();
                Some((
                    diff_path(file.path(), file.previous_path()),
                    i18n::parent().into(),
                    i18n::commit_short(&hash[..8]).into(),
                ))
            } else {
                self.selected.as_ref().map(|file| {
                    let (original, modified) = match file.group() {
                        ChangeGroup::Staged => ("HEAD", i18n::staging_area()),
                        ChangeGroup::Unstaged => (i18n::staging_area(), i18n::working_tree()),
                    };
                    (diff_path(file.path(), file.previous_path()), original.into(), modified.into())
                })
            };
        let Some((path, original, modified)) = selection else {
            let (title, message) = if self.show_repository_progress() {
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
            PatchStatus::Ready { .. } => {
                let text_patch = self
                    .diff
                    .read(cx)
                    .files()
                    .iter()
                    .any(|file: &DiffFile| file.additions() > 0 || file.deletions() > 0);
                Diff::new(&self.diff)
                    .size_full()
                    .bg(surface)
                    .text_color(theme::editor_foreground(cx))
                    .header_visible(!text_patch)
                    .soft_wrap(settings::wrap_diff_lines(cx))
                    .hunk_separator(DiffHunkSeparator::LineInfo)
                    .change_indicator(DiffChangeIndicator::Signs)
                    .hover_highlight(DiffHoverHighlight::Line)
                    .into_any_element()
            },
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
        panel
            .child(self.diff_title(path, cx))
            .child(self.diff_toolbar(cx))
            .child(self.versions(original, modified, cx))
            .child(div().flex_1().min_w_0().min_h_0().child(body))
    }

    fn diff_title(&self, path: impl Into<SharedString>, cx: &App) -> Div {
        let path: SharedString = path.into();
        let source = if self.historical_diff.is_some() { i18n::commit() } else { i18n::changes() };
        h_flex()
            .flex_shrink_0()
            .min_w_0()
            .gap_2()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(source),
            )
            .child(
                div()
                    .id("diff-path")
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_start()
                    .font_semibold()
                    .text_sm()
                    .child(path.clone())
                    .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx)),
            )
    }

    fn diff_toolbar(&self, cx: &Context<Self>) -> Div {
        let file_position = self.file_position(cx);
        let state = self.diff.read(cx);
        let mode = state.mode();
        let navigable = self.patch_status.is_ready()
            && state.files().iter().any(|file| file.additions() > 0 || file.deletions() > 0);
        let differences =
            state.files().iter().map(|file| file.additions() + file.deletions()).sum::<usize>();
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
                .child(Button::new("split").label(i18n::split()).selected(mode == DiffMode::Split))
                .child(
                    Button::new("unified")
                        .label(i18n::unified())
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
        h_flex()
            .min_w_0()
            .flex_shrink_0()
            .mx_1p5()
            .mt_0p5()
            .h_10()
            .gap_2()
            .px_3()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(theme::diff_toolbar_surface(cx))
            .child(
                theme::toolbar_button("previous-change", cx)
                    .small()
                    .label(i18n::previous())
                    .tooltip(i18n::previous_change())
                    .disabled(!navigable)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff.update(cx, DiffState::previous_change)
                    })),
            )
            .child(
                theme::toolbar_button("next-change", cx)
                    .small()
                    .label(i18n::next())
                    .tooltip(i18n::next_change())
                    .disabled(!navigable)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.diff.update(cx, DiffState::next_change)),
                    ),
            )
            .children(file_position.map(|(position, total)| {
                let (previous, next) = adjacent_positions(position, total);
                h_flex()
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .pl_2()
                    .child(
                        theme::toolbar_button("previous-file", cx)
                            .small()
                            .icon(IconName::ChevronLeft)
                            .accessibility_label(i18n::previous_file())
                            .tooltip(i18n::previous_file())
                            .disabled(previous.is_none())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(position) = previous {
                                    this.select_file_at(position, window, cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(i18n::file_position(position + 1, total)),
                    )
                    .child(
                        theme::toolbar_button("next-file", cx)
                            .small()
                            .icon(IconName::ChevronRight)
                            .accessibility_label(i18n::next_file())
                            .tooltip(i18n::next_file())
                            .disabled(next.is_none())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(position) = next {
                                    this.select_file_at(position, window, cx);
                                }
                            })),
                    )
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
            .child(controls)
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
        match self.missing_diff_side() {
            Some(DiffSide::Original) => row.child(div().p_1p5().child(modified)),
            Some(DiffSide::Modified) => row.child(div().p_1p5().child(original)),
            _ if self.diff.read(cx).mode() == DiffMode::Split => row
                .child(
                    div()
                        .w_1_2()
                        .p_1p5()
                        .border_r_1()
                        .border_color(cx.theme().border)
                        .child(original),
                )
                .child(div().w_1_2().p_1p5().child(modified)),
            _ => row.child(div().p_1p5().child(format!("{original} → {modified}"))),
        }
    }
}

fn message_panel(title: &'static str, message: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .p_6()
        .text_center()
        .child(div().font_semibold().child(title))
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(message))
}

fn adjacent_positions(position: usize, total: usize) -> (Option<usize>, Option<usize>) {
    let previous = position.checked_sub(1);
    let next = (position + 1 < total).then_some(position + 1);
    (previous, next)
}
