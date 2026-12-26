#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;

/// #5007: every deliberate named refusal kind renders the versioned
/// envelope with the typed `error.kind` wire spelling, the asked-for seam
/// id, the verbatim prose, and a typed remedy route; the document kind
/// and schema version stay distinct from the success card.
#[test]
fn refusal_envelope_names_kind_seam_message_and_remedy() -> Result<(), String> {
    for (kind, expected_kind, expected_remedy) in [
        (
            AgentCardRefusalKind::SeamNotFound,
            "seam_not_found",
            "ripr pilot --root ",
        ),
        (
            AgentCardRefusalKind::PolicyOmitted,
            "policy_omitted",
            "ripr agent brief --root ",
        ),
        (
            AgentCardRefusalKind::WitnessUnavailable,
            "witness_unavailable",
            "ripr check --root ",
        ),
        (
            AgentCardRefusalKind::IdentityUnnameable,
            "identity_unnameable",
            "ripr agent packet --root ",
        ),
        (
            AgentCardRefusalKind::BudgetOverflow,
            "budget_overflow",
            "ripr agent packet --root ",
        ),
        (
            AgentCardRefusalKind::IncompleteInventory,
            "incomplete_inventory",
            "ripr agent packet --root ",
        ),
    ] {
        let options = AgentCardOptions {
            root: std::path::PathBuf::from("."),
            root_explicit: true,
            seam_id: "seam-a".to_string(),
            base: None,
            json: true,
        };
        let rendered = render_agent_card_refusal(&options, kind, "the exact human prose.")?;
        let document: serde_json::Value = serde_json::from_str(&rendered)
            .map_err(|error| format!("refusal document did not parse: {error}"))?;
        if document["schema_version"] != AGENT_CARD_REFUSAL_SCHEMA_VERSION {
            return Err("refusal names the wrong schema version".to_string());
        }
        if document["kind"] != "agent_card_refusal" {
            return Err("refusal names the wrong document kind".to_string());
        }
        if document["schema_version"] == crate::domain::REPAIR_CARD_SCHEMA_VERSION {
            return Err("the refusal must not share the success card version".to_string());
        }
        if document["error"]["kind"] != expected_kind {
            return Err(format!(
                "{expected_kind}: error.kind mismatch: {}",
                document["error"]["kind"]
            ));
        }
        if document["error"]["seam_id"] != "seam-a" {
            return Err("error must name the asked-for seam id".to_string());
        }
        if document["error"]["message"] != "the exact human prose." {
            return Err("error must carry the verbatim human prose".to_string());
        }
        let remedy = document["error"]["remedy_route"]
            .as_str()
            .ok_or_else(|| "error must name a remedy route".to_string())?;
        if !remedy.starts_with(expected_remedy) {
            return Err(format!("{expected_kind}: unexpected remedy route {remedy}"));
        }
        // #5007 review: the packet and brief remedies must stay directly
        // executable — they bind the invocation's root and seam id, never
        // the process working directory or a bare seam.
        if matches!(
            expected_kind,
            "policy_omitted" | "identity_unnameable" | "budget_overflow" | "incomplete_inventory"
        ) && !remedy.contains("--seam-id seam-a")
        {
            return Err(format!(
                "{expected_kind}: remedy must carry the asked-for seam id: {remedy}"
            ));
        }
    }
    Ok(())
}

/// #7179 review: a truncated candidate inventory refuses the card with
/// the typed `incomplete_inventory` kind and names the governing limit;
/// a complete inventory keeps the existing behavior (no refusal).
#[test]
fn truncated_inventory_refuses_and_complete_inventory_does_not() -> Result<(), String> {
    use crate::analysis::{SeamLimitInfo, SeamLimitSource};
    if truncated_inventory_refusal(&None, std::path::Path::new("/repo"), "seam-a").is_some() {
        return Err("a complete inventory must not refuse the card".to_string());
    }
    let limit = SeamLimitInfo {
        analyzed: 1,
        total: 4,
        source: SeamLimitSource::Configured,
    };
    let Some(AgentCardError::Refusal { kind, message }) =
        truncated_inventory_refusal(&Some(limit), std::path::Path::new("/repo"), "seam-a")
    else {
        return Err("a truncated inventory must refuse the card".to_string());
    };
    if kind != AgentCardRefusalKind::IncompleteInventory {
        return Err(format!("wrong refusal kind: {:?}", kind));
    }
    if !message.contains("RIPR_REPO_EXPOSURE_SEAM_LIMIT")
        || !message.contains("1 of 4")
        || !message.contains("seam-a")
        || !message.contains("ripr agent packet")
    {
        return Err(format!(
            "refusal must name the limit, the seam, and the packet route: {message}"
        ));
    }
    Ok(())
}

