use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::diff::{DiffLinePosition, DiffSide};
use gpui_kit::component::input::{
    Editor, EditorState, FoldRange, GutterDecoration, LineDecoration, LineDecorationProvider,
    OverviewRulerDecoration, OverviewRulerLane, RangeDecoration, RangeDecorationStyle, RopeExt,
    TabSize,
};
use gpui_kit::component::{ActiveTheme, Side, Theme};
use gpui_kit::{
    App, AppContext, Context, Entity, Hsla, SharedString, Styled, Subscription, Window, relative,
};

use crate::changes::diff::continuous::document::ContinuousDocument;
use crate::repository::MoveBlock;

pub struct Pane {
    editor: Entity<EditorState>,
    path: SharedString,
    rows: Rc<PaneRows>,
    folds: Rc<RefCell<ContextFolds>>,
    _subscriptions: [Subscription; 2],
}

impl Pane {
    pub fn new(
        side: DiffSide,
        document: Arc<ContinuousDocument>,
        moves: Arc<Vec<MoveBlock>>,
        path: SharedString,
        language: SharedString,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let editor = cx.new(|cx| {
            let gutter = match side {
                DiffSide::Original => Side::Right,
                DiffSide::Modified => Side::Left,
            };
            let mut state = EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .gutter_side(gutter)
                .soft_wrap(false)
                .tab_size(pane_tab_size())
                .scroll_beyond_last_line(Some(0))
                .scroll_bounce(false)
                .context_menu(false)
                .searchable(false)
                .active_line_only_when_focused(true)
                .default_value(document.text(side).to_owned());
            state.set_readonly(true, cx);
            state
        });
        let rows = Rc::new(PaneRows::new(side, document, moves));
        let theme = rows.install(&editor, cx);
        let folds = Rc::new(RefCell::new(ContextFolds::default()));
        let observed = folds.clone();
        let parse = cx.observe(&editor, move |editor, cx| {
            let mut plan = observed.borrow_mut();
            if plan.missing_from(editor.read(cx).fold_candidates()) {
                editor.update(cx, |state, cx| {
                    plan.syntax = state.fold_candidates().to_vec();
                    plan.apply(state, cx);
                });
            }
        });
        Self { editor, path, rows, folds, _subscriptions: [theme, parse] }
    }

    pub fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    pub fn element(&self, cx: &App) -> Editor {
        Editor::new(&self.editor)
            .readonly(true)
            .bordered(false)
            .appearance(false)
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(cx.theme().mono_font_size)
            .aria_label(self.path.clone())
            .h(relative(1.))
            .bg(crate::theme::editor_surface(cx))
    }

    pub fn set_context(&self, context: Option<usize>, cx: &mut App) {
        if self.folds.borrow().context == context {
            return;
        }
        self.editor.update(cx, |state, cx| {
            let mut plan = self.folds.borrow_mut();
            if plan.custom.is_empty() || plan.missing_from(state.fold_candidates()) {
                plan.syntax = state.fold_candidates().to_vec();
            }
            let last = state.text().lines_len().saturating_sub(1);
            plan.context = context;
            plan.custom = context
                .into_iter()
                .flat_map(|width| self.rows.document.context_folds(self.rows.side, width))
                .filter_map(|hidden| {
                    let start = hidden.start.saturating_sub(1);
                    let end = hidden.end.min(last);
                    (start + 1 < end).then(|| FoldRange::new(start, end))
                })
                .collect();
            state.unfold_all(cx);
            plan.apply(state, cx);
        });
    }

    pub fn highlight_matches(
        &self,
        positions: &[DiffLinePosition],
        active: Option<&DiffLinePosition>,
        cx: &mut App,
    ) {
        let count = self.rows.document.row_count(self.rows.side);
        let row = |p: &DiffLinePosition| {
            (p.side() == self.rows.side && p.path() == &self.path && p.line() <= count)
                .then(|| p.line() - 1)
        };
        let search = SearchRows::new(positions, active, row);
        if *self.rows.search.borrow() != search {
            self.rows.search.replace(search);
            cx.notify(self.editor.entity_id());
        }
    }
}

