use crate::i18n::Language;

pub fn load_older() -> &'static str {
    match Language::current() {
        Language::Chinese => "加载更早的提交",
        Language::English => "Load older commits",
    }
}

pub fn reading_older() -> &'static str {
    match Language::current() {
        Language::Chinese => "正在读取更早的提交…",
        Language::English => "Reading older commits…",
    }
}

pub fn retry() -> &'static str {
    match Language::current() {
        Language::Chinese => "重试",
        Language::English => "Retry",
    }
}

pub fn no_loaded_matches() -> &'static str {
    match Language::current() {
        Language::Chinese => "已加载的提交中没有匹配项",
        Language::English => "No matches in loaded commits",
    }
}

pub fn graph_overflow() -> &'static str {
    match Language::current() {
        Language::Chinese => "省略号表示右侧还有轨道。这些轨道上的提交用图右缘的圆点标记。",
        Language::English => {
            "An ellipsis means more lanes extend to the right. Commits on those lanes are marked with a dot at the edge."
        },
    }
}

pub fn reading_worktrees() -> &'static str {
    match Language::current() {
        Language::Chinese => "正在读取工作树…",
        Language::English => "Reading worktrees…",
    }
}

pub fn couldnt_read_worktrees(error: impl AsRef<str>) -> String {
    let error = error.as_ref();
    match Language::current() {
        Language::Chinese => format!("无法读取工作树。{error}"),
        Language::English => format!("Couldn’t read worktrees. {error}"),
    }
}

pub fn couldnt_read_older(error: impl AsRef<str>) -> String {
    let error = error.as_ref();
    match Language::current() {
        Language::Chinese => format!("无法读取更早的提交。{error}"),
        Language::English => format!("Couldn’t read older commits. {error}"),
    }
}
