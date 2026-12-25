//! #20202: whether an assertion hides the owner's value after a wrapper
//! returned it.
//!
//! A wrapper whose body only returns the owner's result (`fn checkout(price:
//! u32) -> u32 { discount(price) }`) lends its assertions to the owner. The
//! owner-value readings look for a call of the owner, so
//! `assert_eq!(discount(100).min(1), 1)` was read as masked while
//! `assert_eq!(checkout(100).min(1), 1)` kept its credit. This module asks
//! whether the wrapper's call is masked.
//!
//! It withholds credit only where the value is shown to be gone.
//! `owner_field_value_flow` also answers `Masked` for a shape it cannot
//! follow, which would take credit from `u32::max(checkout(100), 95)` on a
//! change that assertion notices.

use crate::analysis::classify::{HelperChain, chain_forwards_owner_result};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, FunctionSummary, OracleFact, TestSummary};
use crate::analysis::test_grip_evidence::{
    OperandFiles, asserted_operand_hides_change, asserted_operand_keeps_change,
};

/// Whether `assertion` compares the result of a wrapper on `chain` only after
/// dropping it or mapping both versions to one value. `change` is the
/// baseline and the current text of the changed expression. An assertion that
/// names the owner itself is read by the direct rules, and a chain that does
/// not forward the owner's result lends nothing to mask.
pub(super) fn wrapper_result_is_masked(
    owner: &FunctionSummary,
    chain: &HelperChain,
    change: Option<(&str, &str)>,
    (test, assertion): (&TestSummary, &OracleFact),
    files: OperandFiles<'_>,
) -> bool {
    if !chain_forwards_owner_result(&owner.name, chain)
        || super::mentions_identifier(&mask_comments_and_strings(&assertion.text), &owner.name)
    {
        return false;
    }
    let wrappers: Vec<&FunctionSummary> = chain.hops.iter().map(|hop| &hop.caller).collect();
    asserted_operand_hides_change(owner, &wrappers, change, test, &assertion.text, files)
}

/// #17712: whether the compared operand of `assertion`, evaluated on both
/// versions, still has two values. `chain` is given when the assertion calls a
/// wrapper on it, which has to hand the owner's result back.
pub(super) fn operand_keeps_change(
    owner: &FunctionSummary,
    chain: Option<&HelperChain>,
    change: Option<(&str, &str)>,
    (test, assertion): (&TestSummary, &OracleFact),
    files: OperandFiles<'_>,
) -> bool {
    if chain.is_some_and(|chain| !chain_forwards_owner_result(&owner.name, chain)) {
        return false;
    }
    let wrappers: Vec<&FunctionSummary> = chain
        .into_iter()
        .flat_map(|chain| chain.hops.iter().map(|hop| &hop.caller))
        .collect();
    asserted_operand_keeps_change(owner, &wrappers, change, test, &assertion.text, files)
}

/// #17712: the callers on `chain` whose own result is the owner's, handed back
/// by every hop below them. Only a free function or an inherent method is
/// named: a trait method's call is settled by an impl this chain does not
/// read.
pub(super) fn forwarding_callers<'a>(
    owner: &FunctionSummary,
    chain: &'a HelperChain,
) -> Vec<&'a FunctionSummary> {
    if !chain_forwards_owner_result(&owner.name, chain) {
        return Vec::new();
    }
    chain
        .hops
        .iter()
        .map(|hop| &hop.caller)
        .filter(|caller| {
            matches!(
                caller.item.container,
                FunctionContainer::Free | FunctionContainer::Inherent { .. }
            )
        })
        .collect()
}
