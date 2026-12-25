//! The boundary cases of a change's `<`, `<=`, `>` and `>=` comparisons that
//! ripr neither credits nor names as a Missing check (#20297).
//!
//! When ripr cannot read a test's inputs, its reason explains the limit and
//! names nothing to try, and a right test does not move the answer. The case
//! itself needs no test evidence: a changed `a > b` is told from `a >= b` only
//! where `a == b`. The block names that case for the finding on top and the
//! hidden ones, and says how to tell a sufficient test without ripr.

use crate::domain::{ExposureClass, Finding, SourceCurrentness};
use crate::output::path::human_location_text;
use std::path::Path;

/// Lines listed before the rest is counted.
const MAX_CASES: usize = 5;
/// Longest case shown; a longer one is too much to read as an input to try.
const MAX_CASE_CHARS: usize = 60;

/// One ordering comparison, as written.
#[derive(Debug, PartialEq, Eq)]
struct Comparison<'a> {
    left: &'a str,
    operator: &'static str,
    right: &'a str,
}

impl Comparison<'_> {
    /// The input on which the comparison and its neighbour differ.
    fn case(&self) -> String {
        if is_number(self.left) {
            format!("{} == {}", self.right, self.left)
        } else {
            format!("{} == {}", self.left, self.right)
        }
    }
}

fn is_number(operand: &str) -> bool {
    operand.replace('_', "").parse::<f64>().is_ok()
}

/// The one spaced ordering comparison `line` decides on: an `if`, `elif` or
/// `while` condition, a returned comparison, or the condition of `a ? b : c`.
/// A condition with a second operator, a connective, a quote or a comma is
/// left alone: its boundary is not one plain case.
fn comparison(line: &str) -> Option<Comparison<'_>> {
    let mut text = line.trim();
    if let Some((condition, _)) = text.split_once(" ? ") {
        text = condition;
        if let Some((_, value)) = text.rsplit_once(" = ") {
            text = value;
        }
    }
    text = text.trim_start_matches(['}', ' ']);
    for keyword in ["else ", "if ", "elif ", "while ", "return "] {
        text = text.strip_prefix(keyword).unwrap_or(text).trim_start();
    }
    text = text.trim_end_matches(['{', ':', ';', ' ']);
    while let Some(inner) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .filter(|inner| is_balanced(inner))
    {
        text = inner.trim();
    }
    let mut found = None;
    for operator in ["<=", ">=", "<", ">"] {
        let spaced = format!(" {operator} ");
        if let Some((left, right)) = text.split_once(spaced.as_str()) {
            if found.is_some() {
                return None;
            }
            found = Some(Comparison {
                left: left.trim(),
                operator,
                right: right.trim(),
            });
        }
    }
    found.filter(|found| {
        plain_operand(found.left)
            && plain_operand(found.right)
            && !(is_number(found.left) && is_number(found.right))
    })
}

/// Whether `operand` reads as one value: names, numbers, calls and arithmetic.
fn plain_operand(operand: &str) -> bool {
    !operand.is_empty()
        && is_balanced(operand)
        && !operand.starts_with('!')
        && !operand.contains([
            '"', '\'', '`', ',', '=', '|', '&', '?', ';', '{', '}', '<', '>', ':',
        ])
        && !operand.split_whitespace().any(|word| {
            matches!(
                word,
                "and"
                    | "or"
                    | "not"
                    | "if"
                    | "else"
                    | "for"
                    | "in"
                    | "is"
                    | "as"
                    | "let"
                    | "await"
                    | "yield"
                    | "lambda"
                    | "match"
                    | "const"
                    | "return"
            )
        })
}

fn is_balanced(text: &str) -> bool {
    let mut depth = 0i32;
    text.chars().all(|ch| {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        depth >= 0
    }) && depth == 0
}

/// A finding whose boundary the reader still has to settle: on present code,
/// not credited, and not one an existing test already sits on (#17344).
fn is_open(finding: &Finding) -> bool {
    finding.class != ExposureClass::Exposed
        && !matches!(
            finding.source_currentness,
            SourceCurrentness::BaseDeleted
                | SourceCurrentness::MovedOrRenamed
                | SourceCurrentness::UnresolvedSubject
        )
        && super::triage::uncredited_boundary_test(&finding.evidence).is_none()
}

/// Whether the digest above already prints the case as its Missing check.
fn names_its_case(finding: &Finding) -> bool {
    finding
        .activation
        .missing_discriminators
        .iter()
        .any(|missing| missing.value.contains(" == "))
}

/// How to tell a sufficient test without ripr: the two spellings of one
/// comparison differ only on its boundary, so a test on it fails under one,
/// unless the code gives the same result either way (`if x > 0 { x } else { 0 }`).
fn swap_step(operators: &[&str]) -> String {
    let above = operators.iter().any(|op| op.starts_with('>'));
    let below = operators.iter().any(|op| op.starts_with('<'));
    let swap = match (above, below) {
        (true, true) => "`>` and `>=` (or `<` and `<=`)",
        (true, false) => "`>` and `>=`",
        _ => "`<` and `<=`",
    };
    format!(
        "  A test you add here may not change ripr's answer. To settle it, run it with\n  {swap} swapped on that line: it should fail,\n  unless both give the same result\n"
    )
}

/// The block, or nothing when no such comparison is left. `settled_above`
/// says the digest already prints how to settle the finding on top; the step
/// is then printed only for the other rows.
pub(super) fn block(
    root: &Path,
    selected: &Finding,
    omitted: &[&Finding],
    settled_above: bool,
) -> Option<String> {
    let row = |finding: &Finding| {
        let found = comparison(finding.probe.expression.as_str()).filter(|_| is_open(finding))?;
        let case = found.case();
        (case.chars().count() <= MAX_CASE_CHARS).then(|| {
            (
                human_location_text(root, &finding.probe.location.file),
                finding.probe.location.line,
                case,
                found.operator,
            )
        })
    };
    let top = row(selected).filter(|_| !names_its_case(selected));
    let mut rows: Vec<_> = omitted.iter().filter_map(|finding| row(finding)).collect();
    let others = !rows.is_empty();
    rows.extend(top);
    if rows.is_empty() {
        return None;
    }
    rows.sort();
    rows.dedup();
    let mut out = String::from("\nBoundary cases to test, if no test has them yet:\n");
    for (file, line, case, _) in rows.iter().take(MAX_CASES) {
        out.push_str(&format!(
            "  {file}:{line} `{}`\n",
            super::escape_terminal_display(case)
        ));
    }
    if rows.len() > MAX_CASES {
        out.push_str(&format!("  and {} more\n", rows.len() - MAX_CASES));
    }
    if others || !settled_above {
        let operators: Vec<&str> = rows.iter().map(|(_, _, _, op)| *op).collect();
        out.push_str(&swap_step(&operators));
    }
    Some(out)
}

#[cfg(test)]
mod tests;
