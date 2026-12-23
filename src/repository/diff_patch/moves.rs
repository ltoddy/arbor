use std::collections::HashMap;

use crate::repository::diff_patch::SourceLine;

const MIN_RUN_LINES: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveBlock {
    original_start: u32,
    original_end: u32,
    modified_start: u32,
    modified_end: u32,
    name: Option<String>,
}

impl MoveBlock {
    fn new(
        original_start: u32,
        original_end: u32,
        modified_start: u32,
        modified_end: u32,
        name: Option<String>,
    ) -> Self {
        Self { original_start, original_end, modified_start, modified_end, name }
    }

    pub fn original_start(&self) -> u32 {
        self.original_start
    }

    pub fn original_end(&self) -> u32 {
        self.original_end
    }

    pub fn modified_start(&self) -> u32 {
        self.modified_start
    }

    pub fn modified_end(&self) -> u32 {
        self.modified_end
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
}

#[derive(Clone, Debug)]
struct ChangedLine {
    line: u32,
    text: String,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    del_start: usize,
    del_end: usize,
    add_start: usize,
    add_end: usize,
}

pub fn detect_move_blocks(lines: &[SourceLine]) -> Vec<MoveBlock> {
    let deletions = collect_changed(lines, '-');
    let additions = collect_changed(lines, '+');
    if deletions.len() < MIN_RUN_LINES || additions.len() < MIN_RUN_LINES {
        return Vec::new();
    }

    let del_positions = position_map(&deletions);
    let add_positions = position_map(&additions);
    let mut paired_addition = vec![None; deletions.len()];
    for (text, del_indices) in &del_positions {
        let Some(add_indices) = add_positions.get(*text) else {
            continue;
        };
        for (del_index, add_index) in del_indices.iter().zip(add_indices.iter()) {
            paired_addition[*del_index] = Some(*add_index);
        }
    }

    let mut blocks = Vec::new();
    let mut run: Option<Run> = None;
    for (del_index, addition) in paired_addition.iter().enumerate() {
        let Some(add_index) = addition else {
            if let Some(run) = run.take() {
                push_block(&mut blocks, &deletions, &additions, run);
            }
            continue;
        };
        match run {
            Some(current)
                if current.del_end + 1 == del_index && current.add_end + 1 == *add_index =>
            {
                run = Some(Run { del_end: del_index, add_end: *add_index, ..current });
            },
            Some(current) => {
                push_block(&mut blocks, &deletions, &additions, current);
                run = Some(Run {
                    del_start: del_index,
                    del_end: del_index,
                    add_start: *add_index,
                    add_end: *add_index,
                });
            },
            None => {
                run = Some(Run {
                    del_start: del_index,
                    del_end: del_index,
                    add_start: *add_index,
                    add_end: *add_index,
                });
            },
        }
    }
    if let Some(run) = run {
        push_block(&mut blocks, &deletions, &additions, run);
    }
    blocks
}

fn collect_changed(lines: &[SourceLine], origin: char) -> Vec<ChangedLine> {
    lines
        .iter()
        .filter(|line| line.origin() == origin)
        .filter_map(|line| {
            let number = match origin {
                '-' => line.original_line(),
                '+' => line.modified_line(),
                _ => None,
            }?;
            Some(ChangedLine { line: number, text: line.content().to_owned() })
        })
        .collect()
}

fn position_map(lines: &[ChangedLine]) -> HashMap<&str, Vec<usize>> {
    let mut map: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, line) in lines.iter().enumerate() {
        map.entry(normalized(&line.text)).or_default().push(index);
    }
    map
}

fn normalized(content: &str) -> &str {
    let content = content.strip_suffix('\n').unwrap_or(content);
    content.strip_suffix('\r').unwrap_or(content)
}

fn push_block(
    blocks: &mut Vec<MoveBlock>,
    deletions: &[ChangedLine],
    additions: &[ChangedLine],
    run: Run,
) {
    let count = run.del_end - run.del_start + 1;
    if count < MIN_RUN_LINES {
        return;
    }
    let run_lines = &deletions[run.del_start..=run.del_end];
    if !run_lines.iter().any(|line| is_substantive(&line.text)) {
        return;
    }
    let original_start = deletions[run.del_start].line;
    let original_end = deletions[run.del_end].line;
    let modified_start = additions[run.add_start].line;
    let modified_end = additions[run.add_end].line;
    if original_start == modified_start {
        return;
    }
    let name = item_name(&deletions[run.del_start].text);
    blocks.push(MoveBlock::new(original_start, original_end, modified_start, modified_end, name));
}

fn is_substantive(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.chars().count() >= 4 && trimmed.chars().any(char::is_alphanumeric)
}

fn item_name(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
        || trimmed.starts_with('#')
    {
        return None;
    }
    for keyword in ["function", "async fn", "fn", "func", "def"] {
        let Some(position) = find_keyword(trimmed, keyword) else {
            continue;
        };
        let mut rest = trimmed[position + keyword.len()..].trim_start();
        if rest.starts_with('(')
            && let Some(end) = rest.find(')')
        {
            rest = rest[end + 1..].trim_start();
        }
        let name: String =
            rest.chars().take_while(|char| char.is_alphanumeric() || *char == '_').collect();
        if name.len() >= 2 && !is_keyword(&name) {
            return Some(name);
        }
    }
    None
}

fn find_keyword(line: &str, keyword: &str) -> Option<usize> {
    let mut search_from = 0;
    while let Some(relative) = line[search_from..].find(keyword) {
        let position = search_from + relative;
        let before_boundary = position == 0
            || line[..position]
                .chars()
                .next_back()
                .is_some_and(|char| !char.is_alphanumeric() && char != '_');
        let after = position + keyword.len();
        let after_boundary = after >= line.len()
            || line[after..]
                .chars()
                .next()
                .is_some_and(|char| char.is_whitespace() || char == '(' || char == '<');
        if before_boundary && after_boundary {
            return Some(position);
        }
        search_from = position + keyword.len();
    }
    None
}

fn is_keyword(name: &str) -> bool {
    matches!(name, "fn" | "func" | "def" | "function" | "async" | "pub" | "struct" | "class")
}
