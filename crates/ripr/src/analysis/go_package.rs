//! Syntax-first Go package identity within one selected repository snapshot.
//!
//! The caller supplies its selected-root file inventory, including unreadable
//! manifest entries and parser-admitted sources. Package-name
//! spans come from the caller's Go parser. Nothing here opens paths or invokes Go.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "staged internal contract; only selection::declares_project_graph has a production caller, #6540 and #6352/#6358 supply the rest"
    )
)]

use std::collections::BTreeMap;
use std::ops::Range;

use sha2::{Digest, Sha256};

mod manifest;
pub(crate) mod selection;
pub use manifest::{ModuleDeclaration, ModuleLimitation};

/// An entry in the selected repository snapshot.
#[non_exhaustive]
pub enum Input<'a> {
    /// File in the inventory. Only go.mod bytes are consumed. An unavailable
    /// go.mod still establishes a boundary; other files need no content.
    File(Option<&'a [u8]>),
    /// Source bytes and the parser's half-open UTF-8 package-identifier byte span.
    Source(&'a [u8], Option<Range<usize>>),
}

/// Portable identity. None for the directory means the module root.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct PackageId<'a> {
    /// Declared module path.
    pub module: &'a str,
    /// Directory relative to this module.
    pub directory: Option<&'a str>,
    /// Declared package name, including the external test suffix when present.
    pub name: &'a str,
}

/// Syntax ownership for an admitted source.
#[derive(Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Ownership<'a> {
    /// Exact owner under the nearest selected manifest.
    Module(PackageId<'a>),
    /// Module-less source, scoped synthetically to its selected-root-relative directory.
    Synthetic {
        /// Repository-relative directory, empty for the root.
        directory: &'a str,
        /// Parser-derived package name.
        name: &'a str,
    },
    /// The nearest module cannot establish its identity.
    LimitedModule(ModuleLimitation),
    /// Multiple manifests declare the same portable module path.
    DuplicateModule,
    /// The module-relative directory is outside the supported portable path grammar.
    UnsupportedPackageDirectory,
    /// The source has no usable parser-backed package identifier.
    MissingDeclaration,
    /// Incompatible package names occupy the same selected directory.
    ConflictingDeclarations,
}

/// A source location and its local ownership.
#[derive(Debug, Eq, PartialEq)]
pub struct SourceFact<'a> {
    /// Selected-root-relative manifest location, including limited manifests.
    pub manifest: Option<&'a str>,
    /// The original identifier byte range if usable.
    pub name_span: Option<Range<usize>>,
    /// An admitted non-test file establishes this ordinary package name in
    /// the same directory. A directory containing only test files or a row
    /// with limited ownership has no established ordinary package name.
    pub ordinary_package: Option<&'a str>,
    /// Package identity or its limitation.
    pub ownership: Ownership<'a>,
}

/// Deterministically ordered facts. Paths are concrete selected-root-relative locations.
#[derive(Debug, Eq, PartialEq)]
pub struct PackageFacts<'a> {
    /// SHA-256 of the schemas, parser generation, selected paths and bytes,
    /// availability, spans and unselected file count.
    pub currentness: String,
    /// Inventory entries outside this producer’s module/source selection.
    pub unselected_files: usize,
    /// Every discovered manifest keyed by file path, including malformed ones.
    pub modules: BTreeMap<&'a str, Result<ModuleDeclaration<'a>, ModuleLimitation>>,
    /// Every supplied source keyed by file path.
    pub sources: BTreeMap<&'a str, SourceFact<'a>>,
}

/// Snapshot-level refusals. No partial authoritative package map is returned.
#[derive(Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum SnapshotError {
    /// All entries were omitted because the total file or byte budget was exceeded.
    OverBudget {
        /// Number of entries omitted.
        omitted: usize,
    },
    /// An input is not a canonical relative path of the expected kind.
    InvalidPath,
    /// The parser generation is required for currentness.
    MissingParserGeneration,
}

