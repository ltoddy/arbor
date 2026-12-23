use std::path::Path;
use std::rc::Rc;

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::list::{ListDelegate, ListItem, ListState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, StyledExt as _, h_flex,
};
use gpui_kit::{
    App, Context, IntoElement, ParentElement as _, SharedString, Styled as _, WeakEntity, Window,
    div,
};

use crate::changes::{ChangesView, labels};
use crate::i18n;
use crate::repository::{ChangeGroup, FileChange, RepositorySnapshot};

#[derive(Default)]
pub struct FileList {
    repository: Option<Rc<RepositorySnapshot>>,
    staged_count: usize,
    owner: Option<WeakEntity<ChangesView>>,
}

impl FileList {
    pub fn new(repository: Rc<RepositorySnapshot>, owner: WeakEntity<ChangesView>) -> Self {
        let staged_count =
            repository.changes().partition_point(|file| file.group() == ChangeGroup::Staged);
        Self { repository: Some(repository), staged_count, owner: Some(owner) }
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

    pub fn file_position(&self, file: &FileChange) -> Option<(usize, usize)> {
        let files = self.repository.as_ref()?.changes();
        let position = files.iter().position(|candidate| candidate == file)?;
        Some((position, files.len()))
    }

    pub fn index_at(&self, position: usize) -> IndexPath {
        if position < self.staged_count {
            IndexPath::new(position)
        } else {
            IndexPath::new(position - self.staged_count).section(1)
        }
    }

    pub fn index_for_path(&self, path: impl AsRef<Path>) -> Option<IndexPath> {
        let path = path.as_ref();
        (0..2).find_map(|section| {
            self.section(section)
                .iter()
                .position(|candidate| candidate.path() == path)
                .map(|row| IndexPath::new(row).section(section))
        })
    }

    pub fn initial_selection(&self, previous: Option<&FileChange>) -> Option<IndexPath> {
        if let Some(file) = previous {
            let section = usize::from(file.group() == ChangeGroup::Unstaged);
            for section in [section, 1 - section] {
                if let Some(row) = self
                    .section(section)
                    .iter()
                    .position(|candidate| candidate.path() == file.path())
                {
                    return Some(IndexPath::new(row).section(section));
                }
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
        let file = self.file(ix)?;
        let id = SharedString::from(format!("{:?}:{:?}", file.group(), file.path()));
        let inclusion = self.owner.as_ref().map(|owner| {
            let busy = owner.upgrade().is_none_or(|owner| owner.read(cx).repository_busy(cx));
            let owner = owner.clone();
            let file = file.clone();
            let staged = file.group() == ChangeGroup::Staged;
            let action = if staged { i18n::unstage() } else { i18n::stage() };
            Checkbox::new(SharedString::from(format!("include:{id}")))
                .small()
                .accessibility_label(format!("{action} {}", file.path().display()))
                .checked(staged)
                .disabled(busy || !file.is_includable())
                .on_change(move |_, window, cx| {
                    let _ =
                        owner.update(cx, |owner, cx| owner.set_included(&file, window, cx, false));
                })
        });
        let name = file
            .path()
            .file_name()
            .unwrap_or(file.path().as_os_str())
            .to_string_lossy()
            .into_owned();
        let directory = file
            .path()
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .map(|path| path.display().to_string());
        Some(
            ListItem::new(id).py_0p5().child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .text_sm()
                    .children(inclusion)
                    .child(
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
                    .child(labels::file_status_trailing(file.status(), file.stats(), cx)),
            ),
        )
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

    fn set_selected_index(
        &mut self,
        _: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
    }
}
