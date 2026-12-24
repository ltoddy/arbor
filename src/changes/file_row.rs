use git2::Delta;
use gpui_kit::component::h_flex;
use gpui_kit::component::list::ListItem;
use gpui_kit::{App, Div, ParentElement as _, SharedString, Styled as _};

use crate::changes::labels;
use crate::repository::LineStats;

pub fn compact_row(id: SharedString, content: impl FnOnce(Div) -> Div) -> ListItem {
    ListItem::new(id).py_0p5().child(content(h_flex().w_full().min_w_0().gap_2()))
}

pub fn file_row(
    id: SharedString,
    status: Delta,
    stats: LineStats,
    cx: &App,
    content: impl FnOnce(Div) -> Div,
) -> ListItem {
    compact_row(id, |row| content(row).child(labels::file_status_trailing(status, stats, cx)))
}
