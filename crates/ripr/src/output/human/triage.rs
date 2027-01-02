use crate::agent::loop_commands::shell_arg;
use crate::analysis::test_stub::{SAME_BOUNDARY_OUTPUT_GUIDANCE, TestStubRefusal};
use crate::analysis::{SourceRoleContext, classify_with, seeds_diff_probes};
use crate::app::RepairRouteRefusal;
use crate::app::test_stub::{StubChoice, StubPreview, StubRouteDecision};
use crate::app::{
    CheckDiffProvenance, CheckOutput, FindingDrillIn, FindingNavigation, GapRepairRoute,
    RepairRoute,
};
use crate::config::RiprConfig;
use crate::domain::ProbeFamily;
use crate::domain::{
    CanonicalNextActionV1, ExposureClass, Finding, LanguageId, NextActionAlternative,
    NextActionCheckCase, NextActionCurrentness, NextActionDiffSource, NextActionInput,
    NextActionProducer, NextActionStop, RelationConfidence, StaticLimitKind,
    current_command_platform, select_canonical_next_action,
};
use crate::output::count_noun::count_noun;
use crate::output::gap_order::is_unexplained_no_path;
use crate::output::path::display_path;
use crate::output::preview_actionability::{
    preview_actionability_for, repo_scope_no_repair_reason,
};
use crate::output::python_repair_card::python_repair_card;
use crate::output::typescript_packet_projection::typescript_gap_record_for;
use std::collections::BTreeSet;

mod change_kind;
mod possible_gaps;
mod preview_action;
mod python_declaration;
mod removal_action;
mod repeats;
mod top_gap_action;
mod unparsed_file;

mod hidden_row;

/// A changed Python predicate that holds several relational comparisons, as
/// the boundary analysis names it in the Missing check (`The changed predicate
/// `rate < 0 or rate >= 1` holds 2 relational comparisons; ...`). #13790 only
/// names this reason and the by-hand test shape where the shared readiness
/// owner already declined the gap; it never decides readiness.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MultiComparisonPredicate {
    pub(crate) condition: String,
    pub(crate) comparisons: usize,
}

impl MultiComparisonPredicate {
    /// Why no repair target exists, in plain words.
    pub(crate) fn reason(&self) -> String {
        format!(
            "the changed predicate `{}` holds {} comparisons, so static evidence cannot tell which boundary a test pins",
            self.condition, self.comparisons
        )
    }

    /// The by-hand test shape: one row per boundary, naming each boundary
    /// equality when every comparison is a plain `left OP right` (or a chain
    /// of them), otherwise the shape alone.
    pub(crate) fn manual_test_shape(&self) -> String {
        match self.boundary_equalities() {
            Some(rows) => format!(
                "add one test row per boundary ({})",
                rows.iter()
                    .map(|row| format!("`{row}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            None => "add one test row per boundary of the predicate".to_string(),
        }
    }

    fn boundary_equalities(&self) -> Option<Vec<String>> {
        const OPERATORS: [&str; 6] = ["<=", ">=", "==", "!=", "<", ">"];
        let mut rows = Vec::new();
        let normalized = self.condition.replace(" and ", " or ");
        for part in normalized.split(" or ") {
            let part = part.trim().trim_start_matches('(').trim_end_matches(')');
            let mut operands = Vec::new();
            let mut rest = part;
            loop {
                let next = OPERATORS
                    .iter()
                    .filter_map(|op| rest.find(op).map(|at| (at, op.len())))
                    .min_by_key(|(at, len)| (*at, usize::MAX - len));
                match next {
                    Some((at, len)) => {
                        // The producer counts only relational operators, so
                        // an equality term would add a row it never counted:
                        // keep the shape alone for mixed predicates.
                        if matches!(rest.get(at..at + len)?, "==" | "!=") {
                            return None;
                        }
                        operands.push(rest.get(..at)?.trim());
                        rest = rest.get(at + len..)?;
                    }
                    None => {
                        operands.push(rest.trim());
                        break;
                    }
                }
            }
            if operands.len() < 2 {
                return None;
            }
            for pair in operands.windows(2) {
                let [left, right] = *pair else {
                    return None;
                };
                let simple = |operand: &str| {
                    !operand.is_empty()
                        && operand
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
                };
                if !simple(left) || !simple(right) {
                    return None;
                }
                let literal = |operand: &str| operand.parse::<f64>().is_ok();
                let row = if literal(left) && !literal(right) {
                    format!("{right} == {left}")
                } else {
                    format!("{left} == {right}")
                };
                if !rows.contains(&row) {
                    rows.push(row);
                }
            }
        }
        // Name rows only when they match the producer's own count; otherwise
        // (duplicates, an unparsed term) the shape alone is the honest line.
        (rows.len() > 1 && rows.len() == self.comparisons).then_some(rows)
    }
}

/// The several-comparison predicate the Missing check names, if any (#13790).
/// When a weakly exposed Python preview finding declines its repair card for a
/// generic reason, `ripr check` and the gap ledger name whether static
/// evidence printed a Missing check. Shared with the gap-bound agent refusal
/// (#19903) so the two surfaces cannot drift.
pub(crate) fn python_no_card_generic_reason(missing: &[String]) -> &'static str {
    if missing.iter().any(|line| !line.trim().is_empty()) {
        "static evidence names the missing check but not enough to build a card from it"
    } else {
        "static evidence names no concrete missing check"
    }
}

pub(crate) fn has_unresolved_strong_calls(missing: &[String]) -> bool {
    missing
        .iter()
        .any(|line| line.contains("Some strong related calls have unresolved inputs"))
}

pub(crate) fn multi_comparison_predicate(missing: &[String]) -> Option<MultiComparisonPredicate> {
    missing.iter().find_map(|line| {
        let rest = line.split("The changed predicate `").nth(1)?;
        let (condition, rest) = rest.split_once("` holds ")?;
        let (count, _) = rest.split_once(" relational comparisons")?;
        let comparisons = count.trim().parse::<usize>().ok().filter(|n| *n > 1)?;
        let condition = condition.trim();
        (!condition.is_empty()).then(|| MultiComparisonPredicate {
            condition: condition.to_string(),
            comparisons,
        })
    })
}

/// The operand static evidence cannot bind to a test input when a weakly
/// exposed Python boundary finding declines its repair card: the Missing check
/// names the equality (`amount == DISCOUNT_THRESHOLD`) but one side reads
/// `observed <operand> values: unresolved`. #11103 keeps the decline
/// fail-closed (no gap id, no card) and only names the unbindable operand in
/// the Safe-next-action text instead of the generic line.
pub(crate) fn unresolved_boundary_operand(missing: &[String]) -> Option<String> {
    missing.iter().find_map(|line| {
        if !line.contains("changed predicate boundary") {
            return None;
        }
        line.split("; ").find_map(|segment| {
            segment
                .strip_prefix("observed ")
                // The Missing check is prose: the final segment ends with a
                // sentence period after `unresolved`.
                .map(|rest| rest.trim_end_matches('.'))
                .and_then(|rest| rest.strip_suffix("values: unresolved"))
                .map(|operand| operand.trim().to_string())
                .filter(|operand| !operand.is_empty())
        })
    })
}

/// The related test whose assertion already calls the owner on the changed
/// boundary but which static evidence cannot read as an exact check (#17344).
/// The producer records it as `uncredited_boundary_assertion: <assertion>
/// (<test>)` and withholds the repair card; the Safe next action then asks to
/// run that test first instead of prescribing a new one, so it agrees with the
/// Missing check. Shared with the gap ledger so the two wordings cannot drift.
///
/// #17435: a withheld card for an uncredited membership assertion on the
/// owner's result (`uncredited_membership_assertion: ..`) counts the same, so
/// every route that refuses a boundary-withheld card refuses this one too.
pub(crate) fn uncredited_boundary_test(evidence: &[String]) -> Option<String> {
    uncredited_test_after(evidence, "uncredited_boundary_assertion: ")
        .or_else(|| uncredited_membership_test(evidence))
}

/// The related test whose membership assertion already checks the owner's
/// result against a collection (#17435).
pub(crate) fn uncredited_membership_test(evidence: &[String]) -> Option<String> {
    uncredited_test_after(evidence, "uncredited_membership_assertion: ")
}

fn uncredited_test_after(evidence: &[String], prefix: &str) -> Option<String> {
    evidence.iter().find_map(|line| {
        let rest = line.strip_prefix(prefix)?;
        let (_, test) = rest.rsplit_once(" (")?;
        let test = test.strip_suffix(')')?.trim();
        (!test.is_empty()).then(|| test.to_string())
    })
}

/// The reason and manual step for a card withheld by an existing uncredited
/// assertion: the membership wording for #17435, the boundary wording
/// otherwise.
pub(crate) fn uncredited_assertion_reason_and_step(
    evidence: &[String],
) -> Option<(String, &'static str)> {
    if let Some(test) = uncredited_membership_test(evidence) {
        return Some((
            format!(
                "`{test}` already checks the changed code's result against a collection, but static evidence cannot read that membership check as an exact check"
            ),
            "run that test against the change first, and strengthen it by hand only if it still passes",
        ));
    }
    uncredited_test_after(evidence, "uncredited_boundary_assertion: ")
        .map(|test| uncredited_boundary_reason_and_step(&test))
}

/// Reason and manual step for a Python finding whose card is withheld because
/// an existing test already calls the owner on the changed boundary (#17344).
pub(crate) fn uncredited_boundary_reason_and_step(test: &str) -> (String, &'static str) {
    (
        format!(
            "`{test}` already calls the changed code on the changed boundary, but static evidence cannot read its assertion as an exact check"
        ),
        "run that test against the change first, and strengthen it by hand only if it still passes",
    )
}

use self::hidden_row::{HiddenTail, hidden_tail};
use super::sections::{one_line, render_finding_digest_with_config};

pub(crate) struct HumanTriage<'a> {
    pub(crate) state: HumanTriageState,
    pub(crate) selected: Option<&'a Finding>,
    /// Every considered (non-suppressed) finding the default human render does
    /// not show: the lower-ranked candidates plus, when nothing was
    /// candidate-actionable, all of them. #4320 names them in `Hidden:` by
    /// `file:line (class)` so a reader can confirm coverage without a rerun;
    /// #4395(b) summarizes preview / non-Rust identity inline.
    pub(crate) omitted: Vec<&'a Finding>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HumanTriageState {
    TopGap,
    NoActionableGap,
    StaticLimited,
    PreviewLimited,
    MissingScope,
}

impl HumanTriageState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::TopGap => "top_gap",
            Self::NoActionableGap => "no_actionable_gap",
            Self::StaticLimited => "static_limited",
            Self::PreviewLimited => "preview_limited",
            Self::MissingScope => "missing_scope",
        }
    }

    /// The state in words; the stable id follows it in parentheses.
    fn plain_label(self) -> &'static str {
        match self {
            Self::TopGap => "a test gap to inspect or repair",
            Self::NoActionableGap => "no gap selected for repair",
            Self::StaticLimited => {
                "ripr cannot tell from reading the code whether tests would notice this"
            }
            Self::PreviewLimited => "preview language, advisory only",
            Self::MissingScope => "nothing in scope",
        }
    }
}

/// The plain `State:` words for a preview finding that ripr could not decide:
/// the answer a Rust finding of these classes gets, then the preview note
/// (#21212). "Advisory" alone did not say that there is no verdict.
const UNDECIDED_PREVIEW_LABEL: &str = "ripr cannot tell from reading the code whether tests would notice this (preview language, advisory only)";

fn leads_with_undecided_preview(triage: &HumanTriage<'_>) -> bool {
    triage.state == HumanTriageState::PreviewLimited
        && triage.selected.is_some_and(|finding| {
            matches!(
                finding.class,
                ExposureClass::StaticUnknown
                    | ExposureClass::InfectionUnknown
                    | ExposureClass::PropagationUnknown
            )
        })
}

/// The plain `State:` words for a top gap whose reach the evidence does not
/// establish (#15336).
const UNCONFIRMED_REACH_TOP_GAP_LABEL: &str = "a possible test gap (test reach not confirmed)";

/// The plain `State:` words for a selected line with no test path and no named
/// limit (`output::gap_order`, #21212).
const NO_PATH_GAP_LABEL: &str = "a possible test gap (no test path found)";
const NO_PATH_SAFE_ACTION: &str =
    "  Safe next action: look at the reason below and the existing tests before adding a test\n";

/// The finding `Start here` names, chosen from `findings` the caller has
/// already cleared of suppressions and owner opt-outs. Shared with the editor
/// (#21212) so the terminal and the editor point at the same change first.
///
/// `ranking_context` supplies decisive verdicts for shadowing (#9346, #21967):
/// when `findings` holds only withheld findings, pass the full current finding
/// list for the file or workspace so an `exposed` row that is never hidden can
/// still demote a shadowed unknown among them.
///
/// Candidate-actionable eligibility (#3281): the lead names a current
/// candidate-side obligation. Base-side evidence and unresolved subjects stay
/// counted findings but never lead. On equal ranks the earliest finding wins.
pub(crate) fn lead_finding<'a>(
    findings: &[&'a Finding],
    root: &std::path::Path,
    config: &RiprConfig,
) -> Option<&'a Finding> {
    lead_finding_with_ranking_context(findings, findings, root, config)
}

pub(crate) fn lead_finding_with_ranking_context<'a>(
    findings: &[&'a Finding],
    ranking_context: &[&'a Finding],
    root: &std::path::Path,
    config: &RiprConfig,
) -> Option<&'a Finding> {
    let role_context = triage_role_context(config);
    // #9346 (same-owner): decisive production verdicts. An unknown
    // production probe is shadowed only by a decisive verdict that covers
    // the same changed behavior, or when the unknown carries no distinct
    // changed behavior of its own (see `decisive_shadows_unknown`);
    // a lone production unknown, or one describing a distinct edit on a
    // different owner or changed line, is not.
    let decisive_findings: Vec<&Finding> = ranking_context
        .iter()
        .copied()
        .filter(|finding| finding.is_candidate_actionable())
        .filter(|finding| {
            matches!(
                finding.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            )
        })
        .filter(|finding| file_role_rank(finding, root, &role_context) == 0)
        .collect();
    let ranked: Vec<(TriageRank<'_>, &'a Finding)> = findings
        .iter()
        .copied()
        .filter(|finding| finding.is_candidate_actionable())
        .map(|finding| {
            (
                triage_rank(finding, root, &role_context, &decisive_findings),
                finding,
            )
        })
        .collect();
    let lead = ranked
        .iter()
        .copied()
        .reduce(|best, next| if next.0 < best.0 { next } else { best })?;
    // #21212: the kind of change decides which line leads, not which finding of
    // that line: the first one keeps its test stub and its next step.
    ranked
        .iter()
        .find(|(rank, _)| rank.without_change_kind() == lead.0.without_change_kind())
        .map(|(_, finding)| *finding)
}

/// #21212: the gap that would lead if `lead` were not an unexplained missing
/// path. The run still holds that gap, so it stays `top_gap` (a consumer of the
/// canonical next action is not told that the whole run is limited because of
/// the order of two rows), and its repair start is still offered.
fn displaced_gap<'a>(
    lead: &Finding,
    considered: &[&'a Finding],
    root: &std::path::Path,
    config: &RiprConfig,
) -> Option<&'a Finding> {
    if !is_unexplained_no_path(lead) {
        return None;
    }
    let others: Vec<&'a Finding> = considered
        .iter()
        .copied()
        .filter(|finding| !is_unexplained_no_path(finding))
        .collect();
    let role_context = triage_role_context(config);
    lead_finding(&others, root, config).filter(|finding| {
        finding.class != ExposureClass::Exposed
            && !is_preview_limited(finding)
            && !is_static_limited(finding)
            && file_role_rank(finding, root, &role_context)
                == file_role_rank(lead, root, &role_context)
    })
}

/// [`displaced_gap`] for a whole run, so the check pipeline can look up its
/// repair start when the selected finding has none.
pub(crate) fn displaced_gap_in<'a>(
    output: &'a CheckOutput,
    config: &RiprConfig,
) -> Option<&'a Finding> {
    let triage = select_human_triage(output, config);
    displaced_gap(triage.selected?, &triage.omitted, &output.root, config)
}

/// #21212: the selected finding is an unexplained missing path in a function
/// the workspace does call. An uncalled function keeps its own, firmer words
/// (#14919).
fn selected_no_path_gap(triage: &HumanTriage<'_>) -> bool {
    triage.selected.is_some_and(|finding| {
        is_unexplained_no_path(finding) && !finding.is_unreferenced_no_static_path()
    })
}

/// Whether the run says it could not read some Rust tests: a changed Rust file
/// it failed on, or an unchanged test file it could only index lexically. A
/// missing path then has an explanation even though the finding names none. A
/// failure in a file of another language explains nothing here.
fn some_rust_tests_were_not_read(output: &CheckOutput) -> bool {
    use crate::analysis_outcome::AnalysisLimitationKind::{ProducerFailure, ProducerTimeout};
    output.analysis_outcome.as_ref().is_some_and(|outcome| {
        outcome.limitations.iter().any(|limitation| {
            let failed = matches!(limitation.kind, ProducerFailure | ProducerTimeout)
                && limitation
                    .path
                    .as_deref()
                    .is_none_or(|path| path.ends_with(".rs"));
            failed
                || limitation.bounded_detail.as_deref().is_some_and(|detail| {
                    detail.starts_with(crate::analysis::language::RUST_LEXICAL_TEST_INDEX_PARTIAL)
                })
        })
    })
}

pub(crate) fn select_human_triage<'a>(
    output: &'a CheckOutput,
    config: &RiprConfig,
) -> HumanTriage<'a> {
    // #13819: owner opt-outs leave triage exactly like policy suppression.
    let suppressed_ids: BTreeSet<&str> = output.withheld_finding_ids();
    let considered: Vec<&'a Finding> = output
        .findings
        .iter()
        .filter(|finding| !suppressed_ids.contains(finding.id.as_str()))
        .collect();
    let visible_findings = considered
        .iter()
        .filter(|finding| finding.is_candidate_actionable())
        .count();
    let selected = lead_finding(&considered, &output.root, config);
    let state = selected.map_or_else(
        || {
            if output.no_scope_provided || explicit_range_is_empty(output) {
                HumanTriageState::MissingScope
            } else if !output.findings.is_empty() && visible_findings == 0 {
                HumanTriageState::NoActionableGap
            } else {
                HumanTriageState::StaticLimited
            }
        },
        |finding| {
            if is_preview_limited(finding) {
                HumanTriageState::PreviewLimited
            } else if finding.class == ExposureClass::Exposed {
                HumanTriageState::NoActionableGap
            } else if is_static_limited(finding)
                && displaced_gap(finding, &considered, &output.root, config).is_none()
            {
                HumanTriageState::StaticLimited
            } else {
                HumanTriageState::TopGap
            }
        },
    );
    // #4320: the hidden set is every considered finding except the one
    // selected finding (identity by finding id, not value equality).
    HumanTriage {
        state,
        selected,
        omitted: considered
            .into_iter()
            .filter(|finding| selected.is_none_or(|chosen| chosen.id != finding.id))
            .collect(),
    }
}

