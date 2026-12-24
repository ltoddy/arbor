use std::fs;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::WeakEntity;
use gpui_kit::component::IndexPath;

use crate::changes::file_list::FileList;
use crate::changes::tests::TestWorktree;
use crate::repository::{FileChange, RepositorySnapshot};

fn snapshot(fixture: &TestWorktree) -> Rc<RepositorySnapshot> {
    Rc::new(fixture.worktree().into_snapshot().expect("read fixture changes"))
}

fn change_at(list: &FileList, ix: IndexPath) -> &FileChange {
    list.file(ix).unwrap_or_else(|| panic!("expected a change at {ix:?}"))
}

#[test]
fn flattened_positions_round_trip_across_sections_with_a_shared_path() {
    let fixture = TestWorktree::new("main");
    fixture.write("a-staged.txt", b"first staged file\n");
    fixture.stage("a-staged.txt");
    fixture.write("middle.txt", b"index version\n");
    fixture.stage("middle.txt");
    fixture.write("middle.txt", b"working copy version\n");
    fixture.write("z-unstaged.txt", b"last unstaged file\n");
    let snapshot = snapshot(&fixture);
    let list = FileList::new(Rc::clone(&snapshot), WeakEntity::new_invalid());

    let expected = [
        IndexPath::new(0),
        IndexPath::new(1),
        IndexPath::new(0).section(1),
        IndexPath::new(1).section(1),
    ];
    assert_eq!(snapshot.changes().len(), expected.len(), "expected two files in each section");
    let paths = ["a-staged.txt", "middle.txt", "middle.txt", "z-unstaged.txt"];
    for (position, (ix, path)) in expected.into_iter().zip(paths).enumerate() {
        let file = change_at(&list, ix);
        assert_eq!(file.path(), Path::new(path), "row {ix:?}");
        assert_eq!(list.index_at(position), ix, "flattened position {position}");
        assert_eq!(list.file_position(file), Some((position, expected.len())), "change {file:?}");
    }
    assert!(list.file(IndexPath::new(2)).is_none(), "staged rows must not spill into unstaged");
    assert!(list.file(IndexPath::new(0).section(2)).is_none(), "unknown section must be empty");
    assert!(list.file(list.index_at(expected.len())).is_none(), "one-past-end is not a file");
}

#[test]
fn selection_keeps_the_previous_section_when_a_path_appears_in_both() {
    let fixture = TestWorktree::new("main");
    fixture.write("middle.txt", b"index version\n");
    fixture.stage("middle.txt");
    fixture.write("middle.txt", b"working copy version\n");
    let list = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());

    for ix in [IndexPath::new(0), IndexPath::new(0).section(1)] {
        assert_eq!(list.initial_selection(Some(change_at(&list, ix))), Some(ix));
    }
    assert_eq!(list.initial_selection(None), Some(IndexPath::new(0)), "default starts staged");
}

#[test]
fn refresh_keeps_selection_by_path_when_the_change_and_row_have_changed() {
    let fixture = TestWorktree::new("main");
    fixture.write("z.txt", b"old edit\n");
    let before = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());
    let selected = change_at(&before, IndexPath::new(0).section(1));

    fixture.write("a.txt", b"a new earlier row\n");
    fixture.write("z.txt", b"revised edit\nadditional line\n");
    let after = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());
    let expected = IndexPath::new(1).section(1);

    assert_ne!(change_at(&after, expected), selected, "fixture must change the selected entry");
    assert_eq!(after.initial_selection(Some(selected)), Some(expected));
}

#[test]
fn selection_follows_a_path_to_the_staged_section_instead_of_resetting_to_the_first_row() {
    let fixture = TestWorktree::new("main");
    fixture.write("a.txt", b"first file\n");
    fixture.stage("a.txt");
    fixture.write("z.txt", b"moving file\n");
    let before = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());
    let selected = change_at(&before, IndexPath::new(0).section(1));

    fixture.stage("z.txt");
    let after = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());

    assert_eq!(after.initial_selection(Some(selected)), Some(IndexPath::new(1)));
    assert_eq!(after.file_position(selected), None, "the old unstaged entry is not in the list");
}

