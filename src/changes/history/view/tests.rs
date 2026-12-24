use std::collections::HashSet;

use crate::changes::history::view::ancestors;
use crate::changes::tests::TestWorktree;

#[cfg(feature = "driver")]
#[gpui_kit::test]
async fn commit_file_header_shows_line_totals_for_the_selected_commit(
    cx: &mut gpui_kit::TestAppContext,
) {
    use std::time::Duration;

    use gpui_kit::test::{TestAppContextExt as _, TestWindowExt as _};
    use gpui_kit::{AppContext as _, SharedString, WindowOptions};

    use crate::changes::history::view::{Details, HistoryView};
    use crate::i18n;

    let fixture = TestWorktree::new("main");
    fixture.write("edited.txt", b"before\n");
    fixture.stage("edited.txt");
    let root = fixture.commit(Some("HEAD"), "Initial files", &[]);
    fixture.write("edited.txt", b"after\n");
    fixture.stage("edited.txt");
    fixture.write("added.txt", b"first\nsecond\n");
    fixture.stage("added.txt");
    let tip = fixture.commit(Some("HEAD"), "Change two files", &[root]);
    fixture.write("edited.txt", b"not committed\n");
    let path = fixture.repository().workdir().expect("fixture worktree").to_owned();

    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::install(cx);
    });
    let (handle, view) = cx
        .update(move |cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    let mut view = HistoryView::new(window, cx);
                    view.load(path, window, cx);
                    view
                })
            })
        })
        .await
        .expect("open history window");

    cx.wait_for(handle, Duration::from_secs(1), |_, cx| {
        let view = view.read(cx);
        view.selected_commit == Some(tip) && matches!(view.details, Details::Ready(_))
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let totals = window.find("commit-line-totals");
        assert!(totals.visible(), "the commit file header shows its line totals");
        assert_eq!(totals.label(), Some(i18n::line_totals(3, 1).as_str()));
        window.click(SharedString::from(root.to_string()), cx);
    })
    .expect("check the latest commit and select the initial commit");

    cx.wait_for(handle, Duration::from_secs(1), |_, cx| {
        let view = view.read(cx);
        view.selected_commit == Some(root) && matches!(view.details, Details::Ready(_))
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("commit-line-totals").label(),
            Some(i18n::line_totals(1, 0).as_str()),
            "the summary follows the selected commit"
        );
    })
    .expect("check the initial commit totals");
}

#[test]
fn ancestors_include_both_merge_parents_but_not_unrelated_commits_or_descendants() {
    let fixture = TestWorktree::new("main");
    let root = fixture.commit(Some("HEAD"), "Root", &[]);
    let first = fixture.commit(Some("HEAD"), "First parent", &[root]);
    let second = fixture.commit(Some("refs/heads/side"), "Second parent", &[root]);
    let merge = fixture.commit(Some("HEAD"), "Join branches", &[first, second]);
    fixture.commit(Some("HEAD"), "Child of merge", &[merge]);
    fixture.commit(Some("refs/heads/separate"), "Unrelated", &[]);
    let history = fixture.worktree().history().expect("read the merge graph");

    assert_eq!(ancestors(history.commits(), merge), HashSet::from([merge, first, second, root]));
    assert_eq!(ancestors(history.commits(), second), HashSet::from([second, root]));
}

#[test]
fn ancestors_stop_at_the_first_unloaded_parent() {
    let fixture = TestWorktree::new("main");
    let root = fixture.commit(Some("HEAD"), "Root", &[]);
    let parent = fixture.commit(Some("HEAD"), "Unloaded parent", &[root]);
    let tip = fixture.commit(Some("HEAD"), "Loaded tip", &[parent]);
    let history = fixture.worktree().history().expect("read the complete graph");
    let loaded: Vec<_> =
        history.commits().iter().filter(|entry| entry.id() != parent).cloned().collect();

    assert_eq!(ancestors(&loaded, tip), HashSet::from([tip, parent]));
}

#[test]
fn an_unloaded_tip_does_not_include_the_other_loaded_commits() {
    let fixture = TestWorktree::new("main");
    let root = fixture.commit(Some("HEAD"), "Loaded root", &[]);
    let tip = fixture.commit(None, "Unreferenced tip", &[root]);
    let history = fixture.worktree().history().expect("read the loaded commit graph");

    assert_eq!(ancestors(history.commits(), tip), HashSet::from([tip]));
    assert_eq!(ancestors(&[], tip), HashSet::from([tip]));
}
