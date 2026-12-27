use crate::agent::loop_commands::{self, display_path};
use crate::analysis::ClassifiedSeam;
use crate::analysis::repair_route::{RepairPacketIneligibility, repair_packet_eligibility};
use crate::config::RiprConfig;
use crate::domain::{
    CanonicalNextActionV1, NextActionCurrentness, NextActionDiffSource, NextActionInput,
    NextActionPilotDelegation, NextActionProducer, NextActionStop, current_command_platform,
    select_canonical_next_action,
};
use crate::output::agent_seam_packets::{
    recommended_inline_test_module, recommended_test_for, recommended_test_is_repair_edit_target,
};
use crate::output::pilot::PilotSummaryContext;
use std::path::Path;

/// The documented start of the repair transaction for `entry` (#3906), or
/// `None` when the fail-closed repair-packet flip does not hold. The flip, not
/// route readiness alone, is the authority here: a wrong actionable repair
/// signal is worse than falling back to the snapshot comparison.
///
/// `agent repair` also refuses an edit target it cannot route, so the target
/// must pass the shared `recommended_test_is_repair_edit_target`: a test
/// surface, or the seam's own Rust file confined to its one governed inline
/// `#[cfg(test)]` module (#5210). Any other target gets no repair line:
/// offering one would send the user into a refusal.
///
/// Built here rather than in `agent::loop_commands`, whose file xtask includes
/// into its own tree: a template only pilot calls reads as dead code there.
fn offered_repair_start_route(
    root: &Path,
    entry: &ClassifiedSeam,
    gate: PilotStartGate<'_>,
) -> Option<String> {
    if !has_repair_route(entry, gate) {
        return None;
    }
    // `root_path_display` before `bound_root`, like the CLI recovery route:
    // `display_path` would turn a literal backslash in a Unix path into a
    // separator, so the pasted command would target a different directory
    // (#4287, #8992).
    Some(format!(
        "ripr agent repair --root {} --seam-id {} --phase before",
        loop_commands::shell_arg(&loop_commands::bound_root(
            &loop_commands::root_path_display(root)
        )),
        loop_commands::shell_arg(entry.seam.id().as_str()),
    ))
}

/// Project pilot's canonical action for one top seam. The delegated
/// check/repair transaction is bound only when the fail-closed flip offers a
/// repair route; otherwise pilot declares no delegation and the selector
/// answers with a typed limitation, never an invented route. Pilot reads no
/// pinned head, so the bound source is the fixed no-base committed mode and
/// the render consumes only the decision's stop.
pub(super) fn canonical_next_action_for_pilot(
    root: &Path,
    entry: &ClassifiedSeam,
    gate: PilotStartGate<'_>,
) -> Result<CanonicalNextActionV1, String> {
    let root_display = display_path(root);
    let seam_id = entry.seam.id().as_str().to_string();
    let delegation =
        offered_repair_start_route(root, entry, gate).map(|route| NextActionPilotDelegation {
            transaction_ref: seam_id.clone(),
            route,
        });
    let input = NextActionInput {
        producer: NextActionProducer::PilotDelegation,
        root: root_display,
        diff_source: NextActionDiffSource::Committed {
            base: None,
            head: None,
        },
        item_id: seam_id,
        check_item: None,
        card_item: None,
        item_candidates: Vec::new(),
        item_candidate_labels: Vec::new(),
        attempts: Vec::new(),
        currentness: NextActionCurrentness {
            head_expected: None,
            head_observed: None,
            config_expected: None,
            config_observed: None,
        },
        offered_command: None,
        route_admitted: true,
        route_refusal: None,
        missing_input: None,
        platform: current_command_platform(),
        limitation: None,
        limitation_route: None,
        detail_route: "ripr pilot".to_string(),
        transition_from: "pilot_top_seam".to_string(),
        transition_to: None,
        restart_route: "ripr pilot".to_string(),
        check_case: None,
        check_repair_route: None,
        check_scope_route: None,
        doctor_recovery: None,
        pilot_delegation: delegation,
        alternatives: Vec::new(),
        limitations: Vec::new(),
    };
    select_canonical_next_action(&input)
}

