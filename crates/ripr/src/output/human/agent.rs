//! `ripr check --format agent`: a compact, legend-free, line-oriented view of
//! the same triage the default human format prints (#11580).
//!
//! The report is a pure projection. Which finding is the top gap, whether the
//! run is limited, and which command to run next all come from the human
//! triage selector and the canonical next action; this module adds no
//! classification, ranking, or validator of its own. It only decides how much
//! of the already-selected evidence fits on a bounded line, so an agent can
//! read it for a few hundred bytes instead of the 1 KB human digest or the
//! 57-110 KB JSON document.
//!
//! Shape (one record per line, `|`-separated fields, no legend):
//!
//! ```text
//! #ripr agent static-advisory base=origin/main findings=6 gaps=2 exposed=4 weakly_exposed=2
//! weakly_exposed|src/lib.rs:404|major: self.major|missing=major: self.major|test=t1|id=probe:...
//! t1=tests/test_version.rs:254 test_next_minor exact_value `assert_eq!(next.minor, 3);`
//! next=ripr explain --root /repo probe:...
//! ```
//!
//! The last line is always `verify=complete|...`,
//! `verify=complete_with_limits|...|limits=` (#14821) or
//! `verify=refused|...|reason=` (#13516): the post-edit completion record, projected from the producer's
//! outcome and full summary counts, never from the displayed subset.
//!
//! Terminal states are one explicit line: `done=` when nothing is left to fix
//! from the test side, `stop=` when ripr cannot offer a test-side fix.
//! Explain drill-ins keep this format unless an explicit suppression policy
//! was applied. Policy-bearing reports retain the existing human route because
//! compact artifact replay cannot apply an explicit suppression policy.

use super::triage::{self, HumanTriage};
use crate::app::{CheckDiffProvenance, CheckOutput, FindingDrillIn};
use crate::config::RiprConfig;
use crate::domain::{
    ExposureClass, Finding, LanguageId, NextActionCheckCase, ProbeFamily, RelatedTest,
};
use crate::output::gap_vocabulary::existing_tests_not_followed;
use crate::output::next_action::render_next_action_plain_at_root;
use crate::output::path::repository_display_path;
use crate::output::python_repair_card::{
    manual_python_raw, python_repair_route, rooted_pytest_action,
};
use std::collections::BTreeMap;
use std::path::Path;

mod hidden_rows;

/// Suppressed-finding preview lines when an explicit `--suppression-policy`
/// ran (#13185). Further entries keep an exact omitted count.
pub(super) const MAX_SUPPRESSED_PREVIEW_LINES: usize = 5;
/// Policy-warning preview lines for the same explicit policy run (#13185).
pub(super) const MAX_POLICY_WARNING_LINES: usize = 3;

/// Gap lines printed when there are few gaps, before the explicit `+N more` line.
pub(super) const MIN_GAP_LINES: usize = 5;
/// Hard ceiling on printed gap lines, however large the diff (#13081). Sized so
/// a realistic report (long paths and ids, about 500 bytes per gap with its test
/// row) still fits the 6000-byte PR comment with `limits=` and `next=` intact.
pub(super) const MAX_GAP_LINES: usize = 10;

/// How many gap lines to print for `total` gaps: the floor, plus one line per
/// eight gaps, never above the ceiling. The `open=` path (unconfirmed findings)
/// deliberately stays at the floor. The order is still the triage
/// selector's; this only decides how far down that order the report reads.
pub(super) fn gap_line_budget(total: usize) -> usize {
    (MIN_GAP_LINES + total / 8).min(MAX_GAP_LINES)
}
/// The terminal line for limits with no named cause (#13238).
const UNTRACED_LIMIT_STOP: &str = "stop=ripr cannot tell from reading the code whether tests would notice; the documented route is a co-located test that reaches and observes the changed behavior; static advisory, not runtime proof\n";
/// The terminal line for retained findings of an incomplete run.
const INCOMPLETE_STOP: &str =
    "stop=analysis incomplete; retained findings are advisory, not a complete result\n";
/// #20302: the same limits before this diff adds a test that calls the
/// changed function. Non-terminal, so the documented loop writes that one
/// test instead of stopping with none.
const AWAITING_TEST_OPEN: &str = "open=ripr cannot tell from reading the code whether a test notices this change, and it sees no test added by this diff that calls the changed function directly; not a confirmed gap. Add one test that calls it directly, not through a helper or macro, on the changed line and asserts the exact result (for a changed condition, one input on each side), and confirm it fails when you break the line; the rows may stay limits, so no second check is needed; static advisory, not runtime proof\n";
/// #20302: the same limits once the completion verdict accepts them. The
/// route the untraced-limit stop names has been taken, so it is not repeated.
const ACCEPTED_LIMIT_STOP: &str = "stop=a test calls the changed function and asserts exact values, and ripr still cannot tell from reading the code whether it notices the change; these rows are analyzer limits, so finish and report them; static advisory, not runtime proof\n";
/// Character budget for the changed expression and the oracle text.
const FIELD_BUDGET: usize = 80;

pub(super) fn render(
    output: &CheckOutput,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) -> String {
    let mut out = render_report(output, config, drill_in, provenance);
    // #13516: the verification record is the last line, after every bounded
    // section, so external truncation can never leave a leading success marker.
    out.push_str(&verification_line(output));
    out.push('\n');
    out
}

/// The post-edit completion record for `ripr check --format agent` (#13516).
///
/// Formats [`CheckOutput::verification`], the app-owned completion verdict;
/// this renderer adds no completeness decision of its own. It is independent
/// of the triage `done=` terminal, which keeps its own meaning. Its counts are
/// the full `summary`, which the producer derives from the same finding set
/// as the header; they differ from the header only under a suppression
/// policy, where the header omits suppressed findings.
fn verification_line(output: &CheckOutput) -> String {
    let verdict = output.verification();
    let facts = format!(
        "outcome={}|findings={}|exposed={}",
        verdict.outcome.map_or("missing", |kind| kind.as_str()),
        verdict.findings,
        verdict.exposed
    );
    if verdict.is_complete() {
        return format!("verify=complete|{facts}");
    }
    // #14821: every unexposed finding is an analyzer limit no test edit can
    // close; the loop may finish, with the limits disclosed, not upgraded.
    if let Some(limits) = &verdict.closable_limits {
        let limits: Vec<String> = limits
            .iter()
            .map(|(class, count)| format!("{}:{count}", class.as_str()))
            .collect();
        return format!(
            "verify=complete_with_limits|{facts}|limits={}",
            limits.join(",")
        );
    }
    let reasons: Vec<&str> = verdict
        .refusals
        .iter()
        .map(|refusal| refusal.as_str())
        .collect();
    format!("verify=refused|{facts}|reason={}", reasons.join(","))
}

