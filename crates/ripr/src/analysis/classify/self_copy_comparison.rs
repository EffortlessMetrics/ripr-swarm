//! #16227: admit a copy self-comparison only through an owner-side authority
//! that establishes non-reflexive equality on a witnessed `f64` push. Text shape
//! alone never lifts the #16154 cap; `call_deletion` and ordinary derived-equality
//! controls stay capped.

use super::owner_pin::{OwnerPinSyntax, non_reflexive_f64_push_receiver};
use super::reveal::{compares_value_with_its_own_copy, self_copy_compared_place};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::OracleFact;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::domain::{Probe, ProbeFamily};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct SelfCopyComparisonAuthority {
    /// `&mut Vec<f64>` parameter that receives the non-reflexive push.
    receiver: String,
}

impl SelfCopyComparisonAuthority {
    pub(in crate::analysis) fn establish(
        probe: &Probe,
        owner: &FunctionSummary,
        index: &RustIndex,
    ) -> Option<Self> {
        if !matches!(probe.family, ProbeFamily::SideEffect) {
            return None;
        }
        let receiver = non_reflexive_f64_push_receiver(probe, owner, index)?;
        Some(Self { receiver })
    }

    pub(in crate::analysis) fn admits(
        &self,
        test: &TestSummary,
        assertion: &OracleFact,
        owner: &FunctionSummary,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        if !compares_value_with_its_own_copy(&assertion.text)
            || !syntax.admits(test, assertion, index)
        {
            return false;
        }
        non_reflexive_push_assertion_admits(test, assertion, owner)
    }
}

/// The assertion compares the same `&mut` collection place the test lent to
/// the owner for the non-reflexive push, on a call recorded before the assertion.
fn non_reflexive_push_assertion_admits(
    test: &TestSummary,
    assertion: &OracleFact,
    owner: &FunctionSummary,
) -> bool {
    let Some(compared) = self_copy_compared_place(&assertion.text) else {
        return false;
    };
    let place = compact_text(&compared);
    test.calls.iter().any(|call| {
        call.name == owner.name
            && call.line < assertion.line
            && owner_call_admits_non_reflexive_push(
                &compact_text(&mask_comments_and_strings(call.text.as_str())),
                &owner.name,
                &place,
            )
    })
}

/// Owner call passes the exact `&mut place` and a float literal where `x / x` is
/// not reflexive (NaN, infinite, or zero).
fn owner_call_admits_non_reflexive_push(compact: &str, owner: &str, place: &str) -> bool {
    let bytes = compact.as_bytes();
    let mut search = 0usize;
    while let Some(relative) = compact[search..].find(owner) {
        let offset = search + relative;
        let end_owner = offset + owner.len();
        let before_ok = offset == 0 || !is_ident_byte(bytes[offset - 1]);
        let after_owner = bytes.get(end_owner) == Some(&b'(');
        if before_ok && after_owner {
            let suffix = &compact[end_owner + 1..];
            if let Some(close) = suffix.find(')')
                && call_args_admit_non_reflexive_push(&suffix[..close], place)
            {
                return true;
            }
        }
        search = end_owner.max(search + 1);
    }
    false
}

fn call_args_admit_non_reflexive_push(args: &str, place: &str) -> bool {
    let mut saw_place = false;
    let mut saw_divisor = false;
    for arg in split_top_level_args(args) {
        let arg = compact_text(arg);
        if arg.is_empty() {
            continue;
        }
        if let Some(rest) = arg.strip_prefix("&mut") {
            if rest == place && mut_place_argument_ends(&arg, place) {
                saw_place = true;
                continue;
            }
            return false;
        }
        if is_non_reflexive_division_literal(&arg) {
            saw_divisor = true;
        } else {
            return false;
        }
    }
    saw_place && saw_divisor
}

fn mut_place_argument_ends(compact_arg: &str, place: &str) -> bool {
    let needle = format!("&mut{place}");
    compact_arg.strip_prefix(&needle).is_some_and(|suffix| {
        matches!(
            suffix.chars().next(),
            None | Some(',' | ')') // reject `.`, `[`, and identifier continuations
        )
    })
}

fn split_top_level_args(args: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in args.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&args[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&args[start..]);
    parts
}

fn is_non_reflexive_division_literal(arg: &str) -> bool {
    let arg = arg.trim_start_matches('-');
    if matches!(
        arg,
        "f64::NAN"
            | "f32::NAN"
            | "f64::INFINITY"
            | "f32::INFINITY"
            | "std::f64::NAN"
            | "std::f32::NAN"
            | "std::f64::INFINITY"
            | "std::f32::INFINITY"
            | "f64::NEG_INFINITY"
            | "f32::NEG_INFINITY"
            | "std::f64::NEG_INFINITY"
            | "std::f32::NEG_INFINITY"
    ) {
        return true;
    }
    let cleaned: String = arg.chars().filter(|character| *character != '_').collect();
    let number = cleaned
        .strip_suffix("f64")
        .or_else(|| cleaned.strip_suffix("f32"))
        .unwrap_or(cleaned.as_str());
    let is_float_form = number.contains('.') || number.len() != cleaned.len();
    is_float_form && number.parse::<f64>().is_ok_and(|value| value == 0.0)
}

fn is_ident_byte(byte: u8) -> bool {
    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_'
}

fn compact_text(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

#[cfg(test)]
mod tests;
