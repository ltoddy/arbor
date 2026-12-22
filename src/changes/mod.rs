mod commit_panel;
mod file_list;
mod history;

use std::path::PathBuf;
use std::rc::Rc;

use git2::Oid;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::diff::{
    Diff, DiffChangeIndicator, DiffFile, DiffHoverHighlight, DiffHunkSeparator, DiffMode, DiffState,
};
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::component::list::{List, ListEvent, ListState};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
};

use self::commit_panel::CommitPanel;
use self::file_list::FileList;
use self::history::{HistoryEvent, HistoryView};
use crate::repository::{ChangeGroup, CommitFile, FileChange, RepositoryError, RepositorySnapshot};
use crate::settings::{self, OpenSettings};

gpui_kit::actions!(arbor, [OpenRepository, RefreshChanges]);

impl OpenRepository {
    pub fn new() -> Self {
        Self
    }
}

impl RefreshChanges {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Default)]
enum PatchStatus {
    #[default]
    Empty,
    Loading,
    Ready,
    Unavailable,
    Error(String),
}

impl PatchStatus {
    fn error(error: RepositoryError) -> Self {
        Self::Error(error.to_string())
    }
}

pub struct ChangesView {
    repository: Option<Rc<RepositorySnapshot>>,
    selected: Option<FileChange>,
    historical_diff: Option<(Oid, CommitFile)>,
    history: Entity<HistoryView>,
    show_history: bool,
    commit_panel: CommitPanel,
    _history_subscription: Subscription,
    _message_subscription: Subscription,
    files: Entity<ListState<FileList>>,
    diff: Entity<DiffState>,
    focus: FocusHandle,
    _list_subscription: Subscription,
    _appearance_subscription: Subscription,
    _picker_task: Option<Task<()>>,
    _repository_task: Option<Task<()>>,
    _patch_task: Option<Task<()>>,
    choosing: bool,
    loading_repository: bool,
    repository_error: Option<String>,
    patch_status: PatchStatus,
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
        let message = cx.new(|cx| TextareaState::new(window, cx).placeholder("Commit message"));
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

