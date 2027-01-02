use super::render_helpers::{
    NO_TEST_PATH_START_NOTE, configured_off_gap, configured_off_start_note,
    no_repair_target_hand_step, no_test_path_gap, push_markdown_recommendation, push_path_field,
    push_top_seam_json, yes_no,
};
use super::why_line;
use crate::agent::loop_commands::shell_path;
use crate::analysis::ClassifiedSeam;
use crate::domain::LanguageId;
use crate::output::agent_seam_packets::{
    suggested_assertion_for_classified_seam, targeted_test_brief_outline_for_classified_seam,
};
use crate::output::evidence_record::RepairStartVeto;
use crate::output::human::terminal_safe;
use crate::output::json::escape as json_escape;
use crate::output::markdown::{PowershellForm, code_span, powershell_form};
use crate::output::path::{
    LineBreakNames, display_path, display_path_text, human_path, prose_path_text,
};
use crate::output::pilot::commands::{
    PilotCommands, python_card_first_pr_command, repair_edit_scope, repair_inline_target_file,
    repair_start_command,
};
use crate::output::pilot::ranking::{
    actionable_in_change, actionable_in_owner, actionable_total, routable_total,
    top_actionable_seams, withheld_static_limitations,
};
use crate::output::pilot::types::PilotPythonFirstUseStatus;
use crate::output::pilot::{
    ChangeSeams, PILOT_SUMMARY_SCHEMA_VERSION, PilotCurrentChange, PilotLanguageRoute,
    PilotLanguageRoutes, PilotPythonFirstUse, PilotSummaryContext, RUST_EXCLUDED_GUIDANCE,
    RustNotAnalyzed,
};
use crate::output::python_repair_card::{NO_VERIFIED_COMMAND, PythonRepairCard};

/// The actual ranking order, stated once and shared by both constants
/// through the macro so the header and the note cannot drift at compile
/// time (#9368 item 3): change-touched seams first, then seams with a repair
/// route ahead of those without (#11292), then grip class, then
/// owner rounds — every function's first seam ranks before any function's
/// second, whatever its evidence (`spread_across_owners`, #5770) — and the
/// evidence key breaks ties inside each round.
macro_rules! ranking_order_sentence {
    () => {
        "Order: change-touched seams first, then seams ripr can start a repair for, then grip class, then one pick per owning function per round, then missing-discriminator evidence, related tests, and assertion readiness."
    };
}
const RANKING_ORDER_SENTENCE: &str = ranking_order_sentence!();

/// Pilot picks are ordered by static evidence (grip class, a missing
/// value, a related test, a suggested assertion), not by measured mutant
/// yield: published pilot precision is well below the ranking bar in
/// `docs/PUBLIC_PROOF.md`. Human output must state both the actual order
/// and its limit where it presents a pick as a recommendation (#9368 item
/// 3), so the order is neither a mystery nor read as "highest-value test
/// first". Structured (JSON) output is unchanged.
const RANKING_ORDER_NOTE: &str = concat!(
    ranking_order_sentence!(),
    " Static evidence, not measured fault yield: unproven against real faults, so treat each pick as a place to inspect, not as the highest-value test to add."
);

const PYTHON_PREVIEW_SUPPORTED_FEATURES: &[&str] = &[
    "project_detection",
    "diff_owner_mapping",
    "pytest_oracle_facts",
    "unittest_oracle_facts",
    "repair_cards",
];

const PYTHON_PREVIEW_DEFERRED_FEATURES: &[&str] = &[
    "outcome_receipts",
    "runtime_mutation_execution",
    "gate_authority",
    "generated_tests",
];

/// Complete summaries spend the whole combined budget but must not present
/// it as the budget the user typed when pilot auto-extended the default.
fn timeout_budget_label(context: PilotSummaryContext<'_>) -> String {
    if context.timeout_extension_ms == 0 {
        return format!("{} ms", context.timeout_ms);
    }
    let requested_ms = context
        .timeout_ms
        .saturating_sub(context.timeout_extension_ms);
    format!(
        "{} ms ({} default + {} automatic extension)",
        context.timeout_ms, requested_ms, context.timeout_extension_ms
    )
}

fn scope_is_incomplete(context: PilotSummaryContext<'_>) -> bool {
    context
        .current_change
        .is_some_and(|change| !change.scope_limitations().is_empty())
}

fn actionable_total_is_lower_bound(context: PilotSummaryContext<'_>) -> bool {
    context.seam_limit.is_some()
        || !declined_rust_files(context).is_empty()
        || !unparsed_rust_files(context).is_empty()
        || scope_is_incomplete(context)
        || nothing_analyzed(context)
}

/// `pilot-summary.json` with no repair-start observation: a top seam's
/// start keeps `next.repair_command`, and its premise reads `not_observed`.
#[cfg(test)]
pub(crate) fn render_pilot_summary_json(
    classified: &[ClassifiedSeam],
    context: PilotSummaryContext<'_>,
) -> String {
    let ranked = ranked_top(classified, context.max_seams.max(1), context);
    render_pilot_summary_json_with_start(
        classified,
        context,
        &ranked,
        &RepairStartObservation::default(),
    )
}

/// Every complete pilot surface, rendered from one observation of the top
/// seam's repair-start premise (#16409): `pilot-summary.json` (also printed
/// as JSON stdout), `pilot-summary.md`, and the terminal summary.
pub(crate) struct PilotSummaries {
    pub(crate) json: String,
    pub(crate) markdown: String,
    pub(crate) terminal: String,
}

/// Render [`PilotSummaries`] from one [`observe_repair_start`] call, so the
/// JSON, the Markdown and the terminal agree on whether the printed start
/// can begin. The CLI passes `observe_premise: true`.
pub(crate) fn render_pilot_summaries(
    classified: &[ClassifiedSeam],
    context: PilotSummaryContext<'_>,
    observe_premise: bool,
) -> PilotSummaries {
    // One ranking for every surface: `top_actionable_seams` truncates after
    // it sorts, so each surface's shorter list is a prefix of this one.
    let ranked = ranked_top(classified, context.max_seams.max(1), context);
    let observation = observe_repair_start(&ranked, context, observe_premise);
    let (markdown, terminal) =
        render_pilot_human_summaries_from(classified, context, &ranked, &observation);
    PilotSummaries {
        json: render_pilot_summary_json_with_start(classified, context, &ranked, &observation),
        markdown,
        terminal,
    }
}

fn render_pilot_summary_json_with_start(
    classified: &[ClassifiedSeam],
    context: PilotSummaryContext<'_>,
    ranked: &[&ClassifiedSeam],
    observation: &RepairStartObservation,
) -> String {
    let actionable_total = actionable_total(classified);
    let top = &ranked[..ranked.len().min(context.max_seams)];
    let commands = PilotCommands::new(context);

    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!(
        "  \"schema_version\": \"{}\",\n",
        PILOT_SUMMARY_SCHEMA_VERSION
    ));
    out.push_str("  \"tool\": \"ripr\",\n");
    out.push_str("  \"scope\": \"repo\",\n");
    out.push_str("  \"status\": \"complete\",\n");
    if let Some(change) = context
        .current_change
        .filter(|change| !change.scope_limitations().is_empty())
    {
        push_analysis_scope_json(&mut out, context.root, change);
    } else if let Some(not_analyzed) = rust_not_analyzed(context)
        && nothing_analyzed(context)
    {
        push_nothing_analyzed_scope_json(&mut out, context.root, not_analyzed);
    }
    out.push_str(&format!(
        "  \"root\": \"{}\",\n",
        json_escape(&display_path(context.root))
    ));
    out.push_str(&format!("  \"mode\": \"{}\",\n", context.mode.as_str()));
    out.push_str("  \"config\": {");
    match context.config_path {
        Some(path) => out.push_str(&format!(
            "\"state\": \"loaded\", \"path\": \"{}\"",
            json_escape(&display_path(path))
        )),
        None => out.push_str("\"state\": \"missing\", \"path\": null"),
    }
    out.push_str("},\n");

    out.push_str("  \"outputs\": {\n");
    push_path_field(
        &mut out,
        "repo_exposure_json",
        &context.artifacts.repo_exposure_json,
        true,
    );
    push_path_field(
        &mut out,
        "repo_exposure_md",
        &context.artifacts.repo_exposure_md,
        true,
    );
    push_path_field(
        &mut out,
        "agent_seam_packets_json",
        &context.artifacts.agent_seam_packets_json,
        true,
    );
    push_path_field(
        &mut out,
        "pilot_summary_json",
        &context.artifacts.pilot_summary_json,
        true,
    );
    push_path_field(
        &mut out,
        "pilot_summary_md",
        &context.artifacts.pilot_summary_md,
        false,
    );
    out.push_str("  },\n");

    out.push_str(&format!("  \"max_seams\": {},\n", context.max_seams));
    out.push_str(&format!("  \"timeout_ms\": {},\n", context.timeout_ms));
    if context.timeout_extension_ms > 0 {
        out.push_str(&format!(
            "  \"timeout_extension_ms\": {},\n",
            context.timeout_extension_ms
        ));
    }
    out.push_str("  \"outputs_written\": [\n");
    out.push_str("    \"repo_exposure_json\",\n");
    out.push_str("    \"repo_exposure_md\",\n");
    out.push_str("    \"agent_seam_packets_json\",\n");
    out.push_str("    \"pilot_summary_json\",\n");
    out.push_str("    \"pilot_summary_md\"\n");
    out.push_str("  ],\n");
    out.push_str(&format!(
        "  \"actionable_seams_total\": {},\n",
        actionable_total
    ));
    // #6739: a seam limit cut the classified seams before ranking, so the
    // total above covers only the kept seams and is a lower bound.
    out.push_str(&format!(
        "  \"actionable_seams_total_is_lower_bound\": {},\n",
        actionable_total_is_lower_bound(context)
    ));
    match context.seam_limit {
        Some(limit) => out.push_str(&format!(
            "  \"seam_limit\": {{\"analyzed\": {}, \"total\": {}, \"source\": \"{}\"}},\n",
            limit.analyzed,
            limit.total,
            limit.source.as_str()
        )),
        None => out.push_str("  \"seam_limit\": null,\n"),
    }
    // #12108: repo-exposure.json's `seams[]` was cut to a byte budget; the
    // ranking, packets and counts here still cover the full population.
    match context.repo_exposure_byte_bound {
        Some(bound) => out.push_str(&format!(
            "  \"repo_exposure_byte_bound\": {{\"seams_rendered\": {}, \"seams_total\": {}, \"seam_bytes_rendered\": {}, \"byte_budget\": {}, \"source\": \"{}\", \"control\": \"{}\"}},\n",
            bound.rendered(),
            bound.total,
            bound.bytes,
            bound.budget,
            bound.source.as_str(),
            crate::output::repo_exposure::PILOT_REPO_EXPOSURE_BYTES_ENV
        )),
        None => out.push_str("  \"repo_exposure_byte_bound\": null,\n"),
    }
    // #13340: the inventory's evidence pass failed. Omitted when healthy so
    // the summary stays byte-identical.
    if !context.inventory_evidence_limitations.is_empty() {
        out.push_str("  \"inventory_evidence_limitations\": [\n");
        for (idx, limitation) in context.inventory_evidence_limitations.iter().enumerate() {
            if idx > 0 {
                out.push_str(",\n");
            }
            out.push_str(
                &crate::output::repo_exposure::evidence_limitation_json_object(limitation, 4),
            );
        }
        out.push_str("\n  ],\n");
    }
    push_declined_rust_files_json(&mut out, declined_rust_files(context));
    push_unparsed_rust_files_json(&mut out, unparsed_rust_files(context));
    out.push_str(&format!(
        "  \"withheld_static_limitations_total\": {},\n",
        withheld_static_limitations(classified)
    ));
    out.push_str("  \"top_actionable_seams\": [");
    for (idx, entry) in top.iter().enumerate() {
        if idx == 0 {
            out.push('\n');
        }
        push_top_seam_json(&mut out, entry, context.start_gate());
        if idx + 1 != top.len() {
            out.push_str(",\n");
        } else {
            out.push('\n');
        }
    }
    if !top.is_empty() {
        out.push_str("  ");
    }
    out.push_str("],\n");
    push_python_first_use_json(&mut out, context.python_first_use);
    push_language_routes_json(&mut out, context.language_routes);
    push_current_change_json(
        &mut out,
        classified,
        top.first().copied(),
        context.current_change,
    );
    out.push_str("  \"next\": {\n");
    out.push_str(&format!(
        "    \"inspect_packet\": \"{}\",\n",
        json_escape(&display_path(&context.artifacts.agent_seam_packets_json))
    ));
    // An unanalyzed-only workspace has no seam to snapshot or measure, so
    // offering the follow-up commands would send the reader into a loop.
    // A Rust exclusion likewise emptied the ranking (#5205), and so did
    // withholding every seam as a static limitation with no Python card to
    // offer instead (#5497): there is no gap to snapshot or measure.
    let withheld_only = top.is_empty()
        && (withheld_static_limitations(classified) > 0 || unreadable_skips(context) > 0)
        && python_top_repair_card(context.python_first_use).is_none();
    let loop_withheld = unanalyzed_only(context).is_some()
        || rust_excluded(context).is_some()
        || withheld_only
        || scope_is_incomplete(context)
        || nothing_analyzed(context);
    if loop_withheld {
        out.push_str("    \"after_snapshot_command\": null,\n");
        out.push_str("    \"outcome_command\": null,\n");
    } else {
        out.push_str(&format!(
            "    \"after_snapshot_command\": \"{}\",\n",
            json_escape(&commands.after_snapshot)
        ));
        out.push_str(&format!(
            "    \"outcome_command\": \"{}\",\n",
            json_escape(&commands.outcome)
        ));
    }
    if let Some(before) = commands.before_snapshot.as_ref().filter(|_| !loop_withheld) {
        out.push_str(&format!(
            "    \"before_snapshot_command\": \"{}\",\n",
            json_escape(before)
        ));
    }
    match top
        .first()
        .and_then(|entry| repair_start_command(context.root, entry, context.start_gate()))
    {
        Some(command) => {
            // #16409: the start's premise, from the observation the human
            // surfaces print; a start known to refuse (or not known to
            // begin) is withheld from `repair_command`.
            let gate = RepairStartGate::from_observation(context.root, observation);
            push_repair_start_premise_json(&mut out, &gate, &command);
            if gate.withholds_start() {
                out.push_str("    \"repair_command\": null\n");
            } else {
                out.push_str(&format!(
                    "    \"repair_command\": \"{}\"\n",
                    json_escape(&command)
                ));
            }
        }
        None => out.push_str("    \"repair_command\": null\n"),
    }
    out.push_str("  }\n");
    out.push_str("}\n");
    out
}

/// `next.repair_start_premise.state` (#16409): what the before phase's
/// dirty-premise preflight says about the top seam's repair start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PilotRepairStartState {
    /// Observed: neither the preflight nor the start's exact surface check
    /// (#16519) names a file, and no held inline target differs from HEAD;
    /// `repair_command` carries the start. Not a clean claim: the start can
    /// still refuse for reasons outside the dirty premise.
    NoKnownBlock,
    /// Observed: the start refuses until the named files are committed.
    CommitRequired,
    /// Observed: the start refuses whatever is committed here (for example a
    /// root that is not the exact Git top-level), or its prerequisite cannot
    /// be printed as one command.
    StartWithheld,
    /// The preflight could not be read; whether the start begins is not
    /// established, so it is not offered.
    PremiseUnknown,
    /// Observed: `git commit -- <files>` would not record a file it must
    /// name (the held inline target or a premise file) as the user has it:
    /// staged work its worktree copy lacks, an untracked file, or copies that
    /// could not be read. Neither a commit nor the start is offered; `files`
    /// names those files, with a read-only inspect command.
    PathCommitUnsafe,
    /// This render did not observe the premise; `repair_command` is kept and
    /// is not a clean premise claim.
    NotObserved,
}

impl PilotRepairStartState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoKnownBlock => "no_known_block",
            Self::CommitRequired => "commit_required",
            Self::StartWithheld => "start_withheld",
            Self::PremiseUnknown => "premise_unknown",
            Self::PathCommitUnsafe => "path_commit_unsafe",
            Self::NotObserved => "not_observed",
        }
    }
}

/// The JSON reading of one [`RepairStartObservation`] (#16409).
#[derive(Clone, Debug, PartialEq, Eq)]
struct RepairStartGate {
    state: PilotRepairStartState,
    /// The files to commit for `commit_required` (the preflight's files then
    /// a held inline target, each once), or the files no path commit records
    /// safely for `path_commit_unsafe`; otherwise empty.
    files: Vec<String>,
    /// The shared `commit_prerequisite_command` over `files`, or `None` when
    /// it cannot be spelled.
    commit: Option<String>,
    /// `ripr check`'s advisory for `start_withheld` and `premise_unknown`,
    /// or pilot's own for `path_commit_unsafe`.
    advisory: Option<String>,
    /// The read-only inspect command, `path_commit_unsafe` only.
    inspect: Option<String>,
}

impl RepairStartGate {
    fn from_observation(root: &std::path::Path, observation: &RepairStartObservation) -> Self {
        let gate = |state, files, commit, advisory| Self {
            state,
            files,
            commit,
            advisory,
            inspect: None,
        };
        let Some(premise) = observation.premise.as_ref() else {
            return gate(PilotRepairStartState::NotObserved, Vec::new(), None, None);
        };
        let files = match premise {
            crate::app::SeamStartPremise::Unreadable(advisory) => {
                return gate(
                    PilotRepairStartState::PremiseUnknown,
                    Vec::new(),
                    None,
                    Some(advisory.clone()),
                );
            }
            crate::app::SeamStartPremise::Withheld(advisory) => {
                return gate(
                    PilotRepairStartState::StartWithheld,
                    Vec::new(),
                    None,
                    Some(advisory.clone()),
                );
            }
            crate::app::SeamStartPremise::Dirty { files, .. } => files,
        };
        let target = observation
            .target
            .as_ref()
            .map(|target| target.path.as_str());
        match observation.step.as_ref() {
            Some(StartStep::UnsafeCommit {
                files,
                advisory,
                inspect,
            }) => Self {
                state: PilotRepairStartState::PathCommitUnsafe,
                files: files.clone(),
                commit: None,
                advisory: Some(advisory.clone()),
                inspect: Some(inspect.clone()),
            },
            Some(StartStep::Withheld(advisory)) => gate(
                PilotRepairStartState::StartWithheld,
                Vec::new(),
                None,
                Some(advisory.clone()),
            ),
            Some(StartStep::Commit(commit, _)) => gate(
                PilotRepairStartState::CommitRequired,
                merged_commit_files(files, target),
                Some(commit.clone()),
                None,
            ),
            None => {
                // An empty premise with a held inline target that differs
                // from HEAD: the start refuses that target (#9553), and the
                // same shared commit clears it.
                let files = merged_commit_files(files, target);
                if files.is_empty() {
                    return gate(PilotRepairStartState::NoKnownBlock, files, None, None);
                }
                let commit = commit_step_command(root, &files);
                gate(PilotRepairStartState::CommitRequired, files, commit, None)
            }
        }
    }