/// The two opposite-remedy pairs the issue calls out must stay
/// distinguishable by kind alone: not-found routes to re-listing seams,
/// policy-omitted routes to the policy config, never the same remedy.
#[test]
fn opposite_remedy_pairs_stay_distinguishable() -> Result<(), String> {
    let root = std::path::Path::new(".");
    let not_found = refusal_remedy_route(root, "seam-a", AgentCardRefusalKind::SeamNotFound);
    let policy_omitted = refusal_remedy_route(root, "seam-a", AgentCardRefusalKind::PolicyOmitted);
    if not_found == policy_omitted {
        return Err("not-found and policy-omitted must carry different remedies".to_string());
    }
    if !not_found.starts_with("ripr pilot --root ") {
        return Err("not-found remedy must re-list seams".to_string());
    }
    if !policy_omitted.starts_with("ripr agent brief --root ") {
        return Err("policy-omitted remedy must name the policy config surface".to_string());
    }
    if !policy_omitted.contains("--seam-id seam-a") {
        return Err("policy-omitted remedy must carry the asked-for seam id".to_string());
    }
    let packet = refusal_remedy_route(root, "seam-a", AgentCardRefusalKind::IdentityUnnameable);
    if !packet.starts_with("ripr agent packet --root ") || !packet.contains("--seam-id seam-a") {
        return Err("packet remedy must bind the invocation root and seam id".to_string());
    }
    Ok(())
}

/// #13791 review: a preview-shaped id's not-found route is the preview
/// `check --format agent` command the prose names, while an unknown seam
/// id and a Rust-shaped finding id keep re-listing through pilot.
#[test]
fn seam_not_found_remedy_route_names_check_for_preview_shaped_ids() -> Result<(), String> {
    let root = std::path::Path::new(".");
    let expected = crate::app::task_first::preview_check_command(
        root,
        crate::app::task_first::PreviewCheckInput::Default,
    );
    for id in [
        "probe:src_discount.ts:typescript_preview:2396aec1",
        "gap:python:pricing/core.py:bulk_discount_rate:predicate_boundary:predicate:units>=20",
    ] {
        let route = refusal_remedy_route(root, id, AgentCardRefusalKind::SeamNotFound);
        if route != expected
            || !route.starts_with("ripr check --root ")
            || !route.ends_with(" --format agent")
        {
            return Err(format!("preview id `{id}` must route to check: {route}"));
        }
    }
    for id in [
        "seam:definitely-not-real",
        "probe:src_lib.rs:12:predicate",
        "gap:rust:src/lib.rs:add:call_deletion:x",
    ] {
        let route = refusal_remedy_route(root, id, AgentCardRefusalKind::SeamNotFound);
        if !route.starts_with("ripr pilot --root ") {
            return Err(format!("id `{id}` must keep the pilot route: {route}"));
        }
    }
    Ok(())
}

fn prose_test_card() -> RepairCardV1 {
    use crate::domain::{
        CardCurrentnessGoal, EditCageGoal, FixInstructionState, FocusedExecutionGoal,
        MutationConfirmationGoal, REPAIR_CARD_CLAIM_BOUNDARY, REPAIR_CARD_SCHEMA_VERSION,
        RepairCardDoneWhen, RepairCardReadinessFacts, RepairCardSnapshot,
        RepairCardSnapshotCurrentness, RepairCardSubject, StaticMovementGoal,
    };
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
        instruction: crate::domain::FixInstructionSummary {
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
        detail_summary: crate::domain::RepairCardDetailSummary::default(),
        complete_evidence_digest: String::new(),
    }
}

fn prose_test_decision() -> Result<crate::domain::CanonicalNextActionV1, String> {
    prose_test_decision_with_limitations(Vec::new())
}

fn prose_test_decision_with_limitations(
    limitations: Vec<String>,
) -> Result<crate::domain::CanonicalNextActionV1, String> {
    use crate::domain::{
        CommandRole, NextActionClass, NextActionCommandRef, NextActionCurrentness,
        NextActionDiffSource, NextActionProducer, NextActionSubject, NextActionTransition,
    };
    crate::domain::CanonicalNextActionV1::new(
        NextActionProducer::RepairCard,
        NextActionSubject {
            root: "workspace:demo".to_string(),
            diff_source: NextActionDiffSource::Committed {
                base: None,
                head: Some("abc123".to_string()),
            },
            item: Some("seam:demo".to_string()),
        },
        NextActionCurrentness {
            head_expected: Some("abc123".to_string()),
            head_observed: Some("abc123".to_string()),
            config_expected: None,
            config_observed: None,
        },
        NextActionClass::RunCommand,
        Some(NextActionCommandRef {
            command_id: crate::testing::fixture_command_id("ripr:agent:packet"),
            role: CommandRole::Inspection,
            display: "ripr agent packet --seam-id seam:demo --json".to_string(),
        }),
        None,
        Some(NextActionTransition {
            from_state: "fix_site_ready".to_string(),
            to_state: "packet_inspected".to_string(),
        }),
        Vec::new(),
        limitations,
    )
}