/// The repair-start line family pilot renders for `entry`. The canonical
/// decision selects it: a pilot-delegated stop renders its route, any other
/// outcome renders no repair line. A projection that cannot be built falls
/// back to the shared offered-route mapping the projection itself consumes,
/// so the render stays total and the two cannot disagree.
pub(super) fn repair_start_command(
    root: &Path,
    entry: &ClassifiedSeam,
    gate: PilotStartGate<'_>,
) -> Option<String> {
    match canonical_next_action_for_pilot(root, entry, gate) {
        Ok(action) => match action.stop() {
            Some(NextActionStop::PilotDelegated { route, .. }) => Some(route.clone()),
            _ => None,
        },
        Err(_) => offered_repair_start_route(root, entry, gate),
    }
}

/// Whether pilot may offer a repair start for `entry`: the fail-closed
/// repair-packet flip, the agent-result policy the repair start enforces
/// (#18941) and an edit target the cage can route. The one predicate behind
/// the offered route, the ranking preference and the "no gap has a route"
/// note (#11292), so the three cannot disagree.
pub(super) fn has_repair_route(entry: &ClassifiedSeam, gate: PilotStartGate<'_>) -> bool {
    repair_ineligibility(entry, gate).is_none()
}

/// The first failing gate behind a withheld repair start (#11977): the
/// repair-packet flip's typed reason, or a seam that passes the flip but whose
/// recommended test is not a target the edit cage can route. Typed until the
/// renderer asks for the token, so every case is handled exhaustively.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PilotRepairIneligibilityReason {
    Packet(RepairPacketIneligibility),
    /// Configuration turns the seam's class or file off for agent results, so
    /// `ripr agent repair` refuses to start (#18941).
    ConfiguredOff,
    /// `ripr check` finds no test path to the changed code and other code calls
    /// it, so `ripr agent repair` refuses the start (#22136).
    CheckFindsNoTestPath,
    NoEditableTestTarget,
}

/// What pilot asks before it offers a repair start, beyond the seam itself.
/// Built once from the run's configuration and current change, so the ranking,
/// the rows and the printed command read the same answer.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PilotStartGate<'a> {
    config: Option<&'a RiprConfig>,
    change: Option<&'a super::PilotCurrentChange>,
}

impl<'a> PilotStartGate<'a> {
    pub(super) fn new(
        config: Option<&'a RiprConfig>,
        change: Option<&'a super::PilotCurrentChange>,
    ) -> Self {
        Self { config, change }
    }
}

impl<'a> super::types::PilotSummaryContext<'a> {
    pub(super) fn start_gate(&self) -> PilotStartGate<'a> {
        PilotStartGate::new(self.config, self.current_change)
    }
}

impl PilotRepairIneligibilityReason {
    /// The stable token `top_actionable_seams[].repair_ineligibility.reason`
    /// carries (`docs/OUTPUT_SCHEMA.md`).
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Packet(reason) => reason.as_str(),
            Self::ConfiguredOff => "configured_off",
            Self::CheckFindsNoTestPath => "check_finds_no_test_path",
            Self::NoEditableTestTarget => "no_editable_test_target",
        }
    }
}

/// Why pilot offers no repair start for a seam (#11977): the first failing
/// gate and, for a route that is not ready, the evidence the producer still
/// needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PilotRepairIneligibility {
    pub(super) reason: PilotRepairIneligibilityReason,
    pub(super) missing_evidence: Vec<String>,
}

