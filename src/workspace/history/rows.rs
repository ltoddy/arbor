use std::borrow::Borrow;
use std::collections::HashMap;
use std::path::PathBuf;

use git2::Oid;
use gpui_kit::component::list::{ListDelegate, ListItem, ListState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, IndexPath, h_flex, v_flex};
use gpui_kit::{
    AnyView, App, AppContext as _, Context, Div, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, ScrollStrategy, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, relative, rems,
};

use crate::i18n;
use crate::repository::{CommitEntry, RefEntry, WorktreeEntry};
use crate::workspace::file_list::{compact_row, file_list_note};
use crate::workspace::history::HistoryView;
use crate::workspace::history::commit_graph::CommitGraph;
use crate::workspace::labels;

pub struct DockList<T> {
    rows: Vec<Row<T>>,
    visible: Vec<usize>,
    empty: &'static str,
    graph: Option<CommitGraph>,
    all_graph: CommitGraph,
    show_all: bool,
    prefetch: Option<(WeakEntity<HistoryView>, u64)>,
}

impl<T> DockList<T> {
    pub fn new(rows: impl IntoIterator<Item = Row<T>>, empty: &'static str) -> Self {
        let rows: Vec<_> = rows.into_iter().collect();
        let visible = (0..rows.len()).collect();
        Self {
            rows,
            visible,
            empty,
            graph: None,
            all_graph: CommitGraph::default(),
            show_all: false,
            prefetch: None,
        }
    }

    pub fn row(&self, ix: IndexPath) -> Option<&Row<T>> {
        self.visible.get(ix.row).and_then(|ix| self.rows.get(*ix))
    }

    pub fn visible_count(&self) -> usize {
        self.visible.len()
    }

    pub fn first_index(&self) -> Option<IndexPath> {
        (!self.visible.is_empty()).then(|| IndexPath::new(0))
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

impl DockList<Oid> {
    pub fn append_commits(&mut self, entries: &[CommitEntry], refs: &[RefEntry]) {
        self.all_graph.extend(entries.iter(), |_| true);
        let mut names = HashMap::<_, Vec<_>>::new();
        for reference in refs {
            names.entry(reference.id()).or_default().push(reference.name());
        }
        self.rows.extend(entries.iter().map(|entry| {
            let row = Row::commit(entry);
            match names.get(&entry.id()) {
                Some(names) => row.with_refs(names),
                None => row,
            }
        }));
    }

    pub fn set_prefetch(&mut self, prefetch: Option<(WeakEntity<HistoryView>, u64)>) {
        self.prefetch = prefetch;
    }

    pub fn finish_graph(&mut self, commits: &[CommitEntry]) {
        if self.all_graph.has_open_lanes() {
            self.all_graph = CommitGraph::new(commits.iter());
        }
    }

    pub fn show_all_commits(&mut self, empty: &'static str) {
        if !self.show_all {
            self.visible.clear();
        }
        self.visible.extend(self.visible.len()..self.rows.len());
        self.show_all = true;
        self.graph = None;
        self.empty = empty;
    }

    pub fn filter_commits(
        &mut self,
        commits: &[CommitEntry],
        matches: impl FnMut(&Row<Oid>) -> bool,
        empty: &'static str,
    ) {
        self.show_all = false;
        self.filter(matches, empty);
        let visible_commits = self.visible.iter().map(|&ix| &commits[ix]);
        self.graph = Some(CommitGraph::new(visible_commits));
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
        let muted = cx.theme().muted_foreground;
        if let Some(commit) = &row.commit {
            let tooltip = commit.tooltip(row.title.clone(), row.key.clone());
            let graph = if self.show_all { Some(&self.all_graph) } else { self.graph.as_ref() };
            return Some(
                compact_row(row.key.clone(), |content| {
                    content
                        .h_6()
                        .gap_1()
                        .children(graph.map(|graph| graph.gutter(ix.row)))
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(row.title_element().min_w_0().tooltip(tooltip))
                                .children(commit.refs_element(cx)),
                        )
                        .child(
                            div()
                                .w(rems(7.5))
                                .max_w(relative(0.18))
                                .flex_shrink_0()
                                .truncate()
                                .text_xs()
                                .text_color(muted)
                                .child(commit.author.clone()),
                        )
                        .child(
                            div()
                                .w(rems(8.75))
                                .max_w(relative(0.30))
                                .flex_shrink_0()
                                .truncate()
                                .text_xs()
                                .text_color(muted)
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(commit.date.clone()),
                        )
                })
                .py_0(),
            );
        }

        let title_text = row.title.clone();
        let subtitle = row.subtitle.clone();
        let trailing = row.trailing.clone();
        let title = v_flex()
            .flex_1()
            .min_w_0()
            .child(row.title_element().text_ellipsis_start().tooltip(move |window, cx| {
                let parts = [subtitle.as_ref(), trailing.as_ref()].into_iter().flatten();
                Tooltip::new(row_label(title_text.clone(), parts)).build(window, cx)
            }))
            .children(row.subtitle.clone().map(|subtitle| {
                div().min_w_0().truncate().text_xs().text_color(muted).child(subtitle)
            }));
        Some(compact_row(row.key.clone(), |outer| {
            outer.child(title).children(
                row.trailing.clone().map(|trailing| {
                    div().flex_shrink_0().text_xs().text_color(muted).child(trailing)
                }),
            )
        }))
    }

    fn has_more(&self, _: &App) -> bool {
        self.prefetch.is_some()
    }

    fn load_more(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some((owner, generation)) = self.prefetch.take() else { return };
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |view, cx| view.prefetch(generation, window, cx));
        });
    }

    fn item_accessibility_label(&self, ix: IndexPath, _: &App) -> Option<SharedString> {
        self.row(ix).map(Row::accessibility_label)
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        file_list_note(SharedString::new_static(self.empty), cx)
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

pub fn select_index<D: ListDelegate>(
    list: &mut ListState<D>,
    ix: Option<IndexPath>,
    window: &mut Window,
    cx: &mut Context<ListState<D>>,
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
    commit: Option<CommitMetadata>,
    search: String,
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
            commit: None,
        }
    }

    pub fn value(&self) -> &T {
        &self.value
    }

    pub fn matches_query(&self, query: impl AsRef<str>) -> bool {
        let query = query.as_ref();
        self.search.contains(query)
    }

    fn push_search_text(&mut self, text: impl AsRef<str>) {
        let text = text.as_ref();
        self.search.push(' ');
        self.search.push_str(&text.to_lowercase());
    }

    fn subtitle(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.push_search_text(text.as_str());
        self.subtitle = Some(text);
        self
    }

    fn trailing(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.push_search_text(text.as_str());
        self.trailing = Some(text);
        self
    }

    fn title_element(&self) -> Stateful<Div> {
        div().id("history-row-title").truncate().text_sm().child(self.title.clone())
    }

    fn accessibility_label(&self) -> SharedString {
        let commit = self.commit.iter().flat_map(|commit| {
            [&commit.author, &commit.date].into_iter().chain(commit.refs.iter())
        });
        let secondary = [self.subtitle.as_ref(), self.trailing.as_ref()].into_iter().flatten();
        row_label(self.title.clone(), commit.chain(secondary))
    }
}