#[test]
fn prose_groups_equal_detail_routes_without_hiding_state() -> Result<(), String> {
    use crate::domain::{
        RepairCardDetailFamily as Family, RepairCardDetailRef, RepairCardDetailState as State,
        RepairCardOmissionClass as Omission,
    };
    let reference =
        |family, state, route: Option<&str>, reason: Option<&str>| RepairCardDetailRef {
            family,
            state,
            route: route.map(str::to_string),
            unavailable_reason: reason.map(str::to_string),
            detail_digest: String::new(),
            omitted_bytes: 0,
            ordinal: 0,
            omission_class: if route.is_some() {
                Omission::AuthorityOwnedDetail
            } else {
                Omission::Unavailable
            },
        };
    let mut card = prose_test_card();
    card.detail_references = vec![
        reference(
            Family::CanonicalPacket,
            State::Current,
            Some("packet"),
            None,
        ),
        reference(
            Family::RelatedTestCandidates,
            State::Current,
            Some("packet"),
            None,
        ),
        reference(Family::StaticMovement, State::Stale, Some("packet"), None),
        reference(
            Family::RepairAttemptStatus,
            State::Malformed,
            Some("attempt"),
            None,
        ),
        reference(
            Family::WitnessStageEvidence,
            State::WrongRoot,
            Some("witness"),
            None,
        ),
        reference(
            Family::FocusedProofReceipt,
            State::Missing,
            Some("receipt"),
            None,
        ),
        reference(
            Family::FixInstruction,
            State::Unavailable,
            None,
            Some("unknown witness"),
        ),
        reference(
            Family::LimitationDetail,
            State::Unavailable,
            None,
            Some("other reason"),
        ),
        reference(
            Family::MutationCalibration,
            State::Unavailable,
            None,
            Some("unknown witness"),
        ),
    ];
    let all = card.detail_references.clone();
    // Empty and partial inventories must not invent families; a bounded
    // producer's full nine-family inventory must preserve each mapping.
    for count in [0, 1, 8, 9] {
        card.detail_references = all[..count].to_vec();
        let mut actual = std::collections::BTreeMap::new();
        for line in agent_card_prose_lines(&card, "full", None) {
            let Some(detail) = line.strip_prefix("  detail [") else {
                continue;
            };
            let (families, rest) = detail
                .split_once("] (")
                .ok_or_else(|| format!("bad detail: {detail}"))?;
            let (state, destination) = rest
                .split_once("): ")
                .ok_or_else(|| format!("bad state: {rest}"))?;
            for family in families.split(", ") {
                if actual
                    .insert(
                        family.to_string(),
                        (state.to_string(), destination.to_string()),
                    )
                    .is_some()
                {
                    return Err(format!("duplicate family {family}"));
                }
            }
        }
        let expected: std::collections::BTreeMap<_, _> = card
            .detail_references
            .iter()
            .map(|r| {
                let destination = r.route.clone().unwrap_or_else(|| {
                    format!(
                        "unavailable ({})",
                        r.unavailable_reason
                            .as_deref()
                            .unwrap_or("no reason recorded")
                    )
                });
                (wire_name(&r.family), (wire_name(&r.state), destination))
            })
            .collect();
        if actual != expected {
            return Err(format!(
                "detail mappings differ: {actual:?} != {expected:?}"
            ));
        }
    }
    let text = agent_card_prose_lines(&card, "full", None).join("\n");
    if !text.contains("detail [canonical_packet, related_test_candidates] (current): packet")
        || !text.contains("detail [static_movement] (stale): packet")
    {
        return Err(format!(
            "equal routes grouped across different states or not grouped: {text}"
        ));
    }
    // Malformed input with no reason must retain an explicit unknown,
    // rather than inventing a cause or dropping the family.
    card.detail_references = vec![reference(
        Family::FixInstruction,
        State::Unavailable,
        None,
        None,
    )];
    let text = agent_card_prose_lines(&card, "full", None).join("\n");
    if !text.contains("(unavailable): unavailable (no reason recorded)") {
        return Err(text);
    }
    Ok(())
}

/// #6304: the card prose renders the canonical decision's block, so the
/// human section and the wire DTO share one authority.
#[test]
fn prose_renders_the_canonical_block() -> Result<(), String> {
    let mut card = prose_test_card();
    card.canonical_next_action = Some(prose_test_decision()?);
    let lines = agent_card_prose_lines(&card, "ripr agent packet --seam-id seam:demo --json", None);
    let text = lines.join("\n");
    for expected in [
        "  next action: run_command",
        "  producer: repair_card",
        "  subject: seam:demo @ workspace:demo (committed @ abc123)",
        "  command: ripr:agent:packet [inspection]: ripr agent packet --seam-id seam:demo --json",
        "  transition: fix_site_ready -> packet_inspected",
    ] {
        if !text.contains(expected) {
            return Err(format!("prose lost its canonical line: {expected}\n{text}"));
        }
    }
    if text.contains("exposes no bounded route") {
        return Err(format!(
            "canonical prose kept the legacy refusal line:\n{text}"
        ));
    }
    // A paste root binds the block's routes (#3999); without one the
    // portable DTO spelling is preserved for measurement.
    let lines = agent_card_prose_lines(
        &card,
        "ripr agent packet --seam-id seam:demo --json",
        Some(std::path::Path::new("/repo/checkout")),
    );
    let text = lines.join("\n");
    let expected = format!(
        "  command: ripr:agent:packet [inspection]: ripr agent packet --root {} --seam-id seam:demo --json",
        crate::agent::loop_commands::bound_root("/repo/checkout")
    );
    if !text.contains(&expected) {
        return Err(format!("paste root did not bind the block:\n{text}"));
    }
    Ok(())
}

