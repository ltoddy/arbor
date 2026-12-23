use similar::{Algorithm, TextDiff};

pub fn rewrite_display_patch(
    patch: impl AsRef<str>,
    old: &[u8],
    new: &[u8],
    context_lines: usize,
) -> Option<String> {
    let patch = patch.as_ref();
    let (prefix, _) = patch.split_once("\n@@ ")?;
    let old = String::from_utf8_lossy(old);
    let new = String::from_utf8_lossy(new);
    let body = TextDiff::configure()
        .algorithm(Algorithm::Myers)
        .diff_lines(old.as_ref(), new.as_ref())
        .unified_diff()
        .context_radius(context_lines)
        .to_string();
    (!body.is_empty()).then(|| format!("{prefix}\n{body}"))
}
