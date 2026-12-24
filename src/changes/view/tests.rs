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
    AnyWindowHandle, AppContext as _, Entity, Hsla, Role, SharedString, TestAppContext,
    WindowOptions, point, px, rgb,
};

use crate::changes::tests::TestWorktree;
use crate::changes::view::ChangesView;
use crate::i18n;
use crate::repository::{ChangeGroup, RepositoryWatch, Worktree};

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
                view.watch_enabled = false;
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
        window.render_frame(cx);
        assert!(view.read(cx).selected.is_none(), "the worktree should start clean");
        assert!(window.find_all_by_role(Role::Document).is_empty(), "no initial Diff");
        assert!(window.try_find("changes-line-totals").is_none(), "no totals for a clean worktree");
    })
    .expect("verify clean workspace");

    let worktree = Worktree::open(&root).expect("open watched worktree");
    let (watch, send_event) = RepositoryWatch::test_channel(&worktree, cx.executor());
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.watch_task = Some(ChangesView::watch_repository(watch, window, cx));
        });
    })
    .expect("start the fixture repository watcher");
    fs::write(&file, "after\n").expect("modify tracked file");
    send_event(notify::Event::new(notify::EventKind::Any).add_path(file));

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

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let totals = window.find("changes-line-totals");
        assert!(totals.visible(), "show line totals above the worktree file list");
        let expected = match crate::i18n::Language::current() {
            crate::i18n::Language::Chinese => "共新增 3 行，删除 2 行",
            crate::i18n::Language::English => "Total lines: 3 added, 2 deleted",
        };
        assert_eq!(totals.label(), Some(expected), "sum staged and unstaged line changes");
    })
    .expect("verify the sidebar line totals");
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
async fn file_lists_open_their_own_diffs_and_only_worktree_files_can_be_staged(
    cx: &mut TestAppContext,
) {
    let fixture = TestWorktree::new("main");
    fixture.write("file.txt", b"committed\ninitial\n");
    fixture.stage("file.txt");
    let commit = fixture.commit(Some("HEAD"), "Initial version", &[]);
    fixture.write("file.txt", b"working tree\n");
    let root = fixture.worktree().root().to_owned();
    let (handle, view) = open_changes_from_snapshot(&root, cx).await;
    let historical_row = format!("file.txt, {}", i18n::status("Added"));
    cx.wait_for(handle, Duration::from_secs(2), |window, cx| {
        window.render_frame(cx);
        window.try_find("commit-line-totals").is_some() && view.read(cx).patch_status.is_ready()
    })
    .await;

    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            window.find("changes-line-totals").label(),
            Some(i18n::line_totals(1, 2).as_str())
        );
        assert_eq!(
            window.find("commit-line-totals").label(),
            Some(i18n::line_totals(2, 0).as_str())
        );
        let row = window.find_by_label(&historical_row);
        assert!(row.visible());
        assert!(
            window
                .find_all_by_role(Role::CheckBox)
                .iter()
                .all(|element| { !element.path().starts_with(row.path()) }),
            "the commit file row has no staging checkbox"
        );
        window.click("None:\"file.txt\"", cx);
    })
    .expect("open the read-only commit file from the history list");
    cx.wait_for(handle, Duration::from_secs(2), |_, cx| {
        let view = view.read(cx);
        view.patch_status.is_ready()
            && view
                .historical_diff
                .as_ref()
                .is_some_and(|(id, file)| *id == commit && file.path() == Path::new("file.txt"))
    })
    .await;

    cx.update_window(handle, |_, window, cx| {
        assert!(window.try_find("diff-file-index").is_none(), "commit Diff is read-only");
        let changes_row = format!("{}: file.txt, {}", i18n::unstaged(), i18n::status("Modified"));
        assert!(window.find_by_label(&changes_row).visible());
        window.click("Unstaged:\"file.txt\"", cx);
    })
    .expect("select the worktree file");
    cx.wait_for(handle, Duration::from_secs(2), |_, cx| {
        let view = view.read(cx);
        view.historical_diff.is_none() && view.patch_status.is_ready()
    })
    .await;
    cx.update_window(handle, |_, window, cx| {
        window.click(SharedString::new_static("include:Unstaged:\"file.txt\""), cx);
    })
    .expect("stage the worktree file");
    cx.wait_for(handle, Duration::from_secs(2), |_, cx| {
        view.read(cx).selected.as_ref().is_some_and(|file| file.group() == ChangeGroup::Staged)
    })
    .await;
    cx.update(|cx| {
        assert!(
            view.read(cx).watch_task.is_none(),
            "staging must not start a native watcher in the fixture"
        );
    });
    let mut index = fixture.repository().index().expect("open the fixture index");
    index.read(true).expect("reload the index after staging");
    let entry = index.get_path(Path::new("file.txt"), 0).expect("read the staged file");
    let blob = fixture.repository().find_blob(entry.id).expect("read staged contents");
    assert_eq!(blob.content(), b"working tree\n");

    let (watch, send_event) = RepositoryWatch::test_channel(&fixture.worktree(), cx.executor());
    let became_busy = Rc::new(Cell::new(false));
    let snapshot = cx
        .update_window(handle, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.watch_task = Some(ChangesView::watch_repository(watch, window, cx));
                view.repository.clone().expect("retain the snapshot installed after staging")
            })
        })
        .expect("start the fixture repository watcher");
    let _subscription = cx.update(|cx| {
        let became_busy = Rc::clone(&became_busy);
        cx.observe(&view, move |view, cx| {
            if view.read(cx).file_commands_busy(cx) {
                became_busy.set(true);
            }
        })
    });
    let index_event = || {
        notify::Event::new(notify::EventKind::Any)
            .add_path(fixture.repository().path().join("index"))
    };
    for _ in 0..2 {
        send_event(index_event());
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
    }
    assert!(!became_busy.get(), "late index events must not disable file actions again");
    cx.update(|cx| {
        let current = view.read(cx).repository.as_ref().expect("keep the worktree snapshot");
        assert!(Rc::ptr_eq(current, &snapshot), "do not reinstall an unchanged file list");
    });

    fixture.write("file.txt", b"externally staged\n");
    fixture.stage("file.txt");
    send_event(index_event());
    cx.wait_for(handle, Duration::from_secs(2), |_, cx| {
        view.read(cx).diff_view.read(cx).continuous_text(DiffSide::Modified, cx).as_deref()
            == Some("externally staged\n")
    })
    .await;
    assert!(
        !became_busy.get(),
        "external index events should refresh without disabling file actions"
    );
}

