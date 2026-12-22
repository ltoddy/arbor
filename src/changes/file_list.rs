use std::rc::Rc;

use gpui_kit::component::list::{ListDelegate, ListItem, ListState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, StyledExt as _, h_flex};
use gpui_kit::{
    App, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div,
};

use crate::repository::{ChangeGroup, FileChange, RepositorySnapshot};

#[derive(Default)]
pub struct FileList {
    repository: Option<Rc<RepositorySnapshot>>,
    staged_count: usize,
}

impl FileList {
    pub fn new(repository: Rc<RepositorySnapshot>) -> Self {
        let staged_count =
            repository.changes().partition_point(|file| file.group() == ChangeGroup::Staged);
        Self { repository: Some(repository), staged_count }
    }

    fn section(&self, ix: usize) -> &[FileChange] {
        let Some(repository) = &self.repository else { return &[] };
        let (staged, unstaged) = repository.changes().split_at(self.staged_count);
        match ix {
            0 => staged,
            1 => unstaged,
            _ => &[],
        }
    }

    pub fn file(&self, ix: IndexPath) -> Option<&FileChange> {
        self.section(ix.section).get(ix.row)
    }

    pub fn initial_selection(&self, previous: Option<&FileChange>) -> Option<IndexPath> {
        if let Some(file) = previous {
            let section = usize::from(file.group() == ChangeGroup::Unstaged);
            if let Some(row) =
                self.section(section).iter().position(|candidate| candidate.path() == file.path())
            {
                return Some(IndexPath::new(row).section(section));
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
        2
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
        let label = if section == 0 { "Staged" } else { "Unstaged" };
        Some(
            h_flex().h_8().px_3().gap_2().text_sm().font_semibold().child(label).child(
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
        let file = self.file(ix)?;
        let id = SharedString::from(format!("{:?}:{:?}", file.group(), file.path()));
        Some(
            ListItem::new(id).child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .text_sm()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_start()
                            .child(file.path().to_string_lossy().into_owned()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(file.status_label()),
                    ),
            ),
        )
    }

    fn item_accessibility_label(&self, ix: IndexPath, _: &App) -> Option<SharedString> {
        let file = self.file(ix)?;
        let group = if file.group() == ChangeGroup::Staged { "Staged" } else { "Unstaged" };
        Some(format!("{group}: {}, {}", file.path().display(), file.status_label()).into())
    }

    fn set_selected_index(
        &mut self,
        _: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
    }
}
