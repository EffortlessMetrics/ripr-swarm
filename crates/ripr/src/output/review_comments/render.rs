//! Project gap records and selected seams into review-comment JSON.

use crate::agent::command_specs::command_displays_are_complete;
use crate::agent::loop_commands::{
    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT, WORKFLOW_AGENT_BRIEF_ARTIFACT,
    WORKFLOW_AGENT_VERIFY_ARTIFACT, WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT,
    WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT, display_path, portable_agent_brief_command,
    portable_agent_verify_command, portable_check_analysis_outcome_command_with_base, shell_arg,
};
use crate::analysis::ClassifiedSeam;
use crate::analysis::canonical_gap::canonical_gap_identity;
use crate::analysis::new_test_target::{NewTestKind, NewTestProposalProvenance};
use crate::app::Mode;
use crate::app::agent_brief::AgentBriefSelectedSeam;
use crate::app::causal_projection::CausalDeltaArtifact;
use crate::config::RiprConfig;
use crate::domain::EvidenceState;
use crate::output::agent_seam_packets;
use crate::output::agent_seam_packets::missing_discriminator_records_for as missing_records_for;
use crate::output::evidence_record::{
    CROSS_LANGUAGE_TARGET_UNRESOLVED_CATEGORY, CROSS_LANGUAGE_TARGET_UNRESOLVED_REPAIR_ROUTE,
    NO_TEST_REACHES_OWNER_CATEGORY, canonical_receipt_command_for, canonical_repair_command_for,
    cross_language_test_target_unresolved, repair_start_configured_off, static_limitations_for,
};
use crate::output::gap_decision_ledger::{GapRecord, GapRepairRoute};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

use super::ReviewCommentsAnalysisScope;
use super::guidance::{
    limitation_prompt, limitation_prompt_for, llm_prompt, no_test_reaches_owner_prompt,
    repair_intent, repair_prompt, repair_text, repair_why,
};
use super::publish_plan::{card_gap_state, reason_for, suggested_test_intent};

