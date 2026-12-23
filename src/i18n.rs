use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::App;
use jiff::Timestamp;
use jiff::tz::TimeZone;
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
        #[allow(dead_code)]
        pub fn $key() -> &'static str {
            match $crate::i18n::Language::current() {
                $crate::i18n::Language::Chinese => $zh,
                $crate::i18n::Language::English => $en,
            }
        }
    };
    (@entry $key:ident ($($arg:ident),+) : $zh:literal, $en:literal) => {
        #[allow(dead_code)]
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
    moved_blocks(count): ("{count} 处移动", "{count} moved"),
    moved_blocks_tip: ("按内容匹配识别出的代码块移动", "Code block moves detected by content matching"),
    move_banner_named(name, from, to): ("{name} 从第 {from} 行移至第 {to} 行", "{name} moved from line {from} to line {to}"),
    move_banner_unnamed(from, to): ("代码块从第 {from} 行移至第 {to} 行", "Block moved from line {from} to line {to}"),
    move_locate_source: ("定位原位置", "Locate source"),
    commit_short(hash): ("提交 {hash}", "Commit {hash}"),
    detached_at(id): ("分离于 {id}", "Detached at {id}"),
    couldnt_read_commit(error): ("无法读取提交：{error}", "Couldn’t read commit: {error}"),
    couldnt_read_history(error): ("无法读取历史：{error}", "Couldn’t read history: {error}"),
    commit_push_failed(error): ("已在本地提交，但推送失败。{error}", "Committed locally, but could not push. {error}"),
    push_confirm_description(target): ("提交暂存的更改，并将此分支上所有待推送的提交推送到 {target}。", "Commit the staged changes and push all outgoing commits on this branch to {target}."),

    patch_line_number: ("行号从 1 开始", "Line numbers start at 1"),
    patch_empty: ("补丁为空", "Patch is empty"),
    single_file_patch: ("需要只包含一个文件的补丁", "Expected a single-file patch"),
    duplicate_eof: ("文件结束标记重复", "Duplicate end-of-file marker"),
    unsupported_patch_body: ("不支持此补丁正文", "Unsupported patch body"),
    unterminated_patch_line: ("补丁正文中的行缺少结束符", "Unterminated line in patch body"),
    hunk_count_mismatch: ("变更块行数与正文不符", "Hunk line counts don’t match the body"),
    empty_selection: ("选区为空", "Selection is empty"),
    selection_outside: ("选区超出补丁范围", "Selection is outside the patch"),
    binary_reverse: ("无法反向应用二进制补丁", "Binary patches can’t be reversed"),
    metadata_reverse: ("无法反向应用仅包含元数据的补丁", "Metadata-only patches can’t be reversed"),
    empty_file_reverse: ("只能对普通空文件反向应用此补丁", "Only regular empty files can be reversed"),
    no_changed_lines: ("选区中没有变更行", "Selection contains no changed lines"),
    original_eof_conflict: ("所选变更会在原文件末尾无换行符的位置后添加内容", "Selection adds content after the original end of file without a newline"),
    modified_eof_conflict: ("所选变更会在修改后文件末尾无换行符的位置后添加内容", "Selection adds content after the modified end of file without a newline"),
    partial_hunk_coordinates: ("部分变更块的坐标无效", "Invalid partial hunk coordinates"),
    path_quoting: ("不支持此 Git 路径引号格式", "Unsupported Git path quoting"),
    selection_anchor: ("选区起点超出补丁范围", "Selection anchor is outside the patch"),
    selection_head: ("选区终点超出补丁范围", "Selection head is outside the patch"),
    orphan_eof: ("文件结束标记没有对应行", "Orphan end-of-file marker"),
    empty_patch_line: ("补丁行为空", "Empty patch line"),
    original_overflow: ("原文件行号溢出", "Original line coordinate overflow"),
    modified_overflow: ("修改后文件行号溢出", "Modified line coordinate overflow"),
    missing_hunk: ("缺少变更块", "Missing hunk"),
    no_source_lines: ("补丁没有源文件行", "Patch has no source lines"),
    missing_empty_delta: ("缺少空文件差异记录", "Missing empty-file delta"),
    missing_git_header: ("缺少 Git 补丁头", "Missing Git header"),
    missing_empty_mode: ("缺少空文件模式", "Missing empty-file mode"),
    missing_empty_index: ("缺少空文件索引", "Missing empty-file index"),
    invalid_empty_index: ("空文件索引无效", "Invalid empty-file index"),
    missing_empty_original_path: ("缺少空文件原路径", "Missing original path for empty file"),
    missing_empty_modified_path: ("缺少空文件修改后的路径", "Missing modified path for empty file"),
    missing_original_path: ("缺少原路径", "Missing original path"),
    missing_modified_path: ("缺少修改后的路径", "Missing modified path"),
    invalid_original_path: ("原路径无效", "Invalid original path"),
    invalid_modified_path: ("修改后的路径无效", "Invalid modified path"),
    invalid_hunk_header: ("变更块头无效", "Invalid hunk header"),
    invalid_hunk_coordinates: ("变更块坐标无效", "Invalid hunk coordinates"),
    invalid_hunk_label: ("变更块标签无效", "Invalid hunk label"),
    invalid_coordinate(value): ("补丁坐标 {value} 无效", "Invalid patch coordinate {value}"),
    partial_binary: ("二进制补丁不支持部分操作", "Binary patches don’t support partial operations"),
    partial_delta: ("重命名和类型变更不支持部分操作", "Renames and type changes don’t support partial operations"),
    partial_file_mode: ("符号链接和子模块不支持部分操作", "Symbolic links and submodules don’t support partial operations"),
    partial_metadata: ("元数据和二进制变更不支持部分操作", "Metadata and binary changes don’t support partial operations"),
    no_text_hunks: ("补丁没有文本变更块", "Patch has no text hunks"),
    invalid_patch: ("Git 补丁无效", "Invalid Git patch"),
    reading_reverse_patch: ("读取反向补丁", "Reading reverse patch"),
    invalid_reverse_patch: ("空文件反向补丁无效", "Invalid reverse patch for empty file"),
    invalid_partial_patch: ("生成的部分补丁无效", "Generated partial patch is invalid"),

    ambiguous_changes: ("文件没有变更或重命名状态不明确", "File is unchanged or its rename status is ambiguous"),
    wrong_change_group: ("此操作不适用于当前变更组", "This action isn’t valid for this change group"),
    stale_diff: ("diff 已过期，请刷新后再修改文件", "The diff is out of date. Refresh before modifying the file."),
    invalid_index_action: ("文件暂存区操作无效", "Invalid file index action"),
    changed_before_index: ("暂存区操作前 diff 已变化，未执行操作；请刷新后重试", "The diff changed before the index operation. Nothing was applied. Refresh and try again."),
    changed_before_apply: ("应用 patch 前 diff 已变化，未执行操作；请刷新后重试", "The diff changed before the patch was applied. Nothing was applied. Refresh and try again."),
    worktree_changed: ("应用 patch 前工作区已变化，未执行操作；请暂停编辑并刷新后重试", "The working tree changed before the patch was applied. Nothing was applied. Pause editing, refresh, and try again."),
    binary_write: ("不支持写入二进制变更", "Binary writes are not supported"),
    unsupported_delta: ("不支持重命名和类型变更", "Renames and type changes are not supported"),
    unsupported_file_mode: ("不支持操作符号链接和子模块", "Symbolic link and submodule operations are not supported"),
    unsupported_metadata: ("不支持仅更改文件模式或重命名", "Mode-only changes and renames are not supported"),
    traversal: ("不允许向上遍历路径", "Path traversal is not permitted"),
    metadata_path: ("不允许使用 Git 元数据路径", "Git metadata paths are not permitted"),
    metadata_target: ("目标位于 Git 元数据目录内", "Target is inside Git metadata"),
    symlink_target: ("目标及其上级目录不能是符号链接", "Neither the target nor its ancestors may be symbolic links"),
    nondirectory_ancestor: ("目标的上级路径不是目录", "An ancestor of the target is not a directory"),
    nested_repo: ("不允许操作嵌套仓库", "Nested repositories are not permitted"),
    special_file: ("不允许操作目录或特殊文件", "Directories and special files are not permitted"),
    conflict_first: ("文件存在冲突，请先解决冲突再操作", "Resolve file conflicts before continuing."),
    unsupported_status: ("不允许操作冲突或类型变更", "Conflicts and type changes are not permitted"),
    partial_rename: ("重命名不支持部分操作，请使用整个文件的暂存／取消暂存", "Renames can’t be partially applied. Stage or unstage the entire file instead."),
    git_write_lock: ("Git 写入状态锁已损坏，已停止写入；请检查仓库状态并重启应用", "The Git write lock is poisoned. Writes have stopped. Check the repository and restart the app."),
    missing_target_parent: ("目标没有父目录", "Target has no parent directory"),
    patch_unavailable: ("无法获取 Git 补丁", "Git patch unavailable"),
    missing_delta: ("缺少文件差异记录", "Missing file delta"),
    apply_stdin: ("无法获取 git apply 的标准输入", "Standard input unavailable for git apply"),
    index_update_failed: ("无法更新 Git 暂存区，请检查仓库状态后重试", "Couldn’t update the Git index. Check the repository and try again."),
    non_utf8_patch: ("文件补丁不是有效的 UTF-8，不能用于写入", "The file patch isn’t valid UTF-8 and can’t be used for writes."),
    start_apply: ("启动 git apply", "Starting git apply"),
    repo_failed: ("Git 仓库操作失败，请检查仓库状态后重试", "Git repository operation failed. Check the repository and try again."),
    git_io_failed: ("Git 文件操作失败，请检查路径、权限和磁盘空间", "Git file operation failed. Check the path, permissions, and disk space."),
    patch_failed: ("无法处理所选 patch，请刷新 diff 并重新选择变更", "Couldn’t process the selected patch. Refresh the diff and select the changes again."),
    wait_apply(phase): ("等待 git apply 失败（{phase}）", "Couldn’t wait for git apply ({phase})"),
    send_apply(phase): ("向 git apply 发送 patch 失败（{phase}）", "Couldn’t send patch to git apply ({phase})"),
    apply_failed(status, phase, stderr): ("git apply 失败，退出状态 {status}（{phase}）：{stderr}", "git apply failed with exit status {status} ({phase}): {stderr}"),
    apply_precheck: ("预检查；未应用变更，请刷新后重试", "pre-check; no changes applied. Refresh and try again"),
    apply_write: ("已尝试写入；请检查当前状态", "write attempted; check the current state"),
    offset_precheck: ("git apply 预检查需要块偏移，未应用变更；请刷新 diff 后重试", "git apply pre-check requires a hunk offset. No changes were applied. Refresh the diff and try again"),
    offset_applied: ("git apply 已使用块偏移应用 patch；请检查当前状态，不要盲目重试", "git apply applied the patch with a hunk offset. Check the current state before retrying"),
    index_patch_failed: ("暂存区 patch 应用失败，请检查当前暂存区状态后再操作", "Couldn’t apply the index patch. Check the current index before continuing."),
    discover_repo: ("查找 Git 仓库", "Locating Git repository"),
    read_head_tree: ("读取 HEAD 文件树", "Reading HEAD tree"),
    read_head: ("读取 HEAD", "Reading HEAD"),
    read_staged: ("读取已暂存差异", "Reading staged diff"),
    read_unstaged: ("读取未暂存差异", "Reading unstaged diff"),
    find_renames: ("检测重命名", "Detecting renames"),
    send_patch: ("发送补丁", "Sending patch"),
    validate_patch: ("写入前校验补丁", "Validating patch before writing"),
    resolve_metadata: ("解析 Git 元数据目录", "Resolving Git metadata directory"),
    check_target: ("检查目标路径", "Checking target path"),
    open_index: ("打开 Git 暂存区", "Opening Git index"),
    read_target_status: ("读取目标状态", "Reading target status"),
    read_diff: ("读取 Git 差异", "Reading Git diff"),
    read_patch: ("读取 Git 补丁", "Reading Git patch"),
    serialize_patch: ("序列化 Git 补丁", "Serializing Git patch"),

    line_stats(added, deleted): ("新增 {added} 行，删除 {deleted} 行", "Lines added: {added}, deleted: {deleted}"),
    binary: ("二进制", "Binary"),
    stats_unavailable: ("统计不可用", "Stats unavailable"),
    partial_unavailable(error): ("部分操作不可用：{error}", "Partial changes unavailable: {error}"),
    absent_file: ("无此文件", "File not present"),
    diff_actions: ("更多差异操作", "More diff actions"),
    show_diff_context: ("显示所有上下文", "Show all context lines"),
    copied: ("复制", "Copied"),
    stage_block: ("暂存这个变更块", "Stage this change block"),
    unstage_block: ("取消暂存这个变更块", "Unstage this change block"),
    diff_read_failed(error): ("无法读取 diff：{error}", "Couldn’t read diff: {error}"),
    reading_diff: ("正在读取 diff", "Reading diff"),
    empty_diff: ("当前比较范围内无变更", "No changes in this comparison"),
    this_block: ("这个变更块", "This change block"),
    block_actions: ("变更块操作", "Change block actions"),
    copy_file_path: ("复制文件路径", "Copy file path"),
    view_full_file: ("查看完整文件", "View full file"),
    refresh_diff: ("刷新 diff", "Refresh diff"),
    close_diff: ("收起 diff", "Close diff"),
    close_diff_tip: ("收起 diff · Esc", "Close diff · Esc"),
    unified_diff: ("单栏", "Unified"),
    split_diff: ("左右对照", "Side by side"),
    unified_only: ("此文件仅支持单栏", "Only unified view is available for this file"),
    entire_file: ("整个文件", "the entire file"),
    current_block: ("当前块", "the current change block"),
    selected_lines: ("选中行", "the selected lines"),
    stage_file: ("暂存文件", "Stage file"),
    unstage_file: ("取消暂存文件", "Unstage file"),
    previous_block: ("上一个变更块", "Previous change block"),
    next_block: ("下一个变更块", "Next change block"),
    block_position(current, count): ("块 {current} / {count}", "Block {current} / {count}"),
    block_lines(index, count): ("块 {index} · {count} 个变更行", "Block {index} · Changed lines: {count}"),
    search_diff: ("搜索 diff", "Search diff"),
    search_diff_tip: ("搜索 diff · Cmd/Ctrl+F", "Search diff · Cmd/Ctrl+F"),
    selection_status(count, location): ("已选 {count} 个变更行{location} · 行号选择，右键操作", "Changed lines selected: {count}{location} · Select by line number; right-click for actions"),
    original_line(line): (" · 原始侧:{line}", " · Original:{line}"),
    modified_line(line): (" · 修改侧:{line}", " · Modified:{line}"),
    diff_search_placeholder: ("搜索 diff（区分大小写）", "Search diff (case-sensitive)"),
    previous_match: ("上一个匹配", "Previous match"),
    next_match: ("下一个匹配", "Next match"),
    close_search: ("关闭搜索", "Close search"),
    select_changed_lines: ("先点击或拖动行号选择变更行", "Click or drag line numbers to select changed lines"),
    selected_line_count(count): ("选中行（{count} 个变更行）", "selected lines ({count} changed)"),
    select_one_block: ("选区所在变更块（需选在同一块内）", "change block (select lines within one block)"),
    selected_block(index): ("选区所在变更块（第 {index} 块）", "change block {index}"),
    stage_scope(scope): ("暂存{scope}", "Stage {scope}"),
    unstage_scope(scope): ("取消暂存{scope}", "Unstage {scope}"),
    line_out_of_range(line): ("行号 {line} 超出补丁支持的范围", "Line number {line} exceeds supported patch coordinates"),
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

pub fn absolute_time(timestamp: i64) -> String {
    let Ok(ts) = Timestamp::from_second(timestamp) else {
        return unknown_time().to_owned();
    };
    let timezone = TimeZone::try_system().unwrap_or(TimeZone::UTC);
    let local = ts.to_zoned_datetime(timezone);
    let year = local.year();
    let month = local.month();
    let day = local.day();
    let hour = local.hour();
    let minute = local.minute();
    match Language::current() {
        Language::Chinese => format!("{year}/{month}/{day} {hour:02}:{minute:02}"),
        Language::English => format!("{year}/{month}/{day}, {hour:02}:{minute:02}"),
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
