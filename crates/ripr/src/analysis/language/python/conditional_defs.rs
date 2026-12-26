//! Functions defined under a statically decided module-level `if` (#9423).
//!
//! `if sys.version_info >= (3, 0): def versioned(): ...` defines `versioned`
//! on every Python 3 interpreter, so a test that calls it runs that body. The
//! owner walk only enumerates top-level definitions, which left the edit with
//! the `<module>` owner and an abstention. This module names the definitions
//! a decided condition makes certain, so they become ordinary function owners.
//!
//! Only a version comparison whose answer does not depend on the interpreter's
//! minor version decides a condition, and only when `sys` is the module's one
//! plain `import sys`. A definition is an owner only when its name has no
//! other live binding: the dead arms of the decided conditions may redefine
//! it (that is the point of the idiom), nothing else may.
//!
//! Every other `def` or `class` under a module-level `if` or `try` is an owner
//! too (#20409, [`conditional_definitions`]). It is graded like a top-level
//! definition only while its name has one binding that can run; otherwise the
//! owner carries the reason and its findings abstain with it. A binding that
//! may not run at all is credited only by a test that fails without the name
//! (`missing_name.rs`, `outside_skip.rs`). `with`, `for`,
//! `while` and `match` blocks keep the `<module>` owner.

mod missing_name;
mod outside_skip;

pub(super) use outside_skip::mark_tests_that_may_be_skipped;

use super::module_constants::ModuleBindingFacts;
use super::type_checking_block::Bindings;
use rustpython_parser::ast::{self, Expr, Stmt};
use serde::{Deserialize, Serialize};

/// The definitions the module's decided `if` statements make certain, in
/// source order.
pub(super) fn live_conditional_functions<'a>(source: &str, module: &'a [Stmt]) -> Vec<&'a Stmt> {
    if !module.iter().any(|stmt| matches!(stmt, Stmt::If(_))) {
        return Vec::new();
    }
    let facts = ModuleBindingFacts::of(source, module);
    if !plain_sys(module, &facts) {
        return Vec::new();
    }
    let mut view: Vec<Stmt> = Vec::new();
    let mut defs: Vec<&'a Stmt> = Vec::new();
    for stmt in module {
        match stmt {
            Stmt::If(if_stmt) => match live_arm(if_stmt) {
                Some(arm) => {
                    for inner in arm {
                        view.push(inner.clone());
                        if matches!(inner, Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_)) {
                            defs.push(inner);
                        }
                    }
                }
                None => view.push(stmt.clone()),
            },
            other => view.push(other.clone()),
        }
    }
    if defs.is_empty() {
        return Vec::new();
    }
    // A name the live view binds more than once, or that a dynamic writer or
    // `global` can rebind, is not certain.
    let live_facts = ModuleBindingFacts::of(source, &view);
    defs.retain(|def| {
        let name = match def {
            Stmt::FunctionDef(function) => function.name.as_str(),
            Stmt::AsyncFunctionDef(function) => function.name.as_str(),
            _ => return false,
        };
        live_facts.bound_once(name)
    });
    defs
}

/// How a module-level definition came to be an owner (#20409).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum ConditionalDefinition {
    /// A top-level definition, or a method or nested def of one.
    #[default]
    Unconditional,
    /// The only binding of its name, under an undecided `if` or in a `try`:
    /// the name may not be defined at all where the tests run.
    Sole,
    /// The only binding of its name, in a block that always runs: a decided
    /// test on `typing.TYPE_CHECKING`, the version or a constant, or `finally`.
    Decided,
    /// Which binding of `name` runs is not established.
    Unestablished { name: String },
    /// `name` may not be defined, and a related test would pass without it.
    MayBeMissing { name: String },
}

/// A `def` or `class` statement and how it is bound.
pub(super) type ConditionalDef<'a> = (&'a Stmt, ConditionalDefinition);

