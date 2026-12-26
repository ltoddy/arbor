use std::collections::HashMap;

use gpui_kit::Pixels;
use gpui_kit::component::diff::{DiffFile, DiffLinePosition, DiffState};

use crate::workspace::diff::SIDES;

const NEARBY_LINES: usize = 32;

pub fn unified_anchor(state: &DiffState, file: Option<&DiffFile>) -> Option<DiffLinePosition> {
    let file = file?;
    let old = state.files().first().filter(|old| old.path() == file.path())?;
    let [original, modified] = SIDES.map(|side| state.top_visible_line(side));
    let top = modified.or(original)?;
    let number = top.line();
    let side = top.side();
    let mut by_text = HashMap::<_, Vec<_>>::new();
    let mut nearest = None;
    for (position, text) in file.source_lines() {
        let distance = (position.line().abs_diff(number), position.side() != side);
        if nearest.as_ref().is_none_or(|(best, _)| distance < *best) {
            nearest = Some((distance, position.clone()));
        }
        by_text.entry((position.side(), text)).or_default().push(position);
    }
    old.source_lines()
        .filter(|(position, _)| {
            position.side() == side && position.line().abs_diff(number) <= NEARBY_LINES
        })
        .filter_map(|(position, text)| {
            let matches = by_text.get(&(side, text))?;
            let matched = closest(matches, position.line(), DiffLinePosition::line)?;
            let shift = matched.line().abs_diff(position.line());
            (shift <= NEARBY_LINES).then_some(((position.line().abs_diff(number), shift), matched))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, position)| position.clone())
        .or_else(|| nearest.map(|(_, position)| position))
}

pub fn split_anchor(
    old: impl AsRef<str>,
    new: impl AsRef<str>,
    visible: &[(usize, Pixels)],
) -> Option<(usize, Pixels)> {
    let old = old.as_ref();
    let new = new.as_ref();
    let &(first, top) = visible.first()?;
    if old == new {
        return Some((first, top));
    }
    let mut lines = old.split_terminator('\n');
    let mut next = 0;
    let candidates: Vec<_> = visible
        .iter()
        .map(|&(row, y)| {
            let text = lines.nth(row.checked_sub(next)?)?;
            next = row + 1;
            Some((row, y, text))
        })
        .collect::<Option<_>>()?;
    let mut by_text: HashMap<_, Vec<_>> =
        candidates.iter().map(|&(_, _, text)| (text, Vec::new())).collect();
    let mut count = 0;
    for (row, text) in new.split_terminator('\n').enumerate() {
        count = row + 1;
        if let Some(matches) = by_text.get_mut(text) {
            matches.push(row);
        }
    }
    let mut distant = None;
    for (row, y, text) in candidates {
        let matches = &by_text[text];
        if let Some(&matched) = closest(matches, row, |line| *line) {
            if matched.abs_diff(row) <= NEARBY_LINES {
                return Some((matched, y));
            }
            if matches.len() == 1 && !text.trim().is_empty() && distant.is_none() {
                distant = Some((matched, y));
            }
        }
    }
    distant.or_else(|| Some((first.min(count.checked_sub(1)?), top)))
}

fn closest<T>(rows: &[T], row: usize, number: impl Fn(&T) -> usize) -> Option<&T> {
    let ix = rows.partition_point(|item| number(item) < row);
    ix.checked_sub(1)
        .and_then(|ix| rows.get(ix))
        .into_iter()
        .chain(rows.get(ix))
        .min_by_key(|item| number(item).abs_diff(row))
}
