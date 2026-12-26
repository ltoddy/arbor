use std::fmt::Display;
use std::mem;
use std::path::Path;

use git2::Delta;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariant};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::diff::{DiffMode, DiffSide};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, Context, Div, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Role,
    SharedString, Size, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window,
    div, img, relative, size,
};

use crate::repository::{ChangeGroup, FileChange, ImageDiff, ImageSide};
use crate::workspace::WorkspaceView;
use crate::workspace::labels::{diff_path, total_line_stats};
use crate::{i18n, theme};

#[derive(Default)]
pub enum PatchStatus {
    #[default]
    Empty,
    Loading,
    Ready {
        needs_layout_frame: bool,
    },
    Images(ImageDiff),
    Unavailable,
    Error(SharedString),
}

impl PatchStatus {
    pub fn loading() -> Self {
        Self::Loading
    }

    pub fn ready(&self) -> Self {
        let needs_layout_frame = match self {
            Self::Ready { needs_layout_frame, .. } => *needs_layout_frame,
            _ => true,
        };
        Self::Ready { needs_layout_frame }
    }

    pub fn take_layout_frame(&mut self) -> bool {
        match self {
            Self::Ready { needs_layout_frame, .. } => mem::take(needs_layout_frame),
            _ => false,
        }
    }

    pub fn images(images: ImageDiff) -> Self {
        Self::Images(images)
    }

    pub fn unavailable() -> Self {
        Self::Unavailable
    }

    pub fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    pub fn error(error: &impl Display) -> Self {
        Self::Error(error.to_string().into())
    }
}