fn render_report(
    output: &CheckOutput,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) -> String {
    let triage = triage::select_human_triage(output, config);
    let considered: Vec<&Finding> = triage
        .selected
        .into_iter()
        .chain(triage.omitted.iter().copied())
        .collect();
    // Test-side gaps are independent of which finding triage selected.
    // A selected static-limited finding must not hide omitted weakly_exposed
    // or reachable_unrevealed work, or `stop=` would tell an agent to quit
    // while a test-side gap is still open (#11825).
    let gaps = gap_findings(&triage);
    // #13599: one producer-owned decision (the validated gap-bound repair
    // start) feeds the header, the terminal line, `next=` and the JSON
    // canonical action; it is never re-derived in this renderer.
    let mut incomplete_lines = String::new();
    let incomplete = render_incomplete_analysis(&mut incomplete_lines, output);
    // The start is offered only on the path that prints it: a preview-advisory
    // terminal in the limited-records state (no gap, no open-limited row, not
    // incomplete). The header token and `next=` both read this one value, so
    // `repairable=1` never appears beside a body that names no start.
    let repair_start = triage::gap_repair_start(triage.selected, drill_in).filter(|_| {
        !incomplete
            && gaps.is_empty()
            && open_limited_findings(&triage).is_empty()
            && !limited_record_findings(&triage).is_empty()
            && triage::check_case_for_triage(&triage, output)
                == NextActionCheckCase::PreviewAdvisory
    });
    // `repairable=1` claims a start the agent can run now; a start blocked
    // by uncommitted production edits keeps its commit-first terminal but
    // does not set the token (#13599, fail-closed).
    let startable = repair_start
        .as_ref()
        .is_some_and(|start| start.command.is_some());
    let unconfirmed = unconfirmed_gap_count(&triage, &gaps, output);
    // #14338: one printed row per distinct row. `gaps` stays whole for every
    // membership decision (limits, stop, next), so a folded finding is never
    // re-listed as a non-gap and verification still counts every probe.
    let rows = fold_identical_gap_rows(&output.root, &gaps);
    let mut out = header_line(
        output,
        &considered,
        HeaderCounts {
            gaps: rows.len(),
            folded: gaps.len() - rows.len(),
            unconfirmed,
            repairable: startable,
        },
    );
    push_suppression_policy_disclosure(&mut out, output);
    out.push_str(&incomplete_lines);
    out.push_str(&preview_python_nested_agent_lines(output));
    out.push_str(&requested_scope_note_line(output));
    // #19556: changed files outside a nested --root, on stdout too.
    if let Some(changes) = output.outside_root_changes.as_ref() {
        out.push_str(&super::terminal_safe(changes.agent_line()));
        out.push('\n');
    }
    let unanalyzed = render_unanalyzed_changes(&mut out, output);
    // The first printed row, which is the first gap unless that gap is a
    // predicate folded into its field row (#14713).
    let next = next_line(&triage, output, &rows, drill_in, provenance);
    if output.findings.is_empty() && !output.no_scope_provided {
        // #13658: a `no_scope` outcome (empty or unparseable --diff) read
        // nothing, so it must not claim `done`.
        if !incomplete && has_no_scope_outcome(output) {
            out.push_str("stop=nothing was in scope; zero findings is not a clean result (nothing was parsed or analyzed)\n");
            return out;
        }
        let notes = if incomplete || unanalyzed {
            String::new()
        } else {
            advisory_note_lines(output)
        };
        out.push_str(&notes);
        out.push_str(if unanalyzed {
            "stop=changes were not analyzed, so zero findings is not a clean result; see `unanalyzed=`\n"
        } else if incomplete {
            "stop=analysis incomplete; zero findings is not a clean result\n"
        } else if super::no_source_examined(output) {
            // #13658: an empty diff (or one with no analyzable
            // source) examined no behavior; the human format's "Nothing to
            // check" state must not read as `done` here.
            "stop=nothing was analyzed (no changed source in scope); not a clean result\n"
        } else if !notes.is_empty() {
            // #18038: the producer said why nothing was checked (only test
            // code, or only verifier text, changed); a bare `done=` would
            // read as "checked and clean".
            "done=no changed production behavior was checked; see `note=` for why; static advisory, not runtime proof\n"
        } else {
            "done=no changed behavior found in scope; static advisory, not runtime proof\n"
        });
        return out;
    }
    if should_emit_stop(&gaps) {
        let open = open_limited_findings(&triage);
        if !open.is_empty() {
            return render_open_limited(out, output, &considered, &open, drill_in);
        }
        // #13238: an all-limited run still owes an agent the bounded route to
        // the evidence — the `ripr explain` drill-in, plus a record for each
        // finding with a concrete discriminator (#13594) — instead of a bare
        // terminal line that leaves navigation to the full JSON document.
        let mut limited = limited_record_findings(&triage);
        if !limited.is_empty() {
            // #20302: the app-owned verdict says which limits still await a
            // first test from this diff; those rows print first, under a
            // non-terminal line.
            let awaiting = awaiting_test_findings(&limited, output);
            limited.sort_by_key(|finding| !awaiting.iter().any(|row| row.id == finding.id));
            // A startable guided repair keeps its own line: `next=` below
            // is that start, and the line must say so.
            let terminal = if incomplete {
                // #21275: one test title ripr cannot index makes a run
                // incomplete. The rows are still where to look, so they
                // print under the line that says what they are worth.
                INCOMPLETE_STOP.to_string()
            } else if awaiting.is_empty() || repair_start.is_some() {
                let terminal = terminal_line(&triage, output, drill_in);
                if terminal == UNTRACED_LIMIT_STOP
                    && output.verification().closable_limits.is_some()
                {
                    ACCEPTED_LIMIT_STOP.to_string()
                } else {
                    terminal
                }
            } else {
                AWAITING_TEST_OPEN.to_string()
            };
            return render_limited_records(
                out,
                output,
                &considered,
                &limited,
                drill_in,
                &guard_clean_claim(terminal, unanalyzed),
                repair_start
                    .as_ref()
                    .and_then(|start| start.command.as_deref()),
            );
        }
        if incomplete {
            out.push_str(INCOMPLETE_STOP);
        } else {
            out.push_str(&guard_clean_claim(
                terminal_line(&triage, output, drill_in),
                unanalyzed,
            ));
        }
        push_limits(&mut out, &considered, &[]);
        // An incomplete run's retained findings stay advisory, but the human
        // `Next:` and the JSON `canonical_next_action.stop.detail_route` still
        // drill into the triage-selected finding. Name the same explain route
        // here so an agent reading only this format is not left without one.
        let next = next.or_else(|| {
            incomplete
                .then_some(triage.selected)
                .flatten()
                .and_then(|finding| explain_next_line(&finding.id, output, drill_in))
        });
        if let Some(next) = next {
            out.push_str(&next);
            out.push('\n');
        }
        return out;
    }

    let mut tests: Vec<TestRef> = Vec::new();
    let budget = gap_line_budget(rows.len());
    // #19717: a gap row names its owner, once per run of rows on one owner,
    // so an agent reading only this output knows which function to test.
    let mut last_owner: Option<String> = None;
    for finding in rows.iter().take(budget) {
        let test_ref = finding
            .headline_related_test()
            .map(|test| intern_test(&mut tests, &output.root, test));
        out.push_str(&gap_line(&output.root, finding, test_ref, true));
        out.push('\n');
        push_stage_rows(&mut out, finding);
        push_owner_once(&mut out, finding, &mut last_owner);
        // #17795: the producer's suggested test and verify command, the
        // manual route human output prints for the same finding.
        if let Some(line) = place_line(finding, &output.root) {
            out.push_str(&super::terminal_safe(line));
            out.push('\n');
        }
    }
    for (index, test) in tests.iter().enumerate() {
        out.push_str(&format!("t{}={}\n", index + 1, test.line));
    }
    if rows.len() > budget {
        out.push_str(&hidden_rows::line(&output.root, "gaps", &rows[budget..]));
    }
    push_limits(&mut out, &considered, &gaps);
    if let Some(line) = next {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// #13894: one informational line for files the operator left out with
/// `--path`, `--exclude` or a configured pattern. The requested scope was
/// analyzed in full, so this is a note, not a limitation, and a run with no
/// such files prints nothing.
/// #13761: nested Python package facts for a not-enabled Python advisory.
fn preview_python_nested_agent_lines(output: &CheckOutput) -> String {
    output
        .preview_language_advisories
        .iter()
        .find(|advisory| advisory.language == "python" && !advisory.enabled)
        .and_then(|advisory| {
            crate::output::nested_python_preview::disclosure_from_advisory(advisory, &output.root)
        })
        .map(|disclosure| disclosure.agent_lines())
        .unwrap_or_default()
}

fn requested_scope_note_line(output: &CheckOutput) -> String {
    let Some(outcome) = output.analysis_outcome.as_ref() else {
        return String::new();
    };
    let left_out: u64 = outcome
        .limitations
        .iter()
        .filter(|limitation| limitation.kind.is_requested_scope_note())
        .map(|limitation| limitation.affected_items.unwrap_or(0))
        .sum();
    if left_out == 0 {
        return String::new();
    }
    format!(
        "scope_note={left_out} file(s) left out at your request (--path/--exclude or a configured pattern); not a limitation\n"
    )
}

/// #18038: on a complete run with no findings, name each advisory disclosure
/// the producer attached (only test code changed, verifier-only text,
/// line-ending churn) so the terminal `done=` is not read as "checked and
/// clean". Requested-scope notes keep their own `scope_note=` line.
fn advisory_note_lines(output: &CheckOutput) -> String {
    let Some(outcome) = output
        .analysis_outcome
        .as_ref()
        .filter(|outcome| outcome.kind.is_complete())
    else {
        return String::new();
    };
    outcome
        .limitations
        .iter()
        .filter(|limitation| {
            limitation.kind.is_advisory_disclosure() && !limitation.kind.is_requested_scope_note()
        })
        .map(|limitation| {
            let reason = limitation
                .bounded_detail
                .as_deref()
                .unwrap_or_else(|| limitation.kind.plain_label());
            format!(
                "note={}|reason={}|recovery={}\n",
                limitation.kind.as_str(),
                field(&clip(reason)),
                field(&limitation.recovery.detail)
            )
        })
        .collect()
}

/// Project the producer's closed completeness decision, before any terminal
/// claim. Retained gaps may still be useful, but do not complete this run.
/// The pipeline already projects partial-scope budgets into this outcome.
fn has_no_scope_outcome(output: &CheckOutput) -> bool {
    output.analysis_outcome.as_ref().is_some_and(|outcome| {
        outcome.kind == crate::analysis_outcome::AnalysisOutcomeKind::NoScope
    })
}

fn render_incomplete_analysis(out: &mut String, output: &CheckOutput) -> bool {
    let Some(outcome) = output
        .analysis_outcome
        .as_ref()
        .filter(|outcome| !outcome.kind.is_complete())
    else {
        return false;
    };
    out.push_str(&format!(
        "analysis=incomplete|outcome={}\n",
        outcome.kind.as_str()
    ));
    // One bounded preview keeps the compact surface useful. The recovery is
    // producer-bounded text and stays whole; clipping it could break a route.
    if let Some(limitation) = outcome
        .limitations
        .iter()
        .find(|limitation| !limitation.kind.is_advisory_disclosure())
    {
        let reason = limitation
            .bounded_detail
            .as_deref()
            .unwrap_or_else(|| limitation.kind.plain_label());
        out.push_str(&format!(
            "limitation={}|reason={}|recovery={}\n",
            limitation.kind.as_str(),
            field(&clip(reason)),
            field(&limitation.recovery.detail)
        ));
        let others = outcome
            .limitations
            .iter()
            .filter(|other| !other.kind.is_requested_scope_note())
            .count();
        if others > 1 {
            out.push_str(&format!(
                "+{} more analysis limitations; `--format json` lists all\n",
                others - 1
            ));
        }
    }
    true
}

/// Replace a `done=` terminal with a `stop=` when unread changes exist, so no
/// `done=` can follow an `unanalyzed=` line.
fn guard_clean_claim(line: String, blocked: bool) -> String {
    if blocked && line.starts_with("done=") {
        "stop=changes were not analyzed, so no clean claim is made; see `unanalyzed=`\n".to_string()
    } else {
        line
    }
}

/// Name saved edits this run did not read, before any terminal claim. The
/// human and GitHub surfaces already disclose them; without this line an agent
/// reading only `--format agent` sees `done=` over files ripr never analyzed.
/// Paths are escaped like every other agent field. Returns whether the
/// disclosed state blocks a clean claim: the stop derives from the shared
/// verification owner's refusals, not from whether a line was written, because
/// gitignored source is disclosed but deliberately never refuses completion.
fn render_unanalyzed_changes(out: &mut String, output: &CheckOutput) -> bool {
    // Same gate as the human render: untracked files matter on a working-tree
    // read or an unanalyzed-edits run; gitignored files matter on any read.
    let untracked_relevant = crate::output::analyzed_revisions::untracked_is_relevant(output);
    let no_paths: &[String] = &[];
    let untracked = if untracked_relevant {
        output.untracked_working_tree_source_paths.as_slice()
    } else {
        no_paths
    };
    let ignored = &output.ignored_working_tree_source_paths;
    use crate::app::check_verification::VerificationRefusal::{
        UnanalyzedWorkingTree, UntrackedSourceExcluded,
    };
    let refusals = output.verification().refusals;
    let mut blocks = false;
    if output.unanalyzed_working_tree {
        out.push_str(
            "unanalyzed=uncommitted_edits|fix=rerun with --worktree to include staged and unstaged tracked edits\n",
        );
        blocks |= refusals.contains(&UnanalyzedWorkingTree);
    }
    if !untracked.is_empty() {
        out.push_str(&format!(
            "unanalyzed=untracked|files={}|fix=git add -N PATH (or stage it), then rerun `ripr check --worktree`\n",
            field(&crate::output::analyzed_revisions::name_paths(untracked, |path| path.to_string()))
        ));
        blocks |= refusals.contains(&UntrackedSourceExcluded);
    }
    if !ignored.is_empty() {
        out.push_str(&format!(
            "unanalyzed=gitignored|files={}|fix=git add -f -N PATH (or stage it with -f), then rerun `ripr check --worktree`\n",
            field(&crate::output::analyzed_revisions::name_paths(ignored, |path| path.to_string()))
        ));
    }
    blocks
}

/// The terminal line for a finding whose existing tests ripr could not follow
/// ([`existing_tests_not_followed`], #20570), with no value to assert: the
/// tests may already notice the change, so the agent looks and reports.
const UNFOLLOWED_TESTS_STOP: &str = "stop=ripr could not follow the existing tests to this change, so it cannot tell whether one already notices it; this is not a gap: read the related tests, report what they check, and add a test only if none checks this change; static advisory, not runtime proof";
/// The same limit beside a concrete `missing=` value, in `ripr explain`.
const UNFOLLOWED_TESTS_OPEN: &str = "open=preview-language evidence is advisory, and ripr cannot tell whether an existing test already covers this change; check the related tests for the missing= input first, and add it only if none has it; static advisory, not runtime proof";
/// The `ripr check` line for that state, which offers no `open=` route.
const UNFOLLOWED_TESTS_CHECK_STOP: &str = "stop=preview-language evidence is advisory only and offers no guided repair route for this finding; ripr cannot tell whether an existing test already covers this change, so check the related tests for the missing= input before adding a test; static advisory, not runtime proof";

/// A weakly exposed preview finding whose producer recorded both a missing
/// discriminator and a contributing weak related test. Preview status does
/// not decide repair availability. Requires the established discriminator,
/// never limitation prose.
fn preview_leaves_test_side_open(finding: &Finding) -> bool {
    triage::is_preview_limited(finding)
        && !triage::is_static_limited(finding)
        && matches!(
            finding.class,
            ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
        )
        && !finding.activation.missing_discriminators.is_empty()
        && triage::weak_assertion_row(finding).is_some()
}

/// The agent-format record for a refused `ripr check` run (#14452): the
/// same typed identity, repair route and machine-safe message every other
/// machine format renders from one [`RefusalNotice`], in the format's own
/// `stop=` / `next=` / `verify=` vocabulary instead of zero bytes. `next=`
/// appears only when the remedy states one command that runs as-is
/// (`output::refusal::runnable_command`): a conditional remedy, placeholders,
/// or flags or env named outside the command stay prose on `stop=`. A timed
/// run's bounded retry (`retry`, from the stashed timeout projection) is the
/// replayable command and takes that slot, so the recovery the JSON envelope
/// and human stderr offer reaches the agent record too.
///
/// [`RefusalNotice`]: crate::core_error::RefusalNotice
pub(super) fn render_refusal(
    notice: &crate::core_error::RefusalNotice,
    retry: Option<&str>,
) -> String {
    let message = notice
        .message
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out = format!(
        "#ripr agent static-advisory refused run_status={} repair_route={}\nstop={}\n",
        notice.identity,
        notice.repair_route,
        super::terminal_safe(message)
    );
    // A command spanning lines (a root or diff path holding a line break) is
    // not one runnable line and could forge record lines, so it is withheld.
    if let Some(command) = retry
        .or_else(|| crate::output::refusal::runnable_command(&notice.remedy))
        .filter(|command| !command.contains(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}']))
    {
        out.push_str(&format!(
            "next={}\n",
            super::terminal_safe(command.to_string())
        ));
    }
    out.push_str(&format!(
        "verify=refused|outcome=refused|findings=0|exposed=0|reason={}\n",
        notice.identity
    ));
    out
}

/// `ripr explain --format agent` (#12104): the one-finding counterpart of
/// [`render`]. It reuses the same record, test-table and terminal vocabulary
/// (`done=` / `open=` / `stop=`) and the same gap predicates, so a finding is
/// never a "gap" here and not there. A pure projection of an already selected
/// finding: no classification, ranking or validator of its own, and no runtime
/// claim. `context_command` is the navigation's scope-bound `ripr context`
/// route for this finding.
pub(super) fn render_finding(
    finding: &Finding,
    root: &Path,
    context_command: &str,
    suppressed: bool,
) -> String {
    let mut out = explain_header(finding);
    let weak_row = triage::weak_assertion_row(finding);
    let currentness = finding.source_currentness_disclosure();
    let edge_stop = unresolved_edge_stop(finding).or_else(|| unreported_gap_stop(finding));
    let (terminal, test) = if suppressed {
        // A policy-suppressed finding is never an actionable gap or a
        // `done=` claim; `check` drops it from triage the same way.
        (
            "stop=this finding is suppressed by policy; no test-side action is offered",
            None,
        )
    } else if let Some(reason) = currentness.as_deref() {
        // Fail closed: a base-deleted, moved or unresolved finding is not a
        // candidate edit target, so it is neither `open=` nor `done=`.
        return finish_stop(
            out,
            finding,
            root,
            context_command,
            &format!(
                "stop=this finding is not a current edit target ({reason}); nothing is offered from the test side"
            ),
        );
    } else if is_test_side_gap(finding) {
        (
            "open=a test-side gap remains: no related test is shown to notice this change; static advisory, not runtime proof",
            finding.headline_related_test(),
        )
    } else if triage::limit_leaves_weak_assertion_open(finding) {
        (
            "open=a static limit leaves reach unconfirmed, but a related test asserts too weakly to notice the change; not a confirmed gap, and tests may still help",
            weak_row,
        )
    } else if existing_tests_not_followed(finding) {
        // #20570: ripr did not read the existing tests as too weak, it could
        // not follow them, so neither "asserts too weakly" nor the co-located
        // test route is true here. Looking comes first, a new test second.
        if finding.activation.missing_discriminators.is_empty() {
            (UNFOLLOWED_TESTS_STOP, finding.headline_related_test())
        } else {
            (UNFOLLOWED_TESTS_OPEN, finding.headline_related_test())
        }
    } else if preview_leaves_test_side_open(finding) {
        // #13277: preview evidence remains advisory. The producer-owned
        // discriminator and related test are shown; this projection does
        // not decide repair availability or infer stronger evidence.
        (
            "open=preview-language evidence is advisory, but a related test asserts too weakly to notice this change; tests may still help; static advisory, not runtime proof",
            weak_row,
        )
    } else if is_unconfirmed_preview_gap(finding)
        && !finding.activation.missing_discriminators.is_empty()
        && matches!(
            finding.language,
            Some(crate::domain::LanguageId::TypeScript | crate::domain::LanguageId::JavaScript)
        )
        && let Some(row) = finding.headline_related_test()
        && crate::output::preview_actionability::preview_actionability_for(finding)
            .is_some_and(|action| action.repair_packet_ready)
    {
        // #21930: an exact assertion can use the wrong input. Honor the
        // producer's discriminator and the shared validator just as the
        // human packet does, without describing the exact matcher as weak.
        (
            "open=preview-language evidence is advisory only. Verify the missing check independently in the related test.",
            Some(row),
        )
    } else if finding.class == ExposureClass::Exposed && !triage::is_static_limited(finding) {
        // An exposed preview finding has no test-side gap either; it keeps
        // the advisory qualifier instead of falling through to the
        // "documented route is a co-located test" stop, which told agents to
        // write another test after theirs closed the gap.
        let representative = finding.headline_related_test();
        let terminal = if representative.is_none() {
            "done=finding classified exposed; no discriminating test identified among the retained rows; static advisory, not runtime proof"
        } else if triage::is_preview_limited(finding) {
            "done=preview-language evidence is advisory only; a related test appears to notice this change; verify the assertion independently; static advisory, not runtime proof"
        } else {
            "done=a related test appears to notice this change; static advisory, not runtime proof"
        };
        (terminal, representative)
    } else if python_repair_route(finding).is_some() {
        // #17795: the producer placed a test-side route (suggested test and
        // verify command) that human output prints as the manual route, so
        // `stop=` must not say no test-side gap is offered. Still advisory:
        // `missing=` stays limited to a concrete discriminator.
        (PYTHON_ROUTE_OPEN, finding.headline_related_test())
    } else {
        (
            // #13238: same vocabulary as the check surface's terminal line —
            // a static limit is not "nothing more is fixable". #17221: a
            // named unresolved edge takes the shared human action (tests
            // cannot close it); only without that evidence does the generic
            // co-located-test route apply.
            edge_stop.as_deref().unwrap_or(
                "stop=no test-side gap is offered for this finding from static evidence; the documented route is a co-located test that reaches and observes the changed behavior; static advisory, not runtime proof",
            ),
            finding.headline_related_test(),
        )
    };
    let mut tests: Vec<TestRef> = Vec::new();
    let test_ref = test.map(|test| intern_test(&mut tests, root, test));
    let keep_context = context_adds_detail(finding, terminal);
    if !keep_context {
        // Every retained related test, after the record's own `tK`: with
        // the pointer dropped, these rows are the packet's `related_tests`.
        for test in &finding.related_tests {
            intern_test(&mut tests, root, test);
        }
    }
    // The Python route's `missing` line is guidance prose, never a value to
    // assert, so that terminal projects only a concrete discriminator.
    let with_missing = terminal.starts_with("open=a test-side")
        || terminal.starts_with("open=preview-language")
        || (terminal == PYTHON_ROUTE_OPEN && !finding.activation.missing_discriminators.is_empty());
    out.push_str(&gap_line(root, finding, test_ref, with_missing));
    out.push('\n');
    push_stage_rows(&mut out, finding);
    for (index, test) in tests.iter().enumerate() {
        out.push_str(&format!("t{}={}\n", index + 1, test.line));
    }
    // The caller (`human::render_finding_agent`) passes the whole record
    // through `terminal_safe`, which also covers these two lines.
    if terminal.starts_with("open=") {
        if let Some(line) = place_line(finding, root) {
            out.push_str(&line);
            out.push('\n');
        }
        if let Some(line) = not_credited_line(finding) {
            out.push_str(&line);
            out.push('\n');
        }
        if let Some(line) = advice_line(finding) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    // The producer's snake_case limit name (its serde spelling), never prose.
    if let Some(kind) = finding.static_limit_kind
        && let Ok(serde_json::Value::String(name)) = serde_json::to_value(kind)
    {
        out.push_str(&format!("limit={}\n", field(&name)));
    }
    // The owner and the pre-change text are what `ripr context` would add
    // beyond the record above; printing them here lets the agent skip that
    // 1 KB JSON packet when nothing else in it is new (see `context_adds_detail`).
    if let Some(line) = owner_line(finding) {
        out.push_str(&line);
        out.push('\n');
    }
    if let Some(line) = before_line(finding) {
        out.push_str(&line);
        out.push('\n');
    }
    if !keep_context && let Some(line) = seen_line(finding) {
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str(terminal);
    out.push('\n');
    if keep_context {
        out.push_str(&format!("next={context_command}\n"));
    }
    out
}

/// The explain terminal for a Python preview finding whose producer placed a
/// manual test-side route (#17795).
const PYTHON_ROUTE_OPEN: &str = "open=a suggested test can be strengthened by hand (`place=`); preview-language evidence is advisory and offers no guided repair; static advisory, not runtime proof";

/// `place=TEST|run=COMMAND|confidence=C` (#17795): the producer's suggested
/// test for a Python preview finding and the verify command human output
/// prints for it, from the shared [`python_repair_route`] projection. `run=`
/// is the root-bound pytest action; `run_unverified=` is the producer's
/// command when it could not be confirmed (inspect it, run it from the
/// selected root); neither prints when the command is unavailable or holds a
/// `|` that would split the record.
fn place_line(finding: &Finding, root: &Path) -> Option<String> {
    let route = python_repair_route(finding)?;
    let mut line = format!("place={}", field(&route.test_display()));
    let safe = |command: &String| !command.contains(['|', '\n', '\r']);
    if let Some(action) = rooted_pytest_action(finding, root).filter(safe) {
        line.push_str(&format!(
            "|run={action}|confidence={}",
            field(route.verify_confidence)
        ));
    } else if let Some(raw) = manual_python_raw(finding).filter(safe) {
        line.push_str(&format!("|run_unverified={raw}"));
    }
    Some(line)
}

/// `advice=TEXT` (#17795): the producer's missing-check guidance for a Python
/// route that names no concrete discriminator, the text human output labels
/// `Missing check`. Kept off `missing=`, which carries only assertable values.
///
/// A Rust gap with no value to assert carries the step default `check` output
/// prints for a test written by hand. A TypeScript one carries its `Missing
/// check` text beside `missing=`, because that value can restate the changed
/// code while the text names the input to add.
fn advice_line(finding: &Finding) -> Option<String> {
    let advice = match finding.language {
        // That text says no related assertion observes the change, which ripr
        // cannot say about tests it did not follow (#20570).
        Some(LanguageId::TypeScript | LanguageId::JavaScript)
            if existing_tests_not_followed(finding) =>
        {
            None
        }
        Some(LanguageId::TypeScript | LanguageId::JavaScript) => {
            let (label, text) = super::sections::digest_missing_entry(finding)?;
            label.starts_with("Missing check").then_some(text)
        }
        _ if !finding.activation.missing_discriminators.is_empty() => None,
        Some(LanguageId::Python) => python_repair_route(finding)?.missing_check,
        _ => triage::hand_written_test_advice(finding),
    }?;
    Some(format!("advice={}", field(&advice)))
}

/// `not_credited=TEXT`: the assertion ripr read and refused, and why, which
/// human output labels `Not credited`. A reader whose good test left the
/// finding open learns what to change in it.
fn not_credited_line(finding: &Finding) -> Option<String> {
    let refusal = finding
        .evidence
        .iter()
        .find_map(|entry| entry.strip_prefix(crate::domain::ASSERTION_NOT_CREDITED_PREFIX))?;
    Some(format!("not_credited={}", field(refusal)))
}

fn explain_header(finding: &Finding) -> String {
    format!(
        "#ripr explain agent static-advisory class={}\n",
        finding.class.as_str()
    )
}

impl crate::app::ExplainFormat {
    /// A producer-withheld finding has no repair route in either format.
    pub(crate) fn render_withheld(
        self,
        opt_out: &crate::analysis::owner_opt_out::OwnerOptOut,
        finding: &Finding,
        root: &Path,
        context_command: &str,
    ) -> String {
        match self {
            Self::Human => format!(
                "{}\n",
                crate::terminal_text::single_line(&super::owner_opt_out_explain_text(opt_out))
            ),
            Self::Agent => {
                let mut stop = format!(
                    "stop={}|owner={}|scope={}",
                    opt_out.reason.as_str(),
                    field(&opt_out.owner),
                    opt_out.scope.as_str()
                );
                if !opt_out.scope_label.is_empty() {
                    stop.push_str(&format!("|scope_label={}", field(&opt_out.scope_label)));
                }
                super::terminal_safe(finish_stop(
                    explain_header(finding),
                    finding,
                    root,
                    context_command,
                    &stop,
                ))
            }
        }
    }
}

/// Most observed test inputs a `seen=` line lists before `(+N more)`.
const MAX_SEEN_VALUES: usize = 6;

/// `seen=V1 (CONTEXT); V2 (CONTEXT) (+N more)`: the values the related tests
/// already use, each with its producer context (`function_argument` inputs
/// apart from `assertion_argument` expectations),
/// printed only when `next=` is omitted, because the context packet's
/// `observed_values` is then the one fact this projection would otherwise
/// drop. Absent when the producer observed no values.
fn seen_line(finding: &Finding) -> Option<String> {
    let values = &finding.activation.observed_values;
    if values.is_empty() {
        return None;
    }
    let shown: Vec<String> = values
        .iter()
        .take(MAX_SEEN_VALUES)
        .map(|fact| format!("{} ({})", clip(fact.value.trim()), fact.context.as_str()))
        .collect();
    let mut line = format!("seen={}", field(&shown.join("; ")));
    if values.len() > MAX_SEEN_VALUES {
        line.push_str(&format!(" (+{} more)", values.len() - MAX_SEEN_VALUES));
    }
    Some(line)
}

/// `owner=NAME`: the function the changed line belongs to, from the producer's
/// probe owner (`path::name`, `path::Type::name`). Absent without an owner.
fn owner_line(finding: &Finding) -> Option<String> {
    let owner = finding.probe.owner.as_ref()?;
    let name = owner
        .0
        .split_once("::")
        .map_or(owner.0.as_str(), |(_, n)| n);
    (!name.is_empty()).then(|| format!("owner={}", field(name)))
}

/// Print `owner=` for `finding` unless the row directly before it had the same
/// owner: consecutive findings on one owner print one `owner=` line, not one
/// per row. The comparison uses the producer's full owner id (`path::name`),
/// so a same-named function in another file, or a row with no owner in
/// between, still gets its own line.
fn push_owner_once(out: &mut String, finding: &Finding, last_owner: &mut Option<String>) {
    let owner = finding.probe.owner.as_ref().map(|owner| owner.0.clone());
    if owner.is_some()
        && owner != *last_owner
        && let Some(line) = owner_line(finding)
    {
        out.push_str(&line);
        out.push('\n');
    }
    *last_owner = owner;
}

/// `before=TEXT`: the changed expression as it read on the base side, when the
/// producer recorded one that differs from the head expression in the record.
fn before_line(finding: &Finding) -> Option<String> {
    let before = finding.probe.before.as_deref()?.trim();
    (!before.is_empty() && before != finding.probe.expression.trim())
        .then(|| format!("before={}", field(&clip(before))))
}

/// Most related tests an explain record lists in place of the context packet.
pub(super) const MAX_EXPLAIN_TESTS: usize = 4;

/// Whether `ripr context` still holds something this projection did not print.
/// For a test-side gap with no concrete missing discriminator whose related
/// tests are all retained and number at most [`MAX_EXPLAIN_TESTS`], the
/// packet's remaining body is the same record, `before`, owner, the related
/// tests (printed as `tK=` rows), observed inputs (printed as `seen=`), stage
/// prose that restates `stages=` and producer-internal limitations, so `next=`
/// is omitted and the agent writes the test instead of fetching it (#18836:
/// the packet was 57% of the agent loop's tokens and never the first step to
/// carry an answer). The terminal is matched by its prefix; a reworded
/// terminal keeps `next=` (fails closed). Any other finding keeps the pointer:
/// the discriminator's reason, flow sink, and related tests beyond the cap or
/// cut by the producer's display limit live only in the packet.
fn context_adds_detail(finding: &Finding, terminal: &str) -> bool {
    let retained = finding.related_tests.len();
    let matched = finding.related_tests_total();
    !(terminal.starts_with("open=a test-side")
        && finding.activation.missing_discriminators.is_empty()
        && matched <= retained
        && retained <= MAX_EXPLAIN_TESTS)
}

/// Terminal `stop=` rendering for a finding that is not a current edit target:
/// the record and `next=` stay, but no related test is offered.
fn finish_stop(
    mut out: String,
    finding: &Finding,
    root: &Path,
    context_command: &str,
    terminal: &str,
) -> String {
    out.push_str(&gap_line(root, finding, None, false));
    out.push('\n');
    push_stage_rows(&mut out, finding);
    out.push_str(terminal);
    out.push('\n');
    out.push_str(&format!("next={context_command}\n"));
    out
}

/// Gap-eligible findings in triage order: the selected top gap first, then the
/// remaining candidate-current, non-limited, non-exposed findings in the
/// producer's own finding order. Anything the triage treats as static-limited,
/// preview-only, exposed or non-current is not a test-side gap.
fn gap_findings<'a>(triage: &HumanTriage<'a>) -> Vec<&'a Finding> {
    triage
        .selected
        .into_iter()
        .chain(triage.omitted.iter().copied())
        .filter(|finding| is_test_side_gap(finding))
        .collect()
}

/// Static-limited findings whose limit is reach-only but which still carry a
/// related test the producer read as too weak (#11825). Not gaps, so never
/// counted in `gaps=` or routed to repair; they only keep the terminal line
/// from claiming nothing is fixable from the test side.
fn open_limited_findings<'a>(triage: &HumanTriage<'a>) -> Vec<&'a Finding> {
    triage
        .selected
        .into_iter()
        .chain(triage.omitted.iter().copied())
        .filter(|finding| triage::limit_leaves_weak_assertion_open(finding))
        .collect()
}

/// The non-terminal, fail-closed state for a run with no gap but an open
/// weak-assertion row behind a reach limit: it prints `open=` (never `stop=`),
/// the same record lines a gap gets, and the `ripr explain` drill-in.
fn render_open_limited(
    mut out: String,
    output: &CheckOutput,
    considered: &[&Finding],
    open: &[&Finding],
    drill_in: Option<&FindingDrillIn>,
) -> String {
    out.push_str(
        "open=a static limit leaves reach unconfirmed, but a related test asserts too weakly to notice the change; not a confirmed gap, and tests may still help\n",
    );
    let mut tests: Vec<TestRef> = Vec::new();
    let mut last_owner: Option<String> = None;
    for finding in open.iter().take(MIN_GAP_LINES) {
        let test_ref = triage::weak_assertion_row(finding)
            .map(|test| intern_test(&mut tests, &output.root, test));
        out.push_str(&gap_line(&output.root, finding, test_ref, false));
        out.push('\n');
        push_stage_rows(&mut out, finding);
        push_owner_once(&mut out, finding, &mut last_owner);
    }
    for (index, test) in tests.iter().enumerate() {
        out.push_str(&format!("t{}={}\n", index + 1, test.line));
    }
    if open.len() > MIN_GAP_LINES {
        out.push_str(&hidden_rows::line(
            &output.root,
            "open findings",
            &open[MIN_GAP_LINES..],
        ));
    }
    push_limits(&mut out, considered, &[]);
    if let Some(line) = open
        .first()
        .and_then(|first| explain_next_line(&first.id, output, drill_in))
    {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// Current, non-exposed findings that are neither test-side gaps nor
/// open-limited weak-assertion rows: static- or preview-limited evidence the
/// run counts in `limits=` while offering no fix (#13238). Base-side or
/// unresolved findings stay excluded — a finding that is not a current edit
/// target gets no record, the same rule as `gap_findings`.
fn limited_record_findings<'a>(triage: &HumanTriage<'a>) -> Vec<&'a Finding> {
    triage
        .selected
        .into_iter()
        .chain(triage.omitted.iter().copied())
        .filter(|finding| {
            finding.is_candidate_actionable()
                && finding.class != ExposureClass::Exposed
                && !is_test_side_gap(finding)
                && !triage::limit_leaves_weak_assertion_open(finding)
        })
        .collect()
}

/// A limited record projects the producer-owned missing discriminator only
/// when the producer actually established one on evidence ripr treats as
/// actionable. Preview findings can carry a real discriminator alongside
/// their advisory status; a static-limited finding's `missing` text is
/// limitation prose, never a value to assert, and a preview finding can also
/// be static-limited — the explain surface keeps `missing=-` for those
/// (`with_missing` only follows `open=` terminals), so this gate must too,
/// or the two compact surfaces would disagree about the same fact.
fn limited_record_projects_missing(finding: &Finding) -> bool {
    triage::is_preview_limited(finding)
        && !triage::is_static_limited(finding)
        && !finding.activation.missing_discriminators.is_empty()
}

/// A `weakly_exposed` arm whose match input is computed inside its owner,
/// beside an exact pin on the owner (#15320).
fn is_computed_arm_input(finding: &Finding) -> bool {
    finding.static_limit_kind == Some(crate::domain::StaticLimitKind::RustComputedArmInput)
}

/// #15320: when several current findings carry the computed-arm-input limit,
/// the one terminal `stop=` must be true for each record rather than name the
/// selected finding's owner as if it were the only one.
fn shared_computed_arm_stop(selected: Option<&Finding>, output: &CheckOutput) -> Option<String> {
    if !selected.is_some_and(is_computed_arm_input) {
        return None;
    }
    let count = output
        .findings
        .iter()
        .filter(|finding| {
            is_computed_arm_input(finding) && !finding.source_currentness.is_base_side()
        })
        .count();
    (count > 1).then(|| {
        format!(
            "stop={count} findings are changed arms whose input is computed inside their function, so ripr cannot tell statically which arm a test selects. For each, make sure one exact assertion uses inputs that take that arm (add one if none does) and check that it fails on the base revision; further tests will not change these static results; static advisory, not runtime proof"
        )
    })
}

/// #20723: the unresolved-edge guidance the largest group of limited
/// findings shares, when not all of them carry it: the guidance text, how
/// many carry it, and how many name another edge.
/// A computed-arm finding is not an untraced path and has its own line
/// ([`shared_computed_arm_stop`]), so it never joins a group, and a selected
/// one keeps its own advice. `None` when all limited findings carry the same
/// guidance (the selected finding's own line is then true of each) and when
/// none names an edge. A small group still prints, with its count: the
/// generic co-located-test line would contradict findings whose own step
/// says tests through the public API cannot close the limit (#17221).
fn shared_unresolved_edge(
    selected: Option<&Finding>,
    limited: &[&Finding],
) -> Option<(String, usize, usize)> {
    if selected.is_some_and(is_computed_arm_input) {
        return None;
    }
    let mut groups: Vec<(String, usize)> = Vec::new();
    for finding in limited {
        if is_computed_arm_input(finding) {
            continue;
        }
        let Some(guidance) = unresolved_edge_guidance(finding) else {
            continue;
        };
        match groups.iter_mut().find(|(text, _)| *text == guidance) {
            Some((_, count)) => *count += 1,
            None => groups.push((guidance, 1)),
        }
    }
    // The first group wins a tie, so the choice follows finding order.
    let mut best: Option<&(String, usize)> = None;
    for group in &groups {
        if best.is_none_or(|(_, count)| group.1 > *count) {
            best = Some(group);
        }
    }
    let (guidance, count) = best?;
    if *count == limited.len() {
        return None;
    }
    let named: usize = groups.iter().map(|(_, count)| count).sum();
    Some((guidance.clone(), *count, named - count))
}

/// The fixed words of the counted all-limited `stop=` line (#20723). They
/// say what the counted findings share, not that every listed finding is a
/// static limit: the listed rows can include preview advisory gaps.
const SHARED_LIMIT_STOP: &str = "remaining findings share one analyzer limit";

/// #20723: the unresolved-edge `stop=` line for an all-limited run. Taking
/// it from the selected finding alone printed the generic "ripr cannot tell
/// ... whether tests would notice" when that finding named no edge, which
/// reads the same whether no test reaches the change or tests exist on a
/// path ripr cannot trace; and when it did name one, the line read as true
/// of every record. Now: when every limited finding carries the selected
/// finding's guidance (or it is a computed-arm limit, which has its own
/// advice) that guidance prints as before; when some but not all carry an
/// edge, the line states the largest group's guidance, how many carry it,
/// how many of the rest name another such edge and how many do not share it
/// (only findings that carry this guidance are grouped); when none names an
/// edge, `None`, and the caller prints the generic line.
fn limited_edge_stop(triage: &HumanTriage<'_>) -> Option<String> {
    let limited = limited_record_findings(triage);
    let selected_stop = || triage.selected.and_then(unresolved_edge_stop);
    if triage.selected.is_some_and(is_computed_arm_input) {
        return selected_stop();
    }
    let Some((guidance, count, other_edges)) = shared_unresolved_edge(triage.selected, &limited)
    else {
        let uniform = triage.selected.is_some_and(|selected| {
            let own = unresolved_edge_guidance(selected);
            own.is_some()
                && limited
                    .iter()
                    .all(|finding| unresolved_edge_guidance(finding) == own)
        });
        return if uniform { selected_stop() } else { None };
    };
    let mut rest = String::new();
    if other_edges > 0 {
        let verb = if other_edges == 1 { "names" } else { "name" };
        rest.push_str(&format!(
            "; {other_edges} more {verb} another untraced path"
        ));
    }
    // The remainder is stated only as not sharing the cause. Guidance covers
    // the helper-path limit kinds alone, so a finding without it can still
    // name a path of another kind (a macro expansion, a trait dispatch).
    let unshared = limited.len() - count - other_edges;
    if unshared > 0 {
        let words = if unshared == 1 {
            "other does"
        } else {
            "others do"
        };
        rest.push_str(&format!("; {unshared} {words} not share it"));
    }
    Some(format!(
        "stop={count} of {} {SHARED_LIMIT_STOP}: {}{rest} (`--format json` lists all); static advisory, not runtime proof",
        limited.len(),
        field(guidance.trim_end_matches('.'))
    ))
}

/// The fail-closed terminal state for a run whose remaining findings are all
/// static- or preview-limited. Bounded records name each limited finding that
/// carries a concrete discriminator (location, id, strongest related test),
/// and `next=` drills in with `ripr explain` on the first printed record (or
/// the first limited finding when none prints), so an agent has a route to
/// what ripr could not judge without reading the 57-110 KB JSON document
/// (#13238, #13594). The terminal line
/// stays `stop=`: no test-side gap is offered, and the text must not claim
/// nothing more is fixable when the human surface names the co-located-test
/// route for the same finding.
fn render_limited_records(
    mut out: String,
    output: &CheckOutput,
    considered: &[&Finding],
    limited: &[&Finding],
    drill_in: Option<&FindingDrillIn>,
    terminal: &str,
    repair_command: Option<&str>,
) -> String {
    // #13594: `missing=` stays limited to a concrete producer discriminator.
    // A limited finding without one still gets a row (so an agent learns it
    // exists, not just a `limits=` count), but its `missing=` field is
    // replaced by `limit=` (`gap_line`), and discriminator-bearing rows print
    // first so the cap never drops the more actionable ones.
    let mut records: Vec<&Finding> = limited.to_vec();
    records.sort_by_key(|finding| !limited_record_projects_missing(finding));
    // #20723: when the terminal line counts the largest unresolved-edge
    // group, its members print ahead of the other limit rows, so the rows
    // and the `next=` drill-in show the cause the line states instead of a
    // finding outside it. Discriminator-bearing rows, then the other
    // preview gap records, keep the first places: the group must not push
    // a record the header counts as an unconfirmed gap below the cap. The group order runs only under that counted line: every other
    // terminal keeps its row order.
    if terminal.contains(SHARED_LIMIT_STOP)
        && let Some((guidance, _, _)) = shared_unresolved_edge(limited.first().copied(), limited)
    {
        records.sort_by_key(|finding| {
            (
                !limited_record_projects_missing(finding),
                !is_unconfirmed_preview_gap(finding),
                unresolved_edge_guidance(finding).as_deref() != Some(guidance.as_str()),
            )
        });
    }
    // #15320: a computed-arm-input row names the exact test that pins the
    // owner, the one its `stop=` line is about.
    let mut tests: Vec<TestRef> = Vec::new();
    // Findings on one owner print one `owner=` line, not one per row.
    let mut last_owner: Option<String> = None;
    for finding in records.iter().take(MIN_GAP_LINES) {
        let test = if is_computed_arm_input(finding) {
            finding.exact_owner_pin()
        } else {
            finding.headline_related_test()
        };
        let test_ref = test.map(|test| intern_test(&mut tests, &output.root, test));
        let with_missing = limited_record_projects_missing(finding);
        let row = if with_missing {
            gap_line(&output.root, finding, test_ref, true)
        } else {
            limit_row(&output.root, finding, test_ref)
        };
        out.push_str(&row);
        out.push('\n');
        push_stage_rows(&mut out, finding);
        push_owner_once(&mut out, finding, &mut last_owner);
        // #17795: the producer's suggested test and verify command, the
        // manual route human output prints for the same finding.
        if let Some(line) = place_line(finding, &output.root) {
            out.push_str(&super::terminal_safe(line));
            out.push('\n');
        }
    }
    for (index, test) in tests.iter().enumerate() {
        out.push_str(&format!("t{}={}\n", index + 1, test.line));
    }
    if records.len() > MIN_GAP_LINES {
        // The header counts `unconfirmed_gaps=` apart from other limited
        // findings, so the hidden ones are named apart too.
        let (unconfirmed, other): (Vec<&Finding>, Vec<&Finding>) = records[MIN_GAP_LINES..]
            .iter()
            .copied()
            .partition(|finding| is_unconfirmed_preview_gap(finding));
        for (kind, hidden) in [
            ("unconfirmed gaps", unconfirmed),
            ("limited findings", other),
        ] {
            if !hidden.is_empty() {
                out.push_str(&hidden_rows::line(&output.root, kind, &hidden));
            }
        }
    }
    out.push_str(terminal);
    push_limits(&mut out, considered, &[]);
    if let Some(command) = repair_command {
        out.push_str(&format!("next={command}\n"));
    } else if let Some(line) = records
        .first()
        .or(limited.first())
        .and_then(|first| explain_next_line(&first.id, output, drill_in))
    {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// A test-side gap: a weak or unobserved related test, or (#14820) a changed
/// owner the producer established nothing in the workspace calls. The second
/// is the plainest gap there is (write a test that calls it), so it counts in
/// `gaps=` instead of reading as a "cannot tell" limit. Every other
/// `no_static_path` or unknown class stays a fail-closed limit: an owner some
/// code calls on a path ripr cannot trace may already be tested.
fn is_test_side_gap(finding: &Finding) -> bool {
    if triage::is_preview_limited(finding) {
        return false;
    }
    finding.is_unreferenced_no_static_path()
        || (finding.is_candidate_actionable()
            && matches!(
                finding.class,
                ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
            )
            && !triage::is_static_limited(finding))
}

/// The `missing=` hint for an unreferenced owner (#14820): the producer's
/// `missing` lines there are generic ("No relevant oracle was detected"), so
/// the row names the uncalled owner instead.
fn unreferenced_owner_hint(finding: &Finding) -> Option<String> {
    if !finding.is_unreferenced_no_static_path()
        || !finding.activation.missing_discriminators.is_empty()
    {
        return None;
    }
    Some(match finding.probe.owner.as_ref() {
        Some(owner) => {
            let name = owner.0.rsplit("::").next().unwrap_or(owner.0.as_str());
            format!("no test calls `{name}`; assert its exact result in a new test")
        }
        None => {
            "no test calls the changed function; assert its exact result in a new test".to_string()
        }
    })
}

/// RIPR-SPEC-0429: the compact staged-evidence row, printed directly after a
/// finding record so the record always carries its stage states (`stages=…`)
/// without a consumer parsing the JSON document. Pure projection of the same
/// `evidence_stage_rows` the check JSON emits.
fn push_stage_rows(out: &mut String, finding: &Finding) {
    out.push_str(&crate::output::stage_rows::stage_rows_agent_line(
        &crate::output::stage_rows::evidence_stage_rows(finding),
    ));
    out.push('\n');
}

/// `stop=` is the terminal "ripr cannot offer a test-side fix" flag. It is
/// true only when no test-side gap remains; a selected static-limited finding
/// is not enough to set it. The line itself must not claim nothing more is
/// fixable — the records and the human surface may name a route (#13238).
fn should_emit_stop(gaps: &[&Finding]) -> bool {
    gaps.is_empty()
}

/// A preview-only finding that would otherwise be a test-side gap: candidate
/// current, `weakly_exposed` or `reachable_unrevealed`, not static-limited.
/// Preview evidence is advisory, so it is never a counted `gaps=` entry. Like
/// `gaps=`, membership is by class; explain's `open=` drill-in additionally
/// needs a missing discriminator and a related test with a weak assertion
/// or a validated TypeScript packet. Other preview findings count here
/// while explain ends in `stop=`.
fn is_unconfirmed_preview_gap(finding: &Finding) -> bool {
    finding.is_candidate_actionable()
        && matches!(
            finding.class,
            ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
        )
        && triage::is_preview_limited(finding)
        && !triage::is_static_limited(finding)
        // #20570: with no `missing=` value, a finding whose existing tests
        // ripr could not follow is a limit, not a listed gap to write a test
        // for. It keeps its row, its class count and its `limits=` entry.
        && !(existing_tests_not_followed(finding)
            && finding.activation.missing_discriminators.is_empty())
}

/// How many listed records are gaps the static evidence cannot confirm
/// (#13803): the open weak-assertion rows behind a reach-only limit, or the
/// preview-only gap records of a limited-records report. It follows the body
/// path exactly, so the header never counts a record the body does not list
/// and never reads `gaps=0` alone beside a listed gap. Zero whenever a
/// confirmed gap is listed, because those paths print no limited records.
fn unconfirmed_gap_count(
    triage: &HumanTriage<'_>,
    gaps: &[&Finding],
    output: &CheckOutput,
) -> usize {
    if !should_emit_stop(gaps) {
        return 0;
    }
    let open = open_limited_findings(triage);
    if !open.is_empty() {
        return open.len();
    }
    let limited = limited_record_findings(triage);
    // #20302: a limit awaiting its first test is listed work too.
    let awaiting = awaiting_test_findings(&limited, output);
    limited
        .into_iter()
        .filter(|finding| {
            is_unconfirmed_preview_gap(finding) || awaiting.iter().any(|row| row.id == finding.id)
        })
        .count()
}

/// The limited records the completion verdict says still await a first test
/// from this diff ([`CheckOutput::limits_awaiting_a_test`], #20302). The
/// decision is the app's; this only keeps it to the rows this report lists.
fn awaiting_test_findings<'a>(limited: &[&'a Finding], output: &CheckOutput) -> Vec<&'a Finding> {
    let awaiting = output.limits_awaiting_a_test();
    limited
        .iter()
        .copied()
        .filter(|finding| awaiting.iter().any(|row| row.id == finding.id))
        .collect()
}