#[derive(Default, PartialEq, Eq)]
struct SearchRows {
    hits: Vec<usize>,
    active: Option<usize>,
}

impl SearchRows {
    fn new(
        positions: &[DiffLinePosition],
        active: Option<&DiffLinePosition>,
        row: impl Fn(&DiffLinePosition) -> Option<usize>,
    ) -> Self {
        let active = active.and_then(&row);
        let mut hits = Vec::new();
        if positions.len() <= 128 {
            hits.extend(positions.iter().filter_map(row).filter(|r| Some(*r) != active));
            hits.sort_unstable();
            hits.dedup();
        }
        Self { hits, active }
    }
}

#[derive(Default)]
struct ContextFolds {
    context: Option<usize>,
    custom: Vec<FoldRange>,
    syntax: Vec<FoldRange>,
}

impl ContextFolds {
    fn missing_from(&self, candidates: &[FoldRange]) -> bool {
        self.custom.iter().any(|fold| {
            candidates
                .binary_search_by_key(&fold.start_line, |r| r.start_line)
                .ok()
                .map(|i| &candidates[i])
                != Some(fold)
        })
    }

    fn candidates(&self) -> Vec<FoldRange> {
        self.custom.iter().chain(&self.syntax).copied().collect()
    }

    fn apply(&self, state: &mut EditorState, cx: &mut Context<EditorState>) {
        state.apply_highlighter_fold_candidates(self.candidates(), cx);
        state.set_initial_folded_lines(self.custom.iter().map(|fold| fold.start_line), cx);
    }
}

struct PaneRows {
    side: DiffSide,
    document: Arc<ContinuousDocument>,
    move_rows: Vec<Range<usize>>,
    search: RefCell<SearchRows>,
}

impl PaneRows {
    fn new(side: DiffSide, document: Arc<ContinuousDocument>, moves: Arc<Vec<MoveBlock>>) -> Self {
        let move_rows = moves
            .iter()
            .filter_map(|block| {
                let (start, end) = match side {
                    DiffSide::Original => (block.original_start(), block.original_end()),
                    DiffSide::Modified => (block.modified_start(), block.modified_end()),
                };
                let start = start.checked_sub(1)? as usize;
                Some(start..end as usize)
            })
            .collect();
        Self { side, document, move_rows, search: RefCell::default() }
    }

    fn move_range_at(&self, row: usize) -> Option<&Range<usize>> {
        self.move_rows.iter().find(|range| range.contains(&row))
    }

    fn row_at_byte(&self, offset: usize) -> usize {
        let text = self.document.text(self.side);
        let offset = offset.min(text.len());
        text[..offset].bytes().filter(|byte| *byte == b'\n').count()
    }

    fn is_moved_byte_range(&self, range: &Range<usize>) -> bool {
        self.move_range_at(self.row_at_byte(range.start)).is_some()
    }

    fn other(&self) -> DiffSide {
        match self.side {
            DiffSide::Original => DiffSide::Modified,
            DiffSide::Modified => DiffSide::Original,
        }
    }

