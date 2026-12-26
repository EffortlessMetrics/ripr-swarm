//! #18242: a `macro_rules!` that takes the variant name builds values without
//! its own head.
//!
//! `macro_rules! bad { ($v:ident) => { DecodeError::$v { c: 'g', index: 3 } } }`
//! invoked as `bad!(InvalidChar)` builds an `InvalidChar` value, yet no
//! `InvalidChar {` head is spelled, so the owner's literal looks like the only
//! source and a passing `matches!` pin would read as observing it.
//!
//! When the indexed source holds a macro body that builds a variant from a
//! parameter (`::$name`, or a whole `$name {` fragment) and a non-assertion
//! macro call, in production or test code, passes the bare variant name, each
//! such call counts as one more head, which refuses the credit. The reading is textual, not
//! scoped: a macro that builds another enum's same-named variant counts too,
//! which can only refuse credit.

use super::mask_comments_and_strings;
use crate::analysis::rust_index::RustIndex;

/// Production heads the variant `last` gains from macros that build a variant
/// from an identifier parameter.
pub(super) fn macro_built_heads(index: &RustIndex, last: &str) -> usize {
    let masked: Vec<String> = index
        .files()
        .iter()
        .map(|(_, view)| &view.data().source)
        .filter(|source| source.contains('$') || source.contains(last))
        .map(|source| mask_comments_and_strings(source))
        .collect();
    let generic: usize = masked.iter().map(|text| generic_builders(text)).sum();
    if generic == 0 {
        return 0;
    }
    // A crate-local `macro_rules! assert` shadows the std assertion, so its
    // calls may build the variant and are counted like any other macro.
    let excluded: Vec<&str> = ASSERTION_MACROS
        .iter()
        .copied()
        .filter(|name| !masked.iter().any(|text| defines_macro(text, name)))
        .collect();
    masked
        .iter()
        .map(|text| passing_calls(text, last, &excluded))
        .sum()
}

/// Whether `masked` spells `macro_rules! name`, whitespace allowed.
fn defines_macro(masked: &str, name: &str) -> bool {
    masked.match_indices("macro_rules").any(|(at, _)| {
        masked[at + "macro_rules".len()..]
            .trim_start()
            .strip_prefix('!')
            .map(str::trim_start)
            .and_then(|rest| rest.strip_prefix(name))
            .is_some_and(|rest| !rest.starts_with(is_word))
    })
}

/// A Rust identifier character. Every non-ASCII character other than Rust's
/// token whitespace counts: identifiers also take `℘` and combining marks,
/// which `is_alphanumeric` rejects.
fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || (!ch.is_ascii() && !is_rust_whitespace(ch))
}

/// Rust's token whitespace (`Pattern_White_Space`), which separates tokens
/// although `char::is_whitespace` misses U+200E and U+200F.
fn is_rust_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\n'
            | '\u{B}'
            | '\u{C}'
            | '\r'
            | ' '
            | '\u{85}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

/// How many `$name {` or `$name(` builders `masked` spells. The builder may
/// be path-qualified (`DecodeError::$v {`) or a whole `$v:path`/`$v:ty`
/// fragment (`$v { .. }` called as `bad!(DecodeError::InvalidChar)`), and
/// whitespace between the tokens (`DecodeError:: $ v (`) builds the same
/// variant, so the scan skips it between `$`, the name and the opener. A
/// `$name` followed by an opener that is not a variant builder (`$f(x)`) can
/// only refuse credit. `::$v` counts whatever follows it.
fn generic_builders(masked: &str) -> usize {
    masked
        .match_indices('$')
        .filter(|(at, _)| {
            let rest = masked[at + 1..].trim_start();
            let name = rest.find(|ch: char| !is_word(ch)).unwrap_or(rest.len());
            // A path-qualified `::$v` names a variant whatever follows it
            // (`E::$v $fields` forwards the body through another parameter).
            name > 0
                && (rest[name..].trim_start().starts_with(['{', '('])
                    || masked[..*at].trim_end().ends_with("::"))
        })
        .count()
}

/// Std assertion macros, which observe a value rather than build one. Matched
/// by exact name: a production macro whose name merely contains `assert`
/// (`reassert!`) may build the variant and still counts, and so does a call
/// of a crate-local `macro_rules!` that shadows one of these names.
const ASSERTION_MACROS: &[&str] = &[
    "matches",
    "assert",
    "assert_eq",
    "assert_ne",
    "assert_matches",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "debug_assert_matches",
];

/// How many non-assertion macro calls pass the bare word `last`. A call in a
/// test body counts too: a test-side build is one more value the related
/// test may compare against, as a spelled test-side literal head already is.
fn passing_calls(masked: &str, last: &str, excluded: &[&str]) -> usize {
    masked
        .match_indices('!')
        .filter(|(at, _)| {
            let after = &masked[at + 1..];
            let trimmed = after.trim_start();
            let Some(open) = trimmed.chars().next().filter(|ch| "([{".contains(*ch)) else {
                return false;
            };
            let name: String = masked[..*at]
                .trim_end()
                .chars()
                .rev()
                .take_while(|ch| is_word(*ch))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            if name.is_empty() || name == "macro_rules" || excluded.contains(&name.as_str()) {
                return false;
            }
            let close = match open {
                '(' => ')',
                '[' => ']',
                _ => '}',
            };
            let args = &trimmed[1..];
            let mut depth = 1usize;
            let mut end = args.len();
            for (index, ch) in args.char_indices() {
                if ch == open {
                    depth += 1;
                } else if ch == close {
                    depth -= 1;
                    if depth == 0 {
                        end = index;
                        break;
                    }
                }
            }
            args[..end].match_indices(last).any(|(start, _)| {
                let before = args[..start].chars().next_back();
                let after = args[start + last.len()..].chars().next();
                !before.is_some_and(is_word) && !after.is_some_and(is_word)
            })
        })
        .count()
}

#[cfg(test)]
mod tests;
