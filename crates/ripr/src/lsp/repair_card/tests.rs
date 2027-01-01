#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use crate::domain::REPAIR_CARD_SCHEMA_VERSION;

fn digest_fixture_card() -> RepairCardV1 {
    // Reuse the pure assembly fixture shape through the shared builder so
    // the hover projection is tested against a real card, not a hand-drawn
    // shell. Facts come from `app::repair_card_handoff`'s own test
    // helpers via a minimal local replica: only the fields the hover
    // section reads are exercised here.
    RepairCardV1 {
        schema_version: REPAIR_CARD_SCHEMA_VERSION.to_string(),
        repair_card_id: "card-digest".to_string(),
        snapshot: crate::domain::RepairCardSnapshot {
            workspace_identity: "workspace:demo".to_string(),
            repository_head: "abc123".to_string(),
            currentness: crate::domain::RepairCardSnapshotCurrentness::Current,
        },
        subject: crate::domain::RepairCardSubject {
            seam_id: "seam:demo".to_string(),
            canonical_gap_id: Some("gap:demo".to_string()),
            seam_content_gap_id: None,
            finding_id: Some("probe:demo".to_string()),
        },
        instruction: crate::domain::FixInstructionSummary {
            state: crate::domain::FixInstructionState::FixSiteReady,
            has_fix_site: true,
            has_suggested_assertion: false,
            limitation_kinds: Vec::new(),
            instruction_semantic_id: None,
            instruction_instance_id: None,
        },
        readiness: crate::domain::RepairCardReadinessFacts {
            repair_ready: true,
            required_evidence: Vec::new(),
            present_evidence: Vec::new(),
            missing_evidence: Vec::new(),
        },
        changed_behavior: "expr".to_string(),
        exact_blocker: None,
        selected_target: None,
        assertion_goal: None,
        assertion_goal_detail: None,
        candidate_value: None,
        allowed_files: Vec::new(),
        forbidden_files: Vec::new(),
        done_when: crate::domain::RepairCardDoneWhen {
            static_movement: crate::domain::StaticMovementGoal::ClosedBySelectedRoute,
            focused_test_execution: crate::domain::FocusedExecutionGoal::ExplicitlyNotRun,
            edit_cage: crate::domain::EditCageGoal::Compliant,
            mutation_confirmation: crate::domain::MutationConfirmationGoal::NotRequested,
            currentness: crate::domain::CardCurrentnessGoal::Current,
        },
        stop_conditions: Vec::new(),
        next_action: Some(crate::domain::RepairCardCommandRef {
            command_id: crate::testing::fixture_command_id("ripr:agent:packet"),
            role: "inspection".to_string(),
            display: "ripr agent packet --root . --seam-id seam:demo --json".to_string(),
        }),
        canonical_next_action: None,
        selected_basis: None,
        rejected_alternatives: Vec::new(),
        attempt: None,
        claim_boundary: crate::domain::REPAIR_CARD_CLAIM_BOUNDARY.to_string(),
        limitations: Vec::new(),
        detail_references: vec![
            crate::domain::RepairCardDetailRef {
                family: crate::domain::RepairCardDetailFamily::CanonicalPacket,
                state: RepairCardDetailState::Current,
                route: Some("ripr agent packet --seam-id seam:demo --json".to_string()),
                unavailable_reason: None,
                detail_digest: "digest-a".to_string(),
                omitted_bytes: 100,
                ordinal: 0,
                omission_class: crate::domain::RepairCardOmissionClass::AuthorityOwnedDetail,
            },
            crate::domain::RepairCardDetailRef {
                family: crate::domain::RepairCardDetailFamily::RepairAttemptStatus,
                state: RepairCardDetailState::Stale,
                route: Some("ripr agent status --json".to_string()),
                unavailable_reason: None,
                detail_digest: "digest-b".to_string(),
                omitted_bytes: 50,
                ordinal: 1,
                omission_class: crate::domain::RepairCardOmissionClass::AuthorityOwnedDetail,
            },
            crate::domain::RepairCardDetailRef {
                family: crate::domain::RepairCardDetailFamily::MutationCalibration,
                state: RepairCardDetailState::Unavailable,
                route: None,
                unavailable_reason: Some("none produced".to_string()),
                detail_digest: String::new(),
                omitted_bytes: 0,
                ordinal: 2,
                omission_class: crate::domain::RepairCardOmissionClass::Unavailable,
            },
        ],
        detail_summary: crate::domain::RepairCardDetailSummary::default(),
        complete_evidence_digest: String::new(),
    }
}

#[test]
fn hover_lines_project_identity_state_next_action_and_detail_counts() -> Result<(), String> {
    let card = digest_fixture_card();
    let lines = repair_card_hover_lines(&card);
    let text = lines.join("\n");
    if !text.contains("## Repair card") {
        return Err("hover section missing its heading".to_string());
    }
    if !text.contains("Card: `card-digest`") {
        return Err("hover section must name the canonical card identity".to_string());
    }
    if !text.contains("Instruction: `fix_site_ready`") {
        return Err("hover section must project the typed instruction state".to_string());
    }
    if !text.contains("ripr agent packet --root . --seam-id seam:demo --json") {
        return Err("hover section must name the card's next action".to_string());
    }
    if !text.contains("1 current · 1 stale · 1 unavailable · 0 other of 3 families") {
        return Err("hover section must count detail availability per state".to_string());
    }
    Ok(())
}

#[test]
fn next_action_with_a_backtick_stays_inside_its_code_span() -> Result<(), String> {
    let mut card = digest_fixture_card();
    let action = card.next_action.as_mut().ok_or("fixture has no action")?;
    action.display = "ripr agent verify --root 'a`[x](https://example.invalid)'".to_string();
    let text = repair_card_hover_lines(&card).join("\n");
    assert!(
        text.contains("Next action: ``ripr agent verify --root 'a`[x](https://example.invalid)'``"),
        "{text}"
    );
    Ok(())
}

#[test]
fn unavailable_instruction_projects_no_route_and_no_next_action() -> Result<(), String> {
    let mut card = digest_fixture_card();
    card.instruction.state = crate::domain::FixInstructionState::Unavailable;
    card.next_action = None;
    let lines = repair_card_hover_lines(&card);
    let text = lines.join("\n");
    if !text.contains("Instruction: `unavailable`") {
        return Err("unavailable instruction must keep its typed state".to_string());
    }
    if !text.contains("Next action: none (no producer-owned route)") {
        return Err("unavailable instruction must not present a next action".to_string());
    }
    Ok(())
}

#[test]
fn limited_route_gate_projects_closed_next_action_without_strengthening() -> Result<(), String> {
    let mut card = digest_fixture_card();
    // A ready instruction whose route gate closed keeps the state honest
    // and names the closure instead of inventing a route.
    card.next_action = None;
    let lines = repair_card_hover_lines(&card);
    let text = lines.join("\n");
    if !text.contains("Instruction: `fix_site_ready`") {
        return Err("a closed route gate must not weaken the instruction state".to_string());
    }
    if !text.contains("Next action: none (route gate closed)") {
        return Err("a closed route gate must be named as closed".to_string());
    }
    Ok(())
}

#[test]
fn state_wire_name_serializes_without_reinterpretation() -> Result<(), String> {
    if state_wire_name(&FixInstructionState::FixSiteReady) != "fix_site_ready" {
        return Err("fix_site_ready spelling drifted".to_string());
    }
    if state_wire_name(&RepairCardDetailState::Unavailable) != "unavailable" {
        return Err("unavailable spelling drifted".to_string());
    }
    Ok(())
}
