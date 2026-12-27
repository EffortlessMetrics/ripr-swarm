//! Which expressions are `unittest.mock.ANY` in one test file (#17967).
//!
//! `ANY` compares equal to everything, so an expected side made only of it
//! pins no value. The reading follows the binding, not the spelling: a name
//! `ANY` can be an enum member or a project constant, and those pin a value.
//! A hand-written matcher class defined in the same file whose `__eq__` is
//! shown permissive (it returns `True`, or only an `isinstance` check on the
//! compared value) pins no exact value either, for the same reason.

use super::super::exception_variant::identifier_count;
use super::super::expr_full_name;
use super::super::module_constants::{
    ModuleBindingFacts, function_scope_names, nested_scope_may_bind, visit_exprs_in_statements,
    visit_statements,
};
use super::super::module_value::names_may_differ;
use super::super::source_facts::parse_module_result;
use super::super::source_utils::WildcardBindings;
use rustpython_parser::ast::{Constant, Expr, Mod, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use std::path::Path;

/// Whether `expr` has the shape a wildcard-only side can have: a name, an
/// `.ANY` attribute, a call of a bare class name, or a non-empty list, tuple
/// or dict display of those.
/// Purely syntactic; [`is_wildcard_only`] decides.
pub(super) fn could_be_wildcard_only(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) => true,
        Expr::Attribute(attribute) => attribute.attr.as_str() == "ANY",
        Expr::Call(call) => matches!(call.func.as_ref(), Expr::Name(_)),
        Expr::List(list) => !list.elts.is_empty() && list.elts.iter().all(could_be_wildcard_only),
        Expr::Tuple(tuple) => {
            !tuple.elts.is_empty() && tuple.elts.iter().all(could_be_wildcard_only)
        }
        Expr::Dict(dict) => {
            !dict.values.is_empty()
                && dict.keys.iter().all(Option::is_some)
                && dict.values.iter().all(could_be_wildcard_only)
        }
        _ => false,
    }
}

/// Whether `expr` is `unittest.mock.ANY` under this file's bindings, a
/// shown permissive matcher instance under this file's bindings, or a
/// non-empty list, tuple or dict display whose every element or value is.
/// Such a side fixes a shape and dict keys but no value. A display that mixes
/// `ANY` with pinned values keeps the exact reading.
pub(super) fn is_wildcard_only(expr: &Expr, bindings: &WildcardBindings) -> bool {
    let imported = |name: &str, module: &[String], local: &[(String, TextRange)]| {
        let in_scope = |(bound, scope): &(String, TextRange)| {
            bound == name && scope.contains_range(expr.range())
        };
        local.iter().any(in_scope)
            || (module.iter().any(|bound| bound == name) && !bindings.shadowed.iter().any(in_scope))
    };
    let all = |items: &[Expr]| {
        !items.is_empty() && items.iter().all(|item| is_wildcard_only(item, bindings))
    };
    match expr {
        Expr::Name(name) => {
            imported(name.id.as_str(), &bindings.names, &bindings.scoped_names)
                || bindings
                    .matcher_names
                    .iter()
                    .any(|bound| bound == name.id.as_str())
        }
        Expr::Attribute(attribute) => {
            attribute.attr.as_str() == "ANY"
                && expr_full_name(attribute.value.as_ref()).is_some_and(|receiver| {
                    imported(&receiver, &bindings.receivers, &bindings.scoped_receivers)
                })
        }
        Expr::Call(call) => match call.func.as_ref() {
            Expr::Name(name) => bindings
                .matcher_classes
                .iter()
                .any(|bound| bound == name.id.as_str()),
            _ => false,
        },
        Expr::List(list) => all(&list.elts),
        Expr::Tuple(tuple) => all(&tuple.elts),
        Expr::Dict(dict) => dict.keys.iter().all(Option::is_some) && all(&dict.values),
        _ => false,
    }
}