/// The header's gap facts, each owned by the body path that prints it.
struct HeaderCounts {
    /// Confirmed test-side gaps (`gaps=`), counting identical rows once.
    gaps: usize,
    /// Gap findings folded into an identical row (`folded_gaps=`, #14338).
    folded: usize,
    /// Listed gaps the static evidence cannot confirm (`unconfirmed_gaps=`).
    unconfirmed: usize,
    /// A guided repair start the agent can run now (`repairable=1`).
    repairable: bool,
}

/// Bounded explicit-policy disclosure (#13185): the path that ran,
/// reconciled counts, a few suppressed selectors, and expired/unmatched
/// warnings. Emits nothing without `CheckOutput.suppression`, so default
/// bytes stay unchanged.
fn push_suppression_policy_disclosure(out: &mut String, output: &CheckOutput) {
    let Some(suppression) = &output.suppression else {
        return;
    };
    let original = output.findings.len();
    let suppressed = suppression.suppressed.len();
    let withheld = output.withheld_finding_ids();
    let considered = output
        .findings
        .iter()
        .filter(|finding| !withheld.contains(finding.id.as_str()))
        .count();
    let mut line = format!(
        "policy={}|original={original}|considered={considered}|suppressed={suppressed}",
        field(&suppression.policy_path),
    );
    let opt_out_only = output
        .owner_opt_outs
        .iter()
        .filter(|opt_out| {
            !suppression
                .suppressed
                .iter()
                .any(|entry| entry.finding_id == opt_out.finding_id)
        })
        .count();
    if opt_out_only > 0 {
        line.push_str(&format!("|opt_out={opt_out_only}"));
    }
    out.push_str(&line);
    out.push('\n');
    for entry in suppression
        .suppressed
        .iter()
        .take(MAX_SUPPRESSED_PREVIEW_LINES)
    {
        out.push_str(&format!(
            "suppressed={}|selector={}\n",
            field(&entry.finding_id),
            field(&entry.selector),
        ));
    }
    if suppression.suppressed.len() > MAX_SUPPRESSED_PREVIEW_LINES {
        out.push_str(&format!(
            "+{} more suppressed findings; `--format json` lists all\n",
            suppression.suppressed.len() - MAX_SUPPRESSED_PREVIEW_LINES
        ));
    }
    for warning in suppression.warnings.iter().take(MAX_POLICY_WARNING_LINES) {
        out.push_str(&format!("policy_warning={}\n", field(warning)));
    }
    if suppression.warnings.len() > MAX_POLICY_WARNING_LINES {
        out.push_str(&format!(
            "+{} more policy warnings; `--format json` lists all\n",
            suppression.warnings.len() - MAX_POLICY_WARNING_LINES
        ));
    }
}

