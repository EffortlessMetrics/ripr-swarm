//! RIPR-SPEC-0243 rule 9b: a boolean projection compared with `true` or
//! `false` is not an exact check on the owner's value (#18871).
//!
//! `assert.strictEqual(Boolean(get(x)), true)` and
//! `assert.strictEqual(get(x) > 0, true)` pass for every truthy or positive
//! value the owner can return, so a change from `v` to `v + 1` passes on both
//! sides of the diff. The expected `true` / `false` pins the projection, not
//! the owner value, so the assertion must not read `exact_value` / strong.
//! It reads as the matcher the projection is equivalent to: truthiness
//! (`smoke_only`) for `Boolean(..)`, `!..` and the `Number.is*` / `Array.isArray`
//! predicates, and a relational check (`relational_check`) for `<`, `<=`,
//! `>`, `>=`, `in` and `instanceof`.
//!
//! A top-level equality (`get(x) === 1`) is an exact comparison and keeps its
//! grade, as does a bare owner call and every actual side this guard does not
//! name. A top-level `&&`, `||`, `??`, `?:`, comma, assignment, arrow or
//! bitwise operator also keeps the grade: the guard names only the listed
//! shapes.

use super::*;

/// Calls whose result is a boolean about their argument, not the argument.
const PREDICATE_CALLS: [&str; 7] = [
    "Boolean",
    "Number.isInteger",
    "Number.isFinite",
    "Number.isNaN",
    "Array.isArray",
    "isNaN",
    "isFinite",
];

/// How an actual side projects the owner value onto a boolean.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Projection {
    /// Truthiness-equivalent: `Boolean(x)`, `!x`, `Number.isInteger(x)`.
    Truthiness,
    /// Relational: `x > 0`, `k in x`, `x instanceof C`.
    Relational,
}

/// The grade an exact assertion reads as once its actual side is a boolean
/// projection compared with a `true` / `false` literal; unchanged otherwise.
pub(crate) fn demote_boolean_projection(
    grade: (OracleKind, OracleStrength),
    observed: Option<&str>,
    expected: Option<&str>,
) -> (OracleKind, OracleStrength) {
    if !matches!(grade.0, OracleKind::ExactValue)
        || !matches!(expected.map(str::trim), Some("true" | "false"))
    {
        return grade;
    }
    match observed.and_then(boolean_projection) {
        Some(Projection::Truthiness) => (OracleKind::SmokeOnly, OracleStrength::Smoke),
        Some(Projection::Relational) => (OracleKind::RelationalCheck, OracleStrength::Weak),
        None => grade,
    }
}

/// The one value a matcher that takes no expected argument accepts: AVA
/// `t.true(x)`, chai `assert.isTrue(x)` and `expect(x).to.be.true` pass only
/// for the boolean `true` itself, and `toBeNull()` only for `null`, as
/// `toBe(true)` and `toBe(null)` do. `None` for every other method, and for a
/// boolean projection (`t.true(x > 0)`), a comparison or a combination of
/// values, which stay the truthiness check they were.
///
/// The caller answers for the library: tape's `t.true` is an alias of `t.ok`
/// and accepts any truthy value.
pub(crate) fn single_value_matcher(method: &str, observed: Option<&str>) -> Option<&'static str> {
    let expected = match method {
        "true" | "isTrue" => "true",
        "false" | "isFalse" => "false",
        "null" | "isNull" | "toBeNull" => "null",
        "undefined" | "isUndefined" | "toBeUndefined" => "undefined",
        _ => return None,
    };
    let observed = observed?;
    let masked = ts_mask_literals_and_comments(observed);
    let code = strip_outer_parens(masked.trim());
    (boolean_projection(observed).is_none() && !combines_values(code)).then_some(expected)
}

/// `true` when `code` compares or combines values at nesting depth zero
/// (`get(x) === 1`, `a(x) || b(x)`): its boolean says little about any one of
/// them.
fn combines_values(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    has_top_level_equality(code)
        || bytes.iter().enumerate().any(|(index, byte)| {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            let next = bytes.get(index + 1);
            depth == 0
                && match byte {
                    b'&' | b'|' => next == Some(byte),
                    // `a?.b` reads one value; `a ?? b` and `a ? b : c` pick one.
                    b'?' => next != Some(&b'.'),
                    _ => false,
                }
        })
}

