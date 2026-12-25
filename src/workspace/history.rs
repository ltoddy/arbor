mod commit_graph;
mod files;
mod messages;
mod paging;
mod refs;
mod rows;
mod tabs;
mod worktrees;

use std::collections::{HashMap, HashSet};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use git2::Oid;
use gpui_kit::base::{Tab, Tabs};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::list::ListEvent;
use gpui_kit::component::resizable::ResizableState;
use gpui_kit::component::{ActiveTheme as _, IndexPath, Theme, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window, div,
};

use self::files::CommitFileTree;
use self::paging::{CommitUpdate, Paging};
use self::refs::{RefKey, RefTree};
use self::rows::{DockList, Rows, new_list};
use self::worktrees::Worktrees;
use crate::repository::{
    CommitDetails, CommitEntry, CommitFile, History, LineStats, RefEntry, RepositoryError, Worktree,
};
use crate::workspace::file_list::file_list_note;
use crate::{i18n, theme};

#[derive(Debug)]
pub enum HistoryEvent {
    OpenWorktree(PathBuf),
    OpenDiff(Oid, CommitFile),
}

impl HistoryEvent {
    fn open_worktree(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        Self::OpenWorktree(path)
    }

    fn open_diff(id: Oid, file: CommitFile) -> Self {
        Self::OpenDiff(id, file)
    }
}

#[derive(Default)]
enum Details {
    #[default]
    Idle,
    Loading,
    Ready {
        details: Rc<CommitDetails>,
        line_totals: Option<LineStats>,
    },
    Failed(String),
}

impl Details {
    fn loading() -> Self {
        Self::Loading
    }

    fn ready(details: Rc<CommitDetails>) -> Self {
        Self::Ready { details, line_totals: None }
    }

    fn failed(error: &impl Display) -> Self {
        Self::Failed(error.to_string())
    }
}

struct DetailTask {
    _task: Task<()>,
    published: async_channel::Receiver<CommitDetails>,
}

impl DetailTask {
    fn new(task: Task<()>, published: async_channel::Receiver<CommitDetails>) -> Self {
        Self { _task: task, published }
    }
}

impl Drop for DetailTask {
    fn drop(&mut self) {
        self.published.close();
    }
}

