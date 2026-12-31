//! Render classified seam gaps as agent-ready packets per
//! RIPR-SPEC-0005 (and the agent-packet shape in
//! `docs/OUTPUT_SCHEMA.md` § "Agent Seam Packets").
//!
//! Packets are emitted for queue-visible classes
//! (`repair_packet_queue_visible`):
//!
//! - Gap classes (`Ungripped`, `WeaklyGripped`, `ReachableUnrevealed`)
//!   emit a `task: "write_targeted_test"` packet when the producer-owned
//!   repair route is ready, else `task: "inspect_static_limitation"`.
//! - Static limitations (the four `*_unknown` classes and `Opaque`) emit
//!   a conservative `task: "inspect_static_limitation"` packet so the
//!   agent at least sees the static boundary that hides evidence (#6775).
//!
//! `StronglyGripped`, `Intentional`, and `Suppressed` produce no
//! packet — there is nothing for the agent to do.
//!
//! The packet schema is **0.5**, intentionally distinct from the
//! repo-exposure report's 0.1, because the packet is a separate
//! contract aimed at coding agents rather than reviewers. `0.5` states the
//! edit cage on each seam packet (`allowed_edit_surface`, `forbidden_files`,
//! `must_not_change`, #4330) and drops the POSIX-only `mkdir -p` prefix from
//! `next.before_snapshot_command`; `0.5` also adds the optional
//! envelope-level `repair_attempt` continuation block carried by the
//! `ripr agent repair --phase before` success stdout (#4329), while every
//! other projection keeps the `0.4` shape.

use crate::agent::command_specs::{command_display_is_nonblank, command_displays_are_complete};
use crate::agent::loop_commands::{
    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT, WORKFLOW_AGENT_RECEIPT_ARTIFACT,
    WORKFLOW_AGENT_VERIFY_ARTIFACT, WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT,
    WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT, agent_receipt_command, agent_verify_command,
    check_analysis_outcome_command, check_repo_exposure_command, shell_arg,
};
use crate::analysis::ClassifiedSeam;
use crate::analysis::canonical_gap::{CanonicalGapIdentity, canonical_gap_identities};
use crate::analysis::repair_route::{
    NewTestKind, RepairTargetSelection, cross_language_test_target_unresolved,
    is_safe_for_repair_packet, repair_packet_eligibility, repair_packet_queue_visible,
};
use crate::analysis::seams::{
    ExpectedSink, OwnerCallShape, RequiredDiscriminator, SeamGripClass, SeamKind,
};
use crate::analysis::test_grip_evidence::{
    MATCH_ARM_START_REASON, RelatedTestGrip, TestGripEvidence,
};
use crate::analysis_outcome::{AnalysisLimitation, AnalysisOutcome};
pub(crate) use crate::app::AGENT_SEAM_PACKET_SCHEMA_VERSION;
use crate::app::analysis_outcome_artifact::analysis_outcome_projection;
use crate::app::causal_projection::CausalDeltaArtifact;
use crate::domain::CommandRole;
use crate::output::evidence_record::{
    CROSS_LANGUAGE_TARGET_UNRESOLVED_REPAIR_ROUTE, evidence_record_json_value,
    evidence_record_with_bound_verify_command, workflow_snapshot_verify_command,
    workflow_snapshot_verify_command_for,
};
use crate::output::first_pr::STATIC_EVIDENCE_BOUNDARY;
use crate::output::gap_decision_ledger::{GapRecord, GapRepairRoute, projection_eligible};
use crate::output::json::escape as json_escape;
use crate::output::markdown::code_span;
use crate::output::path::{display_path, display_path_text};
use crate::output::receipt_lifecycle::{
    RECEIPT_GAP_MISMATCH, RECEIPT_MOVEMENT_IMPROVED, RECEIPT_MOVEMENT_UNCHANGED, RECEIPT_STALE,
    normalize_receipt_lifecycle_state, receipt_lifecycle_state_from_movement,
};
use crate::output::repo_exposure::RepoExposureLimit;
use crate::repair_guidance::{
    AssertionBasis, AssertionGuidance, AssertionGuidanceView, AssertionKind, AssertionState,
    DiscriminatorAvailability, DiscriminatorState, GapRouteGuidanceFacts, GuidanceReason,
    GuidanceRecovery, ObserverKind, SeamAssertionFacts,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[path = "agent_seam_packets/unreadable.rs"]
mod unreadable;
pub(crate) use unreadable::render_agent_seam_packets_json_for_root_with_limitations;

/// Cap on related-tests rendered per packet. Mirrors the JSON-side
/// limit in `output::repo_exposure` so an agent inspecting the same
/// seam from either artifact sees the same evidence size.
const MAX_RELATED_TESTS_PER_PACKET: usize = 8;

/// Boilerplate string surfaced under `runtime_confirmation` to remind
/// agents that static evidence is preflight, not proof.
const RUNTIME_CONFIRMATION_NOTE: &str =
    "optional cargo-mutants confirmation; ripr reports static evidence only";

/// Repair route for a pilot packet bound (#11951).
const PILOT_PACKET_BOUND_ROUTE: &str = "Set RIPR_PILOT_PACKET_BUDGET=0 and rerun `ripr pilot` to write every packet, or run `ripr check --format agent-seam-packets-json` for the full set.";

/// Packet task for a seam the agent can repair with a targeted test.
pub(crate) const TASK_WRITE_TARGETED_TEST: &str = "write_targeted_test";

/// Root the rendered repair-loop commands assume. The packet carries no
/// workspace path of its own, and the receipt command already projected
/// through `evidence_record` uses the same `--root .`, so the whole
/// envelope stays consistent for an agent running from the workspace root.
const REPAIR_LOOP_ROOT: &str = ".";

/// Mode the rendered before/after snapshot commands use. Matches the draft
/// default `ripr agent status` and `first-useful-action` already publish.
const REPAIR_LOOP_MODE: &str = "draft";

/// The production-code statement carried in the packet's `must_not_change`
/// field (#4330): the repair edits only the focused test surface.
pub(crate) const EDIT_CAGE_PRODUCTION_STATEMENT: &str =
    "Do not edit production code; only the files in allowed_edit_surface may change.";

/// The terminality warning carried in the packet's `must_not_change` field
/// and the before-phase TTY narration (#4330): violating the unstated cage
/// used to be the only way an agent learned it existed.
/// The `must_not_change` statement for a repair confined to a production
/// file's inline test module (#5210): the cage admits only new test functions
/// (and `use` items) inserted into that module's body.
pub(crate) fn inline_test_module_edit_statement(file: &str, module: &str) -> String {
    format!(
        "in {file}, only insert new test functions inside the existing `#[cfg(test)] mod {module}`; production code, the module declaration, and existing tests must stay byte-identical"
    )
}

pub(crate) const EDIT_CAGE_TERMINALITY_WARNING: &str =
    "editing any file outside allowed_edit_surface fails the repair attempt terminally";

/// Honesty label carried next to `suggested_test_command`. The recommended
/// test does not exist yet, so the `cargo test` filter selects nothing until
/// the agent has written it.
const SUGGESTED_TEST_COMMAND_STATUS: &str = "runnable_after_the_suggested_test_exists";

fn insert_analysis_outcome_projection(
    object: &mut serde_json::Map<String, Value>,
    analysis_outcome: Option<&AnalysisOutcome>,
    required: bool,
) {
    let projection = analysis_outcome_projection(analysis_outcome, required);
    object.insert(
        "analysis_outcome_status".to_string(),
        Value::String(projection.status.to_string()),
    );
    object.insert(
        "analysis_outcome_error".to_string(),
        projection.error.map(Value::String).unwrap_or(Value::Null),
    );
    object.insert("analysis_outcome".to_string(), projection.outcome);
}

fn push_analysis_outcome_projection(
    out: &mut String,
    analysis_outcome: Option<&AnalysisOutcome>,
    required: bool,
) {
    let projection = analysis_outcome_projection(analysis_outcome, required);
    out.push_str(&format!(
        "  \"analysis_outcome_status\": \"{}\",\n",
        projection.status
    ));
    let error = projection
        .error
        .map(|error| format!("\"{}\"", json_escape(&error)))
        .unwrap_or_else(|| "null".to_string());
    out.push_str(&format!("  \"analysis_outcome_error\": {error},\n"));
    let outcome_json = match serde_json::to_string(&projection.outcome) {
        Ok(value) => value,
        Err(_) => "null".to_string(),
    };
    out.push_str("  \"analysis_outcome\": ");
    out.push_str(&outcome_json);
    out.push_str(",\n");
}

/// Render every queue-visible `ClassifiedSeam` in `classified` as an agent
/// packet, returning a JSON object with a `packets` array. Strongly-gripped,
/// intentional, and suppressed seams are skipped. Static-limitation seams
/// (opaque and the `*_unknown` classes) emit a conservative
/// `inspect_static_limitation` packet so the agent at least sees the static
/// boundary that hides evidence.
///
/// When `limit_info` is `Some`, the artifact carries a `limitations[]` block
/// so consumers know which cap bounded the output and how to lift that cap.
#[cfg(test)]
pub(crate) fn render_agent_seam_packets_json(
    classified: &[ClassifiedSeam],
    limit_info: Option<RepoExposureLimit<'_>>,
) -> String {
    render_agent_seam_packets_json_with_causal(classified, limit_info, None, None)
}

pub(crate) fn render_agent_seam_packets_json_with_causal<'g>(
    classified: &[ClassifiedSeam],
    limit_info: Option<RepoExposureLimit<'_>>,
    causal_projection: Option<&CausalDeltaArtifact>,
    repair_start_gate: impl Into<crate::output::evidence_record::RepairStartVeto<'g>>,
) -> String {
    let repair_start_gate = repair_start_gate.into();
    render_agent_seam_packets_json_with_causal_and_outcome(
        classified,
        limit_info,
        causal_projection,
        None,
        false,
        repair_start_gate,
    )
}

pub(crate) fn render_agent_seam_packets_json_with_causal_and_outcome<'g>(
    classified: &[ClassifiedSeam],
    limit_info: Option<RepoExposureLimit<'_>>,
    causal_projection: Option<&CausalDeltaArtifact>,
    analysis_outcome: Option<&AnalysisOutcome>,
    analysis_outcome_required: bool,
    repair_start_gate: impl Into<crate::output::evidence_record::RepairStartVeto<'g>>,
) -> String {
    let repair_start_gate = repair_start_gate.into();
    render_agent_seam_packets_json_with_root(
        classified,
        limit_info,
        causal_projection,
        analysis_outcome,
        analysis_outcome_required,
        PacketCommandContext::Portable,
        &[],
        None,
        &[],
        repair_start_gate,
    )
}

/// The pilot packet names the repository pilot analyzed, so its loop
/// commands bind that root instead of `.`; a portable `--root .` whose
/// redirect anchors at the renderer's working directory sends every
/// snapshot to the wrong repository when pilot ran with `--root X` (#5324).
#[cfg(test)]
pub(crate) fn render_agent_seam_packets_json_for_root(
    classified: &[ClassifiedSeam],
    limit_info: Option<RepoExposureLimit<'_>>,
    causal_projection: Option<&CausalDeltaArtifact>,
    root: &str,
    declined: &[crate::analysis::DeclinedRustFile],
    bound: Option<PacketBound>,
) -> String {
    render_agent_seam_packets_json_with_root(
        classified,
        limit_info,
        causal_projection,
        None,
        false,
        PacketCommandContext::Standalone { root },
        declined,
        bound,
        &[],
        None.into(),
    )
}

/// How many packets a pilot artifact carries (#11951). A repo-scope run can
/// hold hundreds of packets (2-4 MB), more than an agent can read, so the
/// pilot file keeps the first `max` packets and discloses the rest in
/// `limitations[]`. The bound is a presentation cut: it never changes which
/// seams are packet-eligible, any packet's content, or the `next` block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PacketBound {
    pub(crate) max: usize,
    pub(crate) source: crate::analysis::SeamLimitSource,
}

#[derive(Clone, Copy)]
pub(crate) enum PacketCommandContext<'a> {
    Portable,
    Standalone {
        root: &'a str,
    },
    Prepared {
        root: &'a str,
        attempt_id: &'a str,
        authorization_suffix: Option<&'a str>,
    },
}

