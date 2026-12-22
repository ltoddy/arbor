use std::collections::{HashMap, HashSet};

use git2::Oid;

use crate::repository::CommitEntry;

pub fn ancestors(commits: &[CommitEntry], tip: Oid) -> HashSet<Oid> {
    let parents: HashMap<_, _> =
        commits.iter().map(|entry| (entry.id(), entry.parents())).collect();
    let mut seen = HashSet::new();
    let mut pending = vec![tip];
    while let Some(id) = pending.pop() {
        if seen.insert(id)
            && let Some(ids) = parents.get(&id)
        {
            pending.extend(ids.iter().copied());
        }
    }
    seen
}