#[gpui_kit::test]
async fn diff_toolbar_stages_and_unstages_a_move_without_line_changes(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("create temporary worktree");
    let root = directory.path().canonicalize().expect("resolve fixture worktree");
    let repo = Repository::init(&root).expect("initialize worktree");
    let original = Path::new("A/file.txt");
    let moved = Path::new("B/file.txt");
    let contents = "unchanged\n";
    fs::create_dir(root.join("A")).expect("create source directory");
    fs::create_dir(root.join("B")).expect("create destination directory");
    fs::write(root.join(original), contents).expect("write tracked file");
    let mut index = repo.index().expect("open index");
    index.add_path(original).expect("stage tracked file");
    index.write().expect("write index");
    let tree = repo.find_tree(index.write_tree().expect("write tree")).expect("read tree");
    let author = Signature::now("Arbor Test", "arbor@example.invalid").expect("create signature");
    repo.commit(Some("HEAD"), &author, &author, "Initial version", &tree, &[])
        .expect("commit fixture");
    fs::rename(root.join(original), root.join(moved)).expect("move file without changing it");

    let (handle, view) = open_changes_from_snapshot(&root, cx).await;
    for (group, label) in [
        (ChangeGroup::Unstaged, crate::i18n::stage_file()),
        (ChangeGroup::Staged, crate::i18n::unstage_file()),
    ] {
        cx.wait_for(handle, Duration::from_secs(2), |_, cx| {
            let view = view.read(cx);
            view.patch_task.is_none()
                && !view.file_commands_busy(cx)
                && view.selected.as_ref().is_some_and(|file| file.group() == group)
        })
        .await;
        cx.update_window(handle, |_, window, cx| {
            let view = view.read(cx);
            let file = view.selected.as_ref().expect("select the moved file");
            assert_eq!(file.path(), moved);
            assert_eq!(file.previous_path(), Some(original));
            assert!(
                view.diff
                    .read(cx)
                    .files()
                    .iter()
                    .all(|file| file.additions() + file.deletions() == 0),
                "moving an unchanged file must not produce line differences"
            );
            window.render_frame(cx);
            let button = window.find("diff-file-index");
            assert!(button.visible(), "show the file action for a path-only change");
            assert!(!button.disabled().unwrap_or(false), "allow staging without line changes");
            assert_eq!(button.label(), Some(label));
            window.click("diff-file-index", cx);
        })
        .expect("apply the file action from the Diff toolbar");
        let expected_group = match group {
            ChangeGroup::Unstaged => ChangeGroup::Staged,
            ChangeGroup::Staged => ChangeGroup::Unstaged,
        };
        cx.wait_for(handle, Duration::from_secs(2), |_, cx| {
            let view = view.read(cx);
            !view.file_commands_busy(cx)
                && view.selected.as_ref().is_some_and(|file| file.group() == expected_group)
        })
        .await;
        index.read(true).expect("refresh the index");
        assert_eq!(index.get_path(original, 0).is_some(), expected_group == ChangeGroup::Unstaged);
        assert_eq!(index.get_path(moved, 0).is_some(), expected_group == ChangeGroup::Staged);
        assert!(!root.join(original).exists(), "the move must remain in the worktree");
        assert_eq!(fs::read_to_string(root.join(moved)).expect("read moved file"), contents);
    }
}

