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
//! `check` reads `weakly_exposed`. The gate is the shared one,
//! [`OwnerPinSyntax::refusal`], read in the same feature and provenance
//! context as [`OwnerPinSyntax::admits`]. Every credited assertion is read,
//! whether it names the owner or a local bound from it
//! (`let actual = weight(4); assert_eq!(actual, 12);`). The other assertions
//! are asked only after the cached gate has already refused the test's first
//! credited one. Before any of that, the per-file reading of the test's own
//! file must hold the always-failing refusal for the whole function, so a
//! test without such a statement never reaches the shared gate and a small
//! stage pays no workspace macro-site scan (#9211). Fail-closed:
//! the view only loses assertions, never gains one.

use crate::analysis::classify::{AssertionRefusal, OwnerPinSyntax};
use crate::analysis::rust_index::{OracleFact, RustIndex, TestSummary};
use crate::domain::OracleStrength;

/// `view`'s assertions without the credited ones the shared gate refuses
/// for an always-failing statement; `None` when nothing changes.
pub(super) fn demoted_view(
    view: &TestSummary,
    index: &RustIndex,
    pin_syntax: &OwnerPinSyntax,
) -> Option<Vec<OracleFact>> {
    let credited = |oracle: &OracleFact| {
        !matches!(
            oracle.strength,
            OracleStrength::Smoke | OracleStrength::None
        )
    };
    let first = view.assertions.iter().find(|oracle| credited(oracle))?;
    // The shared gate reads the workspace macro-site tables (#9211); a test
    // whose own file holds no always-failing statement asks nothing more.
    if !pin_syntax.function_reads_always_failing(view, index) {
        return None;
    }
    if pin_syntax.admits(view, first, index) {
        return None;
    }
    let keep: Vec<bool> = view
        .assertions
        .iter()
        .map(|oracle| {
            !credited(oracle)
                || !pin_syntax
                    .refusal(view, oracle, index)
                    .as_ref()
                    .is_some_and(AssertionRefusal::is_always_failing_statement)
        })
        .collect();
    if keep.iter().all(|kept| *kept) {
        return None;
    }
    Some(
        view.assertions
            .iter()
            .zip(keep)
            .filter(|(_, kept)| *kept)
            .map(|(oracle, _)| oracle.clone())
            .collect(),
    )
}
