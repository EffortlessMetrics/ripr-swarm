//! #18853: a test body that leaves early under a condition read from the
//! test's own source never runs the assertions after it.
//!
//! ```python
//! class SizeTest(unittest.TestCase):
//!     enabled = False
//!
//!     def test_one(self):
//!         if not self.enabled:
//!             return
//!         self.assertEqual(size(1), "1 Byte")
//! ```
//!
//! The assertion can never fail, so it is no discriminator. A top-level `if`
//! of the test body whose condition evaluates from source alone, and whose
//! taken arm leaves the test (`return`, `raise`, `self.skipTest`,
//! `pytest.skip`, ...), ends the live part of the body: assertions are read
//! from the statements before it and the taken arm up to its exit only. A
//! process exit (`sys.exit`) in the arm does not count, since tests often
//! stub it to return.
//!
//! The condition is evaluated only from literals, `not`, `and`/`or`, a
//! test-local name bound once to a literal before the `if` (the
//! [`sole_body_binding`] rule), and `self.NAME` where the enclosing class
//! body binds `NAME` once to a literal and every other spelling of `NAME` in
//! the file is a `self.NAME` read. Anything else is not evaluated and the
//! assertions stay read, so a condition on the test's own data (`if total <
//! 0: return`) keeps its credit. The class attribute is not read for a mixin
//! member or a class another class of the file subclasses, where a subclass
//! may rebind it, nor when the file spells a dynamic attribute write or
//! lookup (`vars(`, `__dict__`, `setattr(`, `__getattr__`, ...).
//!
//! Known limit: a subclass or a write in another file (`SizeTest.enabled =
//! True` in a conftest) is not seen.

use super::super::module_constants::visit_exprs_in_statements;
use super::super::related_tests::is_python_identifier_char;
use super::super::source_facts::parse_module_result;
use super::super::test_local_literal::sole_body_binding;
use super::compound_exit::literal_truth;
use super::{constant_truth, expr_full_name, statement_exits_test};
use rustpython_parser::ast::{self, Expr, ExprContext, Ranged, Stmt};
use rustpython_parser::text_size::TextSize;
use std::borrow::Cow;
use std::path::Path;

/// What a test body's early-exit condition may be read from.
pub(in super::super) struct ExitScope<'a> {
    pub(in super::super) arguments: &'a ast::Arguments,
    /// The enclosing class body, or None when its attributes are not read
    /// (a module-level test, a mixin member, a subclassed class).
    pub(in super::super) class_body: Option<&'a [Stmt]>,
    pub(in super::super) file: &'a Path,
    pub(in super::super) source: &'a str,
}

/// The statements of `body` that run: the whole body, or the statements
/// before the first top-level `if` that is known to leave the test, followed
/// by its taken arm.
pub(in super::super) fn live_statements<'a>(
    body: &'a [Stmt],
    scope: &ExitScope<'_>,
) -> Cow<'a, [Stmt]> {
    match first_taken_exit(body, scope) {
        Some(exit) => {
            let mut live = body[..exit.index].to_vec();
            live.extend(exit.arm[..=exit.exit_index].iter().cloned());
            Cow::Owned(live)
        }
        None => Cow::Borrowed(body),
    }
}

/// The early exit a test body always takes, named for the repair card and
/// next step when it hides assertions (#19498).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in super::super) struct TakenExit {
    /// 1-based line of the `if` in the test file.
    pub(in super::super) line: usize,
    /// The `if` condition as written (`not self.enabled`).
    pub(in super::super) condition: String,
}

/// The first top-level `if` of `body` that is known to leave the test, as a
/// [`TakenExit`] fact.
pub(in super::super) fn taken_exit(body: &[Stmt], scope: &ExitScope<'_>) -> Option<TakenExit> {
    let exit = first_taken_exit(body, scope)?;
    let start = usize::from(exit.if_stmt.range.start());
    let line = scope.source.get(..start)?.matches('\n').count() + 1;
    let condition = scope
        .source
        .get(
            usize::from(exit.if_stmt.test.range().start())
                ..usize::from(exit.if_stmt.test.range().end()),
        )?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Some(TakenExit { line, condition })
}

struct FirstTakenExit<'a> {
    index: usize,
    if_stmt: &'a ast::StmtIf,
    arm: &'a [Stmt],
    exit_index: usize,
}

fn first_taken_exit<'a>(body: &'a [Stmt], scope: &ExitScope<'_>) -> Option<FirstTakenExit<'a>> {
    for (index, stmt) in body.iter().enumerate() {
        if statement_exits_test(stmt) {
            return None;
        }
        let Stmt::If(if_stmt) = stmt else {
            continue;
        };
        let Some(truth) = condition_truth(&if_stmt.test, if_stmt.range.start(), body, scope) else {
            continue;
        };
        let arm = if truth {
            &if_stmt.body
        } else {
            &if_stmt.orelse
        };
        // Only an exit that cannot be stubbed into returning ends the body,
        // and the arm is live only through that exit: statements after it
        // never run and must not sit beside an earlier `with` block.
        let Some(exit_index) = arm.iter().position(arm_leaves_test) else {
            continue;
        };
        return Some(FirstTakenExit {
            index,
            if_stmt,
            arm,
            exit_index,
        });
    }
    None
}

