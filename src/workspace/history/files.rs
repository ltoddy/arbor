use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use git2::Delta;
use gpui_kit::assets::IconName;
use gpui_kit::base::{ScrollBounce, Tree, TreeEntry, TreeEntryState, TreeItem, TreeState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, Div, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, ScrollStrategy,
    SharedString, Stateful, StatefulInteractiveElement as _, StyleRefinement, Styled as _, div,
    relative,
};

use crate::i18n;
use crate::repository::{CommitFile, LineStats};
use crate::workspace::file_list::file_list_note;
use crate::workspace::history::HistoryView;
use crate::workspace::labels::{diff_path, file_status_trailing, total_line_stats};

const ROOT_ID: &str = "commit-files-root";

#[derive(Debug)]
enum FileRow {
    Folder {
        name: SharedString,
        path: SharedString,
        count: usize,
    },
    File {
        name: SharedString,
        path: SharedString,
        status: Delta,
        status_label: &'static str,
        icon: IconName,
        position: usize,
    },
}

impl FileRow {
    fn folder(name: String, path: impl AsRef<Path>, count: usize) -> Self {
        let path = path.as_ref();
        Self::Folder { name: name.into(), path: path.display().to_string().into(), count }
    }

    fn file(file: &CommitFile, position: usize) -> Self {
        let path = file.path();
        Self::File {
            name: path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
                .into(),
            path: diff_path(path, file.previous_path()),
            status: file.status(),
            status_label: file.status_label(),
            icon: file_icon(path),
            position,
        }
    }

    fn name(&self) -> &SharedString {
        match self {
            Self::File { name, .. } | Self::Folder { name, .. } => name,
        }
    }

    fn description(&self) -> SharedString {
        match self {
            Self::Folder { path, count, .. } => {
                format!("{path}, {}", i18n::file_count(*count)).into()
            },
            Self::File { path, status_label, .. } => {
                format!("{path}, {}", i18n::status(status_label)).into()
            },
        }
    }

    fn position(&self) -> Option<usize> {
        match self {
            Self::File { position, .. } => Some(*position),
            Self::Folder { .. } => None,
        }
    }
}

#[derive(Default)]
struct Folder<'path> {
    folders: BTreeMap<&'path OsStr, Self>,
    files: Vec<TreeItem>,
    count: usize,
}

impl<'path> Folder<'path> {
    fn insert(&mut self, parents: impl Iterator<Item = &'path OsStr>, item: TreeItem) {
        let mut folder = self;
        folder.count += 1;
        for part in parents {
            folder = folder.folders.entry(part).or_default();
            folder.count += 1;
        }
        folder.files.push(item);
    }

    fn children(
        self,
        path: impl AsRef<Path>,
        rows: &mut HashMap<SharedString, FileRow>,
    ) -> Vec<TreeItem> {
        let path = path.as_ref();
        let mut items = Vec::with_capacity(self.folders.len() + self.files.len());
        items.extend(self.folders.into_iter().map(|(part, folder)| {
            folder.into_item(part.to_string_lossy().into_owned(), path.join(part), rows)
        }));
        items.extend(self.files);
        items
    }

    fn into_item(
        mut self,
        mut name: String,
        mut path: PathBuf,
        rows: &mut HashMap<SharedString, FileRow>,
    ) -> TreeItem {
        while self.files.is_empty() && self.folders.len() == 1 {
            let Some((part, child)) = self.folders.pop_first() else { break };
            name.push('/');
            name.push_str(&part.to_string_lossy());
            path.push(part);
            self = child;
        }
        let id = SharedString::from(format!("folder:{path:?}"));
        let row = FileRow::folder(name, &path, self.count);
        let item = TreeItem::new(id.clone(), row.description())
            .expanded(true)
            .children(self.children(&path, rows));
        rows.insert(id, row);
        item
    }
}

#[derive(Debug)]
pub struct CommitFileTree {
    state: Entity<TreeState>,
    file_ids: Vec<SharedString>,
    rows: Rc<HashMap<SharedString, FileRow>>,
}

impl CommitFileTree {
    pub fn new(cx: &mut App) -> Self {
        let state = cx.new(|cx| TreeState::new(cx));
        let _ = state.read(cx).focus_handle(cx).tab_stop(true);
        Self { state, file_ids: Vec::new(), rows: Rc::default() }
    }

