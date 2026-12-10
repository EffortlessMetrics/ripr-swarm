//! Scope a registration through ordinary local Python imports. An unreadable
//! dependency, dynamic import or traversal cutoff leaves relevance unresolved.

use super::GeneratedTests;
use crate::analysis::language::python as py;
use rustpython_parser::ast::{Expr, Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const MAX_LOCAL_MODULES: usize = 32;
const BUILTIN_LOADERS: &[&str] = &["__import__", "exec", "eval"];
const IMPORTLIB_LOADERS: &[&str] = &["import_module"];

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub(super) enum ModuleReference {
    Possible,
    Required,
}

pub(super) fn dependencies(
    file: &Path,
    statements: &[Stmt],
) -> (BTreeMap<String, ModuleReference>, bool) {
    let mut modules = BTreeMap::new();
    let mut dynamic_names =
        BTreeSet::from_iter(BUILTIN_LOADERS.iter().map(|name| (*name).to_owned()));
    let mut blocks = vec![statements];
    while let Some(block) = blocks.pop() {
        for imp in py::owners_tests::collect_imports_from_statements(file, block) {
            if imp.source_module.is_empty() {
                let members = match imp.imported.as_str() {
                    "importlib" => IMPORTLIB_LOADERS,
                    "builtins" => BUILTIN_LOADERS,
                    _ => &[],
                };
                dynamic_names.extend(members.iter().map(|name| format!("{}.{name}", imp.alias)));
            } else if (imp.source_module == "importlib"
                && IMPORTLIB_LOADERS.contains(&imp.imported.as_str()))
                || (imp.source_module == "builtins"
                    && BUILTIN_LOADERS.contains(&imp.imported.as_str()))
            {
                dynamic_names.insert(imp.alias.clone());
            }
            let module = if imp.source_module.is_empty() {
                imp.imported
            } else {
                // A from-import can name an attribute rather than a submodule.
                modules
                    .entry(format!("{}.{}", imp.source_module, imp.imported))
                    .or_insert(ModuleReference::Possible);
                imp.source_module
            };
            // Importing a submodule also executes explicit package initializers.
            for (end, _) in module.match_indices('.') {
                modules
                    .entry(module[..end].to_owned())
                    .or_insert(ModuleReference::Possible);
            }
            modules.insert(module, ModuleReference::Required);
        }
        blocks.extend(block.iter().flat_map(py::admission::nested_blocks));
    }
    let is_loader =
        |expr: &Expr| super::dotted_name(expr).is_some_and(|name| dynamic_names.contains(&name));
    let mut dynamic = false;
    py::module_constants::visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::Call(call) = expr {
            dynamic |= is_loader(&call.func);
        }
    });
    // An escaped loader can be invoked later through a locally assigned alias.
    py::module_constants::visit_statements(statements, &mut |stmt| {
        if let Stmt::Assign(assign) = stmt {
            dynamic |= is_loader(&assign.value);
        }
    });
    (modules, dynamic)
}

pub(in crate::analysis::language::python) fn expand<'a, S: AsRef<str>>(
    registrations: &mut [GeneratedTests],
    paths: impl Iterator<Item = &'a Path>,
    source_of: impl Fn(&Path) -> Option<S>,
) {
    if registrations.is_empty() {
        return;
    }
    let mut by_module = BTreeMap::<String, Vec<&Path>>::new();
    let mut namespace_packages = BTreeSet::new();
    for path in paths {
        for module in py::related_tests::owner_module_paths(path) {
            for (end, _) in module.match_indices('.') {
                namespace_packages.insert(module[..end].to_owned());
            }
            by_module.entry(module).or_default().push(path);
        }
    }
    let mut cached = BTreeMap::new();
    for registration in registrations {
        let mut pending: Vec<_> = registration.modules.clone().into_iter().collect();
        let mut visited = BTreeSet::new();
        'closure: while let Some((module, reference)) = pending.pop() {
            let root = module.split('.').next().unwrap_or_default();
            let Some(files) = by_module.get(&module) else {
                if reference == ModuleReference::Required
                    && !namespace_packages.contains(&module)
                    && !matches!(root, "hypothesis" | "pytest")
                    && !py::fixtures::is_stdlib_module(root)
                {
                    registration.unresolved_import = true;
                }
                continue;
            };
            for &file in files {
                if !visited.insert(file) {
                    continue;
                }
                if visited.len() > MAX_LOCAL_MODULES {
                    registration.unresolved_import = true;
                    break 'closure;
                }
                let facts = cached.entry(file).or_insert_with(|| {
                    let source = source_of(file)?;
                    let Mod::Module(module) =
                        py::source_facts::parse_module_result(file, source.as_ref()).ok()?
                    else {
                        return None;
                    };
                    Some(dependencies(file, &module.body))
                });
                let Some((names, dynamic)) = facts.as_ref() else {
                    registration.unresolved_import = true;
                    continue;
                };
                registration.unresolved_import |= *dynamic;
                for (name, reference) in names {
                    let recorded = registration.modules.get(name);
                    if recorded.is_none_or(|previous| reference > previous) {
                        registration.modules.insert(name.clone(), *reference);
                        pending.push((name.clone(), *reference));
                    }
                }
            }
        }
    }
}