pub(super) fn gap_record_comment_json(
    root: &Path,
    gap_ledger_path: &str,
    record: &GapRecord,
    seen_dedupe: &mut BTreeSet<String>,
    seam_claimed_dedupe: &BTreeSet<String>,
    causal_projection: Option<&CausalDeltaArtifact>,
) -> Result<Value, Value> {
    // Route through the shared eligibility authority (#3281): a record
    // whose source is not established candidate-current produces no PR-comment
    // obligation even when a stale ledger's map still says eligible. The
    // authority call subsumes the map's own eligible flag.
    let Some(projection) = record.projection_eligibility.get("pr_comment") else {
        return Err(gap_record_suppressed_json(
            record,
            "not_pr_comment_eligible",
            "missing_pr_comment_projection",
        ));
    };
    if !crate::output::gap_decision_ledger::projection_eligible(record, "pr_comment") {
        return Err(gap_record_suppressed_json(
            record,
            "not_pr_comment_eligible",
            &projection.reason,
        ));
    }
    if record.scope != "pr_local" || record.repairability != "repairable" {
        return Err(gap_record_suppressed_json(
            record,
            "not_pr_local_repairable",
            "PR comments require a PR-local repairable gap.",
        ));
    }
    if matches!(
        record.policy_state.as_str(),
        "suppressed" | "waived" | "resolved"
    ) {
        return Err(gap_record_suppressed_json(
            record,
            "policy_state_not_commentable",
            "Suppressed, waived, or resolved gaps are not PR-comment repair cards.",
        ));
    }
    let Some(anchor) = record.anchor.as_ref() else {
        return Err(gap_record_suppressed_json(
            record,
            "missing_anchor",
            "PR comments require a stable anchor.",
        ));
    };
    let Some(file) = anchor
        .file
        .as_deref()
        .map(str::trim)
        .filter(|file| !file.is_empty())
    else {
        return Err(gap_record_suppressed_json(
            record,
            "missing_anchor",
            "PR comments require an anchor file.",
        ));
    };
    let Some(line) = anchor.line else {
        return Err(gap_record_suppressed_json(
            record,
            "missing_anchor",
            "PR comments require an anchor line.",
        ));
    };
    let Some(dedupe) = gap_record_dedupe_key(record) else {
        return Err(gap_record_suppressed_json(
            record,
            "missing_dedupe_fingerprint",
            "PR comments require a dedupe fingerprint.",
        ));
    };
    if file.is_empty() || dedupe.is_empty() {
        return Err(gap_record_suppressed_json(
            record,
            "missing_anchor",
            "PR comments require a non-empty anchor and dedupe fingerprint.",
        ));
    }
    // Seam identity is optional on a gap-record card (#4524): the card is
    // keyed by its GapRecord, and preview-language `--check-output` records
    // carry no seam. A record that has one still wins a shared dedupe key.
    let seam_id = record.seam_id.as_deref().and_then(non_empty);
    if seam_id.is_none() && seam_claimed_dedupe.contains(dedupe) {
        return Err(gap_record_suppressed_json(
            record,
            "duplicate_dedupe_fingerprint",
            "A GapRecord with producer-owned seam identity emits this PR comment dedupe key.",
        ));
    }
    // Every rejection comes before the dedupe insert, so only a card that
    // renders reserves its key.
    let Some(repair_route) = record.repair_route.as_ref() else {
        return Err(gap_record_suppressed_json(
            record,
            "missing_repair_route",
            "PR comments require a repair route.",
        ));
    };
    if !command_displays_are_complete(&record.verification_commands) {
        return Err(gap_record_suppressed_json(
            record,
            "missing_verification_command",
            "PR comments require only nonblank verification commands.",
        ));
    }
    let package = record.typescript_package_root.as_deref().filter(|dir| {
        matches!(record.language.as_str(), "typescript" | "javascript")
            && !dir.is_empty()
            && *dir != "."
    });
    if let Some(dir) = package
        && crate::output::markdown::confined_nested_directory(root, dir).is_none()
    {
        let mut withheld = gap_record_suppressed_json(
            record,
            super::UNAVAILABLE_TYPESCRIPT_PACKAGE_ROOT,
            super::PACKAGE_ROOT_RECOVERY,
        );
        if let Some(id) = non_empty(&record.canonical_gap_id) {
            withheld["canonical_gap_id"] = json!(id);
        }
        return Err(withheld);
    }
    if !seen_dedupe.insert(dedupe.to_string()) {
        return Err(gap_record_suppressed_json(
            record,
            "duplicate_dedupe_fingerprint",
            "A previous GapRecord already emitted this PR comment dedupe key.",
        ));
    }

    let gap_id = gap_record_id(record);
    let repair_text = repair_text(repair_route);
    let why = repair_why(record, repair_route);
    let verify_command = &record.verification_commands[0];
    // A relative ./ operand keeps cd inside this checkout even when CDPATH is set.
    let package_cwd = package.map(|dir| format!("./{dir}"));
    let verify_display = crate::output::python_repair_card::rooted_verify_display(
        package_cwd.as_deref().or(record.verify_cwd.as_deref()),
        verify_command,
    );
    // The inline comment prints this singular field. The array retains ledger commands.
    let card_verify = if package.is_some() {
        &verify_display
    } else {
        verify_command
    };
    let source_location = source_location_json(file, Some(line as usize));

    let mut value = json!({
        "id": format!("ripr-review-{gap_id}"),
        "source": "gap_decision_ledger",
        "gap_id": gap_id.as_str(),
        "canonical_gap_id": non_empty(&record.canonical_gap_id),
        "gap_kind": record.kind.as_str(),
        "language": record.language.as_str(),
        "language_status": record.language_status.as_str(),
        "gap_state": record.gap_state.as_str(),
        "policy_state": record.policy_state.as_str(),
        "repairability": record.repairability.as_str(),
        "dedupe_key": dedupe,
        "source_location": source_location,
        "placement": {
            "path": file,
            "line": line,
            "side": "RIGHT",
            "mode": "gap_record_anchor",
        },
        "kind": record.kind.as_str(),
        "grip_class": record.evidence_class.as_str(),
        "severity": "warning",
        "reason": why,
        // A preview route's own missing check comes first; its changed
        // behavior restates the change (#20338).
        "missing_discriminator": repair_route
            .missing_discriminator
            .as_deref()
            .filter(|check| {
                crate::output::gap_decision_ledger::is_preview_source_language(&record.language)
                    && !check.trim().is_empty()
            })
            .or(repair_route.changed_behavior.as_deref())
            .or(repair_route.assertion_shape.as_deref()),
        "suggested_test": {
            "intent": repair_intent(&repair_route.route_kind),
            "candidate_values": [],
            "assertion_shape": repair_route.assertion_shape.as_deref(),
            "assertion_kind": repair_route.route_kind.as_str(),
            "recommended_file": repair_route.target_file.as_deref().or(repair_route.related_test.as_deref()),
            "recommended_name": repair_route.related_test.as_deref(),
            "near_test": repair_route.related_test.as_deref(),
            "related_test": gap_record_related_test(repair_route),
            "proposed_target": gap_record_proposed_target(repair_route),
        },
        "repair_card": {
            "gap_kind": record.kind.as_str(),
            "changed_behavior": repair_route.changed_behavior.as_deref(),
            "why_this_matters": why,
            "repair": repair_text,
            "repair_route": repair_route,
            "evidence_ids": &record.evidence_ids,
            "verification_commands": &record.verification_commands,
            "verify_command": card_verify,
            "source_artifact": gap_ledger_path,
            "authority_boundary": record.authority_boundary.as_str(),
        },
        "llm_guidance": {
            "prompt": repair_prompt(repair_route, &verify_display),
            "command": format!(
                "ripr first-action --root {} --gap-ledger {}",
                shell_arg(&display_path(root)),
                shell_arg(gap_ledger_path)
            ),
            "verify_command": verify_display,
        },
    });
    if let Some(seam_id) = seam_id
        && let Some(object) = value.as_object_mut()
    {
        object.insert("seam_id".to_string(), json!(seam_id));
    }
    if let Some(expression) = anchor.changed_expression.as_deref()
        && let Some(object) = value.as_object_mut()
    {
        object.insert(
            "changed_source".to_string(),
            json!({ "expression": expression, "owner": anchor.owner.as_deref() }),
        );
    }
    if let Some(projection) = causal_projection
        && let Some(object) = value.as_object_mut()
    {
        projection.insert_delta_fields(object, non_empty(&record.canonical_gap_id).as_deref());
    }
    Ok(value)
}

