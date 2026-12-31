//! #17428: an exact equality on the whole wrapped value pins a constructed
//! field.
//!
//! `assert_eq!(make('g', 2), Err(InvalidChar { c: 'g', index: 3 }))` and
//! `assert_eq!(check_pair(b"ag", 2).unwrap_err(), DecodeError::InvalidChar {
//! c: 'g', index: 3 })` compare the owner's result with a literal that spells
//! the changed field. Through a derived `PartialEq` that comparison reads the
//! field, so the field is observed, but only when every gate below holds:
//!
//! - the assertion is `assert_eq!` (never `assert_ne!`) and one operand is a
//!   direct owner call on literal arguments, optionally followed by one
//!   `.unwrap_err()` / `.unwrap()`;
//! - the owner's literal holding the changed initializer is its tail value or
//!   a `return` value, either bare or directly inside `Ok(..)` / `Err(..)` /
//!   `Some(..)`, and the call's adapter leaves the same wrapper the expected
//!   operand spells;
//! - the other operand is exactly that wrapper around one `Path { .. }`
//!   literal whose path agrees with the constructed one and which gives the
//!   changed field a literal value;
//! - the literal's type (and every type it embeds) compares with a derived
//!   `PartialEq`;
//! - the changed initializer, before and after the diff, evaluates over the
//!   call's literal arguments to two different values and the expected
//!   literal is one of them, so the test cannot pass on both versions
//!   (equivalent at the input) or fail on both;
//! - the same variant-name head and test-build gates as the #6578 pattern
//!   rule, except that the owner may return the variant from other places too
//!   (#20616) when each of them gives the field, at the call's literal
//!   arguments, a value the expected literal does not hold. The compared
//!   value then came from the changed literal and no other.
//!
//! Anything the gates cannot read leaves the missing-field fact in place.

use super::{
    field_pinned_to_literal, initialized_field, is_value_literal, literal_head_offsets,
    literal_heads, path_before, single_variant_group,
};
use crate::analysis::classify::value_transfer::{EvalOutcome, ExactInputs, evaluate_initializer};
use crate::analysis::extract::mask_comments_and_strings;

const WRAPPERS: [&str; 3] = ["Err", "Ok", "Some"];

/// The changed initializer with its base-side text and the owner it sits in.
pub(in crate::analysis::classify) struct ChangedInitializer<'a> {
    pub(in crate::analysis::classify) field: &'a super::ConstructedField<'a>,
    /// The diff's base-side text of the changed line (`index: idx + 1`).
    pub(in crate::analysis::classify) before: &'a str,
}

