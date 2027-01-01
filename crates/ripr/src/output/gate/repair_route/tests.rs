#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::output::gap_decision_ledger::{GapAnchor, GapRepairRoute};
use crate::output::gate::model::{GateCandidate, GatePlacement};
use serde_json::{Value, json};

const CURRENT_REVIEW_COMMENTS: &str = include_str!(
    "../../../../../../fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json"
);

fn require_equal<T>(actual: T, expected: T, label: &str) -> Result<(), String>
where
    T: std::fmt::Debug + PartialEq,
{
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "{label} mismatch: actual={actual:?} expected={expected:?}"
        ))
    }
}

fn require(condition: bool, message: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message.to_string())
    }
}

fn complete_candidate() -> GateCandidate {
    GateCandidate {
        source: "comments".to_string(),
        source_id: "ripr-review-seam-a".to_string(),
        gap_id: None,
        gap_kind: None,
        canonical_gap_id: Some("gap:shared".to_string()),
        check_gap_id: None,
        seam_id: Some("seam-a".to_string()),
        gap_state: Some("actionable".to_string()),
        static_class: Some("weakly_gripped".to_string()),
        severity: Some("warning".to_string()),
        placement: GatePlacement {
            path: Some("crates/foo/src/lib.rs".to_string()),
            line: Some(88),
        },
        missing_discriminator: Some("call observation for Event::Ready".to_string()),
        route_facts: GateRouteFacts {
            canonical_gap_id: Some("gap:shared".to_string()),
            seam_id: Some("seam-a".to_string()),
            gap_state: Some("actionable".to_string()),
            classification: Some("weakly_gripped".to_string()),
            changed_owner: Some("foo::dispatch".to_string()),
            changed_behavior: Some("caller emits Event::Ready".to_string()),
            missing_discriminator: Some("call observation for Event::Ready".to_string()),
            repair_target: Some(GateRepairTarget::RelatedTest {
                name: "dispatches_ready_event".to_string(),
                file: "crates/foo/tests/dispatch.rs".to_string(),
                line: 42,
            }),
            test_intent: Some("Exercise foo::dispatch and assert Event::Ready".to_string()),
            repair_command: None,
            analysis_outcome_command: None,
            verify_command: Some("cargo test -p foo dispatches_ready_event".to_string()),
            receipt_command: Some("ripr receipt write --gap gap:shared".to_string()),
            inspection_command: Some(
                "ripr agent brief --root . --seam-id seam-a --json".to_string(),
            ),
            read_against_diff: false,
        },
        assertion_shape: Some("assert_eq!(event, Event::Ready)".to_string()),
        candidate_values: Vec::new(),
        recommended_test: Some("crates/foo/tests/dispatch.rs::dispatches_ready_event".to_string()),
        repair_route: None,
        verification_commands: Vec::new(),
        nearby_test_changed: false,
        suppressed: false,
        configured_off: false,
        suppression_reason: None,
        suppression_detail: None,
        summary_reason: None,
        why_not_actionable: None,
        gap_ledger_gate_candidate: false,
        gap_ledger_gate_reason: None,
        gap_ledger_safe_gate_predicate: false,
    }
}

fn current_review_item() -> Result<Value, String> {
    let document: Value = serde_json::from_str(CURRENT_REVIEW_COMMENTS)
        .map_err(|error| format!("parse current comments fixture: {error}"))?;
    document
        .get("comments")
        .and_then(Value::as_array)
        .and_then(|comments| comments.first())
        .cloned()
        .ok_or_else(|| "current comments fixture has no review card".to_string())
}

