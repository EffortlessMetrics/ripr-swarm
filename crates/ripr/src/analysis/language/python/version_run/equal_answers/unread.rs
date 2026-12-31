//! Calls with two answers that the test cannot tell apart (#23542).
//!
//! ```python
//! def f(n):
//!     return n * 3   # was: n * 2
//!
//! def test_f():
//!     assert f(5) > 3
//!     assert f(0) == 0
//! ```
//!
//! `f(5)` is `10` with one line and `15` with the other, and both are more than
//! 3. A call says as little when its result is thrown away, or bound to a name
//! that nothing reads. An assertion counts as blind only when it is run with
//! both answers and holds with each.

use super::super::super::related_tests::builtin_is_shadowed;
use super::super::super::term_activation::PythonTermEvidence;
use super::super::super::{PythonOwner, PythonTest};
use super::super::Value;
use super::SHOWN;
use crate::value_origins::LocatedValueFact as ValueFact;
use rustpython_parser::ast::{self, Expr, Mod, Ranged};
use rustpython_parser::{Mode, parse};

/// The name that holds the answer of one call while an assertion is run.
pub(super) fn result_name(at: usize) -> String {
    format!("ripr_result_{at}")
}

/// Whether the call only prints, in a test that does not look at the output.
pub(super) fn prints(call: &ast::ExprCall, test: &PythonTest, text: &str) -> bool {
    matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "print")
        && !builtin_is_shadowed(test, "print")
        && !["capsys", "capfd", "stdout"]
            .iter()
            .any(|word| text.contains(word))
}

/// What a statement reads of the calls in it.
#[derive(Clone, Copy)]
pub(super) enum Reads<'s> {
    /// Whatever they return.
    All,
    /// Nothing.
    Unread,
    /// Nothing, for a call that is the whole expression.
    Nothing(&'s Expr),
    /// Whether the expression is true.
    Truth(&'s Expr),
    /// What `self.assertGreater(...)` and its kind ask.
    Assertion(&'s ast::ExprCall),
}

impl Reads<'_> {
    /// The expression that has to be true for the test to pass, with
    /// [`result_name`] in the place of each of `calls`. `None` when the test may
    /// read more of the answers, `Some(None)` when it reads nothing.
    pub(super) fn check(self, calls: &[ast::ExprCall], text: &str) -> Option<Option<Expr>> {
        let written = |part: &Expr| -> Option<String> {
            let (mut at, end) = (part.range().start(), part.range().end());
            let slice = |start, end| text.get(usize::from(start)..usize::from(end));
            let mut written = String::from("(");
            for (index, call) in calls.iter().enumerate() {
                let range = call.range();
                if at <= range.start() && range.end() <= end {
                    written.push_str(slice(at, range.start())?);
                    written.push_str(&result_name(index));
                    at = range.end();
                }
            }
            written.push_str(slice(at, end)?);
            written.push(')');
            Some(written)
        };
        let check = match self {
            Self::All => return None,
            Self::Unread => return Some(None),
            Self::Nothing(whole) => {
                let alone = matches!(calls, [call] if call.range() == whole.range());
                return alone.then_some(None);
            }
            Self::Truth(test) => written(test)?,
            Self::Assertion(assertion) => {
                let Expr::Attribute(method) = assertion.func.as_ref() else {
                    return None;
                };
                if !assertion.keywords.is_empty() {
                    return None;
                }
                let operator = match method.attr.as_str() {
                    "assertTrue" => return expression(&written(assertion.args.first()?)?),
                    "assertIsNotNone" => {
                        let value = written(assertion.args.first()?)?;
                        return expression(&format!("{value} is not None"));
                    }
                    "assertIsInstance" => {
                        let [value, kinds, ..] = assertion.args.as_slice() else {
                            return None;
                        };
                        let (value, kinds) = (written(value)?, written(kinds)?);
                        return expression(&format!("isinstance({value}, {kinds})"));
                    }
                    "assertNotEqual" => "!=",
                    "assertGreater" => ">",
                    "assertGreaterEqual" => ">=",
                    "assertLess" => "<",
                    "assertLessEqual" => "<=",
                    "assertIn" => "in",
                    "assertNotIn" => "not in",
                    _ => return None,
                };
                let [left, right, ..] = assertion.args.as_slice() else {
                    return None;
                };
                format!("{} {operator} {}", written(left)?, written(right)?)
            }
        };
        expression(&check)
    }
}

/// The parsed expression.
fn expression(text: &str) -> Option<Option<Expr>> {
    let Mod::Expression(parsed) = parse(text, Mode::Expression, "<check>").ok()? else {
        return None;
    };
    Some(Some(*parsed.body))
}

/// Whether the statement binds one name that `text`, the whole test, spells
/// nowhere else.
pub(super) fn bound_and_unread(assign: &ast::StmtAssign, text: &str) -> bool {
    let [Expr::Name(target)] = assign.targets.as_slice() else {
        return false;
    };
    let name = target.id.as_str();
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| *word == name)
        .count()
        == 1
}

/// One call whose two answers the test cannot tell apart.
pub(super) struct ApartCall {
    /// The call and its answers with the old and with the new line.
    pub(super) shown: Option<(String, String, String)>,
}

impl ApartCall {
    pub(super) fn new(call: Option<String>, before: &Value, after: &Value) -> Self {
        let short = |text: Option<String>| text.filter(|text| text.len() <= SHOWN);
        let shown = || Some((short(call)?, short(before.repr())?, short(after.repr())?));
        Self { shown: shown() }
    }

    /// `alike` says how the calls end that the exact checks read, if there are
    /// any beside this one.
    pub(super) fn evidence(
        &self,
        owner: &PythonOwner,
        alike: Option<&str>,
        observed_values: Vec<ValueFact>,
    ) -> PythonTermEvidence {
        let (discriminator, told) = match &self.shown {
            Some((call, before, after)) => (
                Some(format!("{call} == {after}")),
                format!(
                    "`{call}` returns `{before}` with the old line and `{after}` with the new one, and the test passes with both"
                ),
            ),
            None => (
                None,
                format!(
                    "another call of `{}` gets two answers, and the test passes with both",
                    owner.name
                ),
            ),
        };
        PythonTermEvidence {
            discriminator,
            observed_values,
            reason: match alike {
                Some(alike) => format!("every call an exact check reads {alike}; {told}"),
                None => told.clone(),
            },
            infection: format!("Related tests run the changed line, but {told}."),
        }
    }
}
