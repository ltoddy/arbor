use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::App;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Language {
    #[serde(rename = "en")]
    English,
    #[default]
    #[serde(rename = "zh-CN", other)]
    Chinese,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::Chinese, Self::English];

    pub fn current() -> Self {
        match &*gpui_kit::component::locale() {
            "en" => Self::English,
            _ => Self::Chinese,
        }
    }

    pub fn activate(self) {
        gpui_kit::component::set_locale(match self {
            Self::Chinese => "zh-CN",
            Self::English => "en",
        });
    }

    pub fn native_name(self) -> &'static str {
        match self {
            Self::Chinese => "简体中文",
            Self::English => "English",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Chinese => "language-zh",
            Self::English => "language-en",
        }
    }
}

pub fn apply(language: Language, cx: &mut App) {
    language.activate();
    #[cfg(target_os = "macos")]
    crate::setup_app_menu(cx);
    cx.refresh_windows();
}

macro_rules! messages {
    ($($(#[$attr:meta])* $key:ident $(($($arg:ident),+))? : ($zh:literal, $en:literal)),+ $(,)?) => {
        $( $(#[$attr])* messages!(@entry $key $(($($arg),+))? : $zh, $en); )+
    };
    (@entry $key:ident : $zh:literal, $en:literal) => {
        pub fn $key() -> &'static str {
            match $crate::i18n::Language::current() {
                $crate::i18n::Language::Chinese => $zh,
                $crate::i18n::Language::English => $en,
            }
        }
    };
    (@entry $key:ident ($($arg:ident),+) : $zh:literal, $en:literal) => {
        pub fn $key($($arg: impl std::fmt::Display),+) -> String {
            match $crate::i18n::Language::current() {
                $crate::i18n::Language::Chinese => format!($zh, $($arg = $arg),+),
                $crate::i18n::Language::English => format!($en, $($arg = $arg),+),
            }
        }
    };
}

messages! {
    language: ("语言", "Language"),
    theme: ("主题", "Theme"),
    theme_system: ("跟随系统", "System"),
    theme_light: ("浅色", "Light"),
    theme_dark: ("深色", "Dark"),
    interface_font: ("界面字体", "Interface font"),
    interface_font_size: ("界面字号", "Interface font size"),
    diff_font: ("Diff 字体", "Diff font"),
    diff_font_size: ("Diff 字号", "Diff font size"),
    wrap_diff_lines: ("在差异中换行显示长行", "Wrap long lines in diffs"),
    default_font: ("默认", "Default"),
    cancel: ("取消", "Cancel"),
    save: ("保存", "Save"),
    saving: ("保存中…", "Saving…"),
    settings_title: ("设置", "Settings"),
    keyboard_shortcuts: ("快捷键", "Keyboard shortcuts"),
    load_settings_failed(error): ("无法加载设置，正在使用默认设置。{error}", "Couldn’t load settings. Defaults are in use. {error}"),
    save_settings_failed(error): ("无法保存设置。{error}", "Couldn’t save settings. {error}"),

    menu_settings: ("设置…", "Settings…"),
    #[cfg(target_os = "macos")]
    quit_arbor: ("退出 Arbor", "Quit Arbor"),
    #[cfg(target_os = "macos")]
    menu_file: ("文件", "File"),
    open_repository_menu: ("打开仓库…", "Open Repository…"),
    refresh_changes_menu: ("刷新更改", "Refresh Changes"),
    #[cfg(target_os = "macos")]
    menu_view: ("显示", "View"),
    toggle_changes_sidebar: ("切换变更侧栏", "Toggle Changes Sidebar"),
    toggle_history_panel: ("切换历史面板", "Toggle History Panel"),

    commit_message: ("提交说明", "Commit message"),
    open_repository_prompt: ("打开仓库", "Open repository"),
    not_git_repository_title: ("不是 Git 仓库", "Not a Git repository"),
    no_worktree_title: ("没有 Git 工作区", "No Git working tree"),
    folder_picker_closed: ("文件夹选择器意外关闭。", "The folder picker closed unexpectedly."),
    refresh: ("刷新", "Refresh"),
    show_changes_sidebar: ("显示变更侧栏", "Show changes sidebar"),
    hide_changes_sidebar: ("隐藏变更侧栏", "Hide changes sidebar"),
    show_history_panel: ("显示历史面板", "Show history panel"),
    hide_history_panel: ("隐藏历史面板", "Hide history panel"),
    commit: ("提交", "Commit"),
    changes: ("更改", "Changes"),
    no_changed_files: ("没有更改的文件", "No changed files"),
    no_repository_open: ("未打开仓库", "No repository open"),
    split: ("分栏", "Split"),
    unified: ("统一", "Unified"),
    previous: ("上一个", "Previous"),
    next: ("下一个", "Next"),
    previous_change: ("上一处更改", "Previous change"),
    next_change: ("下一处更改", "Next change"),
    previous_file: ("上一个文件", "Previous file"),
    next_file: ("下一个文件", "Next file"),
    parent: ("父提交", "Parent"),
    staging_area: ("暂存区", "Staging area"),
    working_tree: ("工作区", "Working tree"),
    reading_repository: ("正在读取仓库", "Reading repository"),
    no_changes_to_review: ("没有可审查的更改", "No changes to review"),
    no_changes_hint: ("编辑文件并刷新后，更改会显示在这里。", "Changes will appear here after you edit a file and refresh."),
    open_git_repository: ("打开一个 Git 仓库", "Open a Git repository"),
    open_repository_hint: ("选择一个仓库文件夹，以查看已暂存和未暂存的更改。", "Choose a repository folder to review staged and unstaged changes."),
    reading_changes: ("正在读取更改", "Reading changes"),
    couldnt_show_diff: ("无法显示此差异", "Couldn’t show this diff"),
    no_textual_diff: ("没有文本差异", "No textual diff"),
    refresh_file_changed: ("如果文件已在磁盘上更改，请刷新。", "Refresh if the file changed on disk."),

    staged: ("已暂存", "Staged"),
    unstaged: ("未暂存", "Unstaged"),
    stage: ("暂存", "Stage"),
    unstage: ("取消暂存", "Unstage"),

    filter_refs: ("筛选引用", "Filter refs"),
    search_commits: ("搜索提交", "Search commits"),
    no_matching_refs: ("没有匹配的引用", "No matching refs"),
    no_commits_yet: ("暂无提交", "No commits yet"),
    no_worktrees: ("没有工作树", "No worktrees"),
    all_refs: ("所有引用", "All refs"),
    no_matching_commits: ("没有匹配的提交", "No matching commits"),
    no_loaded_commits: ("该引用暂无已加载的提交", "No loaded commits for this ref"),
    select_commit: ("选择一个提交", "Select a commit"),
    reading_commit: ("正在读取提交…", "Reading commit…"),
    no_commit_message: ("（无提交信息）", "(No commit message)"),
    files: ("文件", "Files"),
    commit_message_detail: ("提交信息", "Commit message"),
    worktrees: ("工作树", "Worktrees"),
    open_worktree: ("打开工作树", "Open worktree"),
    open_history_hint: ("打开 Git 仓库以查看其历史", "Open a Git repository to view its history"),
    log: ("日志", "Log"),
    refreshing: ("刷新中…", "Refreshing…"),
    reading_history: ("正在读取历史…", "Reading history…"),
    merge: ("合并", "Merge"),
    no_subject: ("（无提交说明）", "(No subject)"),
    unknown_time: ("未知时间", "Unknown time"),
    just_now: ("刚刚", "Just now"),
    local_ref: ("本地", "Local"),
    remote_ref: ("远程", "Remote"),
    tags_ref: ("标签", "Tags"),
    detached_head: ("分离 HEAD", "Detached HEAD"),
    unknown_head: ("未知 HEAD", "Unknown HEAD"),

    amend_commit: ("修订提交", "Amend commit"),
    commit_and_push: ("提交并推送", "Commit and push"),
    amend_last_commit: ("修订上一次提交", "Amend last commit"),
    amend: ("修订…", "Amend…"),
    amend_confirm_title: ("修订上一次提交？", "Amend the last commit?"),
    amend_confirm_description: ("这会使用暂存的更改和当前提交说明，替换当前分支上的上一次提交。", "This replaces the last commit on the current branch with a new commit, using the staged changes and this message."),
    push_confirm_title: ("提交并推送？", "Commit and push?"),
    stage_hint: ("勾选文件以暂存后提交。", "Check a file to stage it for commit."),
    commit_and_push_ellipsis: ("提交并推送…", "Commit and push…"),

    delta_added: ("新增", "Added"),
    delta_deleted: ("删除", "Deleted"),
    delta_modified: ("修改", "Modified"),
    delta_renamed: ("重命名", "Renamed"),
    delta_copied: ("复制", "Copied"),
    delta_type: ("类型", "Type"),
    delta_untracked: ("未跟踪", "Untracked"),
    delta_unreadable: ("不可读", "Unreadable"),
    delta_conflicted: ("冲突", "Conflict"),
    delta_ignored: ("已忽略", "Ignored"),
    delta_unmodified: ("未修改", "Unmodified"),

    changes_count(count): ("{count} 个更改", "{count} changes"),
    file_position(position, total): ("{position}/{total} 个文件", "{position}/{total} files"),
    changed_lines(count): ("{count} 行更改", "{count} changed lines"),
    commit_short(hash): ("提交 {hash}", "Commit {hash}"),
    detached_at(id): ("分离于 {id}", "Detached at {id}"),
    couldnt_read_commit(error): ("无法读取提交：{error}", "Couldn’t read commit: {error}"),
    couldnt_read_history(error): ("无法读取历史：{error}", "Couldn’t read history: {error}"),
    commit_push_failed(error): ("已在本地提交，但推送失败。{error}", "Committed locally, but could not push. {error}"),
    push_confirm_description(target): ("提交暂存的更改，并将此分支上所有待推送的提交推送到 {target}。", "Commit the staged changes and push all outgoing commits on this branch to {target}."),
}

pub fn not_repository_description(path: impl AsRef<std::path::Path>) -> String {
    match Language::current() {
        Language::Chinese => {
            format!("“{}”不是 Git 仓库，请选择 Git 工作区内的文件夹。", path.as_ref().display())
        },
        Language::English => format!(
            "“{}” is not in a Git repository. Choose a folder in a Git working tree.",
            path.as_ref().display()
        ),
    }
}

pub fn no_worktree_description(path: impl AsRef<std::path::Path>) -> String {
    match Language::current() {
        Language::Chinese => {
            format!("“{}”没有 Git 工作区，请选择包含工作区的仓库。", path.as_ref().display())
        },
        Language::English => format!(
            "“{}” has no Git working tree. Choose a repository with a working tree.",
            path.as_ref().display()
        ),
    }
}

pub fn status(canonical: &str) -> &str {
    match canonical {
        "Added" => delta_added(),
        "Deleted" => delta_deleted(),
        "Modified" => delta_modified(),
        "Renamed" => delta_renamed(),
        "Copied" => delta_copied(),
        "Type" => delta_type(),
        "Untracked" => delta_untracked(),
        "Unreadable" => delta_unreadable(),
        "Conflict" => delta_conflicted(),
        "Ignored" => delta_ignored(),
        "Unmodified" => delta_unmodified(),
        _ => canonical,
    }
}

pub fn ref_kind(canonical: &str) -> &str {
    match canonical {
        "Local" => local_ref(),
        "Remote" => remote_ref(),
        "Tags" => tags_ref(),
        _ => canonical,
    }
}

pub fn relative_time(timestamp: i64) -> String {
    let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return unknown_time().to_owned();
    };
    let now = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
    let delta = now.saturating_sub(timestamp);
    let age = delta.unsigned_abs();
    if age < 60 {
        return just_now().to_owned();
    }
    let (count, unit) = match age {
        60..3_600 => (age / 60, TimeUnit::Minute),
        3_600..86_400 => (age / 3_600, TimeUnit::Hour),
        _ => (age / 86_400, TimeUnit::Day),
    };
    let unit = unit.label();
    match Language::current() {
        Language::English if delta < 0 => format!("in {count} {unit}"),
        Language::English => format!("{count} {unit} ago"),
        Language::Chinese if delta < 0 => format!("{count} {unit}后"),
        Language::Chinese => format!("{count} {unit}前"),
    }
}

enum TimeUnit {
    Minute,
    Hour,
    Day,
}

impl TimeUnit {
    fn label(self) -> &'static str {
        match (Language::current(), self) {
            (Language::English, Self::Minute) => "min",
            (Language::English, Self::Hour) => "h",
            (Language::English, Self::Day) => "d",
            (Language::Chinese, Self::Minute) => "分钟",
            (Language::Chinese, Self::Hour) => "小时",
            (Language::Chinese, Self::Day) => "天",
        }
    }
}
