//! Owner calls whose result no strong assertion reads (#18243).
//!
//! The boundary rule lists every owner call of a test whose selected
//! assertion is strong. A call on the boundary whose result is thrown away
//! (`cache.expire(3, 3)` as a bare statement), bound to a name no other line
//! of the test mentions, or read only by a weaker assertion
//! (`assertIsNotNone(cache.expire(3, 3))`) places the boundary input without
//! observing what the owner returns there, so it must not activate the
//! boundary for the exact assertion on another call. The same holds for a call
//! in an assertion's failure message (#20517), which Python evaluates only when
//! the assertion fails.
//!
//! The reading is syntactic. It reads only statements of the test body
//! itself (a call nested in a `with pytest.raises(...)`, a loop or any other
//! block keeps its earlier reading) and keeps the call as a witness whenever
//! the statement is anything else: an assertion that is strong, a call nested in
//! a `with`, a loop or another call, an attribute or subscript target, an
//! unpacking the assertions mention, a bound name any other line mentions
//! (`y = x`), or text that does not parse alone. A mention that says the same
//! for everything the owner returns, or only prints it, is not such a read
//! (`weak_read.rs`, #20311).
//!
//! Statements that `;` joins on one line are read one by one, as if each had
//! its own line: a helper's statements stand that way in the test that calls
//! it (`helper_inline.rs`, #21506).

use super::super::admission::mentions_word;
use super::super::related_tests::PythonRelatedCandidate;
use super::super::source_facts::parse_module_result;
use super::super::{PythonAssertion, PythonOwner, PythonTest};
use super::{CallRow, PARAMETRIZE_ROW_MARKER, owner_call_names};
use crate::domain::{OracleKind, OracleStrength};
use rustpython_parser::ast::{BoolOp, CmpOp, Expr, Mod, Ranged, Stmt, StmtAssert};
use std::ops::Range;
use std::path::Path;

pub(in crate::analysis::language::python) mod weak_read;
pub(super) use weak_read::ReturnShape;