impl WorkspaceView {
    pub fn diff_panel(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let surface = theme::editor_surface(cx);
        let panel = theme::panel(surface);
        let selection = if let Some((id, file)) = &self.historical_diff {
            let hash = id.to_string();
            Some((
                file.path(),
                file.previous_path(),
                file.status(),
                i18n::parent(),
                i18n::commit_short(&hash[..8]).into(),
            ))
        } else {
            self.selected.as_ref().map(|file| {
                let (original, modified) = match file.group() {
                    ChangeGroup::Staged => ("HEAD", i18n::staging_area()),
                    ChangeGroup::Unstaged => (i18n::staging_area(), i18n::working_tree()),
                };
                (
                    file.path(),
                    file.previous_path(),
                    file.status(),
                    original,
                    SharedString::new_static(modified),
                )
            })
        };
        let Some((path, previous_path, status, original, modified)) = selection else {
            let (title, message) = if self.opening.is_some() {
                (self.opening_changes_status(), "")
            } else if self.show_repository_progress() {
                (i18n::reading_repository(), "")
            } else if self.repository.is_some() {
                (i18n::no_changes_to_review(), i18n::no_changes_hint())
            } else {
                (i18n::open_git_repository(), i18n::open_repository_hint())
            };
            return panel.child(message_panel(title, message, cx));
        };
        if self.patch_status.take_layout_frame() {
            let view = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.notify());
            });
        }
        let text_versions = || self.versions(original, modified.clone(), cx);
        let (versions, body) = match &self.patch_status {
            PatchStatus::Images(images) => {
                let preview = ImageDiffPreview::new(images, original, modified);
                (preview.versions(cx), preview.body(cx).into_any_element())
            },
            PatchStatus::Ready { .. } => {
                (text_versions(), self.diff_view.clone().into_any_element())
            },
            PatchStatus::Loading => {
                (text_versions(), message_panel(i18n::reading_changes(), "", cx).into_any_element())
            },
            PatchStatus::Error(error) => (
                text_versions(),
                message_panel(i18n::couldnt_show_diff(), error.clone(), cx).into_any_element(),
            ),
            PatchStatus::Unavailable | PatchStatus::Empty => (
                text_versions(),
                message_panel(i18n::no_textual_diff(), i18n::refresh_file_changed(), cx)
                    .into_any_element(),
            ),
        };
        let status_bar = self.diff_status_bar(path, previous_path, cx);
        let rename = previous_path
            .filter(|_| status == Delta::Renamed)
            .map(|previous| rename_notice(i18n::diff_renamed(diff_path(path, Some(previous))), cx));
        panel
            .child(self.diff_toolbar(cx))
            .child(versions)
            .children(rename)
            .child(div().flex_1().min_w_0().min_h_0().child(body))
            .child(status_bar)
    }

    fn diff_status_bar(
        &self,
        path: impl AsRef<Path>,
        previous_path: Option<&Path>,
        cx: &App,
    ) -> Div {
        let path = path.as_ref();
        let display = diff_path(path, previous_path);
        let copy = Clipboard::new(SharedString::from(format!("copy-diff-path:{path:?}")))
            .accessibility_id("copy-diff-path")
            .accessibility_label(i18n::copy_file_path())
            .tooltip(i18n::copy_file_path())
            .value(path.display().to_string());
        let source = if self.historical_diff.is_some() { i18n::commit() } else { i18n::changes() };
        let selection = self
            .patch_status
            .is_ready()
            .then(|| self.diff_view.read(cx).selection_status_text())
            .flatten();
        h_flex()
            .flex_shrink_0()
            .min_w_0()
            .items_center()
            .gap_2()
            .px_3()
            .py_0p5()
            .border_t_1()
            .border_color(cx.theme().border)
            .text_xs()
            .child(div().flex_shrink_0().text_color(cx.theme().muted_foreground).child(source))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .id("diff-path")
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_start()
                            .font_semibold()
                            .text_color(cx.theme().foreground)
                            .child(display.clone())
                            .tooltip(move |window, cx| {
                                Tooltip::new(display.clone()).build(window, cx)
                            }),
                    )
                    .child(copy),
            )
            .children(selection.map(|text| {
                div().flex_shrink_0().text_color(cx.theme().muted_foreground).child(text)
            }))
    }

    fn diff_toolbar(&mut self, cx: &mut Context<Self>) -> Div {
        let file_position = self.file_position(cx);
        let view = self.diff_view.read(cx);
        let mode = view.mode(cx);
        let block_count = view.block_count();
        let ready = self.patch_status.is_ready();
        let split_available = ready && view.split_available() && !view.split_loading();
        let split_label = view.split_mode_label();
        let reports_all_changes = view.reports_all_changes();
        let line_stats = view.line_stats(cx);
        let has_changes = line_stats.additions() > 0 || line_stats.deletions() > 0;
        let searchable = ready && view.has_source_lines(cx);
        let showing_images = matches!(self.patch_status, PatchStatus::Images(_));
        let current_text = ready && view.fingerprint().is_some() && !view.is_refreshing_patch();
        let block_selector = (!showing_images)
            .then(|| self.diff_view.update(cx, |view, cx| view.block_selector(cx)));
        let file_commands_busy = self.file_commands_busy(cx);
        let discard = self.discardable_file().map(|_| {
            theme::toolbar_button("discard-file", cx)
                .icon(gpui_kit::assets::IconName::Undo2)
                .accessibility_label(i18n::discard_file())
                .tooltip(i18n::discard_file())
                .disabled(
                    file_commands_busy
                        || self.patch_task.is_some()
                        || (!showing_images && !current_text),
                )
                .on_click(cx.listener(|this, _, window, cx| this.confirm_discard(window, cx)))
        });
        let file_index_button =
            self.selected.as_ref().filter(|_| self.historical_diff.is_none()).map(|file| {
                let label = match file.group() {
                    ChangeGroup::Unstaged => i18n::stage_file(),
                    ChangeGroup::Staged => i18n::unstage_file(),
                };
                let file = file.clone();
                theme::toolbar_button("diff-file-index", cx)
                    .label(label)
                    .disabled(file_commands_busy || !file.is_includable())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.historical_diff.is_none() && this.selected.as_ref() == Some(&file) {
                            this.set_included(&file, window, cx, true);
                        }
                    }))
            });
        let controls = if showing_images {
            div()
                .flex_shrink_0()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(i18n::image_preview_label())
                .into_any_element()
        } else if self.missing_diff_side().is_some() {
            div()
                .flex_shrink_0()
                .px_3()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(i18n::unified())
                .into_any_element()
        } else {
            ButtonGroup::new("diff-mode")
                .small()
                .child(
                    Button::new("split")
                        .label(split_label)
                        .tooltip(i18n::split_diff())
                        .selected(mode == DiffMode::Split)
                        .disabled(!split_available),
                )
                .child(
                    Button::new("unified")
                        .label(i18n::unified())
                        .tooltip(i18n::unified_diff())
                        .selected(mode == DiffMode::Unified),
                )
                .on_click(cx.listener(|this, selected: &Vec<usize>, window, cx| {
                    if !this.patch_status.is_ready() {
                        return;
                    }
                    let mode =
                        if selected.contains(&0) { DiffMode::Split } else { DiffMode::Unified };
                    this.preferred_diff_mode = mode;
                    this.diff_view.update(cx, |view, cx| view.set_mode(mode, window, cx));
                    cx.notify();
                }))
                .into_any_element()
        };
        let block_button = |id, icon, label, backwards| {
            theme::toolbar_icon_button(id, icon, label, cx).disabled(block_count == 0).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.diff_view.update(cx, |view, cx| view.move_block(backwards, cx));
                }),
            )
        };
        h_flex()
            .min_w_0()
            .flex_shrink_0()
            .mx_1p5()
            .mt_1p5()
            .h_9()
            .gap_2()
            .px_3()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(theme::diff_toolbar_surface(cx))
            .children((!showing_images).then(|| {
                block_button("previous-change", IconName::ChevronUp, i18n::previous_block(), true)
            }))
            .children((!showing_images).then(|| {
                block_button("next-change", IconName::ChevronDown, i18n::next_block(), false)
            }))
            .children(block_selector)
            .children((!showing_images).then(|| {
                theme::toolbar_button("search-diff", cx)
                    .icon(IconName::Search)
                    .accessibility_label(i18n::search_diff())
                    .tooltip(i18n::search_diff_tip())
                    .disabled(!searchable)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.diff_view.update(cx, |view, cx| view.show_search(window, cx));
                    }))
            }))
            .children(file_position.map(|(position, total)| {
                let following = position + 1;
                let file_button = |id, icon, label, destination: Option<usize>| {
                    theme::toolbar_icon_button(id, icon, label, cx)
                        .disabled(destination.is_none())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(position) = destination {
                                this.select_file_at(position, window, cx);
                            }
                        }))
                };
                h_flex()
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .pl_2()
                    .child(file_button(
                        "previous-file",
                        IconName::ChevronLeft,
                        i18n::previous_file(),
                        position.checked_sub(1),
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(i18n::file_position(following, total)),
                    )
                    .child(file_button(
                        "next-file",
                        IconName::ChevronRight,
                        i18n::next_file(),
                        (following < total).then_some(following),
                    ))
            }))
            .child(div().flex_1().min_w_0())
            .children(
                (ready && has_changes && reports_all_changes)
                    .then(|| total_line_stats("diff-line-totals", line_stats, cx)),
            )
            .children(file_index_button)
            .children(discard)
            .child(controls)
    }

    fn discardable_file(&self) -> Option<&FileChange> {
        if self.historical_diff.is_some() {
            return None;
        }
        self.selected.as_ref().filter(|file| file.is_discardable())
    }

    fn confirm_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use std::sync::Arc;

        use gpui_kit::AppContext as _;

        use crate::repository::GitWorktree;

        if self.file_commands_busy(cx)
            || self.patch_task.is_some()
            || self.patch_status.is_loading()
            || self.diff_view.read(cx).is_refreshing_patch()
        {
            return;
        }
        let (Some(file), Some(repository)) = (self.discardable_file(), &self.repository) else {
            return;
        };
        let description = file.previous_path().map_or_else(
            || i18n::discard_confirm_description(file.path().display()),
            |previous| i18n::discard_rename_description(file.path().display(), previous.display()),
        );
        let file = file.clone();
        let root = repository.root().to_owned();
        let capture = {
            let root = root.clone();
            let file = file.clone();
            cx.background_spawn(async move { GitWorktree::open(root)?.prepare_discard(&file) })
        };
        let revision = self.patch_revision;
        let current = {
            let root = root.clone();
            move |this: &Self| {
                this.patch_revision == revision
                    && this.patch_task.is_none()
                    && !this.patch_status.is_loading()
                    && this.discardable_file() == Some(&file)
                    && this.repository.as_ref().is_some_and(|repo| repo.root() == root)
            }
        };
        self.file_task = Some(cx.spawn_in(window, async move |owner, cx| {
            let snapshot = capture.await;
            let _ = owner.update_in(cx, |this, window, cx| {
                this.file_task = None;
                this.notify_workspace_changed(cx);
                this.schedule_refresh(window, cx);
                if !current(this) || this.file_commands_busy(cx) {
                    window.push_notification(Notification::warning(i18n::stale_diff()), cx);
                    return;
                }
                let snapshot = match snapshot {
                    Ok(snapshot) => Arc::new(snapshot),
                    Err(error) => {
                        window.push_notification(
                            Notification::error(error.to_string()).title(i18n::discard_failed()),
                            cx,
                        );
                        return;
                    },
                };
                let owner = cx.weak_entity();
                window.open_alert_dialog(cx, move |dialog, _, cx| {
                    let owner = owner.clone();
                    let current = current.clone();
                    let root = root.clone();
                    let snapshot = Arc::clone(&snapshot);
                    dialog
                        .bg(theme::popup_surface(cx))
                        .confirm()
                        .title(i18n::discard_confirm_title())
                        .description(description.clone())
                        .cancel_text(i18n::cancel())
                        .ok_text(i18n::discard_changes())
                        .ok_variant(ButtonVariant::Danger)
                        .on_ok(move |_, window, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if !current(this) || this.file_commands_busy(cx) {
                                    window.push_notification(
                                        Notification::warning(i18n::stale_diff()),
                                        cx,
                                    );
                                    return;
                                }
                                let root = root.clone();
                                let snapshot = Arc::clone(&snapshot);
                                let discard = cx.background_spawn(async move {
                                    GitWorktree::open(root)?.discard_confirmed(&snapshot)
                                });
                                this.file_task =
                                    Some(cx.spawn_in(window, async move |owner, cx| {
                                        let result = discard.await;
                                        let _ = owner.update_in(cx, |this, window, cx| {
                                            this.file_task = None;
                                            this.notify_workspace_changed(cx);
                                            this.refresh_worktree(window, cx);
                                            if let Err(error) = result {
                                                window.push_notification(
                                                    Notification::error(error.to_string())
                                                        .title(i18n::discard_failed())
                                                        .autohide(false),
                                                    cx,
                                                );
                                            }
                                        });
                                    }));
                                this.notify_workspace_changed(cx);
                            });
                            true
                        })
                });
            });
        }));
        self.notify_workspace_changed(cx);
    }

    fn versions(
        &self,
        original: impl Into<SharedString>,
        modified: impl Into<SharedString>,
        cx: &App,
    ) -> Div {
        let original: SharedString = original.into();
        let modified: SharedString = modified.into();
        let row = h_flex()
            .items_stretch()
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .border_b_1()
            .border_color(cx.theme().border);
        let version = || div().px_1p5().py_1();
        match self.missing_diff_side() {
            Some(DiffSide::Original) => row.child(version().child(modified)),
            Some(DiffSide::Modified) => row.child(version().child(original)),
            _ if self.diff_view.read(cx).mode(cx) == DiffMode::Split => {
                self.diff_view.read(cx).split_version_row(row, original, modified, cx)
            },
            _ => row.child(version().child(format!("{original} → {modified}"))),
        }
    }
}

