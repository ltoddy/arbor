use git2::{ErrorCode, Repository, Sort};

use crate::repository::history::model::{CommitEntry, RefEntry, WorktreeEntry};

const HISTORY_LIMIT: usize = 500;

pub fn read_commits_and_refs(
    repository: &Repository,
) -> Result<(Vec<CommitEntry>, Vec<RefEntry>), git2::Error> {
    let mut walk = repository.revwalk()?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    let mut refs = Vec::new();
    match repository.head() {
        Ok(head) => {
            let id = head.peel_to_commit()?.id();
            walk.push(id)?;
            refs.push(RefEntry::new(b"HEAD", id, "HEAD"));
        },
        Err(error) if matches!(error.code(), ErrorCode::UnbornBranch | ErrorCode::NotFound) => {},
        Err(error) => return Err(error),
    }
    for reference in repository.references()? {
        let reference = reference?;
        let Ok(commit) = reference.peel_to_commit() else {
            continue;
        };
        let id = commit.id();
        walk.push(id)?;
        let name = reference.name_bytes();
        for (prefix, kind) in [
            (b"refs/heads/".as_slice(), "Local"),
            (b"refs/remotes/", "Remote"),
            (b"refs/tags/", "Tags"),
        ] {
            if let Some(name) = name.strip_prefix(prefix) {
                refs.push(RefEntry::new(name, id, kind));
                break;
            }
        }
    }
    refs.sort_unstable_by(|a, b| (a.kind(), a.name(), a.id()).cmp(&(b.kind(), b.name(), b.id())));
    let commits = walk
        .take(HISTORY_LIMIT)
        .map(|id| {
            let commit = repository.find_commit(id?)?;
            Ok(CommitEntry::from_commit(&commit))
        })
        .collect::<Result<Vec<_>, git2::Error>>()?;
    Ok((commits, refs))
}

pub fn read_worktrees(repository: &Repository) -> Result<Vec<WorktreeEntry>, git2::Error> {
    let primary = if repository.is_worktree() {
        Repository::open(repository.commondir())
            .ok()
            .as_ref()
            .and_then(WorktreeEntry::from_repository)
    } else {
        WorktreeEntry::from_repository(repository)
    };

    let names = repository.worktrees()?;
    let mut linked = Vec::with_capacity(names.len());
    for name in names.iter_bytes() {
        if let Some(entry) =
            open_linked_worktree(repository, name).as_ref().and_then(WorktreeEntry::from_repository)
        {
            linked.push(entry);
        }
    }
    linked.sort_unstable_by(|a, b| a.path().cmp(b.path()));
    linked.dedup_by(|a, b| a.path() == b.path());
    Ok(primary.into_iter().chain(linked).collect())
}

fn open_linked_worktree(repository: &Repository, name: &[u8]) -> Option<Repository> {
    if let Ok(name) = str::from_utf8(name) {
        let worktree = repository.find_worktree(name).ok()?;
        let linked = Repository::open_from_worktree(&worktree).ok()?;
        return linked.is_worktree().then_some(linked);
    }

    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let admin = repository.commondir().join("worktrees").join(OsStr::from_bytes(name));
        let registered = Repository::open(admin).ok()?;
        let linked = Repository::open(registered.workdir()?).ok()?;
        (linked.path() == registered.path()).then_some(linked)
    }
    #[cfg(not(unix))]
    None
}
