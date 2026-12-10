use crate::domain::{
    ExposureClass, Finding, LanguageId, LanguageStatus, OracleStrength, RelatedTest,
    perl_suggested_related_test,
};
use serde_json::{Value, json};

const AUTHORITY_BOUNDARY: &str = "preview_advisory_only";
const SURFACE_SCOPE: &str = "check_json_human_sarif_github_gap_ledger_markdown";
/// Status is constant because Perl is at preview tier and cannot delegate
/// verify/receipt routes. These names make the "preview, not ready" contract
/// explicit rather than implying the status is context-dependent (#2645).
const VERIFY_STATUS: &str = "preview_fact_only_not_delegated";
const RECEIPT_STATUS: &str = "preview_available_not_delegated";

/// The readiness flags a Perl preview card is allowed to carry (Campaign 31
/// item 6 formal scope-down). This bespoke card path predates ADR 0019 and
/// violates its §83-86 rule ("no bespoke packet renderer / no language-local
/// `repair_packet_ready` boolean"). It remains wired into production output
/// (`github.rs`, `human/sections.rs`, `gap_decision_ledger.rs`,
/// `json/report.rs`, `sarif.rs`) ONLY because the shared path
/// (`perl_gap_record_for` → `validate_agent_gap_record_packet` → shared
/// renderers) returns `None` for real Perl findings until perl-lsp-swarm Phase
/// B lands the `gap_state:` evidence. Deleting it now would silence Perl
/// advisory output until Phase B; instead, this function hard-pins every
/// authority-ready flag to `false` and the regression test
/// `perl_preview_card_advisory_only_readiness_never_flips_authority` proves no
/// edit can flip one on without failing the test.
///
/// Full decommissioning (delete this card + route through the shared
/// validator) is slated for the post-Phase-B PR (see the ADR-0019 comments at
/// each call site + `perl_gap_record_projection.rs`). Until then, this is a
/// formally-scoped, test-guarded dormant cardinal-sin: it can only ever
/// produce markdown-advisory output, never an agent packet / PR comment / gate
/// / badge / RIPR Zero authority.
fn advisory_only_readiness() -> (bool, bool, bool, bool, bool, bool, bool) {
    // public_projection_ready, public_repair_packet, repair_packet_ready,
    // agent_packet_ready, gate_candidate, badge_candidate, ripr_zero_candidate
    // — every authority surface is FALSE by construction except
    // public_projection_ready (the advisory projection itself is allowed).
    (true, false, false, false, false, false, false)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PerlPreviewCard {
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
    pub(crate) ripr_zero_candidate: bool,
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
    pub(crate) raw_evidence_refs: Vec<PerlRawEvidenceRef>,
    pub(crate) stop_if: Vec<String>,
    pub(crate) must_not_change: Vec<String>,
    pub(crate) limits: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PerlRawEvidenceRef {
    pub(crate) raw: String,
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) kind: String,
    pub(crate) source_id: String,
    pub(crate) owner: String,
    pub(crate) leg: String,
    pub(crate) sample: Option<String>,
}

pub(crate) fn perl_preview_card(finding: &Finding) -> Option<PerlPreviewCard> {
    if finding.language != Some(LanguageId::Perl)
        || finding.language_status != Some(LanguageStatus::Preview)
        || finding.class != ExposureClass::WeaklyExposed
        || has_dynamic_or_partial_boundary(finding)
    {
        return None;
    }

    let gap = finding.canonical_gap.as_ref()?;
    let repair_route = evidence_value(finding, "perl_repair_kind: ")?;
    let target_test_shape = evidence_value(finding, "perl_target_test_shape: ")?;
    let related_test = perl_suggested_related_test(finding)?;
    let suggested_test_location = format!(
        "{}::{}",
        crate::output::path::display_path(&related_test.file),
        related_test.name
    );
    let suggested_assertion = evidence_value(finding, "perl_suggested_assertion: ")?;
    let verify_command = evidence_value(finding, "perl_verify_command: ")?;
    let _receipt_command = evidence_value(finding, "perl_receipt_command: ")?;
    let stop_if = evidence_values(finding, "perl_stop_if: ");
    let must_not_change = evidence_values(finding, "perl_must_not_change: ");
    let raw_evidence_refs = raw_evidence_refs(finding)?;

    if stop_if.is_empty() || must_not_change.is_empty() {
        return None;
    }

    let missing_discriminator = finding
        .activation
        .missing_discriminators
        .first()
        .map(|missing| missing.value.clone())
        .or_else(|| evidence_value(finding, "perl_missing_discriminator: ").map(str::to_string))?;
    let packet_id = evidence_value(finding, "perl_packet_id: ")
        .map(str::to_string)
        .unwrap_or_else(|| format!("perl-preview:{}", gap.id));
    let confidence = evidence_value(finding, "perl_confidence: ")
        .unwrap_or("medium")
        .to_string();
    let current_test_evidence = evidence_value(finding, "perl_current_test_evidence: ")
        .map(str::to_string)
        .or_else(|| {
            (related_test.oracle_strength != OracleStrength::None)
                .then(|| current_test_evidence(related_test))
        })?;

    let (
        public_projection_ready,
        public_repair_packet,
        repair_packet_ready,
        agent_packet_ready,
        gate_candidate,
        badge_candidate,
        ripr_zero_candidate,
    ) = advisory_only_readiness();

    Some(PerlPreviewCard {
        card_version: "perl_preview_card.v1".to_string(),
        source: "check_perl_preview".to_string(),
        language: "perl".to_string(),
        language_status: "preview".to_string(),
        authority_boundary: AUTHORITY_BOUNDARY.to_string(),
        surface_scope: SURFACE_SCOPE.to_string(),
        public_projection_ready,
        public_repair_packet,
        repair_packet_ready,
        agent_packet_ready,
        gate_candidate,
        badge_candidate,
        ripr_zero_candidate,
        packet_id,
        canonical_gap_id: gap.id.clone(),
        gap_state: "actionable".to_string(),
        changed_owner: gap.owner.clone(),
        evidence_class: finding.class.as_str().to_string(),
        repair_route: repair_route.to_string(),
        current_test_evidence,
        missing_discriminator,
        target_test_shape: target_test_shape.to_string(),
        suggested_test_location,
        suggested_assertion: suggested_assertion.to_string(),
        verify_command: verify_command.to_string(),
        confidence,
        raw_evidence_refs,
        stop_if,
        must_not_change,
        limits: limits(),
    })
}

pub(crate) fn perl_preview_card_json_value(card: &PerlPreviewCard) -> Value {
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
        "ripr_zero_candidate": card.ripr_zero_candidate,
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
            "status": VERIFY_STATUS,
        },
        "receipt": {
            "command": Value::Null,
            "status": RECEIPT_STATUS,
            "guidance": "receipt evidence is required internally, but public Perl preview surfaces do not delegate receipt commands yet",
        },
        "confidence": card.confidence.as_str(),
        "raw_evidence_refs": card.raw_evidence_refs.iter().map(raw_ref_json).collect::<Vec<_>>(),
        "stop_if": &card.stop_if,
        "must_not_change": &card.must_not_change,
        "limits": &card.limits,
    })
}

