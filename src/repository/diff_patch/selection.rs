use crate::i18n;
use crate::repository::diff_patch::error::{PatchError, Result};
use crate::repository::diff_patch::parse::change_prefix;
use crate::repository::diff_patch::{
    DiffPatch, LineEndpoint, PatchDirection, PatchHunk, PatchScope, SourceLine, SourceSide,
};

impl DiffPatch {
    pub fn source_position(&self, endpoint: LineEndpoint) -> Option<usize> {
        self.source_lines
            .iter()
            .find(|line| match endpoint.side {
                SourceSide::Original => line.original_line == Some(endpoint.line()),
                SourceSide::Modified => line.modified_line == Some(endpoint.line()),
            })
            .map(SourceLine::position)
    }

    fn validate_scope(&self, scope: &PatchScope) -> Result<()> {
        match scope {
            PatchScope::File => {},
            PatchScope::Block(index) => {
                if self.blocks.get(*index).is_none() {
                    return Err(PatchError::selection_is_outside_the_patch());
                }
            },
            PatchScope::Lines(selection) => {
                if selection.source_range.is_empty() {
                    return Err(PatchError::empty_selection());
                }
                let last =
                    self.source_lines.last().ok_or_else(PatchError::patch_has_no_source_lines)?;
                if *selection.source_range.end() > last.position {
                    return Err(PatchError::selection_is_outside_the_patch());
                }
            },
        }
        Ok(())
    }

    fn includes(&self, scope: &PatchScope, line: &SourceLine) -> bool {
        match scope {
            PatchScope::File => true,
            PatchScope::Block(index) => self.blocks[*index].contains(line.position),
            PatchScope::Lines(selection) => {
                selection.source_range.contains(&line.position)
                    && match selection.side {
                        Some(SourceSide::Original) => line.original_line.is_some(),
                        Some(SourceSide::Modified) => line.modified_line.is_some(),
                        None => true,
                    }
            },
        }
    }

    pub fn selected_changed_line_count(&self, scope: &PatchScope) -> Result<usize> {
        self.validate_scope(scope)?;
        Ok(self.count_selected_changes(scope))
    }

    fn count_selected_changes(&self, scope: &PatchScope) -> usize {
        self.source_lines
            .iter()
            .filter(|line| line.is_changed() && self.includes(scope, line))
            .count()
    }

    fn file_mode(&self) -> Option<&str> {
        self.header.iter().find_map(|line| {
            line.strip_prefix("new file mode ").or_else(|| line.strip_prefix("deleted file mode "))
        })
    }

