pub fn adjacent_positions(position: usize, total: usize) -> (Option<usize>, Option<usize>) {
    let previous = position.checked_sub(1);
    let next = (position + 1 < total).then_some(position + 1);
    (previous, next)
}