#[test]
fn split_diff_paints_block_controls_with_the_default_assets() {
    use std::sync::Arc;

    use gpui_kit::component::diff::{DiffFile, DiffState};
    use gpui_kit::{HeadlessAppContext, platform, size};

    use crate::changes::diff::{DiffTarget, DiffView};
    use crate::repository::{ChangeGroup, DiffBundle};

    let mut cx = HeadlessAppContext::with_asset_source(
        platform::current_text_system(),
        Arc::new(gpui_kit::assets::Assets),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::install(cx);
    });
    let patch = "diff --git a/file.txt b/file.txt\nindex 1234567..89abcde 100644\n--- a/file.txt\n+++ b/file.txt\n@@ -1,2 +1,2 @@\n-before\n+after\n keep\n";
    for (group, mode) in
        [(ChangeGroup::Unstaged, ThemeMode::Light), (ChangeGroup::Staged, ThemeMode::Dark)]
    {
        cx.update(|cx| Theme::change(mode, None, cx));
        let handle = cx
            .open_window(size(px(640.), px(360.)), |window, cx| {
                let state = cx.new(|cx| DiffState::new([], cx).with_mode(DiffMode::Split));
                cx.new(|cx| {
                    let mut view = DiffView::new(state, window, cx);
                    view.load(
                        Default::default(),
                        DiffBundle::new(
                            DiffFile::parse(patch).expect("parse fixture patch"),
                            patch.to_owned(),
                            patch.to_owned(),
                            None,
                        ),
                        DiffTarget::new("file.txt".into(), Some(group)),
                        false,
                        window,
                        cx,
                    );
                    view
                })
            })
            .expect("open split Diff for rendering");
        cx.update_window(handle.into(), |_, window, cx| {
            for _ in 0..3 {
                window.render_frame(cx);
            }
            let scale = window.scale_factor();
            let splitter = window.find("diff-splitter").bounds().scale(scale);
            let checkbox = window.find(("diff-apply", 0usize));
            let staged = group == ChangeGroup::Staged;
            assert_eq!(checkbox.role(), Some(Role::CheckBox));
            assert_eq!(checkbox.checked(), Some(staged));
            let button = checkbox.bounds().scale(scale);
            assert!(
                window.painted_scene().paths.iter().any(|path| {
                    path.content_mask().bounds == splitter
                        && !path.painted_bounds().intersect(&button).is_empty()
                }),
                "the {mode:?} connector should paint behind the change button"
            );
            assert!(
                window.painted_quads().iter().any(|quad| {
                    quad.bounds != button
                        && button.contains(&quad.bounds.center())
                        && quad.border_color.a > 0.
                        && quad.border_widths != Default::default()
                }),
                "the checkbox must paint a visible indicator"
            );
            let glyph = if staged {
                assert_eq!(button.center().x, splitter.center().x);
                assert!(window.find_all_by_label(i18n::discard_block()).is_empty());
                button
            } else {
                let arrow = window.find_by_label(i18n::discard_block()).bounds().scale(scale);
                assert!(button.right() <= arrow.left());
                assert_eq!(button.center().y, arrow.center().y);
                arrow
            };
            assert!(
                window.painted_scene().monochrome_sprites.iter().any(|sprite| {
                    sprite.color.a > 0.
                        && glyph.contains(&sprite.bounds.center())
                        && sprite.content_mask.bounds.contains(&sprite.bounds.center())
                }),
                "paint the check mark or discard arrow in {mode:?}"
            );
        })
        .expect("inspect the painted block controls");
    }
}

