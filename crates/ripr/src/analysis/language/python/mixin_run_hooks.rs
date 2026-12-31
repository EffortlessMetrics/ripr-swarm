//! Whether a class that runs an inherited test may keep the test's assertions
//! from running or from reaching the runner (#17852).
//!
//! `imported_mixins.rs` joins a mixin's tests to a `TestCase` subclass in
//! another module, so a reader of the test body sees neither class: not the
//! `assertEqual` one of them replaces, not the `setUp` that skips, and not the
//! decorator or later statement that swaps the class. Each side reads its own
//! classes here, and an inherited test behind anything unread keeps its
//! relation but takes a control, so it earns no credit.

use super::PythonImport;
use super::admission::UNITTEST_MEMBERS;
use super::module_constants::{assigned_attribute_names, visit_exprs_in_statements};
use super::test_activation::resolve_control;
use rustpython_parser::ast::{self, Expr, Stmt};

/// The hooks a runner calls before the test body.
const SETUP_HOOKS: [&str; 3] = ["setUp", "setUpClass", "asyncSetUp"];

/// The function a runner calls before the first test of a module.
const MODULE_HOOK: &str = "setUpModule";

/// Special names that choose, build or look up what the runner calls, which
/// `TestCase` itself does not define: a definition anywhere in the method
/// resolution order counts.
pub(super) const LOOKUP_NAMES: [&str; 5] = [
    "__class__",
    "__getattr__",
    "__getattribute__",
    "__init_subclass__",
    "__new__",
];

/// Bases that add no runner member or hook to a mixin.
const INERT_BASES: [&str; 6] = [
    "ABC",
    "abc.ABC",
    "Generic",
    "Protocol",
    "typing.Generic",
    "typing.Protocol",
];

pub(super) fn is_inert_base(name: &str) -> bool {
    INERT_BASES.contains(&name)
}

/// Whether `class`, one of the classes an inherited test runs through, may
/// change how the test runs wherever it stands in the method resolution
/// order: a metaclass, a base this read cannot name, a decorator that is not
/// a recognized skip or xfail mark, a lookup hook, a dynamic write, a method
/// that stores over a runner member, or a statement this read does not model.
pub(super) fn may_change_the_run(
    class: &ast::StmtClassDef,
    class_text: Option<&str>,
    imports: &[PythonImport],
) -> bool {
    let looks_up = |name: &str| LOOKUP_NAMES.contains(&name);
    let stores_over = |body: &[Stmt]| {
        assigned_attribute_names(body)
            .iter()
            .any(|attribute| replaces_a_runner_member(attribute) || looks_up(attribute))
    };
    !class.keywords.is_empty()
        || class.bases.iter().any(|base| {
            let named = match base {
                Expr::Subscript(generic) => {
                    return !super::expr_full_name(&generic.value)
                        .is_some_and(|name| is_inert_base(&name));
                }
                other => super::expr_full_name(other),
            };
            named.is_none()
        })
        || class.decorator_list.iter().any(|decorator| {
            super::expr_full_name(decorator)
                .is_none_or(|name| resolve_control(&name, imports).is_none())
        })
        || class_text.is_none_or(|text| text.contains("setattr") || text.contains("__dict__"))
        || class.body.iter().any(|stmt| match stmt {
            Stmt::FunctionDef(function) => {
                looks_up(function.name.as_str()) || stores_over(&function.body)
            }
            Stmt::AsyncFunctionDef(function) => {
                looks_up(function.name.as_str()) || stores_over(&function.body)
            }
            Stmt::Assign(assign) => !assign
                .targets
                .iter()
                .all(|target| binds_only_names(target, &|name| !looks_up(name))),
            Stmt::AnnAssign(assign) => !binds_only_names(&assign.target, &|name| !looks_up(name)),
            Stmt::ClassDef(_) | Stmt::Pass(_) => false,
            Stmt::Expr(expr) => !matches!(expr.value.as_ref(), Expr::Constant(_)),
            _ => true,
        })
}