/// #3906: the gate carries a review card's repair start unchanged and
/// never derives one; a card without it projects `None`, and the route's
/// completeness does not depend on it.
#[test]
fn review_card_repair_start_is_carried_not_derived() -> Result<(), String> {
    let command = "ripr agent repair --root . --seam-id seam-a --phase before";
    let with = review_card_route_facts(&json!({
        "seam_id": "seam-a",
        "gap_state": "actionable",
        "llm_guidance": {
            "prompt": "p",
            "command": "ripr agent brief --root . --seam-id seam-a --json",
            "verify_command": "ripr agent verify --root . --json",
            "repair_command": command,
        },
    }));
    require_equal(with.repair_command.as_deref(), Some(command), "carried")?;

    let without = review_card_route_facts(&json!({
        "seam_id": "seam-a",
        "gap_state": "actionable",
        "llm_guidance": {
            "prompt": "p",
            "command": "ripr agent brief --root . --seam-id seam-a --json",
            "verify_command": "ripr agent verify --root . --json",
        },
    }));
    require_equal(without.repair_command, None, "not derived from seam_id")?;

    let mut candidate = complete_candidate();
    candidate.route_facts.repair_command = None;
    require(
        gate_repair_route_is_complete(&candidate),
        "a missing repair start must not make the route incomplete",
    )
}

#[test]
fn review_card_outcome_step_is_carried_without_changing_completeness() -> Result<(), String> {
    let command = "ripr check --root . --mode draft --format json > target/ripr/workflow/analysis-outcome.json";
    for supplied in [None, Some(command)] {
        let mut item = json!({"llm_guidance": {}});
        if let Some(command) = supplied {
            item["llm_guidance"]["analysis_outcome_command"] = json!(command);
        }
        let facts = review_card_route_facts(&item);
        require_equal(
            facts.analysis_outcome_command.as_deref(),
            supplied,
            "carried outcome",
        )?;
        let mut candidate = complete_candidate();
        candidate.route_facts.analysis_outcome_command = facts.analysis_outcome_command;
        require(
            gate_repair_route_is_complete(&candidate),
            "optional outcome must not change completeness",
        )?;
        let route = build_gate_repair_route(&candidate);
        let value = super::super::presentation::repair_route_json(&route);
        match supplied {
            Some(command) => require_equal(
                value
                    .get("analysis_outcome_command")
                    .and_then(Value::as_str),
                Some(command),
                "rendered outcome",
            )?,
            None => require(
                value.get("analysis_outcome_command").is_none(),
                "older route must omit outcome",
            )?,
        }
    }
    Ok(())
}

#[test]
fn complete_route_projects_existing_identity_and_exact_inspection_command() -> Result<(), String> {
    let candidate = complete_candidate();
    let route = build_gate_repair_route(&candidate);

    require_equal(
        route.canonical_gap_id.as_deref(),
        Some("gap:shared"),
        "canonical gap id",
    )?;
    require_equal(route.seam_id.as_deref(), Some("seam-a"), "seam id")?;
    require_equal(
        route.inspection_command.as_deref(),
        Some("ripr agent brief --root . --seam-id seam-a --json"),
        "inspection command",
    )?;
    require_equal(
        route.authority_boundary.as_str(),
        GATE_REPAIR_AUTHORITY_BOUNDARY,
        "authority boundary",
    )?;
    require_equal(route.limitation, None, "limitation")?;
    require(
        gate_repair_route_is_complete(&candidate),
        "complete candidate should produce a complete route",
    )
}

#[test]
fn incomplete_route_names_missing_fields_without_fabricating_fallbacks() -> Result<(), String> {
    let mut candidate = complete_candidate();
    candidate.route_facts.canonical_gap_id = None;
    candidate.route_facts.seam_id = None;
    candidate.route_facts.receipt_command = None;

    let route = build_gate_repair_route(&candidate);
    let limitation = route
        .limitation
        .as_ref()
        .ok_or_else(|| "limitation is required".to_string())?;

    require_equal(route.canonical_gap_id, None, "canonical gap id")?;
    require_equal(route.seam_id, None, "seam id")?;
    require_equal(limitation.kind, INCOMPLETE_REPAIR_ROUTE, "limitation kind")?;
    require_equal(
        limitation.missing_fields.clone(),
        vec![
            "canonical_gap_id".to_string(),
            "seam_id".to_string(),
            "receipt_command".to_string(),
        ],
        "missing fields",
    )?;
    require(
        !gate_repair_route_is_complete(&candidate),
        "incomplete candidate must not produce a complete route",
    )
}

