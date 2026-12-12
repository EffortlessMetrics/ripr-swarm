//! Guards on the bound-receiver credit branch (#19409).
//!
//! `strong_oracle_observes_owner_method_on_bound_receiver` reads an exact
//! assertion on a method's call (or on a local bound to its result) as an
//! observation of the changed line. Two shapes make that reading false, and
//! both withhold the credit here (fail closed, never invent credit):
//!
//! 1. The changed line is a `self.<field>` store the returned value need not
//!    carry (`self.total += amount * 2` before `return amount`): the result is
//!    the same before and after the edit. [`unreturned_field_store`] answers
//!    true when no other line of the owner reads `self.<field>` (or returns
//!    `self`), so the value cannot depend on the store. A store whose field
//!    the owner reads elsewhere, and a store a test reads back through the
//!    field itself (the side-effect branch), keep their credit.
//! 2. The test replaces the method on the receiver before calling it
//!    (`v.bump = lambda ...`, `setattr(v, "bump", ...)`, `patch.object(v,
//!    "bump", ...)`): the call never runs the owner. [`test_replaces_method`]
//!    reads the test body for such a write.

use super::effect_alignment::self_attribute_write;
use super::related_tests::{is_python_identifier_char, python_text_hides_code};
use super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;

/// Whether the changed `line_text` of method owner `owner` stores to a
/// `self.<field>` that no other line of the owner reads, so the owner's
/// returned value cannot carry the change. `owner_source` is the owner's
/// file; fails closed to `false` (credit unchanged) when the line is not a
/// plain field store or the owner span is not readable.
pub(super) fn unreturned_field_store(
    owner_source: &str,
    owner: &PythonOwner,
    line: usize,
    line_text: &str,
) -> bool {
    if !matches!(owner.owner_kind, Some(OwnerKind::Method)) {
        return false;
    }
    let Some(field) = self_attribute_write(line_text.trim()) else {
        return false;
    };
    let needle = format!("self.{field}");
    let mut span = 0usize;
    for (index, text) in owner_source.lines().enumerate() {
        let number = index + 1;
        if number < owner.start_line || number > owner.end_line {
            continue;
        }
        span += 1;
        if number == line {
            continue;
        }
        let code = text.split('#').next().unwrap_or(text).trim();
        if returns_self(code) || (reads_field(code, &needle) && !plain_store_of(code, field)) {
            return false;
        }
    }
    span > 0
}

/// `return self` (not `return self.x` or `return selfish`).
fn returns_self(code: &str) -> bool {
    code.strip_prefix("return self").is_some_and(|rest| {
        !rest.starts_with(|ch: char| is_python_identifier_char(ch) || ch == '.')
    })
}

fn reads_field(code: &str, needle: &str) -> bool {
    code.match_indices(needle).any(|(idx, _)| {
        !code[..idx].ends_with(is_python_identifier_char)
            && !code[idx + needle.len()..].starts_with(is_python_identifier_char)
    })
}

/// `self.field = value` whose value does not read the field.
fn plain_store_of(code: &str, field: &str) -> bool {
    let needle = format!("self.{field}");
    code.strip_prefix(needle.as_str())
        .and_then(|rest| rest.trim_start().strip_prefix('='))
        .is_some_and(|value| !value.starts_with('=') && !reads_field(value, &needle))
}

/// Whether the test body replaces `method` on an object: an assignment
/// `<recv>.<method> = ...`, or a `setattr(...)`, `patch...(...)` or
/// `monkeypatch...(...)` line that names the method as a string.
pub(super) fn test_replaces_method(test: &PythonTest, method: &str) -> bool {
    let body = test.body_text.as_str();
    let dotted = format!(".{method}");
    let assigned = body.match_indices(dotted.as_str()).any(|(idx, _)| {
        let rest = &body[idx + dotted.len()..];
        !rest.starts_with(is_python_identifier_char)
            && !python_text_hides_code(body, idx)
            && rest
                .trim_start_matches([' ', '\t'])
                .strip_prefix('=')
                .is_some_and(|after| !after.starts_with('='))
    });
    assigned
        || body.lines().any(|text| {
            ["setattr", "patch", "monkeypatch"]
                .iter()
                .any(|call| text.contains(call))
                && [format!("\"{method}\""), format!("'{method}'")]
                    .iter()
                    .any(|quoted| text.contains(quoted.as_str()))
        })
}

#[cfg(test)]
mod tests;
