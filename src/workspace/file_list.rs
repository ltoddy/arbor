use std::path::Path;
use std::rc::Rc;

use git2::Delta;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::list::{ListDelegate, ListItem, ListState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, StyledExt as _, h_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, Focusable as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, WeakEntity, Window, div,
};

use crate::i18n;
use crate::repository::{ChangeGroup, FileChange, LineStats, RepositorySnapshot};
use crate::workspace::WorkspaceView;
use crate::workspace::labels::{file_status_trailing, total_line_stats};

#[derive(Default)]
pub struct FileList {
    worktree: Option<WorktreeFiles>,
}

struct WorktreeFiles {
    repository: Rc<RepositorySnapshot>,
    staged_count: usize,
    owner: WeakEntity<WorkspaceView>,
}

impl FileList {
    pub fn new(repository: Rc<RepositorySnapshot>, owner: WeakEntity<WorkspaceView>) -> Self {
        Self { worktree: Some(WorktreeFiles::new(repository, owner)) }
    }

    pub fn state(window: &mut Window, cx: &mut App) -> Entity<ListState<Self>> {
        let list = cx.new(|cx| ListState::new(Self::default(), window, cx));
        let _ = list.read(cx).focus_handle(cx).tab_stop(true);
        list
    }

    fn section(&self, ix: usize) -> &[FileChange] {
        self.worktree.as_ref().map_or(&[], |files| files.section(ix))
    }

    pub fn file(&self, ix: IndexPath) -> Option<&FileChange> {
        self.section(ix.section).get(ix.row)
    }

    pub fn file_position(&self, file: &FileChange) -> Option<(usize, usize)> {
        let files = self.worktree.as_ref()?;
        let section = change_section(file.group());
        let index = self.index_for_path_in_section(file.path(), section)?;
        if self.file(index) != Some(file) {
            return None;
        }
        let offset = if section == 0 { 0 } else { files.staged_count };
        Some((offset + index.row, files.repository.changes().len()))
    }

    pub fn index_at(&self, position: usize) -> IndexPath {
        let Some(files) = self.worktree.as_ref() else { return IndexPath::new(position) };
        let staged_count = files.staged_count;
        if position < staged_count {
            IndexPath::new(position)
        } else {
            IndexPath::new(position - staged_count).section(1)
        }
    }

    pub fn neighbor_after_removal(&self, file: &FileChange) -> Option<IndexPath> {
        let section = change_section(file.group());
        let files = self.section(section);
        let row = files.partition_point(|candidate| candidate.path() < file.path());
        match files.get(row) {
            Some(candidate) if candidate.path() == file.path() => None,
            Some(_) => Some(IndexPath::new(row).section(section)),
            None => row.checked_sub(1).map(|row| IndexPath::new(row).section(section)),
        }
    }

    fn index_for_path_in_section(
        &self,
        path: impl AsRef<Path>,
        section: usize,
    ) -> Option<IndexPath> {
        let path = path.as_ref();
        self.section(section)
            .binary_search_by(|file| file.path().cmp(path))
            .ok()
            .map(|row| IndexPath::new(row).section(section))
    }

    pub fn initial_selection(&self, previous: Option<&FileChange>) -> Option<IndexPath> {
        if let Some(file) = previous {
            let section = change_section(file.group());
            if let Some(ix) = [section, 1 - section]
                .into_iter()
                .find_map(|section| self.index_for_path_in_section(file.path(), section))
            {
                return Some(ix);
            }
        }
        (0..2)
            .find(|section| !self.section(*section).is_empty())
            .map(|section| IndexPath::new(0).section(section))
    }
}

impl ListDelegate for FileList {
    type Item = ListItem;

    fn sections_count(&self, _: &App) -> usize {
        if self.worktree.is_some() { 2 } else { 1 }
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.section(section).len()
    }