fn proposed_card(
    proposal_kind: &str,
    file: &str,
    owner: &str,
    provenance: &str,
) -> Result<Value, String> {
    let mut item = current_review_item()?;
    let related = item
        .pointer_mut("/suggested_test/related_test")
        .ok_or_else(|| "current review fixture lacks related test".to_string())?;
    *related = Value::Null;
    let suggested = item
        .get_mut("suggested_test")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "current review fixture lacks suggested_test".to_string())?;
    suggested.insert(
        "proposed_target".to_string(),
        json!({
            "proposal_kind": proposal_kind,
            "file": file,
            "owner": owner,
            "provenance": provenance,
        }),
    );
    Ok(item)
}

#[test]
fn proposed_inline_unit_target_projects_as_proposed_kind() -> Result<(), String> {
    let item = proposed_card(
        "inline_unit",
        "src/lib.rs",
        "pricing::loyalty_price",
        "producer_owned",
    )?;
    let facts = normalize_route_source(GateRouteSource::ReviewCard(&item));
    let repair_target = facts.repair_target.clone();
    require_equal(
        repair_target.clone(),
        Some(GateRepairTarget::Proposed {
            proposal_kind: "inline_unit".to_string(),
            file: "src/lib.rs".to_string(),
            owner: "pricing::loyalty_price".to_string(),
        }),
        "proposed inline unit",
    )?;
    let mut candidate = complete_candidate();
    candidate.route_facts.repair_target = repair_target;
    let rendered =
        crate::output::gate::presentation::repair_route_json(&build_gate_repair_route(&candidate));
    require_equal(
        rendered.pointer("/repair_target/kind"),
        Some(&Value::String("proposed".to_string())),
        "rendered kind",
    )?;
    require_equal(
        rendered.pointer("/repair_target/proposal_kind"),
        Some(&Value::String("inline_unit".to_string())),
        "rendered proposal kind",
    )
}

#[test]
fn proposed_integration_target_projects_as_proposed_kind() -> Result<(), String> {
    let item = proposed_card(
        "integration",
        "tests/loyalty_price.rs",
        "pricing::loyalty_price",
        "producer_owned",
    )?;
    let facts = normalize_route_source(GateRouteSource::ReviewCard(&item));
    require_equal(
        facts.repair_target,
        Some(GateRepairTarget::Proposed {
            proposal_kind: "integration".to_string(),
            file: "tests/loyalty_price.rs".to_string(),
            owner: "pricing::loyalty_price".to_string(),
        }),
        "proposed integration",
    )
}

#[test]
fn no_proposal_stays_missing_repair_target() -> Result<(), String> {
    let mut item = current_review_item()?;
    let related = item
        .pointer_mut("/suggested_test/related_test")
        .ok_or_else(|| "current review fixture lacks related test".to_string())?;
    *related = Value::Null;
    let facts = normalize_route_source(GateRouteSource::ReviewCard(&item));
    require_equal(facts.repair_target, None, "no proposal stays missing")?;

    let mut candidate = complete_candidate();
    candidate.route_facts.repair_target = None;
    require(
        !gate_repair_route_is_complete(&candidate),
        "a missing proposal must keep repair_target missing",
    )?;
    let route = build_gate_repair_route(&candidate);
    let limitation = route
        .limitation
        .as_ref()
        .ok_or_else(|| "limitation is required".to_string())?;
    require(
        limitation
            .missing_fields
            .iter()
            .any(|field| field == "repair_target"),
        "missing repair_target must be named",
    )
}