/// A statement of a taken arm that ends the test: `return`, `raise`, or a
/// test-framework skip or fail. Process exits (`sys.exit`, `os._exit`,
/// `exit`, `quit`) are often stubbed to return in tests, so they do not end
/// the live body here.
fn arm_leaves_test(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Return(_) | Stmt::Raise(_) => true,
        Stmt::Expr(expr) => matches!(
            expr.value.as_ref(),
            Expr::Call(call) if expr_full_name(call.func.as_ref()).is_some_and(|name| matches!(
                name.as_str(),
                "pytest.skip" | "pytest.fail" | "pytest.xfail" | "self.skipTest" | "self.fail"
            ))
        ),
        _ => false,
    }
}

/// Spellings that can set an instance or class attribute without naming it
/// (`vars(self).update(...)`, `self.__dict__[key] = ...`, `setattr(self,
/// key, ...)`) or answer the read dynamically.
const DYNAMIC_ATTRIBUTE_SPELLINGS: [&str; 6] = [
    "vars(",
    "__dict__",
    "setattr(",
    "__setattr__",
    "__getattr__",
    "__getattribute__",
];

fn condition_truth(
    expr: &Expr,
    if_start: TextSize,
    body: &[Stmt],
    scope: &ExitScope<'_>,
) -> Option<bool> {
    if let Some(truth) = literal_truth(expr) {
        return Some(truth);
    }
    match expr {
        Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::Not => {
            condition_truth(&unary.operand, if_start, body, scope).map(|truth| !truth)
        }
        Expr::BoolOp(bool_op) => {
            let values = bool_op
                .values
                .iter()
                .map(|value| condition_truth(value, if_start, body, scope))
                .collect::<Option<Vec<bool>>>()?;
            Some(match bool_op.op {
                ast::BoolOp::And => values.iter().all(|truth| *truth),
                ast::BoolOp::Or => values.iter().any(|truth| *truth),
            })
        }
        Expr::Name(name) if name.ctx == ExprContext::Load => {
            let (binding, value) = sole_body_binding(scope.arguments, body, name.id.as_str())?;
            if binding.end() >= if_start {
                return None;
            }
            constant_truth(value)
        }
        Expr::Attribute(attribute) => class_attribute_truth(attribute, scope),
        _ => None,
    }
}

fn class_attribute_truth(attribute: &ast::ExprAttribute, scope: &ExitScope<'_>) -> Option<bool> {
    let name = attribute.attr.as_str();
    if attribute.ctx != ExprContext::Load || !reads_self(attribute) || name.starts_with("__") {
        return None;
    }
    let first_parameter = scope
        .arguments
        .posonlyargs
        .iter()
        .chain(&scope.arguments.args)
        .next()?;
    if first_parameter.def.arg.as_str() != "self" {
        return None;
    }
    let mut bindings = scope.class_body?.iter().filter_map(|stmt| match stmt {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [Expr::Name(target)] if target.id.as_str() == name => Some(assign.value.as_ref()),
            _ => None,
        },
        _ => None,
    });
    let value = bindings.next()?;
    if bindings.next().is_some() {
        return None;
    }
    let truth = constant_truth(value)?;
    if DYNAMIC_ATTRIBUTE_SPELLINGS
        .iter()
        .any(|spelling| scope.source.contains(spelling))
    {
        return None;
    }
    // Every spelling of the name in the file is the one binding or a
    // `self.NAME` read: no store, deletion, `setattr` string, decorator
    // keyword, other class's attribute or same-named definition.
    let ast::Mod::Module(module) = parse_module_result(scope.file, scope.source).ok()? else {
        return None;
    };
    let mut self_reads = 0usize;
    visit_exprs_in_statements(&module.body, &mut |expr| {
        if let Expr::Attribute(read) = expr
            && read.attr.as_str() == name
            && read.ctx == ExprContext::Load
            && reads_self(read)
        {
            self_reads += 1;
        }
    });
    (identifier_count(scope.source, name) == self_reads + 1).then_some(truth)
}

fn reads_self(attribute: &ast::ExprAttribute) -> bool {
    matches!(attribute.value.as_ref(), Expr::Name(receiver) if receiver.id.as_str() == "self")
}

/// Occurrences of `name` as a whole identifier in `text`, comments and
/// strings included.
fn identifier_count(text: &str, name: &str) -> usize {
    text.match_indices(name)
        .filter(|(start, _)| {
            !text[..*start]
                .chars()
                .next_back()
                .is_some_and(is_python_identifier_char)
                && !text[start + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_python_identifier_char)
        })
        .count()
}

#[cfg(test)]
mod tests;
