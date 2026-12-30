//! Closed constructor domains for the actionability, gate and repair proofs.
//!
//! One declaration owns the input slice, exhaustive compiler check and native
//! constructor witnesses. Adding or omitting a variant fails ordinary test and
//! Kani compilation; duplicate rows fail the same generated match.

use crate::domain::{EvidenceState, FixInstructionState};
use crate::output::gate::GateMode;

macro_rules! exhaustive_domain {
    ($name:ident: $ty:ty, $cover:ident; $($variant:path),+ $(,)?) => {
        pub(crate) const $name: &[$ty] = &[$($variant),+];
        const _: fn($ty) = |value| {
            #[deny(unreachable_patterns)]
            match value { $($variant => (),)+ }
        };
        #[cfg(kani)]
        pub(crate) fn $cover(value: &$ty) {
            $(kani::cover!(*value == $variant);)+
        }
    };
}

exhaustive_domain!(EVIDENCE_STATES: EvidenceState, cover_evidence_states;
    EvidenceState::Actionable, EvidenceState::AlreadyObserved,
    EvidenceState::InternalOnly, EvidenceState::StaticLimitation, EvidenceState::Unknown);
exhaustive_domain!(GATE_MODES: GateMode, cover_gate_modes;
    GateMode::VisibleOnly, GateMode::Acknowledgeable,
    GateMode::BaselineCheck, GateMode::CalibratedGate);
exhaustive_domain!(FIX_INSTRUCTION_STATES: FixInstructionState, cover_fix_instruction_states;
    FixInstructionState::FixSiteReady, FixInstructionState::StaticLimitation,
    FixInstructionState::Stale, FixInstructionState::Unavailable, FixInstructionState::InspectOnly);

#[cfg(test)]
mod tests;
