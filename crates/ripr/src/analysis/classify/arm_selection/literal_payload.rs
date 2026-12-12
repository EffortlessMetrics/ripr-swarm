//! #17419 (1): a variant pattern whose tuple payload holds literals
//! (`Some(0) =>`, `Pair(1, _) =>`) is judged entry by entry against an
//! input whose payload is all literals (`Some(0)`).
//!
//! Before this, any refutable payload made the arm `Unknown`, so a test that
//! calls the owner with exactly the payload the arm matches never selected
//! it. Only positional `(..)` payloads are read; each entry must be a
//! literal or an irrefutable binding (`_`, `v`, `ref v`). A struct payload,
//! a `..` rest, a nested variant, a range or a path refuses, and so does an
//! input payload entry that is not a literal or a literal of another kind.

use super::{ArmSelection, LiteralValue, literal_value, payload_is_irrefutable};
use crate::analysis::classify::reveal::split_top_level_arguments;

/// One positional payload entry: the literal it compares with, or `None`
/// for a binding or `_` that takes any value.
pub(super) type LiteralPayload = Vec<Option<LiteralValue>>;

/// The entries of a refutable pattern payload written as `(..)`, when every
/// entry is a literal or an irrefutable binding and at least one is a
/// literal.
pub(super) fn pattern_literal_payload(text: &str, payload: &str) -> Option<LiteralPayload> {
    if !text.trim_end().ends_with(')') {
        return None;
    }
    let entries = split_top_level_arguments(payload)?
        .into_iter()
        .map(|entry| {
            let entry = entry.trim();
            if entry.is_empty() || entry == ".." {
                return None;
            }
            match literal_value(entry) {
                Some(literal) => Some(Some(literal)),
                None => payload_is_irrefutable(entry).then_some(None),
            }
        })
        .collect::<Option<Vec<_>>>()?;
    entries.iter().any(Option::is_some).then_some(entries)
}

/// The entries of an input payload written as `(..)`, when every entry is a
/// literal.
pub(super) fn input_literal_payload(text: &str, payload: &str) -> Option<LiteralPayload> {
    if !text.trim_end().ends_with(')') {
        return None;
    }
    split_top_level_arguments(payload)?
        .into_iter()
        .map(|entry| literal_value(entry).map(Some))
        .collect()
}

/// A pattern payload against an input payload of the same variant: every
/// literal entry equal is `Selects`, a literal of the same kind that differs
/// is `SelectsOther`, and a length or kind mismatch is `Unknown`.
pub(super) fn judge_literal_payload(
    pattern: &LiteralPayload,
    input: &LiteralPayload,
) -> ArmSelection {
    if pattern.len() != input.len() {
        return ArmSelection::Unknown;
    }
    let mut selection = ArmSelection::Selects;
    for (expected, actual) in pattern.iter().zip(input) {
        let (Some(expected), Some(actual)) = (expected, actual) else {
            continue;
        };
        if std::mem::discriminant(expected) != std::mem::discriminant(actual) {
            return ArmSelection::Unknown;
        }
        if expected != actual {
            selection = ArmSelection::SelectsOther;
        }
    }
    selection
}

#[cfg(test)]
mod tests;
