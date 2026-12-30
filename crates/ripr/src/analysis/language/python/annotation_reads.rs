//! Direct reads of an imported function's annotations (#21928).
//!
//! Keep a test index for the precise function and literal key it checks.
//! An ordinary call to the function says nothing about its annotations.

use super::PythonTest;
use super::reexports::import_binding;
use super::related_tests::owner_module_paths;
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_start};
use rustpython_parser::ast::{CmpOp, Constant, Expr, Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Function name, annotation key, indices in the collected tests.
pub(super) type Readers = BTreeMap<String, BTreeMap<String, Vec<usize>>>;

/// Only unconditional, absolute imports. A relative import and a re-export
/// can both have the same reported spelling as a direct import.
type Imports<'a> = BTreeMap<&'a str, (&'a str, Option<&'a str>)>;

fn imports(body: &[Stmt]) -> Imports<'_> {
    let mut names = Imports::new();
    for stmt in body {
        match stmt {
            Stmt::Import(import) => {
                for alias in &import.names {
                    if alias.asname.is_some() || !alias.name.as_str().contains('.') {
                        names.insert(import_binding(alias), (alias.name.as_str(), None));
                    }
                }
            }
            Stmt::ImportFrom(import) if import.level.is_none_or(|level| level.to_usize() == 0) => {
                let Some(module) = &import.module else {
                    continue;
                };
                for alias in &import.names {
                    names.insert(
                        import_binding(alias),
                        (module.as_str(), Some(alias.name.as_str())),
                    );
                }
            }
            _ => {}
        }
    }
    names
}

fn symbol<'a>(
    expr: &'a Expr,
    names: &Imports<'a>,
    test: &PythonTest,
) -> Option<(&'a str, &'a str)> {
    let (binding, attribute) = match expr {
        Expr::Name(name) => (name.id.as_str(), None),
        Expr::Attribute(attr) => {
            let Expr::Name(name) = &*attr.value else {
                return None;
            };
            (name.id.as_str(), Some(attr.attr.as_str()))
        }
        _ => return None,
    };
    let &(module, imported) = names.get(binding)?;
    let name = match (imported, attribute) {
        (Some(name), None) | (None, Some(name)) => name,
        _ => return None,
    };
    let facts = &test.constant_rebinding;
    (!facts.rebinds(binding) && !facts.assigns_attribute(name)).then_some((module, name))
}

/// A comparison in the first statement. Never search messages, nested scopes,
/// short-circuit operands or statements that may have been skipped.
fn read<'a>(
    body: &'a [Stmt],
    names: &Imports<'a>,
    test: &PythonTest,
    typing_available: impl Fn() -> bool,
) -> Option<(&'a str, &'a str, &'a str)> {
    let Stmt::Assert(check) = body.first()? else {
        return None;
    };
    if test.constant_rebinding.assigns_attribute("__annotations__")
        || super::mentions_python_name(&test.body_text, "yield")
    {
        return None;
    }
    let Expr::Compare(cmp) = &*check.test else {
        return None;
    };
    if !matches!(cmp.ops.as_slice(), [CmpOp::Is | CmpOp::Eq]) {
        return None;
    }
    let (access, other) = match (&*cmp.left, cmp.comparators.first()?) {
        (Expr::Subscript(access), other) | (other, Expr::Subscript(access)) => (access, other),
        _ => return None,
    };
    if !matches!(
        other,
        Expr::Name(_) | Expr::Attribute(_) | Expr::Constant(_)
    ) {
        return None;
    }
    let Expr::Constant(key) = &*access.slice else {
        return None;
    };
    let Constant::Str(key) = &key.value else {
        return None;
    };
    let target = match &*access.value {
        Expr::Attribute(attr) if attr.attr.as_str() == "__annotations__" => &*attr.value,
        Expr::Call(call)
            if call.keywords.is_empty()
                && matches!(call.args.as_slice(), [_])
                && symbol(&call.func, names, test) == Some(("typing", "get_type_hints"))
                && typing_available() =>
        {
            call.args.first()?
        }
        _ => return None,
    };
    let (module, function) = symbol(target, names, test)?;
    Some((module, function, key))
}

pub(super) fn target_tests(
    tests: &[PythonTest],
    sources: &HashMap<PathBuf, String>,
    unshadowed: &BTreeSet<PathBuf>,
    typing_available: impl FnOnce() -> bool,
) -> BTreeMap<PathBuf, Readers> {
    let mut result = BTreeMap::<PathBuf, Readers>::new();
    if unshadowed.is_empty() {
        return result;
    }
    let mut candidates = BTreeMap::<&Path, BTreeMap<usize, usize>>::new();
    for (index, test) in tests.iter().enumerate() {
        let facts = &test.constant_rebinding;
        if test.body_text.contains('[')
            && test.decorators.is_empty()
            && test.fixtures.is_empty()
            && test.activation_controls.is_empty()
            && !test.doctest_example
            && !facts.module_opaque
        {
            candidates
                .entry(&test.file)
                .or_default()
                .insert(test.line, index);
        }
    }
    candidates.retain(|file, _| {
        sources.get(*file).is_some_and(|source| {
            source.contains("__annotations__") || source.contains("get_type_hints")
        })
    });
    if candidates.is_empty() {
        return result;
    }
    let mut paths = BTreeMap::new();
    for path in unshadowed {
        for module in owner_module_paths(path) {
            paths
                .entry(module)
                .and_modify(|file| *file = None)
                .or_insert(Some(path));
        }
    }
    // Parse a candidate test file once, independently of how many headers change.
    let typing = std::cell::LazyCell::new(typing_available);
    for (file, lines) in candidates {
        let Some(source) = sources.get(file) else {
            continue;
        };
        let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
            continue;
        };
        let text = SourceText::new(source);
        let names = imports(&module.body);
        for stmt in &module.body {
            let Stmt::FunctionDef(f) = stmt else { continue };
            let Some(&index) = lines.get(&line_for_range_start(&text, f.range)) else {
                continue;
            };
            let Some(test) = tests.get(index) else {
                continue;
            };
            if f.name.as_str() == test.name
                && let Some((module, function, key)) = read(&f.body, &names, test, || *typing)
                && let Some(&Some(path)) = paths.get(module)
            {
                result
                    .entry(path.clone())
                    .or_default()
                    .entry(function.to_owned())
                    .or_default()
                    .entry(key.to_owned())
                    .or_default()
                    .push(index);
            }
        }
    }
    result
}