    /// Whether `next.repair_command` is withheld: only a premise with no
    /// known block, or an unobserved one, keeps the start.
    fn withholds_start(&self) -> bool {
        !matches!(
            self.state,
            PilotRepairStartState::NoKnownBlock | PilotRepairStartState::NotObserved
        )
    }
}

/// `next.repair_start_premise`, written ahead of `next.repair_command`.
fn push_repair_start_premise_json(out: &mut String, gate: &RepairStartGate, command: &str) {
    let text = |value: Option<&str>| match value {
        Some(value) => format!("\"{}\"", json_escape(value)),
        None => "null".to_string(),
    };
    let files = gate
        .files
        .iter()
        .map(|file| format!("\"{}\"", json_escape(file)))
        .collect::<Vec<_>>()
        .join(", ");
    out.push_str("    \"repair_start_premise\": {\n");
    out.push_str(&format!("      \"state\": \"{}\",\n", gate.state.as_str()));
    out.push_str(&format!("      \"files\": [{files}],\n"));
    out.push_str(&format!(
        "      \"commit_prerequisite_command\": {},\n",
        text(gate.commit.as_deref())
    ));
    out.push_str(&format!(
        "      \"advisory\": {},\n",
        text(gate.advisory.as_deref())
    ));
    out.push_str(&format!(
        "      \"inspect_command\": {},\n",
        text(gate.inspect.as_deref())
    ));
    out.push_str(&format!(
        "      \"withheld_repair_command\": {}\n",
        text(gate.withholds_start().then_some(command))
    ));
    out.push_str("    },\n");
}

/// Render both human surfaces from one observation of the inline target,
/// with no dirty-premise observation (see
/// [`render_pilot_human_summaries_with_premise`]).
#[cfg(test)]
pub(crate) fn render_pilot_human_summaries(
    classified: &[ClassifiedSeam],
    context: PilotSummaryContext<'_>,
) -> (String, String) {
    render_pilot_human_summaries_with_premise(classified, context, false)
}

/// Render both human surfaces from one observation of the inline target.
/// The CLI always writes Markdown and renders the terminal, even for JSON stdout.
///
/// With `observe_premise`, the before phase's own dirty-premise preflight is
/// asked through `app::seam_start_premise` (#16381, in `ripr check`'s order)
/// only when the top seam's repair start will be printed, once, and the one
/// answer is shared by both surfaces; a run that prints no start spawns no
/// probe. The CLI passes `true`; unit renders pass `false`.
#[cfg(test)]
pub(crate) fn render_pilot_human_summaries_with_premise(
    classified: &[ClassifiedSeam],
    context: PilotSummaryContext<'_>,
    observe_premise: bool,
) -> (String, String) {
    let ranked = ranked_top(classified, context.max_seams.max(1), context);
    let observation = observe_repair_start(&ranked, context, observe_premise);
    render_pilot_human_summaries_from(classified, context, &ranked, &observation)
}

/// One observation of the top seam's repair-start prerequisites, shared by
/// every pilot surface (#10037, #16381, #16409): the held inline target that
/// differs from HEAD, the before phase's dirty premise (`None` when not
/// observed), and the step the human surfaces print ahead of the start.
#[derive(Default)]
struct RepairStartObservation {
    target: Option<HeldInlineTarget>,
    premise: Option<crate::app::SeamStartPremise>,
    step: Option<StartStep>,
}

fn observe_repair_start(
    ranked: &[&ClassifiedSeam],
    context: PilotSummaryContext<'_>,
    observe_premise: bool,
) -> RepairStartObservation {
    let Some(entry) = ranked.first().copied() else {
        return RepairStartObservation::default();
    };
    // The target's path-commit hazard is read only when the premise is
    // observed, the one path that prints a commit or start from it.
    let target =
        uncommitted_inline_target(context.root, entry, observe_premise, context.start_gate());
    let premise = (observe_premise
        && repair_start_command(context.root, entry, context.start_gate()).is_some())
    .then(|| {
        crate::app::seam_start_premise(
            context.root,
            target.as_ref().map(|t| t.path.as_str()),
            entry,
        )
    });
    let step = repair_start_prerequisite(
        context.root,
        entry,
        premise.as_ref(),
        target.as_ref(),
        context.start_gate(),
    );
    RepairStartObservation {
        target,
        premise,
        step,
    }
}

fn render_pilot_human_summaries_from(
    classified: &[ClassifiedSeam],
    context: PilotSummaryContext<'_>,
    top: &[&ClassifiedSeam],
    observation: &RepairStartObservation,
) -> (String, String) {
    let terminal_top = &top[..top.len().min(1)];
    let markdown_top = &top[..top.len().min(context.max_seams)];
    let prerequisite = RepairPrerequisite {
        inline_target: observation
            .target
            .as_ref()
            .map(|target| target.path.as_str()),
        start_step: observation.step.as_ref(),
    };
    (
        render_pilot_summary_md_with_target(classified, context, markdown_top, prerequisite),
        render_pilot_terminal_with_target(classified, context, terminal_top, prerequisite),
    )
}

/// What the top seam's repair start needs before it can begin: a held inline
/// target (#9553) and, from the before phase's dirty-premise preflight, the
/// step pilot prints ahead of the start (#16381). A start step, when present,
/// already covers the inline target.
#[derive(Clone, Copy)]
struct RepairPrerequisite<'a> {
    inline_target: Option<&'a str>,
    start_step: Option<&'a StartStep>,
}

#[cfg(test)]
impl<'a> RepairPrerequisite<'a> {
    fn inline_only(inline_target: Option<&'a str>) -> Self {
        Self {
            inline_target,
            start_step: None,
        }
    }
}

impl RepairPrerequisite<'_> {
    /// `ripr check`'s advisory when no start may be printed at all.
    fn withheld(&self) -> Option<&str> {
        match self.start_step {
            Some(StartStep::Withheld(advisory))
            | Some(StartStep::UnsafeCommit { advisory, .. }) => Some(advisory),
            _ => None,
        }
    }
}

