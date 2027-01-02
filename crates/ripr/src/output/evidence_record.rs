//! Shared static evidence record projection for Lane 1 outputs.
//!
//! This module gives repo exposure and downstream advisory reports a single
//! seam-native evidence shape. It is a projection over existing analyzer facts
//! only: it does not run mutation testing, make policy decisions, mutate
//! baselines, or change seam grip classifications.

use crate::agent::loop_commands::{
    PILOT_AFTER_SNAPSHOT_ARTIFACT, PILOT_BEFORE_SNAPSHOT_ARTIFACT,
    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT, WORKFLOW_AGENT_RECEIPT_ARTIFACT,
    WORKFLOW_AGENT_VERIFY_ARTIFACT, WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT, agent_receipt_command,
    shell_arg,
};
use crate::analysis::ClassifiedSeam;
use crate::analysis::canonical_gap::CanonicalGapIdentity;
use crate::analysis::repair_route::{
    RepairRouteState, RepairTargetSelection, repair_packet_eligibility, repair_route_readiness,
};
// The cross-language producer facts now live in `analysis::repair_route`
// (the repair-packet eligibility authority). Re-exported here so existing
// output/lsp callers keep compiling until their migration slice lands.
pub(crate) use crate::analysis::repair_route::{
    cross_language_oracle_visibility_unresolved, cross_language_test_target_unresolved,
};
use crate::analysis::seams::{SeamGripClass, SeamKind};
use crate::analysis::test_grip_evidence::{RelationReason, oracle_semantics_for_seam};
use crate::domain::{CommandSpec, EvidenceState, StaticLimitKind};
use crate::domain::{OracleKind, OracleStrength, StageEvidence, StageState};
use crate::output::agent_seam_packets::{
    AssertionShape, CandidateValue, RecommendedTest, assertion_shape_for_entry,
    candidate_values_for, missing_discriminator_records_for, nearest_strong_test_to_imitate,
    recommended_test_for, recommended_test_is_repair_edit_target,
};
use serde_json::{Value, json};

pub(crate) const EVIDENCE_RECORD_SCHEMA_VERSION: &str = "0.1";
pub(crate) const CROSS_LANGUAGE_ORACLE_VISIBILITY_CATEGORY: &str =
    "cross_language_oracle_visibility_unresolved";
pub(crate) const CROSS_LANGUAGE_ORACLE_VISIBILITY_REPAIR_ROUTE: &str =
    "analysis/cross-language-oracle-visibility";
pub(crate) const CROSS_LANGUAGE_TARGET_UNRESOLVED_CATEGORY: &str =
    "cross_language_target_unresolved";
pub(crate) const CROSS_LANGUAGE_TARGET_UNRESOLVED_REPAIR_ROUTE: &str =
    "analysis/cross-language-test-target-inference";
const MISSING_DISCRIMINATOR_EVIDENCE_CATEGORY: &str = "missing_discriminator_evidence";
const MISSING_DISCRIMINATOR_EVIDENCE_REPAIR_ROUTE: &str =
    "analysis/producer-evidence-discriminator";
const REPAIR_ROUTE_EVIDENCE_CATEGORY: &str = "repair_route_evidence_incomplete";
const REPAIR_ROUTE_EVIDENCE_REPAIR_ROUTE: &str = "analysis/producer-evidence-route";
const TEST_TARGET_PROVENANCE_CATEGORY: &str = "test_target_provenance_unresolved";
const TEST_TARGET_PROVENANCE_REPAIR_ROUTE: &str = "analysis/test-target-resolution";
/// A changed owner that static evidence shows no existing test reaching.
/// This is a test gap in the change, not an analyzer limitation; it keeps
/// the fail-closed `static_limitation` gap state only because the route
/// authority proposes no first-test target (#4216 row 2).
pub(crate) const NO_TEST_REACHES_OWNER_CATEGORY: &str = "no_test_reaches_changed_owner";

const MAX_RELATED_TESTS_PER_EVIDENCE_RECORD: usize = 8;

/// Default verify command: the editor pilot snapshot family, whose producer
/// is the pilot run the editor flow performs (`ripr pilot` writes
/// `target/ripr/pilot/repo-exposure.json`). Producers whose documents write
/// their own snapshots pass their family to
/// [`evidence_record_with_verify_command`] instead.
///
/// The advisory verify display an actionable record offers (#4307).
///
/// Written non-claim (#4307 fork): this route does not persist a verify chain.
/// The display stays Direct (stdout) over the pilot snapshots the
/// record-producing flow maintains (`ripr pilot` writes exactly these files),
/// and it must stay that way:
///
/// - a redirect (`> <root>/target/ripr/workflow/agent-verify.json`) would
///   retype the route `shell_required`, and the bounded `agent verify-execute`
///   authority executes Direct leaf verify routes only — packets built from
///   these records are its producer-owned input, so a redirected display
///   leaves them with zero executable routes (`verification_rejected_policy`);
/// - the editor gap-cockpit safety filter refuses any `>` payload
///   (#4225/#4239), so a redirected display also goes inert there;
/// - an anchored redirect would embed the rendering process's working
///   directory into stored snapshots and baselines.
///
/// The receipt command reads the workflow loop's `agent-verify.json`; that
/// artifact is written by the dispatch loop, and `ripr agent status` is the
/// recovery route that names it when missing. A root-contained persisted
/// verify (`agent verify --out`) is the proposed future owner of this chain.
const VERIFY_COMMAND: &str = "ripr agent verify --root . --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json";

/// Verify command over the workflow snapshot family the repair-loop documents
/// themselves produce (#4379). The agent seam packet embeds evidence records
/// beside a `next` block that writes
/// [`WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT`] and
/// [`WORKFLOW_AFTER_SNAPSHOT_ARTIFACT`], so its verify specs must read that
/// same family: an orchestrator following the typed spec would otherwise
/// verify against pilot snapshots nothing in the document produces. Built
/// from the shared constants so the family cannot drift from the `next`
/// block.
pub(crate) fn workflow_snapshot_verify_command() -> String {
    workflow_snapshot_verify_command_for(crate::agent::command_specs::PORTABLE_ROOT)
}