/// Whether a class body proves its `__eq__` permissive: exactly one `__eq__`
/// whose whole body is `return True` or `return isinstance(other, ...)`,
/// where `other` is the compared-value parameter. A value-comparing,
/// multi-statement, missing or repeated `__eq__` proves nothing.
fn has_permissive_eq(body: &[Stmt]) -> bool {
    let mut eqs = body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == "__eq__" => Some(function),
        _ => None,
    });
    let Some(function) = eqs.next() else {
        return false;
    };
    if eqs.next().is_some() || function.body.len() != 1 {
        return false;
    }
    let Some(other) = function
        .args
        .posonlyargs
        .iter()
        .chain(function.args.args.iter())
        .nth(1)
        .map(|arg| arg.def.arg.as_str())
    else {
        return false;
    };
    let Stmt::Return(ret) = &function.body[0] else {
        return false;
    };
    let Some(value) = ret.value.as_ref() else {
        return false;
    };
    match value.as_ref() {
        Expr::Constant(constant) => matches!(constant.value, Constant::Bool(true)),
        Expr::Call(call) => {
            matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "isinstance")
                && call.args.len() >= 2
                && matches!(call.args.first(), Some(Expr::Name(name)) if name.id.as_str() == other)
        }
        _ => false,
    }
}

/// The names and receivers `text` binds to `unittest.mock.ANY` and to the
/// mock module.
///
/// Follow imports of `unittest.mock`, qualified reads through `unittest`,
/// and stable module-level aliases of those bindings or of a display
/// containing only those wildcards. A top-level `mock`
/// is not read: it may be the backport or a project module of that name
/// (`tests/mock.py` on pytest's rootdir path), and this scan cannot tell them
/// apart, so it keeps the exact reading. Repeated imports count only if
/// every binding in the same scope names the same wildcard or receiver.
/// A local binding hides the global only inside its function (#21970).
///
/// It also names module-level classes whose `__eq__` is shown permissive
/// (see [`has_permissive_eq`]) and module names bound once to an instance of
/// one. An imported, nested, rebound or value-comparing matcher class, and a
/// matcher name that any nested scope may rebind, yield no binding.
pub(super) fn scan(text: &str) -> WildcardBindings {
    let mut bindings = WildcardBindings::default();
    if !(text.contains("ANY") && text.contains("mock")) && !text.contains("__eq__") {
        return bindings;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("wildcard-scan.py"), text) else {
        return bindings;
    };
    let facts = ModuleBindingFacts::of(text, &module.body);
    for stmt in &module.body {
        if let Stmt::ClassDef(class) = stmt
            && has_permissive_eq(&class.body)
        {
            bindings.matcher_classes.push(class.name.to_string());
        }
    }
    // An import inside a module-level `try` or `if` suite binds the same
    // module global. A branch that binds anything else rules it out.
    let names_agree = !names_may_differ(text);
    let read_package = names_agree && !facts.may_assign_attribute("mock");
    // The target can be separated from `:=` by a comment or continuation.
    // Combining imports requires the AST spelling as well as the usual
    // binding counts. A possible write alone proves no exact value.
    let mut writes = std::collections::BTreeMap::<String, Vec<TextRange>>::new();
    if text.contains(":=") {
        visit_exprs_in_statements(&module.body, &mut |expr| {
            if let Expr::NamedExpr(named) = expr
                && let Expr::Name(target) = named.target.as_ref()
            {
                writes
                    .entry(target.id.to_string())
                    .or_default()
                    .push(target.range());
            }
        });
    }
    let can_combine = |root: &str, scope: Option<TextRange>| {
        names_agree
            && writes.get(root).is_none_or(|targets| {
                scope.is_some_and(|scope| !targets.iter().any(|range| scope.contains_range(*range)))
            })
    };
    collect_imports_in_scope(
        &module.body,
        &mut bindings.names,
        &mut bindings.receivers,
        read_package,
    );
    let accounted = |root: &str, count| {
        facts.bound_exactly(root, count)
            && (can_combine(root, None)
                || (count == 1 && !nested_scope_may_bind(&module.body, root)))
    };
    retain_imports(&mut bindings.names, read_package, accounted);
    retain_imports(&mut bindings.receivers, read_package, accounted);
    collect_local_imports(&module.body, &mut bindings, read_package, can_combine);
    let stable = |spelled: &String| {
        let root = spelled.split('.').next().unwrap_or_default();
        facts.bound_once(root) && !nested_scope_may_bind(&module.body, root)
    };
    bindings.matcher_classes.retain(stable);
    if !bindings.matcher_classes.is_empty() {
        for stmt in &module.body {
            let bound_call: Option<(&str, &Expr)> = match stmt {
                Stmt::Assign(assign) if assign.targets.len() == 1 => match &assign.targets[0] {
                    Expr::Name(target) => Some((target.id.as_str(), assign.value.as_ref())),
                    _ => None,
                },
                Stmt::AnnAssign(assign) => match (assign.target.as_ref(), &assign.value) {
                    (Expr::Name(target), Some(value)) => Some((target.id.as_str(), value.as_ref())),
                    _ => None,
                },
                _ => None,
            };
            let Some((target, Expr::Call(call))) = bound_call else {
                continue;
            };
            if matches!(call.func.as_ref(), Expr::Name(name) if bindings.matcher_classes.iter().any(|bound| bound == name.id.as_str()))
            {
                bindings.matcher_names.push(target.to_string());
            }
        }
        bindings.matcher_names.retain(stable);
    }
    // `mock.ANY = 6` replaces the wildcard for every reader of the module.
    if facts.may_assign_attribute("ANY") {
        bindings.receivers.clear();
        bindings.scoped_receivers.clear();
    }
    // An assignment alias of a wildcard-only expression (`anything =
    // mock.ANY`) binds the same wildcard under another name (#17967). Only a
    // module-level single-name assignment counts. The imports above are
    // already filtered and each alias is checked before the next one reads it,
    // so an alias of a rebound name is no wildcard.
    for stmt in &module.body {
        let Stmt::Assign(assign) = stmt else { continue };
        let [Expr::Name(target)] = assign.targets.as_slice() else {
            continue;
        };
        let name = target.id.to_string();
        if is_wildcard_only(&assign.value, &bindings)
            && stable(&name)
            && (!holds_mutable_display(&assign.value) || only_compared(text, &module.body, &name))
        {
            bindings.names.push(name);
        }
    }
    bindings
}

