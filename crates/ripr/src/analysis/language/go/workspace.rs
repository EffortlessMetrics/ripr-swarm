//! Derive file roles from one bounded observation of the selected root. The
//! analyzer consumes syntax and package names only. It never invokes Go.
use super::{
    GoAdapter,
    binding_project::BindingProject,
    bindings, build_context,
    imports::ProjectFile,
    parser,
    role::{self, FileRoleFact, RoleLimit, SourceInput},
    scope::ScopeFacts,
};
use crate::analysis::{
    cancellation,
    go_package::{self, Input, Ownership, selection::SelectionError},
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const GENERATION: &str = "ripr.go.syntax-role.build-context.bindings.v1";
const MAX_ENTRIES: usize = 50_000;
const MAX_SNAPSHOT_BYTES: usize = 16 * 1024 * 1024;

/// One selected source or its explicit parser limit. The project and source
/// digests identify the exact byte coordinates used by its binding rows.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct FileBindings {
    pub(super) schema_version: u32,
    pub(super) project_revision: String,
    pub(super) source_digest: String,
    pub(super) rows: Vec<bindings::Fact>,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct BindingFile {
    pub(super) role: FileRoleFact,
    pub(super) bindings: Option<Result<FileBindings, parser::Limit>>,
}

type BindingScan = Result<BTreeMap<PathBuf, BindingFile>, SelectionError>;

pub(super) struct Selected<'s> {
    pub(super) roles: BTreeMap<&'s str, FileRoleFact>,
    pub(super) packages: go_package::PackageFacts<'s>,
}

/// Capture selectors on demand using the same file and package selection as
/// the role adapter. Unselected files retain the reason for the limitation.
pub(super) fn inspect(root: &Path, context: Option<&crate::config::GoBuildContext>) -> BindingScan {
    inspect_snapshot(&read_files(root)?, context)
}

pub(super) fn roles(
    root: &Path,
    context: Option<&crate::config::GoBuildContext>,
) -> Result<BTreeMap<PathBuf, FileRoleFact>, SelectionError> {
    let files = read_files(root)?;
    let selected = select(&files, context)?;
    Ok(selected
        .roles
        .into_iter()
        .map(|(path, role)| (PathBuf::from(path), role))
        .collect())
}

pub(super) fn select<'s>(
    files: &'s BTreeMap<String, Vec<u8>>,
    context: Option<&crate::config::GoBuildContext>,
) -> Result<Selected<'s>, SelectionError> {
    let mut population = Sha256::new();
    let mut observations = BTreeMap::new();
    let mut inputs = BTreeMap::new();
    for (path, bytes) in files {
        check_cancelled()?;
        // The package resolver hashes selected sources and module manifests.
        // Bind omitted source variants and workspace selection evidence as well.
        if path.ends_with(".go") || Path::new(path).file_name().is_some_and(|n| n == "go.work") {
            population.update((path.len() as u64).to_be_bytes());
            population.update(path.as_bytes());
            population.update((bytes.len() as u64).to_be_bytes());
            population.update(bytes);
        }
        let input = if path.ends_with(".go") {
            let source = if bytes.len() > parser::MAX_BYTES {
                SourceInput::Truncated
            } else {
                std::str::from_utf8(bytes).map_or(SourceInput::Unavailable, SourceInput::Complete)
            };
            let observation = role::observe(Path::new(path), source, || {
                cancellation::checkpoint_typed().is_err()
            });
            // Apply file participation before resolving package names. Otherwise
            // a Windows-only declaration can invalidate a Linux package.
            let observation = observation.and_then(|header| {
                build_context::select(path, &header, context)
                    .map(|()| header)
                    .map_err(|reason| FileRoleFact::unknown(RoleLimit::Build(reason)))
            });
            let input = match &observation {
                Ok(header) => Input::Source(bytes, Some(header.package_span.clone())),
                Err(_) => Input::File(None),
            };
            observations.insert(path.as_str(), observation);
            input
        } else {
            Input::File(Some(bytes))
        };
        inputs.insert(path.as_str(), input);
    }
    let selection = context
        .map(|selected| selected.identity())
        .unwrap_or_default();
    let generation = format!("{GENERATION}/{selection}/{:x}", population.finalize());
    let packages = go_package::resolve(&inputs, &generation, MAX_ENTRIES, MAX_SNAPSHOT_BYTES)
        .map_err(SelectionError::Snapshot)?;
    let mut roles = BTreeMap::new();
    for (path, observation) in observations {
        check_cancelled()?;
        let fact = match observation {
            Err(fact) => fact,
            Ok(header) => match packages.sources.get(path) {
                Some(source)
                    if matches!(
                        source.ownership,
                        Ownership::Module(_) | Ownership::Synthetic { .. }
                    ) =>
                {
                    role::package_role(Path::new(path), header.package, source.ordinary_package)
                }
                _ => FileRoleFact::unknown(RoleLimit::PackageUnknown),
            },
        };
        roles.insert(path, fact);
    }
    Ok(Selected { roles, packages })
}

