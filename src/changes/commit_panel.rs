use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Div, Entity, InteractiveElement as _, ParentElement as _,
    Styled as _, Task, Window, div, rems,
};

use crate::changes::ChangesView;
use crate::repository::{self, ChangeGroup, CommitMode, FileChange, Upstream};

pub struct CommitPanel {
    message: Entity<TextareaState>,
    mode: CommitMode,
    busy: bool,
    error: Option<String>,
    _task: Option<Task<()>>,
}

impl CommitPanel {
    pub fn new(message: Entity<TextareaState>) -> Self {
        Self { message, mode: CommitMode::Create, busy: false, error: None, _task: None }
    }
}

impl ChangesView {
    pub fn repository_busy(&self) -> bool {
        self.choosing || self.loading_repository || self.commit_panel.busy
    }

    pub fn reset_commit_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_panel.mode = CommitMode::Create;
        self.commit_panel.error = None;
        self.commit_panel.message.update(cx, |message, cx| message.set_value("", window, cx));
    }

    pub fn set_included(&mut self, file: FileChange, window: &Window, cx: &mut Context<Self>) {
        if self.repository_busy() || !file.is_includable() {
            return;
        }
        let Some(repository) = &self.repository else { return };
        if !repository.changes().contains(&file) {
            return;
        }
        let group = match file.group() {
            ChangeGroup::Staged => ChangeGroup::Unstaged,
            ChangeGroup::Unstaged => ChangeGroup::Staged,
        };
        let root = repository.root().to_owned();
        let command =
            cx.background_spawn(async move { repository::set_included(&root, &[file], group) });
        self.commit_panel.busy = true;
        self.commit_panel.error = None;
        self.commit_panel._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = command.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.commit_panel.busy = false;
                if let Err(error) = result {
                    this.commit_panel.error = Some(error.to_string());
                }
                this.refresh(window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn can_commit(&self, cx: &Context<Self>) -> bool {
        !self.repository_busy()
            && self.repository.as_ref().is_some_and(|repo| match self.commit_panel.mode {
                CommitMode::Create => {
                    repo.changes().iter().any(|file| file.group() == ChangeGroup::Staged)
                },
                CommitMode::Amend => repo.has_commit(),
            })
            && !self.commit_panel.message.read(cx).value().trim().is_empty()
    }

    fn request_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_commit(cx) {
            return;
        }
        if self.commit_panel.mode == CommitMode::Create {
            self.run_commit(None, window, cx);
            return;
        }
        let entity = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let entity = entity.clone();
            dialog.confirm()
                .title("Amend the last commit?")
                .description("This replaces the last commit on the current branch with a new commit, using the staged changes and this message.")
                .ok_text("Amend commit")
                .on_ok(move |_, window, cx| {
                    let _ = entity.update(cx, |this, cx| this.run_commit(None, window, cx));
                    true
                })
        });
    }

    fn request_commit_and_push(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.can_commit(cx) || self.commit_panel.mode != CommitMode::Create {
            return;
        }
        let Some(repository) = &self.repository else { return };
        let root = repository.root().to_owned();
        let read = cx.background_spawn(async move { repository::upstream(&root) });
        self.commit_panel.busy = true;
        self.commit_panel.error = None;
        self.commit_panel._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.commit_panel.busy = false;
                match result {
                    Ok(target) => this.confirm_push(target, window, cx),
                    Err(error) => this.commit_panel.error = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn confirm_push(&self, target: Upstream, window: &mut Window, cx: &mut Context<Self>) {
        let entity = cx.weak_entity();
        let description = format!(
            "Commit the staged changes and push all outgoing commits on this branch to {}.",
            target.label()
        );
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let entity = entity.clone();
            let target = target.clone();
            dialog
                .confirm()
                .title("Commit and push?")
                .description(description.clone())
                .ok_text("Commit and push")
                .on_ok(move |_, window, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        if this.commit_panel.mode == CommitMode::Create {
                            this.run_commit(Some(target.clone()), window, cx);
                        }
                    });
                    true
                })
        });
    }

    fn run_commit(&mut self, target: Option<Upstream>, window: &Window, cx: &mut Context<Self>) {
        if !self.can_commit(cx) {
            return;
        }
        let Some(repository) = &self.repository else { return };
        let root = repository.root().to_owned();
        let message = self.commit_panel.message.read(cx).value().to_string();
        let mode = self.commit_panel.mode;
        let command =
            cx.background_spawn(async move { commit_then_push(root, message, mode, target) });
        self.commit_panel.busy = true;
        self.commit_panel.error = None;
        self.commit_panel._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = command.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.commit_panel.busy = false;
                match result {
                    Ok(push_error) => {
                        this.reset_commit_panel(window, cx);
                        this.commit_panel.error = push_error;
                    },
                    Err(error) => this.commit_panel.error = Some(error.to_string()),
                }
                this.refresh(window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn commit_controls(&self, cx: &Context<Self>) -> Div {
        let open = self.repository.is_some();
        let busy = self.repository_busy();
        let can_commit = self.can_commit(cx);
        let amend = self.commit_panel.mode == CommitMode::Amend;
        let can_amend = self.repository.as_ref().is_some_and(|repo| repo.has_commit());
        let ready = self.repository.as_ref().is_some_and(|repo| {
            repo.changes().iter().any(|file| file.group() == ChangeGroup::Staged)
        });
        v_flex()
            .flex_shrink_0()
            .p_3()
            .gap_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                Checkbox::new("amend-commit")
                    .small()
                    .label("Amend last commit")
                    .checked(amend)
                    .disabled(busy || !can_amend)
                    .on_change(cx.listener(|this, checked, _, cx| {
                        this.commit_panel.mode =
                            if *checked { CommitMode::Amend } else { CommitMode::Create };
                        cx.notify();
                    })),
            )
            .child(
                Textarea::new(&self.commit_panel.message)
                    .h(rems(5.))
                    .disabled(!open || busy)
                    .accessibility_id("commit-message")
                    .aria_label("Commit message"),
            )
            .children((open && !ready && !amend).then(|| {
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Check a file to stage it for commit.")
            }))
            .children(self.commit_panel.error.as_ref().map(|error| {
                div()
                    .id("git-command-error")
                    .max_h_24()
                    .overflow_y_scrollbar()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(error.clone())
            }))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("commit")
                            .small()
                            .primary()
                            .label(if amend { "Amend…" } else { "Commit" })
                            .disabled(!can_commit)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.request_commit(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("commit-and-push")
                            .small()
                            .label("Commit and push…")
                            .disabled(!can_commit || amend)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.request_commit_and_push(window, cx)
                            })),
                    ),
            )
    }
}

fn commit_then_push(
    root: PathBuf,
    message: String,
    mode: CommitMode,
    target: Option<Upstream>,
) -> Result<Option<String>, repository::CommandError> {
    if let Some(target) = &target {
        repository::validate_upstream(&root, target)?;
    }
    repository::commit(&root, &message, mode)?;
    Ok(target.and_then(|target| {
        repository::push(&root, &target)
            .err()
            .map(|error| format!("Committed locally, but could not push. {error}"))
    }))
}
