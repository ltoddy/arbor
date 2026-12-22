use crate::i18n;
use crate::repository::BranchKind;

pub fn branch_label(kind: &BranchKind) -> String {
    match kind {
        BranchKind::Named(name) => name.clone(),
        BranchKind::DetachedHead => i18n::detached_head().to_owned(),
        BranchKind::DetachedAt(id) => i18n::detached_at(id),
        BranchKind::Unknown => i18n::unknown_head().to_owned(),
    }
}
