//! Which elements of a changed list literal an assertion selects when its
//! compared operand ends in a chain of literal slices and integer indexes
//! (#20312): `triple(1, 2, 3)[:1] == [1]` reads element 0 only, and
//! `triple(1, 2, 3)[-2] == 3` reads element 1 of a three-element list. A child
//! of `sink_alignment` so it shares the quote-blanking helper.

use super::super::method_result_local::result_local_mutated;
use super::super::no_behavior::matching_call_paren;
use super::super::related_tests::builtin_is_shadowed;
use super::*;

/// The elements of a `len`-element list that `oracle` compares, by position,
/// when it is one equality whose one side is `<base><chain>` and whose other
/// side is a literal. `<chain>` is one or more `[..]` subscripts, each a
/// decimal integer or a slice of decimal integers, and holds at least one
/// slice or negative index. The base comes back with the positions, because
/// they hold only when it is the changed list itself ([`is_owner_result`]).
/// `None` for any other assertion, which keeps the reading the caller already
/// has.
pub(super) fn selected_list_elements(oracle: &str, len: usize) -> Option<(String, Vec<usize>)> {
    selected_elements(oracle, len).and_then(|selection| {
        (!selection.plain_index).then_some((selection.base, selection.positions))
    })
}

/// What a chain of literal subscripts selects from a sequence.
pub(super) struct Selection {
    /// The subscripted value, as spelled.
    pub(super) base: String,
    pub(super) positions: Vec<usize>,
    /// The chain is one non-negative index and nothing else.
    pub(super) plain_index: bool,
}

/// As [`selected_list_elements`], with a chain of one plain index marked
/// instead of left out.
pub(super) fn selected_elements(oracle: &str, len: usize) -> Option<Selection> {
    let blank = blank_quoted_strings(oracle);
    let blank = blank.split('#').next()?.trim();
    let (left, right) = compared_operands(blank)?;
    let ((base, subject), expected) = match (subscript_chain(left), subscript_chain(right)) {
        (Some(chain), None) => (chain, right),
        (None, Some(chain)) => (chain, left),
        _ => return None,
    };
    if !is_literal_text(expected) {
        return None;
    }
    let mut selected: Vec<usize> = (0..len).collect();
    let mut resolved_one_element = false;
    let mut beyond_plain_index = false;
    for link in subject {
        // A subscript below one element reads inside that element.
        if resolved_one_element {
            return None;
        }
        match parse_link(link)? {
            Link::Index(index) => {
                let position = normalized(index, selected.len())?;
                selected = vec![*selected.get(position)?];
                resolved_one_element = true;
                beyond_plain_index |= index < 0;
            }
            Link::Slice(start, stop, step) => {
                selected = slice_positions(selected.len(), start, stop, step)?
                    .into_iter()
                    .filter_map(|position| selected.get(position).copied())
                    .collect();
                beyond_plain_index = true;
            }
        }
    }
    Some(Selection {
        base: base.to_string(),
        positions: selected,
        plain_index: !beyond_plain_index,
    })
}

/// Whether `base` is the owner's result as the owner handed it back: the owner
/// call itself, or a local bound once to exactly that call and not changed or
/// aliased in the test. `sorted(triple(1, 2, 3))` and a local that was
/// reversed hold the same elements at other positions, and `repr(..)` holds
/// characters, so a subscript of those does not name an element of the
/// changed list.
pub(super) fn is_owner_result(base: &str, test: &PythonTest, owner: &PythonOwner) -> bool {
    let whole_call = |text: &str, callee: &str| {
        text.strip_prefix(callee)
            .is_some_and(|rest| rest.starts_with('('))
            && matching_call_paren(text, callee.len()) == Some(text.len() - 1)
    };
    if let Some((class, method)) = matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    )
    .then(|| owner.qualified_name.rsplit_once('.'))
    .flatten()
    {
        // The receiver's class is settled by the caller's own credit branches.
        let needle = format!(".{method}(");
        return base.rfind(&needle).is_some_and(|dot| {
            let open = dot + needle.len() - 1;
            matching_call_paren(base, open) == Some(base.len() - 1)
        }) || owner_method_result_locals(test, owner, class, method)
            .iter()
            .any(|local| local == base);
    }
    let callees = owner_module_callees(test, owner);
    if callees.iter().any(|callee| whole_call(base, callee)) {
        return true;
    }
    let awaited = owner.decorators.iter().any(|name| name == "async_def");
    owner_result_locals(test, &callees, awaited)
        .iter()
        .any(|local| local == base)
        && bound_value(&test.body_text, base).is_some_and(|value| {
            // The local reader also accepts `list(triple(..))` and
            // `sorted(triple(..))`; only the call itself keeps every position.
            let value = value.strip_prefix("await ").map_or(value, str::trim_start);
            callees.iter().any(|callee| {
                value
                    .strip_prefix(callee.as_str())
                    .is_some_and(|rest| rest.starts_with('('))
            })
        })
        && !result_local_mutated(&test.body_text, base, &|name| {
            builtin_is_shadowed(test, name)
        })
}

