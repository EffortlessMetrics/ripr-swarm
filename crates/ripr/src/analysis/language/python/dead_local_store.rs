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
//! - both values are inert: one parameter name of the owner, one plain
//!   string literal, or numbers, `True`, `False` and `None` (numbers alone
//!   when joined by `+ - * < > = !`), so evaluating either one cannot raise,
//!   call code or yield;
//! - the owner declares the name neither `global` nor `nonlocal`, holds no
//!   nested `def`, `class` or `lambda` (a closure could read the name when
//!   called), no `del`, no mention of `locals`, `vars`, `eval` or `exec`, and
//!   no line where a triple-quoted string opens or closes;
//! - no bracket is open across lines when the changed line or the rebinding
//!   starts, so neither is a keyword argument of a call spread over lines;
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
    let parameters = parameters(owner_lines.get(..=header_end).unwrap_or(&[]));
    let bound = |value: &str| {
        !is_identifier(value) || is_literal_word(value) || parameters.contains(&value)
    };
    if !bound(value) || !plain_store(old).is_some_and(|(_, old_value)| bound(old_value)) {
        return false;
    }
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
    // Bracket depth carried across lines: a `NAME = VALUE` line inside an
    // open call is a keyword argument, not a store (#19856 review).
    let mut open = 0usize;
    for text in owner_lines
        .get(header_end + 1..changed_index)
        .into_iter()
        .flatten()
    {
        open = bracket_depth(open, code(text));
    }
    if open != 0 {
        return false;
    }
    for text in owner_lines.iter().skip(changed_index + 1) {
        let statement = code(text);
        if statement.is_empty() || !mentions_identifier(statement, name) {
            open = bracket_depth(open, statement);
            continue;
        }
        return open == 0
            && indentation(text) == depth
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
        .is_some_and(|first| first == '_' || first.is_alphabetic())
        && chars.all(|c| c == '_' || crate::analysis::is_name_letter(c))
}

/// A value whose evaluation cannot raise, call code or yield: one plain
/// name (the caller admits only a parameter, which is always bound), one
/// plain quoted string, or numbers, `True`, `False` and `None`, where only
/// numbers may be joined by `+ - * < > = !`. An operator beside a name could
/// run a dunder method of whatever the name holds, an operator beside a
/// string or `None` can raise `TypeError`, and a keyword (`yield`, `await`,
/// `lambda`, `not`) suspends or runs code, so none of them counts (#19856
/// review).
fn inert(value: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut previous = ' ';
    let mut word = String::new();
    let mut names = 0usize;
    let mut operators = false;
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
            None if crate::analysis::is_name_letter(c) || c == '_' => word.push(c),
            None => {
                // A prefixed string (`f"..."`, `b'..'`) runs or changes
                // type; only a bare literal counts.
                if (c == '"' || c == '\'')
                    && (crate::analysis::is_name_letter(previous) || previous == '_')
                {
                    return false;
                }
                if !finish_word(&mut word, &mut names) {
                    return false;
                }
                if c == '"' || c == '\'' {
                    quote = Some(c);
                } else if matches!(c, '+' | '-' | '*' | '<' | '>' | '=' | '!') {
                    operators = true;
                } else if c != ' ' {
                    return false;
                }
            }
        }
        previous = c;
    }
    quote.is_none()
        && finish_word(&mut word, &mut names)
        && !value.contains("**")
        && (names == 0 || names == 1 && !operators)
        && !(operators
            && (value.contains(['"', '\''])
                || ["True", "False", "None"]
                    .iter()
                    .any(|word| mentions_identifier(value, word))))
}

fn is_literal_word(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit()) || matches!(word, "True" | "False" | "None")
}

/// The parameter names of the owner's header lines: each top-level item
/// between the first `(` and its `)`, without `*`/`**`, annotation or
/// default. An unreadable header yields no names, which refuses a name value.
fn parameters<'a>(header: &[&'a str]) -> Vec<&'a str> {
    let mut names = Vec::new();
    let mut depth = 0usize;
    let mut started = false;
    let mut item_start = true;
    for text in header {
        let text = code(text);
        for (index, c) in text.char_indices() {
            match c {
                '(' | '[' | '{' => {
                    depth += 1;
                    if depth == 1 && !started {
                        started = true;
                        item_start = true;
                        continue;
                    }
                }
                ')' | ']' | '}' => {
                    depth = depth.saturating_sub(1);
                    if started && depth == 0 {
                        return names;
                    }
                }
                ',' if depth == 1 => {
                    item_start = true;
                    continue;
                }
                _ => {}
            }
            if started && depth == 1 && item_start && (c == '_' || c.is_alphabetic()) {
                item_start = false;
                let rest = text.get(index..).unwrap_or("");
                let end = rest
                    .find(|ch: char| ch != '_' && !crate::analysis::is_name_letter(ch))
                    .unwrap_or(rest.len());
                if let Some(name) = rest.get(..end) {
                    names.push(name);
                }
            } else if started && depth == 1 && item_start && !matches!(c, ' ' | '*') {
                item_start = false;
            }
        }
    }
    Vec::new()
}

/// Ends one word of a value: a number, `True`, `False` or `None` is a
/// literal, another keyword refuses the value, and anything else is a name.
fn finish_word(word: &mut String, names: &mut usize) -> bool {
    let ok = if word.is_empty()
        || word.starts_with(|c: char| c.is_ascii_digit())
        || matches!(word.as_str(), "True" | "False" | "None")
    {
        true
    } else if PYTHON_KEYWORDS.contains(&word.as_str()) {
        false
    } else {
        *names += 1;
        true
    };
    word.clear();
    ok
}

const PYTHON_KEYWORDS: [&str; 35] = [
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

/// A line that could read the name some way the scan does not see.
fn opaque_line(text: &str, name: &str) -> bool {
    let statement = code(text);
    let first = statement.split_whitespace().next().unwrap_or("");
    first == "del"
        || matches!(first, "def" | "async" | "class" | "global" | "nonlocal")
            && (first != "global" && first != "nonlocal" || mentions_identifier(statement, name))
        || mentions_identifier(statement, "lambda")
        || ["locals", "vars", "eval", "exec"]
            .iter()
            .any(|builtin| mentions_identifier(statement, builtin))
        || text.matches("\"\"\"").count() % 2 == 1
        || text.matches("'''").count() % 2 == 1
}

/// The line without its comment and surrounding space. Only a `#` outside
/// quotes starts a comment, so a `#` inside a string hides no read of the
/// name (#19856 review); an unterminated quote keeps the rest of the line.
fn code(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, c) in line.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == open {
                quote = None;
            }
        } else if c == '#' {
            return line.get(..index).unwrap_or(line).trim();
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        }
    }
    line.trim()
}

/// The bracket depth after `statement`, starting from `open`; brackets
/// inside quotes do not count.
fn bracket_depth(mut open: usize, statement: &str) -> usize {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in statement.chars() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if matches!(c, '(' | '[' | '{') {
            open += 1;
        } else if matches!(c, ')' | ']' | '}') {
            open = open.saturating_sub(1);
        }
    }
    open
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
