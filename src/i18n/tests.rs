use crate::i18n::{
    Language, absolute_time, file_position, no_worktree_description, ref_kind, status,
};

#[test]
fn persisted_languages_use_stable_locale_codes() {
    for (language, code) in [(Language::Chinese, r#""zh-CN""#), (Language::English, r#""en""#)] {
        assert_eq!(serde_json::to_string(&language).expect("serialize a language"), code);
        assert_eq!(serde_json::from_str::<Language>(code).expect("read a stored locale"), language);
    }
}

#[test]
fn unsupported_locale_codes_fall_back_to_chinese() {
    for code in [r#""fr-FR""#, r#""en-US""#, r#""""#] {
        let language: Language = serde_json::from_str(code).expect("accept an unknown locale code");
        assert_eq!(language, Language::Chinese, "locale code {code}");
    }
}

#[test]
fn invalid_language_value_types_are_rejected() {
    for value in ["null", "true", "42", "{}", "[]"] {
        assert!(serde_json::from_str::<Language>(value).is_err(), "locale value {value}");
    }
}

#[test]
fn unrecognized_statuses_and_ref_kinds_preserve_the_input() {
    for label in ["", "未来状态", "added", "remote", "Custom status "] {
        assert_eq!(status(label), label, "unrecognized status {label:?}");
        assert_eq!(ref_kind(label), label, "unrecognized ref kind {label:?}");
    }
}

#[test]
fn out_of_range_absolute_times_display_an_unknown_time() {
    for timestamp in [i64::MIN, i64::MAX] {
        let label = absolute_time(timestamp);
        assert!(["未知时间", "Unknown time"].contains(&label.as_str()), "{timestamp}: {label:?}");
    }
}

#[test]
fn localized_file_position_keeps_the_current_index_before_the_total() {
    let label = file_position(3, 17);
    assert!(label.contains("3/17"), "incorrect file position: {label:?}");
}

#[test]
fn localized_worktree_error_keeps_the_original_path() {
    let path = "项目 甲/{worktree}";
    let message = no_worktree_description(path);
    assert_eq!(message.matches(path).count(), 1, "worktree error message: {message:?}");
}
