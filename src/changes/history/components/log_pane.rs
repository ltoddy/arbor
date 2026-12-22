use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Window, div, relative, rems,
};

use super::super::view::HistoryView;
use super::{list_panel, render_details, search_field};
use crate::i18n;

pub fn render_log(view: &HistoryView, window: &Window, cx: &Context<HistoryView>) -> Div {
    let scope =
        view.selected_ref.as_ref().map_or_else(|| i18n::all_refs().into(), |key| key.name.clone());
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