fn rename_notice(label: impl Into<SharedString>, cx: &App) -> Div {
    let label = label.into();
    div()
        .flex_shrink_0()
        .min_w_0()
        .px_3()
        .py_1()
        .border_b_1()
        .border_color(cx.theme().border)
        .text_sm()
        .text_color(cx.theme().foreground)
        .child(
            div()
                .id("diff-rename-notice")
                .role(Role::Label)
                .aria_label(label.clone())
                .truncate()
                .child(label.clone())
                .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx)),
        )
}

struct ImageDiffPreview<'a> {
    images: &'a ImageDiff,
    before: SharedString,
    after: SharedString,
}

impl<'a> ImageDiffPreview<'a> {
    fn new(images: &'a ImageDiff, original: &'static str, modified: SharedString) -> Self {
        Self {
            images,
            before: i18n::image_before(original).into(),
            after: i18n::image_after(modified).into(),
        }
    }

    fn versions(&self, cx: &App) -> Div {
        let version = |title| div().px_3().py_1().truncate().child(title);
        self.columns(version(self.before.clone()), version(self.after.clone()), cx)
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .border_b_1()
            .border_color(cx.theme().border)
    }

    fn body(&self, cx: &App) -> Div {
        let original = self.images.original();
        let modified = self.images.modified();
        let comparison_size =
            [original, modified].into_iter().fold(size(1, 1), |largest, side| match side {
                ImageSide::Ready { width, height, .. } => largest.max(&size(*width, *height)),
                _ => largest,
            });
        self.columns(
            render_image_side(original, "image-original", self.before.clone(), comparison_size, cx),
            render_image_side(modified, "image-modified", self.after.clone(), comparison_size, cx),
            cx,
        )
        .size_full()
        .overflow_hidden()
    }

