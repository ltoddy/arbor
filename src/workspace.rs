use std::path::{Path, PathBuf};
use std::rc::Rc;

use git2::{Delta, Oid};
use gpui_kit::component::button::Button;
use gpui_kit::component::diff::{DiffMode, DiffSide};
use gpui_kit::component::list::{List, ListEvent, ListState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::resizable::{ResizableState, h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
};

pub use self::actions::{OpenRepository, RefreshChanges, ToggleChangesSidebar, ToggleHistoryPanel};
use self::commit_panel::{CommitPanel, CommitPanelEvent};
use self::diff::{DiffChangeApplied, DiffTarget, DiffView};
use self::diff_panel::PatchStatus;
use self::file_list::{FileList, file_list_header, file_list_note};
use self::history::{HistoryEvent, HistoryView};
use self::labels::branch_label;
use crate::i18n;
use crate::repository::{
    BranchKind, ChangeGroup, CommandError, CommitFile, DiffAction, FileChange, FileDiff,
    GitWorktree, RepositoryError, RepositorySnapshot, RepositoryWatch, WatchChanges, Worktree,
};
use crate::settings::{self, OpenSettings};
use crate::theme::{self, PANEL_HALF_GAP};

mod actions;
mod commit_panel;
mod diff;
mod diff_panel;
mod file_list;
mod history;
mod labels;

type PatchReadResult = Result<FileDiff, RepositoryError>;

pub struct WorkspaceView {
    repository: Option<Rc<RepositorySnapshot>>,
    opening: Option<OpeningRepository>,
    selected: Option<FileChange>,
    historical_diff: Option<(Oid, CommitFile)>,
    history: Entity<HistoryView>,
    show_sidebar: bool,
    show_history: bool,
    sidebar_focus: FocusHandle,
    sidebar_split: Entity<ResizableState>,
    history_focus: FocusHandle,
    commit_panel: Entity<CommitPanel>,
    _history_subscription: Subscription,
    _commit_subscription: Subscription,
    files: Entity<ListState<FileList>>,
    diff_view: Entity<DiffView>,
    preferred_diff_mode: DiffMode,
    focus: FocusHandle,
    _list_subscription: Subscription,
    _diff_subscription: Subscription,
    _diff_observe: Subscription,
    _appearance_subscription: Subscription,
    picker_task: Option<Task<()>>,
    repository_read: Option<Task<()>>,
    watch_task: Option<Task<()>>,
    patch_task: Option<Task<()>>,
    patch_revision: u64,
    file_task: Option<Task<()>>,
    repository_error: Option<String>,
    patch_status: PatchStatus,
    advance_after_index: Option<FileChange>,
}

struct OpeningRepository {
    root: PathBuf,
    branch: BranchKind,
}

impl OpeningRepository {
    fn new(worktree: &Worktree) -> Result<Self, RepositoryError> {
        Ok(Self { root: worktree.root().to_owned(), branch: worktree.branch()? })
    }
}

#[derive(Clone, Copy)]
enum FileCommand {
    SetIncluded(ChangeGroup),
    Discard,
}

impl FileCommand {
    fn set_included(group: ChangeGroup) -> Self {
        Self::SetIncluded(group)
    }

    fn discard() -> Self {
        Self::Discard
    }

    fn execute(self, root: PathBuf, file: FileChange) -> Result<(), CommandError> {
        let git = GitWorktree::open(root)?;
        match self {
            Self::SetIncluded(group) => git.set_included(std::iter::once(&file), group),
            Self::Discard => git.discard_unstaged(&file),
        }
    }
}

impl WorkspaceView {
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let files = FileList::state(window, cx);
        let diff_view = cx.new(|cx| DiffView::new(window, cx));
        let preferred_diff_mode = diff_view.read(cx).mode(cx);
        let diff_subscription = cx.subscribe_in(
            &diff_view,
            window,
            |this, _, event: &DiffChangeApplied, window, cx| {
                if let Some(repository) = &this.repository
                    && repository.root() == event.root()
                {
                    if event.action() == DiffAction::Stage
                        && event.group() == ChangeGroup::Unstaged
                        && this.historical_diff.is_none()
                        && let Some(file) = &this.selected
                        && file.path() == event.path()
                        && file.group() == event.group()
                    {
                        this.advance_after_index = Some(file.clone());
                    }
                    this.refresh(window, cx);
                }
            },
        );
        let diff_observe = cx.observe(&diff_view, |_, _, cx| cx.notify());
        let history = cx.new(|cx| HistoryView::new(window, cx));
        let history_subscription =
            cx.subscribe_in(&history, window, |this, _, event, window, cx| match event {
                HistoryEvent::OpenWorktree(path) if !this.repository_busy(cx) => {
                    this.load_repository(path, window, cx);
                },
                HistoryEvent::OpenDiff(id, file) => {
                    this.select_commit_file(*id, file.clone(), window, cx)
                },
                HistoryEvent::OpenWorktree(_) => {},
            });
        let commit_panel = cx.new(|cx| CommitPanel::new(window, cx));
        let commit_subscription =
            cx.subscribe_in(&commit_panel, window, |this, _, event, window, cx| {
                if matches!(event, CommitPanelEvent::Finished) {
                    this.refresh(window, cx);
                }
                cx.notify();
            });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let subscription =
            cx.subscribe_in(&files, window, |this, list, event, window, cx| match *event {
                ListEvent::Select(ix) | ListEvent::Confirm(ix) => {
                    if let Some(file) = list.read(cx).delegate().file(ix) {
                        this.select_file(file.clone(), window, cx);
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
            opening: None,
            selected: None,
            historical_diff: None,
            history,
            show_sidebar: true,
            show_history: true,
            sidebar_focus: cx.focus_handle(),
            sidebar_split: cx.new(|_| ResizableState::default()),
            history_focus: cx.focus_handle(),
            commit_panel,
            _history_subscription: history_subscription,
            _commit_subscription: commit_subscription,
            files,
            diff_view,
            preferred_diff_mode,
            focus,
            _list_subscription: subscription,
            _diff_subscription: diff_subscription,
            _diff_observe: diff_observe,
            _appearance_subscription: window.observe_window_appearance(|window, cx| {
                settings::sync_appearance(window.appearance(), cx);
            }),
            picker_task: None,
            repository_read: None,
            watch_task: None,
            patch_task: None,
            patch_revision: 0,
            file_task: None,
            repository_error: None,
            patch_status: PatchStatus::default(),
            advance_after_index: None,
        };
        if let Some(path) = path {
            view.load_repository(path, window, cx);
        }
        view
    }

    pub fn repository_busy(&self, cx: &App) -> bool {
        self.workspace_busy() || self.commit_panel.read(cx).is_busy()
    }

    pub fn file_commands_busy(&self, cx: &App) -> bool {
        self.repository_busy(cx) || self.diff_view.read(cx).writes_busy()
    }

    fn workspace_busy(&self) -> bool {
        self.picker_task.is_some() || self.repository_read.is_some() || self.file_task.is_some()
    }

    fn show_repository_progress(&self) -> bool {
        self.repository_read.is_some()
    }

    fn opening_changes_status(&self) -> &'static str {
        if self.show_repository_progress() {
            i18n::reading_changes()
        } else {
            i18n::couldnt_read_changes()
        }
    }

    fn notify_workspace_changed(&self, cx: &mut Context<Self>) {
        self.commit_panel.update(cx, |panel, cx| panel.set_blocked(self.workspace_busy(), cx));
        self.diff_view.update(cx, |view, cx| view.set_writes_blocked(self.file_task.is_some(), cx));
        cx.notify();
    }

    pub fn set_included(
        &mut self,
        file: &FileChange,
        window: &Window,
        cx: &mut Context<Self>,
        advance: bool,
    ) {
        if self.file_commands_busy(cx) || !file.is_includable() {
            return;
        }
        let Some(repository) = &self.repository else { return };
        if !repository.changes().contains(file) {
            return;
        }
        let group = match file.group() {
            ChangeGroup::Staged => ChangeGroup::Unstaged,
            ChangeGroup::Unstaged => ChangeGroup::Staged,
        };
        self.advance_after_index = advance.then(|| file.clone());
        self.run_file_command(file.clone(), FileCommand::set_included(group), window, cx);
    }

    fn run_file_command(
        &mut self,
        file: FileChange,
        action: FileCommand,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repository) = &self.repository else { return };
        let root = repository.root().to_owned();
        let command = cx.background_spawn(async move { action.execute(root, file) });
        if matches!(action, FileCommand::SetIncluded(_)) {
            self.commit_panel.update(cx, |panel, cx| panel.show_error(None, cx));
        }
        self.file_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = command.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.file_task = None;
                let discard_error = match (action, result) {
                    (FileCommand::SetIncluded(_), Err(error)) => {
                        this.advance_after_index = None;
                        this.commit_panel
                            .update(cx, |panel, cx| panel.show_error(Some(error.to_string()), cx));
                        None
                    },
                    (_, result) => result.err(),
                };
                this.refresh(window, cx);
                if let Some(error) = discard_error {
                    window.push_notification(
                        Notification::error(error.to_string())
                            .title(i18n::discard_failed())
                            .autohide(false),
                        cx,
                    );
                }
            });
        }));
        self.notify_workspace_changed(cx);
    }

    pub fn choose_repository(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.repository_busy(cx) {
            return;
        }
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(i18n::open_repository_prompt().into()),
        });
        self.picker_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.picker_task = None;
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
                this.notify_workspace_changed(cx);
            });
        }));
        self.notify_workspace_changed(cx);
    }

    fn repository_identity(&self) -> Option<(&Path, &BranchKind)> {
        if let Some(opening) = &self.opening {
            Some((&opening.root, &opening.branch))
        } else {
            self.repository.as_ref().map(|repository| (repository.root(), repository.branch()))
        }
    }

    fn repository_root(&self) -> Option<&Path> {
        self.repository_identity().map(|(root, _)| root)
    }

    pub fn refresh(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.repository_busy(cx)
            && let Some(root) = self.repository_root()
        {
            self.load_repository(root.to_owned(), window, cx);
        }
    }

    fn load_repository(
        &mut self,
        path: impl Into<PathBuf>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.repository_error = None;
        let path = path.into();
        let watching = self.watch_task.as_ref().and(self.repository_root()).map(Path::to_owned);
        let discover = cx.background_spawn(async move {
            let worktree = Worktree::discover(&path)?;
            let opening = OpeningRepository::new(&worktree)?;
            Ok::<_, RepositoryError>((worktree, opening))
        });
        let executor = cx.background_executor().clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = match discover.await {
                Ok((worktree, opening)) => {
                    if this
                        .update_in(cx, |this, window, cx| {
                            this.begin_open_repository(opening, window, cx);
                        })
                        .is_err()
                    {
                        return;
                    }
                    cx.background_spawn(async move {
                        let watch = if watching.as_deref() != Some(worktree.root()) {
                            worktree.watch(executor).ok()
                        } else {
                            None
                        };
                        worktree.into_snapshot().map(|repository| (repository, watch))
                    })
                    .await
                },
                Err(error) => Err(error),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.repository_read = None;
                match result {
                    Ok((repository, watch)) => {
                        if let Some(watch) = watch {
                            this.watch_task = Some(Self::watch_repository(watch, window, cx));
                        }
                        this.install_repository(repository, None, window, cx);
                    },
                    Err(error) => {
                        this.advance_after_index = None;
                        this.show_repository_error(error, window, cx);
                    },
                }
                this.notify_workspace_changed(cx);
            });
        });
        self.repository_read = Some(task);
        self.notify_workspace_changed(cx);
    }

    fn begin_open_repository(
        &mut self,
        opening: OpeningRepository,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.repository.as_ref().is_some_and(|repository| repository.root() == opening.root) {
            return;
        }
        if self.repository_root() != Some(opening.root.as_path()) {
            self.watch_task = None;
            self.clear_patch(window, cx);
            self.historical_diff = None;
            self.selected = None;
            self.advance_after_index = None;
            self.repository = None;
            self.files.update(cx, |list, cx| {
                *list.delegate_mut() = FileList::default();
                list.set_selected_index(None, window, cx);
                cx.notify();
            });
            self.commit_panel.update(cx, |panel, cx| panel.clear_repository(window, cx));
        }
        self.history.update(cx, |history, cx| history.load(&opening.root, window, cx));
        self.opening = Some(opening);
        cx.notify();
    }

    fn show_repository_error(
        &mut self,
        error: RepositoryError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, description): (fn() -> &'static str, _) = match error {
            RepositoryError::NotRepository(path) => {
                (i18n::not_git_repository_title, i18n::not_repository_description(&path))
            },
            RepositoryError::NoWorktree(path) => {
                (i18n::no_worktree_title, i18n::no_worktree_description(&path))
            },
            error => {
                self.repository_error = Some(error.to_string());
                return;
            },
        };
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            dialog.bg(theme::popup_surface(cx)).title(title()).description(description.clone())
        });
    }

    fn watch_repository(watch: RepositoryWatch, window: &Window, cx: &Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            while watch.wait_for_event().await {
                let mut changes = WatchChanges::default();
                loop {
                    watch.wait_for_batch().await;
                    let Ok(previous) = this.update_in(cx, |this, _, cx| {
                        if this.file_commands_busy(cx) { None } else { this.repository.clone() }
                    }) else {
                        return;
                    };
                    let Some(previous) = previous else { continue };
                    changes.merge(watch.take_changes());
                    let root = previous.root().to_owned();
                    let result = cx
                        .background_spawn(async move { Worktree::open(root)?.into_snapshot() })
                        .await;
                    let handled = this.update_in(cx, |this, window, cx| {
                        let Some(current) = &this.repository else { return true };
                        if current.root() != previous.root() {
                            return true;
                        }
                        if !Rc::ptr_eq(current, &previous) || this.file_commands_busy(cx) {
                            return false;
                        }
                        if let Ok(repository) = result {
                            this.install_repository(repository, Some(&changes), window, cx);
                        }
                        true
                    });
                    match handled {
                        Ok(true) => break,
                        Ok(false) => {},
                        Err(_) => return,
                    }
                }
            }
        })
    }

    fn install_repository(
        &mut self,
        repository: RepositorySnapshot,
        changes: Option<&WatchChanges>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same_repository =
            self.repository.as_ref().is_some_and(|previous| previous.root() == repository.root());
        if !same_repository {
            settings::remember_repository(repository.root().to_path_buf(), cx);
        }
        let opened_early = self.opening.take().is_some();
        if !opened_early && changes.is_none_or(WatchChanges::affects_history) {
            self.history.update(cx, |history, cx| history.load(repository.root(), window, cx));
        }
        let (selection_changed, same_file) =
            if changes.is_some() && self.repository.as_deref() == Some(&repository) {
                (false, true)
            } else {
                let selected = self.install_file_list(repository, same_repository, window, cx);
                let changed = selected != self.selected;
                let same_file = same_worktree_file(self.selected.as_ref(), selected.as_ref());
                self.selected = selected;
                (changed, same_file)
            };
        if (same_repository || opened_early) && self.historical_diff.is_some() {
            return;
        }
        self.historical_diff = None;
        let Some(file) = &self.selected else {
            if !same_repository || selection_changed {
                self.clear_patch(window, cx);
            }
            return;
        };
        let reload = !same_repository
            || selection_changed
            || changes.is_none_or(|event| event.affects_diff(file));
        if !same_repository || !same_file {
            self.set_patch_status(PatchStatus::loading(), window, cx);
        }
        if reload {
            self.reload_selected_patch(window, cx);
        }
    }

    fn install_file_list(
        &mut self,
        repository: RepositorySnapshot,
        same_repository: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<FileChange> {
        let repository = Rc::new(repository);
        self.commit_panel.update(cx, |panel, cx| {
            panel.set_repository(Rc::clone(&repository), window, cx);
        });
        let delegate = FileList::new(Rc::clone(&repository), cx.weak_entity());
        let previous = if same_repository { self.selected.as_ref() } else { None };
        let index = self
            .advance_after_index
            .take()
            .filter(|file| same_worktree_file(previous, Some(file)))
            .and_then(|file| delegate.neighbor_after_removal(&file))
            .or_else(|| delegate.initial_selection(previous));
        let selected = index.and_then(|ix| delegate.file(ix)).cloned();
        self.files.update(cx, |list, cx| {
            *list.delegate_mut() = delegate;
            if !same_repository || list.selected_index() != index {
                list.set_selected_index(index, window, cx);
                list.scroll_to_selected_item(window, cx);
            }
            cx.notify();
        });
        self.repository = Some(repository);
        cx.notify();
        selected
    }

    fn select_file(&mut self, file: FileChange, window: &mut Window, cx: &mut Context<Self>) {
        if self.historical_diff.is_none() && self.selected.as_ref() == Some(&file) {
            return;
        }
        self.advance_after_index = None;
        self.historical_diff = None;
        self.selected = Some(file);
        self.set_patch_status(PatchStatus::loading(), window, cx);
        self.reload_selected_patch(window, cx);
    }

    fn reload_selected_patch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(repository), Some(file)) = (&self.repository, &self.selected) else { return };
        let root = repository.root().to_owned();
        let file = file.clone();
        let read = cx.background_spawn(async move { Worktree::open(&root)?.change_diff(&file) });
        self.load_patch(read, window, cx);
    }

    fn select_commit_file(
        &mut self,
        id: Oid,
        file: CommitFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.repository_root().map(Path::to_owned) else { return };
        self.advance_after_index = None;
        self.historical_diff = Some((id, file.clone()));
        self.set_patch_status(PatchStatus::loading(), window, cx);
        let read =
            cx.background_spawn(
                async move { Worktree::discover(&root)?.commit_file_diff(id, &file) },
            );
        self.load_patch(read, window, cx);
    }

    fn missing_diff_side(&self) -> Option<DiffSide> {
        let status = if let Some((_, file)) = &self.historical_diff {
            file.status()
        } else {
            self.selected.as_ref()?.status()
        };
        match status {
            Delta::Added | Delta::Untracked => Some(DiffSide::Original),
            Delta::Deleted => Some(DiffSide::Modified),
            _ => None,
        }
    }

    fn sync_diff_mode(&self, cx: &mut Context<Self>) {
        let mode = if self.missing_diff_side().is_some() {
            DiffMode::Unified
        } else {
            self.preferred_diff_mode
        };
        if self.diff_view.read(cx).mode(cx) != mode {
            self.diff_view.update(cx, |view, cx| view.set_mode(mode, cx));
        }
    }

    fn clear_patch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.patch_task = None;
        self.patch_revision += 1;
        self.set_patch_status(PatchStatus::default(), window, cx);
        self.diff_view.update(cx, DiffView::clear);
    }

    fn set_patch_status(
        &mut self,
        status: PatchStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = std::mem::replace(&mut self.patch_status, status);
        if let PatchStatus::Images(images) = previous {
            for image in images.into_images() {
                cx.drop_image(image, Some(window));
            }
        }
    }

    fn load_patch(
        &mut self,
        read: Task<PatchReadResult>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_diff_mode(cx);
        self.patch_revision += 1;
        let revision = self.patch_revision;
        self.patch_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.patch_revision != revision {
                    return;
                }
                this.patch_task = None;
                this.install_patch(result, window, cx);
            });
        }));
        if self.patch_status.is_loading() {
            cx.notify();
        }
    }

    fn install_patch(
        &mut self,
        result: PatchReadResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let status = match result {
            Ok(FileDiff::Images(images)) => {
                self.diff_view.update(cx, DiffView::clear);
                PatchStatus::images(images)
            },
            Ok(FileDiff::Text(bundle)) if !bundle.files().is_empty() => {
                let fingerprint = bundle.fingerprint();
                let preserve_viewport = self.patch_status.is_ready();
                if fingerprint.is_some() && self.patch_status.fingerprint() == fingerprint {
                    return;
                }
                let target = self.diff_target();
                if let (Some(root), Some(target)) =
                    (self.repository_root().map(Path::to_owned), target)
                {
                    self.diff_view.update(cx, |view, cx| {
                        view.load(root, bundle, target, preserve_viewport, window, cx);
                    });
                }
                self.patch_status.ready(fingerprint)
            },
            Ok(_) => PatchStatus::unavailable(),
            Err(error) => PatchStatus::error(&error),
        };
        self.set_patch_status(status, window, cx);
        cx.notify();
    }

    fn diff_target(&self) -> Option<DiffTarget> {
        if let Some((_, file)) = &self.historical_diff {
            return Some(DiffTarget::new(file.path().to_path_buf(), None));
        }
        self.selected
            .as_ref()
            .map(|file| DiffTarget::new(file.path().to_path_buf(), Some(file.group())))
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
            self.select_file(file, window, cx);
        }
    }

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_sidebar && self.sidebar_focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        self.show_sidebar = !self.show_sidebar;
        cx.notify();
    }

    fn toggle_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_history && self.history_focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        self.show_history = !self.show_history;
        cx.notify();
    }

    fn sidebar(&self, unit: Pixels, cx: &App) -> impl IntoElement + use<> {
        let repository = self.repository.as_deref();
        let count = repository.map_or(0, |repo| repo.changes().len());
        let sidebar = theme::panel(cx.theme().sidebar)
            .id("changes-sidebar")
            .track_focus(&self.sidebar_focus)
            .text_color(cx.theme().sidebar_foreground)
            .child(
                file_list_header(
                    i18n::commit(),
                    self.opening.is_none().then(|| i18n::changes_count(count)),
                    repository
                        .filter(|_| count > 0)
                        .map(|repo| ("changes-line-totals", repo.line_totals())),
                    cx,
                )
                .py_1p5()
                .border_b_1()
                .border_color(cx.theme().border),
            );
        let files = div().size_full().min_h_0();
        let files = if count == 0 {
            let message = if self.opening.is_some() {
                self.opening_changes_status()
            } else if self.repository.is_some() {
                i18n::no_changed_files()
            } else {
                i18n::no_repository_open()
            };
            files.child(file_list_note(message, cx))
        } else {
            files.child(List::new(&self.files).small())
        };
        sidebar.child(
            div().flex_1().min_h_0().child(
                v_resizable("sidebar-files-and-commit")
                    .with_state(&self.sidebar_split)
                    .child(resizable_panel().size_range(unit * 3. ..Pixels::MAX).child(files))
                    .child(
                        resizable_panel()
                            .size(unit * 10.)
                            .size_range(unit * 9. ..Pixels::MAX)
                            .flex_shrink_1()
                            .child(self.commit_panel.clone()),
                    ),
            ),
        )
    }

    fn toolbar(&self, cx: &Context<Self>) -> Div {
        let busy = self.repository_busy(cx);
        let sidebar_label = if self.show_sidebar {
            i18n::hide_changes_sidebar()
        } else {
            i18n::show_changes_sidebar()
        };
        let history_label =
            if self.show_history { i18n::hide_history_panel() } else { i18n::show_history_panel() };
        let mut bar = h_flex().flex_shrink_0().min_w_0().gap_1p5().px_1().pt_1p5().pb_1().child(
            Button::new("open-repository")
                .small()
                .label(i18n::open_repository_menu())
                .disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| this.choose_repository(window, cx))),
        );
        if let Some((root, branch)) = self.repository_identity() {
            let path = SharedString::from(root.display().to_string());
            let name = root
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
                            .child(branch_label(branch)),
                    ),
            );
        }
        bar.child(div().flex_1())
            .children(self.show_repository_progress().then(Spinner::new))
            .child(
                theme::toolbar_button("refresh-changes", cx)
                    .label(i18n::refresh())
                    .disabled(busy || self.repository_root().is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.refresh(window, cx))),
            )
            .child(
                theme::toolbar_button("toggle-changes-sidebar", cx)
                    .label(sidebar_label)
                    .tooltip_with_action(sidebar_label, &ToggleChangesSidebar::new(), None)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_sidebar(window, cx))),
            )
            .child(
                theme::toolbar_button("toggle-history", cx)
                    .label(history_label)
                    .tooltip_with_action(history_label, &ToggleHistoryPanel::new(), None)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_history(window, cx))),
            )
            .child(
                theme::toolbar_button("open-settings", cx)
                    .label(i18n::menu_settings())
                    .on_click(|_, window, cx| settings::open(window, cx)),
            )
    }
}

