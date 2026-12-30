//! Calls that only share a changed method's name with a standard method
//! (#23119). The name walk follows bare names, so `items.iter().cloned()`
//! reads as a call of a changed `Error::cloned`. The receiver tells the two
//! apart where it is a standard value for certain.
//!
//! Withhold-only: the answer can only close a name path, and only where every
//! mention of the name is a method call on such a receiver. Anything not read
//! here keeps the path.

use super::super::activation::parameter_type;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FunctionSummary;

/// Standard methods whose result is an iterator, a text or a slice, never a
/// value of a workspace type. A workspace function of the same name voids the
/// entry.
const STD_RESULT_METHODS: &[&str] = &[
    "as_bytes",
    "as_str",
    "bytes",
    "char_indices",
    "chars",
    "chunks",
    "drain",
    "enumerate",
    "filter",
    "filter_map",
    "into_iter",
    "iter",
    "iter_mut",
    "lines",
    "map",
    "rev",
    "skip",
    "split_whitespace",
    "to_string",
    "to_vec",
    "trim",
    "windows",
    "zip",
];

/// Standard types whose methods never run a workspace inherent method, because
/// none of them dereferences to its content's type.
const STD_VALUE_TYPES: &[&str] = &[
    "BTreeMap", "BTreeSet", "HashMap", "HashSet", "Option", "Result", "String", "Vec", "VecDeque",
    "bool", "char", "f32", "f64", "i128", "i16", "i32", "i64", "i8", "isize", "str", "u128", "u16",
    "u32", "u64", "u8", "usize",
];

/// Whether `function` names `method` only in method calls on standard values,
/// so it cannot run the inherent `method` of `owner_type`. `defined` tells
/// whether the workspace has a production function of a name.
pub(super) fn calls_only_std_namesake(
    function: &FunctionSummary,
    method: &str,
    owner_type: &str,
    defined: impl Fn(&str) -> bool,
) -> bool {
    let masked = mask_comments_and_strings(&function.body);
    let mut found = false;
    for at in word_starts(&masked, method) {
        let before = masked.get(..at).unwrap_or_default().trim_end();
        let after = masked.get(at + method.len()..).unwrap_or_default();
        let after = after.trim_start();
        let called = after.starts_with('(') || after.starts_with("::<");
        let Some(receiver) = before
            .strip_suffix('.')
            .filter(|rest| called && !rest.ends_with('.'))
        else {
            return false;
        };
        if !std_receiver(function, &masked, receiver.trim_end(), owner_type, &defined) {
            return false;
        }
        found = true;
    }
    found
}

fn std_receiver(
    function: &FunctionSummary,
    masked: &str,
    receiver: &str,
    owner_type: &str,
    defined: &impl Fn(&str) -> bool,
) -> bool {
    if receiver.ends_with(')') {
        let Some(open) = matching_open(receiver) else {
            return false;
        };
        let callee = receiver.get(..open).unwrap_or_default();
        let name = trailing_word(callee);
        return callee
            .strip_suffix(name)
            .is_some_and(|rest| rest.trim_end().ends_with('.'))
            && STD_RESULT_METHODS.contains(&name)
            && !defined(name);
    }
    let name = trailing_word(receiver);
    let before = receiver.strip_suffix(name).unwrap_or_default().trim_end();
    !name.is_empty()
        && !before.ends_with('.')
        && !before.ends_with("::")
        && !rebinds(masked, name)
        && parameter_type(function, name).is_some_and(|ty| is_std_value(&ty, owner_type))
}

/// Whether the declared type `ty` is a standard value other than the owner's
/// own type, through any number of references.
fn is_std_value(ty: &str, owner_type: &str) -> bool {
    let mut ty = ty.trim();
    while let Some(rest) = ty.strip_prefix('&') {
        ty = rest.trim_start();
        if ty.starts_with('\'') {
            ty = ty.split_once(' ').map_or("", |(_, rest)| rest.trim_start());
        }
        ty = ty.strip_prefix("mut ").unwrap_or(ty).trim_start();
    }
    if ty.starts_with('[') {
        return true;
    }
    let head = ty.split('<').next().unwrap_or_default().trim();
    head != owner_type && STD_VALUE_TYPES.contains(&head)
}

/// Whether the body may bind `name` again: in a `let`, a loop, a closure's
/// parameters or a match arm. Such a name may hold another type.
fn rebinds(masked: &str, name: &str) -> bool {
    let body = masked.find('{').and_then(|open| masked.get(open..));
    let Some(body) = body else {
        return true;
    };
    word_starts(body, name).any(|at| {
        let before = body.get(..at).unwrap_or_default();
        let after = body.get(at + name.len()..).unwrap_or_default();
        let statement = before.rsplit([';', '{', '}']).next().unwrap_or_default();
        let in_let = word_starts(statement, "let")
            .last()
            .is_some_and(|start| !statement.get(start..).unwrap_or_default().contains('='));
        let in_loop = word_starts(statement, "for").last().is_some_and(|start| {
            word_starts(statement.get(start..).unwrap_or_default(), "in")
                .next()
                .is_none()
        });
        let next = after.trim_start_matches([' ', '\n', '\r', '\t', ')', ',', '|']);
        in_let
            || in_loop
            || statement.matches('|').count() % 2 == 1
            || next.starts_with("=>")
            || next.starts_with('@')
    })
}

/// The byte offsets of `word` in `text` as a whole identifier.
fn word_starts<'t>(text: &'t str, word: &'t str) -> impl Iterator<Item = usize> + 't {
    text.match_indices(word)
        .map(|(at, _)| at)
        .filter(move |at| {
            let before = text.get(..*at).and_then(|part| part.chars().next_back());
            let after = text
                .get(at + word.len()..)
                .and_then(|part| part.chars().next());
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn trailing_word(text: &str) -> &str {
    let start = text
        .char_indices()
        .rev()
        .take_while(|(_, character)| is_word(*character))
        .last()
        .map_or(text.len(), |(at, _)| at);
    text.get(start..).unwrap_or_default()
}

/// The offset of the `(` that the closing parenthesis at the end of `text`
/// closes.
fn matching_open(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, character) in text.char_indices().rev() {
        match character {
            ')' => depth += 1,
            '(' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests;
