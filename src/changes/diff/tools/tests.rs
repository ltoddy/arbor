use gpui_kit::component::diff::DiffSide;

use crate::changes::diff::tools::{ToolError, endpoint, preferred_line};
use crate::repository::{LineEndpoint, PatchError, SourceSide};

#[test]
fn preserves_the_source_side_and_one_based_line_for_a_selection() {
    for (side, expected, line) in [
        (DiffSide::Original, SourceSide::original(), 1),
        (DiffSide::Modified, SourceSide::modified(), 37),
    ] {
        let coordinate = usize::try_from(line).expect("small line number fits in usize");
        let actual = endpoint(side, coordinate).expect("convert diff position to endpoint");
        assert_eq!(actual, LineEndpoint::new(expected, line).expect("valid source coordinate"));
    }
}

#[test]
fn rejects_zero_as_an_invalid_patch_line_on_either_side() {
    for side in [DiffSide::Original, DiffSide::Modified] {
        assert!(matches!(
            endpoint(side, 0),
            Err(ToolError::Patch { source: PatchError::InvalidLineNumber })
        ));
    }
}

#[test]
fn accepts_maximum_patch_line_and_rejects_a_larger_coordinate() {
    let max_line = usize::try_from(u32::MAX).expect("target can represent a patch line");
    let max_endpoint = endpoint(DiffSide::Modified, max_line).expect("u32::MAX is valid");
    assert_eq!(max_endpoint.line(), u32::MAX);
    if let Some(overflow) = max_line.checked_add(1) {
        assert!(
            matches!(endpoint(DiffSide::Modified, overflow), Err(ToolError::LineNumber { line, .. }) if line == overflow)
        );
    }
}

#[test]
fn block_navigation_prefers_the_modified_line_and_falls_back_to_a_deleted_line() {
    assert_eq!(preferred_line(Some(17), Some(9)), Some((DiffSide::Modified, 17)));
    assert_eq!(preferred_line(Some(17), None), Some((DiffSide::Modified, 17)));
    assert_eq!(preferred_line(None, Some(9)), Some((DiffSide::Original, 9)));
    assert_eq!(preferred_line(None, None), None);
}