/// Resolve an already selected snapshot. Both budgets are inclusive. The byte
/// limit covers every path, all selected file bytes and the parser generation. Filtering
/// a manifest inventory to meet a budget would allow false ancestor ownership.
pub fn resolve<'a>(
    inputs: &BTreeMap<&'a str, Input<'a>>,
    parser_generation: &str,
    max_files: usize,
    max_bytes: usize,
) -> Result<PackageFacts<'a>, SnapshotError> {
    if parser_generation.is_empty() {
        return Err(SnapshotError::MissingParserGeneration);
    }
    let over_budget = SnapshotError::OverBudget {
        omitted: inputs.len(),
    };
    if inputs.len() > max_files || parser_generation.len() > max_bytes {
        return Err(over_budget);
    }
    let mut remaining = max_bytes - parser_generation.len();
    let mut digest = Sha256::new();
    digest.update(b"ripr.go-package.v1\0");
    hash_field(
        &mut digest,
        crate::domain::PROJECT_FACTS_SCHEMA_VERSION.as_bytes(),
    );
    hash_field(&mut digest, parser_generation.as_bytes());
    let mut modules = BTreeMap::new();
    let mut counts = BTreeMap::new();
    let mut declarations = BTreeMap::new();
    let mut names = BTreeMap::<&str, BTreeMap<&str, bool>>::new();
    for (&path, input) in inputs {
        let Some(left) = remaining.checked_sub(path.len()) else {
            return Err(over_budget);
        };
        remaining = left;
        if path.len() > 4096
            || path.contains([':', '\\'])
            || path.chars().any(char::is_control)
            || path.split('/').any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(SnapshotError::InvalidPath);
        }
        let bytes = match input {
            Input::File(content) if filename(path) == "go.mod" => content.unwrap_or_default(),
            Input::File(_) => continue,
            Input::Source(bytes, _) => *bytes,
        };
        let Some(left) = remaining.checked_sub(bytes.len()) else {
            return Err(over_budget);
        };
        remaining = left;
        hash_field(&mut digest, path.as_bytes());
        hash_field(&mut digest, bytes);
        match input {
            Input::File(content) => {
                digest.update([u8::from(content.is_some())]);
                let result = content
                    .ok_or(ModuleLimitation::Unreadable)
                    .and_then(manifest::parse);
                if let Ok(module) = &result {
                    *counts.entry(module.path).or_insert(0usize) += 1;
                }
                modules.insert(path, result);
            }
            Input::Source(_, span) if path.ends_with(".go") => {
                digest.update([2, u8::from(span.is_some())]);
                if let Some(range) = span {
                    digest.update((range.start as u64).to_be_bytes());
                    digest.update((range.end as u64).to_be_bytes());
                }
                let decl = parsed_name(bytes, span.as_ref());
                if let Some((name, _)) = &decl {
                    let test_only = names
                        .entry(parent(path))
                        .or_default()
                        .entry(name)
                        .or_insert(true);
                    *test_only &= path.ends_with("_test.go");
                }
                declarations.insert(path, decl);
            }
            _ => return Err(SnapshotError::InvalidPath),
        }
    }

    let contexts: BTreeMap<_, _> = names
        .into_iter()
        .map(|(dir, names)| (dir, directory_names(&names)))
        .collect();
    let boundaries: BTreeMap<_, _> = modules
        .iter()
        .map(|(&path, m)| (parent(path), (path, m)))
        .collect();
    let mut sources = BTreeMap::new();
    for (path, decl) in declarations {
        let directory = parent(path);
        let boundary = std::iter::successors(Some(directory), |dir| {
            (!dir.is_empty()).then(|| parent(dir))
        })
        .find_map(|dir| {
            boundaries
                .get(dir)
                .map(|&(file, module)| (dir, file, module))
        });
        let context = contexts.get(directory);
        let ownership = match (&decl, boundary) {
            (None, _) => Ownership::MissingDeclaration,
            _ if matches!(context, Some(DirectoryNames::Conflict)) => {
                Ownership::ConflictingDeclarations
            }
            (Some((name, _)), None) => Ownership::Synthetic { directory, name },
            (_, Some((_, _, Err(problem)))) => Ownership::LimitedModule(*problem),
            (Some((name, _)), Some((root, _, Ok(module)))) => {
                if counts.get(module.path) != Some(&1) {
                    Ownership::DuplicateModule
                } else {
                    let relative = directory
                        .strip_prefix(root)
                        .unwrap_or(directory)
                        .trim_start_matches('/');
                    if !relative.is_empty() && !manifest::portable_path(relative) {
                        Ownership::UnsupportedPackageDirectory
                    } else {
                        Ownership::Module(PackageId {
                            module: module.path,
                            directory: (!relative.is_empty()).then_some(relative),
                            name,
                        })
                    }
                }
            }
        };
        let ordinary_package = match (&ownership, context) {
            (
                Ownership::Module(_) | Ownership::Synthetic { .. },
                Some(DirectoryNames::Consistent(name)),
            ) => *name,
            _ => None,
        };
        sources.insert(
            path,
            SourceFact {
                manifest: boundary.map(|(_, path, _)| path),
                name_span: decl.map(|(_, range)| range),
                ordinary_package,
                ownership,
            },
        );
    }
    let unselected_files = inputs.len() - modules.len() - sources.len();
    digest.update((unselected_files as u64).to_be_bytes());
    Ok(PackageFacts {
        unselected_files,
        currentness: format!("sha256:{:x}", digest.finalize()),
        modules,
        sources,
    })
}

fn hash_field(digest: &mut Sha256, bytes: &[u8]) {
    digest.update((bytes.len() as u64).to_be_bytes());
    digest.update(bytes);
}

fn filename(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn parsed_name<'a>(
    bytes: &'a [u8],
    span: Option<&Range<usize>>,
) -> Option<(&'a str, Range<usize>)> {
    let range = span?;
    let name = std::str::from_utf8(bytes.get(range.clone())?).ok()?;
    // The parser owns Go identifier syntax. Reject accidental blank, numeric,
    // or multi-token spans at the snapshot boundary.
    let mut chars = name.chars();
    let first = chars.next()?;
    (name != "_"
        && (first == '_' || first.is_alphabetic())
        && chars.all(|c| c == '_' || c.is_alphanumeric()))
    .then(|| (name, range.clone()))
}

enum DirectoryNames<'a> {
    Conflict,
    Consistent(Option<&'a str>),
}

fn directory_names<'a>(names: &BTreeMap<&'a str, bool>) -> DirectoryNames<'a> {
    // Only the optional external <base>_test name may differ, and only in
    // test files. An ordinary package may itself end in "_test".
    let mut iter = names.iter();
    match (iter.next(), iter.next(), iter.next()) {
        (Some((&base, &test_only)), None, None) => {
            DirectoryNames::Consistent((!test_only).then_some(base))
        }
        (Some((&base, &test_only)), Some((&external, true)), None)
            if external.strip_suffix("_test") == Some(base) =>
        {
            DirectoryNames::Consistent((!test_only).then_some(base))
        }
        _ => DirectoryNames::Conflict,
    }
}

#[cfg(test)]
mod tests;