/// Render an agent-seam-packets refusal document (#7332) for a run that
/// never analyzed. Keeps the format's own envelope conventions:
/// `scope: "repo"`, the `run_status`/`limitations[]` pair (here `refused`
/// with the typed refusal identity as the limitation category), and an
/// empty `packets` array with `packets_total: 0` — parseable as
/// `agent-seam-packets-json`, never zero bytes, and no `next` block because
/// there is no packet to act on.
pub(crate) fn render_refusal_json(notice: &crate::core_error::RefusalNotice) -> String {
    format!(
        "{{\n  \"schema_version\": \"{}\",\n  \"scope\": \"repo\",\n  \"run_status\": \"refused\",\n  \"limitations\": [\n    {{\n      \"category\": \"{}\",\n      \"repair_route\": \"{}\",\n      \"message\": \"{}\"\n    }}\n  ],\n  \"packets_total\": 0,\n  \"packets\": []\n}}\n",
        AGENT_SEAM_PACKET_SCHEMA_VERSION,
        notice.identity,
        notice.repair_route,
        crate::output::json::escape(&notice.message),
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "Each argument is an independent render input shared by every packet entry point; the pilot bound and the repair-start configuration (#19062) are among them, and bundling them would force every caller through a new options struct."
)]
fn render_agent_seam_packets_json_with_root(
    classified: &[ClassifiedSeam],
    limit_info: Option<RepoExposureLimit<'_>>,
    causal_projection: Option<&CausalDeltaArtifact>,
    analysis_outcome: Option<&AnalysisOutcome>,
    analysis_outcome_required: bool,
    context: PacketCommandContext<'_>,
    declined: &[crate::analysis::DeclinedRustFile],
    bound: Option<PacketBound>,
    evidence_limitations: &[AnalysisLimitation],
    repair_start_gate: crate::output::evidence_record::RepairStartVeto<'_>,
) -> String {
    let canonical_gaps = canonical_gap_identities(classified);
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!(
        "  \"schema_version\": \"{}\",\n",
        AGENT_SEAM_PACKET_SCHEMA_VERSION
    ));
    out.push_str("  \"scope\": \"repo\",\n");
    push_analysis_outcome_projection(&mut out, analysis_outcome, analysis_outcome_required);
    if let Some(projection) = causal_projection {
        out.push_str("  \"causal_comparison\": ");
        out.push_str(&projection.comparison_json().to_string());
        out.push_str(",\n");
    }

    // run_status mirrors the repo-exposure pattern: "complete" when nothing
    // was capped, "seam_limit_applied" when either cap fired, and
    // "limited_declined_files" when only a parse-limit decline applies (#9308).
    let actionable: Vec<&ClassifiedSeam> = classified
        .iter()
        .filter(|entry| repair_packet_queue_visible(entry))
        .filter(|entry| unreadable::packet_visible_under_limitations(entry, evidence_limitations))
        .collect();
    // The bound keeps the packets an agent can act on ahead of the static
    // limitations, each group in its existing order, and cuts the tail.
    let bound = bound.filter(|bound| actionable.len() > bound.max);
    let rendered: Vec<&ClassifiedSeam> = match &bound {
        Some(bound) => {
            let (writable, rest): (Vec<_>, Vec<_>) = actionable
                .iter()
                .copied()
                .partition(|entry| task_for(entry) == TASK_WRITE_TARGETED_TEST);
            writable.into_iter().chain(rest).take(bound.max).collect()
        }
        None => actionable.clone(),
    };

    match (limit_info, declined.is_empty(), &bound) {
        _ if !evidence_limitations.is_empty() => out.push_str(&format!(
            "  \"run_status\": \"{}\",\n",
            unreadable::LIMITED_EVIDENCE_RUN_STATUS
        )),
        (None, true, None) => out.push_str("  \"run_status\": \"complete\",\n"),
        (None, false, _) => out.push_str("  \"run_status\": \"limited_declined_files\",\n"),
        (None, true, Some(_)) => out.push_str("  \"run_status\": \"packet_bound_applied\",\n"),
        (Some(_), _, _) => out.push_str("  \"run_status\": \"seam_limit_applied\",\n"),
    }

    let mut limitations = unreadable::limitation_entries(evidence_limitations);
    for limit in limit_info
        .into_iter()
        .flat_map(RepoExposureLimit::parts)
        .flatten()
    {
        let info = limit.info();
        let repair_route = limit.repair_route();
        limitations.push(format!(
            "    {{\n      \"category\": \"{}\",\n      \"seams_analyzed\": {},\n      \"seams_total\": {},\n      \"limit_source\": \"{}\",\n      \"control\": \"{}\",\n      \"repair_route\": \"{}\"\n    }}",
            limit.category(),
            info.analyzed,
            info.total,
            info.source.as_str(),
            limit.control(),
            crate::output::json::escape(repair_route)
        ));
    }
    if !declined.is_empty() {
        let files = declined
            .iter()
            .take(3)
            .map(|file| {
                format!(
                    "{{\"path\": \"{}\", \"reason\": \"{}\"}}",
                    crate::output::json::escape(&file.path.to_string_lossy().replace('\\', "/")),
                    crate::output::json::escape(&file.reason)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        limitations.push(format!(
            "    {{\n      \"category\": \"rust_files_declined\",\n      \"declined_file_count\": {},\n      \"declined_files\": [{}],\n      \"repair_route\": \"Split the listed file(s) below the Rust parse budget, or save them as UTF-8, then re-run; until then their seams are under-credited and packets may be missing.\"\n    }}",
            declined.len(),
            files
        ));
    }
    if let Some(bound) = &bound {
        // #12064: the cut keeps actionable packets first, so it only drops
        // an actionable one when there are more of them than the bound.
        // Say so by count; a reader of the file could otherwise believe it
        // holds every repairable seam.
        let actionable_omitted = actionable
            .iter()
            .filter(|entry| task_for(entry) == TASK_WRITE_TARGETED_TEST)
            .count()
            .saturating_sub(bound.max);
        let omitted_field = if actionable_omitted > 0 {
            format!(
                "      \"actionable_packets_omitted\": {actionable_omitted},\n      \"actionable_packets_message\": \"{}\",\n",
                crate::output::json::escape(&format!(
                    "{actionable_omitted} {TASK_WRITE_TARGETED_TEST} packet(s) were omitted by the packet bound, so this file does not list every repairable seam."
                ))
            )
        } else {
            String::new()
        };
        limitations.push(format!(
            "    {{\n      \"category\": \"pilot_packet_bound_applied\",\n      \"packets_emitted\": {},\n      \"packets_eligible\": {},\n{}      \"limit_source\": \"{}\",\n      \"control\": \"{}\",\n      \"repair_route\": \"{}\"\n    }}",
            rendered.len(),
            actionable.len(),
            omitted_field,
            bound.source.as_str(),
            crate::analysis::PILOT_PACKET_BUDGET_ENV,
            crate::output::json::escape(PILOT_PACKET_BOUND_ROUTE),
        ));
    }
    if !limitations.is_empty() {
        out.push_str("  \"limitations\": [\n");
        out.push_str(&limitations.join(",\n"));
        out.push_str("\n  ],\n");
    }

    out.push_str(&format!("  \"packets_total\": {},\n", rendered.len()));
    // #4379: portable and standalone documents write the workflow snapshot
    // family in their `next` block, so their embedded records verify that
    // family. A prepared packet's `next` block advertises no independent
    // verify route — the after phase verifies against the attempt's retained
    // before snapshot, not the repository-global path another attempt can
    // overwrite — so its embedded records keep every verify projection null.
    // A standalone document binds its `next` block to the selected root, so
    // its embedded verify names that root too (#3948, #3999): pasted from
    // another directory it verifies the same repository.
    let embedded_verify = match context {
        PacketCommandContext::Prepared { .. } => None,
        PacketCommandContext::Portable => Some((
            workflow_snapshot_verify_command(),
            crate::agent::command_specs::PORTABLE_ROOT,
        )),
        PacketCommandContext::Standalone { root } => {
            Some((workflow_snapshot_verify_command_for(root), root))
        }
    };
    // Only root-bound packets may read the workspace to spell a manifest path;
    // portable packets stay independent of the renderer's working directory.
    let command_root: Option<&Path> = match context {
        PacketCommandContext::Standalone { root } | PacketCommandContext::Prepared { root, .. } => {
            Some(Path::new(root))
        }
        PacketCommandContext::Portable => None,
    };
    out.push_str("  \"packets\": [");
    for (idx, entry) in rendered.iter().enumerate() {
        if idx == 0 {
            out.push('\n');
        }
        push_packet_json(
            &mut out,
            entry,
            canonical_gaps.get(entry.seam.id()),
            causal_projection,
            embedded_verify
                .as_ref()
                .map(|(command, root)| (command.as_str(), Path::new(*root))),
            repair_start_gate,
            command_root,
        );
        if idx + 1 != rendered.len() {
            out.push_str(",\n");
        } else {
            out.push('\n');
        }
    }
    if !rendered.is_empty() {
        out.push_str("  ");
    }
    out.push(']');
    if let PacketCommandContext::Prepared {
        root,
        attempt_id,
        authorization_suffix,
    } = context
    {
        if actionable
            .iter()
            .any(|entry| task_for(entry) == TASK_WRITE_TARGETED_TEST)
        {
            out.push_str(",\n");
            let command = format!(
                "ripr agent repair --root {} --attempt {} --phase after{}",
                shell_arg(root),
                shell_arg(attempt_id),
                authorization_suffix.unwrap_or_default(),
            );
            out.push_str(&format!(
                "  \"next\": {{\n    \"before_snapshot_command\": null,\n    \"after_snapshot_command\": null,\n    \"analysis_outcome_command\": null,\n    \"verify_after_edit\": null,\n    \"receipt_after_verify\": null,\n    \"repair_after_command\": \"{}\"\n  }}\n",
                json_escape(&command),
            ));
        } else {
            out.push('\n');
        }
        out.push_str("}\n");
        return out;
    }
    let selected_root = match context {
        PacketCommandContext::Standalone { root } => Some(root),
        _ => None,
    };
    match repair_loop_commands(&actionable, selected_root) {
        Some(commands) => {
            out.push_str(",\n");
            push_repair_loop_json(&mut out, &commands);
        }
        None => out.push('\n'),
    }
    out.push_str("}\n");
    out
}

/// The commands that close an agent's own repair loop for this envelope:
/// snapshot, edit, snapshot, verify, receipt.
///
/// Every string is built from the shared `agent::loop_commands` templates so
/// the packet cannot drift from what `ripr agent status`, `agent brief`, and
/// the evidence record already publish.
struct RepairLoopCommands {
    before_snapshot: String,
    after_snapshot: String,
    verify: String,
    analysis_outcome: Option<String>,
    /// `ripr agent receipt` names one seam, so this is only knowable when the
    /// envelope resolves to a single actionable packet — the
    /// `ripr agent packet --seam-id` shape. Repo-wide envelopes leave it
    /// `null`; the per-seam command stays in each packet's
    /// `evidence_record.canonical_item.receipt_command`.
    receipt: Option<String>,
}

/// Render the loop commands only when the envelope actually asks for a
/// targeted test. An envelope of `inspect_static_limitation` packets has no
/// repair to verify, so it keeps its current shape.
///
/// The before snapshot is a single plain command with one redirect (#4330):
/// the POSIX-only `mkdir -p &&` prefix is gone. The loop's `ripr` commands
/// create their own artifact directories (`agent start --out`,
/// `agent repair --phase before`, `agent receipt --out`), and the manual
/// loop docs teach the directory setup as its own step.
fn repair_loop_commands(
    actionable: &[&ClassifiedSeam],
    selected_root: Option<&str>,
) -> Option<RepairLoopCommands> {
    let first = actionable
        .iter()
        .find(|entry| task_for(entry) == TASK_WRITE_TARGETED_TEST)?;
    let root = selected_root.unwrap_or(REPAIR_LOOP_ROOT);
    let receipt = (actionable.len() == 1).then(|| {
        agent_receipt_command(
            root,
            WORKFLOW_AGENT_VERIFY_ARTIFACT,
            first.seam.id().as_str(),
            Some(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
        )
    });
    Some(RepairLoopCommands {
        before_snapshot: check_repo_exposure_command(
            root,
            REPAIR_LOOP_MODE,
            WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
        ),
        after_snapshot: check_repo_exposure_command(
            root,
            REPAIR_LOOP_MODE,
            WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
        ),
        // Redirected into the verify artifact the receipt command reads, so
        // the two steps compose instead of naming a file nothing wrote.
        verify: agent_verify_command(
            root,
            WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
            WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
            Some(WORKFLOW_AGENT_VERIFY_ARTIFACT),
        ),
        analysis_outcome: selected_root.map(|root| {
            check_analysis_outcome_command(
                root,
                REPAIR_LOOP_MODE,
                WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT,
            )
        }),
        receipt,
    })
}

fn push_repair_loop_json(out: &mut String, commands: &RepairLoopCommands) {
    out.push_str("  \"next\": {\n");
    out.push_str(&format!(
        "    \"before_snapshot_command\": \"{}\",\n",
        json_escape(&commands.before_snapshot)
    ));
    out.push_str(&format!(
        "    \"after_snapshot_command\": \"{}\",\n",
        json_escape(&commands.after_snapshot)
    ));
    out.push_str(&format!(
        "    \"verify_after_edit\": \"{}\",\n",
        json_escape(&commands.verify)
    ));
    if let Some(command) = &commands.analysis_outcome {
        out.push_str(&format!(
            "    \"analysis_outcome_command\": \"{}\",\n",
            json_escape(command)
        ));
    }
    match commands.receipt.as_deref() {
        Some(receipt) => out.push_str(&format!(
            "    \"receipt_after_verify\": \"{}\"\n",
            json_escape(receipt)
        )),
        None => out.push_str("    \"receipt_after_verify\": null\n"),
    }
    out.push_str("  }\n");
}

/// Render the existing agent seam packet JSON envelope for one seam.
/// Single-seam packets are always unbounded — no limit_info.
#[cfg(test)]
pub(crate) fn render_agent_seam_packet_json(entry: &ClassifiedSeam) -> String {
    render_agent_seam_packets_json(std::slice::from_ref(entry), None)
}

/// Explicit CLI root authority; portable bulk wrappers retain their contract.
pub(crate) fn render_agent_seam_packet_json_with_context(
    entry: &ClassifiedSeam,
    context: PacketCommandContext<'_>,
) -> String {
    render_agent_seam_packets_json_with_root(
        std::slice::from_ref(entry),
        None,
        None,
        None,
        false,
        context,
        &[],
        None,
        &[],
        None.into(),
    )
}

/// The repair-attempt continuation carried by the `ripr agent repair
/// --phase before` success stdout (#4329). A driver that captures only
/// stdout gets the attempt identity, the retained manifest, and the exact
/// `--phase after` command — the same facts the stderr narration names —
/// so the before → edit → after loop closes without reading stderr.
/// `baseline_ambiguous` marks an attempt the capture already knows it
/// cannot score (#7204): the rendered document discloses it and the plain
/// summary replaces the after-edit directive with the ambiguity warning
/// and the clean-state restart route.
pub(crate) const TYPESCRIPT_TEST_CACHE_GUIDANCE: &str = "Vitest cache files under a Git-ignored node_modules (node_modules/.vite, node_modules/.vitest-cache) are not an attempt edit, so the focused test may run before continue. Other ignored output, or a node_modules that Git does not ignore, still ends the attempt: add node_modules/ to .gitignore first. Run the focused test and record its result separately; the receipt reports static evidence and does not record a test run. Vitest cache files written after continue do not make the receipt stale in agent status.";

pub(crate) struct BeforePhaseAttemptContinuation {
    pub(crate) attempt_id: String,
    pub(crate) manifest_path: String,
    pub(crate) next_command: String,
    pub(crate) packet_path: String,
    pub(crate) baseline_ambiguous: bool,
    pub(crate) typescript_test_cache_guidance: bool,
    /// The native command that runs the suggested Rust test after the edit
    /// (#14320), from `app::test_stub::focused_test_run_command`. Human
    /// summary only; the `--json` continuation is unchanged. `None` when no
    /// exact command can be established.
    pub(crate) focused_test_command: Option<String>,
    /// The selected file is a `[[test]]` target the manifest declares
    /// outside `tests/` (#15910), from the attempt's cage policy. The human
    /// summary then words it as a test file, not as a source file's inline
    /// test module, which is what its path shape alone would suggest.
    pub(crate) declared_cargo_test_target: bool,
    /// #16164: the attempt follows a new-test proposal, so its after phase
    /// finishes only with a focused result. `next_command` then already names
    /// `--test-result FILE`; this text says how to produce FILE. `None` for an
    /// attempt that follows an existing test target, whose bytes stay as they
    /// were.
    pub(crate) focused_result_requirement: Option<String>,
}

/// Augment one rendered agent-packet envelope with the additive
/// `repair_attempt` continuation block for the before-phase success stdout.
/// This is the shared envelope renderer's own augmentation — the input is
/// the exact bytes the renderer produced (and the packet file retains), and
/// the output inserts one envelope-level member without re-rendering any
/// packet content — so the stdout document cannot drift from the retained
/// packet's shape. Nested object keys render in map order, one of the
/// deterministic orders `docs/OUTPUT_SCHEMA.md` § "JSON object key ordering"
/// already allows; the packet contract is keyed, not ordered.
pub(crate) fn render_before_phase_attempt_stdout(
    packet_document: &str,
    continuation: &BeforePhaseAttemptContinuation,
) -> Result<String, String> {
    let mut value: serde_json::Value = serde_json::from_str(packet_document)
        .map_err(|error| format!("decode rendered agent packet envelope failed: {error}"))?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| "rendered agent packet envelope is not a JSON object".to_string())?;
    if object
        .get("schema_version")
        .and_then(serde_json::Value::as_str)
        != Some(AGENT_SEAM_PACKET_SCHEMA_VERSION)
    {
        return Err(format!(
            "rendered agent packet envelope does not carry the current agent-packet schema version {AGENT_SEAM_PACKET_SCHEMA_VERSION}"
        ));
    }
    if object.contains_key("repair_attempt") {
        return Err(
            "rendered agent packet envelope already carries a repair_attempt block".to_string(),
        );
    }
    let mut attempt_block = json!({
        "attempt_id": continuation.attempt_id,
        "manifest_path": continuation.manifest_path,
        "next_command": continuation.next_command,
        "packet_path": continuation.packet_path,
    });
    // #7204: additive and present only when true, so every scorable
    // attempt's stdout bytes stay exactly as before.
    if continuation.baseline_ambiguous {
        attempt_block["baseline_ambiguous"] = json!(true);
    }
    if continuation.typescript_test_cache_guidance {
        attempt_block["test_runner_cache_guidance"] = json!(TYPESCRIPT_TEST_CACHE_GUIDANCE);
    }
    // #16164: additive and present only for a new-test proposal attempt.
    if let Some(requirement) = &continuation.focused_result_requirement {
        attempt_block["focused_result_requirement"] = json!(requirement);
    }
    object.insert("repair_attempt".to_string(), attempt_block);
    let mut rendered = serde_json::to_string_pretty(&value)
        .map_err(|error| format!("render before-phase attempt stdout failed: {error}"))?;
    rendered.push('\n');
    Ok(rendered)
}

/// Augment the `ripr repair --json` start stdout (the packet envelope, or the
/// resumed attempt's status document) with the additive top-level
/// `repair_start_scope` block (#13701), present only when the bare start was
/// not narrowed to the change: `narrowed_to_change` (always `false`),
/// `note` (the same plain note the human start prints) and `base_command`
/// (the `--base` rerun template; its `<ref>` is the reader's to name). Like the `repair_attempt` block, it is
/// inserted into the rendered document without re-rendering packet content.
pub(crate) fn render_repair_start_scope_stdout(
    start_stdout: &str,
    note: &str,
    base_command: &str,
) -> Result<String, String> {
    let mut value: serde_json::Value = serde_json::from_str(start_stdout)
        .map_err(|error| format!("decode repair start stdout failed: {error}"))?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| "repair start stdout is not a JSON object".to_string())?;
    if object.contains_key("repair_start_scope") {
        return Err("repair start stdout already carries a repair_start_scope block".to_string());
    }
    object.insert(
        "repair_start_scope".to_string(),
        json!({
            "narrowed_to_change": false,
            "note": note,
            "base_command": base_command,
        }),
    );
    let mut rendered = serde_json::to_string_pretty(&value)
        .map_err(|error| format!("render repair start stdout failed: {error}"))?;
    rendered.push('\n');
    Ok(rendered)
}

/// Render one explicit GapRecord as an agent packet. This is the same
/// agent-packet envelope used by seam packets, but the source is the gap
/// decision ledger, so callers do not rerun analysis or infer repairability
/// from raw static classifications.
pub(crate) fn render_agent_gap_record_packet_json(
    gap_ledger_path: &str,
    record: &GapRecord,
) -> Result<String, String> {
    render_agent_gap_record_packet_json_with_causal(gap_ledger_path, record, None)
}

pub(crate) fn render_agent_gap_record_packet_json_with_causal(
    gap_ledger_path: &str,
    record: &GapRecord,
    causal_projection: Option<&CausalDeltaArtifact>,
) -> Result<String, String> {
    validate_agent_gap_record_packet(record)?;
    let Some(route) = record.repair_route.as_ref() else {
        return Err("requires a repair_route".to_string());
    };
    let gap_id = gap_record_id(record);
    let Some(verify_command) = record.verification_commands.first().cloned() else {
        return Err("requires verification_commands".to_string());
    };
    // #15302: a nested Python project's verify command is relative to its
    // project directory; every copyable or prose form runs it from there.
    let verify_display = crate::output::python_repair_card::rooted_verify_display(
        record.verify_cwd.as_deref(),
        &verify_command,
    );
    let current_evidence_strength = gap_record_current_evidence_strength(record);
    let stop_conditions = stop_conditions_for(route);
    let anchor = record.anchor.as_ref();
    let file = anchor
        .and_then(|anchor| anchor.file.as_deref())
        .map(display_path_text);
    let line = anchor.and_then(|anchor| anchor.line);
    let owner = anchor.and_then(|anchor| anchor.owner.as_deref());
    let allowed_edit_surface = allowed_edit_surface_for_gap_route(route);
    let allowed_files = allowed_edit_surface.clone();
    let rust_test_insertion = uses_rust_test_insertion(record, &allowed_edit_surface);
    let new_test_beside = adds_python_test_beside_related(record);
    let recommended_file = if rust_test_insertion {
        allowed_edit_surface.first().cloned()
    } else {
        route
            .target_file
            .as_deref()
            .or(route.related_test.as_deref())
            .map(display_path_text)
    };
    let forbidden_files = forbidden_files_for_gap_record(record, &allowed_edit_surface);
    let conflict_group = conflict_group_for_gap_record(record, &allowed_edit_surface);
    let freshness = gap_record_queue_freshness(record);
    let receipt_status = receipt_status_for_gap_record(record);
    let must_not_change = gap_record_packet_do_not_do(record);
    let discriminator =
        discriminator_availability_for_gap_route(route, freshness.staleness_status == "stale")?;
    let discriminator_gate = discriminator_gate(route, &discriminator);
    let discriminator_guidance = serde_json::to_value(discriminator.view())
        .map_err(|error| format!("serialize discriminator guidance failed: {error}"))?;
    let missing_discriminator = discriminator.legacy_text();
    let command_specs = gap_record_command_specs_json(record);
    let authority_boundary = if record.authority_boundary.trim().is_empty() {
        "Agent packets are advisory; configured gate-decision artifacts remain pass/fail authority."
            .to_string()
    } else {
        record.authority_boundary.clone()
    };
    let pasteable_packet = pasteable_gap_repair_packet(GapRepairPacketInput {
        gap_ledger_path,
        record,
        route,
        discriminator: &discriminator,
        verify_command: &verify_display,
        allowed_edit_surface: &allowed_edit_surface,
        stop_conditions: &stop_conditions,
        authority_boundary: authority_boundary.as_str(),
    });
    let anchor_json = json!({
        "file": anchor.and_then(|anchor| anchor.file.as_deref()).map(display_path_text),
        "line": line,
        "owner": owner,
        "dedupe_fingerprint": anchor.and_then(|anchor| anchor.dedupe_fingerprint.as_deref()),
    });
    let recommended_test_json = json!({
        "file": if discriminator_gate.allows_targeted_test() { recommended_file } else { None },
        "name": if discriminator_gate.allows_targeted_test() && !rust_test_insertion && !new_test_beside { route.related_test.as_deref() } else { None },
        "reason": recommended_test_reason(route, &discriminator, rust_test_insertion || new_test_beside),
    });
    let mut repair_card_json = json!({
        "gap_kind": record.kind.as_str(),
        "changed_behavior": route.changed_behavior.as_deref(),
        "missing_discriminator": missing_discriminator,
        "discriminator_guidance": &discriminator_guidance,
        "repair": gap_record_action_text(route, &discriminator, rust_test_insertion),
        "repair_route": route,
        "current_evidence_strength": current_evidence_strength.as_str(),
        "verification_commands": &record.verification_commands,
        "verify_command": &verify_command,
        "receipt_command": record.receipt_command.as_deref(),
        "receipt_status": receipt_status,
        "source_artifact": gap_ledger_path,
        "static_evidence_boundary": STATIC_EVIDENCE_BOUNDARY,
        "authority_boundary": &authority_boundary,
    });
    if let Some(command_specs) = command_specs.as_ref()
        && let Some(object) = repair_card_json.as_object_mut()
    {
        object.insert("command_specs".to_string(), command_specs.clone());
    }
    if let Some(cwd) = record.verify_cwd.as_deref()
        && let Some(object) = repair_card_json.as_object_mut()
    {
        object.insert("verify_cwd".to_string(), json!(cwd));
    }
    let llm_guidance_json = json!({
        "prompt": gap_record_prompt(route, &discriminator, &verify_display, rust_test_insertion),
        "verify_command": &verify_display,
        "stop_conditions": &stop_conditions,
        "copyable_packet": pasteable_packet,
    });
    let mut packet = json!({
        "task": task_for_gap_route(route, &discriminator, rust_test_insertion),
        "source": "gap_decision_ledger",
        "gap_id": gap_id,
        "canonical_gap_id": non_empty(&record.canonical_gap_id),
        "gap_kind": record.kind.as_str(),
        "language": record.language.as_str(),
        "language_status": record.language_status.as_str(),
        "policy_state": record.policy_state.as_str(),
        "gap_state": record.gap_state.as_str(),
        "evidence_class": record.evidence_class.as_str(),
        "repairability": record.repairability.as_str(),
        "current_evidence_strength": current_evidence_strength.as_str(),
        "file": file,
        "line": line,
        "owner": owner,
        "allowed_edit_surface": allowed_edit_surface,
        "allowed_files": allowed_files,
        "forbidden_files": forbidden_files,
        "conflict_group": conflict_group,
        "anchor": anchor_json,
        "repair_route": route,
        "repair_kind": route.route_kind.as_str(),
        "changed_behavior": route.changed_behavior.as_deref(),
        "missing_discriminator": missing_discriminator,
        "discriminator_guidance": discriminator_guidance,
        "recommended_test": recommended_test_json,
        "assertion_shape": route.assertion_shape.as_deref(),
        "evidence_ids": &record.evidence_ids,
        "verification_commands": &record.verification_commands,
        "verify_command": &verify_command,
        "receipt_command": record.receipt_command.as_deref(),
        "receipt_status": receipt_status,
        "must_not_change": must_not_change,
        "stop_conditions": &stop_conditions,
        "repair_card": repair_card_json,
        "static_evidence_boundary": STATIC_EVIDENCE_BOUNDARY,
        "llm_guidance": llm_guidance_json,
        "runtime_confirmation": RUNTIME_CONFIRMATION_NOTE,
        "static_evidence_boundary": STATIC_EVIDENCE_BOUNDARY,
    });
    if let Some(command_specs) = command_specs
        && let Some(object) = packet.as_object_mut()
    {
        object.insert("command_specs".to_string(), command_specs);
    }
    if let Some(cwd) = record.verify_cwd.as_deref()
        && let Some(object) = packet.as_object_mut()
    {
        object.insert("verify_cwd".to_string(), json!(cwd));
    }
    if let Some(projection) = causal_projection
        && let Some(delta) = projection.delta_for(non_empty(&record.canonical_gap_id).as_deref())
        && let Some(object) = packet.as_object_mut()
    {
        crate::app::causal_projection::insert_canonical_delta_fields(object, delta);
    }
    let mut envelope = json!({
        "schema_version": AGENT_SEAM_PACKET_SCHEMA_VERSION,
        "scope": "repo",
        "source": "gap_decision_ledger",
        "inputs": {
            "gap_ledger": gap_ledger_path,
        },
        "packets_total": 1,
        "packets": [packet],
    });
    if let Some(object) = envelope.as_object_mut() {
        insert_analysis_outcome_projection(object, None, false);
    }
    if let Some(projection) = causal_projection
        && let Some(object) = envelope.as_object_mut()
    {
        projection.insert_comparison_fields(object);
    }
    let mut rendered = serde_json::to_string_pretty(&envelope)
        .map_err(|err| format!("render agent gap packet JSON failed: {err}"))?;
    rendered.push('\n');
    Ok(rendered)
}

/// Render the repair packet a gap-bound TypeScript repair start consumes
/// (#9103, RIPR-SPEC-0311). This is the shared GapRecord packet builder
/// ([`render_agent_gap_record_packet_json`]) with the canonical gap id named
/// as the packet's `seam_id`, so the attempt authority's edit-cage reader
/// binds the packet to the same identity the attempt records. No second
/// packet shape and no second validator: the shared
/// [`validate_agent_gap_record_packet`] runs inside the builder and stays the
/// only actionability authority, so a record that does not validate yields
/// no packet. Static evidence only; the packet claims no runtime outcome.
pub(crate) fn render_gap_bound_repair_packet(
    gap_ledger_path: &str,
    record: &GapRecord,
) -> Result<String, String> {
    if !matches!(
        record.language.as_str(),
        "typescript" | "javascript" | "python"
    ) {
        return Err(
            "gap-bound repair packets are rendered for TypeScript-family and Python gaps only"
                .to_string(),
        );
    }
    let canonical = non_empty(&record.canonical_gap_id)
        .ok_or_else(|| "requires a canonical gap id".to_string())?;
    let rendered = render_agent_gap_record_packet_json(gap_ledger_path, record)?;
    let mut envelope: Value = serde_json::from_str(&rendered)
        .map_err(|error| format!("decode gap-bound packet failed: {error}"))?;
    let packet = envelope
        .get_mut("packets")
        .and_then(Value::as_array_mut)
        .and_then(|packets| packets.first_mut())
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "gap-bound packet envelope carries no packet".to_string())?;
    packet.insert("seam_id".to_string(), Value::String(canonical));
    let mut out = serde_json::to_string_pretty(&envelope)
        .map_err(|error| format!("render gap-bound packet JSON failed: {error}"))?;
    out.push('\n');
    Ok(out)
}

fn gap_record_command_specs_json(record: &GapRecord) -> Option<serde_json::Value> {
    let command_specs = record.command_specs.as_ref()?;
    Some(serde_json::json!({
        "verify": &command_specs.verify,
        "receipt": &command_specs.receipt,
    }))
}

/// Typed queue model built before any serialization. Validation, language
/// filtering, upstream ledger ordering, receipt freshness, conflict identity,
/// and exclusion totals are decided here — callers partition and select from
/// this model without re-parsing rendered JSON.
pub(crate) struct GapRecordQueueModel {
    pub(crate) candidates: Vec<GapRecordQueueCandidate>,
    pub(crate) records_total: usize,
    pub(crate) language_records_total: usize,
    pub(crate) excluded_by_reason: BTreeMap<String, usize>,
}

/// Queue language selector meaning "no language filter": every record in the
/// ledger is considered, whatever its language (#17769).
pub(crate) const QUEUE_ALL_LANGUAGES: &str = "all";

/// Whether a record's language is selected by the queue's language filter.
fn queue_language_matches(record_language: &str, filter: &str) -> bool {
    filter == QUEUE_ALL_LANGUAGES || record_language == filter
}

/// Build the typed GapRecord-backed queue model over explicit GapRecords that
/// are already eligible for bounded agent-packet projection.
pub(crate) fn build_gap_record_queue_model(
    records: &[GapRecord],
    language: &str,
) -> Result<GapRecordQueueModel, String> {
    let mut candidates = Vec::new();
    let mut excluded_by_reason = BTreeMap::<String, usize>::new();
    let mut language_records_total = 0usize;

    for (source_index, record) in records.iter().enumerate() {
        if !queue_language_matches(&record.language, language) {
            continue;
        }
        language_records_total += 1;
        if let Err(reason) = validate_agent_gap_record_packet(record) {
            *excluded_by_reason.entry(reason).or_default() += 1;
            continue;
        }
        let Some(route) = record.repair_route.as_ref() else {
            *excluded_by_reason
                .entry("requires a repair_route".to_string())
                .or_default() += 1;
            continue;
        };
        let Some(verify_command) = record.verification_commands.first() else {
            *excluded_by_reason
                .entry("requires verification_commands".to_string())
                .or_default() += 1;
            continue;
        };
        let freshness = gap_record_queue_freshness(record);
        let discriminator =
            discriminator_availability_for_gap_route(route, freshness.staleness_status == "stale")?;
        let discriminator_gate = discriminator_gate(route, &discriminator);
        let discriminator_guidance = serde_json::to_value(discriminator.view())
            .map_err(|error| format!("serialize discriminator guidance failed: {error}"))?;
        let allowed_edit_surface = allowed_edit_surface_for_gap_route(route);
        let conflict_group = conflict_group_for_gap_record(record, &allowed_edit_surface);
        let rust_test_insertion = uses_rust_test_insertion(record, &allowed_edit_surface);
        candidates.push(GapRecordQueueCandidate {
            source_index,
            gap_id: gap_record_id(record),
            canonical_gap_id: non_empty(&record.canonical_gap_id),
            gap_kind: record.kind.clone(),
            language: record.language.clone(),
            language_status: record.language_status.clone(),
            policy_state: record.policy_state.clone(),
            evidence_class: record.evidence_class.clone(),
            repair_kind: route.route_kind.clone(),
            task: task_for_gap_route(route, &discriminator, rust_test_insertion).to_string(),
            discriminator_guidance,
            suggested_test_file: discriminator_gate
                .allows_targeted_test()
                .then(|| allowed_edit_surface.first().cloned())
                .flatten(),
            suggested_test_name: (discriminator_gate.allows_targeted_test()
                && !rust_test_insertion)
                .then(|| route.related_test.clone())
                .flatten(),
            verify_command: crate::output::python_repair_card::rooted_verify_display(
                record.verify_cwd.as_deref(),
                verify_command,
            ),
            receipt_command: record.receipt_command.clone(),
            command_specs: gap_record_command_specs_json(record),
            conflict_group,
            queue_state: freshness.queue_state,
            staleness_status: freshness.staleness_status,
            staleness_reason: freshness.staleness_reason,
            allowed_edit_surface: allowed_edit_surface.clone(),
            forbidden_files: forbidden_files_for_gap_record(record, &allowed_edit_surface),
            changed_owner: record
                .anchor
                .as_ref()
                .and_then(|anchor| anchor.owner.as_ref())
                .cloned(),
            changed_file: record
                .anchor
                .as_ref()
                .and_then(|anchor| anchor.file.as_deref())
                .map(display_path_text),
            changed_line: record.anchor.as_ref().and_then(|anchor| anchor.line),
            changed_behavior: route.changed_behavior.clone(),
            missing_discriminator: discriminator.legacy_text().map(ToString::to_string),
        });
    }

    Ok(GapRecordQueueModel {
        candidates,
        records_total: records.len(),
        language_records_total,
        excluded_by_reason,
    })
}