#[test]
fn existing_related_test_wins_over_proposed_target() -> Result<(), String> {
    let mut item = proposed_card(
        "integration",
        "tests/loyalty_price.rs",
        "pricing::loyalty_price",
        "producer_owned",
    )?;
    let related = item
        .pointer_mut("/suggested_test/related_test")
        .ok_or_else(|| "proposed card lost related_test".to_string())?;
    *related = json!({
        "name": "discounted_total_boundary",
        "file": "tests/pricing.rs",
        "line": 12
    });
    let facts = normalize_route_source(GateRouteSource::ReviewCard(&item));
    require_equal(
        facts.repair_target,
        Some(GateRepairTarget::RelatedTest {
            name: "discounted_total_boundary".to_string(),
            file: "tests/pricing.rs".to_string(),
            line: 12,
        }),
        "existing related test wins",
    )
}

#[test]
fn proposed_target_fail_closed_without_governed_proposal() -> Result<(), String> {
    for (kind, file, owner, provenance) in [
        (
            "unit",
            "src/lib.rs",
            "pricing::loyalty_price",
            "producer_owned",
        ),
        (
            "inline_unit",
            "",
            "pricing::loyalty_price",
            "producer_owned",
        ),
        ("inline_unit", "src/lib.rs", "", "producer_owned"),
        (
            "inline_unit",
            "src/lib.rs",
            "pricing::loyalty_price",
            "inferred",
        ),
        ("inline_unit", "src/lib.rs", "pricing::loyalty_price", ""),
    ] {
        let item = proposed_card(kind, file, owner, provenance)?;
        let facts = normalize_route_source(GateRouteSource::ReviewCard(&item));
        require_equal(
            facts.repair_target,
            None,
            &format!("ungoverned {kind}/{file}/{owner}/{provenance}"),
        )?;
    }
    let mut item = current_review_item()?;
    let related = item
        .pointer_mut("/suggested_test/related_test")
        .ok_or_else(|| "current review fixture lacks related test".to_string())?;
    *related = Value::Null;
    let suggested = item
        .get_mut("suggested_test")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "current review fixture lacks suggested_test".to_string())?;
    suggested.insert(
        "recommended_file".to_string(),
        Value::String("tests/loyalty_price.rs".to_string()),
    );
    let facts = normalize_route_source(GateRouteSource::ReviewCard(&item));
    require_equal(
        facts.repair_target,
        None,
        "recommended_file is not a governed proposal",
    )
}

#[test]
fn gap_record_no_proposal_stays_missing_repair_target() -> Result<(), String> {
    let record = GapRecord {
        repair_route: Some(GapRepairRoute::default()),
        ..GapRecord::default()
    };
    let facts = normalize_route_source(GateRouteSource::GapRecord(&record));
    require_equal(
        facts.repair_target,
        None,
        "gap-ledger no proposal stays missing",
    )
}

#[test]
fn gap_record_proposed_target_fail_closed_without_governed_proposal() -> Result<(), String> {
    for (proposal_kind, file, owner, provenance) in [
        (
            "unit",
            "src/lib.rs",
            "pricing::loyalty_price",
            Some("producer_owned"),
        ),
        (
            "inline_unit",
            "",
            "pricing::loyalty_price",
            Some("producer_owned"),
        ),
        ("inline_unit", "src/lib.rs", "", Some("producer_owned")),
        (
            "inline_unit",
            "src/lib.rs",
            "pricing::loyalty_price",
            Some("inferred"),
        ),
        ("inline_unit", "src/lib.rs", "pricing::loyalty_price", None),
    ] {
        let record = GapRecord {
            repair_route: Some(GapRepairRoute {
                proposed_target: Some(
                    crate::output::gap_decision_ledger::GapProposedRepairTarget {
                        proposal_kind: proposal_kind.to_string(),
                        file: file.to_string(),
                        owner: owner.to_string(),
                        provenance: provenance.map(ToString::to_string),
                    },
                ),
                ..GapRepairRoute::default()
            }),
            ..GapRecord::default()
        };
        let facts = normalize_route_source(GateRouteSource::GapRecord(&record));
        require_equal(
            facts.repair_target,
            None,
            &format!("ungoverned gap {proposal_kind}/{file}/{owner}/{provenance:?}"),
        )?;
    }
    Ok(())
}

