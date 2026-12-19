//! RIPR-SPEC-0370: credit a changed `for` range header only when an exact pin
//! walks the loop with an argument for which the old and new ranges iterate
//! differently and fold to different totals.

use crate::analysis::classify::owner_pin::HelperLoan;
use crate::analysis::classify::owner_pin::closure_adaptor::call_argument_texts;
use crate::analysis::rust_index::TestSummary;
use crate::analysis::syntax::loop_accumulator::{
    LoopRangeBound, fold_range_line_for_argument, integer_literal_value,
};

/// Whether the pinned call supplies a readable literal argument and expected
/// value such that the removed and added range headers fold differently for
/// that argument.
pub(in crate::analysis::classify) fn pinned_run_discriminates(
    test: &TestSummary,
    loan: Option<&HelperLoan>,
    call_text: &str,
    name: &str,
    changed_line: usize,
    owner_body: &str,
    bound: &LoopRangeBound,
    expected: &str,
    old_line: &str,
    new_line: &str,
) -> bool {
    if loan.is_some() {
        return false;
    }
    let Some(arguments) = call_argument_texts(call_text, name) else {
        return false;
    };
    let Some(argument) = arguments.get(bound.walked_position) else {
        return false;
    };
    let Some(argument) = integer_literal_value(argument) else {
        return false;
    };
    if integer_literal_value(expected.trim()).is_none() {
        return false;
    }
    let Some(old) =
        fold_range_line_for_argument(owner_body, changed_line, old_line, bound, argument)
    else {
        return false;
    };
    let Some(new) =
        fold_range_line_for_argument(owner_body, changed_line, new_line, bound, argument)
    else {
        return false;
    };
    let _ = test;
    old.trip_count != new.trip_count && old.fold != new.fold
}
