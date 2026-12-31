//! A changed statement on the line of its `if` (#23490).
//!
//! ```python
//! def pick(n):
//!     if n: return [1, n]      # was: return [n, 1]
//!     return []
//! ```
//!
//! Most rules that take credit away start from `return`, so they did not see
//! this one, and `sorted(pick(3)) == [1, 3]` was credited. The statement is
//! read once more without what shares its line, and the credit stays only when
//! that reading gives it too. A comment behind the statement and another
//! statement before or after it (`k = 1; return [1, n]`) hide it the same way.

use super::classify::{ChangeSite, classify_change_for_owner_with_value_origins};
use super::{PythonNoBehaviorContext, PythonOwner, PythonTest};
use crate::domain::{ExposureClass, Finding, Probe};

/// The reading of a credited change without what shares its line, when that
/// reading gives no credit.
pub(super) fn uncredited_alone(
    credited: &Finding,
    site: ChangeSite<'_>,
    lines: (Option<&str>, &str),
    owners: &[PythonOwner],
    tests: &[PythonTest],
    no_behavior: PythonNoBehaviorContext<'_>,
    source: Option<&str>,
) -> Option<Finding> {
    if credited.class != ExposureClass::Exposed || no_behavior.new_line_in_multiline_string {
        return None;
    }
    let (old, new) = changed_alone(lines.0?, lines.1)?;
    let alone = classify_change_for_owner_with_value_origins(
        site,
        new,
        Some(old),
        owners,
        tests,
        no_behavior,
        source,
        None,
        None,
    )?;
    // The finding still names the line as the file has it.
    (alone.class == ExposureClass::WeaklyExposed).then(|| Finding {
        id: credited.id.clone(),
        probe: Probe {
            family: alone.probe.family.clone(),
            delta: alone.probe.delta.clone(),
            ..credited.probe.clone()
        },
        ..alone
    })
}

/// `return [n, 1]` and `return [1, n]` of `if n: return [n, 1]` and
/// `if n: return [1, n]`, when the header is the same on both lines.
pub(super) fn bodies_under_one_header<'a>(
    old: &'a str,
    new: &'a str,
) -> Option<(&'a str, &'a str)> {
    let (old_header, old) = split_header(old)?;
    let (new_header, new) = split_header(new)?;
    (old_header == new_header).then_some((old, new))
}

/// The header of a compound statement up to its colon, and what follows it.
pub(super) fn split_header(line: &str) -> Option<(&str, &str)> {
    const COMPOUND: [&str; 14] = [
        "async", "case", "class", "def", "elif", "else", "except", "finally", "for", "if", "match",
        "try", "while", "with",
    ];
    let line = line.trim();
    let word = line
        .split(|letter: char| !letter.is_ascii_alphabetic())
        .next()?;
    if !COMPOUND.contains(&word) {
        return None;
    }
    // `if n := f():`, and a header with its body below.
    let colon = marks(line).into_iter().find(|(at, mark)| {
        *mark == ':'
            && line
                .get(at + 1..)
                .is_some_and(|rest| !rest.starts_with('='))
    })?;
    let (header, body) = (line.get(..colon.0)?, line.get(colon.0 + 1..)?.trim());
    (!body.is_empty() && !body.starts_with('#')).then_some((header, body))
}

/// The changed statement of each line, when it shares the line with an
/// unchanged header, with other statements or with a comment.
pub(super) fn changed_alone<'a>(old: &'a str, new: &'a str) -> Option<(&'a str, &'a str)> {
    let code = (without_comment(old), without_comment(new));
    let body = bodies_under_one_header(code.0, code.1).unwrap_or(code);
    let alone = only_changed_statement(body.0, body.1).unwrap_or(body);
    (alone != (old.trim(), new.trim())).then_some(alone)
}

/// `return [1, n]` of `return [1, n]  # smallest first`.
fn without_comment(line: &str) -> &str {
    let comment = marks(line).into_iter().find(|(_, mark)| *mark == '#');
    comment
        .and_then(|(at, _)| line.get(..at))
        .unwrap_or(line)
        .trim()
}

/// `return [n, 1]` and `return [1, n]` of `k = 1; return [n, 1]` and
/// `k = 1; return [1, n]`.
fn only_changed_statement<'a>(old: &'a str, new: &'a str) -> Option<(&'a str, &'a str)> {
    let (old, new) = (statements(old), statements(new));
    if old.len() != new.len() {
        return None;
    }
    let mut changed = old.into_iter().zip(new).filter(|(old, new)| old != new);
    let only = changed.next()?;
    changed.next().is_none().then_some(only)
}

fn statements(line: &str) -> Vec<&str> {
    let mut from = 0;
    let mut found = Vec::new();
    for (at, _) in marks(line).into_iter().filter(|(_, mark)| *mark == ';') {
        found.extend(line.get(from..at));
        from = at + 1;
    }
    found.extend(line.get(from..));
    found.iter_mut().for_each(|part| *part = part.trim());
    found
}

/// Each `:` and `;` of the line that stands in no bracket and no text, and the
/// `#` that starts its comment. Empty when the brackets do not pair up.
fn marks(line: &str) -> Vec<(usize, char)> {
    let mut found = Vec::new();
    let (mut depth, mut quote, mut escaped) = (0usize, None, false);
    for (at, letter) in line.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if letter == '\\' {
                escaped = true;
            } else if letter == open {
                quote = None;
            }
            continue;
        }
        match letter {
            '"' | '\'' => quote = Some(letter),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => match depth.checked_sub(1) {
                Some(outer) => depth = outer,
                None => return Vec::new(),
            },
            '#' => {
                found.push((at, letter));
                break;
            }
            ':' | ';' if depth == 0 => found.push((at, letter)),
            _ => {}
        }
    }
    found
}