/// #17012: an explicit `--base` whose Git range holds no analyzable changed
/// file is the same empty range the default base reports as missing scope
/// (`no_scope_provided` is set only for a default-scope run, RIPR-SPEC-0083).
/// Without this, the explicit range fell through to `StaticLimited`, so the
/// human render printed no `Safe next action` and the canonical next action
/// named a static limitation for a run that analyzed nothing. The predicate
/// needs a loaded Git range (`analyzed_revisions`), so an empty `--diff FILE`
/// keeps its own disclosure, and no preview-language or per-language run, so
/// a diff that changed only non-Rust source is not reported as empty.
pub(crate) fn explicit_range_is_empty(output: &CheckOutput) -> bool {
    !output.no_scope_provided
        && output.findings.is_empty()
        && output.base.is_some()
        && output.analyzed_revisions.is_some()
        && output.preview_language_advisories.is_empty()
        && output.language_runs.is_empty()
        && output.analysis_outcome.as_ref().is_some_and(|outcome| {
            matches!(
                outcome.kind,
                crate::analysis_outcome::AnalysisOutcomeKind::NoScope
            ) && outcome.counts.changed_file_count == 0
        })
}

/// #15313: the one all-clear decision behind `State: no test gap found`. The
/// Summary asks the same question through this function, so the two lines
/// cannot disagree (a preview-language run whose findings all read noticed
/// keeps its advisory State, and its Summary keeps `N found`).
pub(super) fn reads_all_clear(
    triage: &HumanTriage<'_>,
    output: &CheckOutput,
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) -> bool {
    reads_all_clear_for_case(
        check_case_or_fallback(triage, output, drill_in, provenance),
        output,
    )
}

fn reads_all_clear_for_case(check_case: NextActionCheckCase, output: &CheckOutput) -> bool {
    check_case == NextActionCheckCase::NoDiffFinding && every_finding_reads_noticed(output)
}

/// True when the run is the all-clear a reader can act on: the shared
/// verification owner (`CheckOutput::verification`, the same decision the
/// agent format's `verify=complete` line prints) accepts it, and every
/// finding, shown or not, reads as noticed by a test. Fail-closed: an
/// incomplete or absent outcome, an unanalyzed or partial scope, untracked
/// source left out of the diff, changed files outside a nested root (#17537), a withheld finding, or one finding of any
/// other class keeps the narrower "no gap selected" wording, so the all-clear
/// sentence is never printed over something it does not cover.
fn every_finding_reads_noticed(output: &CheckOutput) -> bool {
    output.verification().is_complete()
        && !output.findings.is_empty()
        && output.withheld_finding_ids().is_empty()
        // #17537: changed files outside a nested root were left out, so the
        // result is not an all-clear for the diff.
        && !output
            .outside_root_changes
            .as_ref()
            .is_some_and(|changes| changes.root_has_changes())
        && output
            .findings
            .iter()
            .all(|finding| finding.class == ExposureClass::Exposed)
}

/// The `Safe next action` line when the selected finding already reads as
/// noticed by a test. It answers the reader's question first (is there
/// anything to do?) and only then states the static-evidence boundary. When
/// other findings are not noticed (a base-side or lower-ranked one), it says
/// how many, so "none" is never read as a verdict on the whole diff.
fn no_diff_finding_safe_action_line(triage: &HumanTriage<'_>, all_noticed: bool) -> String {
    const BOUNDARY: &str = "This is a static reading of the code, not a test run";
    if all_noticed {
        return format!(
            "  Safe next action: none needed; tests appear to notice every changed behavior ripr checked. {BOUNDARY}\n"
        );
    }
    let others = triage
        .omitted
        .iter()
        .filter(|finding| finding.class != ExposureClass::Exposed)
        .count();
    if others == 0 {
        return format!(
            "  Safe next action: none for this change; a test appears to notice it. {BOUNDARY}\n"
        );
    }
    format!(
        "  Safe next action: none for this change; a test appears to notice it. {} did not read as noticed; see below. {BOUNDARY}\n",
        count_noun(others, "other finding", "other findings")
    )
}

/// #18008: the leading `Start here` line for a run whose limitation is
/// `unresolved_conflict_markers` while Git has a merge, rebase or cherry-pick
/// in progress at the analysis root. It reuses the operation text the doctor
/// advisory names; without both the limitation and a live operation (for
/// example conflict markers in a `--diff` file) nothing is printed, so every
/// other run keeps its `Start here` bytes.
fn interrupted_operation_line(output: &CheckOutput) -> Option<String> {
    let has_conflict_markers = output.analysis_outcome.as_ref().is_some_and(|outcome| {
        outcome.limitations.iter().any(|limitation| {
            limitation.kind
                == crate::analysis_outcome::AnalysisLimitationKind::UnresolvedConflictMarkers
        })
    });
    if !has_conflict_markers {
        return None;
    }
    let step =
        crate::analysis::git_operation_step(&output.root, Some(std::time::Duration::from_secs(5)))?;
    Some(format!(
        "  Interrupted: {} in progress; its conflict regions are not read as changes, so this run is incomplete. Finish it (`{}`) or abort it (`{}`), then rerun `ripr check`\n",
        step.name, step.finish, step.abort
    ))
}