#[test]
fn gap_record_proposed_target_projects_when_no_existing_test() -> Result<(), String> {
    let record = GapRecord {
        canonical_gap_id: "gap:shared".to_string(),
        gap_state: "actionable".to_string(),
        repair_route: Some(GapRepairRoute {
            proposed_target: Some(
                crate::output::gap_decision_ledger::GapProposedRepairTarget {
                    proposal_kind: "integration".to_string(),
                    file: "tests/loyalty_price.rs".to_string(),
                    owner: "pricing::loyalty_price".to_string(),
                    provenance: Some("producer_owned".to_string()),
                },
            ),
            ..GapRepairRoute::default()
        }),
        ..GapRecord::default()
    };
    let facts = normalize_route_source(GateRouteSource::GapRecord(&record));
    require_equal(
        facts.repair_target,
        Some(GateRepairTarget::Proposed {
            proposal_kind: "integration".to_string(),
            file: "tests/loyalty_price.rs".to_string(),
            owner: "pricing::loyalty_price".to_string(),
        }),
        "gap-ledger proposed target",
    )
}

#[test]
fn gap_record_existing_test_wins_over_proposed_target() -> Result<(), String> {
    let record = GapRecord {
        repair_route: Some(GapRepairRoute {
            related_test: Some("dispatches_ready_event".to_string()),
            target_file: Some("crates/foo/tests/dispatch.rs".to_string()),
            target_line: Some(42),
            proposed_target: Some(
                crate::output::gap_decision_ledger::GapProposedRepairTarget {
                    proposal_kind: "inline_unit".to_string(),
                    file: "src/lib.rs".to_string(),
                    owner: "foo::dispatch".to_string(),
                    provenance: Some("producer_owned".to_string()),
                },
            ),
            ..GapRepairRoute::default()
        }),
        ..GapRecord::default()
    };
    let facts = normalize_route_source(GateRouteSource::GapRecord(&record));
    require_equal(
        facts.repair_target,
        Some(GateRepairTarget::RelatedTest {
            name: "dispatches_ready_event".to_string(),
            file: "crates/foo/tests/dispatch.rs".to_string(),
            line: 42,
        }),
        "gap-ledger existing test wins",
    )
}

#[test]
fn explicit_production_caller_is_a_valid_tagged_target() -> Result<(), String> {
    let mut item = current_review_item()?;
    let related = item
        .pointer_mut("/suggested_test/related_test")
        .ok_or_else(|| "current review fixture lacks related test".to_string())?;
    *related = Value::Null;
    let object = item
        .as_object_mut()
        .ok_or_else(|| "current review card is not an object".to_string())?;
    object.insert(
        "production_caller".to_string(),
        json!({
            "owner": "foo::dispatch",
            "file": "crates/foo/src/lib.rs",
            "line": 88
        }),
    );

    let facts = normalize_route_source(GateRouteSource::ReviewCard(&item));

    require_equal(
        facts.repair_target,
        Some(GateRepairTarget::ProductionCaller {
            owner: "foo::dispatch".to_string(),
            file: Some("crates/foo/src/lib.rs".to_string()),
            line: Some(88),
        }),
        "tagged production caller",
    )
}

