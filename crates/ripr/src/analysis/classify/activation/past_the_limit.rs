//! The boundary of a changed clamp, read past its limit (#21839).
//!
//! `if n > 20 { return 20; } n` gives 20 for an input of 20 on both sides, so
//! a test there tells the old line from the new one only when some other
//! input does. Any input at which the two comparisons disagree, other than
//! the limit itself, changes the result: 15 for `n > 10` -> `n > 20`, 25 for
//! `n < 20` -> `n > 20`. The boundary is then read at such an input: one a
//! related test passes, or else one the two literal limits name.
//!
//! An edit that keeps both operands and only turns the comparison round
//! (`v < 10` -> `v > 10`) or respells it (`v > 10` -> `10 < v`) needs no such
//! input when tests sit past the limit on both sides: they fail on every
//! reading of the line a test can notice.

use super::{
    FunctionSummary, Probe, TestSummary, boundary_constant, call_values_for_owner, clean_operand,
    function_parameters, moved_threshold, parameter_may_be_rebound, parameter_value,
    visible_operand,
};
use crate::analysis::classify::helper_transfer::HelperChain;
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

    /// The same comparison with its operands in the other order.
    fn mirrored(self) -> Self {
        Self {
            left: self.right,
            operator: match self.operator {
                ">=" => "<=",
                "<=" => ">=",
                ">" => "<",
                _ => ">",
            },
            right: self.left,
        }
    }
}

/// The integers `operand` holds in the calls the related tests make.
struct Operands<'a> {
    owner: &'a FunctionSummary,
    parameters: Vec<String>,
    line: usize,
    index: &'a RustIndex,
}

impl<'a> Operands<'a> {
    fn of(probe: &Probe, owner: &'a FunctionSummary, index: &'a RustIndex) -> Self {
        Self {
            owner,
            parameters: function_parameters(owner),
            line: probe.location.line,
            index,
        }
    }

    fn is_parameter(&self, operand: &str) -> bool {
        self.parameters.iter().any(|name| name == operand)
            && !parameter_may_be_rebound(self.owner, operand, self.line)
    }

    fn value(&self, operand: &str, row: &[super::ParameterValue]) -> Option<i128> {
        if self.is_parameter(operand) {
            return moved_threshold::plain_integer(&parameter_value(row, operand)?.value);
        }
        let constant = boundary_constant(self.owner, operand, self.index);
        visible_operand(operand, constant.as_ref())
            .and_then(|operand| moved_threshold::plain_integer(&operand.value))
    }

    fn rows(
        &self,
        related_tests: &[&TestSummary],
        helper_chain: Option<&HelperChain>,
    ) -> Vec<Vec<super::ParameterValue>> {
        call_values_for_owner(
            self.owner,
            &self.parameters,
            related_tests,
            helper_chain,
            self.index,
            false,
        )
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
    let operands = Operands::of(probe, owner, index);
    let observed = operands
        .rows(related_tests, None)
        .iter()
        .filter_map(|row| {
            let value = |operand: &str| operands.value(operand, row);
            let (left, right) = (value(&new.left)?, value(&new.right)?);
            let changed =
                old.holds(value(&old.left)?, value(&old.right)?) != new.holds(left, right);
            (changed && left != right).then_some((left, right))
        })
        .min();
    let expression = match observed {
        Some((left, _)) if operands.is_parameter(&new.left) => {
            format!("{} {} {left}", new.left, new.operator)
        }
        Some((_, right)) => format!("{right} {} {}", new.operator, new.right),
        None if operands.is_parameter(&new.left) => {
            let moved = moved_threshold::ThresholdMove::read(before, &probe.expression)?;
            moved.comparison_at(moved.input_past_the_limit()?)
        }
        None => return None,
    };
    let mut stand_in = probe.clone();
    stand_in.expression = expression;
    Some(stand_in)
}

/// Whether the clamp `probe` changed was only turned round or respelled, and
/// related tests call it past its limit on both sides.
pub(super) fn both_sides_are_tested(
    probe: &Probe,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
    helper_chain: Option<&HelperChain>,
    index: &RustIndex,
) -> bool {
    let before = probe
        .before_condition
        .as_deref()
        .or(probe.before.as_deref());
    let (Some(old), Some(new)) = (
        before.and_then(Ordering::read),
        Ordering::read(&probe.expression),
    ) else {
        return false;
    };
    let old = if old.left == new.right && old.right == new.left {
        old.mirrored()
    } else {
        old
    };
    if old.left != new.left || old.right != new.right {
        return false;
    }
    // `>` against `>=` differs at the limit alone, where both sides agree.
    let direction = |ordering: &Ordering| ordering.operator.trim_end_matches('=').to_string();
    if direction(&old) == direction(&new) && old.operator != new.operator {
        return false;
    }
    let operands = Operands::of(probe, owner, index);
    let (mut below, mut above) = (false, false);
    for row in operands.rows(related_tests, helper_chain) {
        if let (Some(left), Some(right)) = (
            operands.value(&new.left, &row),
            operands.value(&new.right, &row),
        ) {
            below |= left < right;
            above |= left > right;
        }
    }
    below && above
}
