//! #6578: a pattern assertion that pins a constructed variant field.
//!
//! `assert_matches!(parse_num("x1"), Err(ParseError::BadDigit { pos: 0 }))`
//! matches only when the owner's result holds that variant with `pos == 0`,
//! so a change to the `pos` initializer of the owner's one
//! `ParseError::BadDigit { pos: .. }` literal is observed. A literal pattern
//! compares by value without `PartialEq`, so no derive gate is needed. The
//! rule refuses a wildcard or binding (`pos: _`, `pos: p`), a guard, an
//! alternative (`|`), a scrutinee other than a direct owner call (which
//! must also settle on the owner among same-named rivals), a variant
//! path that differs from the constructed one, a range pattern, and a
//! variant name that more than one production `Name {` head spells (a
//! helper, a `From` impl or a rival enum might build the value the test
//! observes).

mod equality;

pub(super) use equality::{ChangedInitializer, equality_pins_constructed_field};

use crate::analysis::extract::mask_comments_and_strings;

mod macro_built;

const PATTERN_MACROS: [&str; 3] = [
    "assert_matches!(",
    "debug_assert_matches!(",
    "assert!(matches!(",
];

/// The changed initializer: the owner's body and first line, the owner's
/// name, and the probe's line and expression.
pub(super) struct ConstructedField<'a> {
    pub(super) owner_body: &'a str,
    pub(super) owner_start_line: usize,
    pub(super) owner_name: &'a str,
    pub(super) probe_line: usize,
    pub(super) probe_expression: &'a str,
}

/// Whether `assertion`, in a test whose body is `test_body`, is a pattern
/// assertion on a direct call of the owner that pins the field the probe
/// initializes, in the struct-variant literal on the probe line, to a
/// literal.
pub(super) fn pattern_pins_constructed_field(
    changed: &ConstructedField<'_>,
    test_body: &str,
    assertion: &str,
    names_owner: &dyn Fn(&[String]) -> bool,
    production_heads: &dyn Fn(&str) -> usize,
) -> bool {
    let ConstructedField {
        owner_body,
        owner_start_line,
        owner_name,
        probe_line,
        probe_expression,
    } = *changed;
    let Some(field) = initialized_field(probe_expression) else {
        return false;
    };
    let Some(variant) = probe_line
        .checked_sub(owner_start_line)
        .and_then(|offset| owner_body.lines().nth(offset))
        .and_then(|line| enclosing_literal_path(line, probe_expression))
    else {
        return false;
    };
    let Some(last) = variant.last() else {
        return false;
    };
    let Some((scrutinee, pattern, pattern_masked)) = macro_operands(assertion) else {
        return false;
    };
    let Some(qualifier) = direct_owner_call_qualifier(scrutinee, owner_name) else {
        return false;
    };
    if !names_owner(&qualifier) || pattern_masked.contains('|') || has_guard(&pattern_masked) {
        return false;
    }
    let Some(group) = single_variant_group(pattern, &pattern_masked, &variant) else {
        return false;
    };
    // Last, because it scans every production body: the owner's literal
    // must be the only `Last {` head the workspace's production code spells.
    field_pinned_to_literal(group, field)
        && !builds_outside_patterns(test_body, last)
        && production_heads(last) == 1
}

/// Whether `test_body` spells a `last {` head outside the patterns of its
/// pattern assertions: a value the test builds might reach the owner
/// through shared state, so the pattern no longer reads only the owner's
/// own literal.
fn builds_outside_patterns(test_body: &str, last: &str) -> bool {
    // Search the masked body, so a pattern assertion written inside a
    // comment or string never offsets a real build.
    let masked = mask_comments_and_strings(test_body);
    let total = literal_heads(&masked, last);
    let in_patterns: usize = PATTERN_MACROS
        .iter()
        .flat_map(|name| masked.match_indices(name))
        // `debug_assert_matches!(` also holds `assert_matches!(`; count
        // its pattern once.
        .filter(|(at, name)| !(*name == "assert_matches!(" && masked[..*at].ends_with("debug_")))
        .filter_map(|(at, _)| macro_operands(&masked[at..]))
        .map(|(_, _, pattern_masked)| literal_heads(&pattern_masked, last))
        .sum();
    total > in_patterns
}

