use crate::repository::diff_patch::{PatchScope, SourceLine};

#[derive(Clone, Copy, Debug)]
pub struct ChangeBlock {
    index: usize,
    original: Option<u32>,
    modified: Option<u32>,
    range: (usize, usize),
}

impl ChangeBlock {
    pub fn new(
        index: usize,
        original: Option<u32>,
        modified: Option<u32>,
        range: (usize, usize),
    ) -> Self {
        Self { index, original, modified, range }
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn original(&self) -> Option<u32> {
        self.original
    }

    pub fn modified(&self) -> Option<u32> {
        self.modified
    }

    pub fn scope(&self) -> PatchScope {
        PatchScope::block(self.index)
    }

    pub fn contains(&self, position: usize) -> bool {
        (self.range.0..=self.range.1).contains(&position)
    }

    pub fn count(&self) -> usize {
        self.range.1 - self.range.0 + 1
    }
}

pub fn build_blocks(lines: &[SourceLine]) -> Vec<ChangeBlock> {
    let mut blocks: Vec<ChangeBlock> = Vec::new();
    let mut open_hunk = None;
    for line in lines {
        if !line.is_changed() {
            open_hunk = None;
            continue;
        }
        if open_hunk != Some(line.hunk) {
            let start = line.position();
            blocks.push(ChangeBlock::new(blocks.len(), None, None, (start, start)));
            open_hunk = Some(line.hunk);
        }
        if let Some(block) = blocks.last_mut() {
            block.original = block.original.or(line.original_line());
            block.modified = block.modified.or(line.modified_line());
            block.range.1 = line.position();
        }
    }
    blocks
}