    fn choose_repository(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.repository_busy() {
            return;
        }
        self.choosing = true;
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open repository".into()),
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
                    Err(_) => {
                        this.repository_error =
                            Some("The folder picker closed unexpectedly.".into())
                    },
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn refresh(&mut self, window: &Window, cx: &mut Context<Self>) {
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
                        let description = format!(
                            "“{}” is not in a Git repository. Choose a folder in a Git working tree.",
                            path.display(),
                        );
                        window.open_alert_dialog(cx, move |dialog, _, _| {
                            dialog.title("Not a Git repository").description(description.clone())
                        });
                    },
                    Err(RepositoryError::NoWorktree(path)) => {
                        let description = format!(
                            "“{}” has no Git working tree. Choose a repository with a working tree.",
                            path.display(),
                        );
                        window.open_alert_dialog(cx, move |dialog, _, _| {
                            dialog.title("No Git working tree").description(description.clone())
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

    fn toolbar(&self, cx: &Context<Self>) -> Div {
        let busy = self.repository_busy();
        let mut bar = h_flex()
            .flex_shrink_0()
            .min_w_0()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("open-repository")
                    .small()
                    .label("Open repository…")
                    .disabled(busy)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.choose_repository(window, cx)),
                    ),
            );
        if let Some(repository) = &self.repository {
            let path = SharedString::from(repository.root().display().to_string());
            let name = repository
                .root()
                .file_name()
                .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned().into());
            bar = bar.child(
                h_flex()
                    .id("repository-name")
                    .min_w_0()
                    .gap_2()
                    .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
                    .child(div().min_w_0().truncate().font_semibold().text_sm().child(name))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(repository.branch().to_owned()),
                    ),
            );
        }
        bar.child(div().flex_1())
            .children(self.loading_repository.then(Spinner::new))
            .child(
                Button::new("refresh-changes")
                    .small()
                    .ghost()
                    .label("Refresh")
                    .disabled(busy || self.repository.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.refresh(window, cx))),
            )
            .child(
                Button::new("toggle-history")
                    .small()
                    .ghost()
                    .label(if self.show_history { "Hide Git log" } else { "Show Git log" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_history = !this.show_history;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("open-settings")
                    .small()
                    .ghost()
                    .label("Settings…")
                    .on_click(|_, window, cx| settings::open(window, cx)),
            )
    }

    fn sidebar(&self, cx: &Context<Self>) -> Div {
        let count = self.repository.as_ref().map_or(0, |repo| repo.changes().len());
        let sidebar = v_flex()
            .size_full()
            .min_h_0()
            .flex_shrink_0()
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().sidebar_foreground)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().font_semibold().text_sm().child("Commit"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{count} changes")),
                    ),
            );
        let files = if count == 0 {
            div().flex_1().min_h_0().child(
                div().px_3().py_2().text_sm().text_color(cx.theme().muted_foreground).child(
                    if self.repository.is_some() {
                        "No changed files"
                    } else {
                        "No repository open"
                    },
                ),
            )
        } else {
            div().flex_1().min_h_0().child(List::new(&self.files).small())
        };
        sidebar.child(files).child(self.commit_controls(cx))
    }

    fn file_position(&self, cx: &App) -> Option<(usize, usize)> {
        if let Some((id, file)) = &self.historical_diff {
            return self.history.read(cx).file_position(*id, file);
        }
        self.files.read(cx).delegate().file_position(self.selected.as_ref()?)
    }

    fn select_file_at(&mut self, position: usize, window: &mut Window, cx: &mut Context<Self>) {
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

    fn diff_title(&self, path: SharedString, cx: &Context<Self>) -> Div {
        let source = if self.historical_diff.is_some() { "Commit" } else { "Changes" };
        h_flex()
            .flex_shrink_0()
            .min_w_0()
            .gap_2()
            .px_3()
            .py_1()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(source),
            )
            .child(
                div()
                    .id("diff-path")
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_start()
                    .font_semibold()
                    .text_sm()
                    .child(path.clone())
                    .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx)),
            )
    }

    fn diff_toolbar(&self, cx: &Context<Self>) -> Div {
        let file_position = self.file_position(cx);
        let state = self.diff.read(cx);
        let mode = state.mode();
        let navigable = matches!(self.patch_status, PatchStatus::Ready)
            && state.files().iter().any(|file| file.additions() > 0 || file.deletions() > 0);
        let differences =
            state.files().iter().map(|file| file.additions() + file.deletions()).sum::<usize>();
        let controls = ButtonGroup::new("diff-mode")
            .small()
            .child(Button::new("split").label("Split").selected(mode == DiffMode::Split))
            .child(Button::new("unified").label("Unified").selected(mode == DiffMode::Unified))
            .on_click(cx.listener(|this, selected: &Vec<usize>, _, cx| {
                let mode = if selected.contains(&0) { DiffMode::Split } else { DiffMode::Unified };
                this.diff.update(cx, |diff, cx| diff.set_mode(mode, cx));
                cx.notify();
            }));
        h_flex()
            .min_w_0()
            .flex_shrink_0()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("previous-change")
                    .small()
                    .ghost()
                    .label("Previous")
                    .tooltip("Previous change")
                    .disabled(!navigable)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff.update(cx, DiffState::previous_change)
                    })),
            )
            .child(
                Button::new("next-change")
                    .small()
                    .ghost()
                    .label("Next")
                    .tooltip("Next change")
                    .disabled(!navigable)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.diff.update(cx, DiffState::next_change)),
                    ),
            )
            .children(file_position.map(|(position, total)| {
                let previous = position.checked_sub(1);
                let next = (position + 1 < total).then_some(position + 1);
                h_flex()
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .pl_2()
                    .child(
                        Button::new("previous-file")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronLeft)
                            .accessibility_label("Previous file")
                            .tooltip("Previous file")
                            .disabled(previous.is_none())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(position) = previous {
                                    this.select_file_at(position, window, cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("{}/{total} files", position + 1)),
                    )
                    .child(
                        Button::new("next-file")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronRight)
                            .accessibility_label("Next file")
                            .tooltip("Next file")
                            .disabled(next.is_none())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(position) = next {
                                    this.select_file_at(position, window, cx);
                                }
                            })),
                    )
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .children(navigable.then(|| format!("{differences} changed lines"))),
            )
            .child(controls)
    }

    fn versions(&self, original: SharedString, modified: SharedString, cx: &App) -> Div {
        let row = h_flex()
            .items_stretch()
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .border_b_1()
            .border_color(cx.theme().border);
        if self.diff.read(cx).mode() == DiffMode::Split {
            row.child(
                div()
                    .w_1_2()
                    .px_3()
                    .py_1()
                    .border_r_1()
                    .border_color(cx.theme().border)
                    .child(original),
            )
            .child(div().w_1_2().px_3().py_1().child(modified))
        } else {
            row.child(div().px_3().py_1().child(format!("{original} → {modified}")))
        }
    }

    fn diff_panel(&self, cx: &Context<Self>) -> Div {
        let panel = v_flex().size_full().min_w_0().min_h_0();
        let selection = if let Some((id, file)) = &self.historical_diff {
            Some((
                diff_path(file.path(), file.previous_path()),
                "Parent".into(),
                format!("Commit {:.8}", id.to_string()).into(),
            ))
        } else {
            self.selected.as_ref().map(|file| {
                let (original, modified) = match file.group() {
                    ChangeGroup::Staged => ("HEAD", "Staging area"),
                    ChangeGroup::Unstaged => ("Staging area", "Working tree"),
                };
                (diff_path(file.path(), file.previous_path()), original.into(), modified.into())
            })
        };
        let Some((path, original, modified)) = selection else {
            let (title, message) = if self.loading_repository {
                ("Reading repository", "")
            } else if self.repository.is_some() {
                (
                    "No changes to review",
                    "Changes will appear here after you edit a file and refresh.",
                )
            } else {
                (
                    "Open a Git repository",
                    "Choose a repository folder to review staged and unstaged changes.",
                )
            };
            return panel.child(message_panel(title, message, cx));
        };
        let body = match &self.patch_status {
            PatchStatus::Ready => {
                let text_patch = self
                    .diff
                    .read(cx)
                    .files()
                    .iter()
                    .any(|file: &DiffFile| file.additions() > 0 || file.deletions() > 0);
                Diff::new(&self.diff)
                    .size_full()
                    .header_visible(!text_patch)
                    .soft_wrap(settings::wrap_diff_lines(cx))
                    .hunk_separator(DiffHunkSeparator::LineInfo)
                    .change_indicator(DiffChangeIndicator::Signs)
                    .hover_highlight(DiffHoverHighlight::Line)
                    .into_any_element()
            },
            PatchStatus::Loading => message_panel("Reading changes", "", cx).into_any_element(),
            PatchStatus::Error(error) => {
                message_panel("Couldn’t show this diff", error.clone(), cx).into_any_element()
            },
            PatchStatus::Unavailable | PatchStatus::Empty => {
                message_panel("No textual diff", "Refresh if the file changed on disk.", cx)
                    .into_any_element()
            },
        };
        panel
            .child(self.diff_title(path, cx))
            .child(self.diff_toolbar(cx))
            .child(self.versions(original, modified, cx))
            .child(div().flex_1().min_w_0().min_h_0().child(body))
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

fn diff_path(path: &std::path::Path, previous: Option<&std::path::Path>) -> SharedString {
    match previous {
        Some(previous) => format!("{} → {}", previous.display(), path.display()).into(),
        None => path.display().to_string().into(),
    }
}

fn message_panel(title: &'static str, message: impl Into<SharedString>, cx: &App) -> Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .p_6()
        .text_center()
        .child(div().font_semibold().child(title))
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(message.into()))
}
