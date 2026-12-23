use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use git2::{Repository, Signature};
use gpui_kit::test::{TestAppContextExt as _, TestQueryExt as _};
use gpui_kit::{AppContext as _, Role, TestAppContext, WindowOptions};

use crate::changes::view::ChangesView;
use crate::repository::WatchChanges;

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

    cx.update(gpui_kit::init);
    let root = directory.path().canonicalize().expect("resolve fixture worktree");
    let (handle, view) = cx
        .update({
            let root = root.clone();
            move |cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                    cx.new(|cx| ChangesView::new(Some(root), window, cx))
                })
            }
        })
        .await
        .expect("open changes window");
    cx.wait_for(handle, Duration::from_secs(1), |_, cx| view.read(cx).repository.is_some()).await;
    cx.update_window(handle, |_, window, cx| {
        assert!(view.read(cx).selected.is_none(), "the worktree should start clean");
        assert!(window.find_all_by_role(Role::Document).is_empty(), "no initial Diff");
        view.update(cx, |view, _| view.watch_task = None);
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
