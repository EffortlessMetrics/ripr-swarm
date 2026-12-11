//! #18242: a `macro_rules!` that takes the variant name builds values without
//! its own head.
//!
//! `macro_rules! bad { ($v:ident) => { DecodeError::$v { c: 'g', index: 3 } } }`
//! invoked as `bad!(InvalidChar)` builds an `InvalidChar` value, yet no
//! `InvalidChar {` head is spelled, so the owner's literal looks like the only
//! source and a passing `matches!` pin would read as observing it.
//!
//! When the indexed source holds a macro body that builds a variant from a
//! parameter (`::$name {`, `::$name(`, or a whole `$name {` fragment) and a
//! non-test macro call passes the bare variant name, each such call counts as
//! one more head, which refuses the credit. The reading is textual, not
//! scoped: a macro that builds another enum's same-named variant counts too,
//! which can only refuse credit.

use super::mask_comments_and_strings;
use crate::analysis::rust_index::RustIndex;

/// Production heads the variant `last` gains from macros that build a variant
/// from an identifier parameter.
pub(super) fn macro_built_heads(index: &RustIndex, last: &str) -> usize {
    let mut generic = 0usize;
    let mut calls = 0usize;
    for (_, view) in index.files().iter() {
        let source = &view.data().source;
        if !(source.contains('$') || source.contains(last)) {
            continue;
        }
        let masked = mask_comments_and_strings(source);
        generic += generic_builders(&masked);
        let tests: Vec<(usize, usize)> = view
            .functions
            .iter()
            .filter(|function| function.source_role.registers_executable_test())
            .map(|function| (function.start_line, function.end_line))
            .collect();
        calls += passing_calls(&masked, last, &tests);
    }
    if generic > 0 { calls } else { 0 }
}

/// How many `$name {` or `$name(` builders `masked` spells. The builder may
/// be path-qualified (`DecodeError::$v {`) or a whole `$v:path`/`$v:ty`
/// fragment (`$v { .. }` called as `bad!(DecodeError::InvalidChar)`), and
/// whitespace between the tokens (`DecodeError:: $ v (`) builds the same
/// variant, so the scan skips it between `$`, the name and the opener. A
/// `$name` followed by an opener that is not a variant builder (`$f(x)`) can
/// only refuse credit.
fn generic_builders(masked: &str) -> usize {
    masked
        .match_indices('$')
        .filter(|(at, _)| {
            let rest = masked[at + 1..].trim_start();
            let name = rest
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                .unwrap_or(rest.len());
            name > 0 && rest[name..].trim_start().starts_with(['{', '('])
        })
        .count()
}

/// Std assertion macros, which observe a value rather than build one. Matched
/// by exact name: a production macro whose name merely contains `assert`
/// (`reassert!`) may build the variant and still counts.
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

/// How many macro calls outside executable tests pass the bare word `last`.
fn passing_calls(masked: &str, last: &str, tests: &[(usize, usize)]) -> usize {
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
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
            if name.is_empty() || name == "macro_rules" || ASSERTION_MACROS.contains(&name.as_str())
            {
                return false;
            }
            let line = masked[..*at].matches('\n').count() + 1;
            if tests
                .iter()
                .any(|(start, end)| (*start..=*end).contains(&line))
            {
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
