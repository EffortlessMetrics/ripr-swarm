//! RIPR-SPEC-0370: credit a changed `for` range header only when an exact pin
//! walks the loop with an argument for which the old and new ranges iterate
//! differently and fold to different totals.

use crate::analysis::classify::owner_pin::HelperLoan;
use crate::analysis::classify::owner_pin::closure_adaptor::call_argument_texts;
use crate::analysis::rust_index::TestSummary;
use crate::analysis::syntax::loop_accumulator::{
    LoopRangeBound, fold_range_line_for_argument, integer_literal_value,
};

/// Inputs for evaluating whether a pinned call discriminates a changed range.
pub(in crate::analysis::classify) struct LoopRangeBoundPin<'a> {
    pub changed_line: usize,
    pub owner_body: &'a str,
    pub old_owner_body: &'a str,
    pub bound: &'a LoopRangeBound,
    pub expected: &'a str,
    pub old_line: &'a str,
    pub new_line: &'a str,
}

/// Whether the pinned call supplies a readable literal argument and expected
/// value such that the removed and added range headers fold differently for
/// that argument.
pub(in crate::analysis::classify) fn pinned_run_discriminates(
    test: &TestSummary,
    loan: Option<&HelperLoan>,
    call_text: &str,
    name: &str,
    pin: &LoopRangeBoundPin<'_>,
) -> bool {
    if loan.is_some() {
        return false;
    }
    let Some(arguments) = call_argument_texts(call_text, name) else {
        return false;
    };
    let Some(argument) = arguments.get(pin.bound.walked_position) else {
        return false;
    };
    let Some(argument) = integer_literal_value(argument) else {
        return false;
    };
    let Some(expected) = integer_literal_value(pin.expected.trim()) else {
        return false;
    };
    let Some(old) = fold_range_line_for_argument(
        pin.old_owner_body,
        pin.changed_line,
        pin.old_line,
        pin.bound,
        argument,
    ) else {
        return false;
    };
    let Some(new) = fold_range_line_for_argument(
        pin.owner_body,
        pin.changed_line,
        pin.new_line,
        pin.bound,
        argument,
    ) else {
        return false;
    };
    let _ = test;
    if old.trip_count == new.trip_count || old.fold == new.fold {
        return false;
    }
    let matches_old = expected == old.fold;
    let matches_new = expected == new.fold;
    matches_old != matches_new
}

#[cfg(test)]
mod tests;
