use gpui_kit::component::list::{ListDelegate, ListItem, ListState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, IndexPath, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div,
};

use super::components::note;
use super::row::Row;

pub struct DockList<T> {
    rows: Vec<Row<T>>,
    visible: Vec<usize>,
    empty: &'static str,
}

impl<T> DockList<T> {
    pub fn new(rows: Vec<Row<T>>, empty: &'static str) -> Self {
        let visible = (0..rows.len()).collect();
        Self { rows, visible, empty }
    }

    pub fn row(&self, ix: IndexPath) -> Option<&Row<T>> {
        self.visible.get(ix.row).and_then(|ix| self.rows.get(*ix))
    }

    pub fn filter(&mut self, matches: impl Fn(&Row<T>) -> bool, empty: &'static str) {
        self.visible.clear();
        self.visible.extend(
            self.rows.iter().enumerate().filter_map(|(ix, row)| matches(row).then_some(ix)),
        );
        self.empty = empty;
    }
}

impl<T: PartialEq> DockList<T> {
    pub fn index_of(&self, value: &T) -> Option<IndexPath> {
        self.visible.iter().position(|&ix| self.rows[ix].value == *value).map(IndexPath::new)
    }
}

impl<T: 'static> ListDelegate for DockList<T> {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.visible.len()
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        let row = self.row(ix)?;
        let title = row.title.clone();
        let tooltip = row.accessibility_label();
        let muted = cx.theme().muted_foreground;
        let marker = cx.theme().primary;
        Some(
            ListItem::new(row.key.clone()).child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .when(row.is_commit, |this| {
                        this.child(
                            div()
                                .size_2()
                                .flex_shrink_0()
                                .rounded_full()
                                .border_1()
                                .border_color(marker)
                                .when(row.is_merge, |this| this.bg(marker)),
                        )
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .id("history-row-title")
                                    .truncate()
                                    .when(!row.is_commit, |this| this.text_ellipsis_start())
                                    .text_sm()
                                    .child(title)
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tooltip.clone()).build(window, cx)
                                    }),
                            )
                            .children(row.subtitle.clone().map(|subtitle| {
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(subtitle)
                            })),
                    )
                    .children(row.trailing.clone().map(|trailing| {
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(muted)
                            .when(row.is_commit, |this| {
                                this.font_family(cx.theme().mono_font_family.clone())
                            })
                            .child(trailing)
                    })),
            ),
        )
    }

    fn item_accessibility_label(&self, ix: IndexPath, _: &App) -> Option<SharedString> {
        self.row(ix).map(Row::accessibility_label)
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        note(self.empty, cx)
    }

    fn set_selected_index(
        &mut self,
        _: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
    }
}

pub type Rows<T> = Entity<ListState<DockList<T>>>;

pub fn new_list<T: 'static>(empty: &'static str, window: &mut Window, cx: &mut App) -> Rows<T> {
    let list = cx.new(|cx| ListState::new(DockList::new(Vec::new(), empty), window, cx));
    let _ = list.read(cx).focus_handle(cx).tab_stop(true);
    list
}

pub fn select_index<T: 'static>(
    list: &mut ListState<DockList<T>>,
    ix: Option<IndexPath>,
    window: &mut Window,
    cx: &mut Context<ListState<DockList<T>>>,
) {
    list.set_right_clicked_index(None, window, cx);
    list.set_selected_index(ix, window, cx);
    list.scroll_to_item(ix.unwrap_or_else(|| IndexPath::new(0)), ScrollStrategy::Top, window, cx);
    cx.notify();
}