#[test]
fn current_review_fixture_projects_complete_route_without_renderer_inference() -> Result<(), String>
{
    let item = current_review_item()?;
    let expected_command = item
        .pointer("/llm_guidance/command")
        .and_then(Value::as_str)
        .ok_or_else(|| "current review fixture lacks llm_guidance.command".to_string())?;
    let candidate = crate::output::gate::candidate_from_guidance_item("comments", &item, false);
    let route = build_gate_repair_route(&candidate);
    let rendered = crate::output::gate::presentation::repair_route_json(&route);

    require_equal(
        rendered.get("canonical_gap_id"),
        Some(&Value::String("gap:dedf923a13a00573".to_string())),
        "rendered canonical gap id",
    )?;
    require_equal(
        rendered.get("seam_id"),
        Some(&Value::String("8f7fa8644fd12280".to_string())),
        "rendered seam id",
    )?;
    require_equal(
        rendered.pointer("/repair_target/file"),
        Some(&Value::String("tests/pricing.rs".to_string())),
        "rendered related test file",
    )?;
    require_equal(
        rendered.get("inspection_command"),
        Some(&Value::String(expected_command.to_string())),
        "producer-owned inspection command",
    )?;
    require_equal(
        rendered.get("changed_owner"),
        Some(&Value::String("pricing::discounted_total".to_string())),
        "changed owner",
    )?;
    require_equal(
        rendered.pointer("/repair_target/kind"),
        Some(&Value::String("related_test".to_string())),
        "predicate repair target kind",
    )?;
    require_equal(
        rendered.get("limitation"),
        Some(&Value::Null),
        "rendered limitation",
    )?;
    require(
        crate::output::gate::candidate_is_policy_eligible(&candidate),
        "complete PR-guidance route should remain policy eligible",
    )
}

#[test]
fn same_line_seams_keep_distinct_producer_owned_inspection_commands() -> Result<(), String> {
    let first = current_review_item()?;
    let mut second = first.clone();
    let seam_id = second
        .get_mut("seam_id")
        .ok_or_else(|| "current review fixture lacks seam_id".to_string())?;
    *seam_id = Value::String("second-seam-on-line-88".to_string());
    let command = second
        .pointer_mut("/llm_guidance/command")
        .ok_or_else(|| "current review fixture lacks llm_guidance.command".to_string())?;
    *command = Value::String(
        "ripr agent brief --root . --seam-id second-seam-on-line-88 --json".to_string(),
    );

    let first_facts = normalize_route_source(GateRouteSource::ReviewCard(&first));
    let second_facts = normalize_route_source(GateRouteSource::ReviewCard(&second));

    require_equal(
        first.pointer("/placement/line"),
        second.pointer("/placement/line"),
        "shared source line",
    )?;
    require(
        first_facts.inspection_command != second_facts.inspection_command,
        "same-line seams must retain distinct exact inspection commands",
    )
}

#[test]
fn generic_gap_record_evidence_ids_do_not_become_seam_identity() -> Result<(), String> {
    let record = GapRecord {
        canonical_gap_id: "gap:shared".to_string(),
        gap_state: "actionable".to_string(),
        anchor: Some(GapAnchor {
            file: Some("crates/foo/src/lib.rs".to_string()),
            line: Some(88),
            owner: Some("foo::dispatch".to_string()),
            ..GapAnchor::default()
        }),
        evidence_ids: vec!["evidence:generic-first-entry".to_string()],
        repair_route: Some(GapRepairRoute {
            changed_behavior: Some("caller emits Event::Ready".to_string()),
            missing_discriminator: Some("call observation for Event::Ready".to_string()),
            assertion_shape: Some("assert exact emitted event".to_string()),
            related_test: Some("dispatches_ready_event".to_string()),
            target_file: Some("crates/foo/tests/dispatch.rs".to_string()),
            target_line: Some(42),
            ..GapRepairRoute::default()
        }),
        verification_commands: vec!["cargo test -p foo dispatches_ready_event".to_string()],
        receipt_command: Some("ripr receipt write --gap gap:shared".to_string()),
        ..GapRecord::default()
    };

    let candidate = crate::output::gate::candidate_from_gap_record(&record);
    let route = build_gate_repair_route(&candidate);
    let limitation = route
        .limitation
        .as_ref()
        .ok_or_else(|| "gap-record route should be limited".to_string())?;

    require_equal(route.seam_id, None, "gap-record seam id")?;
    require(
        limitation
            .missing_fields
            .iter()
            .any(|field| field == "seam_id"),
        "generic evidence identity must leave seam_id missing",
    )
}