    pub fn rebuild(&mut self, files: &[CommitFile], cx: &mut App) {
        let mut root = Folder::default();
        let mut file_ids = Vec::with_capacity(files.len());
        let mut rows = HashMap::with_capacity(files.len());
        for (position, file) in files.iter().enumerate() {
            let path = file.path();
            let id = SharedString::from(format!(
                "file:{path:?}:{:?}:{:?}",
                file.previous_path(),
                file.status()
            ));
            let row = FileRow::file(file, position);
            let parents = path.parent().into_iter().flat_map(Path::iter);
            root.insert(parents, TreeItem::new(id.clone(), row.description()));
            file_ids.push(id.clone());
            rows.insert(id, row);
        }
        let items = (!files.is_empty())
            .then(|| {
                TreeItem::new(ROOT_ID, i18n::file_count(files.len()))
                    .expanded(true)
                    .children(root.children(Path::new(""), &mut rows))
            })
            .into_iter()
            .collect::<Vec<_>>();
        self.file_ids = file_ids;
        self.rows = Rc::new(rows);
        self.state.update(cx, |tree, cx| {
            tree.set_items(items, cx);
            if !files.is_empty() {
                tree.scroll_to_item(0, ScrollStrategy::Top);
            }
        });
    }

    pub fn reveal(&self, position: usize, cx: &mut App) {
        let Some(id) = self.file_ids.get(position) else { return };
        self.state.update(cx, |tree, cx| {
            let ix = tree.index_of(id).or_else(|| {
                tree.reveal_item(id, ScrollStrategy::Nearest, cx);
                tree.index_of(id)
            });
            if let Some(ix) = ix {
                tree.set_selected_index(Some(ix), cx);
                tree.scroll_to_item(ix, ScrollStrategy::Nearest);
            }
        });
    }

    fn selected_position(&self, cx: &App) -> Option<usize> {
        let item = self.state.read(cx).selected_item()?;
        self.rows.get(&item.id)?.position()
    }
}

impl HistoryView {
    pub fn render_commit_files(
        &self,
        line_totals: Option<LineStats>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let count = self.files.file_ids.len();
        let root_label = SharedString::from(i18n::file_count(count));
        let pane =
            div().id("history-files").relative().size_full().min_h_0().min_w_0().overflow_hidden();
        if count == 0 {
            return pane
                .child(div().px_3().py_1().text_sm().font_semibold().child(root_label))
                .child(file_list_note(i18n::no_changed_files(), cx));
        }
        let commit = self.selected_commit;
        let generation = self.detail_generation;
        let owner = cx.weak_entity();
        let state = &self.files.state;
        let rows = Rc::clone(&self.files.rows);
        let keyboard_rows = Rc::clone(&rows);
        let focus = state.read(cx).focus_handle(cx);
        let scroll = state.read(cx).scroll_handle().clone();
        let tree = Tree::new(state)
            .size_full()
            .list_style(StyleRefinement::default().size_full())
            .item(move |ix, entry, interaction, window, cx| {
                let id = entry.item().id.clone();
                let row = rows.get(&id);
                let position = row.and_then(FileRow::position);
                let owner = owner.clone();
                let snapshot = Rc::clone(&rows);
                render_file_row(
                    entry,
                    interaction,
                    row,
                    focus.is_focused(window),
                    &root_label,
                    line_totals,
                    cx,
                )
                .on_click(move |click: &ClickEvent, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        let tree = this.files.state.read(cx);
                        if this.tab != 0
                            || this.detail_generation != generation
                            || !Rc::ptr_eq(&this.files.rows, &snapshot)
                            || tree.entry(ix).is_none_or(|entry| entry.item().id != id)
                        {
                            cx.stop_propagation();
                            return;
                        }
                        if click.click_count() == 2
                            && tree.selected_index() == Some(ix)
                            && let (Some(commit), Some(position)) = (commit, position)
                            && let Some(event) = this.commit_file_event(commit, position)
                        {
                            cx.emit(event);
                        }
                    });
                })
                .into_any_element()
            });
        pane.on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            if this.tab == 0
                && this.detail_generation == generation
                && Rc::ptr_eq(&this.files.rows, &keyboard_rows)
                && event.keystroke.key == "enter"
                && !event.keystroke.modifiers.modified()
                && !event.is_held
                && this.files.state.read(cx).focus_handle(cx).is_focused(window)
                && let Some(commit) = commit
                && let Some(position) = this.files.selected_position(cx)
                && let Some(event) = this.commit_file_event(commit, position)
            {
                cx.emit(event);
                cx.stop_propagation();
                window.prevent_default();
            }
        }))
        .child(ScrollBounce::new("history-files-scroll", &scroll, tree))
        .vertical_scrollbar(&scroll)
    }
}

