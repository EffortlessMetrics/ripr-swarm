//! The decision a float tolerance macro call makes over the two versions of an
//! owner's early-return literal (RIPR-SPEC-0197, #19534).
//!
//! `assert_delta!(1.0, owner("", ""))` expands to `if (x - y).abs() > d {
//! panic!(..) }`. It is read as an exact pin only through the closed
//! guard-return route, where the owner's two versions each return a float
//! literal for the call's literal arguments, by this rule: the call fails
//! on a version exactly when `(x - y).abs() > d` over that version's literal,
//! computed in `f64` (the width the owner's float literals are read at), and
//! it separates the versions when it fails on one and passes on the other.
//! Anything the arithmetic cannot settle (a literal that is not a finite
//! `f64`, a suffix, a non-finite difference) separates nothing.

use crate::analysis::syntax::{ToleranceCall, ToleranceOperand};

/// The text of the owner call and what the macro does with it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ToleranceReading<'a> {
    /// The operand that is not the float literal.
    pub(super) owner_call: &'a str,
    /// The float literal operand as written, sign included.
    pub(super) pinned_text: String,
    pinned: f64,
    /// Whether the literal is the first macro argument.
    pinned_first: bool,
    first_minus_second: bool,
    delta: f64,
}

impl<'a> ToleranceReading<'a> {
    /// `call` as one float literal and one other operand, with a delta that
    /// is a non-negative finite `f64`. `None` for every other shape.
    pub(super) fn of(call: &'a ToleranceCall) -> Option<Self> {
        let [first, second] = &call.operands;
        let (owner_call, literal, pinned_first) = match (first, second) {
            (ToleranceOperand::Other(owner), ToleranceOperand::Float { negative, text }) => {
                (owner.as_str(), (*negative, text.as_str()), false)
            }
            (ToleranceOperand::Float { negative, text }, ToleranceOperand::Other(owner)) => {
                (owner.as_str(), (*negative, text.as_str()), true)
            }
            _ => return None,
        };
        let pinned = f64_literal(literal.1, literal.0)?;
        let delta = f64_literal(&call.delta, false)?;
        Some(Self {
            owner_call,
            pinned_text: format!("{}{}", if literal.0 { "-" } else { "" }, literal.1),
            pinned,
            pinned_first,
            first_minus_second: call.first_minus_second,
            delta,
        })
    }

    /// Whether the macro's check fails when the owner call returns `value`:
    /// `(l - r).abs() > delta` in `f64`. `None` when `value`, the difference
    /// or the comparison is not finite.
    fn fails(&self, value: f64) -> Option<bool> {
        let (first, second) = if self.pinned_first {
            (self.pinned, value)
        } else {
            (value, self.pinned)
        };
        let (left, right) = if self.first_minus_second {
            (first, second)
        } else {
            (second, first)
        };
        let difference = left - right;
        (value.is_finite() && difference.is_finite()).then(|| difference.abs() > self.delta)
    }

    /// Whether the call fails on exactly one of the two versions' returns.
    pub(super) fn separates(&self, before: f64, after: f64) -> bool {
        matches!((self.fails(before), self.fails(after)), (Some(a), Some(b)) if a != b)
    }
}

/// `text` as the `f64` rustc reads: underscores dropped, an `f64` suffix
/// allowed, any other suffix refused, and only a finite value kept.
fn f64_literal(text: &str, negative: bool) -> Option<f64> {
    let digits = text.strip_suffix("f64").unwrap_or(text).replace('_', "");
    if digits.is_empty() || !digits.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let value: f64 = digits.parse().ok()?;
    value
        .is_finite()
        .then_some(if negative { -value } else { value })
}

#[cfg(test)]
mod tests;
