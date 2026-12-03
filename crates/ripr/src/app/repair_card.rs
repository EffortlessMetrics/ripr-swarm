//! App-side builder that projects the shared repair authorities into a
//! [`RepairCardV1`] (RIPR-SPEC-0192, #4663).
//!
//! [`build_repair_card`] is the only production entry point. It is a pure
//! projection: every card field names the authority it was copied from, no
//! classification vocabulary is invented here, and route exposure stays
//! fail-closed — a card never presents a runnable route that the shared
//! instruction vocabulary and repair-route readiness gate would not expose.

use crate::analysis::repair_route::{
    RepairRouteReadiness, RepairTargetSelection, humanize_evidence,
};
use crate::domain::{
    CanonicalNextActionV1, CommandRole, CommandSpec, FixInstructionState, FixInstructionSummary,
    NextActionAttemptView, NextActionCurrentness, NextActionDiffSource, NextActionInput,
    NextActionProducer, REPAIR_CARD_CLAIM_BOUNDARY, REPAIR_CARD_SCHEMA_VERSION,
    RepairCardAssertionGoal, RepairCardAttempt, RepairCardBudget, RepairCardCommandRef,
    RepairCardDoneWhen, RepairCardProposedTestKind, RepairCardReadinessFacts,
    RepairCardRejectedAlternative, RepairCardSnapshot, RepairCardSnapshotCurrentness,
    RepairCardSubject, RepairCardTarget, RepairCardTestKind, RepairCardV1,
    current_command_platform, repair_card_route_exposable, select_canonical_next_action,
};
use crate::output::path::display_path;
use crate::repair_card_budget::{RepairCardDetailSource, apply_repair_card_budget};
use crate::repair_card_digest::repair_card_semantic_digest;

/// Bounded input selected by the caller (CLI projection wiring lands in #4667,
/// agent ratification in #4669); the builder itself stays pure and performs no
/// IO. Every `Option` is producer-owned: the builder never fabricates a
/// blocker, assertion text, or candidate value.
pub(crate) struct RepairCardInput<'a> {
    pub(crate) snapshot: RepairCardSnapshot,
    pub(crate) subject: RepairCardSubject,
    pub(crate) instruction: &'a FixInstructionSummary,
    pub(crate) readiness: &'a RepairRouteReadiness,
    pub(crate) changed_behavior: String,
    /// Producer-owned exact blocker (for example the first witness limitation
    /// detail or missing-discriminator text); the card copies it verbatim.
    pub(crate) exact_blocker: Option<String>,
    /// Producer-owned witness fact: the expected observation routes through
    /// an observer setup rather than a direct sink.
    pub(crate) has_observer_setup: bool,
    /// Producer-owned suggested-assertion text or observer description.
    pub(crate) assertion_goal_detail: Option<String>,
    /// Producer-owned candidate input/value when the route supplies one.
    pub(crate) candidate_value: Option<String>,
    /// Producer-owned repair-packet eligibility flip
    /// (`RepairPacketEligibility::eligible()`): the packet authority's
    /// fail-closed decision that this seam is safe for a targeted-test repair
    /// route. A card must not present a runnable route the packet authority
    /// would not expose.
    pub(crate) packet_eligible: bool,
    /// The actual repair-attempt authority's refusal for this packet. Static
    /// target evidence alone cannot promise an executable edit surface.
    pub(crate) edit_cage_refusal: Option<String>,
    pub(crate) next_command: Option<&'a CommandSpec>,
    /// Producer-owned canonical packet route, carried as the canonical
    /// action's detail and recompute route.
    pub(crate) packet_route: String,
    pub(crate) allowed_files: Vec<String>,
    pub(crate) forbidden_files: Vec<String>,
    pub(crate) done_when: RepairCardDoneWhen,
    pub(crate) stop_conditions: Vec<String>,
    /// Producer-owned basis for the selected target; falls back to the
    /// selected target's own relation basis (Existing) or owner (Proposed).
    pub(crate) selected_basis: Option<String>,
    pub(crate) rejected_alternatives: Vec<RepairCardRejectedAlternative>,
    pub(crate) attempt: Option<&'a crate::app::repair_attempt::RepairAttemptManifest>,
    pub(crate) limitations: Vec<String>,
    /// Producer-owned detail sources for the load-bearing evidence families
    /// (#4666): the card routes to them instead of embedding their content.
    pub(crate) detail_sources: Vec<RepairCardDetailSource>,
    /// Versioned item/byte budget applied to the wire card. The default is
    /// provisional-but-versioned; #4669 ratifies the numbers.
    pub(crate) budget: RepairCardBudget,
}