/// The statement suites a compound statement directly holds, or none for a
/// simple statement and for a `def` or `class`, whose body is a new scope.
fn suites_of(stmt: &Stmt) -> Vec<&[Stmt]> {
    match stmt {
        Stmt::For(stmt) => vec![stmt.body.as_slice(), stmt.orelse.as_slice()],
        Stmt::AsyncFor(stmt) => vec![stmt.body.as_slice(), stmt.orelse.as_slice()],
        Stmt::While(stmt) => vec![stmt.body.as_slice(), stmt.orelse.as_slice()],
        Stmt::If(stmt) => vec![stmt.body.as_slice(), stmt.orelse.as_slice()],
        Stmt::With(stmt) => vec![stmt.body.as_slice()],
        Stmt::AsyncWith(stmt) => vec![stmt.body.as_slice()],
        Stmt::Try(stmt) => {
            let mut suites = vec![stmt.body.as_slice()];
            suites.extend(stmt.handlers.iter().map(
                |rustpython_parser::ast::ExceptHandler::ExceptHandler(handler)| {
                    handler.body.as_slice()
                },
            ));
            suites.push(stmt.orelse.as_slice());
            suites.push(stmt.finalbody.as_slice());
            suites
        }
        Stmt::TryStar(stmt) => {
            let mut suites = vec![stmt.body.as_slice()];
            suites.extend(stmt.handlers.iter().map(
                |rustpython_parser::ast::ExceptHandler::ExceptHandler(handler)| {
                    handler.body.as_slice()
                },
            ));
            suites.push(stmt.orelse.as_slice());
            suites.push(stmt.finalbody.as_slice());
            suites
        }
        Stmt::Match(stmt) => stmt.cases.iter().map(|case| case.body.as_slice()).collect(),
        _ => Vec::new(),
    }
}