/// #10693: a card that is not ready names its missing evidence in plain
/// words and the default brief stays within its line cap.
#[test]
fn plain_brief_not_ready_uses_plain_words_and_stays_capped() -> Result<(), String> {
    let mut card = prose_test_card();
    card.readiness.repair_ready = false;
    card.readiness.missing_evidence =
        vec!["producer-owned missing discriminator fact: boundary_value".to_string()];
    card.exact_blocker = Some("witness: sink_localization_incomplete".to_string());
    card.allowed_files = vec!["tests/t.rs".to_string()];
    card.forbidden_files = vec!["src/lib.rs".to_string()];
    card.limitations = (0..6).map(|i| format!("limit {i}")).collect();
    let lines = agent_card_plain_lines(
        &card,
        "ripr agent packet --root 'a b' --json",
        None,
        None,
        None,
    );
    let text = lines.join("\n");
    if !text.contains(
        "Not ready to repair yet: a test assertion that pins the changed boundary value exactly",
    ) {
        return Err(format!("not-ready reason not plain:\n{text}"));
    }
    if text.contains("witness") || text.contains("sink_localization") {
        return Err(format!("internal blocker leaked:\n{text}"));
    }
    if !text.contains("and 4 more") || lines.len() > 18 {
        return Err(format!("limits/cap wrong ({} lines):\n{text}", lines.len()));
    }
    Ok(())
}

/// #17731: a limit is a full sentence, so the brief joins two of them
/// without leaving `.;` between them, and the done-when line names the
/// result `ripr check` prints after the repair (the change stays listed).
#[test]
fn plain_brief_joins_sentence_limits_and_names_the_check_result() -> Result<(), String> {
    let mut card = prose_test_card();
    card.limitations = vec![
        "No exact assertion location.".to_string(),
        "No runtime proof. ".to_string(),
    ];
    let brief = |card: &RepairCardV1| {
        agent_card_plain_lines(
            card,
            "ripr agent packet --seam-id seam:demo --json",
            None,
            None,
            None,
        )
    };
    let lines = brief(&card);
    let limits = "  Limits: No exact assertion location; No runtime proof";
    if !lines.iter().any(|line| line == limits) {
        return Err(format!("limits line wrong:\n{}", lines.join("\n")));
    }
    card.limitations.push("A third limit.".to_string());
    let lines = brief(&card);
    let capped = format!("{limits}; and 1 more (see --verbose)");
    if !lines.contains(&capped) {
        return Err(format!("capped limits line wrong:\n{}", lines.join("\n")));
    }
    // #20589: the witness's own sentences read in plain words; JSON keeps them.
    card.limitations = vec![
        crate::domain::WITNESS_LIMIT_NO_ORACLE_LINE.to_string(),
        crate::domain::WITNESS_LIMIT_NO_ASSERTION.to_string(),
    ];
    let lines = brief(&card);
    let plain = "  Limits: ripr does not know which line the related test's assertion is on; ripr has no finished assertion for you to paste";
    if !lines.iter().any(|line| line == plain) || lines.join("\n").contains("producer") {
        return Err(format!("plain limits line wrong:\n{}", lines.join("\n")));
    }
    let done = "  Done when: the new test passes and `ripr check` reports no test gap for it.";
    if !lines.iter().any(|line| line == done) {
        return Err(format!("done-when line wrong:\n{}", lines.join("\n")));
    }
    Ok(())
}

