//! Inventory declarations for one selected build. Other build variants
//! contribute only spelling collisions, never owners of the selected program.
use super::super::{
    build_context::{self, BuildLimit},
    owners::{self, FileOwners, SCHEMA},
    parser,
    role::{self, FileRoleFact, GoFileRole, RoleLimit, SourceInput},
};
use super::{MAX_ENTRIES, MAX_SNAPSHOT_BYTES, Selected, check_cancelled, read_files, select};
use crate::analysis::{
    cancellation,
    go_package::{self, Input, Ownership, PackageFacts, selection::SelectionError},
};
use crate::config::GoBuildContext;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, Eq, PartialEq)]
pub(in super::super) struct File {
    pub(in super::super) role: FileRoleFact,
    pub(in super::super) owners: Option<Result<FileOwners, parser::Limit>>,
}

#[derive(Debug, Eq, PartialEq)]
pub(in super::super) struct Snapshot {
    pub(in super::super) schema: &'static str,
    pub(in super::super) project_revision: String,
    pub(in super::super) files: BTreeMap<PathBuf, File>,
}

pub(in super::super) fn inspect(
    root: &Path,
    context: Option<&GoBuildContext>,
) -> Result<Snapshot, SelectionError> {
    inspect_snapshot(&read_files(root)?, context)
}

// On-demand internal adapter entry point, independent of public routing.
const _: fn(&Path, Option<&GoBuildContext>) -> Result<Snapshot, SelectionError> = inspect;

fn cancelled() -> bool {
    cancellation::checkpoint_typed().is_err()
}

/// Resolve intact package headers of damaged production files separately. A
/// conflict here may withhold recovery, never erase intact files' ownership or
/// make a damaged source eligible for the binding producer.
fn recover<'s>(
    files: &'s BTreeMap<String, Vec<u8>>,
    selected: &Selected<'s>,
    context: Option<&GoBuildContext>,
) -> Result<Option<PackageFacts<'s>>, SelectionError> {
    let mut inputs = BTreeMap::new();
    for (&path, role) in &selected.roles {
        if role.limitation != Some(RoleLimit::InvalidSyntax)
            || role.role != GoFileRole::Unknown
            || path.ends_with("_test.go")
        {
            continue;
        }
        check_cancelled()?;
        let bytes = &files[path];
        if let Ok(source) = std::str::from_utf8(bytes)
            && let Ok(header) =
                role::observe_header(Path::new(path), SourceInput::Complete(source), cancelled)
            && build_context::select(path, &header, context).is_ok()
        {
            inputs.insert(path, Input::Source(bytes, Some(header.package_span)));
        }
    }
    if inputs.is_empty() {
        return Ok(None);
    }
    for &path in selected.packages.modules.keys() {
        inputs.insert(path, Input::File(Some(&files[path])));
    }
    for (&path, file) in &selected.packages.sources {
        inputs.insert(path, Input::Source(&files[path], file.name_span.clone()));
    }
    go_package::resolve(&inputs, SCHEMA, MAX_ENTRIES, MAX_SNAPSHOT_BYTES)
        .map(Some)
        .map_err(SelectionError::Snapshot)
}

#[derive(Default)]
struct Group<'s> {
    sources: Vec<(&'s str, &'s str)>,
    variants: Vec<&'s str>,
}

fn group_key<'s>(path: &'s str, name: &'s str) -> (&'s str, &'s str) {
    (path.rsplit_once('/').map_or("", |(dir, _)| dir), name)
}

