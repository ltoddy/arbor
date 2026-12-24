use std::fs;
use std::path::PathBuf;

use gpui_kit::WindowAppearance;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

use crate::i18n::Language;
use crate::settings::store::{Appearance, Preferences, Store, StoreError};

impl Store {
    fn with_test_path(path: Option<PathBuf>) -> Self {
        Self { path }
    }
}

struct SettingsFile {
    _directory: TempDir,
    path: PathBuf,
    store: Store,
}

impl SettingsFile {
    fn new() -> Self {
        let directory = tempdir().expect("create isolated settings directory");
        let path = directory.path().join("arbor").join("settings.json");
        let store = Store::with_test_path(Some(path.clone()));
        Self { _directory: directory, path, store }
    }

    fn write(&self, contents: &[u8]) {
        fs::create_dir_all(self.path.parent().expect("settings file has a parent"))
            .expect("create settings file parent");
        fs::write(&self.path, contents).expect("write the settings fixture");
    }

    fn json(&self) -> Value {
        let bytes = fs::read(&self.path).expect("read the persisted settings");
        serde_json::from_slice(&bytes).expect("persisted settings are valid JSON")
    }
}

#[test]
fn unavailable_path_loads_defaults_but_cannot_save() {
    let store = Store::with_test_path(None);
    let defaults = store.load().expect("no settings path is a valid load state");

    assert_eq!(defaults, Preferences::default());
    assert!(matches!(store.save(&defaults), Err(StoreError::Unavailable)));
}

#[test]
fn missing_file_loads_defaults_without_creating_the_file() {
    let file = SettingsFile::new();

    assert_eq!(file.store.load().expect("load with no file"), Preferences::default());
    assert!(!file.path.exists(), "loading must not create a settings file");
}

#[test]
fn partial_settings_keep_defaults_and_ignore_unknown_fields() {
    let file = SettingsFile::new();
    file.write(
        br#"{"appearance":"light","wrap_diff_lines":true,"future_option":{"enabled":true}}"#,
    );
    let expected = Preferences::new(Appearance::Light, Language::Chinese, None, 16, None, 13, true);

    assert_eq!(file.store.load().expect("load partial settings"), expected);
}

#[test]
fn save_creates_parent_and_round_trips_the_settings_schema() {
    let file = SettingsFile::new();
    let mut preferences = Preferences::new(
        Appearance::Dark,
        Language::English,
        Some("界面字体".into()),
        22,
        Some("JetBrains Mono".into()),
        11,
        true,
    );
    let repository = "研发 工作区";
    preferences.set_last_repository(Some(PathBuf::from(repository)));

    file.store.save(&preferences).expect("save settings into the missing parent");

    assert_eq!(
        file.json(),
        json!({
            "appearance": "dark",
            "language": "en",
            "interface_font": "界面字体",
            "interface_font_size": 22,
            "diff_font": "JetBrains Mono",
            "diff_font_size": 11,
            "wrap_diff_lines": true,
            "last_repository": repository,
        })
    );
    assert_eq!(file.store.load().expect("reload saved settings"), preferences);
}

#[test]
fn saving_again_can_clear_a_remembered_repository() {
    let file = SettingsFile::new();
    let mut preferences = Preferences::default();
    preferences.set_last_repository(Some(PathBuf::from("previous-repository-with-a-long-name")));
    file.store.save(&preferences).expect("remember the repository on disk");

    preferences.set_last_repository(None);
    file.store.save(&preferences).expect("overwrite the previously saved settings");

    let json = file.json();
    assert_eq!(json.get("last_repository"), Some(&Value::Null));
    let reloaded = file.store.load().expect("reload settings after clearing the repository");
    assert_eq!(reloaded.last_repository(), None);
}