/// Whether `assertion`, in a test whose body is `test_body`, is an exact
/// equality between a direct owner call and a literal that pins the changed
/// field (see the module docs for every gate). `names_owner` settles the
/// call's spelled qualifier on the owner, `production_heads` counts the
/// production `Last {` heads, and `compares_strictly` answers whether a
/// literal of the spelled path compares every field with a derived `==`.
pub(in crate::analysis::classify) fn equality_pins_constructed_field(
    changed: &ChangedInitializer<'_>,
    test_body: &str,
    assertion: &str,
    names_owner: &dyn Fn(&[String]) -> bool,
    production_heads: &dyn Fn(&str) -> usize,
    compares_strictly: &dyn Fn(&str) -> bool,
) -> bool {
    let constructed = changed.field;
    let Some(field) = initialized_field(constructed.probe_expression) else {
        return false;
    };
    let Some(before_value) = initialized_value(changed.before, field) else {
        return false;
    };
    let Some(after_value) = initialized_value(constructed.probe_expression, field) else {
        return false;
    };
    let Some(site) = constructed
        .probe_line
        .checked_sub(constructed.owner_start_line)
        .and_then(|offset| {
            returned_literal_site(constructed.owner_body, offset, constructed.probe_expression)
        })
    else {
        return false;
    };
    let Some(last) = site.path.last() else {
        return false;
    };
    let Some((left, right)) = equality_operands(assertion) else {
        return false;
    };
    let Some((call, adapter, expected)) = owner_side(left, constructed.owner_name)
        .map(|(call, adapter)| (call, adapter, right))
        .or_else(|| {
            owner_side(right, constructed.owner_name).map(|(call, adapter)| (call, adapter, left))
        })
    else {
        return false;
    };
    let Some(qualifier) = super::direct_owner_call_qualifier(call, constructed.owner_name) else {
        return false;
    };
    if !names_owner(&qualifier) {
        return false;
    }
    // The wrapper the compared value still carries after the call's adapter.
    let compared_wrapper = match (adapter, site.wrapper) {
        (None, wrapper) => wrapper,
        (Some("unwrap_err"), Some("Err")) | (Some("unwrap"), Some("Ok" | "Some")) => None,
        _ => return false,
    };
    let Some(inner) = unwrap_constructor(expected, compared_wrapper) else {
        return false;
    };
    let inner_masked = mask_comments_and_strings(inner);
    let Some(written) = whole_literal_path(&inner_masked) else {
        return false;
    };
    let Some(group) = single_variant_group(inner, &inner_masked, &site.path) else {
        return false;
    };
    let Some(pinned) = pinned_literal(group, field) else {
        return false;
    };
    let Some(rivals) = rival_returns(constructed.owner_body, last, site.open, field) else {
        return false;
    };
    let Some(inputs) = call_inputs(constructed, call, &[before_value, after_value], &rivals) else {
        return false;
    };
    let (Some(old), Some(new)) = (
        exact_render(before_value, &inputs),
        exact_render(after_value, &inputs),
    ) else {
        return false;
    };
    old != new
        && (pinned == old || pinned == new)
        && field_pinned_to_literal(group, field)
        && compares_strictly(&site.path.join("::"))
        && compares_strictly(&written.join("::"))
        && !builds_outside_compared_literals(test_body, last)
        // Every other place the owner returns the variant from gives the field
        // another value at this input, so the equality cannot hold there.
        && rivals
            .iter()
            .all(|rival| exact_render(rival.value, &inputs).is_some_and(|value| value != pinned))
        && production_heads(last) == 1 + rivals.len()
}

/// What another returned literal of the owner gives the changed field.
struct RivalField<'b> {
    /// The whole entry (`index: idx`, or a shorthand `index`).
    entry: &'b str,
    value: &'b str,
}

/// The entry for `field` in each literal of the owner that spells `last {`,
/// other than the changed one opening at `changed_open`. None when one of them
/// is not itself returned as it is written, or does not spell the field.
fn rival_returns<'b>(
    owner_body: &'b str,
    last: &str,
    changed_open: usize,
    field: &str,
) -> Option<Vec<RivalField<'b>>> {
    let masked = mask_comments_and_strings(owner_body);
    literal_head_offsets(&masked, last)
        .filter_map(|at| Some(at + masked[at..].find('{')?))
        .filter(|open| *open != changed_open)
        .map(|open| {
            literal_site(&masked, open)?;
            let group = owner_body.get(open + 1..matching_close(&masked, open)?)?;
            group_entries(group).into_iter().find_map(|range| {
                let entry = group[range].trim();
                let value = if entry == field {
                    entry
                } else {
                    initialized_value(entry, field)?
                };
                Some(RivalField { entry, value })
            })
        })
        .collect()
}

/// The value text of a `field: value` initializer, without a trailing comma.
fn initialized_value<'t>(expression: &'t str, field: &str) -> Option<&'t str> {
    let (name, value) = expression.trim().split_once(':')?;
    let value = value.trim().trim_end_matches(',').trim();
    (name.trim() == field && !value.is_empty()).then_some(value)
}

/// The owner-side literal: its path and the one constructor around it.
struct LiteralSite {
    /// The byte offset of the literal's `{` in the owner's body.
    open: usize,
    path: Vec<String>,
    wrapper: Option<&'static str>,
}

