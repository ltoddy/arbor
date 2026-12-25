use std::path::PathBuf;

use gpui_kit::{AppContext as _, Context, Task, Window};

use crate::i18n;
use crate::repository::{RepositoryError, Worktree, WorktreeEntry};
use crate::workspace::history::HistoryView;
use crate::workspace::history::rows::{DockList, Row, Rows, select_index};

pub struct Worktrees {
    rows: Rows<PathBuf>,
    has_entries: bool,
    generation: u64,
    stale: bool,
    task: Option<Task<()>>,
    error: Option<String>,
}

impl Worktrees {
    pub fn new(rows: Rows<PathBuf>) -> Self {
        Self { rows, has_entries: false, generation: 0, stale: true, task: None, error: None }
    }

    pub fn invalidate(&mut self, changed_root: bool) {
        self.generation += 1;
        self.task = None;
        self.stale = true;
        self.error = None;
        self.has_entries &= !changed_root;
    }

    pub fn rows(&self) -> &Rows<PathBuf> {
        &self.rows
    }

    pub fn has_entries(&self) -> bool {
        self.has_entries
    }

    pub fn is_loading(&self) -> bool {
        self.task.is_some()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

impl HistoryView {
    pub fn load_worktrees(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.tab != 1 || !self.worktrees.stale || self.worktrees.is_loading() {
            return;
        }
        let Some(root) = self.root.clone() else { return };
        let generation = self.worktrees.generation;
        self.worktrees.error = None;
        let read = cx.background_spawn(async move { Worktree::open(root)?.worktrees() });
        self.worktrees.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |view, window, cx| {
                if view.worktrees.generation != generation {
                    return;
                }
                view.install_worktrees(result, window, cx);
            });
        }));
        cx.notify();
    }

    fn install_worktrees(
        &mut self,
        result: Result<Vec<WorktreeEntry>, RepositoryError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.worktrees.task = None;
        match result {
            Ok(entries) => {
                self.worktrees.rows.update(cx, |list, cx| {
                    let previous = self
                        .worktrees
                        .has_entries
                        .then(|| {
                            list.selected_index()
                                .and_then(|ix| list.delegate().row(ix))
                                .map(Row::value)
                        })
                        .flatten();
                    let delegate =
                        DockList::new(entries.iter().map(Row::worktree), i18n::no_worktrees());
                    let ix = previous
                        .and_then(|path| delegate.index_of(path))
                        .or_else(|| self.root.as_deref().and_then(|root| delegate.index_of(root)))
                        .or_else(|| delegate.first_index());
                    *list.delegate_mut() = delegate;
                    if self.worktrees.has_entries {
                        list.set_selected_index(ix, window, cx);
                        cx.notify();
                    } else {
                        select_index(list, ix, window, cx);
                    }
                });
                self.worktrees.has_entries = true;
                self.worktrees.stale = false;
            },
            Err(error) => self.worktrees.error = Some(error.to_string()),
        }
        cx.notify();
    }
}
