use std::borrow::Borrow;
use std::path::PathBuf;

use git2::{Delta, Oid};
use gpui_kit::component::list::{ListDelegate, ListItem, ListState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, IndexPath, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, ScrollStrategy, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div,
};

use crate::changes::history::view::panes::note;
use crate::changes::labels;
use crate::changes::path::diff_path;
use crate::i18n;
use crate::repository::{CommitEntry, CommitFile, LineStats, RefEntry, WorktreeEntry};

pub struct DockList<T> {
    rows: Vec<Row<T>>,
    visible: Vec<usize>,
    empty: &'static str,
}

impl<T> DockList<T> {
    pub fn new(rows: impl IntoIterator<Item = Row<T>>, empty: &'static str) -> Self {
        let rows: Vec<_> = rows.into_iter().collect();
        let visible = (0..rows.len()).collect();
        Self { rows, visible, empty }
    }

    pub fn row(&self, ix: IndexPath) -> Option<&Row<T>> {
        self.visible.get(ix.row).and_then(|ix| self.rows.get(*ix))
    }

    pub fn filter(&mut self, mut matches: impl FnMut(&Row<T>) -> bool, empty: &'static str) {
        self.visible.clear();
        self.visible.extend(
            self.rows.iter().enumerate().filter_map(|(ix, row)| matches(row).then_some(ix)),
        );
        self.empty = empty;
    }

    pub fn index_of<Q: PartialEq + ?Sized>(&self, value: &Q) -> Option<IndexPath>
    where
        T: Borrow<Q>,
    {
        self.visible
            .iter()
            .position(|&ix| self.rows[ix].value.borrow() == value)
            .map(IndexPath::new)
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
        let trailing: Option<AnyElement> = if let Some(status) = row.file_status {
            Some(
                labels::file_status_trailing(status, row.file_stats.unwrap_or_default(), cx)
                    .into_any_element(),
            )
        } else {
            row.trailing.clone().map(|trailing| {
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(muted)
                    .when(row.is_commit, |this| {
                        this.font_family(cx.theme().mono_font_family.clone())
                    })
                    .child(trailing)
                    .into_any_element()
            })
        };
        Some(
            ListItem::new(row.key.clone()).py_0p5().child(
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
                    .children(trailing),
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
        note(SharedString::new_static(self.empty), cx)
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
    let list = cx.new(|cx| ListState::new(DockList::new([], empty), window, cx));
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

#[derive(Clone, PartialEq, Eq)]
pub struct RefKey {
    name: SharedString,
    kind: &'static str,
}

impl RefKey {
    fn new(entry: &RefEntry) -> Self {
        Self { name: SharedString::from(entry.name()), kind: entry.kind() }
    }

    pub fn name(&self) -> &SharedString {
        &self.name
    }

    pub fn matches(&self, entry: &RefEntry) -> bool {
        self.kind == entry.kind() && self.name.as_ref() == entry.name()
    }
}

pub struct Row<T> {
    key: SharedString,
    value: T,
    title: SharedString,
    subtitle: Option<SharedString>,
    trailing: Option<SharedString>,
    file_status: Option<Delta>,
    file_stats: Option<LineStats>,
    search: String,
    is_commit: bool,
    is_merge: bool,
}

impl<T> Row<T> {
    pub fn new(key: impl Into<SharedString>, value: T, title: impl Into<SharedString>) -> Self {
        let title = title.into();
        Self {
            key: key.into(),
            value,
            search: title.to_lowercase(),
            title,
            subtitle: None,
            trailing: None,
            file_status: None,
            file_stats: None,
            is_commit: false,
            is_merge: false,
        }
    }

    pub fn value(&self) -> &T {
        &self.value
    }

    pub fn matches_query(&self, query: impl AsRef<str>) -> bool {
        self.search.contains(query.as_ref())
    }

    fn subtitle(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.search.push(' ');
        self.search.push_str(&text.to_lowercase());
        self.subtitle = Some(text);
        self
    }

    fn trailing(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.search.push(' ');
        self.search.push_str(&text.to_lowercase());
        self.trailing = Some(text);
        self
    }

    fn accessibility_label(&self) -> SharedString {
        match (&self.subtitle, &self.trailing) {
            (Some(subtitle), Some(trailing)) => {
                format!("{}, {subtitle}, {trailing}", self.title).into()
            },
            (Some(detail), None) | (None, Some(detail)) => {
                format!("{}, {detail}", self.title).into()
            },
            (None, None) => self.title.clone(),
        }
    }
}

impl Row<Oid> {
    pub fn commit(entry: &CommitEntry) -> Self {
        let id = entry.id();
        let hash = id.to_string();
        let merge = entry.parents().len() > 1;
        let age = i18n::relative_time(entry.time());
        let kind = if merge { format!(" · {}", i18n::merge()) } else { String::new() };
        let subject = if entry.summary().is_empty() {
            SharedString::new_static(i18n::no_subject())
        } else {
            SharedString::from(entry.summary())
        };
        let short_hash = format!("{hash:.7}");
        let mut row = Self::new(hash, id, subject)
            .subtitle(format!("{} · {age}{kind}", entry.author()))
            .trailing(short_hash);
        row.search.push(' ');
        row.search.push_str(&row.key);
        row.is_commit = true;
        row.is_merge = merge;
        row
    }
}

impl Row<Option<RefKey>> {
    pub fn reference(entry: &RefEntry) -> Self {
        let key = RefKey::new(entry);
        let title = key.name.clone();
        Self::new(format!("{}:{}", key.kind, key.name), Some(key), title)
            .trailing(SharedString::new_static(i18n::ref_kind(entry.kind())))
    }
}

impl Row<CommitFile> {
    pub fn file(file: &CommitFile) -> Self {
        let path = diff_path(file.path(), file.previous_path());
        let mut row =
            Self::new(format!("{:?}:{:?}", file.previous_path(), file.path()), file.clone(), path)
                .trailing(SharedString::new_static(i18n::status(file.status_label())));
        row.file_status = Some(file.status());
        row.file_stats = Some(file.stats());
        row
    }
}

impl Row<PathBuf> {
    pub fn worktree(entry: &WorktreeEntry) -> Self {
        let path = entry.path();
        Self::new(format!("{path:?}"), path.to_owned(), path.display().to_string())
            .subtitle(labels::branch_label(entry.branch()))
    }
}
