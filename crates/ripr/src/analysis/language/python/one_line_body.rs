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
//! read once more without the header it shares the line with, and the credit
//! stays only when that reading gives it too.

use super::classify::{ChangeSite, classify_change_for_owner_with_value_origins};
use super::{PythonNoBehaviorContext, PythonOwner, PythonTest};
use crate::domain::{ExposureClass, Finding, Probe};

/// The reading of a credited change without the header of its line, when that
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
    let (old, new) = bodies_under_one_header(lines.0?, lines.1)?;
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
            '#' => return None,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            ':' if depth == 0 => {
                let (header, body) = (line.get(..at)?, line.get(at + 1..)?);
                // `if n := f():`, and a header with its body below.
                if body.starts_with('=') {
                    continue;
                }
                let body = body.trim();
                return (!body.is_empty() && !body.starts_with('#')).then_some((header, body));
            }
            _ => {}
        }
    }
    None
}