    fn columns(&self, original: impl IntoElement, modified: impl IntoElement, cx: &App) -> Div {
        let column = || div().flex_1().min_w_0().min_h_0();
        let show_original = !self.images.original().is_missing();
        let show_modified = !self.images.modified().is_missing();
        h_flex()
            .items_stretch()
            .children(show_original.then(|| column().child(original)))
            .children(
                (show_original && show_modified)
                    .then(|| div().flex_shrink_0().border_l_1().border_color(cx.theme().border)),
            )
            .children(show_modified.then(|| column().child(modified)))
    }
}

fn render_image_side(
    side: &ImageSide,
    id: &'static str,
    version: SharedString,
    comparison_size: Size<u32>,
    cx: &App,
) -> impl IntoElement {
    let pane = v_flex().size_full().min_h_0().p_3();
    match side {
        ImageSide::Ready { image, width, height } => pane
            .child(
                h_flex().flex_1().min_h_0().justify_center().overflow_hidden().child(
                    img(image.clone())
                        .id(id)
                        .role(Role::Image)
                        .accessibility_id(id)
                        .aria_label(version)
                        .flex_none()
                        .w(relative(*width as f32 / comparison_size.width as f32))
                        .h(relative(*height as f32 / comparison_size.height as f32))
                        .object_fit(ObjectFit::Contain),
                ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .pt_2()
                    .text_center()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{width} × {height}")),
            ),
        ImageSide::TooLarge => pane.child(message_panel(i18n::image_preview_too_large(), "", cx)),
        ImageSide::Unavailable => {
            pane.child(message_panel(i18n::image_preview_unavailable(), "", cx))
        },
        ImageSide::Missing => pane,
    }
}

fn message_panel(title: &'static str, message: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_1p5()
        .p_4()
        .text_center()
        .child(div().font_semibold().child(title))
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(message))
}
