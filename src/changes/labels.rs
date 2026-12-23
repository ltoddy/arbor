use git2::Delta;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, IntoElement, ParentElement as _, Styled as _, div};

use crate::repository::{BranchKind, LineStats, status_letter};
use crate::{i18n, theme};

pub fn branch_label(kind: &BranchKind) -> String {
    match kind {
        BranchKind::Named(name) => name.clone(),
        BranchKind::DetachedHead => i18n::detached_head().to_owned(),
        BranchKind::DetachedAt(id) => i18n::detached_at(id),
        BranchKind::Unknown => i18n::unknown_head().to_owned(),
    }
}

pub fn file_status_trailing(status: Delta, stats: LineStats, cx: &App) -> impl IntoElement {
    h_flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .text_xs()
        .font_family(cx.theme().mono_font_family.clone())
        .child(
            div()
                .font_semibold()
                .text_color(theme::file_status_color(status, cx))
                .child(status_letter(status)),
        )
        .when(stats.additions() > 0, |row| {
            row.child(div().text_color(cx.theme().success).child(format!("+{}", stats.additions())))
        })
        .when(stats.deletions() > 0, |row| {
            row.child(div().text_color(cx.theme().danger).child(format!("-{}", stats.deletions())))
        })
}
