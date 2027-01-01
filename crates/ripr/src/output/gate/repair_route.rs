use super::model::{
    GateCandidate, GateRepairRoute, GateRepairRouteLimitation, GateRepairTarget, GateRouteFacts,
};
use crate::output::gap_decision_ledger::GapRecord;
use serde_json::Value;

pub(super) const GATE_REPAIR_AUTHORITY_BOUNDARY: &str = "static_ripr_evidence_only";
const INCOMPLETE_REPAIR_ROUTE: &str = "incomplete_repair_route";
const INCOMPLETE_REPAIR_ROUTE_DETAIL: &str =
    "The gate cannot provide a complete bounded repair route from current evidence.";

pub(super) enum GateRouteSource<'a> {
    ReviewCard(&'a Value),
    GapRecord(&'a GapRecord),
}

pub(super) fn normalize_route_source(source: GateRouteSource<'_>) -> GateRouteFacts {
    match source {
        GateRouteSource::ReviewCard(item) => review_card_route_facts(item),
        GateRouteSource::GapRecord(record) => gap_record_route_facts(record),
    }
}

pub(super) fn build_gate_repair_route(candidate: &GateCandidate) -> GateRepairRoute {
    let facts = &candidate.route_facts;
    let missing_fields = missing_route_fields(candidate);
    let limitation = (!missing_fields.is_empty()).then_some(GateRepairRouteLimitation {
        kind: INCOMPLETE_REPAIR_ROUTE,
        missing_fields,
        detail: INCOMPLETE_REPAIR_ROUTE_DETAIL,
    });

    GateRepairRoute {
        canonical_gap_id: facts.canonical_gap_id.clone(),
        seam_id: facts.seam_id.clone(),
        classification: facts.classification.clone(),
        changed_owner: facts.changed_owner.clone(),
        changed_behavior: facts.changed_behavior.clone(),
        missing_discriminator: facts.missing_discriminator.clone(),
        repair_target: facts.repair_target.clone(),
        test_intent: facts.test_intent.clone(),
        repair_command: facts.repair_command.clone(),
        analysis_outcome_command: facts.analysis_outcome_command.clone(),
        verify_command: facts.verify_command.clone(),
        receipt_command: facts.receipt_command.clone(),
        inspection_command: facts.inspection_command.clone(),
        authority_boundary: GATE_REPAIR_AUTHORITY_BOUNDARY.to_string(),
        limitation,
    }
}

pub(super) fn gate_repair_route_is_complete(candidate: &GateCandidate) -> bool {
    missing_route_fields(candidate).is_empty()
}

// NOTE (RIPR-SPEC-0087 §8, issue #2028): this 12-field completeness predicate
// is intentionally NOT the safe-for-repair-packet flip. The single authority
// for that flip is `analysis::repair_route::repair_packet_eligibility` over a
// `ClassifiedSeam`; the gate consumes `GateCandidate` facts projected from
// review cards and `GapRecord`s (a different input shape) and only decides
// whether a bounded repair route can be rendered complete. The GapRecord arm
// of that projection is itself gated by the shared
// `validate_agent_gap_record_packet` validator upstream. If a ClassifiedSeam
// ever becomes available here, delegate to the authority instead of extending
// this field list.
fn missing_route_fields(candidate: &GateCandidate) -> Vec<String> {
    let facts = &candidate.route_facts;
    let mut missing = Vec::new();
    push_missing(&mut missing, "canonical_gap_id", &facts.canonical_gap_id);
    push_missing(&mut missing, "seam_id", &facts.seam_id);
    push_missing(&mut missing, "file", &candidate.placement.path);
    if candidate.placement.line.is_none() {
        missing.push("line".to_string());
    }
    push_missing(&mut missing, "gap_state", &facts.gap_state);
    push_missing(&mut missing, "changed_owner", &facts.changed_owner);
    push_missing(&mut missing, "changed_behavior", &facts.changed_behavior);
    push_missing(
        &mut missing,
        "missing_discriminator",
        &facts.missing_discriminator,
    );
    if facts.repair_target.is_none() {
        missing.push("repair_target".to_string());
    }
    push_missing(&mut missing, "test_intent", &facts.test_intent);
    push_missing(&mut missing, "verify_command", &facts.verify_command);
    // #20561: a card read against its diff has no receipt to offer, because
    // the receipt reads the head source alone. Its verify command reads the
    // diff, so the route is complete without one.
    if !facts.read_against_diff {
        push_missing(&mut missing, "receipt_command", &facts.receipt_command);
    }
    push_missing(
        &mut missing,
        "inspection_command",
        &facts.inspection_command,
    );
    missing
}

fn push_missing(missing: &mut Vec<String>, name: &str, value: &Option<String>) {
    if value.as_deref().is_none_or(|s| s.trim().is_empty()) {
        missing.push(name.to_string());
    }
}

fn review_card_route_facts(item: &Value) -> GateRouteFacts {
    GateRouteFacts {
        canonical_gap_id: super::canonical_gap_id_from_value(item),
        seam_id: string_field(item.get("seam_id")),
        gap_state: string_field(item.get("gap_state")),
        classification: string_field(item.get("grip_class"))
            .or_else(|| string_field(item.get("class"))),
        changed_owner: string_field(item.get("owner")),
        changed_behavior: string_field(item.pointer("/seam/expression")),
        missing_discriminator: string_field(item.get("missing_discriminator")),
        repair_target: review_card_repair_target(item),
        test_intent: string_field(item.pointer("/llm_guidance/prompt"))
            .or_else(|| string_field(item.pointer("/suggested_test/intent"))),
        repair_command: string_field(item.pointer("/llm_guidance/repair_command")),
        analysis_outcome_command: string_field(
            item.pointer("/llm_guidance/analysis_outcome_command"),
        ),
        verify_command: string_field(item.pointer("/llm_guidance/verify_command")),
        receipt_command: string_field(item.get("receipt_command")),
        inspection_command: string_field(item.pointer("/llm_guidance/command")),
        read_against_diff: crate::output::review_comments::diff_read_verify_command(item).is_some(),
    }
}

fn gap_record_route_facts(record: &GapRecord) -> GateRouteFacts {
    let route = record.repair_route.as_ref();
    GateRouteFacts {
        canonical_gap_id: non_empty(&record.canonical_gap_id),
        seam_id: record
            .seam_id
            .as_deref()
            .and_then(non_empty_str)
            .map(ToString::to_string),
        gap_state: non_empty(&record.gap_state),
        classification: non_empty(&record.evidence_class),
        changed_owner: record
            .anchor
            .as_ref()
            .and_then(|anchor| anchor.owner.as_deref())
            .and_then(non_empty_str)
            .map(ToString::to_string),
        changed_behavior: route
            .and_then(|route| route.changed_behavior.as_deref())
            .and_then(non_empty_str)
            .map(ToString::to_string),
        missing_discriminator: route
            .and_then(|route| route.missing_discriminator.as_deref())
            .and_then(non_empty_str)
            .map(ToString::to_string),
        repair_target: route.and_then(gap_record_repair_target),
        test_intent: route
            .and_then(|route| route.assertion_shape.as_deref())
            .and_then(non_empty_str)
            .map(ToString::to_string),
        // Gap records carry no repair start (#3906). Repo-scoped records are
        // never gate candidates, and PR-local ones come from check findings
        // (probe ids, not seam ids) or presentation-text items, none of which
        // passed the seam repair-packet flip. The route under-emits and keeps
        // its verify and inspection commands.
        repair_command: None,
        analysis_outcome_command: None,
        verify_command: record
            .verification_commands
            .first()
            .and_then(|command| non_empty(command)),
        receipt_command: record.receipt_command.as_deref().and_then(non_empty),
        inspection_command: route
            .and_then(|route| route.inspection_command.as_deref())
            .and_then(non_empty_str)
            .map(ToString::to_string),
        read_against_diff: false,
    }
}

fn review_card_repair_target(item: &Value) -> Option<GateRepairTarget> {
    review_card_related_test_target(item)
        .or_else(|| review_card_proposed_target(item))
        .or_else(|| review_card_production_caller_target(item))
}

fn review_card_related_test_target(item: &Value) -> Option<GateRepairTarget> {
    let related = item.pointer("/suggested_test/related_test")?;
    Some(GateRepairTarget::RelatedTest {
        name: non_empty(related.get("name")?.as_str()?)?,
        file: non_empty(related.get("file")?.as_str()?)?,
        line: related.get("line")?.as_u64()?,
    })
}

fn review_card_production_caller_target(item: &Value) -> Option<GateRepairTarget> {
    let caller = item.get("production_caller")?;
    Some(GateRepairTarget::ProductionCaller {
        owner: non_empty(caller.get("owner")?.as_str()?)?,
        file: string_field(caller.get("file")),
        line: caller.get("line").and_then(Value::as_u64),
    })
}

fn review_card_proposed_target(item: &Value) -> Option<GateRepairTarget> {
    proposed_target_from_value(item.pointer("/suggested_test/proposed_target"))
}

fn gap_record_repair_target(
    route: &crate::output::gap_decision_ledger::GapRepairRoute,
) -> Option<GateRepairTarget> {
    if let (Some(name), Some(file), Some(line)) = (
        route.related_test.as_deref().and_then(non_empty_str),
        route.target_file.as_deref().and_then(non_empty_str),
        route.target_line,
    ) {
        return Some(GateRepairTarget::RelatedTest {
            name: name.to_string(),
            file: file.to_string(),
            line,
        });
    }
    route
        .proposed_target
        .as_ref()
        .and_then(proposed_target_from_gap)
}

const PROPOSED_PROVENANCE: &str = "producer_owned";

fn proposed_target_from_value(value: Option<&Value>) -> Option<GateRepairTarget> {
    let proposed = value?;
    if proposed.is_null() {
        return None;
    }
    let proposal_kind = proposed_proposal_kind(proposed.get("proposal_kind")?.as_str()?)?;
    let file = non_empty(proposed.get("file")?.as_str()?)?;
    let owner = non_empty(proposed.get("owner")?.as_str()?)?;
    if proposed.get("provenance")?.as_str()? != PROPOSED_PROVENANCE {
        return None;
    }
    Some(GateRepairTarget::Proposed {
        proposal_kind: proposal_kind.to_string(),
        file,
        owner,
    })
}

fn proposed_target_from_gap(
    proposed: &crate::output::gap_decision_ledger::GapProposedRepairTarget,
) -> Option<GateRepairTarget> {
    let proposal_kind = proposed_proposal_kind(&proposed.proposal_kind)?;
    let file = non_empty(&proposed.file)?;
    let owner = non_empty(&proposed.owner)?;
    if proposed.provenance.as_deref().and_then(non_empty_str) != Some(PROPOSED_PROVENANCE) {
        return None;
    }
    Some(GateRepairTarget::Proposed {
        proposal_kind: proposal_kind.to_string(),
        file,
        owner,
    })
}

fn proposed_proposal_kind(kind: &str) -> Option<&str> {
    matches!(kind, "inline_unit" | "integration").then_some(kind)
}

fn string_field(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .and_then(non_empty_str)
        .map(ToString::to_string)
}

fn non_empty(value: &str) -> Option<String> {
    non_empty_str(value).map(ToString::to_string)
}

fn non_empty_str(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests;