/// [`workflow_snapshot_verify_command`] naming `root`, rendered by the same
/// builder as the packet's `next.verify`, so a standalone packet's embedded
/// verify replays against the repository it was produced for (#3948).
pub(crate) fn workflow_snapshot_verify_command_for(root: &str) -> String {
    crate::agent::loop_commands::agent_verify_command(
        root,
        WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
        WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
        None,
    )
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecord {
    pub(crate) seam_id: String,
    pub(crate) canonical_gap_id: Option<String>,
    pub(crate) canonical_gap_group_size: Option<usize>,
    pub(crate) canonical_gap_reason: Option<String>,
    pub(crate) raw_findings: Vec<EvidenceRecordRawFinding>,
    pub(crate) canonical_item: EvidenceRecordCanonicalItem,
    pub(crate) owner: String,
    pub(crate) location: EvidenceRecordLocation,
    pub(crate) seam_kind: String,
    pub(crate) grip_class: String,
    pub(crate) headline_eligible: bool,
    pub(crate) evidence_path: EvidenceRecordPath,
    pub(crate) observed_values: Vec<EvidenceRecordObservedValue>,
    pub(crate) missing_discriminators: Vec<EvidenceRecordMissingDiscriminator>,
    pub(crate) related_tests_total: usize,
    /// #7007: producer-owned count of related tests carrying a statically
    /// contradicted exact-value assertion, over the FULL related set. The
    /// `related_tests` array below is capped and names only each entry's
    /// best oracle, so this count is the only complete contradiction signal.
    pub(crate) statically_contradicted_related_tests: usize,
    pub(crate) related_tests: Vec<EvidenceRecordRelatedTest>,
    pub(crate) recommendation: EvidenceRecordRecommendation,
    pub(crate) actionability: EvidenceRecordActionability,
    pub(crate) calibration: EvidenceRecordCalibration,
    pub(crate) static_limitations: Vec<EvidenceRecordStaticLimitation>,
    pub(crate) presentation_text: Option<EvidenceRecordPresentationText>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordLocation {
    pub(crate) file: String,
    pub(crate) line: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordRawFinding {
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) kind: String,
    pub(crate) expression: String,
    pub(crate) probe_kind: String,
    pub(crate) source_id: String,
    pub(crate) evidence_record_ref: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordCanonicalItem {
    pub(crate) canonical_gap_id: Option<String>,
    pub(crate) raw_group_size: usize,
    pub(crate) canonical_item_kind: String,
    pub(crate) evidence_class: String,
    pub(crate) gap_state: String,
    pub(crate) actionability: String,
    pub(crate) group_reason: Option<String>,
    pub(crate) primary_anchor: Option<EvidenceRecordPrimaryAnchor>,
    pub(crate) raw_spans: Vec<EvidenceRecordRawSpan>,
    pub(crate) static_limitations: Vec<EvidenceRecordStaticLimitation>,
    pub(crate) why: String,
    pub(crate) recommended_repair: String,
    pub(crate) repair_route: Option<EvidenceRecordCanonicalRepairRoute>,
    pub(crate) related_test: Option<EvidenceRecordAlignmentRelatedTest>,
    pub(crate) verify_command: Option<String>,
    pub(crate) receipt_command: Option<String>,
    /// The documented start of the repair transaction (#3906), present only
    /// when the gap is actionable and the seam passes the fail-closed
    /// repair-packet flip. Consumers carry it; none recompute it.
    pub(crate) repair_command: Option<String>,
    pub(crate) verify_command_spec: Option<CommandSpec>,
    pub(crate) receipt_command_spec: Option<CommandSpec>,
    pub(crate) confidence: EvidenceRecordAlignmentConfidence,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordPrimaryAnchor {
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) kind: String,
    pub(crate) source_id: String,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordRawSpan {
    pub(crate) file: String,
    pub(crate) start_line: usize,
    pub(crate) end_line: usize,
    pub(crate) kind: String,
    pub(crate) source_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordCanonicalRepairRoute {
    pub(crate) repair_kind: String,
    pub(crate) target_test_type: String,
    pub(crate) suggested_assertion: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordAlignmentRelatedTest {
    pub(crate) name: String,
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordAlignmentConfidence {
    pub(crate) basis: String,
    pub(crate) notes: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordPath {
    pub(crate) reach: EvidenceRecordStage,
    pub(crate) activate: EvidenceRecordStage,
    pub(crate) propagate: EvidenceRecordStage,
    pub(crate) observe: EvidenceRecordStage,
    pub(crate) discriminate: EvidenceRecordStage,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordStage {
    pub(crate) state: String,
    pub(crate) confidence: String,
    pub(crate) summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordObservedValue {
    pub(crate) value: String,
    pub(crate) line: usize,
    pub(crate) text: String,
    pub(crate) context: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordMissingDiscriminator {
    pub(crate) value: String,
    pub(crate) reason: String,
    pub(crate) flow_sink: Option<EvidenceRecordFlowSink>,
    /// The concrete drafted boundary call behind this fact, when the static
    /// model pinned the equality-boundary input. Rendered only when present,
    /// so records without a draft keep their shape.
    pub(crate) drafted_boundary: Option<crate::domain::DraftedBoundaryAssertion>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordFlowSink {
    pub(crate) kind: String,
    pub(crate) text: String,
    pub(crate) line: usize,
    pub(crate) owner: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordRelatedTest {
    pub(crate) name: String,
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) oracle_kind: String,
    pub(crate) oracle_strength: String,
    pub(crate) evidence_summary: String,
    pub(crate) oracle_semantics: EvidenceRecordOracleSemantics,
    pub(crate) relation_reason: String,
    pub(crate) relation_confidence: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordOracleSemantics {
    pub(crate) observes: String,
    pub(crate) missing: String,
    pub(crate) upgrade_suggestion: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordRecommendation {
    pub(crate) action: String,
    pub(crate) reason: String,
    pub(crate) recommended_test: Option<EvidenceRecordRecommendedTest>,
    pub(crate) nearest_test_to_imitate: Option<EvidenceRecordRelatedTest>,
    pub(crate) candidate_values: Vec<EvidenceRecordCandidateValue>,
    pub(crate) assertion_shape: Option<EvidenceRecordAssertionShape>,
    pub(crate) verify_command: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordRecommendedTest {
    pub(crate) name: String,
    pub(crate) file: String,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordCandidateValue {
    pub(crate) value: String,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordAssertionShape {
    pub(crate) kind: String,
    pub(crate) example: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordActionability {
    pub(crate) class: String,
    pub(crate) reason: String,
    pub(crate) has_concrete_guidance: bool,
    pub(crate) signals: EvidenceRecordActionabilitySignals,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordActionabilitySignals {
    pub(crate) missing_discriminator: bool,
    pub(crate) candidate_value: bool,
    pub(crate) assertion_shape: bool,
    pub(crate) related_test: bool,
    pub(crate) recommended_test_target: bool,
    pub(crate) verification_command: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordCalibration {
    pub(crate) availability: String,
    pub(crate) confidence: String,
    pub(crate) agreement: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordStaticLimitation {
    pub(crate) stage: String,
    pub(crate) state: String,
    pub(crate) reason: String,
    pub(crate) category: String,
    pub(crate) repair_route: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EvidenceRecordPresentationText {
    pub(crate) visibility: String,
    pub(crate) observer: String,
    pub(crate) actionability: String,
    pub(crate) source_kind: String,
    pub(crate) canonical_group_reason: Option<String>,
    pub(crate) recommended_observer: String,
}

pub(crate) fn evidence_record_for(
    entry: &ClassifiedSeam,
    canonical_gap: Option<&CanonicalGapIdentity>,
) -> EvidenceRecord {
    evidence_record_with_verify_command(entry, canonical_gap, Some(VERIFY_COMMAND))
}

/// [`evidence_record_for`] with the verify step bound to a specific snapshot
/// family. A producer whose document writes the snapshots its verify step
/// reads passes that family (the agent seam packet passes
/// [`workflow_snapshot_verify_command`], #4379); the default stays the editor
/// pilot family. A producer whose document advertises no independent verify
/// route passes [`None`]: every verify projection then stays null even for an
/// actionable record (the prepared repair packet, whose after phase verifies
/// against the attempt's retained before snapshot rather than any path the
/// document itself names, #4379). The command flows into every verify
/// projection — `recommendation.verify_command`,
/// `canonical_item.verify_command`, and the typed
/// `canonical_item.command_specs.verify` — so the three cannot disagree.
pub(crate) fn evidence_record_with_verify_command(
    entry: &ClassifiedSeam,
    canonical_gap: Option<&CanonicalGapIdentity>,
    verify_command: Option<&str>,
) -> EvidenceRecord {
    evidence_record_with_bound_verify_command(
        entry,
        canonical_gap,
        verify_command,
        std::path::Path::new(crate::agent::command_specs::PORTABLE_ROOT),
    )
}

/// [`evidence_record_with_verify_command`] for a verify display bound to a
/// selected root (#3948, #3999). The display names the concrete root so it
/// replays from any directory. The producer's `command_specs.verify` keeps
/// portable argv and is present only for a matching snapshot route.
pub(crate) fn evidence_record_with_bound_verify_command(
    entry: &ClassifiedSeam,
    canonical_gap: Option<&CanonicalGapIdentity>,
    verify_command: Option<&str>,
    verify_root: &std::path::Path,
) -> EvidenceRecord {
    let missing_records = missing_discriminator_records_for(entry);
    let recommended_test = recommended_test_for(entry);
    let actionability = actionability_for(entry, &missing_records);
    let recommendation = recommendation_for(
        entry,
        &missing_records,
        &actionability,
        &recommended_test,
        verify_command,
    );
    let related_tests_total = entry.evidence.related_tests.len();
    let statically_contradicted_related_tests =
        entry.evidence.statically_contradicted_related_tests;
    let static_limitations = static_limitations_for(entry);
    let raw_findings = raw_findings_for(entry);
    let canonical_item = canonical_item_for(
        entry,
        canonical_gap,
        &recommendation,
        &actionability,
        &static_limitations,
        &raw_findings,
        verify_root,
    );

    EvidenceRecord {
        seam_id: entry.seam.id().as_str().to_string(),
        canonical_gap_id: canonical_gap.map(|gap| gap.id.clone()),
        canonical_gap_group_size: canonical_gap.map(|gap| gap.group_size),
        canonical_gap_reason: canonical_gap.map(|gap| gap.reason.to_string()),
        raw_findings,
        canonical_item,
        owner: entry.seam.owner().to_string(),
        location: EvidenceRecordLocation {
            file: display_path(entry.seam.file()),
            line: entry.seam.display_line(),
        },
        seam_kind: entry.seam.kind().as_str().to_string(),
        grip_class: entry.class.as_str().to_string(),
        headline_eligible: entry.class.is_headline_eligible(),
        evidence_path: EvidenceRecordPath {
            reach: stage_record(&entry.evidence.reach),
            activate: stage_record(&entry.evidence.activate),
            propagate: stage_record(&entry.evidence.propagate),
            observe: stage_record(&entry.evidence.observe),
            discriminate: stage_record(&entry.evidence.discriminate),
        },
        observed_values: entry
            .evidence
            .observed_values
            .iter()
            .map(|value| EvidenceRecordObservedValue {
                value: value.value.clone(),
                line: value.line,
                text: value.text.clone(),
                context: value.context.as_str().to_string(),
            })
            .collect(),
        missing_discriminators: entry
            .evidence
            .missing_discriminators
            .iter()
            .map(|missing| EvidenceRecordMissingDiscriminator {
                value: missing.value.clone(),
                reason: missing.reason.clone(),
                flow_sink: missing
                    .flow_sink
                    .as_ref()
                    .map(|sink| EvidenceRecordFlowSink {
                        kind: sink.kind.as_str().to_string(),
                        text: sink.text.clone(),
                        line: sink.line,
                        owner: sink.owner.as_ref().map(ToString::to_string),
                    }),
                drafted_boundary: missing.drafted_boundary.clone(),
            })
            .collect(),
        related_tests_total,
        statically_contradicted_related_tests,
        related_tests: entry
            .evidence
            .related_tests
            .iter()
            .take(MAX_RELATED_TESTS_PER_EVIDENCE_RECORD)
            .map(|test| related_test_record(test, &entry.seam))
            .collect(),
        recommendation,
        actionability,
        calibration: EvidenceRecordCalibration {
            availability: "not_imported".to_string(),
            confidence: "unknown".to_string(),
            agreement: "no_runtime_data".to_string(),
        },
        static_limitations,
        presentation_text: None,
    }
}

pub(crate) fn evidence_record_json_value(record: &EvidenceRecord) -> Value {
    let mut value = json!({
        "schema_version": EVIDENCE_RECORD_SCHEMA_VERSION,
        "seam_id": record.seam_id.as_str(),
        "canonical_gap_id": record.canonical_gap_id.as_deref(),
        "canonical_gap_group_size": record.canonical_gap_group_size,
        "canonical_gap_reason": record.canonical_gap_reason.as_deref(),
        "raw_findings": record
            .raw_findings
            .iter()
            .map(raw_finding_json)
            .collect::<Vec<_>>(),
        "canonical_item": canonical_item_json(&record.canonical_item),
        "owner": record.owner.as_str(),
        "location": {
            "file": record.location.file.as_str(),
            "line": record.location.line,
        },
        "seam_kind": record.seam_kind.as_str(),
        "grip_class": record.grip_class.as_str(),
        "headline_eligible": record.headline_eligible,
        "evidence_path": {
            "reach": stage_json(&record.evidence_path.reach),
            "activate": stage_json(&record.evidence_path.activate),
            "propagate": stage_json(&record.evidence_path.propagate),
            "observe": stage_json(&record.evidence_path.observe),
            "discriminate": stage_json(&record.evidence_path.discriminate),
        },
        "observed_values": record
            .observed_values
            .iter()
            .map(observed_value_json)
            .collect::<Vec<_>>(),
        "missing_discriminators": record
            .missing_discriminators
            .iter()
            .map(missing_discriminator_json)
            .collect::<Vec<_>>(),
        "related_tests_total": record.related_tests_total,
        "related_tests": record
            .related_tests
            .iter()
            .map(related_test_json)
            .collect::<Vec<_>>(),
        "recommendation": recommendation_json(&record.recommendation),
        "actionability": actionability_json(&record.actionability),
        "calibration": {
            "availability": record.calibration.availability.as_str(),
            "confidence": record.calibration.confidence.as_str(),
            "agreement": record.calibration.agreement.as_str(),
        },
        "static_limitations": record
            .static_limitations
            .iter()
            .map(static_limitation_json)
            .collect::<Vec<_>>(),
        "presentation_text": record
            .presentation_text
            .as_ref()
            .map_or(Value::Null, presentation_text_json),
    });
    // Rendered only while a contradiction exists, so existing consumers and
    // goldens never see the field for clean evidence sets; its presence is
    // the completeness signal — the count covers the FULL related set, not
    // the capped `related_tests` projection (#7007 review).
    if record.statically_contradicted_related_tests > 0 {
        value["statically_contradicted_related_tests"] =
            json!(record.statically_contradicted_related_tests);
    }
    value
}

use crate::output::path::display_path;

fn stage_record(stage: &StageEvidence) -> EvidenceRecordStage {
    EvidenceRecordStage {
        state: stage.state.as_str().to_string(),
        confidence: stage.confidence.as_str().to_string(),
        summary: stage.summary.clone(),
    }
}

pub(crate) fn actionability_for(
    entry: &ClassifiedSeam,
    missing_records: &[crate::output::agent_seam_packets::MissingRecord],
) -> EvidenceRecordActionability {
    let static_limited = is_static_limited(entry);
    let candidate_values = !candidate_values_for(entry, missing_records).is_empty();
    let assertion_shape = !static_limited
        && entry.class.is_headline_eligible()
        && assertion_shape_for_entry(entry).is_concrete();
    let related_test = !entry.evidence.related_tests.is_empty();
    let verification_command = assertion_shape;
    let missing_discriminator = !missing_records.is_empty();
    let route_readiness = repair_route_readiness(entry);
    let recommended_test_target = matches!(
        route_readiness.target_selection,
        RepairTargetSelection::Existing(_) | RepairTargetSelection::Proposed(_)
    );

    let (class, reason) = if static_limited {
        (
            "static_limitation",
            if entry
                .evidence
                .names_static_limit(StaticLimitKind::RustPanicOutcomeUnresolved)
            {
                "the changed code's role in the expected panic is unresolved"
            } else if entry
                .evidence
                .names_static_limit(StaticLimitKind::RustFrameworkOracleUnresolved)
            {
                "whether the framework oracle notices the changed field is unresolved"
            } else {
                "static evidence is opaque or unknown for this seam"
            },
        )
    } else {
        match route_readiness.state {
            RepairRouteState::PolicyExcluded | RepairRouteState::AlreadyGripped => (
                "not_policy_relevant",
                "seam is already gripped or intentionally non-actionable under current policy",
            ),
            RepairRouteState::StaticLimitation => (
                "static_limitation",
                route_readiness
                    .missing_evidence
                    .first()
                    .map(String::as_str)
                    .unwrap_or("producer-owned repair-route evidence is incomplete"),
            ),
            RepairRouteState::Ready if related_test && weak_related_oracle(entry) => (
                "actionable_assertion_upgrade",
                "related tests reach the seam but still miss a concrete discriminator",
            ),
            RepairRouteState::Ready if related_test => (
                "actionable_related_test_extension",
                "add a focused test with the missing discriminator next to the nearest related test",
            ),
            RepairRouteState::Ready if missing_discriminator || candidate_values => (
                "actionable_focused_test",
                "write a focused test for the missing discriminator",
            ),
            RepairRouteState::Ready => (
                "needs_human_design",
                "RIPR does not yet have enough concrete repair context for this seam",
            ),
        }
    };

    EvidenceRecordActionability {
        class: class.to_string(),
        reason: reason.to_string(),
        has_concrete_guidance: assertion_shape
            && matches!(
                class,
                "actionable_assertion_upgrade"
                    | "actionable_related_test_extension"
                    | "actionable_focused_test"
            ),
        signals: EvidenceRecordActionabilitySignals {
            missing_discriminator,
            candidate_value: candidate_values,
            assertion_shape,
            related_test,
            recommended_test_target,
            verification_command,
        },
    }
}

fn raw_findings_for(entry: &ClassifiedSeam) -> Vec<EvidenceRecordRawFinding> {
    vec![EvidenceRecordRawFinding {
        file: display_path(entry.seam.file()),
        line: entry.seam.display_line(),
        kind: entry.class.as_str().to_string(),
        expression: entry.seam.expression().to_string(),
        probe_kind: entry.seam.kind().as_str().to_string(),
        source_id: entry.seam.id().as_str().to_string(),
        evidence_record_ref: entry.seam.id().as_str().to_string(),
    }]
}

fn canonical_item_for(
    entry: &ClassifiedSeam,
    canonical_gap: Option<&CanonicalGapIdentity>,
    recommendation: &EvidenceRecordRecommendation,
    actionability: &EvidenceRecordActionability,
    static_limitations: &[EvidenceRecordStaticLimitation],
    raw_findings: &[EvidenceRecordRawFinding],
    verify_root: &std::path::Path,
) -> EvidenceRecordCanonicalItem {
    let evidence_state = evidence_state_for(entry, actionability);
    let gap_state = evidence_state.as_str();
    let canonical_item_kind = canonical_item_kind_for(gap_state);
    let alignment_actionability = alignment_actionability_for(entry, actionability);
    let raw_group_size = canonical_gap
        .map(|gap| gap.group_size)
        .unwrap_or(raw_findings.len());
    let group_reason = canonical_gap.map(|gap| gap.reason.to_string());

    EvidenceRecordCanonicalItem {
        canonical_gap_id: canonical_gap.map(|gap| gap.id.clone()),
        raw_group_size,
        canonical_item_kind: canonical_item_kind.to_string(),
        evidence_class: entry.seam.kind().as_str().to_string(),
        gap_state: gap_state.to_string(),
        actionability: alignment_actionability.to_string(),
        group_reason: group_reason.clone(),
        primary_anchor: primary_anchor_for(raw_findings, group_reason.as_deref()),
        raw_spans: raw_spans_for(raw_findings),
        static_limitations: static_limitations.to_vec(),
        why: actionability.reason.clone(),
        recommended_repair: recommended_repair_for(
            gap_state,
            recommendation,
            actionability,
            static_limitations,
        ),
        repair_route: canonical_repair_route_for(entry, recommendation, gap_state),
        // Where to work, not a model assertion: a strong pick, else the
        // first followable related test, whether or not it has an oracle to
        // imitate. A weaker model in another file does not move the work
        // away from it (#12824).
        related_test: nearest_strong_test_to_imitate(entry.seam.kind(), &entry.evidence)
            .or_else(|| {
                crate::analysis::test_grip_evidence::first_related_test_to_follow(
                    entry.evidence.related_tests.iter().map(AsRef::as_ref),
                )
            })
            .map(|test| alignment_related_test_for(&related_test_record(test, &entry.seam)))
            .or_else(|| {
                recommendation
                    .recommended_test
                    .as_ref()
                    .map(alignment_related_test_for_recommended_target)
            }),
        verify_command: recommendation.verify_command.clone(),
        receipt_command: canonical_receipt_command_for(
            entry,
            gap_state,
            crate::agent::command_specs::PORTABLE_ROOT,
        ),
        repair_command: canonical_repair_command_for(
            entry,
            gap_state,
            crate::agent::command_specs::PORTABLE_ROOT,
        ),
        verify_command_spec: recommendation
            .verify_command
            .as_deref()
            .and_then(|display| snapshot_verify_spec(display, verify_root)),
        receipt_command_spec: evidence_state.is_actionable().then(|| {
            crate::agent::command_specs::agent_receipt_command_spec(
                ".",
                WORKFLOW_AGENT_VERIFY_ARTIFACT,
                entry.seam.id().as_str(),
                Some(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
            )
        }),
        confidence: alignment_confidence_for(gap_state, static_limitations),
    }
}

/// Construct argv from the snapshot producer's paths and require its exact
/// display before attaching it to the record. Other displays remain copyable.
fn snapshot_verify_spec(display: &str, verify_root: &std::path::Path) -> Option<CommandSpec> {
    use crate::agent::command_specs::{PORTABLE_ROOT, agent_verify_command_spec};

    let root = crate::agent::loop_commands::root_display(&verify_root.to_string_lossy());
    let spec = if root == PORTABLE_ROOT && display == VERIFY_COMMAND {
        agent_verify_command_spec(
            PORTABLE_ROOT,
            PILOT_BEFORE_SNAPSHOT_ARTIFACT,
            PILOT_AFTER_SNAPSHOT_ARTIFACT,
            None,
        )
    } else {
        agent_verify_command_spec(
            &root,
            WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
            WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
            None,
        )
    };
    (spec.display == display && spec.validate().is_ok()).then_some(spec)
}

fn alignment_related_test_for_recommended_target(
    test: &EvidenceRecordRecommendedTest,
) -> EvidenceRecordAlignmentRelatedTest {
    EvidenceRecordAlignmentRelatedTest {
        name: test.name.clone(),
        file: test.file.clone(),
        line: 1,
        reason: "recommended_test_target".to_string(),
    }
}

fn primary_anchor_for(
    raw_findings: &[EvidenceRecordRawFinding],
    group_reason: Option<&str>,
) -> Option<EvidenceRecordPrimaryAnchor> {
    raw_findings
        .first()
        .map(|finding| EvidenceRecordPrimaryAnchor {
            file: finding.file.clone(),
            line: finding.line,
            kind: finding.kind.clone(),
            source_id: finding.source_id.clone(),
            reason: primary_anchor_reason(group_reason).to_string(),
        })
}

fn primary_anchor_reason(group_reason: Option<&str>) -> &'static str {
    if group_reason.is_some() {
        "canonical_group_primary_raw_finding"
    } else {
        "record_location"
    }
}

fn raw_spans_for(raw_findings: &[EvidenceRecordRawFinding]) -> Vec<EvidenceRecordRawSpan> {
    raw_findings
        .iter()
        .map(|finding| EvidenceRecordRawSpan {
            file: finding.file.clone(),
            start_line: finding.line,
            end_line: finding.line,
            kind: finding.kind.clone(),
            source_id: finding.source_id.clone(),
        })
        .collect()
}

pub(crate) fn gap_state_for(
    entry: &ClassifiedSeam,
    actionability: &EvidenceRecordActionability,
) -> &'static str {
    evidence_state_for(entry, actionability).as_str()
}

/// One consumer-presentation decision; existing output fields retain their
/// established names and wire values until each consumer migrates.
pub(crate) fn evidence_state_for(
    entry: &ClassifiedSeam,
    actionability: &EvidenceRecordActionability,
) -> EvidenceState {
    if actionability.class == "static_limitation" {
        EvidenceState::StaticLimitation
    } else if actionability.has_concrete_guidance {
        EvidenceState::Actionable
    } else if matches!(entry.class, SeamGripClass::StronglyGripped) {
        EvidenceState::AlreadyObserved
    } else if matches!(entry.class, SeamGripClass::Intentional) {
        EvidenceState::InternalOnly
    } else {
        EvidenceState::Unknown
    }
}

fn canonical_item_kind_for(gap_state: &str) -> &'static str {
    match gap_state {
        "actionable" => "gap",
        "already_observed" => "observed",
        "internal_only" => "no_action",
        "static_limitation" => "limitation",
        _ => "evidence",
    }
}

fn alignment_actionability_for(
    entry: &ClassifiedSeam,
    actionability: &EvidenceRecordActionability,
) -> &'static str {
    match actionability.class.as_str() {
        "actionable_focused_test" => "add_focused_test",
        "actionable_assertion_upgrade" => "upgrade_assertion",
        "actionable_related_test_extension" => "extend_related_test",
        "static_limitation" => "static_limitation",
        "not_policy_relevant" if matches!(entry.class, SeamGripClass::StronglyGripped) => {
            "already_observed"
        }
        "not_policy_relevant" if matches!(entry.class, SeamGripClass::Intentional) => "no_action",
        _ => "unknown",
    }
}

fn recommended_repair_for(
    gap_state: &str,
    recommendation: &EvidenceRecordRecommendation,
    actionability: &EvidenceRecordActionability,
    static_limitations: &[EvidenceRecordStaticLimitation],
) -> String {
    if actionability.has_concrete_guidance {
        return actionable_repair_summary(recommendation)
            .unwrap_or_else(|| recommendation.reason.clone());
    }

    match gap_state {
        "already_observed" => {
            "No new RIPR action; current static evidence already observes this seam.".to_string()
        }
        "internal_only" => "No user test action in documented scope.".to_string(),
        "static_limitation" => static_limitations.first().map_or_else(
            || recommendation.reason.clone(),
            |limitation| {
                format!(
                    "Inspect static limitation `{}` via `{}`.",
                    limitation.category, limitation.repair_route
                )
            },
        ),
        _ => recommendation.reason.clone(),
    }
}

fn actionable_repair_summary(recommendation: &EvidenceRecordRecommendation) -> Option<String> {
    let assertion = recommendation.assertion_shape.as_ref()?;
    let mut summary = format!("Add or strengthen `{}`", assertion.example);
    if let Some(candidate) = recommendation.candidate_values.first()
        && !candidate.value.trim().is_empty()
    {
        summary.push_str(&format!(" for `{}`", candidate.value.trim()));
    }
    if let Some(target) = recommendation.recommended_test.as_ref() {
        summary.push_str(&format!(" in `{}` as `{}`", target.file, target.name));
    }
    summary.push('.');
    Some(summary)
}

fn canonical_repair_route_for(
    entry: &ClassifiedSeam,
    recommendation: &EvidenceRecordRecommendation,
    gap_state: &str,
) -> Option<EvidenceRecordCanonicalRepairRoute> {
    if gap_state != "actionable" {
        return None;
    }

    let assertion_shape = recommendation.assertion_shape.as_ref()?;
    Some(EvidenceRecordCanonicalRepairRoute {
        repair_kind: canonical_repair_kind_for(entry.seam.kind()).to_string(),
        target_test_type: canonical_target_test_type_for(entry.seam.kind()).to_string(),
        suggested_assertion: assertion_shape.example.clone(),
    })
}

fn canonical_repair_kind_for(kind: SeamKind) -> &'static str {
    match kind {
        SeamKind::PredicateBoundary => "add_boundary_assertion",
        SeamKind::ErrorVariant => "add_exact_error_variant",
        SeamKind::ReturnValue => "add_return_value_assertion",
        SeamKind::FieldConstruction => "add_field_assertion",
        SeamKind::SideEffect => "add_side_effect_observer",
        SeamKind::MatchArm => "add_match_arm_assertion",
        SeamKind::CallPresence => "add_call_observer",
    }
}

fn canonical_target_test_type_for(kind: SeamKind) -> &'static str {
    match kind {
        SeamKind::PredicateBoundary => "boundary_discriminator",
        SeamKind::ErrorVariant => "exact_error_variant",
        SeamKind::ReturnValue => "return_value_discriminator",
        SeamKind::FieldConstruction => "field_value_discriminator",
        SeamKind::SideEffect => "side_effect_observer",
        SeamKind::MatchArm => "match_arm_discriminator",
        SeamKind::CallPresence => "call_presence_observer",
    }
}

fn alignment_related_test_for(
    test: &EvidenceRecordRelatedTest,
) -> EvidenceRecordAlignmentRelatedTest {
    EvidenceRecordAlignmentRelatedTest {
        name: test.name.clone(),
        file: test.file.clone(),
        line: test.line,
        reason: test.relation_reason.clone(),
    }
}

fn alignment_confidence_for(
    gap_state: &str,
    static_limitations: &[EvidenceRecordStaticLimitation],
) -> EvidenceRecordAlignmentConfidence {
    let mut notes = vec!["no imported runtime calibration data".to_string()];
    notes.extend(
        static_limitations
            .iter()
            .map(|limitation| format!("static limitation: {}", limitation.category)),
    );

    EvidenceRecordAlignmentConfidence {
        basis: if gap_state == "unknown" {
            "unknown".to_string()
        } else {
            "static_only".to_string()
        },
        notes,
    }
}

/// Activation cannot be established for a seam no test reaches. That
/// `activate: unknown` follows from `reach: no`; it is the missing-test gap
/// itself, not evidence the analyzer failed to establish, so it must not read
/// as a static limitation (#5497: the pilot answer key confirms these
/// `ungripped` seams by mutation).
///
/// Only the producer's generic "no value / no owner call observed" summary
/// follows from absent reach. It is matched on the summary's leading words,
/// not on keywords anywhere in it, because the summary quotes the seam
/// expression (an expression naming `snapshot_count` is not a snapshot
/// limitation). A producer-named activation limit (unresolved boundary
/// constant or operand, ambiguous constructor owner, unresolved field
/// assignment, withheld activation credit) stays a limitation even when no
/// test reaches the seam. Eligibility and the limitation projection share
/// this one decision.
fn activation_follows_absent_reach(entry: &ClassifiedSeam) -> bool {
    entry.evidence.activate.static_limit_kind.is_none()
        && matches!(entry.evidence.reach.state, StageState::No)
        && matches!(entry.evidence.activate.state, StageState::Unknown)
        && (entry
            .evidence
            .activate
            .summary
            .starts_with("No concrete activation values observed for seam")
            || entry
                .evidence
                .activate
                .summary
                .starts_with("No direct owner call observed for value-insensitive seam"))
}

pub(crate) fn is_static_limited(entry: &ClassifiedSeam) -> bool {
    let activation_follows_absent_reach = activation_follows_absent_reach(entry);
    cross_language_oracle_visibility_unresolved(entry)
        || cross_language_test_target_unresolved(entry)
        || entry
            .evidence
            .names_static_limit(StaticLimitKind::RustPanicOutcomeUnresolved)
        || entry
            .evidence
            .names_static_limit(StaticLimitKind::RustFrameworkOracleUnresolved)
        || matches!(entry.class, SeamGripClass::Opaque)
        || [
            &entry.evidence.reach,
            &entry.evidence.activate,
            &entry.evidence.propagate,
            &entry.evidence.observe,
            &entry.evidence.discriminate,
        ]
        .iter()
        .enumerate()
        .any(|(index, stage)| {
            let skipped = activation_follows_absent_reach && index == 1;
            !skipped && matches!(stage.state, StageState::Opaque | StageState::Unknown)
        })
}

fn weak_related_oracle(entry: &ClassifiedSeam) -> bool {
    entry.evidence.related_tests.iter().any(|test| {
        matches!(
            test.oracle_strength,
            OracleStrength::Weak
                | OracleStrength::Smoke
                | OracleStrength::None
                | OracleStrength::Unknown
        )
    })
}

fn recommendation_for(
    entry: &ClassifiedSeam,
    missing_records: &[crate::output::agent_seam_packets::MissingRecord],
    actionability: &EvidenceRecordActionability,
    recommended_test: &RecommendedTest,
    verify_command: Option<&str>,
) -> EvidenceRecordRecommendation {
    let actionable = actionability.has_concrete_guidance;
    let static_limited = actionability.class == "static_limitation";
    let action = if actionable {
        "write_targeted_test"
    } else if static_limited {
        "inspect_static_limitation"
    } else {
        "no_action"
    };

    let recommended_test = actionable.then(|| recommended_test_record(recommended_test));
    let assertion_shape = actionable
        .then(|| assertion_shape_record(assertion_shape_for_entry(entry)))
        .flatten();
    // Fail-closed: a producer that names no verify route (None) keeps every
    // verify projection null, and actionability alone never manufactures one.
    let verify_command = if actionable {
        verify_command.map(str::to_string)
    } else {
        None
    };
    let nearest_test_to_imitate =
        nearest_strong_test_to_imitate(entry.seam.kind(), &entry.evidence)
            .or_else(|| {
                // Only a test with a credited oracle is a model to imitate
                // (#12824). A placement-only test stays in
                // `canonical_item.related_test` and `related_tests[]`.
                entry
                    .evidence
                    .related_tests
                    .iter()
                    .map(AsRef::as_ref)
                    .find(|test| {
                        crate::analysis::test_grip_evidence::related_test_has_oracle_to_imitate(
                            test,
                        )
                    })
            })
            .map(|test| related_test_record(test, &entry.seam));

    EvidenceRecordRecommendation {
        action: action.to_string(),
        reason: actionability.reason.clone(),
        recommended_test,
        nearest_test_to_imitate,
        candidate_values: candidate_values_for(entry, missing_records)
            .into_iter()
            .map(candidate_value_record)
            .collect(),
        assertion_shape,
        verify_command,
    }
}

/// `ripr agent repair --root . --seam-id <id> --phase before` for an
/// actionable gap whose seam passes `repair_packet_eligibility`, else `None`.
/// Actionability alone is not enough: an actionable gap can still fail the
/// flip (for example, an unresolved cross-language oracle), and `agent repair`
/// would refuse it. A wrong actionable repair signal is worse than falling
/// back to the verify and receipt commands (#3906).
///
/// Built here rather than in `agent::loop_commands`, whose file xtask
/// includes into its own tree: a template only output calls reads as dead
/// code there.
pub(crate) fn canonical_repair_command_for(
    entry: &ClassifiedSeam,
    gap_state: &str,
    root: &str,
) -> Option<String> {
    if gap_state != "actionable" {
        return None;
    }
    repair_start_command_for(entry, root)
}

/// The `agent repair ... --phase before` command for a seam, or `None` when
/// the repair transaction would refuse it. Every surface that offers the
/// repair start builds it here. `root` is the producer's `--root` token:
/// portable `.` inside durable artifacts, the bound selected root in
/// copy/paste guidance (#3999/#4000).
///
/// Three conditions, all fail-closed:
/// - the seam is read as its head source spells it, the reading the repair
///   transaction itself takes (#20561);
/// - the repair-packet flip (`repair_packet_eligibility(..).eligible()`);
/// - the edit target the packet will name is one the edit cage can route
///   (`recommended_test_is_repair_edit_target`): a test surface, or the
///   seam's own production Rust file confined to its one governed inline
///   `#[cfg(test)]` module (#5210). The transaction refuses any other target
///   before it builds an edit cage, so offering it would print a command that
///   fails (#3906).
pub(crate) fn repair_start_command_for(entry: &ClassifiedSeam, root: &str) -> Option<String> {
    if !repair_packet_eligibility(entry).eligible() {
        return None;
    }
    if !recommended_test_is_repair_edit_target(entry) {
        return None;
    }
    // #20561: a review read this boundary against its diff. The repair
    // transaction reads the seam from the head source alone and would name
    // another value, so its start is not offered for this reading.
    if entry.seam.boundary_read_against_diff() {
        return None;
    }
    Some(format!(
        "ripr agent repair --root {} --seam-id {} --phase before",
        shell_arg(root),
        shell_arg(entry.seam.id().as_str())
    ))
}

/// Whether configuration keeps `entry` out of agent results, so the repair
/// transaction's start gate refuses it (#19062). This is the same
/// `AgentBriefPolicy::omission_reason_for_class` call the gate makes
/// (`app/task_first.rs::repair_start_refusal_for_entry`) and pilot's
/// ineligibility reads (#18941): a class turned off under `[severity.seams]`,
/// or for the gap's file by an `[[overrides]]` row. Without a configuration
/// nothing is withheld here; [`repair_start_command_for`] stays config-free
/// for the producers that hold none.
pub(crate) fn repair_start_configured_off(
    entry: &ClassifiedSeam,
    config: Option<&crate::config::RiprConfig>,
) -> bool {
    config.is_some_and(|config| {
        crate::app::agent_brief::AgentBriefPolicy::from_config(config)
            .omission_reason_for_class(entry.class, Some(entry.seam.file()))
            .is_some()
    })
}

/// What a producer knows, beyond the seam itself, that keeps a repair start
/// from working. Built once per run, so every surface that run writes gives the
/// same answer.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RepairStartVeto<'a> {
    pub(crate) config: Option<&'a crate::config::RiprConfig>,
    /// Ids of the seams `ripr agent repair` refuses because `ripr check` finds
    /// no test path to them and other code calls the function (#22136).
    refused: Option<&'a std::collections::BTreeSet<String>>,
}

impl<'a> From<Option<&'a crate::config::RiprConfig>> for RepairStartVeto<'a> {
    fn from(config: Option<&'a crate::config::RiprConfig>) -> Self {
        Self {
            config,
            refused: None,
        }
    }
}

impl<'a> RepairStartVeto<'a> {
    pub(crate) fn new(
        config: Option<&'a crate::config::RiprConfig>,
        refused: Option<&'a std::collections::BTreeSet<String>>,
    ) -> Self {
        Self { config, refused }
    }

    /// Whether check's no-test-path reading refuses the start for this seam.
    pub(crate) fn check_refuses(&self, entry: &ClassifiedSeam) -> bool {
        self.refused
            .is_some_and(|ids| ids.contains(entry.seam.id().as_str()))
    }
}

impl EvidenceRecord {
    /// The record with `canonical_item.repair_command` withheld when
    /// configuration keeps the gap out of agent results
    /// ([`repair_start_configured_off`]) or check's no-test-path reading
    /// refuses the start (#22136). A producer that holds the run's
    /// configuration applies it to every record it writes, so the record never
    /// offers a start the gate refuses (#19062).
    pub(crate) fn with_repair_start_gate<'a>(
        mut self,
        entry: &ClassifiedSeam,
        gate: impl Into<RepairStartVeto<'a>>,
    ) -> Self {
        let gate = gate.into();
        if gate.check_refuses(entry) || repair_start_configured_off(entry, gate.config) {
            self.canonical_item.repair_command = None;
        }
        self
    }
}

/// The public `ripr repair <seam> --root <root>` spelling of a start that
/// [`repair_start_command_for`] built, for human surfaces that show it to a
/// person (#17620). `ripr check` already prints this spelling, and
/// `docs/COMMAND_HIERARCHY.md` names `ripr repair` / `ripr continue` the
/// public transaction; `agent repair --seam-id ... --phase before` is its
/// advanced compatibility form and runs the same before phase. JSON
/// artifacts keep the advanced spelling for drivers that read it.
///
/// Only the exact template above is rewritten, with the root token reused
/// verbatim (it is already shell-quoted). Any other command (a gap-bound
/// `--gap-id` start, a `--store` start, a Python trust start, a next or
/// regeneration command) returns `None`, and the caller shows it unchanged.
pub(crate) fn public_repair_start_spelling(command: &str) -> Option<String> {
    let rest = command
        .strip_prefix("ripr agent repair --root ")?
        .strip_suffix(" --phase before")?;
    let (root, seam) = rest.rsplit_once(" --seam-id ")?;
    let plain_seam = !seam.is_empty()
        && seam
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let plain_root = !root.is_empty() && !root.contains(" --");
    (plain_seam && plain_root).then(|| format!("ripr repair {seam} --root {root}"))
}

/// [`public_repair_start_spelling`], or the command unchanged.
pub(crate) fn displayed_repair_start(command: &str) -> String {
    public_repair_start_spelling(command).unwrap_or_else(|| command.to_string())
}

pub(crate) fn canonical_receipt_command_for(
    entry: &ClassifiedSeam,
    gap_state: &str,
    root: &str,
) -> Option<String> {
    if gap_state != "actionable" {
        return None;
    }
    // #20561: the receipt reads the seam from the head source alone, as the
    // repair start does (`repair_start_command_for`).
    if entry.seam.boundary_read_against_diff() {
        return None;
    }

    Some(agent_receipt_command(
        root,
        WORKFLOW_AGENT_VERIFY_ARTIFACT,
        entry.seam.id().as_str(),
        Some(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
    ))
}

fn recommended_test_record(test: &RecommendedTest) -> EvidenceRecordRecommendedTest {
    EvidenceRecordRecommendedTest {
        name: test.name.clone(),
        file: test.file.clone(),
        reason: test.reason.clone(),
    }
}

fn candidate_value_record(value: CandidateValue) -> EvidenceRecordCandidateValue {
    EvidenceRecordCandidateValue {
        value: value.value,
        reason: value.reason,
    }
}

fn assertion_shape_record(shape: AssertionShape) -> Option<EvidenceRecordAssertionShape> {
    Some(EvidenceRecordAssertionShape {
        kind: shape.kind()?.as_str().to_string(),
        example: shape.example()?.to_string(),
    })
}

fn related_test_record(
    test: &crate::analysis::test_grip_evidence::RelatedTestGrip,
    seam: &crate::analysis::seams::RepoSeam,
) -> EvidenceRecordRelatedTest {
    let semantics = oracle_semantics_record(&test.oracle_kind, &test.oracle_strength, seam);
    EvidenceRecordRelatedTest {
        name: test.test_name.clone(),
        file: display_path(&test.file),
        line: test.line,
        oracle_kind: test.oracle_kind.as_str().to_string(),
        oracle_strength: test.oracle_strength.as_str().to_string(),
        evidence_summary: test.evidence_summary.clone(),
        oracle_semantics: semantics,
        relation_reason: test.relation_reason.as_str().to_string(),
        relation_confidence: test.relation_confidence.as_str().to_string(),
    }
}

fn oracle_semantics_record(
    kind: &OracleKind,
    strength: &OracleStrength,
    seam: &crate::analysis::seams::RepoSeam,
) -> EvidenceRecordOracleSemantics {
    let semantics = oracle_semantics_for_seam(kind, strength, seam);
    EvidenceRecordOracleSemantics {
        observes: semantics.observes,
        missing: semantics.missing,
        upgrade_suggestion: semantics.upgrade_suggestion,
    }
}

pub(crate) fn static_limitations_for(
    entry: &ClassifiedSeam,
) -> Vec<EvidenceRecordStaticLimitation> {
    let mut limitations = Vec::new();
    if cross_language_oracle_visibility_unresolved(entry) {
        limitations.push(EvidenceRecordStaticLimitation {
            stage: "cross_language_oracle_visibility".to_string(),
            state: "unknown".to_string(),
            reason: "Rust seam is on a binding, FFI, or external-language surface, and RIPR cannot prove the external oracle path from Rust static evidence.".to_string(),
            category: CROSS_LANGUAGE_ORACLE_VISIBILITY_CATEGORY.to_string(),
            repair_route: CROSS_LANGUAGE_ORACLE_VISIBILITY_REPAIR_ROUTE.to_string(),
        });
    }
    if cross_language_test_target_unresolved(entry) {
        limitations.push(EvidenceRecordStaticLimitation {
            stage: "cross_language_test_target".to_string(),
            state: "unknown".to_string(),
            reason: "Rust seam is on a binding, FFI, or external-language surface without Rust-side test context, so RIPR cannot select a safe repair target."
                .to_string(),
            category: CROSS_LANGUAGE_TARGET_UNRESOLVED_CATEGORY.to_string(),
            repair_route: CROSS_LANGUAGE_TARGET_UNRESOLVED_REPAIR_ROUTE.to_string(),
        });
    }
    push_stage_limitation(&mut limitations, "reach", &entry.evidence.reach, entry);
    if !activation_follows_absent_reach(entry) {
        push_stage_limitation(
            &mut limitations,
            "activate",
            &entry.evidence.activate,
            entry,
        );
    }
    push_stage_limitation(
        &mut limitations,
        "propagate",
        &entry.evidence.propagate,
        entry,
    );
    push_stage_limitation(&mut limitations, "observe", &entry.evidence.observe, entry);
    push_stage_limitation(
        &mut limitations,
        "discriminate",
        &entry.evidence.discriminate,
        entry,
    );

    if matches!(entry.class, SeamGripClass::Opaque) {
        let reason =
            "seam is classified opaque; inspect static evidence before writing a focused test";
        let category =
            legacy_static_limitation_category("classification", "opaque", reason).as_str();
        limitations.push(EvidenceRecordStaticLimitation {
            stage: "classification".to_string(),
            state: "opaque".to_string(),
            reason: reason.to_string(),
            category: category.to_string(),
            repair_route: static_limitation_repair_route(category).to_string(),
        });
    }

    // A related test or an assertion template is not enough to produce a
    // repair packet. The producer-owned readiness result is the authority;
    // this layer only projects its missing facts.
    let route_readiness = repair_route_readiness(entry);
    if entry.class.is_headline_eligible()
        && !is_static_limited(entry)
        && route_readiness.state == RepairRouteState::StaticLimitation
    {
        let missing_target = route_readiness
            .missing_evidence
            .iter()
            .any(|evidence| evidence == "safe test target");
        let no_test_reaches_owner = missing_target && no_test_reaches_owner(entry);
        let value_family = matches!(
            entry.seam.kind(),
            SeamKind::PredicateBoundary
                | SeamKind::ErrorVariant
                | SeamKind::ReturnValue
                | SeamKind::FieldConstruction
                | SeamKind::MatchArm
        );
        limitations.push(EvidenceRecordStaticLimitation {
            stage: if missing_target {
                "repair_target"
            } else {
                "discriminate"
            }
            .to_string(),
            state: "unknown".to_string(),
            reason: if no_test_reaches_owner {
                format!(
                    "no existing test reaches `{}` (no static test path to the changed owner); the route authority does not propose a first-test target, so no repair route is available",
                    entry.seam.owner()
                )
            } else {
                // A prose reason, not a bare noun list: every consumer (the
                // card's `why_not_actionable`, the gate headline, the
                // evidence record) shows this text as-is (#4216 row 2 review).
                format!(
                    "the repair route is missing evidence: {}",
                    route_readiness.missing_evidence.join("; ")
                )
            },
            category: if no_test_reaches_owner {
                NO_TEST_REACHES_OWNER_CATEGORY.to_string()
            } else if missing_target {
                TEST_TARGET_PROVENANCE_CATEGORY.to_string()
            } else if value_family {
                MISSING_DISCRIMINATOR_EVIDENCE_CATEGORY.to_string()
            } else {
                REPAIR_ROUTE_EVIDENCE_CATEGORY.to_string()
            },
            repair_route: if missing_target {
                TEST_TARGET_PROVENANCE_REPAIR_ROUTE.to_string()
            } else if value_family {
                MISSING_DISCRIMINATOR_EVIDENCE_REPAIR_ROUTE.to_string()
            } else {
                REPAIR_ROUTE_EVIDENCE_REPAIR_ROUTE.to_string()
            },
        });
    }

    limitations
}

/// Static evidence names no related test and an explicit `reach: no` for
/// the changed owner. Unknown or opaque reach stays a static limitation.
fn no_test_reaches_owner(entry: &ClassifiedSeam) -> bool {
    entry.evidence.related_tests.is_empty() && entry.evidence.reach.state == StageState::No
}

#[cfg(test)]
fn has_safe_test_target(recommended: &RecommendedTest) -> bool {
    let target_is_typed = match recommended.target_kind {
        crate::output::agent_seam_packets::RecommendedTestTargetKind::ExistingTest => {
            recommended.symbol_id.is_some()
        }
        crate::output::agent_seam_packets::RecommendedTestTargetKind::NewInlineTestModule
        | crate::output::agent_seam_packets::RecommendedTestTargetKind::NewIntegrationTest => true,
        crate::output::agent_seam_packets::RecommendedTestTargetKind::Unresolved => false,
    };
    target_is_typed && !recommended.file.is_empty() && recommended.file != "not_applicable"
}

fn push_stage_limitation(
    limitations: &mut Vec<EvidenceRecordStaticLimitation>,
    stage: &str,
    evidence: &StageEvidence,
    entry: &ClassifiedSeam,
) {
    let framework_unresolved = stage == "discriminate"
        && entry
            .evidence
            .names_static_limit(StaticLimitKind::RustFrameworkOracleUnresolved);
    let panic_unresolved = stage == "discriminate"
        && entry
            .evidence
            .names_static_limit(StaticLimitKind::RustPanicOutcomeUnresolved);
    if matches!(evidence.state, StageState::Unknown | StageState::Opaque)
        || panic_unresolved
        || framework_unresolved
    {
        let state = evidence.state.as_str();
        // RIPR-SPEC-0236 example 23: a reach limitation that already names a
        // rust-macro-reach limit kind is opaque static evidence, not a
        // macro-generated *value*. The substring classifier still treats any
        // "macro" mention as `macro_generated_value` and would otherwise
        // steal this row. Honor the producer token only on the reach stage so
        // examples 21/22 (snapshot/mock/generated name inference) stay out.
        let category = if let Some(kind) = evidence.static_limit_kind {
            StageLimitationCategory::from_kind(stage, kind)
        } else if panic_unresolved {
            StageLimitationCategory::Typed(StaticLimitKind::RustPanicOutcomeUnresolved)
        } else if framework_unresolved {
            StageLimitationCategory::Typed(StaticLimitKind::RustFrameworkOracleUnresolved)
        } else if stage == "reach"
            && (entry.evidence.unresolved_reach_limit.is_some()
                || rust_macro_reach_limitation_reason(&evidence.summary))
        {
            StageLimitationCategory::Untyped(UntypedStageLimitation::OpaqueStaticEvidence)
        } else {
            let base_category = legacy_static_limitation_category(stage, state, &evidence.summary);
            static_limitation_category_for_entry(base_category, entry)
        }
        .as_str();
        limitations.push(EvidenceRecordStaticLimitation {
            stage: stage.to_string(),
            state: state.to_string(),
            reason: evidence.summary.clone(),
            category: category.to_string(),
            repair_route: static_limitation_repair_route_for_entry(category, entry).to_string(),
        });
    }
}

/// True when the reach producer already named a rust-macro-reach limit kind.
/// Matches the typed `StaticLimitKind` tokens, not every "macro" substring.
fn rust_macro_reach_limitation_reason(reason: &str) -> bool {
    let reason = reason.to_ascii_lowercase();
    reason.contains(StaticLimitKind::RustMacroReachUnresolved.as_str())
        || reason.contains(StaticLimitKind::RustMacroWrappedTestCallUnresolved.as_str())
}

/// Category of a stage static limitation (#14965).
///
/// The emitted set is closed by construction: a category is either a typed
/// [`StaticLimitKind`] token or one of the [`UntypedStageLimitation`] variants, so a new
/// category cannot appear without a variant in one of the two vocabularies.
/// `untyped_stage_limitations_do_not_shadow_typed_kinds` keeps the untyped
/// wire tokens disjoint from every typed token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StageLimitationCategory {
    Typed(StaticLimitKind),
    Untyped(UntypedStageLimitation),
}

impl StageLimitationCategory {
    /// The stage record predates several finding tokens and retains its wire vocabulary.
    fn from_kind(stage: &str, kind: StaticLimitKind) -> Self {
        use UntypedStageLimitation as U;
        match kind {
            StaticLimitKind::MockedModule => Self::Untyped(U::UnsupportedMockShape),
            StaticLimitKind::Metaprogramming => Self::Untyped(U::MacroGeneratedValue),
            StaticLimitKind::OpaqueCustomAssertionHelper => Self::Untyped(U::OpaqueHelperCall),
            StaticLimitKind::RustMacroReachUnresolved
            | StaticLimitKind::RustMacroWrappedTestCallUnresolved
                if stage == "reach" =>
            {
                Self::Untyped(U::OpaqueStaticEvidence)
            }
            _ => Self::Typed(kind),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Typed(kind) => kind.as_str(),
            Self::Untyped(category) => category.as_str(),
        }
    }
}

/// Renderer categories that no producer names with a typed
/// [`StaticLimitKind`] yet. Most are still read from the stage summary
/// prose; replacing each with a typed producer is the end state #14965
/// names. Their wire tokens are pinned by the evidence-audit maps and the
/// fixture corpora, so a variant keeps its token even where a typed kind
/// covers similar ground (`unsupported_mock_shape` is not `mocked_module`).
/// Declares the enum, its `ALL` list and its wire tokens from one table, so a
/// variant cannot exist without appearing in `ALL` and in the guard tests that
/// walk it.
macro_rules! untyped_stage_limitations {
    ($($variant:ident => $token:literal,)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum UntypedStageLimitation {
            $($variant,)+
        }

        impl UntypedStageLimitation {
            #[cfg(test)]
            const ALL: &'static [UntypedStageLimitation] = &[$(Self::$variant,)+];

            fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $token,)+
                }
            }
        }
    };
}

untyped_stage_limitations! {
    ConstructorFieldOwnerAmbiguous => "constructor_field_owner_ambiguous",
    FieldAssignmentValueUnresolved => "field_assignment_value_unresolved",
    CrossFileConstantUnresolved => "cross_file_constant_unresolved",
    MacroGeneratedValue => "macro_generated_value",
    OpaqueHelperCall => "opaque_helper_call",
    UnsupportedMockShape => "unsupported_mock_shape",
    SnapshotFieldUnknown => "snapshot_field_unknown",
    SideEffectSinkUnknown => "side_effect_sink_unknown",
    ActivationOwnerCallAbsent => "activation_owner_call_absent",
    ActivationOwnerCallAbsentCallPresenceTargetAffinity => "activation_owner_call_absent_call_presence_target_affinity",
    ActivationOwnerCallAbsentAssertionTargetAffinity => "activation_owner_call_absent_assertion_target_affinity",
    ActivationOwnerCallAbsentAffinityOnly => "activation_owner_call_absent_affinity_only",
    ActivationOwnerCallAbsentSameFileOnly => "activation_owner_call_absent_same_file_only",
    ActivationOwnerCallUnresolved => "activation_owner_call_unresolved",
    ActivationValueUnresolved => "activation_value_unresolved",
    OpaqueStaticEvidence => "opaque_static_evidence",
    ReachabilityStaticUnknown => "reachability_static_unknown",
    ActivationStaticUnknown => "activation_static_unknown",
    PropagationStaticUnknown => "propagation_static_unknown",
    ObservationStaticUnknown => "observation_static_unknown",
    DiscriminationStaticUnknown => "discrimination_static_unknown",
    Unclassified => "static_limitation_unclassified",
}

fn legacy_static_limitation_category(
    stage: &str,
    state: &str,
    reason: &str,
) -> StageLimitationCategory {
    use UntypedStageLimitation as U;
    let reason = reason.to_ascii_lowercase();
    let untyped = if reason.contains(StaticLimitKind::RustCallFactBudget.as_str()) {
        // #8600: the producer named the typed call-fact budget limit; the
        // substring classifier below must not rename it from its prose.
        return StageLimitationCategory::Typed(StaticLimitKind::RustCallFactBudget);
    } else if reason.contains(StaticLimitKind::ActivationBoundaryInputUnresolved.as_str()) {
        // #14951: the activate-stage producer names the typed boundary-input
        // limit; its sub-case (iterator / closure / local or computed) stays
        // in the repair route, not in this category.
        return StageLimitationCategory::Typed(StaticLimitKind::ActivationBoundaryInputUnresolved);
    } else if reason.contains("constructor_field_owner_ambiguous") {
        U::ConstructorFieldOwnerAmbiguous
    } else if reason.contains("field assignment value is unresolved") {
        U::FieldAssignmentValueUnresolved
    } else if reason.contains("cross-file")
        || reason.contains("cross file")
        || reason.contains("unresolved constant")
        || reason.contains("constant boundary")
    {
        U::CrossFileConstantUnresolved
    } else if reason.contains("macro") || reason.contains("generated") {
        U::MacroGeneratedValue
    } else if reason.contains("opaque helper") || reason.contains("opaque fixture") {
        U::OpaqueHelperCall
    } else if reason.contains("dynamic dispatch") || reason.contains("opaque dispatch") {
        // The typed kind already owns this token (#14965).
        return StageLimitationCategory::Typed(StaticLimitKind::DynamicDispatch);
    } else if reason.contains("mock") {
        U::UnsupportedMockShape
    } else if reason.contains("snapshot") {
        U::SnapshotFieldUnknown
    } else if reason.contains("side effect")
        || reason.contains("side-effect")
        || reason.contains("effect sink")
    {
        U::SideEffectSinkUnknown
    } else if reason.contains("no direct owner call observed for value-insensitive seam") {
        U::ActivationOwnerCallAbsent
    } else if reason.contains("owner call") {
        U::ActivationOwnerCallUnresolved
    } else if reason.contains("no concrete activation values observed")
        || reason.contains("no literal activation values")
    {
        U::ActivationValueUnresolved
    } else if stage == "classification" || state == "opaque" {
        U::OpaqueStaticEvidence
    } else {
        match stage {
            "reach" => U::ReachabilityStaticUnknown,
            "activate" => U::ActivationStaticUnknown,
            "propagate" => U::PropagationStaticUnknown,
            "observe" => U::ObservationStaticUnknown,
            "discriminate" => U::DiscriminationStaticUnknown,
            _ => U::Unclassified,
        }
    };
    StageLimitationCategory::Untyped(untyped)
}

fn static_limitation_repair_route(category: &str) -> &'static str {
    match category {
        MISSING_DISCRIMINATOR_EVIDENCE_CATEGORY => MISSING_DISCRIMINATOR_EVIDENCE_REPAIR_ROUTE,
        REPAIR_ROUTE_EVIDENCE_CATEGORY => REPAIR_ROUTE_EVIDENCE_REPAIR_ROUTE,
        TEST_TARGET_PROVENANCE_CATEGORY => TEST_TARGET_PROVENANCE_REPAIR_ROUTE,
        "activation_owner_call_absent" => "analysis/owner-call-absence-triage",
        "activation_owner_call_absent_call_presence_target_affinity" => {
            "analysis/call-presence-target-affinity-owner-call-tracing"
        }
        "activation_owner_call_absent_assertion_target_affinity" => {
            "analysis/assertion-target-affinity-owner-call-tracing"
        }
        "activation_owner_call_absent_affinity_only" => {
            "analysis/related-test-affinity-owner-call-tracing"
        }
        "activation_owner_call_absent_same_file_only" => "analysis/same-file-owner-call-tracing",
        "activation_owner_call_unresolved" => "analysis/related-test-ranking-audit-fixes",
        "constructor_field_owner_ambiguous" => "analysis/constructor-field-observation",
        "activation_boundary_input_unresolved" => {
            "analysis/local-computed-boundary-operand-resolution"
        }
        "activation_value_unresolved" => "analysis/value-resolution-audit-fixes",
        "field_assignment_value_unresolved" => "analysis/field-assignment-value-resolution",
        "cross_file_constant_unresolved" => "analysis/cross-file-constant-resolution",
        "macro_generated_value" => "analysis/macro-generated-value-fixtures",
        "opaque_helper_call" => "analysis/oracle-semantics-audit-fixes",
        "rust_panic_outcome_unresolved" => "analysis/oracle-semantics-audit-fixes",
        "rust_framework_oracle_unresolved" => "analysis/oracle-semantics-audit-fixes",
        "dynamic_dispatch" => "calibration/runtime-fixtures-v3",
        "unsupported_mock_shape" => "analysis/oracle-semantics-audit-fixes",
        "snapshot_field_unknown" => "analysis/oracle-semantics-audit-fixes",
        "side_effect_sink_unknown" => "analysis/oracle-semantics-audit-fixes",
        "opaque_static_evidence" => "analysis/static-limitation-taxonomy",
        "reachability_static_unknown" => "analysis/related-test-ranking-audit-fixes",
        "activation_static_unknown" => "analysis/static-limitation-taxonomy",
        "propagation_static_unknown" => "analysis/static-limitation-taxonomy",
        "observation_static_unknown" => "analysis/oracle-semantics-audit-fixes",
        "discrimination_static_unknown" => "analysis/oracle-semantics-audit-fixes",
        "static_limitation_unclassified" => "analysis/static-limitation-taxonomy",
        _ => "analysis/static-limitation-taxonomy",
    }
}

fn static_limitation_category_for_entry(
    category: StageLimitationCategory,
    entry: &ClassifiedSeam,
) -> StageLimitationCategory {
    use UntypedStageLimitation as U;
    if category != StageLimitationCategory::Untyped(U::ActivationOwnerCallAbsent) {
        return category;
    }
    StageLimitationCategory::Untyped(
        if owner_call_absence_has_call_presence_target_affinity(entry) {
            U::ActivationOwnerCallAbsentCallPresenceTargetAffinity
        } else if owner_call_absence_has_assertion_target_affinity(entry) {
            U::ActivationOwnerCallAbsentAssertionTargetAffinity
        } else if owner_call_absence_is_same_file_primary(entry) {
            U::ActivationOwnerCallAbsentSameFileOnly
        } else if owner_call_absence_is_affinity_only(entry) {
            U::ActivationOwnerCallAbsentAffinityOnly
        } else {
            U::ActivationOwnerCallAbsent
        },
    )
}

fn static_limitation_repair_route_for_entry(
    category: &str,
    entry: &ClassifiedSeam,
) -> &'static str {
    if category == "activation_owner_call_absent_same_file_only"
        && owner_call_absence_same_file_call_presence_is_method_chain(entry)
    {
        "analysis/same-file-receiver-method-owner-call-tracing"
    } else if category == "activation_owner_call_absent_assertion_target_affinity"
        && owner_call_absence_assertion_target_is_return_value(entry)
    {
        "analysis/assertion-target-return-value-owner-call-tracing"
    } else if matches!(
        category,
        "activation_owner_call_absent_call_presence_target_affinity"
            | "activation_owner_call_absent_assertion_target_affinity"
            | "activation_owner_call_absent_affinity_only"
            | "activation_owner_call_absent_same_file_only"
    ) {
        static_limitation_repair_route(category)
    } else if category == "activation_owner_call_absent"
        && owner_call_absence_has_call_presence_target_affinity(entry)
    {
        "analysis/call-presence-target-affinity-owner-call-tracing"
    } else if category == "activation_owner_call_absent"
        && owner_call_absence_has_assertion_target_affinity(entry)
    {
        "analysis/assertion-target-affinity-owner-call-tracing"
    } else if category == "activation_owner_call_absent"
        && owner_call_absence_is_affinity_only(entry)
    {
        "analysis/related-test-affinity-owner-call-tracing"
    } else if category == "activation_boundary_input_unresolved"
        && boundary_input_limitation_is_iterator_derived(entry)
    {
        "analysis/iterator-boundary-operand-resolution"
    } else if category == "activation_boundary_input_unresolved"
        && boundary_input_limitation_is_closure_derived(entry)
    {
        "analysis/closure-boundary-operand-resolution"
    } else if category == "activation_boundary_input_unresolved"
        && boundary_input_limitation_has_member_operand(entry)
    {
        "analysis/local-member-boundary-operand-resolution"
    } else {
        static_limitation_repair_route(category)
    }
}

fn owner_call_absence_has_call_presence_target_affinity(entry: &ClassifiedSeam) -> bool {
    entry.seam.kind() == SeamKind::CallPresence
        && owner_call_absence_has_assertion_target_affinity(entry)
}

fn owner_call_absence_has_assertion_target_affinity(entry: &ClassifiedSeam) -> bool {
    entry
        .evidence
        .related_tests
        .iter()
        .any(|test| test.relation_reason == RelationReason::AssertionTargetAffinity)
}

fn owner_call_absence_assertion_target_is_return_value(entry: &ClassifiedSeam) -> bool {
    entry.seam.kind() == SeamKind::ReturnValue
        && owner_call_absence_has_assertion_target_affinity(entry)
}

fn owner_call_absence_is_affinity_only(entry: &ClassifiedSeam) -> bool {
    !entry.evidence.related_tests.is_empty()
        && entry.evidence.related_tests.iter().all(|test| {
            !matches!(
                test.relation_reason,
                RelationReason::DirectOwnerCall | RelationReason::HelperOwnerCall
            )
        })
}

fn owner_call_absence_is_same_file_primary(entry: &ClassifiedSeam) -> bool {
    !entry.evidence.related_tests.is_empty()
        && !entry.evidence.related_tests.iter().any(|test| {
            matches!(
                test.relation_reason,
                RelationReason::DirectOwnerCall
                    | RelationReason::HelperOwnerCall
                    | RelationReason::AssertionTargetAffinity
            )
        })
        && entry
            .evidence
            .related_tests
            .first()
            .is_some_and(|test| test.relation_reason == RelationReason::SameTestFile)
}

fn owner_call_absence_same_file_call_presence_is_method_chain(entry: &ClassifiedSeam) -> bool {
    entry.seam.kind() == SeamKind::CallPresence
        && call_presence_expression_is_method_chain(entry.seam.expression())
}

fn call_presence_expression_is_method_chain(expression: &str) -> bool {
    let Some(dot_index) = expression.find('.') else {
        return false;
    };
    let Some(paren_index) = expression.find('(') else {
        return false;
    };
    dot_index < paren_index
}

fn stage_json(stage: &EvidenceRecordStage) -> Value {
    json!({
        "state": stage.state.as_str(),
        "confidence": stage.confidence.as_str(),
        "summary": stage.summary.as_str(),
    })
}

fn boundary_input_limitation_is_iterator_derived(entry: &ClassifiedSeam) -> bool {
    let reason = entry.evidence.activate.summary.to_ascii_lowercase();
    reason.contains("boundary activation operand") && reason.contains("iterator-derived")
}

fn boundary_input_limitation_is_closure_derived(entry: &ClassifiedSeam) -> bool {
    let reason = entry.evidence.activate.summary.to_ascii_lowercase();
    reason.contains("boundary activation operand") && reason.contains("closure-derived")
}

fn boundary_input_limitation_has_member_operand(entry: &ClassifiedSeam) -> bool {
    entry
        .seam
        .expression()
        .split_whitespace()
        .any(token_has_member_access)
}

fn token_has_member_access(token: &str) -> bool {
    let token = token.trim();
    let token = if token.starts_with('(') && token.ends_with(')') {
        let inner = &token[1..token.len().saturating_sub(1)];
        if inner.contains('(') || inner.contains(')') {
            return false;
        }
        inner
    } else if token.contains('(') || token.contains(')') {
        return false;
    } else {
        token
    };
    let token =
        token.trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_' && ch != '.');
    let mut parts = token.split('.');
    let Some(first) = parts.next() else {
        return false;
    };
    if !is_member_operand_part(first) {
        return false;
    }
    let mut member_count = 0usize;
    for part in parts {
        if !is_member_operand_part(part) {
            return false;
        }
        member_count += 1;
    }
    member_count > 0
}

fn is_member_operand_part(part: &str) -> bool {
    let mut chars = part.chars();
    chars
        .next()
        .is_some_and(|ch| ch == '_' || ch.is_ascii_alphabetic())
        && chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

fn observed_value_json(value: &EvidenceRecordObservedValue) -> Value {
    json!({
        "value": value.value.as_str(),
        "line": value.line,
        "text": value.text.as_str(),
        "context": value.context.as_str(),
    })
}

fn missing_discriminator_json(missing: &EvidenceRecordMissingDiscriminator) -> Value {
    let mut value = json!({
        "value": missing.value.as_str(),
        "reason": missing.reason.as_str(),
        "flow_sink": missing.flow_sink.as_ref().map(flow_sink_json),
    });
    if let Some(drafted) = missing.drafted_boundary.as_ref() {
        value["drafted_boundary"] = drafted_boundary_json(drafted);
    }
    value
}

fn drafted_boundary_json(drafted: &crate::domain::DraftedBoundaryAssertion) -> Value {
    let mut value = json!({
        "arguments": drafted.arguments,
    });
    if let Some(expected) = drafted.expected.as_ref() {
        value["expected"] = json!(expected);
    }
    value
}

fn flow_sink_json(sink: &EvidenceRecordFlowSink) -> Value {
    json!({
        "kind": sink.kind.as_str(),
        "text": sink.text.as_str(),
        "line": sink.line,
        "owner": sink.owner.as_deref(),
    })
}

fn raw_finding_json(finding: &EvidenceRecordRawFinding) -> Value {
    json!({
        // This typed evidence record is produced from the Rust classified
        // inventory. Its raw language authority survives the existing xtask
        // packet projection; consumers must not infer it from paths or IDs.
        "language": "rust",
        "language_status": "stable",
        "file": finding.file.as_str(),
        "line": finding.line,
        "kind": finding.kind.as_str(),
        "expression": finding.expression.as_str(),
        "probe_kind": finding.probe_kind.as_str(),
        "source_id": finding.source_id.as_str(),
        "evidence_record_ref": finding.evidence_record_ref.as_str(),
    })
}

fn canonical_item_json(item: &EvidenceRecordCanonicalItem) -> Value {
    json!({
        "canonical_gap_id": item.canonical_gap_id.as_deref(),
        "raw_group_size": item.raw_group_size,
        "canonical_item_kind": item.canonical_item_kind.as_str(),
        "evidence_class": item.evidence_class.as_str(),
        "gap_state": item.gap_state.as_str(),
        "actionability": item.actionability.as_str(),
        "group_reason": item.group_reason.as_deref(),
        "primary_anchor": item
            .primary_anchor
            .as_ref()
            .map_or(Value::Null, primary_anchor_json),
        "raw_spans": item
            .raw_spans
            .iter()
            .map(raw_span_json)
            .collect::<Vec<_>>(),
        "static_limitations": item
            .static_limitations
            .iter()
            .map(static_limitation_json)
            .collect::<Vec<_>>(),
        "why": item.why.as_str(),
        "recommended_repair": item.recommended_repair.as_str(),
        "repair_route": item
            .repair_route
            .as_ref()
            .map_or(Value::Null, canonical_repair_route_json),
        "related_test": item
            .related_test
            .as_ref()
            .map_or(Value::Null, alignment_related_test_json),
        "verify_command": item.verify_command.as_deref(),
        "receipt_command": item.receipt_command.as_deref(),
        "repair_command": item.repair_command.as_deref(),
        "command_specs": {
            "verify": item.verify_command_spec.as_ref(),
            "receipt": item.receipt_command_spec.as_ref(),
        },
        "confidence": {
            "basis": item.confidence.basis.as_str(),
            "notes": item
                .confidence
                .notes
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        },
    })
}

fn primary_anchor_json(anchor: &EvidenceRecordPrimaryAnchor) -> Value {
    json!({
        "file": anchor.file.as_str(),
        "line": anchor.line,
        "kind": anchor.kind.as_str(),
        "source_id": anchor.source_id.as_str(),
        "reason": anchor.reason.as_str(),
    })
}

fn raw_span_json(span: &EvidenceRecordRawSpan) -> Value {
    json!({
        "file": span.file.as_str(),
        "start_line": span.start_line,
        "end_line": span.end_line,
        "kind": span.kind.as_str(),
        "source_id": span.source_id.as_str(),
    })
}

fn canonical_repair_route_json(route: &EvidenceRecordCanonicalRepairRoute) -> Value {
    json!({
        "repair_kind": route.repair_kind.as_str(),
        "target_test_type": route.target_test_type.as_str(),
        "suggested_assertion": route.suggested_assertion.as_str(),
    })
}

fn alignment_related_test_json(test: &EvidenceRecordAlignmentRelatedTest) -> Value {
    json!({
        "name": test.name.as_str(),
        "file": test.file.as_str(),
        "line": test.line,
        "reason": test.reason.as_str(),
    })
}

fn related_test_json(test: &EvidenceRecordRelatedTest) -> Value {
    json!({
        "name": test.name.as_str(),
        "file": test.file.as_str(),
        "line": test.line,
        "oracle_kind": test.oracle_kind.as_str(),
        "oracle_strength": test.oracle_strength.as_str(),
        "evidence_summary": test.evidence_summary.as_str(),
        "oracle_semantics": oracle_semantics_json(&test.oracle_semantics),
        "relation_reason": test.relation_reason.as_str(),
        "relation_confidence": test.relation_confidence.as_str(),
    })
}

fn oracle_semantics_json(semantics: &EvidenceRecordOracleSemantics) -> Value {
    json!({
        "observes": semantics.observes.as_str(),
        "missing": semantics.missing.as_str(),
        "upgrade_suggestion": semantics.upgrade_suggestion.as_deref(),
    })
}

fn recommendation_json(recommendation: &EvidenceRecordRecommendation) -> Value {
    json!({
        "action": recommendation.action.as_str(),
        "reason": recommendation.reason.as_str(),
        "recommended_test": recommendation
            .recommended_test
            .as_ref()
            .map(recommended_test_json),
        "nearest_test_to_imitate": recommendation
            .nearest_test_to_imitate
            .as_ref()
            .map(related_test_json),
        "candidate_values": recommendation
            .candidate_values
            .iter()
            .map(candidate_value_json)
            .collect::<Vec<_>>(),
        "assertion_shape": recommendation
            .assertion_shape
            .as_ref()
            .map(assertion_shape_json),
        "verify_command": recommendation.verify_command.as_deref(),
    })
}

fn recommended_test_json(test: &EvidenceRecordRecommendedTest) -> Value {
    json!({
        "name": test.name.as_str(),
        "file": test.file.as_str(),
        "reason": test.reason.as_str(),
    })
}

fn candidate_value_json(value: &EvidenceRecordCandidateValue) -> Value {
    json!({
        "value": value.value.as_str(),
        "reason": value.reason.as_str(),
    })
}

fn assertion_shape_json(shape: &EvidenceRecordAssertionShape) -> Value {
    json!({
        "kind": shape.kind.as_str(),
        "example": shape.example.as_str(),
    })
}

fn actionability_json(actionability: &EvidenceRecordActionability) -> Value {
    json!({
        "class": actionability.class.as_str(),
        "reason": actionability.reason.as_str(),
        "has_concrete_guidance": actionability.has_concrete_guidance,
        "signals": {
            "missing_discriminator": actionability.signals.missing_discriminator,
            "candidate_value": actionability.signals.candidate_value,
            "assertion_shape": actionability.signals.assertion_shape,
            "related_test": actionability.signals.related_test,
            "recommended_test_target": actionability.signals.recommended_test_target,
            "verification_command": actionability.signals.verification_command,
        },
    })
}

fn static_limitation_json(limitation: &EvidenceRecordStaticLimitation) -> Value {
    json!({
        "stage": limitation.stage.as_str(),
        "state": limitation.state.as_str(),
        "reason": limitation.reason.as_str(),
        "category": limitation.category.as_str(),
        "repair_route": limitation.repair_route.as_str(),
    })
}

fn presentation_text_json(presentation_text: &EvidenceRecordPresentationText) -> Value {
    json!({
        "visibility": presentation_text.visibility.as_str(),
        "observer": presentation_text.observer.as_str(),
        "actionability": presentation_text.actionability.as_str(),
        "source_kind": presentation_text.source_kind.as_str(),
        "canonical_group_reason": presentation_text.canonical_group_reason.as_deref(),
        "recommended_observer": presentation_text.recommended_observer.as_str(),
    })
}

#[cfg(test)]
mod tests;