/// Project the shared repair authorities into a versioned repair card.
///
/// The subject/readiness gap consistency check compares
/// `subject.seam_content_gap_id` (the seam-side content hash) with the
/// readiness authority's gap id. `subject.canonical_gap_id` is the readable
/// producer id and is not compared against readiness (#8638).
pub(crate) fn build_repair_card(input: &RepairCardInput<'_>) -> Result<RepairCardV1, String> {
    let selected_target = project_target(&input.readiness.target_selection);
    if input.next_command.is_some()
        && !(input.packet_eligible
            && input.edit_cage_refusal.is_none()
            && repair_card_route_exposable(
                input.instruction.state,
                input.readiness.is_repair_ready(),
            ))
    {
        return Err(
            "repair card route gate is closed, so no runnable route can be shown; report this as a ripr bug with the command you ran"
                .to_string(),
        );
    }
    if input.instruction.has_suggested_assertion && input.assertion_goal_detail.is_none() {
        return Err(
            "producer claims a suggested assertion but supplied no assertion text; this is a ripr bug, report it with the command you ran".to_string(),
        );
    }
    if input.subject.seam_id != input.readiness.seam_id {
        return Err("subject seam and readiness seam do not identify one repair".to_string());
    }
    if let (Some(subject_gap), Some(readiness_gap)) = (
        &input.subject.seam_content_gap_id,
        &input.readiness.canonical_gap_id,
    ) && subject_gap != readiness_gap
    {
        return Err("subject gap and readiness gap do not identify one repair".to_string());
    }
    if input.selected_basis.is_some() && selected_target.is_none() {
        return Err("selected basis without a selected target".to_string());
    }
    if input.rejected_alternatives.len() > crate::domain::MAX_REPAIR_CARD_REJECTED_ALTERNATIVES {
        return Err(
            "repair card rejected_alternatives exceed the compact-card boundary; this is a ripr bug, report it with the command you ran".to_string(),
        );
    }
    let selected_basis = input
        .selected_basis
        .clone()
        .or_else(|| selected_basis_from_target(selected_target.as_ref()));
    let canonical_action = canonical_next_action_for_card(input)?;

    let mut missing_evidence = input.readiness.missing_evidence.clone();
    if let Some(refusal) = &input.edit_cage_refusal {
        missing_evidence.push(refusal.clone());
    }
    let mut card = RepairCardV1 {
        schema_version: REPAIR_CARD_SCHEMA_VERSION.to_string(),
        repair_card_id: String::new(),
        snapshot: input.snapshot.clone(),
        subject: input.subject.clone(),
        instruction: input.instruction.clone(),
        readiness: RepairCardReadinessFacts {
            repair_ready: input.readiness.is_repair_ready() && input.edit_cage_refusal.is_none(),
            required_evidence: input.readiness.required_evidence.clone(),
            present_evidence: input.readiness.present_evidence.clone(),
            missing_evidence,
        },
        changed_behavior: input.changed_behavior.clone(),
        exact_blocker: input
            .edit_cage_refusal
            .clone()
            .or_else(|| input.exact_blocker.clone()),
        selected_target,
        assertion_goal: project_assertion_goal(input),
        assertion_goal_detail: input.assertion_goal_detail.clone(),
        candidate_value: input.candidate_value.clone(),
        allowed_files: input.allowed_files.clone(),
        forbidden_files: input.forbidden_files.clone(),
        done_when: input.done_when,
        stop_conditions: input.stop_conditions.clone(),
        // Projected from the canonical decision, never built beside it:
        // `Some` exactly when the shared authority finds the route
        // executable, so the reference and the decision cannot disagree.
        next_action: canonical_action
            .command()
            .map(|command| RepairCardCommandRef {
                command_id: command.command_id.clone(),
                role: serde_role(&command.role),
                display: command.display.clone(),
            }),
        canonical_next_action: Some(canonical_action),
        selected_basis,
        rejected_alternatives: input.rejected_alternatives.clone(),
        attempt: input.attempt.map(project_attempt),
        claim_boundary: REPAIR_CARD_CLAIM_BOUNDARY.to_string(),
        limitations: input.limitations.clone(),
        detail_references: Vec::new(),
        detail_summary: crate::domain::RepairCardDetailSummary::default(),
        complete_evidence_digest: String::new(),
    };
    apply_repair_card_budget(&mut card, &input.detail_sources, &input.budget)?;
    card.repair_card_id = repair_card_semantic_digest(&card)?;
    Ok(card)
}

