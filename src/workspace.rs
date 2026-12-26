use std::path::{Path, PathBuf};
use std::rc::Rc;

use git2::{Delta, Oid};
use gpui_kit::assets::IconName;
use gpui_kit::component::diff::{DiffMode, DiffSide};
use gpui_kit::component::list::{List, ListEvent, ListState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::resizable::{ResizableState, h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, TitleBar,
    WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
};

pub use self::actions::{
    OpenRepository, RefreshChanges, RefreshWorkspaceLocale, ToggleChangesSidebar,
    ToggleHistoryPanel,
};
use self::commit_diff_cache::CommitDiffCache;
use self::commit_panel::{CommitPanel, CommitPanelEvent};
use self::diff::{DiffChangeApplied, DiffPresentation, DiffTarget, DiffView, PreparedDiff};
use self::diff_panel::PatchStatus;
use self::file_list::{FileList, file_list_header, file_list_note};
use self::history::{HistoryEvent, HistoryView};
use self::labels::branch_label;
use crate::i18n;
use crate::repository::{
    BranchKind, ChangeGroup, ChangeLineTotals, CommandError, CommitFile, DiffAction, FileChange,
    FileDiff, GitWorktree, ImageDiff, RepositoryError, RepositorySnapshot, RepositoryWatch,
    WatchChanges, Worktree,
};
use crate::settings::{self, OpenSettings};
use crate::theme::{self, PANEL_HALF_GAP};

mod actions;
mod commit_diff_cache;
mod commit_panel;
mod diff;
mod diff_panel;
mod file_list;
mod history;
mod labels;

type PatchReadResult = Result<PreparedFileDiff, RepositoryError>;

enum PreparedFileDiff {
    Text(PreparedDiff),
    Images(ImageDiff),
}

impl PreparedFileDiff {
    fn text(prepared: PreparedDiff) -> Self {
        Self::Text(prepared)
    }
}

impl From<FileDiff> for PreparedFileDiff {
    fn from(diff: FileDiff) -> Self {
        match diff {
            FileDiff::Text(bundle) => Self::Text(PreparedDiff::new(bundle)),
            FileDiff::Images(images) => Self::Images(images),
        }
    }
}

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
    refresh_delay: Option<Task<()>>,
    pending_refresh: Option<WatchChanges>,
    stats_generation: u64,
    stats_lifetime: Option<async_channel::Receiver<()>>,
    commit_diffs: CommitDiffCache,
    commit_diff_generation: u64,
    watch_task: Option<Task<()>>,
    patch_task: Option<Task<()>>,
    patch_revision: u64,
    file_task: Option<Task<()>>,
    repository_error: Option<SharedString>,
    watch_error: Option<String>,
    snapshot_invalid: bool,
    patch_status: PatchStatus,
    advance_after_index: Option<FileChange>,
    pending_file_arrival: Option<(PathBuf, ChangeGroup)>,
}

#[derive(Clone, Copy)]
enum OpenOrigin {
    Explicit,
    Recent,
    Restore,
    Refresh,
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
}

impl FileCommand {
    fn set_included(group: ChangeGroup) -> Self {
        Self::SetIncluded(group)
    }