/// Whether the result of the call in `row` is read by no strong assertion of
/// the test that makes it.
pub(super) fn result_is_discarded(
    row: &CallRow,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> bool {
    discards(row, related_candidates, ReturnShape::default())
}

/// [`result_is_discarded`], or read only in a way that says the same for
/// everything the owner `returns` (#20311).
pub(super) fn result_is_unread(
    row: &CallRow,
    related_candidates: &[PythonRelatedCandidate<'_>],
    returns: ReturnShape,
) -> bool {
    result_is_discarded(row, related_candidates) || discards(row, related_candidates, returns)
}

fn discards(
    row: &CallRow,
    related_candidates: &[PythonRelatedCandidate<'_>],
    returns: ReturnShape,
) -> bool {
    let shown = row
        .text
        .split(PARAMETRIZE_ROW_MARKER)
        .next()
        .unwrap_or(row.text.as_str())
        .trim();
    related_candidates
        .iter()
        .map(|candidate| candidate.test)
        .find(|test| {
            test.file == row.file
                && (test.line..test.line + test.body_text.lines().count()).contains(&row.line)
        })
        .is_some_and(|test| {
            if in_a_failure_message(test, row) {
                return true;
            }
            if nested_in_a_block(test, row.line) {
                return false;
            }
            // The row shows the whole line, or a window of a long one, so the
            // call's own place says which of the statements makes it.
            let own = joined_statement(test, row.line, row.call_start);
            // The call of `assertRaises(E, owner, 20)` has no place in the body.
            let joined = own.is_some()
                || (row.call_start.is_none()
                    && line_start(test, row.line)
                        .is_some_and(|(_, text)| joined_statements(text).len() > 1));
            statement_discards_result(test, row.line, own.unwrap_or(shown), joined, returns)
        })
}

/// The statement that makes the call at `start`, when `;` joins it to others
/// on a line of the test body's own statements.
pub(in crate::analysis::language::python) fn joined_statement(
    test: &PythonTest,
    line: usize,
    start: Option<usize>,
) -> Option<&str> {
    let call = start?;
    let (line_start, text) = line_start(test, line)?;
    let statements = joined_statements(text);
    if statements.len() < 2 || nested_in_a_block(test, line) {
        return None;
    }
    statements
        .into_iter()
        .find(|(range, _)| (line_start + range.start..line_start + range.end).contains(&call))
        .map(|(_, text)| text)
}

/// Whether `assertion` is the one that `statement` makes, in parentheses or not.
pub(in crate::analysis::language::python) fn makes_assertion(
    statement: &str,
    assertion: &PythonAssertion,
) -> bool {
    let bare = |text: &str| text.trim_matches(['(', ')', ' ']).to_string();
    let text = bare(&assertion.text);
    !text.is_empty() && bare(statement) == text
}

/// Where the line starts in the test's body, and its text.
fn line_start(test: &PythonTest, line: usize) -> Option<(usize, &str)> {
    let text = test
        .body_text
        .split('\n')
        .nth(line.checked_sub(test.line)?)?;
    let start = text.as_ptr().addr() - test.body_text.as_ptr().addr();
    Some((start, text))
}

/// The statements of one physical line, each with its place in it. A line that
/// does not parse alone is one statement.
fn joined_statements(line: &str) -> Vec<(Range<usize>, &str)> {
    let code = line.trim_start();
    let indent = line.len() - code.len();
    if code.contains(';')
        && let Ok(Mod::Module(module)) = parse_module_result(Path::new("<joined-line>"), code)
        && module.body.len() > 1
    {
        return module
            .body
            .iter()
            .filter_map(|stmt| {
                let range = usize::from(stmt.range().start())..usize::from(stmt.range().end());
                let text = code.get(range.clone())?;
                Some((indent + range.start..indent + range.end, text))
            })
            .collect();
    }
    vec![(0..line.len(), line)]
}

/// Whether a strong assertion is known to read the result of the call in
/// `row`: it is that assertion's only owner call, the call's result is bound to
/// a name the assertion mentions, or the test makes no other owner call. This
/// is stricter than `!result_is_discarded`, which keeps every unclear call.
pub(super) fn strong_assertion_reads(
    row: &CallRow,
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> bool {
    if result_is_discarded(row, related_candidates) {
        return false;
    }
    let statement = row
        .text
        .split(PARAMETRIZE_ROW_MARKER)
        .next()
        .unwrap_or(row.text.as_str());
    let first_line = |text: &str| code_of(text.lines().next().unwrap_or(text)).to_string();
    related_candidates
        .iter()
        .map(|candidate| candidate.test)
        .find(|test| {
            test.file == row.file
                && (test.line..test.line + test.body_text.lines().count()).contains(&row.line)
        })
        .is_some_and(|test| {
            // A dotted spelling ends in the owner's name or its alias.
            let mut names = owner_call_names(owner, test, false);
            for name in &mut names {
                if let Some((_, last)) = name.rsplit_once('.') {
                    *name = last.to_string();
                }
            }
            names.sort();
            names.dedup();
            let calls = |text: &str| {
                names
                    .iter()
                    .flat_map(|name| text.match_indices(name.as_str()).map(move |at| (name, at)))
                    .filter(|(name, (at, _))| {
                        let before = text[..*at].chars().next_back();
                        !before.is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
                            && text[at + name.len()..].trim_start().starts_with('(')
                    })
                    .count()
            };
            let holds_the_row = |assertion: &PythonAssertion| {
                let lines = assertion.text.lines().count().max(1);
                assertion.line == row.line && first_line(&assertion.text) == first_line(statement)
                    || (assertion.line..assertion.line + lines).contains(&row.line)
                        && assertion.text.contains(statement.trim())
            };
            let body = test.body_text.split_once(':').map_or("", |(_, body)| body);
            let bound = statement
                .split_once('=')
                .map(|(target, _)| target.trim())
                .filter(|target| {
                    crate::analysis::language::python::static_limits::is_simple_python_identifier(
                        target,
                    )
                });
            calls(body) <= 1
                || test
                    .assertions
                    .iter()
                    .filter(|assertion| is_strong(assertion))
                    .any(|assertion| {
                        if holds_the_row(assertion) {
                            let tested = without_message(&assertion.text);
                            calls(tested) == 1 || compares_every_operand(&assertion.text)
                        } else {
                            calls(statement) == 1
                                && bound.is_some_and(|name| {
                                    let tested = without_message(&assertion.text);
                                    if calls(tested) == 0 {
                                        mentions_word(tested, name)
                                    } else {
                                        assertion.line > row.line
                                            && binds_only_the_call(statement, name, &names)
                                            && mentioned_twice(test, name)
                                            && compares_name(&assertion.text, name)
                                    }
                                })
                        }
                    })
        })
}

/// The one `assert` the text holds, or None.
fn sole_assert(text: &str) -> Option<StmtAssert> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<assertion>"), text) else {
        return None;
    };
    match <[Stmt; 1]>::try_from(module.body) {
        Ok([Stmt::Assert(assertion)]) => Some(assertion),
        _ => None,
    }
}

/// An assertion's text up to its failure message.
fn without_message(text: &str) -> &str {
    let text = text.trim();
    sole_assert(text)
        .and_then(|assertion| text.get(..usize::from(assertion.msg?.range().start())))
        .unwrap_or(text)
}

/// Whether the call is made only by an assertion's failure message.
fn in_a_failure_message(test: &PythonTest, row: &CallRow) -> bool {
    let Some(call) = row.call_start else {
        return false;
    };
    test.assertions.iter().any(|assertion| {
        assertion.source_range.is_some_and(|range| {
            let (start, end) = (usize::from(range.start()), usize::from(range.end()));
            (start..end).contains(&call)
                && test
                    .body_text
                    .get(start..end)
                    .is_some_and(|text| call - start >= without_message(text).len())
        })
    })
}

/// Whether the statement is `name = pick(...)` and nothing else.
fn binds_only_the_call(statement: &str, name: &str, owner_names: &[String]) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<call-row>"), statement.trim())
    else {
        return false;
    };
    let [Stmt::Assign(assign)] = module.body.as_slice() else {
        return false;
    };
    let is_owner = |found: &str| owner_names.iter().any(|name| name == found);
    matches!(assign.targets.as_slice(), [Expr::Name(target)] if target.id.as_str() == name)
        && matches!(assign.value.as_ref(), Expr::Call(call) if match call.func.as_ref() {
            Expr::Name(callee) => is_owner(callee.id.as_str()),
            Expr::Attribute(callee) => is_owner(callee.attr.as_str()),
            _ => false,
        })
}

/// Whether the test's text holds `name` twice, where the call's result is bound
/// and where the assertion compares it, so that nothing binds or changes it in
/// between.
fn mentioned_twice(test: &PythonTest, name: &str) -> bool {
    test.body_text
        .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
        .filter(|word| *word == name)
        .count()
        == 2
}

fn and_operands(assertion: &StmtAssert) -> &[Expr] {
    match assertion.test.as_ref() {
        Expr::BoolOp(joined) if joined.op == BoolOp::And => &joined.values,
        test => std::slice::from_ref(test),
    }
}

/// Whether one `and` operand of the `assert` compares `name` itself with a
/// constant for equality.
fn compares_name(text: &str, name: &str) -> bool {
    let is_name = |side: &Expr| matches!(side, Expr::Name(found) if found.id.as_str() == name);
    sole_assert(text.trim()).is_some_and(|assertion| {
        and_operands(&assertion).iter().any(|operand| {
            matches!(operand, Expr::Compare(comparison)
            if matches!(comparison.ops.as_slice(), [CmpOp::Eq])
                && comparison.comparators.iter().any(|right| {
                    is_name(&comparison.left) && matches!(right, Expr::Constant(_))
                        || matches!(comparison.left.as_ref(), Expr::Constant(_)) && is_name(right)
                }))
        })
    })
}

/// Whether the text is an `assert` whose every `and` operand is an equality
/// comparison, so that each call in it is compared (`assert (pick(9),
/// pick(1)) == (...)`). A call in the failure message only repeats one.
fn compares_every_operand(text: &str) -> bool {
    let text = text.trim();
    let written =
        |side: &Expr| text.get(usize::from(side.range().start())..usize::from(side.range().end()));
    sole_assert(text).is_some_and(|assertion| {
        and_operands(&assertion).iter().all(|operand| {
            // `f(5) == f(5)` holds whatever the owner returns.
            matches!(operand, Expr::Compare(comparison)
                if matches!(comparison.ops.as_slice(), [CmpOp::Eq | CmpOp::Is])
                    && comparison
                        .comparators
                        .iter()
                        .all(|right| written(right) != written(&comparison.left)))
        })
    })
}

/// Whether the line sits deeper than the test body's own statements: inside
/// a `with pytest.raises(...)`, a loop, a `try` or any other block, whose
/// observer the statement text alone does not show.
fn nested_in_a_block(test: &PythonTest, line: usize) -> bool {
    let indent = |text: &str| text.len() - text.trim_start().len();
    let mut lines = test
        .body_text
        .lines()
        .filter(|text| !text.trim().is_empty() && !text.trim_start().starts_with('#'));
    let Some(def_indent) = lines
        .by_ref()
        .find(|text| {
            let text = text.trim_start();
            text.starts_with("def ") || text.starts_with("async def ")
        })
        .map(indent)
    else {
        return true;
    };
    let Some(body_indent) = lines.map(indent).filter(|depth| *depth > def_indent).min() else {
        return true;
    };
    test.body_text
        .lines()
        .nth(line.saturating_sub(test.line))
        .is_none_or(|text| indent(text) > body_indent)
}

fn is_strong(assertion: &PythonAssertion) -> bool {
    assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
}

/// The statement text without a trailing comment: the text up to the end of
/// its last parsed statement (`f(x)  # see (note)` reads `f(x)`), or the
/// trimmed text when it does not parse alone.
fn code_of(text: &str) -> &str {
    let text = text.trim();
    let end = match parse_module_result(Path::new("<call-row>"), text) {
        Ok(Mod::Module(module)) => module
            .body
            .last()
            .map(|stmt| usize::from(stmt.range().end())),
        _ => None,
    };
    end.and_then(|end| text.get(..end))
        .unwrap_or(text)
        .trim_end()
}

fn statement_discards_result(
    test: &PythonTest,
    line: usize,
    statement: &str,
    joined: bool,
    returns: ReturnShape,
) -> bool {
    let statement = code_of(statement);
    let is_the_statement = |assertion: &PythonAssertion| {
        code_of(&assertion.text) == statement
            || assertion.callable_call.as_deref().map(code_of) == Some(statement)
    };
    // A strong assertion recorded on the line observes the call, whatever
    // the line's text looks like beside it, unless `;` keeps the two apart.
    if test.assertions.iter().any(|assertion| {
        assertion.line == line
            && is_strong(assertion)
            && (!joined || is_the_statement(assertion) || makes_assertion(statement, assertion))
    }) {
        return false;
    }
    // The statement is one of the test's assertions, or the call a
    // callable-form exception assertion makes (`assertRaises(E, owner, 20)`):
    // that assertion's own strength decides.
    if let Some(assertion) = test
        .assertions
        .iter()
        .find(|assertion| assertion.line == line && is_the_statement(assertion))
    {
        // A helper whose kind the facts could not classify (`assert_is_empty`
        // records `OracleKind::Unknown`) may still observe the call, so only
        // an assertion of a known weaker kind discards it.
        return !is_strong(assertion) && assertion.oracle_kind != OracleKind::Unknown;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<call-row>"), statement) else {
        return false;
    };
    let [stmt] = module.body.as_slice() else {
        return false;
    };
    // A bound name is unread only when no other statement of the test mentions
    // it outside a comment line. `y = x`, a helper call or an assertion the test facts do not
    // record (one that names no owner, such as `assertEqual([], y)`) can
    // carry the result to an observer, and the facts give no strength for
    // such a line, so any mention keeps the call as a witness, except one
    // that no result of this owner could change (#20311).
    let unread = |name: &str| {
        !test.body_text.lines().enumerate().any(|(offset, text)| {
            let own_line = test.line + offset == line;
            (!own_line || joined)
                && !text.trim_start().starts_with('#')
                && mentions_word(text, name)
                && joined_statements(text).into_iter().any(|(_, text)| {
                    !(own_line && text == statement)
                        && mentions_word(text, name)
                        && !weak_read::says_the_same_for_every_result(text, name, test, returns)
                })
        })
    };
    match stmt {
        // A bare call statement throws its result away. When the owner call
        // is inside another call's arguments, only a `self.assert*` method the
        // facts did not record as strong (`assertIsNotNone(...)`) discards
        // it, and the builtin `print` whose output the test cannot read: any
        // other callee (`log(...)`, a project helper) may observe it.
        Stmt::Expr(expr) => match expr.value.as_ref() {
            Expr::Call(call) => {
                !passes_a_call(statement, call)
                    || is_unittest_assertion(&call.func)
                    || weak_read::only_prints(call, test, returns)
            }
            _ => false,
        },
        // A result bound to plain names no other line of the test mentions.
        // A call that passes another call's result on (`x = log(owner(3))`)
        // may observe it, so only the owner call itself is discarded.
        Stmt::Assign(assign) => {
            matches!(assign.value.as_ref(), Expr::Call(call) if !passes_a_call(statement, call))
                && assign.targets.iter().all(|target| match target {
                    Expr::Name(name) => unread(name.id.as_str()),
                    _ => false,
                })
        }
        _ => false,
    }
}

/// Whether the arguments of `call` hold another call. Any call inside the
/// arguments, at any depth (`log([cache.expire(3, 3)])`), may be the owner
/// call; a parenthesis after the callee, past any spacing
/// (`cache.expire (3, 3)`), is read as one.
fn passes_a_call(statement: &str, call: &rustpython_parser::ast::ExprCall) -> bool {
    statement
        .get(usize::from(call.func.range().end())..)
        .unwrap_or_default()
        .trim_start()
        .strip_prefix('(')
        .is_none_or(|inner| inner.contains('('))
}

/// Whether `func` is a unittest assertion method on `self`
/// (`self.assertIsNotNone`).
fn is_unittest_assertion(func: &Expr) -> bool {
    match func {
        Expr::Attribute(attribute) => {
            attribute.attr.as_str().starts_with("assert")
                && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "self")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