pub(crate) fn render_human_triage(
    out: &mut String,
    triage: &HumanTriage<'_>,
    output: &CheckOutput,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) {
    // First run only: the full Evidence legend once, never between the
    // finding and its next step (#10481). Only a run that prints a finding
    // digest gets it; empty, base-side and suppressed runs have no evidence
    // line for it to explain.
    //
    // #17835: it closes the report-header paragraph, above `Start here:`. It
    // used to follow the routes, so a first run ended in twelve lines of
    // definitions and an 80x24 terminal showed no part of the action block
    // when the command returned. The block's bytes and the run's line count
    // are unchanged.
    if triage.selected.is_some()
        && let Some(legend) = super::sections::evidence_legend_block(config)
    {
        let own_paragraph = out.ends_with("\n\n");
        if own_paragraph {
            out.pop();
        }
        out.push_str("  Evidence terms:\n");
        out.push_str(legend);
        if own_paragraph {
            out.push('\n');
        }
    }
    out.push_str("Start here:\n");
    // #18008: a run stopped by unresolved conflict markers inside an
    // in-progress merge/rebase leads with the operation's finish-or-abort step.
    if let Some(line) = interrupted_operation_line(output) {
        out.push_str(&line);
    }
    // #8165: the default (bounded) human render speaks plain language only;
    // the `HumanTriageState` schema token stays in machine surfaces.
    // The canonical decision (#6304) selects the line family, so the decision
    // has one authority.
    let check_case = check_case_or_fallback(triage, output, drill_in, provenance);
    let all_noticed = reads_all_clear_for_case(check_case, output);
    let first_test_owner = triage.selected.and_then(|finding| {
        let first = super::no_path_note::first_test(finding)?;
        let owner = finding.probe.owner.as_ref()?;
        Some((first, owner.0.rsplit("::").next()?))
    });
    out.push_str(&format!(
        "  State: {}\n",
        if all_noticed {
            "no test gap found"
        } else if let Some((first, _)) = first_test_owner {
            first.no_tests
        } else if triage.selected.is_none()
            && triage.state == HumanTriageState::NoActionableGap
            && removal_action::is_removal_only(&triage.omitted)
        {
            // #15335: name why nothing is selected for a removal-only run.
            removal_action::REMOVAL_ONLY_STATE
        } else if triage.state == HumanTriageState::TopGap
            && triage.selected.is_some_and(|finding| {
                super::sections::reach_claim_is_unsupported(&finding.class, &finding.ripr)
            })
        {
            // #15336: the selected finding's reach is not established, so it
            // is a possible gap. The `top_gap` state id and the canonical
            // next action are unchanged; only the words are.
            UNCONFIRMED_REACH_TOP_GAP_LABEL
        } else if leads_with_undecided_preview(triage) {
            UNDECIDED_PREVIEW_LABEL
        } else if selected_no_path_gap(triage) {
            // #21212: such a line leads because it is the likeliest real gap,
            // so the words must not call it undecided, unless the run could
            // not read some Rust tests and the missing path may be there.
            if some_rust_tests_were_not_read(output) {
                HumanTriageState::StaticLimited.plain_label()
            } else {
                NO_PATH_GAP_LABEL
            }
        } else {
            triage.state.plain_label()
        }
    ));
    // #10709: the one recommended route is stated only when the Safe next
    // action line and the `Next` block can both name it, so they cannot
    // disagree about which command is recommended.
    let recommend_start = check_case == NextActionCheckCase::PreviewAdvisory
        && recommends_gap_repair_start(triage.selected, drill_in);
    // #14173, #20589: the digest is rendered once, before the action line,
    // so a selected gap's `Next step` can take the action line's place.
    let mut digest = triage.selected.map(|finding| {
        render_finding_digest_with_config(finding, config, &output.root, &output.findings)
    });
    // #20589: true once the `Removed code` block has named every finding.
    let mut removed_lines_listed = false;
    // #23085: a file with a syntax error is fixed before any test is written.
    let unparsed_step = triage
        .selected
        .and_then(|finding| unparsed_file::next_step(output, finding));
    match check_case {
        NextActionCheckCase::TopGap | NextActionCheckCase::StaticLimited
            if let Some(step) = unparsed_step =>
        {
            // The finding's own instruction would ask for a test too early.
            let _ = digest
                .as_mut()
                .and_then(top_gap_action::take_next_step_line);
            out.push_str(&step);
        }
        NextActionCheckCase::TopGap
        | NextActionCheckCase::StaticLimited
        | NextActionCheckCase::PreviewAdvisory
            if let Some((first, owner)) = first_test_owner =>
        {
            out.push_str(&format!(
                "  Safe next action: write a first {} test for `{owner}`\n",
                first.language
            ));
        }
        NextActionCheckCase::TopGap => {
            match digest
                .as_mut()
                .and_then(top_gap_action::take_next_step_line)
            {
                Some(next_step) => out.push_str(&next_step),
                None if selected_no_path_gap(triage) => out.push_str(NO_PATH_SAFE_ACTION),
                None => out.push_str(top_gap_action::NO_NEXT_STEP_LINE),
            }
        }
        NextActionCheckCase::CandidateFilterHidAll => {
            // #4320: findings exist but the #3281 candidate filter hid
            // every one — the run is not a policy suppression. Claiming
            // suppression contradicts the suppression block (which listed
            // nothing) and misleads the reader about what happened to the
            // findings. #4320 review: the framing must also keep the
            // currentness distinction — `unresolved_subject` is the
            // explicit unknown, not base-side evidence.
            out.push_str(&no_selection_safe_action_line(
                &triage.omitted,
                rerun_format_flags(output),
            ));
            // #15617: a removal-only run also lists what was removed.
            if let Some((rows, all_listed)) = removal_action::removal_only_rows(
                &output.root,
                &triage.omitted,
                rerun_format_flags(output),
            ) {
                out.push_str(&rows);
                removed_lines_listed = all_listed;
            }
        }
        NextActionCheckCase::SuppressedByPolicy => {
            // #13819: a run whose findings an owner opt-out withheld names
            // that block, not a policy it never loaded.
            out.push_str(match (output.suppression.is_some(), output.owner_opt_outs.is_empty()) {
                (false, false) => {
                    "  Safe next action: all findings are withheld because the changed function or an enclosing scope carries #[mutants::skip]; review the owner opt-out block before treating this run as actionable\n"
                }
                (true, false) => {
                    "  Safe next action: all findings are suppressed by policy or withheld by #[mutants::skip]; review the suppression and owner opt-out blocks before treating this run as actionable\n"
                }
                _ => {
                    "  Safe next action: all findings are suppressed by policy; review the suppression block before treating this run as actionable\n"
                }
            });
        }
        NextActionCheckCase::NoDiffFinding => {
            out.push_str(&no_diff_finding_safe_action_line(triage, all_noticed));
        }
        NextActionCheckCase::StaticLimited => {
            let plain_no_path = triage.selected.is_some_and(|finding| {
                finding.class == ExposureClass::NoStaticPath && finding.static_limit_kind.is_none()
            });
            // #20589: as for a selected gap, the digest's own instruction
            // takes the place of a line that only sends the reader to it.
            match digest
                .as_mut()
                .and_then(top_gap_action::take_next_step_line)
            {
                Some(next_step) => out.push_str(&next_step),
                None if plain_no_path => out.push_str(NO_PATH_SAFE_ACTION),
                None => out.push_str(
                    "  Safe next action: look at the reason below before adding a test\n",
                ),
            }
        }
        NextActionCheckCase::PreviewAdvisory => {
            // #2273: the shared repair-packet validator is the only authority
            // on packet completeness, and the line must name the real blocker:
            // a complete packet stays advisory (do not tell the operator to
            // complete fields that are already present); a blocked packet with
            // no missing fields AND a structured static-limit kind is held by
            // that named limitation, not by absent fields; anything else has
            // genuinely missing fields. Languages without a structured preview
            // packet (for example Python) fall through to the generic line.
            match triage.selected.and_then(preview_actionability_for) {
                Some(actionability) if actionability.repair_packet_ready => {
                    out.push_str(&complete_packet_preview_safe_action(
                        &output.root,
                        triage.selected,
                        &actionability.repair_route,
                        recommend_start,
                    ));
                }
                Some(actionability)
                    if actionability.missing_actionability_fields.is_empty()
                        && triage
                            .selected
                            .is_some_and(|finding| finding.static_limit_kind.is_some()) =>
                {
                    // #17693: a limit raised from the changed production code is
                    // not resolved by a test change, so a rerun does not clear it.
                    let production_side = triage.selected.is_some_and(|finding| {
                        matches!(
                            finding.language,
                            Some(LanguageId::TypeScript | LanguageId::JavaScript)
                        ) && finding
                            .static_limit_kind
                            .is_some_and(|kind| kind.is_production_side_in_typescript())
                    });
                    if production_side {
                        out.push_str(
                            "  Safe next action: preview-language evidence is advisory; the repair packet is blocked by a named static limitation that comes from the changed production code, so a test change will not clear it; check the changed behavior by hand\n",
                        );
                    } else {
                        out.push_str(
                            "  Safe next action: preview-language evidence is advisory; a named analysis limit, not a missing field, keeps this finding from a repair packet; follow the Next step below by hand, then rerun `ripr check`\n",
                        );
                    }
                }
                not_ready => match triage.selected {
                    Some(finding) if finding.language == Some(LanguageId::Python) => {
                        out.push_str(&python_preview_safe_action(
                            finding,
                            recommend_start,
                        ));
                    }
                    Some(finding) if finding.class == ExposureClass::Exposed => {
                        out.push_str(EXPOSED_PREVIEW_SAFE_ACTION);
                    }
                    // #20451: when the classifier also stopped on another
                    // blocker (reach only through same-module callers, an
                    // unresolved path), that blocker decides the verdict, and
                    // making the expected value a literal would change nothing.
                    // Name the classifier's own step instead.
                    Some(finding)
                        if !finding.stop_reasons.is_empty()
                            && typescript_dynamic_blocker_for(finding).is_some()
                            && let Some(step) = typescript_stop_reason_step(finding) =>
                    {
                        let step = super::sections::name_finding_language(finding, step);
                        out.push_str(&format!(
                            "  Safe next action: {step}, then rerun `ripr check`. No repair is started for this finding: `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it\n"
                        ));
                    }
                    // #22023: a readable exact check exists, but the owner
                    // computes the compared value. Another test ripr could not
                    // read must not stand in for it.
                    Some(finding)
                        if let Some(blocker) = typescript_local_boundary_blocker_for(finding) =>
                    {
                        let blocker = super::sections::name_finding_language(finding, blocker);
                        out.push_str(&format!(
                            "  Safe next action: {blocker}; run the related tests with only this line as it was before (adding back any name it needs that no longer exists), then as it is now: if an assertion fails on exactly one of the two, the change is covered and needs no new test; if none does, add an exact test whose input makes them differ. No repair is started for this finding: `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it\n"
                        ));
                    }
                    // An unresolved expected value (a named TypeScript limitation)
                    // is worded for the person who must act on it: which test line
                    // and matcher, why ripr cannot tell, and what to do. The raw
                    // limitation id stays in evidence only.
                    Some(finding)
                        if let Some(blocker) = typescript_dynamic_blocker_for(finding) =>
                    {
                        let blocker = super::sections::name_finding_language(finding, blocker);
                        let advice = if blocker.contains("expects `undefined`") {
                            "check by hand that the test covers this change"
                        } else if blocker.contains("contains variables") {
                            "pin the member values as literals, or check by hand that the test covers this change"
                        } else {
                            "replace that expected value with a literal, or check by hand that the test covers this change"
                        };
                        // #17780: on a changed comparison the expected value
                        // only matters when that test's input is at the
                        // boundary; elsewhere a literal would not make the
                        // test cover the change, so name both cases.
                        let advice = match typescript_missing_boundary(finding) {
                            Some(boundary) => format!(
                                "if that test's input is at the changed boundary `{boundary}`, {advice}; if it is not, add a test input at that boundary and assert the exact result"
                            ),
                            None => advice.to_string(),
                        };
                        out.push_str(&format!(
                            "  Safe next action: {blocker}; {advice}, then rerun `ripr check`. No repair is started for this finding: `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it\n"
                        ));
                    }
                    // #7384: TypeScript named limitations deliberately leave
                    // `static_limit_kind` unset, so the structured branch above
                    // never fires and this line fell through to generic
                    // packet-contract jargon while the real reason sat in an
                    // evidence line no human surface rendered. Name the
                    // limitation and its real producer rationale, the way
                    // `python_preview_safe_action` names a Python one.
                    Some(finding)
                        if matches!(
                            finding.language,
                            Some(LanguageId::TypeScript) | Some(LanguageId::JavaScript)
                        ) && typescript_named_limitation_why(finding).is_some() =>
                    {
                        if let Some(why) = typescript_named_limitation_why(finding) {
                            let why = super::sections::name_finding_language(finding, why);
                            // #8630: named limitations refuse projection before
                            // packet validation. Internal missing fields are
                            // diagnostics, not inputs the operator can fill.
                            out.push_str(&preview_action::unrouted(
                                preview_action::CHECK_BY_HAND,
                                &format!(", because of the named static limitation: {why};"),
                            ));
                        }
                    }
                    Some(finding) if let Some(actionability) = not_ready.as_ref() => {
                        out.push_str(&packet_closed_preview_safe_action(
                            finding,
                            &actionability.why_not_actionable,
                        ));
                    }
                    _ => out.push_str(
                        "  Safe next action: preview-language evidence is advisory; complete the missing repair-packet fields before acting\n",
                    ),
                },
            }
        }
        // #4012: on an established-but-empty range the scope was provided
        // (a default base was resolved and compared) — the honest action is
        // to change something, not to provide a scope.
        NextActionCheckCase::ScopeMissing => {
            // RIPR-SPEC-0116: a working-tree read already includes staged
            // and unstaged tracked edits, so `--worktree` is no remedy there;
            // only untracked files (intent-to-add) or a new edit can add scope.
            // #16956: an analysis root nested below the repository top level
            // cannot see edits elsewhere; "make a change" would be wrong.
            if let Some(changes) = output
                .outside_root_changes
                .as_ref()
                .filter(|changes| !changes.root_has_changes())
            {
                out.push_str(&format!(
                    "  Safe next action: this root has no changes, but {}; run `{}` to analyze them\n",
                    super::escape_terminal_display(&changes.summary()),
                    super::escape_terminal_display(&changes.command())
                ));
            } else if super::untracked_repair_in_start_here(output) {
                // #17931: the untracked repair owns this line, but a deletion
                // in the same run keeps its not-an-all-clear disclosure.
                let deleted = output
                    .base
                    .as_deref()
                    .and_then(|base| {
                        crate::analysis::deleted_files_scope_fact(output.analysis_outcome.as_ref())
                            .map(|deleted| {
                                format!(
                                    ". Also, against `{base}`, {}; this is not an all-clear for the deleted behavior or the tests it held; review them by hand",
                                    super::escape_terminal_display(&deleted)
                                )
                            })
                    })
                    .unwrap_or_default();
                out.push_str(&format!(
                    "  Safe next action: {}{deleted}\n",
                    super::untracked_repair(output)
                ));
            } else if let Some(base) = output.base.as_deref()
                && let Some(deleted) =
                    crate::analysis::deleted_files_scope_fact(output.analysis_outcome.as_ref())
            {
                // #17931: a deletion is a change. Never tell the reader that
                // nothing changed; name what was deleted and that ripr cannot
                // analyze it.
                out.push_str(&format!(
                    "  Safe next action: against `{base}`, {}; this is not an all-clear for the deleted behavior or the tests it held; review them by hand, or change a remaining file and re-run\n",
                    super::escape_terminal_display(&deleted)
                ));
            } else if output.analysis_outcome.as_ref().is_some_and(|outcome| {
                outcome.limitations.iter().any(|limitation| {
                    limitation.kind
                        == crate::analysis_outcome::AnalysisLimitationKind::RequestedScopeExcluded
                })
            }) {
                // #20768: files did change, and the scope note above names them.
                out.push_str(
                    "  Safe next action: the changed files named in the scope note above were left out of this check; if one is hand-written, take its mark or pattern away and re-run\n",
                );
            } else if let Some(base) = output.base.as_deref()
                && crate::output::analyzed_revisions::is_working_tree_read(output)
            {
                out.push_str(&format!(
                    "  Safe next action: the working tree has no changed tracked files against `{base}`; make a change, or `git add -N <path>` a new file, and re-run\n"
                ));
            } else if let Some(base) = output.base.as_deref()
                && output
                    .analyzed_revisions
                    .as_ref()
                    .is_some_and(crate::output::analyzed_revisions::head_is_contained_in_base)
            {
                // #14265: the base is ahead of HEAD and HEAD has no commit of
                // its own, so committing "a change" is not the missing step
                // the generic line implies: the reader is on a branch that is
                // behind or already merged. Name that, then the two real moves.
                if head_has_parent(&output.root) {
                    out.push_str(&format!(
                        "  Safe next action: HEAD is already contained in `{base}` (it has no commit that `{base}` lacks), so there is no diff; switch to the branch that has your change, or to check the last commit run `ripr check --base HEAD~1{}`\n",
                        last_commit_retry_mode_flag(output)
                    ));
                } else {
                    out.push_str(&format!(
                        "  Safe next action: HEAD is already contained in `{base}` (it has no commit that `{base}` lacks), so there is no diff; switch to the branch that has your change, or commit a change and re-run\n"
                    ));
                }
            } else if let Some(base) = output.base.as_deref()
                && (head_is_on_branch(&output.root, base)
                    // #15326: a clone's `origin/<branch>` base at HEAD's own
                    // commit, under the shared #7644 identity rule.
                    || crate::analysis::base_is_checked_out_head(&output.root, base, None))
            {
                // #13036: when HEAD has a parent, the usual intent is "check the
                // last commit", so print that command instead of leaving it to
                // be guessed.
                //
                // A new file that was never `git add`ed is the usual first-run
                // reason for this empty range: lead with the staging repair
                // the header names, not with "edit a tracked file".
                if output.unanalyzed_working_tree
                    && !output.untracked_working_tree_source_paths.is_empty()
                {
                    let listing = crate::output::analyzed_revisions::name_paths(
                        &output.untracked_working_tree_source_paths,
                        super::escape_terminal_display,
                    );
                    out.push_str(&format!(
                        "  Safe next action: ripr cannot see the untracked file(s) ({listing}); run `git add -N <paths>` (intent-to-add) then `ripr check --worktree`, or pass `--diff PATH`\n"
                    ));
                } else if last_commit_retry_applies(output) {
                    out.push_str(&format!(
                        "  Safe next action: you are on `{base}`, which is the comparison base, so there is no diff; to check the last commit run `ripr check --base HEAD~1{}` (or edit a tracked source file, or switch to a feature branch)\n",
                        last_commit_retry_mode_flag(output)
                    ));
                } else {
                    out.push_str(&format!(
                        "  Safe next action: you are on `{base}`, which is the comparison base; edit a tracked source file or switch to a feature branch\n"
                    ));
                }
            } else if let Some(base) = output.base.as_deref()
                && let Some(candidate) = empty_diff_base_candidate(output, base)
            {
                // The analyzed base resolved to HEAD itself, so committing
                // or `--worktree` against it stays empty; the one canonical
                // remediation is the probed other base, named identically
                // on stderr by the check hedge (#7644).
                out.push_str(&format!(
                    "  Safe next action: no changed files were compared against `{base}`; pass `--base {candidate}` to compare against `{candidate}` instead\n"
                ));
            } else if let Some(base) = output.base.as_deref()
                && !output.unanalyzed_working_tree
                && output.untracked_working_tree_source_paths.is_empty()
            {
                // A new branch without a commit yet (#20297). A plain rerun
                // reads uncommitted tracked edits, so it needs no flag.
                out.push_str(&format!(
                    "  Safe next action: no changed files were compared against `{base}`; edit a tracked source file or commit a change, then re-run\n"
                ));
            } else if let Some(base) = output.base.as_deref() {
                // "tracked" (#5258): `--worktree` diffs tracked edits only,
                // so the line must not promise it covers untracked files.
                out.push_str(&format!(
                    "  Safe next action: no changed files were compared against `{base}`; commit a change and re-run, or add `--worktree` to include uncommitted tracked edits\n"
                ));
            } else {
                // No base was established: name the same canonical pair
                // every format names (domain::next_action) — provide a diff
                // scope, or explore the whole repository with pilot.
                out.push_str(&format!(
                    "  Safe next action: no analysis scope was provided; run `{}` with BASE set to an existing ref to analyze your changes, or `{}` for whole-repository exploration; this empty output is not an all-clear\n",
                    crate::domain::NO_SCOPE_BASE_COMMAND,
                    crate::domain::WHOLE_REPO_PILOT_COMMAND,
                ));
            }
        }
    }
    if let (Some(finding), Some(mut digest)) = (triage.selected, digest) {
        preview_action::drop_repeated_step(finding, out, &mut digest);
        out.push_str(&digest);
        if let Some(FindingDrillIn::Commands(navigation)) = drill_in {
            // #13502: a candidate-tree subject cannot be replayed by `explain`.
            if !navigation.finding_routes_withheld() {
                out.push_str("\nNext: drill into the top finding:\n");
                // #12431: the finding-id label names the selector domain of the
                // explain/context pair, like the repair start's spot-id label
                // below and the digest's `Gap ID (for scripts):`.
                super::push_labeled_commands(
                    out,
                    "  ",
                    super::FINDING_ID_COMMAND_LABEL,
                    &[
                        navigation.explain_command(&finding.id),
                        navigation.context_command(&finding.id),
                    ],
                );
            }
            let stub_eligible = offers_test_stub(finding);
            let stub_route = navigation
                .stub_route_for(&finding.id)
                .filter(|_| stub_eligible);
            let changed_choice = matches!(stub_route,
                Some(StubRouteDecision::Ambiguous { choices, .. })
                if StubChoice::only_changed(choices).is_some()
            );
            // The test route is mentioned beside a held repair start only
            // when a runnable stub is actually rendered below.
            let stub_rendered = changed_choice
                || matches!(
                    stub_route,
                    Some(StubRouteDecision::Stub { .. } | StubRouteDecision::SeamStub { .. })
                );
            // #10710: whether this finding printed a runnable repair start; a
            // finding with neither a repair start nor a stub gets the
            // hand-written test step below instead of a dead end.
            let mut repair_printed = false;
            // #8166 Slice C: an eligible top finding also gets the repair
            // start, naming the seam identity the check pipeline's
            // producer-owned gate established. No route, no line: an
            // ineligible or unbound finding keeps only explain/context.
            // #8166 residual (F3): a static-limited finding never prints the
            // runnable repair line, even if a route was computed for it; the
            // limitation guidance above is its only next action.
            // #8729: a finding offered no repair start prints one advisory
            // line naming the refusal's state — a bounded route, a budget
            // truncation, an ineligible seam — so the silent gap between
            // "static limitation" and "analysis could not decide" closes.
            // The refusal advisory is not gated on the static-limited state:
            // a static-limited finding whose seam the gate concretely
            // refused must name that refusal, not merge into the limitation.
            // #9103: a TypeScript finding with a validated repair packet gets
            // a gap-bound start in place of the seam-bound line. Computed by
            // the same pipeline step; static-limited findings never get one.
            // The selection is `printed_repair_route`, the one decision the
            // JSON `finding_routes` projection also uses.
            match printed_repair_route(navigation, finding) {
                Some(PrintedRepairRoute::Gap(route)) => {
                    let command = navigation.gap_repair_command(route);
                    // #10698: the start refuses while tracked production
                    // files differ from HEAD, so name the commit first.
                    if let Some(commit) = navigation.gap_repair_prerequisite(route) {
                        let then = if recommend_start {
                            "Then start the recommended repair:"
                        } else {
                            "Then start the repair:"
                        };
                        out.push_str(&format!(
                            "  Commit your production change first (the repair start refuses to begin while it is uncommitted):\n  {commit}\n  {then}\n"
                        ));
                    } else if recommend_start {
                        out.push_str("  Recommended follow-through (start the repair):\n");
                    }
                    out.push_str(&format!("  {command}\n"));
                    super::push_powershell_variant(out, "  ", &command);
                    repair_printed = true;
                }
                Some(PrintedRepairRoute::Seam(route)) => {
                    repair_printed = true;
                    let command = navigation.repair_command(&route.seam_id);
                    if let Some(commit) = navigation.repair_prerequisite(route) {
                        // #13636: `ripr repair` refuses while tracked
                        // production files differ from HEAD; name the
                        // commit first, in the gap-bound route's words.
                        // #16519: a test file it refuses over is no
                        // production change.
                        let subject = route.commit_subject();
                        out.push_str(&format!(
                            "  Commit your {subject} first (the repair start refuses to begin while it is uncommitted):\n  {commit}\n  Then start the repair:\n"
                        ));
                        super::push_labeled_commands(
                            out,
                            "  ",
                            super::SPOT_ID_COMMAND_LABEL,
                            std::slice::from_ref(&command),
                        );
                    } else if let Some(file) = route.uncommitted_target.as_deref() {
                        // `ripr repair` would refuse this start: its
                        // inline test module target begins from the
                        // committed file. State the requirement instead
                        // of a command that exits 2.
                        let alternative = if stub_rendered {
                            ", or use the test route below"
                        } else {
                            ""
                        };
                        out.push_str(&format!(
                            "  Repair start (needs a committed `{file}`; it has uncommitted changes, so commit or stash it first{alternative}): {command}\n"
                        ));
                    } else {
                        // #12431: the repair start keys on the seam
                        // identity, a different id domain from the
                        // explain/context pair above; label it in
                        // glossary-safe plain words.
                        super::push_labeled_commands(
                            out,
                            "  ",
                            super::SPOT_ID_COMMAND_LABEL,
                            std::slice::from_ref(&command),
                        );
                    }
                }
                None => {
                    // A route withheld for a static limitation prints nothing;
                    // only a finding offered no route at all names the refusal.
                    if navigation.gap_repair_route_for(&finding.id).is_none()
                        && navigation.repair_route_for(&finding.id).is_none()
                        && let Some(refusal) = navigation.repair_route_refusal()
                    {
                        let line = if changed_choice
                            && matches!(
                                refusal,
                                RepairRouteRefusal::SeveralSpotsOnChangedLine { .. }
                            ) {
                            "no repair start offered: several spots share this line. The test below targets the changed comparison.".to_string()
                        } else {
                            // #17731: the reason quotes the shared adapter
                            // ("TypeScript preview has ..."); a JavaScript
                            // finding names JavaScript here as in its block.
                            let advisory = super::sections::name_finding_language(
                                finding,
                                refusal.advisory(&navigation.repair_command(&finding.id)),
                            );
                            repeats::refusal_line(out, advisory)
                        };
                        out.push_str(&format!("  {line}\n"));
                    }
                    // #21212: this line leads ahead of a gap ripr can repair.
                    // Keep that start on the screen; `ripr repair` without an
                    // id takes the same one.
                    if let Some(route) = navigation.displaced_repair_route() {
                        let command = navigation.repair_command(&route.seam_id);
                        // The possible-gap rows can leave that gap out, so
                        // name its place here.
                        let place = output
                            .findings
                            .iter()
                            .find(|other| other.id == route.finding_id)
                            .map(|other| {
                                format!(
                                    " ({}:{})",
                                    crate::output::path::human_location_text(
                                        &output.root,
                                        &other.probe.location.file
                                    ),
                                    finding_line_text(other)
                                )
                            })
                            .unwrap_or_default();
                        out.push_str(&format!(
                            "  ripr can start a repair for another gap in this change{place}:\n"
                        ));
                        if let Some(commit) = navigation.repair_prerequisite(route) {
                            out.push_str(&format!(
                                "  Commit your {} first (the repair start refuses to begin while it is uncommitted):\n  {commit}\n  Then start the repair:\n",
                                route.commit_subject()
                            ));
                        } else if let Some(file) = route.uncommitted_target.as_deref() {
                            out.push_str(&format!(
                                "  (needs a committed `{file}`; commit or stash its changes first)\n"
                            ));
                        }
                        out.push_str(&format!("  {command}\n"));
                        super::push_powershell_variant(out, "  ", &command);
                    }
                }
            }
            // #5355: a Rust gap gets the one-step route to a runnable test.
            // A gap withheld because ripr could not read the related
            // assertions (RIPR-SPEC-0240) claims no missing test, so it gets
            // no test-writing route either, and neither does a weak finding
            // whose reach witness ripr could not trace (#7071).
            if stub_eligible {
                let test_heading = test_stub_heading(
                    finding,
                    triage.state == HumanTriageState::StaticLimited || selected_no_path_gap(triage),
                    first_test_owner.is_some(),
                );
                // #5471: only when the check pipeline ran the stub's own
                // resolver for this finding and it produced a stub; a refusal
                // prints its reason, and no decision prints nothing.
                match stub_route {
                    Some(StubRouteDecision::Stub {
                        file,
                        line,
                        kind,
                        preview,
                        was,
                    }) => {
                        let command = navigation.stub_command(file, *line, kind, was.as_deref());
                        push_test_stub(out, "", test_heading, &command, Some(preview));
                    }
                    Some(StubRouteDecision::SeamStub { seam_id, was }) => {
                        let command = navigation.stub_seam_command(seam_id, was.as_deref());
                        push_test_stub(out, "", test_heading, &command, None);
                    }
                    Some(StubRouteDecision::Ambiguous { reason, choices }) => {
                        push_ambiguous_stub_choices(
                            out,
                            navigation,
                            &finding.id,
                            reason,
                            choices,
                            "",
                            test_heading,
                        );
                    }
                    Some(StubRouteDecision::WeakOracle { guidance }) => {
                        out.push_str(&format!("No test stub here: {guidance}\n"));
                    }
                    Some(StubRouteDecision::Withheld { reason }) => {
                        out.push_str(&format!("No test stub here: {reason}\n"));
                        if !repair_printed && !repair_already_noticed(navigation) {
                            out.push_str(&hand_written_test_step(
                                finding,
                                reason,
                                names_no_route(navigation),
                            ));
                        }
                    }
                    Some(StubRouteDecision::Refused { reason }) => {
                        let not_a_gap = reason == TestStubRefusal::NotAGap.reason();
                        if not_a_gap {
                            // The headline above reports a gap; the stub's
                            // target seam is not one in the seam view, so say
                            // that and point at the existing test instead.
                            out.push_str(
                                "No test stub here: the spot a stub would target is not a reported gap; strengthen the assertion of the test that already reaches the changed line, then rerun `ripr check`\n",
                            );
                        } else {
                            out.push_str(&format!("No test stub here: {reason}\n"));
                        }
                        // A finding the repair view already counts as gripped
                        // or exposed is not told to write a new test: that
                        // would contradict the line above it.
                        let already_noticed = repair_already_noticed(navigation);
                        if !repair_printed && !already_noticed && !not_a_gap {
                            out.push_str(&hand_written_test_step(
                                finding,
                                reason,
                                names_no_route(navigation),
                            ));
                        }
                    }
                    None => {}
                }
            }
        }
    }
    // #2567: the default human render is the release-facing surface, so it must
    // not claim a hidden remainder that does not exist. `Hidden:` plus a literal
    // `0 lower-priority finding(s) omitted` reads as suppressed evidence and was
    // the dominant case in fixture output. When nothing is omitted, keep only the
    // format pointers under a `More:` heading; the count line stays for the real
    // truncation case, where it is the whole point of the section.
    //
    // #4320: when something IS hidden, the block names it — by
    // `file:line (class)`, so a reader can confirm a file they care about was
    // covered without a rerun — and distinguishes the all-base-side case, where
    // nothing was candidate-actionable and a lower-priority framing would
    // misdescribe the run.
    //
    // #5021: that currentness mix is a property of the omitted set, not of
    // whether a selection exists. When a top gap IS selected, the omitted set
    // can still hold base-side or unresolved-currentness evidence next to
    // lower-ranked candidates, so the selected-branch count line names the
    // same mix instead of labeling every omission "lower-priority".
    if triage.omitted.is_empty() {
        out.push_str(&format!(
            "\n{}\n",
            repeats::more_views(rerun_format_flags(output))
        ));
    } else {
        out.push_str("\nHidden:\n");
        if triage.selected.is_none() {
            out.push_str(&no_selection_hidden_line(
                &triage.omitted,
                rerun_format_flags(output),
            ));
        } else {
            out.push_str(&selected_hidden_line(&triage.omitted));
        }
        // #20248: a gap row's test note leaves out what the selected finding
        // already says.
        let selected = triage.selected;
        // #21212: omitted findings on current code print as a compact block;
        // a finding whose row carries a test id keeps that row.
        let (kept, compact) = possible_gaps::split(&triage.omitted, |finding| {
            offers_test_stub(finding)
                && matches!(
                    drill_in,
                    Some(FindingDrillIn::Commands(navigation))
                        if matches!(
                            navigation.stub_route_for(&finding.id),
                            Some(
                                StubRouteDecision::SeamStub { .. }
                                    | StubRouteDecision::Ambiguous { .. }
                            )
                        )
                )
        });
        // Rows for lines the `Removed code` block already names are left out.
        let (rows, listed) = if removed_lines_listed {
            (Vec::new(), kept.clone())
        } else {
            (hidden_rows(&kept, selected), hidden_window(&kept, selected))
        };
        // #7643: when the omitted set mixes currentness categories, the
        // count line's clauses cannot be connected to individual bullets;
        // append the category of each finding that is not a candidate, so
        // the reader can tell an outranked candidate (no label, #20589)
        // from base-side evidence without a rerun.
        // Single-category sets keep the legacy bullet: the count line
        // already names the one category that applies.
        let label_currentness = {
            let mut categories = std::collections::BTreeSet::new();
            for finding in &kept {
                categories.insert(hidden_bullet_currentness(finding));
            }
            categories.len() > 1
        };
        let mut stub_template: Option<String> = None;
        // Identical consecutive rows (same location, class, kind and reason)
        // collapse to one row with a repeat count so a diff with many
        // equivalent base-side findings stays scannable.
        let mut previous: Option<(String, usize, HiddenTail)> = None;
        // #14308 item 3: a long reason the row above already printed is
        // written once; later rows say `same as above`.
        let mut last_reason: Option<String> = None;
        for row_members in rows {
            // #14299: one row stands for every omitted finding that shares
            // file, owner, class, currentness and reason. Members that also
            // share line and kind keep the legacy row and its repeat count.
            let members: Vec<&Finding> = row_members
                .iter()
                .filter_map(|index| kept.get(*index).copied())
                .collect();
            let Some(finding) = members.first().copied() else {
                continue;
            };
            let tail = hidden_tail(finding, selected);
            if let Some(row) = grouped_hidden_row(&output.root, &members, label_currentness, &tail)
            {
                if let Some((prev, count, prev_tail)) = previous.take() {
                    push_hidden_row(out, &prev, count, &prev_tail, &mut last_reason);
                }
                push_hidden_row(out, &row, 1, &tail, &mut last_reason);
                continue;
            }
            let repeat = members.len();
            let currentness = repeats::currentness_suffix(finding, label_currentness);
            let mut row = String::new();
            row.push_str(&format!(
                "    - {}{} ({}{}); kind: {}; {}\n",
                crate::output::path::human_location_text(
                    &output.root,
                    &finding.probe.location.file
                ),
                hidden_row_line_text(finding),
                finding.class.plain_label_with_stage(),
                currentness,
                super::evidence_lines::plain_probe_family(&finding.probe.family),
                tail
            ));
            if offers_test_stub(finding)
                && let Some(FindingDrillIn::Commands(navigation)) = drill_in
            {
                match navigation.stub_route_for(&finding.id) {
                    Some(StubRouteDecision::Ambiguous { reason, choices }) => {
                        push_ambiguous_stub_choices(
                            &mut row,
                            navigation,
                            &finding.id,
                            reason,
                            choices,
                            "      ",
                            test_stub_heading(
                                finding,
                                is_static_limited(finding),
                                super::no_path_note::first_test(finding).is_some(),
                            ),
                        );
                    }
                    Some(StubRouteDecision::SeamStub { seam_id, was }) => {
                        // One command template below serves every listed row;
                        // only the row's id repeats here, with the old
                        // condition when this row's test depends on it.
                        row.push_str(&test_id_lines(seam_id, was.as_deref()));
                        stub_template = Some(navigation.stub_seam_command("TEST_ID", None));
                    }
                    _ => {}
                }
            }
            match previous.as_mut() {
                Some((prev, count, _)) if *prev == row => *count += repeat,
                _ => {
                    if let Some((prev, count, prev_tail)) = previous.take() {
                        push_hidden_row(out, &prev, count, &prev_tail, &mut last_reason);
                    }
                    previous = Some((row, repeat, tail));
                }
            }
        }
        if let Some((prev, count, prev_tail)) = previous.take() {
            push_hidden_row(out, &prev, count, &prev_tail, &mut last_reason);
        }
        // #20589: the remainder continues the rows, so it stands under them
        // and not under the class glossary below.
        let remaining = kept.len() - listed.len();
        if remaining > 0 {
            // The window above holds the highest-priority omitted findings,
            // so the remainder names its own class mix: the reader can see
            // whether anything beyond the window is still a gap.
            out.push_str(&format!(
                "    - … and {remaining} more omitted finding(s): {}. For all JSON IDs, set RIPR_CHECK_FINDINGS_BYTES=0.\n",
                unlisted_class_mix(&kept, selected)
            ));
        }
        // A run whose commands are withheld (#13502) prints none to reuse.
        let explain_shown = triage.selected.is_some()
            && matches!(
                drill_in,
                Some(FindingDrillIn::Commands(navigation))
                    if !navigation.finding_routes_withheld()
            );
        let compact = possible_gaps::block(&output.root, &output.findings, &compact, explain_shown);
        out.push_str(&compact.text);
        if let Some(command) = stub_template {
            out.push_str("  Write a test for a listed row, replacing TEST_ID with its Test id:\n");
            out.push_str(&format!("    {command}\n"));
            super::push_powershell_variant(out, "    ", &command);
        }
        // #9373: gloss each class named by a listed row, once, in the plain
        // vocabulary, so a run with several classes needs no `human-full`
        // rerun to read them.
        let mut listed_classes: Vec<&ExposureClass> = Vec::new();
        for class in ExposureClass::ALL.iter() {
            if compact.classes.contains(class)
                || listed.iter().any(|finding| finding.class == *class)
            {
                listed_classes.push(class);
            }
        }
        if !listed_classes.is_empty() && !removed_lines_listed {
            out.push_str("  Hidden classes:\n");
            for class in listed_classes {
                out.push_str(&format!(
                    "    {} = {}\n",
                    class.plain_label_with_stage(),
                    class.plain_gloss()
                ));
            }
        }
        out.push_str(&format!(
            "  {}\n",
            repeats::more_views(rerun_format_flags(output))
        ));
    }
}

