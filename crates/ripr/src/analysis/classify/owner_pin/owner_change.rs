//! What a change says about the owner's result whatever a test passes, read
//! where the pin is built with both versions of the owner at hand. A pin built
//! without them has none of it.

use super::{
    PathBuf, constant_body::ConstantBody, short_circuit::GuardOperandChange,
    unit_success::UnitSuccess,
};
use crate::analysis::test_grip_evidence::NeutralStateOperand;
use std::collections::BTreeSet;

/// The checks one [`super::OwnerReturnPin`] applies beside its call.
#[derive(Clone, Debug)]
pub(super) struct OwnerChange {
    /// #8361: the edit only drops or adds whole guard operands of the bool
    /// owner's `&&` / `||` tail. A pinned call whose literal arguments leave
    /// every such operand at its chain's identity value runs both versions
    /// to the same result, so it withholds the credit.
    pub(super) guards: Option<GuardOperandChange>,
    /// #21004: the constant the owner's whole new body is, if it is one.
    pub(super) constant_body: Option<ConstantBody>,
    /// The related tests this diff edits, by file and start line, read with
    /// `constant_body`.
    pub(super) edited_tests: BTreeSet<(PathBuf, usize)>,
    /// #20727: the operand from the receiver's state whose zero makes both
    /// versions agree.
    pub(super) neutral_operand: Option<NeutralStateOperand>,
    /// The owner's declared return type, read with `constant_body`.
    pub(super) returned_type: Option<String>,
    /// #22844: the changed line returns success and nothing else.
    pub(super) unit_success: Option<UnitSuccess>,
    /// Whether the old owner cannot have succeeded in place of that line, once
    /// the diff is read for it.
    pub(super) old_failed_there: Option<bool>,
}
