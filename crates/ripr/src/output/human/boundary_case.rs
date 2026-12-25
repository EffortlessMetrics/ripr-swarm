//! The boundary case of the selected finding, on one line of the digest (#20297).
//!
//! When ripr cannot tell which side of `a > b` a test reaches, its advice asks
//! the reader to look for the missing input. For an ordering comparison that
//! input needs no knowledge of the tests: `a > b` and `a >= b` differ only
//! where `a == b`. The line names it, and says how to tell whether a test has it
//! without ripr. Real pull requests did not support a list of the hidden
//! findings' cases (#21432), so only the finding on top carries the line.

use crate::domain::{ExposureClass, Finding, LanguageId, SourceCurrentness, StageState};
use std::collections::BTreeSet;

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

    fn names_a_length(&self) -> bool {
        is_length(self.left) || is_length(self.right)
    }
}

fn is_number(operand: &str) -> bool {
    operand.replace('_', "").parse::<f64>().is_ok()
}

/// The comparisons `line` decides on: an `if`, `elif` or `while` condition, a
/// returned or asserted condition, or the condition of `a ? b : c`. Each side of an `and`
/// or `or` is read on its own, and a side that is not one plain spaced
/// comparison names nothing.
fn comparisons(line: &str) -> Vec<Comparison<'_>> {
    let mut text = without_comment(line).trim();
    if let Some((condition, _)) = text.split_once(" ? ") {
        text = condition;
        if let Some((_, value)) = text.rsplit_once(" = ") {
            text = value;
        }
    }
    text = text.trim_start_matches(['}', ' ']);
    let is_loop = text.starts_with("while ");
    for keyword in ["else ", "if ", "elif ", "while ", "return ", "assert "] {
        text = text.strip_prefix(keyword).unwrap_or(text).trim_start();
    }
    text = text.trim_end_matches(['{', ':', ';', ' ']);
    sides(without_parentheses(text))
        .into_iter()
        .filter_map(comparison)
        .filter(|found| !(is_loop && found.names_a_length()))
        .collect()
}

/// Whether `operand` is the length of a collection. A loop bounded by one runs
/// past the end when its operator is wrong, in any test that enters the loop.
fn is_length(operand: &str) -> bool {
    operand.starts_with("len(") && operand.ends_with(')')
        || operand.ends_with(".len()")
        || operand.ends_with(".length")
}

/// `line` without a trailing comment. `//` counts only after `{` or `;`,
/// because it divides in Python, and a `#` after a quote may be text.
fn without_comment(line: &str) -> &str {
    if let Some((code, _)) = line.split_once(" # ")
        && !code.contains(['"', '\''])
    {
        return code;
    }
    match line.split_once(" // ") {
        Some((code, _)) if code.trim_end().ends_with(['{', ';']) => code,
        _ => line,
    }
}

fn without_parentheses(mut text: &str) -> &str {
    text = text.trim();
    while let Some(inner) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .filter(|inner| is_balanced(inner))
    {
        text = inner.trim();
    }
    text
}

/// `text` cut at each connective outside parentheses. Text holding a quote is
/// not cut, because the connective may stand inside it.
fn sides(text: &str) -> Vec<&str> {
    if text.contains(['"', '\'', '`']) {
        return vec![text];
    }
    let mut out = Vec::new();
    let mut rest = text;
    let mut from = 0;
    while let Some((at, connective)) = [" || ", " && ", " or ", " and "]
        .into_iter()
        .filter_map(|word| rest.get(from..)?.find(word).map(|at| (from + at, word)))
        .min()
    {
        let (side, after) = (rest.get(..at), rest.get(at + connective.len()..));
        let (Some(side), Some(after)) = (side, after) else {
            break;
        };
        if is_balanced(side) {
            out.push(side);
            rest = after;
            from = 0;
        } else {
            from = at + connective.len();
        }
    }
    out.push(rest);
    out
}

fn comparison(side: &str) -> Option<Comparison<'_>> {
    let text = without_parentheses(side);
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

/// A finding whose boundary the reader still has to settle: on present code, not
/// credited, and not one a test already sits on (#17344). Only the Rust analysis
/// reports the infection stage as `yes` for a test input at the boundary.
fn is_open(finding: &Finding) -> bool {
    finding.class != ExposureClass::Exposed
        && !matches!(
            finding.source_currentness,
            SourceCurrentness::BaseDeleted
                | SourceCurrentness::MovedOrRenamed
                | SourceCurrentness::UnresolvedSubject
        )
        && !(finding
            .language
            .is_none_or(|language| language == LanguageId::Rust)
            && finding.ripr.infect.state == StageState::Yes)
        && super::triage::uncredited_boundary_test(&finding.evidence).is_none()
}

/// The comparisons of `finding` whose case its Missing check does not name. A
/// lone comparison is matched by any named boundary, because the producer may
/// spell it differently; of several sides only the one it spells the same way.
fn unnamed(finding: &Finding) -> Vec<Comparison<'_>> {
    // A Rust probe holds the bare condition; its old line still says `while`.
    let was_loop = finding
        .probe
        .before
        .as_deref()
        .is_some_and(|before| before.trim_start().starts_with("while "));
    let mut found = comparisons(&finding.probe.expression);
    let lone = found.len() == 1;
    found.retain(|comparison| {
        let case = comparison.case();
        case.chars().count() <= MAX_CASE_CHARS
            && !(was_loop && comparison.names_a_length())
            && !finding
                .activation
                .missing_discriminators
                .iter()
                .any(|missing| {
                    missing.value.contains(case.as_str())
                        || (lone && missing.value.contains(" == "))
                })
    });
    found
}

/// The label and the text of the line, or nothing when no case is left.
pub(super) fn line(finding: &Finding) -> Option<(&'static str, String)> {
    if !is_open(finding) {
        return None;
    }
    let found = unnamed(finding);
    let cases: BTreeSet<String> = found
        .iter()
        .map(|comparison| format!("`{}`", super::escape_terminal_display(&comparison.case())))
        .collect();
    let above = found.iter().any(|one| one.operator.starts_with('>'));
    let below = found.iter().any(|one| one.operator.starts_with('<'));
    let swap = match (above, below) {
        (true, true) => "`>` and `>=` (or `<` and `<=`)",
        (true, false) => "`>` and `>=`",
        (false, true) => "`<` and `<=`",
        (false, false) => return None,
    };
    let (label, test) = match cases.len() {
        1 => ("Case to check", "a test has it if it fails"),
        _ => ("Cases to check", "a test has one if it fails"),
    };
    let cases = cases.into_iter().collect::<Vec<_>>().join(" and ");
    Some((label, format!("{cases}; {test} with {swap} swapped there")))
}

#[cfg(test)]
mod tests;
