use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::diff::{
    DiffFile, DiffLinePosition, DiffLineRange, DiffMode, DiffSide, DiffState,
};
use gpui_kit::component::input::{Enter, Escape, InputEvent, InputState, Search};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window,
    div,
};

use self::block_feedback::BlockFeedback;
use self::prepared::SplitSource;
use self::split::{CENTERED_SPLIT, SplitChanged, SplitDiff, SplitSelection};
use self::split_document::SplitDocument;
use self::unified_overview::UnifiedOverview;
use crate::repository::{ChangeGroup, DiffAction, DiffExtent, DiffPatch, LineStats};
use crate::{i18n, theme};

mod block_feedback;
mod content;
mod patch_actions;
mod prepared;
mod preview;
mod search;
mod split;
mod split_connector;
mod split_document;
mod split_pane;
mod split_scroll;
mod unified_overview;
mod viewport;

const SIDES: [DiffSide; 2] = [DiffSide::Original, DiffSide::Modified];
const LINE_TINT_OPACITY: f32 = 0.12;

fn side_index(side: DiffSide) -> usize {
    match side {
        DiffSide::Original => 0,
        DiffSide::Modified => 1,
    }
}

fn side_opposite(side: DiffSide) -> DiffSide {
    SIDES[1 - side_index(side)]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffTarget {
    path: PathBuf,
    group: Option<ChangeGroup>,
}

impl DiffTarget {
    pub fn new(path: impl Into<PathBuf>, group: Option<ChangeGroup>) -> Self {
        let path = path.into();
        Self { path, group }
    }
}

#[derive(Clone, Debug)]
pub struct DiffChangeApplied {
    root: PathBuf,
    path: PathBuf,
    group: ChangeGroup,
    action: DiffAction,
    success: bool,
    block_destination: Option<ChangeGroup>,
}

impl DiffChangeApplied {
    fn new(
        root: impl Into<PathBuf>,
        path: impl Into<PathBuf>,
        group: ChangeGroup,
        action: DiffAction,
    ) -> Self {
        let root = root.into();
        let path = path.into();
        Self { root, path, group, action, success: true, block_destination: None }
    }

    fn for_block(mut self) -> Self {
        self.block_destination = match self.action {
            DiffAction::Stage => Some(ChangeGroup::Staged),
            DiffAction::Unstage => Some(ChangeGroup::Unstaged),
            DiffAction::DiscardBlock => None,
        };
        self
    }

    pub fn block_destination(&self) -> Option<ChangeGroup> {
        self.block_destination
    }

    fn needs_revalidation(
        root: impl Into<PathBuf>,
        path: impl Into<PathBuf>,
        group: ChangeGroup,
        action: DiffAction,
    ) -> Self {
        Self { success: false, ..Self::new(root, path, group, action) }
    }

    pub fn is_success(&self) -> bool {
        self.success
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn group(&self) -> ChangeGroup {
        self.group
    }

    pub fn action(&self) -> DiffAction {
        self.action
    }
}

pub struct DiffPresentation {
    preserve_location: bool,
    mode: DiffMode,
}

impl DiffPresentation {
    pub fn new(preserve_location: bool, mode: DiffMode) -> Self {
        Self { preserve_location, mode }
    }
}

#[derive(Clone)]
pub struct PreparedDiff {
    files: Vec<DiffFile>,
    fingerprint: Option<u64>,
    extent: DiffExtent,
    patch: Arc<String>,
    model: Option<Arc<DiffPatch>>,
    overview: Option<Arc<UnifiedOverview>>,
    split_source: Option<SplitSource>,
    partial_error: Option<String>,
    history_cache_bytes: Option<usize>,
}

struct PatchRefresh {
    prepared: PreparedDiff,
    task: Option<Task<()>>,
}

impl PatchRefresh {
    fn new(prepared: PreparedDiff, task: Task<()>) -> Self {
        Self { prepared, task: Some(task) }
    }

    fn is_pending(&self) -> bool {
        self.task.is_some()
    }

    fn is_failed(&self) -> bool {
        !self.is_pending()
    }
}

struct BuiltSplit {
    entity: Entity<SplitDiff>,
    _subscriptions: [Subscription; 2],
    refresh: Option<PatchRefresh>,
}

#[derive(Default)]
enum SplitState {
    #[default]
    Unavailable,
    Ready(SplitSource),
    Loading {
        source: SplitSource,
        _task: Task<()>,
    },
    Failed,
    Built(BuiltSplit),
}

impl SplitState {
    fn ready(source: Option<SplitSource>) -> Self {
        source.map_or(Self::Unavailable, Self::Ready)
    }

    fn loading(source: SplitSource, task: Task<()>) -> Self {
        Self::Loading { source, _task: task }
    }

    fn failed() -> Self {
        Self::Failed
    }

    fn built(entity: Entity<SplitDiff>, subscriptions: [Subscription; 2]) -> Self {
        Self::Built(BuiltSplit { entity, _subscriptions: subscriptions, refresh: None })
    }

    fn is_available(&self) -> bool {
        matches!(self, Self::Ready(_) | Self::Loading { .. } | Self::Built(_))
    }

    fn is_loading(&self) -> bool {
        matches!(self, Self::Loading { .. })
    }

    fn is_failed(&self) -> bool {
        matches!(self, Self::Failed)
    }

    fn cancel_load(&mut self) {
        if let Self::Loading { source, .. } = self {
            *self = Self::Ready(source.clone());
        }
    }

    fn entity(&self) -> Option<&Entity<SplitDiff>> {
        match self {
            Self::Built(split) => Some(&split.entity),
            _ => None,
        }
    }

    fn refresh(&self) -> Option<&PatchRefresh> {
        match self {
            Self::Built(split) => split.refresh.as_ref(),
            _ => None,
        }
    }

    fn take_refresh(&mut self) -> Option<PatchRefresh> {
        match self {
            Self::Built(split) => split.refresh.take(),
            _ => None,
        }
    }

    fn fail_refresh(&mut self) -> bool {
        if let Self::Built(split) = self
            && let Some(refresh) = &mut split.refresh
        {
            refresh.task = None;
            return true;
        }
        false
    }
}

pub struct DiffView {
    state: Entity<DiffState>,
    _state_subscription: Subscription,
    root: PathBuf,
    target: Option<DiffTarget>,
    revision: u64,
    mode: DiffMode,
    patch: Arc<String>,
    fingerprint: Option<u64>,
    model: Option<Arc<DiffPatch>>,
    overview: Option<Arc<UnifiedOverview>>,
    extent: DiffExtent,
    split: SplitState,
    split_ratio: f32,
    tool_error: Option<SharedString>,
    selected_scope: Option<crate::repository::PatchScope>,
    selection_snapshot: Option<DiffLineRange>,
    selected_count: usize,
    current_block: Option<usize>,
    block_feedback: Option<Entity<BlockFeedback>>,
    pending_stage_feedback: Option<DiffLinePosition>,
    pending_stage_destination: Option<DiffLinePosition>,
    location: Option<DiffLinePosition>,
    search_input: Entity<InputState>,
    _search_subscription: Subscription,
    search_open: bool,
    search_revision: u64,
    search_task: Option<Task<()>>,
    matches: Vec<DiffLinePosition>,
    match_index: Option<usize>,
    write_task: Option<Task<()>>,
    writes_blocked: bool,
}

impl EventEmitter<DiffChangeApplied> for DiffView {}

impl DiffView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mode = DiffMode::Split;
        let state = cx
            .new(|cx| DiffState::new([], cx).with_mode(DiffMode::Unified).with_context_lines(None));
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::diff_search_placeholder()));
        let search_subscription =
            cx.subscribe(&search_input, |this, _entity, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.update_search(cx);
                }
            });
        let state_subscription = cx.observe(&state, |this, _state, cx| {
            this.on_state_changed(cx);
        });
        Self {
            state,
            _state_subscription: state_subscription,
            root: PathBuf::new(),
            target: None,
            revision: 0,
            mode,
            patch: Arc::new(String::new()),
            fingerprint: None,
            model: None,
            overview: None,
            extent: DiffExtent::Regular,
            split: SplitState::default(),
            split_ratio: CENTERED_SPLIT,
            tool_error: None,
            selected_scope: None,
            selection_snapshot: None,
            selected_count: 0,
            current_block: None,
            block_feedback: None,
            pending_stage_feedback: None,
            pending_stage_destination: None,
            location: None,
            search_input,
            _search_subscription: search_subscription,
            search_open: false,
            search_revision: 0,
            search_task: None,
            matches: Vec::new(),
            match_index: None,
            write_task: None,
            writes_blocked: false,
        }
    }

    pub fn load(
        &mut self,
        root: impl Into<PathBuf>,
        prepared: PreparedDiff,
        target: DiffTarget,
        presentation: DiffPresentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = root.into();
        let preserve = presentation.preserve_location
            && self.root == root
            && self.target.as_ref() == Some(&target);
        let fingerprint = prepared.fingerprint();
        if preserve && self.has_patch(fingerprint) {
            if self.split.refresh().is_none() {
                self.pending_stage_destination = None;
                self.fade_pending_stage(cx);
            }
            return;
        }
        self.split.take_refresh();
        if preserve && fingerprint.is_some() && fingerprint == self.fingerprint() {
            self.pending_stage_destination = None;
            self.fade_pending_stage(cx);
            cx.notify();
            return;
        }
        if preserve
            && self.split_entity().is_some()
            && presentation.mode == DiffMode::Split
            && let Some(source) = prepared.split_source.clone()
        {
            self.refresh_split(prepared, source, window, cx);
            return;
        }

        self.root = root;
        self.target = Some(target);
        self.install_patch(prepared, None, preserve, window, cx);
        if presentation.mode == DiffMode::Split && self.extent == DiffExtent::Regular {
            self.set_mode(presentation.mode, window, cx);
        }
    }

    fn refresh_split(
        &mut self,
        prepared: PreparedDiff,
        source: SplitSource,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let SplitState::Built(split) = &mut self.split else { return };
        let revision = self.revision;
        let prepare = cx.background_spawn(async move {
            let started = std::time::Instant::now();
            let document = source.prepare().map(Arc::new);
            crate::workspace::trace_git_phase("diff-split-prepare", started);
            document
        });
        let task = cx.spawn_in(window, async move |view, cx| {
            let document = prepare.await;
            let _ = view.update_in(cx, |this, window, cx| {
                if this.revision != revision {
                    return;
                }
                if let Some(document) = document {
                    if let Some(refresh) = this.split.take_refresh() {
                        this.install_patch(refresh.prepared, Some(document), true, window, cx);
                    }
                } else if this.split.fail_refresh() {
                    this.fade_pending_stage(cx);
                    cx.notify();
                }
            });
        });
        split.refresh = Some(PatchRefresh::new(prepared, task));
        cx.notify();
    }

    fn fade_pending_stage(&mut self, cx: &mut Context<Self>) {
        if let Some(marker) = self.pending_stage_feedback.take()
            && !cx.reduce_motion()
        {
            self.show_block_fade(&marker, None, DiffAction::Stage, cx);
            cx.notify();
        }
    }

    fn install_patch(
        &mut self,
        prepared: PreparedDiff,
        document: Option<Arc<SplitDocument>>,
        preserve: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old_split = preserve.then(|| self.split_entity().cloned()).flatten();
        let stage_destination = self.pending_stage_destination.take().filter(|_| preserve);
        let staged_marker = self.pending_stage_feedback.take().filter(|_| !cx.reduce_motion());
        let old_state = self.state.read(cx);
        let location = preserve.then(|| self.location.clone()).flatten();
        let visible = if !preserve || document.is_some() {
            None
        } else if let Some(split) = &old_split {
            split.read(cx).top_visible_line(cx)
        } else {
            viewport::unified_anchor(old_state, prepared.files.first())
        };

        self.revision += 1;
        if !preserve || (old_split.is_some() && document.is_none()) {
            self.block_feedback = None;
        }
        self.reset_document_interaction();
        self.reset_split();
        self.fingerprint = prepared.fingerprint;
        self.extent = prepared.extent;
        self.patch = prepared.patch;
        self.model = prepared.model;
        self.overview = prepared.overview;
        self.split = SplitState::ready(prepared.split_source);
        self.tool_error =
            prepared.partial_error.map(|error| i18n::partial_unavailable(error).into());
        self.state.update(cx, |state, cx| state.set_files(prepared.files, cx));

        let restored = if let Some(document) = document {
            self.create_split(document, window, cx);
            self.mode = DiffMode::Split;
            self.sync_split_context(cx);
            old_split.and_then(|old| {
                let split = self.split_entity()?;
                let restored =
                    split.update(cx, |split, cx| split.restore_viewport(&old, window, cx));
                if let Some(marker) = staged_marker {
                    let old = old.read(cx);
                    let shape = split
                        .read(cx)
                        .stage_transfer_from(old, &marker, window, cx)
                        .or_else(|| old.block_feedback_shape(&marker, cx));
                    self.block_feedback = shape
                        .map(|shape| cx.new(|cx| BlockFeedback::new(shape, DiffAction::Stage, cx)));
                }
                restored
            })
        } else {
            let position = visible.filter(|position| self.state.read(cx).has_line(position));
            if let Some(position) = &position {
                self.reveal_position(position.clone(), cx);
            }
            position
        };
        if preserve {
            if let Some(position) = stage_destination.filter(|position| {
                self.block_at(position).is_some() && self.has_position(position, cx)
            }) {
                self.advance_after_stage(position, window, cx);
            } else if let Some(position) = restored.or_else(|| {
                let position = location.filter(|position| self.has_position(position, cx))?;
                self.reveal_position(position.clone(), cx);
                Some(position)
            }) {
                self.set_location(position, cx);
            }
            self.refresh_search(cx);
        } else {
            self.choose_block(0, cx);
            self.update_search(cx);
        }
        cx.notify();
    }

    fn advance_after_stage(
        &mut self,
        position: DiffLinePosition,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.set_location(position.clone(), cx);
        let Some(split) = self.split_entity() else {
            self.reveal_position(position, cx);
            return;
        };
        let animation =
            self.block_feedback.as_ref().map(|feedback| feedback.read(cx).remaining(cx));
        let Some(delay) = animation.filter(|delay| !delay.is_zero()) else {
            split.update(cx, |split, cx| split.reveal_after_layout(position, cx));
            return;
        };
        let revision = self.revision;
        cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(delay).await;
            let _ = view.update_in(cx, |this, _, cx| {
                if this.revision == revision
                    && this.location.as_ref() == Some(&position)
                    && let Some(split) = this.split_entity()
                {
                    split.update(cx, |split, cx| split.reveal_after_layout(position, cx));
                }
            });
        })
        .detach();
    }

    fn has_position(&self, position: &DiffLinePosition, cx: &App) -> bool {
        self.split_entity().map_or_else(
            || self.state.read(cx).has_line(position),
            |split| split.read(cx).has_position(position),
        )
    }

    pub fn fingerprint(&self) -> Option<u64> {
        self.fingerprint
    }

    pub fn is_refreshing_patch(&self) -> bool {
        self.split.refresh().is_some()
    }

    fn has_patch(&self, fingerprint: Option<u64>) -> bool {
        fingerprint.is_some()
            && match self.split.refresh() {
                Some(refresh) => {
                    refresh.is_pending() && refresh.prepared.fingerprint() == fingerprint
                },
                None => self.fingerprint() == fingerprint,
            }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        self.root.clear();
        self.target = None;
        self.block_feedback = None;
        self.pending_stage_feedback = None;
        self.pending_stage_destination = None;
        self.patch = Arc::default();
        self.fingerprint = None;
        self.model = None;
        self.overview = None;
        self.extent = DiffExtent::Regular;
        self.reset_split();
        self.reset_document_interaction();
        self.state.update(cx, |state, cx| state.set_files([], cx));
        cx.notify();
    }

    fn reset_document_interaction(&mut self) {
        self.tool_error = None;
        self.selected_scope = None;
        self.selection_snapshot = None;
        self.selected_count = 0;
        self.current_block = None;
        self.location = None;
        self.clear_search_results();
    }

    fn reset_split(&mut self) {
        self.mode = DiffMode::Unified;
        self.split = SplitState::default();
    }

    pub fn write_in_flight(&self) -> bool {
        self.write_task.is_some()
    }

    pub fn mode(&self, _cx: &App) -> DiffMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: DiffMode, window: &mut Window, cx: &mut Context<Self>) {
        if mode == DiffMode::Unified {
            self.split.cancel_load();
            if let Some(refresh) = self.split.take_refresh() {
                self.install_patch(refresh.prepared, None, true, window, cx);
            }
            self.show_mode(mode, cx);
            return;
        }
        if self.split.entity().is_some() {
            self.show_mode(mode, cx);
            return;
        }
        let SplitState::Ready(source) = &self.split else { return };
        let input = source.clone();
        let revision = self.revision;
        let prepare = cx.background_spawn(async move { input.prepare().map(Arc::new) });
        let task = cx.spawn_in(window, async move |view, cx| {
            let result = prepare.await;
            let _ = view.update_in(cx, |this, window, cx| {
                if this.revision == revision && this.split.is_loading() {
                    if let Some(document) = result {
                        this.create_split(document, window, cx);
                        this.show_mode(DiffMode::Split, cx);
                    } else {
                        this.split = SplitState::failed();
                        cx.notify();
                    }
                }
            });
        });
        self.split = SplitState::loading(source.clone(), task);
        cx.notify();
    }

    fn create_split(
        &mut self,
        document: Arc<SplitDocument>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.state.read(cx).files().first().cloned() else { return };
        let split = cx.new(|cx| SplitDiff::new(document, &file, self.split_ratio, window, cx));
        let selection =
            cx.subscribe(&split, |this, origin, selection: &Option<SplitSelection>, cx| {
                if this.split_entity() == Some(&origin) {
                    this.set_split_selection(selection.as_ref(), cx);
                }
            });
        let resize = cx.subscribe(&split, |this, _, changed: &SplitChanged, cx| {
            this.split_ratio = changed.ratio();
            cx.notify();
        });
        self.split = SplitState::built(split, [selection, resize]);
    }

    fn show_mode(&mut self, mode: DiffMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.revision += 1;
            self.block_feedback = None;
            self.pending_stage_feedback = None;
            self.mode = mode;
            self.selected_scope = None;
            self.selection_snapshot = None;
            self.selected_count = 0;
            self.state.update(cx, |state, cx| state.set_selected_lines(None, cx));
            self.sync_split_context(cx);
            if let Some(position) = self.location.clone() {
                self.reveal_position(position, cx);
            }
            self.update_search(cx);
        }
        cx.notify();
    }

    pub fn has_source_lines(&self, cx: &App) -> bool {
        self.state.read(cx).files().iter().any(|file| file.source_lines().next().is_some())
    }

    pub fn line_stats(&self, cx: &App) -> LineStats {
        self.state.read(cx).files().iter().fold(LineStats::default(), |stats, file| {
            LineStats::new(
                stats.additions() + file.additions(),
                stats.deletions() + file.deletions(),
            )
        })
    }

    fn read_only(&self) -> bool {
        self.extent != DiffExtent::Regular
            || self.target.as_ref().is_none_or(|target| target.group.is_none())
    }

    pub fn split_available(&self) -> bool {
        self.split.is_available()
    }

    pub fn split_loading(&self) -> bool {
        self.split.is_loading()
    }

    pub fn block_count(&self) -> usize {
        self.model.as_ref().map_or(0, |model| model.blocks().len())
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self
            .split_entity()
            .map_or_else(|| self.state.focus_handle(cx), |split| split.focus_handle(cx));
        focus.focus(window, cx);
    }

    pub fn split_version_row(
        &self,
        row: gpui_kit::Div,
        original: gpui_kit::SharedString,
        modified: gpui_kit::SharedString,
        cx: &App,
    ) -> gpui_kit::Div {
        let version = || div().px_1p5().py_1();
        if let Some(split) = self.split_entity() {
            split.read(cx).columns(
                row,
                version().truncate().child(original),
                div().h_full(),
                version().truncate().child(modified),
            )
        } else {
            row.child(
                version().w_1_2().border_r_1().border_color(cx.theme().border).child(original),
            )
            .child(version().w_1_2().child(modified))
        }
    }

    fn split_entity(&self) -> Option<&Entity<SplitDiff>> {
        self.split.entity().filter(|_| self.mode == DiffMode::Split)
    }

    fn on_state_changed(&mut self, cx: &mut Context<Self>) {
        self.selection_changed(cx);
        cx.notify();
    }

    fn sync_split_context(&self, cx: &mut gpui_kit::App) {
        if let Some(split) = self.split_entity() {
            let lines = self.state.read(cx).context_lines();
            split.update(cx, |split, cx| split.set_context(lines, cx));
        }
    }

    fn highlight_split_matches(&self, cx: &mut gpui_kit::App) {
        if let Some(split) = self.split_entity() {
            let active = self.match_index.and_then(|index| self.matches.get(index));
            split.update(cx, |split, cx| {
                split.highlight_matches(&self.matches, active, cx);
            });
        }
    }

    fn reveal_position(&self, position: DiffLinePosition, cx: &mut Context<Self>) {
        if let Some(split) = self.split_entity() {
            split.update(cx, |split, cx| split.reveal(&position, cx));
        } else {
            self.state.update(cx, |state, cx| state.scroll_to_line(position, cx));
        }
    }
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.render_document(cx);
        let error = self.tool_error.clone();
        v_flex()
            .id("arbor-diff-view")
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(theme::editor_surface(cx))
            .text_color(theme::editor_foreground(cx))
            .capture_action(cx.listener(|this, _: &Search, window, cx| {
                this.show_search(window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                if !action.secondary
                    && this.search_open
                    && this.search_input.focus_handle(cx).is_focused(window)
                {
                    this.move_match(action.shift, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.search_open {
                    this.close_search(window, cx);
                    cx.stop_propagation();
                }
            }))
            .children(self.preview_notice(cx))
            .when(self.search_open, |view| view.child(self.render_search(window, cx)))
            .when_some(error, |view, error| {
                view.child(
                    div()
                        .px_3()
                        .py_0p5()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .whitespace_normal()
                        .child(error),
                )
            })
            .child(div().flex_1().min_w_0().min_h_0().child(body))
    }
}
