//! Owner calls whose result no strong assertion reads (#18243).
//!
//! The boundary rule lists every owner call of a test whose selected
//! assertion is strong. A call on the boundary whose result is thrown away
//! (`cache.expire(3, 3)` as a bare statement), bound to a name no other line
//! of the test mentions, or read only by a weaker assertion
//! (`assertIsNotNone(cache.expire(3, 3))`) places the boundary input without
//! observing what the owner returns there, so it must not activate the
//! boundary for the exact assertion on another call.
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

use super::super::admission::mentions_word;
use super::super::related_tests::PythonRelatedCandidate;
use super::super::source_facts::parse_module_result;
use super::super::{PythonAssertion, PythonTest};
use super::{CallRow, PARAMETRIZE_ROW_MARKER};
use crate::domain::{OracleKind, OracleStrength};
use rustpython_parser::ast::{Expr, Mod, Ranged, Stmt};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub(in crate::analysis::language::python) mod weak_read;
pub(super) use weak_read::ReturnShape;

/// For each row, whether no strong assertion of the test that makes the call
/// reads its result, or one reads it only in a way that says the same for
/// everything the owner `returns` (#20311).
///
/// The tests are placed by line once for all rows: looking for each row's test
/// among all of them took seconds for a file of 1,500 tests (#21963).
pub(super) fn unread_results(
    rows: &[CallRow],
    related_candidates: &[PythonRelatedCandidate<'_>],
    returns: ReturnShape,
) -> Vec<bool> {
    let called: HashSet<(&Path, usize)> = rows.iter().map(place).collect();
    let mut callers: HashMap<(&Path, usize), &PythonTest> = HashMap::new();
    for test in related_candidates.iter().map(|candidate| candidate.test) {
        for line in test.line..test.line + test.body_text.lines().count() {
            let at = (test.file.as_path(), line);
            if called.contains(&at) {
                // Where two tests hold the line, the first one answers.
                callers.entry(at).or_insert(test);
            }
        }
    }
    rows.iter()
        .map(|row| {
            callers.get(&place(row)).is_some_and(|test| {
                discards(row, test, ReturnShape::default()) || discards(row, test, returns)
            })
        })
        .collect()
}

fn place(row: &CallRow) -> (&Path, usize) {
    (row.file.as_path(), row.line)
}

fn discards(row: &CallRow, test: &PythonTest, returns: ReturnShape) -> bool {
    let statement = row
        .text
        .split(PARAMETRIZE_ROW_MARKER)
        .next()
        .unwrap_or(row.text.as_str())
        .trim();
    !nested_in_a_block(test, row.line)
        && statement_discards_result(test, row.line, statement, returns)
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
    returns: ReturnShape,
) -> bool {
    let statement = code_of(statement);
    // A strong assertion recorded on the line observes the call, whatever
    // the line's text looks like beside it.
    if test
        .assertions
        .iter()
        .any(|assertion| assertion.line == line && is_strong(assertion))
    {
        return false;
    }
    // The statement is one of the test's assertions, or the call a
    // callable-form exception assertion makes (`assertRaises(E, owner, 20)`):
    // that assertion's own strength decides.
    if let Some(assertion) = test.assertions.iter().find(|assertion| {
        assertion.line == line
            && (code_of(&assertion.text) == statement
                || assertion.callable_call.as_deref().map(code_of) == Some(statement))
    }) {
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
    // A bound name is unread only when no other line of the test mentions
    // it outside a comment line. `y = x`, a helper call or an assertion the test facts do not
    // record (one that names no owner, such as `assertEqual([], y)`) can
    // carry the result to an observer, and the facts give no strength for
    // such a line, so any mention keeps the call as a witness, except one
    // that no result of this owner could change (#20311).
    let unread = |name: &str| {
        !test.body_text.lines().enumerate().any(|(offset, text)| {
            test.line + offset != line
                && !text.trim_start().starts_with('#')
                && mentions_word(text, name)
                && !weak_read::says_the_same_for_every_result(text, name, test, returns)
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
