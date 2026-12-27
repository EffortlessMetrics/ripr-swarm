//! Whether an assertion sees that the owner returns something else (#21980).
//!
//! `assert evens([1, 2]) == [2]` does. `assert len(evens([1, 2])) == 1` does
//! not: both versions of the condition find one item. The assertion is
//! evaluated with each of the two results; where its expected side cannot be
//! read, the side that holds the result must come out different. Anything
//! else is no answer.

use super::{Difference, ListRun, Machine, Value, equal, truth};
use crate::analysis::language::python::related_tests::assignment_count;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::{PythonTest, admission::mentions_word};
use rustpython_parser::ast::{self, CmpOp, Expr, Mod, Ranged, Stmt, text_size::TextRange};
use std::collections::BTreeMap;
use std::path::Path;

/// Where the owner's result stands in an expression of the test.
#[derive(Clone, Copy)]
enum Subject<'a> {
    /// The call itself, by the names the test calls the owner with.
    Call(&'a [String]),
    /// A local the call was assigned to.
    Local(&'a str),
}

struct Seen<'a> {
    run: &'a ListRun,
    old: &'a Value,
    new: &'a Value,
}

impl ListRun {
    /// The value of a test's expression, with `value` in place of the owner
    /// call or local at its range. A name of the test is not read.
    fn evaluate(&self, expr: &Expr, result: (TextRange, &Value)) -> Option<Value> {
        let (place, value) = result;
        Machine {
            owner: self,
            old: false,
            names: BTreeMap::new(),
            result: Some((place, value.clone())),
            steps: 0,
        }
        .value(expr)
    }

    /// Whether the assertion on the owner call of `statement`, or one on the
    /// local that statement assigns, comes out different on the two versions.
    pub(in super::super) fn is_seen(
        &self,
        difference: &Difference,
        statement: &str,
        test: &PythonTest,
        callees: &[String],
    ) -> bool {
        let Difference::Results { old, new } = difference else {
            return true;
        };
        let seen = Seen {
            run: self,
            old,
            new,
        };
        let subject = Subject::Call(callees);
        match parsed(statement) {
            Some(Stmt::Assign(assign)) => {
                let ([Expr::Name(target)], Some(call)) =
                    (assign.targets.as_slice(), subject.within(&assign.value))
                else {
                    return false;
                };
                let name = target.id.as_str();
                let (Some(old), Some(new)) = seen.both(&assign.value, call) else {
                    return false;
                };
                let local = Seen {
                    run: self,
                    old: &old,
                    new: &new,
                };
                assignment_count(&test.body_text, name) == 1
                    && test
                        .assertions
                        .iter()
                        .filter(|assertion| mentions_word(&assertion.text, name))
                        .filter_map(|assertion| parsed(&assertion.text))
                        .any(|stmt| local.by(&stmt, Subject::Local(name)))
            }
            Some(stmt) => seen.by(&stmt, subject),
            None => false,
        }
    }
}