#[gpui_kit::test]
async fn split_diff_stages_and_unstages_only_the_clicked_block(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("create temporary worktree");
    let root = directory.path().canonicalize().expect("resolve fixture worktree");
    let repo = Repository::init(&root).expect("initialize worktree");
    let path = Path::new("file.txt");
    let original = "before\nkeep one\nremove me\nkeep two\n";
    let modified = "after\nkeep one\nkeep two\n";
    let next_path = Path::new("next.txt");
    fs::write(root.join(path), original).expect("write original file");
    fs::write(root.join(next_path), "next before\n").expect("write next file");
    let mut index = repo.index().expect("open index");
    index.add_path(path).expect("stage original file");
    index.add_path(next_path).expect("stage next original file");
    index.write().expect("write index");
    let tree = repo.find_tree(index.write_tree().expect("write tree")).expect("read tree");
    let author = Signature::now("Arbor Test", "arbor@example.invalid").expect("create signature");
    repo.commit(Some("HEAD"), &author, &author, "Initial version", &tree, &[])
        .expect("commit fixture");
    fs::write(root.join(path), modified).expect("write both changes");
    fs::write(root.join(next_path), "next staged\n").expect("write staged change for next file");
    index.add_path(next_path).expect("stage part of next file");
    index.write().expect("write part of next file to the index");
    fs::write(root.join(next_path), "next unstaged\n")
        .expect("write unstaged change for next file");

    let (handle, view) = open_changes_from_snapshot(&root, cx).await;
    cx.wait_for(handle, Duration::from_secs(2), |_, cx| view.read(cx).patch_status.is_ready())
        .await;
    cx.update_window(handle, |_, window, cx| window.click("next-file", cx))
        .expect("open file.txt from the unstaged group");
    cx.wait_for(handle, Duration::from_secs(2), |_, cx| view.read(cx).patch_status.is_ready())
        .await;
    cx.update_window(handle, |_, window, cx| {
        for _ in 0..3 {
            window.render_frame(cx);
        }
        let splitter = window.find("diff-splitter").bounds();
        let from = point(splitter.left() + px(4.), splitter.bottom() - px(8.));
        window.drag(from, point(from.x + px(40.), from.y), cx);
        let moved = window.find("diff-splitter").bounds();
        assert_eq!(moved.left(), splitter.left() + px(40.));
        let heading = window.find("diff-versions-divider").bounds();
        assert_eq!((heading.left(), heading.right()), (moved.left(), moved.right()));
        window.double_click("diff-splitter", cx);
        assert_eq!(window.find("diff-splitter").bounds(), splitter);
        window.press("right", cx);
        assert!(window.find("diff-splitter").bounds().left() > splitter.left());
        window.press("enter", cx);
        assert_eq!(window.find("diff-splitter").bounds(), splitter);
        let buttons = window.find_all_by_label(crate::i18n::stage_block());
        assert_eq!(buttons.len(), 2, "one checkbox per visible change block");
        assert_eq!(window.find_all_by_label(i18n::discard_block()).len(), 2);
        assert!(window.find_all_by_label(crate::i18n::unstage_block()).is_empty());
        for button in &buttons {
            assert!(button.visible());
            assert_eq!(button.checked(), Some(false));
        }
        let replacement = window.find(("diff-apply", 0usize)).bounds();
        let deletion = window.find(("diff-apply", 1usize)).bounds();
        assert_eq!(deletion.left(), replacement.left(), "stage controls share the same lane");
        assert!(deletion.right() <= splitter.center().x);
        window.click(("diff-apply", 1usize), cx);
    })
    .expect("stage the second block from the split gutter");

    cx.wait_for(handle, Duration::from_secs(2), |_, cx| {
        let view = view.read(cx);
        view.patch_status.is_ready()
            && view.diff_view.read(cx).block_count() == 1
            && view
                .selected
                .as_ref()
                .is_some_and(|file| file.path() == path && file.group() == ChangeGroup::Unstaged)
    })
    .await;
    index.read(true).expect("refresh the index");
    let entry = index.get_path(path, 0).expect("read staged file entry");
    let blob = repo.find_blob(entry.id).expect("read staged file contents");
    assert_eq!(blob.content(), b"before\nkeep one\nkeep two\n");
    assert_eq!(fs::read_to_string(root.join(path)).expect("read worktree"), modified);

    cx.update_window(handle, |_, window, cx| {
        window.click("previous-file", cx);
        window.click("previous-file", cx);
    })
    .expect("switch to the staged version");
    cx.wait_for(handle, Duration::from_secs(2), |_, cx| view.read(cx).patch_status.is_ready())
        .await;
    cx.update_window(handle, |_, window, cx| {
        for _ in 0..3 {
            window.render_frame(cx);
        }
        assert!(window.find_all_by_label(crate::i18n::stage_block()).is_empty());
        assert_eq!(window.find_by_label(i18n::unstage_block()).checked(), Some(true));
        assert!(window.find_all_by_label(i18n::discard_block()).is_empty());
        window.click(("diff-apply", 0usize), cx);
    })
    .expect("unstage from the split gutter");
    cx.wait_for(handle, Duration::from_secs(2), |_, cx| {
        view.read(cx).patch_status.is_ready() && view.read(cx).diff_view.read(cx).block_count() == 2
    })
    .await;
    index.read(true).expect("refresh the index after unstaging");
    let entry = index.get_path(path, 0).expect("read restored index entry");
    assert_eq!(
        repo.find_blob(entry.id).expect("read restored blob").content(),
        original.as_bytes()
    );
    assert_eq!(fs::read_to_string(root.join(path)).expect("read worktree"), modified);

    for block_index in [1usize, 0] {
        cx.update_window(handle, |_, window, cx| {
            for _ in 0..3 {
                window.render_frame(cx);
            }
            window.click(("diff-apply", block_index), cx);
        })
        .expect("stage the block from the split gutter");
        cx.wait_for(handle, Duration::from_secs(2), |_, cx| {
            let view = view.read(cx);
            let expected = if block_index == 0 { next_path } else { path };
            view.patch_status.is_ready()
                && view.diff_view.read(cx).block_count() == 1
                && view.selected.as_ref().is_some_and(|file| {
                    file.path() == expected && file.group() == ChangeGroup::Unstaged
                })
        })
        .await;
    }
    cx.update_window(handle, |_, _, cx| {
        let diff = view.read(cx).diff_view.read(cx);
        assert_eq!(diff.continuous_text(DiffSide::Original, cx).as_deref(), Some("next staged\n"));
        assert_eq!(
            diff.continuous_text(DiffSide::Modified, cx).as_deref(),
            Some("next unstaged\n")
        );
    })
    .expect("verify the next file shows its unstaged diff");
    index.read(true).expect("refresh the index after staging the final block");
    let entry = index.get_path(path, 0).expect("read fully staged file entry");
    assert_eq!(
        repo.find_blob(entry.id).expect("read fully staged blob").content(),
        modified.as_bytes()
    );
    let entry = index.get_path(next_path, 0).expect("read the next file's index entry");
    assert_eq!(
        repo.find_blob(entry.id).expect("read the next file's staged blob").content(),
        b"next staged\n"
    );
}

