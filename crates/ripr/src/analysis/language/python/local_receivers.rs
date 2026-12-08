//! Classes a test module defines itself, read so that a `.method(` call on an
//! instance of one of them is not mistaken for a call of a same-named owner
//! method (#17644: `FakeClient().get("/")` is not `StatusView.get`).
//!
//! Only a plain class qualifies: defined once at module level, with no
//! decorators, no base other than `object`, no class keywords, and a module
//! that does not also import or assign its name. Its directly defined methods
//! are the methods an instance of it dispatches to; with no base there is no
//! inherited owner method behind them.

use rustpython_parser::ast::{Expr, Stmt};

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
    let mut classes = Vec::new();
    for statement in statements {
        let Stmt::ClassDef(class) = statement else {
            continue;
        };
        let name = class.name.as_str();
        let only_object_base = class
            .bases
            .iter()
            .all(|base| matches!(base, Expr::Name(base) if base.id.as_str() == "object"));
        if !class.decorator_list.is_empty()
            || !class.keywords.is_empty()
            || !only_object_base
            || module_binds_name_elsewhere(statements, name, statement)
        {
            continue;
        }
        let methods = class
            .body
            .iter()
            .filter_map(|member| match member {
                Stmt::FunctionDef(function) => Some(function.name.to_string()),
                Stmt::AsyncFunctionDef(function) => Some(function.name.to_string()),
                _ => None,
            })
            .collect();
        classes.push(TestModuleClass {
            name: name.to_string(),
            methods,
        });
    }
    classes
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