/// The step printed ahead of the top seam's repair start (#16381).
#[derive(Clone, Debug)]
enum StartStep {
    /// The shared copyable commit over every file the preflight names (all
    /// inside the analyzed root), plus a held inline target, and what it
    /// records in the words "commit your {subject}"
    /// ([`crate::app::commit_step_subject`], #16519).
    Commit(String, &'static str),
    /// No start is printed; `ripr check`'s advisory for the same state.
    Withheld(String),
    /// No start and no commit are printed (#16409): `git commit -- <files>`
    /// would not record `files` (the held inline target or premise files) as
    /// the user has them: staged work the worktree copy lacks would be
    /// replaced, or an untracked file would fail the commit. `advisory`
    /// names each file's reason and the read-only `inspect` command.
    UnsafeCommit {
        files: Vec<String>,
        advisory: String,
        inspect: String,
    },
}

/// The step that must precede the top seam's repair start (#16381): `ripr
/// check`'s shared `commit_prerequisite_command` over every file the start's
/// dirty-premise preflight reported plus a held inline target (once), the
/// same set `RepairRoute::commit_prerequisite` commits (#13636), or check's
/// advisory when the premise withholds the start. A file outside the root
/// withholds the start (`app::seam_start_premise`); should one reach here,
/// no commit naming it is printed. `None` when pilot offers no
/// start, the premise was not observed, or the preflight names no file. The
/// preflight names deleted files and dirty files carrying an inline
/// `#[cfg(test)]` module other than the held target too (#16408), so the
/// commit also clears those files. The exact surface check adds the
/// selected test file, out-of-surface test files, and oversized or
/// unreadable files (#16519); a symlink among them reads as a path-commit
/// hazard, so no commit is printed over it.
fn repair_start_prerequisite(
    root: &std::path::Path,
    entry: &ClassifiedSeam,
    premise: Option<&crate::app::SeamStartPremise>,
    inline_target: Option<&HeldInlineTarget>,
    gate: RepairStartVeto<'_>,
) -> Option<StartStep> {
    let held = inline_target;
    let inline_target = held.map(|target| target.path.as_str());
    repair_start_command(root, entry, gate)?;
    let premise = match premise? {
        crate::app::SeamStartPremise::Withheld(advisory)
        | crate::app::SeamStartPremise::Unreadable(advisory) => {
            return Some(StartStep::Withheld(advisory.clone()));
        }
        crate::app::SeamStartPremise::Dirty {
            files,
            commit_hazards,
        } => (files, commit_hazards),
    };
    let (premise, commit_hazards) = premise;
    // #16381: a held target whose name breaks a line can be named in no
    // printed commit or prose, and the start refuses until it is committed,
    // so the start is withheld as `ripr check` withholds it.
    if inline_target.is_some_and(crate::app::repair_attempt::breaks_line) {
        return Some(StartStep::Withheld(
            crate::app::RepairRouteRefusal::SeamRouteUnavailable {
                reason: "could not validate the prerequisites for the repair start",
            }
            .advisory(""),
        ));
    }
    // #16409: `git commit -- <files>` records each worktree copy, so staged
    // work a worktree copy lacks would be lost, an index-only change would
    // not commit, and an untracked file fails the commit. When any file the
    // commit would name (the held target or a premise file) is like that, no
    // commit and no start are printed; the staged state is shown read-only.
    let hazards: Vec<(String, crate::edit_cage::PathCommitHazard)> = held
        .and_then(|target| {
            target
                .commit_hazard
                .map(|hazard| (target.path.clone(), hazard))
        })
        .into_iter()
        .chain(commit_hazards.iter().cloned())
        .collect();
    if !hazards.is_empty() {
        return Some(unsafe_commit_step(root, &hazards));
    }
    // A held target the start refuses is committed by the same step even
    // when the premise names no other file, so every surface prints it.
    let files = merged_commit_files(premise, inline_target);
    if files.is_empty() {
        return None;
    }
    let subject = crate::app::commit_step_subject(&files);
    commit_step_command(root, &files).map(|commit| StartStep::Commit(commit, subject))
}

/// The held inline target that differs from HEAD (#9553), with why a path
/// commit of it would not record it (#16409), observed once.
#[derive(Clone, Debug, PartialEq, Eq)]
struct HeldInlineTarget {
    path: String,
    commit_hazard: Option<crate::edit_cage::PathCommitHazard>,
}

/// [`StartStep::UnsafeCommit`] for `hazards` at `root` (#16409): the shared
/// [`crate::app::path_commit_unsafe`] reasons and read-only inspect command
/// `ripr check` and the editor print for the same files (#16518).
fn unsafe_commit_step(
    root: &std::path::Path,
    hazards: &[(String, crate::edit_cage::PathCommitHazard)],
) -> StartStep {
    let root_display = crate::agent::loop_commands::bound_root(
        &crate::agent::loop_commands::root_path_display(root),
    );
    let unsafe_commit = crate::app::path_commit_unsafe(&root_display, hazards);
    StartStep::UnsafeCommit {
        advisory: unsafe_commit.advisory("ripr pilot"),
        files: unsafe_commit.files,
        inspect: unsafe_commit.inspect,
    }
}

/// The shared `commit_prerequisite_command` over `files` at the bound root,
/// or `None` when it cannot be spelled (no file, or one outside the root).
fn commit_step_command(root: &std::path::Path, files: &[String]) -> Option<String> {
    if files.iter().any(|file| is_outside_root(file)) {
        return None;
    }
    let root_display = crate::agent::loop_commands::bound_root(
        &crate::agent::loop_commands::root_path_display(root),
    );
    crate::app::commit_prerequisite_command(&root_display, files)
}

/// The premise files plus a held inline target, each once, in that order.
fn merged_commit_files(premise: &[String], inline_target: Option<&str>) -> Vec<String> {
    let mut files = premise.to_vec();
    if let Some(target) = inline_target
        && !files.iter().any(|file| file == target)
    {
        files.push(target.to_string());
    }
    files
}

/// Whether a preflight path (relative to the root, #13962) lies outside it.
fn is_outside_root(file: &str) -> bool {
    file == ".." || file.starts_with("../")
}

/// Why the commit step comes first, shared by both human surfaces.
const COMMIT_FIRST_REASON: &str = "the repair start refuses to begin while it is uncommitted";

#[cfg(test)]
pub(crate) fn render_pilot_summary_md(
    classified: &[ClassifiedSeam],
    context: PilotSummaryContext<'_>,
) -> String {
    let top = ranked_top(classified, context.max_seams, context);
    let target = top
        .first()
        .and_then(|entry| {
            uncommitted_inline_target(context.root, entry, false, context.start_gate())
        })
        .map(|target| target.path);
    render_pilot_summary_md_with_target(
        classified,
        context,
        &top,
        RepairPrerequisite::inline_only(target.as_deref()),
    )
}

fn render_pilot_summary_md_with_target(
    classified: &[ClassifiedSeam],
    context: PilotSummaryContext<'_>,
    top: &[&ClassifiedSeam],
    prerequisite: RepairPrerequisite<'_>,
) -> String {
    // The body returns from many places; every one of them passes here.
    // #17514: the same escape as the terminal summary, so a control character
    // in a path is spelled in the written report too.
    terminal_safe(line_break_names(classified, context.root).keep_on_one_line(
        render_pilot_summary_md_unescaped(classified, context, top, prerequisite),
    ))
}

fn render_pilot_summary_md_unescaped(
    classified: &[ClassifiedSeam],
    context: PilotSummaryContext<'_>,
    top: &[&ClassifiedSeam],
    prerequisite: RepairPrerequisite<'_>,
) -> String {
    let actionable_total = actionable_total(classified);
    let commands = PilotCommands::new(context);
    let actionable_scope = if language_scope_is_partial(context) {
        " in the Rust files"
    } else {
        ""
    };

    let mut out = String::new();
    out.push_str("# RIPR Pilot Summary\n\n");
    out.push_str("## What Was Inspected\n\n");
    out.push_str("- Status: `complete`\n");
    out.push_str(&format!("- Root: `{}`\n", display_path(context.root)));
    out.push_str(&format!("- Mode: `{}`\n", context.mode.as_str()));
    out.push_str(&format!("- Timeout: {}\n", timeout_budget_label(context)));
    match context.config_path {
        // #8696: the stored config path is canonical (#7652), which on
        // Windows carries the verbatim `\\?\` prefix; human surfaces route
        // through `human_path` like the check header and doctor lines.
        Some(path) => out.push_str(&format!("- Config: loaded `{}`\n", human_path(path))),
        None => out.push_str("- Config: missing; using built-in defaults\n"),
    }
    let ranked = scope_rank_label(context, top.is_empty());
    if let Some(scope) = scope_line(context, true, ranked) {
        out.push_str(&format!("- Scope: {scope}\n"));
    }
    push_changed_file_limitations(&mut out, context.current_change, true);
    // #6602: a seam limit cut the classified list before ranking, so every
    // Rust seam count below covers only the seams that were kept, and the
    // actionable count is a lower bound.
    push_inventory_evidence_limitations(&mut out, context, true);
    if let Some(bound) = context.repo_exposure_byte_bound {
        out.push_str(&format!(
            "- repo-exposure.json byte bound reached: it lists {} of {} spots ({} byte budget); ranking and `agent-seam-packets.json` cover all {}. Set `{}=0` to list every spot\n",
            bound.rendered(),
            bound.total,
            bound.budget,
            bound.total,
            crate::output::repo_exposure::PILOT_REPO_EXPOSURE_BYTES_ENV
        ));
    }
    if rust_excluded(context).is_some() {
        out.push_str("- Rust scan: not run (Rust is not enabled)\n");
    } else if no_rust_source(context) && unreadable_skips(context) == 0 {
        out.push_str("- Rust scan: not run (no Rust code found)\n");
    } else if rust_unanalyzed(context) {
        out.push_str("- Rust scan: no code analyzed\n");
    } else if let Some(limit) = context.seam_limit {
        // #5371: name how the analyzed slice was chosen. The pilot budget
        // keeps the inventory's path-order prefix plus the seams the current
        // change touches that still fit the budget (keeps_past_budget; the
        // final truncate can drop even those — on the inventory-only path
        // changed seams are added regardless of actionability), and ranking
        // reorders only that slice — so a Rust recommendation, when present,
        // is the highest-ranked seam in the slice, not necessarily of the
        // whole repository. Saying "ranked" alone overstated it.
        out.push_str(&format!(
            "- Seam limit reached: analyzed {} of {} seams, kept as the inventory's path-order \
             slice plus seams your change touches that fit the budget, then ranked by \
             actionability within that slice -- a Rust recommendation, when present, is the \
             highest-ranked seam in this slice, not of the whole repository; actionable-seam \
             and owner counts below cover this slice only\n",
            limit.analyzed, limit.total
        ));
    }
    if rust_excluded(context).is_none() && !no_rust_source(context) && !rust_unanalyzed(context) {
        if actionable_total_is_lower_bound(context) {
            out.push_str(&format!(
                "- Actionable seams{actionable_scope}: at least {}, showing up to {}\n",
                actionable_total, context.max_seams
            ));
        } else {
            out.push_str(&format!(
                "- Actionable seams{actionable_scope}: {} total, showing up to {}\n",
                actionable_total, context.max_seams
            ));
        }
    }
    // #9368: the summary says how many seams were cut, but no human surface
    // pointed at the one flag that answers "why only this many".
    if actionable_total > context.max_seams {
        out.push_str("- Pass `--max-seams N` to rank more seams.\n");
    }
    let withheld = withheld_static_limitations(classified);
    if withheld > 0 {
        out.push_str(&format!(
            "- Withheld: {} ({WITHHELD_REASON}; listed in `{}`)\n",
            withheld_count_label(withheld, context.seam_limit),
            display_path(&context.artifacts.repo_exposure_md)
        ));
    }
    if top.is_empty()
        && let Some(reason) = unranked_change_reason(context, true)
    {
        out.push_str(&format!("- Current change: {reason}\n"));
    }
    out.push('\n');

    let python_top = python_top_repair_card(context.python_first_use);
    if top.is_empty() {
        out.push_str("## Top Recommendation\n\n");
        if let Some(card) = python_top {
            push_python_repair_card_md(&mut out, card);
        } else if let Some(excluded) = rust_excluded(context) {
            out.push_str(&format!(
                "Pilot ranks Rust seams, but Rust is not enabled in `ripr.toml [languages]` ({} not analyzed). This is not a clean result; see Excluded From Pilot's Rust Seam Scan.\n\n",
                file_count_label(excluded)
            ));
        } else if let Some((route, command)) = supported_headline_route(context) {
            out.push_str(&format!(
                "Analyze the {} diff: `{command}`\n\n",
                route.language.display_name(),
            ));
            if no_rust_source(context) {
                out.push_str(
                    "Pilot found no Rust code to scan. This is not a clean result for the languages listed under Languages Outside The Rust Seam Scan.\n\n",
                );
            } else if let Some(not_analyzed) = rust_not_analyzed(context) {
                out.push_str(&format!(
                    "No Rust code was analyzed: {}. This is not a clean result for the languages listed under Languages Outside The Rust Seam Scan.\n\n",
                    not_analyzed.markdown_reason()
                ));
            } else {
                out.push_str(
                    "Pilot ranks Rust seams and found none in this repository. This is not a clean result for the languages listed under Languages Outside The Rust Seam Scan.\n\n",
                );
            }
        } else if required_routes(context).is_some() {
            if no_rust_source(context) {
                out.push_str(
                    "Pilot found no Rust code to scan. This is not a clean result for the languages listed under Languages Outside The Rust Seam Scan.\n\n",
                );
            } else if let Some(not_analyzed) = rust_not_analyzed(context) {
                out.push_str(&format!(
                    "No Rust code was analyzed: {}. This is not a clean result for the languages listed under Languages Outside The Rust Seam Scan.\n\n",
                    not_analyzed.markdown_reason()
                ));
            } else {
                out.push_str(
                    "Pilot ranks Rust seams and found none in this repository. This is not a clean result for the languages listed under Languages Outside The Rust Seam Scan.\n\n",
                );
            }
        } else if let Some(unanalyzed) = unanalyzed_only(context) {
            out.push_str(&format!(
                "None: {UNANALYZED_ONLY_VERDICT} Found: {}.\n\n",
                unanalyzed_label(unanalyzed)
            ));
        } else if unreadable_skips(context) > 0 {
            out.push_str(&format!("None ranked: {UNREADABLE_RANKING_WITHHELD}\n\n"));
        } else if let Some(not_analyzed) = rust_not_analyzed(context)
            && nothing_analyzed(context)
        {
            out.push_str(&format!("None: {}\n\n", not_analyzed.markdown_verdict()));
        } else if withheld > 0 {
            out.push_str(&format!(
                "None ranked: {} {WITHHELD_ONLY_VERDICT} Inspect them in `{}`.\n\n",
                withheld_count_label(withheld, context.seam_limit),
                display_path(&context.artifacts.repo_exposure_md)
            ));
        } else {
            out.push_str("No actionable seam was ranked by the default pilot policy.\n\n");
        }
    } else {
        out.push_str("## Top Recommendation\n\n");
        out.push_str(RANKING_ORDER_NOTE);
        out.push_str("\n\n");
        if let Some(label) = current_change_label(context, top[0]) {
            out.push_str(&format!("- Current change: {}\n", label.markdown()));
        }
        push_markdown_recommendation(&mut out, top[0], context.start_gate());
        out.push('\n');

        // A ranked seam is a gap worth reading, not a repair offer. When none
        // of them can start `ripr agent repair`, the heading must not call
        // them actionable (#4216 row 3).
        if top
            .iter()
            .any(|entry| repair_start_command(context.root, entry, context.start_gate()).is_some())
        {
            out.push_str("## Ranked Actionable Seams\n\n");
            out.push_str(RANKING_ORDER_SENTENCE);
            out.push_str("\n\n");
        } else {
            out.push_str("## Ranked Seams\n\n");
            out.push_str(RANKING_ORDER_SENTENCE);
            out.push_str("\n\n");
            out.push_str(
                "None of these seams can start a repair attempt (`ripr agent repair`); they are ranked for inspection by hand. Repair scope: `ripr agent repair --help`.\n\n",
            );
        }
        for (idx, entry) in top.iter().enumerate() {
            let in_change = context
                .current_change
                .is_some_and(|change| change.touches(entry));
            out.push_str(&format!(
                "{}. `{}` {} (`{}`) {}:{} `{}`{}\n",
                idx + 1,
                entry.seam.id().as_str(),
                entry.class.plain_label(),
                entry.class.as_str(),
                display_path(entry.seam.file()),
                entry.seam.display_line(),
                entry.seam.kind().as_str(),
                if in_change {
                    " (in your current change)"
                } else {
                    ""
                }
            ));
            out.push_str(&format!("   - Owner: `{}`\n", entry.seam.owner()));
            // Ranking spreads the list across owners (#5770); say once, on
            // the owner's first pick, what else it stands for, so the owner's
            // other seams stay visible.
            let same_owner = |shown: &&ClassifiedSeam| -> bool {
                shown.seam.file() == entry.seam.file() && shown.seam.owner() == entry.seam.owner()
            };
            let first_of_owner = top.iter().position(same_owner) == Some(idx);
            let unlisted = actionable_in_owner(classified, entry)
                .saturating_sub(top.iter().filter(|shown| same_owner(shown)).count());
            if first_of_owner && unlisted > 0 {
                out.push_str(&format!(
                    "   - Also in this function: {}{} more actionable {} not listed here\n",
                    if context.seam_limit.is_some() {
                        "at least "
                    } else {
                        ""
                    },
                    unlisted,
                    if unlisted == 1 { "seam" } else { "seams" }
                ));
            }
            out.push_str(&format!("   - Why: {}\n", why_line(entry)));
            out.push_str(&format!(
                "   - Related test present: {}\n",
                yes_no(!entry.evidence.related_tests.is_empty())
            ));
            out.push_str(&format!(
                "   - Suggested assertion present: {}\n",
                yes_no(suggested_assertion_for_classified_seam(entry).is_some())
            ));
            out.push('\n');
        }
    }

    if let Some(first_use) = context
        .python_first_use
        .filter(|first_use| !python_preview_is_unscanned(context, first_use))
    {
        push_python_first_use_md(&mut out, first_use);
    }
    push_declined_rust_files_md(&mut out, declined_rust_files(context));
    push_unparsed_rust_files_md(&mut out, unparsed_rust_files(context));
    if let Some(excluded) = rust_excluded(context) {
        push_rust_exclusion_md(&mut out, excluded);
    }
    let unranked_languages = unanalyzed_languages(context);
    let disclosed_routes = disclosure_routes(context).unwrap_or_default();
    if !disclosed_routes.is_empty() || !unranked_languages.is_empty() {
        push_language_routes_md(
            &mut out,
            disclosed_routes,
            unranked_languages,
            scope_is_incomplete(context),
        );
    }

    out.push_str("## Outputs\n\n");
    out.push_str(&format!(
        "- Repo exposure JSON: `{}`\n",
        display_path(&context.artifacts.repo_exposure_json)
    ));
    out.push_str(&format!(
        "- Repo exposure Markdown: `{}`\n",
        display_path(&context.artifacts.repo_exposure_md)
    ));
    out.push_str(&format!(
        "- Agent seam packets: `{}`\n",
        display_path(&context.artifacts.agent_seam_packets_json)
    ));
    out.push_str(&format!(
        "- Pilot summary JSON: `{}`\n\n",
        display_path(&context.artifacts.pilot_summary_json)
    ));

    out.push_str("## Next Commands\n\n");
    let repair = top
        .first()
        .and_then(|entry| repair_start_command(context.root, entry, context.start_gate()));
    // One ordinary route (#3906): when the top seam can be repaired, the
    // repair transaction replaces the manual before/after snapshot pair.
    let routes = next_language_routes(context, top.is_empty(), withheld);
    let python_card = python_top_repair_card(context.python_first_use).filter(|_| top.is_empty());
    let python_first_pr = python_card_first_pr_command(context.root);
    let python_verify = python_card.and_then(PythonRepairCard::one_line_verify_display);
    let markdown_commit = match prerequisite.start_step {
        Some(StartStep::Commit(commit, subject)) => Some((commit.clone(), *subject)),
        _ => None,
    };
    // #16381: check's advisory replaces a start no commit can clear.
    if repair.is_some()
        && let Some(advisory) = prerequisite.withheld()
    {
        out.push_str(&format!("{}.\n", capitalized(advisory)));
        return out;
    }
    let next_commands: Vec<&String> = match (repair.as_ref(), routes) {
        (Some(command), _) => {
            let scope = top
                .first()
                .map(|entry| repair_edit_scope(entry))
                .unwrap_or_default();
            if let Some((commit, subject)) = markdown_commit.as_ref() {
                // #16381: the printed start refuses this dirty premise, so
                // its commit leads the block, ahead of the start.
                out.push_str(&format!(
                    "Commit your {subject} first ({COMMIT_FIRST_REASON}), then start the repair transaction for the top seam, add one focused test {scope}, and run the `continue --attempt ...` command it prints:\n\n",
                ));
                vec![commit, command]
            } else {
                if let Some(file) = prerequisite.inline_target {
                    out.push_str(&format!(
                        "Before starting the repair: if `{file}` has uncommitted edits, commit or stash them; the repair start refuses a target file that differs from HEAD.\n\n",
                    ));
                }
                out.push_str(&format!(
                    "Start the repair transaction for the top seam, add one focused test {scope}, then run the `continue --attempt ...` command it prints:\n\n",
                ));
                vec![command]
            }
        }
        // #3906: with no Rust seams, the repo-exposure snapshot pair would
        // only report that no seams moved. Route to the diff-first check that
        // analyzes the languages pilot did not rank.
        // rc rehearsal (py-pricing): a Python repair card is the top
        // recommendation, so the next commands follow its route; `ripr check`
        // would only lead back to pilot.
        (None, _) if python_card.is_some() => match python_card {
            Some(card) => {
                let edit = format!(
                    "{} `{}` in `{}` (test files only)",
                    capitalized(repair_action_label(&card.repair_action)),
                    card.suggested_test_name,
                    card.line_break_names.spell_in(&card.suggested_test_file)
                );
                let (run_check, its) = if python_verify.is_some() {
                    ("run the card's verify command".to_string(), "its")
                } else {
                    (
                        format!("run a project test ({NO_VERIFIED_COMMAND})"),
                        "the card's",
                    )
                };
                match card.receipt_command.as_ref() {
                    Some(receipt) => {
                        out.push_str(&format!(
                            "{edit}, then {run_check} and {its} receipt command:\n\n"
                        ));
                        python_verify.iter().chain([receipt]).collect()
                    }
                    None => {
                        out.push_str(&format!(
                            "Run `ripr first-pr` before the test edit: it names this gap's receipt command (run any regeneration command it prints first). Then {} `{}` in `{}` (test files only), {run_check}, and run that receipt command:\n\n",
                            repair_action_label(&card.repair_action),
                            card.suggested_test_name,
                            card.line_break_names.spell_in(&card.suggested_test_file)
                        ));
                        std::iter::once(&python_first_pr)
                            .chain(python_verify.as_ref())
                            .collect()
                    }
                }
            }
            None => Vec::new(),
        },
        // #5205: see the terminal renderer: check honors the same config,
        // so only the config edit unblocks Rust ranking.
        (None, _) if rust_excluded(context).is_some() => {
            out.push_str("To rank Rust seams:\n\n");
            out.push_str(&format!("- {}\n", capitalized(RUST_EXCLUDED_GUIDANCE)));
            return out;
        }
        (None, Some(routes)) => {
            let commands = PilotLanguageRoutes::commands(routes);
            if commands.is_empty() {
                match PilotLanguageRoutes::blocked_route_text(routes) {
                    Some(route) => out.push_str(&format!("{route}\n")),
                    None => {
                        out.push_str(&no_language_command_close(
                            context,
                            NO_LANGUAGE_ROUTE_COMMAND,
                        ));
                        out.push('\n');
                    }
                }
                return out;
            }
            if let Some(close) = unranked_change_close(context) {
                out.push_str(&close);
                out.push_str("\n\n");
            }
            out.push_str(
                "Analyze the changed code in the languages outside the Rust seam scan with the diff-first check:\n\n",
            );
            commands
        }
        (None, None) if nothing_analyzed(context) => {
            push_not_analyzed_next(&mut out, context);
            return out;
        }
        (None, None) if unanalyzed_only(context).is_some() => {
            out.push_str(&no_language_command_close(
                context,
                NO_ANALYZED_LANGUAGE_COMMAND,
            ));
            out.push('\n');
            return out;
        }
        // #5497: with every seam withheld there is no gap to test, so the
        // snapshot pair would only measure an edit nobody was asked to make.
        // #13624: nothing was ranked because a path was unreadable, so there is
        // no edit to measure; the recovery is read access, not a snapshot pair.
        (None, None) if top.is_empty() && unreadable_skips(context) > 0 => {
            out.push_str(UNREADABLE_NEXT);
            out.push('\n');
            return out;
        }
        (None, None) if top.is_empty() && withheld > 0 => {
            out.push_str(&withheld_only_next(context));
            out.push('\n');
            return out;
        }
        (None, None)
            if can_follow_language_routes(context, top.is_empty(), withheld)
                && !unranked_languages.is_empty() =>
        {
            out.push_str(&no_language_command_close(
                context,
                NO_ANALYZED_LANGUAGE_COMMAND,
            ));
            out.push('\n');
            return out;
        }
        (None, None)
            if top.is_empty()
                && language_scope_is_partial(context)
                && !scope_is_incomplete(context) =>
        {
            push_empty_ranking_follow_up(&mut out, context);
            return out;
        }
        (None, None) => {
            if let Some(close) = scope_incomplete_close(context) {
                out.push_str(&close);
                out.push('\n');
                return out;
            }
            // #16534: nothing ranked, so no focused test was named and the
            // snapshot pair would only measure an edit nobody was asked to
            // make. Close the way the terminal does: checked-clean, cut
            // scope, declined Rust files or the changed-code check route.
            if top.is_empty() {
                push_empty_ranking_follow_up(&mut out, context);
                return out;
            }
            match top.first() {
                Some(entry)
                    if targeted_test_brief_outline_for_classified_seam(entry)
                        .is_not_applicable() =>
                {
                    out.push_str(&format!(
                        "No repair attempt is available for the top seam. Next, {}, then rerun repo exposure and compare the snapshots:\n\n",
                        no_repair_target_hand_step(entry)
                    ));
                }
                _ => out.push_str(
                    "After adding one focused test, rerun repo exposure and compare the snapshots:\n\n",
                ),
            }
            let mut steps = Vec::new();
            if let Some(before) = &commands.before_snapshot {
                out.push_str(
                    "`repo-exposure.json` was cut (byte-bounded or seam-limited), so it is not a comparable baseline. Capture a full baseline before editing, then compare:\n\n```bash\n",
                );
                out.push_str(before);
                out.push_str("\n```\n\n");
                steps.push(&commands.after_snapshot);
            } else {
                steps.push(&commands.after_snapshot);
            }
            steps.push(&commands.outcome);
            steps
        }
    };
    out.push_str(super::command_shell_disclosure());
    out.push_str("```bash\n");
    for command in &next_commands {
        out.push_str(command);
        out.push('\n');
    }
    out.push_str("```\n");
    let mut unavailable: Vec<&String> = Vec::new();
    let mut translations: Vec<String> = Vec::new();
    let mut any_translated = false;
    for command in next_commands {
        match powershell_form(command) {
            PowershellForm::Translated(line) => {
                any_translated = true;
                translations.push(line);
            }
            PowershellForm::SameAsBash => translations.push(command.clone()),
            PowershellForm::Unavailable => unavailable.push(command),
        }
    }
    // Only fence translations that exist; a compound command under-emits to a
    // disclosure naming the bash form instead of an invalid translation. The
    // fence is the whole sequence, so it carries unchanged lines too, and is
    // omitted when every line runs unchanged in PowerShell.
    if any_translated {
        out.push_str("\n```powershell\n");
        for line in &translations {
            out.push_str(line);
            out.push('\n');
        }
        out.push_str("\n```\n");
    }
    for command in unavailable {
        out.push_str(&format!(
            "{}: `{command}`\n",
            crate::output::markdown::POWERSHELL_UNAVAILABLE_DISCLOSURE
        ));
    }
    out
}

#[cfg(test)]
pub(crate) fn render_pilot_terminal(
    classified: &[ClassifiedSeam],
    context: PilotSummaryContext<'_>,
) -> String {
    let top = ranked_top(classified, 1, context);
    let target = top
        .first()
        .and_then(|entry| {
            uncommitted_inline_target(context.root, entry, false, context.start_gate())
        })
        .map(|target| target.path);
    render_pilot_terminal_with_target(
        classified,
        context,
        &top,
        RepairPrerequisite::inline_only(target.as_deref()),
    )
}

/// The pilot terminal summary. Repository paths and function names reach it
/// verbatim (gap row, "Next, by hand"), so the finished text goes through the
/// same [`terminal_safe`] escape as `ripr check` (#14285). Lines already
/// escaped where they are built stay unchanged: the escape is idempotent. The
/// Markdown summary is a written artifact and keeps its own rendering.
fn render_pilot_terminal_with_target(
    classified: &[ClassifiedSeam],
    context: PilotSummaryContext<'_>,
    top: &[&ClassifiedSeam],
    prerequisite: RepairPrerequisite<'_>,
) -> String {
    terminal_safe(line_break_names(classified, context.root).keep_on_one_line(
        render_pilot_terminal_unescaped(classified, context, top, prerequisite),
    ))
}

/// The repository names a pilot report can quote that hold a line break.
fn line_break_names(classified: &[ClassifiedSeam], root: &std::path::Path) -> LineBreakNames {
    let mut names = LineBreakNames::default();
    for entry in classified {
        names.add_path(root, entry.seam.file());
        for test in &entry.evidence.related_tests {
            names.add_path(root, &test.file);
        }
    }
    names
}

fn render_pilot_terminal_unescaped(
    classified: &[ClassifiedSeam],
    context: PilotSummaryContext<'_>,
    top: &[&ClassifiedSeam],
    prerequisite: RepairPrerequisite<'_>,
) -> String {
    let commands = PilotCommands::new(context);
    let unscanned = unanalyzed_routes(context);
    let unranked_languages = unanalyzed_languages(context);

    let mut out = String::new();
    out.push_str("RIPR pilot complete.\n\n");
    out.push_str("Inspected:\n");
    out.push_str(&format!("  root: {}\n", display_path(context.root)));
    out.push_str(&format!("  mode: {}\n", context.mode.as_str()));
    match context.config_path {
        // #8696: same human-path rule as the markdown summary — the
        // canonical `source_path` must not leak the verbatim `\\?\` prefix.
        Some(path) => out.push_str(&format!("  config: loaded {}\n", human_path(path))),
        None => out.push_str("  config: missing, using built-in defaults\n"),
    }
    out.push_str(&format!("  timeout: {}\n", timeout_budget_label(context)));
    let ranked = terminal_rank_label(scope_rank_label(context, top.is_empty()));
    if let Some(scope) = scope_line(context, false, ranked) {
        out.push_str(&format!("  scope: {scope}\n"));
    }
    push_changed_file_limitations(&mut out, context.current_change, false);
    // #5497: the terminal is where most users read the empty ranking, so it
    // states the seam limit too; a gap past the cut was never classified.
    if let Some(limit) = context.seam_limit {
        out.push_str(&format!(
            "  limit reached: checked {} of {} spots in the code\n",
            limit.analyzed, limit.total
        ));
    }
    push_inventory_evidence_limitations(&mut out, context, false);
    // #12108: the terminal states the byte cut too, as JSON and Markdown do.
    if let Some(bound) = context.repo_exposure_byte_bound {
        out.push_str(&format!(
            "  repo-exposure.json byte bound reached: lists {} of {} spots; set {}=0 to list every spot\n",
            bound.rendered(),
            bound.total,
            crate::output::repo_exposure::PILOT_REPO_EXPOSURE_BYTES_ENV
        ));
    }
    // #15278: the total is the inventory's, so it says its actual language
    // scope beside a `ripr check` count of the change, and the hint says where
    // `--max-seams` adds entries: the terminal always shows one.
    // #9368: the terminal shows the top 1 seam; without the total and a
    // pointer to the ranked list, one unexplained pick out of an undisclosed
    // count reads as arbitrariness on large repos. The lower-bound predicate
    // mirrors the JSON summary (#6739): a seam limit cut the classified
    // seams, and declined Rust files emitted no probe shapes, so either way
    // the terminal total understates the repo.
    let actionable = actionable_total(classified);
    if actionable >= 1 {
        let totals = if actionable_total_is_lower_bound(context) {
            format!("at least {actionable}")
        } else {
            format!("{actionable}")
        };
        let noun = if actionable == 1 { "gap" } else { "gaps" };
        let ranking_scope = if !language_scope_is_partial(context) {
            "in the whole repo".to_string()
        } else if unscanned.is_empty() && unranked_languages.is_empty() {
            "in the Rust files".to_string()
        } else {
            format!(
                "in the Rust files; {}",
                unscanned_scope_note(&unscanned, unranked_languages)
            )
        };
        if actionable > 1 {
            out.push_str(&format!(
                "  {totals} {noun} to fix {ranking_scope} (`ripr check` counts only your change); showing the top 1 (the ranked list is in {brief}; --max-seams N lists more there)\n",
                brief = display_path(&context.artifacts.pilot_summary_md)
            ));
        } else if !language_scope_is_partial(context) {
            out.push_str(&format!("  {totals} {noun} to fix; showing it\n"));
        } else {
            out.push_str(&format!(
                "  {totals} {noun} to fix {ranking_scope}; showing the gap\n"
            ));
        }
    }
    let withheld = withheld_static_limitations(classified);
    if withheld > 0 {
        out.push_str(&format!(
            "  withheld: {} ({WITHHELD_REASON})\n",
            withheld_count_label(withheld, context.seam_limit)
        ));
    }
    if top.is_empty()
        && let Some(reason) = unranked_change_reason(context, false)
    {
        out.push_str(&format!("  current change: {reason}\n"));
    }
    out.push('\n');

    let no_repair_target = if let Some(entry) = top.first() {
        let outline = targeted_test_brief_outline_for_classified_seam(entry);
        out.push_str("Top recommendation:\n");
        let change_label = current_change_label(context, entry);
        let in_change = matches!(change_label, Some(CurrentChangeLabel::PartOfChange { .. }));
        out.push_str(&format!(
            "  {}\n",
            terminal_pick_note(entry.class, in_change)
        ));
        if let Some(label) = change_label {
            out.push_str(&format!("  current change: {}\n", label.terminal()));
        }
        // The id leads the line, as it does in the Markdown sibling
        // (`render_helpers::push_markdown_recommendation`). Until this was
        // added, the terminal was the only one of the three pilot renderers
        // that dropped it, so a user who ran `ripr pilot` and read the screen
        // had no way to reach `ripr agent repair --seam-id <id>` — the step the
        // README names next — without opening a written artifact.
        out.push_str(&format!(
            "  gap {}: {}:{} {} ({}; {})\n",
            entry.seam.id().as_str(),
            display_path(entry.seam.file()),
            entry.seam.display_line(),
            terminal_owner(entry),
            terminal_kind_label(entry.seam.kind()),
            terminal_grip_phrase(entry.class)
        ));
        out.push_str(&format!("  why it matters: {}\n", terminal_why_line(entry)));
        if outline.is_not_applicable() {
            match unreached_owner_name(entry) {
                // #15278: no test calls the function, so the first step is a
                // test that does; "no test file to use" would misdirect.
                Some(name) => out.push_str(&format!(
                    "  test to add: one that calls `{name}` and {}; ripr will not write it, because no test reaches this code to build on\n",
                    unreached_check_phrase(entry.seam.expected_sink())
                )),
                None => match super::render_helpers::missing_route_evidence(entry) {
                    Some(needed) => out.push_str(&format!(
                        "  test to add: none that ripr can shape yet: it still needs {needed}; add one by hand\n"
                    )),
                    None => out.push_str(&format!(
                        "  test to add: {TERMINAL_NO_REPAIR_TARGET_TEST}\n"
                    )),
                },
            }
        } else {
            out.push_str(&format!(
                "  test to add: a test such as {} in {}\n",
                outline.suggested_name,
                display_path_text(&outline.suggested_file)
            ));
        }
        if let Some(value) = outline.candidate_value.as_ref() {
            out.push_str(&format!("  candidate value: {value}\n"));
        }
        // #20589: without a target, `test to add` above already says what the
        // test needs, so the internal `not_applicable` value is not printed.
        if !outline.is_not_applicable() {
            push_assertion_shape(
                &mut out,
                &outline.assertion_shape,
                outline.assertion_drafted,
            );
        }
        // Only a seam that passes the fail-closed repair-packet flip gets the
        // paste-ready command. Route readiness alone is weaker: a ready seam
        // can still be ineligible, and offering a repair transaction there
        // would promise a target `agent repair` refuses. The closing block
        // uses the same builder, so the two lines cannot disagree (#3906).
        let repair_command = repair_start_command(context.root, entry, context.start_gate());
        if let (Some(_), Some(advisory)) = (repair_command.as_deref(), prerequisite.withheld()) {
            // #16381: no commit clears this premise, so no start is shown.
            out.push_str(&format!("  repair this gap: {advisory}\n"));
        } else if let Some(command) = repair_command.as_deref() {
            // #16381: no runnable start ahead of the step it needs.
            match prerequisite.start_step {
                Some(StartStep::Commit(commit, subject)) => {
                    out.push_str(&format!(
                        "  commit your {subject} first ({COMMIT_FIRST_REASON}): {commit}\n"
                    ));
                    if let Some(form) = crate::output::markdown::powershell_text_variant(commit) {
                        out.push_str(&format!("  (PowerShell) {form}\n"));
                    }
                }
                Some(StartStep::Withheld(_) | StartStep::UnsafeCommit { .. }) | None => {}
            }
            out.push_str(&format!("  repair this gap: {command}\n"));
            if let Some(form) = crate::output::markdown::powershell_text_variant(command) {
                out.push_str(&format!("  (PowerShell) {form}\n"));
            }
        } else if !outline.is_not_applicable() {
            // The focused test above is a suggestion, not a repair offer. Say
            // so on the screen, so the README's "run the `ripr agent repair`
            // command pilot prints" is not left waiting for a command that
            // will never appear. When configuration turned the gap's class
            // off for agent results (#18941), say that instead of the
            // generic line: the reader can change it.
            if configured_off_gap(entry, context.start_gate()) {
                out.push_str(&format!(
                    "  repair this gap: {}\n",
                    configured_off_start_note(entry)
                ));
            } else if no_test_path_gap(entry, context.start_gate()) {
                out.push_str(&format!("  repair this gap: {NO_TEST_PATH_START_NOTE}\n"));
            } else {
                out.push_str(&format!(
                    "  repair this gap: {TERMINAL_NO_REPAIR_START_LINE}\n"
                ));
            }
        }
        // #11292: the top gap has no repair route. When no gap in the whole
        // list has one either, say so, so one gap's "no test file" line is not
        // read as bad luck with the pick, and name the real remedy.
        // A configured-off top gap already states its own cause above; the
        // generic note would say no gap has a route when the setting is the
        // reason (#18941).
        if repair_command.is_none()
            && !configured_off_gap(entry, context.start_gate())
            && !no_test_path_gap(entry, context.start_gate())
            && routable_total(classified, context.start_gate()) == 0
        {
            out.push_str(&format!("  repair route: {NO_ROUTABLE_GAP_NOTE}\n"));
        }
        out.push('\n');
        outline.is_not_applicable()
    } else if let Some(card) = python_top_repair_card(context.python_first_use) {
        out.push_str("Top recommendation:\n");
        push_python_repair_card_terminal(&mut out, card);
        out.push('\n');
        false
    } else if let Some(excluded) = rust_excluded(context) {
        // #5205: the exclusion explains the empty ranking, so it outranks
        // the routed-languages pointer; those sections still render below.
        out.push_str("Top recommendation:\n");
        out.push_str(&format!(
            "  none: pilot scans Rust, but Rust is turned off in ripr.toml [languages] ({} not scanned); see below\n\n",
            file_count_label(excluded)
        ));
        false
    } else if let Some((route, command)) = supported_headline_route(context) {
        out.push_str("Top recommendation:\n");
        out.push_str(&format!(
            "  analyze the {} diff: {command}\n",
            route.language.display_name(),
        ));
        if let Some(not_analyzed) = rust_not_analyzed(context) {
            out.push_str(&format!(
                "  {}; see the other languages below\n",
                not_analyzed.reason()
            ));
        } else if !no_rust_source(context) {
            out.push_str(
                "  (pilot found no gaps in the Rust code it checked; see the other languages below)\n",
            );
        }
        out.push('\n');
        false
    } else if required_routes(context).is_some() {
        out.push_str("Top recommendation:\n");
        if no_rust_source(context) {
            out.push_str(
                "  none: pilot found no Rust code to scan; see the other languages below\n\n",
            );
        } else if let Some(not_analyzed) = rust_not_analyzed(context) {
            out.push_str(&format!(
                "  none: {}; see the other languages below\n\n",
                not_analyzed.reason()
            ));
        } else {
            out.push_str(
                "  none: pilot found no gaps in the Rust code it checked; see the other languages below\n\n",
            );
        }
        false
    } else if let Some(unanalyzed) = unanalyzed_only(context) {
        out.push_str("Top recommendation:\n");
        out.push_str(&format!(
            "  none: {UNANALYZED_ONLY_VERDICT}\n  found: {}\n\n",
            unanalyzed_label(unanalyzed)
        ));
        false
    } else if unreadable_skips(context) > 0 {
        out.push_str("Top recommendation:\n");
        out.push_str(&format!("  none ranked: {UNREADABLE_RANKING_WITHHELD}\n\n"));
        false
    } else if let Some(not_analyzed) = rust_not_analyzed(context)
        && nothing_analyzed(context)
    {
        out.push_str("Top recommendation:\n");
        out.push_str(&format!("  none: {}\n\n", not_analyzed.verdict()));
        false
    } else if withheld > 0 {
        out.push_str("Top recommendation:\n");
        out.push_str(&format!(
            "  none ranked: {} {WITHHELD_ONLY_VERDICT}\n  inspect: {}\n\n",
            withheld_count_label(withheld, context.seam_limit),
            display_path(&context.artifacts.repo_exposure_md)
        ));
        false
    } else {
        out.push_str("Top recommendation:\n");
        out.push_str("  none ranked by the default pilot policy\n\n");
        false
    };

    // A `no_python_findings` preview next to a "Not scanned" Python route reads
    // as a clean bill for code pilot never read (#11297); the route block says
    // "not scanned" instead.
    if let Some(first_use) = context
        .python_first_use
        .filter(|first_use| !python_preview_is_unscanned(context, first_use))
    {
        push_python_first_use_terminal(&mut out, first_use);
    }
    push_declined_rust_files_terminal(&mut out, declined_rust_files(context));
    push_unparsed_rust_files_terminal(&mut out, unparsed_rust_files(context));
    if let Some(excluded) = rust_excluded(context) {
        push_rust_exclusion_terminal(&mut out, excluded);
    }
    let routes = next_language_routes(context, top.is_empty(), withheld);
    if !unscanned.is_empty() || !unranked_languages.is_empty() {
        push_language_routes_terminal(
            &mut out,
            &unscanned,
            unranked_languages,
            scope_is_incomplete(context),
        );
    }

    out.push_str("Full report (Markdown):\n");
    out.push_str(&format!(
        "  {}\n",
        display_path(&context.artifacts.pilot_summary_md)
    ));
    out.push_str("Machine-readable (JSON):\n");
    out.push_str(&format!(
        "  {} (scope and counts)\n",
        display_path(&context.artifacts.pilot_summary_json)
    ));
    out.push_str(&format!(
        "  {} (ranked seam handoff)\n\n",
        display_path(&context.artifacts.agent_seam_packets_json)
    ));
    if let Some(command) = top
        .first()
        .and_then(|entry| repair_start_command(context.root, entry, context.start_gate()))
    {
        if let Some(advisory) = prerequisite.withheld() {
            out.push_str(&format!("Next:\n  {advisory}\n"));
            return out;
        }
        out.push_str("Next, in order:\n");
        if let Some(StartStep::Commit(commit, subject)) = prerequisite.start_step {
            out.push_str(&format!(
                "  Before step 1, commit your {subject} ({COMMIT_FIRST_REASON}):\n     {commit}\n"
            ));
            if let Some(form) = crate::output::markdown::powershell_text_variant(commit) {
                out.push_str(&format!("     (PowerShell) {form}\n"));
            }
        } else if let Some(file) = prerequisite.inline_target {
            out.push_str(&dirty_target_precondition(file));
            out.push('\n');
        }
        out.push_str(&format!("  1. {command}\n"));
        if let Some(form) = crate::output::markdown::powershell_text_variant(&command) {
            out.push_str(&format!("     (PowerShell) {form}\n"));
        }
        out.push_str(&format!(
            "  2. add the focused test named above {}\n",
            top.first()
                .map(|entry| repair_edit_scope(entry))
                .unwrap_or_default()
        ));
        out.push_str("  3. run the `continue --attempt ...` command that step 1 prints\n");
        out.push_str(
            "  (if you redirect stdout or stderr, write it outside the repository for both commands. Only step 1 supports redirecting under target/ripr/)\n",
        );
        return out;
    }
    // rc rehearsal (py-pricing): with no Rust seam but a Python repair card,
    // the card is the top recommendation, so the closing block names the
    // card's route, not `ripr check`, which only leads back here.
    if top.is_empty()
        && let Some(card) = python_top_repair_card(context.python_first_use)
    {
        let edit = format!(
            "{} {} in {} (test files only): {}",
            repair_action_label(&card.repair_action),
            card.suggested_test_name,
            card.line_break_names.spell_in(&card.suggested_test_file),
            card.suggested_assertion
        );
        let verify = card
            .one_line_verify_display()
            .unwrap_or_else(|| format!("run a project test ({NO_VERIFIED_COMMAND})"));
        out.push_str("Next, in order:\n");
        if let Some(receipt) = card.receipt_command.as_deref() {
            out.push_str(&format!("  1. {edit}\n"));
            out.push_str(&format!("  2. {verify}\n"));
            out.push_str(&format!("  3. {receipt}\n"));
        } else {
            out.push_str(&format!(
                "  1. {} (names this gap's receipt command; run any regeneration command it prints first)\n",
                python_card_first_pr_command(context.root)
            ));
            out.push_str(&format!("  2. {edit}\n"));
            out.push_str(&format!("  3. {verify}\n"));
            out.push_str("  4. run the receipt command step 1 printed\n");
        }
        return out;
    }
    // #5205: Rust files exist but Rust is disabled, so no seam could rank.
    // Routing to `ripr check` would loop (check honors the same config);
    // the only unblock is the config edit.
    if rust_excluded(context).is_some() {
        out.push_str("Next, to scan Rust code:\n");
        out.push_str(&format!("  {}\n", capitalized(RUST_EXCLUDED_GUIDANCE)));
        return out;
    }
    if let Some(routes) = routes {
        let commands = PilotLanguageRoutes::commands(routes);
        if let (true, Some(route)) = (
            commands.is_empty(),
            PilotLanguageRoutes::blocked_route_text(routes),
        ) {
            out.push_str(&format!("Next: {route}\n"));
        } else if commands.is_empty() {
            out.push_str(&no_language_command_close(
                context,
                NO_LANGUAGE_ROUTE_COMMAND,
            ));
            out.push('\n');
        } else {
            if let Some(close) = unranked_change_close(context) {
                out.push_str(&close);
                out.push('\n');
            }
            out.push_str("Next, analyze the changed code in these languages:\n");
            for command in commands {
                out.push_str(&format!("  {command}\n"));
            }
        }
        return out;
    }
    if nothing_analyzed(context) {
        push_not_analyzed_next(&mut out, context);
        return out;
    }
    if unanalyzed_only(context).is_some() {
        out.push_str(&no_language_command_close(
            context,
            NO_ANALYZED_LANGUAGE_COMMAND,
        ));
        out.push('\n');
        return out;
    }
    if top.is_empty() && unreadable_skips(context) > 0 {
        out.push_str(UNREADABLE_NEXT);
        out.push('\n');
        return out;
    }
    if top.is_empty() && withheld > 0 {
        out.push_str(&withheld_only_next(context));
        out.push('\n');
        return out;
    }
    if let Some(close) = scope_incomplete_close(context) {
        out.push_str(&close);
        out.push('\n');
        return out;
    }
    if can_follow_language_routes(context, top.is_empty(), withheld)
        && !unranked_languages.is_empty()
    {
        out.push_str(&no_language_command_close(
            context,
            NO_ANALYZED_LANGUAGE_COMMAND,
        ));
        out.push('\n');
        return out;
    }
    if let Some(entry) = top.first().filter(|_| no_repair_target) {
        out.push_str(&format!(
            "Next, by hand: {}, then compare against this run:\n",
            no_repair_target_hand_step(entry)
        ));
    } else if !top.is_empty() {
        out.push_str(
            "Next, by hand: add the focused test named above, then compare against this run:\n",
        );
    } else {
        push_empty_ranking_follow_up(&mut out, context);
        return out;
    }
    if let Some(before) = &commands.before_snapshot {
        out.push_str(
            "  repo-exposure.json was cut (byte-bounded or seam-limited); capture a full baseline before editing:\n",
        );
        out.push_str(&format!("  {before}\n"));
        // The two capture commands differ only in the file they write.
        out.push_str("  then, with the test added:\n");
    }
    out.push_str(&format!("  {}\n", commands.after_snapshot));
    out.push_str(&format!("  {}\n", commands.outcome));
    out
}

/// Nothing was ranked, so no focused test was named. Keep the existing
/// Rust limitation/current-change recovery when no language route can lead.
fn push_empty_ranking_follow_up(out: &mut String, context: PilotSummaryContext<'_>) {
    // #20892: lifting a limit or splitting a file never checks a changed file
    // pilot does not rank, so its check comes first.
    let unranked_change = unranked_change_close(context);
    if let Some(close) = &unranked_change {
        out.push_str(close);
        out.push('\n');
    }
    match context.seam_limit {
        Some(limit) => out.push_str(&format!(
            "No gap was found in the {} spots checked, but {} of {} were not checked and may hold gaps: raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT, then rerun `ripr pilot`.\n",
            limit.analyzed,
            limit.total.saturating_sub(limit.analyzed),
            limit.total
        )),
        None if !declined_rust_files(context).is_empty() && rust_unanalyzed(context) => out.push_str(
            "The Rust files listed above were not checked and may hold gaps: split them as described, then rerun `ripr pilot`.\n",
        ),
        None if !declined_rust_files(context).is_empty() => out.push_str(
            "No gap was found in the files ripr could read, but the Rust files listed above were not checked and may hold gaps: split them as described, then rerun `ripr pilot`.\n",
        ),
        None if !unparsed_rust_files(context).is_empty() => out.push_str(
            "No gap was found in the files ripr could read, but the Rust files listed above do not parse and may hold gaps: if `cargo check` fails on them, fix them, then rerun `ripr pilot`.\n",
        ),
        // #15278: no ranked gap is not "no test to add" while check
        // reports a gap on the change.
        None => match change_check_follow_up(context) {
            // The line above already says to run and follow that check.
            _ if unranked_change.is_some() => {}
            Some((CheckFollowUp::ReadsOpen(_), check)) => out.push_str(&format!(
                "Pilot ranked no gap, but `ripr check` reads your changed code as a gap or cannot tell: run `{check}` and follow its next step.\n"
            )),
            Some((CheckFollowUp::Unconfirmed, check)) => out.push_str(&format!(
                "Pilot ranked no gap, but ripr could not confirm what `ripr check` reads for your changed code: run `{check}` and follow its next step.\n"
            )),
            // #20773: code skipped only for its file name was never checked.
            None => match naming_skip_recovery(context) {
                Some(recovery) => out.push_str(&format!(
                    "No gap was found in the files ripr checked, but it skipped others because their path looks generated. {recovery} Then rerun `ripr pilot`.\n"
                )),
                None => out.push_str(
                    "No gap was found, so there is no test to add; rerun `ripr pilot` after the code or its tests change.\n",
                ),
            },
        },
    }
}

/// The inline repair target file whose copy differs from HEAD in the index or
/// the worktree, when the top seam's repair edits an inline test module (#9553).
/// The decision reads the file's own state through the edit cage's predicate,
/// the same one the repair start's baseline capture enforces, so a staged-only
/// difference is named too and pilot does not fork its own check. The predicate
/// fails open (`None`) whenever the answer is not positively established.
fn uncommitted_inline_target(
    root: &std::path::Path,
    entry: &ClassifiedSeam,
    with_hazard: bool,
    gate: RepairStartVeto<'_>,
) -> Option<HeldInlineTarget> {
    repair_start_command(root, entry, gate)?;
    let path = repair_inline_target_file(entry)?;
    let held = crate::edit_cage::inline_target_uncommitted(root, &path, with_hazard)?;
    Some(HeldInlineTarget {
        path,
        commit_hazard: held.commit_hazard,
    })
}

/// Precondition printed ahead of the repair steps when `file`, the inline test
/// module the repair edits, differs from HEAD: the repair start refuses that
/// file when its worktree or index copy differs.
fn dirty_target_precondition(file: &str) -> String {
    format!(
        "  Before step 1: if `{file}` has uncommitted edits, commit or stash them; the repair start refuses a target file that differs from HEAD."
    )
}

/// What pilot's ranking covers: change-first when there is a current change,
/// else the analyzed repository scope (with the reason when the change could
/// not be loaded). `None` when change data was not collected. `ranked` names the
/// seam owners the scope line claims were ranked; it must match what the
/// recommendation below actually is (#9857).
fn scope_line(context: PilotSummaryContext<'_>, code: bool, ranked: &str) -> Option<String> {
    let change = context.current_change?;
    let repository_scope = if no_rust_source(context)
        || rust_excluded(context).is_some()
        || rust_not_analyzed(context).is_some()
    {
        "no repository-wide ranking"
    } else if language_scope_is_partial(context) {
        "the repository's Rust files"
    } else {
        "whole repository"
    };
    // #17401: a repository with no Rust source has nothing in the Rust
    // ranking, so "gaps in Rust code ... rank first" names code that is not
    // there; say pilot has nothing to rank and point at the routes below.
    let rust_label = matches!(ranked, "Rust seams" | "gaps in Rust code");
    Some(
        // Also true beside an unreadable path or an incomplete scope, which
        // disclose their own cause.
        if change.is_changed() && rust_label && rust_excluded(context).is_some() {
            "change-first (Rust is not enabled, so pilot ranked no Rust code)".to_string()
        } else if change.is_changed()
            && rust_label
            && (rust_not_analyzed(context).is_some()
                || (no_rust_source(context) && unreadable_skips(context) > 0))
        {
            "change-first (pilot analyzed no Rust code to rank)".to_string()
        } else if change.is_changed() && rust_label && no_rust_source(context) {
            "change-first (no Rust code here for pilot to rank; the languages below are checked with `ripr check`)"
            .to_string()
        } else if change.is_changed() {
            match change.base() {
                Some(base) if code => {
                    format!("change-first ({ranked} on lines changed since `{base}` rank first)")
                }
                Some(base) => {
                    format!("change-first ({ranked} on lines changed since {base} rank first)")
                }
                None => format!("change-first ({ranked} on changed lines rank first)"),
            }
        } else if let Some(reason) = change.unavailable_reason() {
            format!("{repository_scope} (current change unavailable: {reason})")
        } else {
            repository_scope.to_string()
        },
    )
}

/// The seam owners the scope line names. Pilot's Rust seam ranking owns the
/// recommendation whenever it ranked anything; its Python first-use card
/// leads only when the Rust ranking is empty, and only then is Python what
/// this run ranked. Every other empty ranking keeps the historical "Rust
/// seams" wording, which the none-explanation lines below still use.
fn scope_rank_label(context: PilotSummaryContext<'_>, rust_ranking_empty: bool) -> &'static str {
    if rust_ranking_empty && python_top_repair_card(context.python_first_use).is_some() {
        "python (preview) seams"
    } else {
        "Rust seams"
    }
}

/// Whether the top recommendation is part of the current change.
/// `None` when there is no current change or it could not be
/// loaded: pilot's ranking is then repo-wide, as it always was.
enum CurrentChangeLabel {
    PartOfChange {
        base: Option<String>,
        /// #16230: what `ripr check` reads on the other changed spots the
        /// inventory reads as gripped, with the bound check command.
        check: Option<(CheckFollowUp, String)>,
        /// #16230: how many other changed spots pilot withholds while
        /// `ripr check` reads a gap there, with the bound check command.
        withheld: Option<(usize, String)>,
    },
    Elsewhere {
        base: Option<String>,
        check: String,
        seams: ChangeSeams,
        diff_only: Option<DiffOnlyNote>,
    },
}

/// The first changed file only diff analysis covers, its shape, and how
/// many such files the change has (#6944).
struct DiffOnlyNote {
    file: String,
    source: crate::analysis::DiffOnlySource,
    count: usize,
    /// Every changed Rust file is one of them.
    whole_change: bool,
    /// The diff is empty but untracked build scripts or automation are present.
    untracked_only: bool,
}

impl DiffOnlyNote {
    fn of(change: &crate::output::pilot::PilotCurrentChange) -> Option<Self> {
        let files = change.diff_only_inspection_files();
        let (file, source) = files.first()?;
        let changed_rust = change.changed_rust_files();
        let tracked_diff_only = change.diff_only_files();
        let untracked_only = !change.is_changed() && !change.untracked_diff_only_files().is_empty();
        Some(Self {
            file: file.clone(),
            source: *source,
            count: files.len(),
            whole_change: untracked_only
                || (!changed_rust.is_empty() && tracked_diff_only.len() == changed_rust.len()),
            untracked_only,
        })
    }

    /// "every changed Rust line is in `build.rs`, a Cargo build script,
    /// which pilot's repo-wide ranking leaves out". `whole_change` counts
    /// the files with new-side lines, so a deleted file does not make the
    /// note claim less than it can.
    fn reason(&self, code: bool) -> String {
        self.phrase(code, false)
    }

    /// The same note after a reason drawn from analyzed seams on the
    /// change: "the change also includes `build.rs`, ...".
    fn also(&self, code: bool) -> String {
        self.phrase(code, true)
    }

    fn phrase(&self, code: bool, also: bool) -> String {
        use crate::analysis::DiffOnlySource;
        let kind = match self.source {
            DiffOnlySource::BuildScript => "a Cargo build script",
            DiffOnlySource::RepoAutomation => "repository automation",
        };
        let file = if code {
            format!("`{}`", self.file)
        } else {
            self.file.clone()
        };
        if self.untracked_only && !also {
            if self.count == 1 {
                return format!(
                    "an untracked {file}, {kind}, which pilot's repo-wide ranking leaves out"
                );
            }
            return format!(
                "{count} untracked files pilot's repo-wide ranking leaves out, such as {file} ({kind})",
                count = self.count
            );
        }
        let includes = if also {
            "the change also includes"
        } else {
            "the change includes"
        };
        match (self.count, self.whole_change && !also) {
            (1, true) => format!(
                "every changed Rust line is in {file}, {kind}, which pilot's repo-wide ranking leaves out"
            ),
            (1, false) => {
                format!("{includes} {file}, {kind}, which pilot's repo-wide ranking leaves out")
            }
            (count, true) => format!(
                "every changed Rust line is in {count} files pilot's repo-wide ranking leaves out, such as {file} ({kind})"
            ),
            (count, false) => format!(
                "{includes} {count} files pilot's repo-wide ranking leaves out, such as {file} ({kind})"
            ),
        }
    }
}

fn current_change_label(
    context: PilotSummaryContext<'_>,
    top: &ClassifiedSeam,
) -> Option<CurrentChangeLabel> {
    let change = context
        .current_change
        .filter(|change| change.is_changed())?;
    let base = change.base().map(str::to_string);
    Some(if change.touches(top) {
        CurrentChangeLabel::PartOfChange {
            base,
            check: change_check_follow_up(context),
            withheld: change
                .seams()
                .map(|seams| seams.check_reads_withheld_gap)
                .filter(|count| *count > 0)
                .map(|count| (count, bound_check_command(context, change))),
        }
    } else {
        CurrentChangeLabel::Elsewhere {
            base,
            seams: change.seams().unwrap_or_default(),
            diff_only: DiffOnlyNote::of(change),
            check: bound_check_command(context, change),
        }
    })
}

/// With nothing ranked, why the current change's seams are not ranked
/// either, when it has any or a seam limit may hide them (#5309). The
/// pilot budget can drop those seams before the empty-ranking text counts
/// what was withheld, so this reads the counts taken before the cut.
/// What `ripr check` adds on a changed spot the inventory reads as gripped
/// (#15278).
enum CheckFollowUp {
    /// Check reads a gap or a limit on the changed code at this many spots
    /// the inventory reads as gripped.
    ReadsOpen(usize),
    /// Check could not confirm its reading in pilot's deadline.
    Unconfirmed,
}

/// The #15278 follow-up and the `ripr check` command bound to pilot's root
/// and the change's diff selector, so it reads the same checkout.
fn change_check_follow_up(context: PilotSummaryContext<'_>) -> Option<(CheckFollowUp, String)> {
    let change = context.current_change?;
    let seams = change.seams()?;
    let follow_up = if seams.check_reads_open > 0 {
        CheckFollowUp::ReadsOpen(seams.check_reads_open)
    } else if seams.check_unconfirmed {
        CheckFollowUp::Unconfirmed
    } else {
        return None;
    };
    Some((follow_up, bound_check_command(context, change)))
}

/// The closing line when nothing ranked and the change includes Rust that
/// pilot never ranks but `ripr check` reads, such as a build script (#20892).
fn diff_only_lookup_unconfirmed_close(
    context: PilotSummaryContext<'_>,
    change: &PilotCurrentChange,
) -> String {
    format!(
        "Pilot ranked no gap, but ripr could not confirm whether your change includes Rust files pilot does not rank (such as build scripts or repository automation): run `{}` and follow its next step.",
        bound_check_command(context, change)
    )
}

fn unranked_change_close(context: PilotSummaryContext<'_>) -> Option<String> {
    let change = context.current_change?;
    if change.diff_only_lookup_unconfirmed() {
        return Some(diff_only_lookup_unconfirmed_close(context, change));
    }
    let note = DiffOnlyNote::of(change)?;
    let unchecked = if note.untracked_only {
        if note.count == 1 {
            format!("the untracked file `{}`", note.file)
        } else {
            "untracked build scripts or repository automation".to_string()
        }
    } else if note.whole_change {
        "your changed Rust code".to_string()
    } else {
        "all of your changed Rust code".to_string()
    };
    Some(format!(
        "Pilot ranked no gap, but it did not check {unchecked}: run `{}` and follow its next step.",
        bound_check_command(context, change)
    ))
}

fn bound_check_command(context: PilotSummaryContext<'_>, change: &PilotCurrentChange) -> String {
    let base = context
        .requested_base
        .map(|base| format!(" --base {}", crate::agent::loop_commands::shell_arg(base)))
        .unwrap_or_default();
    format!(
        "ripr check --root {}{}{}",
        shell_path(&crate::agent::loop_commands::bound_root_path(context.root)),
        base,
        change.check_selector()
    )
}

fn unranked_change_reason(context: PilotSummaryContext<'_>, code: bool) -> Option<String> {
    let change = context.current_change?;
    if change.diff_only_lookup_unconfirmed() {
        return Some(if code {
            format!(
                "ripr could not confirm whether your change includes Rust files pilot does not rank (such as build scripts or repository automation); run `{}`",
                bound_check_command(context, change)
            )
        } else {
            "ripr could not confirm whether your change includes Rust files pilot does not rank (such as build scripts or repository automation)".to_string()
        });
    }
    if !change.is_changed() {
        let diff_only = DiffOnlyNote::of(change)?;
        let check = bound_check_command(context, change);
        return Some(if code {
            format!(
                "Pilot checked no spot for this tree: {}; run `{check}`",
                diff_only.reason(code)
            )
        } else {
            format!(
                "Pilot checked no spot for this tree: {}.",
                diff_only.reason(code)
            )
        });
    }
    let seams = change.seams()?;
    let diff_only = DiffOnlyNote::of(change);
    if seams.touched == 0 && seams.unanalyzed.is_none() && diff_only.is_none() {
        return None;
    }
    let skipped = unreadable_skips(context);
    if skipped > 0 {
        return Some(super::unreadable::unreadable_unranked_reason(skipped));
    }
    let base = change.base().map(str::to_string);
    Some(CurrentChangeLabel::why_elsewhere(
        seams,
        diff_only.as_ref(),
        base.as_ref(),
        &bound_check_command(context, change),
        code,
    ))
}

impl CurrentChangeLabel {
    fn changed_line(base: Option<&String>, code: bool) -> String {
        match base {
            Some(base) if code => format!("a line changed since `{base}`"),
            Some(base) => format!("a line changed since {base}"),
            None => "a line your current change touches".to_string(),
        }
    }

    /// Where a count of seams sits: "a line changed since X" for one,
    /// "lines changed since X" for several.
    fn changed_lines(base: Option<&String>, code: bool, count: usize) -> String {
        if count == 1 {
            return Self::changed_line(base, code);
        }
        match base {
            Some(base) if code => format!("lines changed since `{base}`"),
            Some(base) => format!("lines changed since {base}"),
            None => "lines your current change touches".to_string(),
        }
    }

    /// Why no seam on the change ranks (#5309). A change whose seams pilot
    /// withholds, or whose seams a seam limit left unanalyzed, must not read
    /// as a change with no seams. `check` is the `ripr check` command bound
    /// to pilot's root and diff selector, the one the closing line names.
    fn why_elsewhere(
        seams: ChangeSeams,
        diff_only: Option<&DiffOnlyNote>,
        base: Option<&String>,
        check: &str,
        code: bool,
    ) -> String {
        let ChangeSeams {
            touched,
            withheld,
            unanalyzed,
            check_reads_open,
            check_unconfirmed,
            // The part-of-change label owns this count (#16230); this
            // sentence already says the withheld spots are not listed.
            check_reads_withheld_gap: _,
        } = seams;
        let lines = |count| Self::changed_lines(base, code, count);
        // Seams past the inventory limit were never classified, so a reason
        // drawn from the analyzed seams alone must say it may not be all.
        let unseen = unanalyzed.map(|(analyzed, total)| {
            format!(
                "pilot's limit left {} of {total} spots unchecked, so your change may touch spots pilot did not see",
                total.saturating_sub(analyzed)
            )
        });
        let gripped = touched.saturating_sub(withheld);
        let mut reason = if withheld > 0 {
            let which = match (withheld, touched) {
                (1, 1) => format!("the checked spot on {}", lines(1)),
                (w, t) if w == t => format!("the {t} checked spots on {}", lines(t)),
                (w, t) => format!("{w} of the {t} checked spots on {}", lines(t)),
            };
            let what = if withheld == 1 {
                "ripr cannot tell from the code whether a test would notice a change there, so it is not listed as a gap"
            } else {
                "ripr cannot tell from the code whether a test would notice a change there, so they are not listed as gaps"
            };
            let rest = match gripped {
                0 => String::new(),
                1 => "; the other is already gripped, intentional or suppressed".to_string(),
                _ => "; the others are already gripped, intentional or suppressed".to_string(),
            };
            format!("Pilot withholds {which}: {what}{rest}")
        } else if touched > 0 {
            match touched {
                1 => format!(
                    "The checked spot on {} has no gap to rank: it is already gripped, intentional or suppressed",
                    lines(1)
                ),
                t => format!(
                    "The {t} checked spots on {} have no gap to rank: they are already gripped, intentional or suppressed",
                    lines(t)
                ),
            }
        } else if let Some(note) = diff_only {
            // #6944: `ripr check` analyzes these files, so "no seam" alone
            // would contradict it; say why pilot did not look.
            format!(
                "Pilot checked no spot on {}: {}",
                lines(1),
                note.reason(code)
            )
        } else if unseen.is_some() {
            format!("Pilot checked no spot on {}", lines(1))
        } else {
            return format!("Pilot checked no spot on {}.", lines(1));
        };
        // #15278: pilot reads the whole spot, `ripr check` the changed
        // lines. A spot pilot calls gripped may still hold a gap check
        // reports for the change, so "already gripped" must not stand alone.
        if check_reads_open > 0 {
            let which = match (check_reads_open, touched) {
                (1, 1) => "your changed code there".to_string(),
                (open, _) => format!("your changed code at {open} of them"),
            };
            reason.push_str(&format!(
                "; but `ripr check` reads {which} as a gap or cannot tell (pilot judges the whole spot, check your changed lines), so follow `ripr check` for your change"
            ));
        } else if check_unconfirmed {
            reason.push_str(&format!(
                "; but ripr could not confirm what `ripr check` reads for your changed code (pilot judges the whole spot, check your changed lines), so run `{check}` for your change"
            ));
        }
        if touched > 0
            && let Some(note) = diff_only
        {
            // The analyzed seams explain only part of the change.
            reason.push_str("; ");
            reason.push_str(&note.also(code));
        }
        if let Some(unseen) = unseen {
            reason.push_str(", but ");
            reason.push_str(&unseen);
        }
        reason.push('.');
        reason
    }

    /// #16230: the top pick is on the change, yet `ripr check` reads the
    /// change's lines on their own and can lead with a different one: a
    /// changed spot pilot's whole-spot reading counts as gripped while check
    /// reads a gap there. The clause reports only check's reading that pilot
    /// already ran (#15278); it never predicts which finding check leads with.
    fn check_elsewhere(check: Option<&(CheckFollowUp, String)>, code: bool) -> String {
        let Some((follow_up, command)) = check else {
            return String::new();
        };
        let command = if code {
            format!("`{command}`")
        } else {
            command.clone()
        };
        match follow_up {
            CheckFollowUp::ReadsOpen(open) => {
                let which = match open {
                    1 => "1 other changed spot".to_string(),
                    open => format!("{open} other changed spots"),
                };
                format!(
                    ". `ripr check` reads {which} as a gap or cannot tell, though pilot's whole-spot reading sees a test notice it (check reads only your changed lines), so check's Start here can name a different gap: run {command}"
                )
            }
            CheckFollowUp::Unconfirmed => format!(
                ". ripr could not confirm what `ripr check` reads on the other changed spots pilot's whole-spot reading sees a test notice (check reads only your changed lines), so check's Start here can name a different gap: run {command}"
            ),
        }
    }

    /// #16230: pilot withholds a changed spot it cannot judge, so it never
    /// ranks it, while `ripr check` reads a gap on the changed lines there and
    /// can lead with it. Printed only when the gripped-spot clause above is
    /// silent, so the line names the check command once.
    fn check_on_withheld(
        check: Option<&(CheckFollowUp, String)>,
        withheld: Option<&(usize, String)>,
        code: bool,
    ) -> String {
        let (Some((count, command)), None) = (withheld, check) else {
            return String::new();
        };
        let command = if code {
            format!("`{command}`")
        } else {
            command.clone()
        };
        let which = match count {
            1 => "1 other changed spot".to_string(),
            count => format!("{count} other changed spots"),
        };
        format!(
            ". `ripr check` reads {which} as a gap, which pilot holds back because its whole-spot reading cannot tell (check reads only your changed lines), so check's Start here can name a different gap: run {command}"
        )
    }

    fn terminal(&self) -> String {
        match self {
            Self::PartOfChange {
                base,
                check,
                withheld,
            } => format!(
                "part of it (this gap is on {}){}{}",
                Self::changed_line(base.as_ref(), false),
                Self::check_elsewhere(check.as_ref(), false),
                Self::check_on_withheld(check.as_ref(), withheld.as_ref(), false)
            ),
            Self::Elsewhere {
                base,
                check,
                seams,
                diff_only,
            } => format!(
                "this gap is not on a line you changed. {} For the change itself, run: {check}",
                Self::why_elsewhere(*seams, diff_only.as_ref(), base.as_ref(), check, false)
            ),
        }
    }

    fn markdown(&self) -> String {
        match self {
            Self::PartOfChange {
                base,
                check,
                withheld,
            } => format!(
                "part of it (this gap is on {}){}{}",
                Self::changed_line(base.as_ref(), true),
                Self::check_elsewhere(check.as_ref(), true),
                Self::check_on_withheld(check.as_ref(), withheld.as_ref(), true)
            ),
            Self::Elsewhere {
                base,
                check,
                seams,
                diff_only,
            } => format!(
                "this gap is not on a line you changed. {} For the change itself, run `{check}`.",
                Self::why_elsewhere(*seams, diff_only.as_ref(), base.as_ref(), check, true)
            ),
        }
    }
}

/// Project the producer's named coverage limitation, even with a changed top pick.
/// #13340: names a failed inventory evidence pass, so a count read from the
/// opaque stand-ins is never taken for an inventory result. Nothing for a
/// healthy run.
fn push_inventory_evidence_limitations(
    out: &mut String,
    context: PilotSummaryContext<'_>,
    markdown: bool,
) {
    for limitation in context.inventory_evidence_limitations {
        let prefix = if markdown {
            "- Inventory limitation"
        } else {
            "  inventory limitation"
        };
        // #13624: an unreadable-path skip names the path, not the changed-file label.
        let what = match limitation.path.as_deref() {
            Some(path) => {
                let path = prose_path_text(path);
                let path = if markdown {
                    code_span(&path)
                } else {
                    format!("`{path}`")
                };
                format!("Rust path {path} could not be read and was skipped")
            }
            None if limitation.kind
                == crate::analysis_outcome::AnalysisLimitationKind::LanguageScopeUnsupported =>
            {
                "an unreadable Rust path was skipped and its name could not be included in this report".to_string()
            }
            None => limitation.kind.plain_label().to_string(),
        };
        out.push_str(&terminal_safe(format!(
            "{prefix}: {}: {what}; spot counts and rankings below are not an inventory result. {}\n",
            limitation.kind.as_str(),
            prose_path_text(&limitation.recovery.detail)
        )));
    }
}

/// The additive incomplete marker for a run that read no code (#20253), so
/// `status: complete` (the run finished) is never read as a clean result.
fn push_nothing_analyzed_scope_json(
    out: &mut String,
    root: &std::path::Path,
    not_analyzed: &RustNotAnalyzed,
) {
    let root = json_escape(&display_path(root));
    out.push_str("  \"analysis_status\": \"incomplete\",\n");
    out.push_str(&format!(
        "  \"analysis_scope\": {{\"selected_root\": \"{root}\", \"executed_root\": \"{root}\", \"limited_scope\": \"no_source_analyzed\", \"rust_file_count\": {}, \"generated_file_count\": {}, \"skipped_by_name_only\": {}, \"generated_files\": [{}], \"limitations\": []}},\n",
        not_analyzed.rust_file_count,
        not_analyzed.generated_file_count,
        not_analyzed.skipped_by_name_only,
        not_analyzed
            .generated_files
            .iter()
            .map(|path| format!("\"{}\"", json_escape(path)))
            .collect::<Vec<_>>()
            .join(", ")
    ));
}

/// Structured form of a producer-limited change-analysis scope. This is
/// additive and emitted only for an incomplete scope so healthy summaries
/// stay byte-identical.
fn push_analysis_scope_json(out: &mut String, root: &std::path::Path, change: &PilotCurrentChange) {
    out.push_str("  \"analysis_status\": \"incomplete\",\n");
    out.push_str("  \"analysis_scope\": {\n");
    out.push_str(&format!(
        "    \"selected_root\": \"{}\",\n",
        json_escape(&display_path(root))
    ));
    out.push_str(&format!(
        "    \"executed_root\": \"{}\",\n",
        json_escape(&display_path(root))
    ));
    out.push_str("    \"limited_scope\": \"current_change_package_attribution\",\n");
    out.push_str("    \"limitations\": [\n");
    for (index, scope) in change.scope_limitations().iter().enumerate() {
        if index > 0 {
            out.push_str(",\n");
        }
        let limitation = &scope.limitation;
        let detail = limitation
            .bounded_detail
            .as_deref()
            .unwrap_or_else(|| limitation.plain_label());
        out.push_str("      {\n");
        out.push_str(&format!(
            "        \"kind\": \"{}\",\n",
            limitation.kind.as_str()
        ));
        out.push_str(&format!(
            "        \"producer_stage\": \"{}\",\n",
            limitation.producer_stage.as_str()
        ));
        out.push_str(&format!(
            "        \"detail\": \"{}\",\n",
            json_escape(detail)
        ));
        out.push_str(&format!(
            "        \"recovery_kind\": \"{}\",\n",
            limitation.recovery.kind.as_str()
        ));
        out.push_str(&format!(
            "        \"recovery\": \"{}\",\n",
            json_escape(&limitation.recovery.detail)
        ));
        match scope.recovery_root.as_ref() {
            Some(root) => out.push_str(&format!(
                "        \"recovery_root\": \"{}\",\n",
                json_escape(&crate::agent::loop_commands::root_path_display(root))
            )),
            None => out.push_str("        \"recovery_root\": null,\n"),
        }
        match scope.recovery_command() {
            Some(command) => out.push_str(&format!(
                "        \"recovery_command\": \"{}\"\n",
                json_escape(&command)
            )),
            None => out.push_str("        \"recovery_command\": null\n"),
        }
        out.push_str("      }");
    }
    out.push_str("\n    ]\n");
    out.push_str("  },\n");
}

fn push_changed_file_limitations(
    out: &mut String,
    change: Option<&PilotCurrentChange>,
    markdown: bool,
) {
    for scope in change.map_or(&[][..], PilotCurrentChange::scope_limitations) {
        let limitation = &scope.limitation;
        let prefix = if markdown {
            "- Analysis incomplete"
        } else {
            "  analysis incomplete"
        };
        let detail = limitation
            .bounded_detail
            .as_deref()
            .unwrap_or_else(|| limitation.plain_label());
        out.push_str(&terminal_safe(format!(
            "{prefix}: {}: {detail} {}\n",
            limitation.kind.as_str(),
            limitation.recovery.detail
        )));
        match scope.recovery_command() {
            Some(command) => {
                let prefix = if markdown {
                    "- Corrected"
                } else {
                    "  corrected"
                };
                out.push_str(&terminal_safe(format!(
                    "{prefix} root verified; rerun: `{command}`\n"
                )));
            }
            None => {
                let prefix = if markdown { "- No" } else { "  no" };
                out.push_str(&terminal_safe(format!(
                    "{prefix} verified ancestor-root command applies; the selected root was preserved\n"
                )));
            }
        }
    }
    // #13340: the classification's own pass-wide failure has no path and is
    // not an absent file, so it is named on its own line before the files.
    for limitation in change.map_or(&[][..], PilotCurrentChange::evidence_limitations) {
        let prefix = if markdown {
            "- Current change limitation"
        } else {
            "  current change limitation"
        };
        out.push_str(&terminal_safe(format!(
            "{prefix}: {}: {}. {}\n",
            limitation.kind.as_str(),
            limitation.kind.plain_label(),
            limitation.recovery.detail
        )));
    }
    let Some(limitations) = change.and_then(PilotCurrentChange::absent_file_limitations) else {
        return;
    };
    for limitation in limitations {
        let path = display_path_text(limitation.path.as_deref().unwrap_or("<unknown path>"));
        let (prefix, path) = if markdown {
            ("- Current change limitation", code_span(&path))
        } else {
            ("  current change limitation", prose_path_text(&path))
        };
        out.push_str(&terminal_safe(format!(
            "{prefix}: {}: {path}; {}. {}\n",
            limitation.kind.as_str(),
            limitation.kind.plain_label(),
            limitation.recovery.detail
        )));
    }
}

fn push_current_change_json(
    out: &mut String,
    classified: &[ClassifiedSeam],
    top: Option<&ClassifiedSeam>,
    change: Option<&PilotCurrentChange>,
) {
    out.push_str("  \"current_change\": ");
    let Some(change) = change else {
        out.push_str("null,\n");
        return;
    };
    out.push_str("{\n");
    json_string_field(out, 4, "state", change.state(), true);
    json_optional_string_field(out, 4, "base", change.base(), true);
    json_optional_string_field(out, 4, "reason", change.unavailable_reason(), true);
    if let Some(limitations) = change.absent_file_limitations() {
        out.push_str("    \"absent_changed_files\": [");
        for (index, limitation) in limitations.iter().enumerate() {
            if index > 0 {
                out.push_str(", ");
            }
            match limitation.path.as_deref() {
                Some(path) => out.push_str(&format!("\"{}\"", json_escape(path))),
                None => out.push_str("null"),
            }
        }
        out.push_str("],\n");
    }
    // #13340: present only when the change classification's evidence warm
    // failed, so a healthy summary stays byte-identical.
    if !change.evidence_limitations().is_empty() {
        out.push_str("    \"evidence_limitations\": [");
        for (index, limitation) in change.evidence_limitations().iter().enumerate() {
            if index > 0 {
                out.push_str(", ");
            }
            out.push_str(&format!("\"{}\"", json_escape(limitation.kind.as_str())));
        }
        out.push_str("],\n");
    }
    if change.is_changed() {
        out.push_str(&format!(
            "    \"actionable_seams_in_change\": {},\n",
            actionable_in_change(classified, change)
        ));
        out.push_str(&format!(
            "    \"withheld_seams_in_change\": {},\n",
            change.seams().unwrap_or_default().withheld
        ));
    } else {
        out.push_str("    \"actionable_seams_in_change\": null,\n");
        out.push_str("    \"withheld_seams_in_change\": null,\n");
    }
    match top.filter(|_| change.is_changed()) {
        Some(entry) => out.push_str(&format!(
            "    \"top_recommendation_in_change\": {}\n",
            change.touches(entry)
        )),
        None => out.push_str("    \"top_recommendation_in_change\": null\n"),
    }
    out.push_str("  },\n");
}

/// Closing guidance when the selected scope's own producer limitation makes
/// a ranking incomplete. This intentionally withholds both the clean
/// close and the snapshot-pair loop: neither answers the missing attribution.
fn scope_incomplete_close(context: PilotSummaryContext<'_>) -> Option<String> {
    let limitations = context.current_change?.scope_limitations();
    if limitations.is_empty() {
        return None;
    }
    let mut out = "Pilot analysis is incomplete for the selected root, so its ranking is not a complete result and no snapshot comparison applies yet.".to_string();
    match limitations.iter().find_map(|scope| scope.recovery_command()) {
        Some(command) => out.push_str(&format!(
            " Run the verified root-correct command `{command}`, or inspect the producer failure above."
        )),
        None => out.push_str(
            " No verified ancestor root command applies; inspect the producer failure above while preserving the selected root.",
        ),
    }
    Some(out)
}

/// Closing line when every language pilot did not rank is unavailable in
/// this binary, so no runnable command exists.
const NO_LANGUAGE_ROUTE_COMMAND: &str =
    "No follow-up command applies: this ripr binary cannot analyze the languages listed above.";

/// A closing line that says no command applies, unless `ripr check` covers a
/// changed Rust file pilot does not rank (#20892).
fn no_language_command_close(context: PilotSummaryContext<'_>, close: &'static str) -> String {
    match unranked_change_close(context) {
        Some(check) => {
            format!("{check} Review changes in the other languages with their own tests.")
        }
        None => close.to_string(),
    }
}

/// Why an empty ranking is a non-claim when pilot found only source in
/// languages no ripr adapter reads.
const UNANALYZED_ONLY_VERDICT: &str = "this repository's source is in languages ripr does not analyze, so the empty ranking is not a clean result. ripr analyzes Rust, plus TypeScript/JavaScript and Python as previews.";

/// Why pilot withheld seams from its ranking (#5497): their class is
/// `opaque` or an `*_unknown` class, so ripr's static evidence could not
/// establish whether a test discriminates them.
const WITHHELD_REASON: &str = "ripr cannot tell from the code whether a test would notice a change there, so nothing here is listed as a gap";

/// Why an empty ranking with withheld seams is not a clean result.
const WITHHELD_ONLY_VERDICT: &str = "were withheld because ripr cannot tell from the code whether a test would notice a change there, so this is not a clean result.";

/// Closing line for [`WITHHELD_ONLY_VERDICT`]: no gap to test, no snapshot
/// pair to compare.
const WITHHELD_ONLY_NEXT: &str = "Nothing to act on yet: the repo exposure report says, for each withheld spot, which step ripr could not work out.";

/// [`WITHHELD_ONLY_NEXT`], unless a seam limit cut seams pilot never
/// classified: those may hold gaps, so "no gap to test" would claim an
/// absence the run did not establish, and raising the limit is the step. A
/// changed file pilot never ranks is something to act on (#20892).
fn withheld_only_next(context: PilotSummaryContext<'_>) -> String {
    let unranked_change = unranked_change_close(context);
    let next = match context.seam_limit {
        Some(limit) => format!(
            "No gap ranked among the {} spots pilot checked, but its limit left {} of {} spots unchecked and they may hold gaps: raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT, then rerun pilot. The repo exposure report says, for each withheld spot, which step ripr could not work out.",
            limit.analyzed,
            limit.total.saturating_sub(limit.analyzed),
            limit.total
        ),
        None if unranked_change.is_some() => {
            "For each withheld spot, the repo exposure report says which step ripr could not work out.".to_string()
        }
        None => WITHHELD_ONLY_NEXT.to_string(),
    };
    match unranked_change {
        Some(close) => format!("{close} {next}"),
        None => next,
    }
}

fn seam_count_label(count: usize) -> String {
    format!("{count} {}", if count == 1 { "spot" } else { "spots" })
}

/// Withheld seams counted over the kept seams only are a lower bound once a
/// seam limit cut the list (#6602).
fn withheld_count_label(
    count: usize,
    seam_limit: Option<&crate::analysis::SeamLimitInfo>,
) -> String {
    match seam_limit {
        Some(_) => format!("at least {}", seam_count_label(count)),
        None => seam_count_label(count),
    }
}

/// Why the Rust scan analyzed nothing, in a repository that has Rust source
/// or nothing else to name (#20253).
fn rust_not_analyzed<'a>(context: PilotSummaryContext<'a>) -> Option<&'a RustNotAnalyzed> {
    let routes = context.language_routes?;
    // A repository with no Rust source keeps the other-language verdicts.
    let other_languages_explain = routes.no_rust_source()
        && (routes.disclosure().is_some() || routes.unanalyzed_only().is_some());
    routes
        .rust_not_analyzed()
        .filter(|_| !other_languages_explain)
}

