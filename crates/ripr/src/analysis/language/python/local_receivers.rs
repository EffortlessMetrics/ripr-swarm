//! Classes a test module defines itself, read so that a `.method(` call on an
//! instance of one of them is not mistaken for a call of a same-named owner
//! method (#17644: `FakeClient().get("/")` is not `StatusView.get`).
//!
//! Only a plain class qualifies: defined once at module level, with no
//! decorators, no base other than `object`, no class keywords, and a module
//! that does not also import or assign its name. An instance dispatches to
//! a directly defined method only if a decorator, a class binding or an
//! instance attribute cannot replace that method.
//!
//! A class that may delegate to the owner records no method: a test double
//! whose `get` calls `StatusView(False).get(None)`, or calls `self._call(...)`
//! which does, still drives the owner. Every method body of the class must
//! make no call other than a builtin (`len`, `dict`, ...) or the construction
//! of a module class that defines no method, and name nothing the module
//! imports, defines as a function or assigns at module level. A module with a
//! star import records no class at all.

use super::module_callees::{own_scope_bindings, own_scope_binds};
use super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use rustpython_parser::ast::{Arguments, Expr, ExprContext, Stmt, StmtClassDef};
use std::collections::HashMap;

/// A plain class the test module defines and the method names its body
/// defines directly.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct TestModuleClass {
    pub(super) name: String,
    pub(super) methods: Vec<String>,
}

impl TestModuleClass {
    pub(super) fn defines(&self, method: &str) -> bool {
        self.methods.iter().any(|name| name == method)
    }
}

/// The plain module-level classes in `statements` (see the module docs).
pub(super) fn plain_module_classes(statements: &[Stmt]) -> Vec<TestModuleClass> {
    if !statements
        .iter()
        .any(|stmt| matches!(stmt, Stmt::ClassDef(_)))
    {
        return Vec::new();
    }
    let Some(mut bindings) = binding_counts(statements) else {
        return Vec::new();
    };
    let builtin_decorators = ["staticmethod", "classmethod"]
        .into_iter()
        .filter(|name| !bindings.contains_key(*name))
        .collect::<Vec<_>>();
    // A unique class definition is not an imported or assigned delegate
    // name. Calls to its constructor are checked separately below.
    let plain: Vec<_> = statements
        .iter()
        .filter_map(|statement| {
            let Stmt::ClassDef(class) = statement else {
                return None;
            };
            let name = class.name.as_str();
            if bindings.get(name) != Some(&1) {
                return None;
            }
            bindings.remove(name);
            (class.decorator_list.is_empty()
                && class.keywords.is_empty()
                && class
                    .bases
                    .iter()
                    .all(|base| matches!(base, Expr::Name(base) if base.id.as_str() == "object")))
            .then_some(class)
        })
        .collect();
    let inert = inert_module_classes(&plain);
    let mut classes = Vec::new();
    for class in plain {
        let Some(members) = binding_counts(&class.body) else {
            continue;
        };
        let defined: Vec<_> = class
            .body
            .iter()
            .filter_map(|member| match member {
                Stmt::FunctionDef(function) => Some((
                    function.name.as_str(),
                    &function.body,
                    &function.decorator_list,
                    &function.args,
                )),
                Stmt::AsyncFunctionDef(function) => Some((
                    function.name.as_str(),
                    &function.body,
                    &function.decorator_list,
                    &function.args,
                )),
                _ => None,
            })
            .collect();
        let mut methods: Vec<String> = defined
            .iter()
            .map(|(method, ..)| method.to_string())
            .collect();
        // A decorator or a second binding can replace the method altogether.
        // One method that may reach the owner makes even a sibling call
        // through `self` a possible path to it.
        if defined.iter().any(|(method, body, decorators, args)| {
            // The builtin descriptors only change how the receiver is passed.
            // A class or module binding can replace either decorator.
            let wrapped = decorators.iter().any(|decorator| {
                !matches!(decorator, Expr::Name(name)
                    if builtin_decorators.contains(&name.id.as_str())
                        && !members.contains_key(name.id.as_str()))
            });
            wrapped
                || members.get(*method) != Some(&1)
                || may_delegate(body, args, &bindings, &inert, &methods)
        }) {
            methods.clear();
        }
        classes.push(TestModuleClass {
            name: class.name.to_string(),
            methods,
        });
    }
    classes
}