/// Dedupe keys a seam-carrying record renders a card for, so a seamless
/// record sharing the key yields to it regardless of ledger order.
pub(super) fn seam_claimed_dedupe_keys(
    root: &Path,
    gap_ledger_path: &str,
    records: &[GapRecord],
) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let none_claimed = BTreeSet::new();
    records
        .iter()
        .filter(|record| record.seam_id.as_deref().and_then(non_empty).is_some())
        .filter_map(|record| {
            gap_record_comment_json(
                root,
                gap_ledger_path,
                record,
                &mut seen,
                &none_claimed,
                None,
            )
            .ok()
        })
        .filter_map(|card| {
            card.get("dedupe_key")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .collect()
}

pub(super) fn gap_record_suppressed_json(record: &GapRecord, reason: &str, message: &str) -> Value {
    let mut row = json!({
        "gap_id": gap_record_id(record),
        "file": record.anchor.as_ref().and_then(|anchor| anchor.file.clone()),
        "line": record.anchor.as_ref().and_then(|anchor| anchor.line),
        "reason": reason,
        "message": message,
    });
    if record.policy_state == "suppressed"
        && let Some(id) = non_empty(&record.canonical_gap_id)
    {
        row["canonical_gap_id"] = json!(id);
    }
    // An already-observed record asks for nothing; the digest reads this to
    // keep it out of the manual-review count (#20330).
    if record.gap_state == crate::domain::EvidenceState::AlreadyObserved.as_str() {
        row["gap_state"] = json!(record.gap_state);
    }
    if let Some(summary) = record.finding_summary.as_ref() {
        row["finding"] = json!(summary);
    }
    row
}

pub(super) fn gap_record_dedupe_key(record: &GapRecord) -> Option<&str> {
    record
        .anchor
        .as_ref()?
        .dedupe_fingerprint
        .as_deref()
        .map(str::trim)
        .filter(|dedupe| !dedupe.is_empty())
}

pub(crate) fn gap_record_id(record: &GapRecord) -> String {
    non_empty(&record.gap_id)
        .or_else(|| non_empty(&record.canonical_gap_id))
        .unwrap_or_else(|| "unknown-gap".to_string())
}

pub(super) fn non_empty(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.to_string())
}

