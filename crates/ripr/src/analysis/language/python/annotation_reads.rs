//! Tests that read an imported function's annotations (#21928).
//!
//! Keep a test index for the precise function and literal key it checks.
//! An ordinary call to the function says nothing about its annotations.

use super::module_constants::visit_exprs_in_statements;
use super::reexports::import_binding;
use super::related_tests::owner_module_paths;
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_start};
use super::{PythonOwner, PythonTest};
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
    // The import can be replaced through a module-level walrus or another
    // file's write even when it is the only plain binding of this name.
    (!facts.rebinds(binding) && !facts.may_replace_class(binding) && !facts.assigns_attribute(name))
        .then_some((module, name))
}

/// Match a leading assertion, optionally preceded by one mapping assignment.
/// Never take the comparison from a message, nested scope or later statement.
fn read<'a>(
    body: &'a [Stmt],
    names: &Imports<'a>,
    test: &PythonTest,
    typing_available: impl Fn() -> bool,
) -> Option<(&'a str, &'a str, &'a str)> {
    let (check, binding) = match body {
        [Stmt::Assert(check), ..] => (check, None),
        [Stmt::Assign(binding), Stmt::Assert(check), ..] => (check, Some(binding)),
        _ => return None,
    };
    if test.constant_rebinding.assigns_attribute("__annotations__") {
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
    match other {
        Expr::Name(_) | Expr::Constant(_) => {}
        // An attribute expression can rebind the local before the subscript,
        // as in `(types := cached).expected is types['x']`.
        Expr::Attribute(_) if binding.is_none() => {}
        _ => return None,
    }
    let Expr::Constant(key) = &*access.slice else {
        return None;
    };
    let Constant::Str(key) = &key.value else {
        return None;
    };
    let mapping = if let Some(binding) = binding {
        let ([Expr::Name(bound)], Expr::Name(used)) =
            (binding.targets.as_slice(), access.value.as_ref())
        else {
            return None;
        };
        if bound.id != used.id {
            return None;
        }
        binding.value.as_ref()
    } else {
        access.value.as_ref()
    };
    let target = match mapping {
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
    // A generator body does not run on a call. A message can say "yield".
    let mut generator = false;
    visit_exprs_in_statements(body, &mut |expr| {
        generator |= matches!(expr, Expr::Yield(_) | Expr::YieldFrom(_));
    });
    (!generator).then_some((module, function, key))
}

pub(super) fn target_tests(
    tests: &[PythonTest],
    owners: &[PythonOwner],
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
    // Reuse the workspace write view already built for each changed module.
    for owner in owners {
        if !owner.is_module_owner() || !unshadowed.contains(&owner.file) {
            continue;
        }
        for module in owner_module_paths(&owner.file) {
            paths
                .entry(module)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(owner));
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
                && let Some(&Some(owner)) = paths.get(module)
                && !owner.foreign_writes.may_rebind(function, &owner.file)
                && !owner
                    .foreign_writes
                    .may_rebind("__annotations__", &owner.file)
            {
                result
                    .entry(owner.file.clone())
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