fn row_label<'a>(
    title: SharedString,
    parts: impl Iterator<Item = &'a SharedString> + Clone,
) -> SharedString {
    let suffix_len: usize = parts.clone().map(|part| 2 + part.len()).sum();
    if suffix_len == 0 {
        return title;
    }
    let mut label = String::with_capacity(title.len() + suffix_len);
    label.push_str(&title);
    for part in parts {
        label.push_str(", ");
        label.push_str(part);
    }
    label.into()
}

struct CommitMetadata {
    author: SharedString,
    date: SharedString,
    relative: SharedString,
    refs: Option<SharedString>,
    merge: bool,
}

impl CommitMetadata {
    fn new(entry: &CommitEntry) -> Self {
        Self {
            author: SharedString::from(entry.author()),
            date: SharedString::from(i18n::absolute_time(entry.time())),
            relative: SharedString::from(i18n::relative_time(entry.time())),
            refs: None,
            merge: entry.parents().len() > 1,
        }
    }

    fn refs_element(&self, cx: &App) -> Option<Stateful<Div>> {
        let refs = self.refs.clone()?;
        Some(
            div()
                .id("commit-refs")
                .max_w(relative(0.45))
                .min_w_0()
                .flex_shrink_0()
                .truncate()
                .text_xs()
                .text_color(cx.theme().list_highlight_foreground)
                .bg(cx.theme().button_hover)
                .rounded_sm()
                .px_1()
                .child(refs.clone())
                .tooltip(move |window, cx| {
                    Tooltip::new(refs.clone()).max_w(window.rem_size() * 42.).build(window, cx)
                }),
        )
    }

    fn tooltip(
        &self,
        title: SharedString,
        key: SharedString,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static + use<> {
        let author = self.author.clone();
        let date = self.date.clone();
        let relative = self.relative.clone();
        let merge = self.merge.then(i18n::merge);
        move |window, cx| {
            let separator = if author.is_empty() { "" } else { " · " };
            let (merge_separator, merge) = merge.map_or(("", ""), |label| (" · ", label));
            Tooltip::new(format!(
                "{title}\n{author}{separator}{date} ({relative}){merge_separator}{merge}\n{key}"
            ))
            .max_w(window.rem_size() * 42.)
            .build(window, cx)
        }
    }
}

impl Row<Oid> {
    fn with_refs(mut self, names: &[&str]) -> Self {
        for name in names {
            self.push_search_text(name);
        }
        if let Some(commit) = &mut self.commit {
            commit.refs = Some(names.join(" · ").into());
        }
        self
    }

    fn commit(entry: &CommitEntry) -> Self {
        let id = entry.id();
        let hash = id.to_string();
        let subject = if entry.summary().is_empty() {
            SharedString::new_static(i18n::no_subject())
        } else {
            SharedString::from(entry.summary())
        };
        let commit = CommitMetadata::new(entry);
        let mut row = Self::new(hash, id, subject);
        for text in [&commit.author, &commit.date, &commit.relative] {
            row.push_search_text(text.as_str());
        }
        if commit.merge {
            row.search.push(' ');
            row.search.push_str(i18n::merge());
        }
        row.search.push(' ');
        row.search.push_str(&row.key);
        row.commit = Some(commit);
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

impl Row<PathBuf> {
    pub fn worktree(entry: &WorktreeEntry) -> Self {
        let path = entry.path();
        Self::new(format!("{path:?}"), path.to_owned(), path.display().to_string())
            .subtitle(labels::branch_label(entry.branch()))
    }
}
