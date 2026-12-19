use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use crate::domain::Probe;
use std::path::Path;

pub(in crate::analysis) fn resolve_owner_function<'index>(
    probe: &Probe,
    index: &'index RustIndex,
) -> Option<&'index FunctionSummary> {
    probe
        .owner
        .as_ref()
        .and_then(|owner| {
            index
                .functions()
                .iter()
                .find(|function| same_symbol_id(&function.id.0, &owner.0))
        })
        .or_else(|| {
            index
                .functions()
                .iter()
                .filter(|function| {
                    same_source_file(&probe.location.file, &function.file)
                        && (function.start_line..=function.end_line).contains(&probe.location.line)
                })
                .max_by_key(|function| function.start_line)
        })
}

pub(in crate::analysis) fn same_source_file(probe_file: &Path, owner_file: &Path) -> bool {
    probe_file == owner_file
        || probe_file.ends_with(owner_file)
        || owner_file.ends_with(probe_file)
        || source_path_suffix(probe_file) == source_path_suffix(owner_file)
}

fn source_path_suffix(path: &Path) -> Option<(String, String)> {
    let file = path.file_name()?.to_string_lossy().into_owned();
    let parent = path.parent()?.file_name()?.to_string_lossy().into_owned();
    Some((parent, file))
}

/// Symbol IDs begin with a source path. Include rebasing can produce the
/// probe identity through a normalized path while the indexed function was
/// parsed with the host separator; compare the identity canonically without
/// changing source-location paths or any path-scoping rules.
///
/// Compare borrowed bytes instead of allocating two normalized strings for
/// every candidate in the owner scan. Replacing ASCII separators is length
/// preserving, including in UTF-8 IDs. The length check prevents a zipped
/// prefix from comparing equal to a longer identity. No cache is required.
fn same_symbol_id(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left.bytes().zip(right.bytes()).all(|(left, right)| {
            left == right || matches!((left, right), (b'\\', b'/') | (b'/', b'\\'))
        })
}

#[cfg(test)]
mod tests;
