use std::path::PathBuf;

use gpui_kit::base::ScrollbarHandle as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, h_flex};
use gpui_kit::{
    AppContext as _, Context, Div, InteractiveElement as _, ParentElement as _, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};

use crate::i18n;
use crate::repository::{CommitEntry, History, RefEntry, RepositoryError, Worktree};
use crate::workspace::history::rows::{DockList, Row, select_index};
use crate::workspace::history::{HistoryView, ancestors, messages};

#[derive(Default)]
pub enum Paging {
    #[default]
    Idle,
    Refreshing,
    Available,
    Loading,
    Exhausted,
    RefreshFailed(String),
    PageFailed(String),
}

impl Paging {
    fn ready(has_more: bool) -> Self {
        if has_more { Self::Available } else { Self::Exhausted }
    }

    fn refresh_failed(error: RepositoryError) -> Self {
        Self::RefreshFailed(error.to_string())
    }

    fn page_failed(error: RepositoryError) -> Self {
        Self::PageFailed(error.to_string())
    }
}

pub enum CommitUpdate {
    Filter,
    Install,
    Replace,
    Append(usize),
}

impl CommitUpdate {
    fn append(start: usize) -> Self {
        Self::Append(start)
    }
}

impl HistoryView {
    pub fn start_history(
        &mut self,
        root: impl Into<PathBuf>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let root = root.into();
        self.history_generation += 1;
        let generation = self.history_generation;
        let depth = self.history_commits.len();
        let selected = self.selected_commit;
        self.history_task = None;
        self.history = None;
        self.paging = Paging::Refreshing;
        self.sync_prefetch(cx);
        let open = cx.background_spawn(async move { Worktree::open(root) });
        self.history_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = async {
                let mut history = open.await?.commit_history().await?;
                let (mut commits, mut has_more) = history.next_page().await?;
                while has_more && commits.len() < depth {
                    let (page, more) = history.next_page().await?;
                    commits.extend(page);
                    has_more = more;
                }
                if has_more
                    && selected.is_some_and(|id| !commits.iter().any(|entry| entry.id() == id))
                {
                    let (page, more) = history.next_page().await?;
                    commits.extend(page);
                    has_more = more;
                }
                Ok((history, commits, has_more))
            }
            .await;
            let _ = this.update_in(cx, |view, window, cx| {
                if generation != view.history_generation {
                    return;
                }
                view.history_task = None;
                match result {
                    Ok((history, commits, has_more)) => {
                        view.install_history(history, commits, has_more, window, cx);
                    },
                    Err(error) => view.paging = Paging::refresh_failed(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn install_history(
        &mut self,
        history: History,
        commits: Vec<CommitEntry>,
        has_more: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let update =
            if self.history_refs.is_some() { CommitUpdate::Replace } else { CommitUpdate::Install };
        if matches!(update, CommitUpdate::Install) {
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
        let refs = std::iter::once(Row::new("all-refs", None, i18n::all_refs()))
            .chain(history.refs().iter().map(Row::reference));
        self.refs.update(cx, |list, _| {
            *list.delegate_mut() = DockList::new(refs, i18n::no_matching_refs());
        });
        self.history_refs = Some(history.refs().to_vec());
        self.history_commits = commits;
        self.history = has_more.then_some(history);
        self.paging = Paging::ready(has_more);
        self.filter_refs(window, cx);
        self.update_commits(update, window, cx);
    }

    pub fn prefetch(&mut self, generation: u64, window: &Window, cx: &mut Context<Self>) {
        if generation == self.history_generation && self.is_prefetch_enabled(cx) {
            self.load_older(window, cx);
        }
    }

    pub fn sync_prefetch(&self, cx: &mut Context<Self>) {
        let prefetch =
            self.is_prefetch_enabled(cx).then(|| (cx.weak_entity(), self.history_generation));
        self.commits.update(cx, |list, cx| {
            list.delegate_mut().set_prefetch(prefetch);
            cx.notify();
        });
    }

    fn is_prefetch_enabled(&self, cx: &Context<Self>) -> bool {
        self.tab == 0
            && matches!(self.paging, Paging::Available)
            && self.selected_ref.is_none()
            && self.commit_search.read(cx).value().trim().is_empty()
    }

    fn load_older(&mut self, window: &Window, cx: &mut Context<Self>) {
        match self.paging {
            Paging::RefreshFailed(_) => {
                if let Some(root) = self.root.clone() {
                    self.start_history(root, window, cx);
                }
                return;
            },
            Paging::Available | Paging::PageFailed(_) => {},
            _ => return,
        }
        let Some(mut history) = self.history.take() else { return };
        if !history.is_resumable() {
            if let Some(root) = self.root.clone() {
                self.start_history(root, window, cx);
            }
            return;
        }
        self.paging = Paging::Loading;
        self.sync_prefetch(cx);
        let generation = self.history_generation;
        self.history_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = history.next_page().await;
            let _ = this.update_in(cx, |view, window, cx| {
                if view.history_generation != generation {
                    return;
                }
                view.history_task = None;
                match result {
                    Ok((page, has_more)) => {
                        let start = view.history_commits.len();
                        view.history_commits.extend(page);
                        view.history = has_more.then_some(history);
                        view.paging = Paging::ready(has_more);
                        view.update_commits(CommitUpdate::append(start), window, cx);
                    },
                    Err(error) => {
                        view.history = Some(history);
                        view.paging = Paging::page_failed(error);
                    },
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn update_commits(
        &mut self,
        update: CommitUpdate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(refs) = &self.history_refs else { return };
        let query = self.commit_search.read(cx).value().trim().to_lowercase();
        let tip = self
            .selected_ref
            .as_ref()
            .and_then(|key| refs.iter().find(|entry| key.matches(entry)).map(RefEntry::id));
        let reachable = tip.map(|id| ancestors(&self.history_commits, id));
        let exhausted = matches!(self.paging, Paging::Exhausted);
        let empty = if !exhausted {
            if tip.is_some() && query.is_empty() {
                i18n::no_loaded_commits()
            } else {
                messages::no_loaded_matches()
            }
        } else if !query.is_empty() || tip.is_some() {
            i18n::no_matching_commits()
        } else {
            i18n::no_commits_yet()
        };
        let keep_scroll = matches!(update, CommitUpdate::Replace | CommitUpdate::Append(_));
        let selected = self.commits.update(cx, |list, cx| {
            let previous_first = list.delegate().first_index().is_some();
            let anchor = matches!(update, CommitUpdate::Replace)
                .then(|| {
                    let scroll = list.scroll_handle();
                    let count = list.delegate().visible_count();
                    let height = f32::from(scroll.content_size().height);
                    if count == 0 || height <= 0. {
                        return None;
                    }
                    let ix = (-f32::from(scroll.offset().y) * count as f32 / height) as usize;
                    list.delegate().row(IndexPath::new(ix)).map(|row| (*row.value(), ix))
                })
                .flatten();
            let delegate = list.delegate_mut();
            match update {
                CommitUpdate::Install | CommitUpdate::Replace => {
                    *delegate = DockList::new([], empty);
                    delegate.append_commits(&self.history_commits, refs);
                },
                CommitUpdate::Append(start) => {
                    delegate.append_commits(&self.history_commits[start..], refs);
                },
                CommitUpdate::Filter => {},
            }
            if exhausted && !matches!(update, CommitUpdate::Filter) {
                delegate.finish_graph(&self.history_commits);
            }
            if reachable.is_none() && query.is_empty() {
                delegate.show_all_commits(empty);
            } else {
                delegate.filter_commits(
                    &self.history_commits,
                    |row| {
                        reachable.as_ref().is_none_or(|ids| ids.contains(row.value()))
                            && row.matches_query(query.as_str())
                    },
                    empty,
                );
            }
            let ix = self.selected_commit.and_then(|id| delegate.index_of(&id)).or_else(|| {
                if matches!(update, CommitUpdate::Append(_)) && previous_first {
                    return None;
                }
                tip.and_then(|id| delegate.index_of(&id)).or_else(|| delegate.first_index())
            });
            let id = ix.and_then(|ix| delegate.row(ix)).map(|row| *row.value());
            let anchor = anchor
                .and_then(|(id, old_ix)| delegate.index_of(&id).filter(|ix| ix.row != old_ix));
            if keep_scroll && previous_first {
                list.set_selected_index(ix, window, cx);
                if let Some(anchor) = anchor {
                    list.scroll_to_item(anchor, ScrollStrategy::Top, window, cx);
                }
            } else {
                select_index(list, ix, window, cx);
            }
            id
        });
        self.sync_prefetch(cx);
        if self.selected_commit != selected {
            self.select_commit(selected, window, cx);
        }
        cx.notify();
    }

    pub fn render_paging(&self, cx: &Context<Self>) -> Div {
        let (label, disabled, error) = match &self.paging {
            Paging::Available => (messages::load_older(), false, None),
            Paging::Loading => (messages::reading_older(), true, None),
            Paging::RefreshFailed(error) => {
                (messages::retry(), false, Some(i18n::couldnt_read_history(error)))
            },
            Paging::PageFailed(error) => {
                let label = if self.history.as_ref().is_some_and(History::is_resumable) {
                    messages::retry()
                } else {
                    i18n::refresh()
                };
                (label, false, Some(messages::couldnt_read_older(error.as_str())))
            },
            _ => return div(),
        };
        h_flex()
            .min_w_0()
            .flex_shrink_0()
            .gap_2()
            .px_3()
            .py_0p5()
            .border_t_1()
            .border_color(cx.theme().border)
            .children(error.map(|error| {
                div()
                    .id("history-page-error")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(error.clone())
                    .tooltip(move |window, cx| Tooltip::new(error.clone()).build(window, cx))
            }))
            .child(
                Button::new("history-load-older")
                    .small()
                    .ghost()
                    .label(label)
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, window, cx| this.load_older(window, cx))),
            )
    }
}
