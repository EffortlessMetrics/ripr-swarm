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
use super::related_tests::{PythonRelationKind, contains_call_name, helper_owner_call_candidates};
use crate::domain::OracleStrength;

/// Whether some test whose selected assertion is strong reaches `owner`
/// through a caller of it rather than by calling it.
///
/// Two review findings on #19443 bound what counts. A test with a
/// recognized execution control (a skip, a `skipif`, an empty table) is
/// left out: it may never run, so its input is not an observed one. And the
/// strong assertion must call the caller itself (`assert parse("x") == 4`):
/// an exact check of some other function in the same test says nothing
/// about the inputs that reach the owner. A result bound first and compared
/// later, or a method caller, is not matched, so such a test leaves the
/// reading in place, as before this filter.
pub(super) fn strong_test_reaches_owner_through_caller(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &[PythonTest],
    focus: &PythonAssertionFocus,
) -> bool {
    helper_owner_call_candidates(owner, owners, all_tests)
        .iter()
        .filter(|helper| helper.candidate.relation != PythonRelationKind::ActivationLimited)
        // A caller in another module that imports the owner is ungraded
        // reach (#12955), and it transforms the input on the way
        // (`lookup(tier) * units`), so its test is not an established strong
        // caller of the arm. Refusing the reading for it would credit a
        // changed default no observed input enters.
        .filter(|helper| !helper.cross_module)
        .any(|helper| {
            let caller = caller_call_name(&helper.caller);
            let observing: Vec<_> = helper
                .candidate
                .test
                .assertions
                .iter()
                .filter(|assertion| contains_call_name(&assertion.gate_text, caller))
                .cloned()
                .collect();
            select_relevant_assertion(&observing, Some(focus))
                .assertion()
                .is_some_and(|assertion| {
                    assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                })
        })
}

/// The bare name a test calls the caller by: `parse` for `parse`,
/// `pkg.core.parse (pkg/core.py)` or `core.parse`.
fn caller_call_name(caller: &str) -> &str {
    let qualified = caller.split_once(" (").map_or(caller, |(name, _)| name);
    qualified.rsplit('.').next().unwrap_or(qualified)
}
