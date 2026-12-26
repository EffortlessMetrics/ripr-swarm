//! The boundary case a first test should include (#20297).
//!
//! In a Python or TypeScript project without tests, the Next step asks for a
//! first test of the changed function and leaves its input to the reader. For a
//! changed ordering comparison one input matters most: `a > b` and `a >= b`
//! differ only where `a == b`. The digest names it below the Next step.
//!
//! It stays away as soon as the project may hold a test, because ripr then
//! cannot tell that the case is missing: on 45 real pull requests, all five
//! cases it would have named were tested (#21432). A Rust finding never carries
//! it, since a crate without Rust tests may be tested from Python.

use crate::domain::{Finding, NO_PYTHON_TESTS, NO_TYPESCRIPT_TESTS};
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
    text = parenthesized_head(text).trim_end_matches(['{', ':', ';', ' ']);
    sides(without_parentheses(text))
        .into_iter()
        .filter_map(comparison)
        .filter(|found| !(is_loop && found.names_a_length()))
        .collect()
}

/// The condition of `(x > 3) return 1`: a statement on the line of its `if` is
/// no part of it. `(a) > b` keeps the whole text, as an operator follows.
fn parenthesized_head(text: &str) -> &str {
    let Some(close) = text
        .match_indices(')')
        .map(|(at, _)| at + 1)
        .find(|end| text.get(..*end).is_some_and(is_balanced))
        .filter(|_| text.starts_with('('))
    else {
        return text;
    };
    let (head, rest) = text.split_at(close);
    let starts_statement = rest
        .trim_start()
        .starts_with(|next: char| next == '{' || next.is_alphabetic());
    let continues = ["or ", "and ", "in ", "is ", "as ", "if "]
        .iter()
        .any(|word| rest.trim_start().starts_with(word));
    if starts_statement && !continues {
        head
    } else {
        text
    }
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

/// Whether the finding asks for the first test of a project without any. The
/// producers write that only after they read every source file and found no test
/// and no sign of a test library.
fn asks_for_first_test(finding: &Finding) -> bool {
    finding
        .recommended_next_step
        .as_deref()
        .is_some_and(|step| step.contains(NO_PYTHON_TESTS) || step.contains(NO_TYPESCRIPT_TESTS))
}

/// The label and the text of the line, or nothing when there is no such case.
pub(super) fn line(finding: &Finding) -> Option<(&'static str, String)> {
    if !asks_for_first_test(finding) {
        return None;
    }
    let mut found = comparisons(&finding.probe.expression);
    found.retain(|comparison| comparison.case().chars().count() <= MAX_CASE_CHARS);
    let cases: BTreeSet<String> = found
        .iter()
        .map(|comparison| format!("`{}`", super::escape_terminal_display(&comparison.case())))
        .collect();
    let above = found.iter().any(|one| one.operator.starts_with('>'));
    let below = found.iter().any(|one| one.operator.starts_with('<'));
    let pair = match (above, below) {
        (true, true) => "`>` and `>=` (or `<` and `<=`)",
        (true, false) => "`>` and `>=`",
        (false, true) => "`<` and `<=`",
        (false, false) => return None,
    };
    let label = match cases.len() {
        1 => "Case to include",
        _ => "Cases to include",
    };
    let cases = cases.into_iter().collect::<Vec<_>>().join(" and ");
    Some((label, format!("{cases}; only there do {pair} differ")))
}

#[cfg(test)]
mod tests;
