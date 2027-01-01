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
//! for that statement from the view the stages read, as `check` does.
//! #19756 widens the reading to the other refusals `check` makes because
//! the outcome is settled on both versions
//! (`AssertionRefusal::withholds_repo_grip`): an attribute that settles it
//! (`#[should_panic]`, `#[ignore]`) and an opaque panic-family macro
//! (`std::panic!`). It
//! also drops every credited assertion of a test whose async harness the
//! manifests rebind (#5040, `rebound_harness_refusal`). A
//! smoke oracle stays, as it does in `check`: a `None.unwrap()` beside the
//! pin still shows the owner ran, so the seam reads `weakly_gripped` where
//! `check` reads `weakly_exposed`. The gate is the shared one,
//! [`OwnerPinSyntax::refusal`], read in the same feature and provenance
//! context as [`OwnerPinSyntax::admits`]. Every credited assertion is read,
//! whether it names the owner or a local bound from it
//! (`let actual = weight(4); assert_eq!(actual, 12);`). The other assertions
//! are asked only after the cached gate has already refused the test's first
//! credited one. Before any of that, the test's own file must give it a
//! withholding reason ([`OwnerPinSyntax::function_may_withhold_repo_grip`]),
//! so an ordinary test never reaches the shared gate and a small stage pays
//! no workspace macro-site scan (#9211). Fail-closed:
//! the view only loses assertions, never gains one.

use crate::analysis::classify::{AssertionRefusal, OwnerPinSyntax};
use crate::analysis::rust_index::{OracleFact, RustIndex, TestSummary};
use crate::domain::OracleStrength;

/// Whether `oracle` would credit a seam; a smoke oracle only shows the owner
/// ran.
pub(super) fn is_credited(oracle: &OracleFact) -> bool {
    !matches!(
        oracle.strength,
        OracleStrength::Smoke | OracleStrength::None
    )
}

/// Reads the files of the `views` that [`demoted_view`] will read, on the pool
/// where the caller may use it, so that it then answers from the memo.
pub(super) fn prime(
    views: &[std::borrow::Cow<'_, TestSummary>],
    index: &RustIndex,
    pin_syntax: &OwnerPinSyntax,
) {
    let asking = views
        .iter()
        .map(AsRef::as_ref)
        .filter(|view: &&TestSummary| view.assertions.iter().any(is_credited));
    pin_syntax.prime_file_admissions(asking, index);
}

/// `view`'s assertions without the credited ones the shared gate refuses
/// for a reason that settles the test's outcome, or because the manifests
/// rebind the test's async harness (#5040); `None` when nothing changes.
fn settled_view(
    view: &TestSummary,
    index: &RustIndex,
    pin_syntax: &OwnerPinSyntax,
) -> Option<Vec<OracleFact>> {
    let first = view.assertions.iter().find(|oracle| is_credited(oracle))?;
    // #5040: a replaced harness replaces the whole test body, whatever each
    // assertion's own reading is. Reads attributes first, so a test without
    // an async harness costs no manifest read.
    if pin_syntax.rebound_harness_refusal(view, index).is_some() {
        let heard = view
            .assertions
            .iter()
            .filter(|oracle| !is_credited(oracle))
            .cloned()
            .collect();
        return Some(heard);
    }
    // The shared gate reads the workspace macro-site tables (#9211); a test
    // whose own file gives it no withholding reason asks nothing more.
    if !pin_syntax.function_may_withhold_repo_grip(view, index) {
        return None;
    }
    if pin_syntax.admits(view, first, index) {
        return None;
    }
    // Each withholding reason settles the test's outcome on both versions,
    // so the assertions it refuses leave the view.
    let mut changed = false;
    let assertions: Vec<OracleFact> = view
        .assertions
        .iter()
        .filter(|oracle| {
            let withheld = is_credited(oracle)
                && pin_syntax
                    .refusal(view, oracle, index)
                    .as_ref()
                    .is_some_and(AssertionRefusal::withholds_repo_grip);
            changed |= withheld;
            !withheld
        })
        .cloned()
        .collect();
    changed.then_some(assertions)
}

/// #21834: `view` without the assertions that never run or whose panic the
/// test discards; `None` when it holds none. Such an assertion is no oracle.
fn without_unheard(
    view: &TestSummary,
    index: &RustIndex,
    pin_syntax: &OwnerPinSyntax,
) -> Option<TestSummary> {
    if view.assertions.is_empty() {
        return None;
    }
    let unheard = pin_syntax.unheard_part(view, index).assertions;
    if unheard.is_empty() {
        return None;
    }
    let heard = view
        .assertions
        .iter()
        .filter(|oracle| !unheard.contains(oracle))
        .cloned()
        .collect();
    let mut view = view.clone();
    view.assertions = heard;
    Some(view)
}

/// `view`'s assertions without the ones [`without_unheard`] and
/// [`settled_view`] take away; `None` when nothing changes.
pub(super) fn demoted_view(
    view: &TestSummary,
    index: &RustIndex,
    pin_syntax: &OwnerPinSyntax,
) -> Option<Vec<OracleFact>> {
    let Some(heard) = without_unheard(view, index, pin_syntax) else {
        return settled_view(view, index, pin_syntax);
    };
    let settled = settled_view(&heard, index, pin_syntax);
    Some(settled.unwrap_or(heard.assertions))
}
