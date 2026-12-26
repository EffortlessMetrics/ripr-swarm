//! Advice for an edit to the exception types of an `except` clause (#20890).
//!
//! `except (ValueError, TypeError):` narrowed to `except ValueError:` changes
//! what the function does only for an input that raises `TypeError`. Which
//! exception an input raises is not modeled, so the finding stays weak; the
//! advice names that type instead of asking for an assertion on the function's
//! output, which the related test may already have.

use super::truthiness_swap::strip_trailing_comment;

/// The missing line for a changed `except` clause of `owner_name`: the types
/// only one of the two lines names. `None` when either line is not an `except`
/// clause made of plain or dotted names, or both name the same types.
pub(super) fn changed_types_missing(owner_name: &str, old: &str, new: &str) -> Option<String> {
    let (old, new) = (caught_types(old)?, caught_types(new)?);
    let only = |these: &[String], those: &[String]| {
        let mut names = Vec::new();
        for name in these.iter().filter(|name| !those.contains(name)) {
            names.push(format!("`{name}`"));
        }
        names.join(", ")
    };
    let (removed, added) = (only(&old, &new), only(&new, &old));
    let (edit, input) = match (removed.is_empty(), added.is_empty()) {
        (true, true) => return None,
        (false, true) => (format!("no longer names {removed}"), removed),
        (true, false) => (format!("now also names {added}"), added),
        (false, false) => (
            format!("names {added} instead of {removed}"),
            format!("{removed} or {added}"),
        ),
    };
    Some(format!(
        "The changed `except` clause in `{owner_name}` {edit}. ripr does not work out which exception a test input raises, so it cannot tell whether a related test reaches this change. Check that a test makes the `try` body raise {input} and asserts what `{owner_name}` then returns or raises. ripr may keep reporting this change after that test is added, so confirm it by running the test against the old and the new code."
    ))
}

/// The types an `except` line names. A bare `except:` catches `BaseException`.
fn caught_types(line: &str) -> Option<Vec<String>> {
    let clause = strip_trailing_comment(line).trim().strip_prefix("except")?;
    let clause = clause.strip_suffix(':')?;
    let clause = clause.strip_prefix('*').unwrap_or(clause);
    if clause.trim().is_empty() {
        return Some(vec!["BaseException".to_string()]);
    }
    if !clause.starts_with([' ', '(']) {
        return None;
    }
    let clause = clause.trim();
    let types = clause
        .rsplit_once(" as ")
        .map_or(clause, |(types, _)| types)
        .trim();
    let types = types
        .strip_prefix('(')
        .and_then(|inner| inner.strip_suffix(')'))
        .unwrap_or(types);
    let names: Vec<String> = types
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    let plain = |name: &String| {
        name.split('.').all(|part| {
            part.starts_with(|ch: char| ch.is_alphabetic() || ch == '_')
                && part.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
        })
    };
    (!names.is_empty() && names.iter().all(plain)).then_some(names)
}

#[cfg(test)]
mod tests;