fn push_not_analyzed_next(out: &mut String, context: PilotSummaryContext<'_>) {
    if let Some(not_analyzed) = rust_not_analyzed(context) {
        if let Some(close) = unranked_change_close(context) {
            out.push_str(&close);
            out.push(' ');
        }
        out.push_str(not_analyzed.next_step());
        out.push('\n');
    }
}

/// Rust wording must not say Rust code was checked. An incomplete change
/// scope keeps its own disclosure.
fn rust_unanalyzed(context: PilotSummaryContext<'_>) -> bool {
    rust_not_analyzed(context).is_some() && !scope_is_incomplete(context)
}

/// Pilot analyzed no Rust and nothing else marks the run incomplete or
/// reports a Python card: no declined Rust file, unreadable path or
/// incomplete scope.
fn nothing_analyzed(context: PilotSummaryContext<'_>) -> bool {
    rust_unanalyzed(context)
        && declined_rust_files(context).is_empty()
        && context.inventory_evidence_limitations.is_empty()
        && python_top_repair_card(context.python_first_use).is_none()
}

/// Closing line for [`UNANALYZED_ONLY_VERDICT`]: no ripr command applies.
const NO_ANALYZED_LANGUAGE_COMMAND: &str =
    "No follow-up command applies: review changes in these languages with their own tests.";

