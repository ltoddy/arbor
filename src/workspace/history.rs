mod commit_graph;
mod rows;
mod tabs;

use std::collections::{HashMap, HashSet};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use git2::Oid;
use gpui_kit::base::{Tab, Tabs};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::list::{ListEvent, ListState};
use gpui_kit::component::resizable::ResizableState;
use gpui_kit::component::{ActiveTheme as _, IndexPath, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window, div,
};

use self::rows::{DockList, RefKey, Row, Rows, new_list, select_index};
use self::tabs::render_worktrees;
use crate::repository::{CommitDetails, CommitEntry, CommitFile, History, RefEntry, Worktree};
use crate::workspace::file_list::{FileList, file_list_note};
use crate::{i18n, theme};

#[derive(Debug)]
pub enum HistoryEvent {
    OpenWorktree(PathBuf),
    OpenDiff(Oid, CommitFile),
}

impl HistoryEvent {
    fn open_worktree(path: impl Into<PathBuf>) -> Self {
        Self::OpenWorktree(path.into())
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
    Ready(Rc<CommitDetails>),
    Failed(String),
}

impl Details {
    fn loading() -> Self {
        Self::Loading
    }

    fn ready(details: Rc<CommitDetails>) -> Self {
        Self::Ready(details)
    }

    fn failed(error: &impl Display) -> Self {
        Self::Failed(error.to_string())
    }
}

pub struct HistoryView {
    tab: usize,
    log_split: Entity<ResizableState>,
    details_split: Entity<ResizableState>,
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
    files: Entity<ListState<FileList>>,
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
        let ref_filter = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::filter_refs()));
        let commit_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::search_commits()));
        let refs: Rows<Option<RefKey>> = new_list(i18n::no_matching_refs(), window, cx);
        let commits: Rows<Oid> = new_list(i18n::no_commits_yet(), window, cx);
        let files = FileList::state(window, cx);
        let worktrees: Rows<PathBuf> = new_list(i18n::no_worktrees(), window, cx);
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
                        row.value().clone()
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
                        list.read(cx).delegate().row(ix).map(|row| *row.value())
                    },
                    ListEvent::Cancel => None,
                };
                this.select_commit(id, window, cx);
            }),
            cx.subscribe(&files, |this, _, event, cx| {
                if let ListEvent::Confirm(ix) = *event
                    && ix.section == 0
                    && let Some(id) = this.selected_commit
                    && let Some(event) = this.commit_file_event(id, ix.row)
                {
                    cx.emit(event);
                }
            }),
            cx.subscribe(&worktrees, |this, _, event, cx| {
                if this.history.is_none() {
                    return;
                }
                if let ListEvent::Confirm(ix) = *event {
                    this.open_worktree(Some(ix), cx);
                }
                cx.notify();
            }),
        ];
        Self {
            tab: 0,
            log_split: cx.new(|_| ResizableState::default()),
            details_split: cx.new(|_| ResizableState::default()),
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

    pub fn load(&mut self, root: impl Into<PathBuf>, window: &Window, cx: &mut Context<Self>) {
        let root = root.into();
        if self.root.as_ref() != Some(&root) {
            self.root = Some(root.clone());
            self.history = None;
            self.selected_ref = None;
            self.reset_details(None);
        }
        self.history_error = None;
        self.history_generation += 1;
        let generation = self.history_generation;
        let read = cx.background_spawn(async move { Worktree::discover(&root)?.history() });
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
        let all_refs = SharedString::new_static(i18n::all_refs());
        let refs = std::iter::once(Row::new("all-refs", None, all_refs))
            .chain(history.refs().iter().map(Row::reference));
        let worktrees = history.worktrees().iter().map(Row::worktree);
        self.refs.update(cx, |list, _| {
            *list.delegate_mut() = DockList::new(refs, i18n::no_matching_refs())
        });
        self.commits.update(cx, |list, _| *list.delegate_mut() = DockList::commits(&history));
        self.worktrees.update(cx, |list, cx| {
            let previous = if same_root {
                list.selected_index().and_then(|ix| list.delegate().row(ix)).map(Row::value)
            } else {
                None
            };
            let delegate = DockList::new(worktrees, i18n::no_worktrees());
            let ix = previous
                .and_then(|path| delegate.index_of(path))
                .or_else(|| self.root.as_deref().and_then(|path| delegate.index_of(path)))
                .or_else(|| delegate.first_index());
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
            delegate.filter(|row| row.matches_query(&query), i18n::no_matching_refs());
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
            i18n::no_matching_commits()
        } else if tip.is_some() {
            i18n::no_loaded_commits()
        } else {
            i18n::no_commits_yet()
        };
        let selected = self.commits.update(cx, |list, cx| {
            let delegate = list.delegate_mut();
            delegate.filter_commits(
                history.commits(),
                |row| {
                    reachable.as_ref().is_none_or(|ids| ids.contains(row.value()))
                        && row.matches_query(&query)
                },
                empty,
            );
            let ix = self
                .selected_commit
                .and_then(|id| delegate.index_of(&id))
                .or_else(|| tip.and_then(|id| delegate.index_of(&id)))
                .or_else(|| delegate.first_index());
            let id = ix.and_then(|ix| delegate.row(ix)).map(|row| *row.value());
            select_index(list, ix, window, cx);
            id
        });
        self.select_commit(selected, window, cx);
        cx.notify();
    }

    fn reset_details(&mut self, id: Option<Oid>) {
        self.selected_commit = id;
        self.detail_task = None;
        self.detail_generation += 1;
        self.details = Details::default();
    }

    fn select_commit(&mut self, id: Option<Oid>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_commit == id && !matches!(self.details, Details::Failed(_)) {
            return;
        }
        self.reset_details(id);
        self.files.update(cx, |list, cx| {
            *list.delegate_mut() = FileList::default();
            select_index(list, None, window, cx);
        });
        if let (Some(id), Some(root)) = (id, self.root.clone()) {
            self.details = Details::loading();
            let generation = self.detail_generation;
            let read =
                cx.background_spawn(async move { Worktree::discover(&root)?.commit_details(id) });
            self.detail_task = Some(cx.spawn_in(window, async move |this, cx| {
                let result = read.await;
                let _ = this.update_in(cx, |this, _, cx| {
                    if this.detail_generation != generation {
                        return;
                    }
                    this.detail_task = None;
                    this.details = match result {
                        Ok(details) => {
                            let details = Rc::new(details);
                            this.files.update(cx, |list, cx| {
                                *list.delegate_mut() = FileList::from_commit(Rc::clone(&details));
                                cx.notify();
                            });
                            Details::ready(details)
                        },
                        Err(error) => Details::failed(&error),
                    };
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    fn selected_details(&self, id: Oid) -> Option<&CommitDetails> {
        match &self.details {
            Details::Ready(details) if self.selected_commit == Some(id) => Some(details),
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

    pub fn select_file_at(
        &mut self,
        id: Oid,
        position: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(event) = self.commit_file_event(id, position) else { return };
        self.files.update(cx, |list, cx| {
            list.set_selected_index(Some(IndexPath::new(position)), window, cx);
            list.scroll_to_selected_item(window, cx);
            cx.notify();
        });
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
            .accessibility_label(label)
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
            .on_click(cx.listener(move |this, _, _, cx| {
                this.tab = ix;
                cx.notify();
            }))
    }

    fn worktree_at<'app>(&self, ix: Option<IndexPath>, cx: &'app App) -> Option<&'app Path> {
        self.history.as_ref()?;
        let list = self.worktrees.read(cx);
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
        let body = if self.history.is_some() {
            if self.tab == 0 {
                self.render_log(window, cx)
            } else {
                render_worktrees(self, window, cx)
            }
        } else if self.history_task.is_some() {
            file_list_note(SharedString::new_static(i18n::reading_history()), cx)
        } else if self.history_error.is_some() {
            div()
        } else {
            file_list_note(SharedString::new_static(i18n::open_history_hint()), cx)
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
                    .children((self.history.is_some() && self.history_task.is_some()).then(|| {
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(i18n::refreshing())
                    })),
            )
            .children(self.history_error.as_ref().map(|error| {
                file_list_note(i18n::couldnt_read_history(error), cx).text_color(cx.theme().danger)
            }))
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
