//! Callers the helper chain does not bind (#20999, RIPR-SPEC-0108).
//!
//! The chain climbs through one caller whose call it can type: a direct
//! call, `self.`, or a value constructed at the call. A changed method that
//! `impl FromStr for D { fn from_str }` calls on a local (`let d = D { .. };
//! d.is_valid()`), or that two trait methods call, has no chain, so nothing
//! above it was read and reach looked ruled out.
//!
//! This reader only names such callers. It answers whether `caller` is
//! established to call `owner`, never which test enters the caller, so its
//! one consumer may move reach from ruled out to undecided and nothing else.

use super::*;
use crate::analysis::facts::TestFact;

/// The production functions other than `owner` that are established to call
/// it: a call site the chain itself would bind ([`call_sites`]), a call
/// spelled through the owner's type (`D::is_valid(&d)`, or `Self::` inside an
/// impl of that type), or `value.owner(..)` on a receiver the caller's own
/// body types as the owner's impl type. A name that is not unique in the
/// production index, and a receiver of another or an unknown type, name no
/// caller.
pub(in crate::analysis::classify) fn established_callers<'a>(
    owner: &FunctionSummary,
    index: &'a RustIndex,
) -> Vec<&'a FunctionSummary> {
    if production_chain_callee(&owner.name, index).is_none_or(|only| only.id != owner.id) {
        return Vec::new();
    }
    direct_callers(&owner.name, Some(&owner.id), index)
        .into_iter()
        .filter(|caller| {
            !caller.source_role.is_evidence_role()
                && (call_sites(caller, &owner.name, index).is_some()
                    || calls_through_typed_value(caller, owner, index))
        })
        .collect()
}

fn calls_through_typed_value(
    caller: &FunctionSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let Some(owner_type) = impl_self_type(owner) else {
        return false;
    };
    let same_type = impl_self_type(caller).as_deref() == Some(owner_type.as_str());
    let as_test_fact = TestFact {
        name: caller.name.clone(),
        file: caller.file.clone(),
        start_line: caller.start_line,
        end_line: caller.end_line,
        body: caller.body.clone(),
        calls: caller.calls.clone(),
        assertions: Vec::new(),
        literals: caller.literals.clone(),
        attrs: caller.attrs.clone(),
        nested_fn_names: caller.nested_fn_names.clone(),
        let_bindings: caller.let_bindings.clone(),
        generated: None,
    };
    caller
        .calls
        .iter()
        .filter(|call| call.name == owner.name)
        .any(|call| {
            let masked = crate::analysis::extract::mask_comments_and_strings(&call.text);
            (same_type && !ufcs_call_offsets(&masked, "Self", &owner.name).is_empty())
                || receivers_are_typed_by(
                    index,
                    &as_test_fact,
                    owner,
                    &call.text,
                    super::super::owner_pin::helper_receiver_named_type,
                    true,
                )
        })
}