/// Render the deterministic queue envelope by taking the first `top`
/// candidates in upstream ledger order.
pub(crate) fn render_agent_gap_record_queue_json(
    root: &str,
    gap_ledger_path: &str,
    records: &[GapRecord],
    language: &str,
    top: usize,
) -> Result<String, String> {
    let model = build_gap_record_queue_model(records, language)?;
    let conflict_counts = gap_record_queue_conflict_counts(&model.candidates);
    let packets: Vec<Value> = model
        .candidates
        .iter()
        .take(top)
        .enumerate()
        .map(|(selected_index, candidate)| {
            gap_record_queue_packet_value(
                candidate,
                &conflict_counts,
                root,
                gap_ledger_path,
                selected_index + 1,
            )
        })
        .collect();
    render_gap_record_queue_envelope_value(gap_record_queue_envelope_value(
        root,
        gap_ledger_path,
        &model,
        language,
        top,
        packets,
    ))
}

/// Render one typed queue candidate as a bounded agent-packet payload with
/// its 1-based scheduler priority.
pub(crate) fn gap_record_queue_packet_value(
    candidate: &GapRecordQueueCandidate,
    conflict_counts: &BTreeMap<String, usize>,
    root: &str,
    gap_ledger_path: &str,
    priority: usize,
) -> Value {
    let conflict_group_size = conflict_counts
        .get(&candidate.conflict_group)
        .copied()
        .unwrap_or(1);
    let mut packet = json!({
        "priority": priority,
        "source_index": candidate.source_index,
        "queue_state": candidate.queue_state.as_str(),
        "staleness_status": candidate.staleness_status.as_str(),
        "staleness_reason": candidate.staleness_reason.as_str(),
        "gap_id": candidate.gap_id.as_str(),
        "canonical_gap_id": candidate.canonical_gap_id.as_ref(),
        "gap_kind": candidate.gap_kind.as_str(),
        "language": candidate.language.as_str(),
        "language_status": candidate.language_status.as_str(),
        "policy_state": candidate.policy_state.as_str(),
        "evidence_class": candidate.evidence_class.as_str(),
        "repair_kind": candidate.repair_kind.as_str(),
        "task": candidate.task.as_str(),
        "discriminator_guidance": &candidate.discriminator_guidance,
        "changed_owner": candidate.changed_owner.as_ref(),
        "changed_file": candidate.changed_file.as_ref(),
        "changed_line": candidate.changed_line,
        "changed_behavior": candidate.changed_behavior.as_ref(),
        "missing_discriminator": candidate.missing_discriminator.as_ref(),
        "suggested_test_file": candidate.suggested_test_file.as_ref(),
        "suggested_test_name": candidate.suggested_test_name.as_ref(),
        "verify_command": candidate.verify_command.as_str(),
        "receipt_command": candidate.receipt_command.as_ref(),
        "conflict_group": candidate.conflict_group.as_str(),
        "conflict_group_size": conflict_group_size,
        "allowed_edit_surface": &candidate.allowed_edit_surface,
        "allowed_files": &candidate.allowed_edit_surface,
        "forbidden_files": &candidate.forbidden_files,
        "packet_command_args": [
            "ripr",
            "agent",
            "packet",
            "--root",
            root,
            "--gap-ledger",
            gap_ledger_path,
            "--gap-id",
            candidate.gap_id.as_str(),
            "--json"
        ],
    });
    if let Some(command_specs) = candidate.command_specs.as_ref()
        && let Some(object) = packet.as_object_mut()
    {
        object.insert("command_specs".to_string(), command_specs.clone());
    }
    packet
}

/// Assemble the queue envelope Value from the typed model and pre-rendered
/// packet payloads. Full-candidate totals — conflict groups, exclusions,
/// stale counts — always describe every validated candidate, never just the
/// rendered selection.
pub(crate) fn gap_record_queue_envelope_value(
    root: &str,
    gap_ledger_path: &str,
    model: &GapRecordQueueModel,
    language: &str,
    top: usize,
    packets: Vec<Value>,
) -> Value {
    let conflict_groups = gap_record_queue_conflict_groups(&model.candidates);
    let stale_total = model
        .candidates
        .iter()
        .filter(|candidate| candidate.staleness_status == "stale")
        .count();
    let excluded_records_total: usize = model.excluded_by_reason.values().sum();
    let exclusion_reasons: Vec<_> = model
        .excluded_by_reason
        .iter()
        .map(|(reason, count)| {
            json!({
                "reason": reason,
                "count": count,
            })
        })
        .collect();
    let mut envelope = json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "report": "swarm-queue",
        "scope": "repo",
        "source": "gap_decision_ledger",
        "status": "advisory",
        "inputs": {
            "root": root,
            "gap_ledger": gap_ledger_path,
            "language": language,
            "top": top,
        },
        "summary": {
            "records_total": model.records_total,
            "language_records_total": model.language_records_total,
            "queue_total": model.candidates.len(),
            "returned": packets.len(),
            "stale_total": stale_total,
            "excluded_records_total": excluded_records_total,
            "conflict_groups_total": conflict_groups.len(),
        },
        "conflict_groups": conflict_groups,
        "exclusion_reasons": exclusion_reasons,
        "packets": packets,
        "must_not_infer": [
            "do not consume raw findings as swarm work",
            "do not queue static limitations, no-action records, or records without bounded edit surfaces",
            "do not edit files outside allowed_edit_surface",
            "do not assign packets with queue_state=blocked_stale or staleness_status=stale",
            "do not treat staleness_status=not_evaluated as freshness proof",
            "do not run providers, generate tests, run mutation testing, or claim runtime proof from this queue"
        ],
    });
    if let Some(object) = envelope.as_object_mut() {
        insert_analysis_outcome_projection(object, None, false);
    }
    envelope
}

/// Serialize one assembled queue envelope Value with the shared trailing
/// newline contract.
pub(crate) fn render_gap_record_queue_envelope_value(envelope: Value) -> Result<String, String> {
    let mut rendered = serde_json::to_string_pretty(&envelope)
        .map_err(|err| format!("render agent gap queue JSON failed: {err}"))?;
    rendered.push('\n');
    Ok(rendered)
}

pub(crate) fn render_agent_gap_record_queue_wrong_root_json(
    root: &str,
    gap_ledger_path: &str,
    ledger_root: &str,
    ledger_generated_at: Option<&str>,
    records: &[GapRecord],
    language: &str,
    top: usize,
) -> Result<String, String> {
    let language_records_total = records
        .iter()
        .filter(|record| queue_language_matches(&record.language, language))
        .count();
    let reason = format!(
        "gap ledger root {ledger_root} does not match requested --root {root}; regenerate the gap decision ledger for the selected root before assigning swarm work"
    );
    let mut envelope = json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "report": "swarm-queue",
        "scope": "repo",
        "source": "gap_decision_ledger",
        "status": "blocked",
        "inputs": {
            "root": root,
            "gap_ledger": gap_ledger_path,
            "gap_ledger_root": ledger_root,
            "gap_ledger_generated_at": ledger_generated_at,
            "language": language,
            "top": top,
        },
        "blocker": {
            "kind": "wrong_root",
            "reason": reason,
            "requested_root": root,
            "gap_ledger_root": ledger_root,
            "next_action": "regenerate the gap decision ledger for the selected --root, then rerun ripr swarm queue",
        },
        "summary": {
            "records_total": records.len(),
            "language_records_total": language_records_total,
            "queue_total": 0,
            "returned": 0,
            "excluded_records_total": language_records_total,
            "blocked_records_total": language_records_total,
            "conflict_groups_total": 0,
        },
        "conflict_groups": [],
        "exclusion_reasons": [
            {
                "reason": "gap_ledger_wrong_root",
                "count": language_records_total,
            }
        ],
        "packets": [],
        "must_not_infer": [
            "do not assign packets from a gap ledger generated for a different root",
            "do not consume raw findings as swarm work",
            "do not queue static limitations, no-action records, or records without bounded edit surfaces",
            "do not edit files outside allowed_edit_surface",
            "do not run providers, generate tests, run mutation testing, or claim runtime proof from this queue"
        ],
    });
    if let Some(object) = envelope.as_object_mut() {
        insert_analysis_outcome_projection(object, None, false);
    }
    let mut rendered = serde_json::to_string_pretty(&envelope)
        .map_err(|err| format!("render blocked agent gap queue JSON failed: {err}"))?;
    rendered.push('\n');
    Ok(rendered)
}

pub(crate) fn render_agent_gap_record_queue_missing_root_json(
    root: &str,
    gap_ledger_path: &str,
    ledger_generated_at: Option<&str>,
    records: &[GapRecord],
    language: &str,
    top: usize,
) -> Result<String, String> {
    let language_records_total = records
        .iter()
        .filter(|record| queue_language_matches(&record.language, language))
        .count();
    let reason = format!(
        "gap ledger {} is missing root metadata; regenerate the gap decision ledger for requested --root {root} before assigning swarm work",
        gap_ledger_path
    );
    let mut envelope = json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "report": "swarm-queue",
        "scope": "repo",
        "source": "gap_decision_ledger",
        "status": "blocked",
        "inputs": {
            "root": root,
            "gap_ledger": gap_ledger_path,
            "gap_ledger_root": null,
            "gap_ledger_generated_at": ledger_generated_at,
            "language": language,
            "top": top,
        },
        "blocker": {
            "kind": "missing_root",
            "reason": reason,
            "requested_root": root,
            "gap_ledger_root": null,
            "next_action": "regenerate the gap decision ledger for the selected --root, then rerun ripr swarm queue",
        },
        "summary": {
            "records_total": records.len(),
            "language_records_total": language_records_total,
            "queue_total": 0,
            "returned": 0,
            "excluded_records_total": language_records_total,
            "blocked_records_total": language_records_total,
            "conflict_groups_total": 0,
        },
        "conflict_groups": [],
        "exclusion_reasons": [
            {
                "reason": "gap_ledger_missing_root",
                "count": language_records_total,
            }
        ],
        "packets": [],
        "must_not_infer": [
            "do not assign packets from a gap ledger without root provenance",
            "do not consume raw findings as swarm work",
            "do not queue static limitations, no-action records, or records without bounded edit surfaces",
            "do not edit files outside allowed_edit_surface",
            "do not run providers, generate tests, run mutation testing, or claim runtime proof from this queue"
        ],
    });
    if let Some(object) = envelope.as_object_mut() {
        insert_analysis_outcome_projection(object, None, false);
    }
    let mut rendered = serde_json::to_string_pretty(&envelope)
        .map_err(|err| format!("render blocked agent gap queue JSON failed: {err}"))?;
    rendered.push('\n');
    Ok(rendered)
}

#[derive(Clone, Debug)]
pub(crate) struct GapRecordQueueCandidate {
    pub(crate) source_index: usize,
    pub(crate) gap_id: String,
    pub(crate) canonical_gap_id: Option<String>,
    pub(crate) gap_kind: String,
    pub(crate) language: String,
    pub(crate) language_status: String,
    pub(crate) policy_state: String,
    pub(crate) evidence_class: String,
    pub(crate) repair_kind: String,
    pub(crate) task: String,
    pub(crate) discriminator_guidance: serde_json::Value,
    pub(crate) suggested_test_file: Option<String>,
    pub(crate) suggested_test_name: Option<String>,
    pub(crate) verify_command: String,
    pub(crate) receipt_command: Option<String>,
    pub(crate) command_specs: Option<serde_json::Value>,
    pub(crate) conflict_group: String,
    pub(crate) queue_state: String,
    pub(crate) staleness_status: String,
    pub(crate) staleness_reason: String,
    pub(crate) allowed_edit_surface: Vec<String>,
    pub(crate) forbidden_files: Vec<String>,
    pub(crate) changed_owner: Option<String>,
    pub(crate) changed_file: Option<String>,
    pub(crate) changed_line: Option<u64>,
    pub(crate) changed_behavior: Option<String>,
    pub(crate) missing_discriminator: Option<String>,
}

#[derive(Clone, Debug)]
struct GapRecordQueueFreshness {
    queue_state: String,
    staleness_status: String,
    staleness_reason: String,
}

pub(crate) fn gap_record_queue_conflict_counts(
    candidates: &[GapRecordQueueCandidate],
) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for candidate in candidates {
        *counts.entry(candidate.conflict_group.clone()).or_default() += 1;
    }
    counts
}

pub(crate) fn gap_record_queue_conflict_groups(
    candidates: &[GapRecordQueueCandidate],
) -> Vec<serde_json::Value> {
    let mut grouped = BTreeMap::<String, Vec<String>>::new();
    for candidate in candidates {
        grouped
            .entry(candidate.conflict_group.clone())
            .or_default()
            .push(candidate.gap_id.clone());
    }
    grouped
        .into_iter()
        .map(|(conflict_group, gap_ids)| {
            json!({
                "conflict_group": conflict_group,
                "size": gap_ids.len(),
                "gap_ids": gap_ids,
            })
        })
        .collect()
}

fn gap_record_queue_freshness(record: &GapRecord) -> GapRecordQueueFreshness {
    let default = || GapRecordQueueFreshness {
        queue_state: "queued".to_string(),
        staleness_status: "not_evaluated".to_string(),
        staleness_reason:
            "GapRecord queue rendering does not compare the ledger with current git state yet."
                .to_string(),
    };

    let Some(receipt) = record.receipt.as_ref() else {
        return default();
    };
    if let Some(state) = receipt.state.as_deref().and_then(non_empty) {
        let lifecycle = normalize_receipt_lifecycle_state(&state);
        if lifecycle == RECEIPT_STALE {
            return stale_queue_freshness(
                "GapRecord receipt state is stale; refresh the ledger before assigning this packet.",
            );
        }
        if lifecycle == RECEIPT_GAP_MISMATCH {
            return stale_queue_freshness(
                "GapRecord receipt points at a different gap; refresh the ledger before assigning this packet.",
            );
        }
    }

    if let Some(movement) = receipt.movement.as_deref().and_then(non_empty) {
        let normalized = normalize_queue_receipt_movement(&movement);
        if matches!(normalized.as_str(), "closed" | "resolved") {
            return stale_queue_freshness(
                "GapRecord receipt movement says this gap already closed; refresh the queue before assigning this packet.",
            );
        }
        if normalized == RECEIPT_STALE || normalized == RECEIPT_GAP_MISMATCH {
            return stale_queue_freshness(
                "GapRecord receipt movement marks this packet stale; refresh the queue before assigning this packet.",
            );
        }
    }

    default()
}

fn stale_queue_freshness(reason: &str) -> GapRecordQueueFreshness {
    GapRecordQueueFreshness {
        queue_state: "blocked_stale".to_string(),
        staleness_status: "stale".to_string(),
        staleness_reason: reason.to_string(),
    }
}

fn normalize_queue_receipt_movement(movement: &str) -> String {
    let raw = movement.trim().to_ascii_lowercase();
    match raw.as_str() {
        "closed" => "closed".to_string(),
        "resolved" | "receipt_movement_resolved" => "resolved".to_string(),
        "improved" | "movement_improved" | "receipt_improved" | RECEIPT_MOVEMENT_IMPROVED => {
            RECEIPT_MOVEMENT_IMPROVED.to_string()
        }
        "unchanged"
        | "movement_unchanged"
        | "receipt_unchanged"
        | "unchanged_after_attempt"
        | RECEIPT_MOVEMENT_UNCHANGED => RECEIPT_MOVEMENT_UNCHANGED.to_string(),
        _ => receipt_lifecycle_state_from_movement(Some(movement)),
    }
}

/// Return the first concrete assertion example carried by the agent
/// seam packet v2 shape. This follows the packet content itself:
/// any seam with a concrete assertion template can expose the editor
/// action, while prose-only guidance remains hidden.
pub(crate) fn suggested_assertion_for_classified_seam(entry: &ClassifiedSeam) -> Option<String> {
    // Deliberately gated on headline eligibility plus producer route
    // readiness only — NOT the full `is_safe_for_repair_packet` flip.
    // Editor callers (lsp hover/actions, pilot ranking/render) invoke this
    // without the packet queue pre-filter and guard cross-language
    // placement separately (`cross_language_test_target_unresolved` in
    // lsp/actions.rs); adding the cross-language conjunct here would hide
    // assertion templates those surfaces present today.
    let eligibility = repair_packet_eligibility(entry);
    if !entry.class.is_headline_eligible() || !eligibility.readiness.is_repair_ready() {
        return None;
    }
    assertion_shape_for_entry(entry)
        .example()
        .map(ToString::to_string)
}

/// Render a compact human/agent work order for the next targeted test.
/// This is intentionally derived from the same fields as the structured
/// agent seam packet so editor actions and JSON packets stay aligned.
pub(crate) fn targeted_test_brief_for_classified_seam(entry: &ClassifiedSeam) -> String {
    let seam = &entry.seam;
    let evidence = &entry.evidence;
    let missing = missing_discriminator_records_for(entry);
    let patterns_to_imitate = patterns_to_imitate_for(evidence);
    let patterns_to_avoid = patterns_to_avoid_for(entry);
    let outline = targeted_test_brief_outline_for_classified_seam(entry);
    let navigation_target = navigation_only_external_target_for(entry);

    let mut out = String::new();
    out.push_str("Target seam:\n");
    out.push_str(&format!(
        "- {}:{}\n",
        display_path(seam.file()),
        seam.display_line()
    ));
    out.push_str(&format!("- {}\n", seam.kind().as_str()));
    out.push_str(&format!("- {}\n", entry.class.human_label()));
    out.push_str(&format!("- owner: {}\n", seam.owner()));

    out.push_str("\nWhy it matters:\n");
    if let Some(test) = evidence.related_tests.first() {
        out.push_str(&format!(
            "- Related test evidence: {} uses {}.\n",
            test.test_name,
            crate::output::related_test_miss::oracle_projection(
                &test.oracle_strength,
                &test.oracle_kind,
                !matches!(test.oracle_strength, crate::domain::OracleStrength::None),
            )
        ));
    } else {
        out.push_str("- No related test location is visible in saved-workspace analysis.\n");
    }
    out.push_str(&format!(
        "- Static discriminator summary: {}\n",
        evidence.discriminate.summary
    ));
    for record in missing.iter().take(3) {
        out.push_str(&format!(
            "- Missing discriminator: {} ({})\n",
            record.value, record.reason
        ));
    }

    if outline.is_not_applicable() {
        out.push_str("\nTarget placement blocked:\n");
    } else {
        out.push_str("\nAdd a targeted test:\n");
    }
    out.push_str(&format!(
        "- Suggested file: {}\n",
        display_path_text(&outline.suggested_file)
    ));
    out.push_str(&format!("- Suggested name: {}\n", outline.suggested_name));
    if outline.is_not_applicable() {
        out.push_str(&format!(
            "- Target-placement route: {}\n",
            outline.suggested_reason
        ));
    }
    if let Some(value) = outline.candidate_value.as_ref() {
        out.push_str(&format!("- Candidate value: {value}\n"));
    }
    out.push_str(&format!(
        "- Assertion guidance: {}\n",
        outline.assertion_shape
    ));

    if let Some(target) = navigation_target.as_ref() {
        out.push_str("\nExternal observer target (navigation only):\n");
        out.push_str(&format!("- Target: {}:{}\n", target.file, target.line));
        out.push_str(&format!("- Test: {}\n", target.test_name));
        out.push_str(&format!("- Language: {}\n", target.language));
        out.push_str(&format!("- Evidence: {}\n", target.evidence_summary));
        out.push_str(&format!(
            "- Limitation route: {}\n",
            target.limitation_route
        ));
        // The wire value stays for identity, but the line must end in
        // guidance, not a raw `key=value` dump (#9604): a navigation-only
        // external observer has no automated repair route.
        if target.repair_packet_ready {
            out.push_str(&format!(
                "- Authority: {}; repair packet ready for an automated start\n",
                target.authority_boundary
            ));
        } else {
            out.push_str(&format!(
                "- Authority: {}; no automated repair route — ripr cannot drive an edit from this external-language observer, so open the test above and work by hand\n",
                target.authority_boundary
            ));
        }
    }

    if !patterns_to_imitate.is_empty() {
        out.push_str("\nImitate:\n");
        for pattern in patterns_to_imitate.iter().take(3) {
            out.push_str(&format!(
                "- {} ({})\n",
                pattern.test.test_name, pattern.reason
            ));
        }
    }

    if !patterns_to_avoid.is_empty() {
        out.push_str("\nAvoid:\n");
        for pattern in patterns_to_avoid.iter().take(3) {
            out.push_str(&format!("- {} ({})\n", pattern.pattern, pattern.reason));
        }
    }

    out
}

pub(crate) struct TargetedTestBriefOutline {
    pub(crate) suggested_file: String,
    pub(crate) suggested_name: String,
    pub(crate) suggested_reason: String,
    pub(crate) candidate_value: Option<String>,
    pub(crate) assertion_shape: String,
    /// The shape is a drafted concrete assertion: its expected value comes
    /// from the static fold, so human surfaces keep the drafted note
    /// instead of reading it as a verified assertion.
    pub(crate) assertion_drafted: bool,
}

impl TargetedTestBriefOutline {
    pub(crate) fn is_not_applicable(&self) -> bool {
        self.suggested_file == "not_applicable"
    }
}