/// The gate behind [`has_repair_route`], with its reason: `None` when pilot
/// may offer a repair start for `entry`. The repair-packet flip is asked
/// first and its typed reason is kept; a seam that passes the flip but whose
/// class or file configuration turns off for agent results reads
/// [`PilotRepairIneligibilityReason::ConfiguredOff`], decided by the same
/// `AgentBriefPolicy` the repair start asks (#18941), in the repair start's
/// own order; a changed seam whose start `ripr check`'s finding vetoes reads
/// [`PilotRepairIneligibilityReason::CheckFindsNoTestPath`] (#22136); a seam that
/// passes all three but has no edit target the cage can route reads
/// [`PilotRepairIneligibilityReason::NoEditableTestTarget`]. This projects
/// the two shared authorities and decides nothing of its own, so each
/// `top_actionable_seams` row states the same answer the offered route and
/// the ranking use.
pub(super) fn repair_ineligibility(
    entry: &ClassifiedSeam,
    gate: PilotStartGate<'_>,
) -> Option<PilotRepairIneligibility> {
    let eligibility = repair_packet_eligibility(entry);
    if let Some(reason) = eligibility.ineligibility {
        // Only a route that is not ready names evidence a test could
        // supply; the other gates park the seam whatever readiness lists.
        let missing_evidence = if reason == RepairPacketIneligibility::RouteNotReady {
            eligibility.readiness.missing_evidence
        } else {
            Vec::new()
        };
        return Some(PilotRepairIneligibility {
            reason: PilotRepairIneligibilityReason::Packet(reason),
            missing_evidence,
        });
    }
    if crate::output::evidence_record::repair_start_configured_off(entry, gate.config) {
        return Some(PilotRepairIneligibility {
            reason: PilotRepairIneligibilityReason::ConfiguredOff,
            missing_evidence: Vec::new(),
        });
    }
    if gate
        .change
        .is_some_and(|change| change.check_refuses_start(entry))
    {
        return Some(PilotRepairIneligibility {
            reason: PilotRepairIneligibilityReason::CheckFindsNoTestPath,
            missing_evidence: Vec::new(),
        });
    }
    (!recommended_test_is_repair_edit_target(entry)).then(|| PilotRepairIneligibility {
        reason: PilotRepairIneligibilityReason::NoEditableTestTarget,
        missing_evidence: Vec::new(),
    })
}

/// Where the focused test may go for `entry`'s repair, stated after the
/// "add the focused test" step: test files, or only new test functions inside
/// the inline test module the edit cage confines the repair to (#5210).
pub(super) fn repair_edit_scope(entry: &ClassifiedSeam) -> String {
    let recommended = recommended_test_for(entry);
    match recommended_inline_test_module(entry, &recommended.file) {
        Some(module) => format!(
            "(new test functions inside `mod {module}` of {} only; production code and existing tests stay unchanged)",
            recommended.file
        ),
        None => "(test files only)".to_string(),
    }
}

/// The production file the repair confines its edit to (an inline
/// `#[cfg(test)]` module), when the recommended test lives in one. The repair
/// start refuses exactly this file when it differs from HEAD.
pub(super) fn repair_inline_target_file(entry: &ClassifiedSeam) -> Option<String> {
    let recommended = recommended_test_for(entry);
    recommended_inline_test_module(entry, &recommended.file).map(|_| recommended.file.clone())
}

/// `ripr first-pr` for a Python repair card without its own receipt command.
/// First-pr builds the gap ledger and names the gap's receipt command; it must
/// run before the test edit, because once the edit closes the gap first-pr no
/// longer selects it.
pub(super) fn python_card_first_pr_command(root: &Path) -> String {
    // Same root rule as [`offered_repair_start_route`] (#8992): keep the
    // root's literal characters so the pasted command names this checkout.
    format!(
        "ripr first-pr --root {}",
        loop_commands::shell_arg(&loop_commands::bound_root(
            &loop_commands::root_path_display(root)
        ))
    )
}

/// Floor for a printed timeout retry: a 30s default that never
/// auto-extended still suggests two minutes, not 60s.
const PILOT_RETRY_MIN_MS: u64 = 120_000;

/// Interactive cap for a printed timeout retry. Doubling stays under
/// this bound; a spent budget already at or above it is kept (#5443).
const PILOT_RETRY_INTERACTIVE_CAP_MS: u64 = 300_000;

/// Suggested `--timeout-ms` after a timeout.
///
/// Doubles the spent budget, keeps the 120s floor for short runs, and
/// caps at five minutes. The suggestion is never smaller than the time
/// already spent (#5443), so a 270s default-plus-extension run suggests
/// 300s instead of 1080s (#7427).
pub(super) fn suggested_retry_timeout_ms(spent_ms: u64) -> u64 {
    spent_ms
        .saturating_mul(2)
        .min(PILOT_RETRY_INTERACTIVE_CAP_MS)
        .max(spent_ms)
        .max(PILOT_RETRY_MIN_MS)
}

