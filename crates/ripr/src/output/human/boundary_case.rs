//! The boundary case a first test should include (#20297).
//!
//! In a Python or TypeScript project without tests, the Next step asks for a
//! first test of the changed function and leaves its input to the reader. For a
//! changed ordering comparison one input matters most: `a > b` and `a >= b`
//! differ where `a == b`. The digest names it below the Next step, and only for
//! the one comparison the edit changed: the old line and the new one must agree
//! everywhere else.
//!
//! It stays away as soon as the project may hold a test, because ripr then
//! cannot tell that the case is missing: on 45 real pull requests, all five
//! cases it would have named were tested (#21432). A Rust finding never carries
//! it, since a crate without Rust tests may be tested from Python.

use crate::domain::{Finding, NO_PYTHON_TESTS, NO_TYPESCRIPT_TESTS};

/// Longest case shown; a longer one is too much to read as an input to try.
const MAX_CASE_CHARS: usize = 60;

/// One ordering comparison, as written.
#[derive(Debug, PartialEq, Eq)]
struct Comparison<'a> {
    text: &'a str,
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
/// comparison names nothing. `python` tells which comment and slash rules apply.
fn comparisons(line: &str, python: bool) -> Vec<Comparison<'_>> {
    let mut text = without_comment(line, python).trim();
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
    if may_hold_other_text(text, python) {
        return Vec::new();
    }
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

/// `line` without a trailing comment. `//` divides in Python, and a comment
/// mark after a quote may be text.
fn without_comment(line: &str, python: bool) -> &str {
    let mark = if python { "#" } else { "//" };
    match line.split_once(mark) {
        Some((code, _)) if !code.contains(['"', '\'', '`']) => code,
        _ => line,
    }
}

/// Whether `text` may hold a comment or a regular expression, whose words are
/// no code. In TypeScript every `/` must read as a division: spaced on both
/// sides and after a value.
fn may_hold_other_text(text: &str, python: bool) -> bool {
    if python {
        return text.contains(['#', '\\']);
    }
    text.match_indices('/').any(|(at, _)| {
        let (before, after) = (text.get(..at), text.get(at + 1..));
        let after_value = before
            .and_then(|code| code.strip_suffix(' '))
            .is_some_and(|code| {
                code.ends_with(|last: char| last.is_alphanumeric() || "_$)]".contains(last))
            });
        !(after_value && after.is_some_and(|code| code.starts_with(' ')))
    })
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
                text,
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
                    | "case"
                    | "throw"
                    | "raise"
                    | "typeof"
                    | "void"
                    | "new"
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

/// The comparison the edit from `old` to `new` changed, when the lines agree
/// everywhere outside it. An edit elsewhere, a second changed comparison or a
/// comparison the line repeats leaves open which one is meant, so none is named.
fn changed_comparison<'a>(old: &str, new: &'a str, python: bool) -> Option<Comparison<'a>> {
    let (old, new) = (old.trim(), new.trim());
    let replaced = comparisons(old, python);
    let mut changed = comparisons(new, python).into_iter().filter(|found| {
        new.matches(found.text).count() == 1
            && replaced.iter().any(|earlier| {
                earlier.text != found.text && new.replacen(found.text, earlier.text, 1) == old
            })
    });
    let found = changed.next()?;
    changed.next().is_none().then_some(found)
}

/// The label and the text of the line, or nothing when there is no such case.
/// The two operators give different answers there, but an earlier line or the
/// rest of the condition may take the input first, so the line says `can`.
pub(super) fn line(finding: &Finding) -> Option<(&'static str, String)> {
    if !asks_for_first_test(finding) {
        return None;
    }
    let python = finding
        .recommended_next_step
        .as_deref()
        .is_some_and(|step| step.contains(NO_PYTHON_TESTS));
    let before = finding.probe.before.as_deref()?;
    let found = changed_comparison(before, &finding.probe.expression, python)?;
    let case = found.case();
    if case.chars().count() > MAX_CASE_CHARS {
        return None;
    }
    let pair = if found.operator.starts_with('>') {
        "`>` and `>=`"
    } else {
        "`<` and `<=`"
    };
    let case = super::escape_terminal_display(&case);
    Some((
        "Case to include",
        format!("`{case}`; there {pair} can differ"),
    ))
}

#[cfg(test)]
mod tests;
