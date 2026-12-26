//! Classes a test module defines itself, read so that a `.method(` call on an
//! instance of one of them is not mistaken for a call of a same-named owner
//! method (#17644: `FakeClient().get("/")` is not `StatusView.get`).
//!
//! Only a plain class qualifies: defined once at module level, with no
//! decorators but `@dataclass` (whose class records no method), no base other
//! than `object`, no class keywords, and a module that does not also import or
//! assign its name. Its directly defined methods
//! are the methods an instance of it dispatches to; with no base there is no
//! inherited owner method behind them.
//!
//! A class that may delegate to the owner records no method: a test double
//! whose `get` calls `StatusView(False).get(None)`, or calls `self._call(...)`
//! which does, still drives the owner. Every method body of the class must
//! make no call other than a builtin (`len`, `dict`, ...) or the construction
//! of a module class that defines no method, and name nothing the module
//! imports, defines as a function or assigns at module level. A module with a
//! star import records no method, and only the classes written after it, whose
//! names it cannot rebind.

use super::module_constants::visit_exprs_in_statements;
use rustpython_parser::ast::{Expr, Stmt};

/// A plain class the test module defines and the method names its body
/// defines directly.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct TestModuleClass {
    pub(super) name: String,
    pub(super) methods: Vec<String>,
    /// Attributes whose store runs code of the class
    /// ([`intercepted_attributes`]).
    #[serde(default)]
    pub(super) intercepted: Vec<String>,
}

impl TestModuleClass {
    pub(super) fn defines(&self, method: &str) -> bool {
        self.methods.iter().any(|name| name == method)
    }
}

/// The plain module-level classes in `statements` (see the module docs).
pub(super) fn plain_module_classes(statements: &[Stmt]) -> Vec<TestModuleClass> {
    let mut classes = Vec::new();
    let delegate_names = module_delegate_names(statements);
    // Whatever an earlier statement bound, a class after it takes the name.
    let after_star = statements
        .iter()
        .rposition(has_star_import)
        .map_or(statements, |index| &statements[index + 1..]);
    let inert = inert_module_classes(statements);
    for statement in after_star {
        let Stmt::ClassDef(class) = statement else {
            continue;
        };
        let name = class.name.as_str();
        let only_object_base = class
            .bases
            .iter()
            .all(|base| matches!(base, Expr::Name(base) if base.id.as_str() == "object"));
        // `@dataclass` writes its own methods, none of which this reading sees,
        // but it leaves a store on an instance alone.
        let dataclass = !class.decorator_list.is_empty();
        if !class
            .decorator_list
            .iter()
            .all(|decorator| is_standard_dataclass(statements, decorator))
            || !class.keywords.is_empty()
            || !only_object_base
            || module_binds_name_elsewhere(after_star, name, statement)
        {
            continue;
        }
        let defined: Vec<(&str, &[Stmt])> = class
            .body
            .iter()
            .filter_map(|member| match member {
                Stmt::FunctionDef(function) => {
                    Some((function.name.as_str(), function.body.as_slice()))
                }
                Stmt::AsyncFunctionDef(function) => {
                    Some((function.name.as_str(), function.body.as_slice()))
                }
                _ => None,
            })
            .collect();
        // One method that may reach the owner (directly, or through `self`)
        // makes every method of the class a possible path to it.
        let methods = match &delegate_names {
            Some(delegate_names)
                if !dataclass
                    && !defined
                        .iter()
                        .any(|(_, body)| may_delegate(body, delegate_names, &inert)) =>
            {
                defined
                    .iter()
                    .map(|(method, _)| method.to_string())
                    .collect()
            }
            _ => Vec::new(),
        };
        classes.push(TestModuleClass {
            name: name.to_string(),
            methods,
            intercepted: intercepted_attributes(&class.body),
        });
    }
    classes
}