pub(crate) fn targeted_test_brief_outline_for_classified_seam(
    entry: &ClassifiedSeam,
) -> TargetedTestBriefOutline {
    let recommended = recommended_test_for(entry);
    // Gated on the authority's producer route readiness only, not the full
    // safe-for-repair-packet flip: editor surfaces (lsp hover/backend,
    // pilot render) call this without the packet queue pre-filter, so this
    // outline keeps its historical repair-readiness-only behavior.
    let eligibility = repair_packet_eligibility(entry);
    if !eligibility.readiness.is_repair_ready() {
        return TargetedTestBriefOutline {
            suggested_file: "not_applicable".to_string(),
            suggested_name: "not_applicable".to_string(),
            suggested_reason: recommended.reason,
            candidate_value: None,
            assertion_shape: "not_applicable".to_string(),
            assertion_drafted: false,
        };
    }
    let missing = missing_discriminator_records_for(entry);
    let candidate_value = candidate_values_for(entry, &missing)
        .into_iter()
        .next()
        .map(|value| value.value);
    // #12711: a route that proposes a pushed collection's contents check
    // names that check here too, so the brief does not suggest a
    // `_full_contents` test while asking for observer setup.
    let assertion_shape = crate::analysis::repair_route::collection_contents_check_suggestion(
        entry,
        &eligibility.readiness,
    )
    .unwrap_or_else(|| assertion_shape_for_entry(entry).human_summary());

    TargetedTestBriefOutline {
        suggested_file: recommended.file,
        suggested_name: recommended.name,
        suggested_reason: recommended.reason,
        candidate_value,
        assertion_shape,
        assertion_drafted: drafted_boundary_from_evidence(&entry.evidence).is_some(),
    }
}

/// Producer reason tokens travel in gap-ledger JSON; known tokens translate
/// to a user sentence here so a refusal reads as guidance, not as a raw wire
/// spelling (#9604). Unknown future tokens pass through verbatim so no
/// evidence is ever dropped.
fn humanize_agent_packet_refusal_reason(reason: &str) -> String {
    match reason {
        "already_observed" => {
            "a test already observes this gap, so there is no repair to drive".to_string()
        }
        other => other.to_string(),
    }
}

/// Readiness of a gap record packet: repair authority vs inspection-only
/// renderability. Only `RepairReady` may flip `repair_packet_ready` or
/// start a repair. `InspectionOnly` renders the static-limitation packet
/// (task `inspect_static_limitation`) but never authorizes a start: an
/// inspection route is evidence that no bounded edit exists, not a repair.
pub(crate) enum PacketReadiness {
    RepairReady,
    InspectionOnly { reason: String },
}

/// Classify a gap record packet without touching the filesystem: the shared
/// structural contract plus the repair-vs-inspection split. Renderers,
/// queues, and advisory flags read this; repair START authorities must use
/// [`validate_agent_gap_record_repair_packet`], which additionally binds
/// the packet to the workspace it would edit.
pub(crate) fn validate_agent_gap_record_packet_classified(
    record: &GapRecord,
) -> Result<PacketReadiness, String> {
    validate_gap_record_command_specs(record)?;
    let projection = record
        .projection_eligibility
        .get("agent_packet")
        .ok_or_else(|| "is not agent-packet eligible: missing projection".to_string())?;
    if !projection_eligible(record, "agent_packet") {
        let reason = projection.reason.trim();
        if reason.is_empty() {
            return Err("is not agent-packet eligible".to_string());
        }
        return Err(format!(
            "is not agent-packet eligible: {}",
            humanize_agent_packet_refusal_reason(reason)
        ));
    }
    let Some(route) = record.repair_route.as_ref() else {
        return Err("requires a repair_route".to_string());
    };
    if !command_displays_are_complete(&record.verification_commands) {
        return Err("requires nonblank verification_commands".to_string());
    }
    if record
        .receipt_command
        .as_deref()
        .is_none_or(|command| !command_display_is_nonblank(command))
    {
        return Err("requires nonblank receipt_command".to_string());
    }
    // The repair/inspection split: an InspectStaticLimit route renders as
    // inspection-only, as does any record that is not repairable. Neither
    // state ever authorizes a repair start, however complete its strings
    // look — an inspection route is evidence that no bounded edit exists,
    // not a repair. The split preserves the structural acceptance set
    // exactly (renderers keep rendering what they rendered); the repair
    // gate below is what refuses to start from it.
    if route.route_kind == "InspectStaticLimit" {
        return Ok(PacketReadiness::InspectionOnly {
            reason: format!(
                "inspect-only route{}",
                record
                    .static_limit_kind
                    .as_deref()
                    .filter(|kind| !kind.trim().is_empty())
                    .map(|kind| format!(" for static limit {kind}"))
                    .unwrap_or_default()
            ),
        });
    }
    if record.repairability != "repairable" {
        return Err("requires a repairable gap or bounded inspection route".to_string());
    }
    if allowed_edit_surface_for_gap_route(route).is_empty() {
        return Err("requires allowed_edit_surface".to_string());
    }
    Ok(PacketReadiness::RepairReady)
}

pub(crate) fn validate_agent_gap_record_packet(record: &GapRecord) -> Result<(), String> {
    validate_agent_gap_record_packet_classified(record).map(|_| ())
}

/// The next step each repair-start refusal names. `ripr check` prints a start
/// command only for a record this validator accepts, so rerunning it is the way
/// back in for a stale or incomplete record.
const START_STEP_RERUN_CHECK: &str =
    "save the change, rerun `ripr check` and use the start command it prints";
const START_STEP_BY_HAND: &str =
    "inspect the changed line, add the test by hand, then rerun `ripr check`";
const START_STEP_RESTORE_FILE: &str =
    "restore the file, or save the change without it, then rerun `ripr check`";
const START_STEP_KEEP_INSIDE: &str =
    "keep the file inside the workspace root, then rerun `ripr check`";
const START_STEP_CHECK_ROOT: &str = "pass a `--root` that names an existing directory you can read";

/// The repair-start authority: the classified packet must be `RepairReady`
/// (inspection-only packets never start), the record must carry its own
/// identity and currency instead of trusting the eligibility map alone, the
/// verify and receipt commands must name the surface and gap they claim,
/// and the edit surface and anchor must resolve inside the workspace the
/// repair would edit. Hand-built or stale records fail here even when their
/// strings look complete.
pub(crate) fn validate_agent_gap_record_repair_packet(
    record: &GapRecord,
    root: &Path,
) -> Result<(), String> {
    match validate_agent_gap_record_packet_classified(record)? {
        PacketReadiness::RepairReady => {}
        PacketReadiness::InspectionOnly { reason } => {
            return Err(format!(
                "repair start refused: {reason}; next step: {START_STEP_BY_HAND}"
            ));
        }
    }
    // A repair edits a bounded surface: a residual static limit that blocks
    // locating that edit means no bounded repair was established. Preview
    // adapters also carry their evidence-tier disclosures in the same list
    // (`python_preview_limit` / `typescript_preview_limit`); those describe
    // how the finding was established, not a missing edit surface, so they do
    // not bar a bounded preview repair. A detail with no kind and no entries
    // is malformed and still refuses.
    let blocking_limit = record
        .static_limit_kind
        .as_deref()
        .is_some_and(is_blocking_static_limit)
        || record.static_limits.iter().any(|limit| {
            limit
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .is_some_and(is_blocking_static_limit)
        });
    if blocking_limit {
        return Err(format!(
            "repair start refused: static limits block a bounded edit; next step: {START_STEP_BY_HAND}"
        ));
    }
    if record
        .static_limit_detail
        .as_deref()
        .is_some_and(|detail| !detail.trim().is_empty())
        && record
            .static_limit_kind
            .as_deref()
            .is_none_or(|kind| kind.trim().is_empty())
        && record.static_limits.is_empty()
    {
        return Err(format!(
            "repair start refused: a static-limit detail has no limit kind; next step: {START_STEP_BY_HAND}"
        ));
    }
    // Recompute eligibility instead of trusting the self-asserted map: the
    // map stays necessary (checked above) but never sufficient.
    if record.gap_id.trim().is_empty() {
        return Err(format!(
            "repair start refused: missing gap_id; next step: {START_STEP_RERUN_CHECK}"
        ));
    }
    if record.canonical_gap_id.trim().is_empty() {
        return Err(format!(
            "repair start refused: missing canonical_gap_id; next step: {START_STEP_RERUN_CHECK}"
        ));
    }
    if record.evidence_ids.is_empty() || record.evidence_ids.iter().all(|id| id.trim().is_empty()) {
        return Err(format!(
            "repair start refused: no evidence_ids; next step: {START_STEP_RERUN_CHECK}"
        ));
    }
    if record.source_currentness.as_deref() != Some("candidate_current") {
        return Err(format!(
            "repair start refused: source_currentness is not candidate_current; next step: {START_STEP_RERUN_CHECK}"
        ));
    }
    let route = record.repair_route.as_ref().ok_or_else(|| {
        format!(
            "repair start refused: requires a repair_route; next step: {START_STEP_RERUN_CHECK}"
        )
    })?;
    let anchor = record.anchor.as_ref().filter(|anchor| {
        anchor
            .file
            .as_deref()
            .is_some_and(|file| !file.trim().is_empty())
    });
    let Some(anchor) = anchor else {
        return Err(format!(
            "repair start refused: missing anchor file; next step: {START_STEP_RERUN_CHECK}"
        ));
    };
    let surfaces = allowed_edit_surface_for_gap_route(route);
    let [surface] = surfaces.as_slice() else {
        return Err(format!(
            "repair start refused: requires exactly one allowed_edit_surface; next step: {START_STEP_RERUN_CHECK}"
        ));
    };
    validate_repair_verify_binding(record, surface)?;
    validate_repair_receipt_binding(record)?;
    resolve_repair_edit_surface(route, surface, root)?;
    resolve_repair_anchor(anchor, root)?;
    Ok(())
}

/// The verify command must name the edit surface it claims to verify: a
/// `verify` display of `echo hi`, `true`, or an unrelated cargo command
/// never names the resolved surface. Typed specs get the strict binding
/// (program/args contain the surface); legacy display-only records get the
/// substring binding — weaker, but closed against the constant-command
/// forgery. A record carrying typed verify specs with no binding at all is
/// refused even when its legacy displays look complete.
fn validate_repair_verify_binding(record: &GapRecord, surface: &str) -> Result<(), String> {
    // A nested project's command runs from `verify_cwd` and names the surface
    // relative to it (`cd backend && pytest tests/test_x.py`).
    let nested_surface = record
        .verify_cwd
        .as_deref()
        .map(|cwd| cwd.trim_matches('/'))
        .filter(|cwd| !cwd.is_empty() && *cwd != ".")
        .and_then(|cwd| surface.strip_prefix(cwd)?.strip_prefix('/'))
        .filter(|relative| !relative.is_empty());
    let displays_binding = record.verification_commands.iter().any(|command| {
        text_names_surface(command, surface)
            || nested_surface.is_some_and(|relative| text_names_surface(command, relative))
    });
    if let Some(specs) = record.command_specs.as_ref() {
        if specs.verify.is_empty() {
            return Err(format!(
                "repair start refused: typed command_specs carry no verify spec; next step: {START_STEP_RERUN_CHECK}"
            ));
        }
        let mut bound = false;
        for spec in &specs.verify {
            spec.validate().map_err(|error| {
                format!(
"repair start refused: command_specs.verify is invalid: {error}; next step: {START_STEP_RERUN_CHECK}"
)
            })?;
            if spec.role != CommandRole::Verify {
                return Err(format!(
                    "repair start refused: command_specs.verify contains {} role; next step: {START_STEP_RERUN_CHECK}",
                    format_command_role(spec.role)
                ));
            }
            if spec_names_surface(spec, surface) {
                bound = true;
            }
        }
        if !bound {
            // Typed specs are the execution authority; a legacy display that
            // merely mentions the surface cannot make an `echo`/`true` typed
            // verify command execute over it.
            return Err(format!(
                "repair start refused: typed verify command does not target the allowed edit surface; next step: {START_STEP_RERUN_CHECK}"
            ));
        }
        return Ok(());
    }
    if !displays_binding {
        return Err(format!(
            "repair start refused: verify command does not target the allowed edit surface; next step: {START_STEP_RERUN_CHECK}"
        ));
    }
    Ok(())
}

/// A static limit that blocks locating a bounded edit. Preview evidence-tier
/// disclosures are not blocking: they name how the finding was established,
/// not a missing edit surface. Every Python and TypeScript record carries one:
/// the record's own kind (`python_preview`, `typescript_preview`) and one entry
/// per advisory (`python_preview_limit`, `typescript_preview_limit`).
fn is_blocking_static_limit(kind: &str) -> bool {
    let kind = kind.trim();
    !kind.is_empty()
        && kind != crate::output::gap_decision_ledger::PYTHON_PREVIEW_STATIC_LIMIT_KIND
        && !matches!(
            kind,
            "python_preview_limit" | "typescript_preview" | "typescript_preview_limit"
        )
}

/// `text` with each apostrophe a shell display spells `'\''` restored, so a path
/// or gap id that holds one still matches the command that quotes it.
fn unquoted_apostrophes(text: &str) -> String {
    text.replace("'\\''", "'")
}

/// Whether `text` names the test file `surface`, by path or, for a Python file,
/// by the dotted module `python -m unittest` and `manage.py test` take
/// (`tests.test_risk.RiskTests.test_high` for `tests/test_risk.py`).
fn text_names_surface(text: &str, surface: &str) -> bool {
    let text = unquoted_apostrophes(text);
    if text.contains(surface) {
        return true;
    }
    let Some(module) = surface
        .strip_suffix(".py")
        .map(|path| path.replace('/', "."))
    else {
        return false;
    };
    let continues_name = |c: char| c.is_alphanumeric() || c == '_';
    !module.is_empty()
        && text.match_indices(&module).any(|(start, _)| {
            !text[..start].ends_with(|c: char| continues_name(c) || c == '.')
                && !text[start + module.len()..].starts_with(continues_name)
        })
}

/// Whether a typed command names the allowed edit surface. A command run in a
/// nested working directory names the surface by its path relative to that
/// directory (`cwd = tests`, `args = ["test_billing.py"]` binds
/// `tests/test_billing.py`), so the check is not limited to a root-relative
/// spelling.
fn spec_names_surface(spec: &crate::domain::CommandSpec, surface: &str) -> bool {
    let normalize = |value: &str| value.replace('\\', "/");
    let surface = normalize(surface);
    let mentions = |value: &str| text_names_surface(&normalize(value), &surface);
    if mentions(&spec.program) || spec.args.iter().any(|arg| mentions(arg)) {
        return true;
    }
    let cwd = normalize(&spec.cwd);
    let cwd = cwd.trim_matches('/').trim_end_matches('/');
    if cwd.is_empty() || cwd == "." {
        return false;
    }
    let Some(relative) = surface.strip_prefix(&format!("{cwd}/")) else {
        return false;
    };
    !relative.is_empty()
        && spec
            .args
            .iter()
            .any(|arg| text_names_surface(&normalize(arg), relative))
}

/// The receipt command must name the gap it receipts: the canonical gap id
/// travels in the receipt display (or the typed receipt spec), so a receipt
/// of `echo hi` or an unrelated command cannot close another gap's loop.
fn validate_repair_receipt_binding(record: &GapRecord) -> Result<(), String> {
    let gap_id = record.canonical_gap_id.trim();
    let display_binding = record
        .receipt_command
        .as_deref()
        .is_some_and(|command| unquoted_apostrophes(command).contains(gap_id));
    if let Some(specs) = record.command_specs.as_ref() {
        if specs.receipt.is_empty() {
            return Err(format!(
                "repair start refused: typed command_specs carry no receipt spec; next step: {START_STEP_RERUN_CHECK}"
            ));
        }
        let mut bound = false;
        for spec in &specs.receipt {
            spec.validate().map_err(|error| {
                format!(
"repair start refused: command_specs.receipt is invalid: {error}; next step: {START_STEP_RERUN_CHECK}"
)
            })?;
            if spec.role != CommandRole::Receipt {
                return Err(format!(
                    "repair start refused: command_specs.receipt contains {} role; next step: {START_STEP_RERUN_CHECK}",
                    format_command_role(spec.role)
                ));
            }
            if spec.args.iter().any(|arg| arg.contains(gap_id)) {
                bound = true;
            }
        }
        if !bound {
            // Typed receipt specs are the execution authority; the display is
            // not.
            return Err(format!(
                "repair start refused: typed receipt command does not name the canonical gap id; next step: {START_STEP_RERUN_CHECK}"
            ));
        }
        return Ok(());
    }
    if !display_binding {
        return Err(format!(
            "repair start refused: receipt command does not name the canonical gap id; next step: {START_STEP_RERUN_CHECK}"
        ));
    }
    Ok(())
}

/// Resolve the single allowed edit surface inside `root`: exactly one
/// normalized token (CagePathRule::exact rejects absolute and escaping
/// spellings), joined to the workspace root, canonicalized on both sides so
/// a symlink escape refuses, and an existing file — except a producer-owned
/// new-test proposal (`proposed_target` with nonblank file and provenance),
/// whose parent directory must exist. A forged `target_file` naming a
/// nonexistent or out-of-root path never resolves.
fn resolve_repair_edit_surface(
    route: &GapRepairRoute,
    surface: &str,
    root: &Path,
) -> Result<PathBuf, String> {
    let rule = crate::edit_cage::CagePathRule::exact(surface).map_err(|error| {
        format!(
"repair start refused: edit surface is not a contained path: {error}; next step: {START_STEP_KEEP_INSIDE}"
)
    })?;
    let joined = root.join(rule.path());
    let canonical_root = root.canonicalize().map_err(|error| {
        format!(
"repair start refused: workspace root does not resolve: {error}; next step: {START_STEP_CHECK_ROOT}"
)
    })?;
    if let Some(proposed) = route.proposed_target.as_ref() {
        let proposed_file = proposed.file.trim();
        let provenance = proposed.provenance.as_deref().unwrap_or_default();
        if !proposed_file.is_empty()
            && !provenance.trim().is_empty()
            && display_path_text(proposed_file) == display_path_text(surface)
        {
            let parent = joined.parent().ok_or_else(|| {
                format!(
"repair start refused: proposed edit surface has no parent directory; next step: {START_STEP_RERUN_CHECK}"
)
            })?;
            let canonical_parent = parent.canonicalize().map_err(|error| {
                format!(
                    "repair start refused: proposed edit surface parent does not exist: {error}; next step: {START_STEP_RESTORE_FILE}"
                )
            })?;
            if !canonical_parent.starts_with(&canonical_root) {
                return Err(format!(
                    "repair start refused: proposed edit surface escapes the workspace; next step: {START_STEP_KEEP_INSIDE}"
                ));
            }
            return Ok(joined);
        }
    }
    let canonical = joined.canonicalize().map_err(|error| {
        format!(
            "repair start refused: allowed edit surface does not resolve to an existing path: {error}; next step: {START_STEP_RESTORE_FILE}"
        )
    })?;
    if !canonical.starts_with(&canonical_root) {
        return Err(format!(
            "repair start refused: allowed edit surface escapes the workspace; next step: {START_STEP_KEEP_INSIDE}"
        ));
    }
    if !canonical.is_file() {
        return Err(format!(
            "repair start refused: allowed edit surface is not an existing file; next step: {START_STEP_RESTORE_FILE}"
        ));
    }
    Ok(canonical)
}

/// Resolve the anchor inside `root`: the anchor file must exist under the
/// workspace (same containment rule as the edit surface), and a present
/// anchor line must not exceed the file's line count — a forged anchor
/// pointing outside the root or past end-of-file refuses.
fn resolve_repair_anchor(
    anchor: &crate::output::gap_decision_ledger::GapAnchor,
    root: &Path,
) -> Result<(), String> {
    let file = anchor
        .file
        .as_deref()
        .map(display_path_text)
        .filter(|file| !file.is_empty())
        .ok_or_else(|| {
            format!(
                "repair start refused: missing anchor file; next step: {START_STEP_RERUN_CHECK}"
            )
        })?;
    // Producers write the anchor as stable path text (`src/a%25b.py` for
    // `src/a%b.py`), so the file to open is the decoded name.
    let file = crate::analysis::decode_stable_path_text(&file)
        .to_str()
        .map_or(file, str::to_string);
    let rule = crate::edit_cage::CagePathRule::exact(&file).map_err(|error| {
        format!(
"repair start refused: anchor is not a contained path: {error}; next step: {START_STEP_KEEP_INSIDE}"
)
    })?;
    let canonical_root = root.canonicalize().map_err(|error| {
        format!(
"repair start refused: workspace root does not resolve: {error}; next step: {START_STEP_CHECK_ROOT}"
)
    })?;
    let canonical = root
        .join(rule.path())
        .canonicalize()
        .map_err(|error| format!(
"repair start refused: anchor file does not resolve: {error}; next step: {START_STEP_RESTORE_FILE}"
))?;
    if !canonical.starts_with(&canonical_root) {
        return Err(format!(
            "repair start refused: anchor escapes the workspace; next step: {START_STEP_KEEP_INSIDE}"
        ));
    }
    if !canonical.is_file() {
        return Err(format!(
            "repair start refused: anchor is not an existing file; next step: {START_STEP_RESTORE_FILE}"
        ));
    }
    if let Some(line) = anchor.line {
        let text = std::fs::read_to_string(&canonical)
            .map_err(|error| format!(
"repair start refused: anchor file is unreadable: {error}; next step: {START_STEP_RESTORE_FILE}"
))?;
        // Lines are 1-based: line 1 of an empty file is already outside it.
        if line == 0 || line > text.lines().count() as u64 {
            return Err(format!(
                "repair start refused: anchor line is outside the anchor file; next step: {START_STEP_RERUN_CHECK}"
            ));
        }
    }
    Ok(())
}

fn validate_gap_record_command_specs(record: &GapRecord) -> Result<(), String> {
    let Some(command_specs) = record.command_specs.as_ref() else {
        return Ok(());
    };
    validate_command_specs_for_role("verify", CommandRole::Verify, &command_specs.verify)?;
    validate_command_specs_for_role("receipt", CommandRole::Receipt, &command_specs.receipt)?;
    Ok(())
}

fn validate_command_specs_for_role(
    field: &str,
    expected_role: CommandRole,
    specs: &[crate::domain::CommandSpec],
) -> Result<(), String> {
    for spec in specs {
        spec.validate()
            .map_err(|error| format!("command_specs.{field} is invalid: {error}"))?;
        if spec.role != expected_role {
            return Err(format!(
                "command_specs.{field} contains {} role, expected {}",
                format_command_role(spec.role),
                format_command_role(expected_role),
            ));
        }
    }
    Ok(())
}

fn format_command_role(role: CommandRole) -> &'static str {
    match role {
        CommandRole::Verify => "verify",
        CommandRole::Receipt => "receipt",
        CommandRole::Regeneration => "regeneration",
        CommandRole::Inspection => "inspection",
        CommandRole::TargetedRerun => "targeted_rerun",
        CommandRole::RepairStart => "repair_start",
    }
}

fn gap_record_id(record: &GapRecord) -> String {
    if let Some(gap_id) = non_empty(&record.gap_id) {
        return gap_id;
    }
    if let Some(canonical_gap_id) = non_empty(&record.canonical_gap_id) {
        return canonical_gap_id;
    }
    "unknown-gap".to_string()
}

fn non_empty(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.to_string())
}

