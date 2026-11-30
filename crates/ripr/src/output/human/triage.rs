use crate::agent::loop_commands::shell_arg;
use crate::analysis::test_stub::TestStubRefusal;
use crate::analysis::{SourceRoleContext, classify_with, seeds_diff_probes};
use crate::app::RepairRouteRefusal;
use crate::app::test_stub::StubRouteDecision;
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
use crate::output::path::display_path;
use crate::output::preview_actionability::{
    preview_actionability_for, repo_scope_no_repair_reason,
};
use crate::output::python_repair_card::python_repair_card;
use crate::output::typescript_packet_projection::typescript_gap_record_for;
use std::collections::BTreeSet;

mod removal_action;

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

/// The plain `State:` words for a top gap whose reach the evidence does not
/// establish (#15336).
const UNCONFIRMED_REACH_TOP_GAP_LABEL: &str = "a possible test gap (test reach not confirmed)";

pub(crate) fn select_human_triage<'a>(
    output: &'a CheckOutput,
    config: &RiprConfig,
) -> HumanTriage<'a> {
    let role_context = triage_role_context(config);
    // #13819: owner opt-outs leave triage exactly like policy suppression.
    let suppressed_ids: BTreeSet<&str> = output.withheld_finding_ids();
    // #9346 (same-owner): decisive production verdicts. An unknown
    // production probe is shadowed only by a decisive verdict that covers
    // the same changed behavior, or when the unknown carries no distinct
    // changed behavior of its own (see `decisive_shadows_unknown`);
    // a lone production unknown, or one describing a distinct edit on a
    // different owner or changed line, is not.
    let decisive_findings: Vec<&Finding> = output
        .findings
        .iter()
        .filter(|finding| !suppressed_ids.contains(finding.id.as_str()))
        .filter(|finding| finding.is_candidate_actionable())
        .filter(|finding| {
            matches!(
                finding.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            )
        })
        .filter(|finding| file_role_rank(finding, &output.root, &role_context) == 0)
        .collect();
    let mut selected = None;
    let mut considered: Vec<&'a Finding> = Vec::new();
    let mut visible_findings: usize = 0;
    for finding in &output.findings {
        if suppressed_ids.contains(finding.id.as_str()) {
            continue;
        }
        considered.push(finding);
        // Candidate-actionable eligibility (#3281): "Start here" names a
        // current candidate-side obligation. Base-side evidence and
        // unresolved subjects remain counted findings (the hidden-count
        // denominator below keeps them) but never become the top gap.
        if !finding.is_candidate_actionable() {
            continue;
        }
        visible_findings += 1;
        if selected.is_none_or(|current| {
            triage_rank(finding, &output.root, &role_context, &decisive_findings)
                < triage_rank(current, &output.root, &role_context, &decisive_findings)
        }) {
            selected = Some(finding);
        }
    }
    let state = selected.map_or_else(
        || {
            if output.no_scope_provided {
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
            } else if is_static_limited(finding) {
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
/// source left out of the diff, a withheld finding, or one finding of any
/// other class keeps the narrower "no gap selected" wording, so the all-clear
/// sentence is never printed over something it does not cover.
fn every_finding_reads_noticed(output: &CheckOutput) -> bool {
    output.verification().is_complete()
        && !output.findings.is_empty()
        && output.withheld_finding_ids().is_empty()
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

/// True when a rendered finding digest carries a `Next step` line (either
/// prefix form the digest uses).
fn digest_prints_next_step(digest: &str) -> bool {
    digest
        .lines()
        .any(|line| line.starts_with("  Next step: ") || line.starts_with("  Next step — "))
}

/// The `Safe next action` line for a selected test gap (#14173). The digest
/// below already states the concrete instruction as `Next step`, so the line
/// points there instead of repeating the State line in internal words. When
/// the digest prints no `Next step`, it names the digest lines a reader can
/// act from (the `Why` reason and the related test). The static advisory boundary stays on both.
fn top_gap_safe_action_line(digest_has_next_step: bool) -> &'static str {
    if digest_has_next_step {
        "  Safe next action: follow the Next step below; this is static advisory evidence only\n"
    } else {
        "  Safe next action: look at the reason and related test below before changing a test; this is static advisory evidence only\n"
    }
}

pub(crate) fn render_human_triage(
    out: &mut String,
    triage: &HumanTriage<'_>,
    output: &CheckOutput,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) {
    out.push_str("Start here:\n");
    // #8165: the default (bounded) human render speaks plain language only;
    // the `HumanTriageState` schema token stays in machine surfaces.
    // The canonical decision (#6304) selects the line family, so the decision
    // has one authority.
    let check_case = check_case_or_fallback(triage, output, drill_in, provenance);
    let all_noticed = reads_all_clear_for_case(check_case, output);
    out.push_str(&format!(
        "  State: {}\n",
        if all_noticed {
            "no test gap found"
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
        } else {
            triage.state.plain_label()
        }
    ));
    // #10709: the one recommended route is stated only when the Safe next
    // action line and the `Next` block can both name it, so they cannot
    // disagree about which command is recommended.
    let recommend_start = check_case == NextActionCheckCase::PreviewAdvisory
        && recommends_gap_repair_start(triage.selected, drill_in);
    // #14173: the digest is rendered once, before the action line, so that
    // line can point at the `Next step` only when the digest prints one.
    let digest = triage
        .selected
        .map(|finding| render_finding_digest_with_config(finding, config, &output.root));
    match check_case {
        NextActionCheckCase::TopGap => out.push_str(top_gap_safe_action_line(
            digest.as_deref().is_some_and(digest_prints_next_step),
        )),
        NextActionCheckCase::CandidateFilterHidAll => {
            // #4320: findings exist but the #3281 candidate filter hid
            // every one — the run is not a policy suppression. Claiming
            // suppression contradicts the suppression block (which listed
            // nothing) and misleads the reader about what happened to the
            // findings. #4320 review: the framing must also keep the
            // currentness distinction — `unresolved_subject` is the
            // explicit unknown, not base-side evidence.
            out.push_str(&no_selection_safe_action_line(&triage.omitted));
            // #15617: a removal-only run also lists what was removed.
            if let Some(rows) = removal_action::removal_only_rows(&output.root, &triage.omitted) {
                out.push_str(&rows);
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
            out.push_str(if plain_no_path {
                "  Safe next action: look at the reason below and the existing tests before adding a test\n"
            } else {
                "  Safe next action: look at the reason below before adding a test\n"
            });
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
                    out.push_str(
                        "  Safe next action: preview-language evidence is advisory; the repair packet is blocked by the named static limitation, not by missing fields; resolve the limitation and rerun preview evidence before acting\n",
                    );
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
                            out.push_str(&format!(
                                "  Safe next action: preview-language evidence is advisory; no repair packet is emitted because of the named static limitation: {why}; `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it; check by hand whether a test observes this change, then rerun `ripr check`\n"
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
            if let Some(base) = output.base.as_deref()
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
                        "  Safe next action: HEAD is already contained in `{base}` (it has no commit that `{base}` lacks), so there is no diff; switch to the branch that has your change, or to check the last commit run `ripr check --base HEAD~1`\n"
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
                        "  Safe next action: you are on `{base}`, which is the comparison base, so there is no diff; to check the last commit run `ripr check --base HEAD~1` (or edit a tracked source file, or switch to a feature branch)\n"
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
    if let (Some(finding), Some(digest)) = (triage.selected, digest) {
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
            // The test route is mentioned beside a held repair start only
            // when a runnable stub is actually rendered below.
            let stub_rendered = stub_eligible
                && matches!(
                    navigation.stub_route_for(&finding.id),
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
                        let advisory = refusal.advisory(&navigation.repair_command(&finding.id));
                        out.push_str(&format!("  {advisory}\n"));
                    }
                }
            }
            // #5355: a Rust gap gets the one-step route to a runnable test.
            // A gap withheld because ripr could not read the related
            // assertions (RIPR-SPEC-0240) claims no missing test, so it gets
            // no test-writing route either, and neither does a weak finding
            // whose reach witness ripr could not trace (#7071).
            if stub_eligible {
                // #5471: only when the check pipeline ran the stub's own
                // resolver for this finding and it produced a stub; a refusal
                // prints its reason, and no decision prints nothing.
                match navigation.stub_route_for(&finding.id) {
                    Some(StubRouteDecision::Stub { file, line, kind }) => {
                        let command = navigation.stub_command(file, *line, kind);
                        out.push_str("Write a test for it:\n");
                        out.push_str(&format!("  {command}\n"));
                        super::push_powershell_variant(out, "  ", &command);
                    }
                    Some(StubRouteDecision::SeamStub { seam_id }) => {
                        let command = navigation.stub_seam_command(seam_id);
                        out.push_str("Write a test for it:\n");
                        out.push_str(&format!("  {command}\n"));
                        super::push_powershell_variant(out, "  ", &command);
                    }
                    Some(StubRouteDecision::Ambiguous { reason, seam_ids }) => {
                        push_ambiguous_stub_choices(
                            out,
                            navigation,
                            &finding.id,
                            reason,
                            seam_ids,
                            "",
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
        out.push_str("\nMore:\n");
    } else {
        out.push_str("\nHidden:\n");
        if triage.selected.is_none() {
            out.push_str(&no_selection_hidden_line(&triage.omitted));
        } else {
            out.push_str(&selected_hidden_line(&triage.omitted));
        }
        let listed = hidden_window(&triage.omitted);
        // #7643: when the omitted set mixes currentness categories, the
        // count line's clauses cannot be connected to individual bullets;
        // append each finding's category so the reader can tell an
        // outranked candidate from base-side evidence without a rerun.
        // Single-category sets keep the legacy bullet: the count line
        // already names the one category that applies.
        let label_currentness = {
            let mut categories = std::collections::BTreeSet::new();
            for finding in &triage.omitted {
                categories.insert(hidden_bullet_currentness(finding));
            }
            categories.len() > 1
        };
        let mut stub_template: Option<String> = None;
        // Identical consecutive rows (same location, class, kind and reason)
        // collapse to one row with a repeat count so a diff with many
        // equivalent base-side findings stays scannable.
        let mut previous: Option<(String, usize, String)> = None;
        // #14308 item 3: a long reason the row above already printed is
        // written once; later rows say `same as above`.
        let mut last_reason: Option<String> = None;
        for row_members in hidden_rows(&triage.omitted) {
            // #14299: one row stands for every omitted finding that shares
            // file, owner, class, currentness and reason. Members that also
            // share line and kind keep the legacy row and its repeat count.
            let members: Vec<&Finding> = row_members
                .iter()
                .filter_map(|index| triage.omitted.get(*index).copied())
                .collect();
            let Some(finding) = members.first().copied() else {
                continue;
            };
            let reason = hidden_finding_reason(finding);
            if let Some(row) = grouped_hidden_row(&output.root, &members, label_currentness) {
                if let Some((prev, count, prev_reason)) = previous.take() {
                    push_hidden_row(out, &prev, count, &prev_reason, &mut last_reason);
                }
                push_hidden_row(out, &row, 1, &reason, &mut last_reason);
                continue;
            }
            let repeat = members.len();
            let currentness = if label_currentness {
                format!(", {}", hidden_bullet_currentness(finding))
            } else {
                String::new()
            };
            let mut row = String::new();
            row.push_str(&format!(
                "    - {}:{} ({}{}); kind: {}; reason: {}\n",
                crate::output::path::human_location_text(
                    &output.root,
                    &finding.probe.location.file
                ),
                finding.probe.location.line,
                finding.class.plain_label_with_stage(),
                currentness,
                super::evidence_lines::plain_probe_family(&finding.probe.family),
                reason
            ));
            if offers_test_stub(finding)
                && let Some(FindingDrillIn::Commands(navigation)) = drill_in
            {
                match navigation.stub_route_for(&finding.id) {
                    Some(StubRouteDecision::Ambiguous { reason, seam_ids }) => {
                        push_ambiguous_stub_choices(
                            &mut row,
                            navigation,
                            &finding.id,
                            reason,
                            seam_ids,
                            "      ",
                        );
                    }
                    Some(StubRouteDecision::SeamStub { seam_id }) => {
                        // One command template below serves every listed row;
                        // only the row's id repeats here.
                        row.push_str(&format!("      Test id: {seam_id}\n"));
                        stub_template = Some(navigation.stub_seam_command("TEST_ID"));
                    }
                    _ => {}
                }
            }
            match previous.as_mut() {
                Some((prev, count, _)) if *prev == row => *count += repeat,
                _ => {
                    if let Some((prev, count, prev_reason)) = previous.take() {
                        push_hidden_row(out, &prev, count, &prev_reason, &mut last_reason);
                    }
                    previous = Some((row, repeat, reason));
                }
            }
        }
        if let Some((prev, count, prev_reason)) = previous.take() {
            push_hidden_row(out, &prev, count, &prev_reason, &mut last_reason);
        }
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
            if listed.iter().any(|finding| finding.class == *class) {
                listed_classes.push(class);
            }
        }
        if !listed_classes.is_empty() {
            out.push_str("  Hidden classes:\n");
            for class in listed_classes {
                out.push_str(&format!(
                    "    {} = {}\n",
                    class.plain_label_with_stage(),
                    class.plain_gloss()
                ));
            }
        }
        let remaining = triage.omitted.len() - listed.len();
        if remaining > 0 {
            // The window above holds the highest-priority omitted findings,
            // so the remainder names its own class mix: the reader can see
            // whether anything beyond the window is still a gap.
            out.push_str(&format!(
                "    - … and {remaining} more omitted finding(s): {}; every identity is in --format json with RIPR_CHECK_FINDINGS_BYTES=0.\n",
                unlisted_class_mix(&triage.omitted)
            ));
        }
    }
    out.push_str("  Full evidence: rerun with --format human-full\n");
    out.push_str("  Machine data: rerun with --format json\n\n");
}

/// #4320: the `Hidden:` list names omitted findings so the reader can confirm
/// coverage without a rerun, but the default surface stays bounded: beyond
/// this many rows the list discloses the remainder instead of printing every
/// identity. A row may stand for several findings (#14299).
const HIDDEN_FINDINGS_LISTED: usize = 20;

/// The omitted findings the `Hidden:` list's rows stand for, in report order.
/// See [`hidden_rows`] for grouping and the row window (#14233, #14299).
fn hidden_window<'a>(omitted: &[&'a Finding]) -> Vec<&'a Finding> {
    hidden_window_indices(omitted)
        .into_iter()
        .filter_map(|index| omitted.get(index).copied())
        .collect()
}

/// Positions in `omitted` of the findings the listed rows stand for, ascending.
fn hidden_window_indices(omitted: &[&Finding]) -> Vec<usize> {
    let mut kept: Vec<usize> = hidden_rows(omitted).into_iter().flatten().collect();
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
fn hidden_rows(omitted: &[&Finding]) -> Vec<Vec<usize>> {
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut row_of_key: std::collections::BTreeMap<HiddenRowKey, usize> =
        std::collections::BTreeMap::new();
    for (index, finding) in omitted.iter().enumerate() {
        // An owner-less finding has no function to group by: unrelated
        // probes across a file would read as one contiguous region.
        if offers_test_stub(finding) || finding.probe.owner.is_none() {
            rows.push(vec![index]);
            continue;
        }
        let key = hidden_row_key(finding);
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
/// currentness label and the reason text the row prints.
type HiddenRowKey = (
    std::path::PathBuf,
    Option<String>,
    &'static str,
    &'static str,
    String,
);

fn hidden_row_key(finding: &Finding) -> HiddenRowKey {
    (
        finding.probe.location.file.clone(),
        finding.probe.owner.as_ref().map(|owner| owner.0.clone()),
        finding.class.as_str(),
        hidden_bullet_currentness(finding),
        hidden_finding_reason(finding),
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
    let lines = grouped_line_text(members.iter().map(|f| f.probe.location.line));
    let currentness = if label_currentness {
        format!(", {}", hidden_bullet_currentness(first))
    } else {
        String::new()
    };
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
        "    - {}:{} ({}{}); {} changed behaviors{}; {}: {}; reason: {}\n",
        crate::output::path::human_location_text(root, &first.probe.location.file),
        lines,
        first.class.plain_label_with_stage(),
        currentness,
        members.len(),
        owner,
        label,
        kinds.join(", "),
        hidden_finding_reason(first)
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
    if runs.len() <= GROUPED_LINE_RUNS_LISTED {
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
fn unlisted_class_mix(omitted: &[&Finding]) -> String {
    let mut is_listed = vec![false; omitted.len()];
    for index in hidden_window_indices(omitted) {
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

/// Share display eligibility across the selected row and hidden routing.
fn offers_test_stub(finding: &Finding) -> bool {
    finding.is_candidate_actionable()
        && finding.class != ExposureClass::Exposed
        && finding.static_limit_kind != Some(StaticLimitKind::RustAssertionContextUnresolved)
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
    let shape = match finding.probe.family {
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
    if no_route {
        format!(
            "Write this test by hand: {shape}. ripr has no repair route for this kind of change yet, so there is no command to run; add the test, then rerun `ripr check`.\n"
        )
    } else {
        // The repair advisory above names its own next step; do not claim
        // that no route exists beside it.
        format!("Write this test by hand: {shape}; then rerun `ripr check`.\n")
    }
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
/// `LookupBudgetSpent`,
/// `GapRouteUnavailable`, `SeamRouteUnavailable`, `PathCommitUnsafe`, `ConfigUnreadable`, and `NoBindingSeam` with seams
/// in the file, which points at `ripr pilot`) must not sit beside "ripr has no
/// repair route".
fn names_no_route(navigation: &crate::app::FindingNavigation) -> bool {
    !matches!(
        navigation.repair_route_refusal(),
        Some(
            RepairRouteRefusal::SeveralBindingSeams
                | RepairRouteRefusal::SeveralSpotsOnChangedLine { .. }
                | RepairRouteRefusal::Ineligible { .. }
                | RepairRouteRefusal::SeamLimit
                | RepairRouteRefusal::ClassificationFailed
                | RepairRouteRefusal::LookupBudgetSpent
                | RepairRouteRefusal::GapRouteUnavailable { .. }
                | RepairRouteRefusal::SeamRouteUnavailable { .. }
                | RepairRouteRefusal::PathCommitUnsafe(_)
                | RepairRouteRefusal::ConfigUnreadable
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
    seam_ids: &[String],
    indent: &str,
) {
    out.push_str(&format!(
        "{indent}Choose a test-stub spot for {finding_id}: {}\n",
        plain_stub_reason(reason)
    ));
    let child = format!("{indent}  ");
    out.push_str(&format!("{child}Each command below produces a stub, but ripr could not tell which spot your change touches.\n"));
    out.push_str(&format!(
        "{child}They do not establish a repair binding or close a static limitation.\n"
    ));
    for seam_id in seam_ids {
        let command = navigation.stub_seam_command(seam_id);
        out.push_str(&format!("{child}{command}\n"));
        super::push_powershell_variant(out, &child, &command);
    }
}

fn hidden_finding_reason(finding: &Finding) -> String {
    // The family-aware wording, so a hidden match-arm finding reads the same
    // limit text as its hover, MCP and full CLI explanation (#11821).
    let limit_reason = finding
        .static_limit_kind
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
    one_line(&super::evidence_lines::plain_default_missing_for(
        finding, reason,
    ))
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
        .then(|| last_commit_retry_command(output, None)),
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
}

/// The `ripr check` rerun for [`last_commit_retry_applies`], rooted like the
/// restart route, with ` --format <format>` appended when one is given.
pub(crate) fn last_commit_retry_command(output: &CheckOutput, format: Option<&str>) -> String {
    let mut command = format!(
        "ripr check --root {} --base HEAD~1",
        shell_arg(&crate::agent::loop_commands::root_display(
            &output.root.display().to_string()
        ))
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

/// #7643: the per-bullet currentness label, mirroring the categories the
/// count line names: base-deleted or moved evidence is base-side, an
/// unresolved subject is not established as either category, and the
/// remainder is a lower-priority candidate.
fn hidden_bullet_currentness(finding: &Finding) -> &'static str {
    match finding.source_currentness {
        crate::domain::SourceCurrentness::BaseDeleted
        | crate::domain::SourceCurrentness::MovedOrRenamed => "base-side",
        crate::domain::SourceCurrentness::UnresolvedSubject => "unresolved currentness",
        _ => "lower-priority candidate",
    }
}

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
fn no_selection_hidden_line(omitted: &[&Finding]) -> String {
    let suffix = omitted_identity_suffix(omitted);
    match no_selection_mix(omitted) {
        NoSelectionMix::AllBaseSide => format!(
            "  All {} finding(s) are base-side evidence, not candidate edit targets — rerun with --format human-full for the full evidence{}.\n",
            omitted.len(),
            suffix
        ),
        NoSelectionMix::AllUnresolved => format!(
            "  All {} finding(s) have unresolved subject currentness — not established base-side or candidate edit targets; rerun with --format human-full for the full evidence{}.\n",
            omitted.len(),
            suffix
        ),
        NoSelectionMix::Mixed {
            base_side,
            unresolved,
        } => format!(
            "  None of the {} finding(s) is a candidate edit target ({} base-side, {} unresolved currentness) — rerun with --format human-full for the full evidence{}.\n",
            omitted.len(),
            base_side,
            unresolved,
            suffix
        ),
    }
}

/// The safe-next-action line for a run where nothing was candidate-actionable.
fn no_selection_safe_action_line(omitted: &[&Finding]) -> String {
    if let Some(line) = removal_action::removal_only_safe_action_line(omitted) {
        return line;
    }
    match no_selection_mix(omitted) {
        NoSelectionMix::AllBaseSide => {
            "  Safe next action: all findings are base-side evidence, not candidate edit targets; rerun with --format human-full to inspect the full evidence before treating this run as actionable\n".to_string()
        }
        NoSelectionMix::AllUnresolved => {
            "  Safe next action: no finding is resolved to the candidate (subject currentness unresolved); rerun with --format human-full to inspect the full evidence before treating this run as actionable\n".to_string()
        }
        NoSelectionMix::Mixed { base_side, unresolved } => format!(
            "  Safe next action: no finding is a candidate edit target ({} base-side, {} unresolved currentness); rerun with --format human-full to inspect the full evidence before treating this run as actionable\n",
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
    let language = finding
        .language
        .map_or("preview-language", LanguageId::display_name);
    let manual_step = match finding.class {
        // A missing static path or unknown class is a visibility limit, not
        // proof that a test is absent or weak. Inspect existing observations
        // before prescribing a test edit; readiness remains unchanged.
        ExposureClass::NoStaticPath
        | ExposureClass::StaticUnknown
        | ExposureClass::InfectionUnknown
        | ExposureClass::PropagationUnknown => "check by hand whether a test observes this change",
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
    let reason = super::sections::name_finding_language(
        finding,
        one_line(&super::evidence_lines::plain_internal_wording(specific)),
    );
    format!(
        "  Safe next action: this {language} preview finding's repair packet is not ready ({reason}); `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it; {manual_step}, then rerun `ripr check`\n"
    )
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

fn typescript_named_limitation_why(finding: &Finding) -> Option<String> {
    finding
        .evidence
        .iter()
        .find_map(|line| line.strip_prefix("typescript_limitation_why: "))
        .map(str::to_string)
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
        if recommend_repair_start {
            // #10709: one recommended route, the by-hand edit named once.
            return format!(
                "  Safe next action: preview-language evidence is advisory. Recommended: {GAP_REPAIR_START_RECOMMENDATION}; alternative, by hand: apply the next step below to the suggested test and run its verify command before relying on it\n"
            );
        }
        return "  Safe next action: preview-language evidence is advisory; apply the next step below to the suggested test and run its verify command before relying on it\n".to_string();
    }
    if let Some(kind) = finding.static_limit_kind.as_ref() {
        return format!(
            "  Safe next action: static limitation `{}` keeps this Python preview finding from a repair card, so `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it; check by hand whether a test observes this change, then rerun `ripr check`\n",
            kind.as_str()
        );
    }
    let (reason, manual_step) = if finding.class == ExposureClass::NoStaticPath {
        (
            "no Python test reaches this code".to_string(),
            "add a test that calls it by hand",
        )
    } else if let Some(scope_reason) = repo_scope_no_repair_reason(finding) {
        // #5531: the typed repo scope, not placement, is why no card exists.
        (scope_reason, "add or strengthen a test by hand")
    } else if finding.activation.missing_discriminators.is_empty() {
        // #11103: the boundary decline already names the equality in the
        // Missing check but cannot bind one operand to a test input, so no
        // repair card exists. Name that operand instead of the generic line;
        // routing stays fail-closed (no gap id, no card).
        if let Some(predicate) = multi_comparison_predicate(&finding.missing) {
            // #13790: several comparisons in one predicate: name that reason
            // here; the per-boundary rows ride the `agent repair` refusal.
            // Routing stays closed.
            (predicate.reason(), "add or strengthen a test by hand")
        } else if let Some(operand) = unresolved_boundary_operand(&finding.missing) {
            (
                format!(
                    "static evidence cannot bind `{operand}` to a test input, so the boundary equality cannot become a repair target"
                ),
                "add or strengthen a test by hand",
            )
        } else if finding
            .missing
            .iter()
            .any(|line| line.contains("Some strong related calls have unresolved inputs"))
        {
            // #10990: a strong call with unresolved inputs keeps the boundary
            // finding weak and withholds the card; say so in plain words.
            (
                "static evidence cannot place every strong related test input, so the boundary equality cannot become a repair target".to_string(),
                "add or strengthen a test by hand",
            )
        } else {
            (
                "static evidence names no concrete missing check".to_string(),
                "add or strengthen a test by hand",
            )
        }
    } else {
        (
            "its test placement or related-test evidence is incomplete".to_string(),
            "add or strengthen a test by hand",
        )
    };
    format!(
        "  Safe next action: this Python preview finding has no repair card ({reason}), so `ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it; {manual_step}, then rerun `ripr check`\n"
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

/// Whether a decisive production verdict shadows an unknown probe:
/// same changed owner, and either the same changed behavior or an
/// unknown with no distinct change of its own to lose. Owner identity
/// alone never shadows — two independent edits in one function keep
/// the unknown's limitation headline.
fn decisive_shadows_unknown(decisive: &Finding, unknown: &Finding) -> bool {
    let (Some(decisive_owner), Some(unknown_owner)) =
        (triage_owner_key(decisive), triage_owner_key(unknown))
    else {
        return false;
    };
    decisive_owner == unknown_owner
        && (covers_same_changed_behavior(decisive, unknown) || has_no_distinct_change(unknown))
}

/// `repair_rank` for a non-preview static-limited finding: behind every
/// routed or unrouted gap (`reachable_unrevealed` 2, `weakly_exposed` 3) and
/// level with the unknown classes, ahead of `exposed`.
const STATIC_LIMITED_REPAIR_TIER: u8 = 5;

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
    /// 0 for a non-exposed finding with a printable repair route, the shared
    /// static-limited tier, or the class rank.
    repair: u8,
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
    path: &'a std::path::Path,
    line: usize,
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
    let repair_rank = if finding.class == ExposureClass::Exposed {
        class_rank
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
        repair: repair_rank,
        no_canonical_gap: u8::from(finding.canonical_gap.is_none()),
        no_linked_oracle_test: u8::from(!has_linked_oracle_test(finding)),
        no_missing_evidence: u8::from(finding.missing.is_empty()),
        negated_confidence: -(finding.confidence * 100.0) as i32,
        class: class_rank,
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
        // print too (when its seam passes the repair-packet flip); the rank
        // stays conservative so Start here does not move.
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
/// decision is a stub start (wider than the screen, which lists a stub only
/// for the top finding and `SeamStub` among hidden ones); it is the same
/// legitimate `ripr agent stub` command. `repair` appears only where the
/// screen would print a repair route;
/// a route held by uncommitted files names its blocker and carries no
/// runnable `command`. An absent key means no route was offered. The whole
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
            Some(StubRouteDecision::Stub { file, line, kind }) => {
                routes.insert(
                    "stub_command".to_string(),
                    navigation.stub_command(file, *line, kind).into(),
                );
            }
            Some(StubRouteDecision::SeamStub { seam_id }) => {
                routes.insert(
                    "stub_command".to_string(),
                    navigation.stub_seam_command(seam_id).into(),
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
/// stated prints as `same as above`.
fn push_hidden_row(
    out: &mut String,
    row: &str,
    count: usize,
    reason: &str,
    last_reason: &mut Option<String>,
) {
    let stated = format!("; reason: {reason}\n");
    let shown = if reason.len() > HIDDEN_REASON_REPEAT_MIN_BYTES
        && last_reason.as_deref() == Some(reason)
        && row.contains(&stated)
    {
        row.replacen(&stated, "; reason: same as above\n", 1)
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
mod tests {

    /// #14682: a grouped row names the lines its members are on. Gaps show,
    /// runs collapse, and beyond three runs the span carries a line count.
    #[test]
    fn grouped_line_text_names_runs_not_a_covering_range() {
        for (lines, expected) in [
            (vec![3, 5], "3, 5"),
            (vec![5, 3, 5], "3, 5"),
            (vec![10, 11, 12], "10-12"),
            (vec![7, 7], "7"),
            (vec![10, 11, 12, 15], "10-12, 15"),
            (vec![1, 3, 5], "1, 3, 5"),
            (vec![1, 3, 5, 7], "1-7 (4 distinct lines)"),
            (
                vec![1078, 1079, 1100, 1200, 1241],
                "1078-1241 (5 distinct lines)",
            ),
        ] {
            assert_eq!(
                grouped_line_text(lines.clone().into_iter()),
                expected,
                "{lines:?}"
            );
        }
    }

    #[test]
    fn hidden_finding_reason_words_a_match_arm_limit_like_hover_and_mcp() -> Result<(), String> {
        // #11821: `describe()` and `describe_for_family()` differ only for this
        // kind on a match arm; the hidden-finding line must use the family form.
        let mut finding = crate::mcp::gaps::test_finding()?;
        finding.probe.family = crate::domain::ProbeFamily::MatchArm;
        finding.static_limit_kind =
            Some(crate::domain::StaticLimitKind::RustAssertionContextUnresolved);
        let reason = hidden_finding_reason(&finding);
        assert!(
            reason.contains("`assert!`") && !reason.contains("`assert_eq!`"),
            "a hidden match-arm limit must read the family wording: {reason}"
        );
        finding.probe.family = crate::domain::ProbeFamily::Predicate;
        let other = hidden_finding_reason(&finding);
        assert!(
            other.contains("`assert_eq!`"),
            "a non-match-arm limit keeps the standard wording: {other}"
        );
        Ok(())
    }
    use super::*;
    use crate::app::Mode;
    use crate::domain::{
        ActivationEvidence, Confidence, DeltaKind, FindingCanonicalGap, LanguageStatus,
        NextActionClass, Probe, ProbeFamily, ProbeId, RevealEvidence, RiprEvidence,
        SourceCurrentness, SourceLocation, StageEvidence, StageState, Summary, SymbolId,
    };
    use std::path::PathBuf;

    pub(super) fn test_finding(id: &str) -> Finding {
        Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: id.to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId(id.to_string()),
                location: SourceLocation::new("src/lib.rs", 1, 1),
                owner: None,
                family: ProbeFamily::StaticUnknown,
                delta: DeltaKind::Unknown,
                before: None,
                after: None,
                expression: "unknown syntax".to_string(),
                expected_sinks: vec![],
                required_oracles: vec![],
            },
            class: ExposureClass::StaticUnknown,
            ripr: RiprEvidence {
                reach: StageEvidence::new(StageState::Unknown, Confidence::Low, "reach"),
                infect: StageEvidence::new(StageState::Unknown, Confidence::Low, "infect"),
                propagate: StageEvidence::new(StageState::Unknown, Confidence::Low, "propagate"),
                reveal: RevealEvidence {
                    observe: StageEvidence::new(StageState::Unknown, Confidence::Low, "observe"),
                    discriminate: StageEvidence::new(
                        StageState::Unknown,
                        Confidence::Low,
                        "discriminate",
                    ),
                },
            },
            confidence: 0.2,
            evidence: vec![],
            missing: vec![],
            flow_sinks: vec![],
            activation: ActivationEvidence::default(),
            stop_reasons: vec![],
            related_tests_matched_total: None,
            related_tests: vec![],
            recommended_next_step: None,
            language: None,
            language_status: None,
            owner_kind: None,
            static_limit_kind: None,
            changed_sink: None,
            observed_sink: None,
            oracle_alignment: None,
            alignment_reason: None,
            source_currentness: SourceCurrentness::CandidateCurrent,
            base_line: None,
        }
    }

    fn test_output(findings: Vec<Finding>) -> CheckOutput {
        CheckOutput {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            schema_version: "0.1".to_string(),
            tool: "ripr".to_string(),
            mode: Mode::Draft,
            root: PathBuf::from("repo"),
            base: Some("HEAD~1".to_string()),
            summary: Summary::default(),
            findings,
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            no_scope_provided: false,
            unanalyzed_working_tree: false,
            untracked_working_tree_source_paths: Vec::new(),
            ignored_working_tree_source_paths: Vec::new(),
            unlinked_python_tests: None,
            owner_opt_outs: Vec::new(),
            suppression: None,
            analysis_outcome: None,
            partial_scope: None,
            file_fact_cache: None,

            analyzed_revisions: None,
        }
    }

    #[test]
    fn agent_next_line_is_withheld_for_a_candidate_tree_subject() {
        let output = test_output(Vec::new());
        let live = FindingDrillIn::Commands(crate::app::FindingNavigation::legacy());
        let line = super::super::agent::explain_next_line("finding:top", &output, Some(&live));
        assert!(
            line.as_deref()
                .is_some_and(|line| line.starts_with("next=ripr explain")),
            "control: a live subject names the explain route: {line:?}"
        );
        let withheld = FindingDrillIn::Commands(
            crate::app::FindingNavigation::legacy().with_finding_routes_withheld(),
        );
        assert_eq!(
            super::super::agent::explain_next_line("finding:top", &output, Some(&withheld)),
            None,
            "a candidate-tree subject cannot be replayed by explain"
        );
    }

    #[test]
    fn limited_journey_hidden_rows_name_kind_and_reason() {
        let top = super::super::tests::sample_finding();
        let mut hidden = test_finding("finding:hidden");
        hidden.probe.family = ProbeFamily::Predicate;
        hidden.probe.location = SourceLocation::new("src/lib.rs", 42, 1);
        hidden.class = ExposureClass::InfectionUnknown;
        hidden.missing = vec!["No detected boundary input for the changed predicate".to_string()];
        let mut output = test_output(vec![top, hidden]);
        output.summary.probes = 2;
        output.summary.findings = 2;
        output.summary.weakly_exposed = 1;
        output.summary.infection_unknown = 1;
        let rendered = super::super::render(&output);
        let row = rendered
            .lines()
            .find(|line| line.contains("    - src/lib.rs:42"));
        assert!(
            row.is_some_and(|line| line.contains("kind: predicate")
                && line.contains("reason: No detected boundary input")),
            "{rendered}"
        );
    }

    #[test]
    fn limited_journey_hidden_unique_route_is_not_rendered() {
        use crate::app::test_stub::{StubRoute, StubRouteDecision};
        let top = super::super::tests::sample_finding();
        let mut hidden = test_finding("finding:hidden-unique");
        hidden.class = ExposureClass::WeaklyExposed;
        hidden.probe.family = ProbeFamily::Predicate;
        hidden.probe.location.line = 42;
        hidden.recommended_next_step = Some("inspect the boundary".to_string());
        assert!(offers_test_stub(&hidden), "eligible hidden subject");
        let output = test_output(vec![top.clone(), hidden.clone()]);
        let triage = HumanTriage {
            state: HumanTriageState::TopGap,
            selected: Some(&top),
            omitted: vec![&hidden],
        };
        let render = |decision| {
            let navigation =
                crate::app::FindingNavigation::legacy().with_stub_routes(vec![StubRoute {
                    finding_id: hidden.id.clone(),
                    decision,
                }]);
            let drill_in = FindingDrillIn::Commands(navigation);
            let mut text = String::new();
            render_human_triage(
                &mut text,
                &triage,
                &output,
                &RiprConfig::default(),
                Some(&drill_in),
                CheckDiffProvenance::CommittedHistory,
            );
            text
        };
        let unique = render(StubRouteDecision::Stub {
            file: "src/lib.rs".to_string(),
            line: 42,
            kind: "predicate",
        });
        let hidden_block = unique
            .split_once("Hidden:")
            .map(|(_, block)| block)
            .unwrap_or_default();
        assert!(hidden_block.contains("src/lib.rs:42"));
        assert!(!hidden_block.contains("ripr agent stub"), "{unique}");
        let ambiguous = render(StubRouteDecision::Ambiguous {
            reason: "choose the intended predicate".to_string(),
            seam_ids: vec![
                "0123456789abcdef".to_string(),
                "fedcba9876543210".to_string(),
            ],
        });
        assert!(ambiguous.contains("Choose a test-stub spot for finding:hidden-unique:"));
        assert!(ambiguous.contains("--seam-id 0123456789abcdef"));
        assert!(ambiguous.contains("--seam-id fedcba9876543210"));
        assert!(ambiguous.contains("Each command below produces a stub"));
        assert!(!ambiguous.contains("may refuse"));
        // The shared stub reason keeps `seam`; only this render swaps the noun.
        assert_eq!(
            plain_stub_reason(
                "a.rs:3 holds more than one predicate_boundary seam, so --at cannot pick one"
            ),
            "a.rs:3 holds more than one predicate_boundary spot, so --at cannot pick one"
        );
    }

    /// #10710 review: the hand-written step must not ask for something the
    /// refusal says is impossible.
    #[test]
    fn hand_written_step_respects_the_stub_refusal() {
        let mut finding = test_finding("hand-written");
        finding.probe.family = ProbeFamily::FieldConstruction;
        let not_returned =
            hand_written_test_step(&finding, TestStubRefusal::FieldNotReturned.reason(), true);
        assert!(
            not_returned.contains("match the wrapper") && not_returned.contains("`Err`"),
            "{not_returned}"
        );
        assert!(!not_returned.contains("changed field on what it returns"));
        // #11398: a field write in a method names the receiver, not a wrapper.
        let written = hand_written_test_step(
            &finding,
            TestStubRefusal::FieldWrittenInMethod.reason(),
            true,
        );
        assert!(
            written.contains("the value you called it on")
                && !written.contains("`Err`")
                && !written.contains("by value"),
            "{written}"
        );
        // #12061: a by-value receiver writes a moved copy, so the step reads
        // the call's result and never promises the called-on binding.
        let by_value = hand_written_test_step(
            &finding,
            TestStubRefusal::FieldWrittenByValue.reason(),
            true,
        );
        assert!(
            by_value.contains("on the value the call returns")
                && by_value.contains("moved copy")
                && !by_value.contains("the value you called it on"),
            "{by_value}"
        );

        finding.probe.family = ProbeFamily::Predicate;
        let unit = hand_written_test_step(&finding, TestStubRefusal::NoReturnValue.reason(), true);
        assert!(
            unit.contains("returns nothing to compare") && !unit.contains("exact result"),
            "{unit}"
        );

        let plain =
            hand_written_test_step(&finding, TestStubRefusal::ObserverRequired.reason(), true);
        assert!(plain.contains("exact result each time"), "{plain}");
        let async_step =
            hand_written_test_step(&finding, TestStubRefusal::OwnerAsync.reason(), true);
        assert!(async_step.contains("await it"), "{async_step}");
        let routed =
            hand_written_test_step(&finding, TestStubRefusal::ObserverRequired.reason(), false);
        assert!(
            routed.starts_with("Write this test by hand:") && !routed.contains("no repair route"),
            "{routed}"
        );
    }

    /// #14349: the hand-written predicate step names inputs that fit the
    /// changed predicate: a limit for an ordering comparison, equal and
    /// different values for an equality, true and false for a plain condition.
    #[test]
    fn hand_written_predicate_step_matches_the_predicate_shape() {
        let mut finding = test_finding("predicate-shape");
        finding.probe.family = ProbeFamily::Predicate;
        let refusal = TestStubRefusal::ObserverRequired.reason();
        for (expression, expected, absent) in [
            (
                "if len(text) <= max_length:",
                "just below, exactly on, and just above",
                "equal",
            ),
            (
                "amount > limit",
                "just below, exactly on, and just above",
                "equal",
            ),
            (
                "self.key.get() == other.key.get()",
                "compared values are equal",
                "just below",
            ),
            ("left != right", "compared values differ", "just below"),
            (
                "if enabled && ready",
                "condition true and once with one that makes it false",
                "just below",
            ),
            ("Some(x) => x.is_empty()", "condition true", "just below"),
            ("flags >> 2 == 0", "compared values are equal", "just below"),
            ("x === limit", "compared values are equal", "just below"),
            (
                "if s == \"<none>\":",
                "compared values are equal",
                "just below",
            ),
            ("tag !== `<br>`", "compared values differ", "just below"),
            ("if '\"' == ch", "compared values are equal", "just below"),
            ("c != '<'", "compared values differ", "just below"),
            // A mixed predicate keeps the limit wording.
            ("a == b && c < d", "just below", "compared values"),
            // A generic argument keeps the boundary wording (fail toward it).
            ("v.is::<u8>() == true", "just below", "compared values"),
        ] {
            finding.probe.expression = expression.to_string();
            let step = hand_written_test_step(&finding, refusal, true);
            assert!(step.contains(expected), "{expression}: {step}");
            assert!(!step.contains(absent), "{expression}: {step}");
            assert!(
                step.contains("exact result each time"),
                "{expression}: {step}"
            );
        }
    }

    /// #10710 review: render the selected finding with a stub decision and a
    /// repair refusal, and return the screen.
    fn render_with_refusal(
        decision: crate::app::test_stub::StubRouteDecision,
        refusal: Option<RepairRouteRefusal>,
    ) -> String {
        use crate::app::test_stub::StubRoute;
        let mut top = super::super::tests::sample_finding();
        top.class = ExposureClass::WeaklyExposed;
        top.probe.family = ProbeFamily::Predicate;
        assert!(offers_test_stub(&top), "eligible selected finding");
        let output = test_output(vec![top.clone()]);
        let triage = HumanTriage {
            state: HumanTriageState::TopGap,
            selected: Some(&top),
            omitted: Vec::new(),
        };
        let mut navigation =
            crate::app::FindingNavigation::legacy().with_stub_routes(vec![StubRoute {
                finding_id: top.id.clone(),
                decision,
            }]);
        if let Some(refusal) = refusal {
            navigation = navigation
                .with_repair_route_outcome(crate::app::CheckRepairRoute::Refused(refusal));
        }
        let drill_in = FindingDrillIn::Commands(navigation);
        let mut text = String::new();
        render_human_triage(
            &mut text,
            &triage,
            &output,
            &RiprConfig::default(),
            Some(&drill_in),
            CheckDiffProvenance::CommittedHistory,
        );
        text
    }

    /// The hand-written step claims "no repair route" only beside a repair
    /// advisory that also says there is none; refusals that name a route or a
    /// recovery keep the step without that claim.
    #[test]
    fn hand_written_step_never_denies_a_route_the_advisory_names() {
        use crate::app::task_first::RefusalKind;
        let refused = || crate::app::test_stub::StubRouteDecision::Refused {
            reason: TestStubRefusal::OwnerGeneric.reason().to_string(),
        };
        let naming = vec![
            RepairRouteRefusal::SeveralBindingSeams,
            RepairRouteRefusal::Ineligible {
                reason: "route not ready".to_string(),
                kind: RefusalKind::RouteNotReady,
                missing: Vec::new(),
                boundary_input_observed: false,
            },
            RepairRouteRefusal::SeamLimit,
            RepairRouteRefusal::ClassificationFailed,
            RepairRouteRefusal::LookupBudgetSpent,
            RepairRouteRefusal::NoBindingSeam { seams_in_file: 3 },
            // #15157: a tie on the changed line is a choice ripr will not
            // make, not a missing route.
            RepairRouteRefusal::SeveralSpotsOnChangedLine {
                spots: vec!["a < b".to_string(), "c == d".to_string()],
            },
            RepairRouteRefusal::GapRouteUnavailable { reason: "no base" },
            RepairRouteRefusal::ConfigUnreadable,
        ];
        for refusal in naming {
            let text = render_with_refusal(refused(), Some(refusal.clone()));
            assert!(
                text.contains("Write this test by hand:"),
                "{refusal:?}\n{text}"
            );
            assert!(!text.contains("no repair route"), "{refusal:?}\n{text}");
        }
        let none = render_with_refusal(
            refused(),
            Some(RepairRouteRefusal::NoBindingSeam { seams_in_file: 0 }),
        );
        assert!(none.contains("ripr has no repair route"), "{none}");
    }

    /// Withheld ambiguity prints a plain reason with no seam IDs and no
    /// command; a not-a-gap stub target no longer contradicts the headline.
    #[test]
    fn withheld_and_not_a_gap_stub_decisions_render_plainly() {
        let withheld = render_with_refusal(
            crate::app::test_stub::StubRouteDecision::Withheld {
                reason: "src/lib.rs:12 holds more than one predicate seam, so --at cannot pick one; ripr could not check which of them your change touches".to_string(),
            },
            Some(RepairRouteRefusal::NoBindingSeam { seams_in_file: 0 }),
        );
        assert!(
            withheld.contains("No test stub here: src/lib.rs:12 holds more than one"),
            "{withheld}"
        );
        assert!(
            !withheld.contains("pass one of") && !withheld.contains("--seam-id"),
            "{withheld}"
        );
        let not_a_gap = render_with_refusal(
            crate::app::test_stub::StubRouteDecision::Refused {
                reason: TestStubRefusal::NotAGap.reason().to_string(),
            },
            Some(RepairRouteRefusal::NoBindingSeam { seams_in_file: 0 }),
        );
        assert!(
            not_a_gap.contains("strengthen the assertion"),
            "{not_a_gap}"
        );
        assert!(
            !not_a_gap.contains("Write this test by hand"),
            "{not_a_gap}"
        );
        assert!(
            !not_a_gap.contains("No test stub here: the seam is not a reported gap"),
            "{not_a_gap}"
        );
    }

    #[test]
    fn limited_journey_hidden_stub_candidates_preserve_currentness_and_window() {
        let mut rows = (0..21)
            .map(|index| {
                let mut finding = test_finding(&format!("hidden:{index}"));
                finding.class = ExposureClass::WeaklyExposed;
                finding.probe.family = ProbeFamily::Predicate;
                finding.source_currentness = match index % 3 {
                    0 => SourceCurrentness::BaseDeleted,
                    1 => SourceCurrentness::MovedOrRenamed,
                    _ => SourceCurrentness::UnresolvedSubject,
                };
                finding
            })
            .collect::<Vec<_>>();
        rows[20].source_currentness = SourceCurrentness::CandidateCurrent;
        let candidates = |rows: &[Finding]| {
            let triage = HumanTriage {
                state: HumanTriageState::NoActionableGap,
                selected: None,
                omitted: rows.iter().collect(),
            };
            hidden_stub_route_findings(&triage)
                .iter()
                .map(|finding| finding.id.clone())
                .collect::<Vec<_>>()
        };
        // #14233: the one candidate-current row sorts last in report order,
        // and the display window keeps it ahead of the non-candidate rows.
        assert!(
            hidden_window(&rows.iter().collect::<Vec<_>>())
                .iter()
                .any(|finding| finding.id == "hidden:20"),
            "the displayed Hidden: window keeps the candidate-current row"
        );
        // #14687: stub selection is decoupled from that priority window and
        // reads the first 20 rows in report order instead.
        assert!(
            candidates(&rows).is_empty(),
            "the candidate-current row at index 20 is outside the first 20 rows"
        );
        // Eligibility is separately filtered inside the first 20 report-order
        // rows: with 21 candidate-current rows, the one that ranks last (no
        // recommended next step) still offers a stub route despite being
        // excluded from the displayed Hidden: window.
        let mut all_current = rows.clone();
        for (index, row) in all_current.iter_mut().enumerate() {
            row.source_currentness = SourceCurrentness::CandidateCurrent;
            if index != 7 {
                row.recommended_next_step = Some("inspect".to_string());
            }
        }
        let windowed = candidates(&all_current);
        assert_eq!(windowed.len(), 20, "{windowed:?}");
        assert!(
            windowed.contains(&"hidden:7".to_string()),
            "stub eligibility filters within the first 20 rows, independently of the display window: {windowed:?}"
        );
        rows[20].source_currentness = SourceCurrentness::BaseDeleted;
        assert!(candidates(&rows).is_empty());
        rows[0].source_currentness = SourceCurrentness::CandidateCurrent;
        assert_eq!(candidates(&rows), vec!["hidden:0"]);
        rows[0].static_limit_kind = Some(StaticLimitKind::RustAssertionContextUnresolved);
        assert!(candidates(&rows).is_empty());
        rows[0].static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
        rows[0].recommended_next_step = Some("inspect".to_string());
        rows[0].evidence =
            vec!["limitation_first_unresolved_edge: entry `outer` -> owner `inner`".to_string()];
        assert!(candidates(&rows).is_empty());
        rows[0].static_limit_kind = None;
        rows[0]
            .stop_reasons
            .push(crate::domain::StopReason::TransitiveReachUnresolved);
        assert!(candidates(&rows).is_empty());
    }

    #[test]
    fn check_cases_mirror_the_triage_states() {
        let top = test_finding("finding:top");
        let omitted = test_finding("finding:omitted");
        let output = test_output(vec![top.clone(), omitted.clone()]);
        let rows = vec![
            (
                HumanTriage {
                    state: HumanTriageState::TopGap,
                    selected: Some(&top),
                    omitted: vec![&omitted],
                },
                NextActionCheckCase::TopGap,
            ),
            (
                HumanTriage {
                    state: HumanTriageState::NoActionableGap,
                    selected: None,
                    omitted: vec![&omitted],
                },
                NextActionCheckCase::CandidateFilterHidAll,
            ),
            (
                HumanTriage {
                    state: HumanTriageState::NoActionableGap,
                    selected: None,
                    omitted: Vec::new(),
                },
                NextActionCheckCase::SuppressedByPolicy,
            ),
            (
                HumanTriage {
                    state: HumanTriageState::NoActionableGap,
                    selected: Some(&top),
                    omitted: Vec::new(),
                },
                NextActionCheckCase::NoDiffFinding,
            ),
            (
                HumanTriage {
                    state: HumanTriageState::StaticLimited,
                    selected: Some(&top),
                    omitted: Vec::new(),
                },
                NextActionCheckCase::StaticLimited,
            ),
            (
                HumanTriage {
                    state: HumanTriageState::PreviewLimited,
                    selected: Some(&top),
                    omitted: Vec::new(),
                },
                NextActionCheckCase::PreviewAdvisory,
            ),
            (
                HumanTriage {
                    state: HumanTriageState::MissingScope,
                    selected: None,
                    omitted: Vec::new(),
                },
                NextActionCheckCase::ScopeMissing,
            ),
        ];
        for (triage, case) in &rows {
            assert_eq!(check_case_for_triage(triage, &output), *case);
        }
        // Empty findings with no selection is the no-diff case, not a
        // suppression claim.
        let empty = test_output(Vec::new());
        let triage = HumanTriage {
            state: HumanTriageState::NoActionableGap,
            selected: None,
            omitted: Vec::new(),
        };
        assert_eq!(
            check_case_for_triage(&triage, &empty),
            NextActionCheckCase::NoDiffFinding
        );
    }

    #[test]
    fn check_adapter_binds_the_ranked_winner_with_bounded_alternatives() -> Result<(), String> {
        let top = test_finding("finding:top");
        let second = test_finding("finding:second");
        let third = test_finding("finding:third");
        let fourth = test_finding("finding:fourth");
        let output = test_output(vec![top.clone()]);
        let triage = HumanTriage {
            state: HumanTriageState::TopGap,
            selected: Some(&top),
            omitted: vec![&second, &third, &fourth],
        };
        let navigation = crate::app::FindingNavigation::legacy();
        let drill_in = FindingDrillIn::Commands(navigation);
        let action = canonical_next_action_for_triage(
            &triage,
            &output,
            Some(&drill_in),
            CheckDiffProvenance::CommittedHistory,
        )?;
        if action.action_class() != NextActionClass::InspectDetails {
            return Err("top gap must inspect its details".to_string());
        }
        if action.subject().item.as_deref() != Some("finding:top") {
            return Err("adapter bound the wrong finding".to_string());
        }
        // Rank losers are bounded subordinate alternatives, never silent.
        if action.alternatives().len() != 2 {
            return Err(format!(
                "expected two bounded alternatives, got {}",
                action.alternatives().len()
            ));
        }
        if !action.alternatives()[0].route.contains("finding:second") {
            return Err("omitted alternative lost its identity".to_string());
        }
        match action.stop() {
            Some(NextActionStop::CheckTriage {
                case, detail_route, ..
            }) if *case == NextActionCheckCase::TopGap => {
                if !detail_route.contains("finding:top") {
                    return Err(format!(
                        "top gap must carry the selected inspect route, got {detail_route}"
                    ));
                }
            }
            other => return Err(format!("top gap stop is wrong: {other:?}")),
        }
        Ok(())
    }

    /// #14266: the considered-finding alternates are chosen by the shared
    /// render priority, not report order. Report order puts two `exposed`
    /// findings first; the gap after them must lead the alternates, and the
    /// control with every row `exposed` keeps report order.
    #[test]
    fn check_adapter_alternates_follow_the_shared_priority_not_report_order() -> Result<(), String>
    {
        let top = test_finding("finding:top");
        let mut noticed_a = test_finding("finding:noticed-a");
        noticed_a.class = ExposureClass::Exposed;
        let mut noticed_b = test_finding("finding:noticed-b");
        noticed_b.class = ExposureClass::Exposed;
        let mut gap = test_finding("finding:gap");
        gap.class = ExposureClass::ReachableUnrevealed;
        let output = test_output(vec![top.clone()]);
        let alternate_ids = |omitted: Vec<&Finding>| -> Result<Vec<String>, String> {
            let triage = HumanTriage {
                state: HumanTriageState::TopGap,
                selected: Some(&top),
                omitted,
            };
            let action = canonical_next_action_for_triage(
                &triage,
                &output,
                None,
                CheckDiffProvenance::CommittedHistory,
            )?;
            Ok(action
                .alternatives()
                .iter()
                .map(|alternative| alternative.route.clone())
                .collect())
        };
        let ranked = alternate_ids(vec![&noticed_a, &noticed_b, &gap])?;
        if ranked != ["finding:gap", "finding:noticed-a"] {
            return Err(format!("alternates must lead with the gap, got {ranked:?}"));
        }
        let mut late = test_finding("finding:late");
        late.class = ExposureClass::Exposed;
        let control = alternate_ids(vec![&noticed_a, &noticed_b, &late])?;
        if control != ["finding:noticed-a", "finding:noticed-b"] {
            return Err(format!(
                "equal priority must keep report order, got {control:?}"
            ));
        }
        Ok(())
    }

    /// #7384: a TypeScript finding carrying a named limitation evidence line
    /// must name that limitation in "Safe next action" (the surfacing Python
    /// preview findings get for their static limitations), not fall through
    /// to generic packet-contract jargon.
    #[test]
    fn typescript_named_limitation_is_named_in_safe_next_action() -> Result<(), String> {
        let mut finding = test_finding("finding:ts-helper-gated");
        finding.language = Some(LanguageId::TypeScript);
        finding.class = ExposureClass::WeaklyExposed;
        finding.evidence.push(
            "typescript_limitation_why: typescript_oracle_helper_gated — the test calls              assertion helper `assertPriceBoundary(...)` around owner `computePrice`; the              adapter cannot inspect the helper body or establish its oracle semantics from              the test call site"
                .to_string(),
        );
        let output = test_output(vec![finding.clone()]);
        let triage = HumanTriage {
            state: HumanTriageState::PreviewLimited,
            selected: Some(&finding),
            omitted: Vec::new(),
        };
        let mut out = String::new();
        render_human_triage(
            &mut out,
            &triage,
            &output,
            &crate::config::RiprConfig::default(),
            None,
            CheckDiffProvenance::CommittedHistory,
        );
        if !out.contains("typescript_oracle_helper_gated") {
            return Err(format!(
                "safe next action must name the limitation, got:
{out}"
            ));
        }
        if out.contains("complete the missing repair-packet fields") {
            return Err(format!(
                "generic packet jargon must not shadow the named limitation, got:
{out}"
            ));
        }
        Ok(())
    }

    #[test]
    fn check_adapter_names_scope_without_navigation() -> Result<(), String> {
        let output = test_output(Vec::new());
        let triage = HumanTriage {
            state: HumanTriageState::MissingScope,
            selected: None,
            omitted: Vec::new(),
        };
        let action = canonical_next_action_for_triage(
            &triage,
            &output,
            None,
            CheckDiffProvenance::CommittedHistory,
        )?;
        if action.action_class() != NextActionClass::SatisfyPrerequisite {
            return Err("missing scope must satisfy its prerequisite".to_string());
        }
        if action.subject().item.as_deref() != Some("base:HEAD~1") {
            return Err(format!(
                "scope descriptor is wrong: {:?}",
                action.subject().item
            ));
        }
        // No navigation: the restart route replays the bound root.
        match action.stop() {
            Some(NextActionStop::CheckTriage {
                case, detail_route, ..
            }) if *case == NextActionCheckCase::ScopeMissing => {
                if !detail_route.is_empty() {
                    return Err(format!(
                        "missing scope must not publish a scope label as an inspect route, got {detail_route}"
                    ));
                }
            }
            other => return Err(format!("scope stop is wrong: {other:?}")),
        }
        Ok(())
    }

    /// #7730: `canonical_next_action.subject.root` must use the same
    /// slash-stable renderer as the top-level JSON `root`, not raw
    /// `Path::display()`. A backslash-typed spaced argv spelling must not
    /// survive into the subject; a `.` root stays `.` so the JSON consumer
    /// that matches `subject.root == "."` still holds.
    #[test]
    fn check_adapter_subject_root_uses_display_path_not_raw_display() -> Result<(), String> {
        let triage = HumanTriage {
            state: HumanTriageState::MissingScope,
            selected: None,
            omitted: Vec::new(),
        };

        let mut backslash_root = test_output(Vec::new());
        // Join at runtime so the source does not contain a drive-letter
        // machine path (`check-local-context`), while the constructed
        // argv spelling still matches the #7730 Windows report.
        backslash_root.root = PathBuf::from(["C:", "tmp", "probe win space"].join(r"\"));
        let raw = backslash_root.root.display().to_string();
        // Independent slash-stable contract: forward-slash join of the
        // same components, not `display_path` output. On Unix the backslash
        // is a file-name byte, spelled `%5C` (#15908).
        let expected = ["C:", "tmp", "probe win space"].join(if cfg!(unix) { "%5C" } else { "/" });
        if raw == expected {
            return Err(format!(
                "fixture lost its discriminator: raw display {raw:?} already matches {expected:?}"
            ));
        }
        if !raw.contains('\\') {
            return Err(format!(
                "fixture must keep a backslash argv spelling, got {raw:?}"
            ));
        }
        let action = canonical_next_action_for_triage(
            &triage,
            &backslash_root,
            None,
            CheckDiffProvenance::CommittedHistory,
        )?;
        if action.subject().root != expected {
            return Err(format!(
                "subject.root must be {expected:?}, got {:?}",
                action.subject().root
            ));
        }
        if action.subject().root == raw {
            return Err(format!("subject.root kept the raw argv spelling {raw:?}"));
        }
        let encoded = serde_json::to_value(&action).map_err(|error| error.to_string())?;
        if encoded["subject"]["root"] != expected {
            return Err(format!(
                "serialized subject.root must be {expected:?}, got {}",
                encoded["subject"]["root"]
            ));
        }

        // Verbatim Windows prefix: never `\\?\` in JSON identity (#5996). On
        // Windows it folds to the plain drive spelling, as every printed path
        // does (#9660); on Unix `\` is a filename byte, spelled `%5C`
        // (#15908).
        let mut verbatim = test_output(Vec::new());
        verbatim.root = PathBuf::from(["\\\\?", "C:", "tmp", "probe"].join(r"\"));
        let verbatim_raw = verbatim.root.display().to_string();
        let verbatim_expected = if cfg!(windows) {
            ["C:", "tmp", "probe"].join("/")
        } else {
            ["%5C%5C?", "C:", "tmp", "probe"].join("%5C")
        };
        if verbatim_raw == verbatim_expected {
            return Err(format!(
                "verbatim fixture lost its discriminator: raw {verbatim_raw:?} already matches {verbatim_expected:?}"
            ));
        }
        let action = canonical_next_action_for_triage(
            &triage,
            &verbatim,
            None,
            CheckDiffProvenance::CommittedHistory,
        )?;
        if action.subject().root != verbatim_expected {
            return Err(format!(
                "verbatim subject.root must be {verbatim_expected:?}, got {:?}",
                action.subject().root
            ));
        }
        if action.subject().root.contains('\\') {
            return Err(format!(
                "verbatim subject.root must not retain backslashes, got {:?}",
                action.subject().root
            ));
        }

        // A `.` root stays `.`, so consumers that treat
        // `subject.root == "."` still match after this change.
        let mut dot_root = test_output(Vec::new());
        dot_root.root = PathBuf::from(".");
        let action = canonical_next_action_for_triage(
            &triage,
            &dot_root,
            None,
            CheckDiffProvenance::CommittedHistory,
        )?;
        if action.subject().root != "." {
            return Err(format!(
                "dot root must stay '.', got {:?}",
                action.subject().root
            ));
        }
        let encoded = serde_json::to_value(&action).map_err(|error| error.to_string())?;
        if encoded["subject"]["root"] != "." {
            return Err(format!(
                "serialized dot root must stay '.', got {}",
                encoded["subject"]["root"]
            ));
        }
        Ok(())
    }

    #[test]
    fn scope_missing_names_the_probed_base_candidate_when_base_is_head() -> Result<(), String> {
        // The stdout Safe next action and the stderr hedge must name the
        // same probed `--base` candidate, not divergent remediations.
        let dir =
            std::env::temp_dir().join(format!("ripr-triage-empty-diff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let git = |args: &[&str]| -> Result<(), String> {
            let output = crate::git::run_git_output_with_deadline_and_env(
                &dir,
                args,
                &[("GIT_CONFIG_NOSYSTEM", std::ffi::OsStr::new("1"))],
                None,
            )
            .map_err(|e| e.to_string())?;
            if output.status.success() {
                Ok(())
            } else {
                Err(format!("git {args:?} failed"))
            }
        };
        let setup = (|| -> Result<(), String> {
            git(&["init", "-b", "master"])?;
            git(&["config", "user.email", "ripr@example.invalid"])?;
            git(&["config", "user.name", "ripr test"])?;
            std::fs::write(dir.join("README"), "init").map_err(|e| e.to_string())?;
            git(&["add", "."])?;
            git(&["commit", "-m", "init"])?;
            git(&["branch", "base-candidate"])?;
            git(&["checkout", "-q", "--detach"])?;
            std::fs::write(dir.join("README"), "second").map_err(|e| e.to_string())?;
            git(&["add", "."])?;
            git(&["commit", "-m", "second"])?;
            Ok(())
        })();
        if let Err(error) = setup {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(error);
        }
        let mut output = test_output(Vec::new());
        output.root = dir.clone();
        output.base = Some("master".to_string());
        output.no_scope_provided = true;
        output.analyzed_revisions = Some(crate::analysis::AnalyzedRevisions {
            base_ref: "master".to_string(),
            base_commit: Some("abc".to_string()),
            merge_base_commit: None,
            loaded_diff_origin: None,
            head_commit: Some("abc".to_string()),
            working_tree: false,
        });
        let triage = HumanTriage {
            state: HumanTriageState::MissingScope,
            selected: None,
            omitted: Vec::new(),
        };
        let mut out = String::new();
        render_human_triage(
            &mut out,
            &triage,
            &output,
            &crate::config::RiprConfig::default(),
            None,
            CheckDiffProvenance::CommittedHistory,
        );
        let _ = std::fs::remove_dir_all(&dir);
        if !out.contains("pass `--base base-candidate`") {
            return Err(format!(
                "safe next action must name the probed candidate, got:\n{out}"
            ));
        }
        if out.contains("commit a change and re-run") {
            return Err(format!(
                "divergent commit remediation must not shadow the candidate, got:\n{out}"
            ));
        }
        Ok(())
    }

    #[test]
    fn head_is_on_branch_matches_only_the_checked_out_branch() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("ripr-triage-on-base-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let git = |args: &[&str]| -> Result<(), String> {
            let output = crate::git::run_git_output_with_deadline_and_env(
                &dir,
                args,
                &[("GIT_CONFIG_NOSYSTEM", std::ffi::OsStr::new("1"))],
                None,
            )
            .map_err(|e| e.to_string())?;
            if output.status.success() {
                Ok(())
            } else {
                Err(format!("git {args:?} failed"))
            }
        };
        let result = (|| -> Result<(), String> {
            git(&["init", "-b", "master"])?;
            git(&["config", "user.email", "ripr@example.invalid"])?;
            git(&["config", "user.name", "ripr test"])?;
            std::fs::write(dir.join("README"), "init").map_err(|e| e.to_string())?;
            git(&["add", "."])?;
            git(&["commit", "-m", "init"])?;
            if !head_is_on_branch(&dir, "master") {
                return Err("HEAD on master must match base master".to_string());
            }
            if head_is_on_branch(&dir, "main") {
                return Err("HEAD on master must not match base main".to_string());
            }
            git(&["checkout", "-q", "--detach"])?;
            if head_is_on_branch(&dir, "master") {
                return Err("a detached HEAD is not on the base branch".to_string());
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    #[test]
    fn check_adapter_binds_limitations_and_scope_modes() -> Result<(), String> {
        let mut output = test_output(Vec::new());
        output.base = None;
        output.unanalyzed_working_tree = true;
        output.no_scope_provided = true;
        let triage = HumanTriage {
            state: HumanTriageState::MissingScope,
            selected: None,
            omitted: Vec::new(),
        };
        let action = canonical_next_action_for_triage(
            &triage,
            &output,
            None,
            CheckDiffProvenance::Worktree,
        )?;
        if action.subject().item.as_deref() != Some("working_tree") {
            return Err("working-tree scope mislabeled".to_string());
        }
        if action.limitations().is_empty() {
            return Err("working-tree edits limitation lost".to_string());
        }
        match &action.subject().diff_source {
            NextActionDiffSource::WorkingTree { .. } => {}
            other => return Err(format!("diff mode flipped: {other:?}")),
        }

        let mut scoped = test_output(Vec::new());
        scoped.base = None;
        scoped.no_scope_provided = true;
        let action = canonical_next_action_for_triage(
            &triage,
            &scoped,
            None,
            CheckDiffProvenance::CommittedHistory,
        )?;
        if action.subject().item.as_deref() != Some("no_scope") {
            return Err("missing scope mislabeled".to_string());
        }
        Ok(())
    }

    #[test]
    fn check_adapter_binds_diff_source_from_provenance_not_base() -> Result<(), String> {
        // Base presence identifies neither mode: a `--worktree` run
        // resolves a base yet analyzes the live tree, while a supplied
        // scope has no base yet is fixed replayable content.
        let top = test_finding("finding:top");
        let triage = HumanTriage {
            state: HumanTriageState::TopGap,
            selected: Some(&top),
            omitted: Vec::new(),
        };
        // Worktree with a resolved base stays the live tree.
        let output = test_output(vec![top.clone()]);
        let action = canonical_next_action_for_triage(
            &triage,
            &output,
            None,
            CheckDiffProvenance::Worktree,
        )?;
        match &action.subject().diff_source {
            NextActionDiffSource::WorkingTree { .. } => {}
            other => return Err(format!("worktree run mislabeled: {other:?}")),
        }
        // A supplied scope without a base is fixed content, not the tree.
        let mut supplied = test_output(vec![top.clone()]);
        supplied.base = None;
        let action = canonical_next_action_for_triage(
            &triage,
            &supplied,
            None,
            CheckDiffProvenance::SuppliedScope,
        )?;
        match &action.subject().diff_source {
            NextActionDiffSource::Committed {
                base: None,
                head: None,
            } => {}
            other => return Err(format!("supplied scope mislabeled: {other:?}")),
        }
        // Committed history carries the compared base.
        let action = canonical_next_action_for_triage(
            &triage,
            &output,
            None,
            CheckDiffProvenance::CommittedHistory,
        )?;
        match &action.subject().diff_source {
            NextActionDiffSource::Committed {
                base: Some(base),
                head: None,
            } if base == "HEAD~1" => {}
            other => return Err(format!("committed run mislabeled: {other:?}")),
        }
        Ok(())
    }

    /// #7257: the pre-fix producer chose provenance from
    /// `worktree_explicitly_provided`. A dirty-default run has that flag
    /// false and `worktree_run` true; the adapter must not hide that the
    /// flag-only selector yields committed history.
    #[test]
    fn worktree_flag_selector_misattributes_dirty_default_as_committed_history()
    -> Result<(), String> {
        let worktree_explicitly_provided = false;
        let worktree_run = true;
        let supplied_scope = false;
        let flag_only = if worktree_explicitly_provided {
            CheckDiffProvenance::Worktree
        } else if supplied_scope {
            CheckDiffProvenance::SuppliedScope
        } else {
            CheckDiffProvenance::CommittedHistory
        };
        if flag_only != CheckDiffProvenance::CommittedHistory {
            return Err("flag-only selector must still misattribute the dirty default".to_string());
        }
        let effective = CheckDiffProvenance::from_effective_source(worktree_run, supplied_scope);
        if effective != CheckDiffProvenance::Worktree {
            return Err("effective source must be the working tree".to_string());
        }

        let top = test_finding("finding:top");
        let triage = HumanTriage {
            state: HumanTriageState::TopGap,
            selected: Some(&top),
            omitted: Vec::new(),
        };
        let output = test_output(vec![top.clone()]);
        let misattributed = canonical_next_action_for_triage(&triage, &output, None, flag_only)?;
        match &misattributed.subject().diff_source {
            NextActionDiffSource::Committed { .. } => {}
            other => {
                return Err(format!(
                    "flag-only provenance must claim committed history: {other:?}"
                ));
            }
        }
        let bound = canonical_next_action_for_triage(&triage, &output, None, effective)?;
        match &bound.subject().diff_source {
            NextActionDiffSource::WorkingTree { .. } => {}
            other => {
                return Err(format!(
                    "effective provenance must claim the working tree: {other:?}"
                ));
            }
        }
        if bound.subject().item != misattributed.subject().item {
            return Err("item identity must not depend on provenance".to_string());
        }
        Ok(())
    }

    #[test]
    fn check_adapter_never_fails_a_triage_state() -> Result<(), String> {
        // The renderer's defensive fallback exists only for producer bugs:
        // every triage state projects, so the canonical path decides.
        let top = test_finding("finding:top");
        let output = test_output(vec![top.clone()]);
        for state in [
            HumanTriageState::TopGap,
            HumanTriageState::NoActionableGap,
            HumanTriageState::StaticLimited,
            HumanTriageState::PreviewLimited,
            HumanTriageState::MissingScope,
        ] {
            let triage = HumanTriage {
                state,
                selected: Some(&top),
                omitted: Vec::new(),
            };
            let action = canonical_next_action_for_triage(
                &triage,
                &output,
                None,
                CheckDiffProvenance::CommittedHistory,
            )
            .map_err(|error| format!("{} must project: {error}", state.as_str()))?;
            let fallback = check_case_for_triage(&triage, &output);
            match action.stop() {
                Some(NextActionStop::CheckTriage { case, .. }) if *case == fallback => {}
                other => {
                    return Err(format!(
                        "{} projection disagrees with its case: {other:?}",
                        state.as_str()
                    ));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn hidden_bullets_label_currentness_when_categories_mix() {
        // #7643: the count line names the mix; each bullet must connect to
        // its clause so a base-side row is not mistaken for an outranked
        // candidate.
        let top = super::super::tests::sample_finding();
        let mut candidate = super::super::tests::sample_finding();
        candidate.id = "finding:candidate".to_string();
        candidate.probe.id = ProbeId("finding:candidate".to_string());
        candidate.probe.location = SourceLocation::new("src/lib.rs", 21, 1);
        let mut base_side = super::super::tests::sample_finding();
        base_side.id = "finding:base".to_string();
        base_side.probe.id = ProbeId("finding:base".to_string());
        base_side.probe.location = SourceLocation::new("src/lib.rs", 26, 1);
        base_side.source_currentness = SourceCurrentness::BaseDeleted;
        let mut unresolved = super::super::tests::sample_finding();
        unresolved.id = "finding:unresolved".to_string();
        unresolved.probe.id = ProbeId("finding:unresolved".to_string());
        unresolved.probe.location = SourceLocation::new("src/lib.rs", 31, 1);
        unresolved.source_currentness = SourceCurrentness::UnresolvedSubject;
        let output = super::super::tests::bounded_output_with_findings(vec![
            top, candidate, base_side, unresolved,
        ]);
        let rendered = super::super::render(&output);
        assert!(
            rendered.contains("    - src/sample.rs:7 (weak, lower-priority candidate); kind:"),
            "{rendered}"
        );
        assert!(
            rendered.contains("    - src/lib.rs:26 (weak, base-side); kind:"),
            "{rendered}"
        );
        assert!(
            rendered.contains("    - src/lib.rs:31 (weak, unresolved currentness); kind:"),
            "{rendered}"
        );
    }

    fn finding_at(id: &str, file: &str, class: ExposureClass) -> Finding {
        let mut finding = test_finding(id);
        finding.probe.location = SourceLocation::new(file, 1, 1);
        finding.class = class;
        finding
    }

    /// #9346 (same-owner): a production finding on a named owner/function,
    /// in the producer's `<file>::<owner>` identity shape.
    fn finding_for_owner(
        id: &str,
        file: &str,
        line: usize,
        class: ExposureClass,
        owner: &str,
    ) -> Finding {
        let mut finding = finding_at(id, file, class);
        finding.probe.location = SourceLocation::new(file, line, 1);
        finding.probe.owner = Some(SymbolId(format!("{file}::{owner}")));
        finding
    }

    /// #9346: a decisive production verdict must lead Start here ahead of
    /// an unknown probe seeded by a test-file edit. The unknown is listed
    /// first so insertion order cannot masquerade as ranking.
    #[test]
    fn start_here_prefers_exposed_production_over_unknown_test_file() {
        let test_unknown = finding_at(
            "finding:test-unknown",
            "tests/pricing.rs",
            ExposureClass::StaticUnknown,
        );
        let production = finding_at("finding:production", "src/lib.rs", ExposureClass::Exposed);
        let output = test_output(vec![test_unknown, production]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:production")
        );
        assert_eq!(triage.state, HumanTriageState::NoActionableGap);
        let mut out = String::new();
        render_human_triage(
            &mut out,
            &triage,
            &output,
            &RiprConfig::default(),
            None,
            CheckDiffProvenance::CommittedHistory,
        );
        assert!(
            !out.contains("ripr cannot tell from reading the code"),
            "{out}"
        );
        assert!(out.contains("src/lib.rs"), "{out}");
    }

    const TOP_GAP_POINTER: &str =
        "  Safe next action: follow the Next step below; this is static advisory evidence only";
    const TOP_GAP_NO_POINTER: &str = "  Safe next action: look at the reason and related test below before changing a test; this is static advisory evidence only";

    /// #14173: a selected gap whose digest prints a `Next step` gets an action
    /// line that points at it; the old internal phrase is gone.
    #[test]
    fn top_gap_action_points_at_the_next_step_the_digest_prints() {
        let mut gap = finding_at("finding:gap", "src/lib.rs", ExposureClass::WeaklyExposed);
        gap.recommended_next_step =
            Some("Add an exact assertion for the changed value".to_string());
        let output = test_output(vec![gap]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(triage.state, HumanTriageState::TopGap);
        let mut out = String::new();
        render_human_triage(
            &mut out,
            &triage,
            &output,
            &RiprConfig::default(),
            None,
            CheckDiffProvenance::CommittedHistory,
        );
        assert!(digest_prints_next_step(&out), "{out}");
        assert_eq!(
            out.lines()
                .find(|line| line.starts_with("  Safe next action: ")),
            Some(TOP_GAP_POINTER),
            "{out}"
        );
        assert!(!out.contains("non-exposed"), "{out}");
    }

    /// #14173 negative control: the pointer wording is chosen from the
    /// rendered digest, so a digest with no `Next step` line never gets it,
    /// and either prefix form of the line counts.
    #[test]
    fn top_gap_action_never_points_at_an_absent_next_step() {
        assert_eq!(
            top_gap_safe_action_line(false).trim_end_matches('\n'),
            TOP_GAP_NO_POINTER
        );
        assert_eq!(
            top_gap_safe_action_line(true).trim_end_matches('\n'),
            TOP_GAP_POINTER
        );
        assert!(!digest_prints_next_step(
            "  File: ./src/lib.rs:2\n  Related test: tests/a.rs:4 t\n  Evidence: reach yes\n"
        ));
        // A `Next step` mention inside another line is not the line itself.
        assert!(!digest_prints_next_step(
            "  no repair start offered: follow the Next step above\n"
        ));
        assert!(digest_prints_next_step(
            "  File: ./src/lib.rs:2\n  Next step: Add an exact assertion\n"
        ));
        assert!(digest_prints_next_step(
            "  Next step — Static limit: inspect the helper\n"
        ));
    }

    /// #14080: a complete-with-findings outcome for `finding_count` findings.
    fn complete_outcome(
        finding_count: u64,
    ) -> Result<crate::analysis_outcome::AnalysisOutcome, String> {
        use crate::analysis_outcome::{
            AnalysisIdentity, AnalysisOutcome, AnalysisOutcomeCounts, AnalysisOutcomeKind,
        };
        AnalysisOutcome::new(
            AnalysisOutcomeKind::CompleteWithFindings,
            AnalysisIdentity::default(),
            AnalysisOutcomeCounts {
                changed_file_count: 1,
                changed_line_count: finding_count,
                candidate_line_count: finding_count,
                probe_count: finding_count,
                finding_count,
            },
            Vec::new(),
        )
    }

    /// #14080: the `Start here` State and Safe next action lines of `output`.
    fn start_here_lines(output: &CheckOutput) -> (String, String) {
        let triage = select_human_triage(output, &RiprConfig::default());
        let mut out = String::new();
        render_human_triage(
            &mut out,
            &triage,
            output,
            &RiprConfig::default(),
            None,
            CheckDiffProvenance::CommittedHistory,
        );
        let line = |prefix: &str| {
            out.lines()
                .find(|line| line.starts_with(prefix))
                .unwrap_or_default()
                .to_string()
        };
        (line("  State: "), line("  Safe next action: "))
    }

    const ALL_CLEAR_STATE: &str = "  State: no test gap found";
    const ALL_CLEAR_ACTION: &str = "  Safe next action: none needed; tests appear to notice every changed behavior ripr checked. This is a static reading of the code, not a test run";
    const NARROW_STATE: &str = "  State: no gap selected for repair";
    const NARROW_ACTION: &str = "  Safe next action: none for this change; a test appears to notice it. This is a static reading of the code, not a test run";

    /// #14080: a complete run whose every finding reads `exposed` answers the
    /// reader in plain words: no gap, nothing needed, static evidence only.
    #[test]
    fn all_clear_start_here_says_no_gap_and_nothing_needed() -> Result<(), String> {
        let mut output = test_output(vec![
            finding_at("finding:a", "src/lib.rs", ExposureClass::Exposed),
            finding_at("finding:b", "src/pricing.rs", ExposureClass::Exposed),
        ]);
        output.analysis_outcome = Some(complete_outcome(2)?);
        let (state, action) = start_here_lines(&output);
        assert_eq!(state, ALL_CLEAR_STATE);
        assert_eq!(action, ALL_CLEAR_ACTION);
        Ok(())
    }

    /// #15313: the plain Summary never says `found` over a `State:` that says
    /// `no test gap found`, and names the candidate-line count when two checks
    /// share one edited line so "2 changed behaviors" matches the one-line edit.
    #[test]
    fn summary_agrees_with_state_and_names_shared_candidate_lines() -> Result<(), String> {
        // The real bounded render, with the same navigation and provenance as
        // `start_here_lines`, so Summary and State come from one decision path.
        let summary_of = |output: &CheckOutput| {
            crate::output::human::render_bounded_with_config_and_navigation(
                output,
                &RiprConfig::default(),
                None,
                CheckDiffProvenance::CommittedHistory,
            )
            .lines()
            .find(|line| line.starts_with("Summary: "))
            .unwrap_or_default()
            .to_string()
        };
        // All clear: two probes on one candidate line, every finding exposed.
        let mut clear = test_output(vec![
            finding_at("finding:a", "src/lib.rs", ExposureClass::Exposed),
            finding_at("finding:b", "src/lib.rs", ExposureClass::Exposed),
        ]);
        let mut outcome = complete_outcome(2)?;
        outcome.counts.candidate_line_count = 1;
        clear.analysis_outcome = Some(outcome);
        clear.summary = Summary {
            probes: 2,
            findings: 2,
            exposed: 2,
            ..Summary::default()
        };
        let (state, _) = start_here_lines(&clear);
        assert_eq!(state, ALL_CLEAR_STATE);
        let line = summary_of(&clear);
        assert!(
            line.starts_with("Summary: 2 changed behaviors checked on 1 candidate line: "),
            "shared line must be named; got: {line}"
        );
        assert!(
            line.contains("No test gap: 2 listed, 0 suppressed by your settings")
                && !line.contains("found"),
            "all-clear Summary must not say found; got: {line}"
        );
        // Preview language: every finding reads noticed, but State keeps its
        // advisory wording, so the Summary must keep `found` too (review of
        // #15593: the first cut said "No test gap" here).
        let mut preview = clear.clone();
        for finding in &mut preview.findings {
            finding.language_status = Some(LanguageStatus::Preview);
        }
        let (state, _) = start_here_lines(&preview);
        assert_ne!(state, ALL_CLEAR_STATE);
        let line = summary_of(&preview);
        assert!(
            line.contains("2 found, 0 suppressed by your settings")
                && !line.contains("No test gap"),
            "preview Summary must not claim the all-clear State withholds; got: {line}"
        );
        // Gap: the same shape with one finding not noticed keeps `found` and
        // State does not claim the all-clear.
        let mut gap = test_output(vec![
            finding_at("finding:a", "src/lib.rs", ExposureClass::WeaklyExposed),
            finding_at("finding:b", "src/lib.rs", ExposureClass::Exposed),
        ]);
        let mut outcome = complete_outcome(2)?;
        outcome.counts.candidate_line_count = 2;
        gap.analysis_outcome = Some(outcome);
        gap.summary = Summary {
            probes: 2,
            findings: 2,
            exposed: 1,
            weakly_exposed: 1,
            ..Summary::default()
        };
        let (state, _) = start_here_lines(&gap);
        assert_ne!(state, ALL_CLEAR_STATE);
        let line = summary_of(&gap);
        assert!(
            line.starts_with("Summary: 2 changed behaviors checked: ")
                && line.contains("2 found, 0 suppressed by your settings"),
            "gap Summary keeps `found` and omits the line note; got: {line}"
        );
        Ok(())
    }

    /// #14080 negative control: one finding of another class, even one that is
    /// never selected (base-side evidence), withholds the all-clear wording
    /// and is counted on the action line.
    #[test]
    fn all_clear_wording_is_withheld_when_another_finding_is_not_noticed() -> Result<(), String> {
        let mut base_side = finding_at(
            "finding:base",
            "src/lib.rs",
            ExposureClass::ReachableUnrevealed,
        );
        base_side.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
        let mut unknown_base = finding_at(
            "finding:base-unknown",
            "src/lib.rs",
            ExposureClass::StaticUnknown,
        );
        unknown_base.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
        let mut output = test_output(vec![
            finding_at("finding:a", "src/lib.rs", ExposureClass::Exposed),
            base_side,
        ]);
        output.analysis_outcome = Some(complete_outcome(2)?);
        let (state, action) = start_here_lines(&output);
        assert_eq!(state, NARROW_STATE);
        assert_eq!(
            action,
            "  Safe next action: none for this change; a test appears to notice it. 1 other finding did not read as noticed; see below. This is a static reading of the code, not a test run"
        );

        output.findings.push(unknown_base);
        output.analysis_outcome = Some(complete_outcome(3)?);
        let (state, action) = start_here_lines(&output);
        assert_eq!(state, NARROW_STATE);
        assert_eq!(
            action,
            "  Safe next action: none for this change; a test appears to notice it. 2 other findings did not read as noticed; see below. This is a static reading of the code, not a test run"
        );
        Ok(())
    }

    /// #14080 negative control: the all-clear wording needs a complete
    /// analysis outcome. An absent or incomplete one keeps the narrow wording
    /// even when every finding reads `exposed`.
    #[test]
    fn all_clear_wording_needs_a_complete_analysis_outcome() -> Result<(), String> {
        let mut output = test_output(vec![finding_at(
            "finding:a",
            "src/lib.rs",
            ExposureClass::Exposed,
        )]);
        assert_eq!(
            start_here_lines(&output),
            (NARROW_STATE.to_string(), NARROW_ACTION.to_string())
        );

        let mut incomplete = complete_outcome(1)?;
        incomplete.kind = crate::analysis_outcome::AnalysisOutcomeKind::PartialWithLimitations;
        output.analysis_outcome = Some(incomplete);
        assert_eq!(
            start_here_lines(&output),
            (NARROW_STATE.to_string(), NARROW_ACTION.to_string())
        );

        output.analysis_outcome = Some(complete_outcome(1)?);
        assert_eq!(
            start_here_lines(&output),
            (ALL_CLEAR_STATE.to_string(), ALL_CLEAR_ACTION.to_string())
        );
        Ok(())
    }

    /// #14080 negative control: the all-clear wording follows the shared
    /// verification owner, so a working tree ripr did not analyze withholds
    /// it even when every finding reads `exposed`.
    #[test]
    fn all_clear_wording_follows_the_shared_verification_verdict() -> Result<(), String> {
        let mut output = test_output(vec![finding_at(
            "finding:a",
            "src/lib.rs",
            ExposureClass::Exposed,
        )]);
        output.analysis_outcome = Some(complete_outcome(1)?);
        output.unanalyzed_working_tree = true;
        assert!(!output.verification().is_complete());
        assert_eq!(
            start_here_lines(&output),
            (NARROW_STATE.to_string(), NARROW_ACTION.to_string())
        );
        output.unanalyzed_working_tree = false;
        assert!(output.verification().is_complete());
        assert_eq!(
            start_here_lines(&output),
            (ALL_CLEAR_STATE.to_string(), ALL_CLEAR_ACTION.to_string())
        );
        Ok(())
    }

    /// #14080 negative control: a finding withheld by an owner opt-out was not
    /// judged, so the run is not an all-clear even when every finding class
    /// reads `exposed`.
    #[test]
    fn all_clear_wording_is_withheld_when_a_finding_is_withheld() -> Result<(), String> {
        let mut output = test_output(vec![
            finding_at("finding:a", "src/lib.rs", ExposureClass::Exposed),
            finding_at("finding:withheld", "src/pricing.rs", ExposureClass::Exposed),
        ]);
        output.analysis_outcome = Some(complete_outcome(2)?);
        output.owner_opt_outs = vec![crate::analysis::owner_opt_out::OwnerOptOut {
            finding_id: "finding:withheld".to_string(),
            owner: "shipping_cents".to_string(),
            reason: crate::analysis::owner_opt_out::OwnerOptOutReason::MutantsSkip,
            scope: crate::analysis::owner_opt_out::OwnerOptOutScope::Fn,
            scope_label: String::new(),
        }];
        assert_eq!(
            start_here_lines(&output),
            (NARROW_STATE.to_string(), NARROW_ACTION.to_string())
        );
        Ok(())
    }

    /// #14266: two candidates equal on every evidence key through
    /// confidence order by exposure class, not by file path. The weaker
    /// class sorts first by path and is listed first, so neither path order
    /// nor insertion order can masquerade as ranking.
    #[test]
    fn start_here_breaks_an_evidence_tie_by_class_before_path() {
        let mut weak = finding_at(
            "finding:weak",
            "src/a_analysis.rs",
            ExposureClass::WeaklyExposed,
        );
        let mut gap = finding_at(
            "finding:unrevealed",
            "src/z_provider.rs",
            ExposureClass::ReachableUnrevealed,
        );
        for finding in [&mut weak, &mut gap] {
            finding.recommended_next_step = Some("inspect the related test".to_string());
            finding.confidence = 0.66;
        }
        let output = test_output(vec![weak.clone(), gap.clone()]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:unrevealed")
        );

        // Discriminating control: a higher-confidence weak gap still leads,
        // so class only breaks a tie and does not override earlier keys.
        weak.confidence = 0.9;
        let output = test_output(vec![gap, weak]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:weak")
        );
    }

    /// #14266 item 2: an advisory next step on a static-limited finding is
    /// not a repair route (the screen never prints one for it), so it does
    /// not lift the unknown over a gap that has no route either. The unknown
    /// sorts first by path, is listed first and has the higher confidence.
    #[test]
    fn start_here_does_not_rank_an_unprintable_route_as_a_repair_route() {
        let mut unknown = finding_at(
            "finding:unknown",
            "src/a_analysis.rs",
            ExposureClass::PropagationUnknown,
        );
        unknown.recommended_next_step =
            Some("The indexed related tests do not establish a call".to_string());
        unknown.confidence = 0.9;
        let mut gap = finding_at(
            "finding:unrevealed",
            "src/z_provider.rs",
            ExposureClass::ReachableUnrevealed,
        );
        gap.confidence = 0.5;
        let output = test_output(vec![unknown.clone(), gap.clone()]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:unrevealed")
        );

        // Discriminating control: a next step on a finding that is not
        // static-limited still counts as a route and still leads.
        let mut routed = finding_at(
            "finding:routed-weak",
            "src/a_analysis.rs",
            ExposureClass::WeaklyExposed,
        );
        routed.recommended_next_step = Some("strengthen the assertion".to_string());
        routed.confidence = 0.9;
        let output = test_output(vec![routed, gap]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:routed-weak")
        );
    }

    /// A related test with the given relation, in the decision set.
    fn related_by(
        name: &str,
        reason: crate::domain::RelationReason,
        confidence: Option<crate::domain::RelationConfidence>,
    ) -> crate::domain::RelatedTest {
        crate::domain::RelatedTest {
            name: name.to_string(),
            file: PathBuf::from("tests/version.rs"),
            line: 10,
            oracle: None,
            oracle_kind: crate::domain::OracleKind::Unknown,
            oracle_strength: crate::domain::OracleStrength::Unknown,
            relation_reason: Some(reason),
            relation_confidence: confidence,
            miss: Some(crate::domain::RelatedTestMiss::NoCallPath),
            role: crate::domain::RelatedTestRole::Contributing,
            miss_support: None,
        }
    }

    /// #14734 (semver `ce1fef1`): a related test linked only by a shared
    /// name token is advisory, so it does not lift a lower-confidence
    /// unknown over the diff's higher-confidence one. The weakly linked
    /// finding is listed first so insertion order cannot pass for ranking.
    #[test]
    fn start_here_does_not_rank_a_name_token_link_as_a_related_test() {
        use crate::domain::{RelationConfidence, RelationReason};
        let mut literal = finding_at(
            "finding:literal",
            "src/error.rs",
            ExposureClass::StaticUnknown,
        );
        literal.confidence = 0.3;
        literal.related_tests = vec![related_by(
            "test_digit_after_wildcard",
            RelationReason::WeakTokenSubstring,
            Some(RelationConfidence::Low),
        )];
        let mut predicate = finding_at(
            "finding:predicate",
            "src/error.rs",
            ExposureClass::InfectionUnknown,
        );
        predicate.confidence = 0.43;
        for finding in [&mut literal, &mut predicate] {
            finding.recommended_next_step = Some("inspect the change".to_string());
        }
        let selected = |findings: Vec<Finding>| {
            let output = test_output(findings);
            select_human_triage(&output, &RiprConfig::default())
                .selected
                .map(|finding| finding.id.clone())
        };
        assert_eq!(
            selected(vec![literal.clone(), predicate.clone()]),
            Some("finding:predicate".to_string())
        );

        // Fixture-helper affinity is the other `Low` relation and is advisory
        // too.
        literal.related_tests = vec![related_by(
            "test_digit_after_wildcard",
            RelationReason::FixtureOwnerAffinity,
            Some(RelationConfidence::Low),
        )];
        assert_eq!(
            selected(vec![literal.clone(), predicate.clone()]),
            Some("finding:predicate".to_string())
        );

        // `Opaque` ranks below `Low`, so a stored row carrying it does not
        // count either.
        literal.related_tests = vec![related_by(
            "test_digit_after_wildcard",
            RelationReason::SameTestFile,
            Some(RelationConfidence::Opaque),
        )];
        assert_eq!(
            selected(vec![literal.clone(), predicate.clone()]),
            Some("finding:predicate".to_string())
        );

        // A `Medium` relation (same test file) still counts as a related test.
        literal.related_tests = vec![related_by(
            "test_digit_after_wildcard",
            RelationReason::SameTestFile,
            Some(RelationConfidence::Medium),
        )];
        assert_eq!(
            selected(vec![predicate.clone(), literal.clone()]),
            Some("finding:literal".to_string())
        );

        // Discriminating control: a test the analyzer links through a call
        // keeps its lead over a higher-confidence finding with no test.
        literal.related_tests = vec![related_by(
            "test_digit_after_wildcard",
            RelationReason::HelperOwnerCall,
            Some(RelationConfidence::High),
        )];
        assert_eq!(
            selected(vec![predicate.clone(), literal.clone()]),
            Some("finding:literal".to_string())
        );

        // A row from an older artifact carries no relation confidence and
        // still counts, as before.
        literal.related_tests = vec![related_by(
            "test_digit_after_wildcard",
            RelationReason::WeakTokenSubstring,
            None,
        )];
        assert_eq!(
            selected(vec![predicate, literal]),
            Some("finding:literal".to_string())
        );
    }

    /// #14266 item 2: static-limited findings share one tier, so the
    /// evidence keys still order them among themselves. A `no_static_path`
    /// finding sorts first by path, is listed first and has the better class
    /// rank, but the unknown carries a gap identity and wins on that key.
    #[test]
    fn start_here_orders_static_limited_findings_by_evidence_not_class() {
        let mut no_path = finding_at(
            "finding:no-path",
            "src/a_display.rs",
            ExposureClass::NoStaticPath,
        );
        no_path.recommended_next_step = Some("Tests cannot close this limitation".to_string());
        let mut unknown = finding_at(
            "finding:unknown-with-gap",
            "src/z_impls.rs",
            ExposureClass::InfectionUnknown,
        );
        unknown.recommended_next_step = Some("Open the related test".to_string());
        unknown.canonical_gap = Some(FindingCanonicalGap {
            id: "gap:rust:src/z_impls.rs:cmp:return_value".to_string(),
            language: "rust".to_string(),
            file: "src/z_impls.rs".to_string(),
            owner: "cmp".to_string(),
            behavior_kind: "return_value".to_string(),
            probe_kind: "return_value".to_string(),
            normalized_discriminator: "let_some_rhs".to_string(),
        });
        for finding in [&mut no_path, &mut unknown] {
            finding.confidence = 0.45;
        }
        let output = test_output(vec![no_path.clone(), unknown.clone()]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:unknown-with-gap")
        );

        // Control: with equal evidence the class tie-break still puts the
        // no-path finding first, so the tier does not reverse class order.
        unknown.canonical_gap = None;
        let output = test_output(vec![unknown, no_path]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:no-path")
        );
    }

    /// #9346: the same preference covers a weak production gap.
    #[test]
    fn start_here_prefers_weak_production_over_unknown_test_file() {
        let test_unknown = finding_at(
            "finding:test-unknown",
            "tests/pricing.rs",
            ExposureClass::StaticUnknown,
        );
        let production = finding_at(
            "finding:production",
            "src/lib.rs",
            ExposureClass::WeaklyExposed,
        );
        let output = test_output(vec![test_unknown, production]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:production")
        );
        assert_eq!(triage.state, HumanTriageState::TopGap);
    }

    /// #9346: with no decisive production verdict the limitation headline
    /// stays: a production unknown is selected over a test-file unknown,
    /// and a lone test-file unknown still leads.
    #[test]
    fn start_here_keeps_static_limited_when_all_probes_are_unknown() {
        let test_unknown = finding_at(
            "finding:test-unknown",
            "tests/pricing.rs",
            ExposureClass::StaticUnknown,
        );
        let production_unknown = finding_at(
            "finding:production-unknown",
            "src/lib.rs",
            ExposureClass::StaticUnknown,
        );
        let output = test_output(vec![test_unknown, production_unknown]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:production-unknown")
        );
        assert_eq!(triage.state, HumanTriageState::StaticLimited);

        let output = test_output(vec![finding_at(
            "finding:test-unknown",
            "tests/pricing.rs",
            ExposureClass::StaticUnknown,
        )]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(triage.state, HumanTriageState::StaticLimited);
    }

    /// #9346: file role leads the ranking, so a production unknown is
    /// never demoted below a decisive test-file finding.
    #[test]
    fn start_here_does_not_demote_production_unknown_below_test_decisive() {
        let test_decisive = finding_at(
            "finding:test-decisive",
            "tests/pricing.rs",
            ExposureClass::WeaklyExposed,
        );
        let production_unknown = finding_at(
            "finding:production-unknown",
            "src/lib.rs",
            ExposureClass::StaticUnknown,
        );
        let output = test_output(vec![test_decisive, production_unknown]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:production-unknown")
        );
        assert_eq!(triage.state, HumanTriageState::StaticLimited);
    }

    /// #9346 (same-owner): the live witness shape — a whole-function
    /// `static_unknown` at the signature line and a decisive predicate
    /// probe on the next line, both for the same production function.
    /// The decisive probe leads; the unknown is listed first so insertion
    /// order cannot masquerade as ranking.
    #[test]
    fn start_here_prefers_same_owner_exposed_over_production_static_unknown() {
        let unknown = finding_for_owner(
            "finding:fn-unknown",
            "src/lib.rs",
            1,
            ExposureClass::StaticUnknown,
            "discount_cents",
        );
        let decisive = finding_for_owner(
            "finding:line-decisive",
            "src/lib.rs",
            2,
            ExposureClass::Exposed,
            "discount_cents",
        );
        let output = test_output(vec![unknown, decisive]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:line-decisive")
        );
        assert_eq!(triage.state, HumanTriageState::NoActionableGap);
        let mut out = String::new();
        render_human_triage(
            &mut out,
            &triage,
            &output,
            &RiprConfig::default(),
            None,
            CheckDiffProvenance::CommittedHistory,
        );
        assert!(
            !out.contains("ripr cannot tell from reading the code"),
            "{out}"
        );
        assert!(out.contains("src/lib.rs"), "{out}");
    }

    /// #9346 (same-owner): every unknown class is shadowed by a weak
    /// decisive sibling on the same owner.
    #[test]
    fn start_here_prefers_same_owner_weak_over_production_unknowns() {
        for unknown_class in [
            ExposureClass::StaticUnknown,
            ExposureClass::InfectionUnknown,
            ExposureClass::PropagationUnknown,
        ] {
            let unknown = finding_for_owner(
                "finding:fn-unknown",
                "src/lib.rs",
                1,
                unknown_class.clone(),
                "discount_cents",
            );
            let decisive = finding_for_owner(
                "finding:line-decisive",
                "src/lib.rs",
                2,
                ExposureClass::WeaklyExposed,
                "discount_cents",
            );
            let output = test_output(vec![unknown, decisive]);
            let triage = select_human_triage(&output, &RiprConfig::default());
            assert_eq!(
                triage.selected.map(|finding| finding.id.as_str()),
                Some("finding:line-decisive"),
                "{unknown_class:?} must be shadowed by its same-owner weak sibling"
            );
            assert_eq!(triage.state, HumanTriageState::TopGap);
        }
    }

    /// #9346 (same-owner): shadowing is scoped to the owner — a decisive
    /// verdict on a different function does not demote this function's
    /// production unknown.
    #[test]
    fn start_here_keeps_production_unknown_when_decisive_is_different_owner() {
        let unknown = finding_for_owner(
            "finding:fn-unknown",
            "src/lib.rs",
            1,
            ExposureClass::StaticUnknown,
            "discount_cents",
        );
        let other = finding_for_owner(
            "finding:other-decisive",
            "src/lib.rs",
            9,
            ExposureClass::Exposed,
            "tax_cents",
        );
        let output = test_output(vec![other, unknown]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:fn-unknown")
        );
        assert_eq!(triage.state, HumanTriageState::StaticLimited);
    }

    /// #9346 (same-owner): a lone production unknown keeps leading with
    /// the limitation state.
    #[test]
    fn start_here_keeps_static_limited_for_lone_production_unknown() {
        let output = test_output(vec![finding_for_owner(
            "finding:fn-unknown",
            "src/lib.rs",
            1,
            ExposureClass::StaticUnknown,
            "discount_cents",
        )]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:fn-unknown")
        );
        assert_eq!(triage.state, HumanTriageState::StaticLimited);
    }

    /// #9346 (same-owner): an unknown that names its owner only through
    /// the canonical gap is still shadowed by a decisive sibling whose
    /// identity comes from `probe.owner`.
    #[test]
    fn start_here_shadows_unknown_named_only_by_canonical_gap() {
        let mut unknown = finding_for_owner(
            "finding:fn-unknown",
            "src/lib.rs",
            1,
            ExposureClass::StaticUnknown,
            "discount_cents",
        );
        unknown.probe.owner = None;
        unknown.canonical_gap = Some(FindingCanonicalGap {
            id: "gap:rust:src/lib.rs:discount_cents:static_unknown".to_string(),
            language: "rust".to_string(),
            file: "src/lib.rs".to_string(),
            owner: "discount_cents".to_string(),
            behavior_kind: "static_unknown".to_string(),
            probe_kind: "static_unknown".to_string(),
            normalized_discriminator: "pub_fn_discount_cents".to_string(),
        });
        let decisive = finding_for_owner(
            "finding:line-decisive",
            "src/lib.rs",
            2,
            ExposureClass::Exposed,
            "discount_cents",
        );
        let output = test_output(vec![unknown, decisive]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:line-decisive")
        );
        assert_eq!(triage.state, HumanTriageState::NoActionableGap);
    }

    /// #9346 review (same-behavior): a production finding whose probe
    /// carries its changed behavior (family, changed line, and the
    /// before/after delta the diff producer recorded), so an independent
    /// edit can name its own changed behavior, unlike the whole-function
    /// fallback unknown whose delta is absent or behavior-neutral.
    fn finding_with_change(
        id: &str,
        line: usize,
        class: ExposureClass,
        family: ProbeFamily,
        before: &str,
        after: &str,
        discriminator: &str,
    ) -> Finding {
        let mut finding = finding_for_owner(id, "src/lib.rs", line, class, "price");
        finding.probe.family = family;
        finding.probe.expression = after.to_string();
        finding.probe.before = Some(before.to_string());
        finding.probe.after = Some(after.to_string());
        finding.canonical_gap = Some(FindingCanonicalGap {
            id: format!("gap:rust:src/lib.rs:price:{discriminator}"),
            language: "rust".to_string(),
            file: "src/lib.rs".to_string(),
            owner: "price".to_string(),
            behavior_kind: discriminator.to_string(),
            probe_kind: finding.probe.family.as_str().to_string(),
            normalized_discriminator: discriminator.to_string(),
        });
        finding
    }

    /// #9346 review: two independent edits in one function — a changed
    /// signature type bound (its own unknown probe, on the signature
    /// line, with a substantive before/after) and an observed predicate
    /// change (decisive probe, body line, different discriminator).
    /// Owner identity alone must not shadow the bound's unknown: it
    /// still leads, with its limitation state, because the decisive
    /// verdict never examined the bound change.
    #[test]
    fn start_here_keeps_unknown_for_independent_edit_in_same_function() {
        let bound_unknown = finding_with_change(
            "finding:bound-unknown",
            1,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            "pub fn price<T: Copy>(amount: i32) -> i32 {",
            "pub fn price<T: Clone>(amount: i32) -> i32 {",
            "pub_fn_price<t_clone>amount_i32",
        );
        let decisive = finding_with_change(
            "finding:predicate-decisive",
            2,
            ExposureClass::Exposed,
            ProbeFamily::Predicate,
            "amount >= threshold",
            "amount > threshold",
            "amount==threshold",
        );
        let output = test_output(vec![decisive, bound_unknown]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:bound-unknown")
        );
        assert_eq!(triage.state, HumanTriageState::StaticLimited);
        let mut out = String::new();
        render_human_triage(
            &mut out,
            &triage,
            &output,
            &RiprConfig::default(),
            None,
            CheckDiffProvenance::CommittedHistory,
        );
        assert!(
            out.contains("ripr cannot tell from reading the code whether tests would notice this"),
            "{out}"
        );
    }

    /// #9346 review: the witnessed whole-function shape with an explicit
    /// recorded delta — the signature line is re-added unchanged
    /// (before == after), so the unknown names no distinct change and
    /// the decisive predicate verdict on the line below still leads.
    #[test]
    fn start_here_shadows_whole_function_unknown_with_unchanged_signature_delta() {
        let signature = "pub fn price(amount: i32) -> i32 {";
        let whole_fn_unknown = finding_with_change(
            "finding:fn-unknown",
            1,
            ExposureClass::StaticUnknown,
            ProbeFamily::StaticUnknown,
            signature,
            signature,
            "pub_fn_price_amount_i32",
        );
        let decisive = finding_with_change(
            "finding:predicate-decisive",
            2,
            ExposureClass::Exposed,
            ProbeFamily::Predicate,
            "amount >= threshold",
            "amount > threshold",
            "amount==threshold",
        );
        let output = test_output(vec![whole_fn_unknown, decisive]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:predicate-decisive")
        );
        assert_eq!(triage.state, HumanTriageState::NoActionableGap);
    }

    /// #9346 review: a decisive verdict on the very changed line and
    /// behavior subject an unknown probe names shadows that unknown,
    /// even though the unknown carries a substantive delta.
    #[test]
    fn start_here_shadows_unknown_when_decisive_covers_same_changed_line() {
        let unknown = finding_with_change(
            "finding:line-unknown",
            2,
            ExposureClass::InfectionUnknown,
            ProbeFamily::Predicate,
            "amount >= threshold",
            "amount > threshold",
            "amount==threshold",
        );
        let decisive = finding_with_change(
            "finding:line-decisive",
            2,
            ExposureClass::WeaklyExposed,
            ProbeFamily::Predicate,
            "amount >= threshold",
            "amount > threshold",
            "amount==threshold",
        );
        let output = test_output(vec![unknown, decisive]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:line-decisive")
        );
        assert_eq!(triage.state, HumanTriageState::TopGap);
    }

    /// #9346 review: `[analysis] production_like_targets` opts a file
    /// under `tests/` into production-like treatment, so its findings
    /// rank as production here exactly as the producer seeded them —
    /// a lone opted-in unknown leads, where the same file un-opted
    /// would rank as test evidence behind the production verdict.
    #[test]
    fn start_here_ranks_production_like_opted_in_test_file_as_production() {
        let opted_in_unknown = finding_at(
            "finding:opted-in-unknown",
            "tests/harness.rs",
            ExposureClass::StaticUnknown,
        );
        let production = finding_at("finding:production", "src/lib.rs", ExposureClass::Exposed);
        let output = test_output(vec![production, opted_in_unknown]);

        let mut config = RiprConfig::default();
        config
            .analysis
            .production_like_targets
            .insert(PathBuf::from("tests/harness.rs"));
        let triage = select_human_triage(&output, &config);
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:opted-in-unknown")
        );
        assert_eq!(triage.state, HumanTriageState::StaticLimited);

        // Control: without the opt-in the same pair keeps the existing
        // production-over-test-evidence order.
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:production")
        );
    }

    /// #9346 review: repository automation (`xtask/src/**`) seeds diff
    /// probes as reviewed behavior (`seeds_diff_probes`), so it ranks
    /// in its own tier — ahead of test evidence, behind ordinary
    /// production — instead of as ordinary test evidence.
    #[test]
    fn start_here_ranks_repo_automation_between_production_and_test_evidence() {
        let test_decisive = finding_at(
            "finding:test-decisive",
            "tests/pricing.rs",
            ExposureClass::WeaklyExposed,
        );
        let automation_unknown = finding_at(
            "finding:automation-unknown",
            "xtask/src/main.rs",
            ExposureClass::StaticUnknown,
        );
        let output = test_output(vec![test_decisive, automation_unknown]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:automation-unknown")
        );
        assert_eq!(triage.state, HumanTriageState::StaticLimited);

        // The tier is not ordinary production: a production verdict
        // still leads over the automation unknown.
        let production = finding_at("finding:production", "src/lib.rs", ExposureClass::Exposed);
        let automation_unknown = finding_at(
            "finding:automation-unknown",
            "xtask/src/main.rs",
            ExposureClass::StaticUnknown,
        );
        let output = test_output(vec![automation_unknown, production]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:production")
        );
        assert_eq!(triage.state, HumanTriageState::NoActionableGap);
    }

    #[test]
    fn hidden_bullets_stay_unlabeled_when_the_set_is_single_category() {
        // A single-category omitted set keeps the legacy bullet: the count
        // line already names the one category that applies.
        let top = super::super::tests::sample_finding();
        let mut omitted = super::super::tests::sample_finding();
        omitted.id = "finding:omitted".to_string();
        omitted.probe.id = ProbeId("finding:omitted".to_string());
        omitted.probe.location = SourceLocation::new("src/lib.rs", 21, 1);
        let output = super::super::tests::bounded_output_with_findings(vec![top, omitted]);
        let rendered = super::super::render(&output);
        // Exactly one omitted bullet, and no per-bullet currentness label:
        // the count line already named the single category.
        assert_eq!(rendered.matches("\n    - src/").count(), 1, "{rendered}");
        assert!(
            !rendered.contains("(weak, lower-priority candidate)"),
            "{rendered}"
        );
        assert!(!rendered.contains("(weak, base-side)"), "{rendered}");
        assert!(
            !rendered.contains("(weak, unresolved currentness)"),
            "{rendered}"
        );
    }

    #[test]
    fn multi_comparison_predicate_names_the_condition_and_boundary_rows() {
        // #13790: the Missing check names a several-comparison predicate.
        let missing = ["A strong Python oracle reaches `discount`, but static evidence does not place a related test input at the changed predicate boundary. The changed predicate `rate < 0 or rate >= 1` holds 2 relational comparisons; static evidence cannot establish which boundary a related test call pins.".to_string()];
        let predicate = multi_comparison_predicate(&missing);
        assert_eq!(
            predicate,
            Some(MultiComparisonPredicate {
                condition: "rate < 0 or rate >= 1".to_string(),
                comparisons: 2,
            })
        );
        let Some(predicate) = predicate else {
            return;
        };
        assert_eq!(
            predicate.manual_test_shape(),
            "add one test row per boundary (`rate == 0`, `rate == 1`)"
        );
        // A chained comparison yields both boundaries, literal on the right.
        let chained = MultiComparisonPredicate {
            condition: "0 <= rate < 1".to_string(),
            comparisons: 2,
        };
        assert_eq!(
            chained.manual_test_shape(),
            "add one test row per boundary (`rate == 0`, `rate == 1`)"
        );
        // An operand that is not a plain name or literal keeps the shape only.
        let computed = MultiComparisonPredicate {
            condition: "len(xs) > 0 and x < limit(y)".to_string(),
            comparisons: 2,
        };
        assert_eq!(
            computed.manual_test_shape(),
            "add one test row per boundary of the predicate"
        );
        // A mixed predicate with an equality term the producer did not
        // count keeps the shape only (no extra `x == 1` row).
        let mixed = MultiComparisonPredicate {
            condition: "x < 0 or x != 1 or x >= 2".to_string(),
            comparisons: 2,
        };
        assert_eq!(
            mixed.manual_test_shape(),
            "add one test row per boundary of the predicate"
        );
        // Rows that disagree with the counted comparisons keep the shape only.
        let miscounted = MultiComparisonPredicate {
            condition: "rate < 0 or rate >= 1".to_string(),
            comparisons: 3,
        };
        assert_eq!(
            miscounted.manual_test_shape(),
            "add one test row per boundary of the predicate"
        );
        // Other Missing checks, a single comparison and a computed operand
        // are not this shape.
        assert_eq!(
            multi_comparison_predicate(&["The changed predicate `x < limit(y)` compares a computed operand; static evidence cannot establish that a related test call pins its boundary".to_string()]),
            None
        );
        assert_eq!(
            multi_comparison_predicate(&[
                "The changed predicate `x < 1` holds 1 relational comparisons".to_string()
            ]),
            None
        );
        assert_eq!(multi_comparison_predicate(&[]), None);
    }

    #[test]
    fn unresolved_boundary_operand_names_the_unbindable_side() {
        // #11103: the boundary decline names the equality in the Missing
        // check but one side reads `values: unresolved`.
        assert_eq!(
            unresolved_boundary_operand(&["A strong Python oracle reaches `discounted_total`, but static evidence does not place a related test input at the changed predicate boundary. No strong related test call places amount equal to DISCOUNT_THRESHOLD; observed amount values: 20000, 5000; observed DISCOUNT_THRESHOLD values: unresolved.".to_string()]),
            Some("DISCOUNT_THRESHOLD".to_string())
        );
        // Other weak shapes keep the generic line.
        assert_eq!(
            unresolved_boundary_operand(&["Only heuristic Python test links were found for `owner`; verify the suggested test location.".to_string()]),
            None
        );
        assert_eq!(unresolved_boundary_operand(&[]), None);
    }

    #[test]
    fn preview_safe_action_names_the_unbindable_boundary_operand() {
        // #11103: fail-closed decline, specific wording.
        let mut finding = test_finding("finding:boundary-decline");
        finding.class = ExposureClass::WeaklyExposed;
        finding.language = Some(LanguageId::Python);
        finding.language_status = Some(LanguageStatus::Preview);
        finding.missing = vec!["A strong Python oracle reaches `discounted_total`, but static evidence does not place a related test input at the changed predicate boundary. No strong related test call places amount equal to DISCOUNT_THRESHOLD; observed amount values: 20000; observed DISCOUNT_THRESHOLD values: unresolved.".to_string()];
        let action = python_preview_safe_action(&finding, false);
        assert!(
            action.contains("static evidence cannot bind `DISCOUNT_THRESHOLD` to a test input, so the boundary equality cannot become a repair target"),
            "{action}"
        );
        assert!(
            !action.contains("names no concrete missing check"),
            "{action}"
        );
        // #10990: the unresolved-call boundary decline gets its own plain
        // wording instead of the generic line.
        let mut unresolved_call = test_finding("finding:unresolved-call-decline");
        unresolved_call.class = ExposureClass::WeaklyExposed;
        unresolved_call.language = Some(LanguageId::Python);
        unresolved_call.language_status = Some(LanguageStatus::Preview);
        unresolved_call.missing = vec!["A strong Python oracle reaches `f`, but static evidence does not place a related test input at the changed predicate boundary. Some strong related calls have unresolved inputs, so static evidence cannot determine whether they reach the changed boundary of `x >= y`".to_string()];
        let unresolved_action = python_preview_safe_action(&unresolved_call, false);
        assert!(
            unresolved_action
                .contains("static evidence cannot place every strong related test input"),
            "{unresolved_action}"
        );
        assert!(
            !unresolved_action.contains("names no concrete missing check"),
            "{unresolved_action}"
        );
        // A weak finding without the unresolved-operand shape keeps the
        // generic line.
        let mut generic = test_finding("finding:generic-decline");
        generic.class = ExposureClass::WeaklyExposed;
        generic.language = Some(LanguageId::Python);
        generic.language_status = Some(LanguageStatus::Preview);
        let generic_action = python_preview_safe_action(&generic, false);
        assert!(
            generic_action.contains("static evidence names no concrete missing check"),
            "{generic_action}"
        );
    }

    fn unreferenced_owner_finding(id: &str) -> Finding {
        let mut finding = finding_at(id, "src/lib.rs", ExposureClass::NoStaticPath);
        finding.ripr.reach = StageEvidence::new(
            StageState::No,
            Confidence::Medium,
            format!(
                "No related test reaches levy {}",
                crate::domain::UNREFERENCED_IN_WORKSPACE
            ),
        );
        finding
    }

    /// #14919: an owner nothing in the workspace names is a test gap on the
    /// human and JSON surfaces too, so `Start here` and the canonical next
    /// action pick it over a genuine static limit, as `--format agent` does.
    #[test]
    fn unreferenced_owner_is_a_top_gap_not_a_static_limit() {
        let unreferenced = unreferenced_owner_finding("finding:unreferenced");
        assert!(unreferenced.is_unreferenced_no_static_path());
        assert!(!is_static_limited(&unreferenced));
        let limited = finding_at(
            "finding:limited",
            "src/lib.rs",
            ExposureClass::StaticUnknown,
        );
        assert!(is_static_limited(&limited));
        let output = test_output(vec![limited, unreferenced]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(triage.state, HumanTriageState::TopGap);
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:unreferenced")
        );
        assert_eq!(
            check_case_for_triage(&triage, &output),
            NextActionCheckCase::TopGap
        );
    }

    /// #14919 review: an unreferenced owner prints no repair route, so its
    /// advisory next step must not lift it over a gap whose route prints.
    #[test]
    fn unreferenced_owner_ranks_behind_a_routed_gap() {
        let mut unreferenced = unreferenced_owner_finding("finding:unreferenced");
        unreferenced.recommended_next_step = Some("add a test that calls levy".to_string());
        unreferenced.confidence = 0.9;
        let mut routed = finding_at(
            "finding:routed",
            "src/lib.rs",
            ExposureClass::ReachableUnrevealed,
        );
        routed.recommended_next_step = Some("assert the exact result".to_string());
        routed.confidence = 0.3;
        assert!(!has_ranked_repair_route(&unreferenced));
        assert!(has_ranked_repair_route(&routed));
        let output = test_output(vec![unreferenced, routed]);
        let triage = select_human_triage(&output, &RiprConfig::default());
        assert_eq!(
            triage.selected.map(|finding| finding.id.as_str()),
            Some("finding:routed")
        );
    }

    /// Fail-closed: without every part of the producer's unreferenced proof
    /// a no-static-path finding stays a static limit on the human surface.
    #[test]
    fn ambiguous_no_static_path_stays_static_limited() {
        let mut no_marker = unreferenced_owner_finding("finding:no-marker");
        no_marker.ripr.reach.summary = "No related test reaches levy".to_string();
        let mut named_limit = unreferenced_owner_finding("finding:named-limit");
        named_limit.static_limit_kind =
            Some(crate::domain::StaticLimitKind::RustAssertionContextUnresolved);
        let mut unknown_reach = unreferenced_owner_finding("finding:unknown-reach");
        unknown_reach.ripr.reach.state = StageState::Unknown;
        let mut base_side = unreferenced_owner_finding("finding:base-side");
        base_side.source_currentness = SourceCurrentness::BaseDeleted;
        for finding in [no_marker, named_limit, unknown_reach, base_side] {
            assert!(!finding.is_unreferenced_no_static_path(), "{}", finding.id);
            assert!(is_static_limited(&finding), "{}", finding.id);
        }
        let mut lone = unreferenced_owner_finding("finding:lone");
        lone.ripr.reach.summary = "No related test reaches levy".to_string();
        let only_limited = test_output(vec![lone]);
        let triage = select_human_triage(&only_limited, &RiprConfig::default());
        assert_eq!(triage.state, HumanTriageState::StaticLimited);
    }
}