/// Existing attempts project their recorded edit obligation or a status
/// inspection. A finished after phase does not mean the gap is closed, so
/// status, rather than a terminal-completion claim, owns that distinction.
fn canonical_next_action_for_card(
    input: &RepairCardInput<'_>,
) -> Result<CanonicalNextActionV1, String> {
    let head = input.snapshot.repository_head.clone();
    let continuation = input.attempt.and_then(|manifest| {
        (manifest.state == crate::app::repair_attempt::RepairAttemptState::AwaitingEdit)
            .then(|| {
                crate::agent::human_after_phase_follow_up_for_display(&manifest.next_command, ".")
            })
            // The facade cannot carry trust-bound or explicit-store flags.
            // Keep those obligations with status's existing advanced route.
            .filter(|command| {
                command
                    == &format!(
                        "ripr continue --root . --attempt {}",
                        crate::agent::loop_commands::shell_arg(manifest.repair_attempt_id.as_str())
                    )
            })
            .map(|command| command.replacen(" --root .", "", 1))
    });
    let attempt_route = input.attempt.map(|manifest| {
        continuation.clone().unwrap_or_else(|| {
            format!(
                "ripr agent status{} --attempt {}",
                crate::app::repair_attempt::quoted_store_flag_from_identity(
                    manifest.store.as_ref()
                ),
                crate::agent::loop_commands::shell_arg(manifest.repair_attempt_id.as_str()),
            )
        })
    });
    // Only an edit obligation needs the selector's prerequisite arm. Ended
    // and non-facade attempts use its ordinary read-only inspection arm;
    // none offers an executable command or changes the manifest state.
    let attempts = input
        .attempt
        .filter(|_| continuation.is_some())
        .map(|manifest| NextActionAttemptView {
            id: manifest.repair_attempt_id.as_str().to_string(),
            terminal: false,
            awaits_edit: true,
            restart_recommended: false,
            restart_route: String::new(),
            receipt_ref: attempt_route.clone(),
        })
        .into_iter()
        .collect::<Vec<_>>();
    let route_admitted = input.packet_eligible
        && input.edit_cage_refusal.is_none()
        && repair_card_route_exposable(input.instruction.state, input.readiness.is_repair_ready());
    let limitation = if input.attempt.is_some()
        || input.instruction.state == FixInstructionState::FixSiteReady
    {
        None
    } else if input.instruction.state == FixInstructionState::Unavailable
        && input.readiness.is_repair_ready()
        && input.packet_eligible
        && input.edit_cage_refusal.is_none()
    {
        // #7376: on a clean repository the card's witness pass is
        // diff-scoped and names no finding, so the instruction projects
        // Unavailable while the packet readiness authority is green and
        // `ripr agent repair --phase before` still starts the bounded route
        // for this seam — the same command `ripr pilot` just printed. The
        // generic "exposes no bounded route" wording contradicts that
        // surface (and sits unexplained beside `repair_ready=true`); name
        // the working route and the scope mismatch instead. The route gate
        // above is unchanged: the witness-derived assertion families stay
        // unexposed until an analysis names the seam.
        //
        // The route is named without a `ripr `-prefixed command: this text
        // renders on the same plain-text line as the stop's `see <route>`,
        // and the printed-command paste extractor takes the first `ripr `
        // token on a line for the bare-line fallback — a command spelling
        // ahead of the see-route would steal that extraction and mispair
        // the route's `(PowerShell)` form (printed_command_paste).
        Some(format!(
            "instruction unavailable exposes no witness-derived assertion on this card (the card's witness pass is diff-scoped and no finding names this seam in the current analysis), but the seam is repair-ready and the bounded repair route still exists: rerun `agent repair --seam-id {} --phase before`, the command the pilot step printed for this seam",
            input.subject.seam_id
        ))
    } else {
        Some(format!(
            "instruction {} exposes no bounded route",
            instruction_label(input.instruction.state)
        ))
    };
    let missing_input = if input.attempt.is_some() || route_admitted || limitation.is_some() {
        None
    } else if !input.packet_eligible {
        Some("repair-packet eligibility for this seam".to_string())
    } else if let Some(refusal) = &input.edit_cage_refusal {
        Some(refusal.clone())
    } else if input.readiness.missing_evidence.is_empty() {
        Some("repair readiness for this seam".to_string())
    } else {
        // #10644: the next action reads on a human surface; name the missing
        // fact in plain words while the card's readiness data stays internal.
        Some(
            input
                .readiness
                .missing_evidence
                .iter()
                .map(|evidence| humanize_evidence(evidence))
                .collect::<Vec<_>>()
                .join("; "),
        )
    };
    select_canonical_next_action(&NextActionInput {
        producer: NextActionProducer::RepairCard,
        root: input.snapshot.workspace_identity.clone(),
        // The card's diff-source names the tree state the card's routes
        // read, not the historical analysis input (the card producer
        // gathers from the live tree and never sees the check mode): a
        // clean scope reads committed content, an accepted dirty draft
        // reads working-tree content. The label tracks the evidence
        // actually bound.
        diff_source: match input.snapshot.currentness {
            RepairCardSnapshotCurrentness::Current => NextActionDiffSource::Committed {
                base: None,
                head: Some(head.clone()),
            },
            RepairCardSnapshotCurrentness::AcceptedDirtyDraft => {
                NextActionDiffSource::WorkingTree { head: Some(head) }
            }
        },
        item_id: input.subject.seam_id.clone(),
        check_item: None,
        card_item: Some(input.subject.seam_id.clone()),
        item_candidates: Vec::new(),
        item_candidate_labels: Vec::new(),
        attempts,
        currentness: NextActionCurrentness {
            head_expected: Some(input.snapshot.repository_head.clone()),
            head_observed: Some(input.snapshot.repository_head.clone()),
            config_expected: None,
            config_observed: None,
        },
        offered_command: input.next_command.filter(|_| input.attempt.is_none()),
        route_admitted,
        route_refusal: None,
        missing_input,
        platform: current_command_platform(),
        limitation,
        limitation_route: None,
        detail_route: attempt_route.unwrap_or_else(|| input.packet_route.clone()),
        transition_from: input.attempt.map_or_else(
            || instruction_label(input.instruction.state).to_string(),
            |manifest| {
                crate::app::repair_attempt::repair_attempt_state_label(&manifest.state).to_string()
            },
        ),
        transition_to: input
            .next_command
            .map(|spec| command_effect_label(spec.role).to_string()),
        restart_route: input.packet_route.clone(),
        check_case: None,
        check_repair_route: None,
        check_scope_route: None,
        doctor_recovery: None,
        pilot_delegation: None,
        alternatives: Vec::new(),
        limitations: input.limitations.clone(),
    })
}