fn header_line(output: &CheckOutput, considered: &[&Finding], counts: HeaderCounts) -> String {
    let mut by_class: BTreeMap<&'static str, usize> = BTreeMap::new();
    for finding in considered {
        *by_class.entry(finding.class.as_str()).or_default() += 1;
    }
    let mut line = format!(
        "#ripr agent static-advisory base={} findings={} gaps={}",
        output.base.as_deref().unwrap_or("-"),
        considered.len(),
        counts.gaps,
    );
    if counts.folded > 0 {
        // #14338: say how many findings share a printed row, so `gaps=`
        // (one test to write per row) still reconciles with `findings=`.
        line.push_str(&format!(" folded_gaps={}", counts.folded));
    }
    if counts.unconfirmed > 0 {
        // #13803: `gaps=` counts confirmed gaps only; a listed preview-only
        // or reach-limited gap is counted here so the header agrees with
        // the records and the `open=` line below it.
        line.push_str(&format!(" unconfirmed_gaps={}", counts.unconfirmed));
    }
    if counts.repairable {
        // A preview finding is never a counted gap, but `ripr agent repair`
        // can start its gap; say so beside `gaps=` instead of leaving `gaps=0`
        // to read as "nothing to repair" (#13599).
        line.push_str(" repairable=1");
    }
    for (class, count) in by_class {
        line.push_str(&format!(" {class}={count}"));
    }
    line.push('\n');
    line
}

