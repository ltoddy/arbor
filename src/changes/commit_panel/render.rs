use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{Context, Div, InteractiveElement as _, ParentElement as _, Styled as _, div, rems};

use crate::changes::ChangesView;
use crate::i18n;
use crate::repository::{ChangeGroup, CommitMode};

impl ChangesView {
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
                    .label(i18n::amend_last_commit())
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
                    .aria_label(i18n::commit_message()),
            )
            .children((open && !ready && !amend).then(|| {
                div().text_xs().text_color(cx.theme().muted_foreground).child(i18n::stage_hint())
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
                            .label(if amend { i18n::amend() } else { i18n::commit() })
                            .disabled(!can_commit)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.request_commit(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("commit-and-push")
                            .small()
                            .label(i18n::commit_and_push_ellipsis())
                            .disabled(!can_commit || amend)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.request_commit_and_push(window, cx)
                            })),
                    ),
            )
    }
}