    fn execute(self, root: impl Into<PathBuf>, file: FileChange) -> Result<(), CommandError> {
        let git = GitWorktree::open(root)?;
        match self {
            Self::SetIncluded(group) => git.set_included(std::iter::once(&file), group),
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
                this.on_diff_change_applied(event, window, cx);
            },
        );
        let diff_observe = cx.observe_in(&diff_view, window, |this, _, window, cx| {
            let blocked = this.workspace_busy()
                || this.worktree_refresh_pending()
                || this.diff_view.read(cx).write_in_flight();
            this.commit_panel.update(cx, |panel, cx| panel.set_blocked(blocked, cx));
            this.schedule_refresh(window, cx);
            cx.notify();
        });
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
                    this.queue_refresh(WatchChanges::commit(), window, cx);
                }
                this.notify_workspace_changed(cx);
                this.schedule_refresh(window, cx);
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
            refresh_delay: None,
            pending_refresh: None,
            stats_generation: 0,
            stats_lifetime: None,
            commit_diffs: CommitDiffCache::default(),
            commit_diff_generation: 0,
            watch_task: None,
            patch_task: None,
            patch_revision: 0,
            file_task: None,
            repository_error: None,
            watch_error: None,
            snapshot_invalid: false,
            patch_status: PatchStatus::default(),
            advance_after_index: None,
            pending_file_arrival: None,
        };
        if let Some(path) = path {
            view.load_repository(path, window, cx);
        }
        view
    }

    pub fn repository_busy(&self, cx: &App) -> bool {
        self.workspace_busy()
            || self.commit_panel.read(cx).is_write_busy()
            || self.diff_view.read(cx).write_in_flight()
    }

    pub fn file_commands_busy(&self, cx: &App) -> bool {
        self.repository_busy(cx) || self.worktree_refresh_pending()
    }

    fn worktree_refresh_pending(&self) -> bool {
        self.snapshot_invalid
            || self.pending_refresh.as_ref().is_some_and(WatchChanges::affects_worktree)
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
        let blocked = self.workspace_busy() || self.worktree_refresh_pending();
        let diff_writes = self.diff_view.read(cx).write_in_flight();
        let commit_writes = self.commit_panel.read(cx).is_write_busy();
        self.commit_panel.update(cx, |panel, cx| panel.set_blocked(blocked || diff_writes, cx));
        self.diff_view.update(cx, |view, cx| {
            view.set_writes_blocked(
                blocked
                    || commit_writes
                    || (self.historical_diff.is_none() && self.patch_task.is_some()),
                cx,
            )
        });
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
        self.commit_panel.update(cx, |panel, cx| panel.show_error(None, cx));
        self.file_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = command.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.file_task = None;
                if let Err(error) = result {
                    this.advance_after_index = None;
                    this.commit_panel.update(cx, |panel, cx| {
                        panel.show_error(Some(error.to_string().into()), cx);
                    });
                }
                this.notify_workspace_changed(cx);
                this.refresh_worktree(window, cx);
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
                    Ok(Err(error)) => this.repository_error = Some(error.to_string().into()),
                    Err(_) => {
                        this.repository_error =
                            Some(SharedString::new_static(i18n::folder_picker_closed()));
                    },
                }
                this.notify_workspace_changed(cx);
                this.schedule_refresh(window, cx);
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
        if self.watch_task.is_none()
            && !self.repository_busy(cx)
            && let Some(root) = self.repository_root().map(Path::to_owned)
        {
            self.open_repository_path(root, OpenOrigin::Refresh, window, cx);
            return;
        }
        self.queue_refresh(WatchChanges::all(), window, cx);
    }

    fn refresh_worktree(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.queue_refresh(WatchChanges::worktree(), window, cx);
    }

    fn on_diff_change_applied(
        &mut self,
        event: &DiffChangeApplied,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.repository_root() != Some(event.root()) {
            return;
        }
        if self.show_sidebar
            && !cx.reduce_motion()
            && let Some(group) = event.block_destination()
        {
            self.pending_file_arrival = Some((event.path().to_owned(), group));
        }
        self.refresh_worktree(window, cx);
        if event.is_success()
            && self.historical_diff.is_none()
            && let Some(file) = &self.selected
            && file.path() == event.path()
            && file.group() == event.group()
            && matches!(
                (event.action(), event.group()),
                (DiffAction::Stage, ChangeGroup::Unstaged)
                    | (DiffAction::Unstage, ChangeGroup::Staged)
            )
        {
            if event.action() == DiffAction::Stage {
                self.advance_after_index = Some(file.clone());
            }
            self.refresh_selected_patch_after_index_change(window, cx);
        }
    }

    fn queue_refresh(
        &mut self,
        mut changes: WatchChanges,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.repository_root().is_none()
            || (!changes.affects_worktree() && !changes.affects_history())
        {
            return;
        }
        if self.snapshot_invalid {
            changes.merge(WatchChanges::all());
        }
        if changes.invalidates_historical_diff() {
            self.invalidate_commit_diffs();
        }
        if changes.has_worktree_change() {
            self.invalidate_line_totals(cx);
        }
        self.pending_refresh.get_or_insert_with(WatchChanges::default).merge(changes);
        self.notify_workspace_changed(cx);
        self.schedule_refresh(window, cx);
    }

    fn schedule_refresh(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.refresh_delay.is_some()
            || self.pending_refresh.is_none()
            || self.repository_busy(cx)
        {
            return;
        }
        let queued = std::time::Instant::now();
        self.refresh_delay = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.refresh_delay = None;
                if this.repository_busy(cx) {
                    return;
                }
                let Some(changes) = this.pending_refresh.take() else { return };
                let Some(root) = this.repository_root().map(Path::to_owned) else { return };
                trace_git_phase("worktree-refresh-queue", queued);
                this.refresh_changed(root, changes, window, cx);
            });
        }));
    }

    fn refresh_changed(
        &mut self,
        root: impl Into<PathBuf>,
        mut changes: WatchChanges,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let root = root.into();
        if changes.needs_rebind() {
            self.watch_task = None;
            self.snapshot_invalid = true;
            self.open_repository_path(root, OpenOrigin::Refresh, window, cx);
            return;
        }
        if changes.affects_history() {
            self.history.update(cx, |history, cx| history.load(&root, window, cx));
        }
        if changes.needs_head_check()
            && let Some(snapshot) = &self.repository
        {
            let branch = snapshot.branch().clone();
            let head = snapshot.head_id();
            let check = cx.background_spawn(async move {
                changes.resolve_head_check(&root, &branch, head);
                (root, changes)
            });
            self.repository_read = Some(cx.spawn_in(window, async move |this, cx| {
                let (root, changes) = check.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.repository_read = None;
                    if changes.affects_worktree() {
                        this.read_snapshot(root, changes, window, cx);
                    } else {
                        this.notify_workspace_changed(cx);
                        this.schedule_refresh(window, cx);
                    }
                });
            }));
            self.notify_workspace_changed(cx);
        } else if changes.affects_worktree() {
            self.read_snapshot(root, changes, window, cx);
        }
    }

    fn invalidate_line_totals(&mut self, cx: &mut Context<Self>) {
        self.stats_generation += 1;
        self.stats_lifetime = None;
        self.set_line_totals(None, cx);
    }

    fn set_line_totals(&self, totals: Option<ChangeLineTotals>, cx: &mut Context<Self>) {
        let changed = self.files.update(cx, |list, cx| {
            let changed = list.delegate_mut().set_line_totals(totals);
            if changed {
                cx.notify();
            }
            changed
        });
        if changed {
            cx.notify();
        }
    }

    fn read_snapshot(
        &mut self,
        root: impl Into<PathBuf>,
        changes: WatchChanges,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let root = root.into();
        self.invalidate_line_totals(cx);
        let generation = self.stats_generation;
        let (send, snapshots) = async_channel::bounded(1);
        let (cancelled, lifetime) = async_channel::bounded(1);
        self.stats_lifetime = Some(lifetime);
        let started = std::time::Instant::now();
        let totals = cx.background_spawn(async move {
            Worktree::open(&root)?.snapshot_with_change_line_totals_until(
                |snapshot| {
                    trace_git_phase("worktree-file-list", started);
                    let _ = send.try_send(snapshot);
                },
                || cancelled.is_closed(),
            )
        });
        self.repository_read =
            Some(cx.spawn_in(window, async move |this, cx| match snapshots.recv().await {
                Ok(snapshot) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.repository_read = None;
                        this.repository_error = None;
                        this.snapshot_invalid = false;
                        this.install_repository(snapshot, &changes, window, cx);
                        this.notify_workspace_changed(cx);
                        this.schedule_refresh(window, cx);
                        cx.spawn_in(window, async move |this, cx| {
                            let totals = totals.await;
                            if matches!(totals, Ok(Some(_))) {
                                trace_git_phase("worktree-line-totals", started);
                            }
                            let _ = this.update_in(cx, |this, _, cx| {
                                if this.stats_generation == generation {
                                    this.stats_lifetime = None;
                                    this.set_line_totals(totals.ok().flatten(), cx);
                                }
                            });
                        })
                        .detach();
                    });
                },
                Err(_) => {
                    let result = totals.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.repository_read = None;
                        this.advance_after_index = None;
                        this.pending_file_arrival = None;
                        this.snapshot_invalid = true;
                        this.stats_lifetime = None;
                        if let Some(pending) = &mut this.pending_refresh {
                            pending.merge(WatchChanges::all());
                        }
                        if let Err(error) = result {
                            this.repository_error = Some(error.to_string().into());
                        }
                        this.notify_workspace_changed(cx);
                        this.schedule_refresh(window, cx);
                    });
                },
            }));
        self.notify_workspace_changed(cx);
    }

    pub fn restore_repository(
        &mut self,
        path: impl Into<PathBuf>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.open_repository_path(path, OpenOrigin::Restore, window, cx);
    }

    fn load_repository(
        &mut self,
        path: impl Into<PathBuf>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.open_repository_path(path, OpenOrigin::Explicit, window, cx);
    }

    fn open_repository_path(
        &mut self,
        path: impl Into<PathBuf>,
        origin: OpenOrigin,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let path = path.into();
        self.repository_error = None;
        if matches!(origin, OpenOrigin::Refresh) {
            self.invalidate_line_totals(cx);
        }
        let executor = cx.background_executor().clone();
        let discover = cx.background_spawn(async move {
            let worktree = match origin {
                OpenOrigin::Explicit => Worktree::discover(&path)?,
                OpenOrigin::Recent | OpenOrigin::Restore | OpenOrigin::Refresh => {
                    Worktree::open(&path)?
                },
            };
            let opening = OpeningRepository::new(&worktree)?;
            let watch = worktree.watch(executor);
            Ok::<_, RepositoryError>((opening, watch))
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = discover.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.repository_read = None;
                match result {
                    Ok((opening, watch)) => {
                        let root = opening.root.clone();
                        this.invalidate_commit_diffs();
                        this.begin_open_repository(opening, window, cx);
                        this.refresh_delay = None;
                        this.pending_refresh = None;
                        match watch {
                            Ok(watch) => {
                                this.watch_error = None;
                                this.watch_task = Some(Self::watch_repository(watch, window, cx));
                            },
                            Err(error) if this.watch_task.is_none() => {
                                this.watch_error = Some(error.to_string())
                            },
                            Err(_) => {},
                        }
                        this.history.update(cx, |history, cx| history.load(&root, window, cx));
                        this.read_snapshot(root, WatchChanges::all(), window, cx);
                    },
                    Err(error) => {
                        this.advance_after_index = None;
                        this.pending_file_arrival = None;
                        match origin {
                            OpenOrigin::Explicit => this.show_repository_error(error, window, cx),
                            OpenOrigin::Recent => {
                                this.repository_error =
                                    Some(i18n::couldnt_open_recent_project(error).into());
                            },
                            OpenOrigin::Refresh => {
                                this.snapshot_invalid = true;
                                this.repository_error = Some(error.to_string().into());
                            },
                            OpenOrigin::Restore => {},
                        }
                        this.notify_workspace_changed(cx);
                        this.schedule_refresh(window, cx);
                    },
                }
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
            self.watch_error = None;
            self.snapshot_invalid = false;
            self.clear_patch(window, cx);
            self.historical_diff = None;
            self.selected = None;
            self.advance_after_index = None;
            self.pending_file_arrival = None;
            self.repository = None;
            self.files.update(cx, |list, cx| {
                *list.delegate_mut() = FileList::default();
                list.set_selected_index(None, window, cx);
                cx.notify();
            });
            self.commit_panel.update(cx, |panel, cx| panel.clear_repository(window, cx));
        }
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
                self.repository_error = Some(error.to_string().into());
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
                match watch.take_changes() {
                    Ok(changes) => {
                        if this
                            .update_in(cx, |this, window, cx| {
                                this.queue_refresh(changes, window, cx)
                            })
                            .is_err()
                        {
                            return;
                        }
                    },
                    Err(error) => {
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.watch_task = None;
                            this.watch_error = Some(error);
                            this.queue_refresh(WatchChanges::all(), window, cx);
                        });
                        return;
                    },
                }
            }
        })
    }

    fn install_repository(
        &mut self,
        repository: RepositorySnapshot,
        changes: &WatchChanges,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same_repository =
            self.repository.as_ref().is_some_and(|previous| previous.root() == repository.root());
        if !same_repository {
            settings::remember_repository(repository.root(), cx);
        }
        let opened_early = self.opening.take().is_some();
        let (selection_changed, same_file) = if self.repository.as_deref() == Some(&repository) {
            self.advance_after_index = None;
            (false, true)
        } else {
            let selected = self.install_file_list(repository, same_repository, window, cx);
            let changed = selected != self.selected;
            let same_file = same_worktree_file(self.selected.as_ref(), selected.as_ref());
            self.selected = selected;
            (changed, same_file)
        };
        if let Some((path, group)) = self.pending_file_arrival.take()
            && same_repository
            && self.show_sidebar
        {
            self.files.update(cx, |list, cx| {
                list.delegate_mut().show_arrival(path, group, cx);
                cx.notify();
            });
        }
        if (same_repository || opened_early)
            && let Some((id, file)) = &self.historical_diff
        {
            if changes.invalidates_historical_diff() {
                self.select_commit_file(*id, file.clone(), window, cx);
            }
            return;
        }
        self.historical_diff = None;
        let Some(file) = &self.selected else {
            if !same_repository || selection_changed {
                self.clear_patch(window, cx);
            }
            return;
        };
        let reload = !same_repository || selection_changed || changes.affects_diff(file);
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
        let owner = cx.weak_entity();
        let previous = if same_repository { self.selected.as_ref() } else { None };
        let advance_after_index = self.advance_after_index.take();
        let selected = self.files.update(cx, |list, cx| {
            let delegate = list.delegate_mut();
            delegate.set_repository(Rc::clone(&repository), owner);
            let index = advance_after_index
                .filter(|file| same_worktree_file(previous, Some(file)))
                .and_then(|file| delegate.neighbor_after_removal(&file))
                .or_else(|| delegate.initial_selection(previous));
            let selected = index.and_then(|ix| delegate.file(ix)).cloned();
            if !same_repository || list.selected_index() != index {
                list.set_selected_index(index, window, cx);
                list.scroll_to_selected_item(window, cx);
            }
            cx.notify();
            selected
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
        let read = cx.background_spawn(async move {
            Worktree::open(&root)?.change_diff(&file).map(PreparedFileDiff::from)
        });
        self.load_patch(read, None, window, cx);
    }

    fn refresh_selected_patch_after_index_change(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(repository), Some(file)) = (&self.repository, &self.selected) else { return };
        if file.status() != Delta::Modified
            || self.repository_busy(cx)
            || self.snapshot_invalid
            || self.pending_refresh.as_ref().is_some_and(WatchChanges::needs_rebind)
        {
            return;
        }
        let root = repository.root().to_owned();
        let file = file.clone();
        let started = std::time::Instant::now();
        let read = cx.background_spawn(async move {
            let worktree = Worktree::open(&root).ok()?;
            let FileDiff::Text(bundle) = worktree.refresh_modified_diff(&file).ok()?? else {
                return None;
            };
            (!bundle.files().is_empty() && bundle.fingerprint().is_some())
                .then(|| PreparedDiff::new(bundle))
        });
        self.read_patch(read, window, cx, move |this, prepared, window, cx| {
            if let Some(prepared) = prepared
                && !this.snapshot_invalid
                && !this.pending_refresh.as_ref().is_some_and(WatchChanges::needs_rebind)
            {
                trace_git_phase("worktree-index-diff", started);
                this.install_patch(Ok(PreparedFileDiff::text(prepared)), window, cx);
            }
        });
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
        self.clear_patch(window, cx);
        if let Some(diff) = self.commit_diffs.lookup(id, &file) {
            self.install_patch(Ok(PreparedFileDiff::Text(diff)), window, cx);
            self.notify_workspace_changed(cx);
            return;
        }
        self.set_patch_status(PatchStatus::loading(), window, cx);
        let read = cx.background_spawn(async move {
            Worktree::open(&root)?.commit_file_diff(id, &file).map(PreparedFileDiff::from)
        });
        self.load_patch(read, Some(self.commit_diff_generation), window, cx);
    }

    fn invalidate_commit_diffs(&mut self) {
        self.commit_diffs.clear();
        self.commit_diff_generation += 1;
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
        if status.is_loading() {
            self.diff_view.update(cx, DiffView::clear);
        }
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
        cache_generation: Option<u64>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.read_patch(read, window, cx, move |this, result, window, cx| {
            if cache_generation == Some(this.commit_diff_generation)
                && let (Some((id, file)), Ok(PreparedFileDiff::Text(diff))) =
                    (&this.historical_diff, &result)
                && diff.history_cache_bytes().is_some()
            {
                this.commit_diffs.insert(*id, file.clone(), diff.clone());
            }
            this.install_patch(result, window, cx);
        });
    }

    fn read_patch<T: 'static>(
        &mut self,
        read: Task<T>,
        window: &Window,
        cx: &mut Context<Self>,
        install: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.patch_revision += 1;
        let revision = self.patch_revision;
        self.patch_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.patch_revision != revision {
                    return;
                }
                this.patch_task = None;
                install(this, result, window, cx);
                this.notify_workspace_changed(cx);
            });
        }));
        self.notify_workspace_changed(cx);
    }

    fn install_patch(
        &mut self,
        result: PatchReadResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let status = match result {
            Ok(PreparedFileDiff::Images(images)) => {
                self.diff_view.update(cx, DiffView::clear);
                PatchStatus::images(images)
            },
            Ok(PreparedFileDiff::Text(prepared)) if prepared.is_available() => {
                let preserve_viewport = self.patch_status.is_ready();
                let target = self.diff_target();
                if let (Some(root), Some(target)) = (self.repository_root(), target) {
                    let mode = if self.missing_diff_side().is_some() {
                        DiffMode::Unified
                    } else {
                        self.preferred_diff_mode
                    };
                    self.diff_view.update(cx, |view, cx| {
                        view.load(
                            root,
                            prepared,
                            target,
                            DiffPresentation::new(preserve_viewport, mode),
                            window,
                            cx,
                        );
                    });
                }
                self.patch_status.ready()
            },
            Ok(_) => {
                self.diff_view.update(cx, DiffView::clear);
                PatchStatus::unavailable()
            },
            Err(error) => {
                self.diff_view.update(cx, DiffView::clear);
                PatchStatus::error(&error)
            },
        };
        self.set_patch_status(status, window, cx);
        cx.notify();
    }

    fn diff_target(&self) -> Option<DiffTarget> {
        if let Some((_, file)) = &self.historical_diff {
            return Some(DiffTarget::new(file.path(), None));
        }
        self.selected.as_ref().map(|file| DiffTarget::new(file.path(), Some(file.group())))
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
            self.history.update(cx, |history, cx| history.select_file_at(id, position, cx));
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
        if !self.show_sidebar {
            self.pending_file_arrival = None;
            self.files.update(cx, |list, cx| {
                list.delegate_mut().clear_arrival();
                cx.notify();
            });
        }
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
                    (count > 0)
                        .then(|| self.files.read(cx).delegate().line_total())
                        .flatten()
                        .map(|total| ("changes-line-totals", total)),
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

    fn switch_project(&mut self, path: PathBuf, window: &Window, cx: &mut Context<Self>) {
        if !self.repository_busy(cx) && self.repository_root() != Some(path.as_path()) {
            self.open_repository_path(path, OpenOrigin::Recent, window, cx);
        }
    }

    fn title_bar(&self, cx: &Context<Self>) -> TitleBar {
        let root = self.repository_root();
        let project = root.map(ProjectLabel::new);
        let name = project.as_ref().map_or_else(|| "Arbor".into(), |project| project.name.clone());
        let focus = self.focus.clone();
        let current = root.map(Path::to_path_buf);
        let workspace = cx.weak_entity();
        let trigger = theme::toolbar_button("project-switcher", cx)
            .dropdown_caret(true)
            .accessibility_label(i18n::switch_project_from(&name))
            .tooltip(
                project
                    .as_ref()
                    .map_or_else(|| i18n::switch_project().into(), |project| project.path.clone()),
            )
            .disabled(self.repository_busy(cx))
            .children(project.as_ref().map(|project| project.badge(cx)))
            .child(div().max_w_40().truncate().font_semibold().child(name))
            .dropdown_menu(move |menu, window, cx| {
                let width = window.rem_size() * 20.;
                let mut menu = menu
                    .accessibility_label(i18n::switch_project())
                    .action_context(focus.clone())
                    .min_w(width)
                    .max_w(width)
                    .scrollable(true)
                    .menu_with_icon(
                        i18n::open_repository_menu(),
                        IconName::FolderOpen,
                        Box::new(OpenRepository::new()),
                    );
                if let Some(root) = current.as_ref().filter(|path| path.canonicalize().is_ok()) {
                    menu = menu
                        .separator()
                        .label(i18n::current_project())
                        .item(ProjectLabel::new(root).menu_item(ProjectStatus::Current));
                }
                let mut recent = settings::recent_repositories(cx)
                    .iter()
                    .filter(|path| Some(*path) != current.as_ref() && path.canonicalize().is_ok())
                    .peekable();
                if recent.peek().is_some() {
                    menu = menu.separator().label(i18n::recent_projects());
                    for path in recent {
                        let item = ProjectLabel::new(path).menu_item(ProjectStatus::Recent);
                        let path = path.clone();
                        let workspace = workspace.clone();
                        menu = menu.item(item.on_click(move |_, window, cx| {
                            let _ = workspace.update(cx, |workspace, cx| {
                                workspace.switch_project(path.clone(), window, cx);
                            });
                        }));
                    }
                }
                menu
            });
        TitleBar::new()
            .child(h_flex().min_w_0().gap_2().child(trigger).children(
                self.repository_identity().map(|(_, branch)| {
                    let branch = SharedString::from(branch_label(branch));
                    h_flex()
                        .id("current-branch")
                        .min_w_0()
                        .gap_1()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .tooltip({
                            let branch = branch.clone();
                            move |window, cx| Tooltip::new(branch.clone()).build(window, cx)
                        })
                        .child(Icon::new(IconName::GitBranch).small().flex_shrink_0())
                        .child(div().min_w_0().max_w_40().truncate().child(branch))
                }),
            ))
            .child(self.repository_actions(cx))
    }

    fn repository_actions(&self, cx: &Context<Self>) -> Div {
        let busy = self.repository_busy(cx);
        let sidebar_label = if self.show_sidebar {
            i18n::hide_changes_sidebar()
        } else {
            i18n::show_changes_sidebar()
        };
        let history_label =
            if self.show_history { i18n::hide_history_panel() } else { i18n::show_history_panel() };
        h_flex()
            .flex_shrink_0()
            .gap_1p5()
            .ml_2()
            .pr_1()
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

#[derive(Clone, Copy)]
enum ProjectStatus {
    Current,
    Recent,
}

struct ProjectLabel {
    name: SharedString,
    path: SharedString,
}

impl ProjectLabel {
    fn new(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref();
        let path = SharedString::from(root.display().to_string());
        let name = root.file_name().map_or_else(
            || path.clone(),
            |name| SharedString::from(name.to_string_lossy().into_owned()),
        );
        Self { name, path }
    }

    fn badge(&self, cx: &App) -> Div {
        let initial = self.name.chars().take(1).flat_map(char::to_uppercase).collect::<String>();
        h_flex()
            .size_5()
            .flex_shrink_0()
            .justify_center()
            .rounded(cx.theme().radius * 0.5)
            .bg(cx.theme().accent)
            .text_color(cx.theme().accent_foreground)
            .text_xs()
            .font_semibold()
            .child(initial)
    }

    fn menu_item(self, status: ProjectStatus) -> PopupMenuItem {
        let abbreviated = std::env::home_dir()
            .and_then(|home| Path::new(self.path.as_str()).strip_prefix(home).ok())
            .map_or_else(
                || self.path.clone(),
                |relative| Path::new("~").join(relative).display().to_string().into(),
            );
        let label = format!("{} — {}", self.name, self.path);
        let current = matches!(status, ProjectStatus::Current);
        let label = if current { format!("{}: {label}", i18n::current_project()) } else { label };
        let id = SharedString::from(format!("project:{}", self.path));
        PopupMenuItem::element(move |_, cx| {
            h_flex()
                .id(id.clone())
                .flex_1()
                .min_w_0()
                .gap_2()
                .py_1()
                .tooltip({
                    let path = self.path.clone();
                    move |window, cx| Tooltip::new(path.clone()).build(window, cx)
                })
                .child(self.badge(cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(self.name.clone()))
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(abbreviated.clone()),
                        ),
                )
                .children(current.then(|| Icon::new(IconName::Check).small().flex_shrink_0()))
        })
        .accessibility_label(label)
    }
}

fn trace_git_phase(phase: &'static str, start: std::time::Instant) {
    if std::env::var_os("ARBOR_TRACE_GIT").is_some() {
        eprintln!("arbor git {phase}: {:.2} ms", start.elapsed().as_secs_f64() * 1_000.);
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
            .on_action(cx.listener(|this, _: &RefreshWorkspaceLocale, window, cx| {
                this.history.update(cx, |history, cx| history.refresh_locale(window, cx));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleChangesSidebar, window, cx| {
                this.toggle_sidebar(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleHistoryPanel, window, cx| {
                this.toggle_history(window, cx);
            }))
            .on_action(|_: &OpenSettings, window, cx| settings::open(window, cx))
            .child(self.title_bar(cx))
            .children(
                self.repository_error
                    .clone()
                    .or_else(|| {
                        self.watch_error
                            .as_deref()
                            .map(|error| SharedString::from(i18n::watcher_unavailable(error)))
                    })
                    .map(|error| {
                        div()
                            .flex_shrink_0()
                            .mx_1()
                            .mt_1()
                            .px_3()
                            .py_1p5()
                            .rounded(cx.theme().radius_lg)
                            .border_1()
                            .border_color(theme::error_border(cx))
                            .bg(theme::error_surface(cx))
                            .text_sm()
                            .text_color(cx.theme().danger)
                            .child(error)
                    }),
            )
            .child(
                div().flex_1().min_h_0().p_1().child(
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
