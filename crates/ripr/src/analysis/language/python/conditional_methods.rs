//! Methods a class body defines inside an `if` or `try` (#21803).
//!
//! `if tomli_w is not None: def to_toml(self): ...` binds a method like a
//! `def` written directly in the class. The owner walk only enumerated the
//! direct ones, so a changed line of the other kind fell to the class itself
//! and any test of any method of the class credited it.
//!
//! When two branches define the name, a test that calls it does not say which
//! definition ran. Such a definition is marked, and its findings abstain. One
//! case is readable: when every other version only raises, a test that gets a
//! result ran the version that works.
//!
//! `with`, `for`, `while` and `match` blocks and nested classes keep the class
//! as their owner.

use rustpython_parser::ast::{Constant, Expr, ExprConstant, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};

/// The methods of one class body that its `if` and `try` blocks touch.
#[derive(Default)]
pub(super) struct ConditionalMethods<'a> {
    /// `def` statements written inside an `if` or `try`, in source order.
    pub(super) nested: Vec<&'a Stmt>,
    /// Start offsets of the definitions, nested or direct, that another
    /// binding of the same name may replace.
    rivals: BTreeSet<usize>,
}

impl ConditionalMethods<'_> {
    /// Whether another branch may supply the method instead of `definition`.
    pub(super) fn may_be_replaced(&self, definition: &Stmt) -> bool {
        self.rivals.contains(&usize::from(definition.start()))
    }
}

/// One binding of a method name in the class scope.
struct Binding {
    /// The statement list that holds it. Two definitions in one list follow
    /// each other (`@property` and its setter, `@overload` stubs).
    branch: usize,
    /// Start offset of a `def`; `None` for an assignment or an import.
    definition: Option<usize>,
    only_raises: bool,
}

pub(super) fn conditional_methods(class_body: &[Stmt]) -> ConditionalMethods<'_> {
    let mut found = ConditionalMethods::default();
    if !class_body
        .iter()
        .any(|stmt| matches!(stmt, Stmt::If(_) | Stmt::Try(_) | Stmt::TryStar(_)))
    {
        return found;
    }
    let mut bindings: BTreeMap<&str, Vec<Binding>> = BTreeMap::new();
    let mut branches: Vec<&[Stmt]> = vec![class_body];
    let mut next = 0;
    while let Some(&branch) = branches.get(next) {
        for stmt in branch {
            match stmt {
                Stmt::FunctionDef(function) => {
                    if next > 0 {
                        found.nested.push(stmt);
                    }
                    record_definition(
                        &mut bindings,
                        next,
                        stmt,
                        function.name.as_str(),
                        &function.decorator_list,
                        &function.body,
                    );
                }
                Stmt::AsyncFunctionDef(function) => {
                    if next > 0 {
                        found.nested.push(stmt);
                    }
                    record_definition(
                        &mut bindings,
                        next,
                        stmt,
                        function.name.as_str(),
                        &function.decorator_list,
                        &function.body,
                    );
                }
                // `dump = None` marks the method as absent, which no passing
                // call of it survives. Any other value may be a second version.
                Stmt::Assign(assign) if !is_none(&assign.value) => {
                    for target in &assign.targets {
                        if let Expr::Name(name) = target {
                            record_other(&mut bindings, next, name.id.as_str());
                        }
                    }
                }
                Stmt::ImportFrom(import) => {
                    for alias in &import.names {
                        let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                        record_other(&mut bindings, next, bound.as_str());
                    }
                }
                Stmt::If(conditional) => {
                    if !is_type_checking(&conditional.test) {
                        branches.push(&conditional.body);
                    }
                    branches.push(&conditional.orelse);
                }
                Stmt::Try(attempt) => {
                    branches.push(&attempt.body);
                    for handler in &attempt.handlers {
                        let rustpython_parser::ast::ExceptHandler::ExceptHandler(handler) = handler;
                        branches.push(&handler.body);
                    }
                    branches.push(&attempt.orelse);
                    branches.push(&attempt.finalbody);
                }
                Stmt::TryStar(attempt) => {
                    branches.push(&attempt.body);
                    for handler in &attempt.handlers {
                        let rustpython_parser::ast::ExceptHandler::ExceptHandler(handler) = handler;
                        branches.push(&handler.body);
                    }
                    branches.push(&attempt.orelse);
                    branches.push(&attempt.finalbody);
                }
                _ => {}
            }
        }
        next += 1;
    }
    found.nested.sort_by_key(|stmt| stmt.start());
    for versions in bindings.values() {
        for version in versions {
            let Some(start) = version.definition else {
                continue;
            };
            let mut others = versions
                .iter()
                .filter(|other| other.branch != version.branch)
                .peekable();
            if others.peek().is_some()
                && (version.only_raises || others.any(|other| !other.only_raises))
            {
                found.rivals.insert(start);
            }
        }
    }
    found
}

fn record_definition<'a>(
    bindings: &mut BTreeMap<&'a str, Vec<Binding>>,
    branch: usize,
    stmt: &Stmt,
    name: &'a str,
    decorators: &[Expr],
    body: &[Stmt],
) {
    // `@size.setter` extends the property of that name; it is no second version.
    let extends_property = decorators.iter().any(|decorator| {
        matches!(decorator, Expr::Attribute(attribute)
            if matches!(attribute.value.as_ref(), Expr::Name(base) if base.id.as_str() == name))
    });
    if !extends_property {
        bindings.entry(name).or_default().push(Binding {
            branch,
            definition: Some(usize::from(stmt.start())),
            only_raises: only_raises(body),
        });
    }
}

fn record_other<'a>(bindings: &mut BTreeMap<&'a str, Vec<Binding>>, branch: usize, name: &'a str) {
    bindings.entry(name).or_default().push(Binding {
        branch,
        definition: None,
        only_raises: false,
    });
}

/// A body of an optional docstring and one `raise`.
fn only_raises(body: &[Stmt]) -> bool {
    match body {
        [Stmt::Raise(_)] => true,
        [Stmt::Expr(docstring), Stmt::Raise(_)] => {
            matches!(docstring.value.as_ref(), Expr::Constant(_))
        }
        _ => false,
    }
}

fn is_none(value: &Expr) -> bool {
    matches!(
        value,
        Expr::Constant(ExprConstant {
            value: Constant::None,
            ..
        })
    )
}

/// `TYPE_CHECKING` or `typing.TYPE_CHECKING`: a block that never runs.
fn is_type_checking(test: &Expr) -> bool {
    match test {
        Expr::Name(name) => name.id.as_str() == "TYPE_CHECKING",
        Expr::Attribute(attribute) => attribute.attr.as_str() == "TYPE_CHECKING",
        _ => false,
    }
}

#[cfg(test)]
mod tests;