/// Records the `unittest.mock` bindings of one import statement: the names
/// it binds to `ANY` and the receivers it binds to the mock module.
fn record_import(
    stmt: &Stmt,
    names: &mut Vec<String>,
    receivers: &mut Vec<String>,
    read_package: bool,
) {
    match stmt {
        Stmt::ImportFrom(import) if import.level.is_none_or(|level| level.to_u32() == 0) => {
            let from = import.module.as_ref().map_or("", |module| module.as_str());
            for alias in &import.names {
                let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                if from == "unittest.mock" && alias.name.as_str() == "ANY" {
                    names.push(bound.to_string());
                } else if from == "unittest" && alias.name.as_str() == "mock" {
                    receivers.push(bound.to_string());
                }
            }
        }
        Stmt::Import(import) => {
            for alias in &import.names {
                let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                match alias.name.as_str() {
                    // The submodule can already be loaded by another import.
                    // This alone cannot prove that a comparison runs.
                    "unittest" if read_package => receivers.push(format!("{bound}.mock")),
                    "unittest.mock" => receivers.push(bound.to_string()),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// Every import in one scope: direct statements and those inside compound
/// suites, without crossing a nested `def` or `class`.
fn collect_imports_in_scope(
    statements: &[Stmt],
    names: &mut Vec<String>,
    receivers: &mut Vec<String>,
    read_package: bool,
) {
    for stmt in statements {
        match stmt {
            Stmt::Import(_) | Stmt::ImportFrom(_) => {
                record_import(stmt, names, receivers, read_package)
            }
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
            _ => {
                for suite in suites_of(stmt) {
                    collect_imports_in_scope(suite, names, receivers, read_package);
                }
            }
        }
    }
}

/// Count equivalent imports together, retaining a spelling only if these
/// imports account for every binding of its root in this scope.
fn retain_imports(
    imports: &mut Vec<String>,
    read_package: bool,
    accounted: impl Fn(&str, usize) -> bool,
) {
    imports.sort_unstable();
    *imports = imports
        .chunk_by(|a, b| a == b)
        .filter_map(|group| {
            let name = group.first()?;
            // A possible write stops us combining repeated package reads.
            // It cannot turn a single existing weak reading into a value
            // check. An unrelated object could have received the write.
            if group.len() > 1 && name.ends_with(".mock") && !read_package {
                return None;
            }
            accounted(name.split('.').next()?, group.len()).then(|| name.clone())
        })
        .collect();
}

/// Function locals hide globals even when they are parameters or assignments.
/// A local import can supply its own scoped wildcard.
fn collect_local_imports(
    body: &[Stmt],
    bindings: &mut WildcardBindings,
    read_package: bool,
    can_combine: impl Fn(&str, Option<TextRange>) -> bool,
) {
    visit_statements(body, &mut |stmt| {
        let (args, function_body, scope): (&rustpython_parser::ast::Arguments, &[Stmt], TextRange) =
            match stmt {
                Stmt::FunctionDef(function) => (&function.args, &function.body, function.range()),
                Stmt::AsyncFunctionDef(function) => {
                    (&function.args, &function.body, function.range())
                }
                _ => return,
            };
        let mut names = Vec::new();
        let mut receivers = Vec::new();
        collect_imports_in_scope(function_body, &mut names, &mut receivers, read_package);
        if names.is_empty()
            && receivers.is_empty()
            && bindings.names.is_empty()
            && bindings.receivers.is_empty()
        {
            return;
        }
        let locals = function_scope_names(args, function_body);
        for name in bindings.names.iter().chain(&bindings.receivers) {
            let root = name.split('.').next().unwrap_or_default();
            if locals
                .as_ref()
                .is_none_or(|bound| bound.iter().any(|s| s == root))
            {
                bindings.shadowed.push((name.clone(), scope));
            }
        }
        let Some(locals) = locals else { return };
        let accounted = |root: &str, count| {
            locals.iter().filter(|s| *s == root).count() == count
                && (count == 1 || can_combine(root, Some(scope)))
                && !nested_scope_may_bind(function_body, root)
        };
        retain_imports(&mut names, read_package, accounted);
        retain_imports(&mut receivers, read_package, accounted);
        bindings
            .scoped_names
            .extend(names.into_iter().map(|name| (name, scope)));
        bindings
            .scoped_receivers
            .extend(receivers.into_iter().map(|name| (name, scope)));
    });
}

/// Whether a wildcard-only `expr` is, or holds, a list or dict display that
/// code can change in place.
fn holds_mutable_display(expr: &Expr) -> bool {
    match expr {
        Expr::List(_) | Expr::Dict(_) => true,
        Expr::Tuple(tuple) => tuple.elts.iter().any(holds_mutable_display),
        _ => false,
    }
}

/// Whether the file spells `name` only in its one binding and as a direct
/// operand of a comparison. Any other use (`name[0] = 8`, `name.update(..)`,
/// an argument, a second name for the same object) may change the display, so
/// a wildcard inside it may no longer be there.
fn only_compared(text: &str, statements: &[Stmt], name: &str) -> bool {
    let is_name = |expr: &Expr| matches!(expr, Expr::Name(read) if read.id.as_str() == name);
    let mut compared = 0;
    visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::Compare(compare) = expr {
            compared += usize::from(is_name(&compare.left))
                + compare
                    .comparators
                    .iter()
                    .filter(|side| is_name(side))
                    .count();
        }
    });
    identifier_count(text, name) == compared + 1
}
