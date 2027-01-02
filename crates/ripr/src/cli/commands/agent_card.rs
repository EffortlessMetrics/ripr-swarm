//! `ripr agent card` (#4667): the compact repair-card handoff.
//!
//! This is the CLI adapter layer only. The producer lives in
//! `crate::app::repair_card_handoff`; the card schema and its budget live in
//! `crate::domain` / `crate::repair_card_budget`. This module owns entry
//! resolution, policy omission checks, and the two output shapes: the
//! versioned `RepairCardV1` JSON document (`--json`) and the compact human
//! summary (default), which words the currentness, instruction and done-when
//! enums in plain language (#9244) and never re-derives or enhances them; the
//! wire spellings and `schema_version` stay in `--json`.
//!
//! #5007 (RIPR-SPEC-0202): the adapter also owns the typed-refusal envelope.
//! Every deliberate named refusal of the handoff — seam-not-found,
//! policy-omitted, witness-unavailable, identity-unnameable,
//! budget-overflow, and incomplete-inventory — renders one versioned
//! `agent_card_refusal` document on
//! stdout under `--json` and maps to the decision exit code 3, so an
//! orchestrator branches on the exit status and the typed `error.kind`
//! alone. Human prose stays the non-authority rendering of the kind on
//! stderr. Without `--json` stdout stays empty on a refusal.

use crate::analysis;
use crate::app::agent_brief::AgentBriefPolicy;
use crate::app::repair_card_handoff::AgentCardError;
use crate::app::task_first::CardStartHold;
use crate::cli::CommandError;
use crate::cli::agent::AgentCardOptions;
use crate::cli::commands_context::{ensure_command_root_noted, write_stdout_refusal_json};
use crate::config::load_for_root;
use crate::domain::{
    AgentCardRefusalKind, CardCurrentnessGoal, EditCageGoal, FixInstructionState,
    FocusedExecutionGoal, MutationConfirmationGoal, RepairCardDoneWhen,
    RepairCardSnapshotCurrentness, RepairCardTarget, RepairCardV1, StaticMovementGoal,
};
use crate::output;
use crate::output::agent_card::agent_card_plain_lines;

use super::agent::{
    policy_omitted_seam_hint, policy_omitted_seam_remedy_route, unknown_seam_id_hint,
};

/// Schema version of the `ripr agent card` typed-refusal document
/// (`kind: "agent_card_refusal"`). Deliberately distinct from the success
/// document's `repair_card.v1`, so a consumer dispatching on
/// `schema_version` never confuses a refusal with a card.
const AGENT_CARD_REFUSAL_SCHEMA_VERSION: &str = "0.1";

pub(super) fn run_agent_card(options: AgentCardOptions) -> Result<(), CommandError> {
    print!("{}", agent_card_stdout(options)?);
    Ok(())
}

/// The card command's stdout document without printing it: the pretty JSON
/// card under `--json`, the human prose lines otherwise. Shared by
/// `ripr agent card` (prints immediately) and the task-first `ripr repair`
/// façade, which holds the whole start+card stdout until both succeed so a
/// post-publication card refusal keeps stdout empty (#7032). Byte-identical
/// to what [`run_agent_card`] writes on success.
pub(super) fn agent_card_stdout(options: AgentCardOptions) -> Result<String, CommandError> {
    agent_card_stdout_with(options, None)
}

/// The card printed right after the `ripr repair` start summary: that summary
/// already carries the changed behavior, assertion shape, continue command,
/// packet route and attempt id, so the brief leaves those lines out instead of
/// repeating them in the same stdout. The changed-behavior and assertion
/// lines are left out only when `start_summary` printed the same text.
pub(super) fn agent_card_stdout_after_start(
    options: AgentCardOptions,
    start_summary: &str,
) -> Result<String, CommandError> {
    agent_card_stdout_with(options, Some(start_summary))
}

