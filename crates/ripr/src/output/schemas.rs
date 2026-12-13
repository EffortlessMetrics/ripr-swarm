//! Central compatibility catalog for the artifacts used by the agent repair
//! loop (#2646, #2973).
//!
//! The live emitter modules remain authoritative for serialization and own the
//! constants referenced below. This catalog gives reviewers one compile-checked
//! source inventory of artifact names, versions, producers, and version-history
//! notes without creating a second version authority. Adding an agent-loop
//! artifact or changing an existing version must update the focused contract
//! test in this module.

/// `(artifact, version, producer, version history)` for one agent-loop
/// compatibility surface.
pub(crate) type AgentArtifactSchema = (&'static str, &'static str, &'static str, &'static str);

/// The verification-execution response producer currently keeps this envelope
/// version private. The focused source-binding test below makes a change to that
/// producer fail this registry until the catalog is reviewed at the same time.
const VERIFICATION_EXECUTION_RESPONSE_SCHEMA_VERSION: &str = "1";

/// Complete active agent repair-loop schema inventory.
///
/// This is a compatibility catalog, not a claim that differently versioned
/// artifact families share one wire shape. Each producer still validates its
/// own exact schema and fails closed on unsupported input. Binary/runtime
/// discovery is intentionally outside this inventory slice.
pub(crate) const AGENT_ARTIFACT_SCHEMAS: &[AgentArtifactSchema] = &[
    (
        "artifact_identity",
        crate::agent::artifact::ARTIFACT_IDENTITY_SCHEMA_VERSION,
        "agent::artifact",
        "1: initial repo-exposure identity envelope; input identity remains separately versioned.",
    ),
    (
        "repo_exposure",
        crate::output::repo_exposure::REPO_EXPOSURE_SCHEMA_VERSION,
        "output::repo_exposure",
        "0.5: actual match arms carry full parser spans; line is the span start when available.",
    ),
    (
        "repo_exposure_summary",
        crate::output::repo_exposure::REPO_EXPOSURE_SUMMARY_SCHEMA_VERSION,
        "output::repo_exposure",
        "0.1: initial bounded repo-exposure summary.",
    ),
    (
        "analysis_outcome_artifact",
        crate::app::CHECK_OUTPUT_SCHEMA_VERSION,
        "app / app::analysis_outcome_artifact",
        "0.2: workflow analysis-outcome.json retains the normal check-output envelope; its nested typed AnalysisOutcome remains separately versioned and validated.",
    ),
    (
        "agent_brief",
        crate::output::agent_brief::AGENT_BRIEF_SCHEMA_VERSION,
        "output::agent_brief",
        "0.2: the before/after snapshot commands live once under next; per-seam verification keeps only suggested_test_command (#13673). 0.1: initial versioned agent brief.",
    ),
    (
        "agent_seam_packet",
        crate::app::AGENT_SEAM_PACKET_SCHEMA_VERSION,
        "app / output::agent_seam_packets",
        "0.5: packet gains the optional envelope-level repair_attempt continuation block carried by the repair-before --json success stdout (#4329); every other projection keeps the 0.4 shape and only the version string moves.",
    ),
    (
        "targeted_test_outcome",
        crate::output::outcome::TARGETED_TEST_OUTCOME_SCHEMA_VERSION,
        "output::outcome",
        "0.1: initial targeted test-outcome artifact.",
    ),
    (
        "agent_verify",
        crate::output::outcome::AGENT_VERIFY_SCHEMA_VERSION,
        "output::outcome",
        "0.3: corrected pair currentness and retained exact-byte artifact bindings (#2922, #3027, #3045).",
    ),
    (
        "verification_execution_response",
        VERIFICATION_EXECUTION_RESPONSE_SCHEMA_VERSION,
        "app::verification_execution",
        "1: initial committed response envelope for the bounded verify-execute process surface (#1979, #2332).",
    ),
    (
        "verification_execution_result",
        crate::domain::VERIFICATION_EXECUTION_RESULT_SCHEMA_VERSION,
        "domain::verification_result / app::verification_execution",
        "1: initial provenance-bound result nested in a successful verification-execution response (#1979, #2332).",
    ),
    (
        "repair_attempt",
        crate::app::repair_attempt::REPAIR_ATTEMPT_SCHEMA_VERSION,
        "app::repair_attempt",
        "0.1: initial durable per-attempt manifest binding retained inputs, transaction state, and the edit-cage finish verdict.",
    ),
    (
        "agent_receipt",
        crate::output::agent_receipt::AGENT_RECEIPT_SCHEMA_VERSION,
        "output::agent_receipt",
        "0.5: receipt preserves typed analysis outcomes and omits invariant-false safe_to_merge (#2595, #2895).",
    ),
    (
        "agent_workflow",
        crate::app::agent_workflow::AGENT_WORKFLOW_SCHEMA_VERSION,
        "app::agent_workflow",
        "0.1: initial versioned workflow manifest.",
    ),
    (
        "agent_status",
        crate::app::agent_status::AGENT_STATUS_SCHEMA_VERSION,
        "app::agent_status",
        "0.1: initial versioned agent status artifact.",
    ),
    (
        "agent_review_summary",
        crate::app::agent_review_summary::types::AGENT_REVIEW_SUMMARY_SCHEMA_VERSION,
        "app::agent_review_summary",
        "0.1: initial versioned review summary.",
    ),
];

#[cfg(test)]
mod tests;