fn unanalyzed_only<'a>(context: PilotSummaryContext<'a>) -> Option<&'a [(&'static str, usize)]> {
    if unreadable_skips(context) > 0 {
        return None;
    }
    context
        .language_routes
        .and_then(PilotLanguageRoutes::unanalyzed_only)
}

fn unanalyzed_label(unanalyzed: &[(&'static str, usize)]) -> String {
    unanalyzed
        .iter()
        .map(|(language, count)| format!("{language} ({})", file_count_label(*count)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Routes that replace an empty Rust ranking's next step.
fn required_routes<'a>(context: PilotSummaryContext<'a>) -> Option<&'a [PilotLanguageRoute]> {
    if scope_is_incomplete(context) || unreadable_skips(context) > 0 {
        return None;
    }
    context
        .language_routes
        .and_then(PilotLanguageRoutes::required)
}

/// A clean empty Rust ranking can lead to the other-language route, but an
/// incomplete Rust scan keeps its existing recovery step. A real Rust or
/// Python repair remains ahead of this fallback in both human renderers.
fn can_follow_language_routes(
    context: PilotSummaryContext<'_>,
    rust_ranking_empty: bool,
    withheld: usize,
) -> bool {
    rust_ranking_empty
        && withheld == 0
        && unreadable_skips(context) == 0
        && context.seam_limit.is_none()
        && declined_rust_files(context).is_empty()
        && unparsed_rust_files(context).is_empty()
        && !scope_is_incomplete(context)
}

/// Supplementary describes a nonempty Rust inventory, not necessarily an
/// actionable ranking: strongly-gripped seams still need the disclosed
/// language route instead of an unqualified clean closing (#16344).
fn next_language_routes<'a>(
    context: PilotSummaryContext<'a>,
    rust_ranking_empty: bool,
    withheld: usize,
) -> Option<&'a [PilotLanguageRoute]> {
    required_routes(context).or_else(|| {
        if can_follow_language_routes(context, rust_ranking_empty, withheld) {
            disclosure_routes(context)
        } else {
            None
        }
    })
}

/// Routes the human output must disclose as unranked scope, whether the Rust
/// ranking is empty or already has findings (#16344).
fn disclosure_routes<'a>(context: PilotSummaryContext<'a>) -> Option<&'a [PilotLanguageRoute]> {
    context
        .language_routes
        .and_then(PilotLanguageRoutes::disclosure)
}

