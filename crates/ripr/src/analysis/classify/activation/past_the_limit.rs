//! The boundary of a changed clamp, read past its limit (#21839).
//!
//! `if n > 20 { return 20; } n` gives 20 for an input of 20 on both sides, so
//! a test there tells the old line from the new one only when some other
//! input does. Any input at which the two comparisons disagree, other than
//! the limit itself, changes the result: 15 for `n > 10` -> `n > 20`, 25 for
//! `n < 20` -> `n > 20`. The boundary is then read at such an input: one a
//! related test passes, or else one the two literal limits name.

use super::{
    FunctionSummary, Probe, ReceiverParameters, TestSummary, boundary_constant, clean_operand,
    function_parameters, is_free, moved_threshold, owner_call_parameter_values_where,
    parameter_may_be_rebound, parameter_value, visible_operand,
};
use crate::analysis::rust_index::RustIndex;

/// One side of the edit, `left <op> right`, as written.
struct Ordering {
    left: String,
    operator: &'static str,
    right: String,
}

impl Ordering {
    fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text
            .strip_prefix("if ")
            .map_or(text, |rest| rest.trim().trim_end_matches('{'));
        let (operator, (left, right)) = [">=", "<=", ">", "<"]
            .into_iter()
            .find_map(|operator| Some((operator, text.split_once(operator)?)))?;
        Some(Self {
            left: clean_operand(left),
            operator,
            right: clean_operand(right),
        })
    }

    fn holds(&self, left: i128, right: i128) -> bool {
        match self.operator {
            ">=" => left >= right,
            "<=" => left <= right,
            ">" => left > right,
            _ => left < right,
        }
    }
}

/// `probe` reading its boundary at an input that tells the clamp's old
/// comparison `before` from the new one. None when no related test passes one
/// and the limits name none (`>` against `>=`, a limit that is a parameter).
pub(super) fn boundary_probe(
    probe: &Probe,
    before: &str,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    index: &RustIndex,
) -> Option<Probe> {
    let (old, new) = (Ordering::read(before)?, Ordering::read(&probe.expression)?);
    let parameters = function_parameters(owner);
    let parameter = |operand: &str| {
        parameters
            .iter()
            .find(|name| *name == operand)
            .filter(|_| !parameter_may_be_rebound(owner, operand, probe.location.line))
    };
    let fixed = |operand: &str| {
        let constant = boundary_constant(owner, operand, index);
        visible_operand(operand, constant.as_ref())
            .and_then(|operand| moved_threshold::plain_integer(&operand.value))
    };
    // Only unqualified owner calls count: `rival::cap(25)` or `x.cap(25)` may
    // be another function.
    let call_pattern = format!("{}(", owner.name);
    let rows = owner_call_parameter_values_where(
        related_tests,
        &owner.name,
        is_free(owner),
        &parameters,
        |_, call| {
            call.text.match_indices(&call_pattern).all(|(start, _)| {
                !call.text[..start]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch == ':' || ch == '.')
            })
        },
        &ReceiverParameters::none(),
    );
    let observed = rows
        .iter()
        .filter_map(|row| {
            let value = |operand: &str| match parameter(operand) {
                Some(name) => moved_threshold::plain_integer(&parameter_value(row, name)?.value),
                None => fixed(operand),
            };
            let (left, right) = (value(&new.left)?, value(&new.right)?);
            let changed =
                old.holds(value(&old.left)?, value(&old.right)?) != new.holds(left, right);
            (changed && left != right).then_some((left, right))
        })
        .min();
    let expression = match observed {
        Some((left, _)) if parameter(&new.left).is_some() => {
            format!("{} {} {left}", new.left, new.operator)
        }
        Some((_, right)) => format!("{right} {} {}", new.operator, new.right),
        None => {
            parameter(&new.left)?;
            let moved = moved_threshold::ThresholdMove::read(before, &probe.expression)?;
            moved.comparison_at(moved.input_past_the_limit()?)
        }
    };
    let mut stand_in = probe.clone();
    stand_in.expression = expression;
    Some(stand_in)
}