impl Seen<'_> {
    fn by(&self, stmt: &Stmt, subject: Subject<'_>) -> bool {
        match stmt {
            Stmt::Assert(assert) => self.by_condition(&assert.test, subject),
            Stmt::Expr(expr) => {
                let Expr::Call(call) = expr.value.as_ref() else {
                    return false;
                };
                let Expr::Attribute(method) = call.func.as_ref() else {
                    return false;
                };
                match (method.attr.as_str(), call.args.as_slice()) {
                    ("assertTrue" | "assertFalse", [condition, ..]) => {
                        self.by_condition(condition, subject)
                    }
                    (
                        "assertEqual"
                        | "assertEquals"
                        | "assertListEqual"
                        | "assertSequenceEqual"
                        | "assertTupleEqual"
                        | "assertIs",
                        [left, right, ..],
                    ) => self.by_equality(left, right, subject),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// Whether `condition` holds for one result only.
    fn by_condition(&self, condition: &Expr, subject: Subject<'_>) -> bool {
        let Some(result) = subject.within(condition) else {
            return false;
        };
        if let (Some(old), Some(new)) = self.both(condition, result) {
            return truth(&old) != truth(&new);
        }
        match condition {
            Expr::Compare(compare) => {
                match (compare.ops.as_slice(), compare.comparators.as_slice()) {
                    ([CmpOp::Eq | CmpOp::Is], [right]) => {
                        self.by_equality(&compare.left, right, subject)
                    }
                    _ => false,
                }
            }
            Expr::BoolOp(operation) if matches!(operation.op, ast::BoolOp::And) => operation
                .values
                .iter()
                .any(|value| self.by_condition(value, subject)),
            _ => false,
        }
    }

    /// Whether `left == right` can hold for one result only: the side with the
    /// result comes out different, and the other side is one value.
    fn by_equality(&self, left: &Expr, right: &Expr, subject: Subject<'_>) -> bool {
        let (side, result) = match (subject.within(left), subject.within(right)) {
            (Some(result), None) => (left, result),
            (None, Some(result)) => (right, result),
            _ => return false,
        };
        let (Some(old), Some(new)) = self.both(side, result) else {
            return false;
        };
        equal(&old, &new) == Some(false)
    }

    /// `expr` with the old and with the new result in place of `result`.
    fn both(&self, expr: &Expr, result: TextRange) -> (Option<Value>, Option<Value>) {
        (
            self.run.evaluate(expr, (result, self.old)),
            self.run.evaluate(expr, (result, self.new)),
        )
    }
}

impl Subject<'_> {
    /// The one place in `expr` that holds the result; None when there is none
    /// or more than one, or when an expression is not followed.
    fn within(self, expr: &Expr) -> Option<TextRange> {
        let mut found = Vec::new();
        self.collect(expr, &mut found);
        match found.as_slice() {
            [place] => Some(*place),
            _ => None,
        }
    }

    fn collect(self, expr: &Expr, found: &mut Vec<TextRange>) {
        if self.is(expr) {
            found.push(expr.range());
            return;
        }
        match expr {
            Expr::Compare(compare) => {
                self.collect(&compare.left, found);
                compare
                    .comparators
                    .iter()
                    .for_each(|value| self.collect(value, found));
            }
            Expr::BoolOp(operation) => operation
                .values
                .iter()
                .for_each(|value| self.collect(value, found)),
            Expr::UnaryOp(unary) => self.collect(&unary.operand, found),
            Expr::BinOp(operation) => {
                self.collect(&operation.left, found);
                self.collect(&operation.right, found);
            }
            Expr::Subscript(subscript) => {
                self.collect(&subscript.value, found);
                self.collect(&subscript.slice, found);
            }
            Expr::Call(call) => call
                .args
                .iter()
                .for_each(|value| self.collect(value, found)),
            Expr::List(ast::ExprList { elts, .. }) | Expr::Tuple(ast::ExprTuple { elts, .. }) => {
                elts.iter().for_each(|value| self.collect(value, found));
            }
            _ => {}
        }
    }

    fn is(self, expr: &Expr) -> bool {
        match (self, expr) {
            (Subject::Local(local), Expr::Name(name)) => name.id.as_str() == local,
            (Subject::Call(callees), Expr::Call(call)) => {
                let name = match call.func.as_ref() {
                    Expr::Name(name) => name.id.as_str(),
                    Expr::Attribute(method) => method.attr.as_str(),
                    _ => return false,
                };
                callees
                    .iter()
                    .any(|callee| callee.rsplit('.').next() == Some(name))
            }
            _ => false,
        }
    }
}

fn parsed(statement: &str) -> Option<Stmt> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<assertion>"), statement.trim())
    else {
        return None;
    };
    let [stmt] = <[Stmt; 1]>::try_from(module.body).ok()?;
    Some(stmt)
}
