use std::fs;
use std::path::Path;

use git2::{Repository, Signature, Time};

use crate::repository::diff_ops::GitOperationError;
use crate::repository::diff_ops::validate::{
    repository_root, validate_patch_for_write, validate_relative_path, validate_target,
};
use crate::repository::diff_patch::PatchError;

const MODIFIED: &str = concat!(
    "diff --git a/file.txt b/file.txt\nindex 1111111..2222222 100644\n",
    "--- a/file.txt\n+++ b/file.txt\n@@ -1 +1 @@\n-old\n+new\n",
);
const ADDED: &str = concat!(
    "diff --git a/file.txt b/file.txt\nnew file mode 100755\nindex 0000000..2222222\n",
    "--- /dev/null\n+++ b/file.txt\n@@ -0,0 +1 @@\n+new\n",
);
const DELETED: &str = concat!(
    "diff --git a/file.txt b/file.txt\ndeleted file mode 100644\nindex 1111111..0000000\n",
    "--- a/file.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-old\n",
);

#[test]
fn accepts_text_modification_creation_and_deletion() {
    for raw in [MODIFIED, ADDED, DELETED] {
        validate_patch_for_write(raw).expect("accept ordinary one-file text patch");
    }
}

#[test]
fn rejects_invalid_and_multifile_patch_inputs() {
    let invalid = validate_patch_for_write("diff --git a/file.txt b/file.txt\ninvalid header\n");
    assert!(
        matches!(invalid, Err(GitOperationError::Patch { source: PatchError::Git { .. } })),
        "{invalid:?}"
    );
    let second_file = MODIFIED.replace("file.txt", "other.txt");
    let multiple = validate_patch_for_write(format!("{MODIFIED}{second_file}"));
    assert!(matches!(multiple, Err(GitOperationError::ExpectedOneFilePatch)), "{multiple:?}");
}

#[test]
fn rejects_binary_patch_for_write() {
    let result = validate_patch_for_write(concat!(
        "diff --git a/image.bin b/image.bin\nindex 1111111..2222222 100644\n",
        "Binary files a/image.bin and b/image.bin differ\n",
    ));
    assert!(matches!(result, Err(GitOperationError::BinaryWriteUnsupported)), "{result:?}");
}

#[test]
fn rejects_rename_mode_change_and_symlink_patches_for_distinct_reasons() {
    let rename = validate_patch_for_write(concat!(
        "diff --git a/old.txt b/new.txt\n",
        "similarity index 100%\nrename from old.txt\nrename to new.txt\n",
    ));
    assert!(matches!(rename, Err(GitOperationError::UnsupportedDelta)), "{rename:?}");
    let mode = validate_patch_for_write(
        "diff --git a/file.txt b/file.txt\nold mode 100644\nnew mode 100755\n",
    );
    assert!(matches!(mode, Err(GitOperationError::UnsupportedMetadata)), "{mode:?}");
    let symlink = validate_patch_for_write(ADDED.replace("100755", "120000"));
    assert!(matches!(symlink, Err(GitOperationError::UnsupportedFileMode)), "{symlink:?}");
}

#[test]
fn relative_path_validation_distinguishes_file_paths_from_empty_and_directory_inputs() {
    validate_relative_path("docs/notes.txt").expect("accept nested file path");
    for path in ["", "docs/"] {
        let result = validate_relative_path(path);
        assert!(
            matches!(result, Err(GitOperationError::InvalidRelativePath)),
            "{path:?}: {result:?}"
        );
    }
}

#[test]
fn repository_root_resolves_worktree_and_rejects_bare_repository() {
    let directory = tempfile::tempdir().expect("create fixture directory");
    let worktree = directory.path().join("checkout");
    let repository = Repository::init(&worktree).expect("initialize worktree");
    assert_eq!(
        repository_root(&repository).expect("resolve worktree"),
        worktree.canonicalize().expect("canonicalize fixture path")
    );
    let bare = Repository::init_bare(directory.path().join("bare.git"))
        .expect("initialize bare repository");
    let result = repository_root(&bare);
    assert!(matches!(result, Err(GitOperationError::NoWorkdir)), "{result:?}");
}

#[test]
fn target_accepts_existing_file_and_missing_file_but_not_a_directory_or_file_ancestor() {
    let directory = tempfile::tempdir().expect("create worktree directory");
    let repository = Repository::init(directory.path()).expect("initialize worktree");
    let root = repository_root(&repository).expect("resolve worktree");
    fs::create_dir(root.join("docs")).expect("create fixture subdirectory");
    fs::write(root.join("docs/notes.txt"), b"text\n").expect("create fixture file");
    validate_target(&repository, &root, "docs/notes.txt").expect("allow existing regular file");
    validate_target(&repository, &root, "docs/missing.txt").expect("allow absent file target");
    let directory = validate_target(&repository, &root, "docs");
    assert!(matches!(directory, Err(GitOperationError::SpecialFileTarget)), "{directory:?}");
    let below_file = validate_target(&repository, &root, "docs/notes.txt/child.txt");
    assert!(matches!(below_file, Err(GitOperationError::NonDirectoryAncestor)), "{below_file:?}");
}

#[test]
fn target_validation_rejects_a_staged_rename_by_either_path() {
    let directory = tempfile::tempdir().expect("create temporary worktree");
    let repository = Repository::init(directory.path()).expect("initialize worktree");
    let root = repository_root(&repository).expect("resolve worktree");
    let old = Path::new("old.txt");
    let new = Path::new("new.txt");
    fs::write(root.join(old), b"same contents\n").expect("write original file");
    let mut index = repository.index().expect("open fixture index");
    index.add_path(old).expect("stage original file");
    index.write().expect("write initial index");
    let tree = repository.find_tree(index.write_tree().expect("write tree")).expect("read tree");
    let signature =
        Signature::new("Arbor Test", "arbor@example.invalid", &Time::new(1_700_000_000, 0))
            .expect("create fixture signature");
    repository
        .commit(Some("HEAD"), &signature, &signature, "Before rename", &tree, &[])
        .expect("commit original file");
    fs::rename(root.join(old), root.join(new)).expect("rename fixture file");
    index.remove_path(old).expect("stage removal of old path");
    index.add_path(new).expect("stage new path");
    index.write().expect("write renamed index");
    for path in [old, new] {
        let result = validate_target(&repository, &root, path);
        assert!(
            matches!(result, Err(GitOperationError::PartialRenameUnsupported)),
            "{path:?}: {result:?}"
        );
    }
}