pub(in super::super) fn inspect_snapshot(
    files: &BTreeMap<String, Vec<u8>>,
    context: Option<&GoBuildContext>,
) -> Result<Snapshot, SelectionError> {
    let selected = select(files, context)?;
    let recovered = recover(files, &selected, context)?;
    let Selected { roles, packages } = selected;
    let mut result = BTreeMap::new();
    let mut prefixes = BTreeMap::new();
    let mut groups = BTreeMap::<Arc<str>, Group>::new();
    let mut variants = Vec::new();
    let mut prefix_budget = MAX_SNAPSHOT_BYTES;
    for (path, mut role) in roles {
        check_cancelled()?;
        let source = std::str::from_utf8(&files[path]).ok();
        let file = packages
            .sources
            .get(path)
            .or_else(|| recovered.as_ref()?.sources.get(path));
        if let (Some(Ownership::Module(id)), Some(source)) = (file.map(|f| &f.ownership), source)
            && (role.role == GoFileRole::Production
                || role.limitation == Some(RoleLimit::InvalidSyntax))
        {
            let key = group_key(path, id.name);
            let prefix = match prefixes.entry(key) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    // A single long module path can occur in many packages.
                    // Share one prefix per package and bound their total bytes.
                    let import = id.directory.map_or_else(
                        || id.module.to_owned(),
                        |dir| format!("{}/{dir}", id.module),
                    );
                    let prefix = format!("go:{import}::{}", id.name);
                    prefix_budget = prefix_budget
                        .checked_sub(prefix.len())
                        .ok_or(SelectionError::DiscoveryLimit)?;
                    entry.insert(Arc::<str>::from(prefix))
                }
            };
            // A package in a module subdirectory and the root of another
            // module can have the same import path. Count @file collisions
            // across the rendered namespace, without merging package facts.
            groups
                .entry(prefix.clone())
                .or_default()
                .sources
                .push((path, source));
        } else if role.role == GoFileRole::Production {
            role = FileRoleFact::unknown(RoleLimit::PackageUnknown);
        } else if matches!(
            role.limitation,
            Some(RoleLimit::Build(
                BuildLimit::Excluded | BuildLimit::Unresolved
            ))
        ) && !path.ends_with("_test.go")
            && let Some(source) = source
        {
            variants.push((path, source));
        }
        result.insert(PathBuf::from(path), File { role, owners: None });
    }
    // Only the package clause and owner paths of a variant affect @file.
    // Never merge excluded package names into the selected package resolver.
    for (path, source) in variants {
        check_cancelled()?;
        if let Ok(Some(header)) = parser::file_header(source, &cancelled)
            && let Some(prefix) = prefixes.get(&group_key(path, header.package))
            && let Some(group) = groups.get_mut(prefix)
        {
            group.variants.push(source);
        }
    }
    for (prefix, group) in groups {
        project(prefix, group, &mut result)?;
    }
    check_cancelled()?;
    Ok(Snapshot {
        schema: SCHEMA,
        project_revision: packages.currentness,
        files: result,
    })
}

fn project(
    prefix: Arc<str>,
    group: Group<'_>,
    files: &mut BTreeMap<PathBuf, File>,
) -> Result<(), SelectionError> {
    let mut names = BTreeMap::new();
    let mut selected = Vec::new();
    let mut incomplete = false;
    for (path, source) in group
        .sources
        .into_iter()
        .map(|(path, source)| (Some(path), source))
        .chain(group.variants.into_iter().map(|source| (None, source)))
    {
        check_cancelled()?;
        let owners = owners::collect(source, prefix.clone(), cancelled);
        if let Ok(facts) = &owners {
            for row in &facts.rows {
                names
                    .entry(row.id.path.clone())
                    .and_modify(|repeated| *repeated = true)
                    .or_insert(false);
            }
        } else {
            // Missing names could make a repeated path look unique.
            incomplete = true;
        }
        if let Some(path) = path {
            selected.push((path, owners));
        }
    }
    for (path, mut owners) in selected {
        check_cancelled()?;
        if let Ok(facts) = &mut owners {
            if incomplete {
                owners = Err(parser::Limit::Regions);
            } else {
                let file = Arc::<str>::from(path);
                for row in &mut facts.rows {
                    if names.get(&row.id.path) == Some(&true) {
                        row.id.file = Some(file.clone());
                    }
                }
            }
        }
        if let Some(file) = files.get_mut(Path::new(path)) {
            file.owners = Some(owners);
        }
    }
    Ok(())
}