/// Count unpacked targets and match captures individually. Only a star
/// import can bind arbitrary names in this walk.
fn binding_counts(statements: &[Stmt]) -> Option<HashMap<String, usize>> {
    let mut counts = HashMap::new();
    own_scope_bindings(statements, &mut |name| {
        *counts.entry(name.to_owned()).or_default() += 1;
    });
    (!counts.contains_key("*")).then_some(counts)
}

/// Module-level classes whose construction runs no code of the module: no
/// decorators, keywords or bases other than `object`, and no method defined
/// in the body (`class FakeResponse: status_code = 200`).
fn inert_module_classes(plain: &[&StmtClassDef]) -> Vec<String> {
    plain
        .iter()
        .filter(|class| {
            !class.body.iter().any(|member| {
                matches!(
                    member,
                    Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
                )
            })
        })
        .map(|class| class.name.to_string())
        .collect()
}

/// Builtins a method body may call without reaching module code; a module
/// binding of the same name is a delegate name and still counts.
const INERT_BUILTINS: [&str; 18] = [
    "abs",
    "bool",
    "bytes",
    "dict",
    "float",
    "frozenset",
    "int",
    "isinstance",
    "len",
    "list",
    "max",
    "min",
    "repr",
    "round",
    "set",
    "sorted",
    "str",
    "tuple",
];

/// Whether a method body may call through to an owner: it names an imported
/// binding, a module-level function or a module-level assigned name, or makes
/// any call other than an inert builtin or the construction of an inert
/// module class. Calls on `self`/`cls`, on parameters and on attributes all
/// count, so a sibling method or a stored callable cannot hide delegation.
fn may_delegate(
    body: &[Stmt],
    args: &Arguments,
    bindings: &HashMap<String, usize>,
    inert: &[String],
    methods: &[String],
) -> bool {
    let mut delegates = false;
    let mut inspect = |expr: &Expr| match expr {
        Expr::Name(name) => {
            delegates |= bindings.contains_key(name.id.as_str());
        }
        // An instance attribute can override a class method, for example
        // `self.get = impl` with an owner method injected into `__init__`.
        Expr::Attribute(attr) if attr.ctx != ExprContext::Load => {
            if methods.iter().any(|method| method == attr.attr.as_str()) {
                // A distinct parameter is not the bound receiver. A local
                // assignment could alias it back to `self`.
                let other_parameter = matches!(attr.value.as_ref(), Expr::Name(base)
                    if args.posonlyargs.iter().chain(&args.args).skip(1).chain(&args.kwonlyargs)
                        .any(|arg| arg.def.arg == base.id)
                        && !own_scope_binds(body, base.id.as_str()));
                delegates |= !other_parameter;
            }
        }
        Expr::Call(call) => {
            let inert_call = matches!(
                call.func.as_ref(),
                Expr::Name(name)
                    if INERT_BUILTINS.contains(&name.id.as_str())
                        || inert.iter().any(|class| class == name.id.as_str())
            );
            delegates |= !inert_call;
        }
        _ => {}
    };
    visit_exprs_in_statements(body, &mut inspect);
    // The statement expression walker reads match subjects and case bodies,
    // but guards can also call the owner before selecting a case.
    visit_statements(body, &mut |stmt| {
        if let Stmt::Match(statement) = stmt {
            for guard in statement
                .cases
                .iter()
                .filter_map(|case| case.guard.as_deref())
            {
                walk_expr(guard, &mut inspect);
            }
        }
    });
    delegates
}

#[cfg(test)]
mod tests;