    pub fn selected_patch(&self, scope: &PatchScope, direction: PatchDirection) -> Result<String> {
        self.validate_scope(scope)?;
        if matches!(scope, PatchScope::File) && direction == PatchDirection::Forward {
            return Ok(self.raw.clone());
        }
        if matches!(scope, PatchScope::File) && self.hunks.is_empty() {
            let diff = git2::Diff::from_buffer(self.raw.as_bytes())
                .map_err(|source| PatchError::git(i18n::reading_reverse_patch(), source))?;
            let delta = diff.get_delta(0).ok_or_else(PatchError::missing_empty_file_delta)?;
            if delta.flags().is_binary() {
                return Err(PatchError::binary_reverse_unsupported());
            }
            if !matches!(delta.status(), git2::Delta::Added | git2::Delta::Deleted) {
                return Err(PatchError::metadata_reverse_unsupported());
            }
            let header = self
                .header
                .iter()
                .find(|line| line.starts_with("diff --git "))
                .ok_or_else(PatchError::missing_git_header)?;
            let mode = self.file_mode().ok_or_else(PatchError::missing_empty_file_mode)?;
            if !matches!(mode.trim(), "100644" | "100755") {
                return Err(PatchError::empty_file_mode_unsupported());
            }
            let operation = if delta.status() == git2::Delta::Added { "deleted" } else { "new" };
            let index = self
                .header
                .iter()
                .find_map(|line| line.strip_prefix("index "))
                .ok_or_else(PatchError::missing_empty_file_index)?;
            let (old, new) =
                index.trim().split_once("..").ok_or_else(PatchError::invalid_empty_file_index)?;
            let old_path = self
                .header
                .iter()
                .find_map(|line| line.strip_prefix("--- "))
                .ok_or_else(PatchError::missing_empty_original_path)?
                .trim_end_matches('\n');
            let new_path = self
                .header
                .iter()
                .find_map(|line| line.strip_prefix("+++ "))
                .ok_or_else(PatchError::missing_empty_modified_path)?
                .trim_end_matches('\n');
            let source = if new_path == "/dev/null" {
                "/dev/null".to_owned()
            } else {
                change_prefix(new_path, 'a')?
            };
            let target = if old_path == "/dev/null" {
                "/dev/null".to_owned()
            } else {
                change_prefix(old_path, 'b')?
            };
            let output = format!(
                "{header}{operation} file mode {mode}index {new}..{old}\n--- {source}\n+++ {target}\n"
            );
            git2::Diff::from_buffer(output.as_bytes())
                .map_err(|source| PatchError::git(i18n::invalid_reverse_patch(), source))?;
            return Ok(output);
        }
        if let Some(error) = &self.partial_error {
            return Err(PatchError::partial(error.clone()));
        }
        let selected_count = self.count_selected_changes(scope);
        if selected_count == 0 {
            return Err(PatchError::no_changed_lines());
        }
        let reverse = direction == PatchDirection::Reverse;
        let old_header = self
            .header
            .iter()
            .find(|line| line.starts_with("--- "))
            .ok_or_else(PatchError::missing_original_path)?;
        let new_header = self
            .header
            .iter()
            .find(|line| line.starts_with("+++ "))
            .ok_or_else(PatchError::missing_modified_path)?;
        let old_path = old_header
            .trim_end_matches('\n')
            .strip_prefix("--- ")
            .ok_or_else(PatchError::invalid_original_path)?;
        let new_path = new_header
            .trim_end_matches('\n')
            .strip_prefix("+++ ")
            .ok_or_else(PatchError::invalid_modified_path)?;
        let (source_path, target_path) =
            if reverse { (new_path, old_path) } else { (old_path, new_path) };
        let source_missing = source_path == "/dev/null";
        let target_missing = target_path == "/dev/null"
            && selected_count == self.source_lines.iter().filter(|line| line.is_changed()).count();
        let a_path = if old_path == "/dev/null" {
            change_prefix(new_path, 'a')?
        } else {
            old_path.to_owned()
        };
        let b_path = if new_path == "/dev/null" {
            change_prefix(old_path, 'b')?
        } else {
            new_path.to_owned()
        };
        let mut output = self
            .header
            .iter()
            .find(|line| line.starts_with("diff --git "))
            .ok_or_else(PatchError::missing_git_header)?
            .clone();
        let mode = self.file_mode().unwrap_or("100644\n");
        if source_missing {
            output.push_str(&format!("new file mode {mode}"));
        } else if target_missing {
            output.push_str(&format!("deleted file mode {mode}"));
        }
        output.push_str(&format!(
            "--- {}\n+++ {}\n",
            if source_missing { "/dev/null" } else { &a_path },
            if target_missing { "/dev/null" } else { &b_path }
        ));
        let mut delta: i64 = 0;
        let mut remaining = self.source_lines.as_slice();
        for hunk in &self.hunks {
            let count = remaining.iter().take_while(|line| line.hunk == hunk.index).count();
            let (hunk_lines, rest) = remaining.split_at(count);
            remaining = rest;
            if !hunk_lines.iter().any(|line| line.is_changed() && self.includes(scope, line)) {
                continue;
            }
            let mut body = String::new();
            let mut old_count = 0u32;
            let mut new_count = 0u32;
            let mut old_eof = false;
            let mut new_eof = false;
            let append_line = |line: &SourceLine| -> Result<()> {
                let Some(origin) = self.selected_origin(scope, line, direction) else {
                    return Ok(());
                };
                if origin != '+' {
                    if old_eof {
                        return Err(PatchError::original_eof_conflict());
                    }
                    old_count += 1;
                    old_eof = line.has_no_newline();
                }
                if origin != '-' {
                    if new_eof {
                        return Err(PatchError::modified_eof_conflict());
                    }
                    new_count += 1;
                    new_eof = line.has_no_newline();
                }
                body.push(origin);
                body.push_str(&line.content);
                if line.has_no_newline() {
                    body.push_str("\\ No newline at end of file\n");
                }
                Ok(())
            };
            if reverse {
                reverse_hunk_lines(hunk_lines).try_for_each(append_line)?;
            } else {
                hunk_lines.iter().try_for_each(append_line)?;
            }
            let (start, count) = if reverse {
                (hunk.modified_start, hunk.modified_count)
            } else {
                (hunk.original_start, hunk.original_count)
            };
            let old_offset = if count == 0 { i64::from(start) } else { i64::from(start) - 1 };
            let new_offset = old_offset + delta;
            if old_offset < 0 || new_offset < 0 {
                return Err(PatchError::invalid_partial_hunk_coordinates());
            }
            let old_start = old_offset + i64::from(old_count > 0);
            let new_start = new_offset + i64::from(new_count > 0);
            output.push_str(&format!(
                "@@ -{old_start},{old_count} +{new_start},{new_count} @@{}\n",
                hunk.label
            ));
            output.push_str(&body);
            delta += i64::from(new_count) - i64::from(old_count);
        }
        git2::Diff::from_buffer(output.as_bytes())
            .map_err(|source| PatchError::git(i18n::invalid_partial_patch(), source))?;
        Ok(output)
    }

