use std::path::PathBuf;
use std::rc::Rc;

use git2::Oid;
use gpui_kit::component::diff::{DiffFile, DiffMode, DiffState};
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::component::list::{ListEvent, ListState};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, PathPromptOptions, Render, Styled as _, Subscription, Task,
    Window, div,
};

use crate::changes::actions::{OpenRepository, RefreshChanges};
use crate::changes::commit_panel::CommitPanel;
use crate::changes::file_list::FileList;
use crate::changes::history::{HistoryEvent, HistoryView};
use crate::changes::state::PatchStatus;
use crate::i18n;
use crate::repository::{CommitFile, FileChange, RepositoryError, RepositorySnapshot};
use crate::settings::{self, OpenSettings};

pub struct ChangesView {
    pub repository: Option<Rc<RepositorySnapshot>>,
    pub selected: Option<FileChange>,
    pub historical_diff: Option<(Oid, CommitFile)>,
    history: Entity<HistoryView>,
    pub show_history: bool,
    pub commit_panel: CommitPanel,
    _history_subscription: Subscription,
    _message_subscription: Subscription,
    pub files: Entity<ListState<FileList>>,
    pub diff: Entity<DiffState>,
    focus: FocusHandle,
    _list_subscription: Subscription,
    _appearance_subscription: Subscription,
    _picker_task: Option<Task<()>>,
    _repository_task: Option<Task<()>>,
    _patch_task: Option<Task<()>>,
    pub choosing: bool,
    pub loading_repository: bool,
    repository_error: Option<String>,
    pub patch_status: PatchStatus,
}

