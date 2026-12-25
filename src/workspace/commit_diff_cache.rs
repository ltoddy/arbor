use std::collections::VecDeque;

use git2::Oid;

use crate::repository::CommitFile;
use crate::workspace::diff::PreparedDiff;

const MAX_ENTRIES: usize = 8;
const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub struct CommitDiffCache {
    entries: VecDeque<Entry>,
    bytes: usize,
}

impl CommitDiffCache {
    pub fn lookup(&mut self, id: Oid, file: &CommitFile) -> Option<PreparedDiff> {
        let index = self.position(id, file)?;
        let entry = self.entries.remove(index)?;
        let diff = entry.diff.clone();
        self.entries.push_back(entry);
        Some(diff)
    }

    pub fn insert(&mut self, id: Oid, file: CommitFile, diff: PreparedDiff) {
        let Some(entry) = Entry::new(id, file, diff) else { return };
        if entry.bytes > MAX_BYTES {
            return;
        }
        if let Some(index) = self.position(id, &entry.file)
            && let Some(previous) = self.entries.remove(index)
        {
            self.bytes -= previous.bytes;
        }
        while self.entries.len() >= MAX_ENTRIES || self.bytes + entry.bytes > MAX_BYTES {
            let Some(oldest) = self.entries.pop_front() else { break };
            self.bytes -= oldest.bytes;
        }
        self.bytes += entry.bytes;
        self.entries.push_back(entry);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    fn position(&self, id: Oid, file: &CommitFile) -> Option<usize> {
        self.entries.iter().position(|entry| entry.id == id && &entry.file == file)
    }
}

struct Entry {
    id: Oid,
    file: CommitFile,
    diff: PreparedDiff,
    bytes: usize,
}

impl Entry {
    fn new(id: Oid, file: CommitFile, diff: PreparedDiff) -> Option<Self> {
        let bytes = diff.history_cache_bytes()?
            + file.path().as_os_str().len()
            + file.previous_path().map_or(0, |path| path.as_os_str().len());
        Some(Self { id, file, diff, bytes })
    }
}