    fn install(self: &Rc<Self>, editor: &Entity<EditorState>, cx: &mut App) -> Subscription {
        let (inline, gutter, ruler, bands) = editor.update(cx, |state, cx| {
            let bands: Vec<_> = self
                .document
                .changes()
                .iter()
                .map(|band| {
                    let rows = band.rows(self.side);
                    let text = state.text();
                    let bytes =
                        text.line_start_offset(rows.start)..text.line_start_offset(rows.end);
                    (bytes, rows.len() < band.rows(self.other()).len())
                })
                .collect();
            state.create_line_decorations_collection(self.clone(), cx);
            (
                state.create_range_decorations_collection(Vec::new(), cx),
                state.create_gutter_decorations_collection(Vec::new(), cx),
                state.create_overview_ruler_decorations_collection(Vec::new(), cx),
                bands,
            )
        });
        let rows = self.clone();
        let mut previous = None;
        let mut paint = move |cx: &mut App| {
            let color = side_color(rows.side, cx.theme());
            let missing = side_color(rows.other(), cx.theme());
            if previous.replace((color, missing)) == Some((color, missing)) {
                return;
            }
            inline.set(
                rows.document
                    .changes()
                    .iter()
                    .flat_map(|band| band.inline_spans(rows.side))
                    .filter(|range| !rows.is_moved_byte_range(range))
                    .map(|range| {
                        RangeDecoration::new(range.clone())
                            .with_style(RangeDecorationStyle::Fill)
                            .with_color(color.opacity(0.32))
                    })
                    .collect(),
                cx,
            );
            gutter.set(
                bands
                    .iter()
                    .filter(|(bytes, shorter)| {
                        *shorter && rows.move_range_at(rows.row_at_byte(bytes.start)).is_none()
                    })
                    .map(|(bytes, _)| {
                        GutterDecoration::new(bytes.end..bytes.end).with_color(missing)
                    })
                    .collect(),
                cx,
            );
            ruler.set(
                bands
                    .iter()
                    .map(|(bytes, _)| {
                        OverviewRulerDecoration::new(bytes.clone())
                            .with_lane(OverviewRulerLane::Left)
                            .with_color(if bytes.is_empty() { missing } else { color })
                    })
                    .collect(),
                cx,
            );
        };
        paint(cx);
        cx.observe_global::<Theme>(paint)
    }

    fn decorations(&self, visible: Range<usize>, theme: &Theme) -> Vec<LineDecoration> {
        let changes = self.document.changes();
        let first = changes.partition_point(|band| band.rows(self.side).end <= visible.start);
        let tint = side_color(self.side, theme);
        let base = crate::theme::editor_surface_theme(theme);
        let paired = base.blend(theme.info.opacity(0.12));
        let unpaired = base.blend(tint.opacity(0.12));
        let moved_accent = crate::theme::moved_accent_theme(theme);
        let moved_background = base.blend(moved_accent.opacity(0.13));
        let moved_head_background = base.blend(moved_accent.opacity(0.20));
        let moved_foreground = moved_accent;
        let icon = match self.side {
            DiffSide::Original => IconName::Minus,
            DiffSide::Modified => IconName::Plus,
        }
        .path();
        let move_icon = IconName::ArrowRightLeft.path();
        let mut lines = Vec::new();
        for band in &changes[first..] {
            let rows = band.rows(self.side);
            if rows.start >= visible.end {
                break;
            }
            let split = rows.start + rows.len().min(band.rows(self.other()).len());
            for row in rows.start.max(visible.start)..rows.end.min(visible.end) {
                let decoration = if let Some(range) = self.move_range_at(row) {
                    let is_head = row == range.start;
                    let background = if is_head { moved_head_background } else { moved_background };
                    let decoration = LineDecoration::new(row).with_background(background);
                    if is_head {
                        decoration.with_gutter_icon(move_icon.clone(), moved_foreground)
                    } else {
                        decoration
                    }
                } else {
                    let (bg, fg) =
                        if row < split { (paired, theme.info) } else { (unpaired, tint) };
                    LineDecoration::new(row).with_background(bg).with_gutter_icon(icon.clone(), fg)
                };
                lines.push(decoration);
            }
        }
        let search = self.search.borrow();
        let hit = |row, opacity| {
            LineDecoration::new(row).with_background(base.blend(theme.primary.opacity(opacity)))
        };
        lines.extend(
            search.hits.iter().copied().filter(|r| visible.contains(r)).map(|r| hit(r, 0.18)),
        );
        if let Some(row) = search.active.filter(|r| visible.contains(r)) {
            lines.push(hit(row, 0.4));
        }
        lines
    }
}

impl LineDecorationProvider for PaneRows {
    fn has_gutter_icons(&self) -> bool {
        true
    }

    fn line_decorations(&self, visible: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        self.decorations(visible, cx.theme())
    }
}

fn side_color(side: DiffSide, theme: &Theme) -> Hsla {
    match side {
        DiffSide::Original => theme.danger,
        DiffSide::Modified => theme.success,
    }
}

#[expect(
    clippy::field_reassign_with_default,
    reason = "TabSize only exposes its Default constructor"
)]
fn pane_tab_size() -> TabSize {
    let mut tab = TabSize::default();
    tab.tab_size = 4;
    tab
}
