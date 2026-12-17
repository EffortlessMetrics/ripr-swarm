//! The repo-seam reading of #19186 (#19208).
//!
//! `ripr check` refuses an owner-calling assertion whose test also holds a
//! top-level statement that fails whatever the owner returns
//! (`AssertionContextRefusal::AlwaysFailingStatement`, read by
//! `syntax/owner_pin/always_failing.rs`). Such a test fails on the old source
//! and on the changed one, so its pin cannot tell the two apart. The repo
//! seam grip reads parsed oracles and did not pass through that refusal, so
//! the same test graded a seam `strongly_gripped`.
//!
//! This drops every assertion of such a test that the shared gate refuses
//! for that statement from the view the stages read, as `check` does. A
//! smoke oracle stays, as it does in `check`: a `None.unwrap()` beside the
//! pin still shows the owner ran, so the seam reads `weakly_gripped` where
//! `check` reads `weakly_exposed`. The
//! detector is the shared one, reached through
//! [`AssertionRefusal::test_local_refusals`], and it is asked only after the
//! cached [`OwnerPinSyntax::admits`] has already refused the test's first
//! owner-calling assertion, so an admitted test costs no extra parse.
//! Fail-closed: the view only loses assertions, never gains one.

use crate::analysis::classify::{AssertionRefusal, OwnerPinSyntax, body_contains_owner_call};
use crate::analysis::rust_index::{FunctionSummary, OracleFact, RustIndex, TestSummary};
use crate::domain::OracleStrength;

/// `view`'s assertions without those the shared gate refuses for an
/// always-failing statement; `None` when nothing changes. The gate is asked
/// only when it already refuses the first owner-calling assertion.
pub(super) fn demoted_view(
    view: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
    pin_syntax: &OwnerPinSyntax,
) -> Option<Vec<OracleFact>> {
    let calls_owner = |oracle: &OracleFact| body_contains_owner_call(&oracle.text, &owner.name);
    let first = view.assertions.iter().find(|oracle| calls_owner(oracle))?;
    if pin_syntax.admits(view, first, index) {
        return None;
    }
    let refusals = AssertionRefusal::test_local_refusals(view, index)?;
    let only_runs = |oracle: &OracleFact| {
        matches!(
            oracle.strength,
            OracleStrength::Smoke | OracleStrength::None
        )
    };
    let refused = |refusal: &Option<AssertionRefusal>| {
        refusal
            .as_ref()
            .is_some_and(AssertionRefusal::is_always_failing_statement)
    };
    if refusals.len() != view.assertions.len() || !refusals.iter().any(refused) {
        return None;
    }
    Some(
        view.assertions
            .iter()
            .zip(&refusals)
            .filter(|(oracle, refusal)| !refused(refusal) || only_runs(oracle))
            .map(|(oracle, _)| oracle.clone())
            .collect(),
    )
}