#[test]
fn blank_gap_record_commands_render_as_null_and_remain_missing() -> Result<(), String> {
    let record = GapRecord {
        verification_commands: vec!["   ".to_string()],
        receipt_command: Some("\t".to_string()),
        ..GapRecord::default()
    };
    let candidate = crate::output::gate::candidate_from_gap_record(&record);
    let route = build_gate_repair_route(&candidate);
    let rendered = crate::output::gate::presentation::repair_route_json(&route);
    let limitation = route
        .limitation
        .as_ref()
        .ok_or_else(|| "blank commands must keep the route limited".to_string())?;

    require_equal(
        rendered.get("verify_command"),
        Some(&Value::Null),
        "blank verify command",
    )?;
    require_equal(
        rendered.get("receipt_command"),
        Some(&Value::Null),
        "blank receipt command",
    )?;
    require(
        limitation
            .missing_fields
            .iter()
            .any(|field| field == "verify_command"),
        "blank verify command must be named missing",
    )?;
    require(
        limitation
            .missing_fields
            .iter()
            .any(|field| field == "receipt_command"),
        "blank receipt command must be named missing",
    )
}

/// #4307 (written non-claim fork): a gap record carrying the canonical
/// evidence-record pair must keep that pair verbatim through the gate
/// gap-record route — the advisory Direct pilot-snapshot verify and the
/// receipt that reads the workflow loop's verify artifact. The route must
/// not gain a redirect: record-backed packets are verify-execute's
/// producer-owned input, and its authority executes Direct leaf verify
/// routes only.
#[test]
fn gap_record_carry_keeps_the_direct_verify_and_the_receipt_input() -> Result<(), String> {
    let verify = "ripr agent verify --root . --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json";
    let receipt = crate::agent::loop_commands::agent_receipt_command(
        ".",
        crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT,
        "seam-pricing-threshold",
        Some(crate::agent::loop_commands::WORKFLOW_AGENT_RECEIPT_ARTIFACT),
    );
    let record = GapRecord {
        verification_commands: vec![verify.to_string()],
        receipt_command: Some(receipt),
        ..GapRecord::default()
    };
    let candidate = crate::output::gate::candidate_from_gap_record(&record);
    let route = build_gate_repair_route(&candidate);
    let rendered = crate::output::gate::presentation::repair_route_json(&route);

    let carried_verify = rendered
        .get("verify_command")
        .and_then(Value::as_str)
        .ok_or_else(|| "gap-record route must carry the record verify command".to_string())?;
    let carried_receipt = rendered
        .get("receipt_command")
        .and_then(Value::as_str)
        .ok_or_else(|| "gap-record route must carry the record receipt command".to_string())?;

    require(
        carried_verify == verify,
        "gate gap-record route must carry the record verify display verbatim",
    )?;
    require(
        !carried_verify.contains('>'),
        "the carried verify display must stay Direct (no redirect): {carried_verify}",
    )?;
    let verify_json_at = carried_receipt
        .split("--verify-json ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .ok_or_else(|| "carried receipt must name its verify-json input".to_string())?;
    require(
        verify_json_at == crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT,
        "carried receipt must read the workflow verify artifact",
    )
}

#[test]
fn incomplete_route_is_advisory_only_and_renders_named_limitation() -> Result<(), String> {
    let item = current_review_item()?;
    let mut candidate = crate::output::gate::candidate_from_guidance_item("comments", &item, false);
    candidate.route_facts.verify_command = None;

    let route = build_gate_repair_route(&candidate);
    let rendered = crate::output::gate::presentation::repair_route_json(&route);

    require(
        !crate::output::gate::candidate_is_policy_eligible(&candidate),
        "incomplete route must fail closed out of policy eligibility",
    )?;
    require_equal(
        rendered.pointer("/limitation/kind"),
        Some(&Value::String(INCOMPLETE_REPAIR_ROUTE.to_string())),
        "limitation kind",
    )?;
    require_equal(
        rendered.pointer("/limitation/missing_fields"),
        Some(&json!(["verify_command"])),
        "limitation missing fields",
    )
}
