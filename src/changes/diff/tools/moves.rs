use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{
    DiffAnnotation, DiffDecoration, DiffLinePosition, DiffLineRange, DiffSide,
};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement as _, Styled as _, WeakEntity, Window, div,
};

use crate::changes::diff::DiffView;
use crate::repository::MoveBlock;
use crate::{i18n, theme};

impl DiffView {
    pub fn move_decorations(&self, cx: &App) -> Vec<DiffDecoration> {
        let Some(path) = self.state.read(cx).files().first().map(|file| file.path().clone()) else {
            return Vec::new();
        };
        let background = theme::moved_background(cx);
        let mut decorations = Vec::with_capacity(self.moves.len() * 2);
        for block in self.moves.iter() {
            decorations.push(DiffDecoration::new(DiffLineRange::new(
                path.clone(),
                DiffSide::Original,
                block.original_start() as usize,
                block.original_end() as usize,
            )));
            decorations.push(DiffDecoration::new(DiffLineRange::new(
                path.clone(),
                DiffSide::Modified,
                block.modified_start() as usize,
                block.modified_end() as usize,
            )));
        }
        decorations.into_iter().map(|decoration| decoration.with_background(background)).collect()
    }

    pub fn move_annotations(&self, cx: &App) -> Vec<DiffAnnotation> {
        let Some(path) = self.state.read(cx).files().first().map(|file| file.path().clone()) else {
            return Vec::new();
        };
        self.moves
            .iter()
            .enumerate()
            .map(|(index, block)| {
                let position = DiffLinePosition::new(
                    path.clone(),
                    DiffSide::Modified,
                    block.modified_start() as usize,
                );
                DiffAnnotation::line(("move-banner", index), position)
            })
            .collect()
    }
}

pub fn render_move_banner(
    view: WeakEntity<DiffView>,
    moves: Arc<Vec<MoveBlock>>,
    annotation: &DiffAnnotation,
    _window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Some(position) = annotation.position() else {
        return div().into_any_element();
    };
    let Some((index, block)) = moves.iter().enumerate().find(|(_, block)| {
        position.side() == DiffSide::Modified && position.line() == block.modified_start() as usize
    }) else {
        return div().into_any_element();
    };

    let from = line_range(block.original_start(), block.original_end());
    let to = line_range(block.modified_start(), block.modified_end());
    let label = match block.name() {
        Some(name) => i18n::move_banner_named(format!("{name}()"), from, to),
        None => i18n::move_banner_unnamed(from, to),
    };
    let accent = theme::moved_accent(cx);
    let background = theme::moved_background(cx);
    let target = DiffLinePosition::new(
        annotation.path().clone(),
        DiffSide::Original,
        block.original_start() as usize,
    );
    let locate = Button::new(("move-locate-source", index))
        .ghost()
        .xsmall()
        .label(i18n::move_locate_source())
        .tooltip(i18n::move_locate_source())
        .on_click(move |_, _, cx| {
            let target = target.clone();
            let _ = view.update(cx, |this, cx| {
                this.set_location(target.clone(), cx);
                this.reveal_position(target, cx);
            });
        });

    h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .rounded_md()
        .bg(background)
        .px_2()
        .py_0p5()
        .child(Icon::new(IconName::ArrowRightLeft).small().text_color(accent))
        .child(div().text_xs().text_color(cx.theme().foreground).child(label))
        .child(div().flex_1())
        .child(locate)
        .into_any_element()
}

fn line_range(start: u32, end: u32) -> String {
    if start == end { start.to_string() } else { format!("{start}–{end}") }
}