fn terminal_line(
    triage: &HumanTriage<'_>,
    output: &CheckOutput,
    drill_in: Option<&FindingDrillIn>,
) -> String {
    match triage::check_case_for_triage(triage, output) {
        NextActionCheckCase::TopGap => {
            // The selected finding is limited or preview-only, so it is not a
            // test-side gap even though the triage names it.
            "stop=no test-side gap is offered for the selected finding; see `limits=`\n".to_string()
        }
        NextActionCheckCase::NoDiffFinding => {
            "done=no weak or unobserved gap left to fix from the test side; static advisory, not runtime proof\n"
                .to_string()
        }
        NextActionCheckCase::CandidateFilterHidAll => {
            "stop=every finding is base-side or unresolved, none is a current test-side gap\n"
                .to_string()
        }
        NextActionCheckCase::SuppressedByPolicy => {
            // #13819: name the owner opt-out when it, not a policy, withheld
            // findings.
            match (output.suppression.is_some(), output.owner_opt_outs.is_empty()) {
                (false, false) => {
                    "stop=all findings are withheld by owner opt-out (owner_mutants_skip)\n"
                        .to_string()
                }
                (true, false) => {
                    "stop=all findings are suppressed by policy or withheld by owner opt-out (owner_mutants_skip)\n"
                        .to_string()
                }
                _ => "stop=all findings are suppressed by policy\n".to_string(),
            }
        }
        NextActionCheckCase::StaticLimited => {
            // #13238: the terminal line must not claim nothing more is
            // fixable. #17221: for a named unresolved edge it carries the
            // shared human action (tests cannot close that limitation);
            // otherwise it names the documented co-located-test route. The
            // bounded records above carry the locations.
            match shared_computed_arm_stop(triage.selected, output)
                .or_else(|| {
                    // The selected finding's own step names an assertion to
                    // check; a group it does not belong to must not hide it.
                    triage
                        .selected
                        .filter(|finding| unresolved_edge_guidance(finding).is_none())
                        .and_then(unreported_gap_stop)
                })
                .or_else(|| limited_edge_stop(triage))
            {
                Some(stop) => format!("{stop}\n"),
                None => UNTRACED_LIMIT_STOP.to_string(),
            }
        }
        NextActionCheckCase::PreviewAdvisory => {
            // #13277/#13599: whether a guided repair can start is the shared
            // gap-bound decision the human `Next` block prints, never a
            // language-wide claim. A startable gap is an `open=` state that
            // points at the start command, not a `stop=`.
            match triage::gap_repair_start(triage.selected, drill_in) {
                Some(start) if start.command.is_some() => {
                    "open=preview-language evidence is advisory only, not a confirmed gap; ripr agent repair can start the repair for this gap, run the next= command; static advisory, not runtime proof\n"
                        .to_string()
                }
                Some(_) => {
                    "open=preview-language evidence is advisory only, not a confirmed gap; ripr agent repair can start the repair for this gap once your uncommitted production change is committed; static advisory, not runtime proof\n"
                        .to_string()
                }
                // The selected preview finding already reads exposed: there
                // is no test-side gap to repair, matching the human `Safe next
                // action` ("there is no repair to make"). A `stop=` saying an
                // improvement "may still be possible" sent agents looking for
                // work after their test closed the gap.
                None if triage.selected.is_some_and(|finding| {
                    finding.class == ExposureClass::Exposed && !triage::is_static_limited(finding)
                }) =>
                {
                    "done=preview-language evidence is advisory only; a related test appears to observe this change, so there is no test-side gap to fix; verify the assertion independently; static advisory, not runtime proof\n"
                        .to_string()
                }
                // #18721: for a Python finding with no repair card, a named
                // analysis limit is the reason, not the language. Say so and
                // give the same by-hand step as the human `Safe next action`
                // (`python_preview_safe_action`), instead of hinting that a
                // test-side improvement is waiting. A carded finding keeps its
                // card route; TypeScript named limitations leave
                // `static_limit_kind` unset (#7384) and keep this line.
                None if triage.selected.is_some_and(existing_tests_not_followed) => {
                    let stop = if triage
                        .selected
                        .is_some_and(|finding| finding.activation.missing_discriminators.is_empty())
                    {
                        UNFOLLOWED_TESTS_STOP
                    } else {
                        UNFOLLOWED_TESTS_CHECK_STOP
                    };
                    format!("{stop}\n")
                }
                None => match triage
                    .selected
                    .filter(|finding| {
                        finding.language == Some(crate::domain::LanguageId::Python)
                            && crate::output::python_repair_card::python_repair_card(finding)
                                .is_none()
                    })
                    .and_then(|finding| finding.static_limit_kind.as_ref())
                {
                    Some(kind) => format!(
                        "stop=an analysis limit ({}) keeps ripr from judging whether a test notices this preview-language change, so no guided repair is offered; check by hand whether a test observes it; static advisory, not runtime proof\n",
                        super::evidence_lines::plain_static_limit(kind.as_str())
                    ),
                    None => "stop=preview-language evidence is advisory only and offers no guided repair route for this finding; an independent test-side improvement may still be possible; static advisory, not runtime proof\n"
                        .to_string(),
                },
            }
        }
        // #14423: on the base branch the empty range is the base compared
        // with itself; name the last-commit rerun the human view prints
        // instead of leaving REV to be guessed.
        NextActionCheckCase::ScopeMissing if triage::last_commit_retry_applies(output) => {
            format!(
                "stop=nothing was analyzed: HEAD is at the comparison base `{}`, so the diff is empty; to check the last commit run `{}`\n",
                output.base.as_deref().unwrap_or_default(),
                triage::last_commit_retry_command(
                    output,
                    triage::last_commit_retry_is_committed(output),
                    Some("agent")
                )
            )
        }
        NextActionCheckCase::ScopeMissing => {
            "stop=nothing was analyzed (no scope); pass --base REV, --diff FILE or --worktree\n"
                .to_string()
        }
    }
}