/// Whether `decorator` is the standard library's `dataclass`, bare or called
/// with options, under its own name, which the module binds only once.
fn is_standard_dataclass(statements: &[Stmt], decorator: &Expr) -> bool {
    let decorator = match decorator {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    let imports = |name: &str, from: bool| {
        let import = statements.iter().find(|statement| match statement {
            Stmt::ImportFrom(import) if from => {
                import.module.as_deref() == Some("dataclasses")
                    && import.level.is_none_or(|level| level.to_u32() == 0)
                    && import
                        .names
                        .iter()
                        .any(|alias| alias.name.as_str() == name && alias.asname.is_none())
            }
            Stmt::Import(import) if !from => import
                .names
                .iter()
                .any(|alias| alias.name.as_str() == name && alias.asname.is_none()),
            _ => false,
        });
        import.is_some_and(|import| {
            !binds_elsewhere(statements, name, import) && !statements.iter().any(has_star_import)
        })
    };
    match decorator {
        Expr::Name(name) => name.id.as_str() == "dataclass" && imports("dataclass", true),
        Expr::Attribute(attribute) => {
            attribute.attr.as_str() == "dataclass"
                && matches!(attribute.value.as_ref(), Expr::Name(module)
                    if module.id.as_str() == "dataclasses")
                && imports("dataclasses", false)
                && !stores_attribute(statements, "dataclass")
        }
        _ => false,
    }
}

/// Whether any statement but `import`, at any depth, binds `name`.
fn binds_elsewhere(statements: &[Stmt], name: &str, import: &Stmt) -> bool {
    let mut found = false;
    super::module_constants::visit_statements(statements, &mut |statement| {
        found |= module_binds_name_elsewhere(std::slice::from_ref(statement), name, import)
            || matches!(statement, Stmt::Global(global)
                if global.names.iter().any(|other| other.as_str() == name));
    });
    found
}

/// Whether a statement assigns an attribute called `name`.
fn stores_attribute(statements: &[Stmt], name: &str) -> bool {
    let is_it = |target: &Expr| matches!(target, Expr::Attribute(attribute) if attribute.attr.as_str() == name);
    let mut found = false;
    super::module_constants::visit_statements(statements, &mut |statement| {
        found |= match statement {
            Stmt::Assign(assign) => assign.targets.iter().any(is_it),
            Stmt::AnnAssign(assign) => is_it(&assign.target),
            _ => false,
        };
    });
    found
}

/// Whether `statement` is or holds `from x import *`.
fn has_star_import(statement: &Stmt) -> bool {
    let mut star = false;
    super::module_constants::visit_statements(std::slice::from_ref(statement), &mut |inner| {
        star |= matches!(inner, Stmt::ImportFrom(import)
            if import.names.iter().any(|alias| alias.name.as_str() == "*"));
    });
    star
}

/// The attributes whose store on an instance runs code of the class: a
/// property (its setter may raise), a name the class body binds to a call
/// (which may build a descriptor), or `*` when the class defines
/// `__setattr__` or `__setitem__`.
pub(super) fn intercepted_attributes(members: &[Stmt]) -> Vec<String> {
    let mut names = Vec::new();
    for member in members {
        match member {
            Stmt::FunctionDef(function) => {
                if matches!(function.name.as_str(), "__setattr__" | "__setitem__") {
                    names.push("*".to_string());
                } else if !function.decorator_list.is_empty() {
                    names.push(function.name.to_string());
                }
            }
            Stmt::Assign(assign) if !matches!(*assign.value, Expr::Constant(_)) => {
                for target in &assign.targets {
                    assigned_names(target, &mut names);
                }
            }
            Stmt::AnnAssign(assign)
                if assign
                    .value
                    .as_ref()
                    .is_some_and(|value| !matches!(**value, Expr::Constant(_))) =>
            {
                assigned_names(&assign.target, &mut names);
            }
            _ => {}
        }
    }
    names
}

/// The module-level names a method body could reach the owner through: every
/// imported binding and every module-level function. `None` for a star import,
/// which can bind any name.
fn module_delegate_names(statements: &[Stmt]) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for statement in statements {
        match statement {
            Stmt::Import(import) => names.extend(import.names.iter().map(|alias| {
                alias.asname.as_ref().map_or_else(
                    || alias.name.split('.').next().unwrap_or_default().to_string(),
                    |asname| asname.to_string(),
                )
            })),
            Stmt::ImportFrom(import) => {
                for alias in &import.names {
                    if alias.name.as_str() == "*" {
                        return None;
                    }
                    names.push(
                        alias
                            .asname
                            .as_ref()
                            .map_or_else(|| alias.name.to_string(), |asname| asname.to_string()),
                    );
                }
            }
            Stmt::FunctionDef(function) => names.push(function.name.to_string()),
            Stmt::AsyncFunctionDef(function) => names.push(function.name.to_string()),
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    assigned_names(target, &mut names);
                }
            }
            Stmt::AnnAssign(assign) => assigned_names(&assign.target, &mut names),
            Stmt::AugAssign(assign) => assigned_names(&assign.target, &mut names),
            _ => {}
        }
    }
    Some(names)
}

