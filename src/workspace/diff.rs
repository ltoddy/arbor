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
    IntoElement, ParentElement as _, Render, Styled as _, Subscription, Task, Window, div,
};

use self::split::{CENTERED_SPLIT, SplitChanged, SplitDiff, SplitSelection};
use self::split_document::SplitDocument;
use self::unified_overview::UnifiedOverview;
use crate::repository::{ChangeGroup, DiffAction, DiffBundle, DiffPatch};
use crate::{i18n, theme};

mod content;
mod patch_actions;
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
    pub fn new(path: PathBuf, group: Option<ChangeGroup>) -> Self {
        Self { path, group }
    }
}

#[derive(Clone, Debug)]
pub struct DiffChangeApplied {
    root: PathBuf,
    path: PathBuf,
    group: ChangeGroup,
    action: DiffAction,
}

impl DiffChangeApplied {
    fn new(
        root: impl Into<PathBuf>,
        path: impl Into<PathBuf>,
        group: ChangeGroup,
        action: DiffAction,
    ) -> Self {
        Self { root: root.into(), path: path.into(), group, action }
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
    split: Option<(Entity<SplitDiff>, [Subscription; 2])>,
    split_ratio: f32,
    tool_error: Option<String>,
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
        let state = cx.new(|cx| DiffState::new([], cx).with_mode(mode).with_context_lines(None));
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
        root: PathBuf,
        bundle: DiffBundle,
        target: DiffTarget,
        preserve_location: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stage_destination = self.pending_stage_destination.take().filter(|_| {
            preserve_location && self.root == root && self.target.as_ref() == Some(&target)
        });
        self.revision += 1;
        self.root = root;
        self.target = Some(target);
        self.mode = self.state.read(cx).mode();
        let preserved_location = preserve_location.then(|| self.location.clone()).flatten();
        self.reset_document_interaction();

        let (files, display_patch, operation_patch) = bundle.into_parts();
        self.patch = Arc::new(operation_patch);
        self.model = if self.patch.is_empty() {
            None
        } else {
            match DiffPatch::parse(self.patch.as_str()) {
                Ok(model) => {
                    if let Some(message) = model.partial_error() {
                        self.tool_error = Some(i18n::partial_unavailable(message));
                    }
                    Some(Arc::new(model))
                },
                Err(error) => {
                    self.tool_error = Some(i18n::partial_unavailable(error.to_string()));
                    None
                },
            }
        };

        let parsed = if display_patch.as_bytes().contains(&0) {
            None
        } else {
            git2::Diff::from_buffer(display_patch.as_bytes()).ok()
        };
        self.overview = parsed.as_ref().and_then(UnifiedOverview::from_diff).map(Arc::new);

        let document = match files.first() {
            Some(file) if !requires_unified_view(file) => parsed
                .as_ref()
                .and_then(SplitDocument::from_diff)
                .filter(|doc| {
                    doc.row_count(DiffSide::Original) > 0 && doc.row_count(DiffSide::Modified) > 0
                })
                .map(Arc::new),
            _ => None,
        };
        self.split = document.zip(files.first()).map(|(document, file)| {
            let split = cx.new(|cx| SplitDiff::new(document, file, self.split_ratio, window, cx));
            let selection =
                cx.subscribe(&split, |this, _origin, selection: &Option<SplitSelection>, cx| {
                    if this.split_entity().is_some() {
                        this.set_split_selection(selection.as_ref(), cx);
                    }
                });
            let resize = cx.subscribe(&split, |this, _, changed: &SplitChanged, cx| {
                this.split_ratio = changed.ratio();
                cx.notify();
            });
            (split, [selection, resize])
        });

        self.state.update(cx, |state, cx| state.set_files(files, cx));
        self.sync_split_context(cx);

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
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        self.root.clear();
        self.target = None;
        self.patch = Arc::default();
        self.model = None;
        self.overview = None;
        self.split = None;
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

    pub fn mode(&self, cx: &App) -> DiffMode {
        self.state.read(cx).mode()
    }

    pub fn set_mode(&self, mode: DiffMode, cx: &mut App) {
        self.state.update(cx, |state, cx| state.set_mode(mode, cx));
    }

    pub fn changed_lines(&self, cx: &App) -> usize {
        self.state.read(cx).files().iter().map(|file| file.additions() + file.deletions()).sum()
    }

    fn read_only(&self) -> bool {
        self.target.as_ref().is_none_or(|target| target.group.is_none())
    }

    pub fn split_available(&self) -> bool {
        self.split.is_some()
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
        let mode = self.state.read(cx).mode();
        let mode_changed = mode != self.mode;
        self.mode = mode;
        if mode_changed {
            self.sync_split_context(cx);
            self.highlight_split_matches(cx);
            if let Some(position) = self.location.clone() {
                self.reveal_position(position, cx);
            }
        }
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
