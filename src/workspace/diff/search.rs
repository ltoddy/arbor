use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{DiffDecoration, DiffLinePosition, DiffLineRange};
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Focusable as _, IntoElement, ParentElement as _,
    Styled as _, Window, div,
};

use crate::i18n;
use crate::workspace::diff::{DiffView, SIDES};

impl DiffView {
    pub fn show_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search_input.focus_handle(cx).focus(window, cx);
        self.update_search(cx);
    }

    pub fn close_search(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        self.reset_search(cx);
    }

    pub fn clear_search_results(&mut self) {
        self.search_revision = self.search_revision.wrapping_add(1);
        self.search_task = None;
        self.matches.clear();
        self.match_index = None;
    }

    fn reset_search(&mut self, cx: &mut Context<Self>) {
        self.clear_search_results();
        self.highlight_split_matches(cx);
        cx.notify();
    }

    pub fn update_search(&mut self, cx: &mut Context<Self>) {
        self.search(true, cx);
    }

    pub fn refresh_search(&mut self, cx: &mut Context<Self>) {
        self.search(false, cx);
    }

    fn search(&mut self, reveal_first: bool, cx: &mut Context<Self>) {
        self.reset_search(cx);
        if !self.search_open {
            return;
        }
        let query = self.search_input.read(cx).text().to_string();
        if query.is_empty() {
            return;
        }
        let Some(file) = self.state.read(cx).files().first().cloned() else {
            return;
        };
        let split = self.split_entity().map(|split| split.read(cx).search_document());
        let revision = self.search_revision;
        let target_revision = self.revision;
        let search = cx.background_spawn(async move {
            if let Some((document, path)) = split {
                let mut matches = Vec::new();
                for side in SIDES {
                    matches.extend(
                        document
                            .text(side)
                            .split_terminator('\n')
                            .enumerate()
                            .filter(|(_, text)| text.contains(query.as_str()))
                            .map(|(ix, _)| DiffLinePosition::new(path.clone(), side, ix + 1)),
                    );
                }
                matches.sort_by_key(|position| position.line());
                matches
            } else {
                file.source_lines()
                    .filter(|(_, text)| text.contains(query.as_str()))
                    .map(|(position, _)| position)
                    .collect()
            }
        });
        self.search_task = Some(cx.spawn(async move |view, cx| {
            let matches = search.await;
            let _ = view.update(cx, |this, cx| {
                if this.search_revision != revision || this.revision != target_revision {
                    return;
                }
                this.matches = matches;
                this.match_index = (!this.matches.is_empty()).then_some(0);
                if reveal_first {
                    this.reveal_match(cx);
                } else {
                    this.highlight_split_matches(cx);
                }
                cx.notify();
            });
        }));
    }

    pub fn line_decorations(&self, cx: &gpui_kit::App) -> Vec<DiffDecoration> {
        if !self.search_open {
            return Vec::new();
        }
        let mut decorations = Vec::new();
        let highlight = |position: &DiffLinePosition, opacity: f32| {
            let range = DiffLineRange::new(
                position.path().clone(),
                position.side(),
                position.line(),
                position.line(),
            );
            DiffDecoration::new(range).with_background(cx.theme().primary.opacity(opacity))
        };
        if self.matches.len() <= 128 {
            decorations.extend(self.matches.iter().map(|position| highlight(position, 0.18)));
        }
        if let Some(position) = self.match_index.and_then(|index| self.matches.get(index)) {
            decorations.push(highlight(position, 0.4));
        }
        decorations
    }

    fn reveal_match(&mut self, cx: &mut Context<Self>) {
        self.highlight_split_matches(cx);
        if let Some(position) = self.match_index.and_then(|index| self.matches.get(index)).cloned()
        {
            self.set_location(position.clone(), cx);
            self.reveal_position(position, cx);
        }
    }

    pub fn move_match(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let count = self.matches.len();
        if count == 0 {
            return;
        }
        let current = self.match_index.unwrap_or(0);
        self.match_index =
            Some(if backwards { (current + count - 1) % count } else { (current + 1) % count });
        self.reveal_match(cx);
        cx.notify();
    }

    pub fn render_search(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let button = |id: &'static str, icon: IconName, label: &'static str| {
            Button::new(id).small().ghost().compact().icon(icon).accessibility_label(label)
        };
        let navigate = |id, icon, label, backwards| {
            button(id, icon, label)
                .disabled(self.matches.is_empty())
                .on_click(cx.listener(move |this, _, _, cx| this.move_match(backwards, cx)))
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_1p5()
            .flex_shrink_0()
            .child(div().flex_1().min_w_0().child(Input::new(&self.search_input).small()))
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} / {}",
                        self.match_index.map_or(0, |index| index + 1),
                        self.matches.len()
                    )),
            )
            .child(navigate(
                "previous-diff-match",
                IconName::ChevronUp,
                i18n::previous_match(),
                true,
            ))
            .child(navigate("next-diff-match", IconName::ChevronDown, i18n::next_match(), false))
            .child(
                button("close-diff-search", IconName::X, i18n::close_search())
                    .on_click(cx.listener(|this, _, window, cx| this.close_search(window, cx))),
            )
            .into_any_element()
    }
}
