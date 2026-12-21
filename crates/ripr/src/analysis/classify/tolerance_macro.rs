//! The decision a float tolerance macro call makes over the two versions of an
//! owner's early-return literal (RIPR-SPEC-0197, #19534).
//!
//! `assert_delta!(1.0, owner("", ""))` expands to `if (x - y).abs() > d {
//! panic!(..) }`. It is read as an exact pin only through the closed
//! guard-return route, where the owner's two versions each return a float
//! literal for the call's literal arguments, by this rule: the call fails
//! on a version exactly when `(x - y).abs() > d` over that version's literal,
//! and it separates the versions when it fails on one and passes on the other.
//! A file can give the spelled `f64` return type the meaning `f32` (an alias,
//! a `use .. as`, a macro that emits one), and no file scan closes every such
//! route, so the check is computed at both widths and must reach the same
//! answer at each. Anything the arithmetic cannot settle (a literal that is
//! not finite at either width, a suffix, a non-finite difference, a value on
//! an `f32` rounding tie) separates nothing.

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
    /// The pinned literal and the delta as rustc reads them at `f32`.
    narrow: Option<(f32, f32)>,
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
            narrow: f32_literal(literal.1, literal.0).zip(f32_literal(&call.delta, false)),
        })
    }

    /// Whether the macro's check fails when the owner call returns `value`:
    /// `(l - r).abs() > delta`, the same answer in `f64` and in `f32`. `None`
    /// when a value, the difference or the comparison is not finite at
    /// either width, or the two widths disagree.
    fn fails(&self, value: f64) -> Option<bool> {
        let wide = self.fails_at(self.pinned, value, self.delta)?;
        let (pinned, delta) = self.narrow?;
        let narrow = self.fails_at(pinned, narrowed(value)?, delta)?;
        (wide == narrow).then_some(wide)
    }

    fn fails_at<F: Float>(&self, pinned: F, value: F, delta: F) -> Option<bool> {
        let (first, second) = if self.pinned_first {
            (pinned, value)
        } else {
            (value, pinned)
        };
        let (left, right) = if self.first_minus_second {
            (first, second)
        } else {
            (second, first)
        };
        let difference = left - right;
        (value.finite() && difference.finite()).then(|| difference.magnitude() > delta)
    }

    /// Whether the call fails on exactly one of the two versions' returns.
    pub(super) fn separates(&self, before: f64, after: f64) -> bool {
        matches!((self.fails(before), self.fails(after)), (Some(a), Some(b)) if a != b)
    }
}

/// The two float widths the check is computed at.
trait Float: Copy + PartialOrd + std::ops::Sub<Output = Self> {
    fn finite(self) -> bool;
    fn magnitude(self) -> Self;
}

impl Float for f64 {
    fn finite(self) -> bool {
        self.is_finite()
    }
    fn magnitude(self) -> Self {
        self.abs()
    }
}

impl Float for f32 {
    fn finite(self) -> bool {
        self.is_finite()
    }
    fn magnitude(self) -> Self {
        self.abs()
    }
}

/// The `f32` rustc reads from the literal whose `f64` reading is `value`.
/// The literal's text is not kept, so a `value` exactly halfway between two
/// `f32` neighbours (where the text decides the rounding) is refused.
fn narrowed(value: f64) -> Option<f32> {
    let near = value as f32;
    if !near.is_finite() {
        return None;
    }
    let back = f64::from(near);
    if back == value {
        return Some(near);
    }
    let far = if back < value {
        near.next_up()
    } else {
        near.next_down()
    };
    ((value - back).abs() != (f64::from(far) - value).abs()).then_some(near)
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

/// `text` as the `f32` rustc reads when the literal's type is inferred.
fn f32_literal(text: &str, negative: bool) -> Option<f32> {
    let digits = text.replace('_', "");
    if digits.is_empty() || !digits.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let value: f32 = digits.parse().ok()?;
    value
        .is_finite()
        .then_some(if negative { -value } else { value })
}

#[cfg(test)]
mod tests;
