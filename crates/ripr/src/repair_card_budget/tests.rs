#![cfg(not(ripr_lib_test_skip = "repair_card_budget"))]
use super::*;
use crate::domain::{
    CardCurrentnessGoal, EditCageGoal, FixInstructionState, FixInstructionSummary,
    FocusedExecutionGoal, MutationConfirmationGoal, REPAIR_CARD_CLAIM_BOUNDARY,
    REPAIR_CARD_SCHEMA_VERSION, RepairCardDoneWhen, RepairCardReadinessFacts, RepairCardSnapshot,
    RepairCardSnapshotCurrentness, RepairCardSubject, StaticMovementGoal,
};

fn minimal_card() -> RepairCardV1 {
    RepairCardV1 {
        schema_version: REPAIR_CARD_SCHEMA_VERSION.to_string(),
        repair_card_id: String::new(),
        snapshot: RepairCardSnapshot {
            workspace_identity: "workspace:demo".to_string(),
            repository_head: "abc123".to_string(),
            currentness: RepairCardSnapshotCurrentness::Current,
        },
        subject: RepairCardSubject {
            seam_id: "seam:demo".to_string(),
            canonical_gap_id: None,
            seam_content_gap_id: None,
            finding_id: None,
        },
        instruction: FixInstructionSummary {
            state: FixInstructionState::FixSiteReady,
            has_fix_site: true,
            has_suggested_assertion: false,
            limitation_kinds: Vec::new(),
            instruction_semantic_id: None,
            instruction_instance_id: None,
        },
        readiness: RepairCardReadinessFacts {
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
        done_when: RepairCardDoneWhen {
            static_movement: StaticMovementGoal::ClosedBySelectedRoute,
            focused_test_execution: FocusedExecutionGoal::VerifiedPass,
            edit_cage: EditCageGoal::Compliant,
            mutation_confirmation: MutationConfirmationGoal::NotRequested,
            currentness: CardCurrentnessGoal::Current,
        },
        stop_conditions: Vec::new(),
        next_action: None,
        canonical_next_action: None,
        selected_basis: None,
        rejected_alternatives: Vec::new(),
        attempt: None,
        claim_boundary: REPAIR_CARD_CLAIM_BOUNDARY.to_string(),
        limitations: Vec::new(),
        detail_references: Vec::new(),
        detail_summary: RepairCardDetailSummary::default(),
        complete_evidence_digest: String::new(),
    }
}

fn json(text: &str) -> serde_json::Value {
    serde_json::json!({ "note": text })
}

fn all_family_sources() -> Vec<RepairCardDetailSource> {
    vec![
        RepairCardDetailSource::current(
            RepairCardDetailFamily::WitnessStageEvidence,
            "workspace:demo/probe/witness",
            json("witness"),
        ),
        RepairCardDetailSource::current(
            RepairCardDetailFamily::FixInstruction,
            "workspace:demo/instruction/full",
            json("instruction"),
        ),
        RepairCardDetailSource::unavailable(
            RepairCardDetailFamily::MutationCalibration,
            "mutation calibration authority does not serve this seam",
        ),
        RepairCardDetailSource::current(
            RepairCardDetailFamily::CanonicalPacket,
            "workspace:demo/packet/canonical",
            json("packet"),
        ),
        RepairCardDetailSource {
            family: RepairCardDetailFamily::RelatedTestCandidates,
            state: RepairCardDetailState::Stale,
            route: Some("workspace:demo/tests/related".to_string()),
            unavailable_reason: None,
            content: json("related"),
        },
        RepairCardDetailSource {
            family: RepairCardDetailFamily::LimitationDetail,
            state: RepairCardDetailState::Malformed,
            route: Some("workspace:demo/limitation/detail".to_string()),
            unavailable_reason: None,
            content: json("limitation"),
        },
        RepairCardDetailSource {
            family: RepairCardDetailFamily::RepairAttemptStatus,
            state: RepairCardDetailState::WrongRoot,
            route: Some("workspace:other/attempt/status".to_string()),
            unavailable_reason: None,
            content: json("attempt"),
        },
        RepairCardDetailSource {
            family: RepairCardDetailFamily::FocusedProofReceipt,
            state: RepairCardDetailState::Missing,
            route: Some("workspace:demo/receipt/focused".to_string()),
            unavailable_reason: None,
            content: serde_json::Value::Null,
        },
        RepairCardDetailSource::current(
            RepairCardDetailFamily::StaticMovement,
            "workspace:demo/movement/detail",
            json("movement"),
        ),
    ]
}

#[test]
fn detail_family_ordering_borrows_original_sources() -> Result<(), String> {
    let mut sources = all_family_sources();
    sources.reverse();
    let ordered = sources.to_vec_sorted_by_family()?;
    let expected = [
        RepairCardDetailFamily::CanonicalPacket,
        RepairCardDetailFamily::FixInstruction,
        RepairCardDetailFamily::FocusedProofReceipt,
        RepairCardDetailFamily::LimitationDetail,
        RepairCardDetailFamily::MutationCalibration,
        RepairCardDetailFamily::RelatedTestCandidates,
        RepairCardDetailFamily::RepairAttemptStatus,
        RepairCardDetailFamily::StaticMovement,
        RepairCardDetailFamily::WitnessStageEvidence,
    ];
    assert_eq!(ordered.len(), expected.len());
    for (source, family) in ordered.iter().zip(expected) {
        let source: &RepairCardDetailSource = source;
        assert_eq!(source.family, family);
        let original = sources
            .iter()
            .find(|original| original.family == family)
            .ok_or_else(|| format!("fixture is missing detail family {family:?}"))?;
        assert!(
            std::ptr::eq(source, original),
            "sorting must borrow {family:?} rather than clone its evidence"
        );
    }
    Ok(())
}

#[test]
fn default_budget_routes_every_family_in_deterministic_order() -> Result<(), String> {
    let mut card = minimal_card();
    let sources = all_family_sources();
    apply_repair_card_budget(&mut card, &sources, &RepairCardBudget::default())?;

    let keys = card
        .detail_references
        .iter()
        .map(|reference| family_key(reference.family))
        .collect::<Vec<_>>();
    let mut sorted = keys.clone();
    sorted.sort();
    if keys != sorted {
        return Err(format!(
            "references are not in deterministic family order: {keys:?}"
        ));
    }
    for (ordinal, reference) in card.detail_references.iter().enumerate() {
        if reference.ordinal != ordinal {
            return Err(format!(
                "reference {} carries ordinal {}, expected {ordinal}",
                family_key(reference.family),
                reference.ordinal
            ));
        }
    }
    if card.detail_summary.referenced_items != 8 || card.detail_summary.unavailable_items != 1 {
        return Err(format!(
            "unexpected accounting: {} referenced, {} unavailable",
            card.detail_summary.referenced_items, card.detail_summary.unavailable_items
        ));
    }
    if card.detail_summary.budget_version != crate::domain::REPAIR_CARD_BUDGET_VERSION {
        return Err("summary does not name the budget version".to_string());
    }
    let packet = card
        .detail_references
        .iter()
        .find(|reference| reference.family == RepairCardDetailFamily::CanonicalPacket)
        .ok_or_else(|| "canonical packet reference missing".to_string())?;
    if packet.omission_class != RepairCardOmissionClass::NotEmbeddable {
        return Err("canonical packet must stay not-embeddable".to_string());
    }
    let calibration = card
        .detail_references
        .iter()
        .find(|reference| reference.family == RepairCardDetailFamily::MutationCalibration)
        .ok_or_else(|| "mutation calibration reference missing".to_string())?;
    if calibration.omission_class != RepairCardOmissionClass::Unavailable {
        return Err("unavailable family lost its omission class".to_string());
    }
    if calibration.route.is_some() || calibration.unavailable_reason.is_none() {
        return Err("unavailable family must carry a reason and no route".to_string());
    }
    let mut classes = card.detail_summary.omission_classes.clone();
    classes.sort();
    classes.dedup();
    if classes != card.detail_summary.omission_classes {
        return Err("omission classes are not sorted and deduplicated".to_string());
    }
    if card.detail_summary.selected_bytes > crate::domain::DEFAULT_REPAIR_CARD_MAX_SERIALIZED_BYTES
    {
        return Err("card exceeded the reviewed byte bound".to_string());
    }
    Ok(())
}

#[test]
fn byte_accounting_measures_the_actual_normalized_representation() -> Result<(), String> {
    let mut card = minimal_card();
    let content = json("abc");
    let expected = serde_json::to_string(&content)
        .map_err(|error| error.to_string())?
        .len();
    apply_repair_card_budget(
        &mut card,
        &[RepairCardDetailSource::current(
            RepairCardDetailFamily::WitnessStageEvidence,
            "workspace:demo/probe/witness",
            content,
        )],
        &RepairCardBudget::default(),
    )?;
    let reference = &card.detail_references[0];
    if reference.omitted_bytes != expected {
        return Err(format!(
            "omitted bytes {} do not match the normalized representation {expected}",
            reference.omitted_bytes
        ));
    }
    if card.detail_summary.omitted_bytes != expected {
        return Err("summary omitted bytes do not match the reference".to_string());
    }
    if card.detail_summary.complete_bytes != card.detail_summary.selected_bytes + expected {
        return Err("complete bytes are not selected + omitted".to_string());
    }
    Ok(())
}

#[test]
fn oversized_single_detail_stays_bounded_and_visible() -> Result<(), String> {
    let mut card = minimal_card();
    let large = "x".repeat(1024 * 1024 + 7);
    let content = json(&large);
    let expected = serde_json::to_string(&content)
        .map_err(|error| error.to_string())?
        .len();
    apply_repair_card_budget(
        &mut card,
        &[RepairCardDetailSource::current(
            RepairCardDetailFamily::WitnessStageEvidence,
            "workspace:demo/probe/witness",
            content,
        )],
        &RepairCardBudget::default(),
    )?;
    if card.detail_references.len() != 1 {
        return Err("oversized detail disappeared".to_string());
    }
    let reference = &card.detail_references[0];
    if reference.omitted_bytes != expected {
        return Err("oversized detail bytes were not measured".to_string());
    }
    if reference.detail_digest.is_empty() {
        return Err("oversized detail lost its content identity".to_string());
    }
    if card.detail_summary.selected_bytes > crate::domain::DEFAULT_REPAIR_CARD_MAX_SERIALIZED_BYTES
    {
        return Err("oversized detail forced unbounded card serialization".to_string());
    }
    if card.detail_summary.complete_bytes != card.detail_summary.selected_bytes + expected {
        return Err("complete bytes must include the oversized detail".to_string());
    }
    Ok(())
}

#[test]
fn equivalent_facts_keep_identity_regardless_of_source_order() -> Result<(), String> {
    let mut forward = minimal_card();
    let sources = all_family_sources();
    apply_repair_card_budget(&mut forward, &sources, &RepairCardBudget::default())?;

    let mut reversed = minimal_card();
    let mut flipped = all_family_sources();
    flipped.reverse();
    apply_repair_card_budget(&mut reversed, &flipped, &RepairCardBudget::default())?;

    if forward.detail_references != reversed.detail_references {
        return Err("source order leaked into the references".to_string());
    }
    if forward.complete_evidence_digest != reversed.complete_evidence_digest {
        return Err("source order leaked into the complete evidence identity".to_string());
    }
    Ok(())
}

#[test]
fn route_spelling_is_presentation_not_identity() -> Result<(), String> {
    let mut first = minimal_card();
    apply_repair_card_budget(
        &mut first,
        &[RepairCardDetailSource::current(
            RepairCardDetailFamily::WitnessStageEvidence,
            "workspace:demo/probe/witness",
            json("same"),
        )],
        &RepairCardBudget::default(),
    )?;
    let mut second = minimal_card();
    apply_repair_card_budget(
        &mut second,
        &[RepairCardDetailSource::current(
            RepairCardDetailFamily::WitnessStageEvidence,
            "workspace:equivalent/probe/witness",
            json("same"),
        )],
        &RepairCardBudget::default(),
    )?;
    if first.detail_references[0].detail_digest != second.detail_references[0].detail_digest {
        return Err("equivalent roots minted different content identities".to_string());
    }
    if first.complete_evidence_digest != second.complete_evidence_digest {
        return Err("route spelling entered the complete evidence identity".to_string());
    }
    Ok(())
}

#[test]
fn unavailable_family_requires_exact_reason_and_no_content() {
    let cases = vec![
        RepairCardDetailSource {
            family: RepairCardDetailFamily::MutationCalibration,
            state: RepairCardDetailState::Unavailable,
            route: Some("workspace:demo/calibration".to_string()),
            unavailable_reason: Some("authority declined".to_string()),
            content: serde_json::Value::Null,
        },
        RepairCardDetailSource {
            family: RepairCardDetailFamily::MutationCalibration,
            state: RepairCardDetailState::Unavailable,
            route: None,
            unavailable_reason: Some("   ".to_string()),
            content: serde_json::Value::Null,
        },
        RepairCardDetailSource {
            family: RepairCardDetailFamily::MutationCalibration,
            state: RepairCardDetailState::Unavailable,
            route: None,
            unavailable_reason: Some("authority declined".to_string()),
            content: json("claimed anyway"),
        },
    ];
    for case in cases {
        let mut card = minimal_card();
        assert!(matches!(
            apply_repair_card_budget(&mut card, &[case], &RepairCardBudget::default()),
            Err(_message)
        ));
    }
}

#[test]
fn routed_states_require_portable_routes_and_content() {
    let base = RepairCardDetailSource::current(
        RepairCardDetailFamily::WitnessStageEvidence,
        "workspace:demo/probe/witness",
        json("witness"),
    );
    let mut without_route = base.clone();
    without_route.route = None;
    let mut null_content = base.clone();
    null_content.content = serde_json::Value::Null;
    let mut with_reason = base.clone();
    with_reason.unavailable_reason = Some("no reason allowed".to_string());
    let mut missing_with_content = base.clone();
    missing_with_content.state = RepairCardDetailState::Missing;
    missing_with_content.content = json("present after all");
    let mut absolute = base.clone();
    absolute.route = Some("/srv/ripr/probe".to_string());
    let mut drive = base.clone();
    drive.route = Some(concat!("C", ":/checkout/probe").to_string());
    for case in [
        without_route,
        null_content,
        with_reason,
        missing_with_content,
        absolute,
        drive,
    ] {
        let mut card = minimal_card();
        assert!(matches!(
            apply_repair_card_budget(&mut card, &[case], &RepairCardBudget::default()),
            Err(_message)
        ));
    }
}

#[test]
fn stale_malformed_wrongroot_missing_states_stay_visible() -> Result<(), String> {
    let mut card = minimal_card();
    apply_repair_card_budget(
        &mut card,
        &all_family_sources(),
        &RepairCardBudget::default(),
    )?;
    let state_of = |family: RepairCardDetailFamily| {
        card.detail_references
            .iter()
            .find(|reference| reference.family == family)
            .map(|reference| reference.state)
    };
    if state_of(RepairCardDetailFamily::RelatedTestCandidates) != Some(RepairCardDetailState::Stale)
    {
        return Err("stale evidence was not kept visibly stale".to_string());
    }
    if state_of(RepairCardDetailFamily::LimitationDetail) != Some(RepairCardDetailState::Malformed)
    {
        return Err("malformed evidence was not kept visibly malformed".to_string());
    }
    if state_of(RepairCardDetailFamily::RepairAttemptStatus)
        != Some(RepairCardDetailState::WrongRoot)
    {
        return Err("wrong-root evidence was not kept visibly wrong-root".to_string());
    }
    let missing = card
        .detail_references
        .iter()
        .find(|reference| reference.family == RepairCardDetailFamily::FocusedProofReceipt)
        .ok_or_else(|| "missing family lost its reference".to_string())?;
    if missing.state != RepairCardDetailState::Missing || missing.omitted_bytes != 0 {
        return Err("missing family must keep its route with zero omitted bytes".to_string());
    }
    Ok(())
}

#[test]
fn budgeting_never_strengthens_card_state() -> Result<(), String> {
    let mut card = minimal_card();
    let stale = RepairCardDetailSource {
        family: RepairCardDetailFamily::WitnessStageEvidence,
        state: RepairCardDetailState::Stale,
        route: Some("workspace:demo/probe/witness".to_string()),
        unavailable_reason: None,
        content: json("stale witness"),
    };
    apply_repair_card_budget(&mut card, &[stale], &RepairCardBudget::default())?;
    if !card.readiness.repair_ready {
        return Err("budgeting weakened the readiness flip".to_string());
    }
    if card.instruction.state != FixInstructionState::FixSiteReady {
        return Err("budgeting changed the instruction state".to_string());
    }
    Ok(())
}

#[test]
fn duplicate_family_fails_closed() {
    let mut card = minimal_card();
    let one = RepairCardDetailSource::current(
        RepairCardDetailFamily::WitnessStageEvidence,
        "workspace:demo/probe/a",
        json("a"),
    );
    let two = RepairCardDetailSource::current(
        RepairCardDetailFamily::WitnessStageEvidence,
        "workspace:demo/probe/b",
        json("b"),
    );
    assert!(matches!(
        apply_repair_card_budget(&mut card, &[one, two], &RepairCardBudget::default()),
        Err(_message)
    ));
}

#[test]
fn oversized_compact_field_fails_closed_naming_the_field() -> Result<(), String> {
    let mut card = minimal_card();
    card.assertion_goal_detail = Some("y".repeat(4097));
    let sources = [RepairCardDetailSource::current(
        RepairCardDetailFamily::FixInstruction,
        "workspace:demo/instruction/full",
        json("full instruction"),
    )];
    let Err(message) = apply_repair_card_budget(&mut card, &sources, &RepairCardBudget::default())
    else {
        return Err("oversized compact field was not refused".to_string());
    };
    if !message.contains("assertion_goal_detail") {
        return Err(format!("error did not name the field: {message}"));
    }
    Ok(())
}

#[test]
fn item_bound_is_enforced() {
    let mut card = minimal_card();
    let sources = all_family_sources();
    let budget = RepairCardBudget {
        max_detail_items: 2,
        ..RepairCardBudget::default()
    };
    assert!(matches!(
        apply_repair_card_budget(&mut card, &sources, &budget),
        Err(_message)
    ));
}

#[test]
fn budget_numbers_are_presentation_not_identity() -> Result<(), String> {
    let sources = all_family_sources();
    let mut first = minimal_card();
    apply_repair_card_budget(&mut first, &sources, &RepairCardBudget::default())?;
    let mut second = minimal_card();
    let tighter = RepairCardBudget {
        max_detail_items: 9,
        max_serialized_bytes: 32 * 1024,
        max_inline_detail_bytes: 2 * 1024,
    };
    apply_repair_card_budget(&mut second, &sources, &tighter)?;
    if first.detail_references != second.detail_references {
        return Err("budget numbers changed the references".to_string());
    }
    if first.complete_evidence_digest != second.complete_evidence_digest {
        return Err("budget numbers changed the complete evidence identity".to_string());
    }
    Ok(())
}

#[test]
fn empty_projection_stays_finite_and_stable() -> Result<(), String> {
    let mut first = minimal_card();
    apply_repair_card_budget(&mut first, &[], &RepairCardBudget::default())?;
    if !first.detail_references.is_empty() || first.detail_summary.referenced_items != 0 {
        return Err("empty projection grew references".to_string());
    }
    if first.detail_summary.selected_bytes == 0 {
        return Err("selected bytes were not measured".to_string());
    }
    let mut second = minimal_card();
    apply_repair_card_budget(&mut second, &[], &RepairCardBudget::default())?;
    if first.complete_evidence_digest != second.complete_evidence_digest {
        return Err("empty projection identity is unstable".to_string());
    }
    Ok(())
}

#[test]
fn complete_digest_binds_card_identity_to_evidence() -> Result<(), String> {
    let sources = [RepairCardDetailSource::current(
        RepairCardDetailFamily::WitnessStageEvidence,
        "workspace:demo/probe/witness",
        json("witness"),
    )];
    let mut first = minimal_card();
    apply_repair_card_budget(&mut first, &sources, &RepairCardBudget::default())?;
    let mut different_facts = minimal_card();
    different_facts.changed_behavior = "other changed behavior".to_string();
    apply_repair_card_budget(&mut different_facts, &sources, &RepairCardBudget::default())?;
    if first.complete_evidence_digest == different_facts.complete_evidence_digest {
        return Err("complete digest ignored the card identity".to_string());
    }
    let mut equivalent = minimal_card();
    apply_repair_card_budget(&mut equivalent, &sources, &RepairCardBudget::default())?;
    if first.complete_evidence_digest != equivalent.complete_evidence_digest {
        return Err("equivalent cards minted different complete digests".to_string());
    }
    Ok(())
}

#[test]
fn wire_bound_is_measured_with_the_finalized_card_id() -> Result<(), String> {
    let mut measured = minimal_card();
    apply_repair_card_budget(&mut measured, &[], &RepairCardBudget::default())?;
    let selected = measured.detail_summary.selected_bytes;
    let mut exact = minimal_card();
    apply_repair_card_budget(
        &mut exact,
        &[],
        &RepairCardBudget {
            max_serialized_bytes: selected,
            ..RepairCardBudget::default()
        },
    )?;
    let mut one_under = minimal_card();
    let Err(_message) = apply_repair_card_budget(
        &mut one_under,
        &[],
        &RepairCardBudget {
            max_serialized_bytes: selected - 1,
            ..RepairCardBudget::default()
        },
    ) else {
        return Err("wire bound ignored the finalized card size".to_string());
    };
    Ok(())
}

#[test]
fn escapes_count_toward_the_inline_budget() {
    let mut escaped = minimal_card();
    escaped.changed_behavior = "\n".repeat(3000);
    assert!(matches!(
        apply_repair_card_budget(&mut escaped, &[], &RepairCardBudget::default()),
        Err(_message)
    ));
    let mut plain = minimal_card();
    plain.changed_behavior = "x".repeat(3000);
    assert!(matches!(
        apply_repair_card_budget(&mut plain, &[], &RepairCardBudget::default()),
        Ok(())
    ));
}

#[test]
fn detail_vocabulary_round_trips_snake_case() -> Result<(), String> {
    let families = [
        ("fix_instruction", RepairCardDetailFamily::FixInstruction),
        (
            "witness_stage_evidence",
            RepairCardDetailFamily::WitnessStageEvidence,
        ),
        (
            "related_test_candidates",
            RepairCardDetailFamily::RelatedTestCandidates,
        ),
        (
            "limitation_detail",
            RepairCardDetailFamily::LimitationDetail,
        ),
        ("canonical_packet", RepairCardDetailFamily::CanonicalPacket),
        (
            "repair_attempt_status",
            RepairCardDetailFamily::RepairAttemptStatus,
        ),
        (
            "focused_proof_receipt",
            RepairCardDetailFamily::FocusedProofReceipt,
        ),
        ("static_movement", RepairCardDetailFamily::StaticMovement),
        (
            "mutation_calibration",
            RepairCardDetailFamily::MutationCalibration,
        ),
    ];
    for (expected, family) in families {
        let json = serde_json::to_string(&family).map_err(|error| error.to_string())?;
        if json != format!("\"{expected}\"") {
            return Err(format!("family serializes as {json}, expected {expected}"));
        }
        let round_tripped: RepairCardDetailFamily =
            serde_json::from_str(&json).map_err(|error| error.to_string())?;
        assert_eq!(family, round_tripped);
    }
    let states = [
        ("current", RepairCardDetailState::Current),
        ("stale", RepairCardDetailState::Stale),
        ("malformed", RepairCardDetailState::Malformed),
        ("wrong_root", RepairCardDetailState::WrongRoot),
        ("missing", RepairCardDetailState::Missing),
        ("unavailable", RepairCardDetailState::Unavailable),
    ];
    for (expected, state) in states {
        let json = serde_json::to_string(&state).map_err(|error| error.to_string())?;
        if json != format!("\"{expected}\"") {
            return Err(format!("state serializes as {json}, expected {expected}"));
        }
        let round_tripped: RepairCardDetailState =
            serde_json::from_str(&json).map_err(|error| error.to_string())?;
        assert_eq!(state, round_tripped);
    }
    let classes = [
        ("not_embeddable", RepairCardOmissionClass::NotEmbeddable),
        (
            "authority_owned_detail",
            RepairCardOmissionClass::AuthorityOwnedDetail,
        ),
        ("unavailable", RepairCardOmissionClass::Unavailable),
    ];
    for (expected, class) in classes {
        let json = serde_json::to_string(&class).map_err(|error| error.to_string())?;
        if json != format!("\"{expected}\"") {
            return Err(format!("class serializes as {json}, expected {expected}"));
        }
        let round_tripped: RepairCardOmissionClass =
            serde_json::from_str(&json).map_err(|error| error.to_string())?;
        assert_eq!(class, round_tripped);
    }
    Ok(())
}

/// #17485: a reference states only what it knows. An unavailable family has
/// no content, so its wire entry carries no route placeholder, no digest of
/// nothing and no zero byte count, and a family with a route carries no
/// reason placeholder. Reading the wire form back restores the same card.
#[test]
fn wire_reference_omits_fields_that_state_nothing_and_round_trips() -> Result<(), String> {
    let mut card = minimal_card();
    apply_repair_card_budget(
        &mut card,
        &all_family_sources(),
        &RepairCardBudget::default(),
    )?;
    let keys = |value: &serde_json::Value| -> Vec<String> {
        value
            .as_object()
            .map(|object| object.keys().cloned().collect())
            .unwrap_or_default()
    };
    let wire = serde_json::to_value(&card).map_err(|error| error.to_string())?;
    let references = wire["detail_references"]
        .as_array()
        .ok_or_else(|| "wire card lost its references".to_string())?;
    let mut unavailable = 0usize;
    for reference in references {
        let mut found = keys(reference);
        found.sort();
        if reference["state"] == "unavailable" {
            unavailable += 1;
            if found
                != [
                    "family",
                    "omission_class",
                    "ordinal",
                    "state",
                    "unavailable_reason",
                ]
            {
                return Err(format!("unavailable reference carries {found:?}"));
            }
        } else if reference["state"] == "missing" {
            // A missing family keeps its route and has no content either.
            if found != ["family", "omission_class", "ordinal", "route", "state"] {
                return Err(format!("missing reference carries {found:?}"));
            }
        } else if found
            != [
                "detail_digest",
                "family",
                "omission_class",
                "omitted_bytes",
                "ordinal",
                "route",
                "state",
            ]
        {
            return Err(format!("routed reference carries {found:?}"));
        }
    }
    if unavailable != 1 {
        return Err(format!("fixture has {unavailable} unavailable families"));
    }
    // The left-out digest is exactly the one the engine computes for a
    // family with no content, so nothing but that value is ever restored.
    let calibration = card
        .detail_references
        .iter()
        .find(|reference| reference.state == RepairCardDetailState::Unavailable)
        .ok_or_else(|| "unavailable reference missing".to_string())?;
    if calibration.detail_digest != crate::domain::REPAIR_CARD_NO_CONTENT_DIGEST {
        return Err(format!(
            "engine digest of no content is {}",
            calibration.detail_digest
        ));
    }
    let read_back: RepairCardV1 =
        serde_json::from_value(wire).map_err(|error| error.to_string())?;
    if read_back != card {
        return Err("wire card does not read back to the same card".to_string());
    }
    if crate::repair_card_digest::repair_card_semantic_digest(&read_back)?
        != crate::repair_card_digest::repair_card_semantic_digest(&card)?
    {
        return Err("reading the wire card back changed its identity".to_string());
    }
    // Negative control: a digest that names real content is never left out.
    let routed = card
        .detail_references
        .iter()
        .find(|reference| reference.state == RepairCardDetailState::Current)
        .ok_or_else(|| "routed reference missing".to_string())?;
    if routed.detail_digest == crate::domain::REPAIR_CARD_NO_CONTENT_DIGEST {
        return Err("a routed family hashed to the no-content digest".to_string());
    }
    Ok(())
}
