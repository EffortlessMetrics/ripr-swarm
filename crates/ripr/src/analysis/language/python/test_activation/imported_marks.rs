//! A decorator imported from a project module may control collection
//! (#17963). Only follow a direct import and a single stable binding.
//! The workspace cannot prove the runner's import path, so this can only
//! withhold credit. It never establishes that the test cannot run.

use super::super::module_constants::module_stable_names;
use super::super::owners_tests::collect_imports_from_statements;
use super::super::source_facts::parse_module_result;
use super::super::source_utils::SourceText;
use super::{DeclarationSite, PythonActivationControl, PythonImport, PythonTest, mark_aliases};
use rayon::prelude::*;
use rustpython_parser::ast::{Expr, Mod, Stmt};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub(in super::super) fn apply_imported_marks(
    tests: &mut [PythonTest],
    sources: &HashMap<PathBuf, String>,
) {
    // Most files have no candidate decorator. Parse each participating
    // consumer and provider at most once per role, across the entire suite,
    // and each role's files on every core.
    let consumers: HashSet<&Path> = tests
        .iter()
        .filter(|test| test.decorators.iter().any(|name| may_import(test, name)))
        .map(|test| test.file.as_path())
        .collect();
    let consumers: HashMap<PathBuf, Vec<PythonImport>> = consumers
        .into_par_iter()
        .map(|file| (file.to_path_buf(), stable_imports(file, sources)))
        .collect();
    let imported = |test: &PythonTest, decorator: &str| {
        if !may_import(test, decorator) {
            return None;
        }
        let imports = consumers.get(&test.file)?;
        let import = imports.iter().find(|i| i.alias == decorator)?;
        Some((
            import,
            provider(&test.file, &import.source_module, sources)?,
        ))
    };
    let providers: HashSet<&Path> = tests
        .iter()
        .flat_map(|test| test.decorators.iter().map(move |name| (test, name)))
        .filter_map(|(test, name)| Some(imported(test, name)?.1))
        .collect();
    let providers: HashMap<&Path, HashMap<String, Export>> = providers
        .into_par_iter()
        .map(|path| (path, exported_controls(path, &sources[path])))
        .collect();
    for test in tests {
        for decorator in &test.decorators {
            let Some((import, path)) = imported(test, decorator) else {
                continue;
            };
            let Some(controls) = providers.get(path) else {
                continue;
            };
            let Some(control) = controls.get(&import.imported) else {
                continue;
            };
            let name = match control {
                Export::Mark(name) => name.as_str(),
                Export::Replacement
                    if test.decorators.len() == 1 && test.name == test.qualified_name =>
                {
                    "decorator returning a no-op function"
                }
                Export::Replacement => continue,
            };
            test.activation_controls.push(PythonActivationControl {
                name: format!("imported {name} from {}", import.source_module),
                site: DeclarationSite::Function,
                detail: None,
            });
            break;
        }
    }
}

/// Whether the decorator is spelled like an import from a module that is not
/// the runner's own.
fn may_import(test: &PythonTest, decorator: &str) -> bool {
    test.imports.iter().any(|i| {
        i.alias == decorator
            && !i.source_module.is_empty()
            && !matches!(i.source_module.as_str(), "pytest" | "unittest")
    })
}

fn stable_imports(path: &Path, sources: &HashMap<PathBuf, String>) -> Vec<PythonImport> {
    let Some(source) = sources.get(path) else {
        return Vec::new();
    };
    let Ok(Mod::Module(module)) = parse_module_result(path, source) else {
        return Vec::new();
    };
    let names = module_stable_names(&SourceText::new(source), &module.body);
    collect_imports_from_statements(path, &module.body)
        .into_iter()
        .filter(|i| !i.source_module.is_empty() && names.holds(&i.alias))
        .collect()
}

fn provider<'a>(
    file: &Path,
    module: &str,
    sources: &'a HashMap<PathBuf, String>,
) -> Option<&'a Path> {
    let stem = PathBuf::from(module.replace('.', "/"));
    let mut candidates = vec![stem.clone(), Path::new("src").join(&stem)];
    if !module.contains('.')
        && let Some(dir) = file
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty() && *dir != Path::new("src"))
    {
        candidates.push(dir.join(&stem));
    }
    let mut found = candidates
        .iter()
        .flat_map(|path| [path.with_extension("py"), path.join("__init__.py")])
        .filter_map(|path| sources.get_key_value(&path).map(|(file, _)| file.as_path()));
    let path = found.next()?;
    (path != file && found.next().is_none()).then_some(path)
}

enum Export {
    Mark(String),
    Replacement,
}

fn exported_controls(path: &Path, source: &str) -> HashMap<String, Export> {
    let mut controls = HashMap::new();
    if !source.contains("skip") && !source.contains("xfail") && !source.contains("return") {
        return controls;
    }
    let Ok(Mod::Module(module)) = parse_module_result(path, source) else {
        return controls;
    };
    let names = module_stable_names(&SourceText::new(source), &module.body);
    for statement in &module.body {
        if let Stmt::FunctionDef(function) = statement
            && super::returns_inert_stub(function)
            && names.holds(function.name.as_str())
        {
            controls.insert(function.name.to_string(), Export::Replacement);
        }
    }
    if !source.contains("skip") && !source.contains("xfail") {
        return controls;
    }
    let imports = collect_imports_from_statements(path, &module.body);
    let runner = |root: &str| {
        names.holds(root)
            && imports.iter().any(|i| {
                i.alias == root
                    && ((i.source_module.is_empty() && i.imported == "pytest")
                        || (i.source_module == "pytest" && i.imported == "mark")
                        || i.source_module == "pytest.mark")
            })
    };
    let marked = mark_aliases(&module.body, &imports);
    if marked.is_empty() {
        return controls;
    }
    let stable = module
        .body
        .iter()
        .filter_map(|stmt| {
            let Stmt::Assign(assign) = stmt else {
                return None;
            };
            let [Expr::Name(target)] = assign.targets.as_slice() else {
                return None;
            };
            let name = super::expr_full_name(&assign.value)?;
            runner(name.split('.').next()?).then_some(target.id.as_str())
        })
        .collect::<HashSet<_>>();
    for (name, control) in marked {
        if stable.contains(name.as_str())
            && names.holds(&name)
            && control.starts_with("pytest.mark.")
        {
            controls.insert(name, Export::Mark(control));
        }
    }
    controls
}

#[cfg(test)]
mod tests;