/// After a fresh start the card leaves out a fact only when the start
/// summary printed that exact text; a differing changed behavior or a
/// card-only assertion stays on the card.
#[test]
fn post_start_brief_drops_a_line_only_when_the_summary_printed_it() -> Result<(), String> {
    let mut card = prose_test_card();
    card.readiness.repair_ready = true;
    card.attempt = Some(crate::domain::RepairCardAttempt {
        attempt_id: "repair-attempt-1".to_string(),
        state: "awaiting_edit".to_string(),
    });
    card.assertion_goal_detail = Some("assert_eq!(f(1), 2)".to_string());
    card.instruction.has_suggested_assertion = true;
    let render = |summary: Option<&str>| {
        agent_card_plain_lines(&card, "ripr agent packet --json", None, None, summary).join("\n")
    };
    let same = render(Some(
        "  changed behavior: expr\n  assertion shape: assert_eq!(f(1), 2)\n  Next: ripr continue --attempt repair-attempt-1\n",
    ));
    if same.contains("Changed behavior") || same.contains("Suggested assertion") {
        return Err(format!("printed facts repeated:\n{same}"));
    }
    let differing = render(Some(
        "  changed behavior: other\n  assertion shape: other\n  Next: ripr continue --attempt repair-attempt-1\n",
    ));
    if !differing.contains("Changed behavior: expr")
        || !differing.contains("Suggested assertion: assert_eq!(f(1), 2)")
    {
        return Err(format!("card-only facts dropped:\n{differing}"));
    }
    // A longer summary line that merely starts with the card's text is a
    // different fact: the card keeps its own line.
    let prefix_only = render(Some(
        "  changed behavior: expression changed\n  assertion shape: assert_eq!(f(1), 2) && more\n  Next: ripr continue --attempt repair-attempt-1\n",
    ));
    if !prefix_only.contains("Changed behavior: expr")
        || !prefix_only.contains("Suggested assertion: assert_eq!(f(1), 2)")
    {
        return Err(format!("prefix match dropped card facts:\n{prefix_only}"));
    }
    // A summary that never printed this attempt's id (an unreadable
    // packet, say) is not a start the card may lean on: full brief.
    let no_attempt_id = render(Some(
        "  changed behavior: expr\n  assertion shape: assert_eq!(f(1), 2)\n",
    ));
    if !no_attempt_id.contains("Repair attempt: repair-attempt-1")
        || !no_attempt_id.contains("Changed behavior: expr")
    {
        return Err(format!(
            "brief lost lines without the attempt id:\n{no_attempt_id}"
        ));
    }
    let full = render(None);
    if !full.contains("Changed behavior") || !full.contains("Suggested assertion") {
        return Err(format!("full brief lost lines:\n{full}"));
    }
    Ok(())
}

/// #11397: a gate refusal without its own next step (route not ready)
/// keeps the card's evidence wording and canonical next action; only the
/// held-file cause, which carries a next step, replaces them.
#[test]
fn plain_brief_keeps_card_wording_for_a_gate_refusal_without_a_next_step() -> Result<(), String> {
    use crate::app::task_first::CardStartHold;
    let mut card = prose_test_card();
    card.readiness.repair_ready = false;
    card.readiness.missing_evidence =
        vec!["producer-owned missing discriminator fact: boundary_value".to_string()];
    let route_not_ready = CardStartHold {
        reason: "repair route not ready".to_string(),
        next: None,
        command: None,
    };
    let text = agent_card_plain_lines(
        &card,
        "ripr agent packet --json",
        None,
        Some(&route_not_ready),
        None,
    )
    .join("\n");
    if !text.contains(
        "Not ready to repair yet: a test assertion that pins the changed boundary value exactly",
    ) || text.contains("repair route not ready")
        || text.contains("cannot start a repair")
    {
        return Err(format!("gate refusal replaced the card's wording:\n{text}"));
    }
    // Fail closed: a refusal without its own next step still withdraws
    // "ready" and the repair-start command from a repair_ready card.
    let refused = CardStartHold {
        reason: "no test file ripr may edit".to_string(),
        next: None,
        command: None,
    };
    let mut ready_card = prose_test_card();
    ready_card.canonical_next_action = Some(prose_test_decision()?);
    let lines = agent_card_plain_lines(
        &ready_card,
        "ripr agent packet --json",
        None,
        Some(&refused),
        None,
    );
    let text = lines.join("\n");
    if text.contains("Ready to repair.") || text.contains("Next: ripr repair") {
        return Err(format!("refused card still offers a start:\n{text}"));
    }
    if !text.contains("Next: ripr agent packet --seam-id seam:demo --json") {
        return Err(format!("canonical next action lost:\n{text}"));
    }
    if !text.contains("Not ready to repair yet: no test file ripr may edit") {
        return Err(format!("refusal reason lost:\n{text}"));
    }
    let ready = prose_test_card();
    let held = CardStartHold {
        reason: "the inline test target `src/lib.rs` has uncommitted changes; commit or stash them first".to_string(),
        next: Some("commit or stash `src/lib.rs`, then run `ripr repair s`".to_string()),
        command: Some("ripr repair s".to_string()),
    };
    let text = agent_card_plain_lines(&ready, "ripr agent packet --json", None, Some(&held), None)
        .join("\n");
    if !text.contains("Not ready to repair yet: the inline test target")
        || !text.contains("Next: commit or stash `src/lib.rs`")
        || text.contains("Ready to repair.")
    {
        return Err(format!("held-file cause not shown:\n{text}"));
    }
    Ok(())
}