/// The struct or struct-variant literal holding `expression` on line
/// `offset` of `owner_body`, when that literal (bare or directly inside one
/// `Err`/`Ok`/`Some`) is a `return` value or the owner's tail. The literal may
/// open on an earlier line.
fn returned_literal_site(owner_body: &str, offset: usize, expression: &str) -> Option<LiteralSite> {
    let masked = mask_comments_and_strings(owner_body);
    let line_start: usize = owner_body
        .split_inclusive('\n')
        .take(offset)
        .map(str::len)
        .sum();
    let line = owner_body[line_start..].lines().next()?;
    let at = line_start + line.find(expression.trim())?;
    let bytes = masked.as_bytes();
    let mut depth = 0usize;
    let mut open = None;
    for (index, byte) in bytes[..at].iter().enumerate().rev() {
        match byte {
            b'}' | b')' | b']' => depth += 1,
            b'{' if depth == 0 => {
                open = Some(index);
                break;
            }
            // A field initializer sits directly in the literal's braces,
            // never inside an open parenthesis or bracket.
            b'(' | b'[' if depth == 0 => return None,
            b'{' | b'(' | b'[' => depth -= 1,
            _ => {}
        }
    }
    literal_site(&masked, open?)
}

/// The literal whose `{` is at `open` in the masked owner body, when it (bare
/// or directly inside one `Err`/`Ok`/`Some`) is a `return` value or the
/// owner's tail.
fn literal_site(masked: &str, open: usize) -> Option<LiteralSite> {
    let path = path_before(&masked[..open])?;
    let head_text = masked[..open].trim_end();
    let head_start = head_text.len().checked_sub(path.join("::").len())?;
    if !head_text[head_start..].eq(path.join("::").as_str()) {
        return None;
    }
    let close = matching_close(masked, open)?;
    let before_head = masked[..head_start].trim_end();
    let after_literal = &masked[close + 1..];
    let (wrapper, before_exit, after_exit) = match WRAPPERS.iter().find(|wrapper| {
        before_head
            .strip_suffix('(')
            .and_then(|text| text.trim_end().strip_suffix(**wrapper))
            .is_some_and(|text| text.chars().next_back().is_none_or(is_boundary))
    }) {
        Some(wrapper) => {
            let before = before_head
                .strip_suffix('(')?
                .trim_end()
                .strip_suffix(wrapper)?
                .trim_end();
            let after = after_literal.trim_start().strip_prefix(')')?;
            (Some(*wrapper), before, after)
        }
        None => (None, before_head, after_literal),
    };
    let after_exit = after_exit.trim_start();
    let returned = before_exit
        .strip_suffix("return")
        .is_some_and(|text| text.chars().next_back().is_none_or(is_boundary))
        && (after_exit.starts_with(';') || after_exit.starts_with('}'));
    // The owner's tail: only the function's own closing brace follows.
    let tail = after_exit == "}" && before_exit.ends_with(['{', ';', '}']);
    (returned || tail).then_some(LiteralSite {
        open,
        path,
        wrapper,
    })
}

fn is_boundary(ch: char) -> bool {
    !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':')
}

/// The byte offset of the `}` closing the `{` at `open` in `masked`.
fn matching_close(masked: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in masked.bytes().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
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

/// The two compared operands of an `assert_eq!` (a message may follow).
fn equality_operands(assertion: &str) -> Option<(&str, &str)> {
    const MACRO: &str = "assert_eq!(";
    let trimmed = assertion.trim_start();
    if !trimmed.starts_with(MACRO) {
        return None;
    }
    let open = assertion.len() - trimmed.len() + MACRO.len();
    let ranges = top_level_ranges(assertion, open)?;
    let first = ranges.first()?;
    let second = ranges.get(1)?;
    Some((
        assertion[first.clone()].trim(),
        assertion[second.clone()].trim(),
    ))
}

/// The comma-separated top-level argument spans from `open` to the
/// parenthesis that closes the macro call.
fn top_level_ranges(text: &str, open: usize) -> Option<Vec<std::ops::Range<usize>>> {
    let masked = mask_comments_and_strings(text);
    let mut depth = 0usize;
    let mut start = open;
    let mut ranges = Vec::new();
    for (index, byte) in masked.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => {
                ranges.push(start..index);
                return Some(ranges);
            }
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                ranges.push(start..index);
                start = index + 1;
            }
            _ => {}
        }
    }
    None
}

