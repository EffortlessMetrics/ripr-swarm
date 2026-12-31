//! A module-level edit whose module a test uses without a relation (#20580).
//!
//! `TAG = PREFIX + SEP` in `src/spec.py` runs when a test imports the module,
//! and a test usually takes its names from the package that re-exports them
//! (`from src import TAG`). The module owner related only to tests that import
//! the module itself and share its file stem or name, so such an edit read as
//! one no test references. A test that uses a name of the module makes it
//! unresolved instead: the import runs the changed line, and which value the
//! test reads is not followed.
//!
//! The use is read fail-closed: the test body names a local its file binds by
//! importing the module, a name from the module, or a name from a package
//! `__init__.py` that takes it from the module (`from .spec import TAG`, a
//! star import of a public top-level name, up to [`MAX_REEXPORT_HOPS`]
//! packages). A name the initializer binds twice, a local the test shadows and
//! a test that never runs do not count. It never relates the test, so it
//! grants no reach and no oracle.

use super::super::module_callees::own_scope_binds;
use super::super::related_tests::{
    contains_member_reference, contains_name_reference, import_module_may_be_owners,
    import_source_module_matches_owner, owner_module_paths, star_export_submodule_receivers,
    submodule_receivers, test_binds_local,
};
use super::super::source_facts::parse_module_result;
use super::super::test_activation::never_runs;
use super::super::{PythonImport, PythonOwner, PythonTest};
use super::PythonStaticLimit;
use crate::domain::StaticLimitKind;
use rustpython_parser::ast::Mod;
use std::path::Path;

/// Most package initializers followed from the module, as `reexports.rs`.
const MAX_REEXPORT_HOPS: usize = 3;

/// The evidence prefix of this limit.
const EVIDENCE: &str =
    "static_limit missing_import_graph: module-level statement run at import time";

/// A package that hands out names of the changed module.
struct Package {
    paths: Vec<String>,
    names: Exports,
}

enum Exports {
    /// The changed module itself: every top-level name.
    Module,
    /// The names an initializer imports, as the initializer binds them.
    Names(Vec<String>),
}

pub(in crate::analysis::language::python) fn is_module_import_use_limit(
    limit: &PythonStaticLimit,
) -> bool {
    limit.kind == StaticLimitKind::MissingImportGraph
        && limit
            .evidence
            .strip_prefix(EVIDENCE)
            .is_some_and(|rest| !rest.is_empty())
}

/// The limit for a module owner no test relates to, when a test uses a name
/// of the module. `source` is the module's text.
pub(in crate::analysis::language::python) fn module_import_use_limit(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    source: Option<&str>,
    all_tests: &[PythonTest],
) -> Option<PythonStaticLimit> {
    if !owner.is_module_owner() {
        return None;
    }
    let packages = packages(owner, owners, source);
    let (test, name) = all_tests.iter().find_map(|test| {
        if never_runs(test).is_some() {
            return None;
        }
        test.imports
            .iter()
            .find_map(|import| used_name(test, import, owner, &packages))
            .map(|name| (test, name))
    })?;
    let location = format!(
        "{}:{}",
        test.file.display().to_string().replace('\\', "/"),
        test.line
    );
    Some(PythonStaticLimit {
        kind: StaticLimitKind::MissingImportGraph,
        evidence: format!(
            "{EVIDENCE}; `{}` ({location}) uses `{name}` from this module",
            test.name
        ),
        missing: format!(
            "Static limit `missing_import_graph`: the changed line is a module-level statement that runs when a test imports the module, and `{}` ({location}) uses `{name}` from it; the preview adapter does not follow top-level values into their use sites, so it does not grade this edit as a gap.",
            test.name
        ),
    })
}