fn agent_card_stdout_with(
    options: AgentCardOptions,
    start_summary: Option<&str>,
) -> Result<String, CommandError> {
    ensure_command_root_noted(&options.root, "agent card")?;
    let start = crate::app::repair_card_handoff::card_analysis_head(&options.root);
    // Any id `ripr check` or `ripr pilot` prints works here: a finding id, a
    // gap id or a `file:line` goes through the same shared resolver `ripr
    // agent repair` uses; an exact seam id passes through untouched. A refused
    // mapping is a typed `seam_not_found` refusal that keeps the id the caller
    // typed, and a resolved id replaces it so the card matches the exact-id run.
    let options = match super::translate_seam_id_for(
        super::SeamIdSurface::Card,
        &options.root,
        &options.seam_id,
    ) {
        Ok(resolved) => AgentCardOptions {
            seam_id: resolved,
            ..options
        },
        // The resolver could not run (broken config, truncated inventory,
        // analysis error): that says nothing about the id, so it stays the
        // operational failure (exit 2) the card always reported.
        Err(super::SeamIdTranslateError::Operational(message)) => {
            return Err(CommandError::Failure(message));
        }
        Err(error) => {
            return Err(card_refusal_error(
                &options,
                AgentCardRefusalKind::SeamNotFound,
                error.message(),
            ));
        }
    };
    let (card, hold) = match render_agent_card(&options) {
        Ok(card) => card,
        Err(AgentCardError::Refusal { kind, message }) => {
            return Err(card_refusal_error(&options, kind, &message));
        }
        Err(AgentCardError::Operational(message)) => {
            return Err(CommandError::Failure(message));
        }
    };
    start
        .and_then(|head| {
            crate::app::repair_card_handoff::verify_card_head(
                &options.root,
                &head,
                &card.snapshot.repository_head,
            )
        })
        .map_err(CommandError::Failure)?;
    if options.json {
        return Ok(output::json::render_pretty_with_newline(
            &card,
            "agent card",
        )?);
    }
    let packet_command =
        crate::app::repair_card_handoff::bound_packet_command(&options.root, &options.seam_id);
    let mut rendered = String::new();
    // Default: the short plain brief. `--verbose` keeps the full field ledger
    // (producer, subject, non-claim, detail routes); `--json` is the contract.
    let lines = if crate::is_verbose() {
        let mut lines = agent_card_prose_lines(&card, &packet_command, Some(&options.root));
        // #11397: the card's own readiness is evidence readiness; the start
        // gate `ripr repair` applies is a separate fact, so name it here.
        if let Some(hold) = &hold {
            lines.insert(1, format!("  repair start: held ({})", hold.reason));
        }
        lines
    } else {
        agent_card_plain_lines(
            &card,
            &packet_command,
            Some(&options.root),
            hold.as_ref(),
            start_summary,
        )
    };
    for line in lines {
        rendered.push_str(&line);
        rendered.push('\n');
    }
    Ok(crate::app::printed_names::keep_listed_names_on_one_line(
        &options.root,
        rendered,
    ))
}

/// A deliberate named refusal maps to the decision exit code 3, as the
/// verify/verify-execute/repair siblings do. Under `--json` the typed envelope
/// is the machine answer and goes to stdout, like `check`/`agent packet`; the
/// prose message still reaches stderr through `CommandError` as the human
/// rendering.
fn card_refusal_error(
    options: &AgentCardOptions,
    kind: AgentCardRefusalKind,
    message: &str,
) -> CommandError {
    if options.json {
        match render_agent_card_refusal(options, kind, message) {
            // A JSON document, not report text: bidi characters become JSON
            // escapes so the envelope stays parseable (#6309).
            Ok(rendered) => {
                if let Err(failure) = write_stdout_refusal_json(rendered) {
                    return CommandError::Failure(failure);
                }
            }
            // No envelope could be produced, so no machine answer exists: an
            // operational failure (exit 2), not decision 3.
            Err(render_error) => return CommandError::Failure(render_error),
        }
    }
    CommandError::Decision(message.to_string())
}

