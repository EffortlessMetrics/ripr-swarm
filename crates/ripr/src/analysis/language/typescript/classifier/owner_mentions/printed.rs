//! Statements of a test that only print a value (#23103).
//!
//! `console.log(t)` between `const t = f(1)` and `expect(t)` names a value of
//! the owner, but no test fails by it.

use std::ops::Range;

use super::{after_brackets, identifier_offsets, is_ident_byte};

/// Words that are no plain name in an argument.
const NO_NAMES: [&str; 6] = ["await", "delete", "new", "typeof", "void", "yield"];

/// The `console.log(..)` calls in `code` that can neither fail nor change what
/// they are given. None in a file that does anything else with `console`: a
/// spy on it may be what a check looks at.
pub(super) fn printing_calls(code: &str) -> Vec<Range<usize>> {
    let mut calls = Vec::new();
    for at in identifier_offsets(code, "console") {
        let Some(call) = printing_call(code, at) else {
            return Vec::new();
        };
        if call.only_prints {
            calls.push(call.span);
        }
    }
    calls
}

struct PrintingCall {
    span: Range<usize>,
    only_prints: bool,
}

/// `console.method(..)` at `at`, `None` for any other use of the name.
fn printing_call(code: &str, at: usize) -> Option<PrintingCall> {
    let member = code.get(at..)?.strip_prefix("console.")?;
    let method = member.bytes().take_while(|byte| is_ident_byte(*byte));
    let given = member.get(method.count()..)?;
    let rest = given.starts_with('(').then(|| after_brackets(given))??;
    let end = code.len() - rest.len();
    let arguments = given.get(1..given.len() - rest.len() - 1)?;
    // `console.log(t).x` and `check(console.log(t))` are no statements, but
    // print all the same.
    Some(PrintingCall {
        span: at..end,
        only_prints: only_names_values(arguments),
    })
}

/// Whether `arguments`, with its literals masked, only names values, joins
/// them, or hands them to `JSON.stringify`. A member (`t.x`) may be read of a
/// value that has none, so it is not such a name.
fn only_names_values(arguments: &str) -> bool {
    let parts: Vec<&str> = arguments.split("JSON.stringify(").collect();
    let closed = arguments.matches(')').count();
    let plain = |part: &&str| {
        !part.contains("++")
            && part.chars().all(|c| {
                c.is_ascii_alphanumeric()
                    || c.is_ascii_whitespace()
                    || matches!(
                        c,
                        '_' | '$' | ',' | '\'' | '"' | '`' | '{' | '}' | ':' | '+' | ')'
                    )
            })
            && !part
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
                .any(|word| NO_NAMES.contains(&word))
    };
    closed == parts.len() - 1 && parts.iter().all(plain)
}

#[cfg(test)]
mod tests;