/// Whether `class` defines a member the runner uses in place of `TestCase`'s
/// own: an assertion, `run`, or a setup hook that does more than store
/// values. It counts only when the class comes before `TestCase` in the
/// method resolution order; in `class CacheTest(unittest.TestCase, Mixin)`
/// the mixin's `setUp` and `assertEqual` never run.
pub(super) fn overrides_the_runner(class: &ast::StmtClassDef) -> bool {
    let overrides = |name: &str| replaces_a_runner_member(name) || SETUP_HOOKS.contains(&name);
    let method = |name: &str, decorators: &[Expr], body: &[Stmt]| {
        replaces_a_runner_member(name)
            || (SETUP_HOOKS.contains(&name) && !hook_only_assigns(decorators, body))
    };
    class.body.iter().any(|stmt| match stmt {
        Stmt::FunctionDef(function) => method(
            function.name.as_str(),
            &function.decorator_list,
            &function.body,
        ),
        Stmt::AsyncFunctionDef(function) => method(
            function.name.as_str(),
            &function.decorator_list,
            &function.body,
        ),
        Stmt::ClassDef(nested) => overrides(nested.name.as_str()),
        Stmt::Assign(assign) => !assign
            .targets
            .iter()
            .all(|target| binds_only_names(target, &|name| !overrides(name))),
        Stmt::AnnAssign(assign) => {
            assign.value.is_some() && !binds_only_names(&assign.target, &|name| !overrides(name))
        }
        _ => false,
    })
}

/// Whether the consumer's module can stop its classes' tests outside the
/// class statements: a `setUpModule` that does more than assign or that the
/// module binds any other way (an import, an assignment, a nested `def`), or any
/// mention of one of `classes` (`CacheTest.test_x = None`, `del`, a call that
/// takes the class). Another class naming one as its base changes nothing.
pub(super) fn module_may_change_the_run(statements: &[Stmt], classes: &[&str]) -> bool {
    statements.iter().any(|stmt| {
        let hook = match stmt {
            Stmt::ClassDef(_) => return false,
            Stmt::FunctionDef(function) if function.name.as_str() == MODULE_HOOK => {
                !hook_only_assigns(&function.decorator_list, &function.body)
            }
            other => binds_module_hook(other),
        };
        let mut mentioned = false;
        visit_exprs_in_statements(std::slice::from_ref(stmt), &mut |expr| {
            mentioned |= matches!(expr, Expr::Name(name)
                if name.id.as_str() == MODULE_HOOK || classes.contains(&name.id.as_str()));
        });
        hook || mentioned
    })
}

/// Whether `stmt` binds `setUpModule` by an import or by a `def` or `class`
/// at any depth. A name target is an expression, which the caller visits.
fn binds_module_hook(stmt: &Stmt) -> bool {
    let imported = |names: &[ast::Alias]| {
        names
            .iter()
            .any(|alias| alias.asname.as_ref().unwrap_or(&alias.name).as_str() == MODULE_HOOK)
    };
    let mut binds = false;
    super::module_constants::visit_statements(std::slice::from_ref(stmt), &mut |stmt| {
        binds |= match stmt {
            Stmt::Import(import) => imported(&import.names),
            Stmt::ImportFrom(import) => imported(&import.names),
            Stmt::FunctionDef(function) => function.name.as_str() == MODULE_HOOK,
            Stmt::AsyncFunctionDef(function) => function.name.as_str() == MODULE_HOOK,
            Stmt::ClassDef(class) => class.name.as_str() == MODULE_HOOK,
            _ => false,
        };
    });
    binds
}

pub(super) fn replaces_a_runner_member(name: &str) -> bool {
    UNITTEST_MEMBERS.contains(&name) || matches!(name, "failureException" | "__call__" | "__init__")
}