impl ChangesView {
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let files = cx.new(|cx| ListState::new(FileList::default(), window, cx).searchable(false));
        let _ = files.read(cx).focus_handle(cx).tab_stop(true);
        let diff = cx.new(|cx| DiffState::new([], cx).with_mode(DiffMode::Split));
        let history = cx.new(|cx| HistoryView::new(window, cx));
        let history_subscription =
            cx.subscribe_in(&history, window, |this, _, event, window, cx| match event {
                HistoryEvent::OpenWorktree(path) if !this.repository_busy() => {
                    this.load_repository(path.clone(), window, cx);
                },
                HistoryEvent::OpenDiff(id, file) => this.select_commit_file(*id, file.clone(), cx),
                HistoryEvent::OpenWorktree(_) => {},
            });
        let message =
            cx.new(|cx| TextareaState::new(window, cx).placeholder(i18n::commit_message()));
        let message_subscription = cx.subscribe(&message, |_, _, _: &InputEvent, cx| cx.notify());
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let subscription =
            cx.subscribe_in(&files, window, |this, list, event, window, cx| match *event {
                ListEvent::Select(ix) | ListEvent::Confirm(ix) => {
                    if let Some(file) = list.read(cx).delegate().file(ix) {
                        this.select_file(file.clone(), cx);
                    }
                },
                ListEvent::Cancel => {
                    if let Some(ix) =
                        list.read(cx).delegate().initial_selection(this.selected.as_ref())
                    {
                        list.update(cx, |list, cx| {
                            list.set_selected_index(Some(ix), window, cx);
                            cx.notify();
                        });
                    }
                },
            });
        let mut view = Self {
            repository: None,
            selected: None,
            historical_diff: None,
            history,
            show_history: true,
            commit_panel: CommitPanel::new(message),
            _history_subscription: history_subscription,
            _message_subscription: message_subscription,
            files,
            diff,
            focus,
            _list_subscription: subscription,
            _appearance_subscription: window.observe_window_appearance(|window, cx| {
                settings::sync_appearance(window.appearance(), cx);
            }),
            _picker_task: None,
            _repository_task: None,
            _patch_task: None,
            choosing: false,
            loading_repository: false,
            repository_error: None,
            patch_status: PatchStatus::default(),
        };
        if let Some(path) = path {
            view.load_repository(path, window, cx);
        }
        view
    }

    pub fn choose_repository(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.repository_busy() {
            return;
        }
        self.choosing = true;
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(i18n::open_repository_prompt().into()),
        });
        self._picker_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.choosing = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.load_repository(path, window, cx);
                        }
                    },
                    Ok(Ok(None)) => {},
                    Ok(Err(error)) => this.repository_error = Some(error.to_string()),
                    Err(_) => this.repository_error = Some(i18n::folder_picker_closed().to_owned()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn refresh(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.repository_busy()
            && let Some(repository) = &self.repository
        {
            self.load_repository(repository.root().to_owned(), window, cx);
        }
    }

    fn load_repository(&mut self, path: PathBuf, window: &Window, cx: &mut Context<Self>) {
        self.loading_repository = true;
        self.repository_error = None;
        let read = cx.background_spawn(async move { RepositorySnapshot::read(&path) });
        self._repository_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading_repository = false;
                match result {
                    Ok(repository) => this.install_repository(repository, window, cx),
                    Err(RepositoryError::NotRepository(path)) => {
                        let description = i18n::not_repository_description(&path);
                        window.open_alert_dialog(cx, move |dialog, _, _| {
                            dialog
                                .title(i18n::not_git_repository_title())
                                .description(description.clone())
                        });
                    },
                    Err(RepositoryError::NoWorktree(path)) => {
                        let description = i18n::no_worktree_description(&path);
                        window.open_alert_dialog(cx, move |dialog, _, _| {
                            dialog.title(i18n::no_worktree_title()).description(description.clone())
                        });
                    },
                    Err(error) => this.repository_error = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn install_repository(
        &mut self,
        repository: RepositorySnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same_repository =
            self.repository.as_ref().is_some_and(|previous| previous.root() == repository.root());
        if !same_repository {
            self.reset_commit_panel(window, cx);
        }
        let history_root = repository.root().to_owned();
        self.history.update(cx, |history, cx| history.load(history_root, window, cx));
        let repository = Rc::new(repository);
        let delegate = FileList::new(Rc::clone(&repository), cx.weak_entity());
        let previous = if same_repository { self.selected.as_ref() } else { None };
        let index = delegate.initial_selection(previous);
        let selected = index.and_then(|ix| delegate.file(ix)).cloned();
        self.files.update(cx, |list, cx| {
            *list.delegate_mut() = delegate;
            list.set_selected_index(index, window, cx);
            list.scroll_to_selected_item(window, cx);
            cx.notify();
        });
        self.repository = Some(repository);
        if same_repository && self.historical_diff.is_some() {
            self.selected = selected;
            return;
        }
        self.historical_diff = None;
        self.selected = None;
        self._patch_task = None;
        self.patch_status = PatchStatus::default();
        if let Some(file) = selected {
            self.select_file(file, cx);
        } else {
            self.diff.update(cx, |state, cx| state.set_files([], cx));
        }
    }

    fn select_file(&mut self, file: FileChange, cx: &mut Context<Self>) {
        if self.historical_diff.is_none() && self.selected.as_ref() == Some(&file) {
            return;
        }
        let Some(repository) = &self.repository else { return };
        self.historical_diff = None;
        self.selected = Some(file.clone());
        let root = repository.root().to_owned();
        let read = cx.background_spawn(async move { file.read_diff(&root) });
        self.load_patch(read, cx);
    }

    fn select_commit_file(&mut self, id: Oid, file: CommitFile, cx: &mut Context<Self>) {
        let Some(repository) = &self.repository else { return };
        let root = repository.root().to_owned();
        self.historical_diff = Some((id, file.clone()));
        let read = cx.background_spawn(async move { file.read_diff(&root, id) });
        self.load_patch(read, cx);
    }

    fn load_patch(
        &mut self,
        read: Task<Result<Vec<DiffFile>, RepositoryError>>,
        cx: &mut Context<Self>,
    ) {
        self.patch_status = PatchStatus::Loading;
        self._patch_task = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                this.patch_status = match result {
                    Ok(files) if !files.is_empty() => {
                        this.diff.update(cx, |state, cx| state.set_files(files, cx));
                        PatchStatus::Ready
                    },
                    Ok(_) => PatchStatus::Unavailable,
                    Err(error) => PatchStatus::error(error),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn file_position(&self, cx: &App) -> Option<(usize, usize)> {
        if let Some((id, file)) = &self.historical_diff {
            return self.history.read(cx).file_position(*id, file);
        }
        self.files.read(cx).delegate().file_position(self.selected.as_ref()?)
    }

    pub fn select_file_at(&mut self, position: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, _)) = &self.historical_diff {
            let id = *id;
            self.history.update(cx, |history, cx| history.select_file_at(id, position, window, cx));
            return;
        }
        let file = self.files.update(cx, |list, cx| {
            let ix = list.delegate().index_at(position);
            let file = list.delegate().file(ix).cloned()?;
            list.set_selected_index(Some(ix), window, cx);
            list.scroll_to_selected_item(window, cx);
            cx.notify();
            Some(file)
        });
        if let Some(file) = file {
            self.select_file(file, cx);
        }
    }
}

impl Render for ChangesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unit = window.rem_size();
        let available_height = window.viewport_size().height;
        let history_height = (available_height * 0.32).max(unit * 9.);
        let diff = div().size_full().min_h_0().min_w_0().child(self.diff_panel(cx));
        let editor = if self.show_history {
            v_resizable("diff-and-git-dock")
                .child(resizable_panel().size_range(unit * 10. ..gpui_kit::Pixels::MAX).child(diff))
                .child(
                    resizable_panel()
                        .size(history_height)
                        .size_range(unit * 8. ..gpui_kit::Pixels::MAX)
                        .fixed()
                        .child(self.history.clone()),
                )
                .into_any_element()
        } else {
            diff.into_any_element()
        };
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &OpenRepository, window, cx| {
                this.choose_repository(window, cx)
            }))
            .on_action(cx.listener(|this, _: &RefreshChanges, window, cx| this.refresh(window, cx)))
            .on_action(|_: &OpenSettings, window, cx| settings::open(window, cx))
            .child(self.toolbar(cx))
            .children(self.repository_error.as_ref().map(|error| {
                div()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(error.clone())
            }))
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("commit-and-editor")
                        .child(
                            resizable_panel()
                                .size(unit * 20.)
                                .size_range(unit * 15. ..unit * 30.)
                                .fixed()
                                .child(self.sidebar(cx)),
                        )
                        .child(
                            resizable_panel()
                                .size_range(unit * 25. ..gpui_kit::Pixels::MAX)
                                .child(editor),
                        ),
                ),
            )
    }
}