pub struct HistoryView {
    tab: usize,
    locale: i18n::Language,
    log_split: Entity<ResizableState>,
    details_split: Entity<ResizableState>,
    root: Option<PathBuf>,
    history: Option<History>,
    history_refs: Option<Vec<RefEntry>>,
    history_commits: Vec<CommitEntry>,
    paging: Paging,
    selected_ref: Option<RefKey>,
    selected_commit: Option<Oid>,
    details: Details,
    ref_filter: Entity<InputState>,
    commit_search: Entity<InputState>,
    refs: RefTree,
    commits: Rows<Oid>,
    files: CommitFileTree,
    commit_branches: Option<Result<Vec<String>, RepositoryError>>,
    show_all_commit_branches: bool,
    commit_branches_task: Option<Task<()>>,
    worktrees: Worktrees,
    history_generation: u64,
    detail_generation: u64,
    history_task: Option<Task<()>>,
    detail_task: Option<DetailTask>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<HistoryEvent> for HistoryView {}

impl HistoryView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ref_filter = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::filter_refs()));
        let commit_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::search_commits()));
        let refs = RefTree::new(cx);
        let commits: Rows<Oid> = new_list(i18n::no_commits_yet(), window, cx);
        let files = CommitFileTree::new(cx);
        let worktrees: Rows<PathBuf> = new_list(i18n::no_worktrees(), window, cx);
        let subscriptions = vec![
            cx.observe_global_in::<Theme>(window, Self::refresh_locale),
            cx.subscribe_in(&ref_filter, window, |this, _, event, window, cx| match event {
                InputEvent::Change => this.filter_refs(cx),
                InputEvent::PressEnter { .. } => {
                    this.refs.state().update(cx, |tree, cx| tree.focus(window, cx))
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
            cx.observe_in(refs.state(), window, |this, _, window, cx| {
                if this.history_refs.is_some()
                    && let Some(selection) = this.refs.selection(cx)
                    && this.selected_ref != selection
                {
                    this.selected_ref = selection;
                    this.filter_commits(window, cx);
                }
            }),
            cx.subscribe(refs.state(), |this, _, event, cx| {
                if this.ref_filter.read(cx).value().trim().is_empty() {
                    this.refs.remember_expansion(event);
                }
            }),
            cx.subscribe_in(&commits, window, |this, list, event, window, cx| {
                if this.history_refs.is_none() {
                    return;
                }
                let id = match *event {
                    ListEvent::Select(ix) | ListEvent::Confirm(ix) => {
                        list.read(cx).delegate().row(ix).map(|row| *row.value())
                    },
                    ListEvent::Cancel => None,
                };
                this.select_commit(id, window, cx);
            }),
            cx.subscribe(&worktrees, |this, _, event, cx| {
                if let ListEvent::Confirm(ix) = *event {
                    this.open_worktree(Some(ix), cx);
                }
                cx.notify();
            }),
        ];
        Self {
            tab: 0,
            locale: i18n::Language::current(),
            log_split: cx.new(|_| ResizableState::default()),
            details_split: cx.new(|_| ResizableState::default()),
            root: None,
            history: None,
            history_refs: None,
            history_commits: Vec::new(),
            paging: Paging::default(),
            selected_ref: None,
            selected_commit: None,
            details: Details::default(),
            ref_filter,
            commit_search,
            refs,
            commits,
            files,
            commit_branches: None,
            show_all_commit_branches: false,
            commit_branches_task: None,
            worktrees: Worktrees::new(worktrees),
            history_generation: 0,
            detail_generation: 0,
            history_task: None,
            detail_task: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn load(&mut self, root: impl Into<PathBuf>, window: &Window, cx: &mut Context<Self>) {
        let root = root.into();
        let changed = self.root.as_ref() != Some(&root);
        if changed {
            self.root = Some(root.clone());
            self.history_refs = None;
            self.history_commits.clear();
            self.selected_ref = None;
            self.refs.clear_expansion();
            self.reset_details(None);
        }
        self.worktrees.invalidate(changed);
        self.start_history(root, window, cx);
        self.load_worktrees(window, cx);
    }

    pub fn refresh_locale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let locale = i18n::Language::current();
        if self.locale == locale {
            return;
        }
        self.locale = locale;
        self.ref_filter
            .update(cx, |input, cx| input.set_placeholder(i18n::filter_refs(), window, cx));
        self.commit_search.update(cx, |input, cx| {
            input.set_placeholder(i18n::search_commits(), window, cx);
        });
        self.filter_refs(cx);
        if let Some(refs) = &self.history_refs {
            let searched = !self.commit_search.read(cx).value().trim().is_empty();
            let scoped = self.selected_ref.is_some();
            let exhausted = matches!(self.paging, Paging::Exhausted);
            let empty = match (exhausted, searched, scoped) {
                (true, false, false) => i18n::no_commits_yet(),
                (true, _, _) => i18n::no_matching_commits(),
                (false, false, true) => i18n::no_loaded_commits(),
                _ => messages::no_loaded_matches(),
            };
            self.commits.update(cx, |list, _| {
                let mut delegate = DockList::new([], empty);
                delegate.append_commits(&self.history_commits, refs);
                if exhausted {
                    delegate.finish_graph(&self.history_commits);
                }
                if searched || scoped {
                    let old = list.delegate();
                    let visible: HashSet<_> = (0..old.visible_count())
                        .filter_map(|ix| old.row(IndexPath::new(ix)).map(|row| *row.value()))
                        .collect();
                    delegate.filter_commits(
                        &self.history_commits,
                        |row| visible.contains(row.value()),
                        empty,
                    );
                } else {
                    delegate.show_all_commits(empty);
                }
                *list.delegate_mut() = delegate;
            });
            self.sync_prefetch(cx);
        }
        self.worktrees.rows().update(cx, |list, cx| {
            list.delegate_mut().filter(|_| true, i18n::no_worktrees());
            cx.notify();
        });
        cx.notify();
    }

    fn filter_refs(&mut self, cx: &mut Context<Self>) {
        if let Some(refs) = &self.history_refs {
            let query = self.ref_filter.read(cx).value().trim().to_lowercase();
            self.refs.rebuild(refs, query.as_str(), self.selected_ref.as_ref(), cx);
            cx.notify();
        }
    }

    fn filter_commits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_commits(CommitUpdate::Filter, window, cx);
    }

    fn reset_details(&mut self, id: Option<Oid>) {
        self.selected_commit = id;
        self.detail_task = None;
        self.commit_branches_task = None;
        self.commit_branches = None;
        self.show_all_commit_branches = false;
        self.detail_generation += 1;
        self.details = Details::default();
    }

    fn select_commit(&mut self, id: Option<Oid>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_commit == id && !matches!(self.details, Details::Failed(_)) {
            return;
        }
        self.reset_details(id);
        self.files.rebuild(&[], cx);
        if let (Some(id), Some(root)) = (id, self.root.clone()) {
            self.details = Details::loading();
            let generation = self.detail_generation;
            let (publish, published) = async_channel::bounded(1);
            let read = cx.background_spawn(async move {
                Worktree::open(root)?.commit_details_with_line_totals_until(
                    id,
                    |details| {
                        let _ = publish.try_send(details);
                    },
                    || publish.is_closed(),
                )
            });
            let task_receiver = published.clone();
            let task = cx.spawn_in(window, async move |this, cx| {
                if let Ok(details) = task_receiver.recv().await {
                    let installed = this.update_in(cx, |this, window, cx| {
                        if this.detail_generation != generation {
                            return false;
                        }
                        this.files.rebuild(details.files(), cx);
                        this.details = Details::ready(Rc::new(details));
                        this.load_commit_branches(window, cx);
                        cx.notify();
                        true
                    });
                    if !matches!(installed, Ok(true)) {
                        task_receiver.close();
                        return;
                    }
                }
                let result = read.await;
                let _ = this.update_in(cx, |this, _, cx| {
                    if this.detail_generation != generation {
                        return;
                    }
                    this.detail_task = None;
                    match (&mut this.details, result) {
                        (Details::Ready { line_totals, .. }, Ok(Some(totals))) => {
                            *line_totals = Some(totals)
                        },
                        (Details::Loading, Err(error)) => this.details = Details::failed(&error),
                        _ => return,
                    }
                    cx.notify();
                });
            });
            self.detail_task = Some(DetailTask::new(task, published));
        }
        cx.notify();
    }

    fn load_commit_branches(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (Some(id), Some(root), Some(refs)) =
            (self.selected_commit, self.root.clone(), self.history_refs.as_ref())
        else {
            return;
        };
        if self.selected_details(id).is_none() {
            return;
        }
        self.commit_branches_task = None;
        self.commit_branches = None;
        let refs = refs.clone();
        let (cancelled, alive) = async_channel::bounded::<()>(1);
        let read = cx.background_spawn(async move {
            Worktree::open(root)?.branches_containing_commit(id, &refs, || cancelled.is_closed())
        });
        self.commit_branches_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            drop(alive);
            let _ = this.update_in(cx, |this, _, cx| {
                this.commit_branches = Some(result);
                this.commit_branches_task = None;
                cx.notify();
            });
        }));
    }

    fn selected_details(&self, id: Oid) -> Option<&CommitDetails> {
        match &self.details {
            Details::Ready { details, .. } if self.selected_commit == Some(id) => Some(details),
            _ => None,
        }
    }

    fn commit_file_event(&self, id: Oid, position: usize) -> Option<HistoryEvent> {
        let file = self.selected_details(id)?.files().get(position)?.clone();
        Some(HistoryEvent::open_diff(id, file))
    }

    pub fn file_position(&self, id: Oid, file: &CommitFile) -> Option<(usize, usize)> {
        let files = self.selected_details(id)?.files();
        let position = files.iter().position(|candidate| candidate == file)?;
        Some((position, files.len()))
    }

    pub fn select_file_at(&mut self, id: Oid, position: usize, cx: &mut Context<Self>) {
        let Some(event) = self.commit_file_event(id, position) else { return };
        self.files.reveal(position, cx);
        cx.emit(event);
    }

    fn history_tab(
        &self,
        ix: usize,
        id: &'static str,
        label: &'static str,
        cx: &Context<Self>,
    ) -> Tab {
        let colors = cx.theme();
        let selected = self.tab == ix;
        let selected_border = theme::tab_selected_border(cx);
        let hover = colors.button_hover;
        let focus = colors.ring;
        Tab::new(id)
            .selected(selected)
            .accessibility_label(SharedString::new_static(label))
            .flex_shrink_0()
            .h_6()
            .px_3()
            .text_sm()
            .rounded_md()
            .border_1()
            .border_color(colors.transparent)
            .styles(|styles| {
                styles.selected(|style| style.bg(colors.tab_active).border_color(selected_border))
            })
            .hover(move |style| if selected { style } else { style.bg(hover) })
            .focus_visible(move |style| style.border_color(focus))
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.tab = ix;
                this.load_worktrees(window, cx);
                this.sync_prefetch(cx);
                cx.notify();
            }))
    }

    fn worktree_at<'app>(&self, ix: Option<IndexPath>, cx: &'app App) -> Option<&'app Path> {
        if !self.worktrees.has_entries() {
            return None;
        }
        let list = self.worktrees.rows().read(cx);
        let ix = ix.or_else(|| list.selected_index())?;
        list.delegate().row(ix).map(|row| row.value().as_path())
    }

    fn open_worktree(&self, ix: Option<IndexPath>, cx: &mut Context<Self>) {
        if let Some(path) = self.worktree_at(ix, cx) {
            let event = HistoryEvent::open_worktree(path);
            cx.emit(event);
        }
    }
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.root.is_none() {
            file_list_note(SharedString::new_static(i18n::open_history_hint()), cx)
        } else if self.tab == 1 {
            self.render_worktrees(window, cx)
        } else if self.history_refs.is_some() {
            self.render_log(window, cx)
        } else if matches!(self.paging, Paging::Refreshing) {
            file_list_note(SharedString::new_static(i18n::reading_history()), cx)
        } else {
            self.render_paging(cx)
        };
        v_flex()
            .id("history-dock")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .text_color(cx.theme().foreground)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .px_2()
                    .py_0p5()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Tabs::new("history-tabs")
                            .flex()
                            .gap_1()
                            .child(self.history_tab(0, "history-log-tab", i18n::log(), cx))
                            .child(self.history_tab(
                                1,
                                "history-worktrees-tab",
                                i18n::worktrees(),
                                cx,
                            )),
                    )
                    .children(
                        (self.tab == 0
                            && self.history_refs.is_some()
                            && matches!(self.paging, Paging::Refreshing))
                        .then(|| {
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(i18n::refreshing())
                        }),
                    ),
            )
            .child(body)
    }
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