fn boolean_projection(observed: &str) -> Option<Projection> {
    let masked = ts_mask_literals_and_comments(observed);
    let code = strip_outer_parens(masked.trim());
    let scan = scan_top_level(code)?;
    if scan.relational {
        return Some(Projection::Relational);
    }
    if code.starts_with('!') {
        // `!(get(x) === 2)` negates an exact comparison and stays exact.
        let operand = strip_outer_parens(code.trim_start_matches('!').trim());
        return (!has_top_level_equality(operand)).then_some(Projection::Truthiness);
    }
    // `Boolean(get(x) === 2)` wraps an exact comparison and stays exact.
    if let Some(argument) = single_call_argument(code, "Boolean")
        && has_top_level_equality(argument)
    {
        return None;
    }
    PREDICATE_CALLS
        .iter()
        .any(|name| single_call_argument(code, name).is_some())
        .then_some(Projection::Truthiness)
}

/// `true` when `code` holds `==`, `===`, `!=` or `!==` at nesting depth zero.
fn has_top_level_equality(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'=' | b'!' if depth == 0 && bytes.get(index + 1) == Some(&b'=') => return true,
            _ => {}
        }
    }
    false
}

/// `text` without wrapping `( .. )` pairs that enclose all of it.
fn strip_outer_parens(mut text: &str) -> &str {
    while text.starts_with('(') && closing_paren(text, 0) == Some(text.len().saturating_sub(1)) {
        match text.get(1..text.len().saturating_sub(1)) {
            Some(inner) => text = inner.trim(),
            None => break,
        }
    }
    text
}

/// Index of the `)` matching the `(` at `open`.
fn closing_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in text.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// The argument text when `code` is exactly one call `name(..)` whose
/// parentheses close at its end (spaces may precede the `(`).
fn single_call_argument<'a>(code: &'a str, name: &str) -> Option<&'a str> {
    let rest = code.strip_prefix(name)?.trim_start();
    if !rest.starts_with('(') {
        return None;
    }
    let close = closing_paren(rest, 0)?;
    (close + 1 == rest.len())
        .then(|| rest.get(1..close))
        .flatten()
}

struct TopLevel {
    relational: bool,
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

/// The operators at nesting depth zero, or `None` when one of them makes the
/// whole expression something other than a listed projection (equality,
/// logical, ternary, comma, assignment, arrow, bitwise).
fn scan_top_level(code: &str) -> Option<TopLevel> {
    let bytes = code.as_bytes();
    let at = |index: usize| bytes.get(index).copied().unwrap_or(b' ');
    let mut depth = 0usize;
    let mut relational = false;
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = at(index);
        let next = at(index + 1);
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            b'=' => return None,
            b'!' if next == b'=' => return None,
            b'&' | b'|' | b'^' | b',' | b'?' | b':' => {
                // `?.` is optional chaining, not a ternary.
                if byte == b'?' && next == b'.' && !at(index + 2).is_ascii_digit() {
                    index += 1;
                } else {
                    return None;
                }
            }
            b'<' if next == b'<' => index += 1,
            b'>' if next == b'>' => {
                index += 1;
                if at(index + 1) == b'>' {
                    index += 1;
                }
            }
            b'<' => match generic_argument_end(bytes, index) {
                Some(end) => index = end,
                None => {
                    relational = true;
                    index += usize::from(next == b'=');
                }
            },
            b'>' => {
                relational = true;
                index += usize::from(next == b'=');
            }
            b'i' => {
                let word_end = (index..bytes.len())
                    .find(|&at_index| !is_ident_byte(at(at_index)))
                    .unwrap_or(bytes.len());
                let before = index.checked_sub(1).map_or(b' ', at);
                let standalone = !(is_ident_byte(before) || before == b'.');
                if standalone && matches!(code.get(index..word_end), Some("in" | "instanceof")) {
                    relational = true;
                }
                index = word_end.saturating_sub(1);
            }
            _ if is_ident_byte(byte) => {
                let word_end = (index..bytes.len())
                    .find(|&at_index| !is_ident_byte(at(at_index)))
                    .unwrap_or(bytes.len());
                index = word_end.saturating_sub(1);
            }
            _ => {}
        }
        index += 1;
    }
    Some(TopLevel { relational })
}

/// The index of the `>` closing a type-argument list opened by the `<` at
/// `open` when it directly follows an identifier and is followed by a call
/// (`get<number>(x)`); `None` means the `<` is a comparison.
fn generic_argument_end(bytes: &[u8], open: usize) -> Option<usize> {
    let previous = open.checked_sub(1).and_then(|index| bytes.get(index))?;
    if !is_ident_byte(*previous) {
        return None;
    }
    let mut depth = 0usize;
    for (index, byte) in bytes.iter().enumerate().skip(open) {
        match byte {
            b'<' => depth += 1,
            b'>' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    let after = bytes.get(index + 1..)?.iter().find(|b| **b != b' ')?;
                    return (*after == b'(').then_some(index);
                }
            }
            b'(' | b')' | b'=' | b';' => return None,
            _ => {}
        }
    }
    None
}
