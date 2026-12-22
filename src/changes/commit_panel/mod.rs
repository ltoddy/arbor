use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::TextareaState;
use gpui_kit::{AppContext as _, Context, Entity, Task, Window};

use crate::changes::ChangesView;
use crate::i18n;
use crate::repository::{self, ChangeGroup, CommitMode, FileChange, Upstream};

mod logic;
mod render;

use self::logic::commit_then_push;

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
            dialog
                .confirm()
                .title(i18n::amend_confirm_title())
                .description(i18n::amend_confirm_description())
                .ok_text(i18n::amend_commit())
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
        let description = i18n::push_confirm_description(target.label());
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let entity = entity.clone();
            let target = target.clone();
            dialog
                .confirm()
                .title(i18n::push_confirm_title())
                .description(description.clone())
                .ok_text(i18n::commit_and_push())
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
}
