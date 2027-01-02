//! Changed Rust files that do not parse, for the repair refusal (#23085).

use std::path::Path;

/// The changed production files under `root` that hold a syntax error, in
/// diff order. A file declined for its nesting, removed, or not UTF-8 is left
/// out: fixing its syntax is not its next step.
pub(super) fn unparsed_changed_files(
    root: &Path,
    files: &[crate::analysis::ChangedFile],
) -> Vec<String> {
    files
        .iter()
        .filter(|file| super::changed_rust_production_lines(std::slice::from_ref(file)).is_some())
        .filter(|file| {
            std::fs::read_to_string(root.join(&file.path))
                .is_ok_and(|source| crate::analysis::rust_source_has_syntax_error(&source))
        })
        .map(|file| super::normalized_relative_path(&file.path))
        .collect()
}