/// Render the versioned typed-refusal document of an `agent card` refusal:
/// the schema version, the document kind, and one typed `error` block
/// naming the refusal kind, the seam id the call asked for, the exact
/// human prose (the non-authority rendering), and the typed remedy route
/// an orchestrator can run instead.
fn render_agent_card_refusal(
    options: &AgentCardOptions,
    kind: AgentCardRefusalKind,
    message: &str,
) -> Result<String, String> {
    let document = serde_json::json!({
        "schema_version": AGENT_CARD_REFUSAL_SCHEMA_VERSION,
        "kind": "agent_card_refusal",
        "error": {
            "kind": kind.as_str(),
            "seam_id": options.seam_id,
            "message": message,
            "remedy_route": refusal_remedy_route(&options.root, &options.seam_id, kind),
            "remedy": crate::domain::RefusalRemedy::from_prose(message),
        }
    });
    serde_json::to_string_pretty(&document)
        .map(|rendered| format!("{rendered}\n"))
        .map_err(|error| format!("serialize agent card refusal document failed: {error}; report this as a ripr bug with the command you ran"))
}

/// The typed remedy route of one refusal kind: the opposite-remedy pairs the
/// issue calls out (re-list seams vs check policy config vs rerun analysis
/// vs retrieve the full packet) stay distinguishable without prose parsing.
/// The root binds the same way `unknown_seam_id_hint` binds it.
fn refusal_remedy_route(
    root: &std::path::Path,
    seam_id: &str,
    kind: AgentCardRefusalKind,
) -> String {
    let root_path = root;
    let root = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &root.to_string_lossy(),
    ));
    match kind {
        // #13791: a TypeScript/Python preview finding or gap id has no seam
        // and never will, so re-listing seams cannot find it. Its typed route
        // is the same `check --format agent` command the refusal prose names
        // (one owner renders both). Unknown and Rust-shaped ids keep pilot.
        AgentCardRefusalKind::SeamNotFound
            if crate::app::task_first::preview_item_language(seam_id).is_some() =>
        {
            crate::app::task_first::preview_check_command(
                root_path,
                crate::app::task_first::PreviewCheckInput::Default,
            )
        }
        AgentCardRefusalKind::SeamNotFound => {
            format!("ripr pilot --root {root}")
        }
        AgentCardRefusalKind::PolicyOmitted => policy_omitted_seam_remedy_route(root_path, seam_id),
        AgentCardRefusalKind::WitnessUnavailable => {
            format!("ripr check --root {root} --json")
        }
        AgentCardRefusalKind::IdentityUnnameable
        | AgentCardRefusalKind::BudgetOverflow
        | AgentCardRefusalKind::IncompleteInventory => {
            crate::app::repair_card_handoff::bound_packet_command(root_path, seam_id)
        }
    }
}

fn render_agent_card(
    options: &AgentCardOptions,
) -> Result<(RepairCardV1, Option<CardStartHold>), AgentCardError> {
    let config = load_for_root(&options.root).map_err(AgentCardError::operational)?;
    let (classified, limit_info) =
        analysis::inventory_classified_seams_at_with_config(&options.root, &config)
            .map_err(AgentCardError::operational)?;
    if let Some(refusal) = truncated_inventory_refusal(&limit_info, &options.root, &options.seam_id)
    {
        // #7179 review: a capped candidate inventory can omit a nested
        // same-kind sibling, so most-specific selection could credit this
        // outer seam with an inner seam's finding. The card refuses instead
        // of binding against an incomplete candidate set.
        return Err(refusal);
    }
    let entry = classified
        .iter()
        .find(|entry| entry.seam.id().as_str() == options.seam_id)
        .ok_or_else(|| {
            // #5007: a typed refusal; the prose stays byte-identical to the
            // pre-typing rendering, and the kind is the contract.
            AgentCardError::refusal(
                AgentCardRefusalKind::SeamNotFound,
                format!(
                    "agent card seam_id {} was not found. {}",
                    options.seam_id,
                    unknown_seam_id_hint(&options.root, &options.seam_id)
                ),
            )
        })?;

    let policy = AgentBriefPolicy::from_config(&config);
    if let Some(reason) = policy.omission_reason_for_class(entry.class, Some(entry.seam.file())) {
        // #5007 / #7736: a policy decision has its own recovery guidance;
        // re-listing seams cannot fix it.
        return Err(AgentCardError::refusal(
            AgentCardRefusalKind::PolicyOmitted,
            format!(
                "agent card seam_id {} {reason}. {}",
                options.seam_id,
                policy_omitted_seam_hint(&options.root, &options.seam_id)
            ),
        ));
    }

    let card = crate::app::repair_card_handoff::repair_card_for_entry(
        entry,
        &options.root,
        &config,
        &classified,
        options.base.as_deref(),
    )?;
    // #11397: the start gate `ripr repair` applies, asked once here, so the
    // plain brief never says "ready" for a gap the repair command refuses.
    let hold = crate::app::task_first::card_start_hold(&options.root, entry, policy);
    Ok((card, hold))
}