/// How many `last {` heads the indexed source spells outside executable
/// test bodies and enum or `struct` declarations: production and test-helper `fn`
/// bodies (a helper might feed the owner), and every `const`, `static` and
/// `macro_rules!` body, test modules included (a fail-closed overcount).
pub(super) fn production_literal_heads(
    index: &crate::analysis::rust_index::RustIndex,
    last: &str,
) -> usize {
    index
        .files()
        .iter()
        .filter(|(_, view)| view.data().source.contains(last))
        .map(|(_, view)| {
            let masked = mask_comments_and_strings(&view.data().source);
            let tests: Vec<(usize, usize)> = view
                .functions
                .iter()
                .filter(|function| function.source_role.registers_executable_test())
                .map(|function| (function.start_line, function.end_line))
                .collect();
            let declarations = enum_bodies(&masked);
            literal_head_offsets(&masked, last)
                .filter(|at| !declarations.iter().any(|body| body.contains(at)))
                // #17428: `struct Last {` declares the type; it builds nothing.
                .filter(|at| !declares_struct(&masked, *at))
                .filter(|at| {
                    let line = masked[..*at].matches('\n').count() + 1;
                    !tests
                        .iter()
                        .any(|(start, end)| (*start..=*end).contains(&line))
                })
                .count()
                // #17873: a rename (`use E::Last as Other;`) lets `Other {`
                // build the value with no `Last {` head to count.
                + renamed::rename_sites(&masked, last)
        })
        .sum::<usize>()
        // #18242: a macro that takes the variant name builds a value with no
        // `Last {` head to count.
        + macro_built::macro_built_heads(index, last)
}

/// Whether the `Last {` head at `at` is a `struct Last {` declaration.
fn declares_struct(masked: &str, at: usize) -> bool {
    masked[..at]
        .trim_end()
        .strip_suffix("struct")
        .is_some_and(|before| {
            before
                .chars()
                .next_back()
                .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        })
}

/// The field a `name: value` initializer sets; a shorthand `name` reads a
/// local, not a literal, and is left out.
fn initialized_field(expression: &str) -> Option<&str> {
    let (name, value) = expression.trim().split_once(':')?;
    let name = name.trim();
    let mut chars = name.chars();
    let valid = chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    // `a::b` is a path, not `name: value`; a path inside the value
    // (`pos: usize::from(i)`) still initializes `pos`.
    (valid && !value.starts_with(':')).then_some(name)
}

/// The path segments before the `{` that opens the struct literal holding
/// `expression` on `line` (`ParseError::BadDigit`), read on masked text.
fn enclosing_literal_path(line: &str, expression: &str) -> Option<Vec<String>> {
    let at = line.find(expression.trim())?;
    let masked = mask_comments_and_strings(line);
    let mut depth = 0usize;
    let mut open = None;
    for (index, byte) in masked.as_bytes()[..at].iter().enumerate().rev() {
        match byte {
            b'}' => depth += 1,
            b'{' if depth == 0 => {
                open = Some(index);
                break;
            }
            b'{' => depth -= 1,
            _ => {}
        }
    }
    path_before(&masked[..open?])
}

/// The `a::B::C` path ending right before `end` (whitespace skipped), as
/// segments; `None` unless the last segment starts uppercase.
fn path_before(text: &str) -> Option<Vec<String>> {
    let text = text.trim_end();
    let start = text
        .char_indices()
        .rev()
        .find(|&(_, ch)| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == ':' || !ch.is_ascii()))
        .map_or(0, |(index, ch)| index + ch.len_utf8());
    let segments: Vec<String> = text[start..].split("::").map(str::to_string).collect();
    let last = segments.last()?;
    (!segments.iter().any(String::is_empty)
        && last
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_uppercase()))
    .then_some(segments)
}

/// How many `Last {` struct-literal or pattern heads `masked` holds.
fn literal_heads(masked: &str, last: &str) -> usize {
    literal_head_offsets(masked, last).count()
}