/// The definitions under module-level `if`/`try` blocks, and the top-level
/// definitions such a block may replace, in source order.
pub(super) fn conditional_definitions<'a>(
    source: &str,
    module: &'a [Stmt],
) -> Vec<ConditionalDef<'a>> {
    if !module
        .iter()
        .any(|stmt| matches!(stmt, Stmt::If(_) | Stmt::Try(_) | Stmt::TryStar(_)))
    {
        return Vec::new();
    }
    let conditions = Conditions::of(source, module);
    let facts = ModuleBindingFacts::of(source, &conditions.live_view(module));
    // A module `__getattr__` can supply the name when its branch is skipped.
    let module_getattr = !facts.unbound("__getattr__");
    let mut nested: Vec<Vec<Found<'a>>> = Vec::with_capacity(module.len());
    for stmt in module {
        let mut found = Vec::new();
        if definition_name(stmt).is_none() {
            conditions.find(stmt, Arm::default(), &mut found);
        }
        nested.push(found);
    }
    let mut out = Vec::new();
    for (index, stmt) in module.iter().enumerate() {
        if let Some(name) = definition_name(stmt) {
            let replaced = nested[index + 1..]
                .iter()
                .flatten()
                .any(|found| !found.arm.dead && definition_name(found.stmt) == Some(name));
            if replaced {
                out.push((stmt, unestablished(name)));
            }
            continue;
        }
        for found in &nested[index] {
            // A definition in a branch that never runs is not named; its
            // lines keep the `<module>` owner.
            let Some(name) = definition_name(found.stmt).filter(|_| !found.arm.dead) else {
                continue;
            };
            let binding = if found.arm.main_only
                || module_getattr
                || !facts.bound_once(name)
                || replaces_a_method(found.stmt, &facts)
                || (found.arm.may_not_run && found.arm.decided)
            {
                unestablished(name)
            } else if found.arm.may_not_run {
                ConditionalDefinition::Sole
            } else {
                ConditionalDefinition::Decided
            };
            out.push((found.stmt, binding));
        }
    }
    out
}

fn unestablished(name: &str) -> ConditionalDefinition {
    ConditionalDefinition::Unestablished {
        name: name.to_string(),
    }
}

pub(super) fn definition_name(stmt: &Stmt) -> Option<&str> {
    match stmt {
        Stmt::FunctionDef(function) => Some(function.name.as_str()),
        Stmt::AsyncFunctionDef(function) => Some(function.name.as_str()),
        Stmt::ClassDef(class) => Some(class.name.as_str()),
        _ => None,
    }
}

/// Whether the module assigns an attribute named like a method of the class
/// (`C.method = other`), which would run in the method's place.
fn replaces_a_method(stmt: &Stmt, facts: &ModuleBindingFacts) -> bool {
    matches!(stmt, Stmt::ClassDef(class) if class.body.iter().any(|member| {
        definition_name(member).is_some_and(|name| facts.may_assign_attribute(name))
    }))
}

/// What the enclosing blocks say about a definition.
#[derive(Clone, Copy, Default)]
struct Arm {
    dead: bool,
    /// Reached through a test on a value another file could replace.
    decided: bool,
    /// Under an undecided test, or in a `try` that can leave it out.
    may_not_run: bool,
    /// Under `if __name__ == "__main__":`, which an import does not run.
    main_only: bool,
}

struct Found<'a> {
    stmt: &'a Stmt,
    arm: Arm,
}

/// What the module lets an `if` test be decided from.
struct Conditions {
    plain_sys: bool,
    type_flag: Option<Bindings>,
}

impl Conditions {
    fn of(source: &str, module: &[Stmt]) -> Self {
        Self {
            plain_sys: plain_sys(module, &ModuleBindingFacts::of(source, module)),
            type_flag: Bindings::of(source, module),
        }
    }

    /// `(value, read from a runtime value)` for a decided test.
    fn decide(&self, test: &Expr) -> Option<(bool, bool)> {
        if let Expr::UnaryOp(unary) = test
            && matches!(unary.op, ast::UnaryOp::Not)
        {
            return self
                .decide(&unary.operand)
                .map(|(value, read)| (!value, read));
        }
        if let Expr::Constant(constant) = test {
            return match &constant.value {
                ast::Constant::Bool(value) => Some((*value, false)),
                ast::Constant::None => Some((false, false)),
                ast::Constant::Int(value) => Some((value.to_string() != "0", false)),
                _ => None,
            };
        }
        if self
            .type_flag
            .as_ref()
            .is_some_and(|bindings| bindings.is_flag_test(test))
        {
            return Some((false, true));
        }
        self.plain_sys
            .then(|| decided_version_condition(test))
            .flatten()
            .map(|value| (value, true))
    }

    /// The module without the arms a decided test never runs, so bindings
    /// there do not count against the ones that do.
    fn live_view(&self, statements: &[Stmt]) -> Vec<Stmt> {
        let mut view = Vec::new();
        for stmt in statements {
            match stmt {
                Stmt::If(if_stmt) => match self.decide(&if_stmt.test) {
                    Some((true, _)) => view.extend(self.live_view(&if_stmt.body)),
                    Some((false, _)) => view.extend(self.live_view(&if_stmt.orelse)),
                    None => {
                        let mut kept = if_stmt.clone();
                        kept.body = self.live_view(&if_stmt.body);
                        kept.orelse = self.live_view(&if_stmt.orelse);
                        view.push(Stmt::If(kept));
                    }
                },
                other => view.push(other.clone()),
            }
        }
        view
    }