/// The text after `local =` on the line that binds it. The caller has
/// established that the body binds `local` once.
fn bound_value<'a>(body: &'a str, local: &str) -> Option<&'a str> {
    body.lines().find_map(|line| {
        let value = line
            .trim_start()
            .strip_prefix(local)?
            .trim_start()
            .strip_prefix('=')?;
        (!value.starts_with('=')).then(|| value.trim_start())
    })
}

/// The two operands of `assert L == R` (a message after a depth-0 comma is
/// dropped) or of a two-argument `assertEqual` family call.
pub(super) fn compared_operands(blank: &str) -> Option<(&str, &str)> {
    if let Some(body) = blank.strip_prefix("assert ") {
        let body = split_depth_zero(body, ",").first().copied()?;
        if [" and ", " or ", " if ", " not ", " in ", " is "]
            .iter()
            .any(|word| split_depth_zero(body, word).len() > 1)
        {
            return None;
        }
        let sides = split_depth_zero(body, "==");
        let [left, right] = sides.as_slice() else {
            return None;
        };
        // `!=`, `<=`, `>=` and `===` are not the plain equality.
        if left.ends_with(['!', '<', '>', '=']) || right.starts_with('=') {
            return None;
        }
        return Some((left.trim(), right.trim()));
    }
    let open = blank.find('(')?;
    let callee = blank[..open].rsplit('.').next()?;
    if ![
        "assertEqual",
        "assertListEqual",
        "assertSequenceEqual",
        "assertTupleEqual",
    ]
    .contains(&callee)
    {
        return None;
    }
    let arguments = blank[open + 1..].trim_end().strip_suffix(')')?;
    let arguments = split_depth_zero(arguments, ",");
    match arguments.as_slice() {
        [left, right] | [left, right, _] => Some((left.trim(), right.trim())),
        _ => None,
    }
}

/// `text` split at each depth-0 occurrence of `separator`.
fn split_depth_zero<'a>(text: &'a str, separator: &str) -> Vec<&'a str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut last = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && bytes[index..].starts_with(separator.as_bytes()) {
            parts.push(&text[last..index]);
            index += separator.len();
            last = index;
            continue;
        }
        index += 1;
    }
    parts.push(&text[last..]);
    parts
}

/// The base of `operand` and the subscripts that end it, when it is one dotted name or call
/// followed only by them and holds no other subscript. `None` for an operand
/// with no subscript, with an operator or space outside brackets, or with a
/// subscript anywhere else.
fn subscript_chain(operand: &str) -> Option<(&str, Vec<&str>)> {
    let bytes = operand.as_bytes();
    let mut depth = 0usize;
    let mut links = Vec::new();
    let mut chain_start = None;
    let mut open = 0;
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b'[' if depth == 0 => {
                let before = bytes.get(index.wrapping_sub(1)).copied();
                // A display, not a subscript: nothing callable or indexable
                // stands right before the bracket.
                if !before.is_some_and(|prev| {
                    prev == b')'
                        || prev == b']'
                        || prev == b'_'
                        || prev.is_ascii_alphanumeric()
                        || !prev.is_ascii()
                }) {
                    return None;
                }
                chain_start.get_or_insert(index);
                open = index;
                depth += 1;
            }
            b'(' | b'[' | b'{' => {
                // A call or a display after the chain began is not a link,
                // and a subscript inside an argument is another chain.
                if chain_start.is_some() || byte == b'[' {
                    let before = bytes.get(index.wrapping_sub(1)).copied();
                    let subscript = byte == b'['
                        && before.is_some_and(|prev| {
                            prev == b')'
                                || prev == b']'
                                || prev == b'_'
                                || prev.is_ascii_alphanumeric()
                                || !prev.is_ascii()
                        });
                    if chain_start.is_some() || subscript {
                        return None;
                    }
                }
                depth += 1;
            }
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 && byte == b']' && chain_start.is_some() {
                    links.push(&operand[open + 1..index]);
                }
            }
            _ if depth == 0 => {
                // Outside brackets only a dotted name may stand, and nothing
                // may follow the chain.
                if chain_start.is_some()
                    || !(byte == b'.'
                        || byte == b'_'
                        || byte.is_ascii_alphanumeric()
                        || !byte.is_ascii())
                {
                    return None;
                }
            }
            _ => {}
        }
    }
    let start = chain_start?;
    (depth == 0 && start > 0 && !links.is_empty()).then(|| (&operand[..start], links))
}