/// The wire spelling of an instruction state, exactly as its authority
/// serializes it. Pinned by `instruction_labels_match_wire_spellings`.
fn instruction_label(state: FixInstructionState) -> &'static str {
    match state {
        FixInstructionState::FixSiteReady => "fix_site_ready",
        FixInstructionState::StaticLimitation => "static_limitation",
        FixInstructionState::Stale => "stale",
        FixInstructionState::InspectOnly => "inspect_only",
        FixInstructionState::Unavailable => "unavailable",
    }
}

/// The canonical effect label of an offered command role: what the offering
/// producer claims running that route records. Shared with the task-first
/// repair-start producer (#6305) so the effect vocabulary has one owner.
pub(crate) fn command_effect_label(role: CommandRole) -> &'static str {
    match role {
        CommandRole::Verify => "verification_recorded",
        CommandRole::Receipt => "receipt_recorded",
        CommandRole::Regeneration => "evidence_regenerated",
        CommandRole::Inspection => "packet_inspected",
        CommandRole::TargetedRerun => "rerun_recorded",
        CommandRole::RepairStart => "repair_started",
    }
}

fn project_assertion_goal(input: &RepairCardInput<'_>) -> Option<RepairCardAssertionGoal> {
    if input.instruction.has_suggested_assertion {
        return Some(RepairCardAssertionGoal::SuggestedAssertion);
    }
    if input.has_observer_setup {
        return Some(RepairCardAssertionGoal::ObserverSetup);
    }
    None
}