/// Whether a class-body target binds plain names only, each one `allowed`.
fn binds_only_names(target: &Expr, allowed: &dyn Fn(&str) -> bool) -> bool {
    match target {
        Expr::Name(name) => allowed(name.id.as_str()),
        Expr::Tuple(tuple) => tuple.elts.iter().all(|elt| binds_only_names(elt, allowed)),
        Expr::List(list) => list.elts.iter().all(|elt| binds_only_names(elt, allowed)),
        _ => false,
    }
}

/// A setup hook that no decorator wraps (`@unittest.skip` on `setUp` skips
/// every test) and whose body only assigns.
fn hook_only_assigns(decorators: &[Expr], body: &[Stmt]) -> bool {
    decorators
        .iter()
        .all(|decorator| matches!(decorator, Expr::Name(name) if name.id.as_str() == "classmethod"))
        && only_assigns(body)
}

/// Whether evaluating `value` names a call that skips or fails the test
/// (`self.n = self.skipTest("no")`).
fn may_end_the_test(value: &Expr) -> bool {
    let ends = |name: &str| {
        matches!(
            name,
            "skipTest" | "SkipTest" | "skip" | "importorskip" | "xfail" | "fail" | "exit"
        )
    };
    let mut found = false;
    super::module_constants::walk_expr(value, &mut |expr| {
        found |= match expr {
            Expr::Name(name) => ends(name.id.as_str()),
            Expr::Attribute(attribute) => ends(attribute.attr.as_str()),
            _ => false,
        };
    });
    found
}

/// A hook body that only stores values on `self` or `cls` or in locals, or
/// calls the parent hook. A skip, a raise, a branch, an import or a write to
/// another object can each keep the test from noticing a change.
fn only_assigns(body: &[Stmt]) -> bool {
    let stores = |target: &Expr| match target {
        Expr::Name(_) => true,
        Expr::Attribute(attribute) => matches!(
            attribute.value.as_ref(),
            Expr::Name(name) if matches!(name.id.as_str(), "self" | "cls")
        ),
        _ => false,
    };
    body.iter().all(|stmt| match stmt {
        Stmt::Assign(assign) => {
            assign.targets.iter().all(stores) && !may_end_the_test(&assign.value)
        }
        Stmt::AnnAssign(assign) => {
            stores(&assign.target) && !assign.value.as_deref().is_some_and(may_end_the_test)
        }
        Stmt::Global(_) | Stmt::Pass(_) => true,
        Stmt::Expr(expr) => match expr.value.as_ref() {
            Expr::Constant(_) => true,
            Expr::Call(call) => calls_the_parent_hook(call),
            _ => false,
        },
        _ => false,
    })
}

/// `super().setUp()` or `super(CacheTest, self).setUp()`.
fn calls_the_parent_hook(call: &ast::ExprCall) -> bool {
    let Expr::Attribute(method) = call.func.as_ref() else {
        return false;
    };
    let Expr::Call(parent) = method.value.as_ref() else {
        return false;
    };
    call.args.is_empty()
        && call.keywords.is_empty()
        && SETUP_HOOKS.contains(&method.attr.as_str())
        && matches!(parent.func.as_ref(), Expr::Name(name) if name.id.as_str() == "super")
        && parent.keywords.is_empty()
        && !parent.args.iter().any(may_end_the_test)
}