/// The brief says one thing about whether a repair can start or has started,
/// and only offers the start when it would work.
#[test]
fn plain_brief_states_one_verdict_for_every_attempt_state() {
    use crate::app::task_first::CardStartHold;
    let hold = |next: Option<&str>| CardStartHold {
        reason: "the target has uncommitted changes".to_string(),
        next: next.map(str::to_string),
        command: None,
    };
    let (plain_hold, hold_with_next) = (hold(None), hold(Some("commit it")));
    let started = "  Ready to repair. The repair has started and is waiting for your test.";
    let held = "  Not ready to repair yet: the target has uncommitted changes";
    let ended = "  The repair attempt has ended; inspect its status for the outcome.";
    for (attempt, hold, verdict) in [
        (None, None, "  Ready to repair."),
        (Some("awaiting_edit"), None, started),
        (Some("awaiting_edit"), Some(&plain_hold), held),
        (Some("awaiting_edit"), Some(&hold_with_next), held),
        (
            Some("prepared"),
            None,
            "  The attempt was prepared but has not started; inspect its status.",
        ),
        (
            Some("ready_to_finish"),
            None,
            "  The attempt's after phase has finished; inspect its status for the outcome.",
        ),
        (Some("completed"), None, ended),
        (Some("completed"), Some(&hold_with_next), ended),
    ] {
        let mut card = prose_test_card();
        card.attempt = attempt.map(|state| crate::domain::RepairCardAttempt {
            attempt_id: "repair-attempt-1".to_string(),
            state: state.to_string(),
        });
        let lines = agent_card_plain_lines(&card, "ripr agent packet --json", None, hold, None);
        let case = format!("{attempt:?} {}:\n{}", hold.is_some(), lines.join("\n"));
        let verdicts: Vec<&String> = lines
            .iter()
            .filter(|line| line.contains("eady to repair") || line.contains("inspect its status"))
            .collect();
        assert_eq!(verdicts, [verdict], "{case}");
        assert_eq!(
            lines.iter().any(|line| line.contains("Next: ripr repair ")),
            attempt.is_none() && hold.is_none(),
            "{case}"
        );
        assert!(
            !lines.iter().any(|line| line.contains("Next: commit it")),
            "a hold's own next step is for a repair that has not started: {case}"
        );
    }
}

/// A line with nothing to say is left out instead of printed empty.
#[test]
fn plain_brief_leaves_out_empty_facts() {
    let mut card = prose_test_card();
    card.allowed_files.clear();
    card.forbidden_files.clear();
    card.limitations.clear();
    card.readiness.repair_ready = false;
    card.readiness.missing_evidence.clear();
    let render = |card: &RepairCardV1| {
        agent_card_plain_lines(card, "ripr agent packet --json", None, None, None)
    };
    card.exact_blocker = Some(String::new());
    let lines = render(&card);
    assert!(
        lines.contains(&"  Not ready to repair yet.".to_string()),
        "{lines:?}"
    );
    for label in ["Files you may change", "Do not change", "Limits"] {
        assert!(!lines.iter().any(|line| line.contains(label)), "{lines:?}");
    }
    card.exact_blocker = Some("the owner is unresolved".to_string());
    let lines = render(&card);
    assert!(
        lines.contains(&"  Not ready to repair yet: the owner is unresolved".to_string()),
        "{lines:?}"
    );
}

/// #11397: the commands the brief now prints (repair start, continue) are
/// bash spellings, so a root with an apostrophe gets the shared
/// `(PowerShell)` pair line directly after each, like every other
/// plain-text command surface.
#[test]
fn plain_brief_pairs_new_commands_with_a_powershell_form() -> Result<(), String> {
    // The `$` keeps the Bash single-quote form on Windows too: the Windows
    // console form is identical in PowerShell, so a root with only a quote
    // would print no PowerShell pair there.
    let root = std::path::Path::new("/tmp/it's $here");
    let mut card = prose_test_card();
    card.instruction.state = FixInstructionState::Unavailable;
    let lines = agent_card_plain_lines(&card, "ripr agent packet --json", Some(root), None, None);
    let at = lines
        .iter()
        .position(|line| line.starts_with("  Next: ripr repair "))
        .ok_or_else(|| format!("no repair-start next step:\n{}", lines.join("\n")))?;
    if !lines[at + 1].starts_with("  (PowerShell) ") {
        return Err(format!(
            "repair start has no PowerShell pair:\n{}",
            lines.join("\n")
        ));
    }
    let held = CardStartHold {
        reason: "held".to_string(),
        next: Some(
            "commit or stash `src/lib.rs`, then run `ripr repair s --root 'it'\\''s'`".to_string(),
        ),
        command: Some("ripr repair s --root 'it'\\''s'".to_string()),
    };
    let lines = agent_card_plain_lines(
        &card,
        "ripr agent packet --json",
        Some(root),
        Some(&held),
        None,
    );
    let at = lines
        .iter()
        .position(|line| line.starts_with("  Next: commit or stash"))
        .ok_or_else(|| format!("no held next step:\n{}", lines.join("\n")))?;
    if !lines[at + 1].starts_with("  (PowerShell) ") {
        return Err(format!(
            "held step has no PowerShell pair:\n{}",
            lines.join("\n")
        ));
    }
    Ok(())
}

