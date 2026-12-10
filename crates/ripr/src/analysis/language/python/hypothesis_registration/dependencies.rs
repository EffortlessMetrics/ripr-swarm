//! Scope a registration through ordinary local Python imports. An unreadable
//! dependency, dynamic import or traversal cutoff leaves relevance unresolved.

use super::GeneratedTests;
use crate::analysis::language::python as py;
use rustpython_parser::ast::{Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const MAX_LOCAL_MODULES: usize = 32;

pub(super) fn dependencies(
    file: &Path,
    source: &str,
    statements: &[Stmt],
) -> (BTreeSet<String>, bool) {
    let mut modules = BTreeSet::new();
    let mut blocks = vec![statements];
    while let Some(block) = blocks.pop() {
        for imp in py::owners_tests::collect_imports_from_statements(file, block) {
            let module = if imp.source_module.is_empty() {
                imp.imported
            } else {
                modules.insert(format!("{}.{}", imp.source_module, imp.imported));
                imp.source_module
            };
            // Importing a submodule also executes the parent package initializers.
            for (end, _) in module.match_indices('.') {
                modules.insert(module[..end].to_owned());
            }
            modules.insert(module);
        }
        blocks.extend(block.iter().flat_map(py::admission::nested_blocks));
    }
    let dynamic = rustpython_parser::lexer::lex(source, rustpython_parser::Mode::Module)
        .flatten().any(|(token,_)|matches!(token,rustpython_parser::Tok::Name {name} if matches!(name.as_str(),"__import__"|"import_module"|"exec"|"eval")));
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
    let mut roots = BTreeSet::new();
    for path in paths {
        for module in py::related_tests::owner_module_paths(path) {
            if let Some(root) = module.split('.').next() {
                roots.insert(root.to_owned());
            }
            by_module.entry(module).or_default().push(path);
        }
    }
    let mut cached = BTreeMap::new();
    for registration in registrations {
        let mut pending: Vec<_> = registration.modules.iter().cloned().collect();
        let mut visited = BTreeSet::new();
        'closure: while let Some(module) = pending.pop() {
            let root = module.split('.').next().unwrap_or_default();
            let Some(files) = by_module.get(&module) else {
                // An attribute (from M import x) need not be another module.
                // An unavailable, non-framework import root can hide reach.
                if !roots.contains(root)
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
                    Some(dependencies(file, source.as_ref(), &module.body))
                });
                let Some((names, dynamic)) = facts else {
                    registration.unresolved_import = true;
                    continue;
                };
                registration.unresolved_import |= *dynamic;
                for name in names.iter() {
                    if registration.modules.insert(name.clone()) {
                        pending.push(name.clone());
                    }
                }
            }
        }
    }
}
