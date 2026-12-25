use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::diff::{
    DiffFile, DiffFileStatus, DiffLinePosition, DiffLineRange, DiffMode, DiffSide, DiffState,
};
use gpui_kit::component::input::{Enter, Escape, InputEvent, InputState, Search};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window,
    div,
};

pub use self::prepared::PreparedDiff;
use self::prepared::SplitSource;
use self::split::{CENTERED_SPLIT, SplitChanged, SplitDiff, SplitSelection};
use self::split_document::SplitDocument;
use self::unified_overview::UnifiedOverview;
use crate::repository::{ChangeGroup, DiffAction, DiffExtent, DiffPatch, LineStats};
use crate::{i18n, theme};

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
        Self { root, path, group, action, success: true }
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

pub struct DiffView {
    state: Entity<DiffState>,
    _state_subscription: Subscription,
    root: PathBuf,
    target: Option<DiffTarget>,
    revision: u64,
    mode: DiffMode,
    patch: Arc<String>,
    model: Option<Arc<DiffPatch>>,
    overview: Option<Arc<UnifiedOverview>>,
    extent: DiffExtent,
    split_source: Option<SplitSource>,
    split_task: Option<Task<()>>,
    split_failed: bool,
    split: Option<(Entity<SplitDiff>, [Subscription; 2])>,
    split_ratio: f32,
    tool_error: Option<SharedString>,
    selected_scope: Option<crate::repository::PatchScope>,
    selection_snapshot: Option<DiffLineRange>,
    selected_count: usize,
    current_block: Option<usize>,
    location: Option<DiffLinePosition>,
    pending_stage_destination: Option<DiffLinePosition>,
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
            model: None,
            overview: None,
            extent: DiffExtent::Regular,
            split_source: None,
            split_task: None,
            split_failed: false,
            split: None,
            split_ratio: CENTERED_SPLIT,
            tool_error: None,
            selected_scope: None,
            selection_snapshot: None,
            selected_count: 0,
            current_block: None,
            location: None,
            pending_stage_destination: None,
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
        let stage_destination = self.pending_stage_destination.take().filter(|_| {
            presentation.preserve_location
                && self.root == root
                && self.target.as_ref() == Some(&target)
        });
        self.revision += 1;
        self.root = root;
        self.target = Some(target);
        let preserved_location =
            presentation.preserve_location.then(|| self.location.clone()).flatten();
        self.reset_document_interaction();
        self.reset_split();
        let files = prepared.install(self);
        self.state.update(cx, |state, cx| state.set_files(files, cx));

        let next_block = stage_destination.as_ref().and_then(|position| self.block_at(position));
        if let Some(index) = next_block {
            self.choose_block(index, cx);
        } else if let Some(position) = preserved_location {
            self.set_location(position.clone(), cx);
            self.reveal_position(position, cx);
        } else {
            self.current_block =
                self.model.as_ref().filter(|model| !model.blocks().is_empty()).map(|_| 0);
            if self.current_block.is_some() {
                self.choose_block(0, cx);
            }
        }
        self.update_search(cx);
        if presentation.mode == DiffMode::Split && self.extent == DiffExtent::Regular {
            self.set_mode(presentation.mode, window, cx);
        }
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        self.root.clear();
        self.target = None;
        self.patch = Arc::default();
        self.model = None;
        self.overview = None;
        self.extent = DiffExtent::Regular;
        self.reset_split();
        self.pending_stage_destination = None;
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
        self.split_task = None;
        self.split_source = None;
        self.split_failed = false;
        self.split = None;
    }

    pub fn write_in_flight(&self) -> bool {
        self.write_task.is_some()
    }

    pub fn mode(&self, _cx: &App) -> DiffMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: DiffMode, window: &mut Window, cx: &mut Context<Self>) {
        if mode == DiffMode::Unified {
            self.split_task = None;
            self.show_mode(mode, cx);
            return;
        }
        if self.split.is_some() {
            self.show_mode(mode, cx);
            return;
        }
        if self.split_task.is_some() || self.split_failed {
            return;
        }
        let Some(source) = self.split_source.clone() else { return };
        let revision = self.revision;
        let prepare = cx.background_spawn(async move { source.prepare().map(Arc::new) });
        self.split_task = Some(cx.spawn_in(window, async move |view, cx| {
            let result = prepare.await;
            let _ = view.update_in(cx, |this, window, cx| {
                if this.revision == revision {
                    this.split_task = None;
                    this.install_split(result, window, cx);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn install_split(
        &mut self,
        document: Option<Arc<SplitDocument>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((document, file)) = document.zip(self.state.read(cx).files().first().cloned())
        else {
            self.split_failed = true;
            return;
        };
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
        self.split = Some((split, [selection, resize]));
        self.show_mode(DiffMode::Split, cx);
    }

    fn show_mode(&mut self, mode: DiffMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.revision += 1;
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
        self.split.is_some() || (self.split_source.is_some() && !self.split_failed)
    }

    pub fn split_loading(&self) -> bool {
        self.split_task.is_some()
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
        self.split.as_ref().filter(|_| self.mode == DiffMode::Split).map(|(entity, _)| entity)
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

fn requires_unified_view(file: &DiffFile) -> bool {
    file.is_binary()
        || matches!(
            file.status(),
            DiffFileStatus::Added
                | DiffFileStatus::Deleted
                | DiffFileStatus::Conflicted
                | DiffFileStatus::Unchanged
        )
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
