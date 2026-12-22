use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};

use super::super::view::{Details, HistoryView};
use super::{list_panel, note};
use crate::i18n;

pub fn render_details(view: &HistoryView, window: &Window, cx: &Context<HistoryView>) -> Div {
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