    fn render_section_header(
        &mut self,
        section: usize,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<impl IntoElement> {
        self.worktree.as_ref()?;
        let label = if section == 0 { i18n::staged() } else { i18n::unstaged() };
        Some(
            h_flex().h_7().px_3().gap_1p5().text_sm().font_semibold().child(label).child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .font_normal()
                    .child(self.section(section).len().to_string()),
            ),
        )
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        let files = self.worktree.as_ref()?;
        Some(files.render_file(files.section(ix.section).get(ix.row)?, cx))
    }

    fn item_accessibility_label(&self, ix: IndexPath, _: &App) -> Option<SharedString> {
        let file = self.file(ix)?;
        let group =
            if file.group() == ChangeGroup::Staged { i18n::staged() } else { i18n::unstaged() };
        Some(
            format!("{group}: {}, {}", file.path().display(), i18n::status(file.status_label()))
                .into(),
        )
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        file_list_note(i18n::no_changed_files(), cx)
    }

    fn set_selected_index(
        &mut self,
        _: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
    }
}

impl WorktreeFiles {
    fn new(repository: Rc<RepositorySnapshot>, owner: WeakEntity<WorkspaceView>) -> Self {
        let staged_count =
            repository.changes().partition_point(|file| file.group() == ChangeGroup::Staged);
        Self { repository, staged_count, owner }
    }

    fn section(&self, ix: usize) -> &[FileChange] {
        let (staged, unstaged) = self.repository.changes().split_at(self.staged_count);
        match ix {
            0 => staged,
            1 => unstaged,
            _ => &[],
        }
    }

    fn render_file(&self, file: &FileChange, cx: &App) -> ListItem {
        let id = SharedString::from(format!("{:?}:{:?}", file.group(), file.path()));
        let inclusion = self.inclusion_checkbox(id.as_str(), file, cx);
        let path = file.path();
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        let directory = path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .map(|path| path.display().to_string());
        file_row(id, file.status(), cx, |row| {
            row.text_sm().child(inclusion).child(
                h_flex()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .child(div().min_w_0().truncate().child(name))
                    .children(directory.map(|dir| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_start()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(dir)
                    })),
            )
        })
    }

    fn inclusion_checkbox(&self, id: impl AsRef<str>, file: &FileChange, cx: &App) -> Checkbox {
        let id = id.as_ref();
        let busy = self.owner.upgrade().is_none_or(|owner| owner.read(cx).file_commands_busy(cx));
        let owner = self.owner.clone();
        let file = file.clone();
        let staged = file.group() == ChangeGroup::Staged;
        let action = if staged { i18n::unstage() } else { i18n::stage() };
        Checkbox::new(SharedString::from(format!("include:{id}")))
            .small()
            .accessibility_label(format!("{action} {}", file.path().display()))
            .checked(staged)
            .disabled(busy || !file.is_includable())
            .on_change(move |_, window, cx| {
                let _ = owner.update(cx, |owner, cx| owner.set_included(&file, window, cx, false));
            })
    }
}

fn change_section(group: ChangeGroup) -> usize {
    usize::from(group == ChangeGroup::Unstaged)
}

pub fn compact_row(id: SharedString, content: impl FnOnce(Div) -> Div) -> ListItem {
    ListItem::new(id).py_0p5().child(content(h_flex().w_full().min_w_0().gap_2()))
}

fn file_row(
    id: SharedString,
    status: Delta,
    cx: &App,
    content: impl FnOnce(Div) -> Div,
) -> ListItem {
    compact_row(id, |row| content(row).child(file_status_trailing(status, cx)))
}

pub fn file_list_header(
    title: &'static str,
    count: Option<String>,
    totals: Option<(&'static str, LineStats)>,
    cx: &App,
) -> Div {
    h_flex()
        .flex_shrink_0()
        .gap_1p5()
        .px_3()
        .child(div().flex_shrink_0().text_sm().font_semibold().child(title))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .children(count),
        )
        .children(totals.map(|(id, stats)| total_line_stats(id, stats, cx)))
}

pub fn file_list_note(message: impl Into<SharedString>, cx: &App) -> Div {
    div().px_3().py_1p5().text_sm().text_color(cx.theme().muted_foreground).child(message.into())
}