/// The flags a "rerun with `--format`" hint names before the format value.
/// A bare human check on a clean base branch analyzes the last commit
/// (#13644), but no other format does, so the hint carries that base or the
/// rerun reports an empty range (#20454). Any other run keeps its own flags.
fn rerun_format_flags(output: &CheckOutput) -> &'static str {
    if output.base.as_deref() == Some(crate::app::diff_source::LAST_COMMIT_BASE) {
        "--base HEAD~1 --format"
    } else {
        "--format"
    }
}

/// #4320: the `Hidden:` list names omitted findings so the reader can confirm
/// coverage without a rerun, but the default surface stays bounded: beyond
/// this many rows the list discloses the remainder instead of printing every
/// identity. A row may stand for several findings (#14299).
const HIDDEN_FINDINGS_LISTED: usize = 20;

/// The omitted findings the `Hidden:` list's rows stand for, in report order.
/// See [`hidden_rows`] for grouping and the row window (#14233, #14299).
fn hidden_window<'a>(omitted: &[&'a Finding], selected: Option<&Finding>) -> Vec<&'a Finding> {
    hidden_window_indices(omitted, selected)
        .into_iter()
        .filter_map(|index| omitted.get(index).copied())
        .collect()
}

/// Positions in `omitted` of the findings the listed rows stand for, ascending.
fn hidden_window_indices(omitted: &[&Finding], selected: Option<&Finding>) -> Vec<usize> {
    let mut kept: Vec<usize> = hidden_rows(omitted, selected)
        .into_iter()
        .flatten()
        .collect();
    kept.sort_unstable();
    kept
}

/// #14299: the rows the `Hidden:` list prints, each a list of positions in
/// `omitted` (ascending). Findings that share file, owner, class,
/// currentness label and reason form one row, so a diff that changes one
/// function does not spend the window on one line per probe. Findings that
/// offer a per-finding test stub stay one row each, since each row carries
/// its own `Test id`. The window bounds rows, not findings: beyond
/// [`HIDDEN_FINDINGS_LISTED`] rows it keeps the rows whose best member ranks
/// highest in the shared check-JSON priority order (#14235), printed in the
/// order of each row's first member.
fn hidden_rows(omitted: &[&Finding], selected: Option<&Finding>) -> Vec<Vec<usize>> {
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut row_of_key: std::collections::BTreeMap<HiddenRowKey, usize> =
        std::collections::BTreeMap::new();
    for (index, finding) in omitted.iter().enumerate() {
        // An owner-less finding has no function to group by: unrelated
        // probes across a file would read as one contiguous region.
        // #17421: a finding on a removed line is named by its old line, so
        // it never joins a row whose span is built from head anchors.
        if offers_test_stub(finding) || finding.probe.owner.is_none() || finding.base_line.is_some()
        {
            rows.push(vec![index]);
            continue;
        }
        let key = hidden_row_key(finding, selected);
        match row_of_key.get(&key) {
            Some(&row) => {
                if let Some(members) = rows.get_mut(row) {
                    members.push(index);
                }
            }
            None => {
                row_of_key.insert(key, rows.len());
                rows.push(vec![index]);
            }
        }
    }
    if rows.len() <= HIDDEN_FINDINGS_LISTED {
        return rows;
    }
    let mut rank = vec![usize::MAX; omitted.len()];
    for (position, index) in crate::output::json::findings_priority::priority_order(omitted)
        .into_iter()
        .enumerate()
    {
        if let Some(slot) = rank.get_mut(index) {
            *slot = position;
        }
    }
    let best_rank = |members: &Vec<usize>| {
        members
            .iter()
            .filter_map(|index| rank.get(*index).copied())
            .min()
            .unwrap_or(usize::MAX)
    };
    let mut by_priority: Vec<usize> = (0..rows.len()).collect();
    by_priority.sort_by_key(|row| rows.get(*row).map_or(usize::MAX, best_rank));
    let mut kept: Vec<usize> = by_priority
        .into_iter()
        .take(HIDDEN_FINDINGS_LISTED)
        .collect();
    kept.sort_unstable();
    kept.into_iter()
        .filter_map(|row| rows.get(row).cloned())
        .collect()
}

/// What a grouped `Hidden:` row has in common: file, owner, class,
/// currentness label and the text the row prints after `kind:`.
type HiddenRowKey = (
    std::path::PathBuf,
    Option<String>,
    &'static str,
    &'static str,
    HiddenTail,
);

fn hidden_row_key(finding: &Finding, selected: Option<&Finding>) -> HiddenRowKey {
    (
        finding.probe.location.file.clone(),
        finding.probe.owner.as_ref().map(|owner| owner.0.clone()),
        finding.class.as_str(),
        hidden_bullet_currentness(finding),
        hidden_tail(finding, selected),
    )
}

/// #14299: the one row for a group whose members differ by line or kind:
/// the line span, the count, the owner and the kinds. `None` when the group
/// is a single finding or its members share line and kind, which keep the
/// legacy row (with a repeat count for identical members).
fn grouped_hidden_row(
    root: &std::path::Path,
    members: &[&Finding],
    label_currentness: bool,
    tail: &HiddenTail,
) -> Option<String> {
    let first = members.first()?;
    let mut kinds: Vec<&'static str> = Vec::new();
    for finding in members {
        let kind = super::evidence_lines::plain_probe_family(&finding.probe.family);
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    let first_line = members.iter().map(|f| f.probe.location.line).min()?;
    let last_line = members.iter().map(|f| f.probe.location.line).max()?;
    if members.len() < 2 || (first_line == last_line && kinds.len() == 1) {
        return None;
    }
    let lines = grouped_line_text(members.iter().flat_map(|f| finding_lines(f)));
    let currentness = repeats::currentness_suffix(first, label_currentness);
    let owner = first
        .probe
        .owner
        .as_ref()
        .and_then(|owner| owner.0.rsplit("::").next())
        .filter(|name| !name.is_empty())
        .map(|name| format!(" in `{name}`"))
        .unwrap_or_default();
    let label = if kinds.len() == 1 { "kind" } else { "kinds" };
    Some(format!(
        "    - {}:{} ({}{}); {} changed behaviors{}; {}: {}; {}\n",
        crate::output::path::human_location_text(root, &first.probe.location.file),
        lines,
        first.class.plain_label_with_stage(),
        currentness,
        members.len(),
        owner,
        label,
        kinds.join(", "),
        tail
    ))
}

/// Most separate line runs a grouped row lists before it falls back to the
/// span and a line count (#14682).
const GROUPED_LINE_RUNS_LISTED: usize = 3;

/// The lines a grouped `Hidden:` row names: each run of consecutive lines as
/// `a` or `a-b`, comma-separated, so lines 3 and 5 read `3, 5` rather than a
/// `3-5` range that implies line 4. Beyond [`GROUPED_LINE_RUNS_LISTED`] runs
/// the row keeps the span and counts the distinct lines inside it, not the
/// span length:
/// `1078-1241 (5 distinct lines)`.
fn grouped_line_text(lines: impl Iterator<Item = usize>) -> String {
    line_runs_text(lines, GROUPED_LINE_RUNS_LISTED)
}

/// [`grouped_line_text`] with the number of runs it may list.
fn line_runs_text(lines: impl Iterator<Item = usize>, runs_listed: usize) -> String {
    let distinct: std::collections::BTreeSet<usize> = lines.collect();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for line in &distinct {
        match runs.last_mut() {
            Some((_, end)) if end.checked_add(1) == Some(*line) => *end = *line,
            _ => runs.push((*line, *line)),
        }
    }
    let run_text = |(start, end): &(usize, usize)| {
        if start == end {
            start.to_string()
        } else {
            format!("{start}-{end}")
        }
    };
    if runs.len() <= runs_listed {
        return runs.iter().map(run_text).collect::<Vec<_>>().join(", ");
    }
    match (distinct.first(), distinct.last()) {
        (Some(first), Some(last)) => format!("{first}-{last} ({} distinct lines)", distinct.len()),
        _ => String::new(),
    }
}

/// Class counts of the omitted findings outside the listed window, in the
/// plain vocabulary and class order of the rows above. Membership is by
/// position in `omitted`, so findings that share an id are still counted.
fn unlisted_class_mix(omitted: &[&Finding], selected: Option<&Finding>) -> String {
    let mut is_listed = vec![false; omitted.len()];
    for index in hidden_window_indices(omitted, selected) {
        if let Some(slot) = is_listed.get_mut(index) {
            *slot = true;
        }
    }
    ExposureClass::ALL
        .iter()
        .filter_map(|class| {
            let count = omitted
                .iter()
                .zip(&is_listed)
                .filter(|(finding, listed)| !**listed && finding.class == *class)
                .count();
            (count > 0).then(|| format!("{count} {}", class.plain_label_with_stage()))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// When reach or coverage is uncertain, ask the reader to look first.
/// A hidden finding's evidence can differ from the leading finding's.
fn test_stub_heading(finding: &Finding, uncertain: bool, first_test: bool) -> &'static str {
    if !first_test
        && (uncertain || super::sections::reach_claim_is_unsupported(&finding.class, &finding.ripr))
    {
        "If no existing test covers it, start one:\n"
    } else {
        "Write a test for it:\n"
    }
}

/// Show only the inputs the printed command's stub already holds (#20283).
/// Repository text stays single-line and terminal-safe.
fn push_test_stub(
    out: &mut String,
    indent: &str,
    heading: &str,
    command: &str,
    preview: Option<&StubPreview>,
) {
    out.push_str(indent);
    out.push_str(heading);
    let child = format!("{indent}  ");
    if let Some(preview) = preview.filter(|p| !p.derived_inputs.is_empty()) {
        out.push_str(&format!(
            "{child}Inputs from the changed code: {}\n",
            crate::terminal_text::single_line(&preview.derived_inputs.join(", "))
        ));
    }
    out.push_str(&format!("{child}{command}\n"));
    super::push_powershell_variant(out, &child, command);
}

/// Share display eligibility across the selected row and hidden routing.
fn offers_test_stub(finding: &Finding) -> bool {
    finding.is_candidate_actionable()
        && finding.class != ExposureClass::Exposed
        // An FFI or binding owner is tested from the other language: its next
        // step says so instead of a same-language test (#20899).
        && !matches!(
            finding.static_limit_kind,
            Some(
                StaticLimitKind::RustAssertionContextUnresolved
                    | StaticLimitKind::CrossLanguageOracleVisibilityUnresolved
            )
        )
        // A gap the admission policy withheld states "no missing test" as its
        // non-claim, so neither a stub nor the hand-written test step may
        // follow it: its limitation guidance is the only next action.
        && !finding
            .stop_reasons
            .contains(&crate::domain::StopReason::GapEvidenceUnresolved)
        && crate::output::next_step::unresolved_edge_guidance(finding).is_none()
        && !super::sections::untraced_reach_weak_finding(finding)
        && finding.probe.offers_stub_route()
        && finding
            .probe
            .location
            .file
            .extension()
            .and_then(|ext| ext.to_str())
            == Some("rs")
}

pub(super) fn hidden_stub_route_findings<'a>(triage: &HumanTriage<'a>) -> Vec<&'a Finding> {
    // Hidden routing consumes the omitted set in report order, independently of
    // the priority-ranked Hidden: display window (#14687).
    triage
        .omitted
        .iter()
        .copied()
        .take(HIDDEN_FINDINGS_LISTED)
        .filter(|finding| offers_test_stub(finding))
        .collect()
}

/// #10710: the one plain next step for a finding that has neither a repair
/// start nor a test stub. It names the test to write by hand. It says no ripr
/// repair route exists for this kind of change yet only when the advisory on
/// screen says the same (`no_route`); beside an advisory that names its own
/// route or recovery it omits that clause. Either way the reader is never
/// pointed at a command that would refuse.
fn hand_written_test_step(finding: &Finding, stub_refusal: &str, no_route: bool) -> String {
    if TestStubRefusal::INDISTINGUISHABLE
        .iter()
        .any(|refusal| refusal.reason() == stub_refusal)
    {
        return format!("{SAME_BOUNDARY_OUTPUT_GUIDANCE}\n");
    }
    let shape = hand_written_test_shape(finding, stub_refusal);
    let (lead, add_then_rerun) = if reach_confirmed(finding) {
        (
            "Write this test by hand",
            "add the test, then rerun `ripr check`",
        )
    } else {
        (UNCONFIRMED_REACH_LEAD, "if you add one, rerun `ripr check`")
    };
    if no_route {
        format!(
            "{lead}: {shape}. ripr has no repair route for this kind of change yet, so there is no command to run; {add_then_rerun}.\n"
        )
    } else {
        // The repair advisory above names its own next step; do not claim
        // that no route exists beside it.
        format!("{lead}: {shape}; then rerun `ripr check`.\n")
    }
}

/// The lead of a hand-written step when no test is confirmed to reach the
/// change.
/// #2379: the existing tests often already catch it (real mutation runs
/// caught most such changes), so the step checks them first and makes the new
/// test conditional, matching the Next step printed above it. The no-route
/// close stays conditional too: someone who finds a suitable existing test is
/// not told to add another.
const UNCONFIRMED_REACH_LEAD: &str = "Check the existing tests first: ripr could not confirm that any test reaches this change, and tests often reach it through calls ripr does not trace. If none checks it, write this test by hand";

/// The `advice=` text of `explain --format agent` for a Rust gap that names no
/// value to assert: the test default `check` output tells a person to write
/// by hand. `None` wherever that output offers no test-writing step either.
/// Explain resolves no stub, so the step is the one for the changed line's
/// kind.
pub(super) fn hand_written_test_advice(finding: &Finding) -> Option<String> {
    if !offers_test_stub(finding) || !finding.activation.missing_discriminators.is_empty() {
        return None;
    }
    let lead = if reach_confirmed(finding) {
        "Write this test by hand"
    } else {
        UNCONFIRMED_REACH_LEAD
    };
    Some(format!("{lead}: {}", hand_written_test_shape(finding, "")))
}

/// What the hand-written test calls and asserts, from the stub refusal when
/// one names a narrower shape and from the changed line's kind otherwise.
fn hand_written_test_shape(finding: &Finding, stub_refusal: &str) -> String {
    // #23112: a test runs a program, it does not call its `main`.
    if finding.recommended_next_step.as_deref() == Some(crate::domain::PROGRAM_ENTRY_NEXT_STEP)
        || (finding.static_limit_kind
            == Some(crate::domain::StaticLimitKind::RustSubprocessBinaryReachUnresolved)
            && finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with(".rs::main")))
    {
        return "run the built program from a test under `tests/` with arguments or input that reach the changed line, and check its output or exit code".to_string();
    }
    let formatter_step: String;
    let shape: &str = match finding.probe.family {
        // The changed field sits in a value the owner does not return
        // directly (an `Err` payload, a wrapper), so it cannot be read off
        // the return value as `result.field`.
        _ if stub_refusal == TestStubRefusal::FieldNotReturned.reason() => {
            "call the function and assert on what it returns: match the wrapper that carries the changed field (for example the `Err` variant) and check the field inside it, or compare the whole returned value"
        }
        // #11398: the change writes a field of `self` in a method, so the
        // value to check is the receiver after the call, not a struct
        // literal. A by-value receiver cannot be confirmed yet (#11398
        // review), so the step says so instead of promising credit.
        // #12061: a by-value receiver writes a moved copy, so the value to
        // check is what the call returns.
        _ if stub_refusal == TestStubRefusal::FieldWrittenByValue.reason() => {
            "call the method with an input for which the old and new code store different values, then assert the exact value of the changed field on the value the call returns; a by-value method writes a moved copy, so a read of the binding you called it on sees nothing"
        }
        _ if stub_refusal == TestStubRefusal::FieldWrittenInMethod.reason() => {
            "call the method with an input for which the old and new code store different values, then assert the exact value of the changed field on the value you called it on"
        }
        // A unit-returning owner has no result to compare.
        _ if stub_refusal == TestStubRefusal::NoReturnValue.reason() => {
            "call the function and assert what it changes (an argument it mutates, state it sets, or output it writes), or that it panics when the changed condition is hit, since it returns nothing to compare"
        }
        // Calling an async function only creates its future, so the test
        // must run that future to completion before asserting.
        _ if stub_refusal == TestStubRefusal::OwnerAsync.reason() => {
            "call the function, run the future it returns to completion under your async test runtime (await it), and assert the exact value it produces"
        }
        _ if stub_refusal == TestStubRefusal::OwnerGeneric.reason() => {
            "call the function with concrete types for its type parameters and an input on each side of the changed behavior, and assert the exact result each time"
        }
        // #18827: the function's text leaves only through the formatter, and
        // its `fmt::Result` says nothing about that text.
        // #19004 review: a changed predicate keeps its input-pair advice.
        _ if stub_refusal == TestStubRefusal::FormatterParameter.reason() => {
            let inputs = match finding.probe.family {
                ProbeFamily::Predicate => match predicate_test_shape(&finding.probe.expression) {
                    PredicateTestShape::Ordering => {
                        "an input just below, exactly on, and just above the changed limit"
                    }
                    PredicateTestShape::Equality => {
                        "inputs whose compared values are equal and inputs whose compared values differ"
                    }
                    PredicateTestShape::Condition => {
                        "an input that makes the changed condition true and one that makes it false"
                    }
                },
                _ => "an input on each side of the changed behavior",
            };
            formatter_step = format!(
                "write a small type in the test whose `Display::fmt` calls the function, format it with {inputs}, and assert the exact text each time"
            );
            &formatter_step
        }
        // #22540: nothing but the printed help shows the changed words.
        _ if stub_refusal == TestStubRefusal::HelpText.reason() => {
            "if these words matter to a user or a script, print the command's help in the test and assert the changed text in it; otherwise no test is needed"
        }
        // #14349: the input pair depends on the changed predicate's shape.
        // Only an ordering comparison has a limit to sit below, on and above.
        ProbeFamily::Predicate => match predicate_test_shape(&finding.probe.expression) {
            PredicateTestShape::Ordering => {
                "call the function with an input just below, exactly on, and just above the changed limit, and assert the exact result each time"
            }
            PredicateTestShape::Equality => {
                "call the function once with inputs whose compared values are equal and once with inputs whose compared values differ, and assert the exact result each time"
            }
            PredicateTestShape::Condition => {
                "call the function once with an input that makes the changed condition true and once with one that makes it false, and assert the exact result each time"
            }
        },
        ProbeFamily::FieldConstruction => {
            "call the function and assert the exact value of the changed field on what it returns"
        }
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion => {
            "call the function, then assert the visible change the changed call makes (a changed value, state, or output)"
        }
        _ => {
            "call the function with an input that reaches the changed line and assert the exact value it returns"
        }
    };
    shape.to_string()
}

