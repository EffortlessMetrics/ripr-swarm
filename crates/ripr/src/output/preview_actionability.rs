use crate::domain::{Finding, LanguageId, LanguageStatus};
use crate::output::agent_seam_packets::validate_agent_gap_record_packet;
use crate::output::gap_decision_ledger::GapRecord;
use crate::output::perl_gap_record_projection::perl_gap_record_for;
use crate::output::typescript_packet_projection::typescript_gap_record_for;
use serde_json::{Value, json};

const AUTHORITY_BOUNDARY: &str = "preview_advisory_only";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PreviewActionability {
    pub(crate) authority_boundary: String,
    pub(crate) repair_packet_ready: bool,
    pub(crate) gap_state: String,
    pub(crate) actionability_category: String,
    pub(crate) why_not_actionable: String,
    pub(crate) repair_route: String,
    pub(crate) missing_actionability_fields: Vec<String>,
    pub(crate) missing_graph_legs: Vec<String>,
    pub(crate) unlock_condition: Option<String>,
    pub(crate) evidence_needed_to_promote: String,
    pub(crate) raw_evidence_refs: Vec<PreviewRawEvidenceRef>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PreviewRawEvidenceRef {
    pub(crate) raw: String,
    pub(crate) file: Option<String>,
    pub(crate) line: Option<usize>,
    pub(crate) kind: Option<String>,
    pub(crate) source_id: Option<String>,
    pub(crate) owner: Option<String>,
    pub(crate) leg: Option<String>,
    pub(crate) sample: Option<String>,
}

pub(crate) fn preview_actionability_for(finding: &Finding) -> Option<PreviewActionability> {
    if !matches!(
        finding.language,
        Some(LanguageId::TypeScript | LanguageId::JavaScript | LanguageId::Perl)
    ) || finding.language_status != Some(LanguageStatus::Preview)
    {
        return None;
    }

    let gap_state = evidence_value(finding, "gap_state: ")?;
    let actionability_category = evidence_value(finding, "actionability_category: ")?;
    let repair_route = evidence_value(finding, "repair_route: ")?;
    let evidence_needed_to_promote = evidence_value(finding, "evidence_needed_to_promote: ")?;
    let missing_graph_legs = evidence_value(finding, "missing_graph_legs: ")
        .map(split_csv)
        .unwrap_or_default();
    let unlock_condition = evidence_value(finding, "unlock_condition: ").map(ToString::to_string);
    let raw_evidence_refs = finding
        .evidence
        .iter()
        .filter_map(|entry| entry.strip_prefix("raw_evidence_ref: "))
        .map(parse_raw_evidence_ref)
        .collect::<Vec<_>>();

    // §1 / §2 (RIPR-SPEC-0087 §PR7 for TS; RIPR-SPEC-0064 / ADR 0019 for Perl):
    // compute repair_packet_ready by projecting a GapRecord from the finding
    // and calling the SHARED Rust validator. `None` packet ⇒ `false`
    // automatically (fail-closed default). No parallel language-specific
    // validator is introduced: the only flip authority is
    // `validate_agent_gap_record_packet`.
    //
    // Perl note: production Perl findings today do not carry the `gap_state:`,
    // `actionability_category:`, etc. evidence this function reads above (they
    // carry `perl_*:` keys instead), so this arm returns `None` at the
    // `gap_state: ?` gate before reaching the projection. The projection call
    // is wired so `perl_gap_record_for` is exercised by production code (not
    // dead), but it only ever produces `Some(record)` for synthetic test
    // findings. PR 16 (ripr-swarm#1409) lands the real Perl evidence path +
    let packet = if finding.language == Some(LanguageId::Perl) {
        perl_gap_record_for(finding)
    } else {
        typescript_gap_record_for(finding)
    };
    let repair_packet_ready = packet
        .as_ref()
        .is_some_and(|record| validate_agent_gap_record_packet(record).is_ok());

    // If the validator rejected the packet, surface why so the missing field
    // is visible to the operator (§1.3).
    let why_not_actionable_computed = if let Some(record) = packet.as_ref() {
        match validate_agent_gap_record_packet(record) {
            Ok(()) => {
                // actionable — this field now reads as the "why actionable"
                // line (the renderer relabels it). It must NOT contradict the
                // complete packet, so it names the resolved contract fields.
                "complete repair packet — package root, runner, owner, oracle target, verify, receipt, and edit cage all resolved; delegatable (advisory)".to_string()
            }
            Err(reason) => {
                // Surface the validator's reason alongside the evidence reason
                let base = evidence_value(finding, "why_not_actionable: ")
                    .unwrap_or("incomplete repair packet")
                    .to_string();
                format!("{base}; validator: {reason}")
            }
        }
    } else {
        let specific = evidence_value(finding, "why_not_actionable: ");
        // #5531: a repo-scoped finding projects no packet because the
        // capability registry has no repo-mode repair_routing cell; lead with
        // that and keep the specific per-finding reason.
        match scope_qualified_why(finding, specific) {
            Some(why) => why,
            // This branch runs only when the projection returned no packet, so
            // the shared validator never ran and there is no validator reason
            // to displace; `specific` is the classifier's generic evidence
            // line. A moved assertion selection (RIPR-SPEC-0224) is a real,
            // nameable cause behind that generic line, so lead with it. A
            // repo-scope reason (above) still wins, and anything else keeps
            // the evidence line.
            None if matches!(
                finding.language,
                Some(LanguageId::TypeScript | LanguageId::JavaScript)
            ) =>
            {
                super::typescript_packet_projection::typescript_moved_selection_blocker(finding)
                    .unwrap_or_else(|| {
                        specific
                            .unwrap_or("TypeScript preview lacks a complete repair packet contract")
                            .to_string()
                    })
            }
            None => specific
                .unwrap_or("TypeScript preview lacks a complete repair packet contract")
                .to_string(),
        }
    };

    // §1.3 / RIPR-SPEC-0088 §PR8: flip gap_state + actionability_category when
    // repair_packet_ready. For the actionable case the incomplete-packet
    // evidence strings (repair_route "only after ... available",
    // evidence_needed_to_promote, missing fields) are written for blocked
    // cases and would directly contradict the complete packet, so we replace
    // them with actionable-reading values: the actual repair action and an
    // empty "needed" list.
    let (
        resolved_gap_state,
        resolved_category,
        resolved_missing_fields,
        resolved_repair_route,
        resolved_evidence_needed,
    ) = if repair_packet_ready {
        (
            "actionable".to_string(),
            "complete_repair_packet".to_string(),
            Vec::new(),
            actionable_repair_route(packet.as_ref()),
            String::new(),
        )
    } else {
        (
            gap_state.to_string(),
            actionability_category.to_string(),
            evidence_value(finding, "missing_actionability_fields: ")
                .map(split_csv)
                .unwrap_or_default(),
            repair_route.to_string(),
            evidence_needed_to_promote.to_string(),
        )
    };

    Some(PreviewActionability {
        authority_boundary: AUTHORITY_BOUNDARY.to_string(),
        repair_packet_ready,
        gap_state: resolved_gap_state,
        actionability_category: resolved_category,
        why_not_actionable: why_not_actionable_computed,
        repair_route: resolved_repair_route,
        missing_actionability_fields: resolved_missing_fields,
        missing_graph_legs,
        unlock_condition,
        evidence_needed_to_promote: resolved_evidence_needed,
        raw_evidence_refs,
    })
}

/// Typed-scope reason for a repo-scoped finding with no repair route (#5531).
/// Reads `Finding::analysis_mode()`, never the evidence line.
pub(crate) fn repo_scope_no_repair_reason(finding: &Finding) -> Option<String> {
    use ripr_contract::domain::language_capability::{
        AnalysisMode, repo_mode_no_repair_routing_reason,
    };
    if finding.analysis_mode() != Some(AnalysisMode::Repo) {
        return None;
    }
    repo_mode_no_repair_routing_reason(finding.language?)
}

/// `"{scope reason}; {specific}"` (or the scope reason alone) for a repo-scoped
/// finding, `None` otherwise (#5531). Shared by every surface that prints the
/// raw `why_not_actionable:` evidence line so they cannot disagree.
pub(crate) fn scope_qualified_why(finding: &Finding, specific: Option<&str>) -> Option<String> {
    let scope = repo_scope_no_repair_reason(finding)?;
    Some(match specific.filter(|s| !s.trim().is_empty()) {
        Some(specific) => format!("{scope}; {specific}"),
        None => scope,
    })
}

/// Build the actionable repair-route line for a complete TypeScript packet.
///
/// The incomplete-packet `repair_route` ("project ... only after verify,
/// receipt, evidence refs, and edit boundaries are available") is false for an
/// actionable finding — those fields ARE available. This names the actual
/// repair action instead, derived from the projected GapRecord's repair route
/// (suggested assertion shape / missing discriminator), falling back to a
/// concise generic action.
fn actionable_repair_route(packet: Option<&GapRecord>) -> String {
    if let Some(route) = packet.and_then(|record| record.repair_route.as_ref()) {
        // The missing discriminator names what the new assertion must pin,
        // so it leads. The previous wording ("add or strengthen the focused
        // assertion `<shape>`") read as an instruction to keep an assertion
        // that, by construction of a weakly-exposed packet, does not pin it.
        // The projected shape is only built when a discriminator exists.
        if let Some(disc) = route
            .missing_discriminator
            .as_deref()
            .filter(|d| !d.is_empty())
        {
            return match route.assertion_shape.as_deref().filter(|s| !s.is_empty()) {
                Some(shape) => format!(
                    "add a focused assertion for the missing check `{disc}` in the related test, shaped like `{shape}`"
                ),
                None => format!(
                    "add a focused assertion for the missing check `{disc}` in the related test"
                ),
            };
        }
        if let Some(shape) = route.assertion_shape.as_deref().filter(|s| !s.is_empty()) {
            return format!("add the focused assertion `{shape}` in the related test");
        }
    }
    "add or strengthen a focused assertion in the related test to cover the changed behavior"
        .to_string()
}

pub(crate) fn preview_actionability_json_value(actionability: &PreviewActionability) -> Value {
    json!({
        "authority_boundary": actionability.authority_boundary,
        "repair_packet_ready": actionability.repair_packet_ready,
        "gap_state": actionability.gap_state,
        "actionability_category": actionability.actionability_category,
        "why_not_actionable": actionability.why_not_actionable,
        "repair_route": actionability.repair_route,
        "missing_actionability_fields": actionability.missing_actionability_fields,
        "missing_graph_legs": actionability.missing_graph_legs,
        "unlock_condition": actionability.unlock_condition.as_deref(),
        "evidence_needed_to_promote": actionability.evidence_needed_to_promote,
        "raw_evidence_refs": actionability.raw_evidence_refs.iter().map(raw_ref_json).collect::<Vec<_>>(),
    })
}

pub(crate) fn projected_preview_actionability_evidence(finding: &Finding) -> Vec<String> {
    // The public report already names the verified callable and prints the
    // original oracle expression. Keep a distinct projected call visible.
    let witness = super::typescript_packet_projection::selected_call_witness(finding);
    let public_lines = finding.evidence.iter().filter(|line| {
        Some(line.as_str()) != witness
                // Producer-internal binding proof for packet projection.
                && !line.starts_with("typescript_repair_file_binding: ")
                // Rendered as `unlisted_gaps`.
                && unlisted_gap(line).is_none()
                // What the projected shape must await; the shape shows it.
                && !line.starts_with("typescript_repair_call_result: ")
                && !line.starts_with("typescript_repair_observed_result: ")
                && !line.starts_with("typescript_repair_boundary_result: ")
    });
    let Some(actionability) =
        preview_actionability_for(finding).filter(|row| row.repair_packet_ready)
    else {
        return public_lines.cloned().collect();
    };

    let projected_lines = actionable_evidence_lines(&actionability);
    let mut evidence = Vec::with_capacity(finding.evidence.len() + projected_lines.len());
    let mut inserted = false;
    for line in public_lines {
        if is_preview_actionability_evidence_line(line) {
            if !inserted {
                evidence.extend(projected_lines.iter().cloned());
                inserted = true;
            }
        } else {
            evidence.push(line.clone());
        }
    }
    if !inserted {
        evidence.extend(projected_lines);
    }
    evidence
}

pub(crate) fn projected_preview_actionability_missing(finding: &Finding) -> Vec<String> {
    let Some(actionability) = preview_actionability_for(finding) else {
        return finding.missing.clone();
    };
    if !actionability.repair_packet_ready {
        return finding.missing.clone();
    }
    finding
        .missing
        .iter()
        .filter(|line| !is_preview_actionability_missing_summary(line))
        .cloned()
        .collect()
}

/// The state and canonical id of a gap that a finding counts without listing.
pub(crate) fn unlisted_gap(line: &str) -> Option<(&'static str, &str)> {
    use crate::analysis::language::{COUNTED_GAP_PREFIX, UNDECIDED_GAP_PREFIX};
    [
        ("gap", COUNTED_GAP_PREFIX),
        ("undecided", UNDECIDED_GAP_PREFIX),
    ]
    .into_iter()
    .find_map(|(state, prefix)| Some((state, line.strip_prefix(prefix)?)))
}

/// The evidence of a finding without the lines that carry unlisted gaps.
pub(crate) fn public_evidence(finding: &Finding) -> Vec<String> {
    finding
        .evidence
        .iter()
        .filter(|line| unlisted_gap(line).is_none())
        .cloned()
        .collect()
}

pub(crate) fn is_preview_actionability_evidence_line(line: &str) -> bool {
    line.starts_with("gap_state: ")
        || line.starts_with("actionability_category: ")
        || line.starts_with("why_not_actionable: ")
        || line.starts_with("why_actionable: ")
        || line.starts_with("repair_route: ")
        || line.starts_with("repair_action: ")
        || line.starts_with("missing_actionability_fields: ")
        || line.starts_with("missing_graph_legs: ")
        || line.starts_with("unlock_condition: ")
        || line.starts_with("evidence_needed_to_promote: ")
        || line.starts_with("raw_evidence_ref: ")
}

pub(crate) fn is_preview_actionability_missing_summary(line: &str) -> bool {
    line.starts_with("TypeScript preview actionability `")
}

fn evidence_value<'a>(finding: &'a Finding, prefix: &str) -> Option<&'a str> {
    finding
        .evidence
        .iter()
        .find_map(|entry| entry.strip_prefix(prefix))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn split_csv(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn actionable_evidence_lines(actionability: &PreviewActionability) -> Vec<String> {
    let mut lines = vec![
        format!("gap_state: {}", actionability.gap_state),
        format!(
            "actionability_category: {}",
            actionability.actionability_category
        ),
        format!("why_actionable: {}", actionability.why_not_actionable),
        format!("repair_action: {}", actionability.repair_route),
    ];
    lines.extend(
        actionability
            .raw_evidence_refs
            .iter()
            .map(|raw_ref| format!("raw_evidence_ref: {}", raw_ref.raw)),
    );
    lines
}

fn parse_raw_evidence_ref(value: &str) -> PreviewRawEvidenceRef {
    let mut parsed = PreviewRawEvidenceRef {
        raw: value.trim().to_string(),
        file: None,
        line: None,
        kind: None,
        source_id: None,
        owner: None,
        leg: None,
        sample: None,
    };

    for part in value.split(';') {
        let Some((key, raw_value)) = part.split_once('=') else {
            continue;
        };
        let raw_value = raw_value.trim();
        if raw_value.is_empty() {
            continue;
        }
        match key.trim() {
            "file" => parsed.file = Some(raw_value.to_string()),
            "line" => parsed.line = raw_value.parse::<usize>().ok(),
            "kind" => parsed.kind = Some(raw_value.to_string()),
            "source_id" => parsed.source_id = Some(raw_value.to_string()),
            "owner" => parsed.owner = Some(raw_value.to_string()),
            "leg" => parsed.leg = Some(raw_value.to_string()),
            "sample" => parsed.sample = Some(raw_value.to_string()),
            _ => {}
        }
    }

    parsed
}

fn raw_ref_json(raw_ref: &PreviewRawEvidenceRef) -> Value {
    json!({
        "raw": raw_ref.raw,
        "file": raw_ref.file,
        "line": raw_ref.line,
        "kind": raw_ref.kind,
        "source_id": raw_ref.source_id,
        "owner": raw_ref.owner,
        "leg": raw_ref.leg,
        "sample": raw_ref.sample,
    })
}

#[cfg(test)]
mod tests;
