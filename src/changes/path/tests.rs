use std::path::{Path, PathBuf};

use crate::changes::path::diff_path;

#[test]
fn unrenamed_path_keeps_its_directory_spaces_and_unicode() {
    let path = PathBuf::from("docs/用户 手册.md");
    assert_eq!(diff_path(path, None).as_str(), "docs/用户 手册.md");
}

#[test]
fn renamed_path_shows_the_full_source_before_the_destination() {
    let previous = Path::new("draft docs/Guide.md");
    let current = Path::new("published docs/Guide.md");
    assert_eq!(
        diff_path(current, Some(previous)).as_str(),
        "draft docs/Guide.md → published docs/Guide.md"
    );
}

#[cfg(unix)]
#[test]
fn non_utf8_path_is_displayed_lossily_without_dropping_the_rename() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let previous = Path::new(OsStr::from_bytes(b"old/\xff-file.txt"));
    let current = Path::new(OsStr::from_bytes(b"new/file-\xfe.txt"));
    assert_eq!(diff_path(current, Some(previous)).as_str(), "old/�-file.txt → new/file-�.txt");
}