#[gpui_kit::test]
async fn staging_a_block_reveals_the_next_block_in_the_same_file(cx: &mut TestAppContext) {
    let fixture = TestWorktree::new("main");
    let path = Path::new("file.txt");
    let context = |label| (0..120).map(|i| format!("{label} {i}\n")).collect::<String>();
    let first_gap = context("first gap");
    let second_gap = context("second gap");
    let tail = context("tail");
    let original = format!("before\n{first_gap}delete me\n{second_gap}old last\n{tail}");
    let modified = format!("after\nadded line\n{first_gap}{second_gap}new last\n{tail}");
    fixture.write(path, original.as_bytes());
    fixture.stage(path);
    fixture.commit(Some("HEAD"), "Initial version", &[]);
    fixture.write(path, modified.as_bytes());
    let (handle, view) = open_changes_from_snapshot(fixture.worktree().root(), cx).await;
    cx.wait_for(handle, Duration::from_secs(2), |_, cx| view.read(cx).patch_status.is_ready())
        .await;

    for count in [2, 1] {
        cx.update_window(handle, |_, window, cx| {
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert!(window.try_find(("diff-apply", 1usize)).is_none());
            window.click(("diff-apply", 0usize), cx);
        })
        .expect("stage the current block from the connector");
        cx.wait_for(handle, Duration::from_secs(2), |_, cx| {
            let view = view.read(cx);
            view.patch_status.is_ready()
                && view.diff_view.read(cx).block_count() == count
                && view.selected.as_ref().is_some_and(|file| {
                    file.path() == path && file.group() == ChangeGroup::Unstaged
                })
        })
        .await;
        cx.wait_for(handle, Duration::from_secs(2), |window, cx| {
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            window.try_find(("diff-apply", 0usize)).is_some_and(|control| control.visible())
        })
        .await;
        cx.update_window(handle, |_, window, _| {
            assert_eq!(
                window.find("diff-block-selector").label(),
                Some(i18n::block_position(1, count).as_str())
            );
        })
        .expect("the next block is selected and its control is visible without scrolling");
    }

    let expected = format!("after\nadded line\n{first_gap}{second_gap}old last\n{tail}");
    let mut index = fixture.repository().index().expect("open the index");
    index.read(true).expect("refresh the index after both block operations");
    let entry = index.get_path(path, 0).expect("read the staged file entry");
    let blob = fixture.repository().find_blob(entry.id).expect("read the staged file");
    assert_eq!(blob.content(), expected.as_bytes(), "leave the final block unstaged");
}

