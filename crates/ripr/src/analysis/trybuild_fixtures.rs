//! Names changed `trybuild` fixtures that ripr does not read as test oracles
//! (RIPR-SPEC-0347, #8999).
//!
//! A `trybuild::TestCases` runner compiles each `tests/ui/*.rs` file and
//! compares the compiler output with the sibling `.stderr` snapshot (a
//! compile-fail file) or runs the file (a pass file). Selected pass files
//! named by a qualified `trybuild::TestCases` runner contribute assertion
//! evidence from `fn main` (#6646); stderr pins and unmatched fixtures still
//! do not. A diff that adds or edits any `tests/ui` fixture is still named on
//! stderr for human review. The disclosure is advisory text only: it never
//! feeds classification, the analysis outcome or any machine-readable output.
//!
//! A path under `tests/ui` alone is not enough; the owning crate's manifest
//! must also declare `trybuild`, so an unrelated `tests/ui` directory (a
//! browser UI suite, a snapshot folder) is never named.

use super::diff;
use std::collections::BTreeMap;
use std::path::{Component, Path};

const MAX_NAMED_PATHS: usize = 3;
/// Bound on manifest bytes read per owning crate. A larger manifest fails
/// closed (no disclosure) rather than being parsed.
const MAX_MANIFEST_BYTES: u64 = 1 << 20;
const FIXTURE_EXTENSIONS: &[&str] = &["rs", "stderr", "stdout"];
const DEPENDENCY_TABLES: &[&str] = &["dependencies", "dev-dependencies", "build-dependencies"];

/// The stderr line naming changed trybuild fixtures, or `None` when the diff
/// changed none. `root` is the workspace root the changed paths are relative
/// to. Pure over its inputs apart from reading owning-crate manifests.
pub(super) fn trybuild_fixture_disclosure_message(
    root: &Path,
    changed_files: &[diff::ChangedFile],
) -> Option<String> {
    let mut manifest_declares: BTreeMap<String, bool> = BTreeMap::new();
    let mut fixtures = Vec::new();
    for file in changed_files {
        let Some(crate_dir) = fixture_crate_dir(&file.path) else {
            continue;
        };
        let declares = *manifest_declares
            .entry(crate_dir.clone())
            .or_insert_with(|| manifest_declares_trybuild(root, &crate_dir));
        if declares {
            fixtures.push(file.path.to_string_lossy().replace('\\', "/"));
        }
    }
    if fixtures.is_empty() {
        return None;
    }
    let mut listed = fixtures[..fixtures.len().min(MAX_NAMED_PATHS)].join(", ");
    if fixtures.len() > MAX_NAMED_PATHS {
        listed.push_str(&format!(" and {} more", fixtures.len() - MAX_NAMED_PATHS));
    }
    Some(format!(
        "ripr: {} changed trybuild fixture file(s) under tests/ui were not analyzed as test \
         oracles: {listed}. trybuild fixtures are compile-time expectations (compiler output or \
         a pass-file run), not assertions ripr reads, so they add no oracle evidence and change \
         no finding; review them with `cargo test`.",
        fixtures.len()
    ))
}

/// The crate directory (relative, `/`-joined, empty for the root crate) owning
/// a `tests/ui/**` fixture path, or `None` when the path is not a fixture
/// file. Exactly one `tests/ui` component pair must appear (else ambiguous, `None`), and the file must
/// sit below `ui` with a fixture extension.
pub(crate) fn fixture_crate_dir(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?;
    if !FIXTURE_EXTENSIONS.contains(&extension) {
        return None;
    }
    let components = path
        .components()
        .map(|component| match component {
            Component::Normal(name) => name.to_str().map(str::to_string),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let mut pairs = components
        .windows(3)
        .enumerate()
        .filter(|(_, window)| window[0] == "tests" && window[1] == "ui")
        .map(|(at, _)| at);
    let at = pairs.next()?;
    // More than one `tests/ui` pair makes the owning crate ambiguous (a
    // fixture tree that itself contains a `tests/ui`); fail closed.
    if pairs.next().is_some() {
        return None;
    }
    // `windows(3)` guarantees a third component, so the file is below `ui`.
    Some(components[..at].join("/"))
}

/// Reads a manifest as a table. Missing, non-regular, oversized or unparseable
/// manifests answer `None`: the disclosure only ever under-names.
fn read_manifest(path: &Path) -> Option<toml::Table> {
    #[cfg(test)]
    MANIFEST_READS.with(|reads| reads.set(reads.get() + 1));
    if crate::analysis::committed_source::committed_bytes_at(path).is_none() {
        let metadata = std::fs::metadata(path).ok()?;
        if !metadata.is_file() || metadata.len() > MAX_MANIFEST_BYTES {
            return None;
        }
    }
    let text = crate::analysis::committed_source::read_text_at(path).ok()?;
    text.parse::<toml::Table>().ok()
}

#[cfg(test)]
thread_local! {
    /// Manifests [`read_manifest`] was asked for on this thread.
    static MANIFEST_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Manifest reads on this thread so far.
#[cfg(test)]
pub(crate) fn manifest_reads() -> usize {
    MANIFEST_READS.with(std::cell::Cell::get)
}

/// Whether the crate at `crate_dir` (relative to `root`) declares `trybuild`
/// in a dependency table, including target-specific tables. An inherited
/// `workspace = true` entry never counts: its identity lives in a workspace
/// manifest that Cargo selects by rules this helper does not model (nearest
/// ancestor, explicit `[package].workspace`), and Cargo ignores a member-level
/// `package` beside it. Failing closed there under-names rather than over-names.
pub(crate) fn manifest_declares_trybuild(root: &Path, crate_dir: &str) -> bool {
    let Some(manifest) = read_manifest(&root.join(crate_dir).join("Cargo.toml")) else {
        return false;
    };
    let in_tables = |table: &toml::Table| {
        DEPENDENCY_TABLES.iter().any(|name| {
            table
                .get(*name)
                .and_then(toml::Value::as_table)
                .is_some_and(|deps| {
                    deps.iter()
                        .any(|(key, value)| is_trybuild_dependency(key, value))
                })
        })
    };
    if in_tables(&manifest) {
        return true;
    }
    manifest
        .get("target")
        .and_then(toml::Value::as_table)
        .is_some_and(|targets| {
            targets
                .values()
                .filter_map(toml::Value::as_table)
                .any(in_tables)
        })
}

/// Whether one dependency entry resolves to the `trybuild` package. An explicit
/// `package` key decides: `foo = { package = "trybuild" }` is trybuild and
/// `trybuild = { package = "other" }` is not. Without `package` the key is the
/// package name. Inherited entries are resolved by the caller.
fn is_trybuild_dependency(key: &str, value: &toml::Value) -> bool {
    let table = value.as_table();
    if table.is_some_and(|table| table.contains_key("workspace")) {
        return false;
    }
    match table.and_then(|table| table.get("package")) {
        Some(package) => package.as_str() == Some("trybuild"),
        None => key == "trybuild",
    }
}

#[cfg(test)]
mod tests;
