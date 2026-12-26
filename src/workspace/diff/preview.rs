use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::{App, Div, ParentElement as _, Styled as _};

use crate::i18n::Language;
use crate::repository::DiffExtent;
use crate::workspace::diff::DiffView;

impl DiffView {
    pub fn preview_notice(&self, cx: &App) -> Option<Div> {
        let (zh, en) = if self.patch_refresh.as_ref().is_some_and(|refresh| !refresh.is_pending()) {
            (
                "无法刷新分栏视图。当前显示的是旧版本，请重试刷新或切换到统一视图。",
                "Couldn’t refresh the split view. This diff is out of date. Refresh again or switch to unified view.",
            )
        } else if self.split_loading() {
            ("正在准备分栏视图", "Preparing split view")
        } else if self.split_failed {
            (
                "无法加载完整分栏。文件可能已更改，或超出显示限额。",
                "Couldn’t load the full split view. The file may have changed or exceeded the display limit.",
            )
        } else {
            match self.extent {
                DiffExtent::Regular => return None,
                DiffExtent::TooLarge => {
                    ("文件超出 Diff 显示限额。", "This file exceeds the diff display limit.")
                },
                DiffExtent::Truncated => (
                    "仅显示部分更改。不能按行或变更块操作。",
                    "Only some changes are shown. Line and block actions are unavailable.",
                ),
                DiffExtent::Preview
                    if self.split.is_some()
                        && self.mode == gpui_kit::component::diff::DiffMode::Split =>
                {
                    ("不能按行或变更块操作。", "Line and block actions are unavailable.")
                },
                DiffExtent::Preview => (
                    "预览仅显示更改附近的行。不能按行或变更块操作。",
                    "Preview shows only lines near changes. Line and block actions are unavailable.",
                ),
            }
        };
        let text = match Language::current() {
            Language::Chinese => zh,
            Language::English => en,
        };
        Some(
            h_flex()
                .flex_shrink_0()
                .gap_2()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(cx.theme().border)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .whitespace_normal()
                .children(self.split_loading().then(|| Spinner::new().xsmall()))
                .child(text),
        )
    }

    pub fn split_mode_label(&self) -> &'static str {
        if self.extent == DiffExtent::Regular || self.split.is_some() || !self.split_available() {
            return crate::i18n::split();
        }
        match Language::current() {
            Language::Chinese => "加载分栏",
            Language::English => "Load split view",
        }
    }

    pub fn reports_all_changes(&self) -> bool {
        matches!(self.extent, DiffExtent::Regular | DiffExtent::Preview)
    }
}
