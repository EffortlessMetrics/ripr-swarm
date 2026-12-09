#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::stop_reason_contract"))]
//! Normative emission contract for [`StopReason`] (RIPR-SPEC-0411, #5514).
//!
//! Test-only registry: the module is `#[cfg(test)]`, so it carries no
//! dead-code suppression and ships no production surface.

use crate::domain::StopReason;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum StopReasonEmissionRole {
    /// Valid wire token with gloss and next-step guidance, but no production
    /// push site on current main.
    ReservedWire,
    /// Back-filled by `ensure_unknown_stop_reason` when an unknown class would
    /// otherwise emit an empty `stop_reasons` list.
    UnknownClassBackfill,
    /// Added by `decision::stop_reasons` substring heuristics; annotates only.
    HeuristicAnnotation,
    /// Reach walk limitation (Rust or Python adapter).
    ReachLimitation,
    /// Mapped from a preview `StaticLimitKind` (Python today).
    StaticLimitMapping,
    /// Gap withheld as unknown in `gap_admission`.
    GapAdmission,
    /// Helper-chain identity stop (RIPR-SPEC-0159).
    HelperIdentity,
    /// Compile-time assertion shape (#11547).
    CompileTimeInvariant,
    /// Unsafe contract the compiler does not check (#11549).
    UnsafeObligation,
}

pub(in crate::analysis) struct StopReasonContractEntry {
    pub reason: StopReason,
    pub role: StopReasonEmissionRole,
    /// When true, emitting this reason can withhold or move exposure class.
    pub changes_classification: bool,
    pub governing_spec: &'static str,
}

pub(in crate::analysis) const STOP_REASON_CONTRACT: &[StopReasonContractEntry] = &[
    StopReasonContractEntry {
        reason: StopReason::MaxDepthReached,
        role: StopReasonEmissionRole::ReservedWire,
        changes_classification: false,
        governing_spec: "RIPR-SPEC-0411",
    },
    StopReasonContractEntry {
        reason: StopReason::ExternalCrateBoundary,
        role: StopReasonEmissionRole::ReservedWire,
        changes_classification: false,
        governing_spec: "RIPR-SPEC-0411",
    },
    StopReasonContractEntry {
        reason: StopReason::DynamicDispatchUnresolved,
        role: StopReasonEmissionRole::StaticLimitMapping,
        changes_classification: true,
        governing_spec: "RIPR-SPEC-0028",
    },
    StopReasonContractEntry {
        reason: StopReason::ProcMacroOpaque,
        role: StopReasonEmissionRole::HeuristicAnnotation,
        changes_classification: false,
        governing_spec: "RIPR-SPEC-0411",
    },
    StopReasonContractEntry {
        reason: StopReason::FixtureOpaque,
        role: StopReasonEmissionRole::HeuristicAnnotation,
        changes_classification: false,
        governing_spec: "RIPR-SPEC-0411",
    },
    StopReasonContractEntry {
        reason: StopReason::FeatureUnknown,
        role: StopReasonEmissionRole::ReservedWire,
        changes_classification: false,
        governing_spec: "RIPR-SPEC-0411",
    },
    StopReasonContractEntry {
        reason: StopReason::AsyncBoundaryOpaque,
        role: StopReasonEmissionRole::HeuristicAnnotation,
        changes_classification: false,
        governing_spec: "RIPR-SPEC-0411",
    },
    StopReasonContractEntry {
        reason: StopReason::NoChangedRustLine,
        role: StopReasonEmissionRole::HeuristicAnnotation,
        changes_classification: false,
        governing_spec: "RIPR-SPEC-0411",
    },
    StopReasonContractEntry {
        reason: StopReason::InfectionEvidenceUnknown,
        role: StopReasonEmissionRole::UnknownClassBackfill,
        changes_classification: false,
        governing_spec: "RIPR-SPEC-0411",
    },
    StopReasonContractEntry {
        reason: StopReason::PropagationEvidenceUnknown,
        role: StopReasonEmissionRole::UnknownClassBackfill,
        changes_classification: false,
        governing_spec: "RIPR-SPEC-0411",
    },
    StopReasonContractEntry {
        reason: StopReason::StaticProbeUnknown,
        role: StopReasonEmissionRole::UnknownClassBackfill,
        changes_classification: false,
        governing_spec: "RIPR-SPEC-0411",
    },
    StopReasonContractEntry {
        reason: StopReason::TransitiveReachUnresolved,
        role: StopReasonEmissionRole::ReachLimitation,
        changes_classification: true,
        governing_spec: "RIPR-SPEC-0114",
    },
    StopReasonContractEntry {
        reason: StopReason::MacroReachUnresolved,
        role: StopReasonEmissionRole::ReachLimitation,
        changes_classification: true,
        governing_spec: "RIPR-SPEC-0117",
    },
    StopReasonContractEntry {
        reason: StopReason::GapEvidenceUnresolved,
        role: StopReasonEmissionRole::GapAdmission,
        changes_classification: true,
        governing_spec: "RIPR-SPEC-0240",
    },
    StopReasonContractEntry {
        reason: StopReason::HelperIdentityUnresolved,
        role: StopReasonEmissionRole::HelperIdentity,
        changes_classification: true,
        governing_spec: "RIPR-SPEC-0159",
    },
    StopReasonContractEntry {
        reason: StopReason::CompileTimeInvariant,
        role: StopReasonEmissionRole::CompileTimeInvariant,
        changes_classification: false,
        governing_spec: "RIPR-SPEC-0411",
    },
    StopReasonContractEntry {
        reason: StopReason::UnsafeObligation,
        role: StopReasonEmissionRole::UnsafeObligation,
        changes_classification: false,
        governing_spec: "RIPR-SPEC-0168",
    },
];

pub(in crate::analysis) fn contract_entry(
    reason: &StopReason,
) -> Option<&'static StopReasonContractEntry> {
    STOP_REASON_CONTRACT
        .iter()
        .find(|entry| &entry.reason == reason)
}

#[cfg(test)]
mod tests;