/// The members of `class` whose value this read cannot settle without running
/// code: an attribute bound to a call or to a module name that is not an
/// import, class or function, a `self` attribute a setup hook stores that way,
/// and a method that returns such a value. `want = size(1)` on the consumer
/// makes the mixin's `assertEqual(size(1), self.want)` compare the changed
/// code with itself, which the mixin's module cannot show.
pub(super) fn computed_members(class: &ast::StmtClassDef, statements: &[Stmt]) -> Vec<String> {
    let mut computed = Vec::new();
    for stmt in &class.body {
        match stmt {
            Stmt::Assign(assign) if is_computed(&assign.value, statements) => {
                assign
                    .targets
                    .iter()
                    .for_each(|target| member_names(target, &mut computed));
            }
            Stmt::AnnAssign(assign)
                if assign
                    .value
                    .as_deref()
                    .is_some_and(|value| is_computed(value, statements)) =>
            {
                member_names(&assign.target, &mut computed);
            }
            Stmt::FunctionDef(function) => {
                method_members(&function.name, &function.body, statements, &mut computed);
            }
            Stmt::AsyncFunctionDef(function) => {
                method_members(&function.name, &function.body, statements, &mut computed);
            }
            _ => {}
        }
    }
    computed
}

/// Whether `body_text` reads one of `members` through `self`, with any
/// spacing Python allows around the dot.
pub(super) fn reads_a_member(body_text: &str, members: &[String]) -> bool {
    let spacing = |ch: char| ch.is_whitespace() || ch == '\\';
    body_text.match_indices("self").any(|(at, receiver)| {
        let Some(member) = body_text[at + receiver.len()..]
            .trim_start_matches(spacing)
            .strip_prefix('.')
        else {
            return false;
        };
        let name: &str = member
            .trim_start_matches(spacing)
            .split(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
            .next()
            .unwrap_or("");
        members.iter().any(|member| member == name)
    })
}

fn method_members(name: &str, body: &[Stmt], statements: &[Stmt], computed: &mut Vec<String>) {
    if SETUP_HOOKS.contains(&name) {
        for stmt in body {
            match stmt {
                Stmt::Assign(assign) if is_computed(&assign.value, statements) => {
                    assign
                        .targets
                        .iter()
                        .for_each(|target| member_names(target, computed));
                }
                Stmt::AnnAssign(assign)
                    if assign
                        .value
                        .as_deref()
                        .is_some_and(|value| is_computed(value, statements)) =>
                {
                    member_names(&assign.target, computed);
                }
                _ => {}
            }
        }
        return;
    }
    let mut returns_computed = false;
    super::module_constants::visit_statements(body, &mut |stmt| {
        if let Stmt::Return(returned) = stmt {
            returns_computed |= returned
                .value
                .as_deref()
                .is_some_and(|value| is_computed(value, statements));
        }
    });
    if returns_computed {
        computed.push(name.to_string());
    }
}

fn member_names(target: &Expr, names: &mut Vec<String>) {
    match target {
        Expr::Name(name) => names.push(name.id.to_string()),
        Expr::Attribute(attribute) => names.push(attribute.attr.to_string()),
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| member_names(elt, names)),
        Expr::List(list) => list.elts.iter().for_each(|elt| member_names(elt, names)),
        _ => {}
    }
}

fn is_computed(value: &Expr, statements: &[Stmt]) -> bool {
    let mut computed = false;
    super::module_constants::walk_expr(value, &mut |expr| {
        computed |= match expr {
            Expr::Call(_) | Expr::Await(_) | Expr::Yield(_) | Expr::YieldFrom(_) => true,
            Expr::Name(name) => !names_a_definition(statements, name.id.as_str()),
            _ => false,
        };
    });
    computed
}

/// Whether a top-level import, class or function statement binds `name`.
fn names_a_definition(statements: &[Stmt], name: &str) -> bool {
    let imported = |names: &[ast::Alias]| {
        names.iter().any(|alias| {
            alias.asname.as_ref().map_or_else(
                || alias.name.split('.').next() == Some(name),
                |bound| bound.as_str() == name,
            )
        })
    };
    statements.iter().any(|stmt| match stmt {
        Stmt::Import(import) => imported(&import.names),
        Stmt::ImportFrom(import) => imported(&import.names),
        Stmt::ClassDef(class) => class.name.as_str() == name,
        Stmt::FunctionDef(function) => function.name.as_str() == name,
        Stmt::AsyncFunctionDef(function) => function.name.as_str() == name,
        _ => false,
    })
}