/// Whether quote-blanked `text` is a literal: no name other than `True`,
/// `False` and `None`, and no subscript or call.
pub(super) fn is_literal_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let mut word = String::new();
    let mut previous = None;
    let mut quote = None;
    for ch in text.chars().chain(std::iter::once(' ')) {
        // The blanked body of a string is not a name.
        if let Some(open) = quote {
            if ch == open {
                quote = None;
                previous = Some(ch);
            }
            continue;
        }
        if ch == '_' || ch.is_alphanumeric() {
            word.push(ch);
        } else {
            let numeric = word
                .chars()
                .next()
                .is_some_and(|first| first.is_ascii_digit());
            if !(word.is_empty() || numeric || ["True", "False", "None"].contains(&word.as_str())) {
                return false;
            }
            // A bracket right after a value subscripts or calls it.
            if (ch == '[' || ch == '(')
                && (!word.is_empty() || matches!(previous, Some(')' | ']' | '"' | '\'')))
            {
                return false;
            }
            word.clear();
            if ch == '"' || ch == '\'' {
                quote = Some(ch);
            }
        }
        previous = Some(ch);
    }
    true
}

enum Link {
    Index(i64),
    Slice(Option<i64>, Option<i64>, Option<i64>),
}

/// One subscript: a decimal integer, or two or three slice parts that are
/// each empty or a decimal integer.
fn parse_link(text: &str) -> Option<Link> {
    let bound = |part: &str| -> Option<Option<i64>> {
        let part = part.trim();
        if part.is_empty() {
            return Some(None);
        }
        let digits = part.strip_prefix('-').unwrap_or(part);
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        part.parse().ok().map(Some)
    };
    let parts: Vec<&str> = text.split(':').collect();
    match parts.as_slice() {
        [index] => bound(index)?.map(Link::Index),
        [start, stop] => Some(Link::Slice(bound(start)?, bound(stop)?, None)),
        [start, stop, step] => Some(Link::Slice(bound(start)?, bound(stop)?, bound(step)?)),
        _ => None,
    }
}

/// The position `index` names in a sequence of `len` elements; `None` when
/// Python would raise `IndexError`.
fn normalized(index: i64, len: usize) -> Option<usize> {
    let len = i64::try_from(len).ok()?;
    let position = if index < 0 { index + len } else { index };
    (0..len)
        .contains(&position)
        .then(|| usize::try_from(position).ok())
        .flatten()
}

/// The positions `[start:stop:step]` selects from a sequence of `len`
/// elements, in Python's order; `None` for a zero step.
fn slice_positions(
    len: usize,
    start: Option<i64>,
    stop: Option<i64>,
    step: Option<i64>,
) -> Option<Vec<usize>> {
    let len = i64::try_from(len).ok()?;
    let step = step.unwrap_or(1);
    if step == 0 {
        return None;
    }
    // Python's `slice.indices`: bounds count from the end when negative and
    // clamp to the sequence, with one position past either end for the
    // direction of travel.
    let (low, high) = if step > 0 { (0, len) } else { (-1, len - 1) };
    let clamp = |bound: i64| {
        let bound = if bound < 0 {
            bound.saturating_add(len)
        } else {
            bound
        };
        bound.clamp(low, high)
    };
    let mut position = start.map_or(if step > 0 { low } else { high }, clamp);
    let end = stop.map_or(if step > 0 { high } else { low }, clamp);
    let mut positions = Vec::new();
    while (step > 0 && position < end) || (step < 0 && position > end) {
        positions.push(usize::try_from(position).ok()?);
        position = position.checked_add(step)?;
    }
    Some(positions)
}
