use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window, div, rems,
};

use crate::repository::{ChangeGroup, CommitMode, GitWorktree, RepositorySnapshot, Upstream};
use crate::{i18n, theme};

pub enum CommitPanelEvent {
    BusyChanged,
    Finished,
    PushFinished,
}

#[derive(Clone)]
enum CommitIntent {
    Commit(CommitMode),
    CommitAndPush(Upstream),
}

impl CommitIntent {
    fn commit(mode: CommitMode) -> Self {
        Self::Commit(mode)
    }

    fn commit_and_push(target: Upstream) -> Self {
        Self::CommitAndPush(target)
    }

    fn mode(&self) -> CommitMode {
        match self {
            Self::Commit(mode) => *mode,
            Self::CommitAndPush(_) => CommitMode::Create,
        }
    }
}

pub struct CommitPanel {
    repository: Option<Rc<RepositorySnapshot>>,
    blocked: bool,
    message: Entity<TextareaState>,
    mode: CommitMode,
    error: Option<SharedString>,
    task: Option<Task<()>>,
    pushing: bool,
    _message_subscription: Subscription,
}

impl EventEmitter<CommitPanelEvent> for CommitPanel {}

impl CommitPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message =
            cx.new(|cx| TextareaState::new(window, cx).placeholder(i18n::commit_message()));
        let message_subscription = cx.subscribe(&message, |_, _, _: &InputEvent, cx| cx.notify());
        Self {
            repository: None,
            blocked: false,
            message,
            mode: CommitMode::Create,
            error: None,
            task: None,
            pushing: false,
            _message_subscription: message_subscription,
        }
    }

    pub fn set_repository(
        &mut self,
        repository: Rc<RepositorySnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.repository.as_ref().is_none_or(|previous| previous.root() != repository.root()) {
            self.reset(window, cx);
        }
        self.repository = Some(repository);
        cx.notify();
    }

    pub fn clear_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.repository.take().is_some() {
            self.reset(window, cx);
            cx.notify();
        }
    }

    pub fn set_blocked(&mut self, blocked: bool, cx: &mut Context<Self>) {
        if self.blocked != blocked {
            self.blocked = blocked;
            cx.notify();
        }
    }

    pub fn show_error(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        self.error = error;
        cx.notify();
    }

    pub fn is_busy(&self) -> bool {
        self.task.is_some()
    }

    pub fn is_write_busy(&self) -> bool {
        self.is_busy() && !self.pushing
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = CommitMode::Create;
        self.error = None;
        self.message.update(cx, |message, cx| message.set_value("", window, cx));
    }

    fn is_blocked(&self) -> bool {
        self.blocked || self.is_busy()
    }

    fn has_staged_changes(&self) -> bool {
        self.repository.as_ref().is_some_and(|repo| {
            repo.changes().iter().any(|file| file.group() == ChangeGroup::Staged)
        })
    }

    fn has_commit(&self) -> bool {
        self.repository.as_ref().is_some_and(|repo| repo.has_commit())
    }

    fn is_ready(&self, cx: &App) -> bool {
        !self.is_blocked()
            && match self.mode {
                CommitMode::Create => self.has_staged_changes(),
                CommitMode::Amend => self.has_commit(),
            }
            && self.message.read(cx).text().chars().any(|ch| !ch.is_whitespace())
    }

    fn request_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_ready(cx) {
            return;
        }
        let Some(repository) = self.repository.clone() else { return };
        self.submit_commit(repository, CommitIntent::commit(self.mode), window, cx);
    }

    fn request_commit_and_push(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.is_ready(cx) || self.mode != CommitMode::Create {
            return;
        }
        let Some(repository) = self.repository.clone() else { return };
        let root = repository.root().to_owned();
        let read = cx.background_spawn(async move { GitWorktree::open(root)?.upstream() });
        self.error = None;
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.task = None;
                match result {
                    Ok(target) => this.submit_commit(
                        repository,
                        CommitIntent::commit_and_push(target),
                        window,
                        cx,
                    ),
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                cx.emit(CommitPanelEvent::BusyChanged);
                cx.notify();
            });
        }));
        cx.emit(CommitPanelEvent::BusyChanged);
        cx.notify();
    }

    fn submit_commit(
        &mut self,
        repository: Rc<RepositorySnapshot>,
        intent: CommitIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let push_description = match &intent {
            CommitIntent::Commit(CommitMode::Create) => {
                self.run_commit(&repository, &intent, window, cx);
                return;
            },
            CommitIntent::Commit(CommitMode::Amend) => None,
            CommitIntent::CommitAndPush(target) => {
                Some(i18n::push_confirm_description(target.label()))
            },
        };
        let entity = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let entity = entity.clone();
            let repository = Rc::clone(&repository);
            let intent = intent.clone();
            let dialog = dialog.bg(theme::popup_surface(cx)).confirm();
            let dialog = match &push_description {
                Some(description) => dialog
                    .title(i18n::push_confirm_title())
                    .description(description.clone())
                    .ok_text(i18n::commit_and_push()),
                None => dialog
                    .title(i18n::amend_confirm_title())
                    .description(i18n::amend_confirm_description())
                    .ok_text(i18n::amend_commit()),
            };
            dialog.on_ok(move |_, window, cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.run_commit(&repository, &intent, window, cx);
                });
                true
            })
        });
    }

    fn run_commit(
        &mut self,
        repository: &Rc<RepositorySnapshot>,
        intent: &CommitIntent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode != intent.mode()
            || self.repository.as_ref().is_none_or(|current| !Rc::ptr_eq(current, repository))
            || !self.is_ready(cx)
        {
            return;
        }
        let root = repository.root().to_owned();
        let expected = repository.commit_state();
        let message = self.message.read(cx).text().to_string();
        let intent = intent.clone();
        let command = cx.background_spawn(async move {
            let git = GitWorktree::open(root)?;
            match intent {
                CommitIntent::Commit(mode) => git.commit(message, mode, &expected).map(|()| None),
                CommitIntent::CommitAndPush(target) => git
                    .commit_for_push(message, &target, &expected)
                    .map(|pending| Some((git, pending))),
            }
        });
        self.error = None;
        let root = repository.root().to_owned();
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = command.await;
            let pushing = matches!(result, Ok(Some(_)));
            let _ = this.update_in(cx, |this, window, cx| {
                this.pushing = pushing;
                if !pushing {
                    this.task = None;
                }
                match &result {
                    Ok(_) => this.reset(window, cx),
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                cx.emit(CommitPanelEvent::Finished);
                cx.notify();
            });
            if let Ok(Some((git, pending))) = result {
                let push = cx.background_spawn(async move { git.push_committed(pending) }).await;
                let _ = this.update_in(cx, |this, _, cx| {
                    this.task = None;
                    this.pushing = false;
                    if this.repository.as_ref().is_some_and(|repo| repo.root() == root)
                        && let Err(error) = push
                    {
                        this.error = Some(i18n::commit_push_failed(error).into());
                    }
                    cx.emit(CommitPanelEvent::PushFinished);
                    cx.notify();
                });
            }
        }));
        cx.emit(CommitPanelEvent::BusyChanged);
        cx.notify();
    }
}