/// Whether the repair adds a Python test beside the one the route names and
/// leaves that one as it is (#22006, #21206).
fn adds_python_test_beside_related(record: &GapRecord) -> bool {
    use crate::output::gap_decision_ledger::PYTHON_NEW_ERROR_TEST;
    agent_packet_reason(record) == Some(PYTHON_NEW_ERROR_TEST) || adds_first_python_test(record)
}

/// Whether the repair adds the first test of a new Python function (#21206).
/// The test the route names then tests another function of the module.
fn adds_first_python_test(record: &GapRecord) -> bool {
    agent_packet_reason(record)
        == Some(crate::output::gap_decision_ledger::PYTHON_NEW_FUNCTION_TEST)
}

fn agent_packet_reason(record: &GapRecord) -> Option<&str> {
    record
        .projection_eligibility
        .get("agent_packet")
        .filter(|_| record.language == "python")
        .map(|projection| projection.reason.as_str())
}

fn uses_rust_test_insertion(record: &GapRecord, allowed: &[String]) -> bool {
    record.language == "rust"
        && allowed
            .first()
            .is_some_and(|file| Path::new(file).extension() == Some(std::ffi::OsStr::new("rs")))
}

fn task_for_gap_route(
    route: &GapRepairRoute,
    discriminator: &DiscriminatorAvailability,
    rust_test_insertion: bool,
) -> &'static str {
    if discriminator_gate(route, discriminator).is_inspection_only() {
        return "inspect_static_limitation";
    }
    match route.route_kind.as_str() {
        "InspectStaticLimit" => "inspect_static_limitation",
        "AddOutputGolden" => "add_output_golden",
        "StrengthenExistingTest" if !rust_test_insertion => "strengthen_targeted_test",
        _ => "write_targeted_test",
    }
}

fn route_requires_discriminator(route: &GapRepairRoute) -> bool {
    !matches!(
        route.route_kind.as_str(),
        "InspectStaticLimit" | "AddOutputGolden"
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DiscriminatorGate {
    TargetedTestAllowed,
    NonTargetedRoute,
    InspectStaticLimitation,
}

impl DiscriminatorGate {
    const fn allows_targeted_test(self) -> bool {
        matches!(self, Self::TargetedTestAllowed)
    }

    const fn is_inspection_only(self) -> bool {
        matches!(self, Self::InspectStaticLimitation)
    }
}

fn discriminator_gate(
    route: &GapRepairRoute,
    discriminator: &DiscriminatorAvailability,
) -> DiscriminatorGate {
    if !route_requires_discriminator(route) {
        return DiscriminatorGate::NonTargetedRoute;
    }
    if discriminator.legacy_text().is_none() {
        DiscriminatorGate::InspectStaticLimitation
    } else {
        DiscriminatorGate::TargetedTestAllowed
    }
}

fn inspection_only_route(
    route: &GapRepairRoute,
    discriminator: &DiscriminatorAvailability,
) -> bool {
    discriminator_gate(route, discriminator).is_inspection_only()
        || route.route_kind == "InspectStaticLimit"
}

fn recommended_test_reason(
    route: &GapRepairRoute,
    discriminator: &DiscriminatorAvailability,
    rust_test_insertion: bool,
) -> &'static str {
    if discriminator_gate(route, discriminator).is_inspection_only() {
        return "producer discriminator was not produced; inspect the fix site before editing tests";
    }
    match route.route_kind.as_str() {
        "AddOutputGolden" => "add or update the output-contract proof named by the gap route",
        "InspectStaticLimit" => "inspect the static limitation before changing tests",
        _ if rust_test_insertion => "add one new focused test; leave existing tests unchanged",
        "StrengthenExistingTest" => "strengthen the existing weak related test",
        _ => "place the focused repair where the gap route points",
    }
}

pub(crate) fn allowed_edit_surface_for_gap_route(route: &GapRepairRoute) -> Vec<String> {
    route
        .target_file
        .as_deref()
        .and_then(gap_route_file_token)
        .or_else(|| route.related_test.as_deref().and_then(gap_route_file_token))
        .into_iter()
        .collect()
}

fn gap_route_file_token(value: &str) -> Option<String> {
    let normalized = display_path_text(value.trim());
    let normalized = normalized
        .split_once("::")
        .map(|(file, _)| file.to_string())
        .unwrap_or(normalized);
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.starts_with("./")
        || normalized.contains("..")
        || !(normalized.contains('/') || normalized.contains('.'))
    {
        return None;
    }
    Some(normalized)
}

fn forbidden_files_for_gap_record(
    record: &GapRecord,
    allowed_edit_surface: &[String],
) -> Vec<String> {
    let allowed = allowed_edit_surface.first().map(String::as_str);
    record
        .anchor
        .as_ref()
        .and_then(|anchor| anchor.file.as_deref())
        .map(display_path_text)
        .filter(|file| allowed != Some(file.as_str()))
        .into_iter()
        .collect()
}

fn conflict_group_for_gap_record(record: &GapRecord, allowed_edit_surface: &[String]) -> String {
    if let Some(target_file) = allowed_edit_surface.first() {
        return format!("file:{target_file}");
    }
    format!("gap:{}", gap_record_id(record))
}

fn receipt_status_for_gap_record(record: &GapRecord) -> &'static str {
    if record.receipt_command.is_some() {
        "available"
    } else {
        "missing_from_gap_record"
    }
}

fn discriminator_availability_for_gap_route(
    route: &GapRepairRoute,
    stale: bool,
) -> Result<DiscriminatorAvailability, String> {
    DiscriminatorAvailability::from_gap_route(GapRouteGuidanceFacts {
        missing_discriminator: route.missing_discriminator.as_deref(),
        assertion_shape: route.assertion_shape.as_deref(),
        changed_behavior: route.changed_behavior.as_deref(),
        inspection_only: route.route_kind == "InspectStaticLimit",
        stale,
        ..GapRouteGuidanceFacts::default()
    })
}

fn repair_text_for_gap_route(route: &GapRepairRoute) -> String {
    if let Some(assertion_shape) = route.assertion_shape.clone() {
        return assertion_shape;
    }
    if let Some(changed_behavior) = route.changed_behavior.clone() {
        return changed_behavior;
    }
    format!("Follow repair route `{}`.", route.route_kind)
}

const RUST_INSERTION_ACTION: &str =
    "Add one new test function in the allowed test region; leave existing tests unchanged.";

fn rust_gap_test_action(
    route: &GapRepairRoute,
    discriminator: &DiscriminatorAvailability,
    rust_test_insertion: bool,
) -> Option<&'static str> {
    if !rust_test_insertion {
        return None;
    }
    match discriminator_gate(route, discriminator) {
        DiscriminatorGate::TargetedTestAllowed => Some(RUST_INSERTION_ACTION),
        DiscriminatorGate::InspectStaticLimitation
            if discriminator.state() == DiscriminatorState::Stale =>
        {
            Some("Refresh the stale analysis before choosing a targeted test; do not edit yet.")
        }
        DiscriminatorGate::InspectStaticLimitation => {
            Some("Inspect the fix site; no usable discriminator is available for a targeted edit.")
        }
        DiscriminatorGate::NonTargetedRoute => None,
    }
}

fn gap_record_action_text(
    route: &GapRepairRoute,
    discriminator: &DiscriminatorAvailability,
    rust_test_insertion: bool,
) -> String {
    let Some(action) = rust_gap_test_action(route, discriminator, rust_test_insertion) else {
        return repair_text_for_gap_route(route);
    };
    if discriminator_gate(route, discriminator).allows_targeted_test() {
        if let Some(shape) = route.assertion_shape.as_deref() {
            return format!(
                "{action} Put this check in the new function: {}.",
                code_span(shape)
            );
        }
        if let Some(behavior) = route.changed_behavior.as_deref() {
            return format!("{action} Focus the new test on {}.", code_span(behavior));
        }
    }
    action.to_string()
}

fn stop_conditions_for(route: &GapRepairRoute) -> Vec<String> {
    let mut conditions = route.stop_conditions.clone();
    if conditions.is_empty() {
        conditions.push(
            "Stop if the gap record is no longer present or loses agent-packet eligibility."
                .to_string(),
        );
        conditions
            .push("Stop if the verification command cannot run from this workspace.".to_string());
    }
    conditions
}

fn gap_record_prompt(
    route: &GapRepairRoute,
    discriminator: &DiscriminatorAvailability,
    verify_command: &str,
    rust_test_insertion: bool,
) -> String {
    let repair = gap_record_action_text(route, discriminator, rust_test_insertion);
    let prefix = if rust_gap_test_action(route, discriminator, rust_test_insertion).is_none()
        && inspection_only_route(route, discriminator)
    {
        if discriminator.state() == DiscriminatorState::Stale {
            "The analysis is stale; refresh it before choosing a targeted-test repair. "
        } else {
            "The producer did not provide a discriminator; inspect the fix site and do not promote this to a targeted-test repair. "
        }
    } else {
        ""
    };
    format!(
        "{prefix}{repair} Use the supplied GapRecord fields as the repair boundary. Verify with `{verify_command}`."
    )
}

struct GapRepairPacketInput<'a> {
    gap_ledger_path: &'a str,
    record: &'a GapRecord,
    route: &'a GapRepairRoute,
    discriminator: &'a DiscriminatorAvailability,
    verify_command: &'a str,
    allowed_edit_surface: &'a [String],
    stop_conditions: &'a [String],
    authority_boundary: &'a str,
}

fn pasteable_gap_repair_packet(input: GapRepairPacketInput<'_>) -> serde_json::Value {
    let GapRepairPacketInput {
        gap_ledger_path,
        record,
        route,
        discriminator,
        verify_command,
        allowed_edit_surface,
        stop_conditions,
        authority_boundary,
    } = input;
    let gap_id = gap_record_id(record);
    let rust_test_insertion = uses_rust_test_insertion(record, allowed_edit_surface);
    let task = match rust_gap_test_action(route, discriminator, rust_test_insertion) {
        Some(action) => format!("For the `{}` gap `{gap_id}`: {action}", record.kind),
        None => format!(
            "Repair the `{}` gap `{}` using the bounded `{}` route.",
            record.kind, gap_id, route.route_kind
        ),
    };
    let context = gap_record_packet_context(
        gap_ledger_path,
        record,
        route,
        discriminator,
        allowed_edit_surface,
    );
    let rust_target = rust_test_insertion
        .then(|| allowed_edit_surface.first().map(String::as_str))
        .flatten();
    let mut repair = gap_record_packet_repair(route, discriminator, rust_target);
    if adds_python_test_beside_related(record) {
        for line in &mut repair {
            if let Some(check) = line.strip_prefix("Add or strengthen this check: ") {
                *line = format!("Put this check in one new test: {check}");
            } else if line.ends_with("its related test target.") {
                *line = "Keep the repair to the one new test; leave existing tests unchanged."
                    .to_string();
            }
        }
    }
    let verification = gap_record_packet_verification(record, verify_command);
    let receipt = gap_record_packet_receipt(record);
    let do_not_do = gap_record_packet_do_not_do(record);
    let markdown = pasteable_packet_markdown(PasteablePacketSections {
        task: &task,
        context: &context,
        repair: &repair,
        verification: &verification,
        receipt: &receipt,
        stop_conditions,
        do_not_do: &do_not_do,
        authority_boundary,
    });
    json!({
        "task": task,
        "context": context,
        "repair": repair,
        "verification": verification,
        "receipt": receipt,
        "stop_conditions": stop_conditions,
        "do_not_do": do_not_do,
        "authority_boundary": authority_boundary,
        "markdown": markdown,
    })
}

fn gap_record_packet_context(
    gap_ledger_path: &str,
    record: &GapRecord,
    route: &GapRepairRoute,
    discriminator: &DiscriminatorAvailability,
    allowed_edit_surface: &[String],
) -> Vec<String> {
    let mut context = Vec::new();
    context.push(format!(
        "Gap kind: {}; state: {}; policy: {}.",
        record.kind, record.gap_state, record.policy_state
    ));
    context.push(format!(
        "Language: {} ({}).",
        record.language, record.language_status
    ));
    context.push(format!(
        "Current evidence strength: {}.",
        gap_record_current_evidence_strength(record)
    ));
    if let Some(anchor) = record.anchor.as_ref() {
        if let Some(file) = anchor.file.as_deref() {
            let mut location = format!("Anchor: {}", display_path_text(file));
            if let Some(line) = anchor.line {
                location.push_str(&format!(":{line}"));
            }
            if let Some(owner) = anchor.owner.as_deref() {
                location.push_str(&format!(" in `{owner}`"));
            }
            location.push('.');
            context.push(location);
        } else if let Some(owner) = anchor.owner.as_deref() {
            context.push(format!("Anchor owner: `{owner}`."));
        }
    }
    if let Some(changed_behavior) = route.changed_behavior.as_deref() {
        context.push(format!(
            "Changed behavior: {}.",
            code_span(changed_behavior)
        ));
    }
    context.push(discriminator_context_line(discriminator));
    if let Some(receipt_command) = record.receipt_command.as_deref() {
        context.push(format!("Receipt command: `{receipt_command}`."));
    }
    if let Some(receipt_path) = record
        .receipt
        .as_ref()
        .and_then(|receipt| receipt.path.as_deref())
    {
        context.push(format!(
            "Receipt path: {}.",
            display_path_text(receipt_path)
        ));
    }
    let rust_target = uses_rust_test_insertion(record, allowed_edit_surface)
        .then(|| allowed_edit_surface.first().map(String::as_str))
        .flatten();
    if let Some(target_file) = rust_target {
        context.push(format!("Repair target: {target_file}."));
    } else if let Some(target_file) = route.target_file.as_deref() {
        context.push(format!(
            "Repair target: {}.",
            display_path_text(target_file)
        ));
    }
    if !allowed_edit_surface.is_empty() {
        context.push(format!(
            "Allowed edit surface: {}.",
            allowed_edit_surface.join(", ")
        ));
    }
    if let Some(related_test) = route.related_test.as_deref() {
        if let Some(target_file) = rust_target {
            let simple_name = !related_test.contains(['/', '\\', '.']);
            if simple_name || gap_route_file_token(related_test).as_deref() == Some(target_file) {
                context.push(format!(
                    "Related test anchor (leave unchanged): `{related_test}`."
                ));
            }
        } else if adds_first_python_test(record) {
            context.push(format!(
                "Put the new test beside `{related_test}`, which tests another function (leave unchanged)."
            ));
        } else if adds_python_test_beside_related(record) {
            context.push(format!(
                "Related test anchor (leave unchanged): `{related_test}`."
            ));
        } else {
            context.push(format!("Related test or proof target: `{related_test}`."));
        }
    }
    if !record.evidence_ids.is_empty() {
        context.push(format!("Evidence IDs: {}.", record.evidence_ids.join(", ")));
    }
    context.push(format!(
        "Static evidence boundary: {STATIC_EVIDENCE_BOUNDARY}."
    ));
    context.push(format!("Source artifact: {}.", gap_ledger_path));
    context
}

fn discriminator_context_line(discriminator: &DiscriminatorAvailability) -> String {
    if let Some(text) = discriminator.legacy_text() {
        return format!("Missing discriminator: {}.", code_span(text));
    }
    let state = discriminator.state().as_str();
    let reason = discriminator
        .reason()
        .map(|reason| reason.as_str())
        .unwrap_or("producer_fact_absent");
    match discriminator.recovery() {
        Some(recovery) => format!(
            "Missing discriminator unavailable: state `{state}`; reason `{reason}`; recovery `{}`.",
            recovery.as_str()
        ),
        None => format!(
            "Missing discriminator unavailable: state `{state}`; reason `{reason}`; recovery unavailable."
        ),
    }
}

fn gap_record_current_evidence_strength(record: &GapRecord) -> String {
    let evidence_class = if record.evidence_class.trim().is_empty() {
        "unknown"
    } else {
        record.evidence_class.as_str()
    };
    let gap_state = if record.gap_state.trim().is_empty() {
        "unknown"
    } else {
        record.gap_state.as_str()
    };
    format!("{evidence_class} / {gap_state}")
}

fn gap_record_packet_repair(
    route: &GapRepairRoute,
    discriminator: &DiscriminatorAvailability,
    rust_target: Option<&str>,
) -> Vec<String> {
    let rust_test_insertion = rust_target.is_some();
    let mut repair = Vec::new();
    if !(rust_test_insertion && route.route_kind == "StrengthenExistingTest") {
        repair.push(format!("Use repair route `{}`.", route.route_kind));
    }
    repair.push(format!(
        "Focused proof intent: {}",
        gap_record_packet_focused_proof_intent(route, discriminator, rust_target)
    ));
    if inspection_only_route(route, discriminator) {
        repair.push(if discriminator.state() == DiscriminatorState::Stale {
            "Do not write or promote a targeted test until the stale analysis is refreshed; inspect the refreshed fix-site evidence instead."
                .to_string()
        } else {
            "Do not write or promote a targeted test until the producer supplies a discriminator; inspect the fix site instead."
                .to_string()
        });
    } else if rust_test_insertion && discriminator_gate(route, discriminator).allows_targeted_test()
    {
        repair.push(RUST_INSERTION_ACTION.to_string());
        if let Some(assertion_shape) = route.assertion_shape.as_deref() {
            repair.push(format!(
                "Put this check in the new function: {}.",
                code_span(assertion_shape)
            ));
        }
    } else if let Some(assertion_shape) = route.assertion_shape.as_deref() {
        repair.push(format!(
            "Add or strengthen this check: {}.",
            code_span(assertion_shape)
        ));
        repair.push(format!(
            "Focused proof intent: add one focused assertion or output proof for {}.",
            code_span(assertion_shape)
        ));
    } else if let Some(changed_behavior) = route.changed_behavior.as_deref() {
        repair.push(format!(
            "Add a focused check for {}.",
            code_span(changed_behavior)
        ));
        repair.push(format!(
            "Focused proof intent: add one focused assertion or output proof for {}.",
            code_span(changed_behavior)
        ));
    } else {
        repair.push(repair_text_for_gap_route(route));
    }
    match route.route_kind.as_str() {
        "AddOutputGolden" => {
            repair.push(
                "Add or update the checked output/golden proof named by the route.".to_string(),
            );
        }
        "InspectStaticLimit" => {
            repair.push(
                "Inspect the named static limit before changing tests or output proofs."
                    .to_string(),
            );
        }
        _ => {
            repair.push(
                "Keep the repair focused on the selected gap and its related test target."
                    .to_string(),
            );
        }
    }
    repair
}