/// Whether any non-Rust source bounds the repository scope. Even a Python
/// route omitted from "Not scanned" after a positive diff-first preview keeps
/// the Rust seam count scoped to Rust: that preview does not scan the rest of
/// the repository's Python files.
fn language_scope_is_partial(context: PilotSummaryContext<'_>) -> bool {
    disclosure_routes(context).is_some() || !unanalyzed_languages(context).is_empty()
}

/// Retain the producer's unsupported-language inventory in human scope too;
/// having no available route does not make that source analyzed (#16344).
fn unanalyzed_languages<'a>(context: PilotSummaryContext<'a>) -> &'a [(&'static str, usize)] {
    context
        .language_routes
        .map(|routes| routes.unanalyzed.as_slice())
        .unwrap_or_default()
}

/// Whether the repository has no Rust source at all.
fn no_rust_source(context: PilotSummaryContext<'_>) -> bool {
    context
        .language_routes
        .is_some_and(PilotLanguageRoutes::no_rust_source)
}

/// A zero-finding Python preview whose Python route is listed as not scanned.
fn python_preview_is_unscanned(
    context: PilotSummaryContext<'_>,
    first_use: &PilotPythonFirstUse,
) -> bool {
    first_use.status == PilotPythonFirstUseStatus::NoPythonFindings
        && unanalyzed_routes(context)
            .iter()
            .any(|route| route.language == LanguageId::Python)
}