/// Render the public Perl preview projection for the JSON report and SARIF
/// output surfaces. Keeping construction and serialization behind one entry
/// point prevents either serializer from accidentally exposing the internal
/// receipt/edit-boundary evidence carried by a `Finding`.
pub(crate) fn perl_preview_card_json(finding: &Finding) -> Option<Value> {
    perl_preview_card(finding).map(|card| perl_preview_card_json_value(&card))
}

fn current_test_evidence(test: &RelatedTest) -> String {
    let oracle = test
        .oracle
        .as_deref()
        .map(|value| format!(": {value}"))
        .unwrap_or_default();
    format!(
        "{}:{} {} currently has oracle_strength={}, oracle_kind={}{}",
        crate::output::path::display_path(&test.file),
        test.line,
        test.name,
        test.oracle_strength.as_str(),
        test.oracle_kind.as_str(),
        oracle
    )
}

fn evidence_value<'a>(finding: &'a Finding, prefix: &str) -> Option<&'a str> {
    finding
        .evidence
        .iter()
        .find_map(|entry| entry.strip_prefix(prefix))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn evidence_values(finding: &Finding, prefix: &str) -> Vec<String> {
    finding
        .evidence
        .iter()
        .filter_map(|entry| entry.strip_prefix(prefix))
        .flat_map(split_csv)
        .collect()
}

fn split_csv(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

fn raw_evidence_refs(finding: &Finding) -> Option<Vec<PerlRawEvidenceRef>> {
    let mut refs = Vec::new();
    for entry in &finding.evidence {
        if let Some(value) = entry.strip_prefix("raw_evidence_ref: ") {
            refs.push(parse_raw_evidence_ref(value)?);
        }
    }
    if refs.is_empty() { None } else { Some(refs) }
}

fn parse_raw_evidence_ref(value: &str) -> Option<PerlRawEvidenceRef> {
    let mut file = None;
    let mut line = None;
    let mut kind = None;
    let mut source_id = None;
    let mut owner = None;
    let mut leg = None;
    let mut sample = None;

    for part in value.split(';') {
        let Some((key, raw_value)) = part.split_once('=') else {
            continue;
        };
        let raw_value = raw_value.trim();
        if raw_value.is_empty() {
            continue;
        }
        match key.trim() {
            "file" => {
                if !is_safe_repo_relative_path(raw_value) {
                    return None;
                }
                file = Some(raw_value.to_string());
            }
            "line" => line = raw_value.parse::<usize>().ok().filter(|value| *value > 0),
            "kind" => kind = Some(raw_value.to_string()),
            "source_id" => source_id = Some(raw_value.to_string()),
            "owner" => owner = Some(raw_value.to_string()),
            "leg" => leg = Some(raw_value.to_string()),
            "sample" => sample = Some(raw_value.to_string()),
            _ => {}
        }
    }

    Some(PerlRawEvidenceRef {
        raw: value.trim().to_string(),
        file: file?,
        line: line?,
        kind: kind?,
        source_id: source_id?,
        owner: owner?,
        leg: leg?,
        sample,
    })
}

fn is_safe_repo_relative_path(value: &str) -> bool {
    !value.is_empty()
        && !value.contains('\\')
        && !value.contains("://")
        && !value.starts_with('/')
        && value.as_bytes().get(1).is_none_or(|byte| *byte != b':')
        && value
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn raw_ref_json(reference: &PerlRawEvidenceRef) -> Value {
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

fn has_dynamic_or_partial_boundary(finding: &Finding) -> bool {
    finding.evidence.iter().any(|entry| {
        matches!(
            entry.as_str(),
            "perl_dynamic_boundary: true"
                | "perl_boundary_status: dynamic"
                | "perl_packet_status: partial"
                | "perl_fact_packet_status: partial"
        )
    })
}

fn limits() -> Vec<String> {
    vec![
        "Perl preview fact-packet evidence only.".to_string(),
        "No live perl-lsp session, Perl runtime execution, generated tests, source edits, provider calls, badge authority, gate authority, or RIPR Zero authority.".to_string(),
        "This JSON card is advisory; public agent-packet, PR, CI, LSP, and swarm routing surfaces remain separate work.".to_string(),
    ]
}

#[cfg(test)]
pub(crate) mod tests;