/// The typed refusal for a truncated seam candidate inventory: `Some` only
/// when the repo seam limit cut the inventory, because the card's sibling
/// join (#7179) needs every same-kind candidate to pick the most-specific
/// span. `None` keeps the complete-inventory behavior byte-identical.
fn truncated_inventory_refusal(
    limit_info: &Option<crate::analysis::SeamLimitInfo>,
    root: &std::path::Path,
    seam_id: &str,
) -> Option<AgentCardError> {
    limit_info.as_ref().map(|limit| {
        AgentCardError::refusal(
            AgentCardRefusalKind::IncompleteInventory,
            format!(
                "agent card seam_id {seam_id} was refused: the seam candidate inventory was \
                 truncated by the repo seam limit ({} of {} seams analyzed), so nested same-kind \
                 siblings may be missing and the card cannot be produced safely. Raise \
                 RIPR_REPO_EXPOSURE_SEAM_LIMIT (0 removes the cap) and re-run, or retrieve the \
                 full packet: {}.",
                limit.analyzed,
                limit.total,
                crate::app::repair_card_handoff::bound_packet_command(root, seam_id)
            ),
        )
    })
}

/// The default human output projects the card's typed fields without
/// re-deriving them. Detail families sharing a state and destination appear
/// together at the first such reference, with their family order preserved;
/// every omitted family keeps its typed reference. The one
/// enhancement over a raw field dump is the explicit non-actionable reason
/// when the card carries no next action, because a silent absence there reads
/// as a bug, not a gate decision.
///
/// Crate-visible for the #4669 usability measurement, which counts the human
/// presentation separately from the JSON wire shape (RIPR-SPEC-0196).
/// The wire spelling of a typed value, presented verbatim in the human
/// summary (the enum remains the authority; the renderer never re-interprets
/// a value and never prints a `{:?}` debug spelling).
fn wire_name<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".to_string())
}