/// Project the structured related-test object `{name, file, line}` from a
/// gap-ledger repair route per RIPR-SPEC-0068. The gap-ledger artifact carries
/// the related test as a single `related_test` string plus optional
/// `target_file` / `target_line`; this projects them into the structured
/// object, or `null` when no related test name resolves. The gap-ledger path
/// may carry a name-only object when the source route has no resolved location.
pub(super) fn gap_record_related_test(route: &GapRepairRoute) -> Value {
    match route.related_test.as_deref() {
        Some(name) => json!({
            "name": name,
            "file": route.target_file.as_deref(),
            "line": route.target_line,
        }),
        None => Value::Null,
    }
}

/// Project a producer-owned new-test proposal, or `null` when the producer
/// has no governed proposal. Never inferred from `recommended_file`.
fn proposed_target_json(entry: &ClassifiedSeam) -> Value {
    let Some(proposal) = entry
        .evidence
        .new_test_target
        .as_ref()
        .and_then(|admission| admission.proposal.as_ref())
    else {
        return Value::Null;
    };
    proposed_target_object(
        match proposal.kind {
            NewTestKind::InlineUnit => "inline_unit",
            NewTestKind::Integration => "integration",
        },
        &display_path(&proposal.file),
        &proposal.owner,
        match proposal.provenance {
            NewTestProposalProvenance::ProducerOwned => "producer_owned",
        },
    )
}

pub(super) fn gap_record_proposed_target(route: &GapRepairRoute) -> Value {
    let Some(proposed) = route.proposed_target.as_ref() else {
        return Value::Null;
    };
    proposed_target_object(
        proposed.proposal_kind.as_str(),
        proposed.file.as_str(),
        proposed.owner.as_str(),
        proposed.provenance.as_deref().unwrap_or(""),
    )
}

fn proposed_target_object(proposal_kind: &str, file: &str, owner: &str, provenance: &str) -> Value {
    let proposal_kind = proposal_kind.trim();
    let file = file.trim();
    let owner = owner.trim();
    if !matches!(proposal_kind, "inline_unit" | "integration")
        || file.is_empty()
        || owner.is_empty()
        || provenance.trim() != "producer_owned"
    {
        return Value::Null;
    }
    json!({
        "proposal_kind": proposal_kind,
        "file": file,
        "owner": owner,
        "provenance": "producer_owned",
    })
}

/// `boundary_read_from` of a card whose boundary was read against its diff.
const BOUNDARY_READ_FROM_DIFF: &str = "diff";

