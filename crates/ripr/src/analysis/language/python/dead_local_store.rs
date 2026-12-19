//! A changed plain local store that the owner rebinds before anything reads
//! it (#18742). `code = 20` -> `code = 21`, then `code = 7` and
//! `return {"stable": code}`: no path reads the changed value, so no
//! assertion on the result can tell the versions apart, however exact.
//!
//! Proved only for a narrow shape, and every unknown reads `false`, which
//! keeps the existing credit:
//!
//! - the changed line and its old line are both `NAME = VALUE` for the same
//!   plain name, written as a statement of the owner's own body (not inside
//!   a branch, loop, `try` or `with`), with no `;`;
//! - both values are inert: names, numbers, plain string literals and the
//!   operators `+ - * < > = !` with spaces, so evaluating either one cannot
//!   raise, call code or yield;
//! - the owner declares the name neither `global` nor `nonlocal`, holds no
//!   nested `def`, `class` or `lambda` (a closure could read the name when
//!   called), no `locals()`, `vars(`, `eval(` or `exec(`, and no line where
//!   a triple-quoted string opens or closes;
//! - the first later line that mentions the name is a plain rebinding
//!   `NAME = VALUE` at the same depth, on one line, whose value does not
//!   mention the name.

use super::PythonOwner;
use super::module_constants::mentions_identifier;

/// Whether the changed `line` (1-based, in the file `source`) stores a value
/// into a plain local that the owner rebinds before any read.
pub(super) fn changed_local_rebound_unread(
    source: &str,
    owner: &PythonOwner,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> bool {
    let Some(old) = old_line_text else {
        return false;
    };
    let Some((name, value)) = plain_store(line_text) else {
        return false;
    };
    if !matches!(plain_store(old), Some((old_name, old_value)) if old_name == name && inert(old_value))
        || !inert(value)
        || indentation(old) != indentation(line_text)
    {
        return false;
    }
    let owner_lines: Vec<&str> = source
        .lines()
        .take(owner.end_line)
        .skip(owner.start_line.saturating_sub(1))
        .collect();
    let Some(changed_index) = line.checked_sub(owner.start_line) else {
        return false;
    };
    if owner_lines.get(changed_index).copied() != Some(line_text) {
        return false;
    }
    let depth = indentation(line_text);
    // The header ends at the first line whose code ends with `:`; every body
    // line before the changed one must sit at its depth or deeper, so the
    // changed line is a statement of the body itself.
    let Some(header_end) = owner_lines
        .iter()
        .position(|text| code(text).ends_with(':'))
    else {
        return false;
    };
    if header_end >= changed_index
        || owner_lines
            .get(header_end + 1..changed_index)
            .into_iter()
            .flatten()
            .any(|text| !code(text).is_empty() && indentation(text) < depth)
    {
        return false;
    }
    if owner_lines
        .iter()
        .skip(1)
        .any(|text| opaque_line(text, name))
    {
        return false;
    }
    for text in owner_lines.iter().skip(changed_index + 1) {
        let statement = code(text);
        if statement.is_empty() || !mentions_identifier(statement, name) {
            continue;
        }
        return indentation(text) == depth
            && balanced(statement)
            && !statement.ends_with('\\')
            && plain_store(text).is_some_and(|(rebound, value)| {
                rebound == name && !mentions_identifier(value, name)
            });
    }
    false
}

/// `NAME = VALUE` with one plain-name target and no `;`.
fn plain_store(line: &str) -> Option<(&str, &str)> {
    let statement = code(line);
    if statement.contains(';') {
        return None;
    }
    let (target, value) = statement.split_once('=')?;
    let target = target.trim();
    let value = value.trim();
    if value.starts_with('=') || value.is_empty() || !is_identifier(target) {
        return None;
    }
    Some((target, value))
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

/// A value whose evaluation cannot raise, call code or yield: names,
/// numbers, plain quoted strings and `+ - * < > = !` operators.
fn inert(value: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut previous = ' ';
    for c in value.chars() {
        match quote {
            Some(open) => {
                if c == '\\' {
                    return false;
                }
                if c == open {
                    quote = None;
                }
            }
            None => {
                if c == '"' || c == '\'' {
                    // A prefixed string (`f"..."`, `b'..'`) runs or changes
                    // type; only a bare literal counts.
                    if previous.is_ascii_alphanumeric() || previous == '_' {
                        return false;
                    }
                    quote = Some(c);
                } else if !(c.is_ascii_alphanumeric()
                    || matches!(c, '_' | ' ' | '+' | '-' | '*' | '<' | '>' | '=' | '!'))
                {
                    return false;
                }
            }
        }
        previous = c;
    }
    quote.is_none() && !value.contains("**")
}

/// A line that could read the name some way the scan does not see.
fn opaque_line(text: &str, name: &str) -> bool {
    let statement = code(text);
    let first = statement.split_whitespace().next().unwrap_or("");
    matches!(first, "def" | "async" | "class" | "global" | "nonlocal")
        && (first != "global" && first != "nonlocal" || mentions_identifier(statement, name))
        || mentions_identifier(statement, "lambda")
        || ["locals(", "vars(", "eval(", "exec("]
            .iter()
            .any(|call| statement.contains(call))
        || text.matches("\"\"\"").count() % 2 == 1
        || text.matches("'''").count() % 2 == 1
}

/// The line without its comment and surrounding space. A `#` inside a string
/// ends the code early, which only hides text and so only withholds.
fn code(line: &str) -> &str {
    line.split('#').next().unwrap_or("").trim()
}

fn balanced(statement: &str) -> bool {
    let open = statement.matches(['(', '[', '{']).count();
    let close = statement.matches([')', ']', '}']).count();
    open == close
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

#[cfg(test)]
mod tests;