/// #12150: a suggested `check` snapshot runs under the product's default
/// inventory cap (or whatever limit the reader's environment configures), so
/// on a repository pilot had to seam-limit it would be cut too and `ripr
/// outcome` would refuse the advertised comparison. When pilot's own run was
/// seam-limited, both snapshot commands lift the inventory cap for that one
/// invocation with a leading `NAME=0` assignment. This is Bash syntax like the
/// rest of the command; the PowerShell form comes from
/// `output::markdown::powershell_command`, which translates the assignment to
/// a scoped `$env:` set and restore. An uncut pilot run keeps the plain command.
fn full_inventory_when_seam_limited(command: String, seam_limited: bool) -> String {
    if seam_limited {
        format!(
            "{}=0 {command}",
            crate::analysis::REPO_EXPOSURE_SEAM_LIMIT_ENV
        )
    } else {
        command
    }
}

pub(super) struct PilotCommands {
    pub(super) after_snapshot: String,
    pub(super) outcome: String,
    /// #12108, #12150: set only when `repo-exposure.json` was byte-bounded or
    /// seam-limited. That file is not a comparable `ripr outcome` baseline
    /// (`ripr outcome` refuses it), so the route names a full baseline to
    /// capture before the repair instead.
    pub(super) before_snapshot: Option<String>,
    pub(super) retry: String,
}

impl PilotCommands {
    pub(super) fn new(context: PilotSummaryContext<'_>) -> Self {
        // `--out` resolves against the working directory pilot ran in (its
        // default sits under `--root`, #5324), so every pilot path a
        // follow-up command names is bound against that directory once, as
        // is the root (#4000): pasted from any directory, the commands read
        // and write the files this run produced.
        let out_dir = loop_commands::bound_root_path(
            context
                .artifacts
                .pilot_summary_json
                .parent()
                .unwrap_or_else(|| Path::new(".")),
        );
        let after_path = out_dir.join("after.repo-exposure.json");
        // `--root` binds the same way the repair start and first-pr routes do
        // (#8992): the root keeps its literal characters before `bound_root`,
        // so a pasted retry or snapshot command names this checkout.
        let command_root =
            loop_commands::bound_root(&loop_commands::root_path_display(context.root));
        // Artifact arguments and redirects must preserve the same native
        // spelling as the selected root, including the default output path.
        // display_path/shell_path would select a different Unix directory.
        let after_snapshot = full_inventory_when_seam_limited(
            loop_commands::check_repo_exposure_command(
                &command_root,
                context.mode.as_str(),
                &loop_commands::root_path_display(&after_path),
            ),
            context.seam_limit.is_some(),
        );
        let bounded = context.repo_exposure_byte_bound.is_some() || context.seam_limit.is_some();
        let before_path = out_dir.join("before.repo-exposure.json");
        let before_snapshot = bounded.then(|| {
            full_inventory_when_seam_limited(
                loop_commands::check_repo_exposure_command(
                    &command_root,
                    context.mode.as_str(),
                    &loop_commands::root_path_display(&before_path),
                ),
                context.seam_limit.is_some(),
            )
        });
        let outcome = loop_commands::outcome_command(
            &loop_commands::root_path_display(&if bounded {
                before_path.clone()
            } else {
                loop_commands::bound_root_path(&context.artifacts.repo_exposure_json)
            }),
            &loop_commands::root_path_display(&after_path),
            None,
        );
        let retry_timeout_ms = suggested_retry_timeout_ms(context.timeout_ms);
        // #17423: a retry reads the same range the user asked for.
        let base = context
            .requested_base
            .map(|base| format!(" --base {}", loop_commands::shell_arg(base)))
            .unwrap_or_default();
        let retry = format!(
            "ripr pilot --root {} --out {} --mode {} --max-seams {} --timeout-ms {}{}",
            loop_commands::shell_arg(&command_root),
            loop_commands::shell_arg(&loop_commands::root_path_display(&out_dir)),
            context.mode.as_str(),
            context.max_seams,
            retry_timeout_ms,
            base
        );
        Self {
            after_snapshot,
            outcome,
            before_snapshot,
            retry,
        }
    }
}
