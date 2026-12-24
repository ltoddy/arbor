use std::path::Path;

use gpui_kit::SharedString;

pub fn diff_path(path: impl AsRef<Path>, previous: Option<&Path>) -> SharedString {
    let path = path.as_ref();
    match previous {
        Some(previous) => format!("{} → {}", previous.display(), path.display()).into(),
        None => path.display().to_string().into(),
    }
}

#[cfg(test)]
mod tests;
