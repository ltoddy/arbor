use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::list::{List, ListDelegate, ListState};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex,
    v_flex,
};
use gpui_kit::{
    App, Context, Div, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window, div, relative,
};

use crate::repository::{CommitDetails, LineStats};
use crate::workspace::file_list::{file_list_header, file_list_note};
use crate::workspace::history::{Details, HistoryView, messages};
use crate::{i18n, theme};

impl HistoryView {
    pub fn render_log(&self, window: &Window, cx: &Context<Self>) -> Div {
        let unit = window.rem_size();
        div().flex_1().min_h_0().min_w_0().child(
            h_resizable("history-log-columns")
                .with_state(&self.log_split)
                .child(
                    resizable_panel().w(relative(0.18)).size_range(unit * 6. ..unit * 28.).child(
                        pane_column()
                            .bg(cx.theme().sidebar)
                            .text_color(cx.theme().sidebar_foreground)
                            .child(search_field(i18n::filter_refs(), &self.ref_filter, cx))
                            .child(self.render_refs(cx)),
                    ),
                )
                .child(
                    resizable_panel()
                        .w(relative(0.50))
                        .size_range(unit * 8. ..Pixels::MAX)
                        .child(self.render_commits(window, cx)),
                )
                .child(
                    resizable_panel()
                        .w(relative(0.32))
                        .size_range(unit * 7. ..Pixels::MAX)
                        .child(self.render_details(window, cx)),
                ),
        )
    }

    fn render_commits(&self, window: &Window, cx: &Context<Self>) -> Div {
        let scope = self
            .selected_ref
            .as_ref()
            .map_or_else(|| SharedString::new_static(i18n::all_refs()), |key| key.name().clone());
        pane_column()
            .child(
                h_flex()
                    .min_w_0()
                    .flex_shrink_0()
                    .child(div().flex_1().min_w_0().child(search_field(
                        i18n::search_commits(),
                        &self.commit_search,
                        cx,
                    )))
                    .child(
                        metadata_with_tooltip("history-scope", scope, cx)
                            .max_w(relative(0.33))
                            .mr_3(),
                    ),
            )
            .child(list_panel("history-commits", &self.commits, window, cx))
            .child(self.render_paging(cx))
    }

    fn render_details(&self, window: &Window, cx: &App) -> Div {
        let panel = div().size_full().min_w_0().min_h_0();
        let (details, line_totals) = match &self.details {
            Details::Idle => {
                return panel
                    .child(file_list_note(SharedString::new_static(i18n::select_commit()), cx));
            },
            Details::Loading => {
                return panel
                    .child(file_list_note(SharedString::new_static(i18n::reading_commit()), cx));
            },
            Details::Failed(error) => {
                return panel.child(
                    file_list_note(i18n::couldnt_read_commit(error), cx)
                        .text_color(cx.theme().danger),
                );
            },
            Details::Ready { details, line_totals } => (details, *line_totals),
        };
        let unit = window.rem_size();
        panel.child(
            v_resizable("history-details-sections")
                .with_state(&self.details_split)
                .child(
                    resizable_panel()
                        .size_range(unit * 2.5..Pixels::MAX)
                        .child(self.render_commit_files(details, line_totals, window, cx)),
                )
                .child(
                    resizable_panel()
                        .size_range(unit * 2.5..Pixels::MAX)
                        .child(self.render_commit_info(details, cx)),
                ),
        )
    }

    fn render_commit_files(
        &self,
        details: &CommitDetails,
        line_totals: Option<LineStats>,
        window: &Window,
        cx: &App,
    ) -> Div {
        let count = details.files().len();
        pane_column()
            .child(
                file_list_header(
                    i18n::files(),
                    Some(count.to_string()),
                    line_totals.filter(|_| count > 0).map(|totals| ("commit-line-totals", totals)),
                    cx,
                )
                .py_0p5(),
            )
            .child(list_panel("history-files", &self.files, window, cx))
    }

    fn render_commit_info(&self, details: &CommitDetails, cx: &App) -> impl IntoElement {
        let hash =
            SharedString::from(self.selected_commit.map(|id| id.to_string()).unwrap_or_default());
        let message = if details.message().trim().is_empty() {
            SharedString::new_static(i18n::no_commit_message())
        } else {
            SharedString::from(details.message())
        };
        pane_column()
            .overflow_y_scrollbar()
            .id(SharedString::from(format!("commit-message:{hash}")))
            .child(
                v_flex()
                    .px_3()
                    .pt_2p5()
                    .pb_2p5()
                    .gap_1()
                    .child(div().text_sm().font_semibold().child(i18n::commit_message_detail()))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(format!(
                        "{} · {}",
                        details.author(),
                        i18n::relative_time(details.time())
                    )))
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_1()
                            .child(
                                metadata_with_tooltip("commit-hash", hash.clone(), cx)
                                    .min_w_0()
                                    .font_family(cx.theme().mono_font_family.clone()),
                            )
                            .children(self.selected_commit.is_some().then(|| {
                                let label = SharedString::new_static(i18n::copy_commit_hash());
                                Clipboard::new(format!("copy-commit-hash:{hash}"))
                                    .accessibility_id("copy-commit-hash")
                                    .accessibility_label(label.clone())
                                    .tooltip(label)
                                    .value(hash)
                            })),
                    )
                    .child(div().mt_1().text_sm().child(message)),
            )
    }
}

impl HistoryView {
    pub fn render_worktrees(&self, window: &Window, cx: &Context<Self>) -> Div {
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .justify_between()
                    .px_3()
                    .py_0p5()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().text_sm().font_semibold().child(i18n::worktrees()))
                    .child(
                        Button::new("open-worktree")
                            .small()
                            .ghost()
                            .label(SharedString::new_static(i18n::open_worktree()))
                            .disabled(self.worktree_at(None, cx).is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.open_worktree(None, cx))),
                    ),
            )
            .children(
                self.worktrees
                    .is_loading()
                    .then(|| file_list_note(messages::reading_worktrees(), cx)),
            )
            .children(self.worktrees.error().map(|error| {
                h_flex()
                    .px_3()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_xs()
                            .text_color(cx.theme().danger)
                            .child(messages::couldnt_read_worktrees(error)),
                    )
                    .child(
                        Button::new("retry-worktrees")
                            .small()
                            .ghost()
                            .label(messages::retry())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.load_worktrees(window, cx)),
                            ),
                    )
            }))
            .children(
                self.worktrees
                    .has_entries()
                    .then(|| list_panel("history-worktrees", self.worktrees.rows(), window, cx)),
            )
    }
}

fn pane_column() -> Div {
    v_flex().size_full().min_w_0().min_h_0()
}

fn metadata_with_tooltip(id: &'static str, text: SharedString, cx: &App) -> Stateful<Div> {
    div()
        .id(id)
        .truncate()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.clone())
        .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
}

fn list_panel<D: ListDelegate>(
    id: &'static str,
    list: &Entity<ListState<D>>,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let focused = list.read(cx).focus_handle(cx).is_focused(window);
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .min_w_0()
        .border_1()
        .border_color(if focused { cx.theme().ring } else { gpui_kit::transparent_black() })
        .child(List::new(list).small())
}

fn search_field(label: &'static str, input: &Entity<InputState>, cx: &App) -> Div {
    div().flex_shrink_0().min_w_0().px_3().py_0p5().child(
        Input::new(input)
            .bg(theme::editor_surface(cx))
            .small()
            .aria_label(SharedString::new_static(label))
            .cleanable(true)
            .prefix(Icon::new(IconName::Search).small().text_color(cx.theme().muted_foreground)),
    )
}