    fn find<'a>(&self, stmt: &'a Stmt, arm: Arm, out: &mut Vec<Found<'a>>) {
        if definition_name(stmt).is_some() {
            out.push(Found { stmt, arm });
            return;
        }
        let mut block = |statements: &'a [Stmt], arm: Arm| {
            for inner in statements {
                self.find(inner, arm, out);
            }
        };
        match stmt {
            Stmt::If(if_stmt) => {
                let (mut body, mut orelse) = (arm, arm);
                match self.decide(&if_stmt.test) {
                    Some((value, read)) => {
                        body.dead |= !value;
                        orelse.dead |= value;
                        body.decided |= read;
                        orelse.decided |= read;
                    }
                    None => {
                        body.main_only |= reads_name(&if_stmt.test);
                        body.may_not_run = true;
                        orelse.may_not_run = true;
                    }
                }
                block(&if_stmt.body, body);
                block(&if_stmt.orelse, orelse);
            }
            Stmt::Try(try_stmt) => {
                let skippable = Arm {
                    may_not_run: true,
                    ..arm
                };
                block(&try_stmt.body, skippable);
                for ast::ExceptHandler::ExceptHandler(handler) in &try_stmt.handlers {
                    block(&handler.body, skippable);
                }
                block(&try_stmt.orelse, skippable);
                block(&try_stmt.finalbody, arm);
            }
            Stmt::TryStar(try_stmt) => {
                let skippable = Arm {
                    may_not_run: true,
                    ..arm
                };
                block(&try_stmt.body, skippable);
                for ast::ExceptHandler::ExceptHandler(handler) in &try_stmt.handlers {
                    block(&handler.body, skippable);
                }
                block(&try_stmt.orelse, skippable);
                block(&try_stmt.finalbody, arm);
            }
            _ => {}
        }
    }
}

/// Whether `test` compares `__name__`.
fn reads_name(test: &Expr) -> bool {
    let is_name = |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == "__name__");
    matches!(test, Expr::Compare(compare)
        if is_name(&compare.left) || compare.comparators.iter().any(is_name))
}

/// `sys` must be the module's single plain `import sys`, so a condition reads
/// the real interpreter version: neither its receiver nor the version_info
/// attribute may be replaced.
fn plain_sys(module: &[Stmt], facts: &ModuleBindingFacts) -> bool {
    module.iter().any(|stmt| match stmt {
        Stmt::Import(import) => import
            .names
            .iter()
            .any(|alias| alias.name.as_str() == "sys" && alias.asname.is_none()),
        _ => false,
    }) && facts.bound_once("sys")
        && !facts.may_assign_attribute("version_info")
}

/// The name a definition of [`ConditionalDefinition::Sole`] binds at module
/// level: the function's own, or its outermost class's.
fn binding_name(owner: &super::PythonOwner) -> String {
    let path = if owner.class_path.is_empty() {
        &owner.qualified_name
    } else {
        &owner.class_path
    };
    path.split('.').next().unwrap_or_default().to_string()
}

/// The tests that fail when `owner`'s name is not defined, for an owner that
/// may not be. `None` when the owner exists wherever its module does.
pub(super) fn tests_that_need(
    owner: &super::PythonOwner,
    tests: &[super::PythonTest],
) -> Option<Vec<super::PythonTest>> {
    if owner.conditional != ConditionalDefinition::Sole {
        return None;
    }
    let name = binding_name(owner);
    Some(
        tests
            .iter()
            .filter(|test| !test.may_be_skipped && missing_name::fails_without(test, &name))
            .cloned()
            .collect(),
    )
}

/// `owner` with no test graded against it, because the tests that would credit
/// it pass without its name.
pub(super) fn that_may_be_missing(owner: &super::PythonOwner) -> super::PythonOwner {
    let mut missing = owner.clone();
    missing.conditional = ConditionalDefinition::MayBeMissing {
        name: binding_name(owner),
    };
    missing
}

/// Leaves an owner unable to pass evidence on: a definition in a block that
/// may not be the one that runs relates no test to anything it calls.
pub(super) fn drop_call_edges(owner: &mut super::PythonOwner) {
    owner.same_class_callees.clear();
    drop_calls_out_of_the_definition(owner);
}