#[test]
fn loading_normalizes_unsupported_font_sizes_independently() {
    let file = SettingsFile::new();
    for (interface, diff, expected_interface, expected_diff) in
        [(24, 10, 24, 10), (10, 11, 16, 11), (12, 19, 12, 13), (0, 255, 16, 13)]
    {
        let settings = json!({
            "interface_font_size": interface,
            "diff_font_size": diff,
            "wrap_diff_lines": true,
        });
        file.write(settings.to_string().as_bytes());

        let preferences = file.store.load().expect("load settings with representable font sizes");
        assert_eq!(
            (preferences.interface_font_size(), preferences.diff_font_size()),
            (expected_interface, expected_diff),
            "stored sizes {interface}/{diff}"
        );
        assert!(preferences.wrap_diff_lines(), "normalizing sizes must retain other fields");
    }
}

#[test]
fn invalid_settings_report_a_parse_error_with_the_file_path() {
    let file = SettingsFile::new();
    let cases: &[&[u8]] = &[
        b"",
        b"{",
        b"null",
        b"{} {}",
        br#"{"appearance":"sepia"}"#,
        br#"{"interface_font":12}"#,
        br#"{"interface_font_size":-1}"#,
        br#"{"diff_font_size":256}"#,
        br#"{"diff_font_size":"13"}"#,
        br#"{"wrap_diff_lines":"true"}"#,
        br#"{"wrap_diff_lines":true,"wrap_diff_lines":false}"#,
        b"{\"interface_font\":\"\xff\"}",
    ];
    for &contents in cases {
        file.write(contents);

        let result = file.store.load();
        assert!(
            matches!(&result, Err(StoreError::Invalid { path, .. }) if path == &file.path),
            "expected invalid settings for {:?}, got {result:?}",
            String::from_utf8_lossy(contents)
        );
    }
}

#[test]
fn reading_a_directory_at_the_settings_path_reports_an_io_error() {
    let file = SettingsFile::new();
    fs::create_dir_all(&file.path).expect("put a directory in place of the settings file");

    let result = file.store.load();
    assert!(
        matches!(&result, Err(StoreError::Io { path, .. }) if path == &file.path),
        "{result:?}"
    );
}

#[test]
fn saving_reports_an_io_error_when_the_parent_is_a_file() {
    let file = SettingsFile::new();
    let parent = file.path.parent().expect("settings file has a parent");
    fs::write(parent, b"unrelated data").expect("obstruct the settings directory with a file");

    let result = file.store.save(&Preferences::default());
    assert!(
        matches!(&result, Err(StoreError::Io { path, .. }) if path == &file.path),
        "{result:?}"
    );
    let contents = fs::read(parent).expect("read the obstructing file");
    assert_eq!(contents.as_slice(), b"unrelated data");
}

#[test]
fn saving_reports_an_io_error_when_the_target_is_a_directory() {
    let file = SettingsFile::new();
    fs::create_dir_all(&file.path).expect("put a directory in place of the settings file");

    let result = file.store.save(&Preferences::default());
    assert!(
        matches!(&result, Err(StoreError::Io { path, .. }) if path == &file.path),
        "{result:?}"
    );
}

#[cfg(unix)]
#[test]
fn serialization_failure_does_not_overwrite_existing_settings() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::Path;

    let file = SettingsFile::new();
    let existing = br#"{"wrap_diff_lines":true}"#;
    file.write(existing);
    let mut preferences = Preferences::default();
    let invalid_repository = Path::new(OsStr::from_bytes(b"bad-\xff-name"));
    preferences.set_last_repository(Some(invalid_repository.to_path_buf()));

    let result = file.store.save(&preferences);
    assert!(
        matches!(&result, Err(StoreError::Invalid { path, .. }) if path == &file.path),
        "{result:?}"
    );
    let contents = fs::read(&file.path).expect("read the existing settings");
    assert_eq!(contents.as_slice(), existing);
}

#[test]
fn persisted_appearance_only_overrides_the_system_for_explicit_modes() {
    let file = SettingsFile::new();
    for (appearance, expected) in [
        ("system", None),
        ("light", Some(WindowAppearance::Light)),
        ("dark", Some(WindowAppearance::Dark)),
    ] {
        file.write(json!({"appearance": appearance}).to_string().as_bytes());

        let preferences = file.store.load().expect("load a supported appearance");
        assert_eq!(preferences.appearance().native(), expected, "appearance {appearance}");
    }
}
