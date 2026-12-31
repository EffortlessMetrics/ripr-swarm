//! An edit of one field that a function sets on an object it was given and
//! hands back (#23224).
//!
//! ```ts
//! export function withLimit(o) {
//!   o.limit = 3;      // was 2
//!   return o;
//! }
//! ```
//!
//! The result holds the edited field as `return { ...o, limit: 3 }` would, so
//! a check of `withLimit(x).name` cannot notice the edit.

use super::classifier::ts_mask_literals_and_comments;
use super::probe_shape::{TypeScriptChangedField, field_text_may_write};

/// The field that `new_line` sets on a parameter of the function `source`, when
/// every `return` hands that object back and nothing else reads the field.
pub(crate) fn ts_changed_parameter_field(
    source: Option<&str>,
    params: &[String],
    old_line: Option<&str>,
    new_line: &str,
) -> Option<Vec<TypeScriptChangedField>> {
    let (target, key, value) = field_write(new_line)?;
    let (old_target, old_key, old_value) = field_write(old_line?)?;
    if (target, key) != (old_target, old_key) || !params.iter().any(|param| param == target) {
        return None;
    }
    let source = ts_mask_literals_and_comments(source?);
    // A function inside this one may run later, or return something else.
    if source.matches("=>").count() + words(&source, "function").len() > 1
        || source.contains("`")
        || member_count(&source, key) != 1
    {
        return None;
    }
    let mut declared = false;
    let mut returned = 0;
    for at in words(&source, target) {
        let after = source[at + target.len()..].trim_start();
        let before = source[..at].trim_end();
        if !std::mem::replace(&mut declared, true) || is_plain_member(after) {
            continue;
        }
        let ends = after.is_empty() || after.starts_with([';', '}']) || {
            let rest = &source[at + target.len()..];
            rest.trim_start_matches([' ', '\t', '\r']).starts_with('\n')
                && after.starts_with(|next: char| next.is_alphabetic())
        };
        if !ends || !before.ends_with("return") {
            return None;
        }
        returned += 1;
    }
    (returned > 0 && words(&source, "return").len() == returned).then(|| {
        vec![TypeScriptChangedField {
            key: key.to_string(),
            value: value.to_string(),
            old_value: old_value.to_string(),
        }]
    })
}

/// `o.limit = 3;` as `("o", "limit", "3")`.
fn field_write(line: &str) -> Option<(&str, &str, &str)> {
    let (place, value) = line.trim().split_once(" = ")?;
    let value = value.trim().trim_end_matches(';').trim_end();
    let (target, key) = place.trim().split_once('.')?;
    let plain = |name: &str| {
        !name.is_empty()
            && name
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$'))
    };
    (plain(target)
        && plain(key)
        && !value.is_empty()
        && !value.contains([';', '{'])
        && !value.contains("//")
        && !field_text_may_write(value))
    .then_some((target, key, value))
}

/// Whether the text after an object reads or sets one of its fields, and calls
/// nothing on it.
fn is_plain_member(after: &str) -> bool {
    let Some(rest) = after.strip_prefix('.') else {
        return false;
    };
    let end = rest
        .find(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '$')))
        .unwrap_or(rest.len());
    end > 0 && !rest[end..].trim_start().starts_with(['(', '?', '!'])
}

/// Where `source` spells the whole word `word`.
fn words(source: &str, word: &str) -> Vec<usize> {
    let inside = |ch: Option<char>| {
        ch.is_some_and(|ch| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch))
    };
    source
        .match_indices(word)
        .map(|(at, _)| at)
        .filter(|at| {
            !inside(source[..*at].chars().next_back())
                && !inside(source[at + word.len()..].chars().next())
        })
        .collect()
}

/// How often the source spells `key`, but for the types of its signature.
fn member_count(source: &str, key: &str) -> usize {
    words(source, key)
        .into_iter()
        .filter(|at| {
            let after = source[at + key.len()..].trim_start();
            source[..*at].trim_end().ends_with('.') || !after.starts_with([':', '?'])
        })
        .count()
}

/// Whether the test `body` may give the function an object whose fields run
/// code, so that setting one can move another.
pub(crate) fn may_hold_accessors(body: &str) -> bool {
    let body = ts_mask_literals_and_comments(body);
    [
        "get",
        "set",
        "new",
        "Proxy",
        "defineProperty",
        "defineProperties",
        "reactive",
    ]
    .iter()
    .any(|word| !words(&body, word).is_empty())
}

/// Whether an assertion on `observed` reads the edited field on the object the
/// test handed over (`f(o); expect(o.limit)`). It notices the edit without
/// reading the result, so the test keeps the reading it had. `names` call the
/// function: a local that holds such a call is the result.
pub(crate) fn reads_field_of_argument(
    observed: &str,
    body: &str,
    fields: &[TypeScriptChangedField],
    names: &[impl AsRef<str>],
) -> bool {
    let Some((object, key)) = observed.trim().split_once('.') else {
        return false;
    };
    let plain = !object.is_empty()
        && object
            .chars()
            .all(|ch| ch == '_' || ch == '$' || crate::analysis::is_name_letter(ch));
    if !plain || !fields.iter().any(|field| field.key == key) {
        return false;
    }
    let body = ts_mask_literals_and_comments(body);
    let holds_result = words(&body, object).into_iter().any(|at| {
        // `const r = f(o)`, `const r: Result = f(o)`, `r = f(o)`.
        let rest = body[at + object.len()..].trim_start();
        let line = rest.lines().next().unwrap_or("");
        rest.starts_with([':', '='])
            && line.split_once('=').is_some_and(|(_, value)| {
                names
                    .iter()
                    .any(|name| !words(value, name.as_ref()).is_empty())
            })
    });
    !holds_result
}

#[cfg(test)]
mod tests;
