use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::diff::{DiffMode, DiffState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, h_flex,
};
use gpui_kit::{Context, Div, ParentElement as _, Styled as _, div};

use crate::changes::ChangesView;
use crate::changes::selection::adjacent_positions;
use crate::changes::state::PatchStatus;
use crate::i18n;

impl ChangesView {
    pub fn diff_toolbar(&self, cx: &Context<Self>) -> Div {
        let file_position = self.file_position(cx);
        let state = self.diff.read(cx);
        let mode = state.mode();
        let navigable = matches!(self.patch_status, PatchStatus::Ready)
            && state.files().iter().any(|file| file.additions() > 0 || file.deletions() > 0);
        let differences =
            state.files().iter().map(|file| file.additions() + file.deletions()).sum::<usize>();
        let controls = ButtonGroup::new("diff-mode")
            .small()
            .child(Button::new("split").label(i18n::split()).selected(mode == DiffMode::Split))
            .child(
                Button::new("unified").label(i18n::unified()).selected(mode == DiffMode::Unified),
            )
            .on_click(cx.listener(|this, selected: &Vec<usize>, _, cx| {
                let mode = if selected.contains(&0) { DiffMode::Split } else { DiffMode::Unified };
                this.diff.update(cx, |diff, cx| diff.set_mode(mode, cx));
                cx.notify();
            }));
        h_flex()
            .min_w_0()
            .flex_shrink_0()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("previous-change")
                    .small()
                    .ghost()
                    .label(i18n::previous())
                    .tooltip(i18n::previous_change())
                    .disabled(!navigable)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diff.update(cx, DiffState::previous_change)
                    })),
            )
            .child(
                Button::new("next-change")
                    .small()
                    .ghost()
                    .label(i18n::next())
                    .tooltip(i18n::next_change())
                    .disabled(!navigable)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.diff.update(cx, DiffState::next_change)),
                    ),
            )
            .children(file_position.map(|(position, total)| {
                let (previous, next) = adjacent_positions(position, total);
                h_flex()
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(cx.theme().border)
                    .pl_2()
                    .child(
                        Button::new("previous-file")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronLeft)
                            .accessibility_label(i18n::previous_file())
                            .tooltip(i18n::previous_file())
                            .disabled(previous.is_none())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(position) = previous {
                                    this.select_file_at(position, window, cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(i18n::file_position(position + 1, total)),
                    )
                    .child(
                        Button::new("next-file")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronRight)
                            .accessibility_label(i18n::next_file())
                            .tooltip(i18n::next_file())
                            .disabled(next.is_none())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(position) = next {
                                    this.select_file_at(position, window, cx);
                                }
                            })),
                    )
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .children(navigable.then(|| i18n::changed_lines(differences))),
            )
            .child(controls)
    }
}