fn same_worktree_file(previous: Option<&FileChange>, next: Option<&FileChange>) -> bool {
    previous.zip(next).is_some_and(|(previous, next)| {
        previous.path() == next.path() && previous.group() == next.group()
    })
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unit = window.rem_size();
        let available_height = window.viewport_size().height;
        let history_height = (available_height * 0.32).max(unit * 9.);
        let diff = self.diff_panel(window, cx);
        let editor = v_resizable("diff-and-git-dock")
            .with_handle_appearance(theme::panel_resize_handle())
            .child(
                resizable_panel()
                    .size_range(unit * 10. ..Pixels::MAX)
                    .when(self.show_history, |panel| panel.pb(PANEL_HALF_GAP))
                    .child(diff),
            )
            .child(
                resizable_panel()
                    .visible(self.show_history)
                    .size(history_height)
                    .size_range(unit * 8. ..Pixels::MAX)
                    .fixed()
                    .pt(PANEL_HALF_GAP)
                    .child(
                        theme::panel(cx.theme().sidebar)
                            .id("history-panel")
                            .track_focus(&self.history_focus)
                            .child(self.history.clone()),
                    ),
            );
        v_flex()
            .size_full()
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &OpenRepository, window, cx| {
                this.choose_repository(window, cx);
            }))
            .on_action(cx.listener(|this, _: &RefreshChanges, window, cx| this.refresh(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleChangesSidebar, window, cx| {
                this.toggle_sidebar(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleHistoryPanel, window, cx| {
                this.toggle_history(window, cx);
            }))
            .on_action(|_: &OpenSettings, window, cx| settings::open(window, cx))
            .child(self.toolbar(cx))
            .children(self.repository_error.as_ref().map(|error| {
                div()
                    .flex_shrink_0()
                    .mx_1()
                    .mb_1()
                    .px_3()
                    .py_1p5()
                    .rounded(cx.theme().radius_lg)
                    .border_1()
                    .border_color(theme::error_border(cx))
                    .bg(theme::error_surface(cx))
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone())
            }))
            .child(
                div().flex_1().min_h_0().px_1().pb_1().child(
                    h_resizable("commit-and-editor")
                        .with_handle_appearance(theme::panel_resize_handle())
                        .child(
                            resizable_panel()
                                .visible(self.show_sidebar)
                                .size(unit * 20.)
                                .size_range(unit * 15. ..unit * 30.)
                                .fixed()
                                .pr(PANEL_HALF_GAP)
                                .child(self.sidebar(unit, cx)),
                        )
                        .child(
                            resizable_panel()
                                .size_range(unit * 25. ..Pixels::MAX)
                                .when(self.show_sidebar, |panel| panel.pl(PANEL_HALF_GAP))
                                .child(editor),
                        ),
                ),
            )
    }
}