/// `paste_root` binds the canonical next-action block to the selected
/// repository for copy/paste (#3999); measurement callers with no checkout
/// pass `None` and keep the portable render.
pub(crate) fn agent_card_prose_lines(
    card: &RepairCardV1,
    packet_command: &str,
    paste_root: Option<&std::path::Path>,
) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!("Repair card {}", card.repair_card_id));
    // The `repair_card.v1` schema identity is a machine contract: `--json`
    // carries it as `schema_version`. A newcomer cannot act on it, so the
    // human summary leaves it out (#9244).
    let mut subject = format!("  seam: {}", card.subject.seam_id);
    if let Some(finding_id) = &card.subject.finding_id {
        subject.push_str(&format!(" (finding {finding_id})"));
    }
    lines.push(subject);
    lines.push(format!(
        "  snapshot: {} @ {} ({})",
        card.snapshot.workspace_identity,
        card.snapshot.repository_head,
        snapshot_currentness_words(card.snapshot.currentness)
    ));
    lines.push(format!(
        "  instruction: {} (fix site: {}, suggested assertion: {})",
        instruction_state_words(card.instruction.state),
        yes_no(card.instruction.has_fix_site),
        yes_no(card.instruction.has_suggested_assertion)
    ));
    // #10644: this readiness line renders for a human reader, so translate
    // the internal evidence codes; the card's wire data keeps them stable.
    let missing = if card.readiness.missing_evidence.is_empty() {
        "none".to_string()
    } else {
        card.readiness
            .missing_evidence
            .iter()
            .map(|evidence| analysis::repair_route::humanize_evidence(evidence))
            .collect::<Vec<_>>()
            .join("; ")
    };
    lines.push(format!(
        "  readiness: repair_ready={} (missing evidence: {missing})",
        card.readiness.repair_ready
    ));
    lines.push(format!("  changed behavior: {}", card.changed_behavior));
    lines.push(format!(
        "  blocker: {}",
        card.exact_blocker.as_deref().unwrap_or("-")
    ));
    if let Some(goal) = &card.assertion_goal {
        lines.push(format!(
            "  assertion goal: {}: {}",
            wire_name(goal),
            card.assertion_goal_detail.as_deref().unwrap_or("-")
        ));
    }
    if let Some(target) = &card.selected_target {
        let rendered = match target {
            RepairCardTarget::Existing {
                symbol_id,
                file,
                line,
                test_kind,
                relation,
                workspace_identity: _,
            } => format!(
                "  selected target: existing {symbol_id} {file}:{line} ({} test, relation {relation})",
                wire_name(test_kind)
            ),
            RepairCardTarget::Proposed {
                file,
                owner,
                proposal_kind,
            } => format!(
                "  selected target: proposed {owner} in {file} ({} test)",
                wire_name(proposal_kind)
            ),
        };
        lines.push(rendered);
    }
    // The next-action section renders the canonical decision (#6304), so the
    // human prose and the wire DTO share one authority. Cards minted before
    // the canonical field keep the legacy reference-only rendering.
    match &card.canonical_next_action {
        Some(action) => {
            let block = match paste_root {
                Some(root) => {
                    crate::output::next_action::render_next_action_human_at_root(action, root)
                }
                None => crate::output::next_action::render_next_action_human(action),
            };
            for line in block.lines() {
                lines.push(line.to_string());
            }
        }
        None => match &card.next_action {
            Some(action) => {
                lines.push(format!("  next action: {} ({})", action.display, action.command_id));
            }
            None => lines.push(format!(
                "  next action: none (instruction: {}; repair_ready={}; no bounded route; inspect the detail references below)",
                instruction_state_words(card.instruction.state),
                card.readiness.repair_ready
            )),
        },
    }
    if !card.allowed_files.is_empty() || !card.forbidden_files.is_empty() {
        lines.push(format!(
            "  edit cage: allowed=[{}] forbidden=[{}]",
            card.allowed_files.join(", "),
            card.forbidden_files.join(", ")
        ));
    }
    lines.push(done_when_line(&card.done_when));
    for stop in &card.stop_conditions {
        lines.push(format!(
            "  stop: {}",
            crate::output::human::plain_repair_card_user_wording(stop)
        ));
    }
    // Group only references with identical destination, state and reason.
    // Each family remains named, and a stale or missing reference cannot be
    // merged into a current one merely because its route is the same.
    let same_detail = |a: &crate::domain::RepairCardDetailRef,
                       b: &crate::domain::RepairCardDetailRef| {
        a.state == b.state && a.route == b.route && a.unavailable_reason == b.unavailable_reason
    };
    for (index, reference) in card.detail_references.iter().enumerate() {
        if card.detail_references[..index]
            .iter()
            .any(|earlier| same_detail(earlier, reference))
        {
            continue;
        }
        let families = card.detail_references[index..]
            .iter()
            .filter(|other| same_detail(other, reference))
            .map(|other| wire_name(&other.family))
            .collect::<Vec<_>>()
            .join(", ");
        let state = wire_name(&reference.state);
        match &reference.route {
            Some(route) => lines.push(format!("  detail [{families}] ({state}): {route}")),
            None => lines.push(format!(
                "  detail [{families}] ({state}): unavailable ({})",
                reference
                    .unavailable_reason
                    .as_deref()
                    .unwrap_or("no reason recorded")
            )),
        }
    }
    // The canonical next-action block above already prints a `limitations:`
    // line; repeating its entries a few lines later reads as a second,
    // different set of caveats (#9033), so the closing line carries only the
    // card entries the block did not already say.
    let already_shown: &[String] = card
        .canonical_next_action
        .as_ref()
        .map_or(&[], |action| action.limitations());
    let card_only: Vec<&str> = card
        .limitations
        .iter()
        .filter(|limitation| !already_shown.contains(limitation))
        .map(String::as_str)
        .collect();
    if !card_only.is_empty() {
        lines.push(format!("  limitations: {}", card_only.join("; ")));
    }
    if let Some(attempt) = &card.attempt {
        lines.push(format!(
            "  attempt: {} ({})",
            attempt.attempt_id, attempt.state
        ));
    }
    // The closing packet command is the caller's: the CLI passes one bound
    // to the selected root so it runs when pasted from any directory (#3999).
    // The card's own typed next action and detail routes stay portable (#4666
    // portability contract) and are printed verbatim above.
    lines.push(format!("  full packet: {packet_command}"));
    // A path with an apostrophe needs doubled quotes in PowerShell, so the
    // bash line alone would split there. Same translator as every other
    // plain-text command surface.
    if let Some(form) = crate::output::markdown::powershell_text_variant(packet_command) {
        lines.push(format!("  (PowerShell) {form}"));
    }
    lines
}

