use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::{ScrollBounce, Tree, TreeEntry, TreeEvent, TreeItem, TreeState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, div, relative, rems,
};

use crate::i18n;
use crate::repository::RefEntry;
use crate::workspace::file_list::file_list_note;
use crate::workspace::history::HistoryView;

const ALL_REFS: &str = "all-refs";
const INDENT: f32 = 1.125;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefKey {
    name: SharedString,
    kind: &'static str,
}

impl RefKey {
    fn new(entry: &RefEntry) -> Self {
        Self { name: SharedString::from(entry.name()), kind: entry.kind() }
    }

    fn element_id(&self) -> SharedString {
        format!("ref:{}:{}", self.kind, self.name).into()
    }

    pub fn name(&self) -> &SharedString {
        &self.name
    }

    pub fn matches(&self, entry: &RefEntry) -> bool {
        self.kind == entry.kind() && self.name.as_str() == entry.name()
    }
}

struct RefLeaf {
    key: RefKey,
    label: SharedString,
    icon: IconName,
    status: Option<&'static str>,
}

impl RefLeaf {
    fn new(entry: &RefEntry, label: impl Into<SharedString>) -> Self {
        let (icon, status) = if entry.is_current_branch() {
            (IconName::CircleCheck, Some(i18n::current_branch()))
        } else if entry.is_remote_default() {
            (IconName::Star, Some(i18n::remote_default_branch()))
        } else {
            let icon = if entry.kind() == "Tags" { IconName::Tag } else { IconName::GitBranch };
            (icon, None)
        };
        Self { key: RefKey::new(entry), label: label.into(), icon, status }
    }

    fn accessibility_label(&self) -> SharedString {
        if let Some(status) = self.status {
            format!("{} · {status}", self.key.name()).into()
        } else if self.key.kind == "HEAD" {
            self.label.clone()
        } else {
            self.key.name.clone()
        }
    }
}

#[derive(Default)]
struct RefGroup<'name> {
    leaves: Vec<TreeItem>,
    groups: BTreeMap<&'name str, Self>,
    has_marked_ref: bool,
}

impl<'name> RefGroup<'name> {
    fn insert(&mut self, path: impl Iterator<Item = &'name str>, item: TreeItem, leaf: &RefLeaf) {
        let mut group = self;
        let marked = leaf.status.is_some();
        group.has_marked_ref |= marked;
        for part in path {
            group = group.groups.entry(part).or_default();
            group.has_marked_ref |= marked;
        }
        group.leaves.push(item);
    }

    fn into_item(
        self,
        id: String,
        label: impl Into<SharedString>,
        expansion: &HashMap<SharedString, bool>,
        searching: bool,
        open_levels: usize,
    ) -> Option<TreeItem> {
        if self.leaves.is_empty() && self.groups.is_empty() {
            return None;
        }
        let id = SharedString::from(id);
        let expanded = searching
            || expansion.get(&id).copied().unwrap_or(open_levels > 0 || self.has_marked_ref);
        let groups = self.groups.into_iter().filter_map(|(name, group)| {
            let segment = name.replace('%', "%25").replace('/', "%2F");
            group.into_item(
                format!("{id}/{segment}"),
                name,
                expansion,
                searching,
                open_levels.saturating_sub(1),
            )
        });
        Some(
            TreeItem::new(id.clone(), label)
                .expanded(expanded)
                .children(self.leaves)
                .children(groups),
        )
    }
}

pub struct RefTree {
    state: Entity<TreeState>,
    expansion: HashMap<SharedString, bool>,
    leaves: Rc<HashMap<SharedString, RefLeaf>>,
    empty: bool,
}

impl RefTree {
    pub fn new(cx: &mut App) -> Self {
        let state = cx.new(|cx| TreeState::new(cx));
        let _ = state.read(cx).focus_handle(cx).tab_stop(true);
        Self { state, expansion: HashMap::new(), leaves: Rc::default(), empty: true }
    }

    pub fn state(&self) -> &Entity<TreeState> {
        &self.state
    }

    pub fn clear_expansion(&mut self) {
        self.expansion.clear();
    }

    pub fn remember_expansion(&mut self, event: &TreeEvent) {
        match event {
            TreeEvent::Expanded(id) => self.expansion.insert(id.clone(), true),
            TreeEvent::Collapsed(id) => self.expansion.insert(id.clone(), false),
        };
    }

    pub fn selection(&self, cx: &App) -> Option<Option<RefKey>> {
        let item = self.state.read(cx).selected_item()?;
        if item.id.as_str() == ALL_REFS {
            Some(None)
        } else {
            self.leaves.get(&item.id).map(|leaf| Some(leaf.key.clone()))
        }
    }

