use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use git2::{Delta, Repository, Signature};
use gpui_kit::component::diff::{DiffMode, DiffSide};
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::test::{TestAppContextExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Hsla, Role, TestAppContext, WindowOptions, point, px,
    rgb,
};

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
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::install(cx);
    });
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
        for _ in 0..3 {
            window.render_frame(cx);
        }
        window.draw(cx).clear(cx);
        let editors: Vec<_> = window
            .find_all_by_role(Role::TextInput)
            .into_iter()
            .filter(|element| element.visible())
            .collect();
        assert!(
            editors.len() >= 2,
            "expected two side-by-side split editors, got {}",
            editors.len()
        );
        let left = editors.iter().min_by_key(|element| element.bounds().origin.x).unwrap();
        let right = editors.iter().max_by_key(|element| element.bounds().origin.x).unwrap();
        assert!(
            left.bounds().right() <= right.bounds().left(),
            "the Diff should show both versions side by side"
        );
        let diff_view = view.read(cx).diff_view.clone();
        let original = diff_view.read(cx).continuous_text(DiffSide::Original, cx);
        let modified = diff_view.read(cx).continuous_text(DiffSide::Modified, cx);
        assert!(original.is_some_and(|text| text.contains("before")), "original side content");
        assert!(modified.is_some_and(|text| text.contains("after")), "modified side content");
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

#[gpui_kit::test]
async fn palettes_keep_aligned_gaps_and_resizable_panels(cx: &mut TestAppContext) {
    let (handle, _) = cx
        .update(|cx| {
            gpui_kit::init(cx);
            crate::theme::install(cx);
            gpui_kit::open_window(crate::new_window_options(cx), cx, |window, cx| {
                cx.new(|cx| ChangesView::new(None, window, cx))
            })
        })
        .await
        .expect("open the workspace to check the panels");

    cx.update_window(handle, |_, window, cx| {
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::Light] {
            let (name, window_color, panel_color, selection_color, tab_color, modified_color) =
                match mode {
                    ThemeMode::Light => {
                        ("Arbor Light", 0xe9eaee, 0xffffff, 0xd0dffe, 0xe3ebfe, 0x0033b3)
                    },
                    ThemeMode::Dark => {
                        ("Arbor Dark", 0x26282c, 0x191a1c, 0x2a4371, 0x233558, 0x70aeff)
                    },
                };
            Theme::change(mode, None, cx);
            window.render_frame(cx);
            assert_eq!(cx.theme().theme_name().as_ref(), name);

            let sidebar = window.find("changes-sidebar").bounds();
            let diff = window.find("diff-panel").bounds();
            let history = window.find("history-panel").bounds();
            assert_eq!(sidebar.top(), diff.top());
            assert_eq!(sidebar.bottom(), history.bottom());
            assert_eq!(diff.left(), history.left());
            assert_eq!(diff.right(), history.right());
            let gap = diff.left() - sidebar.right();
            assert!(gap > px(0.), "panels should not touch");
            assert_eq!(gap, history.top() - diff.bottom());

            assert_eq!(cx.theme().background, rgb(window_color).into());
            assert_eq!(cx.theme().accent, rgb(selection_color).into());
            assert_eq!(
                cx.theme().scrollbar.a,
                0.,
                "the scrollbar track must not obscure Diff overview marks in {name}"
            );
            let quads = window.painted_quads();
            let scale = window.scale_factor();
            for bounds in [sidebar, diff, history] {
                assert!(
                    quads.iter().any(|quad| {
                        quad.bounds == bounds.scale(scale)
                            && quad.background.as_solid() == Some(rgb(panel_color).into())
                            && quad.corner_radii.top_left
                                == px(crate::theme::ISLAND_RADIUS).scale(scale)
                    }),
                    "every panel should paint the opaque fill and rounded corners in {name}"
                );
            }
            let log_tab = window.find("history-log-tab");
            let worktrees_tab = window.find("history-worktrees-tab");
            assert_eq!(log_tab.selected(), Some(true), "the log tab is selected in {name}");
            assert_eq!(
                worktrees_tab.selected(),
                Some(false),
                "the worktrees tab is not selected in {name}"
            );
            assert_eq!(
                cx.theme().tab_active,
                Hsla::from(rgb(tab_color)),
                "the selected-tab palette token follows {name}"
            );
            assert_eq!(
                crate::theme::file_status_color(Delta::Modified, cx),
                rgb(modified_color).into(),
            );
        }

        window.click("history-worktrees-tab", cx);
        assert_eq!(window.find("history-worktrees-tab").focused(), Some(true));
        window.press("left", cx);
        assert_eq!(window.find("history-log-tab").focused(), Some(true));
        window.press("enter", cx);

        let sidebar = window.find("changes-sidebar").bounds();
        let diff = window.find("diff-panel").bounds();
        let handle_x = (sidebar.right() + diff.left()) / 2.;
        let handle_y = sidebar.center().y;
        window.drag(point(handle_x, handle_y), point(handle_x + px(40.), handle_y), cx);
        assert!(window.find("changes-sidebar").bounds().size.width > sidebar.size.width);

        window.click("toggle-changes-sidebar", cx);
        window.click("toggle-history", cx);
        assert!(window.try_find("changes-sidebar").is_none());
        assert!(window.try_find("history-panel").is_none());
        let expanded = window.find("diff-panel").bounds();
        assert_eq!(expanded.left(), sidebar.left());
        assert_eq!(expanded.bottom(), sidebar.bottom());
    })
    .expect("validate original pane resizing and visibility with the new theme");
}