fn assigned_names(target: &Expr, names: &mut Vec<String>) {
    match target {
        Expr::Name(name) => names.push(name.id.to_string()),
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .for_each(|element| assigned_names(element, names)),
        Expr::List(list) => list
            .elts
            .iter()
            .for_each(|element| assigned_names(element, names)),
        Expr::Starred(starred) => assigned_names(&starred.value, names),
        _ => {}
    }
}

/// Module-level classes whose construction runs no code of the module: no
/// decorators, keywords or bases other than `object`, and no method defined
/// in the body (`class FakeResponse: status_code = 200`).
fn inert_module_classes(statements: &[Stmt]) -> Vec<String> {
    statements
        .iter()
        .filter_map(|statement| match statement {
            Stmt::ClassDef(class)
                if class.decorator_list.is_empty()
                    && class.keywords.is_empty()
                    && class.bases.iter().all(
                        |base| matches!(base, Expr::Name(base) if base.id.as_str() == "object"),
                    )
                    && !class.body.iter().any(|member| {
                        matches!(
                            member,
                            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
                        )
                    })
                    && !module_binds_name_elsewhere(statements, class.name.as_str(), statement) =>
            {
                Some(class.name.to_string())
            }
            _ => None,
        })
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
fn may_delegate(body: &[Stmt], delegate_names: &[String], inert: &[String]) -> bool {
    let mut delegates = false;
    visit_exprs_in_statements(body, &mut |expr| match expr {
        Expr::Name(name) => {
            delegates |= delegate_names.iter().any(|known| known == name.id.as_str());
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
    });
    delegates
}

/// Whether a module-level statement other than `class_def` binds `name`: a
/// second class or function definition, an import or an assignment.
fn module_binds_name_elsewhere(statements: &[Stmt], name: &str, class_def: &Stmt) -> bool {
    let target_is =
        |target: &Expr| matches!(target, Expr::Name(target) if target.id.as_str() == name);
    statements
        .iter()
        .filter(|statement| !std::ptr::eq(*statement, class_def))
        .any(|statement| match statement {
            Stmt::ClassDef(other) => other.name.as_str() == name,
            Stmt::FunctionDef(other) => other.name.as_str() == name,
            Stmt::AsyncFunctionDef(other) => other.name.as_str() == name,
            Stmt::Import(import) => import.names.iter().any(|alias| {
                alias.asname.as_ref().map_or_else(
                    || alias.name.split('.').next() == Some(name),
                    |asname| asname.as_str() == name,
                )
            }),
            Stmt::ImportFrom(import) => import.names.iter().any(|alias| {
                alias.name.as_str() == "*"
                    || alias
                        .asname
                        .as_ref()
                        .map_or(alias.name.as_str() == name, |asname| {
                            asname.as_str() == name
                        })
            }),
            Stmt::Assign(assign) => assign.targets.iter().any(target_is),
            Stmt::AnnAssign(assign) => target_is(&assign.target),
            Stmt::AugAssign(assign) => target_is(&assign.target),
            _ => false,
        })
}

#[cfg(test)]
mod tests;
