use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use git2::{Repository, Signature};
use gpui_kit::component::diff::DiffMode;
use gpui_kit::test::{TestAppContextExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Role, TestAppContext, WindowOptions};

use crate::changes::view::ChangesView;
use crate::repository::{WatchChanges, Worktree};

async fn open_changes_from_snapshot(
    root: &Path,
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<ChangesView>) {
    let snapshot = Worktree::open(root)
        .expect("open fixture worktree")
        .into_snapshot()
        .expect("read fixture worktree snapshot");
    cx.update(gpui_kit::init);
    cx.update(move |cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
            cx.new(|cx| {
                let mut view = ChangesView::new(None, window, cx);
                view.install_repository(snapshot, None, window, cx);
                view
            })
        })
    })
    .await
    .expect("open changes window from snapshot")
}

#[gpui_kit::test]
async fn first_worktree_change_renders_the_diff(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("create temporary worktree");
    let repo = Repository::init(directory.path()).expect("initialize worktree");
    let file = directory.path().join("file.txt");
    fs::write(&file, "before\n").expect("write initial file");
    let mut index = repo.index().expect("open index");
    index.add_path(Path::new("file.txt")).expect("stage fixture");
    index.write().expect("write index");
    let tree = repo.find_tree(index.write_tree().expect("write tree")).expect("read tree");
    let author = Signature::now("Arbor Test", "arbor@example.invalid").expect("create signature");
    repo.commit(Some("HEAD"), &author, &author, "Initial version", &tree, &[])
        .expect("commit fixture");

    let root = directory.path().canonicalize().expect("resolve fixture worktree");
    let (handle, view) = open_changes_from_snapshot(&root, cx).await;
    cx.update_window(handle, |_, window, cx| {
        assert!(view.read(cx).selected.is_none(), "the worktree should start clean");
        assert!(window.find_all_by_role(Role::Document).is_empty(), "no initial Diff");
    })
    .expect("verify clean workspace");

    fs::write(&file, "after\n").expect("modify tracked file");
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.read_repository(root, Some(WatchChanges::default()), window, cx);
        });
    })
    .expect("deliver automatic refresh");

    cx.wait_for(handle, Duration::from_secs(1), |_, cx| view.read(cx).patch_status.is_ready())
        .await;
    let notified = Rc::new(Cell::new(false));
    let _subscription = cx.update(|cx| {
        let notified = Rc::clone(&notified);
        cx.observe(&view, move |_, _| notified.set(true))
    });
    cx.update_window(handle, |_, window, cx| window.simulate_next_frame(cx))
        .expect("run scheduled frame callbacks");
    assert!(notified.get(), "mounting the first Diff should request a follow-up layout");

    cx.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        let lines = window.find_all_by_role(Role::Label);
        let original = lines.iter().find(|line| line.visible() && line.value() == Some("before"));
        let modified = lines.iter().find(|line| line.visible() && line.value() == Some("after"));
        assert!(
            original.zip(modified).is_some_and(|(original, modified)| {
                original.bounds().right() < modified.bounds().left()
            }),
            "the Diff should show both versions side by side"
        );
    })
    .expect("draw the follow-up frame");
}

#[gpui_kit::test]
async fn one_sided_diffs_do_not_change_the_display_preference(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("create temporary worktree");
    let root = directory.path().canonicalize().expect("resolve fixture worktree");
    let repo = Repository::init(&root).expect("initialize worktree");
    let mut index = repo.index().expect("open index");
    for (path, contents) in [("c-deleted.txt", "deleted\n"), ("d-modified.txt", "before\n")] {
        fs::write(root.join(path), contents).expect("write tracked file");
        index.add_path(Path::new(path)).expect("stage tracked file");
    }
    let tree = repo.find_tree(index.write_tree().expect("write tree")).expect("read tree");
    let author = Signature::now("Arbor Test", "arbor@example.invalid").expect("create signature");
    repo.commit(Some("HEAD"), &author, &author, "Initial version", &tree, &[])
        .expect("commit fixture");

    fs::write(root.join("a-added.txt"), "added\n").expect("write added file");
    index.add_path(Path::new("a-added.txt")).expect("stage added file");
    index.write().expect("write index");
    fs::write(root.join("b-untracked.txt"), "untracked\n").expect("write untracked file");
    fs::remove_file(root.join("c-deleted.txt")).expect("delete tracked file");
    fs::write(root.join("d-modified.txt"), "after\n").expect("modify tracked file");

    let (handle, view) = open_changes_from_snapshot(&root, cx).await;

    for contents in ["added", "untracked", "deleted"] {
        cx.wait_for(handle, Duration::from_secs(1), |_, cx| view.read(cx).patch_status.is_ready())
            .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(view.read(cx).diff.read(cx).mode(), DiffMode::Unified, "{contents}");
            assert!(window.try_find("split").is_none(), "no split toggle for {contents}");
            assert!(
                window
                    .find_all_by_role(Role::Label)
                    .iter()
                    .any(|line| line.visible() && line.value() == Some(contents)),
                "the {contents} line should still be visible"
            );
            window.click("next-file", cx);
        })
        .expect("verify a one-sided diff and navigate to the next file");
    }

    cx.wait_for(handle, Duration::from_secs(1), |_, cx| view.read(cx).patch_status.is_ready())
        .await;
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(view.read(cx).diff.read(cx).mode(), DiffMode::Split, "restore the default");
        window.click("unified", cx);
        assert_eq!(view.read(cx).diff.read(cx).mode(), DiffMode::Unified, "apply the choice");
        window.click("previous-file", cx);
        assert!(window.try_find("split").is_none(), "no split toggle for the deleted file");
        window.click("next-file", cx);
        assert!(window.find("split").visible(), "restore the toggle for the modified file");
        assert_eq!(view.read(cx).diff.read(cx).mode(), DiffMode::Unified, "restore the choice");
    })
    .expect("verify the display preference survives file navigation");
}