/// The owner call and its one adapter when `operand` is `owner(..)`,
/// `owner(..).unwrap_err()` or `owner(..).unwrap()`.
fn owner_side<'o>(operand: &'o str, owner: &str) -> Option<(&'o str, Option<&'static str>)> {
    let operand = operand.trim();
    let (call, adapter) = match ["unwrap_err", "unwrap"].iter().find_map(|adapter| {
        operand
            .strip_suffix("()")
            .and_then(|text| text.trim_end().strip_suffix(adapter))
            .and_then(|text| text.trim_end().strip_suffix('.'))
            .map(|call| (call.trim_end(), *adapter))
    }) {
        Some((call, adapter)) => (call, Some(adapter)),
        None => (operand, None),
    };
    call.contains(&format!("{owner}("))
        .then_some((call, adapter))
}

/// The literal inside `operand` when it is exactly `wrapper(literal)`, or
/// the whole operand when no wrapper is expected.
fn unwrap_constructor<'o>(operand: &'o str, wrapper: Option<&str>) -> Option<&'o str> {
    let operand = operand.trim();
    let Some(wrapper) = wrapper else {
        return Some(operand);
    };
    let inner = operand
        .strip_prefix(wrapper)?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    // The wrapper's parenthesis must be the one the operand ends with.
    let masked = mask_comments_and_strings(inner);
    let mut depth = 0isize;
    for byte in masked.bytes() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            _ => {}
        }
    }
    (depth == 0).then_some(inner.trim())
}

/// The path of `masked` when it is one whole `Path { .. }` literal.
fn whole_literal_path(masked: &str) -> Option<Vec<String>> {
    let masked = masked.trim();
    let open = masked.find('{')?;
    if matching_close(masked, open)? + 1 != masked.len() {
        return None;
    }
    let path = path_before(&masked[..open])?;
    (masked[..open].trim() == path.join("::")).then_some(path)
}

/// The literal text the group gives `field`, when it gives it a literal.
fn pinned_literal<'g>(group: &'g str, field: &str) -> Option<&'g str> {
    group_entries(group).into_iter().find_map(|range| {
        let (name, value) = group[range].split_once(':')?;
        let value = value.trim();
        (name.trim() == field && super::is_literal(value)).then_some(value)
    })
}

/// The comma-separated top-level entries of a literal's braces.
fn group_entries(group: &str) -> Vec<std::ops::Range<usize>> {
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
    entries
}