impl Render for CommitPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.repository.is_some();
        let busy = self.is_blocked();
        let ready = self.is_ready(cx);
        let amend = self.mode == CommitMode::Amend;
        let show_hint = open && !self.has_staged_changes() && !amend;
        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .px_3()
            .pt_2p5()
            .pb_2p5()
            .gap_1p5()
            .child(
                Checkbox::new("amend-commit")
                    .flex_shrink_0()
                    .small()
                    .label(i18n::amend_last_commit())
                    .checked(amend)
                    .disabled(busy || !self.has_commit())
                    .on_change(cx.listener(|this, checked, _, cx| {
                        if !this.is_blocked() && this.has_commit() {
                            this.mode =
                                if *checked { CommitMode::Amend } else { CommitMode::Create };
                            cx.notify();
                        }
                    })),
            )
            .child(
                Textarea::new(&self.message)
                    .bg(if !open || busy {
                        theme::disabled_input_surface(cx)
                    } else {
                        theme::editor_surface(cx)
                    })
                    .flex_1()
                    .min_h(rems(2.25))
                    .disabled(!open || busy)
                    .accessibility_id("commit-message")
                    .aria_label(i18n::commit_message()),
            )
            .children((show_hint || self.error.is_some()).then(|| {
                v_flex()
                    .h_auto()
                    .min_h_0()
                    .max_h_24()
                    .gap_1()
                    .text_xs()
                    .overflow_y_scrollbar()
                    .id("commit-feedback")
                    .children(show_hint.then(|| {
                        div().text_color(cx.theme().muted_foreground).child(i18n::stage_hint())
                    }))
                    .children(self.error.as_ref().map(|error| {
                        div()
                            .id("git-command-error")
                            .text_color(cx.theme().danger)
                            .child(error.clone())
                    }))
            }))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("commit")
                            .small()
                            .primary()
                            .label(if amend { i18n::amend() } else { i18n::commit() })
                            .disabled(!ready)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.request_commit(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("commit-and-push")
                            .small()
                            .label(i18n::commit_and_push_ellipsis())
                            .loading(self.pushing)
                            .disabled(!ready || amend)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.request_commit_and_push(window, cx)
                            })),
                    ),
            )
    }
}