/// #10693: the default brief is short, plain, and projects the same typed
/// fields; the ledger rows and internal vocabulary are `--verbose` only.
/// The title is a plain label; the raw gap id is demoted to a `Repair ID:` row.
#[test]
fn plain_brief_is_short_and_free_of_ledger_vocabulary() -> Result<(), String> {
    let mut card = prose_test_card();
    card.allowed_files = vec!["tests/t.rs".to_string()];
    card.forbidden_files = vec!["src/lib.rs".to_string()];
    let lines = agent_card_plain_lines(
        &card,
        "ripr agent packet --seam-id seam:demo --json",
        None,
        None,
        None,
    );
    let text = lines.join("\n");
    for needle in [
        "Repair brief for this gap",
        "  Repair ID: ",
        "  Files you may change: tests/t.rs",
        "  Do not change: src/lib.rs",
        "  Done when: ",
        "  This is a suggestion; ripr has not run or verified anything.",
        "ripr agent packet --seam-id seam:demo --json",
    ] {
        if !text.contains(needle) {
            return Err(format!("plain brief lost {needle:?}:\n{text}"));
        }
    }
    for absent in [
        "producer:",
        "subject:",
        "non-claim",
        "edit cage",
        "allowed_edit_surface",
        "witness",
        "detail [",
        "repair_ready=",
        "Repair card ",
    ] {
        if text.contains(absent) {
            return Err(format!("plain brief printed {absent:?}:\n{text}"));
        }
    }
    if lines.len() > 18 {
        return Err(format!(
            "plain brief is not short ({} lines):\n{text}",
            lines.len()
        ));
    }
    // The verbose ledger keeps the rows the brief hides.
    let verbose =
        agent_card_prose_lines(&card, "ripr agent packet --seam-id seam:demo --json", None)
            .join("\n");
    if !verbose.contains("  edit cage: allowed=") || !verbose.contains("  seam: seam:demo") {
        return Err(format!("verbose ledger lost its rows:\n{verbose}"));
    }
    Ok(())
}

/// Cards minted before the canonical field keep the legacy
/// reference-only rendering.
#[test]
fn prose_falls_back_without_canonical_action() -> Result<(), String> {
    let mut card = prose_test_card();
    card.next_action = Some(crate::domain::RepairCardCommandRef {
        command_id: crate::testing::fixture_command_id("ripr:agent:packet"),
        role: "inspection".to_string(),
        display: "ripr agent packet --seam-id seam:demo --json".to_string(),
    });
    let lines = agent_card_prose_lines(&card, "ripr agent packet --seam-id seam:demo --json", None);
    let text = lines.join("\n");
    if !text
        .contains("  next action: ripr agent packet --seam-id seam:demo --json (ripr:agent:packet)")
    {
        return Err(format!("legacy reference line lost:\n{text}"));
    }

    let card = prose_test_card();
    let lines = agent_card_prose_lines(&card, "ripr agent packet --seam-id seam:demo --json", None);
    let text = lines.join("\n");
    if !text.contains("  next action: none (instruction: fix site found, no exact edit ready;") {
        return Err(format!("legacy refusal line lost:\n{text}"));
    }
    // #10250: one spelling of the instruction state on the card.
    if text.contains("fix_site_ready") {
        return Err(format!("raw instruction wire name printed:\n{text}"));
    }
    Ok(())
}

/// #9244: the human summary words the currentness, instruction and
/// done-when enums for a newcomer and drops the schema line. The JSON card
/// keeps every wire value and `schema_version`.
#[test]
fn prose_words_enums_for_a_newcomer_and_omits_the_schema_line() -> Result<(), String> {
    let card = prose_test_card();
    let text = agent_card_prose_lines(&card, "ripr agent packet --seam-id seam:demo --json", None)
        .join("\n");
    for expected in [
        "  snapshot: workspace:demo @ abc123 (this seam's files match committed HEAD)",
        "  instruction: fix site found, no exact edit ready (fix site: yes, suggested assertion: no)",
        "  done when: the selected route closes the gap; the focused test passes; edits stay inside the edit cage; mutation testing is not requested; the snapshot is current",
    ] {
        if !text.contains(expected) {
            return Err(format!("missing plain wording {expected:?}:\n{text}"));
        }
    }
    // Discriminating negatives: no schema line, no raw snake_case enum
    // spelling on the lines this change owns.
    if text.contains("schema:") || text.contains("repair_card.v1") {
        return Err(format!("the schema line must not print:\n{text}"));
    }
    for owned in ["  snapshot: ", "  instruction: ", "  done when: "] {
        let line = text
            .lines()
            .find(|line| line.starts_with(owned))
            .ok_or_else(|| format!("missing {owned:?} line:\n{text}"))?;
        let words = line.split_whitespace().any(|word| {
            word.contains('_') && word.chars().all(|ch| ch.is_ascii_lowercase() || ch == '_')
        });
        if words {
            return Err(format!("raw enum spelling on an owned line: {line}"));
        }
    }
    // Another variant of each axis words differently, so the mapping is
    // exercised and not one constant string.
    let mut other = prose_test_card();
    other.snapshot.currentness = RepairCardSnapshotCurrentness::AcceptedDirtyDraft;
    other.done_when.focused_test_execution = FocusedExecutionGoal::ExplicitlyNotRun;
    other.done_when.currentness = CardCurrentnessGoal::AcceptedDirtyDraft;
    let text = agent_card_prose_lines(&other, "ripr agent packet --seam-id seam:demo --json", None)
        .join("\n");
    for expected in [
        "(uncommitted changes in this seam's files)",
        "ripr does not run the focused test",
        "the uncommitted draft snapshot is accepted",
    ] {
        if !text.contains(expected) {
            return Err(format!("missing alternate wording {expected:?}:\n{text}"));
        }
    }
    // #10250: the remaining done-when variants word differently too.
    let mut other = prose_test_card();
    other.done_when.static_movement = StaticMovementGoal::ImprovedAccordingToSelectedRoute;
    other.done_when.mutation_confirmation = MutationConfirmationGoal::OptionalSeparateConfirmation;
    let text = agent_card_prose_lines(&other, "ripr agent packet --seam-id seam:demo --json", None)
        .join("\n");
    for expected in [
        "  done when: the selected route improves the gap;",
        "; mutation confirmation is optional and separate;",
    ] {
        if !text.contains(expected) {
            return Err(format!("missing alternate wording {expected:?}:\n{text}"));
        }
    }
    Ok(())
}