/// The byte spans of the `enum Name { .. }` bodies in `masked`, where a
/// `Last {` head declares a variant rather than building one.
fn enum_bodies(masked: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = masked.as_bytes();
    let mut bodies = Vec::new();
    for (at, _) in masked.match_indices("enum") {
        let word_start = at == 0
            || !((bytes[at - 1].is_ascii_alphanumeric() || !bytes[at - 1].is_ascii())
                || bytes[at - 1] == b'_');
        let word_end = bytes
            .get(at + 4)
            .is_some_and(|byte| byte.is_ascii_whitespace());
        let Some(open) = masked[at..].find('{').map(|offset| at + offset) else {
            continue;
        };
        // Only an item head (`enum Name<..> where .. {`) reaches the brace.
        if !word_start || !word_end || masked[at..open].contains([';', '}', '(', '=']) {
            continue;
        }
        let mut depth = 0usize;
        for (index, byte) in bytes.iter().enumerate().skip(open) {
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        bodies.push(open..index);
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    bodies
}

mod renamed;

/// The byte offsets of the `Last {` heads in `masked`.
fn literal_head_offsets<'m>(masked: &'m str, last: &'m str) -> impl Iterator<Item = usize> + 'm {
    masked
        .match_indices(last)
        .map(|(at, _)| at)
        .filter(move |at| {
            let before_ok = masked[..*at]
                .chars()
                .next_back()
                .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_'));
            let after = masked[at + last.len()..].trim_start();
            before_ok
                && (after.starts_with('{') || after.starts_with("::<"))
                && !opens_match_arm(&masked[at + last.len()..])
        })
}

/// #20616: whether a `Last {..}` head whose text goes on with `after` is a
/// whole match-arm pattern (`Last { c, index } =>` in a `Display` impl, or
/// `Err(Last { .. }) =>`): it reads a value and builds none.
fn opens_match_arm(after: &str) -> bool {
    let after = after.trim_start();
    if !after.starts_with('{') {
        return false;
    }
    let mut depth = 0usize;
    for (at, byte) in after.bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return after[at + 1..]
                        .trim_start_matches(|ch: char| ch == ')' || ch.is_whitespace())
                        .starts_with("=>");
                }
            }
            _ => {}
        }
    }
    false
}

/// The scrutinee and pattern operands of a pattern assertion, with the
/// pattern's masked text.
fn macro_operands(assertion: &str) -> Option<(&str, &str, String)> {
    let trimmed = assertion.trim_start();
    let offset = assertion.len() - trimmed.len();
    let open = PATTERN_MACROS
        .iter()
        .find(|name| trimmed.starts_with(*name))
        .map(|name| offset + name.len())?;
    let masked = mask_comments_and_strings(assertion);
    let bytes = masked.as_bytes();
    let mut depth = 0usize;
    let mut comma = None;
    let mut close = None;
    for (index, byte) in bytes.iter().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => {
                close = Some(index);
                break;
            }
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => match comma {
                None => comma = Some(index),
                // A message argument after the pattern.
                Some(_) => {
                    close = Some(index);
                    break;
                }
            },
            _ => {}
        }
    }
    let (comma, close) = (comma?, close?);
    // `assert!(matches!(..) || ..)`: the `matches!` call must be the whole
    // condition, followed only by the `assert!` close or its message.
    if trimmed.starts_with("assert!(matches!(") {
        let after = masked[close..].strip_prefix(')')?.trim_start();
        if !(after.starts_with(')') || after.starts_with(',')) {
            return None;
        }
    }
    Some((
        assertion[open..comma].trim(),
        assertion[comma + 1..close].trim(),
        masked[comma + 1..close].trim().to_string(),
    ))
}

/// The spelled path before `owner` when the whole scrutinee is `owner(..)`,
/// `&owner(..)` or `path::owner(..)` (empty for a bare call).
fn direct_owner_call_qualifier(scrutinee: &str, owner: &str) -> Option<Vec<String>> {
    let scrutinee = scrutinee.trim_start_matches('&').trim();
    let head = format!("{owner}(");
    let at = scrutinee.find(&head)?;
    let prefix = &scrutinee[..at];
    let path_ok = prefix.is_empty()
        || prefix.ends_with("::")
            && prefix.chars().all(|ch| {
                crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_' || ch == ':'
            });
    if !path_ok
        || !closes_at_end(&scrutinee[at + head.len() - 1..])
        || !literal_arguments(&scrutinee[at + head.len()..scrutinee.len() - 1])
    {
        return None;
    }
    let segments: Vec<String> = prefix
        .trim_end_matches("::")
        .split("::")
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
        .collect();
    Some(segments)
}

