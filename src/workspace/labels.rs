use std::path::Path;

use git2::Delta;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex};
use gpui_kit::{
    App, Div, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};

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

pub fn diff_path(path: impl AsRef<Path>, previous: Option<&Path>) -> SharedString {
    let path = path.as_ref();
    match previous {
        Some(previous) => format!("{} → {}", previous.display(), path.display()).into(),
        None => path.display().to_string().into(),
    }
}

pub fn file_status_trailing(status: Delta, cx: &App) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .text_xs()
        .font_family(cx.theme().mono_font_family.clone())
        .font_semibold()
        .text_color(theme::file_status_color(status, cx))
        .child(status_letter(status))
}

pub fn total_line_stats(id: &'static str, stats: LineStats, cx: &App) -> impl IntoElement {
    let (additions, deletions) = (stats.additions(), stats.deletions());
    h_flex()
        .id(id)
        .role(Role::Label)
        .aria_label(i18n::line_totals(additions, deletions))
        .flex_shrink_0()
        .gap_1()
        .text_xs()
        .font_family(cx.theme().mono_font_family.clone())
        .child(added_lines(additions, cx))
        .child(deleted_lines(deletions, cx))
}

fn added_lines(count: usize, cx: &App) -> Div {
    div().text_color(cx.theme().success).child(format!("+{count}"))
}

fn deleted_lines(count: usize, cx: &App) -> Div {
    div().text_color(cx.theme().danger).child(format!("-{count}"))
}
