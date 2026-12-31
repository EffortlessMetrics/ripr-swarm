//! #21720: a changed `return Err(payload);` whose payload is a literal, a text
//! built from one, or a `format!` with a changed fixed part.
//!
//! The changed exit is the owner's only source of an error, so a test that
//! compares the error with its old value fails on the new one. Which macro
//! `format!` names is the caller's question.

use super::{ReturnPathGate, constructor_call_span, return_path_gate_from};
use crate::analysis::facts::FunctionSummary;
use crate::domain::{Probe, ProbeFamily};

/// What the changed error is built from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum ErrorPayload {
    /// `Err(1)`, `Err(true)`.
    Scalar,
    /// `Err("a")`, `Err("a".to_string())`.
    Text,
    /// `Err(format!("a {n}"))`.
    Format,
}

/// The kind of error the changed line returns in both versions, when the
/// change is inside its value and the owner has no other exit that builds an
/// error (a second `Err(..)`, a `?`, an exit this reader cannot name).
pub(in crate::analysis) fn changed_error_payload(
    probe: &Probe,
    owner: &FunctionSummary,
) -> Option<ErrorPayload> {
    if !matches!(
        probe.family,
        ProbeFamily::ErrorPath | ProbeFamily::ReturnValue
    ) || probe.owner.as_ref() != Some(&owner.id)
    {
        return None;
    }
    let (old, new) = (
        error_payload(probe.before.as_deref()?)?,
        error_payload(&probe.expression)?,
    );
    let kind = payload_kind(new)?;
    let changed = match kind {
        ErrorPayload::Format => {
            super::super::related_tests::changes_only_string_literals(Some(old), Some(new))
        }
        ErrorPayload::Scalar | ErrorPayload::Text => old != new && payload_kind(old) == Some(kind),
    };
    if !changed {
        return None;
    }
    let changed_line = probe.location.line.checked_sub(owner.start_line)?;
    matches!(
        return_path_gate_from(
            &owner.body,
            &probe.expression,
            probe.before.as_deref(),
            changed_line,
        )?,
        ReturnPathGate::Any | ReturnPathGate::Head("Err")
    )
    .then_some(kind)
}

/// The argument of the one `Err(..)` that `statement` returns.
fn error_payload(statement: &str) -> Option<&str> {
    let value = statement.trim().trim_end_matches(';').trim_end();
    let value = value.strip_prefix("return ").map_or(value, str::trim_start);
    let close = constructor_call_span(value, "Err")?;
    value.get("Err(".len()..close).map(str::trim)
}

/// A type that converts from a text may drop or reword it, so `"a".into()` is
/// not read.
fn payload_kind(payload: &str) -> Option<ErrorPayload> {
    if constructor_call_span(payload, "format!").is_some() {
        return Some(ErrorPayload::Format);
    }
    if !super::super::owner_value::is_str_reading_literal(payload) || payload.ends_with(".into()") {
        return None;
    }
    let text = payload.starts_with('"') || payload.starts_with("String::");
    Some(if text {
        ErrorPayload::Text
    } else {
        ErrorPayload::Scalar
    })
}

/// `operand` without a final `.to_string()` or `.as_str()`, which give a
/// `String` or `&str` back unchanged.
pub(super) fn same_text(operand: &str) -> &str {
    let operand = operand.trim();
    [".to_string()", ".as_str()"]
        .into_iter()
        .find_map(|same| operand.strip_suffix(same))
        .unwrap_or(operand)
}

/// The call whose error `operand` reads as a text: `call.unwrap_err()` or its
/// `.expect_err("..")` twin, as it is or through [`same_text`].
pub(super) fn unwrapped_text_err_call(operand: &str) -> Option<&str> {
    super::unwrapped_err_call(same_text(operand))
}

#[cfg(test)]
mod tests;