    pub fn rebuild(
        &mut self,
        refs: &[RefEntry],
        query: impl AsRef<str>,
        selected: Option<&RefKey>,
        cx: &mut App,
    ) {
        let query = query.as_ref();
        let searching = !query.is_empty();
        let mut items = Vec::new();
        let mut leaves = HashMap::new();
        let mut sections = BTreeMap::<_, RefGroup>::new();
        if i18n::all_refs().to_lowercase().contains(query) {
            items.push(TreeItem::new(ALL_REFS, i18n::all_refs()));
        }
        for entry in refs {
            if entry.is_remote_head_alias() {
                continue;
            }
            let name = entry.name();
            let kind = entry.kind();
            let head_label =
                if entry.is_detached_head() { i18n::detached_head() } else { i18n::current_head() };
            if searching
                && !name.to_lowercase().contains(query)
                && !i18n::ref_kind(kind).to_lowercase().contains(query)
                && !(kind == "HEAD" && head_label.to_lowercase().contains(query))
                && !(entry.is_remote_default()
                    && entry.remote_name().is_some_and(|remote| {
                        format!("{remote}/HEAD").to_lowercase().contains(query)
                    }))
            {
                continue;
            }
            let remote = entry.remote_name();
            let path = remote
                .and_then(|remote| name.strip_prefix(remote)?.strip_prefix('/'))
                .unwrap_or(name);
            let (namespace, label) =
                path.rsplit_once('/').map_or((None, path), |(prefix, label)| (Some(prefix), label));
            let leaf = RefLeaf::new(entry, if kind == "HEAD" { head_label } else { label });
            let id = leaf.key.element_id();
            let item = TreeItem::new(id.clone(), leaf.accessibility_label());
            if kind == "HEAD" {
                items.push(item);
            } else {
                let folders = remote
                    .into_iter()
                    .chain(namespace.into_iter().flat_map(|prefix| prefix.split('/')));
                sections.entry(kind).or_default().insert(folders, item, &leaf);
            }
            leaves.insert(id, leaf);
        }
        items.extend(sections.into_iter().filter_map(|(kind, group)| {
            group.into_item(
                format!("group:{kind}"),
                i18n::ref_kind(kind),
                &self.expansion,
                searching,
                if kind == "Remote" { 3 } else { 1 },
            )
        }));
        self.empty = items.is_empty();
        self.leaves = Rc::new(leaves);
        let selected = selected.map_or_else(|| ALL_REFS.into(), RefKey::element_id);
        self.state.update(cx, |state, cx| {
            state.set_items(items, cx);
            let ix = state.index_of(&selected);
            state.set_selected_index(ix, cx);
            state.scroll_to_item(ix.unwrap_or_default(), ScrollStrategy::Top);
        });
    }
}

impl HistoryView {
    pub fn render_refs(&self, cx: &Context<Self>) -> impl IntoElement {
        let state = self.refs.state();
        let active = self.selected_ref.as_ref().map_or_else(|| ALL_REFS.into(), RefKey::element_id);
        let leaves = Rc::clone(&self.refs.leaves);
        let focus = state.read(cx).focus_handle(cx);
        let scroll = state.read(cx).scroll_handle().clone();
        let tree = Tree::new(state)
            .size_full()
            .list_style(StyleRefinement::default().size_full())
            .item(move |_, entry, state, window, cx| {
                ref_row(
                    entry,
                    leaves.get(&entry.item().id),
                    entry.item().id == active,
                    state.is_selected() && focus.is_focused(window),
                    cx,
                )
                .into_any_element()
            });
        div()
            .id("history-refs")
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && !event.keystroke.modifiers.modified()
                    && this.refs.state().read(cx).focus_handle(cx).is_focused(window)
                    && this.selected_ref.take().is_some()
                {
                    this.filter_refs(cx);
                    this.filter_commits(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(ScrollBounce::new("history-ref-scroll", &scroll, tree))
            .vertical_scrollbar(&scroll)
            .children(self.refs.empty.then(|| {
                div()
                    .absolute()
                    .inset_0()
                    .child(file_list_note(SharedString::new_static(i18n::no_matching_refs()), cx))
            }))
    }
}

fn ref_row(
    entry: &TreeEntry,
    leaf: Option<&RefLeaf>,
    active: bool,
    focused: bool,
    cx: &App,
) -> impl IntoElement {
    let colors = cx.theme();
    let item = entry.item();
    let label = leaf.map_or_else(|| item.label.clone(), |leaf| leaf.label.clone());
    let tooltip = item.label.clone();
    let is_folder = entry.is_folder();
    let depth = entry.depth();
    let indent = rems(INDENT * depth as f32);
    let icon = if depth > 0 && is_folder {
        Some((IconName::Folder, colors.muted_foreground))
    } else if depth > 0 {
        leaf.map(|leaf| {
            (
                leaf.icon,
                if leaf.status.is_some() { colors.primary } else { colors.muted_foreground },
            )
        })
    } else {
        None
    };
    div().pl_1().pr_2().child(
        h_flex()
            .id(item.id.clone())
            .relative()
            .w_full()
            .h_6()
            .min_w_0()
            .pl_1()
            .pr_1()
            .rounded_md()
            .overflow_hidden()
            .text_sm()
            .bg(if active { colors.list_active } else { colors.transparent })
            .hover(move |style| if active { style } else { style.bg(colors.list_hover) })
            .active(move |style| style.bg(colors.button_active))
            .children((0..depth).map(|level| {
                div()
                    .absolute()
                    .h_full()
                    .left(rems(0.25 + 0.375 + INDENT * level as f32))
                    .border_l_1()
                    .border_color(colors.border)
            }))
            .child(div().w(indent).max_w(relative(0.55)).flex_shrink_0())
            .child(h_flex().w_3().flex_shrink_0().justify_center().children(is_folder.then(|| {
                let icon = if entry.is_expanded() {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                };
                Icon::new(icon).size_3().text_color(colors.muted_foreground)
            })))
            .child(
                h_flex()
                    .min_w_0()
                    .flex_1()
                    .ml_1()
                    .gap_1()
                    .children(icon.map(|(icon, color)| {
                        Icon::new(icon).size_3p5().flex_shrink_0().text_color(color)
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .when(depth > 0, |text| {
                                text.font_family(colors.mono_font_family.clone())
                            })
                            .when(active || (is_folder && depth == 0), |text| text.font_medium())
                            .child(label),
                    ),
            )
            .children(focused.then(|| {
                div().absolute().inset_0().rounded_md().border_1().border_color(colors.ring)
            }))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx)),
    )
}