fn check_cancelled() -> Result<(), SelectionError> {
    cancellation::checkpoint_typed()
        .map_err(|_cancellation| SelectionError::Io(std::io::ErrorKind::Interrupted))
}

#[cfg(unix)]
fn read_files(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, SelectionError> {
    let limits = go_package::selection::Limits {
        entries: MAX_ENTRIES,
        bytes: MAX_SNAPSHOT_BYTES,
        packages: 0,
    };
    crate::analysis::go_package::selection::inventory::read(
        root,
        limits,
        GENERATION.len(),
        check_cancelled,
    )
}

#[cfg(not(unix))]
fn read_files(_: &Path) -> Result<BTreeMap<String, Vec<u8>>, SelectionError> {
    Err(SelectionError::Io(std::io::ErrorKind::Unsupported))
}

/// Keep the on-demand producer callable by internal Go adapters without
/// requiring a public language ID or running it during ordinary role lookup.
const _: fn(&Path, Option<&crate::config::GoBuildContext>) -> BindingScan = inspect;

pub(super) fn binding_project<'p, 's>(
    packages: &'p go_package::PackageFacts<'s>,
    roles: &BTreeMap<&str, FileRoleFact>,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<BindingProject<'p, 's>, SelectionError> {
    let mut project = BindingProject::new(packages, files);
    let cancelled = || cancellation::checkpoint_typed().is_err();
    for (&path, role) in roles {
        check_cancelled()?;
        // Retain only package declaration coordinates across files. Syntax trees
        // and lexical declarations stay bounded to the current file.
        let scope = files
            .get(path)
            .and_then(|b| std::str::from_utf8(b).ok())
            .filter(|_| role.disposition() == role::FileDisposition::Selected)
            .and_then(|s| ScopeFacts::collect(s, cancelled).ok());
        check_cancelled()?;
        project.observe(path, role, scope.as_ref());
    }
    Ok(project)
}

pub(super) fn inspect_snapshot(
    files: &BTreeMap<String, Vec<u8>>,
    context: Option<&crate::config::GoBuildContext>,
) -> BindingScan {
    let Selected { roles, packages } = select(files, context)?;
    let project = binding_project(&packages, &roles, files)?;
    let cancelled = || cancellation::checkpoint_typed().is_err();
    let mut result = BTreeMap::new();
    for (path, mut role) in roles {
        check_cancelled()?;
        let mut bindings = None;
        if role.disposition() == role::FileDisposition::Selected
            && let Some(file) = packages.sources.get(path)
            && let Ownership::Module(package) = &file.ownership
            && let Some(source) = files.get(path).and_then(|b| std::str::from_utf8(b).ok())
        {
            bindings = Some(parser::bounded_tree(source, cancelled).and_then(|tree| {
                let root = tree.root_node();
                let identity = ProjectFile {
                    file: path,
                    captured_source: source,
                    package,
                    revision: &packages.currentness,
                };
                let imports = GoAdapter::imports_from_tree(
                    path,
                    Some(identity),
                    source,
                    root,
                    |written| project.import_target(package, written),
                    cancelled,
                )?;
                let scopes = ScopeFacts::collect_from_tree(source, root, cancelled)?;
                let rows = super::bindings::collect(
                    source,
                    root,
                    &scopes,
                    |name| project.enclosing(path, package, &imports, name),
                    |file, span| project.other_kind(file, span),
                    cancelled,
                )?;
                Ok(FileBindings {
                    schema_version: super::bindings::SCHEMA_VERSION,
                    project_revision: packages.currentness.clone(),
                    source_digest: imports.identity.source_digest,
                    rows,
                })
            }));
            check_cancelled()?;
        } else if role.disposition() == role::FileDisposition::Selected {
            role = FileRoleFact::unknown(RoleLimit::PackageUnknown);
        }
        result.insert(PathBuf::from(path), BindingFile { role, bindings });
    }
    Ok(result)
}

#[cfg(test)]
#[path = "binding_workspace_tests.rs"]
mod tests;

#[path = "owner_project.rs"]
pub(super) mod owner_project;

#[cfg(test)]
#[path = "owner_tests.rs"]
mod owner_tests;