fn gap_record_packet_focused_proof_intent(
    route: &GapRepairRoute,
    discriminator: &DiscriminatorAvailability,
    rust_target: Option<&str>,
) -> String {
    if inspection_only_route(route, discriminator) {
        return if discriminator.state() == DiscriminatorState::Stale {
            "Refresh the stale analysis before choosing a targeted proof action.".to_string()
        } else {
            "Inspect the fix site before adding a targeted assertion; the producer did not supply a discriminator.".to_string()
        };
    }
    let target = rust_target
        .or(route.target_file.as_deref())
        .or(route.related_test.as_deref())
        .map(|target| format!(" in {}", code_span(target)))
        .unwrap_or_default();
    match route.route_kind.as_str() {
        "AddOutputGolden" => route
            .assertion_shape
            .as_deref()
            .map(|assertion| {
                format!(
                    "Add or update the output proof{target} so {}.",
                    code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add or update the output proof{target}.")),
        "AddBoundaryAssertion" => route
            .assertion_shape
            .as_deref()
            .map(|assertion| {
                format!(
                    "Add a focused boundary assertion{target}: {}.",
                    code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add a focused boundary assertion{target}.")),
        "StrengthenExistingTest" if rust_target.is_some() => route
            .assertion_shape
            .as_deref()
            .map(|assertion| {
                format!(
                    "Put this check in a new test{target}: {}.",
                    code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add a new focused test{target}.")),
        "StrengthenExistingTest" => route
            .assertion_shape
            .as_deref()
            .map(|assertion| {
                format!(
                    "Strengthen the existing related test{target}: {}.",
                    code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Strengthen the existing related test{target}.")),
        "AddValueAssertion" => route
            .assertion_shape
            .as_deref()
            .map(|assertion| {
                format!(
                    "Add a focused value assertion{target}: {}.",
                    code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add a focused value assertion{target}.")),
        "AddErrorDiscriminator" => route
            .assertion_shape
            .as_deref()
            .map(|assertion| {
                format!(
                    "Add a focused error-path assertion{target}: {}.",
                    code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add a focused error-path assertion{target}.")),
        _ => route
            .assertion_shape
            .as_deref()
            .map(|assertion| format!("Add the focused proof{target}: {}.", code_span(assertion)))
            .or_else(|| {
                route.changed_behavior.as_deref().map(|changed| {
                    format!("Add a focused check{target} for {}.", code_span(changed))
                })
            })
            .unwrap_or_else(|| format!("Add the focused proof{target}.")),
    }
}

fn gap_record_packet_verification(record: &GapRecord, verify_command: &str) -> Vec<String> {
    let mut verification = Vec::new();
    verification.push(verify_command.to_string());
    if let Some(receipt_command) = record.receipt_command.as_deref() {
        verification.push(receipt_command.to_string());
    }
    verification
}

fn gap_record_packet_receipt(record: &GapRecord) -> Vec<String> {
    let mut receipt = Vec::new();
    if let Some(receipt_command) = record.receipt_command.as_deref() {
        receipt.push(format!("Run `{receipt_command}` after verification."));
    }
    if let Some(receipt_path) = record
        .receipt
        .as_ref()
        .and_then(|receipt| receipt.path.as_deref())
    {
        receipt.push(format!(
            "Keep receipt artifact `{receipt_path}` with the review."
        ));
    }
    if receipt.is_empty() {
        receipt.push("No receipt command or path was supplied by the gap record.".to_string());
    }
    receipt
}

pub(crate) fn gap_record_packet_do_not_do(record: &GapRecord) -> Vec<String> {
    let generation_limit = if record.repair_route.as_ref().is_some_and(|route| {
        route_requires_discriminator(route)
            && uses_rust_test_insertion(record, &allowed_edit_surface_for_gap_route(route))
    }) {
        "Do not use RIPR to generate tests or call external model providers. Follow only the bounded action above."
    } else {
        "Do not generate tests or call external providers from this packet."
    };
    let mut guidance = vec![
        "Do not edit production code unless the focused proof exposes a real product defect."
            .to_string(),
        "Do not broaden the change beyond this GapRecord and its repair route.".to_string(),
        "Do not treat static evidence as runtime mutation, coverage, or correctness proof."
            .to_string(),
        generation_limit.to_string(),
    ];
    if record.language_status != "stable" {
        guidance.push("Do not treat preview-language evidence as gate authority.".to_string());
    }
    guidance
}

struct PasteablePacketSections<'a> {
    task: &'a str,
    context: &'a [String],
    repair: &'a [String],
    verification: &'a [String],
    receipt: &'a [String],
    stop_conditions: &'a [String],
    do_not_do: &'a [String],
    authority_boundary: &'a str,
}

fn pasteable_packet_markdown(sections: PasteablePacketSections<'_>) -> String {
    let mut out = String::new();
    out.push_str("## Task\n");
    out.push_str(sections.task);
    out.push_str("\n\n## Context\n");
    push_markdown_bullets(&mut out, sections.context);
    out.push_str("\n## Repair\n");
    push_markdown_bullets(&mut out, sections.repair);
    out.push_str("\n## Verification\n");
    push_markdown_bullets(&mut out, sections.verification);
    out.push_str("\n## Receipt\n");
    push_markdown_bullets(&mut out, sections.receipt);
    out.push_str("\n## Stop Conditions\n");
    push_markdown_bullets(&mut out, sections.stop_conditions);
    out.push_str("\n## Do Not Do\n");
    push_markdown_bullets(&mut out, sections.do_not_do);
    out.push_str("\n## Authority\n");
    out.push_str(sections.authority_boundary);
    out
}

fn push_markdown_bullets(out: &mut String, items: &[String]) {
    if items.is_empty() {
        out.push_str("- None supplied.\n");
        return;
    }
    for item in items {
        out.push_str("- ");
        out.push_str(item);
        out.push('\n');
    }
}

pub(crate) fn task_for(entry: &ClassifiedSeam) -> &'static str {
    // Only reached through the packet queue pre-filter
    // (`repair_packet_queue_visible`); under that filter the authority's
    // fail-closed flip reduces to producer route readiness.
    //
    // The recommended target must also be one the edit cage can route
    // (#4330 cage contract): a test surface, or the seam's own production
    // Rust file confined to its one governed inline `#[cfg(test)]` module
    // (#5210). Any other production file would promise an edit surface the
    // cage refuses, so those seams render as inspection packets, matching
    // the evidence-record and pilot-command gating of the same predicate.
    if is_safe_for_repair_packet(entry) && recommended_test_is_repair_edit_target(entry) {
        TASK_WRITE_TARGETED_TEST
    } else {
        "inspect_static_limitation"
    }
}

fn proof_obligation_json(obligation: &crate::analysis::test_stub::ProofObligation) -> String {
    json!({
        "kind": obligation.kind,
        "function": obligation.function,
        "changed_predicate": obligation.changed_predicate,
        "witness_inputs": obligation.witness_inputs,
        "property_skeleton": obligation.property_skeleton,
        "limits": obligation.limits,
    })
    .to_string()
}

fn push_packet_json(
    out: &mut String,
    entry: &ClassifiedSeam,
    canonical_gap: Option<&CanonicalGapIdentity>,
    causal_projection: Option<&CausalDeltaArtifact>,
    verify: Option<(&str, &Path)>,
    repair_start_gate: crate::output::evidence_record::RepairStartVeto<'_>,
    command_root: Option<&Path>,
) {
    let seam = &entry.seam;
    let evidence = &entry.evidence;
    out.push_str("    {\n");
    out.push_str(&format!("      \"task\": \"{}\",\n", task_for(entry)));
    out.push_str(&format!(
        "      \"seam_id\": \"{}\",\n",
        json_escape(seam.id().as_str())
    ));
    out.push_str(&format!(
        "      \"owner\": \"{}\",\n",
        json_escape(seam.owner())
    ));
    out.push_str(&format!(
        "      \"seam_kind\": \"{}\",\n",
        seam.kind().as_str()
    ));
    out.push_str(&format!(
        "      \"file\": \"{}\",\n",
        json_escape(&display_path(seam.file()))
    ));
    out.push_str(&format!("      \"line\": {},\n", seam.display_line()));
    out.push_str(&format!(
        "      \"changed_expression\": \"{}\",\n",
        json_escape(seam.expression())
    ));
    out.push_str(&format!(
        "      \"current_grip\": \"{}\",\n",
        entry.class.as_str()
    ));
    out.push_str(&format!(
        "      \"headline_eligible\": {},\n",
        entry.class.is_headline_eligible()
    ));

    let recommended = recommended_test_for(entry);
    out.push_str("      \"recommended_test\": {");
    out.push_str(&format!(
        "\"name\": \"{}\", ",
        json_escape(recommended.name.as_str())
    ));
    out.push_str(&format!(
        "\"file\": \"{}\", ",
        json_escape(recommended.file.as_str())
    ));
    // #13203: a producer-owned new-test proposal names its kind so the
    // repair attempt can bind the proposal it follows. Absent for an
    // existing test, which keeps every other packet's bytes unchanged.
    let proposal_kind = match recommended.target_kind {
        RecommendedTestTargetKind::NewInlineTestModule => Some(NewTestKind::InlineUnit),
        RecommendedTestTargetKind::NewIntegrationTest => Some(NewTestKind::Integration),
        RecommendedTestTargetKind::ExistingTest | RecommendedTestTargetKind::Unresolved => None,
    };
    if let Some(kind) = proposal_kind {
        out.push_str(&format!(
            "\"target_kind\": \"{}\", ",
            kind.packet_target_kind()
        ));
    }
    out.push_str(&format!(
        "\"reason\": \"{}\"",
        json_escape(recommended.reason.as_str())
    ));
    out.push_str("},\n");

    // #11551: advisory proof obligation. Computed after `task_for` and the
    // recommended test, and read by neither: it cannot change actionability.
    if let Some(obligation) = crate::analysis::test_stub::proof_obligation_for(seam) {
        out.push_str(&format!(
            "      \"proof_obligation\": {},\n",
            proof_obligation_json(&obligation)
        ));
    }

    // The edit cage this packet's repair will enforce, stated where the work
    // is planned (#4330). `edit_cage_policy_from_packet` consumes the
    // `allowed_edit_surface` field first and falls back to
    // `recommended_test.file`, so both fields are derived from the same
    // `recommended` binding here: the packet cannot promise a different edit
    // surface than the attempt later enforces terminally.
    let actionable = task_for(entry) == TASK_WRITE_TARGETED_TEST;
    let allowed_edit_surface: Vec<&str> = if actionable && recommended.file != "not_applicable" {
        vec![recommended.file.as_str()]
    } else {
        Vec::new()
    };
    out.push_str("      \"allowed_edit_surface\": [");
    for (idx, path) in allowed_edit_surface.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format!("\"{}\"", json_escape(path)));
    }
    out.push_str("],\n");
    // The production file whose behavior changed stays untouched: the repair
    // edits only the focused test surface. Mirrors the gap packets'
    // `forbidden_files` derivation (the anchor file, dropped when it is the
    // allowed target itself).
    let production_file = display_path(seam.file());
    let forbidden_files: Vec<&str> = if allowed_edit_surface
        .first()
        .is_some_and(|allowed| *allowed == production_file)
    {
        Vec::new()
    } else {
        vec![production_file.as_str()]
    };
    out.push_str("      \"forbidden_files\": [");
    for (idx, path) in forbidden_files.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format!("\"{}\"", json_escape(path)));
    }
    out.push_str("],\n");
    out.push_str("      \"must_not_change\": [");
    out.push_str(&format!(
        "\"{}\"",
        json_escape(EDIT_CAGE_PRODUCTION_STATEMENT)
    ));
    if !allowed_edit_surface.is_empty() {
        out.push_str(&format!(
            ", \"{}\"",
            json_escape(&format!(
                "{EDIT_CAGE_TERMINALITY_WARNING} (allowed: {})",
                allowed_edit_surface.join(", ")
            ))
        ));
    }
    if actionable
        && let Some(module) = recommended_inline_test_module(entry, recommended.file.as_str())
    {
        out.push_str(&format!(
            ", \"{}\"",
            json_escape(&inline_test_module_edit_statement(
                recommended.file.as_str(),
                module
            ))
        ));
    }
    out.push_str("],\n");

    // The `cargo test` command for the test this packet asks for, bound to its
    // owning package manifest when this packet is bound to a selected root so
    // a workspace root run selects that package. Only actionable packets name
    // a test at all, and the named test does not exist yet, so the status string
    // travels with the command.
    if task_for(entry) == TASK_WRITE_TARGETED_TEST {
        let command = match command_root {
            Some(root) => crate::app::test_stub::suggested_new_test_run_command(
                root,
                recommended.file.as_str(),
                recommended.name.as_str(),
            ),
            None => format!("cargo test {}", shell_arg(recommended.name.as_str())),
        };
        out.push_str(&format!(
            "      \"suggested_test_command\": \"{}\",\n",
            json_escape(&command)
        ));
        out.push_str(&format!(
            "      \"suggested_test_command_status\": \"{}\",\n",
            SUGGESTED_TEST_COMMAND_STATUS
        ));
    }

    let nearest_strong = nearest_strong_test_to_imitate(seam.kind(), evidence);
    out.push_str("      \"nearest_strong_test_to_imitate\": ");
    if let Some(test) = nearest_strong {
        let reason = imitation_reason(
            "nearest strong related test by ranked evidence",
            test.relation_reason.as_str(),
        );
        push_related_test_reference(out, test, &reason);
    } else {
        out.push_str("null");
    }
    out.push_str(",\n");

    out.push_str("      \"evidence\": {");
    out.push_str(&format!(
        "\"reach\": \"{}\", ",
        evidence.reach.state.as_str()
    ));
    out.push_str(&format!(
        "\"activate\": \"{}\", ",
        evidence.activate.state.as_str()
    ));
    out.push_str(&format!(
        "\"propagate\": \"{}\", ",
        evidence.propagate.state.as_str()
    ));
    out.push_str(&format!(
        "\"observe\": \"{}\", ",
        evidence.observe.state.as_str()
    ));
    out.push_str(&format!(
        "\"discriminate\": \"{}\"",
        crate::output::gap_vocabulary::seam_discriminate_evidence_token(
            entry.class,
            &evidence.discriminate.state,
        )
    ));
    out.push_str("},\n");

    out.push_str("      \"observed_values\": [");
    for (idx, value) in evidence.observed_values.iter().enumerate() {
        out.push_str(&format!("\"{}\"", json_escape(value.value.as_str())));
        if idx + 1 != evidence.observed_values.len() {
            out.push_str(", ");
        }
    }
    out.push_str("],\n");

    let missing = missing_discriminator_records_for(entry);
    let candidate_values = candidate_values_for(entry, &missing);
    out.push_str("      \"missing_discriminators\": [");
    if !missing.is_empty() {
        out.push('\n');
        for (idx, record) in missing.iter().enumerate() {
            let drafted = record
                .drafted_boundary
                .as_ref()
                .map(|drafted| {
                    let arguments = drafted
                        .arguments
                        .iter()
                        .map(|argument| format!("\"{}\"", json_escape(argument)))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let expected = drafted
                        .expected
                        .as_ref()
                        .map(|value| format!(", \"expected\": \"{}\"", json_escape(value)))
                        .unwrap_or_default();
                    format!(", \"drafted_boundary\": {{\"arguments\": [{arguments}]{expected}}}")
                })
                .unwrap_or_default();
            out.push_str(&format!(
                "        {{\"value\": \"{}\", \"reason\": \"{}\"{drafted}}}",
                json_escape(record.value.as_str()),
                json_escape(record.reason.as_str())
            ));
            if idx + 1 != missing.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("      ");
    }
    out.push_str("],\n");

    out.push_str("      \"candidate_values\": [");
    if !candidate_values.is_empty() {
        out.push('\n');
        for (idx, value) in candidate_values.iter().enumerate() {
            out.push_str(&format!(
                "        {{\"value\": \"{}\", \"reason\": \"{}\"}}",
                json_escape(value.value.as_str()),
                json_escape(value.reason.as_str())
            ));
            if idx + 1 != candidate_values.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("      ");
    }
    out.push_str("],\n");

    out.push_str(&format!(
        "      \"missing_oracle_shape\": \"{}\",\n",
        json_escape(&missing_oracle_shape_for(
            seam.kind(),
            seam.expected_sink(),
            crate::analysis::field_write_read(seam),
        ))
    ));

    let assertion_shape_json = if is_safe_for_repair_packet(entry) {
        assertion_guidance_json(&assertion_shape_for_entry(entry))
    } else if matches!(entry.class, SeamGripClass::Opaque) {
        // Opaque seams are intentionally queued as inspection-only packets.
        // Preserve that limitation as typed guidance instead of dropping the
        // assertion state to a legacy null.
        assertion_guidance_json(&assertion_shape_for_entry(entry))
    } else {
        serde_json::Value::Null
    };
    out.push_str("      \"assertion_shape\": ");
    out.push_str(&assertion_shape_json.to_string());
    out.push_str(",\n");

    out.push_str("      \"related_existing_tests\": [");
    if !evidence.related_tests.is_empty() {
        out.push('\n');
        let cap = evidence
            .related_tests
            .len()
            .min(MAX_RELATED_TESTS_PER_PACKET);
        for (idx, grip) in evidence.related_tests.iter().take(cap).enumerate() {
            out.push_str("        {");
            out.push_str(&format!(
                "\"name\": \"{}\", ",
                json_escape(grip.test_name.as_str())
            ));
            out.push_str(&format!(
                "\"file\": \"{}\", ",
                json_escape(&display_path(&grip.file))
            ));
            out.push_str(&format!("\"line\": {}, ", grip.line));
            out.push_str(&format!(
                "\"oracle_kind\": \"{}\", ",
                grip.oracle_kind.as_str()
            ));
            out.push_str(&format!(
                "\"oracle_strength\": \"{}\", ",
                grip.oracle_strength.as_str()
            ));
            // #2674: emit a strengthening recipe so consumers know how to
            // upgrade a weak oracle. The recipe mirrors missing_oracle_shape_for.
            let recipe =
                oracle_strength_recipe(grip.oracle_kind.as_str(), grip.oracle_strength.as_str());
            out.push_str(&format!(
                "\"oracle_strength_recipe\": \"{}\", ",
                json_escape(&recipe)
            ));
            out.push_str(&format!(
                "\"evidence_summary\": \"{}\", ",
                json_escape(grip.evidence_summary.as_str())
            ));
            out.push_str(&format!(
                "\"relation_reason\": \"{}\", ",
                grip.relation_reason.as_str()
            ));
            out.push_str(&format!(
                "\"relation_confidence\": \"{}\"",
                grip.relation_confidence.as_str()
            ));
            out.push('}');
            if idx + 1 != cap {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("      ");
    }
    out.push_str("],\n");

    let patterns_to_imitate = patterns_to_imitate_for(evidence);
    out.push_str("      \"patterns_to_imitate\": [");
    if !patterns_to_imitate.is_empty() {
        out.push('\n');
        for (idx, pattern) in patterns_to_imitate.iter().enumerate() {
            out.push_str("        ");
            push_related_test_reference(out, pattern.test, pattern.reason.as_str());
            if idx + 1 != patterns_to_imitate.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("      ");
    }
    out.push_str("],\n");

    let patterns_to_avoid = patterns_to_avoid_for(entry);
    out.push_str("      \"patterns_to_avoid\": [");
    if !patterns_to_avoid.is_empty() {
        out.push('\n');
        for (idx, pattern) in patterns_to_avoid.iter().enumerate() {
            out.push_str(&format!(
                "        {{\"pattern\": \"{}\", \"reason\": \"{}\"}}",
                json_escape(pattern.pattern.as_str()),
                json_escape(pattern.reason.as_str())
            ));
            if idx + 1 != patterns_to_avoid.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("      ");
    }
    out.push_str("],\n");

    let suggested =
        if is_safe_for_repair_packet(entry) && assertion_shape_for_entry(entry).is_concrete() {
            suggested_assertions_for(
                seam.kind(),
                seam.owner(),
                seam.owner_call(),
                Some(seam.required_discriminator()),
                evidence,
                crate::analysis::field_write_read(seam),
                seam.expression(),
            )
        } else {
            Vec::new()
        };
    out.push_str("      \"suggested_assertions\": [");
    for (idx, suggestion) in suggested.iter().enumerate() {
        out.push_str(&format!("\"{}\"", json_escape(suggestion)));
        if idx + 1 != suggested.len() {
            out.push_str(", ");
        }
    }
    out.push_str("],\n");
    out.push_str(&format!(
        "      \"confidence\": \"{}\",\n",
        packet_confidence_for(entry)
    ));
    if let Some(projection) = causal_projection
        && let Some(delta) = projection.delta_for(canonical_gap.map(|gap| gap.id.as_str()))
    {
        let mut object = serde_json::Map::new();
        crate::app::causal_projection::insert_canonical_delta_fields(&mut object, delta);
        for (key, value) in object {
            out.push_str(&format!("      \"{}\": {},\n", key, value));
        }
    }
    // #4379: the embedded record verifies only the snapshot family this
    // document actually binds to. Portable and standalone documents write the
    // workflow family in their `next` block, so their records verify that
    // family — not the editor pilot family, whose snapshots nothing here
    // produces. Prepared documents name no independent verify route (their
    // after phase verifies the attempt's retained before snapshot), so their
    // records keep every verify projection null: an orchestrator following the
    // typed spec can never verify against a snapshot another attempt can
    // overwrite.
    let evidence_record = evidence_record_json_value(
        &evidence_record_with_bound_verify_command(
            entry,
            canonical_gap,
            verify.map(|(command, _)| command),
            verify.map_or(
                Path::new(crate::agent::command_specs::PORTABLE_ROOT),
                |(_, root)| root,
            ),
        )
        .with_repair_start_gate(entry, repair_start_gate),
    );
    out.push_str("      \"evidence_record\": ");
    out.push_str(&evidence_record.to_string());
    out.push_str(",\n");
    out.push_str(&format!(
        "      \"runtime_confirmation\": \"{}\",\n",
        json_escape(RUNTIME_CONFIRMATION_NOTE)
    ));
    out.push_str(&format!(
        "      \"static_evidence_boundary\": \"{}\"\n",
        json_escape(STATIC_EVIDENCE_BOUNDARY)
    ));
    out.push_str("    }");
}

/// A flat (value, reason) record carried in the packet's
/// `missing_discriminators` array. Mirrors the field shape of
/// `MissingDiscriminatorFact` but excludes `flow_sink` because the
/// packet already carries the sink class via `missing_oracle_shape`.
pub(crate) struct MissingRecord {
    pub(crate) value: String,
    pub(crate) reason: String,
    /// The concrete drafted boundary call behind this fact, when the
    /// static model pinned the equality-boundary input (`assertion_shape`
    /// carries the rendered draft; this carries the typed parts).
    pub(crate) drafted_boundary: Option<crate::domain::DraftedBoundaryAssertion>,
}

pub(crate) struct CandidateValue {
    pub(crate) value: String,
    pub(crate) reason: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RecommendedTestTargetKind {
    ExistingTest,
    NewInlineTestModule,
    NewIntegrationTest,
    Unresolved,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RecommendedTestSource {
    RelatedTestEvidence,
    InferredSourceModuleTests,
    InferredIntegrationTests,
    Unresolved,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RecommendedTest {
    pub(crate) name: String,
    pub(crate) file: String,
    pub(crate) target_kind: RecommendedTestTargetKind,
    pub(crate) symbol_id: Option<String>,
    pub(crate) source: RecommendedTestSource,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NavigationOnlyExternalTarget {
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) test_name: String,
    pub(crate) language: String,
    pub(crate) oracle_kind: String,
    pub(crate) oracle_strength: String,
    pub(crate) evidence_summary: String,
    pub(crate) relation_reason: String,
    pub(crate) relation_confidence: String,
    pub(crate) authority_boundary: &'static str,
    pub(crate) repair_packet_ready: bool,
    pub(crate) reason: String,
    pub(crate) limitation_route: &'static str,
}

pub(crate) struct AssertionShape {
    guidance: AssertionGuidanceView,
}

impl AssertionShape {
    pub(crate) fn from_guidance(guidance: AssertionGuidance) -> Self {
        Self {
            guidance: guidance.view(),
        }
    }

    pub(crate) fn state(&self) -> AssertionState {
        self.guidance.state()
    }

    pub(crate) fn kind(&self) -> Option<AssertionKind> {
        self.guidance.kind()
    }

    pub(crate) fn example(&self) -> Option<&str> {
        self.guidance.example()
    }

    pub(crate) fn is_concrete(&self) -> bool {
        self.state() == AssertionState::Concrete
    }

    pub(crate) fn guidance(&self) -> &AssertionGuidanceView {
        &self.guidance
    }

    pub(crate) fn human_summary(&self) -> String {
        let guidance = self.guidance();
        match guidance.state() {
            AssertionState::Concrete => guidance
                .example()
                .map(ToString::to_string)
                .unwrap_or_else(|| "concrete assertion unavailable".to_string()),
            AssertionState::RequiresObserverSetup => format!(
                "requires observer setup ({})",
                guidance
                    .observer_kind()
                    .map(ObserverKind::as_str)
                    .unwrap_or("observer")
            ),
            state => format!(
                "{} ({})",
                state.as_str(),
                guidance
                    .reason()
                    .map(GuidanceReason::as_str)
                    .unwrap_or("unspecified")
            ),
        }
    }
}

struct ImitationPattern<'a> {
    test: &'a crate::analysis::test_grip_evidence::RelatedTestGrip,
    reason: String,
}

struct AvoidPattern {
    pattern: String,
    reason: String,
}

pub(crate) fn recommended_test_for(entry: &ClassifiedSeam) -> RecommendedTest {
    let owner_short = owner_short(entry.seam.owner());
    let name = format!(
        "{}_{}",
        snake_case_token(owner_short),
        crate::analysis::test_stub::name_suffix(entry.seam.kind())
    );
    if cross_language_test_target_unresolved(entry) {
        return RecommendedTest {
            name: "not_applicable".to_string(),
            file: "not_applicable".to_string(),
            target_kind: RecommendedTestTargetKind::Unresolved,
            symbol_id: None,
            source: RecommendedTestSource::Unresolved,
            reason: format!(
                "cross-language target is unresolved; route to `{}` before suggesting a test target",
                CROSS_LANGUAGE_TARGET_UNRESOLVED_REPAIR_ROUTE
            ),
        };
    }

    // Gated on the cross-language target guard above plus the authority's
    // producer route readiness — the historical contract of this
    // recommendation, which evidence-record and review-comment surfaces
    // rely on without the packet queue pre-filter. Do not tighten this to
    // the full `is_safe_for_repair_packet` flip without migrating those
    // callers.
    let readiness = repair_packet_eligibility(entry).readiness;
    if !readiness.is_repair_ready() {
        return not_applicable_recommended_test(
            "producer-owned route readiness is not eligible for a repair target",
        );
    }
    // #12711: the new test for a pushed collection checks its full contents,
    // so its suggested name does not call it an observer.
    let name = if readiness.proposes_collection_contents_check(entry.class) {
        crate::analysis::repair_route::collection_contents_test_name(owner_short)
    } else {
        name
    };
    let selected_target = match &readiness.target_selection {
        RepairTargetSelection::Existing(selected_target) => selected_target,
        RepairTargetSelection::Proposed(proposal) => {
            let selected =
                crate::analysis::new_test_target::SelectedProposal::from_proposal(proposal);
            let file = selected.file;
            return RecommendedTest {
                name: uniquify_recommended_test_name(&name, entry, &file),
                file,
                target_kind: match selected.kind {
                    NewTestKind::InlineUnit => RecommendedTestTargetKind::NewInlineTestModule,
                    NewTestKind::Integration => RecommendedTestTargetKind::NewIntegrationTest,
                },
                symbol_id: None,
                source: match selected.kind {
                    NewTestKind::InlineUnit => RecommendedTestSource::InferredSourceModuleTests,
                    NewTestKind::Integration => RecommendedTestSource::InferredIntegrationTests,
                },
                reason: "use the producer-owned new-test target proposal".to_string(),
            };
        }
        RepairTargetSelection::Missing => {
            return not_applicable_recommended_test(
                "producer-owned route readiness has no existing or proposed repair target",
            );
        }
    };
    let Some(test) = entry.evidence.related_tests.iter().find(|test| {
        test.test_target
            .as_ref()
            .is_some_and(|target| target.symbol_id() == selected_target.symbol_id())
    }) else {
        return not_applicable_recommended_test(
            "producer-owned target identity has no matching related-test record",
        );
    };
    let file = display_path(&test.file);
    RecommendedTest {
        name: uniquify_recommended_test_name(&name, entry, &file),
        file,
        target_kind: RecommendedTestTargetKind::ExistingTest,
        symbol_id: Some(selected_target.symbol_id().0.clone()),
        source: RecommendedTestSource::RelatedTestEvidence,
        reason: "place the new targeted test next to the producer-owned related test".to_string(),
    }
}

/// Avoid suggesting a new test name that already exists in the target file
/// (#4217 F15-9). Pilot and packet surfaces reuse this recommendation.
fn uniquify_recommended_test_name(base: &str, entry: &ClassifiedSeam, target_file: &str) -> String {
    let taken = recommended_test_taken_names(entry, target_file);
    if !taken.contains(base) {
        return base.to_string();
    }
    (2..)
        .map(|suffix| format!("{base}_{suffix}"))
        .find(|candidate| !taken.contains(candidate.as_str()))
        .unwrap_or_else(|| format!("{base}_2"))
}

fn recommended_test_taken_names(
    entry: &ClassifiedSeam,
    target_file: &str,
) -> std::collections::BTreeSet<String> {
    let mut taken = BTreeSet::new();
    if let Some(names) = entry
        .evidence
        .repair_target_spelled_function_names
        .iter()
        .find(|(path, _)| display_path(path) == target_file)
        .map(|(_, names)| names)
    {
        taken.extend(names.iter().cloned());
    }
    for test in entry
        .evidence
        .related_tests
        .iter()
        .filter(|test| display_path(&test.file) == target_file)
    {
        taken.insert(test.test_name.clone());
    }
    taken
}

/// Whether `ripr agent repair` can route its edit to the target that
/// [`recommended_test_for`] names: a test surface, or the seam's own
/// production Rust file whose one governed inline `#[cfg(test)]` module the
/// InlineUnit producer admitted (#5210). Every surface that offers a repair
/// start or states an allowed edit surface asks this one predicate; the edit
/// cage re-captures the module at the before phase and enforces it at the
/// after phase, so this projection can only under-offer, never widen.
pub(crate) fn recommended_test_is_repair_edit_target(entry: &ClassifiedSeam) -> bool {
    let recommended = recommended_test_for(entry);
    crate::analysis::is_test_surface_path(&recommended.file)
        || recommended_test_is_declared_test_target(entry, &recommended)
        || recommended_inline_test_module(entry, &recommended.file).is_some()
}

/// Whether the recommended test is an existing test in a `[[test]]` target
/// entry the package manifest declares outside the test layouts (#15910).
/// The producer read the manifest and recorded the answer on the related
/// test (`TestKind::DeclaredIntegration`); this projection only reads it, and
/// the edit cage asks the manifest again before it admits the file
/// (`edit_cage_policy_from_packet_in`).
/// The recommended test file when it is a manifest-declared test target
/// ([`recommended_test_is_declared_test_target`]).
pub(crate) fn declared_test_target_file(entry: &ClassifiedSeam) -> Option<String> {
    let recommended = recommended_test_for(entry);
    recommended_test_is_declared_test_target(entry, &recommended).then_some(recommended.file)
}

fn recommended_test_is_declared_test_target(
    entry: &ClassifiedSeam,
    recommended: &RecommendedTest,
) -> bool {
    let Some(symbol_id) = recommended.symbol_id.as_deref() else {
        return false;
    };
    recommended.target_kind == RecommendedTestTargetKind::ExistingTest
        && entry.evidence.related_tests.iter().any(|test| {
            test.test_target.as_ref().is_some_and(|target| {
                target.symbol_id().0 == symbol_id
                    && target.test_kind()
                        == crate::analysis::test_grip_evidence::TestKind::DeclaredIntegration
                    && display_path(target.file()) == recommended.file
            })
        })
}

/// Whether the packet's recommended test file is exactly `proposed_file`. A
/// producer-owned proposal starts only when the attempt's edit cage lands on
/// the file the proposal named, not on some other related test (#13203 A0).
pub(crate) fn recommended_test_is_the_proposed_file(
    entry: &ClassifiedSeam,
    proposed_file: &Path,
) -> bool {
    recommended_test_for(entry).file == display_path(proposed_file)
}

/// The governed inline test module's name when `recommended_file` is the
/// seam's own production Rust file and the InlineUnit producer admitted that
/// file's one inline cfg-test module; `None` for a test surface or any other
/// production file.
pub(crate) fn recommended_inline_test_module<'a>(
    entry: &'a ClassifiedSeam,
    recommended_file: &str,
) -> Option<&'a str> {
    if recommended_file == "not_applicable"
        || crate::analysis::is_test_surface_path(recommended_file)
        || display_path(entry.seam.file()) != recommended_file
    {
        return None;
    }
    let region = entry
        .evidence
        .new_test_target
        .as_ref()?
        .owner_inline_region
        .as_ref()?;
    (display_path(&region.file) == recommended_file).then_some(region.module_name.as_str())
}

fn not_applicable_recommended_test(reason: &str) -> RecommendedTest {
    RecommendedTest {
        name: "not_applicable".to_string(),
        file: "not_applicable".to_string(),
        target_kind: RecommendedTestTargetKind::Unresolved,
        symbol_id: None,
        source: RecommendedTestSource::Unresolved,
        reason: reason.to_string(),
    }
}

pub(crate) fn navigation_only_external_target_for(
    entry: &ClassifiedSeam,
) -> Option<NavigationOnlyExternalTarget> {
    if !cross_language_test_target_unresolved(entry) {
        return None;
    }
    let test = entry
        .evidence
        .related_tests
        .iter()
        .find(|test| explicit_external_observer_target(test))?;
    let language = external_language_for_related_test(test)?;
    Some(NavigationOnlyExternalTarget {
        file: display_path(&test.file),
        line: test.line,
        test_name: test.test_name.clone(),
        language: language.to_string(),
        oracle_kind: test.oracle_kind.as_str().to_string(),
        oracle_strength: test.oracle_strength.as_str().to_string(),
        evidence_summary: test.evidence_summary.clone(),
        relation_reason: test.relation_reason.as_str().to_string(),
        relation_confidence: test.relation_confidence.as_str().to_string(),
        authority_boundary: "navigation_only_external_observer_context",
        repair_packet_ready: false,
        reason: format!(
            "external {language} observer target is visible, but binding/FFI repair placement is unresolved"
        ),
        limitation_route: CROSS_LANGUAGE_TARGET_UNRESOLVED_REPAIR_ROUTE,
    })
}

pub(crate) fn navigation_only_external_target_json(
    target: &NavigationOnlyExternalTarget,
) -> serde_json::Value {
    json!({
        "file": target.file.as_str(),
        "line": target.line,
        "test_name": target.test_name.as_str(),
        "language": target.language.as_str(),
        "oracle_kind": target.oracle_kind.as_str(),
        "oracle_strength": target.oracle_strength.as_str(),
        "evidence_summary": target.evidence_summary.as_str(),
        "relation_reason": target.relation_reason.as_str(),
        "relation_confidence": target.relation_confidence.as_str(),
        "authority_boundary": target.authority_boundary,
        "repair_packet_ready": target.repair_packet_ready,
        "reason": target.reason.as_str(),
        "limitation_route": target.limitation_route,
    })
}

fn explicit_external_observer_target(test: &RelatedTestGrip) -> bool {
    let Some(_language) = external_language_for_related_test(test) else {
        return false;
    };
    let summary = test.evidence_summary.to_ascii_lowercase();
    let explicit_bridge_hint = summary.contains("configured")
        || summary.contains("bridge")
        || summary.contains("binding")
        || summary.contains("ffi");
    explicit_bridge_hint
        && matches!(
            test.relation_reason,
            crate::analysis::test_grip_evidence::RelationReason::DirectOwnerCall
                | crate::analysis::test_grip_evidence::RelationReason::HelperOwnerCall
        )
        && matches!(
            test.relation_confidence,
            crate::analysis::test_grip_evidence::RelationConfidence::High
        )
        && matches!(test.oracle_strength, crate::domain::OracleStrength::Strong)
}

/// Published label for a related test written in an external language.
///
/// Consumes the routed TypeScript/JavaScript extension authority from
/// `analysis::language::router`, the same owner the repair route's fail-closed
/// cross-language gate reads, so a `.mts`/`.cts` observer is labeled
/// `typescript` here and blocks the packet in `analysis::repair_route` for the
/// same reason.
fn external_language_for_related_test(test: &RelatedTestGrip) -> Option<&'static str> {
    let extension = test
        .file
        .extension()
        .and_then(|extension| extension.to_str())?;
    // #4116: the TS/JS family consumes the shared extension authority, so
    // .mts/.cts label typescript and .mjs/.cjs label javascript instead of
    // falling through to unlabeled.
    match crate::analysis::ts_js_source_kind(&extension.to_ascii_lowercase()) {
        Some(crate::analysis::TsJsSourceKind::TypeScript) => Some("typescript"),
        Some(crate::analysis::TsJsSourceKind::JavaScript) => Some("javascript"),
        None => match extension.to_ascii_lowercase().as_str() {
            "py" => Some("python"),
            "rb" => Some("ruby"),
            "java" => Some("java"),
            _ => None,
        },
    }
}

fn owner_short(owner: &str) -> &str {
    owner.rsplit("::").next().unwrap_or(owner)
}

#[cfg(test)]
fn inferred_test_target(
    file: &std::path::Path,
    owner_short: &str,
) -> (String, RecommendedTestTargetKind, RecommendedTestSource) {
    if let Some(module_tests) = existing_source_module_test_file(file) {
        return (
            module_tests,
            RecommendedTestTargetKind::NewInlineTestModule,
            RecommendedTestSource::InferredSourceModuleTests,
        );
    }
    let stem = file
        .file_stem()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .unwrap_or(owner_short);
    (
        format!("tests/{}_tests.rs", snake_case_token(stem)),
        RecommendedTestTargetKind::NewIntegrationTest,
        RecommendedTestSource::InferredIntegrationTests,
    )
}

#[cfg(test)]
fn inferred_test_file(file: &std::path::Path, owner_short: &str) -> String {
    inferred_test_target(file, owner_short).0
}

#[cfg(test)]
fn existing_source_module_test_file(file: &std::path::Path) -> Option<String> {
    if file.extension().and_then(|value| value.to_str()) != Some("rs") {
        return None;
    }
    let stem = file.file_stem()?.to_str()?;
    if matches!(stem, "lib" | "main" | "mod") {
        return None;
    }
    let parent = file.parent()?;
    for candidate in [parent.join(stem).join("tests.rs"), parent.join("tests.rs")] {
        if path_resolves_to_existing_file(&candidate) {
            return Some(display_path(&candidate));
        }
    }
    let mut ancestor = parent.parent();
    while let Some(module_dir) = ancestor {
        if module_dir.file_name().and_then(|value| value.to_str()) == Some("src") {
            break;
        }
        let candidate = module_dir.join("tests.rs");
        if path_resolves_to_existing_file(&candidate) {
            return Some(display_path(&candidate));
        }
        ancestor = module_dir.parent();
    }
    None
}

#[cfg(test)]
fn path_resolves_to_existing_file(path: &std::path::Path) -> bool {
    path.is_file()
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .map(|workspace_root| workspace_root.join(path).is_file())
            .unwrap_or(false)
}

fn snake_case_token(raw: &str) -> String {
    let mut out = String::new();
    let mut previous_was_sep = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            previous_was_sep = false;
        } else if !previous_was_sep && !out.is_empty() {
            out.push('_');
            previous_was_sep = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        "targeted".to_string()
    } else {
        out
    }
}

pub(crate) fn nearest_strong_test_to_imitate(
    seam_kind: SeamKind,
    evidence: &TestGripEvidence,
) -> Option<&crate::analysis::test_grip_evidence::RelatedTestGrip> {
    first_strong_test_to_imitate(seam_kind, evidence.related_tests.iter().map(AsRef::as_ref))
}

/// Whether the test named to imitate was only matched by a shared name, file
/// or assertion word, not seen calling the changed function (#21103). Such a
/// test shows how the project writes an assertion; it says nothing about the
/// changed code. A test that reaches the function through a wrapper, a trait
/// object or a renamed re-export reads the same here, so the surfaces that
/// name it ask the reader to check rather than call it unrelated.
pub(crate) fn imitate_form_only(relation_reason: &str) -> bool {
    use crate::analysis::test_grip_evidence::RelationReason;
    ![
        RelationReason::DirectOwnerCall,
        RelationReason::HelperOwnerCall,
        RelationReason::ReExportChainFollowed,
    ]
    .iter()
    .any(|called| called.as_str() == relation_reason)
}

/// The words every surface uses beside a test that [`imitate_form_only`] picks.
pub(crate) const IMITATE_FORM_ONLY_NOTE: &str = "ripr did not see it call the changed function; check that it does before copying more than the form of its assertion";

fn imitation_reason(base: &str, relation_reason: &str) -> String {
    if imitate_form_only(relation_reason) {
        format!("{base}; {IMITATE_FORM_ONLY_NOTE}")
    } else {
        base.to_string()
    }
}

pub(super) fn first_strong_test_to_imitate<'a>(
    seam_kind: SeamKind,
    mut tests: impl Iterator<Item = &'a crate::analysis::test_grip_evidence::RelatedTestGrip>,
) -> Option<&'a crate::analysis::test_grip_evidence::RelatedTestGrip> {
    tests.find(|test| {
        test.oracle_strength == crate::domain::OracleStrength::Strong
            && crate::analysis::test_grip_evidence::oracle_kind_matches_seam_kind(
                seam_kind,
                &test.oracle_kind,
            )
    })
}

fn push_related_test_reference(
    out: &mut String,
    test: &crate::analysis::test_grip_evidence::RelatedTestGrip,
    reason: &str,
) {
    out.push('{');
    out.push_str(&format!(
        "\"name\": \"{}\", ",
        json_escape(test.test_name.as_str())
    ));
    out.push_str(&format!(
        "\"file\": \"{}\", ",
        json_escape(&display_path(&test.file))
    ));
    out.push_str(&format!("\"line\": {}, ", test.line));
    out.push_str(&format!(
        "\"oracle_kind\": \"{}\", ",
        test.oracle_kind.as_str()
    ));
    out.push_str(&format!(
        "\"oracle_strength\": \"{}\", ",
        test.oracle_strength.as_str()
    ));
    out.push_str(&format!(
        "\"relation_reason\": \"{}\", ",
        test.relation_reason.as_str()
    ));
    out.push_str(&format!(
        "\"relation_confidence\": \"{}\", ",
        test.relation_confidence.as_str()
    ));
    out.push_str(&format!("\"reason\": \"{}\"", json_escape(reason)));
    out.push('}');
}

pub(crate) fn candidate_values_for(
    entry: &ClassifiedSeam,
    missing: &[MissingRecord],
) -> Vec<CandidateValue> {
    // #2673: Previously this function ignored the entry entirely and cloned
    // missing_discriminators verbatim — candidate_values was always identical
    // to missing_discriminators, carrying no additional information.
    //
    // Now: merge the missing-discriminator records with observed activation
    // values from the test grip evidence. The observed values are the concrete
    // inputs tests already use; the candidate values tell the consumer which
    // input variants to try next.
    let mut values: Vec<CandidateValue> = missing
        .iter()
        .map(|record| CandidateValue {
            value: record.value.clone(),
            reason: record.reason.clone(),
        })
        .collect();
    for fact in &entry.evidence.observed_values {
        // Only add observed values that aren't already a candidate
        if !values.iter().any(|v| v.value == fact.value) {
            values.push(CandidateValue {
                value: fact.value.clone(),
                reason: format!(
                    "observed {} value from existing tests",
                    fact.context.as_str()
                ),
            });
        }
    }
    values
}

pub(crate) fn assertion_shape_for_entry(entry: &ClassifiedSeam) -> AssertionShape {
    let guidance = if matches!(entry.class, SeamGripClass::Opaque) {
        AssertionGuidance::Unresolved {
            reason: GuidanceReason::StaticLimitationBlocksDerivation,
            recovery: GuidanceRecovery::NoRecoveryAvailable,
        }
    } else {
        assertion_guidance_for(
            entry.seam.kind(),
            entry.seam.owner(),
            entry.seam.owner_call(),
            Some(entry.seam.required_discriminator()),
            &entry.evidence,
            crate::analysis::field_write_read(&entry.seam),
            entry.seam.expression(),
        )
    };
    assertion_shape_from_guidance(guidance)
}

fn assertion_shape_from_guidance(guidance: AssertionGuidance) -> AssertionShape {
    AssertionShape::from_guidance(guidance)
}

/// The drafted boundary call the seam evidence carries, when its static
/// model pinned the equality-boundary input.
fn drafted_boundary_from_evidence(
    evidence: &TestGripEvidence,
) -> Option<&crate::domain::DraftedBoundaryAssertion> {
    evidence
        .missing_discriminators
        .iter()
        .find_map(|fact| fact.drafted_boundary.as_ref())
}

fn assertion_guidance_for(
    kind: SeamKind,
    owner: &str,
    owner_call: &OwnerCallShape,
    required: Option<&RequiredDiscriminator>,
    evidence: &TestGripEvidence,
    field_write: Option<crate::analysis::FieldWriteRead>,
    expression: &str,
) -> AssertionGuidance {
    let assertion_kind = assertion_kind_for(kind);
    let observer_required = match kind {
        SeamKind::SideEffect => Some(ObserverKind::SideEffectSink),
        SeamKind::CallPresence => Some(ObserverKind::CallSite),
        _ => None,
    };
    let derived_example = suggested_assertions_for(
        kind,
        owner,
        owner_call,
        required,
        evidence,
        field_write,
        expression,
    )
    .into_iter()
    .find(|suggestion| {
        let trimmed = suggestion.trim_start();
        !trimmed.starts_with("//") && trimmed.contains("assert")
    });
    let basis = if drafted_boundary_from_evidence(evidence).is_some() {
        Some(AssertionBasis::DraftedStaticFold)
    } else if assertion_template_uses_required_discriminator(kind, required)
        || (matches!(kind, SeamKind::MatchArm)
            && match_arm_input_hint(required, evidence).is_some())
        || (matches!(kind, SeamKind::FieldConstruction)
            && field_write.is_some()
            && matches!(
                required,
                Some(RequiredDiscriminator::FieldValue { field }) if !field.trim().is_empty()
            ))
    {
        Some(AssertionBasis::SeamRequiredDiscriminator)
    } else if required.is_none() && !evidence.observed_values.is_empty() {
        Some(AssertionBasis::ObservedValueFact)
    } else {
        None
    };

    // #7391: a payload identity that cannot be spelled as a `matches!`
    // pattern (`format!(...)` and other call payloads) blocks example
    // derivation at a named static limitation. State that limitation
    // instead of letting the template-less seam fall through to a generic
    // "no discriminator" absence that misdescribes the evidence.
    if matches!(kind, SeamKind::ErrorVariant) && !error_variant_example_spellable(required) {
        return AssertionGuidance::Unresolved {
            reason: GuidanceReason::StaticLimitationBlocksDerivation,
            recovery: GuidanceRecovery::InspectFixSite,
        };
    }

    match AssertionGuidance::from_seam_facts(SeamAssertionFacts {
        derived_example: derived_example.as_deref(),
        kind: assertion_kind,
        basis,
        observer_required,
        verification_only: false,
        fix_site_only: false,
        stale: false,
    }) {
        Ok(guidance) => guidance,
        Err(_) => AssertionGuidance::Unresolved {
            reason: GuidanceReason::ProducerFactAbsent,
            recovery: GuidanceRecovery::InspectFixSite,
        },
    }
}

/// Whether the seam's error-variant identity yields an example spellable
/// as a `matches!` pattern. An empty variant keeps the historical generic
/// template; a non-empty identity that `error_variant_payload_pattern`
/// rejects is the #7391 non-spellable payload case.
fn error_variant_example_spellable(required: Option<&RequiredDiscriminator>) -> bool {
    match required {
        Some(RequiredDiscriminator::ErrorVariant { variant }) if !variant.trim().is_empty() => {
            error_variant_payload_pattern(variant.trim()).is_some()
        }
        _ => true,
    }
}

fn assertion_template_uses_required_discriminator(
    kind: SeamKind,
    required: Option<&RequiredDiscriminator>,
) -> bool {
    match (kind, required) {
        (
            SeamKind::PredicateBoundary,
            Some(RequiredDiscriminator::BoundaryValue { description }),
        ) => !description.trim().is_empty(),
        (SeamKind::ErrorVariant, Some(RequiredDiscriminator::ErrorVariant { variant })) => {
            !variant.trim().is_empty() && error_variant_example_spellable(required)
        }
        _ => false,
    }
}

/// The changed arm's pattern, for a match-arm template that names which arm
/// the drafted call must select, only when the producer started a repair for
/// this arm (its missing-discriminator fact carries the match-arm start
/// reason). An arm no related test runs is not a started repair: its route
/// withholds, so the packet must not present a concrete template, nor the
/// verification signal that rides on one. The arm text is the seam's
/// normalized head (`pattern =>`); only its final `=>` is the separator, so
/// a string pattern holding `=>` (`"a=>b" =>`) stays whole. A head without
/// the trailing separator, a guard, a wildcard, or text that would end the
/// template's comment early names no selectable input, so it yields `None`.
fn match_arm_input_hint(
    required: Option<&RequiredDiscriminator>,
    evidence: &TestGripEvidence,
) -> Option<String> {
    let Some(RequiredDiscriminator::MatchArmTaken { arm }) = required else {
        return None;
    };
    if !evidence
        .missing_discriminators
        .iter()
        .any(|fact| fact.reason == MATCH_ARM_START_REASON)
    {
        return None;
    }
    let pattern = arm.trim().strip_suffix("=>")?.trim();
    let unreadable = pattern.is_empty()
        || pattern == "_"
        || pattern.contains(['\n', '`'])
        || pattern.contains("/*")
        || pattern.contains("*/")
        || pattern.split_whitespace().any(|word| word == "if");
    (!unreadable).then(|| pattern.to_string())
}

fn assertion_kind_for(kind: SeamKind) -> AssertionKind {
    match kind {
        SeamKind::PredicateBoundary => AssertionKind::ExactReturnValue,
        SeamKind::ErrorVariant => AssertionKind::ExactErrorVariant,
        SeamKind::ReturnValue => AssertionKind::ExactReturnValue,
        SeamKind::FieldConstruction => AssertionKind::FieldEquality,
        SeamKind::SideEffect => AssertionKind::SideEffectObserver,
        SeamKind::MatchArm => AssertionKind::MatchResult,
        SeamKind::CallPresence => AssertionKind::CallExpectation,
    }
}

pub(crate) fn assertion_guidance_json(shape: &AssertionShape) -> serde_json::Value {
    let guidance = shape.guidance();
    let mut value = json!({
        "state": guidance.state().as_str(),
        "example": guidance.example(),
        "kind": guidance.kind().map(AssertionKind::as_str),
        "basis": guidance.basis().map(AssertionBasis::as_str),
        "observer_kind": guidance.observer_kind().map(ObserverKind::as_str),
        "reason": guidance.reason().map(GuidanceReason::as_str),
        "recovery": guidance.recovery().map(GuidanceRecovery::as_str),
    });
    // #20774: the literal is what the code returns today. Say so beside it, so
    // a consumer does not have to know what `drafted_static_fold` means. An
    // example that still holds a placeholder names no value to doubt.
    if guidance.basis() == Some(AssertionBasis::DraftedStaticFold)
        && guidance
            .example()
            .is_some_and(|example| !super::placeholder_assertion::has_placeholders(example))
    {
        value["note"] = json!(super::placeholder_assertion::DRAFTED_ASSERTION_NOTE);
    }
    value
}

fn patterns_to_imitate_for(evidence: &TestGripEvidence) -> Vec<ImitationPattern<'_>> {
    evidence
        .related_tests
        .iter()
        .filter(|test| {
            matches!(
                test.oracle_strength,
                crate::domain::OracleStrength::Strong | crate::domain::OracleStrength::Medium
            )
        })
        .take(3)
        .map(|test| ImitationPattern {
            test,
            reason: imitation_reason(
                &format!(
                    "{} {} oracle with {} relation",
                    test.oracle_strength.as_str(),
                    test.oracle_kind.as_str(),
                    test.relation_confidence.as_str()
                ),
                test.relation_reason.as_str(),
            ),
        })
        .collect()
}

fn patterns_to_avoid_for(entry: &ClassifiedSeam) -> Vec<AvoidPattern> {
    let mut out: Vec<AvoidPattern> = entry
        .evidence
        .related_tests
        .iter()
        .filter(|test| {
            matches!(
                test.oracle_strength,
                crate::domain::OracleStrength::Weak
                    | crate::domain::OracleStrength::Smoke
                    | crate::domain::OracleStrength::None
                    | crate::domain::OracleStrength::Unknown
            )
        })
        .take(3)
        .map(|test| AvoidPattern {
            pattern: format!(
                "{} in {}",
                test.oracle_kind.as_str(),
                test.test_name.as_str()
            ),
            reason: "this related test reaches nearby behavior but lacks an exact discriminator"
                .to_string(),
        })
        .collect();
    if !entry.evidence.missing_discriminators.is_empty() {
        out.push(AvoidPattern {
            pattern: "adding another test with only already-observed values".to_string(),
            reason: "candidate values should include the missing discriminator".to_string(),
        });
    }
    if matches!(entry.seam.kind(), SeamKind::ErrorVariant) {
        out.push(AvoidPattern {
            pattern: "treating any Err(_) / is_err() / expect_err() as sufficient".to_string(),
            reason: "this route only improves evidence when the test matches the exact error variant or payload named by the seam"
                .to_string(),
        });
    }
    if out.is_empty() && matches!(entry.class, SeamGripClass::Ungripped) {
        out.push(AvoidPattern {
            pattern: "copying a smoke-only test shape".to_string(),
            reason: "ungripped seams need a meaningful observer, not just execution".to_string(),
        });
    }
    out
}

fn packet_confidence_for(entry: &ClassifiedSeam) -> &'static str {
    if matches!(entry.class, SeamGripClass::Opaque) {
        return "unknown";
    }
    if entry.evidence.related_tests.iter().any(|test| {
        test.relation_confidence == crate::analysis::test_grip_evidence::RelationConfidence::High
    }) {
        return "high";
    }
    if entry.evidence.related_tests.iter().any(|test| {
        test.relation_confidence == crate::analysis::test_grip_evidence::RelationConfidence::Medium
    }) || !entry.evidence.missing_discriminators.is_empty()
    {
        return "medium";
    }
    "low"
}

/// Build the `missing_discriminators` array carried in the packet from
/// producer-owned evidence only. Presentation must not invent a boundary
/// fact from the seam expression or required-discriminator description.
pub(crate) fn missing_discriminator_records_for(entry: &ClassifiedSeam) -> Vec<MissingRecord> {
    entry
        .evidence
        .missing_discriminators
        .iter()
        .map(|m| MissingRecord {
            value: m.value.clone(),
            reason: m.reason.clone(),
            drafted_boundary: m.drafted_boundary.clone(),
        })
        .collect()
}

/// Suggest the oracle *shape* a test should use, derived from the
/// seam's kind and expected sink. The returned string is human-facing
/// guidance — the suggested-assertion list carries the literal
/// templates.
fn missing_oracle_shape_for(
    kind: SeamKind,
    sink: ExpectedSink,
    field_write: Option<crate::analysis::FieldWriteRead>,
) -> String {
    match kind {
        // #11398: a field write in a method is read back from the value the
        // method was called on, not from a returned struct.
        SeamKind::FieldConstruction if field_write.is_some() => {
            use crate::analysis::FieldWriteRead;
            match field_write {
                Some(FieldWriteRead::CallResult) => {
                    "exact assertion on the changed field of the value the call returns".to_string()
                }
                Some(FieldWriteRead::Unspecified) => {
                    "exact assertion on the changed field after the call".to_string()
                }
                _ => "exact assertion on the changed field of the value the method was called on"
                    .to_string(),
            }
        }
        SeamKind::PredicateBoundary => {
            "exact returned value assertion at the equality boundary".to_string()
        }
        SeamKind::ErrorVariant => {
            "exact error-variant assertion (matches! / assert_matches!)".to_string()
        }
        SeamKind::ReturnValue => "exact value assertion on the returned value".to_string(),
        SeamKind::FieldConstruction => "field equality or whole-object assertion".to_string(),
        SeamKind::SideEffect => format!(
            "mock expectation, event/state observer, or persistence assertion ({})",
            sink.as_str()
        ),
        SeamKind::MatchArm => "exact value assertion on the match result".to_string(),
        SeamKind::CallPresence => "mock or spy assertion on the call site".to_string(),
    }
}

/// Returns a short recipe explaining how to strengthen the oracle from its
/// current strength toward 'strong' (#2674). The recipe is advisory text,
/// not a generated test — it tells the consumer what shape of assertion
/// would upgrade the observation.
fn oracle_strength_recipe(oracle_kind: &str, current_strength: &str) -> String {
    if current_strength == "strong" {
        return "already at strong — no upgrade needed".to_string();
    }
    match oracle_kind {
        "exact_value" => "upgrade to a direct assert_eq! on the exact expected value".to_string(),
        "exact_error_variant" => {
            "upgrade to a matches!(result, Err(Variant)) assertion on the specific variant"
                .to_string()
        }
        "whole_object_equality" => "upgrade to assert_eq! on the full object".to_string(),
        "snapshot" => "upgrade from snapshot comparison to a typed field assertion".to_string(),
        "mock_expectation" => {
            "upgrade from call-presence to argument-capture (expect().with())".to_string()
        }
        "broad_error" => "narrow from is_err() to a specific error variant match".to_string(),
        "relational_check" => "upgrade from a comparison to an exact value assertion".to_string(),
        _ => "add a discriminating assertion that observes the changed value exactly".to_string(),
    }
}

/// Best-effort assertion templates the agent can fill in. These are
/// guidance, not generated tests — placeholders are intentional.
/// Path assigned in a `self.<path>` field write (`timeout` for `self.timeout = t`).
fn field_write_assignment_path(expression: &str) -> Option<&str> {
    let rest = expression.trim().strip_prefix("self.")?;
    let path_len = rest
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.'))
        .unwrap_or(rest.len());
    let (path, after) = rest.split_at(path_len);
    let after = after.trim_start();
    let op_len = after.find('=')?;
    let assigns = matches!(
        &after[..op_len],
        "" | "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "<<" | ">>"
    ) && !after[op_len + 1..].starts_with(['=', '>']);
    (assigns
        && !path.is_empty()
        && path.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .next()
                    .is_some_and(|ch| ch == '_' || ch.is_ascii_alphabetic())
                && part
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        }))
    .then_some(path)
}

fn field_construction_field_path(
    required: Option<&RequiredDiscriminator>,
    field_write: Option<crate::analysis::FieldWriteRead>,
) -> &str {
    if field_write.is_none() {
        return "field";
    }
    if let Some(RequiredDiscriminator::FieldValue { field }) = required {
        let field = field.trim();
        if let Some(path) = field_write_assignment_path(field) {
            return path;
        }
        if !field.is_empty() && !field.contains('=') {
            return field;
        }
    }
    "/* changed field */"
}

fn field_write_assertion_receiver(owner_call: &OwnerCallShape) -> String {
    match owner_call {
        OwnerCallShape::Method { self_type } => format!("/* {self_type} value */"),
        _ => "subject".to_string(),
    }
}

fn suggested_assertions_for(
    kind: SeamKind,
    owner: &str,
    owner_call: &OwnerCallShape,
    required: Option<&RequiredDiscriminator>,
    evidence: &TestGripEvidence,
    field_write: Option<crate::analysis::FieldWriteRead>,
    expression: &str,
) -> Vec<String> {
    let owner_short = owner.rsplit("::").next().unwrap_or(owner);
    // #5357: the owner's parser facts decide the call syntax, so a method
    // reads `<receiver>.name(..)` and an unestablished shape names the owner
    // in a comment instead of presenting a free-function call.
    let call = |arguments: &str| owner_call.call(owner_short, arguments);
    match kind {
        SeamKind::PredicateBoundary => {
            // The concrete drafted boundary call: paste-ready arguments the
            // related tests' own rows pin, plus the folded expected value
            // when the static model is strong (a non-foldable branch keeps
            // the `/* expected */` placeholder). Static draft only; ripr
            // has not run or verified anything.
            if let Some(drafted) = drafted_boundary_from_evidence(evidence) {
                let expected = drafted
                    .expected
                    .clone()
                    .unwrap_or_else(|| "/* expected */".to_string());
                return vec![format!(
                    "assert_eq!({}, {})",
                    call(&drafted.arguments.join(", ")),
                    expected
                )];
            }
            let hint = predicate_boundary_assertion_hint(required, evidence);
            vec![format!(
                "assert_eq!({}, /* expected */)",
                call(&format!("/* {hint} */"))
            )]
        }
        SeamKind::ErrorVariant => {
            let hint = error_variant_assertion_hint(required, expression);
            match hint.pattern_hint {
                Some(pattern_hint) => {
                    let expected_label = hint.expected_label;
                    let trigger_hint = hint.trigger_hint;
                    vec![format!(
                        "let err = {}.expect_err(\"expected {expected_label}\"); assert!(matches!(err, {pattern_hint} /* exact payload if applicable */));",
                        call(&format!("/* trigger {trigger_hint} */"))
                    )]
                }
                // #7391: a payload expression that cannot be spelled as a
                // `matches!` pattern (`format!(...)`, other call payloads)
                // must not serialize as a "concrete" paste-ready example.
                // The comment shape is filtered out of derived guidance, so
                // the assertion falls back to a non-concrete state.
                None => vec![format!(
                    "// the error payload from {} cannot be spelled as a matches! pattern; bind it and assert the payload directly",
                    call(&format!("/* trigger {} */", hint.trigger_hint))
                )],
            }
        }
        SeamKind::ReturnValue => vec![format!(
            "assert_eq!({}, /* expected */)",
            call("/* input */")
        )],
        SeamKind::FieldConstruction => {
            use crate::analysis::FieldWriteRead;
            let field = field_construction_field_path(required, field_write);
            match field_write {
                Some(FieldWriteRead::Receiver) => {
                    let receiver = field_write_assertion_receiver(owner_call);
                    vec![format!(
                        "{}; assert_eq!({receiver}.{field}, /* expected */);",
                        call("/* input */")
                    )]
                }
                Some(FieldWriteRead::CallResult) => vec![format!(
                    "let result = {}; assert_eq!(result.{field}, /* expected */);",
                    call("/* input */")
                )],
                Some(FieldWriteRead::Unspecified) => vec![
                    "// assert the changed field after the call with an exact equality check"
                        .to_string(),
                ],
                None => vec![format!(
                    "let result = {}; assert_eq!(result.field, /* expected */);",
                    call("/* input */")
                )],
            }
        }
        SeamKind::SideEffect => vec![format!(
            "// arrange a mock/observer; assert {} produced the expected effect",
            call("...")
        )],
        SeamKind::MatchArm => {
            let input = match match_arm_input_hint(required, evidence) {
                Some(pattern) => format!("/* an input that selects the `{pattern}` arm */"),
                None => "/* input selecting this arm */".to_string(),
            };
            vec![format!("assert_eq!({}, /* expected */)", call(&input))]
        }
        SeamKind::CallPresence => vec![format!(
            "// assert that {owner_short} called the expected target"
        )],
    }
}

/// Typed parts of an error-variant assertion example, derived from the
/// producer-owned variant identity so the emitted example is compilable
/// Rust. `pattern_hint` is `None` when the payload expression (for example
/// `format!(...)`) cannot appear in `matches!` pattern position; consumers
/// must then withhold the example instead of printing a template as
/// "concrete" guidance (#7391).
struct ErrorVariantAssertionHint {
    trigger_hint: String,
    expected_label: String,
    pattern_hint: Option<String>,
}

fn error_variant_assertion_hint(
    required: Option<&RequiredDiscriminator>,
    expression: &str,
) -> ErrorVariantAssertionHint {
    if let Some(RequiredDiscriminator::ErrorVariant { variant }) = required
        && !variant.trim().is_empty()
    {
        let variant = variant.trim();
        return ErrorVariantAssertionHint {
            trigger_hint: variant.to_string(),
            expected_label: escape_assertion_label(variant),
            pattern_hint: error_variant_pattern_for(variant, expression),
        };
    }
    ErrorVariantAssertionHint {
        trigger_hint: "the exact error variant".to_string(),
        expected_label: "the exact error variant".to_string(),
        pattern_hint: Some("/* exact error variant */".to_string()),
    }
}

/// Escape producer-owned text for placement inside the
/// `expect_err("...")` message literal, so a payload identity that carries
/// quotes (`Err("port must be ...".to_string())`) cannot break out of the
/// surrounding string (#7391).
fn escape_assertion_label(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Spell the payload of an `Err(...)` identity as a `matches!` pattern
/// against the value bound by `expect_err`. Returns `None` when the payload
/// is a runtime expression that cannot appear in pattern position. This is
/// the same fail-closed gate `analysis::test_stub::variant_pattern` applies
/// when generating a compilable stub, extended with the string-literal
/// bind-and-compare shape for owned payloads.
fn error_variant_payload_pattern(variant: &str) -> Option<String> {
    let trimmed = variant.trim();
    let payload = trimmed
        .strip_prefix("Err(")
        .map(str::trim)
        .and_then(|rest| rest.strip_suffix(')').map(str::trim))
        .unwrap_or(trimmed);
    if is_nameable_variant_path(payload) {
        return Some(payload.to_string());
    }
    if let Some(literal) = owned_string_literal_payload(payload) {
        return Some(format!("message if message == {literal}"));
    }
    // A variant identity that spells its own payload (`Path(expr)` or
    // `Path { field }`) is a tuple or struct variant: the payload pattern
    // is always spellable as `(..)` / `{ .. }`, whatever the payload
    // expression is. Emitting the bare path would be invalid Rust for
    // those shapes (the #17116 review defect).
    // The constructor must occupy the whole payload: `ParseError { line
    // }.into()` converts the value (often into a boxed error), so a pattern
    // for the unconverted constructor would not match `expect_err`'s value.
    if let Some(delim_at) = payload.find(['(', '{']) {
        let path = payload[..delim_at].trim();
        if is_nameable_variant_path(path)
            && matching_close_delimiter(payload, delim_at)
                .is_some_and(|close| payload[close + 1..].trim().is_empty())
        {
            return Some(match payload[delim_at..].chars().next() {
                Some('{') => format!("{path} {{ .. }}"),
                _ => format!("{path}(..)"),
            });
        }
    }
    None
}

/// Byte index of the delimiter closing the `(`, `[` or `{` at `open`,
/// skipping string literal contents. `None` when unbalanced.
fn matching_close_delimiter(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (index, c) in text.char_indices().skip_while(|(index, _)| *index < open) {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// The `matches!` pattern for an error-variant seam, refined by the shape
/// the changed expression actually constructs. The stored variant identity
/// is the bare path (`CartError::TooManyItems`), which does not say whether
/// the variant is unit, tuple or struct; the seam expression does
/// (`Err(CartError::TooManyItems(self.items.len()))`). A bare path emitted
/// for a tuple or struct variant is not valid Rust, so the pattern gains
/// `(..)` or `{ .. }` from the construction shape (#17116).
///
/// Only a construction that is the whole argument of `Err(...)`, or the
/// whole seam expression, counts:
/// a same-named string payload or another enum's variant is not evidence
/// of the shape, and a converted construction (`Err(X::A(e).into())`) is
/// not the value `expect_err` returns, so it withholds the pattern. When
/// no direct construction is visible (`.map_err(CartError::Wrapped)`), the
/// shape is unknown and `Path { .. }`, valid for unit, tuple and struct
/// variants alike, is used instead of the bare path.
fn error_variant_pattern_for(variant: &str, expression: &str) -> Option<String> {
    let pattern = error_variant_payload_pattern(variant)?;
    if !is_nameable_variant_path(&pattern) {
        return Some(pattern);
    }
    let mut segments = pattern.rsplit("::");
    let last_segment = segments.next().unwrap_or(&pattern);
    let owner_segment = segments.next();
    let is_path_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == ':';
    let mut shapes = std::collections::BTreeSet::new();
    for (at, _) in expression.match_indices(last_segment) {
        let end = at + last_segment.len();
        let before_ok = !expression[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let after_ok = !expression[end..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if !before_ok || !after_ok {
            continue;
        }
        // The full spelled path ending at this occurrence.
        let path_start = expression[..at]
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_path_char(*c))
            .last()
            .map_or(at, |(index, _)| index);
        let spelled = &expression[path_start..end];
        let spelled_owner = spelled.rsplit("::").nth(1);
        let same_owner = match (spelled_owner, owner_segment) {
            (None, _) | (Some("Self"), _) => true,
            (Some(spelled), Some(owner)) => spelled == owner,
            (Some(_), None) => false,
        };
        // Direct: the whole argument of `Err(...)`, or the whole expression
        // (a seam whose expression is the constructor itself).
        let prefix = expression[..path_start].trim_end();
        let in_err = prefix.ends_with("Err(");
        let whole_expression = prefix.is_empty() || prefix == "return";
        if !same_owner || !(in_err || whole_expression) {
            continue;
        }
        let rest = &expression[end..];
        let after_trimmed = rest.trim_start();
        let (shape, construction_end) = match after_trimmed.chars().next() {
            Some(open @ ('(' | '{')) => {
                let open_at = end + (rest.len() - after_trimmed.len());
                let close = matching_close_delimiter(expression, open_at)?;
                (open, close + 1)
            }
            _ => (' ', end),
        };
        // A conversion or method call after the construction changes the
        // value `expect_err` returns; withhold the concrete pattern.
        let tail = expression[construction_end..].trim_start();
        let closes = if in_err {
            tail.starts_with(')')
        } else {
            tail.is_empty() || tail == ";"
        };
        if !closes {
            return None;
        }
        shapes.insert(shape);
    }
    match shapes.len() {
        0 => Some(format!("{pattern} {{ .. }}")),
        1 => {
            let shape = shapes.into_iter().next().unwrap_or(' ');
            Some(match shape {
                '(' => format!("{pattern}(..)"),
                '{' => format!("{pattern} {{ .. }}"),
                _ => pattern,
            })
        }
        _ => None,
    }
}

/// Whether the whole payload is a nameable variant path
/// (`AuthError::RevokedToken`): valid in pattern position as written.
fn is_nameable_variant_path(text: &str) -> bool {
    !text.is_empty()
        && text.split("::").all(|segment| {
            !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
        && text
            .rsplit("::")
            .next()
            .is_some_and(|last| last.starts_with(|c: char| c.is_ascii_uppercase()))
}

/// A string literal payload, with an owned-conversion suffix stripped
/// (`"x".to_string()`, `"x".to_owned()`, `"x".into()`), binds by value and
/// compares against the literal. A bare literal is returned as-is.
fn owned_string_literal_payload(payload: &str) -> Option<String> {
    for suffix in [".to_string()", ".to_owned()", ".into()"] {
        if let Some(rest) = payload.strip_suffix(suffix) {
            let literal = rest.trim();
            return wellformed_string_literal(literal).then(|| literal.to_string());
        }
    }
    wellformed_string_literal(payload).then(|| payload.to_string())
}

/// A conservative literal gate: the payload must be a single delimited
/// string with no interior unescaped quote and no unescaped newline, so a
/// compound expression that merely starts and ends with a quote
/// (`"a".to_owned() + "b"`) is rejected rather than advertised as a
/// comparable literal.
fn wellformed_string_literal(text: &str) -> bool {
    let Some(inner) = text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return false;
    };
    !inner.contains('\n') && !has_unescaped_quote(inner)
}

/// True when `text` contains a `"` preceded by an even backslash run (an
/// unescaped quote), which means the text is not one string literal.
fn has_unescaped_quote(text: &str) -> bool {
    let bytes = text.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'"' {
            continue;
        }
        let mut backslashes = 0;
        let mut prev = index;
        while prev > 0 && bytes[prev - 1] == b'\\' {
            backslashes += 1;
            prev -= 1;
        }
        if backslashes % 2 == 0 {
            return true;
        }
    }
    false
}

/// The input the missing discriminator asks for is the equality value
/// (#11023): a strict comparison `lhs > rhs` / `lhs < rhs` describes the
/// changed predicate, but an input "where" it holds excludes the boundary the
/// hint is for. Spell the equality value for a simple strict comparison; any
/// other description (`>=`, `<=`, `==`, `!=`, compound) is kept as written.
fn equality_boundary_description(description: &str) -> String {
    let tokens: Vec<&str> = description.split_whitespace().collect();
    match tokens.as_slice() {
        [lhs, ">" | "<", rhs] => format!("{lhs} == {rhs}"),
        _ => description.to_string(),
    }
}

fn predicate_boundary_assertion_hint(
    required: Option<&RequiredDiscriminator>,
    evidence: &TestGripEvidence,
) -> String {
    if let Some(RequiredDiscriminator::BoundaryValue { description }) = required
        && !description.trim().is_empty()
    {
        return format!(
            "boundary input where {}",
            equality_boundary_description(description.trim())
        );
    }
    if let Some(missing) = evidence.missing_discriminators.first()
        && !missing.value.trim().is_empty()
    {
        return format!("boundary input for {}", missing.value.trim());
    }
    "boundary input".to_string()
}

#[cfg(test)]
#[path = "agent_seam_packets_tests.rs"]
mod tests;
