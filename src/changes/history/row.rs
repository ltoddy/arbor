use std::path::PathBuf;

use git2::Oid;
use gpui_kit::SharedString;

use crate::i18n;
use crate::repository::{CommitEntry, CommitFile, RefEntry, WorktreeEntry};

#[derive(Clone, PartialEq, Eq)]
pub struct RefKey {
    pub name: SharedString,
    kind: &'static str,
}

impl RefKey {
    fn new(entry: &RefEntry) -> Self {
        Self { name: entry.name().to_owned().into(), kind: entry.kind() }
    }

    pub fn matches(&self, entry: &RefEntry) -> bool {
        self.kind == entry.kind() && self.name.as_ref() == entry.name()
    }
}

pub struct Row<T> {
    pub key: SharedString,
    pub value: T,
    pub title: SharedString,
    pub subtitle: Option<SharedString>,
    pub trailing: Option<SharedString>,
    pub search: String,
    pub is_commit: bool,
    pub is_merge: bool,
}

impl<T> Row<T> {
    pub fn new(key: impl Into<SharedString>, value: T, title: impl Into<SharedString>) -> Self {
        let title = title.into();
        Self {
            key: key.into(),
            value,
            search: title.to_lowercase(),
            title,
            subtitle: None,
            trailing: None,
            is_commit: false,
            is_merge: false,
        }
    }

    fn subtitle(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.search.push(' ');
        self.search.push_str(&text.to_lowercase());
        self.subtitle = Some(text);
        self
    }

    fn trailing(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.search.push(' ');
        self.search.push_str(&text.to_lowercase());
        self.trailing = Some(text);
        self
    }

    pub fn accessibility_label(&self) -> SharedString {
        match (&self.subtitle, &self.trailing) {
            (Some(subtitle), Some(trailing)) => {
                format!("{}, {subtitle}, {trailing}", self.title).into()
            },
            (Some(detail), None) | (None, Some(detail)) => {
                format!("{}, {detail}", self.title).into()
            },
            (None, None) => self.title.clone(),
        }
    }
}

impl Row<Oid> {
    pub fn commit(entry: &CommitEntry) -> Self {
        let id = entry.id();
        let hash = id.to_string();
        let merge = entry.parents().len() > 1;
        let age = i18n::relative_time(entry.time());
        let kind = if merge { format!(" · {}", i18n::merge()) } else { String::new() };
        let subject = if entry.summary().is_empty() { i18n::no_subject() } else { entry.summary() };
        let mut row = Self::new(hash.clone(), id, subject.to_owned())
            .subtitle(format!("{} · {age}{kind}", entry.author()))
            .trailing(format!("{hash:.7}"));
        row.search.push(' ');
        row.search.push_str(&hash);
        row.is_commit = true;
        row.is_merge = merge;
        row
    }
}

impl Row<Option<RefKey>> {
    pub fn reference(entry: &RefEntry) -> Self {
        let key = RefKey::new(entry);
        Self::new(format!("{}:{}", key.kind, key.name), Some(key), entry.name().to_owned())
            .trailing(i18n::ref_kind(entry.kind()).to_owned())
    }
}

impl Row<CommitFile> {
    pub fn file(file: &CommitFile) -> Self {
        let path = match file.previous_path() {
            Some(old) => format!("{} → {}", old.display(), file.path().display()),
            None => file.path().display().to_string(),
        };
        Self::new(format!("{:?}:{:?}", file.previous_path(), file.path()), file.clone(), path)
            .trailing(i18n::status(file.status_label()).to_owned())
    }
}

impl Row<PathBuf> {
    pub fn worktree(entry: &WorktreeEntry) -> Self {
        let path = entry.path();
        Self::new(format!("{path:?}"), path.to_owned(), path.display().to_string())
            .subtitle(crate::changes::labels::branch_label(entry.branch()))
    }
}