/// Plain-language spelling of the snapshot currentness for the human summary.
/// The wire value stays in `--json`; the match is exhaustive so a new variant
/// must choose its wording.
fn snapshot_currentness_words(value: RepairCardSnapshotCurrentness) -> &'static str {
    match value {
        RepairCardSnapshotCurrentness::Current => "this seam's files match committed HEAD",
        RepairCardSnapshotCurrentness::AcceptedDirtyDraft => {
            "uncommitted changes in this seam's files"
        }
    }
}

fn instruction_state_words(value: FixInstructionState) -> &'static str {
    match value {
        FixInstructionState::FixSiteReady => "fix site found, no exact edit ready",
        FixInstructionState::StaticLimitation => "static limitation, no bounded repair route",
        FixInstructionState::Stale => "stale, refresh the analysis first",
        FixInstructionState::InspectOnly => "inspect only, nothing to fix",
        FixInstructionState::Unavailable => "no witness available",
    }
}

/// One sentence-fragment list per done-when axis, in plain words. The five
/// axes stay separate (#3166); the wire spellings remain in `--json`.
fn done_when_line(done: &RepairCardDoneWhen) -> String {
    let static_movement = match done.static_movement {
        StaticMovementGoal::ClosedBySelectedRoute => "the selected route closes the gap",
        StaticMovementGoal::ImprovedAccordingToSelectedRoute => {
            "the selected route improves the gap"
        }
    };
    let focused = match done.focused_test_execution {
        FocusedExecutionGoal::VerifiedPass => "the focused test passes",
        FocusedExecutionGoal::ExplicitlyNotRun => "ripr does not run the focused test",
    };
    let cage = match done.edit_cage {
        EditCageGoal::Compliant => "edits stay inside the edit cage",
    };
    let mutation = match done.mutation_confirmation {
        MutationConfirmationGoal::NotRequested => "mutation testing is not requested",
        MutationConfirmationGoal::OptionalSeparateConfirmation => {
            "mutation confirmation is optional and separate"
        }
    };
    let currentness = match done.currentness {
        CardCurrentnessGoal::Current => "the snapshot is current",
        CardCurrentnessGoal::AcceptedDirtyDraft => "the uncommitted draft snapshot is accepted",
    };
    format!("  done when: {static_movement}; {focused}; {cage}; {mutation}; {currentness}")
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

#[cfg(test)]
#[path = "agent_card_tests.rs"]
mod tests;
