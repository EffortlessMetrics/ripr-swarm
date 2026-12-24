//! Semantic digest for `RepairCardV1` (RIPR-SPEC-0192, #4663; detail
//! references added under RIPR-SPEC-0193, #4666).
//!
//! The digest logic lives at the crate root, not in `domain`, because domain
//! must not know JSON rendering (see `command_spec_digest.rs` for the same
//! split). The scoped input below names every load-bearing card field except
//! the digest itself; presentation-only fields (`next_action.display`) never
//! enter identity.

use crate::domain::{
    FixInstructionSummary, RepairCardAssertionGoal, RepairCardAttempt, RepairCardDetailFamily,
    RepairCardDetailState, RepairCardDoneWhen, RepairCardReadinessFacts, RepairCardSnapshot,
    RepairCardSubject, RepairCardTarget, RepairCardV1,
};

/// The scoped semantic surface: every load-bearing field except the digest
/// itself. Presentation-only fields (`next_action.display`) and identity-free
/// envelope fields are excluded here.
#[derive(serde::Serialize)]
struct RepairCardDigestInput<'a> {
    schema_version: &'a str,
    snapshot: &'a RepairCardSnapshot,
    subject: &'a RepairCardSubject,
    instruction: &'a FixInstructionSummary,
    readiness: &'a RepairCardReadinessFacts,
    changed_behavior: &'a str,
    exact_blocker: &'a Option<String>,
    selected_target: &'a Option<RepairCardTarget>,
    assertion_goal: &'a Option<RepairCardAssertionGoal>,
    assertion_goal_detail: &'a Option<String>,
    candidate_value: &'a Option<String>,
    allowed_files: &'a [String],
    forbidden_files: &'a [String],
    done_when: &'a RepairCardDoneWhen,
    stop_conditions: &'a [String],
    next_action: Option<RepairCardDigestCommandRef<'a>>,
    canonical_next_action: Option<RepairCardDigestNextAction>,
    selected_basis: &'a Option<String>,
    rejected_alternatives: &'a [crate::domain::RepairCardRejectedAlternative],
    attempt: &'a Option<RepairCardAttempt>,
    claim_boundary: &'a str,
    limitations: &'a [String],
    /// Routed detail identity: family, producer-reported state, and content
    /// digest. Retrieval routes, ordinals, byte counts, and the budget summary
    /// are presentation/detail and never enter identity (#4666).
    detail_references: Vec<RepairCardDigestDetail<'a>>,
}

#[derive(serde::Serialize)]
struct RepairCardDigestDetail<'a> {
    family: &'a RepairCardDetailFamily,
    state: &'a RepairCardDetailState,
    detail_digest: &'a str,
}

#[derive(serde::Serialize)]
struct RepairCardDigestCommandRef<'a> {
    command_id: &'a str,
    role: &'a str,
}

/// The canonical decision behind `next_action`: schema, producer, class,
/// command identity, stop kind, and transition labels. Subject, currentness,
/// and limitations are already digested through the card's own fields;
/// displays, stop details, and alternative routes are presentation or may
/// bind a concrete root, so they stay out like `next_action.display`.
#[derive(serde::Serialize)]
struct RepairCardDigestNextAction {
    schema_version: String,
    producer: String,
    action_class: String,
    command_id: Option<String>,
    command_role: Option<String>,
    stop_kind: Option<String>,
    transition_from: Option<String>,
    transition_to: Option<String>,
}

/// Compute the portable semantic digest of a card. Equivalent roots and
/// presentation-only changes (command display strings) preserve identity;
/// any load-bearing field move remints it.
pub(crate) fn repair_card_semantic_digest(card: &RepairCardV1) -> Result<String, String> {
    let input = RepairCardDigestInput {
        schema_version: &card.schema_version,
        snapshot: &card.snapshot,
        subject: &card.subject,
        instruction: &card.instruction,
        readiness: &card.readiness,
        changed_behavior: &card.changed_behavior,
        exact_blocker: &card.exact_blocker,
        selected_target: &card.selected_target,
        assertion_goal: &card.assertion_goal,
        assertion_goal_detail: &card.assertion_goal_detail,
        candidate_value: &card.candidate_value,
        allowed_files: &card.allowed_files,
        forbidden_files: &card.forbidden_files,
        done_when: &card.done_when,
        stop_conditions: &card.stop_conditions,
        next_action: card
            .next_action
            .as_ref()
            .map(|command| RepairCardDigestCommandRef {
                command_id: command.command_id.as_str(),
                role: &command.role,
            }),
        canonical_next_action: card.canonical_next_action.as_ref().map(|action| {
            RepairCardDigestNextAction {
                schema_version: action.schema_version().to_string(),
                producer: action.producer().as_str().to_string(),
                action_class: action.action_class().as_str().to_string(),
                command_id: action
                    .command()
                    .map(|command| command.command_id.as_str().to_string()),
                command_role: action.command().map(|command| {
                    serde_json::to_value(command.role)
                        .ok()
                        .and_then(|role| role.as_str().map(str::to_string))
                        .unwrap_or_else(|| "unknown".to_string())
                }),
                stop_kind: action.stop().map(|stop| stop.kind().to_string()),
                transition_from: action
                    .expected_transition()
                    .map(|transition| transition.from_state.clone()),
                transition_to: action
                    .expected_transition()
                    .map(|transition| transition.to_state.clone()),
            }
        }),
        selected_basis: &card.selected_basis,
        rejected_alternatives: &card.rejected_alternatives,
        attempt: &card.attempt,
        claim_boundary: &card.claim_boundary,
        limitations: &card.limitations,
        detail_references: card
            .detail_references
            .iter()
            .map(|reference| RepairCardDigestDetail {
                family: &reference.family,
                state: &reference.state,
                detail_digest: &reference.detail_digest,
            })
            .collect(),
    };
    let serialized = serde_json::to_string(&input)
        .map_err(|error| format!("repair card digest serialization failed: {error}; report this as a ripr bug with the command that produced it"))?;
    Ok(sha256_hex(serialized.as_bytes()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests;