/// Leaves only the calls between methods of one class. A test that allows for
/// the definition being missing runs none of what it calls elsewhere.
pub(super) fn drop_calls_out_of_the_definition(owner: &mut super::PythonOwner) {
    owner.module_callees.clear();
    owner.opaque_callees.clear();
    owner.route_scope_callees.clear();
    owner.route_scope_awaited_callees.clear();
    owner.value_refs.clear();
    owner.alias_callees.clear();
    owner.local_import_callees.clear();
    owner.module_attribute_callees.clear();
}

/// A foreign module may replace either the callable or the version attribute
/// before this module/test imports it. Such a def is not a certain owner.
///
/// A conditional definition (#20409) stays an owner and records that its
/// binding is not established: another file may supply the name, set
/// `typing.TYPE_CHECKING`, or be the `typing` module that is imported
/// ([`withdraw_decided_by_a_shadowed_typing`]).
pub(super) fn retain_workspace_certain(
    owners: &mut Vec<super::PythonOwner>,
    file: &std::path::Path,
    foreign: &super::module_value::ForeignWrites,
) {
    for owner in owners.iter_mut().filter(|owner| owner.file == file) {
        let flag = match owner.conditional {
            ConditionalDefinition::Sole => false,
            ConditionalDefinition::Decided => true,
            _ => continue,
        };
        let binding = binding_name(owner);
        let flag_replaced = flag
            && (foreign.may_rebind("TYPE_CHECKING", std::path::Path::new("typing.py"))
                || foreign.may_rebind("version_info", std::path::Path::new("sys.py")));
        if flag_replaced || foreign.may_rebind(&binding, file) {
            owner.conditional = unestablished(&binding);
            drop_call_edges(owner);
        }
    }
    owners.retain(|owner| {
        owner.file != file
            || !owner.version_conditional
            || (!foreign.may_rebind(&owner.name, file)
                && !foreign.may_rebind("version_info", std::path::Path::new("sys.py")))
    });
}

/// Withdraws a definition a decided test runs, where a workspace file may be
/// the `typing` module its `TYPE_CHECKING` came from.
pub(super) fn withdraw_decided_by_a_shadowed_typing(
    owners: &mut [super::PythonOwner],
    file: &std::path::Path,
) {
    for owner in owners
        .iter_mut()
        .filter(|owner| owner.file == file && owner.conditional == ConditionalDefinition::Decided)
    {
        owner.conditional = unestablished(&binding_name(owner));
        drop_call_edges(owner);
    }
}

/// The statements of the arm a decided condition chain certainly runs.
fn live_arm(if_stmt: &ast::StmtIf) -> Option<&[Stmt]> {
    match decided_version_condition(&if_stmt.test)? {
        true => Some(if_stmt.body.as_slice()),
        false => match if_stmt.orelse.as_slice() {
            [Stmt::If(next)] => live_arm(next),
            arm => Some(arm),
        },
    }
}

/// Whether a version comparison is decided on every Python 3 interpreter:
/// `sys.version_info >= (3,)` is true, `< (3,)` is false, and a comparison
/// against a Python 2 tuple is decided by the major version alone. A
/// comparison against `(3, 5)` or a later tuple depends on the minor version
/// and stays undecided.
fn decided_version_condition(test: &Expr) -> Option<bool> {
    let Expr::Compare(compare) = test else {
        return None;
    };
    let ([op], [Expr::Tuple(tuple)]) = (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return None;
    };
    let Expr::Attribute(attribute) = compare.left.as_ref() else {
        return None;
    };
    let is_version_info = attribute.attr.as_str() == "version_info"
        && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "sys");
    if !is_version_info {
        return None;
    }
    let parts: Option<Vec<i64>> = tuple
        .elts
        .iter()
        .map(|element| match element {
            Expr::Constant(ast::ExprConstant {
                value: ast::Constant::Int(value),
                ..
            }) => value.to_string().parse::<i64>().ok(),
            _ => None,
        })
        .collect();
    let parts = parts?;
    let (major, rest) = parts.split_first()?;
    if *major == 3 && rest.iter().all(|part| *part == 0) {
        // `(3,)`, `(3, 0)`, `(3, 0, 0)`: every Python 3 is at least this.
        return match op {
            ast::CmpOp::GtE => Some(true),
            ast::CmpOp::Lt => Some(false),
            _ => None,
        };
    }
    if *major <= 2 && !parts.is_empty() {
        // Python 3 is above every Python 2 tuple.
        return match op {
            ast::CmpOp::Gt | ast::CmpOp::GtE => Some(true),
            ast::CmpOp::Lt | ast::CmpOp::LtE => Some(false),
            _ => None,
        };
    }
    None
}

#[cfg(test)]
mod tests;