fn render_file_row(
    entry: &TreeEntry,
    interaction: TreeEntryState,
    row: Option<&FileRow>,
    focused: bool,
    root_label: &SharedString,
    line_totals: Option<LineStats>,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let selected = interaction.is_selected();
    let label = row.map_or(root_label, FileRow::name);
    let tooltip = row.map_or_else(|| root_label.clone(), FileRow::description);
    let icon = match row {
        Some(FileRow::File { icon, .. }) => Some(*icon),
        Some(FileRow::Folder { .. }) if entry.is_expanded() => Some(IconName::FolderOpen),
        Some(FileRow::Folder { .. }) => Some(IconName::Folder),
        None if entry.is_expanded() => Some(IconName::FolderOpen),
        None => Some(IconName::Folder),
    };
    h_flex()
        .id(entry.item().id.clone())
        .relative()
        .w_full()
        .min_w_0()
        .h_6()
        .pl_2()
        .pr_3()
        .gap_1()
        .text_sm()
        .overflow_hidden()
        .when(selected, |row| row.bg(theme.list_active))
        .hover(move |style| if selected { style } else { style.bg(theme.list_hover) })
        .active(move |style| style.bg(theme.button_active))
        .child(tree_prefix(entry, cx))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .children(icon.map(|icon| {
                    Icon::new(icon).size_3p5().flex_shrink_0().text_color(theme.muted_foreground)
                }))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis_middle()
                        .when(entry.is_root(), |text| text.font_semibold())
                        .when(!entry.is_root(), |text| {
                            text.font_family(theme.mono_font_family.clone())
                        })
                        .child(label.clone()),
                )
                .children(row.and_then(|row| {
                    match row {
                        FileRow::Folder { count, .. } => Some(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(i18n::file_count(*count)),
                        ),
                        _ => None,
                    }
                })),
        )
        .children(row.and_then(|row| match row {
            FileRow::File { status, .. } => Some(file_status_trailing(*status, cx)),
            _ => None,
        }))
        .children(
            line_totals
                .filter(|_| entry.is_root())
                .map(|totals| total_line_stats("commit-line-totals", totals, cx)),
        )
        .children(
            (selected && focused)
                .then(|| div().absolute().inset_0().border_1().border_color(theme.ring)),
        )
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
}

fn tree_prefix(entry: &TreeEntry, cx: &App) -> Div {
    let theme = cx.theme();
    let disclosure = entry.is_folder().then(|| {
        let icon = if entry.is_expanded() { IconName::ChevronDown } else { IconName::ChevronRight };
        Icon::new(icon).size_3().text_color(theme.muted_foreground)
    });
    h_flex()
        .h_full()
        .max_w(relative(0.45))
        .children((0..entry.depth()).map(|_| {
            h_flex()
                .w_3p5()
                .min_w_0()
                .h_full()
                .justify_center()
                .child(div().h_full().border_l_1().border_color(theme.border))
        }))
        .child(h_flex().w_3p5().flex_shrink_0().justify_center().children(disclosure))
}

fn file_icon(path: impl AsRef<Path>) -> IconName {
    let path = path.as_ref();
    if matches!(
        path.file_name().and_then(OsStr::to_str),
        Some("Makefile" | "Dockerfile" | ".gitignore" | ".gitattributes" | ".gitmodules")
    ) {
        return IconName::FileCog;
    }
    match path.extension().and_then(OsStr::to_str).map(str::to_ascii_lowercase).as_deref() {
        Some(
            "rs" | "js" | "ts" | "jsx" | "tsx" | "py" | "go" | "java" | "c" | "h" | "cpp" | "hpp"
            | "css" | "html" | "swift" | "kt" | "rb" | "lua",
        ) => IconName::FileCode,
        Some("toml" | "json" | "yaml" | "yml" | "ini" | "lock" | "xml" | "cfg") => {
            IconName::FileCog
        },
        Some("sh" | "bash" | "zsh" | "fish" | "ps1" | "bat") => IconName::FileTerminal,
        Some("md" | "txt" | "rst" | "adoc" | "pdf") => IconName::FileText,
        Some("png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "bmp" | "avif") => {
            IconName::FileImage
        },
        Some("csv" | "tsv" | "xlsx") => IconName::FileSpreadsheet,
        Some("mp3" | "wav" | "flac" | "ogg") => IconName::FileMusic,
        Some("mp4" | "mov" | "webm") => IconName::FileVideoCamera,
        _ => IconName::File,
    }
}