/// `limits=` names the considered findings that are not test-side gaps, by
/// class, so a clean-looking gap list never hides them (the `github` format
/// drops them silently).
fn push_limits(out: &mut String, considered: &[&Finding], gaps: &[&Finding]) {
    let mut by_class: BTreeMap<&'static str, usize> = BTreeMap::new();
    for finding in considered {
        if finding.class == ExposureClass::Exposed {
            continue;
        }
        if gaps.iter().any(|gap| gap.id == finding.id) {
            continue;
        }
        *by_class.entry(finding.class.as_str()).or_default() += 1;
    }
    if by_class.is_empty() {
        return;
    }
    let parts: Vec<String> = by_class
        .into_iter()
        .map(|(class, count)| format!("{class}:{count}"))
        .collect();
    out.push_str(&format!("limits={}\n", parts.join(",")));
}

/// The command to run next. A top gap drills in with the navigation's
/// scope-bound `ripr explain` (the same route the human digest prints, and
/// the canonical action's `detail_route`), because a bare finding id does not
/// resolve outside the run that produced it. Other states take the canonical
/// next action's own command, when it has one; a non-executable action prints
/// nothing here because the `done=`/`stop=` line already says why.
fn next_line(
    triage: &HumanTriage<'_>,
    output: &CheckOutput,
    gaps: &[&Finding],
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) -> Option<String> {
    if let Some(gap) = gaps.first() {
        return explain_next_line(&gap.id, output, drill_in);
    }
    let action =
        triage::canonical_next_action_for_triage(triage, output, drill_in, provenance).ok()?;
    action.command()?;
    let lines = render_next_action_plain_at_root(&action, Some(&output.root));
    let command = lines.first()?.trim().strip_prefix("Next:")?.trim();
    Some(format!("next={command}"))
}

