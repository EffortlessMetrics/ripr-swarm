use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use crate::domain::Probe;
use std::path::Path;

pub(in crate::analysis) fn resolve_owner_function<'index>(
    probe: &Probe,
    index: &'index RustIndex,
) -> Option<&'index FunctionSummary> {
    let owner = probe.owner.as_ref()?;
    index
        .functions()
        .iter()
        .find(|function| same_symbol_id(&function.id.0, &owner.0))
}

/// Resolve the indexed function whose body contains the probe line when the
/// probe carries no owner symbol. Used only on the owner-return pin path
/// (`evidence.rs`); main classification keeps `probe.owner == None` as an
/// unresolved owner so proximity-only and macro-template probes do not read
/// `no_static_path` merely from a same-file function span (#19602 / #3296).
pub(in crate::analysis) fn resolve_owner_function_by_enclosing_line<'index>(
    probe: &Probe,
    index: &'index RustIndex,
) -> Option<&'index FunctionSummary> {
    if probe.owner.is_some() {
        return resolve_owner_function(probe, index);
    }
    index
        .functions()
        .iter()
        .filter(|function| {
            same_source_file(&probe.location.file, &function.file)
                && (function.start_line..=function.end_line).contains(&probe.location.line)
        })
        .max_by_key(|function| function.start_line)
}

/// Whether `probe_file` and `owner_file` name the same source file when paths
/// are rebased or spelled differently (`./src/lib.rs` vs `src/lib.rs`, or an
/// absolute checkout path whose suffix matches). Parent/file suffix pairs alone
/// do not match (different `crates/*/src/lib.rs` files stay distinct).
pub(in crate::analysis) fn same_source_file(probe_file: &Path, owner_file: &Path) -> bool {
    let probe = source_file_path_components(probe_file);
    let owner = source_file_path_components(owner_file);
    if probe.as_os_str().is_empty() || owner.as_os_str().is_empty() {
        return false;
    }
    probe == owner || probe.ends_with(&owner) || owner.ends_with(&probe)
}

fn source_file_path_components(path: &Path) -> std::path::PathBuf {
    use std::path::{Component, PathBuf};
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir | Component::RootDir => {}
            Component::Normal(part) => normalized.push(part),
            Component::ParentDir => normalized.push(".."),
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
        }
    }
    normalized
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