/// The owner's parameters bound to the call's literal arguments, when every
/// parameter the changed and `rivals` initializers read is a plain, non-`mut`
/// name that the owner's body names on the changed line and in the rival
/// initializers only (no rebinding or write can change it before a literal).
fn call_inputs(
    constructed: &super::ConstructedField<'_>,
    call: &str,
    values: &[&str],
    rivals: &[RivalField<'_>],
) -> Option<ExactInputs> {
    let owner_body = constructed.owner_body;
    let masked = mask_comments_and_strings(owner_body);
    let head = format!("fn {}", constructed.owner_name);
    let name_at = masked
        .match_indices(&head)
        .map(|(at, _)| at + head.len())
        .find(|end| {
            masked[*end..]
                .chars()
                .next()
                .is_some_and(|ch| ch == '(' || ch == '<' || ch.is_whitespace())
        })?;
    let params_open = name_at + masked[name_at..].find('(')?;
    let params = top_level_ranges(owner_body, params_open + 1)?;
    let params_close = params.last()?.end;
    let body_open = params_close + masked[params_close..].find('{')?;
    let call_open =
        call.find(&format!("{}(", constructed.owner_name))? + constructed.owner_name.len();
    let arguments = top_level_ranges(call, call_open + 1)?;
    let names: Vec<&str> = params
        .iter()
        .map(|range| owner_body[range.clone()].trim())
        .filter(|param| !param.is_empty())
        .map(|param| param.split_once(':').map(|(name, _)| name.trim()))
        .collect::<Option<_>>()?;
    let arguments: Vec<&str> = arguments
        .iter()
        .map(|range| call[range.clone()].trim())
        .filter(|argument| !argument.is_empty())
        .collect();
    if names.len() != arguments.len() {
        return None;
    }
    let probe_line = masked.lines().nth(
        constructed
            .probe_line
            .checked_sub(constructed.owner_start_line)?,
    )?;
    let body = &masked[body_open..];
    let mut inputs = ExactInputs::new();
    for (name, argument) in names.into_iter().zip(arguments) {
        let read = values
            .iter()
            .copied()
            .chain(rivals.iter().map(|rival| rival.value))
            .any(|value| super::super::operand_pin::whole_word_count(value, name) > 0);
        if !read {
            continue;
        }
        let argument = argument.trim_start_matches('&').trim();
        if !super::super::operand_pin::is_identifier(name)
            || !is_value_literal(argument)
            || super::super::operand_pin::whole_word_count(body, name)
                != super::super::operand_pin::whole_word_count(probe_line, name)
                    + rivals
                        .iter()
                        .map(|rival| super::super::operand_pin::whole_word_count(rival.entry, name))
                        .sum::<usize>()
        {
            return None;
        }
        inputs.insert(name.to_string(), argument.to_string());
    }
    Some(inputs)
}

/// The rendered exact value of `value` over `inputs`, when it evaluates.
fn exact_render(value: &str, inputs: &ExactInputs) -> Option<String> {
    match evaluate_initializer(value, inputs) {
        EvalOutcome::Exact { value, .. } => Some(value.render()),
        _ => None,
    }
}

/// Whether `test_body` spells a `last {` head anywhere but in a
/// constructor-shaped operand of an `assert_eq!` / `assert_ne!` (or a
/// pattern assertion): a value the test builds elsewhere might reach the
/// owner through shared state.
fn builds_outside_compared_literals(test_body: &str, last: &str) -> bool {
    let masked = mask_comments_and_strings(test_body);
    let total = literal_heads(&masked, last);
    let compared: usize = ["assert_eq!(", "assert_ne!("]
        .iter()
        .flat_map(|name| {
            masked
                .match_indices(name)
                .map(move |(at, _)| at + name.len())
        })
        .filter_map(|open| top_level_ranges(&masked, open))
        .flat_map(|ranges| ranges.into_iter().take(2))
        .map(|range| masked[range].trim())
        .filter(|operand| {
            std::iter::once(None)
                .chain(WRAPPERS.iter().map(|wrapper| Some(*wrapper)))
                .filter_map(|wrapper| unwrap_constructor(operand, wrapper))
                .any(|inner| whole_literal_path(inner).is_some())
        })
        .map(|operand| literal_heads(operand, last))
        .sum();
    total > compared + pattern_heads(&masked, last)
}

/// How many `last {` heads the pattern assertions' patterns spell.
fn pattern_heads(masked: &str, last: &str) -> usize {
    super::PATTERN_MACROS
        .iter()
        .flat_map(|name| masked.match_indices(name))
        .filter(|(at, name)| !(*name == "assert_matches!(" && masked[..*at].ends_with("debug_")))
        .filter_map(|(at, _)| super::macro_operands(&masked[at..]))
        .map(|(_, _, pattern_masked)| literal_heads(&pattern_masked, last))
        .sum()
}

#[cfg(test)]
mod tests;
