//! Whether an assertion sees that the owner returns something else (#21980).
//!
//! `assert evens([1, 2]) == [2]` does. `assert len(evens([1, 2])) == 1` does
//! not: both versions of the condition find one item. The assertion is
//! evaluated with each of the two results; where its expected side cannot be
//! read, the side that holds the result must come out different. Anything
//! else is no answer.

use super::{Difference, ListRun, Machine, Value, equal, returned, truth};
use crate::analysis::language::python::boundary::CallRow;
use crate::analysis::language::python::related_tests::assignment_count;
use crate::analysis::language::python::sink_alignment::dedent_python;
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
    /// The result of the version the test passes on, and of the other one.
    passes: &'a Value,
    fails: &'a Value,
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

    /// Whether the assertion on the owner call of `row` certainly fails on the
    /// `old` or the new version. No test that holds it passes on that version.
    pub(in super::super) fn fails_on(
        &self,
        row: &CallRow,
        statement: &str,
        callees: &[String],
        old: bool,
    ) -> bool {
        let Some(result) = self.run(row, old).and_then(returned) else {
            return false;
        };
        let subject = Subject::Call(callees);
        let Some(stmt) = parsed(statement) else {
            return false;
        };
        if let Some((left, right)) = equality(&stmt) {
            let place = match (subject.within(left), subject.within(right)) {
                (Some(place), None) | (None, Some(place)) => place,
                _ => return false,
            };
            return match (
                self.evaluate(left, (place, &result)),
                self.evaluate(right, (place, &result)),
            ) {
                (Some(left), Some(right)) => same(&left, &right) == Some(false),
                _ => false,
            };
        }
        let Stmt::Assert(assert) = &stmt else {
            return false;
        };
        subject
            .within(&assert.test)
            .and_then(|place| self.evaluate(&assert.test, (place, &result)))
            .is_some_and(|value| !truth(&value))
    }

    /// Whether the assertion on the owner call of `statement`, or one on the
    /// local that statement assigns, comes out different on the two versions.
    pub(in super::super) fn is_seen(
        &self,
        difference: &Difference,
        statement: &str,
        test: &PythonTest,
        callees: &[String],
        on_old: bool,
    ) -> bool {
        let (passes, fails) = match difference {
            Difference::Raises => return raise_ends_the_test(test, callees),
            Difference::Results { old, new } if on_old => (old, new),
            Difference::Results { old, new } => (new, old),
        };
        let seen = Seen {
            run: self,
            passes,
            fails,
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
                let (Some(passes), Some(fails)) = seen.both(&assign.value, call) else {
                    return false;
                };
                let local = Seen {
                    run: self,
                    passes: &passes,
                    fails: &fails,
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
                    ("assertTrue", [condition, ..]) => self.by_condition(condition, subject),
                    ("assertFalse", [condition, ..]) => {
                        subject.within(condition).is_some_and(|result| {
                            matches!(
                                self.both(condition, result),
                                (Some(passes), Some(fails)) if !truth(&passes) && truth(&fails)
                            )
                        })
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

    /// Whether `condition` holds for the passing result only.
    fn by_condition(&self, condition: &Expr, subject: Subject<'_>) -> bool {
        let Some(result) = subject.within(condition) else {
            return false;
        };
        if let (Some(passes), Some(fails)) = self.both(condition, result) {
            return truth(&passes) && !truth(&fails);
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

    /// Whether `left == right` can hold for the passing result only: the side
    /// with the result comes out different, and the other side is one value,
    /// which is not certainly another one than the passing result.
    fn by_equality(&self, left: &Expr, right: &Expr, subject: Subject<'_>) -> bool {
        let (side, other, result) = match (subject.within(left), subject.within(right)) {
            (Some(result), None) => (left, right, result),
            (None, Some(result)) => (right, left, result),
            _ => return false,
        };
        let (Some(passes), Some(fails)) = self.both(side, result) else {
            return false;
        };
        equal(&passes, &fails) == Some(false)
            && self
                .run
                .evaluate(other, (result, self.passes))
                .is_none_or(|other| same(&passes, &other) != Some(false))
    }

    /// `expr` with the passing and with the failing result in place of `result`.
    fn both(&self, expr: &Expr, result: TextRange) -> (Option<Value>, Option<Value>) {
        (
            self.run.evaluate(expr, (result, self.passes)),
            self.run.evaluate(expr, (result, self.fails)),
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

/// Whether an exception the owner raises gets out of the test, or is what a
/// raises check waits for: no owner call of the test stands in a `try`, in a
/// nested function, or in a `with` that may swallow the exception (#22120).
fn raise_ends_the_test(test: &PythonTest, callees: &[String]) -> bool {
    let source = dedent_python(&test.body_text);
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<test>"), &source) else {
        return false;
    };
    let body = match module.body.as_slice() {
        [Stmt::FunctionDef(function)] => &function.body,
        [Stmt::AsyncFunctionDef(function)] => &function.body,
        _ => &module.body,
    };
    let calls_owner = |stmt: &Stmt| {
        source
            .get(stmt.range().start().to_usize()..stmt.range().end().to_usize())
            .is_none_or(|text| {
                callees
                    .iter()
                    .filter_map(|callee| callee.rsplit('.').next())
                    .any(|name| mentions_word(text, name))
            })
    };
    lets_a_raise_out(body, &calls_owner)
}

fn lets_a_raise_out(body: &[Stmt], calls_owner: &impl Fn(&Stmt) -> bool) -> bool {
    body.iter()
        .filter(|stmt| calls_owner(stmt))
        .all(|stmt| match stmt {
            Stmt::If(inner) => {
                lets_a_raise_out(&inner.body, calls_owner)
                    && lets_a_raise_out(&inner.orelse, calls_owner)
            }
            Stmt::For(inner) => {
                lets_a_raise_out(&inner.body, calls_owner)
                    && lets_a_raise_out(&inner.orelse, calls_owner)
            }
            Stmt::With(inner) => {
                inner.items.iter().all(is_raises_check)
                    && lets_a_raise_out(&inner.body, calls_owner)
            }
            Stmt::Assert(_)
            | Stmt::Assign(_)
            | Stmt::AnnAssign(_)
            | Stmt::AugAssign(_)
            | Stmt::Expr(_)
            | Stmt::Return(_) => true,
            _ => false,
        })
}

/// `pytest.raises(..)`, `raises(..)` or `self.assertRaises[Regex](..)`.
fn is_raises_check(item: &ast::WithItem) -> bool {
    let Expr::Call(call) = &item.context_expr else {
        return false;
    };
    match call.func.as_ref() {
        Expr::Name(name) => name.id.as_str() == "raises",
        Expr::Attribute(method) => matches!(
            method.attr.as_str(),
            "raises" | "assertRaises" | "assertRaisesRegex"
        ),
        _ => false,
    }
}

/// `left` and `right` of `assert left == right` or an `assertEqual` call.
fn equality(stmt: &Stmt) -> Option<(&Expr, &Expr)> {
    match stmt {
        Stmt::Assert(assert) => {
            let Expr::Compare(compare) = assert.test.as_ref() else {
                return None;
            };
            match (compare.ops.as_slice(), compare.comparators.as_slice()) {
                ([CmpOp::Eq], [right]) => Some((&compare.left, right)),
                _ => None,
            }
        }
        Stmt::Expr(expr) => {
            let Expr::Call(call) = expr.value.as_ref() else {
                return None;
            };
            let (Expr::Attribute(method), [left, right, ..]) =
                (call.func.as_ref(), call.args.as_slice())
            else {
                return None;
            };
            matches!(
                method.attr.as_str(),
                "assertEqual" | "assertEquals" | "assertListEqual"
            )
            .then_some((left, right))
        }
        _ => None,
    }
}

/// [`equal`], with no answer for a list beside a tuple: a call's tuple is read
/// as a list.
fn same(left: &Value, right: &Value) -> Option<bool> {
    match (left, right) {
        (Value::List(_), Value::Tuple(_)) | (Value::Tuple(_), Value::List(_)) => None,
        _ => equal(left, right),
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