/// Use the existing navigation owner for both presentations. Policy-bearing
/// reports retain the human route: agent explain rejects `--from` with
/// `--suppression-policy`, and this projection does not carry the artifact/live
/// distinction. Even an empty policy has that constraint, so use the producer's
/// presence marker. Context and other commands must not inherit this option.
pub(super) fn explain_next_line(
    finding_id: &str,
    output: &CheckOutput,
    drill_in: Option<&FindingDrillIn>,
) -> Option<String> {
    // #13502: a candidate-tree subject cannot be replayed by `explain`; name
    // no command rather than one that analyzes the live checkout.
    if matches!(
        drill_in,
        Some(FindingDrillIn::Commands(navigation)) if navigation.finding_routes_withheld()
    ) {
        return None;
    }
    let command = match (drill_in, output.suppression.is_some()) {
        (Some(FindingDrillIn::Commands(navigation)), false) => {
            navigation.explain_command_compact(finding_id)
        }
        (Some(FindingDrillIn::Commands(navigation)), true) => {
            navigation.explain_command(finding_id)
        }
        (None, false) => format!(
            "ripr explain --format agent {}",
            crate::output::path::prose_path_text(finding_id)
        ),
        (None, true) => format!(
            "ripr explain {}",
            crate::output::path::prose_path_text(finding_id)
        ),
    };
    Some(format!("next={command}"))
}

struct TestRef {
    key: (String, usize, String),
    line: String,
}

/// Index (1-based) of `test` in the shared table, adding it on first use so a
/// test that grips several gaps is written once.
fn intern_test(tests: &mut Vec<TestRef>, root: &Path, test: &RelatedTest) -> usize {
    let key = (
        repository_display_path(root, &test.file),
        test.line,
        test.name.clone(),
    );
    if let Some(index) = tests.iter().position(|known| known.key == key) {
        return index + 1;
    }
    let mut line = format!(
        "{}:{} {} {}",
        field(&key.0),
        key.1,
        field(&test.name),
        test.oracle_kind.as_str()
    );
    if let Some(oracle) = test
        .oracle
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        line.push_str(&format!(" `{}`", clip(oracle)));
    }
    if let Some(miss) = test.miss {
        line.push_str(&format!(" miss={}", miss.as_str()));
    }
    tests.push(TestRef { key, line });
    tests.len()
}

/// Gap findings with one row each, in triage order (#14338). Two findings
/// fold only when everything their records would print agrees except the
/// id: class, location, expression, `missing=`, the strongest related test
/// (its full `tN=` line) and the `stages=` row, compared unclipped. Then
/// one test closes both, so a second row would only make an agent plan a
/// second test. The first finding in triage order keeps the row, so the top
/// gap and `next=` are unchanged; any difference keeps the rows separate
/// (fail closed).
///
/// #14713: a `predicate` probe on a single struct-literal field initializer
/// (`verbose: a || b,`) also folds into the `field_construction` row for the
/// same initializer when that row is already kept, the class, location,
/// strongest test and `stages=` row agree, the predicate names no missing
/// discriminator value of its own, and every `missing` line the predicate
/// carries is also on the field row. A predicate-only line (for example "No
/// detected boundary input for the changed predicate", or a pairing or mask
/// summary) keeps the predicate row, since it is advice the field row does
/// not give. The field row need not rank first. Folding claims only that the
/// predicate row would repeat the field row; it does not claim that a test of
/// the field settles the predicate. The field row is kept wherever it ranks,
/// so `next=` names the first printed row.
fn fold_identical_gap_rows<'a>(root: &Path, gaps: &[&'a Finding]) -> Vec<&'a Finding> {
    let field_rows: Vec<(String, &[String])> = gaps
        .iter()
        .filter_map(|finding| {
            field_construction_row_key(root, finding).map(|key| (key, finding.missing.as_slice()))
        })
        .collect();
    let mut seen: Vec<String> = Vec::new();
    let mut rows = Vec::with_capacity(gaps.len());
    for finding in gaps {
        let key = gap_row_key(root, finding);
        if seen.contains(&key) {
            continue;
        }
        if predicate_field_twin_key(root, finding).is_some_and(|twin| {
            field_rows.iter().any(|(key, field_missing)| {
                *key == twin
                    && finding
                        .missing
                        .iter()
                        .all(|line| field_missing.contains(line))
            })
        }) {
            continue;
        }
        seen.push(key);
        rows.push(*finding);
    }
    rows
}