/// #10250: every instruction state has its own plain wording on both the
/// instruction line and the no-next-action fallback line, and neither line
/// prints the wire spelling (underscore-free states included).
#[test]
fn prose_words_every_instruction_state_once() -> Result<(), String> {
    let cases = [
        (
            FixInstructionState::FixSiteReady,
            "fix_site_ready",
            "fix site found, no exact edit ready",
        ),
        (
            FixInstructionState::StaticLimitation,
            "static_limitation",
            "static limitation, no bounded repair route",
        ),
        (
            FixInstructionState::Stale,
            "stale",
            "stale, refresh the analysis first",
        ),
        (
            FixInstructionState::InspectOnly,
            "inspect_only",
            "inspect only, nothing to fix",
        ),
        (
            FixInstructionState::Unavailable,
            "unavailable",
            "no witness available",
        ),
    ];
    for (state, wire, words) in cases {
        // A new variant fails to compile here until the table names it.
        match state {
            FixInstructionState::FixSiteReady
            | FixInstructionState::StaticLimitation
            | FixInstructionState::Stale
            | FixInstructionState::InspectOnly
            | FixInstructionState::Unavailable => {}
        }
        if super::wire_name(&state) != wire {
            return Err(format!(
                "wire spelling of {state:?} moved; update this table"
            ));
        }
        let mut card = prose_test_card();
        card.instruction.state = state;
        card.readiness.repair_ready = true;
        let text =
            agent_card_prose_lines(&card, "ripr agent packet --seam-id seam:demo --json", None)
                .join("\n");
        let instruction = format!("  instruction: {words} (");
        let fallback = format!("  next action: none (instruction: {words}; repair_ready=true;");
        for expected in [&instruction, &fallback] {
            if !text.contains(expected.as_str()) {
                return Err(format!("missing {expected:?} for {state:?}:\n{text}"));
            }
        }
        for line in text.lines().filter(|line| {
            line.starts_with("  instruction: ") || line.starts_with("  next action: ")
        }) {
            if line.contains(&format!("instruction {wire}"))
                || line.contains(&format!("instruction: {wire};"))
                || line.contains(&format!("instruction: {wire} ("))
            {
                return Err(format!("wire spelling {wire:?} printed: {line}"));
            }
        }
    }
    Ok(())
}

/// #9033: the canonical block already prints its limitations, so the
/// closing line carries only the card entries the block did not say.
#[test]
fn prose_prints_each_limitation_once() -> Result<(), String> {
    let limitation_lines = |card: &RepairCardV1, root: Option<&std::path::Path>| {
        agent_card_prose_lines(card, "ripr agent packet --seam-id seam:demo --json", root)
            .into_iter()
            .filter(|line| line.starts_with("  limitations: "))
            .collect::<Vec<_>>()
    };
    let a = "no exact assertion location".to_string();
    let b = "card-only caveat".to_string();
    let mut card = prose_test_card();
    card.canonical_next_action = Some(prose_test_decision_with_limitations(vec![a.clone()])?);
    for root in [None, Some(std::path::Path::new("/repo/checkout"))] {
        // Identical lists: only the block's line.
        card.limitations = vec![a.clone()];
        let lines = limitation_lines(&card, root);
        if lines != [format!("  limitations: {a}")] {
            return Err(format!("identical lists must print once: {lines:?}"));
        }
        // Overlap: the footer repeats nothing the block said.
        card.limitations = vec![b.clone(), a.clone()];
        let lines = limitation_lines(&card, root);
        if lines != [format!("  limitations: {a}"), format!("  limitations: {b}")] {
            return Err(format!(
                "overlap must not repeat the shared entry: {lines:?}"
            ));
        }
    }
    // Without a canonical block the card prints its own list.
    card.canonical_next_action = None;
    card.limitations = vec![a.clone(), b.clone()];
    let lines = limitation_lines(&card, None);
    if lines != [format!("  limitations: {a}; {b}")] {
        return Err(format!("no block: the card prints its own list: {lines:?}"));
    }
    Ok(())
}
