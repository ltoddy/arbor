use std::str;

use crate::repository::commands::model::CommandError;

pub fn nul_records(output: &[u8]) -> impl Iterator<Item = &[u8]> {
    output.split(|&b| b == 0).filter(|record| !record.is_empty())
}

pub fn without_newline(output: &[u8]) -> &[u8] {
    output.strip_suffix(b"\n").unwrap_or(output)
}

pub fn output_line(output: &[u8]) -> Result<&str, CommandError> {
    parse_git_text(without_newline(output))
}

pub fn parse_git_text(output: &[u8]) -> Result<&str, CommandError> {
    str::from_utf8(output).map_err(|_| {
        CommandError::invalid("the current branch or upstream name is not valid UTF-8")
    })
}