/// Whether every call argument is a literal (optionally borrowed), so the
/// test cannot hand the owner a variant value it built itself.
fn literal_arguments(arguments: &str) -> bool {
    let masked = mask_comments_and_strings(arguments);
    let mut depth = 0usize;
    let mut start = 0;
    let mut ranges = Vec::new();
    for (index, byte) in masked.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                ranges.push(start..index);
                start = index + 1;
            }
            _ => {}
        }
    }
    ranges.push(start..arguments.len());
    ranges.into_iter().all(|range| {
        let argument = arguments[range].trim().trim_start_matches('&').trim();
        argument.is_empty() || is_value_literal(argument)
    })
}

/// Whether the parenthesis opening `text` closes at its last byte.
fn closes_at_end(text: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    let mut depth = 0usize;
    for (index, byte) in masked.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return index + 1 == masked.trim_end().len();
                }
            }
            _ => {}
        }
    }
    false
}

fn has_guard(pattern_masked: &str) -> bool {
    pattern_masked
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .any(|word| word == "if")
}

/// The `{ .. }` body of the one `Path { .. }` in the pattern whose path
/// agrees with `variant`: the same last segment and, when both name one,
/// the same enclosing segment.
fn single_variant_group<'p>(pattern: &'p str, masked: &str, variant: &[String]) -> Option<&'p str> {
    let last = variant.last()?;
    if literal_heads(masked, last) != 1 {
        return None;
    }
    let (at, _) = masked.match_indices(last.as_str()).find(|(at, _)| {
        masked[at + last.len()..].trim_start().starts_with('{')
            && masked[..*at]
                .chars()
                .next_back()
                .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_'))
    })?;
    let written = path_before(&masked[..at + last.len()])?;
    if written.len() >= 2
        && variant.len() >= 2
        && written[written.len() - 2] != variant[variant.len() - 2]
    {
        return None;
    }
    let open = at + last.len() + masked[at + last.len()..].find('{')?;
    let mut depth = 0usize;
    for (index, byte) in masked.bytes().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return pattern.get(open + 1..index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether the field pattern list binds `field` to a literal.
fn field_pinned_to_literal(group: &str, field: &str) -> bool {
    let masked = mask_comments_and_strings(group);
    let mut depth = 0usize;
    let mut start = 0;
    let mut entries = Vec::new();
    for (index, byte) in masked.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                entries.push(start..index);
                start = index + 1;
            }
            _ => {}
        }
    }
    entries.push(start..group.len());
    entries.into_iter().any(|range| {
        let entry = &group[range];
        entry
            .split_once(':')
            .filter(|(name, _)| name.trim() == field)
            .is_some_and(|(_, value)| is_literal(value.trim()))
    })
}

/// A literal pattern value. A range pattern (`0..5`, `0..`, `'a'..='z'`)
/// admits more than one value; a string literal holding `..` is refused
/// with it.
fn is_literal(value: &str) -> bool {
    !value.contains("..") && is_value_literal(value)
}

fn is_value_literal(value: &str) -> bool {
    if matches!(value, "true" | "false") {
        return true;
    }
    // #17428: a byte string or byte literal (`b"ag"`, `b'a'`) is a literal.
    let value = value
        .strip_prefix('b')
        .filter(|rest| rest.starts_with(['"', '\'']))
        .unwrap_or(value);
    if value.len() >= 2
        && (value.starts_with('"') && value.ends_with('"')
            || value.starts_with('\'') && value.ends_with('\''))
    {
        return true;
    }
    let digits = value.strip_prefix('-').unwrap_or(value);
    digits.chars().next().is_some_and(|ch| ch.is_ascii_digit())
        && digits.chars().all(|ch| {
            crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_' || ch == '.'
        })
}

#[cfg(test)]
mod tests;
