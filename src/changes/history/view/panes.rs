use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::list::List;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex,
    v_flex,
};
use gpui_kit::{
    App, Context, Div, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    relative, rems,
};

use crate::changes::history::view::list::Rows;
use crate::changes::history::view::{Details, HistoryEvent, HistoryView};
use crate::i18n;

pub fn render_log(view: &HistoryView, window: &Window, cx: &Context<HistoryView>) -> Div {
    let scope = view
        .selected_ref
        .as_ref()
        .map_or_else(|| i18n::all_refs().into(), |key| key.name().clone());
    h_flex()
        .flex_1()
        .min_h_0()
        .items_stretch()
        .child(
            v_flex()
                .w_1_4()
                .min_w_24()
                .max_w(rems(11.))
                .flex_shrink_0()
                .min_h_0()
                .bg(cx.theme().sidebar)
                .text_color(cx.theme().sidebar_foreground)
                .border_r_1()
                .border_color(cx.theme().border)
                .child(search_field(i18n::filter_refs(), &view.ref_filter, cx))
                .child(list_panel("history-refs", &view.refs, window, cx)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(
                    h_flex()
                        .min_w_0()
                        .flex_shrink_0()
                        .child(div().flex_1().min_w_0().child(search_field(
                            i18n::search_commits(),
                            &view.commit_search,
                            cx,
                        )))
                        .child(
                            div()
                                .id("history-scope")
                                .max_w(relative(0.33))
                                .mr_3()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(scope.clone())
                                .tooltip(move |window, cx| {
                                    Tooltip::new(scope.clone()).build(window, cx)
                                }),
                        ),
                )
                .child(list_panel("history-commits", &view.commits, window, cx)),
        )
        .child(render_details(view, window, cx))
}

fn render_details(view: &HistoryView, window: &Window, cx: &Context<HistoryView>) -> Div {
    let panel = v_flex()
        .w_1_3()
        .min_w(rems(7.))
        .max_w_96()
        .min_h_0()
        .border_l_1()
        .border_color(cx.theme().border);
    let details = match &view.details {
        Details::Idle => return panel.child(note(i18n::select_commit(), cx)),
        Details::Loading => return panel.child(note(i18n::reading_commit(), cx)),
        Details::Failed(error) => {
            return panel
                .child(note(i18n::couldnt_read_commit(error), cx).text_color(cx.theme().danger));
        },
        Details::Ready(details) => details,
    };
    let file_count = details.files().len();
    let hash =
        SharedString::from(view.selected_commit.map(|id| id.to_string()).unwrap_or_default());
    let message = if details.message().trim().is_empty() {
        i18n::no_commit_message()
    } else {
        details.message()
    };
    panel
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .px_3()
                        .py_1()
                        .gap_2()
                        .text_sm()
                        .font_semibold()
                        .child(i18n::files())
                        .child(
                            div()
                                .text_xs()
                                .font_normal()
                                .text_color(cx.theme().muted_foreground)
                                .child(file_count.to_string()),
                        ),
                )
                .child(list_panel("history-files", &view.files, window, cx)),
        )
        .child(
            v_flex().flex_1().min_h_0().border_t_1().border_color(cx.theme().border).child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id(SharedString::from(format!("commit-message:{hash}")))
                    .child(
                        v_flex()
                            .p_3()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .child(i18n::commit_message_detail()),
                            )
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(
                                format!(
                                    "{} · {}",
                                    details.author(),
                                    i18n::relative_time(details.time())
                                ),
                            ))
                            .child(
                                div()
                                    .id("commit-hash")
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .truncate()
                                    .child(hash.clone())
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(hash.clone()).build(window, cx)
                                    }),
                            )
                            .child(div().mt_1().text_sm().child(message.to_owned())),
                    ),
            ),
        )
}

pub fn render_worktrees(view: &HistoryView, window: &Window, cx: &Context<HistoryView>) -> Div {
    v_flex()
        .flex_1()
        .min_h_0()
        .child(
            h_flex()
                .flex_shrink_0()
                .justify_between()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(div().text_sm().font_semibold().child(i18n::worktrees()))
                .child(
                    Button::new("open-worktree")
                        .small()
                        .ghost()
                        .label(i18n::open_worktree())
                        .disabled(view.selected_worktree(cx).is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(path) = this.selected_worktree(cx).cloned() {
                                cx.emit(HistoryEvent::open_worktree(path));
                            }
                        })),
                ),
        )
        .child(list_panel("history-worktrees", &view.worktrees, window, cx))
}

fn list_panel<T: 'static>(
    id: &'static str,
    list: &Rows<T>,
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
    div().flex_shrink_0().min_w_0().px_3().py_1().child(
        Input::new(input)
            .small()
            .aria_label(label)
            .cleanable(true)
            .prefix(Icon::new(IconName::Search).small().text_color(cx.theme().muted_foreground)),
    )
}

pub fn note(message: impl Into<SharedString>, cx: &App) -> Div {
    div().px_3().py_2().text_sm().text_color(cx.theme().muted_foreground).child(message.into())
}