#[test]
fn selection_follows_an_unstaged_path_past_another_unstaged_file() {
    let fixture = TestWorktree::new("main");
    fixture.write("a.txt", b"first unstaged change\n");
    fixture.write("z.txt", b"moving file\n");
    fixture.stage("z.txt");
    let before = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());
    let selected = change_at(&before, IndexPath::new(0));

    fixture.unstage("z.txt");
    let after = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());

    assert_eq!(after.initial_selection(Some(selected)), Some(IndexPath::new(1).section(1)));
}

#[test]
fn missing_selection_falls_back_to_the_first_nonempty_section() {
    let fixture = TestWorktree::new("main");
    fixture.write("previous.txt", b"previous selection\n");
    let before = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());
    let selected = change_at(&before, IndexPath::new(0).section(1));
    let root = fixture.repository().workdir().expect("fixture has a worktree");
    fs::remove_file(root.join("previous.txt")).expect("remove previous selection");
    let clean = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());
    assert_eq!(clean.initial_selection(Some(selected)), None, "clean repository has no file");

    fixture.write("remaining.txt", b"remaining change\n");
    let after = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());
    assert_eq!(after.initial_selection(Some(selected)), Some(IndexPath::new(0).section(1)));
    assert_eq!(FileList::default().initial_selection(Some(selected)), None, "no repository");
}

#[test]
fn removal_chooses_the_next_sorted_path_or_the_last_remaining_row() {
    let fixture = TestWorktree::new("main");
    for path in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"] {
        fixture.write(path, path.as_bytes());
    }
    let before = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());
    fixture.stage("b.txt");
    fixture.stage("e.txt");
    let after = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());

    for (old_ix, expected_ix, expected_path) in [(1, 1, "c.txt"), (4, 2, "d.txt")] {
        let removed = change_at(&before, IndexPath::new(old_ix).section(1));
        let neighbor = after.neighbor_after_removal(removed).expect("choose a nearby change");
        assert_eq!(
            neighbor,
            IndexPath::new(expected_ix).section(1),
            "removed {:?}",
            removed.path()
        );
        assert_eq!(change_at(&after, neighbor).path(), Path::new(expected_path));
    }
}

#[test]
fn removal_has_no_neighbor_if_the_path_is_still_present_or_the_group_is_empty() {
    let fixture = TestWorktree::new("main");
    fixture.write("only.txt", b"original worktree edit\n");
    let before = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());
    let selected = change_at(&before, IndexPath::new(0).section(1));
    fixture.write("only.txt", b"changed length in the same path\n");
    let updated = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());
    assert_eq!(updated.neighbor_after_removal(selected), None, "path is still in its group");

    fixture.stage("only.txt");
    let after = FileList::new(snapshot(&fixture), WeakEntity::new_invalid());
    assert_eq!(after.neighbor_after_removal(selected), None, "must not cross to the staged group");
}

#[test]
fn a_renamed_commit_file_has_both_paths_and_uses_the_flat_list() {
    use crate::changes::file_list::commit_file_label;
    use crate::changes::path::diff_path;
    use crate::i18n;

    let fixture = TestWorktree::new("main");
    fixture.write("Old Guide.txt", b"an unchanged file to rename\n");
    fixture.stage("Old Guide.txt");
    let root = fixture.commit(Some("HEAD"), "Add guide", &[]);
    let workdir = fixture.repository().workdir().expect("fixture has a worktree");
    fs::rename(workdir.join("Old Guide.txt"), workdir.join("New Guide.txt")).expect("rename guide");
    fixture.unstage("Old Guide.txt");
    fixture.stage("New Guide.txt");
    let tip = fixture.commit(Some("HEAD"), "Rename guide", &[root]);
    let details =
        Rc::new(fixture.worktree().commit_details(tip).expect("read renamed file details"));
    let list = FileList::from_commit(Rc::clone(&details));
    let ix = list.index_at(0);
    let file = list.committed_file(ix).expect("read the first committed file");
    let path = diff_path(file.path(), file.previous_path());
    assert_eq!(ix, IndexPath::new(0));
    assert!(std::ptr::eq(file, &details.files()[0]), "the list borrows the original file entry");
    assert!(list.committed_file(IndexPath::new(0).section(1)).is_none());
    assert!(list.file(ix).is_none(), "committed files are not staging targets");
    assert_eq!(
        commit_file_label(path.as_str(), file).as_str(),
        format!("Old Guide.txt → New Guide.txt, {}", i18n::status("Renamed")),
    );
}
