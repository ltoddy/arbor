use gpui_kit::component::diff::{
    Diff, DiffChangeIndicator, DiffFile, DiffHoverHighlight, DiffHunkSeparator,
};
use gpui_kit::component::v_flex;
use gpui_kit::{Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div};

use crate::changes::ChangesView;
use crate::changes::components::empty_state::message_panel;
use crate::changes::path::diff_path;
use crate::changes::state::PatchStatus;
use crate::repository::ChangeGroup;
use crate::{i18n, settings};

impl ChangesView {
    pub fn diff_panel(&self, cx: &Context<Self>) -> Div {
        let panel = v_flex().size_full().min_w_0().min_h_0();
        let selection: Option<(SharedString, SharedString, SharedString)> =
            if let Some((id, file)) = &self.historical_diff {
                let hash = id.to_string();
                Some((
                    diff_path(file.path(), file.previous_path()),
                    i18n::parent().into(),
                    i18n::commit_short(&hash[..8]).into(),
                ))
            } else {
                self.selected.as_ref().map(|file| {
                    let (original, modified) = match file.group() {
                        ChangeGroup::Staged => ("HEAD", i18n::staging_area()),
                        ChangeGroup::Unstaged => (i18n::staging_area(), i18n::working_tree()),
                    };
                    (diff_path(file.path(), file.previous_path()), original.into(), modified.into())
                })
            };
        let Some((path, original, modified)) = selection else {
            let (title, message) = if self.loading_repository {
                (i18n::reading_repository(), "")
            } else if self.repository.is_some() {
                (i18n::no_changes_to_review(), i18n::no_changes_hint())
            } else {
                (i18n::open_git_repository(), i18n::open_repository_hint())
            };
            return panel.child(message_panel(title, message, cx));
        };
        let body = match &self.patch_status {
            PatchStatus::Ready => {
                let text_patch = self
                    .diff
                    .read(cx)
                    .files()
                    .iter()
                    .any(|file: &DiffFile| file.additions() > 0 || file.deletions() > 0);
                Diff::new(&self.diff)
                    .size_full()
                    .header_visible(!text_patch)
                    .soft_wrap(settings::wrap_diff_lines(cx))
                    .hunk_separator(DiffHunkSeparator::LineInfo)
                    .change_indicator(DiffChangeIndicator::Signs)
                    .hover_highlight(DiffHoverHighlight::Line)
                    .into_any_element()
            },
            PatchStatus::Loading => {
                message_panel(i18n::reading_changes(), "", cx).into_any_element()
            },
            PatchStatus::Error(error) => {
                message_panel(i18n::couldnt_show_diff(), error.clone(), cx).into_any_element()
            },
            PatchStatus::Unavailable | PatchStatus::Empty => {
                message_panel(i18n::no_textual_diff(), i18n::refresh_file_changed(), cx)
                    .into_any_element()
            },
        };
        panel
            .child(self.diff_title(path, cx))
            .child(self.diff_toolbar(cx))
            .child(self.versions(original, modified, cx))
            .child(div().flex_1().min_w_0().min_h_0().child(body))
    }
}
