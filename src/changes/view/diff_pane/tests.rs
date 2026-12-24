use crate::changes::view::diff_pane::PatchStatus;

#[test]
fn first_ready_patch_only_requests_one_layout_frame() {
    let loading = PatchStatus::loading();
    let mut ready = loading.ready(Some(17));

    assert!(ready.is_ready());
    assert_eq!(ready.fingerprint(), Some(17));
    assert!(ready.take_layout_frame());
    assert!(!ready.take_layout_frame());
}

#[test]
fn updating_a_ready_patch_preserves_a_pending_layout_frame() {
    let ready = PatchStatus::default().ready(Some(17));
    let mut updated = ready.ready(Some(42));

    assert_eq!(updated.fingerprint(), Some(42));
    assert!(updated.take_layout_frame());
    assert!(!updated.take_layout_frame());
}

#[test]
fn updating_a_laid_out_patch_does_not_schedule_another_frame() {
    let mut ready = PatchStatus::loading().ready(Some(17));
    assert!(ready.take_layout_frame());

    let mut updated = ready.ready(None);

    assert!(updated.is_ready());
    assert_eq!(updated.fingerprint(), None);
    assert!(!updated.take_layout_frame());
}

#[test]
fn clearing_a_patch_rearms_layout_for_the_next_ready_patch() {
    for mut status in [
        PatchStatus::default(),
        PatchStatus::loading(),
        PatchStatus::unavailable(),
        PatchStatus::error(&"failed to load"),
    ] {
        assert!(!status.is_ready());
        assert_eq!(status.fingerprint(), None);
        assert!(!status.take_layout_frame());
        assert!(status.ready(None).take_layout_frame());
    }
}