/// Reach is `yes` and not callee-only: the same guard the SARIF message and
/// the human Summary apply before saying the change is reached (#7003).
fn reach_confirmed(finding: &Finding) -> bool {
    finding.ripr.reach.state == crate::domain::StageState::Yes
        && !finding
            .ripr
            .reach
            .summary
            .starts_with(crate::domain::CALLEE_ONLY_REACH_PREFIX)
}

/// The kind of input pair that tells a changed predicate's two outcomes apart.
#[derive(Debug, PartialEq, Eq)]
enum PredicateTestShape {
    /// `<`, `<=`, `>`, `>=`: a limit with a just-below, on and just-above side.
    Ordering,
    /// `==` / `!=` with no ordering operator: equal versus different values.
    Equality,
    /// No comparison operator: the condition's true and false sides.
    Condition,
}

/// Classify the changed predicate text for the hand-written step. Fails
/// toward `Ordering` (the long-standing wording) whenever an angle bracket
/// remains after removing arrows and shifts, since a generic argument or an
/// unrecognised form must not lose the boundary advice.
fn predicate_test_shape(expression: &str) -> PredicateTestShape {
    let stripped = without_quoted_text(expression)
        .replace("=>", " ")
        .replace("->", " ")
        .replace("<<", " ")
        .replace(">>", " ");
    if stripped.contains('<') || stripped.contains('>') {
        PredicateTestShape::Ordering
    } else if stripped.contains("==") || stripped.contains("!=") {
        PredicateTestShape::Equality
    } else {
        PredicateTestShape::Condition
    }
}

/// `text` with the contents of `"…"` and `` `…` `` literals blanked, so an
/// operator character inside a string (`s == "<none>"`) is not read as the
/// predicate's operator. Backslash escapes are skipped; an unterminated
/// literal blanks to the end, which only removes operators and so fails
/// toward the condition wording only when no operator sits outside it.
fn without_quoted_text(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut index = 0;
    while let Some(&character) = characters.get(index) {
        index += 1;
        match quote {
            Some(open) => {
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == open {
                    quote = None;
                    out.push(character);
                    continue;
                }
                out.push(' ');
            }
            None => {
                // A Rust or Python character literal (`'"'`, `'\''`, `'<'`)
                // is blanked whole, so its quote never opens a string. A
                // lifetime (`'a`) has no closing quote within reach.
                if character == '\'' {
                    let rest = characters.get(index..).unwrap_or_default();
                    let len = match rest {
                        ['\\', _, '\'', ..] => Some(3),
                        [_, '\'', ..] => Some(2),
                        _ => None,
                    };
                    if let Some(len) = len {
                        out.push('\'');
                        out.extend(std::iter::repeat_n(' ', len - 1));
                        out.push('\'');
                        index += len;
                        continue;
                    }
                }
                if character == '"' || character == '`' {
                    quote = Some(character);
                }
                out.push(character);
            }
        }
    }
    out
}

/// The repair view already counts the finding's seam as gripped or exposed.
fn repair_already_noticed(navigation: &crate::app::FindingNavigation) -> bool {
    matches!(
        navigation.repair_route_refusal(),
        Some(RepairRouteRefusal::SeamGrippedFindingNot | RepairRouteRefusal::FindingAlreadyExposed)
    )
}

/// True when the repair advisory on screen (if any) says there is no repair
/// start for this finding. Refusals that name a route or a recovery
/// (`SeveralBindingSeams`, `SeveralSpotsOnChangedLine`, `Ineligible`, `SeamLimit`, `ClassificationFailed`,
/// `LookupBudgetSpent`, `MovedLimit`,
/// `GapRouteUnavailable`, `SeamRouteUnavailable`, `PathCommitUnsafe`, `ConfigUnreadable`,
/// `SubdirectoryRoot` (the start runs from the Git top-level it names, #16428), and `NoBindingSeam` with seams
/// in the file, which points at `ripr pilot`) must not sit beside "ripr has no
/// repair route".
fn names_no_route(navigation: &crate::app::FindingNavigation) -> bool {
    !matches!(
        navigation.repair_route_refusal(),
        Some(
            RepairRouteRefusal::SeveralBindingSeams
                | RepairRouteRefusal::SeveralSpotsOnChangedLine { .. }
                | RepairRouteRefusal::MovedLimit(_)
                | RepairRouteRefusal::Ineligible { .. }
                | RepairRouteRefusal::SeamLimit
                | RepairRouteRefusal::ClassificationFailed
                | RepairRouteRefusal::LookupBudgetSpent
                | RepairRouteRefusal::GapRouteUnavailable { .. }
                | RepairRouteRefusal::SeamRouteUnavailable { .. }
                | RepairRouteRefusal::PathCommitUnsafe(_)
                | RepairRouteRefusal::ConfigUnreadable
                | RepairRouteRefusal::UnbornHead { .. }
                | RepairRouteRefusal::NoGitRepository
                | RepairRouteRefusal::SubdirectoryRoot { .. }
                | RepairRouteRefusal::PatchHasNoRevisions
                | RepairRouteRefusal::PatchNeedsBase { .. }
        )
    ) && !matches!(
        navigation.repair_route_refusal(),
        Some(RepairRouteRefusal::NoBindingSeam { seams_in_file }) if *seams_in_file > 0
    )
}

/// The default screen says "spot" for the stub chooser's reason; the shared
/// reason (`app::test_stub`, also printed by `ripr agent stub`) keeps its own
/// wording, so only this render swaps the noun (#11619).
fn plain_stub_reason(reason: &str) -> String {
    reason.replace(
        " seam, so --at cannot pick one",
        " spot, so --at cannot pick one",
    )
}

fn push_ambiguous_stub_choices(
    out: &mut String,
    navigation: &crate::app::FindingNavigation,
    finding_id: &str,
    reason: &str,
    choices: &[(String, StubChoice)],
    indent: &str,
    heading: &str,
) {
    if let Some((id, was, preview)) = StubChoice::only_changed(choices) {
        if !indent.is_empty() {
            out.push_str(&format!("{indent}Finding id: {finding_id}\n"));
        }
        let command = navigation.stub_seam_command(id, Some(was));
        push_test_stub(out, indent, heading, &command, Some(preview));
        return;
    }
    out.push_str(&format!(
        "{indent}Choose a test-stub spot for {finding_id}: {}\n",
        plain_stub_reason(reason)
    ));
    let child = format!("{indent}  ");
    out.push_str(&format!("{child}Each command below produces a stub, but ripr could not tell which spot your change touches.\n"));
    out.push_str(&format!(
        "{child}They do not establish a repair binding or close a static limitation.\n"
    ));
    for (seam_id, choice) in choices {
        let command = navigation.stub_seam_command(seam_id, choice.was.as_deref());
        out.push_str(&format!("{child}{command}\n"));
        super::push_powershell_variant(out, &child, &command);
    }
}

/// The `Test id` line of a listed row, with the old condition when the row's
/// test depends on it. The command template is shared, so its PowerShell line
/// cannot carry a condition that PowerShell quotes another way.
fn test_id_lines(seam_id: &str, was: Option<&str>) -> String {
    let was = crate::terminal_text::single_line(&crate::app::stub_was_args(was));
    let mut lines = format!("      Test id: {seam_id}{was}\n");
    if let Some(form) = crate::output::markdown::powershell_text_variant(&format!("ripr{was}")) {
        let form = form.strip_prefix("ripr").unwrap_or(&form);
        lines.push_str(&format!("      (PowerShell) Test id: {seam_id}{form}\n"));
    }
    lines
}

fn hidden_finding_reason(finding: &Finding) -> String {
    // The family-aware wording, so a hidden match-arm finding reads the same
    // limit text as its hover, MCP and full CLI explanation (#11821).
    let limit_reason = finding
        .static_limit_kind
        .filter(|_| !crate::output::next_step::partial_reach_search(finding))
        .map(|kind| kind.describe_for_family(&finding.probe.family));
    let reason: &str = limit_reason
        .as_deref()
        .or_else(|| finding.missing.first().map(String::as_str))
        .unwrap_or_else(|| match finding.class {
            ExposureClass::NoStaticPath => &finding.ripr.reach.summary,
            ExposureClass::InfectionUnknown => &finding.ripr.infect.summary,
            ExposureClass::PropagationUnknown => &finding.ripr.propagate.summary,
            ExposureClass::Exposed => &finding.ripr.reveal.discriminate.summary,
            ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed => {
                &finding.ripr.reveal.discriminate.summary
            }
            ExposureClass::StaticUnknown => &finding.ripr.infect.summary,
        });
    // #20248: whole, on one line. A cut row lost the hedge at its end.
    let reason = super::evidence_lines::plain_default_missing_for(finding, reason)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    self::hidden_row::without_oversized_middle(reason)
}

/// The currentness mix of the omitted set. `unresolved_subject` is the
/// explicit unknown (#3281) — not base-side evidence — so the #4320
/// no-selection framing must name the actual mix instead of promoting every
/// unselected finding to a base-side claim (#4320 review).
enum NoSelectionMix {
    AllBaseSide,
    AllUnresolved,
    Mixed { base_side: usize, unresolved: usize },
}

/// #5021: the currentness counts of an omitted set, shared by the
/// no-selection and selected Hidden count lines so both surfaces name the
/// same mix. Base-side evidence (`base_deleted`, `moved_or_renamed`) is
/// never a candidate edit target; `unresolved_subject` is the explicit
/// unknown (#3281), counted separately so it is not promoted to base-side.
/// The coarse check case behind a triage outcome. Pure and infallible: the
/// canonical projection and the renderer's defensive fallback share it, so
/// the two can never disagree on the mapping.
pub(crate) fn check_case_for_triage(
    triage: &HumanTriage<'_>,
    output: &CheckOutput,
) -> NextActionCheckCase {
    match triage.state {
        HumanTriageState::TopGap => NextActionCheckCase::TopGap,
        HumanTriageState::NoActionableGap => {
            if triage.selected.is_none() && !triage.omitted.is_empty() {
                NextActionCheckCase::CandidateFilterHidAll
            } else if triage.selected.is_none() && !output.findings.is_empty() {
                NextActionCheckCase::SuppressedByPolicy
            } else {
                NextActionCheckCase::NoDiffFinding
            }
        }
        HumanTriageState::StaticLimited => NextActionCheckCase::StaticLimited,
        HumanTriageState::PreviewLimited => NextActionCheckCase::PreviewAdvisory,
        HumanTriageState::MissingScope => NextActionCheckCase::ScopeMissing,
    }
}

/// Project the check producer's canonical action from its triage outcome.
/// The triage rank already selected the top item, so the adapter binds the
/// winner (never the rank losers) and carries up to two omitted findings as
/// bounded subordinate alternatives.
pub(crate) fn canonical_next_action_for_triage(
    triage: &HumanTriage<'_>,
    output: &CheckOutput,
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) -> Result<CanonicalNextActionV1, String> {
    // Same slash-stable spelling as the top-level check JSON `root`.
    // Raw `Path::display()` kept argv backslashes, so
    // `document.root != canonical_next_action.subject.root` on Windows
    // (#7730). Restart/command routes keep native spelling separately.
    let root = display_path(&output.root);
    let scope = check_scope_descriptor(triage, output);
    let item_id = triage
        .selected
        .map(|finding| finding.id.clone())
        .unwrap_or_else(|| scope.clone());
    // #13464: a candidate-tree subject cannot be replayed by `explain`, so
    // its commands would analyze the live checkout. Withhold the detail route
    // (and the considered-finding alternatives that carry the same commands)
    // exactly as the JSON `finding_routes` projection does.
    let routes_withheld = matches!(
        drill_in,
        Some(FindingDrillIn::Commands(navigation)) if navigation.finding_routes_withheld()
    );
    let detail_route = match (&triage.selected, drill_in) {
        (Some(_), _) if routes_withheld => String::new(),
        (Some(finding), Some(FindingDrillIn::Commands(navigation))) => {
            navigation.explain_command(&finding.id)
        }
        (Some(finding), None) => finding.id.clone(),
        // No inspect target: omit a followable route rather than publishing
        // a scope descriptor such as `no_scope` as if it were a command.
        (None, _) => String::new(),
    };
    let mut alternatives: Vec<NextActionAlternative> = Vec::new();
    // #14266: the two alternates are the best-ranked omitted findings under
    // the shared render priority (`findings_priority::priority_order`, the
    // same order the `Hidden:` window uses), not the first two in report
    // order, so an `exposed` row early in the file list never displaces a
    // gap. Equal keys keep report order. Withheld routes skip the ranking.
    let ranked_alternates = (!routes_withheld)
        .then(|| {
            crate::output::json::findings_priority::priority_order(&triage.omitted)
                .into_iter()
                .filter_map(|index| triage.omitted.get(index))
                .take(2)
        })
        .into_iter()
        .flatten();
    for omitted in ranked_alternates {
        let route = match drill_in {
            Some(FindingDrillIn::Commands(navigation)) => navigation.explain_command(&omitted.id),
            None => omitted.id.clone(),
        };
        alternatives.push(NextActionAlternative {
            label: format!("considered finding {}", omitted.id),
            route,
        });
    }
    let mut limitations = Vec::new();
    if output.unanalyzed_working_tree {
        limitations.push("uncommitted working-tree edits were not analyzed".to_string());
    }
    if output.partial_scope.is_some() {
        limitations
            .push("partial diff scope: findings cover the selected partition only".to_string());
    }
    let input = NextActionInput {
        producer: NextActionProducer::CheckTopResult,
        root,
        // The diff-source mode comes from the producer's declared
        // provenance of the effective analysis source (#7257), never
        // from base presence and never re-inferred here: a `--worktree`
        // run or dirty-default worktree run resolves a base yet analyzes
        // the live tree, while a supplied scope has no base yet is fixed
        // replayable content, not the live tree.
        diff_source: match provenance {
            CheckDiffProvenance::Worktree => NextActionDiffSource::WorkingTree { head: None },
            CheckDiffProvenance::SuppliedScope => NextActionDiffSource::Committed {
                base: None,
                head: None,
            },
            CheckDiffProvenance::CommittedHistory => NextActionDiffSource::Committed {
                base: output.base.clone(),
                head: None,
            },
        },
        item_id,
        check_item: triage.selected.map(|finding| finding.id.clone()),
        card_item: None,
        item_candidates: Vec::new(),
        item_candidate_labels: Vec::new(),
        attempts: Vec::new(),
        // Finding currentness is enforced upstream by the triage candidate
        // filter; the check producer tracks no git-head axis here.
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
        detail_route,
        transition_from: triage.state.as_str().to_string(),
        transition_to: None,
        restart_route: match drill_in {
            Some(FindingDrillIn::Commands(navigation)) => navigation.list_command(),
            None => format!(
                "ripr check --root {}",
                shell_arg(&crate::agent::loop_commands::root_display(
                    &output.root.display().to_string()
                ))
            ),
        },
        check_case: Some(check_case_for_triage(triage, output)),
        // #13599: the same validated decision the human `Next` block prints.
        check_repair_route: if check_case_for_triage(triage, output)
            == NextActionCheckCase::PreviewAdvisory
        {
            gap_repair_start(triage.selected, drill_in).and_then(|start| start.command)
        } else {
            None
        },
        check_scope_route: (check_case_for_triage(triage, output)
            == NextActionCheckCase::ScopeMissing
            && last_commit_retry_applies(output))
        .then(|| last_commit_retry_command(output, last_commit_retry_is_committed(output), None)),
        doctor_recovery: None,
        pilot_delegation: None,
        alternatives,
        limitations,
    };
    select_canonical_next_action(&input)
}

