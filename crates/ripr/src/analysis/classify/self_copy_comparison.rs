//! #16227: admit a copy self-comparison only through an owner-side authority
//! that establishes non-reflexive equality or a hand-written `PartialEq` the
//! change touches. Text shape alone never lifts the #16154 cap; `call_deletion`
//! and ordinary derived-equality controls stay capped.

use super::owner_pin::{OwnerPinSyntax, non_reflexive_f64_push_receiver};
use super::reveal::{compares_value_with_its_own_copy, self_copy_compared_place};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::OracleFact;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::domain::{Probe, ProbeFamily};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::classify) enum SelfCopyAuthority {
    /// `side_effect` push of a same-operand `f64` division into a `&mut Vec<f64>`
    /// parameter (`assert_eq!(b.0, b.0.clone())` after `add(&mut b.0, ..)`).
    NonReflexivePush { receiver: String },
    /// `field_construction` on a type whose `PartialEq` is hand-written in the
    /// workspace, outside the #6692 clone-field route.
    HandWrittenReturnField { type_name: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct SelfCopyComparisonAuthority {
    kind: SelfCopyAuthority,
}

impl SelfCopyComparisonAuthority {
    pub(in crate::analysis) fn establish(
        probe: &Probe,
        owner: &FunctionSummary,
        index: &RustIndex,
    ) -> Option<Self> {
        if matches!(probe.family, ProbeFamily::SideEffect) {
            let receiver = non_reflexive_f64_push_receiver(probe, owner, index)?;
            return Some(Self {
                kind: SelfCopyAuthority::NonReflexivePush { receiver },
            });
        }
        if matches!(probe.family, ProbeFamily::FieldConstruction) && owner.name != "clone" {
            let type_name = super::owner_pin::hand_written_return_field_type(probe, owner, index)?;
            return Some(Self {
                kind: SelfCopyAuthority::HandWrittenReturnField { type_name },
            });
        }
        None
    }

    pub(in crate::analysis) fn admits(
        &self,
        test: &TestSummary,
        assertion: &OracleFact,
        owner: &FunctionSummary,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
        _collection_binding_reaches: &dyn Fn(&TestSummary, &OracleFact, &str) -> bool,
    ) -> bool {
        if !compares_value_with_its_own_copy(&assertion.text)
            || !syntax.admits(test, assertion, index)
        {
            return false;
        }
        match &self.kind {
            SelfCopyAuthority::NonReflexivePush { receiver: _ } => {
                non_reflexive_push_assertion_admits(test, assertion, owner, index, syntax)
            }
            SelfCopyAuthority::HandWrittenReturnField { type_name } => {
                super::owner_pin::hand_written_self_copy_assertion_admits(
                    test, assertion, owner, type_name, index,
                )
            }
        }
    }
}

/// The assertion compares the same `&mut` collection place the test lent to
/// the owner for the non-reflexive push.
fn non_reflexive_push_assertion_admits(
    test: &TestSummary,
    assertion: &OracleFact,
    owner: &FunctionSummary,
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    let Some(compared) = self_copy_compared_place(&assertion.text) else {
        return false;
    };
    if !syntax.admits(test, assertion, index) {
        return false;
    }
    let place = compact_text(&compared);
    let body = compact_text(&mask_comments_and_strings(&test.body));
    let owner_call = format!("{}(&mut{}", owner.name, place);
    body.contains(&owner_call)
}

fn compact_text(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

#[cfg(test)]
mod tests;