/// The fold identity of a `field_construction` gap whose expression is one
/// field initializer, `<field>: <value>` with an optional trailing comma:
/// the value plus everything the two rows must share (see
/// `fold_identical_gap_rows`). `None` for any other finding.
fn field_construction_row_key(root: &Path, finding: &Finding) -> Option<String> {
    if finding.probe.family != ProbeFamily::FieldConstruction {
        return None;
    }
    let expression = finding.probe.expression.trim();
    let expression = expression.strip_suffix(',').unwrap_or(expression);
    let (field, value) = expression.split_once(':')?;
    let field = field.trim();
    let value = value.trim();
    let is_field_name = !field.is_empty()
        && field
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        && !field.starts_with(|ch: char| ch.is_ascii_digit());
    // `a::b` paths and `x: T` in other positions are not initializers.
    if !is_field_name || value.is_empty() || value.starts_with(':') {
        return None;
    }
    Some(twin_fold_key(root, finding, value))
}

/// The fold identity a `predicate` gap would share with its field
/// initializer twin. `None` when the predicate names a missing value of its
/// own, which keeps its row.
fn predicate_field_twin_key(root: &Path, finding: &Finding) -> Option<String> {
    if finding.probe.family != ProbeFamily::Predicate
        || !finding.activation.missing_discriminators.is_empty()
    {
        return None;
    }
    let value = finding.probe.expression.trim();
    let value = value.strip_suffix(',').unwrap_or(value).trim();
    (!value.is_empty()).then(|| twin_fold_key(root, finding, value))
}

fn twin_fold_key(root: &Path, finding: &Finding, value: &str) -> String {
    // The test's identity and oracle, without its `miss=`: the two probes
    // word why the same assertion misses differently (the field row says
    // `missing_exact_assertion`, the predicate `observation_unconfirmed`);
    // the test's identity is what both rows must share.
    let test = finding.headline_related_test().map(|test| {
        format!(
            "{}:{} {} {} {:?}",
            repository_display_path(root, &test.file),
            test.line,
            test.name,
            test.oracle_kind.as_str(),
            test.oracle,
        )
    });
    let (_, stages) = test_and_stages_key(root, finding);
    format!(
        "{}\n{}:{}\n{:?}\n{:?}\n{}",
        finding.class.as_str(),
        repository_display_path(root, &finding.probe.location.file),
        finding.probe.location.line,
        value,
        test,
        stages
    )
}

/// What a gap's records say, without its id (see `fold_identical_gap_rows`).
/// Built from the unclipped values, and from every missing discriminator
/// value rather than the one printed, so two findings that differ past the field
/// budget or in a later missing value never fold.
fn gap_row_key(root: &Path, finding: &Finding) -> String {
    // Every missing discriminator value; the `missing` prose only when it is
    // the fallback `missing=` prints, since its wording differs by probe
    // family ("no exact error variant" vs "no strong discriminator") for
    // one value.
    // Each fact also keys its shape, flow sink and drafted boundary call: one
    // value asserted at two different sinks, or drafted against two different
    // calls, is two tests.
    // #14820: an unreferenced owner prints the owner hint, so the key uses it.
    let missing: Vec<String> = if finding.activation.missing_discriminators.is_empty() {
        unreferenced_owner_hint(finding)
            .map(|hint| vec![hint])
            .unwrap_or_else(|| finding.missing.clone())
    } else {
        finding
            .activation
            .missing_discriminators
            .iter()
            .map(|fact| {
                format!(
                    "{:?} {:?} {:?} {:?}",
                    fact.value, fact.shape, fact.flow_sink, fact.drafted_boundary
                )
            })
            .collect()
    };
    let (test, stages) = test_and_stages_key(root, finding);
    format!(
        "{}\n{}:{}\n{:?}\n{:?}\n{:?}\n{}",
        finding.class.as_str(),
        repository_display_path(root, &finding.probe.location.file),
        finding.probe.location.line,
        finding.probe.expression,
        missing,
        test,
        stages
    )
}

/// The strongest related test's full `tN=` identity and the `stages=` row,
/// compared unclipped by both row folds.
fn test_and_stages_key(root: &Path, finding: &Finding) -> (Option<String>, String) {
    let test = finding.headline_related_test().map(|test| {
        format!(
            "{}:{} {} {} {:?} {:?}",
            repository_display_path(root, &test.file),
            test.line,
            test.name,
            test.oracle_kind.as_str(),
            test.oracle,
            test.miss.map(|miss| miss.as_str())
        )
    });
    let stages = crate::output::stage_rows::stage_rows_agent_line(
        &crate::output::stage_rows::evidence_stage_rows(finding),
    );
    (test, stages)
}

fn gap_line(root: &Path, finding: &Finding, test_ref: Option<usize>, with_missing: bool) -> String {
    gap_row(root, finding, test_ref, with_missing, None, true)
}

/// The `stop=` record for a limited finding that has no concrete
/// discriminator: `limit=KIND` takes the place of `missing=`.
fn limit_row(root: &Path, finding: &Finding, test_ref: Option<usize>) -> String {
    let kind = finding
        .static_limit_kind
        .and_then(|kind| serde_json::to_value(kind).ok())
        .and_then(|value| value.as_str().map(str::to_string));
    gap_row(root, finding, test_ref, false, kind, false)
}

fn gap_row(
    root: &Path,
    finding: &Finding,
    test_ref: Option<usize>,
    with_missing: bool,
    limit: Option<String>,
    show_missing: bool,
) -> String {
    // In-root gap rows join to the JSON finding even when the producer
    // joined a relative --root to its file. Folding still uses the original key.
    let file = &finding.probe.location.file;
    let shared = crate::analysis::finding_location_text(root, file);
    let path = shared
        .strip_prefix("./")
        .map_or_else(|| repository_display_path(root, file), str::to_owned);
    let location = format!("{path}:{}", finding.probe.location.line);
    // An open limited finding has no established missing discriminator; its
    // `missing` text is the limitation prose, which is not a value to assert.
    let owner_hint = unreferenced_owner_hint(finding);
    let missing = finding
        .activation
        .missing_discriminators
        .first()
        .map(|fact| fact.value.as_str())
        .or(owner_hint.as_deref())
        .or_else(|| finding.missing.first().map(String::as_str))
        .filter(|_| with_missing)
        .unwrap_or("-");
    // The row shows one fact; `(+N more)` tells a reader that explain has the
    // rest, so a single code value is never mistaken for the whole check.
    // Counts distinct discriminator values; `finding.missing` prose lines are
    // generic labels, not further facts.
    // A plain loop: a map/collect chain here sends ripr's own PR-evidence
    // check past its time budget (#13884).
    let mut values: Vec<&str> = Vec::new();
    for fact in &finding.activation.missing_discriminators {
        if !values.contains(&fact.value.as_str()) {
            values.push(fact.value.as_str());
        }
    }
    let more = values.len().saturating_sub(1);
    let missing = if with_missing && more > 0 {
        format!("{} (+{more} more)", clip(missing))
    } else {
        clip(missing)
    };
    let test = test_ref.map_or_else(|| "-".to_string(), |index| format!("t{index}"));
    // A limited row with no concrete discriminator names the producer's limit kind (its serde spelling) instead of
    // `missing=-`; with no kind named the row carries neither field, as
    // `explain` prints `limit=` only for a named kind.
    let gap = match (limit, show_missing) {
        (Some(kind), _) => format!("limit={}|", field(&kind)),
        (None, true) => format!("missing={}|", field(&missing)),
        (None, false) => String::new(),
    };
    let expression = crate::output::flow_sink_line::wrapped_python_preview(finding)
        .unwrap_or(&finding.probe.expression);
    format!(
        "{}|{}|{}|{}test={}|id={}",
        finding.class.as_str(),
        field(&location),
        field(&clip(&crate::output::flow_sink_line::with_arm_result(
            finding, expression
        ))),
        gap,
        test,
        crate::output::path::prose_path_text(&finding.id)
    )
}

/// The agent `stop=` line for a static limit whose producer named the
/// unresolved edge: the shared human-surface action from
/// [`crate::output::next_step::analyzer_limitation_guidance`], collapsed to
/// one field (#17221). An owner exposed to another language carries its
/// producer's step, which sends the reader to that language's tests instead of
/// a same-language one (#21046). `None` keeps the generic co-located-test route.
fn unresolved_edge_stop(finding: &Finding) -> Option<String> {
    let guidance = unresolved_edge_guidance(finding)?;
    Some(format!(
        "stop={}; static advisory, not runtime proof",
        field(one_line_step(finding, &guidance).trim_end_matches('.'))
    ))
}

/// The step a finding's unresolved edge carries: one owner for the selected
/// finding's line and for the group a counted line names (#20723).
fn unresolved_edge_guidance(finding: &Finding) -> Option<String> {
    crate::output::next_step::analyzer_limitation_guidance(finding).or_else(|| {
        (finding.static_limit_kind
            == Some(crate::domain::StaticLimitKind::CrossLanguageOracleVisibilityUnresolved))
        .then(|| finding.recommended_next_step.clone())
        .flatten()
    })
}

/// The agent `stop=` line for a current finding the producer did not report as
/// a gap (`gap_evidence_unresolved`) because it could not follow an existing
/// test's check: the producer's own step, which names the assertion to check
/// first (#20570).
fn unreported_gap_stop(finding: &Finding) -> Option<String> {
    let withheld = finding.is_candidate_actionable()
        && finding.class != ExposureClass::Exposed
        && finding
            .stop_reasons
            .contains(&crate::domain::StopReason::GapEvidenceUnresolved);
    let step = withheld.then(|| crate::output::next_step::reconcile_next_step(finding))?;
    (!step.trim().is_empty()).then(|| {
        format!(
            "stop={}; static advisory, not runtime proof",
            field(one_line_step(finding, &step).trim_end_matches('.'))
        )
    })
}

/// A next step with its file names spelled before [`field`] collapses it.
fn one_line_step(finding: &Finding, step: &str) -> String {
    crate::output::next_step::with_names_on_one_line(std::path::Path::new("."), finding, step)
}

/// One line, `|`-safe: whitespace collapses and the field separator is
/// escaped so a record always splits into the same number of fields.
fn field(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "\\|")
}

fn clip(value: &str) -> String {
    let collapsed = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= FIELD_BUDGET {
        return collapsed;
    }
    let mut clipped: String = collapsed.chars().take(FIELD_BUDGET).collect();
    clipped.push('…');
    clipped
}