/// #14423: the one owner of the "check the last commit" retry for an empty
/// `scope_missing` range that is the base branch compared with itself. True
/// when the committed-history read compared HEAD's own branch as the base
/// (`<branch>`, or `origin/<branch>` in a clone, under the same git-identity
/// rule the bare human check's rescope uses), no untracked or ignored source
/// file explains the empty range, and `HEAD~1` resolves. The human `Safe next
/// action`, the agent `stop=` line and the JSON
/// `canonical_next_action.stop.scope_route` all read this decision.
pub(crate) fn last_commit_retry_applies(output: &CheckOutput) -> bool {
    let Some(base) = output.base.as_deref() else {
        return false;
    };
    if crate::output::analyzed_revisions::is_working_tree_read(output)
        || (output.unanalyzed_working_tree
            && !output.untracked_working_tree_source_paths.is_empty())
        || !output.ignored_working_tree_source_paths.is_empty()
    {
        return false;
    }
    crate::analysis::base_is_checked_out_head_with_parent(&output.root, base, None)
        // #17747: an ignored Rust file the note leaves out still is local
        // source; an unreadable status counts as one.
        && !crate::analysis::committed_source::ignored_source_left_out_of_note(&output.root, None)
            .unwrap_or(true)
}

/// #17001: whether the last-commit retry must pin committed history. A run
/// that read committed history while uncommitted source sat in the working
/// tree (`unanalyzed_working_tree`) was a committed read; `--base HEAD~1`
/// alone would read that dirty working tree instead, so the retry carries
/// `--committed`. A clean tree reads the same either way and keeps the
/// shorter command.
pub(crate) fn last_commit_retry_is_committed(output: &CheckOutput) -> bool {
    output.unanalyzed_working_tree
}

/// The ` --committed` suffix for the unrooted human retry sentence, from
/// [`last_commit_retry_is_committed`].
fn last_commit_retry_mode_flag(output: &CheckOutput) -> &'static str {
    if last_commit_retry_is_committed(output) {
        " --committed"
    } else {
        ""
    }
}

/// The `ripr check` rerun for [`last_commit_retry_applies`], rooted like the
/// restart route, with ` --format <format>` appended when one is given.
/// `committed` pins the retry to committed history with `--committed`: an
/// explicit `--base` alone reads a dirty working tree instead, so a caller
/// whose own run was a pinned committed read must carry the mode (#16522).
pub(crate) fn last_commit_retry_command(
    output: &CheckOutput,
    committed: bool,
    format: Option<&str>,
) -> String {
    let mut command = format!(
        "ripr check --root {}{} --base HEAD~1",
        shell_arg(&crate::agent::loop_commands::root_display(
            &output.root.display().to_string()
        )),
        if committed { " --committed" } else { "" }
    );
    if let Some(format) = format {
        command.push_str(&format!(" --format {format}"));
    }
    command
}

/// True when `HEAD~1` resolves, so `--base HEAD~1` names a real range.
fn head_has_parent(root: &std::path::Path) -> bool {
    crate::git::run_git_output_with_deadline(
        root,
        &["rev-parse", "--verify", "--quiet", "HEAD~1"],
        Some(std::time::Duration::from_secs(5)),
    )
    .ok()
    .is_some_and(|output| output.status.success())
}

/// True when `HEAD` is the symbolic ref of local branch `base` (a detached
/// HEAD or any other branch is not), so the empty comparison is the base
/// compared with itself.
fn head_is_on_branch(root: &std::path::Path, base: &str) -> bool {
    crate::git::run_git_output_with_deadline(
        root,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
        Some(std::time::Duration::from_secs(5)),
    )
    .ok()
    .filter(|output| output.status.success())
    .is_some_and(|output| String::from_utf8_lossy(&output.stdout).trim() == base)
}

/// The probed `--base` candidate for an empty result whose analyzed base
/// resolved to HEAD's own commit: the first other branch whose range
/// against HEAD is non-empty, never the current `base`. `None` when the
/// analyzed revisions do not establish base == HEAD, so the ordinary
/// commit/`--worktree` action keeps owning those states.
fn empty_diff_base_candidate(output: &CheckOutput, base: &str) -> Option<String> {
    let revisions = output.analyzed_revisions.as_ref()?;
    match (
        revisions.base_commit.as_deref(),
        revisions.head_commit.as_deref(),
    ) {
        (Some(base_commit), Some(head_commit)) if base_commit == head_commit => {}
        _ => return None,
    }
    crate::analysis::another_base_candidate(&output.root, None)
        .filter(|candidate| !candidate.is_empty() && candidate != base)
}

/// The scope identity bound when triage selected no finding: the compared
/// base, the working tree, or the explicit lack of scope.
fn check_scope_descriptor(triage: &HumanTriage<'_>, output: &CheckOutput) -> String {
    if let Some(base) = output.base.as_deref() {
        return format!("base:{base}");
    }
    if output.unanalyzed_working_tree {
        return "working_tree".to_string();
    }
    if output.no_scope_provided {
        return "no_scope".to_string();
    }
    if triage.selected.is_some() {
        return "selected".to_string();
    }
    "empty_scope".to_string()
}

/// The line-family decision for the triage renderer: the canonical
/// projection's case, falling back to the shared mapping when the projection
/// cannot be built (a producer bug, never a triage state). The fallback
/// renders the same family the projection would, so the render stays total.
fn check_case_or_fallback(
    triage: &HumanTriage<'_>,
    output: &CheckOutput,
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) -> NextActionCheckCase {
    canonical_next_action_for_triage(triage, output, drill_in, provenance)
        .ok()
        .and_then(|action| match action.stop() {
            Some(NextActionStop::CheckTriage { case, .. }) => Some(*case),
            _ => None,
        })
        .unwrap_or_else(|| check_case_for_triage(triage, output))
}

fn omitted_currentness_counts(omitted: &[&Finding]) -> (usize, usize) {
    let base_side = omitted
        .iter()
        .filter(|finding| {
            matches!(
                finding.source_currentness,
                crate::domain::SourceCurrentness::BaseDeleted
                    | crate::domain::SourceCurrentness::MovedOrRenamed
            )
        })
        .count();
    let unresolved = omitted
        .iter()
        .filter(|finding| {
            finding.source_currentness == crate::domain::SourceCurrentness::UnresolvedSubject
        })
        .count();
    (base_side, unresolved)
}

fn no_selection_mix(omitted: &[&Finding]) -> NoSelectionMix {
    let (base_side, unresolved) = omitted_currentness_counts(omitted);
    match (base_side, unresolved) {
        (0, 0) => NoSelectionMix::AllBaseSide,
        (_, 0) => NoSelectionMix::AllBaseSide,
        (0, _) => NoSelectionMix::AllUnresolved,
        (b, u) => NoSelectionMix::Mixed {
            base_side: b,
            unresolved: u,
        },
    }
}

/// Python's grouped diff probe carries the exact, wholly added source
/// span. Name its continuation lines even when it moves into Hidden.
fn finding_lines(finding: &Finding) -> std::ops::RangeInclusive<usize> {
    let start = finding.probe.location.line;
    let extra = if crate::output::flow_sink_line::wrapped_python_preview(finding).is_some() {
        finding.probe.expression.lines().count().saturating_sub(1)
    } else {
        0
    };
    start..=start.saturating_add(extra)
}

pub(super) fn finding_line_text(finding: &Finding) -> String {
    let lines = finding_lines(finding);
    if lines.start() == lines.end() {
        lines.start().to_string()
    } else {
        format!("{}-{}", lines.start(), lines.end())
    }
}

/// #17421: the line part of a single `Hidden:` row. A finding on a removed
/// line names its old-file line the way the `Removed code` rows do
/// (#15335), because the head anchor points at code that was never removed;
/// every other finding names its candidate line or statement span.
fn hidden_row_line_text(finding: &Finding) -> String {
    match finding.old_line_text() {
        Some(old) => format!(" ({old})"),
        None => format!(":{}", finding_line_text(finding)),
    }
}

/// #7643: the per-bullet currentness label, mirroring the categories the
/// count line names: base-deleted or moved evidence is base-side, an
/// unresolved subject is not established as either category, and the
/// remainder is a lower-priority candidate.
fn hidden_bullet_currentness(finding: &Finding) -> &'static str {
    match finding.source_currentness {
        crate::domain::SourceCurrentness::BaseDeleted
        | crate::domain::SourceCurrentness::MovedOrRenamed => "base-side",
        crate::domain::SourceCurrentness::UnresolvedSubject => "unresolved currentness",
        _ => LOWER_PRIORITY_CANDIDATE,
    }
}

/// The currentness category of an omitted finding on current code.
const LOWER_PRIORITY_CANDIDATE: &str = "lower-priority candidate";

/// #5021: the `Hidden:` count line for a run where a top gap was selected.
/// `triage.omitted` is every considered finding except the selected one, so
/// it can hold base-side or unresolved-currentness evidence next to
/// lower-ranked candidates; a bare "N lower-priority finding(s) omitted"
/// would misdescribe that evidence the same way the #4320 no-selection path
/// already refuses to. Pure lower-priority omitted sets keep the legacy
/// single clause unchanged.
fn selected_hidden_line(omitted: &[&Finding]) -> String {
    let suffix = omitted_identity_suffix(omitted);
    let (base_side, unresolved) = omitted_currentness_counts(omitted);
    let lower_priority = omitted.len() - (base_side + unresolved);
    match (base_side, unresolved, lower_priority) {
        (0, 0, _) => format!(
            "  {} lower-priority finding(s) omitted from default human output{}.\n",
            omitted.len(),
            suffix
        ),
        (_, 0, 0) => format!(
            "  All {} omitted finding(s) are base-side evidence, not candidate edit targets{}.\n",
            omitted.len(),
            suffix
        ),
        (0, _, 0) => format!(
            "  All {} omitted finding(s) have unresolved subject currentness — not established base-side or candidate edit targets{}.\n",
            omitted.len(),
            suffix
        ),
        (_, _, 0) => format!(
            "  All {} omitted finding(s) are not candidate edit targets ({} base-side, {} unresolved currentness){}.\n",
            omitted.len(),
            base_side,
            unresolved,
            suffix
        ),
        (base_side, 0, lower_priority) => format!(
            "  {} finding(s) omitted: {} lower-priority, {} base-side evidence (not candidate edit targets){}.\n",
            omitted.len(),
            lower_priority,
            base_side,
            suffix
        ),
        (0, unresolved, lower_priority) => format!(
            "  {} finding(s) omitted: {} lower-priority, {} unresolved currentness (not candidate edit targets){}.\n",
            omitted.len(),
            lower_priority,
            unresolved,
            suffix
        ),
        (base_side, unresolved, lower_priority) => format!(
            "  {} finding(s) omitted: {} lower-priority, {} base-side evidence and {} unresolved currentness (the last two are not candidate edit targets){}.\n",
            omitted.len(),
            lower_priority,
            base_side,
            unresolved,
            suffix
        ),
    }
}

/// The `Hidden:` count line for a run where nothing was candidate-actionable.
fn no_selection_hidden_line(omitted: &[&Finding], rerun: &str) -> String {
    let suffix = omitted_identity_suffix(omitted);
    match no_selection_mix(omitted) {
        NoSelectionMix::AllBaseSide => format!(
            "  All {} finding(s) are base-side evidence, not candidate edit targets — rerun with {rerun} human-full for the full evidence{}.\n",
            omitted.len(),
            suffix
        ),
        NoSelectionMix::AllUnresolved => format!(
            "  All {} finding(s) have unresolved subject currentness — not established base-side or candidate edit targets; rerun with {rerun} human-full for the full evidence{}.\n",
            omitted.len(),
            suffix
        ),
        NoSelectionMix::Mixed {
            base_side,
            unresolved,
        } => format!(
            "  None of the {} finding(s) is a candidate edit target ({} base-side, {} unresolved currentness) — rerun with {rerun} human-full for the full evidence{}.\n",
            omitted.len(),
            base_side,
            unresolved,
            suffix
        ),
    }
}

/// The safe-next-action line for a run where nothing was candidate-actionable.
fn no_selection_safe_action_line(omitted: &[&Finding], rerun: &str) -> String {
    if let Some(line) = removal_action::removal_only_safe_action_line(omitted, rerun) {
        return line;
    }
    match no_selection_mix(omitted) {
        NoSelectionMix::AllBaseSide => format!(
            "  Safe next action: all findings are base-side evidence, not candidate edit targets; rerun with {rerun} human-full to inspect the full evidence before treating this run as actionable\n"
        ),
        NoSelectionMix::AllUnresolved => format!(
            "  Safe next action: no finding is resolved to the candidate (subject currentness unresolved); rerun with {rerun} human-full to inspect the full evidence before treating this run as actionable\n"
        ),
        NoSelectionMix::Mixed {
            base_side,
            unresolved,
        } => format!(
            "  Safe next action: no finding is a candidate edit target ({} base-side, {} unresolved currentness); rerun with {rerun} human-full to inspect the full evidence before treating this run as actionable\n",
            base_side, unresolved
        ),
    }
}

/// #4395(b): the Hidden count line names omitted preview / non-Rust identity
/// from fields already on those findings. This is not the #2615 availability
/// projection. Rust-only remainder stays the count line alone.
fn omitted_identity_suffix(omitted: &[&Finding]) -> String {
    match omitted_language_identity(omitted) {
        Some(identity) => format!(" ({identity})"),
        None => String::new(),
    }
}

fn omitted_language_identity(omitted: &[&Finding]) -> Option<String> {
    if !omitted.iter().any(|finding| {
        is_preview_limited(finding) || finding.language.is_some_and(|id| id != LanguageId::Rust)
    }) {
        return None;
    }

    let mut parts = Vec::new();
    for language in LanguageId::ALL {
        let count = omitted
            .iter()
            .filter(|finding| finding.language == Some(language))
            .count();
        if count == 0 {
            continue;
        }
        let preview = omitted
            .iter()
            .any(|finding| finding.language == Some(language) && is_preview_limited(finding));
        if preview {
            parts.push(format!("{} preview: {count}", language.display_name()));
        } else {
            parts.push(format!("{}: {count}", language.display_name()));
        }
    }
    let unlabeled_preview = omitted
        .iter()
        .filter(|finding| finding.language.is_none() && is_preview_limited(finding))
        .count();
    if unlabeled_preview > 0 {
        parts.push(format!("preview-language: {unlabeled_preview}"));
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join(", "))
}

/// A complete (validator-approved) preview packet: name the packet's own
/// repair action, test file, and verify command so the operator can act on
/// it, rather than a bare "verify independently" with no route. Falls back to
/// the generic advisory line when the projected record lacks a test file or
/// verify command (for example a synthetic Perl packet). Readiness is only
/// read here, never decided.
fn complete_packet_preview_safe_action(
    root: &std::path::Path,
    finding: Option<&Finding>,
    repair_route: &str,
    recommend_repair_start: bool,
) -> String {
    const GENERIC: &str = "  Safe next action: preview-language evidence is advisory; the repair packet is complete but remains advisory, so verify independently before acting\n";
    let generic = || {
        if recommend_repair_start {
            format!(
                "  Safe next action: preview-language evidence is advisory; the repair packet is complete. Recommended: {GAP_REPAIR_START_RECOMMENDATION}; verify independently before acting\n"
            )
        } else {
            GENERIC.to_string()
        }
    };
    let Some(record) = finding.and_then(typescript_gap_record_for) else {
        return generic();
    };
    let target_file = record
        .repair_route
        .as_ref()
        .and_then(|route| route.target_file.as_deref())
        .filter(|file| !file.trim().is_empty());
    let verify = record
        .verification_commands
        .first()
        .map(String::as_str)
        .filter(|command| !command.trim().is_empty());
    let (Some(target_file), Some(verify)) = (target_file, verify) else {
        return generic();
    };
    // #18019: a nested package's command runs from its package directory.
    let verify = crate::output::python_repair_card::human_verify_display(
        root,
        record.verify_cwd.as_deref(),
        verify,
    );
    // The action is the packet's own instruction and carries the concrete
    // assertion shape, so it is collapsed to one line but not truncated.
    let action = repair_route
        .replacen(" in the related test", "", 1)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if recommend_repair_start {
        // #10709: one recommended route. The gap-bound start printed under
        // `Next` is the route; the by-hand edit is the one named alternative.
        return format!(
            "  Safe next action: preview-language evidence is advisory; the repair packet is complete. Recommended: {GAP_REPAIR_START_RECOMMENDATION}; alternative, by hand: in `{target_file}`, {action}; run `{verify}`, then rerun `ripr check`\n"
        );
    }
    format!(
        "  Safe next action: preview-language evidence is advisory; the repair packet is complete: in `{target_file}`, {action}; run `{verify}`, then rerun `ripr check`\n"
    )
}

/// The recommended-route clause shared by the Safe next action line and the
/// `Next` block (#10709), so both name the same single route.
const GAP_REPAIR_START_RECOMMENDATION: &str =
    "start the repair with the `ripr agent repair` command under Next";

/// Whether `Next` prints a gap-bound `ripr agent repair` start for the
/// selected finding. The compact agent surface's PreviewAdvisory terminal
/// reads the same decision (#13277 review): when this is true the terminal
/// must not deny that a guided route exists. The route exists only when the shared gap-bound
/// validators accepted the packet and the run is complete
/// (`app::task_first::gap_bound_route`), and a static-limited finding never
/// prints one, so this reads that decision and forks nothing.
pub(super) fn recommends_gap_repair_start(
    finding: Option<&Finding>,
    drill_in: Option<&FindingDrillIn>,
) -> bool {
    gap_repair_start(finding, drill_in).is_some()
}

/// The gap-bound `ripr agent repair` start the check pipeline validated for
/// the selected finding (#13599). The human `Next` block, the compact agent
/// terminal and the JSON `canonical_next_action` all read this one decision,
/// so they cannot disagree about whether a guided repair can begin.
pub(super) struct GapRepairStart {
    /// The runnable start. `None` while tracked production files differ from
    /// HEAD: the start refuses until they are committed.
    pub(super) command: Option<String>,
}

