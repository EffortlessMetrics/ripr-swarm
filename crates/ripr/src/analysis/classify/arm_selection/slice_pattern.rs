//! #6649: slice patterns (`[1, len, ..]`) judged against an array literal
//! input (`&[1, 3, 0]`).
//!
//! Only the length and the literal elements decide: a pattern element is a
//! literal, `_` or a plain binding, and one `..` (or `rest @ ..`) stands for
//! any run. An input element that is not a literal, a repeat array
//! (`[0; 4]`) and any other element pattern read as unknown.

use super::super::reveal::split_top_level_arguments;
use super::{
    ArmSelection, PatternHead, catch_all_binding, judge_alternative, literal_value, pattern_head,
};

/// The head of a slice pattern alternative, or `None` when it is not one.
pub(super) fn slice_pattern(alternative: &str) -> Option<PatternHead> {
    let mut head = Vec::new();
    let mut tail = Vec::new();
    let mut rest = false;
    for element in elements(alternative.trim())? {
        let is_rest = element == ".."
            || element.split_once('@').is_some_and(|(name, pattern)| {
                pattern.trim() == ".." && catch_all_binding(name).is_some()
            });
        if is_rest {
            if rest {
                return Some(PatternHead::Opaque);
            }
            rest = true;
            continue;
        }
        let element = pattern_head(element);
        if !matches!(
            element,
            PatternHead::Literal(_) | PatternHead::CatchAll | PatternHead::Binding(_)
        ) {
            return Some(PatternHead::Opaque);
        }
        if rest {
            tail.push(element);
        } else {
            head.push(element);
        }
    }
    Some(PatternHead::Slice { head, rest, tail })
}

/// The head of an array-literal input (`[1, 2]`, `&[1, 2]`, either in
/// parentheses), or `None` when the input is not written as one.
pub(super) fn slice_input(input: &str) -> Option<PatternHead> {
    let mut text = input.trim();
    while let Some(inner) = text
        .strip_prefix('(')
        .and_then(|text| text.strip_suffix(')'))
    {
        text = inner.trim();
    }
    let text = text.strip_prefix('&').unwrap_or(text).trim_start();
    let head = elements(text)?
        .into_iter()
        .map(|element| literal_value(element).map(PatternHead::Literal))
        .collect::<Option<Vec<_>>>();
    Some(head.map_or(PatternHead::Opaque, |head| PatternHead::Slice {
        head,
        rest: false,
        tail: Vec::new(),
    }))
}

/// The top-level elements of exactly one `[..]` group.
fn elements(text: &str) -> Option<Vec<&str>> {
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    let mut depth = 0i32;
    for byte in crate::analysis::extract::mask_comments_and_strings(inner).bytes() {
        match byte {
            b'[' => depth += 1,
            b']' => depth -= 1,
            _ => {}
        }
        // `[1][0..]`: the first group closes before the text ends.
        if depth < 0 {
            return None;
        }
    }
    let mut elements = split_top_level_arguments(inner)?
        .into_iter()
        .map(str::trim)
        .collect::<Vec<_>>();
    if elements.last().is_some_and(|last| last.is_empty()) {
        elements.pop();
    }
    Some(elements)
}

/// A slice pattern against an array-literal input.
pub(super) fn judge_slice(
    head: &[PatternHead],
    rest: bool,
    tail: &[PatternHead],
    input: &[PatternHead],
) -> ArmSelection {
    let fixed = head.len() + tail.len();
    if input.len() < fixed || !rest && input.len() != fixed {
        return ArmSelection::SelectsOther;
    }
    let mut selection = ArmSelection::Selects;
    let from_end = input.iter().skip(input.len() - tail.len());
    for (pattern, value) in head.iter().zip(input).chain(tail.iter().zip(from_end)) {
        match judge_alternative(pattern, value) {
            ArmSelection::SelectsOther => return ArmSelection::SelectsOther,
            ArmSelection::Unknown => selection = ArmSelection::Unknown,
            ArmSelection::Selects => {}
        }
    }
    selection
}
