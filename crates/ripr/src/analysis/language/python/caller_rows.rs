//! Whether a guarded-arm reading's row set leaves out a strong caller
//! (#19203).
//!
//! The guarded-arm readers (`guard_activation.rs`, `arm_activation.rs`,
//! `conditional_expression.rs` and the other readers that feed the
//! classifier's `guarded_arm_gap`) say "every observed input leaves the
//! changed line unexecuted". Their rows come only from owner calls in the
//! related tests. A test that reaches the owner through a same-module caller
//! (`parse(s)` forwarding `s` to `to_int`) is not a related test, so its
//! input is not a row, and it may be exactly the input the reading tells the
//! user to add. When such a test has a strong assertion, the row set is
//! incomplete, the same as a strong owner call no row binds (`gaps`), and the
//! reading is refused so the earlier verdict stands.
//!
//! A caller test whose selected assertion is weaker than strong does not
//! count: it could not tell the edit apart either, so the reading's premise
//! ("every strong call") still holds without it. The caller scan is the
//! bounded `helper_owner_call` scan (#4568, #12955), including its
//! cross-module first hop.

use super::PythonOwner;
use super::PythonTest;
use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::related_tests::helper_owner_call_candidates;
use crate::domain::OracleStrength;

/// Whether some test whose selected assertion is strong reaches `owner`
/// through a caller of it rather than by calling it.
pub(super) fn strong_test_reaches_owner_through_caller(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &[PythonTest],
    focus: &PythonAssertionFocus,
) -> bool {
    helper_owner_call_candidates(owner, owners, all_tests)
        .iter()
        .any(|helper| {
            select_relevant_assertion(&helper.candidate.test.assertions, Some(focus))
                .assertion()
                .is_some_and(|assertion| {
                    assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                })
        })
}