pub(super) fn gap_repair_start(
    finding: Option<&Finding>,
    drill_in: Option<&FindingDrillIn>,
) -> Option<GapRepairStart> {
    let (Some(finding), Some(FindingDrillIn::Commands(navigation))) = (finding, drill_in) else {
        return None;
    };
    let route = navigation.gap_repair_route_for(&finding.id)?;
    if is_static_limited(finding) {
        return None;
    }
    // Only the findings whose Safe next action line names the start: a ready
    // TypeScript/JavaScript preview packet (the shared validator's verdict) or
    // a Python finding with a repair card.
    let eligible = match finding.language {
        Some(LanguageId::Python) => {
            finding.class != ExposureClass::Exposed && python_repair_card(finding).is_some()
        }
        Some(LanguageId::TypeScript | LanguageId::JavaScript) => {
            preview_actionability_for(finding).is_some_and(|a| a.repair_packet_ready)
        }
        _ => false,
    };
    if !eligible {
        return None;
    }
    Some(GapRepairStart {
        command: navigation
            .gap_repair_prerequisite(route)
            .is_none()
            .then(|| navigation.gap_repair_command(route)),
    })
}

/// An exposed preview finding has nothing to repair, in any preview language.
const EXPOSED_PREVIEW_SAFE_ACTION: &str = "  Safe next action: preview-language evidence is advisory; a related test appears to observe this change, so there is no repair to make; verify independently before relying on it\n";

/// #4216 (TS/JS arm of row 1): the shared validator behind
/// `preview_actionability_for` kept this preview finding's repair packet
/// closed, so `check` emits no repair packet, the gap ledger carries no repair
/// route (#4224), and no ripr command routes it. "Complete the missing
/// repair-packet fields" asked for something the operator cannot supply. The
/// line is terminal instead: it quotes `preview_actionability_for`'s
/// `why_not_actionable` (in most closed-packet cases the validator never
/// ran) and names the manual step. Readiness is only read here, never
/// decided.
fn packet_closed_preview_safe_action(finding: &Finding, why_not_actionable: &str) -> String {
    let manual_step = match finding.class {
        // A missing static path or unknown class is a visibility limit, not
        // proof that a test is absent or weak. Inspect existing observations
        // before prescribing a test edit; readiness remains unchanged.
        ExposureClass::NoStaticPath
        | ExposureClass::StaticUnknown
        | ExposureClass::InfectionUnknown
        | ExposureClass::PropagationUnknown => preview_action::CHECK_BY_HAND,
        _ if crate::output::typescript_preview_card::unactivated_typescript_input(finding)
            .is_some() =>
        {
            "add a test input that exercises the changed behavior"
        }
        _ if crate::output::gap_vocabulary::existing_check_unread(finding) => {
            crate::output::gap_vocabulary::CHECK_EXISTING_TESTS_FIRST
        }
        _ => "add or strengthen a test by hand",
    };
    // Only the quoted reason is bounded; the routing and manual-step parts
    // stay whole.
    // The authority's reason opens with a generic preview preamble and ends
    // with `validator: <specific cause>`; under the line budget the specific
    // cause is the part the user can act on, so show it when present.
    // The cause itself may still open with the fixed eligibility phrase;
    // drop it so the remedy ("derive an input ...") fits the budget.
    let specific = why_not_actionable
        .split_once("validator: ")
        .map_or(why_not_actionable, |(_, cause)| cause);
    let specific = specific
        .strip_prefix("is not agent-packet eligible: ")
        .unwrap_or(specific);
    // An input that ripr can name is the better first step.
    let manual_step = crate::output::typescript_preview_card::typescript_input_gap(finding)
        .map_or(manual_step, |input| input.manual_step());
    let reason = super::sections::name_finding_language(
        finding,
        one_line(&super::evidence_lines::plain_internal_wording(specific)),
    );
    preview_action::unrouted(manual_step, &format!(" ({reason}):"))
}

/// #7384: TypeScript named limitations are additive evidence lines of the
/// form `typescript_limitation_why: <name> — <reason>`; they deliberately
/// leave `static_limit_kind` unset (the #1496 slice scoped them to additive
/// evidence). Read the real producer line back so the human safe-action
/// surface can name the actual blocker instead of generic packet-contract
/// jargon.
fn typescript_dynamic_blocker_for(finding: &Finding) -> Option<String> {
    if !matches!(
        finding.language,
        Some(LanguageId::TypeScript) | Some(LanguageId::JavaScript)
    ) {
        return None;
    }
    crate::output::typescript_packet_projection::typescript_dynamic_assertion_blocker(finding)
}

fn typescript_local_boundary_blocker_for(finding: &Finding) -> Option<String> {
    if !matches!(
        finding.language,
        Some(LanguageId::TypeScript) | Some(LanguageId::JavaScript)
    ) {
        return None;
    }
    crate::output::typescript_packet_projection::typescript_local_boundary_blocker(finding)
}

/// #20451: the classifier's own next step for a finding it stopped on, with
/// the advisory preamble and the packet disclaimer removed, since the Safe
/// next action line states both in its own words.
fn typescript_stop_reason_step(finding: &Finding) -> Option<String> {
    let step = finding.recommended_next_step.as_deref()?.trim();
    let step = [
        "TypeScript preview advisory: ",
        "JavaScript preview advisory: ",
    ]
    .iter()
    .find_map(|prefix| step.strip_prefix(prefix))
    .unwrap_or(step);
    let step = step
        .strip_suffix("No repair packet is emitted.")
        .unwrap_or(step)
        .trim_end()
        .trim_end_matches('.');
    (!step.is_empty()).then(|| step.to_string())
}

/// #17780: the equality boundary a changed comparison sits on
/// (`key == 'skip2'`), when the finding is a predicate change that names
/// one as its missing check. Other families spell a returned value with
/// `==` too, so the probe family is part of the test.
fn typescript_missing_boundary(finding: &Finding) -> Option<String> {
    if finding.probe.family != crate::domain::ProbeFamily::Predicate {
        return None;
    }
    finding
        .activation
        .missing_discriminators
        .iter()
        .find(|fact| fact.shape == crate::domain::DiscriminatorShape::Boundary)
        .map(|fact| super::escape_terminal_display(&fact.value))
}

fn typescript_named_limitation_why(finding: &Finding) -> Option<String> {
    finding
        .evidence
        .iter()
        .find_map(|line| line.strip_prefix("typescript_limitation_why: "))
        // It quotes an import specifier, so keep it on the one row (#17514).
        .map(crate::output::path::prose_path_text)
}

/// Shared reason a Python preview finding has no complete repair packet
/// (#17046). Reused by `python_preview_safe_action` and the check repair-route
/// refusal so both surfaces name the same packet state instead of claiming the
/// finding has no gap ID.
pub(crate) fn python_no_repair_packet_reason(finding: &Finding) -> Option<String> {
    if finding.language != Some(LanguageId::Python)
        || finding.class == ExposureClass::Exposed
        || python_repair_card(finding).is_some()
    {
        return None;
    }
    if let Some(kind) = finding.static_limit_kind.as_ref() {
        return Some(format!(
            "analysis limit: {}",
            super::evidence_lines::plain_static_limit(kind.as_str())
        ));
    }
    Some(python_no_repair_card_reason_and_step(finding).0)
}

fn python_no_repair_card_reason_and_step(finding: &Finding) -> (String, &'static str) {
    if finding.class == ExposureClass::NoStaticPath {
        (
            "ripr found no Python test that reaches this code".to_string(),
            "check whether an existing test already runs it, and add one that calls it only if none does",
        )
    } else if finding
        .confidence_basis
        .contains(&crate::domain::ConfidenceCap::BoundaryInputNotEstablished)
    {
        let reason = repo_scope_no_repair_reason(finding)
            .or_else(|| finding.missing.first().cloned())
            .unwrap_or_else(|| {
                crate::domain::ConfidenceCap::BoundaryInputNotEstablished.summary(finding.language)
            });
        (
            reason,
            crate::output::gap_vocabulary::INSPECT_BOUNDARY_INPUTS,
        )
    } else if crate::output::gap_vocabulary::reached_only_through_helpers(&finding.missing)
        && repo_scope_no_repair_reason(finding).is_none()
        && uncredited_boundary_test(&finding.evidence).is_none()
    {
        // #20570: the tests that reach this code may already notice the
        // change; ripr just does not follow the chain to their assertions.
        (
            crate::output::gap_vocabulary::HELPER_ONLY_REASON.to_string(),
            crate::output::gap_vocabulary::CHECK_EXISTING_TESTS_FIRST,
        )
    } else if let Some(scope_reason) = repo_scope_no_repair_reason(finding) {
        // #5531: the typed repo scope, not placement, is why no card exists.
        (
            scope_reason,
            crate::output::gap_vocabulary::ADD_TEST_BY_HAND,
        )
    } else if let Some(reason_and_step) = uncredited_assertion_reason_and_step(&finding.evidence) {
        reason_and_step
    } else if finding.activation.missing_discriminators.is_empty() {
        // #11103: the boundary decline already names the equality in the
        // Missing check but cannot bind one operand to a test input, so no
        // repair card exists. Name that operand instead of the generic line;
        // routing stays fail-closed (no gap id, no card).
        if let Some(predicate) = multi_comparison_predicate(&finding.missing) {
            // #13790: several comparisons in one predicate: name that reason
            // here; the per-boundary rows ride the `agent repair` refusal.
            // Routing stays closed.
            (
                predicate.reason(),
                crate::output::gap_vocabulary::ADD_TEST_BY_HAND,
            )
        } else if let Some(operand) = unresolved_boundary_operand(&finding.missing) {
            (
                format!(
                    "static evidence cannot bind `{operand}` to a test input, so the boundary equality cannot become a repair target"
                ),
                crate::output::gap_vocabulary::ADD_TEST_BY_HAND,
            )
        } else if has_unresolved_strong_calls(&finding.missing) {
            // #10990: a strong call with unresolved inputs keeps the boundary
            // finding weak and withholds the card; say so in plain words.
            (
                "static evidence cannot place every strong related test input, so the boundary equality cannot become a repair target".to_string(),
                crate::output::gap_vocabulary::ADD_TEST_BY_HAND,
            )
        } else {
            // #19532: the new sentence is for a finding whose digest line
            // reads "Missing check"; text printed as an analyzer limit is
            // not a named check and keeps the old line.
            let named: &[String] = if super::sections::digest_prints_missing_check(finding) {
                &finding.missing
            } else {
                &[]
            };
            (
                python_no_card_generic_reason(named).to_string(),
                crate::output::gap_vocabulary::ADD_TEST_BY_HAND,
            )
        }
    } else {
        (
            "its test placement or related-test evidence is incomplete".to_string(),
            crate::output::gap_vocabulary::ADD_TEST_BY_HAND,
        )
    }
}

/// #4216 row 1: Python has no structured preview packet, so the generic
/// "complete the missing repair-packet fields" line told the operator to do
/// something they cannot, and pilot, first-pr and status each routed back to
/// another command. The Python repair card (`python_repair_card`) is the one
/// authority on whether a Python finding carries a repair route: with a card,
/// its suggested test and verify command are the route; without one, no ripr
/// command will route the finding, so the line says why and names the only
/// step left, a manual test or check. An exposed finding has nothing to repair.
fn python_preview_safe_action(finding: &Finding, recommend_repair_start: bool) -> String {
    if finding.class == ExposureClass::Exposed {
        return EXPOSED_PREVIEW_SAFE_ACTION.to_string();
    }
    if python_repair_card(finding).is_some() {
        // #22006: the repair adds a test instead of editing the named one.
        let apply = match crate::output::python_repair_card::python_new_test_beside(finding) {
            Some(_) => "add the new test the next step below asks for",
            None => "apply the next step below to the suggested test",
        };
        if recommend_repair_start {
            // #10709: one recommended route, the by-hand edit named once.
            return format!(
                "  Safe next action: preview-language evidence is advisory. Recommended: {GAP_REPAIR_START_RECOMMENDATION}; alternative, by hand: {apply} and run its verify command before relying on it\n"
            );
        }
        return format!(
            "  Safe next action: preview-language evidence is advisory; {apply} and run its verify command before relying on it\n"
        );
    }
    if let Some(kind) = finding.static_limit_kind.as_ref() {
        return preview_action::unrouted(
            preview_action::CHECK_BY_HAND,
            &format!(
                ", because of an analysis limit ({}):",
                super::evidence_lines::plain_static_limit(kind.as_str())
            ),
        );
    }
    let (reason, manual_step) = python_no_repair_card_reason_and_step(finding);
    let manual_step =
        crate::output::gap_vocabulary::python_manual_step(&finding.missing, manual_step);
    let folded = preview_action::unlinked_owner_step(finding);
    preview_action::unrouted(
        folded.as_deref().unwrap_or(manual_step),
        &format!(" ({reason}):"),
    )
}

/// The source-role context triage can honestly build at this surface:
/// layout plus the repository's configured `[analysis]
/// production_like_targets` opt-in (#9346 review). Triage holds no Cargo
/// target metadata, so declared targets, build scripts and declared
/// crate roots stay unrecorded here; the opt-in is the one configured
/// authority the producer and this surface share, and it must win over
/// the `tests/` layout exactly as `classify_with` orders it.
fn triage_role_context(config: &RiprConfig) -> SourceRoleContext {
    let mut context = SourceRoleContext::empty();
    context.production_like_targets = config.analysis().production_like_targets().clone();
    context
}

/// #9346: the changed file's role from the producer-owned source-role
/// model (`analysis::workspace::source_role`). Three tiers, in the order
/// the role model dictates:
///
/// 0. files that seed production findings — production subjects and
///    opted-in production-like targets (`production_like_targets`);
/// 1. diff-only seeders (`seeds_diff_probes`): reviewed behavior Cargo
///    compiles when changed but repo mode keeps out of the production
///    seam inventory — repository automation under root `xtask/src/` is
///    the shape derivable from layout and the configured opt-in alone;
/// 2. evidence-role files (integration tests, benches, examples,
///    fixtures), so an unknown probe seeded by a test-file edit cannot
///    lead Start here over the production change it accompanies.
fn file_role_rank(finding: &Finding, root: &std::path::Path, context: &SourceRoleContext) -> u8 {
    let file = &finding.probe.location.file;
    let relative = file.strip_prefix(root).unwrap_or(file);
    if classify_with(relative, context).seeds_production_findings() {
        0
    } else if seeds_diff_probes(relative, context) {
        1
    } else {
        2
    }
}

/// #9346 (same-owner): the changed owner/function a probe covers. The
/// producer-owned `probe.owner` (`<file>::<owner>`) is authoritative; the
/// canonical gap's `file`/`owner` pair is the same identity in the same
/// `<file>::<owner>` shape for findings that carry only the gap.
fn triage_owner_key(finding: &Finding) -> Option<String> {
    if let Some(owner) = &finding.probe.owner {
        return Some(owner.0.clone());
    }
    finding
        .canonical_gap
        .as_ref()
        .map(|gap| format!("{}::{}", gap.file, gap.owner))
}

/// #9346 (same-behavior): the changed behavior a probe names, in the
/// identity dimensions the codebase already mints: the canonical gap's
/// subject (`file`/`owner`/`normalized_discriminator`) when the finding
/// carries a gap, otherwise the probe's own changed expression at its
/// changed line. Two probes on one owner with different subjects name
/// different edits (a signature type bound versus a predicate boundary),
/// however close they sit in the function.
fn changed_behavior_subject(finding: &Finding) -> String {
    if let Some(gap) = &finding.canonical_gap {
        return format!(
            "{}::{}::{}",
            gap.file, gap.owner, gap.normalized_discriminator
        );
    }
    format!(
        "{}:{}:{}",
        finding.probe.location.file.display(),
        finding.probe.location.line,
        finding.probe.expression.trim()
    )
}

/// Whether two probes cover the same changed behavior: same changed
/// file and line (the changed-line span the diff producer seeds from)
/// and the same behavior subject above.
fn covers_same_changed_behavior(decisive: &Finding, unknown: &Finding) -> bool {
    decisive.probe.location.file == unknown.probe.location.file
        && decisive.probe.location.line == unknown.probe.location.line
        && changed_behavior_subject(decisive) == changed_behavior_subject(unknown)
}

