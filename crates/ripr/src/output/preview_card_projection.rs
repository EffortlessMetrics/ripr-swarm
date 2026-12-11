use serde_json::{Value, json};

pub(crate) const PREVIEW_VERIFY_STATUS: &str = "preview_fact_only_not_delegated";
pub(crate) const PREVIEW_RECEIPT_STATUS: &str = "preview_available_not_delegated";

/// Language-neutral advisory preview-card rendering projection. A language
/// adapter constructs this from its shared `GapRecord` projection; renderers
/// consume this view and never rebuild repair semantics themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreviewCardProjection {
    pub(crate) card_version: String,
    pub(crate) source: String,
    pub(crate) language: String,
    pub(crate) language_status: String,
    pub(crate) authority_boundary: String,
    pub(crate) surface_scope: String,
    pub(crate) public_projection_ready: bool,
    pub(crate) public_repair_packet: bool,
    pub(crate) repair_packet_ready: bool,
    pub(crate) agent_packet_ready: bool,
    pub(crate) gate_candidate: bool,
    pub(crate) badge_candidate: bool,
    pub(crate) baseline_candidate: bool,
    pub(crate) ripr_zero_candidate: bool,
    pub(crate) ripr_plus_candidate: bool,
    pub(crate) packet_id: String,
    pub(crate) canonical_gap_id: String,
    pub(crate) gap_state: String,
    pub(crate) changed_owner: String,
    pub(crate) evidence_class: String,
    pub(crate) repair_route: String,
    pub(crate) current_test_evidence: String,
    pub(crate) missing_discriminator: String,
    pub(crate) target_test_shape: String,
    pub(crate) suggested_test_location: String,
    pub(crate) suggested_assertion: String,
    pub(crate) verify_command: String,
    pub(crate) confidence: String,
    pub(crate) raw_evidence_refs: Vec<PreviewCardRawEvidenceRef>,
    pub(crate) stop_if: Vec<String>,
    pub(crate) must_not_change: Vec<String>,
    pub(crate) limits: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreviewCardRawEvidenceRef {
    pub(crate) raw: String,
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) kind: String,
    pub(crate) source_id: String,
    pub(crate) owner: String,
    pub(crate) leg: String,
    pub(crate) sample: Option<String>,
}

pub(crate) fn preview_card_projection_json_value(card: &PreviewCardProjection) -> Value {
    json!({
        "card_version": card.card_version.as_str(),
        "source": card.source.as_str(),
        "language": card.language.as_str(),
        "language_status": card.language_status.as_str(),
        "authority_boundary": card.authority_boundary.as_str(),
        "surface_scope": card.surface_scope.as_str(),
        "public_projection_ready": card.public_projection_ready,
        "public_repair_packet": card.public_repair_packet,
        "repair_packet_ready": card.repair_packet_ready,
        "agent_packet_ready": card.agent_packet_ready,
        "gate_candidate": card.gate_candidate,
        "badge_candidate": card.badge_candidate,
        "baseline_candidate": card.baseline_candidate,
        "ripr_zero_candidate": card.ripr_zero_candidate,
        "ripr_plus_candidate": card.ripr_plus_candidate,
        "packet_id": card.packet_id.as_str(),
        "canonical_gap_id": card.canonical_gap_id.as_str(),
        "gap_state": card.gap_state.as_str(),
        "changed_owner": card.changed_owner.as_str(),
        "evidence_class": card.evidence_class.as_str(),
        "repair_route": card.repair_route.as_str(),
        "current_test_evidence": card.current_test_evidence.as_str(),
        "missing_discriminator": card.missing_discriminator.as_str(),
        "target_test_shape": card.target_test_shape.as_str(),
        "suggested_test_location": card.suggested_test_location.as_str(),
        "suggested_assertion": card.suggested_assertion.as_str(),
        "verify": {
            "command": card.verify_command.as_str(),
            "status": PREVIEW_VERIFY_STATUS,
        },
        "receipt": {
            "command": Value::Null,
            "status": PREVIEW_RECEIPT_STATUS,
            "guidance": "receipt evidence is required internally, but public Perl preview surfaces do not delegate receipt commands yet",
        },
        "confidence": card.confidence.as_str(),
        "raw_evidence_refs": card.raw_evidence_refs.iter().map(raw_ref_json).collect::<Vec<_>>(),
        "stop_if": &card.stop_if,
        "must_not_change": &card.must_not_change,
        "limits": &card.limits,
    })
}

fn raw_ref_json(reference: &PreviewCardRawEvidenceRef) -> Value {
    json!({
        "raw": reference.raw.as_str(),
        "file": reference.file.as_str(),
        "line": reference.line,
        "kind": reference.kind.as_str(),
        "source_id": reference.source_id.as_str(),
        "owner": reference.owner.as_str(),
        "leg": reference.leg.as_str(),
        "sample": reference.sample.as_deref(),
    })
}