/// The name of the module the test body uses through `import`.
fn used_name(
    test: &PythonTest,
    import: &PythonImport,
    owner: &PythonOwner,
    packages: &[Package],
) -> Option<String> {
    let body = test.body_text.as_str();
    let uses_local =
        |local: &str| contains_name_reference(body, local) && !test_binds_local(test, local);
    if import.source_module.is_empty() || import.imported != "*" {
        // `from src.spec import TAG`, `from src import spec`, `import src.spec`.
        let direct = import_source_module_matches_owner(import, owner, &test.file)
            && uses_local(&import.alias);
        if direct {
            return Some(import.imported.clone());
        }
        let root = import.alias.split('.').next().unwrap_or_default();
        if let Some(receiver) = submodule_receivers(import, owner, &test.file)
            .into_iter()
            .chain(star_export_submodule_receivers(import, owner, test))
            .find(|receiver| body.contains(receiver.as_str()) && uses_local(root))
        {
            return Some(receiver);
        }
    }
    packages.iter().find_map(|package| {
        let Exports::Names(names) = &package.names else {
            return None;
        };
        if !import_module_may_be_owners(import, owner, &test.file) {
            return None;
        }
        if package.paths.contains(&import.source_module) {
            return names
                .iter()
                .find(|name| {
                    (import.imported == **name && uses_local(&import.alias))
                        || (import.imported == "*" && !name.starts_with('_') && uses_local(name))
                })
                .cloned();
        }
        // `import src` then `src.TAG`, or `from proj import src`.
        let module = if import.source_module.is_empty() {
            import.imported.clone()
        } else {
            format!("{}.{}", import.source_module, import.imported)
        };
        if !package.paths.contains(&module) {
            return None;
        }
        let root = import.alias.split('.').next().unwrap_or_default();
        names
            .iter()
            .find(|name| {
                contains_member_reference(body, &import.alias, name)
                    && !test_binds_local(test, root)
            })
            .cloned()
    })
}

/// The package initializers that hand out names of the module, nearest first.
fn packages(owner: &PythonOwner, owners: &[PythonOwner], source: Option<&str>) -> Vec<Package> {
    let initializers: Vec<&PythonOwner> = owners
        .iter()
        .filter(|other| {
            other.is_module_owner()
                && other.file != owner.file
                && other.file.file_name().and_then(|name| name.to_str()) == Some("__init__.py")
        })
        .collect();
    let mut found = vec![Package {
        paths: owner_module_paths(&owner.file),
        names: Exports::Module,
    }];
    let mut visited: Vec<&Path> = Vec::new();
    let mut from = 0;
    for _ in 0..MAX_REEXPORT_HOPS {
        let until = found.len();
        for initializer in &initializers {
            if visited.contains(&initializer.file.as_path()) {
                continue;
            }
            let names = reexported_names(initializer, &found[from..until], source);
            if !names.is_empty() {
                visited.push(&initializer.file);
                found.push(Package {
                    paths: owner_module_paths(&initializer.file),
                    names: Exports::Names(names),
                });
            }
        }
        if found.len() == until {
            break;
        }
        from = until;
    }
    found
}

/// The names `initializer` binds, once, to a name of one of `sources`.
fn reexported_names(
    initializer: &PythonOwner,
    sources: &[Package],
    module_source: Option<&str>,
) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for import in &initializer.imports {
        let Some(package) = sources
            .iter()
            .find(|package| package.paths.contains(&import.source_module))
        else {
            continue;
        };
        match (&package.names, import.imported.as_str()) {
            (Exports::Module, "*") => {
                names.extend(module_source.map(star_names).unwrap_or_default());
            }
            (Exports::Names(taken), "*") => {
                names.extend(taken.iter().filter(|name| !name.starts_with('_')).cloned());
            }
            (Exports::Module, _) => names.push(import.alias.clone()),
            (Exports::Names(taken), imported) => {
                if taken.iter().any(|name| name == imported) {
                    names.push(import.alias.clone());
                }
            }
        }
    }
    names.sort();
    names.dedup();
    names.retain(|name| {
        initializer
            .imports
            .iter()
            .filter(|import| import.alias == *name && import.imported != "*")
            .count()
            <= 1
    });
    names
}

/// The public names the module's own statements bind, which a star import
/// takes. A module that declares `__all__` lends only the names it spells in
/// a string literal.
fn star_names(source: &str) -> Vec<String> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<star-export>"), source) else {
        return Vec::new();
    };
    let declares_all = own_scope_binds(&module.body, "__all__");
    let mut names = Vec::new();
    super::super::module_callees::own_scope_bindings(&module.body, &mut |name| {
        let listed = !declares_all
            || ['"', '\'']
                .iter()
                .any(|quote| source.contains(&format!("{quote}{name}{quote}")));
        if listed && !name.starts_with('_') {
            names.push(name.to_string());
        }
    });
    names
}

#[cfg(test)]
mod tests;
