//! Shared, feature-scoped internal automation contracts.
//! Each command retains its existing public entrypoint.

// The planner reuses the auditor's input reader without enabling its binary.
#[cfg(any(feature = "formal-evidence-audit", feature = "formal-claim-plan"))]
pub mod formal_evidence;
