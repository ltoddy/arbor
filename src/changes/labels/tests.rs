use crate::changes::labels::branch_label;
use crate::changes::tests::TestWorktree;

#[test]
fn named_branch_label_preserves_slashes_case_and_unicode() {
    let name = "Feature/修复-État";
    let fixture = TestWorktree::new(name);
    let snapshot = fixture.worktree().into_snapshot().expect("read the named HEAD");

    assert_eq!(branch_label(snapshot.branch()), name);
}

#[test]
fn detached_branch_label_identifies_the_short_commit_id() {
    let fixture = TestWorktree::new("main");
    let id = fixture.commit(Some("HEAD"), "Initial commit", &[]);
    fixture.repository().set_head_detached(id).expect("detach fixture HEAD");
    let snapshot = fixture.worktree().into_snapshot().expect("read the detached HEAD");
    let id = id.to_string();
    let short = &id[..7];
    let label = branch_label(snapshot.branch());

    assert!(
        [format!("分离于 {short}"), format!("Detached at {short}")].contains(&label),
        "detached branch label: {label:?}"
    );
}