/// Disclosed routes minus languages pilot actually analyzed: a Python run that
/// produced findings already prints its own "Python preview" block, so
/// listing Python under "Not scanned" would contradict it.
fn unanalyzed_routes(context: PilotSummaryContext<'_>) -> Vec<PilotLanguageRoute> {
    let python_analyzed = context.python_first_use.is_some_and(|first_use| {
        matches!(
            first_use.status,
            PilotPythonFirstUseStatus::Ready | PilotPythonFirstUseStatus::NoRepairCards
        )
    });
    disclosure_routes(context)
        .unwrap_or_default()
        .iter()
        .filter(|route| !(python_analyzed && route.language == LanguageId::Python))
        .cloned()
        .collect()
}

/// Enabled supported-language check route the top recommendation should name
/// when there is no Rust seam to rank (#7665). Disabled preview languages
/// keep the none headline.
fn supported_headline_route(
    context: PilotSummaryContext<'_>,
) -> Option<(&PilotLanguageRoute, &str)> {
    // A generic check at the same root does not repair package attribution.
    // Keep the incomplete-scope recovery ahead of the headline too.
    required_routes(context)?;
    context
        .language_routes
        .and_then(PilotLanguageRoutes::supported_headline_route)
}

/// Unreadable Rust paths the repo walk skipped (#13624). Seams whose tests
/// live there are under-credited, so a gap can be a false gap: pilot ranks and
/// offers nothing while any path was skipped (the evidence is not complete).
fn unreadable_skips(context: PilotSummaryContext<'_>) -> usize {
    context
        .inventory_evidence_limitations
        .iter()
        .filter(|limitation| {
            limitation.kind
                == crate::analysis_outcome::AnalysisLimitationKind::LanguageScopeUnsupported
        })
        .count()
}

/// [`top_actionable_seams`] unless an unreadable skip made every gap
/// unreliable, in which case nothing is ranked and no repair is offered.
fn ranked_top<'a>(
    classified: &'a [ClassifiedSeam],
    max_seams: usize,
    context: PilotSummaryContext<'_>,
) -> Vec<&'a ClassifiedSeam> {
    if unreadable_skips(context) > 0 {
        return Vec::new();
    }
    top_actionable_seams(
        classified,
        max_seams,
        context.current_change,
        context.start_gate(),
    )
}

const UNREADABLE_NEXT: &str = "Restore read access to the skipped workspace paths and rerun `ripr pilot`. A snapshot or outcome comparison needs a ranked gap.";

const UNREADABLE_RANKING_WITHHELD: &str = "a Rust path could not be read and was skipped, so a gap here may be only a test hidden in the skipped path; no gap is ranked and no repair is offered. Restore read access, then rerun `ripr pilot`.";

/// Rust files excluded by `[languages] enabled`, when the exclusion emptied
/// the ranking (#5205).
fn rust_excluded(context: PilotSummaryContext<'_>) -> Option<usize> {
    context
        .language_routes
        .and_then(PilotLanguageRoutes::rust_exclusion)
}

/// Rust files a parse limit declined (#9308); empty when none were.
fn declined_rust_files(context: PilotSummaryContext<'_>) -> &[crate::analysis::DeclinedRustFile] {
    context
        .language_routes
        .map(|routes| routes.declined_rust_files.as_slice())
        .unwrap_or(&[])
}

const DECLINED_RUST_GUIDANCE: &str = "These files were read lexically, which emits no probe shapes, so their tests and seams are under-credited and this run is not a complete result. Split them below the Rust parse budget (or save them as UTF-8), then rerun `ripr pilot`.";

fn declined_path(file: &crate::analysis::DeclinedRustFile) -> String {
    crate::terminal_text::terminal_safe(file.path.to_string_lossy().replace('\\', "/"))
}

fn push_declined_rust_files_json(out: &mut String, declined: &[crate::analysis::DeclinedRustFile]) {
    // Omitted when none were declined, so pilot JSON for ordinary
    // repositories is unchanged.
    if declined.is_empty() {
        return;
    }
    out.push_str("  \"declined_rust_files\": {\n");
    out.push_str(&format!("    \"file_count\": {},\n", declined.len()));
    out.push_str("    \"files\": [");
    for (idx, file) in declined.iter().take(10).enumerate() {
        out.push_str(if idx == 0 { "\n" } else { ",\n" });
        out.push_str(&format!(
            "      {{ \"path\": \"{}\", \"reason\": \"{}\" }}",
            json_escape(&declined_path(file)),
            json_escape(&file.reason)
        ));
    }
    out.push_str("\n    ],\n");
    out.push_str(&format!(
        "    \"files_omitted\": {},\n",
        declined.len().saturating_sub(10)
    ));
    json_string_field(out, 4, "guidance", DECLINED_RUST_GUIDANCE, false);
    out.push_str("  },\n");
}

fn push_declined_rust_files_md(out: &mut String, declined: &[crate::analysis::DeclinedRustFile]) {
    if declined.is_empty() {
        return;
    }
    out.push_str("## Rust Files Declined By A Parse Limit\n\n");
    for file in declined.iter().take(10) {
        let path = prose_path_text(&declined_path(file));
        out.push_str(&format!("- `{path}`: {}\n", file.reason));
    }
    if declined.len() > 10 {
        out.push_str(&format!("- and {} more\n", declined.len() - 10));
    }
    out.push_str(&format!("\n{DECLINED_RUST_GUIDANCE}\n\n"));
}

fn push_declined_rust_files_terminal(
    out: &mut String,
    declined: &[crate::analysis::DeclinedRustFile],
) {
    if declined.is_empty() {
        return;
    }
    out.push_str("Rust files declined by a parse limit:\n");
    for file in declined.iter().take(10) {
        let path = prose_path_text(&declined_path(file));
        out.push_str(&format!("  {path}: {}\n", file.reason));
    }
    if declined.len() > 10 {
        out.push_str(&format!("  and {} more\n", declined.len() - 10));
    }
    out.push_str(&format!("  {DECLINED_RUST_GUIDANCE}\n\n"));
}

/// Production Rust files that do not parse (#20773); empty when all do.
fn unparsed_rust_files(context: PilotSummaryContext<'_>) -> &[std::path::PathBuf] {
    context
        .language_routes
        .map(|routes| routes.unparsed_rust_files.as_slice())
        .unwrap_or(&[])
}

/// What to do about Rust files skipped only for their name (#20773).
fn naming_skip_recovery(context: PilotSummaryContext<'_>) -> Option<&str> {
    context
        .language_routes
        .and_then(|routes| routes.naming_skip_recovery.as_deref())
}

const UNPARSED_RUST_GUIDANCE: &str = "ripr could not parse these files, so it checked no code in them and this run is not a complete result. Run `cargo check`: if it shows a syntax error too, fix it, then rerun `ripr pilot`. If it passes, ripr cannot read this Rust syntax yet.";

fn portable_path(path: &std::path::Path) -> String {
    crate::terminal_text::terminal_safe(path.to_string_lossy().replace('\\', "/"))
}

fn push_unparsed_rust_files_json(out: &mut String, unparsed: &[std::path::PathBuf]) {
    // Omitted when every file parsed, so ordinary pilot JSON is unchanged.
    if unparsed.is_empty() {
        return;
    }
    let files = unparsed
        .iter()
        .take(10)
        .map(|path| format!("\"{}\"", json_escape(&portable_path(path))))
        .collect::<Vec<_>>()
        .join(", ");
    out.push_str("  \"unparsed_rust_files\": {\n");
    out.push_str(&format!("    \"file_count\": {},\n", unparsed.len()));
    out.push_str(&format!("    \"files\": [{files}],\n"));
    out.push_str(&format!(
        "    \"files_omitted\": {},\n",
        unparsed.len().saturating_sub(10)
    ));
    json_string_field(out, 4, "guidance", UNPARSED_RUST_GUIDANCE, false);
    out.push_str("  },\n");
}

fn push_unparsed_rust_files_md(out: &mut String, unparsed: &[std::path::PathBuf]) {
    if unparsed.is_empty() {
        return;
    }
    out.push_str("## Rust Files That Do Not Parse\n\n");
    for path in unparsed.iter().take(10) {
        let path = prose_path_text(&portable_path(path));
        out.push_str(&format!("- {}\n", code_span(&path)));
    }
    if unparsed.len() > 10 {
        out.push_str(&format!("- and {} more\n", unparsed.len() - 10));
    }
    out.push_str(&format!("\n{UNPARSED_RUST_GUIDANCE}\n\n"));
}

fn push_unparsed_rust_files_terminal(out: &mut String, unparsed: &[std::path::PathBuf]) {
    if unparsed.is_empty() {
        return;
    }
    out.push_str("Rust files that do not parse:\n");
    for path in unparsed.iter().take(10) {
        out.push_str(&format!("  {}\n", prose_path_text(&portable_path(path))));
    }
    if unparsed.len() > 10 {
        out.push_str(&format!("  and {} more\n", unparsed.len() - 10));
    }
    out.push_str(&format!("  {UNPARSED_RUST_GUIDANCE}\n\n"));
}

fn route_status_label(route: &PilotLanguageRoute) -> &'static str {
    // #15297: in a root where `ripr check` refuses, neither "diff-first" nor
    // the enable step is the next action; the route guidance names it.
    if route.blocked_by_work_tree {
        // A saved patch still reads only enabled languages, so a disabled
        // one keeps its disclosure next to the blocker.
        return if route.enabled {
            "preview; ripr check cannot run at this root"
        } else {
            "preview; ripr check cannot run at this root, and it is not enabled in ripr.toml [languages]"
        };
    }
    match (route.available, route.enabled) {
        (false, _) => "not available in this build",
        (true, true) => "preview, diff-first",
        (true, false) => "preview, diff-first; not enabled in ripr.toml [languages]",
    }
}

/// The scope line's subject in plain words: the markdown label names seam
/// owners, the screen names gaps in the code.
fn terminal_rank_label(label: &str) -> &'static str {
    if label.starts_with("python") {
        "gaps in python (preview) code"
    } else {
        "gaps in Rust code"
    }
}

fn terminal_route_status_label(route: &PilotLanguageRoute) -> &'static str {
    // #15297: checked before `enabled`, so a disabled language in a root
    // where `ripr check` refuses is not told to turn it on to check it.
    if route.blocked_by_work_tree {
        // A saved patch still reads only enabled languages, so a disabled
        // one keeps its disclosure next to the blocker.
        return if route.enabled {
            "preview; ripr check cannot run at this root"
        } else {
            "preview; ripr check cannot run at this root, and it is not enabled in ripr.toml [languages]"
        };
    }
    match (route.available, route.enabled) {
        (false, _) => "not available in this build",
        (true, true) => "preview; run the command below to check the diff",
        (true, false) => "preview; turn it on in ripr.toml [languages] to check it",
    }
}

/// Terminal-only plain wording (#10694). The Markdown summary and the JSON
/// keep the schema vocabulary; the screen a first-time user reads does not
/// name seams, grip classes or discriminators.
fn terminal_grip_phrase(class: crate::analysis::seams::SeamGripClass) -> &'static str {
    use crate::analysis::seams::SeamGripClass as Class;
    match class {
        Class::StronglyGripped => "tests check this",
        Class::WeaklyGripped => "tests only loosely check this",
        Class::Ungripped => "ripr found no test that reaches this",
        Class::ReachableUnrevealed => {
            "tests reach this, but ripr found nothing that would notice a change"
        }
        Class::ActivationUnknown
        | Class::PropagationUnknown
        | Class::ObservationUnknown
        | Class::DiscriminationUnknown
        | Class::Opaque => "ripr cannot tell whether tests check this",
        Class::Intentional => "marked intentional",
        Class::Suppressed => "suppressed in your settings",
    }
}

fn terminal_kind_label(kind: crate::analysis::seams::SeamKind) -> &'static str {
    super::render_helpers::seam_kind_label(kind)
}

/// The owning function without its `file::` prefix, which the line already
/// shows.
fn terminal_owner(entry: &ClassifiedSeam) -> String {
    let owner = entry.seam.owner();
    let file = display_path(entry.seam.file());
    owner
        .strip_prefix(&format!("{file}::"))
        .unwrap_or(owner)
        .to_string()
}

fn terminal_pick_note(class: crate::analysis::seams::SeamGripClass, in_change: bool) -> String {
    let because = if in_change {
        format!(
            "it is on a line you changed and {}",
            terminal_grip_phrase(class)
        )
    } else {
        terminal_grip_phrase(class).to_string()
    };
    format!(
        "Picked first because {because}. This is a reading of the code, not a measured result: treat it as a place to look."
    )
}

/// The function no test is seen calling, for a gap whose reach stage is
/// `no` (#15278). `None` for every other class, or when no name is known.
fn unreached_owner_name(entry: &ClassifiedSeam) -> Option<&str> {
    super::render_helpers::unreached_owner_name(entry)
}

/// What a test that calls an unreached owner must check, by the seam's
/// expected sink: an effect-only change (a call that may or may not run)
/// leaves no value to assert.
fn unreached_check_phrase(sink: crate::analysis::seams::ExpectedSink) -> &'static str {
    use crate::analysis::seams::ExpectedSink;
    match sink {
        ExpectedSink::ReturnValue => "asserts the exact value this line changes",
        ExpectedSink::OutputField => "asserts the exact field value this line changes",
        ExpectedSink::ErrorChannel => "asserts the exact error this line changes",
        ExpectedSink::SideEffect => {
            "observes the effect this line changes (for example, that the call it makes happens)"
        }
    }
}

fn terminal_why_line(entry: &ClassifiedSeam) -> String {
    // #15278: with no test reaching the code, the strongest-oracle summary
    // describes tests that never run it; say what is missing instead.
    if let Some(reason) = super::render_helpers::unreached_why(entry) {
        return reason;
    }
    if let Some(missing) = entry.evidence.missing_discriminators.first() {
        return format!(
            "the tests we looked at do not check {} ({})",
            missing.value, missing.reason
        );
    }
    // #17340: never the raw `Strongest oracle for seam kind ... (kind-match
    // true)` record; say what the related tests do and do not check.
    if let Some(reading) = super::render_helpers::plain_discriminator_reading(entry) {
        return format!("ripr's reading of the code: {reading}");
    }
    let summary = entry.evidence.discriminate.summary.trim();
    if !summary.is_empty() {
        return format!("ripr's reading of the code: {summary}");
    }
    terminal_grip_phrase(entry.class).to_string()
}

/// Shown when no actionable gap has a repair route (#11292). It names no
/// cause: why a route is missing varies per gap (no tests at all, `mod tests;`
/// files, doctests, no exact check named) and the top gap's own reason is
/// already printed in the lines above it. The remedy is by hand.
const NO_ROUTABLE_GAP_NOTE: &str = "none of the gaps pilot found has a route to a repair attempt, so ripr will not start one (see the lines above for the top gap's own reason); add the tests by hand, in the crate's test module or under `tests/`, then compare with `ripr check` and `ripr outcome`";

const TERMINAL_NO_REPAIR_TARGET_TEST: &str = "none: `ripr agent repair` has no test file to use for this gap (for example, the only tests are inline `#[cfg(test)]` in a file outside the test paths, or live in another crate), so it will not start a repair here";

const TERMINAL_NO_REPAIR_START_LINE: &str =
    "not available for this gap (ripr did not start a repair here); add the test by hand";

fn file_count_label(count: usize) -> String {
    if count == 0 {
        // Only an unreadable-only tree reaches 0 (#13624): the count is unknown.
        "an unreadable path (file count unknown)".to_string()
    } else if count == 1 {
        "1 file".to_string()
    } else {
        format!("{count} files")
    }
}

fn language_file_count_label(route: &PilotLanguageRoute) -> String {
    if route.file_count == 1 {
        format!("1 {} file", route.language.display_name())
    } else {
        format!(
            "{} {} files",
            route.file_count,
            route.language.display_name()
        )
    }
}