/// The verify command of a card whose boundary was read against its diff
/// (#20561): `ripr check` against the reviewed base. `None` for every other
/// card, whose verify command is `ripr agent verify`.
pub(crate) fn diff_read_verify_command(card: &Value) -> Option<&str> {
    if card.get("boundary_read_from").and_then(Value::as_str) != Some(BOUNDARY_READ_FROM_DIFF) {
        return None;
    }
    card.pointer("/llm_guidance/verify_command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|command| !command.is_empty())
}

/// The card's `gap_state`, decided once: the review card projects it and the
/// slot ordering reads it, so the two cannot disagree.
pub(super) fn review_recommendation_json(
    root: &Path,
    base: &str,
    _mode: &Mode,
    config: &RiprConfig,
    selected: &AgentBriefSelectedSeam<'_>,
    causal_projection: Option<&CausalDeltaArtifact>,
) -> Value {
    let entry = selected.seam;
    let seam = &entry.seam;
    let missing = missing_records_for(entry);
    let recommended = agent_seam_packets::recommended_test_for(entry);
    // A strong assertion in another function can be ranked as navigation
    // context. The producer's reach rule also has to admit this row (#15805).
    let mut oracle_candidates = entry
        .evidence
        .related_tests
        .iter()
        .map(AsRef::as_ref)
        .filter(|test| {
            entry.evidence.reach.state == crate::domain::StageState::Yes
                && matches!(
                    entry.evidence.observe.state,
                    crate::domain::StageState::Yes | crate::domain::StageState::Weak
                )
                && test
                    .relation_reason
                    .establishes_reach(test.assertion_targets_non_function != Some(true))
                && crate::analysis::test_grip_evidence::related_test_is_example_to_follow(test)
        });
    let nearest =
        agent_seam_packets::first_strong_test_to_imitate(seam.kind(), oracle_candidates.clone());
    let candidate_values = agent_seam_packets::candidate_values_for(entry, &missing);
    let assertion_shape = agent_seam_packets::assertion_shape_for_entry(entry);
    let seam_id = seam.id().as_str();
    // Review cards are published into pull requests, where a checkout path
    // from the machine that rendered them (often a CI runner) names nothing
    // the reader has: their commands keep the portable `--root` the report
    // was invoked with, meaning the reader's own checkout root (#4000).
    let root_display = display_path(root);
    let missing_value = missing.first().map(|record| record.value.clone());
    let seam_file = display_path(seam.file());
    let seam_line = seam.display_line();
    let target_unresolved = cross_language_test_target_unresolved(entry);
    let navigation_target = agent_seam_packets::navigation_only_external_target_for(entry);
    let navigation_target_json = navigation_target
        .as_ref()
        .map(agent_seam_packets::navigation_only_external_target_json);

    // Derive gap_state for every card using the canonical decision from evidence_record.
    let gap_state = card_gap_state(entry, &missing);

    let read_against_diff =
        gap_state == EvidenceState::Actionable.as_str() && seam.boundary_read_against_diff();

    // receipt_command: only for actionable cards; reuses canonical_receipt_command_for.
    let receipt_command = canonical_receipt_command_for(entry, gap_state, &root_display);

    // why_not_actionable + non_claims: for static_limitation cards.
    let static_limitations = if gap_state == "static_limitation" {
        static_limitations_for(entry)
    } else {
        Vec::new()
    };
    let why_not_actionable: Option<String> = if gap_state == "static_limitation" {
        static_limitations.first().map(|lim| lim.reason.clone())
    } else {
        None
    };
    // Only a limitation that is a plain statement about the change reaches
    // the sentence an author reads. The others name producer vocabulary
    // ("producer-owned missing discriminator fact") that stays in
    // `why_not_actionable` for tools.
    let readable_limitation_detail: Option<String> = static_limitations
        .first()
        .filter(|limitation| limitation.category == NO_TEST_REACHES_OWNER_CATEGORY)
        .map(|limitation| limitation.reason.clone());
    let non_claims = if gap_state == "static_limitation" {
        json!({
            "language_status": "advisory",
            "authority_boundary": "advisory_static_evidence_only",
        })
    } else {
        Value::Null
    };

    // Structured related-test object {name, file, line} per RIPR-SPEC-0068:
    // the navigational location of the nearest strong related test, or null
    // when no strong related test resolves.
    let related_test = nearest
        .map(|test| {
            json!({
                "name": test.test_name,
                "file": display_path(&test.file),
                "line": test.line,
            })
        })
        .unwrap_or(Value::Null);

    let llm_guidance = if target_unresolved {
        json!({
            "prompt": limitation_prompt(navigation_target.as_ref()),
            "command": portable_agent_brief_command(&root_display, seam_id, WORKFLOW_AGENT_BRIEF_ARTIFACT),
        })
    } else if read_against_diff {
        // #20561: `agent brief` and `agent verify` read this seam from the
        // head source alone and would name another value than this card. Both
        // places carry the check that reads the same diff instead.
        let recheck = format!(
            "ripr check --root {} --base {}",
            shell_arg(&root_display),
            shell_arg(base)
        );
        json!({
            "prompt": llm_prompt(&recommended.file, nearest.map(|test| test.test_name.as_str()), missing_value.as_deref(), Some(&recheck)),
            "command": recheck,
            "verify_command": recheck,
        })
    } else if gap_state == "actionable" {
        json!({
            "prompt": llm_prompt(&recommended.file, nearest.map(|test| test.test_name.as_str()), missing_value.as_deref(), None),
            "command": portable_agent_brief_command(&root_display, seam_id, WORKFLOW_AGENT_BRIEF_ARTIFACT),
            "analysis_outcome_command": portable_check_analysis_outcome_command_with_base(
                &root_display,
                Some(base),
                "draft",
                WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT,
            ),
            "verify_command": portable_agent_verify_command(
                &root_display,
                WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
                WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
                Some(WORKFLOW_AGENT_VERIFY_ARTIFACT),
            ),
        })
    } else if gap_state == "static_limitation" {
        json!({
            "prompt": match static_limitations.first() {
                Some(limitation) if limitation.category == NO_TEST_REACHES_OWNER_CATEGORY => {
                    no_test_reaches_owner_prompt(root, entry)
                }
                limitation => limitation_prompt_for(limitation),
            },
            "command": portable_agent_brief_command(&root_display, seam_id, WORKFLOW_AGENT_BRIEF_ARTIFACT),
        })
    } else {
        json!({
            "prompt": "No repair packet is available for this finding. Inspect the producer-owned evidence and policy state before taking action.",
            "command": portable_agent_brief_command(&root_display, seam_id, WORKFLOW_AGENT_BRIEF_ARTIFACT),
        })
    };

    let suggested_test = if gap_state == "actionable" {
        json!({
            "intent": suggested_test_intent(&assertion_shape),
            "candidate_values": candidate_values.iter().map(|record| record.value.clone()).collect::<Vec<_>>(),
            "assertion_shape": assertion_shape.example(),
            "assertion_kind": assertion_shape.kind().map(|kind| kind.as_str()),
            "assertion_guidance": agent_seam_packets::assertion_guidance_json(&assertion_shape),
            "recommended_file": recommended.file.as_str(),
            "recommended_name": recommended.name.as_str(),
            "near_test": nearest.map(|test| test.test_name.clone()),
            "related_test": related_test,
            "proposed_target": proposed_target_json(entry),
        })
    } else {
        json!({
            "intent": "Inspect the named static limitation.",
            "candidate_values": [],
            "assertion_shape": null,
            "assertion_kind": null,
            "assertion_guidance": null,
            "recommended_file": "not_applicable",
            "recommended_name": "not_applicable",
            "near_test": null,
            "related_test": null,
            "proposed_target": proposed_target_json(entry),
        })
    };

    // Card-level oracle (RIPR-SPEC-0068): the representative oracle for this
    // seam — the nearest strong related test if one resolves, else the
    // top-ranked related test, else no oracle observed (`unknown` / `none`).
    // This projects the same oracle facts agent briefs and seam packets carry;
    // the review card does not compute an oracle of its own.
    let representative_oracle = nearest.or_else(|| oracle_candidates.next());
    let oracle_kind = representative_oracle
        .map(|test| test.oracle_kind.as_str())
        .unwrap_or_else(|| crate::domain::OracleKind::Unknown.as_str());
    let oracle_strength = representative_oracle
        .map(|test| test.oracle_strength.as_str())
        .unwrap_or_else(|| crate::domain::OracleStrength::None.as_str());

    let mut recommendation = json!({
        "id": format!("ripr-review-{seam_id}"),
        "seam_id": seam_id,
        // Canonical gap identity is owned by the analysis domain. The review
        // renderer only projects it; it must not derive an ID from a locator
        // or other presentation fields.
        "canonical_gap_id": canonical_gap_identity(entry).map(|identity| identity.id),
        "dedupe_key": format!("ripr:{seam_id}:{seam_file}:{seam_line}"),
        "kind": seam.kind().as_str(),
        "grip_class": entry.class.as_str(),
        "gap_state": gap_state,
        "oracle_kind": oracle_kind,
        "oracle_strength": oracle_strength,
        "severity": config
            .severity_for_file(seam.file())
            .for_seam(entry.class)
            .as_str(),
        "owner": seam.owner(),
        "seam": {
            "file": seam_file,
            "line": seam_line,
            "expression": seam.expression(),
        },
        "source_location": source_location_json(&seam_file, Some(seam_line)),
        "reason": reason_for(
            selected,
            gap_state,
            missing_value.as_deref(),
            readable_limitation_detail.as_deref(),
        ),
        "missing_discriminator": missing_value,
        "suggested_test": suggested_test,
        "llm_guidance": llm_guidance,
    });

    // Project actionable-only fields.
    if let (Some(cmd), Some(object)) = (receipt_command, recommendation.as_object_mut()) {
        object.insert("receipt_command".to_string(), json!(cmd));
    }
    if read_against_diff && let Some(object) = recommendation.as_object_mut() {
        object.insert(
            "boundary_read_from".to_string(),
            json!(BOUNDARY_READ_FROM_DIFF),
        );
    }
    // The repair transaction's start (#3906), only past the fail-closed
    // repair-packet flip. The evidence record owns the decision; the card
    // projects it.
    if let (Some(cmd), Some(guidance)) = (
        canonical_repair_command_for(entry, gap_state, &root_display)
            .filter(|_| !repair_start_configured_off(entry, Some(config))),
        recommendation
            .get_mut("llm_guidance")
            .and_then(Value::as_object_mut),
    ) {
        guidance.insert("repair_command".to_string(), json!(cmd));
    }
    // Project limitation-only fields.
    if let (Some(why), Some(object)) = (why_not_actionable, recommendation.as_object_mut()) {
        object.insert("why_not_actionable".to_string(), json!(why));
    }
    if !non_claims.is_null()
        && let Some(object) = recommendation.as_object_mut()
    {
        object.insert("non_claims".to_string(), non_claims);
    }

    if target_unresolved && let Some(object) = recommendation.as_object_mut() {
        object.insert("repairability".to_string(), json!("no_action"));
        object.insert(
            "limitation".to_string(),
            json!(CROSS_LANGUAGE_TARGET_UNRESOLVED_CATEGORY),
        );
        object.insert(
            "limitation_route".to_string(),
            json!(CROSS_LANGUAGE_TARGET_UNRESOLVED_REPAIR_ROUTE),
        );
        object.insert(
            "projection_exclusion_reasons".to_string(),
            json!([CROSS_LANGUAGE_TARGET_UNRESOLVED_CATEGORY]),
        );
        if let Some(target) = navigation_target_json {
            object.insert("navigation_only_target".to_string(), target);
        }
    }
    if let Some(projection) = causal_projection
        && let Some(object) = recommendation.as_object_mut()
    {
        projection.insert_delta_fields(
            object,
            canonical_gap_identity(entry).map(|id| id.id).as_deref(),
        );
    }
    recommendation
}

pub(super) fn source_location_json(file: &str, line: Option<usize>) -> Value {
    match line {
        Some(line) => json!({
            "status": "resolved",
            "file": file,
            "line": line,
            "span": null,
            "limitation": null,
            "repair_route": null,
        }),
        None => unresolved_source_location_json(),
    }
}

pub(super) fn unresolved_source_location_json() -> Value {
    json!({
        "status": "source_location_unresolved",
        "file": "unknown",
        "line": null,
        "span": null,
        "limitation": "source_location_unresolved",
        "repair_route": "analysis/source-location-resolution",
    })
}

/// Scope disclosure for a gate decision built from a gap ledger (issue #9301
/// F2): the same shape review-comments emits for a ledger artifact.
///
/// With a verified producer `coverage` (a complete whole-Rust-workspace
/// repo-exposure run whose record set is intact, #9599) the scope is
/// `rust_workspace_complete`; otherwise the record-derived
/// `gap_ledger_artifact` scope, which baseline resolution never trusts.
pub(super) fn analysis_scope_json(scope: &ReviewCommentsAnalysisScope) -> Value {
    let mut value = json!({
        "scope": scope.scope,
        "run_status": scope.run_status,
        "basis": scope.basis,
        "changed_files": scope.changed_files,
        "changed_lines": scope.changed_lines,
        "changed_owner_functions": scope.changed_owner_functions,
        "changed_production_files": scope.changed_production_files,
        "immediate_caller_files": scope.immediate_caller_files,
        "scoped_production_files": scope.scoped_production_files,
        "total_rust_files": scope.total_rust_files,
        "total_production_files": scope.total_production_files,
        "production_files_considered": scope.production_files_considered,
        "classified_seams_considered": scope.classified_seams_considered,
        "downstream_consumable": scope.downstream_consumable,
        "limitation": scope.limitation,
        "repair_route": scope.repair_route,
    });
    // Present only when the staged scope skipped seams, so a consumer
    // can tell `classified_seams_considered` is not the whole scope.
    if scope.unevaluated_seams > 0 {
        value["unevaluated_seams"] = json!(scope.unevaluated_seams);
    }
    // Present only when the review budget stopped the second stage (#12940):
    // the guidance is then the changed-line and changed-owner head only.
    if scope.budget_stopped_seams > 0 {
        value["budget_stopped_seams"] = json!(scope.budget_stopped_seams);
    }
    if !scope.excluded_languages.is_empty() {
        value["excluded_languages"] = json!(
            scope
                .excluded_languages
                .iter()
                .map(|(row, _)| row.to_json_value())
                .collect::<Vec<_>>()
        );
        // Only the changed production files admitted to Rust seam extraction are
        // reviewed here. Immediate callers and gap-ledger anchors are different scopes.
        let mut counts = serde_json::Map::new();
        if !scope.changed_production_files.is_empty() {
            counts.insert(
                "rust".into(),
                json!({
                    "reviewed_changed_production_files": scope.changed_production_files.len(),
                    "unsupported_changed_files": 0,
                }),
            );
        }
        for (row, changed_files) in &scope.excluded_languages {
            counts.insert(
                row.label.clone(),
                json!({
                    "reviewed_changed_production_files": 0,
                    "unsupported_changed_files": changed_files,
                }),
            );
        }
        value["diff_review_file_counts"] = Value::Object(counts);
    }
    if !scope.parser_declined_files.is_empty() {
        value["parser_declined_files"] = json!(scope.parser_declined_files);
    }
    if !scope.absent_changed_files.is_empty() {
        value["absent_changed_files"] = json!(scope.absent_changed_files);
    }
    scope.config_scope.insert_into(&mut value);
    value
}

pub(crate) fn display_paths(paths: &[std::path::PathBuf]) -> Vec<String> {
    paths.iter().map(|path| display_path(path)).collect()
}