#[gpui_kit::test]
async fn split_diff_keeps_long_block_controls_reachable_and_discards_only_that_block(
    cx: &mut TestAppContext,
) {
    use gpui_kit::ScrollDelta;

    let fixture = TestWorktree::new("main");
    let path = Path::new("file.txt");
    let lines = |label, count| (0..count).map(|i| format!("{label} {i:02}\n")).collect::<String>();
    let before = lines("before", 80);
    let after = lines("after", 80);
    let context = lines("context", 180);
    let committed = format!("HEAD\n{before}{context}old tail\n");
    let staged = format!("index\n{before}{context}old tail\n");
    let modified = format!("index\n{after}{context}new tail\n");
    fixture.write(path, committed.as_bytes());
    fixture.stage(path);
    fixture.commit(Some("HEAD"), "Initial version", &[]);
    fixture.write(path, staged.as_bytes());
    fixture.stage(path);
    fixture.write(path, modified.as_bytes());
    let root = fixture.worktree().root().to_owned();
    let (handle, view) = open_changes_from_snapshot(&root, cx).await;
    cx.wait_for(handle, Duration::from_secs(2), |_, cx| view.read(cx).patch_status.is_ready())
        .await;
    let is_unstaged = cx.update(|cx| {
        view.read(cx).selected.as_ref().is_some_and(|file| file.group() == ChangeGroup::Unstaged)
    });
    if !is_unstaged {
        cx.update_window(handle, |_, window, cx| window.click("Unstaged:\"file.txt\"", cx))
            .expect("open unstaged changes");
        cx.wait_for(handle, Duration::from_secs(2), |_, cx| view.read(cx).patch_status.is_ready())
            .await;
    }

    cx.update_window(handle, |_, window, cx| {
        for _ in 0..3 {
            window.render_frame(cx);
        }
        window.scroll(("diff-apply", 0usize), ScrollDelta::Pixels(point(px(0.), px(-400.))), cx);
    })
    .expect("scroll over the block checkbox");
    cx.update_window(handle, |_, window, cx| {
        for _ in 0..3 {
            window.render_frame(cx);
        }
        let splitter = window.find("diff-splitter").bounds();
        let checkbox = window.find(("diff-apply", 0usize));
        let inset = checkbox.bounds().top() - splitter.top();
        assert!(inset >= px(0.) && inset < px(4.), "controls should stick to the viewport top");
        window.scroll(("diff-apply", 0usize), ScrollDelta::Pixels(point(px(0.), px(-2600.))), cx);
    })
    .expect("scroll past the block");
    cx.update_window(handle, |_, window, cx| {
        for _ in 0..3 {
            window.render_frame(cx);
        }
        assert!(
            window.try_find(("diff-apply", 0usize)).is_none(),
            "hide the scrolled-out controls"
        );
        window.scroll("diff-splitter", ScrollDelta::Pixels(point(px(0.), px(2600.))), cx);
    })
    .expect("scroll back into the block using the splitter");
    cx.update_window(handle, |_, window, cx| {
        for _ in 0..3 {
            window.render_frame(cx);
        }
        let discard = (("diff-apply", 0usize).into(), "discard");
        window.click(discard.clone(), cx);
        assert!(window.find_by_label(&i18n::discard_block_title(1)).visible());
        window.press("escape", cx);
        assert_eq!(fs::read_to_string(root.join(path)).expect("read the worktree"), modified);
        window.click(discard, cx);
        assert!(window.find_by_label(i18n::discard_block_confirm()).visible());
        window.click("ok", cx);
    })
    .expect("scroll and confirm the correct block discard");
    cx.wait_for(handle, Duration::from_secs(2), |_, cx| {
        let view = view.read(cx);
        view.patch_status.is_ready() && view.diff_view.read(cx).block_count() == 1
    })
    .await;
    assert_eq!(
        fs::read_to_string(root.join(path)).expect("read the worktree after discarding"),
        format!("index\n{before}{context}new tail\n")
    );
    let index = fixture.repository().index().expect("open the index after discarding");
    let entry = index.get_path(path, 0).expect("retain the staged entry");
    let blob = fixture.repository().find_blob(entry.id).expect("read the retained staged entry");
    assert_eq!(blob.content(), staged.as_bytes(), "discard must not alter the index");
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