pub(crate) fn project_target(selection: &RepairTargetSelection) -> Option<RepairCardTarget> {
    match selection {
        RepairTargetSelection::Existing(target) => Some(RepairCardTarget::Existing {
            symbol_id: target.symbol_id().0.clone(),
            file: display_path(target.file()),
            line: target.line(),
            test_kind: match target.test_kind() {
                crate::analysis::test_grip_evidence::TestKind::InlineUnit => {
                    RepairCardTestKind::InlineUnit
                }
                crate::analysis::test_grip_evidence::TestKind::Integration
                | crate::analysis::test_grip_evidence::TestKind::DeclaredIntegration => {
                    RepairCardTestKind::Integration
                }
            },
            relation: target.relation().as_str().to_string(),
            workspace_identity: target.workspace_identity().to_string(),
        }),
        RepairTargetSelection::Proposed(proposal) => {
            let selected =
                crate::analysis::new_test_target::SelectedProposal::from_proposal(proposal);
            Some(RepairCardTarget::Proposed {
                file: selected.file,
                owner: proposal.owner.clone(),
                proposal_kind: match selected.kind {
                    crate::analysis::new_test_target::NewTestKind::InlineUnit => {
                        RepairCardProposedTestKind::InlineUnit
                    }
                    crate::analysis::new_test_target::NewTestKind::Integration => {
                        RepairCardProposedTestKind::Integration
                    }
                },
            })
        }
        RepairTargetSelection::Missing => None,
    }
}

fn selected_basis_from_target(target: Option<&RepairCardTarget>) -> Option<String> {
    match target {
        Some(RepairCardTarget::Existing { relation, .. }) => Some(relation.clone()),
        Some(RepairCardTarget::Proposed { owner, .. }) => Some(owner.clone()),
        None => None,
    }
}

fn project_attempt(
    manifest: &crate::app::repair_attempt::RepairAttemptManifest,
) -> RepairCardAttempt {
    RepairCardAttempt {
        attempt_id: manifest.repair_attempt_id.as_str().to_string(),
        // Copied through the manifest's own serde representation so this
        // projection cannot drift from the attempt authority's vocabulary.
        state: serde_state(&manifest.state),
    }
}

fn serde_state(state: &crate::app::repair_attempt::RepairAttemptState) -> String {
    serde_json::to_string(state)
        .unwrap_or_default()
        .trim_matches('"')
        .to_string()
}

fn serde_role(role: &crate::domain::CommandRole) -> String {
    serde_json::to_string(role)
        .unwrap_or_default()
        .trim_matches('"')
        .to_string()
}

#[cfg(test)]
mod tests;
