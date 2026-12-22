use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use git2::Oid;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::list::{List, ListDelegate, ListEvent, ListItem, ListState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, IndexPath, Sizable as _, StyledExt as _,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, EventEmitter, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, relative, rems,
};

use crate::repository::{CommitDetails, CommitEntry, CommitFile, History, RefEntry, WorktreeEntry};

#[derive(Debug)]
pub enum HistoryEvent {
    OpenWorktree(PathBuf),
    OpenDiff(Oid, CommitFile),
}

impl HistoryEvent {
    fn open_worktree(path: PathBuf) -> Self {
        Self::OpenWorktree(path)
    }

    fn open_diff(id: Oid, file: CommitFile) -> Self {
        Self::OpenDiff(id, file)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct RefKey {
    name: SharedString,
    kind: &'static str,
}

impl RefKey {
    fn new(entry: &RefEntry) -> Self {
        Self { name: entry.name().to_owned().into(), kind: entry.kind() }
    }

    fn matches(&self, entry: &RefEntry) -> bool {
        self.kind == entry.kind() && self.name.as_ref() == entry.name()
    }
}

struct Row<T> {
    key: SharedString,
    value: T,
    title: SharedString,
    subtitle: Option<SharedString>,
    trailing: Option<SharedString>,
    search: String,
    is_commit: bool,
    is_merge: bool,
}

impl<T> Row<T> {
    fn new(key: impl Into<SharedString>, value: T, title: impl Into<SharedString>) -> Self {
        let title = title.into();
        Self {
            key: key.into(),
            value,
            search: title.to_lowercase(),
            title,
            subtitle: None,
            trailing: None,
            is_commit: false,
            is_merge: false,
        }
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
    fn commit(entry: &CommitEntry) -> Self {
        let id = entry.id();
        let hash = id.to_string();
        let merge = entry.parents().len() > 1;
        let age = time_label(entry.time());
        let kind = if merge { " · Merge" } else { "" };
        let subject = if entry.summary().is_empty() { "(No subject)" } else { entry.summary() };
        let mut row = Self::new(hash.clone(), id, subject.to_owned())
            .subtitle(format!("{} · {age}{kind}", entry.author()))
            .trailing(format!("{hash:.7}"));
        row.search.push(' ');
        row.search.push_str(&hash);
        row.is_commit = true;
        row.is_merge = merge;
        row
    }
}

impl Row<Option<RefKey>> {
    fn reference(entry: &RefEntry) -> Self {
        let key = RefKey::new(entry);
        Self::new(format!("{}:{}", key.kind, key.name), Some(key), entry.name().to_owned())
            .trailing(entry.kind())
    }
}

impl Row<CommitFile> {
    fn file(file: &CommitFile) -> Self {
        let path = match file.previous_path() {
            Some(old) => format!("{} → {}", old.display(), file.path().display()),
            None => file.path().display().to_string(),
        };
        Self::new(format!("{:?}:{:?}", file.previous_path(), file.path()), file.clone(), path)
            .trailing(file.status_label().to_owned())
    }
}

impl Row<PathBuf> {
    fn worktree(entry: &WorktreeEntry) -> Self {
        let path = entry.path();
        Self::new(format!("{path:?}"), path.to_owned(), path.display().to_string())
            .subtitle(entry.branch().to_owned())
    }
}

struct DockList<T> {
    rows: Vec<Row<T>>,
    visible: Vec<usize>,
    empty: &'static str,
}

impl<T> DockList<T> {
    fn new(rows: Vec<Row<T>>, empty: &'static str) -> Self {
        let visible = (0..rows.len()).collect();
        Self { rows, visible, empty }
    }

    fn row(&self, ix: IndexPath) -> Option<&Row<T>> {
        self.visible.get(ix.row).and_then(|ix| self.rows.get(*ix))
    }

    fn filter(&mut self, matches: impl Fn(&Row<T>) -> bool, empty: &'static str) {
        self.visible.clear();
        self.visible.extend(
            self.rows.iter().enumerate().filter_map(|(ix, row)| matches(row).then_some(ix)),
        );
        self.empty = empty;
    }
}

impl<T: PartialEq> DockList<T> {
    fn index_of(&self, value: &T) -> Option<IndexPath> {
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

type Rows<T> = Entity<ListState<DockList<T>>>;

fn new_list<T: 'static>(empty: &'static str, window: &mut Window, cx: &mut App) -> Rows<T> {
    let list = cx.new(|cx| ListState::new(DockList::new(Vec::new(), empty), window, cx));
    let _ = list.read(cx).focus_handle(cx).tab_stop(true);
    list
}

fn select_index<T: 'static>(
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

#[derive(Default)]
enum Details {
    #[default]
    Idle,
    Loading,
    Ready(CommitDetails),
    Failed(String),
}

impl Details {
    fn loading() -> Self {
        Self::Loading
    }

    fn ready(details: CommitDetails) -> Self {
        Self::Ready(details)
    }

    fn failed(error: impl ToString) -> Self {
        Self::Failed(error.to_string())
    }
}

pub struct HistoryView {
    tab: usize,
    root: Option<PathBuf>,
    history: Option<History>,
    history_error: Option<String>,
    selected_ref: Option<RefKey>,
    selected_commit: Option<Oid>,
    details: Details,
    ref_filter: Entity<InputState>,
    commit_search: Entity<InputState>,
    refs: Rows<Option<RefKey>>,
    commits: Rows<Oid>,
    files: Rows<CommitFile>,
    worktrees: Rows<PathBuf>,
    history_generation: u64,
    detail_generation: u64,
    history_task: Option<Task<()>>,
    detail_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<HistoryEvent> for HistoryView {}

impl HistoryView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ref_filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter refs"));
        let commit_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search commits"));
        let refs: Rows<Option<RefKey>> = new_list("No matching refs", window, cx);
        let commits: Rows<Oid> = new_list("No commits yet", window, cx);
        let files: Rows<CommitFile> = new_list("No changed files", window, cx);
        let worktrees: Rows<PathBuf> = new_list("No worktrees", window, cx);
        let subscriptions = vec![
            cx.subscribe_in(&ref_filter, window, |this, _, event, window, cx| match event {
                InputEvent::Change => this.filter_refs(window, cx),
                InputEvent::PressEnter { .. } => {
                    this.refs.update(cx, |list, cx| list.focus(window, cx))
                },
                _ => {},
            }),
            cx.subscribe_in(&commit_search, window, |this, _, event, window, cx| match event {
                InputEvent::Change => this.filter_commits(window, cx),
                InputEvent::PressEnter { .. } => {
                    this.commits.update(cx, |list, cx| list.focus(window, cx))
                },
                _ => {},
            }),
            cx.subscribe_in(&refs, window, |this, list, event, window, cx| {
                if this.history.is_none() {
                    return;
                }
                let selection = match *event {
                    ListEvent::Select(ix) | ListEvent::Confirm(ix) => {
                        let Some(row) = list.read(cx).delegate().row(ix) else { return };
                        row.value.clone()
                    },
                    ListEvent::Cancel => None,
                };
                if this.selected_ref != selection {
                    this.selected_ref = selection;
                    this.filter_commits(window, cx);
                }
                if matches!(event, ListEvent::Cancel) {
                    this.filter_refs(window, cx);
                }
            }),
            cx.subscribe_in(&commits, window, |this, list, event, window, cx| {
                if this.history.is_none() {
                    return;
                }
                let id = match *event {
                    ListEvent::Select(ix) | ListEvent::Confirm(ix) => {
                        list.read(cx).delegate().row(ix).map(|row| row.value)
                    },
                    ListEvent::Cancel => None,
                };
                this.select_commit(id, window, cx);
            }),
            cx.subscribe(&files, |this, list, event, cx| {
                if let ListEvent::Confirm(ix) = *event
                    && let Details::Ready(_) = this.details
                    && let Some(id) = this.selected_commit
                    && let Some(row) = list.read(cx).delegate().row(ix)
                {
                    cx.emit(HistoryEvent::open_diff(id, row.value.clone()));
                }
            }),
            cx.subscribe(&worktrees, |this, list, event, cx| {
                if this.history.is_none() {
                    return;
                }
                if let ListEvent::Confirm(ix) = *event
                    && let Some(row) = list.read(cx).delegate().row(ix)
                {
                    cx.emit(HistoryEvent::open_worktree(row.value.clone()));
                }
                cx.notify();
            }),
        ];
        Self {
            tab: 0,
            root: None,
            history: None,
            history_error: None,
            selected_ref: None,
            selected_commit: None,
            details: Details::default(),
            ref_filter,
            commit_search,
            refs,
            commits,
            files,
            worktrees,
            history_generation: 0,
            detail_generation: 0,
            history_task: None,
            detail_task: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn load(&mut self, root: PathBuf, window: &Window, cx: &mut Context<Self>) {
        if self.root.as_ref() != Some(&root) {
            self.root = Some(root.clone());
            self.history = None;
            self.selected_ref = None;
            self.selected_commit = None;
            self.details = Details::default();
            self.detail_task = None;
            self.detail_generation += 1;
        }
        self.history_error = None;
        self.history_generation += 1;
        let generation = self.history_generation;
        let read = cx.background_spawn(async move { History::read(&root) });
        self.history_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.history_generation != generation {
                    return;
                }
                this.history_task = None;
                match result {
                    Ok(history) => this.install_history(history, window, cx),
                    Err(error) => this.history_error = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn install_history(&mut self, history: History, window: &mut Window, cx: &mut Context<Self>) {
        let same_root = self.history.is_some();
        if !same_root {
            self.ref_filter.update(cx, |input, cx| input.set_value("", window, cx));
            self.commit_search.update(cx, |input, cx| input.set_value("", window, cx));
        }
        if self
            .selected_ref
            .as_ref()
            .is_some_and(|key| !history.refs().iter().any(|entry| key.matches(entry)))
        {
            self.selected_ref = None;
        }
        let refs = std::iter::once(Row::new("all-refs", None, "All refs"))
            .chain(history.refs().iter().map(Row::reference))
            .collect();
        let commits = history.commits().iter().map(Row::commit).collect();
        let worktrees = history.worktrees().iter().map(Row::worktree).collect();
        self.refs
            .update(cx, |list, _| *list.delegate_mut() = DockList::new(refs, "No matching refs"));
        self.commits
            .update(cx, |list, _| *list.delegate_mut() = DockList::new(commits, "No commits yet"));
        self.worktrees.update(cx, |list, cx| {
            let previous = if same_root {
                list.selected_index().and_then(|ix| list.delegate().row(ix)).map(|row| &row.value)
            } else {
                None
            };
            let delegate = DockList::new(worktrees, "No worktrees");
            let ix = previous
                .and_then(|path| delegate.index_of(path))
                .or_else(|| self.root.as_ref().and_then(|path| delegate.index_of(path)))
                .or_else(|| delegate.row(IndexPath::new(0)).map(|_| IndexPath::new(0)));
            *list.delegate_mut() = delegate;
            select_index(list, ix, window, cx);
        });
        self.history = Some(history);
        self.filter_refs(window, cx);
        self.filter_commits(window, cx);
    }

    fn filter_refs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.ref_filter.read(cx).value().trim().to_lowercase();
        self.refs.update(cx, |list, cx| {
            let delegate = list.delegate_mut();
            delegate.filter(|row| row.search.contains(&query), "No matching refs");
            let ix = delegate.index_of(&self.selected_ref);
            select_index(list, ix, window, cx);
        });
    }

    fn filter_commits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(history) = &self.history else { return };
        let query = self.commit_search.read(cx).value().trim().to_lowercase();
        let tip = self.selected_ref.as_ref().and_then(|key| {
            history.refs().iter().find(|entry| key.matches(entry)).map(RefEntry::id)
        });
        let reachable = tip.map(|id| ancestors(history.commits(), id));
        let empty = if !query.is_empty() {
            "No matching commits"
        } else if tip.is_some() {
            "No loaded commits for this ref"
        } else {
            "No commits yet"
        };
        let selected = self.commits.update(cx, |list, cx| {
            let delegate = list.delegate_mut();
            delegate.filter(
                |row| {
                    reachable.as_ref().is_none_or(|ids| ids.contains(&row.value))
                        && row.search.contains(&query)
                },
                empty,
            );
            let ix = self
                .selected_commit
                .and_then(|id| delegate.index_of(&id))
                .or_else(|| tip.and_then(|id| delegate.index_of(&id)))
                .or_else(|| delegate.row(IndexPath::new(0)).map(|_| IndexPath::new(0)));
            let id = ix.and_then(|ix| delegate.row(ix)).map(|row| row.value);
            select_index(list, ix, window, cx);
            id
        });
        self.select_commit(selected, window, cx);
        cx.notify();
    }

    fn select_commit(&mut self, id: Option<Oid>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_commit == id && !matches!(self.details, Details::Failed(_)) {
            return;
        }
        self.selected_commit = id;
        self.detail_task = None;
        self.detail_generation += 1;
        self.details = Details::default();
        self.files.update(cx, |list, cx| {
            *list.delegate_mut() = DockList::new(Vec::new(), "No changed files");
            select_index(list, None, window, cx);
        });
        if let (Some(id), Some(root)) = (id, self.root.clone()) {
            self.details = Details::loading();
            let generation = self.detail_generation;
            let read = cx.background_spawn(async move { CommitDetails::read(&root, id) });
            self.detail_task = Some(cx.spawn_in(window, async move |this, cx| {
                let result = read.await;
                let _ = this.update_in(cx, |this, _, cx| {
                    if this.detail_generation != generation {
                        return;
                    }
                    this.detail_task = None;
                    this.details = match result {
                        Ok(details) => {
                            let rows = details.files().iter().map(Row::file).collect();
                            this.files.update(cx, |list, cx| {
                                *list.delegate_mut() = DockList::new(rows, "No changed files");
                                cx.notify();
                            });
                            Details::ready(details)
                        },
                        Err(error) => Details::failed(error),
                    };
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    pub fn file_position(&self, id: Oid, file: &CommitFile) -> Option<(usize, usize)> {
        if self.selected_commit != Some(id) {
            return None;
        }
        let Details::Ready(details) = &self.details else { return None };
        let files = details.files();
        let position = files.iter().position(|candidate| candidate == file)?;
        Some((position, files.len()))
    }

    pub fn select_file_at(
        &mut self,
        id: Oid,
        position: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_commit != Some(id) {
            return;
        }
        let Details::Ready(details) = &self.details else { return };
        let Some(file) = details.files().get(position).cloned() else { return };
        self.files.update(cx, |list, cx| {
            let ix = IndexPath::new(position);
            list.set_selected_index(Some(ix), window, cx);
            list.scroll_to_selected_item(window, cx);
            cx.notify();
        });
        cx.emit(HistoryEvent::open_diff(id, file));
    }

    fn selected_worktree<'app>(&self, cx: &'app App) -> Option<&'app PathBuf> {
        self.history.as_ref()?;
        let list = self.worktrees.read(cx);
        let ix = list.selected_index()?;
        list.delegate().row(ix).map(|row| &row.value)
    }

    fn render_log(&self, window: &Window, cx: &Context<Self>) -> Div {
        let scope =
            self.selected_ref.as_ref().map_or_else(|| "All refs".into(), |key| key.name.clone());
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
                    .child(search_field("Filter refs", &self.ref_filter, cx))
                    .child(list_panel("history-refs", &self.refs, window, cx)),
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
                                "Search commits",
                                &self.commit_search,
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
                    .child(list_panel("history-commits", &self.commits, window, cx)),
            )
            .child(self.render_details(window, cx))
    }

    fn render_details(&self, window: &Window, cx: &Context<Self>) -> Div {
        let panel = v_flex()
            .w_1_3()
            .min_w(rems(7.))
            .max_w_96()
            .min_h_0()
            .border_l_1()
            .border_color(cx.theme().border);
        let details = match &self.details {
            Details::Idle => return panel.child(note("Select a commit", cx)),
            Details::Loading => return panel.child(note("Reading commit…", cx)),
            Details::Failed(error) => {
                return panel.child(
                    note(format!("Couldn’t read commit: {error}"), cx)
                        .text_color(cx.theme().danger),
                );
            },
            Details::Ready(details) => details,
        };
        let file_count = details.files().len();
        let hash =
            SharedString::from(self.selected_commit.map(|id| id.to_string()).unwrap_or_default());
        let message = if details.message().trim().is_empty() {
            "(No commit message)"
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
                            .child("Files")
                            .child(
                                div()
                                    .text_xs()
                                    .font_normal()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(file_count.to_string()),
                            ),
                    )
                    .child(list_panel("history-files", &self.files, window, cx)),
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
                                .child(div().text_sm().font_semibold().child("Commit message"))
                                .child(
                                    div().text_xs().text_color(cx.theme().muted_foreground).child(
                                        format!(
                                            "{} · {}",
                                            details.author(),
                                            time_label(details.time())
                                        ),
                                    ),
                                )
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

    fn render_worktrees(&self, window: &Window, cx: &Context<Self>) -> Div {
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
                    .child(div().text_sm().font_semibold().child("Worktrees"))
                    .child(
                        Button::new("open-worktree")
                            .small()
                            .ghost()
                            .label("Open worktree")
                            .disabled(self.selected_worktree(cx).is_none())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(path) = this.selected_worktree(cx).cloned() {
                                    cx.emit(HistoryEvent::open_worktree(path));
                                }
                            })),
                    ),
            )
            .child(list_panel("history-worktrees", &self.worktrees, window, cx))
    }
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.history.is_some() {
            if self.tab == 0 {
                self.render_log(window, cx)
            } else {
                self.render_worktrees(window, cx)
            }
        } else if self.history_task.is_some() {
            note("Reading history…", cx)
        } else if self.history_error.is_some() {
            div()
        } else {
            note("Open a Git repository to view its history", cx)
        };
        v_flex()
            .id("history-dock")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        TabBar::new("history-tabs")
                            .small()
                            .pill()
                            .selected_index(self.tab)
                            .child("Log")
                            .child("Worktrees")
                            .on_click(cx.listener(|this, ix, _, cx| {
                                this.tab = *ix;
                                cx.notify();
                            })),
                    )
                    .children((self.history.is_some() && self.history_task.is_some()).then(|| {
                        div().text_xs().text_color(cx.theme().muted_foreground).child("Refreshing…")
                    })),
            )
            .children(self.history_error.as_ref().map(|error| {
                note(format!("Couldn’t read history: {error}"), cx).text_color(cx.theme().danger)
            }))
            .child(body)
    }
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

fn note(message: impl Into<SharedString>, cx: &App) -> Div {
    div().px_3().py_2().text_sm().text_color(cx.theme().muted_foreground).child(message.into())
}

fn ancestors(commits: &[CommitEntry], tip: Oid) -> HashSet<Oid> {
    let parents: HashMap<_, _> =
        commits.iter().map(|entry| (entry.id(), entry.parents())).collect();
    let mut seen = HashSet::new();
    let mut pending = vec![tip];
    while let Some(id) = pending.pop() {
        if seen.insert(id)
            && let Some(ids) = parents.get(&id)
        {
            pending.extend(ids.iter().copied());
        }
    }
    seen
}

fn time_label(timestamp: i64) -> String {
    let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return "Unknown time".to_owned();
    };
    let now = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
    let delta = now.saturating_sub(timestamp);
    let age = delta.unsigned_abs();
    let (count, unit) = match age {
        0..60 => return "Just now".to_owned(),
        60..3_600 => (age / 60, "min"),
        3_600..86_400 => (age / 3_600, "h"),
        _ => (age / 86_400, "d"),
    };
    if delta < 0 { format!("in {count} {unit}") } else { format!("{count} {unit} ago") }
}