fn unscanned_scope_note(
    routes: &[PilotLanguageRoute],
    unanalyzed: &[(&'static str, usize)],
) -> String {
    let mut files = routes
        .iter()
        .map(language_file_count_label)
        .collect::<Vec<_>>();
    files.extend(
        unanalyzed
            .iter()
            .map(|(language, count)| format!("{language} ({})", file_count_label(*count))),
    );
    format!("pilot did not scan {}", files.join(", "))
}

/// Keep route metadata visible without repeating a command at an incomplete
/// root. A work-tree blocker has no command and keeps its saved-patch remedy.
fn withheld_language_route_label(
    route: &PilotLanguageRoute,
    incomplete_scope: bool,
) -> Option<&'static str> {
    if !incomplete_scope || route.command.is_none() {
        return None;
    }
    Some(if route.enabled {
        "preview; check route withheld until analysis scope is complete"
    } else {
        "preview; check route withheld until analysis scope is complete; not enabled in ripr.toml [languages]"
    })
}

fn push_language_routes_terminal(
    out: &mut String,
    routes: &[PilotLanguageRoute],
    unanalyzed: &[(&'static str, usize)],
    incomplete_scope: bool,
) {
    out.push_str("Not scanned by pilot (it scans Rust):\n");
    for route in routes {
        let withheld = withheld_language_route_label(route, incomplete_scope);
        out.push_str(&format!(
            "  {}: {} ({})\n",
            route.language.as_str(),
            file_count_label(route.file_count),
            withheld.unwrap_or_else(|| terminal_route_status_label(route))
        ));
        if withheld.is_some() {
            continue;
        }
        // One label for every language: the guidance category id stays in
        // `pilot-summary.json` and the Markdown guidance line, not the label.
        if let Some(command) = route.command.as_deref() {
            out.push_str(&format!("    route: {command}\n"));
        }
        // A disabled-but-available language keeps its enable step visible next
        // to the check route, since `ripr check` skips it until it is enabled.
        let show_guidance = route.command.is_none()
            || (route.available && !route.enabled)
            || route.language == LanguageId::Perl;
        if let Some(guidance) = route.guidance.as_deref().filter(|_| show_guidance) {
            out.push_str(&format!("    {guidance}\n"));
        }
    }
    for (language, count) in unanalyzed {
        out.push_str(&format!(
            "  {language}: {} (ripr does not analyze this language)\n",
            file_count_label(*count)
        ));
    }
    out.push('\n');
}

fn push_rust_exclusion_terminal(out: &mut String, file_count: usize) {
    out.push_str("Not scanned by pilot:\n");
    out.push_str(&format!(
        "  rust: {} (turned off in ripr.toml [languages])\n",
        file_count_label(file_count)
    ));
    out.push_str(&format!("    {RUST_EXCLUDED_GUIDANCE}\n\n"));
}

fn push_rust_exclusion_md(out: &mut String, file_count: usize) {
    out.push_str("## Excluded From Pilot's Rust Seam Scan\n\n");
    out.push_str(&format!(
        "- `rust`: {} (not enabled in `ripr.toml [languages]`)\n  - {RUST_EXCLUDED_GUIDANCE}\n\n",
        file_count_label(file_count)
    ));
}

fn push_language_routes_md(
    out: &mut String,
    routes: &[PilotLanguageRoute],
    unanalyzed: &[(&'static str, usize)],
    incomplete_scope: bool,
) {
    out.push_str("## Languages Outside The Rust Seam Scan\n\n");
    for route in routes {
        let withheld = withheld_language_route_label(route, incomplete_scope);
        out.push_str(&format!(
            "- `{}`: {} ({})\n",
            route.language.as_str(),
            file_count_label(route.file_count),
            withheld.unwrap_or_else(|| route_status_label(route))
        ));
        if withheld.is_some() {
            continue;
        }
        if let Some(command) = route.command.as_deref() {
            out.push_str(&format!("  - Route: `{command}`\n"));
        }
        match (route.guidance_category, route.guidance.as_deref()) {
            (Some(category), Some(guidance)) => {
                out.push_str(&format!("  - `{category}`: {guidance}\n"));
            }
            (None, Some(guidance)) => out.push_str(&format!("  - {guidance}\n")),
            _ => {}
        }
    }
    for (language, count) in unanalyzed {
        out.push_str(&format!(
            "- `{language}`: {} (ripr does not analyze this language)\n",
            file_count_label(*count)
        ));
    }
    out.push('\n');
}

fn push_language_routes_json(out: &mut String, routes: Option<&PilotLanguageRoutes>) {
    out.push_str("  \"language_routes\": ");
    let Some(routes) = routes else {
        out.push_str("null,\n");
        return;
    };
    out.push_str("{\n");
    json_string_field(out, 4, "state", routes.state.as_str(), true);
    out.push_str("    \"routes\": [");
    for (idx, route) in routes.routes.iter().enumerate() {
        out.push_str(if idx == 0 { "\n" } else { ",\n" });
        out.push_str("      {\n");
        json_string_field(out, 8, "language", route.language.as_str(), true);
        out.push_str(&format!("        \"file_count\": {},\n", route.file_count));
        json_string_field(out, 8, "language_status", route.language_status(), true);
        out.push_str(&format!("        \"enabled\": {},\n", route.enabled));
        json_string_field(out, 8, "route", route.route(), true);
        json_optional_string_field(out, 8, "command", route.command.as_deref(), true);
        json_optional_string_field(out, 8, "guidance_category", route.guidance_category, true);
        json_optional_string_field(out, 8, "guidance", route.guidance.as_deref(), false);
        out.push_str("      }");
    }
    if !routes.routes.is_empty() {
        out.push_str("\n    ");
    }
    out.push(']');
    // Omitted when empty, so pilot JSON for supported repositories is
    // unchanged.
    if !routes.unanalyzed.is_empty() {
        out.push_str(",\n    \"unanalyzed_languages\": [");
        for (idx, (language, count)) in routes.unanalyzed.iter().enumerate() {
            out.push_str(if idx == 0 { "\n" } else { ",\n" });
            out.push_str(&format!(
                "      {{ \"language\": \"{}\", \"file_count\": {count} }}",
                json_escape(language)
            ));
        }
        out.push_str("\n    ]");
    }
    // Omitted when Rust is enabled (or no Rust files exist), so pilot JSON
    // for supported repositories is unchanged (#5205).
    if let Some(file_count) = routes.rust_exclusion() {
        out.push_str(",\n    \"rust_excluded_from_scope\": {\n");
        json_string_field(out, 6, "language", "rust", true);
        out.push_str(&format!("      \"file_count\": {file_count},\n"));
        out.push_str("      \"enabled\": false,\n");
        json_string_field(out, 6, "guidance", RUST_EXCLUDED_GUIDANCE, false);
        out.push_str("    }");
    }
    out.push('\n');
    out.push_str("  },\n");
}

fn python_top_repair_card(first_use: Option<&PilotPythonFirstUse>) -> Option<&PythonRepairCard> {
    first_use.and_then(|first_use| first_use.top_repair_card.as_ref())
}

fn push_python_first_use_json(out: &mut String, first_use: Option<&PilotPythonFirstUse>) {
    out.push_str("  \"python_first_use\": ");
    let Some(first_use) = first_use else {
        out.push_str("null,\n");
        return;
    };

    out.push_str("{\n");
    json_string_field(out, 4, "status", first_use.status.as_str(), true);
    json_string_field(out, 4, "language", "python", true);
    json_string_field(out, 4, "language_status", "preview", true);
    json_string_field(out, 4, "authority_boundary", "preview_advisory_only", true);
    out.push_str(&format!(
        "    \"findings_total\": {},\n",
        first_use.findings_total
    ));
    out.push_str(&format!(
        "    \"repair_cards_total\": {},\n",
        first_use.repair_cards_total
    ));
    out.push_str(&format!(
        "    \"limitation_count\": {},\n",
        first_use.limitation_count
    ));
    json_optional_string_field(
        out,
        4,
        "analysis_error",
        first_use.analysis_error.as_deref(),
        true,
    );
    json_string_array_field(
        out,
        4,
        "supported_features",
        PYTHON_PREVIEW_SUPPORTED_FEATURES,
        true,
    );
    json_string_array_field(
        out,
        4,
        "deferred_features",
        PYTHON_PREVIEW_DEFERRED_FEATURES,
        true,
    );
    out.push_str("    \"top_repair_card\": ");
    if let Some(card) = first_use.top_repair_card.as_ref() {
        push_python_repair_card_json(out, card, 4);
        out.push('\n');
    } else {
        out.push_str("null\n");
    }
    out.push_str("  },\n");
}

fn push_python_repair_card_json(out: &mut String, card: &PythonRepairCard, indent: usize) {
    let sp = " ".repeat(indent);
    out.push_str("{\n");
    json_string_field(out, indent + 2, "card_version", &card.card_version, true);
    json_string_field(out, indent + 2, "source", &card.source, true);
    json_string_field(
        out,
        indent + 2,
        "canonical_gap_id",
        &card.canonical_gap_id,
        true,
    );
    json_string_field(out, indent + 2, "language", &card.language, true);
    json_string_field(
        out,
        indent + 2,
        "language_status",
        &card.language_status,
        true,
    );
    json_string_field(
        out,
        indent + 2,
        "authority_boundary",
        &card.authority_boundary,
        true,
    );
    json_string_field(out, indent + 2, "repair_action", &card.repair_action, true);
    json_string_field(out, indent + 2, "changed_owner", &card.changed_owner, true);
    json_string_field(
        out,
        indent + 2,
        "changed_behavior",
        &card.changed_behavior,
        true,
    );
    json_string_field(
        out,
        indent + 2,
        "current_test_evidence",
        &card.current_test_evidence,
        true,
    );
    json_string_field(
        out,
        indent + 2,
        "missing_discriminator",
        &card.missing_discriminator,
        true,
    );
    json_string_field(
        out,
        indent + 2,
        "recommended_test_shape",
        &card.recommended_test_shape,
        true,
    );
    json_string_field(
        out,
        indent + 2,
        "suggested_assertion",
        &card.suggested_assertion,
        true,
    );
    json_string_field(
        out,
        indent + 2,
        "suggested_test_file",
        &card.suggested_test_file,
        true,
    );
    json_string_field(
        out,
        indent + 2,
        "suggested_test_name",
        &card.suggested_test_name,
        true,
    );
    json_optional_string_field(
        out,
        indent + 2,
        "suggested_test_node_id",
        card.suggested_test_node_id.as_deref(),
        true,
    );
    json_string_field(
        out,
        indent + 2,
        "verify_command",
        &card.verify_command,
        true,
    );
    if let Some(project) = card.project_verify.as_ref().and_then(|route| route.json()) {
        out.push_str(&format!(
            "{}\"project_verify\": {project},\n",
            "  ".repeat(indent + 2)
        ));
    }
    if let Some(cwd) = card.verify_cwd.as_deref() {
        json_string_field(out, indent + 2, "verify_cwd", cwd, true);
    }
    json_string_field(
        out,
        indent + 2,
        "verify_command_confidence",
        &card.verify_command_confidence,
        true,
    );
    json_optional_string_field(
        out,
        indent + 2,
        "receipt_command",
        card.receipt_command.as_deref(),
        true,
    );
    json_string_field(
        out,
        indent + 2,
        "receipt_status",
        &card.receipt_status,
        true,
    );
    json_string_field(
        out,
        indent + 2,
        "receipt_guidance",
        &card.receipt_guidance,
        true,
    );
    json_string_array_field_refs(
        out,
        indent + 2,
        "stop_conditions",
        &card.stop_conditions,
        true,
    );
    json_string_array_field_refs(out, indent + 2, "limits", &card.limits, false);
    out.push_str(&format!("{sp}}}"));
}

fn json_string_field(out: &mut String, indent: usize, name: &str, value: &str, trailing: bool) {
    out.push_str(&format!(
        "{}\"{}\": \"{}\"{}\n",
        " ".repeat(indent),
        name,
        json_escape(value),
        if trailing { "," } else { "" }
    ));
}

fn json_optional_string_field(
    out: &mut String,
    indent: usize,
    name: &str,
    value: Option<&str>,
    trailing: bool,
) {
    let sp = " ".repeat(indent);
    match value {
        Some(value) => out.push_str(&format!(
            "{sp}\"{name}\": \"{}\"{}\n",
            json_escape(value),
            if trailing { "," } else { "" }
        )),
        None => out.push_str(&format!(
            "{sp}\"{name}\": null{}\n",
            if trailing { "," } else { "" }
        )),
    }
}

fn json_string_array_field(
    out: &mut String,
    indent: usize,
    name: &str,
    values: &[&str],
    trailing: bool,
) {
    let owned = values
        .iter()
        .map(|value| (*value).to_string())
        .collect::<Vec<_>>();
    json_string_array_field_refs(out, indent, name, &owned, trailing);
}

fn json_string_array_field_refs(
    out: &mut String,
    indent: usize,
    name: &str,
    values: &[String],
    trailing: bool,
) {
    let sp = " ".repeat(indent);
    out.push_str(&format!("{sp}\"{name}\": ["));
    for (idx, value) in values.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format!("\"{}\"", json_escape(value)));
    }
    out.push_str(&format!("]{}\n", if trailing { "," } else { "" }));
}

fn push_python_first_use_md(out: &mut String, first_use: &PilotPythonFirstUse) {
    out.push_str("## Python Preview First Use\n\n");
    out.push_str(&format!("- Result: {}\n", first_use.status.plain_label()));
    out.push_str("- Language: `python` (`preview`)\n");
    out.push_str("- Boundary: `preview_advisory_only`\n");
    out.push_str(&format!(
        "- Python findings: `{}`\n",
        first_use.findings_total
    ));
    out.push_str(&format!(
        "- Repair cards: `{}`\n",
        first_use.repair_cards_total
    ));
    out.push_str(&format!(
        "- Limitations: `{}`\n",
        first_use.limitation_count
    ));
    if let Some(error) = first_use.analysis_error.as_deref() {
        out.push_str(&format!("- Analysis note: `{}`\n", error));
    }
    if let Some(card) = first_use.top_repair_card.as_ref() {
        out.push('\n');
        push_python_repair_card_md(out, card);
    } else {
        out.push_str("\nNo Python repair card was selected for this run.\n\n");
    }
}

fn push_python_repair_card_md(out: &mut String, card: &PythonRepairCard) {
    let one_line = |text: &str| card.line_break_names.spell_in(text);
    out.push_str("- Top Python repairable gap:\n");
    out.push_str(&format!("  - Gap: `{}`\n", card.canonical_gap_id));
    out.push_str(&format!("  - Repair action: `{}`\n", card.repair_action));
    out.push_str(&format!("  - Changed owner: `{}`\n", card.changed_owner));
    out.push_str(&format!(
        "  - Changed behavior: {}\n",
        one_line(&card.changed_behavior)
    ));
    out.push_str(&format!(
        "  - Current test evidence: {}\n",
        one_line(&card.current_test_evidence)
    ));
    out.push_str(&format!(
        "  - Missing discriminator: `{}`\n",
        card.missing_discriminator
    ));
    out.push_str(&format!(
        "  - Recommended test shape: {}\n",
        one_line(&card.recommended_test_shape)
    ));
    out.push_str(&format!(
        "  - Suggested assertion: {}\n",
        card.suggested_assertion
    ));
    out.push_str(&format!(
        "  - Suggested test target: `{}` in `{}`\n",
        card.suggested_test_name,
        one_line(&card.suggested_test_file)
    ));
    match card.one_line_verify_display() {
        Some(verify) => out.push_str(&format!("  - Verify: `{verify}`\n")),
        None => out.push_str(&format!("  - Verify: {NO_VERIFIED_COMMAND}\n")),
    }
    if let Some(command) = card.receipt_command.as_deref() {
        out.push_str(&format!("  - Receipt: `{command}`\n"));
    } else {
        out.push_str(&format!("  - Receipt status: `{}`\n", card.receipt_status));
    }
    out.push_str(&format!(
        "  - Receipt guidance: {}\n",
        card.receipt_guidance
    ));
    out.push('\n');
}

fn push_python_first_use_terminal(out: &mut String, first_use: &PilotPythonFirstUse) {
    out.push_str("Python preview:\n");
    out.push_str(&format!("  result: {}\n", first_use.status.plain_label()));
    out.push_str("  language: python (preview)\n");
    out.push_str(&format!("  findings: {}\n", first_use.findings_total));
    out.push_str(&format!(
        "  repair cards: {}\n",
        first_use.repair_cards_total
    ));
    out.push_str(&format!("  limitations: {}\n", first_use.limitation_count));
    if let Some(error) = first_use.analysis_error.as_deref() {
        out.push_str(&format!("  analysis note: {error}\n"));
    }
    if first_use.top_repair_card.is_none() {
        out.push_str("  top repair card: none\n");
    }
    out.push('\n');
}

fn push_python_repair_card_terminal(out: &mut String, card: &PythonRepairCard) {
    let one_line = |text: &str| card.line_break_names.spell_in(text);
    out.push_str("  language: python (preview)\n");
    out.push_str(&format!("  gap: {}\n", card.canonical_gap_id));
    out.push_str(&format!("  repair action: {}\n", card.repair_action));
    out.push_str(&format!("  changed owner: {}\n", card.changed_owner));
    out.push_str(&format!(
        "  changed behavior: {}\n",
        one_line(&card.changed_behavior)
    ));
    out.push_str(&format!(
        "  current test evidence: {}\n",
        one_line(&card.current_test_evidence)
    ));
    out.push_str(&format!(
        // #4381: the label comes from the shared gap-vocabulary authority.
        "  {}: {}\n",
        crate::output::gap_vocabulary::MISSING_DISCRIMINATOR_LABEL,
        card.missing_discriminator
    ));
    out.push_str(&format!(
        "  recommended repair: {} {} in {}\n",
        repair_action_label(&card.repair_action),
        card.suggested_test_name,
        one_line(&card.suggested_test_file)
    ));
    out.push_str(&format!(
        "  test shape: {}\n",
        one_line(&card.recommended_test_shape)
    ));
    out.push_str(&format!("  assertion: {}\n", card.suggested_assertion));
    out.push_str(&format!(
        "  verify: {}\n",
        card.one_line_verify_display()
            .as_deref()
            .unwrap_or(NO_VERIFIED_COMMAND)
    ));
    if let Some(command) = card.receipt_command.as_deref() {
        out.push_str(&format!("  receipt: {command}\n"));
    } else {
        out.push_str(&format!("  receipt status: {}\n", card.receipt_status));
    }
    out.push_str(&format!("  receipt guidance: {}\n", card.receipt_guidance));
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn repair_action_label(action: &str) -> &'static str {
    match action {
        "strengthen_existing_test" => "strengthen",
        "add_new_test" => "add a new test beside",
        _ => "add or strengthen",
    }
}

/// #9244 item 3: shared placeholder-assertion wording. The helper lives in
/// `output::placeholder_assertion` so the other human handoff lines use the
/// same fill-in note.
fn push_assertion_shape(out: &mut String, shape: &str, drafted: bool) {
    crate::output::placeholder_assertion::push_drafted_terminal_assertion(
        out, "  ", shape, drafted,
    );
}

#[cfg(test)]
mod start_step_tests;