/// Comment-and-whitespace-insensitive text of one side of a probe delta,
/// so a comment-only re-add of a line reads as the same text it replaced.
fn behavior_neutral_text(text: &str) -> String {
    let code = text.split("//").next().unwrap_or_default();
    code.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether an unknown probe carries no distinct changed behavior of its
/// own: its before/after delta is absent (producers that record no
/// delta) or behavior-neutral (the whole-function `static_unknown` the
/// #9346 witness seeds by re-adding the signature line unchanged or
/// comment-only, while the function's real edit is the decisive line
/// below it). A substantive before/after — a changed type bound, a
/// changed predicate on another line — is a distinct edit and stays.
fn has_no_distinct_change(unknown: &Finding) -> bool {
    match (&unknown.probe.before, &unknown.probe.after) {
        (None, None) => true,
        (Some(before), Some(after)) => {
            behavior_neutral_text(before) == behavior_neutral_text(after)
        }
        _ => false,
    }
}

/// Whether an initializer is in the closed subset the whole-old-owner
/// proof reads (#19572): integer literals, names and arithmetic only.
/// Any call, macro, index, block, method, field access, reference or
/// cast carries a character outside this set and is refused, so a
/// `let` that runs other code keeps its own headline.
fn closed_let_initializer(initializer: &str) -> bool {
    let initializer = initializer.trim();
    !initializer.is_empty()
        && initializer.chars().all(|character| {
            character.is_ascii_alphanumeric()
                || character == '_'
                || character == ' '
                || matches!(character, '+' | '-' | '*' | '/' | '%')
        })
        && !initializer.contains("//")
        && !initializer.contains("/*")
        && !initializer.split(' ').any(|word| word == "as")
}

/// The binding of a prefix `let` whose initializer is in the closed
/// subset (#19572): one `let [mut] <name>[: <type>] = <initializer>;`
/// statement with a plain identifier binding and nothing after the
/// semicolon. `None` for any other statement.
fn closed_prefix_let_binding(unknown: &Finding) -> Option<&str> {
    if !matches!(unknown.class, ExposureClass::StaticUnknown) {
        return None;
    }
    let statement = unknown.probe.expression.trim().strip_prefix("let ")?;
    let statement = statement.trim_end().strip_suffix(';')?;
    let (pattern, initializer) = statement.split_once('=')?;
    if !closed_let_initializer(initializer) {
        return None;
    }
    let pattern = pattern.split_once(':').map_or(pattern, |(name, _)| name);
    let pattern = pattern.trim();
    let name = pattern.strip_prefix("mut ").map_or(pattern, str::trim);
    let plain_identifier = !name.is_empty()
        && name != "_"
        && !name.starts_with(|first: char| first.is_ascii_digit())
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_');
    plain_identifier.then_some(name)
}

/// Whether a field-construction expression reads `binding` in its value:
/// the text after `field:` (the whole text for shorthand `field`) holds
/// the binding as an identifier of its own. A longer identifier, a field
/// or method of another value (`other.k`), a path segment (`k::MAX`, `a::k`) and
/// a call (`k(1)`) are not reads of the binding.
fn field_value_names_binding(field_expression: &str, binding: &str) -> bool {
    let value = field_expression
        .split_once(':')
        .map_or(field_expression, |(_, value)| value);
    let is_word = |character: char| character.is_ascii_alphanumeric() || character == '_';
    value.match_indices(binding).any(|(start, _)| {
        let before = value[..start].chars().next_back();
        let after = value[start + binding.len()..].trim_start();
        !before.is_some_and(|character| is_word(character) || character == '.' || character == ':')
            && !after.starts_with(is_word)
            && !after.starts_with("::")
            && !after.starts_with('(')
    })
}

/// #19572: an `exposed` field-construction verdict shadows a closed
/// prefix `let` above it in the same file when the field's value names
/// the `let` binding, so the field verdict depends on the binding edit.
/// A `let` the exposed field does not read is a second edit and keeps
/// its headline. This is a textual tie, not the classifier's proof: a
/// field that names the binding only on a branch the test does not take
/// would pass it, and reads `weakly_exposed` today.
fn exposed_field_covers_closed_prefix_let(decisive: &Finding, unknown: &Finding) -> bool {
    decisive.class == ExposureClass::Exposed
        && decisive.probe.family == ProbeFamily::FieldConstruction
        && decisive.probe.location.file == unknown.probe.location.file
        && decisive.probe.location.line > unknown.probe.location.line
        && closed_prefix_let_binding(unknown)
            .is_some_and(|binding| field_value_names_binding(&decisive.probe.expression, binding))
}

/// Whether a decisive production verdict shadows an unknown probe:
/// same changed owner, and either the same changed behavior or an
/// unknown with no distinct change of its own to lose. Owner identity
/// alone never shadows — two independent edits in one function keep
/// the unknown's limitation headline. The one further case is #19572:
/// an `exposed` field construction that reads a closed prefix `let`
/// above it (`exposed_field_covers_closed_prefix_let`).
fn decisive_shadows_unknown(decisive: &Finding, unknown: &Finding) -> bool {
    let (Some(decisive_owner), Some(unknown_owner)) =
        (triage_owner_key(decisive), triage_owner_key(unknown))
    else {
        return false;
    };
    decisive_owner == unknown_owner
        && (covers_same_changed_behavior(decisive, unknown)
            || has_no_distinct_change(unknown)
            || exposed_field_covers_closed_prefix_let(decisive, unknown))
}

/// `repair_rank` for a non-preview static-limited finding, once
/// `not_unexplained_no_path` has put the unexplained ones first: behind every
/// routed or unrouted gap (`reachable_unrevealed` 2, `weakly_exposed` 3) and
/// level with the unknown classes, ahead of `exposed`.
const STATIC_LIMITED_REPAIR_TIER: u8 = 5;

/// #19531: `repair_rank` for a TypeScript weak finding whose related tests
/// already hold a strong oracle the analyzer cannot tie to the changed line
/// (`domain::is_untied_strong_oracle`). It takes the unrouted
/// `weakly_exposed` tier whatever its route, and the `untied` key then puts it
/// behind every other weak finding, while it still leads other `no_static_path`,
/// the unknown classes and `exposed`.
const UNTIED_STRONG_ORACLE_REPAIR_TIER: u8 = 3;

/// The `Start here` sort key, lowest first. Fields compare in declaration
/// order (the derived `Ord`), so the order of the fields is the ranking
/// (RIPR-SPEC-0122 "Start here" steps 1-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct TriageRank<'a> {
    /// #9346: changed-file role leads the ranking. The pair (file role,
    /// verdict decisiveness) defines the demotion this fixes, an unknown
    /// verdict on an evidence-role file, while verdict order within one role
    /// keeps the keys below, so a production unknown still leads a
    /// production exposed finding and `no_actionable_gap` keeps meaning
    /// only-exposed-selected.
    role: u8,
    /// 1 when a decisive verdict on the same behavior shadows this unknown.
    shadowed: u8,
    /// 1 for a preview-language finding.
    preview: u8,
    /// #21212: 0 for a stable `no_static_path` finding without a named limit
    /// (`output::gap_order`), ahead of a printed route and of the evidence
    /// keys: those mark lines a test is already linked to.
    not_unexplained_no_path: u8,
    /// 0 for a non-exposed finding with a printable repair route, the shared
    /// static-limited tier, or the class rank.
    repair: u8,
    /// #19531: 1 for a strong-but-untied TypeScript weak finding, so it
    /// ranks behind the other gaps of its repair tier.
    untied: u8,
    /// #21212: inside the shared static-limited tier, 0 for a weak or
    /// unrevealed finding behind a named limit and 1 for `no_static_path` and
    /// the unknown classes. The first two name a possible gap but carry no gap
    /// identity, while a bare `static_unknown` does, so without this key an
    /// unclassified `let` line led the weak return value below it.
    no_possible_gap: u8,
    no_canonical_gap: u8,
    /// 1 unless a related test is linked by more than a name token (#14734).
    no_linked_oracle_test: u8,
    no_missing_evidence: u8,
    /// Negated confidence percentage, so higher confidence sorts first.
    negated_confidence: i32,
    /// #14266: without this key two otherwise equal candidates were ordered
    /// by file path: an unknown in `analysis/` led a `reachable_unrevealed`
    /// gap in `provider_contract/`. The class order breaks that tie before
    /// the path does.
    class: u8,
    /// #21460: 1 for a Python line that declares something. It stands above
    /// the code it introduces, so without this key it won the path tie below.
    declares: u8,
    /// #21212: a possible gap at a changed condition, then one at a changed
    /// field value. Without this key the first line of the first file won.
    change_kind: u8,
    path: &'a std::path::Path,
    line: usize,
}

impl TriageRank<'_> {
    /// Equal for two findings of one line that tie on every other key.
    fn without_change_kind(self) -> Self {
        Self {
            change_kind: 0,
            ..self
        }
    }
}

fn triage_rank<'a>(
    finding: &'a Finding,
    root: &std::path::Path,
    context: &SourceRoleContext,
    decisive_findings: &[&Finding],
) -> TriageRank<'a> {
    let class_rank = match finding.class {
        ExposureClass::ReachableUnrevealed => 2,
        ExposureClass::WeaklyExposed => 3,
        ExposureClass::NoStaticPath => 4,
        ExposureClass::InfectionUnknown
        | ExposureClass::PropagationUnknown
        | ExposureClass::StaticUnknown => 5,
        ExposureClass::Exposed => 9,
    };
    let preview_rank = u8::from(is_preview_limited(finding));
    let untied = crate::domain::is_untied_strong_oracle(finding);
    let repair_rank = if finding.class == ExposureClass::Exposed {
        class_rank
    } else if untied {
        UNTIED_STRONG_ORACLE_REPAIR_TIER
    } else if has_ranked_repair_route(finding) {
        0
    } else if !is_preview_limited(finding) && is_static_limited(finding) {
        // #14266 item 2: static-limited findings share one tier behind every
        // gap, so the evidence keys below (gap identity, related test,
        // missing evidence, confidence) order them among themselves, as they
        // did while their advisory next step counted as a route.
        STATIC_LIMITED_REPAIR_TIER
    } else {
        class_rank
    };
    // #20297: inside one class, a finding with a next step comes first.
    // `LIMIT = 5` above a changed function led it by line number alone,
    // although no test can call the constant and ripr had nothing to suggest
    // for it. The repair tier above keeps the plain class rank.
    let class_rank = 2 * class_rank + u8::from(finding.recommended_next_step.is_none());
    let role_rank = file_role_rank(finding, root, context);
    // #9346 (same-behavior): an unknown production probe shadowed by a
    // decisive production verdict covering the same changed behavior
    // ranks behind that verdict. Verdicts themselves are unchanged; a
    // lone production unknown, or one naming a distinct edit, keeps
    // its lead below.
    let shadowed_rank = u8::from(
        role_rank == 0
            && matches!(
                finding.class,
                ExposureClass::StaticUnknown
                    | ExposureClass::InfectionUnknown
                    | ExposureClass::PropagationUnknown
            )
            && decisive_findings
                .iter()
                .any(|decisive| decisive_shadows_unknown(decisive, finding)),
    );
    TriageRank {
        role: role_rank,
        shadowed: shadowed_rank,
        preview: preview_rank,
        not_unexplained_no_path: u8::from(!is_unexplained_no_path(finding)),
        repair: repair_rank,
        untied: u8::from(untied),
        no_possible_gap: u8::from(
            repair_rank == STATIC_LIMITED_REPAIR_TIER
                && !matches!(
                    finding.class,
                    ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
                ),
        ),
        no_canonical_gap: u8::from(finding.canonical_gap.is_none()),
        no_linked_oracle_test: u8::from(!has_linked_oracle_test(finding)),
        no_missing_evidence: u8::from(finding.missing.is_empty()),
        negated_confidence: -(finding.confidence * 100.0) as i32,
        class: class_rank,
        declares: u8::from(python_declaration::is_python_declaration(finding)),
        change_kind: change_kind::change_kind_rank(finding),
        path: finding.probe.location.file.as_path(),
        line: finding.probe.location.line,
    }
}

/// Whether `finding` has a decision-set related test linked by more than a
/// shared name token or fixture-helper affinity. A `Low` relation confidence
/// (`weak_token_substring`, `fixture_owner_affinity`) is advisory only
/// (`RelationReason::WeakTokenSubstring`), so such a row does not lift a
/// finding over a higher-confidence one in the Start here order: on semver
/// `ce1fef1` a format-string literal linked to `test_digit_after_wildcard`
/// by a shared word led the new `self.0 == '\0'` predicate (#14734).
/// `Opaque` ranks below `Low`, so it does not count either; no producer
/// writes it today, but a stored artifact may carry it.
/// A row from an older artifact (no relation confidence) keeps counting.
fn has_linked_oracle_test(finding: &Finding) -> bool {
    finding.oracle_related_tests().any(|test| {
        !matches!(
            test.relation_confidence,
            Some(RelationConfidence::Low | RelationConfidence::Opaque)
        )
    })
}

/// A stable finding ranks by its repair route; a preview finding only by the
/// repair authority for its language (#4216 rc rehearsal): a Python finding
/// with a repair card outranks one without, so Start here does not pick a
/// card-less finding that no ripr command routes over one pilot and first-pr
/// do route. Other preview languages keep their class rank. Classification is
/// unchanged; only the selection order moves.
fn has_ranked_repair_route(finding: &Finding) -> bool {
    if !is_preview_limited(finding) {
        // #14266 item 2: rank by the route the screen can print. A
        // static-limited finding never prints a repair route
        // (`printed_repair_route`), so its advisory next step must not lift
        // it to the routed tier over a gap whose route does print.
        // #14919: an unreferenced owner ranks by class among the gaps,
        // behind every gap whose route prints. Since #15926 its route can
        // print too (when its seam passes the repair-packet flip). This tier
        // orders it only when `not_unexplained_no_path` did not already.
        return !is_static_limited(finding)
            && !finding.is_unreferenced_no_static_path()
            && has_repair_route(finding);
    }
    finding.language == Some(LanguageId::Python) && python_repair_card(finding).is_some()
}

fn has_repair_route(finding: &Finding) -> bool {
    finding.recommended_next_step.is_some()
        || finding
            .evidence
            .iter()
            .any(|line| line.starts_with("suggested_verify_command: "))
}

/// The one repair route the check screen prints for `finding`: the gap-bound
/// route first, otherwise the seam route, and never for a static-limited
/// finding (#8166 F3, #9103). The human renderer and the JSON
/// `finding_routes` projection both decide through this, so a route the CLI
/// declines to print is never offered as actionable in JSON.
enum PrintedRepairRoute<'a> {
    Gap(&'a GapRepairRoute),
    Seam(&'a RepairRoute),
}

fn printed_repair_route<'a>(
    navigation: &'a FindingNavigation,
    finding: &Finding,
) -> Option<PrintedRepairRoute<'a>> {
    if is_static_limited(finding) {
        return None;
    }
    if let Some(route) = navigation.gap_repair_route_for(&finding.id) {
        return Some(PrintedRepairRoute::Gap(route));
    }
    navigation
        .repair_route_for(&finding.id)
        .map(PrintedRepairRoute::Seam)
}

/// Machine projection of one finding's follow-up routes for
/// `check --format json` (#11976), built from the navigation's own commands
/// and the same gates the human screen applies. `explain_command` is always
/// present. `stub_command` appears for any carried finding whose resolved
/// decision is a stub start. An ambiguous decision stays unresolved even
/// when its human advice names one changed comparison (#22054).
/// `repair` appears only where the screen would print a repair route.
/// A route held by uncommitted files names its blocker and carries no
/// runnable `command`. An absent key means no route was selected. The whole
/// member is withheld for a candidate-tree subject (see
/// `FindingNavigation::finding_routes_withheld`).
pub(crate) fn finding_routes_json(
    navigation: &FindingNavigation,
    finding: &Finding,
) -> serde_json::Value {
    let mut routes = serde_json::Map::new();
    routes.insert("finding_id".to_string(), finding.id.clone().into());
    routes.insert(
        "explain_command".to_string(),
        navigation.explain_command(&finding.id).into(),
    );
    if offers_test_stub(finding) {
        match navigation.stub_route_for(&finding.id) {
            Some(StubRouteDecision::Stub {
                file,
                line,
                kind,
                was,
                ..
            }) => {
                routes.insert(
                    "stub_command".to_string(),
                    navigation
                        .stub_command(file, *line, kind, was.as_deref())
                        .into(),
                );
            }
            Some(StubRouteDecision::SeamStub { seam_id, was }) => {
                routes.insert(
                    "stub_command".to_string(),
                    navigation.stub_seam_command(seam_id, was.as_deref()).into(),
                );
            }
            _ => {}
        }
    }
    let mut repair = serde_json::Map::new();
    match printed_repair_route(navigation, finding) {
        Some(PrintedRepairRoute::Gap(route)) => {
            repair.insert("canonical_gap_id".to_string(), route.gap_id.clone().into());
            if route.uncommitted_files.is_empty() {
                repair.insert("status".to_string(), "ready".into());
                repair.insert(
                    "command".to_string(),
                    navigation.gap_repair_command(route).into(),
                );
            } else {
                repair.insert("status".to_string(), "blocked_uncommitted".into());
                repair.insert(
                    "uncommitted_files".to_string(),
                    route.uncommitted_files.clone().into(),
                );
            }
        }
        Some(PrintedRepairRoute::Seam(route)) => {
            repair.insert("seam_id".to_string(), route.seam_id.clone().into());
            if route.uncommitted_target.is_none() && route.uncommitted_files.is_empty() {
                repair.insert("status".to_string(), "ready".into());
                repair.insert(
                    "command".to_string(),
                    navigation.repair_command(&route.seam_id).into(),
                );
            } else {
                repair.insert("status".to_string(), "blocked_uncommitted".into());
                if let Some(file) = &route.uncommitted_target {
                    repair.insert("uncommitted_file".to_string(), file.clone().into());
                }
                // #13636: the dirty production premise the start refuses.
                if !route.uncommitted_files.is_empty() {
                    repair.insert(
                        "uncommitted_files".to_string(),
                        route.uncommitted_files.clone().into(),
                    );
                }
            }
        }
        None => {}
    }
    if !repair.is_empty() {
        routes.insert("repair".to_string(), repair.into());
    }
    routes.into()
}

pub(super) fn is_static_limited(finding: &Finding) -> bool {
    // #14919: a changed owner nothing in the workspace names (RIPR-SPEC-0219)
    // is a test-side gap on every check surface, not a static limit; the
    // domain predicate is the one authority, shared with the agent format.
    if finding.is_unreferenced_no_static_path() {
        return false;
    }
    // The producer's named limitation remains authoritative even when its
    // conservative class is reachable_unrevealed or weakly_exposed.
    finding.static_limit_kind.is_some()
        || matches!(
            finding.class,
            ExposureClass::NoStaticPath
                | ExposureClass::InfectionUnknown
                | ExposureClass::PropagationUnknown
                | ExposureClass::StaticUnknown
        )
}

/// A reach-only static limitation that still leaves a confirmed test-side
/// weakness open (#11825).
///
/// `rust_transitive_reach_unresolved` says ripr cannot trace the call chain
/// from a test to the changed owner. It says nothing about a related test whose
/// own oracle is too weak to tell the old value from the new (`weak` or
/// `smoke` strength, for example a smoke `is_ok()`).
/// Such a finding is not a confirmed gap (reach is unresolved, so it stays out
/// of `gaps=` and out of repair routing), but it is not "nothing is fixable
/// from the test side" either. Terminal `stop=` projections must not claim it
/// is. Other limitation kinds, and limits with no weak-assertion row, are
/// unaffected.
pub(super) fn limit_leaves_weak_assertion_open(finding: &Finding) -> bool {
    finding.is_candidate_actionable()
        && !is_preview_limited(finding)
        && matches!(
            finding.class,
            ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
        )
        && finding.static_limit_kind == Some(StaticLimitKind::RustTransitiveReachUnresolved)
        && weak_assertion_row(finding).is_some()
}

/// The first contributing related-test row with a weak or smoke oracle.
/// Behind a Rust transitive-reach limit, require a relation that ties the
/// row to the changed function. A file, a name or a call to the seam's
/// callee alone cannot support the open advisory (#12058).
///
/// Among the bound weak rows, the first of the best shared
/// [`crate::domain::RelatedTest::observation_tier`] is named (#14483), so a
/// listed-first row with no call path never names the test to open while a
/// weak row that reaches the change is listed.
pub(super) fn weak_assertion_row(finding: &Finding) -> Option<&crate::domain::RelatedTest> {
    let requires_owner_binding =
        finding.static_limit_kind == Some(StaticLimitKind::RustTransitiveReachUnresolved);
    let bound_weak = finding.related_tests.iter().filter(|test| {
        let bound = if requires_owner_binding {
            test.relation_reason
                .is_some_and(|reason| reason.establishes_reach(true))
        } else {
            !test
                .relation_reason
                .is_some_and(crate::domain::RelationReason::is_proximity_only)
        };
        test.is_contributing()
            && bound
            && matches!(
                test.oracle_strength,
                crate::domain::OracleStrength::Weak | crate::domain::OracleStrength::Smoke
            )
    });
    // `min_by_key` keeps the first of equal keys.
    bound_weak.min_by_key(|test| std::cmp::Reverse(test.observation_tier()))
}

pub(super) fn is_preview_limited(finding: &Finding) -> bool {
    finding
        .language_status
        .is_some_and(|status| status.as_str() == "preview")
}

/// #14308 item 3: reasons at most this long print on every row, because
/// `same as above` would save little and the row reads better whole.
const HIDDEN_REASON_REPEAT_MIN_BYTES: usize = 40;

/// Append a hidden-finding block, annotating its first line with a repeat
/// count when identical consecutive rows were collapsed. A reason longer than
/// [`HIDDEN_REASON_REPEAT_MIN_BYTES`] that the row printed just above already
/// stated prints as `same as above`; the row keeps its own test note.
fn push_hidden_row(
    out: &mut String,
    row: &str,
    count: usize,
    tail: &HiddenTail,
    last_reason: &mut Option<String>,
) {
    let reason = tail.reason.as_str();
    let stated = format!("; {tail}\n");
    let shown = if reason.len() > HIDDEN_REASON_REPEAT_MIN_BYTES
        && last_reason.as_deref() == Some(reason)
        && row.contains(&stated)
    {
        let repeated = format!("; reason: same as above{}\n", tail.note);
        row.replacen(&stated, &repeated, 1)
    } else {
        row.to_string()
    };
    *last_reason = Some(reason.to_string());
    let row = shown.as_str();
    if count <= 1 {
        out.push_str(row);
        return;
    }
    match row.split_once('\n') {
        Some((first, rest)) => out.push_str(&format!("{first} (x{count})\n{rest}")),
        None => out.push_str(&format!("{row} (x{count})")),
    }
}

#[cfg(test)]
mod tests;