    fn selected_origin(
        &self,
        scope: &PatchScope,
        line: &SourceLine,
        direction: PatchDirection,
    ) -> Option<char> {
        let origin = match (direction, line.origin) {
            (PatchDirection::Reverse, '+') => '-',
            (PatchDirection::Reverse, '-') => '+',
            (_, origin) => origin,
        };
        match (origin, self.includes(scope, line)) {
            ('+', false) => None,
            ('-', false) => Some(' '),
            (origin, _) => Some(origin),
        }
    }

    pub fn reverse_block(&self, scope: &PatchScope, worktree: &[u8]) -> Option<Vec<u8>> {
        let PatchScope::Block(index) = scope else { return None };
        let block = self.blocks.get(*index)?;
        let selected = self.source_lines.iter().find(|line| block.contains(line.position))?;
        let hunk = self.hunks.get(selected.hunk)?;
        let start = self.source_lines.partition_point(|line| line.hunk < hunk.index);
        let end = self.source_lines.partition_point(|line| line.hunk <= hunk.index);
        let lines = &self.source_lines[start..end];
        self.reverse_block_at(scope, worktree, hunk, lines, false).or_else(|| {
            let mut endings = worktree
                .split_inclusive(|&byte| byte == b'\n')
                .filter(|line| line.ends_with(b"\n"))
                .peekable();
            if endings.peek().is_some() && endings.all(|line| line.ends_with(b"\r\n")) {
                self.reverse_block_at(scope, worktree, hunk, lines, true)
            } else {
                None
            }
        })
    }

    fn reverse_block_at(
        &self,
        scope: &PatchScope,
        worktree: &[u8],
        hunk: &PatchHunk,
        lines: &[SourceLine],
        normalized_crlf: bool,
    ) -> Option<Vec<u8>> {
        let start = hunk.modified_start.checked_sub(u32::from(hunk.modified_count > 0))?;
        let mut actual = worktree.split_inclusive(|&byte| byte == b'\n');
        let offset = (0..start).try_fold(0, |offset, _| Some(offset + actual.next()?.len()))?;
        let mut end = offset;
        let mut output = worktree[..offset].to_vec();
        for line in reverse_hunk_lines(lines) {
            let Some(origin) = self.selected_origin(scope, line, PatchDirection::reverse()) else {
                continue;
            };
            let content = line.content.as_bytes().strip_suffix(b"\n")?;
            let ending: &[u8] = if line.no_newline {
                b""
            } else if normalized_crlf {
                b"\r\n"
            } else {
                b"\n"
            };
            if origin != '+' {
                let current = actual.next()?;
                if current.strip_suffix(ending) != Some(content) {
                    return None;
                }
                end += current.len();
            }
            if origin != '-' {
                if !output.is_empty() && !output.ends_with(b"\n") {
                    return None;
                }
                output.extend_from_slice(content);
                output.extend_from_slice(ending);
            }
        }
        if end < worktree.len() && !output.is_empty() && !output.ends_with(b"\n") {
            return None;
        }
        output.extend_from_slice(&worktree[end..]);
        Some(output)
    }
}

fn reverse_hunk_lines(lines: &[SourceLine]) -> impl Iterator<Item = &SourceLine> {
    lines.chunk_by(|a, b| a.is_changed() == b.is_changed()).flat_map(|run| {
        run.iter()
            .filter(|line| line.origin == '+')
            .chain(run.iter().filter(|line| line.origin != '+'))
    })
}
