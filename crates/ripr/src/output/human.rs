//! Human (terminal) rendering of `ripr check` output.
//!
//! Renders a `CheckOutput` as bounded or full text: header summary, analysis
//! outcome disclosures (working-tree, committed-history, unanalyzed scope),
//! and per-finding drill-in. Classification lives upstream; triage and
//! next-action selection are delegated to the `triage` submodule and `domain`.

use crate::app::{CheckDiffProvenance, CheckOutput, FindingDrillIn, FindingNavigation};
use crate::config::RiprConfig;
use crate::domain::Finding;
pub(crate) use crate::terminal_text::terminal_safe;
use std::collections::BTreeSet;
use std::path::Path;

/// RIPR-SPEC-0112 disclosure. A committed-history diff (forced with
/// `--committed`; a dirty tree is otherwise read as a working tree by default,
/// RIPR-SPEC-0116) reads every source and test file as committed at `HEAD`,
/// so uncommitted edits and new files count neither in the diff nor as test
/// evidence. Dropping `--committed`, or `--worktree`, is the remedy for the
/// tracked subset — the wording matches `check --help`, which documents
/// "staged and unstaged tracked edits" (#5258). Committing works too, but
/// staging alone does not change a committed-history diff.
const UNANALYZED_WORKING_TREE_NOTE: &str = "\nNote: uncommitted source and test changes were not analyzed; \
this run read each file as committed at HEAD; drop `--committed` (or pass `--worktree`) to \
include staged and unstaged tracked edits (for example `ripr check --worktree`).\n";

/// #5258: untracked files are absent from the committed and working-tree
/// diffs (the latter covers tracked edits only), so the note must name the
/// real repair — staging — instead of sending the reader through a second
/// empty `no_scope` run. Fires whenever untracked routed files exist in an
/// unanalyzed working-tree state; it also states what `--worktree` does add,
/// so a mixed tracked-plus-untracked tree keeps one accurate note. Paths are
/// control-escaped (`escape_terminal_display`) before display: a crafted
/// filename cannot forge report lines or inject terminal control (#2142
/// review, #5398 review).
fn unanalyzed_working_tree_note(output: &CheckOutput) -> String {
    let untracked = &output.untracked_working_tree_source_paths;
    let ignored = &output.ignored_working_tree_source_paths;
    // #7467: the ignored sentence is appended, never interleaved, so the
    // untracked-only render below stays byte-identical.
    if ignored.is_empty() {
        if untracked.is_empty() {
            return UNANALYZED_WORKING_TREE_NOTE.to_string();
        }
        let listing =
            crate::output::analyzed_revisions::name_paths(untracked, escape_terminal_display);
        return format!(
            "\nNote: uncommitted source and test changes were not analyzed; this run read each \
              file as committed at HEAD, and `--worktree` adds staged and unstaged tracked edits only. \
              Untracked files ({listing}) are not in either diff yet; stage them first (`git add <paths>`, \
              or `git add -N <paths>` intent-to-add makes a new file visible to `--worktree`) and \
              rerun `ripr check --worktree`, or pass `--diff PATH`.\n"
        );
    }
    let mut note = String::from(
        "\nNote: uncommitted source and test changes were not analyzed; this run read each \
         file as committed at HEAD, and `--worktree` adds staged and unstaged tracked edits only. ",
    );
    if !untracked.is_empty() {
        let listing =
            crate::output::analyzed_revisions::name_paths(untracked, escape_terminal_display);
        note.push_str(&format!(
            "Untracked files ({listing}) are not in either diff yet; stage them first (`git add <paths>`, \
             or `git add -N <paths>` intent-to-add makes a new file visible to `--worktree`) and \
             rerun `ripr check --worktree`, or pass `--diff PATH`. "
        ));
    }
    let listing = crate::output::analyzed_revisions::name_paths(ignored, escape_terminal_display);
    note.push_str(&format!(
        "Gitignored files ({listing}) are invisible to both; stage them first with `git add -f` \
         (`git add -f -N <paths>` force intent-to-add makes a new file visible to `--worktree`) and \
         rerun `ripr check --worktree`, or pass `--diff PATH`.\n"
    ));
    note
}

/// A live Git comparison can put the known untracked files beside its
/// analyzed revisions. Other inputs keep the existing disclosure fallback.
fn has_untracked_header(output: &CheckOutput) -> bool {
    output.analyzed_revisions.is_some()
        && !output.untracked_working_tree_source_paths.is_empty()
        && crate::output::analyzed_revisions::untracked_is_relevant(output)
}

/// The bounded empty-scope action can own the remedy instead of the header.
/// The outside-root action, when present, remains the triage priority.
fn untracked_repair_in_start_here(output: &CheckOutput) -> bool {
    has_untracked_header(output)
        && output.outside_root_changes.is_none()
        && output.findings.is_empty()
        && (output.no_scope_provided || triage::explicit_range_is_empty(output))
}

fn untracked_repair(output: &CheckOutput) -> &'static str {
    if crate::output::analyzed_revisions::is_working_tree_read(output) {
        "run `git add -N <paths>` for the new files, then re-run `ripr check`, or pass `--diff PATH`"
    } else {
        "run `git add -N <paths>` for the new files, then `ripr check --worktree` to include them and any staged or unstaged tracked edits, or pass `--diff PATH`"
    }
}

/// In the bounded report a live untracked disclosure lives in the header.
/// Gitignored files still need their separate force intent-to-add repair.
fn render_working_tree_disclosure(out: &mut String, output: &CheckOutput, bounded: bool) {
    let untracked_disclosed = bounded && has_untracked_header(output);
    if output.unanalyzed_working_tree && !untracked_disclosed {
        out.push_str(&unanalyzed_working_tree_note(output));
        return;
    }
    let ignored = if crate::output::analyzed_revisions::is_working_tree_read(output) {
        if !untracked_disclosed {
            let reading = untracked_reading(output);
            if let Some(message) = crate::output::analyzed_revisions::working_tree_untracked_message(
                &reading.rest,
                escape_terminal_display,
            ) {
                out.push_str(&format!("\nNote: {message}\n"));
                if reading.rest_may_hold_tests {
                    out.push_str(&format!(
                        "Note: {}.\n",
                        crate::output::analyzed_revisions::UNTRACKED_MAY_HOLD_TESTS
                    ));
                }
            }
            if let Some(message) = crate::output::analyzed_revisions::untracked_tests_read_message(
                &reading,
                escape_terminal_display,
            ) {
                out.push_str(&format!("\nNote: {message}\n"));
            }
        }
        crate::output::analyzed_revisions::working_tree_ignored_message(
            &output.ignored_working_tree_source_paths,
            escape_terminal_display,
        )
    } else {
        crate::output::analyzed_revisions::committed_history_ignored_message(
            &output.ignored_working_tree_source_paths,
            escape_terminal_display,
        )
    };
    if let Some(message) = ignored {
        out.push_str(&format!("\nNote: {message}\n"));
    }
}

/// Render the bounded triage report in the default human-readable CLI format.
pub fn render(output: &CheckOutput) -> String {
    terminal_safe(render_bounded_with_config(output, &RiprConfig::default()))
}

#[cfg(test)]
pub(crate) fn render_with_config(output: &CheckOutput, config: &RiprConfig) -> String {
    render_bounded_with_config(output, config)
}

/// The one finding the default human render selects as its top gap, so the
/// check pipeline can decide that finding's stub route before rendering
/// (#5471) without a second selection rule.
pub(crate) fn selected_triage_finding<'a>(
    output: &'a CheckOutput,
    config: &RiprConfig,
) -> Option<&'a Finding> {
    triage::select_human_triage(output, config).selected
}

/// The gap the selected finding leads ahead of only because no test reaches it
/// (#21212), so the check pipeline can look up that gap's repair start.
pub(crate) use triage::displaced_gap_in;

/// The selected subject and the eligible rows from the first 20 omitted
/// findings in report order, which is the stub-route cutoff rather than the
/// displayed Hidden window. The app resolves these before rendering, without
/// inventing a second selection/currentness policy.
pub(crate) fn stub_route_subjects<'a>(
    output: &'a CheckOutput,
    config: &RiprConfig,
) -> (Option<&'a Finding>, Vec<&'a Finding>) {
    let triage = triage::select_human_triage(output, config);
    (triage.selected, triage::hidden_stub_route_findings(&triage))
}

/// The JSON `finding_routes` entry for one finding (#11976); see
/// [`triage::finding_routes_json`].
pub(crate) fn finding_routes_json(
    navigation: &crate::app::FindingNavigation,
    finding: &crate::domain::Finding,
) -> serde_json::Value {
    triage::finding_routes_json(navigation, finding)
}

/// Project the check producer's canonical next action for a navigation-aware
/// render. `None` when the producer cannot bind a subject; JSON callers omit
/// the member rather than inventing a committed-source default or executable
/// route (#7258).
pub(crate) fn canonical_next_action_for_check(
    output: &CheckOutput,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) -> Option<crate::domain::CanonicalNextActionV1> {
    let triage = triage::select_human_triage(output, config);
    triage::canonical_next_action_for_triage(&triage, output, drill_in, provenance).ok()
}

pub(crate) fn render_bounded_with_config(output: &CheckOutput, config: &RiprConfig) -> String {
    let drill_in = FindingDrillIn::Commands(FindingNavigation::legacy());
    // Library callers declare no provenance; the adapter falls back to the
    // committed-history derivation from `output.base`.
    render_bounded_with_config_and_navigation(
        output,
        config,
        Some(&drill_in),
        CheckDiffProvenance::CommittedHistory,
    )
}

/// #4012: the no-scope note must describe what was actually analyzed. When
/// the disclosure fires on an established base (empty `<base>...HEAD`
/// range), name the compared base instead of claiming no scope was
/// provided; only a run with no established base keeps the legacy note.
fn render_no_scope_note(output: &CheckOutput) -> String {
    // RIPR-SPEC-0116: a working-tree read diffs the merge base of the base
    // and HEAD against the working tree, not `<base>...HEAD`.
    if let Some(base) = output.base.as_deref()
        && crate::output::analyzed_revisions::is_working_tree_read(output)
    {
        return format!(
            "\nNote: the working tree has no analyzable changed files against `{base}` (diff from \
             the merge base of `{base}` and HEAD to the working tree), so there was nothing to \
             analyze. Deleted files, submodule pointer changes and files ripr does not analyze \
             are not counted, so this empty result does NOT mean no behavior changed.\n",
        );
    }
    if let Some(base) = output.base.as_deref() {
        format!(
            "\nNote: `{base}...HEAD` has no analyzable changed files, so there was nothing to analyze. \
             The compared base was `{base}`. Deleted files, submodule pointer changes and files \
             ripr does not analyze are not counted, so this empty result does NOT mean no behavior changed.\n",
        )
    } else {
        format!(
            "\nNote: no analysis scope was provided — `ripr check` is diff-first. \
             Run `{}` with BASE set to an existing ref to analyze your changes, or \
             `{}` for whole-repository exploration. \
             An empty result here does NOT mean your changed behavior is covered.\n",
            crate::domain::NO_SCOPE_BASE_COMMAND,
            crate::domain::WHOLE_REPO_PILOT_COMMAND,
        )
    }
}

/// The caveat an empty range adds beyond the triage `Safe next action` (#9922).
const EMPTY_RANGE_CAVEAT_NOTE: &str = "\nNote: deleted files, submodule pointer changes and files ripr does not analyze are not counted, so this empty result does NOT mean no behavior changed.\n";

/// The note an empty human result carries. An explicit `--base` that resolves
/// to a range with no analyzable changed files (for example `--base HEAD`, or
/// the base branch while on it) used to print only "No diff-derived static
/// exposure probes found.", leaving a reader to guess whether ripr ran at all
/// (#9033). The explicit-base and default-base notes share this wording (#9222):
/// `NoScope` with zero changed files also covers ranges that only delete
/// files, change submodule pointers, or touch ripr's own artifacts. Only
/// committed revision evidence can establish an empty range (#17440).
fn empty_scope_note(output: &CheckOutput, bounded: bool) -> Option<String> {
    if output.unanalyzed_working_tree {
        return None;
    }
    if !output.no_scope_provided {
        // A supplied patch can retain a base name, and a preview run can
        // change files even when the Rust file count is zero (#9033).
        let nothing_in_scope = output.analysis_outcome.as_ref().is_some_and(|outcome| {
            outcome.kind == crate::analysis_outcome::AnalysisOutcomeKind::NoScope
                && outcome.counts.changed_file_count == 0
        });
        if !nothing_in_scope
            || !output.preview_language_advisories.is_empty()
            || !output.language_runs.is_empty()
        {
            return None;
        }
        output.analyzed_revisions.as_ref()?;
    }

    if let Some(base) = output.base.as_deref() {
        // The bounded default-base report already names the range in its
        // next action (#9922). An explicit base keeps its range note (#9033).
        let caveat_only = bounded && output.no_scope_provided;
        if no_changed_files_in_range(output) || head_already_in_base(output) {
            // Git establishes that there were no entries to skip (#17440).
            return (!caveat_only).then(|| format!(
                "\nNote: `{base}...HEAD` has no analyzable changed files, so there was nothing to analyze.\n"
            ));
        }
        if caveat_only {
            return Some(EMPTY_RANGE_CAVEAT_NOTE.to_string());
        }
    }
    if output.no_scope_provided {
        return Some(render_no_scope_note(output));
    }
    let base = output.base.as_deref()?;
    let range = if crate::output::analyzed_revisions::is_working_tree_read(output) {
        format!("the working tree has no analyzable changed files against `{base}`")
    } else {
        format!("`{base}...HEAD` has no analyzable changed files")
    };
    // #17931: name the deleted files rather than only listing the category.
    let deleted = crate::analysis::deleted_files_scope_fact(output.analysis_outcome.as_ref())
        .map(|fact| format!(" Here {fact}."))
        .unwrap_or_default();
    Some(format!(
        "\nNote: {range}, so there was nothing to analyze. Deleted files, submodule pointer changes and files ripr does not analyze are not counted, so this empty result does NOT mean no behavior changed.{deleted}\n",
    ))
}

/// True when the analysis was complete but no source file was examined: either
/// nothing was in scope, or files changed and none routed to a language adapter
/// (docs/config-only diffs). The same predicate the pipeline uses for its
/// non-source disclosure: no Rust files and no per-language changed files.
pub(crate) fn no_source_examined(output: &CheckOutput) -> bool {
    use crate::analysis_outcome::AnalysisOutcomeKind::{
        NoBehavioralCandidates, NoChangedLines, NoScope,
    };
    let Some(outcome) = &output.analysis_outcome else {
        // No producer outcome: a run with no scope examined nothing.
        return output.no_scope_provided;
    };
    match outcome.kind {
        NoScope => true,
        NoChangedLines | NoBehavioralCandidates => {
            // #13894: a configured pattern (`generated_file_patterns`,
            // `excluded_file_patterns`) leaves out files that are still
            // counted in `changed_file_count`, so when those notes cover every
            // changed file the requested scope was examined in full. Notes
            // from CLI `--path`/`--exclude` (DiffLoad stage) are removed
            // before `changed_files` is built, are NOT part of that count, and
            // must never suppress the warning for a file still in scope.
            let configured_left_out: u64 = outcome
                .limitations
                .iter()
                .filter(|limitation| {
                    limitation.kind.is_requested_scope_note()
                        && limitation.producer_stage
                            == crate::analysis_outcome::AnalysisStage::LanguageAdapter
                })
                .map(|limitation| limitation.affected_items.unwrap_or(0))
                .sum();
            if configured_left_out > 0 && configured_left_out >= outcome.counts.changed_file_count {
                return false;
            }
            outcome.counts.changed_file_count > 0
                && output.summary.changed_rust_files == 0
                && output
                    .summary
                    .changed_files_by_language
                    .iter()
                    .all(|count| count.files == 0)
        }
        _ => false,
    }
}

/// True when a base was compared and the range contained no changed files at
/// all, as opposed to files that no language adapter analyzes.
fn no_changed_files_in_range(output: &CheckOutput) -> bool {
    // Producer-backed: a Git range whose base commit is HEAD itself is empty by
    // construction. Deleted-only, submodule-only and `--diff <file>` runs do not
    // establish that, so they keep the language wording.
    let zero_files = output
        .analysis_outcome
        .as_ref()
        .is_some_and(|outcome| outcome.counts.changed_file_count == 0);
    zero_files
        && output.analyzed_revisions.as_ref().is_some_and(|revisions| {
            !crate::output::analyzed_revisions::is_working_tree_read(output)
                && revisions.base_commit.is_some()
                && revisions.base_commit == revisions.head_commit
        })
}

/// True when the range held no changed files because the compared base
/// already contains `HEAD` (#14265): the branch is behind its base or merged
/// into it, so the diff from their merge base is empty by construction.
fn head_already_in_base(output: &CheckOutput) -> bool {
    output
        .analysis_outcome
        .as_ref()
        .is_some_and(|outcome| outcome.counts.changed_file_count == 0)
        && output
            .analyzed_revisions
            .as_ref()
            .is_some_and(crate::output::analyzed_revisions::head_is_contained_in_base)
}

/// #13036: a range with changed files but no checkable behavior is usually a
/// tests-only diff (the agent committed its tests, then used the commit before
/// them as the base). Say so and name the fix, without claiming which it is.
fn no_behavior_base_hint(output: &CheckOutput) -> String {
    use crate::analysis_outcome::AnalysisOutcomeKind::NoBehavioralCandidates;
    let Some(base) = output.base.as_deref() else {
        return String::new();
    };
    // Only for a real Git range that changed at least one analyzable file;
    // docs-only diffs already say no analyzable language.
    if output.analyzed_revisions.is_none() || no_source_examined(output) {
        return String::new();
    }
    // #18054: the range deleted files, so it does carry a change; a hint to
    // move the base earlier would point at the wrong cause.
    // #18038: the evidence-only disclosure's recovery already names this
    // base route, with the files that triggered it.
    if crate::analysis::deleted_files_scope_fact(output.analysis_outcome.as_ref()).is_some()
        || evidence_only_change(output)
    {
        return String::new();
    }
    let applies = output.analysis_outcome.as_ref().is_some_and(|outcome| {
        outcome.kind == NoBehavioralCandidates && outcome.counts.changed_file_count > 0
    });
    if !applies {
        return String::new();
    }
    format!(
        "Hint: if `{base}` already includes the production change (for example only tests changed after it), choose a base before that change, such as `ripr check --base <commit before the change>`.\n"
    )
}

const NO_CHANGED_BEHAVIOR: &str = "No findings: ripr checked no changed behavior.\n";

/// The empty-findings closing line. When the shared verification owner refuses
/// completion over untracked source (the fact `--format agent` stops on), the
/// line says the result is not clean and names the repair (#20830).
fn no_findings_line(
    output: &CheckOutput,
    drill_in: Option<&FindingDrillIn>,
) -> std::borrow::Cow<'static, str> {
    let scope = no_findings_scope_line(output);
    let Some(repair) = untracked_closing_repair(output, drill_in) else {
        return scope;
    };
    let line = if scope.contains("not a clean result") {
        format!(
            "{} Untracked source was also not analyzed. {repair}\n",
            scope.trim_end()
        )
    } else if scope == NO_CHANGED_BEHAVIOR {
        format!(
            "No findings reported: untracked source was not analyzed, so this is not a clean result. {repair}\n"
        )
    } else {
        format!(
            "{} Untracked source was not analyzed, so this is not a clean result. {repair}\n",
            scope.trim_end()
        )
    };
    std::borrow::Cow::Owned(line)
}

/// The command that brings the left-out untracked source into the diff, or
/// `None` when no untracked source blocks a clean claim. The rerun is the
/// run's own [`FindingNavigation::worktree_list_command`], so its explicit
/// base and file scope are kept. Library rendering has no run inputs and binds
/// the root and the analyzed base from `output`.
fn untracked_closing_repair(
    output: &CheckOutput,
    drill_in: Option<&FindingDrillIn>,
) -> Option<String> {
    use crate::agent::loop_commands::shell_arg;
    use crate::app::check_verification::VerificationRefusal::UntrackedSourceExcluded;
    /// Beyond this many files the closing line stops spelling each one.
    const SPELLED_PATHS: usize = 10;
    if !crate::output::analyzed_revisions::untracked_is_relevant(output)
        || !output
            .verification()
            .refusals
            .contains(&UntrackedSourceExcluded)
    {
        return None;
    }
    let paths = output
        .untracked_enabled_language_source()
        .collect::<Vec<_>>();
    let replay = drill_in.and_then(|FindingDrillIn::Commands(navigation)| {
        Some((
            navigation.worktree_list_command()?.to_string(),
            Some(shell_arg(navigation.root_display())),
        ))
    });
    let (rerun, root) = replay.unwrap_or_else(|| {
        let root = (output.root != Path::new("."))
            .then(|| shell_arg(&crate::output::path::human_path(&output.root)));
        let mut rerun = "ripr check".to_string();
        if let Some(root) = &root {
            rerun.push_str(&format!(" --root {root}"));
        }
        if let Some(base) = output.base.as_deref() {
            rerun.push_str(&format!(" --base {}", shell_arg(base)));
        }
        if !crate::output::analyzed_revisions::is_working_tree_read(output) {
            rerun.push_str(" --worktree");
        }
        (rerun, root)
    });
    // `--literal-pathspecs`: a name holding `[`, `*` or `?` is never read as
    // a pattern, as in `app::navigation::commit_prerequisite_command`.
    let git = root.map_or_else(
        || "git --literal-pathspecs".to_string(),
        |root| format!("git -C {root} --literal-pathspecs"),
    );
    let add = if paths.len() > SPELLED_PATHS {
        format!(
            "Run `{git} add -N -- <paths>` for the untracked files (`--json` lists the untracked paths in `untracked_working_tree_source_paths`)"
        )
    } else {
        let files = paths
            .iter()
            .map(|path| shell_arg(path))
            .collect::<Vec<_>>()
            .join(" ");
        format!("Run `{git} add -N -- {files}`")
    };
    Some(format!("{add}, then re-run `{rerun}`."))
}

/// What the run examined when it has no findings. An incomplete analysis
/// checked less than it was asked to, so claiming it "checked no changed
/// behavior" would contradict the `Analysis outcome` disclosure printed just
/// above it.
fn no_findings_scope_line(output: &CheckOutput) -> std::borrow::Cow<'static, str> {
    use std::borrow::Cow;
    match &output.analysis_outcome {
        Some(outcome) if !outcome.kind.is_complete() => Cow::Borrowed(
            "No findings reported: the analysis was incomplete, so this is not a clean result.\n",
        ),
        // #11396: nothing in scope, or only non-source files changed, examined
        // no behavior; say what was not checked instead of "No findings".
        // #13036: an empty diff is a different cause from "no analyzable
        // language"; name the real one so the reader looks at the base.
        // #14265: a base that already contains HEAD is a third cause; name
        // it so the reader looks at which branch they are on, not at languages.
        // #17931: a deletion is a change; never say the diff held no changed
        // files, and name what was deleted.
        _ if no_source_examined(output)
            && let Some(deleted) =
                crate::analysis::deleted_files_scope_fact(output.analysis_outcome.as_ref()) =>
        {
            Cow::Owned(format!(
                "Nothing to check: {deleted} (deleted behavior has no new-side code to analyze), and no changed source file in a language ripr analyzes was available, so ripr examined no behavior.\n"
            ))
        }
        _ if no_source_examined(output) && head_already_in_base(output) => Cow::Borrowed(
            "Nothing to check: HEAD is already contained in the comparison base, so the diff from their merge base is empty (no changed files) and ripr examined no behavior.\n",
        ),
        _ if no_source_examined(output) && no_changed_files_in_range(output) => Cow::Borrowed(
            "Nothing to check: the diff against the comparison base is empty (no changed files), so ripr examined no behavior.\n",
        ),
        _ if no_source_examined(output) => Cow::Borrowed(
            "Nothing to check: no changed source file in a language ripr analyzes was available, so ripr examined no behavior.\n",
        ),
        // #18054: a deletion beside other changes is still a change; the
        // all-clear covers only the files that remain, so name the deletion.
        _ if let Some(deleted) =
            crate::analysis::deleted_files_scope_fact(output.analysis_outcome.as_ref()) =>
        {
            Cow::Owned(format!(
                "No findings: ripr checked no changed behavior in the remaining changed files; {deleted}, so their removed behavior was not checked.\n"
            ))
        }
        // #18038, #18053, #18055: every changed source file is test code;
        // name that instead of a bare "checked no changed behavior".
        _ if evidence_only_change(output) => Cow::Borrowed(
            "Nothing to check: every changed source file in scope is test code (test, bench or example files, inline test modules, or files outside a source layout), so ripr examined no production behavior.\n",
        ),
        _ => Cow::Borrowed(NO_CHANGED_BEHAVIOR),
    }
}

/// Whether the producers disclosed that every changed source file is test
/// code (#18038, #18053, #18055).
fn evidence_only_change(output: &CheckOutput) -> bool {
    output.analysis_outcome.as_ref().is_some_and(|outcome| {
        outcome.limitations.iter().any(|limitation| {
            limitation.kind == crate::analysis_outcome::AnalysisLimitationKind::EvidenceOnlyChange
        })
    })
}

pub(crate) fn render_bounded_with_config_and_navigation(
    output: &CheckOutput,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) -> String {
    // The body returns early for a run with no findings; every return passes here.
    let report = render_bounded_unescaped(output, config, drill_in, provenance);
    crate::output::path::LineBreakNames::of_findings(&output.root, &output.findings)
        .keep_on_one_line(report)
}

fn render_bounded_unescaped(
    output: &CheckOutput,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) -> String {
    let triage = triage::select_human_triage(output, config);
    let all_clear = !output.findings.is_empty()
        && triage::reads_all_clear(&triage, output, drill_in, provenance);
    let mut out = render_header_summary(output, config, true, all_clear);
    render_analysis_outcome_disclosure(&mut out, output, true);
    render_outside_root_scope_note(&mut out, output);
    render_suppression_policy_block(&mut out, output);
    render_owner_opt_out_block(&mut out, output);
    render_partial_scope_disclosure(&mut out, output);

    if output.findings.is_empty() {
        out.push_str(&no_findings_line(output, drill_in));
        if !has_untracked_header(output) {
            out.push_str(&no_behavior_base_hint(output));
        }
        let empty_range = output.no_scope_provided || triage::explicit_range_is_empty(output);
        if empty_range {
            // The headline (and its base hint, when one prints) is its own
            // paragraph: `Start here:` opens after a blank line here, as it
            // does after the analysis-outcome block on a run with findings.
            out.push('\n');
            triage::render_human_triage(&mut out, &triage, output, config, drill_in, provenance);
        }
        let mut tail = String::new();
        if let Some(note) = empty_scope_note(output, true) {
            tail.push_str(&note);
        }
        render_working_tree_disclosure(&mut tail, output, true);
        render_preview_language_advisories(&mut tail, output, config);
        render_language_runs(&mut tail, output);
        push_after_paragraph(&mut out, &tail);
        return out;
    }

    triage::render_human_triage(&mut out, &triage, output, config, drill_in, provenance);
    let mut tail = String::new();
    render_all_no_path_disclosure(&mut tail, output);
    render_working_tree_disclosure(&mut tail, output, true);
    render_preview_language_advisories(&mut tail, output, config);
    render_language_runs(&mut tail, output);
    push_after_paragraph(&mut out, &tail);
    out
}

/// #14318: the `More:` block (and the `Hidden:` list above it) ends with a
/// blank line, and each trailing note opens with one, so appending a note
/// as-is printed two blank lines before `Note:`. One blank line separates
/// paragraphs: when `out` already ends a paragraph, the tail's own leading
/// newline is dropped. A report with no trailing note keeps its final blank
/// line.
fn push_after_paragraph(out: &mut String, tail: &str) {
    if out.ends_with("\n\n") {
        out.push_str(tail.strip_prefix('\n').unwrap_or(tail));
    } else {
        out.push_str(tail);
    }
}

/// Full human form without the per-finding `Drill in:` block: the drill-in
/// commands need the CLI's root and scope, which only
/// [`render_full_with_config_and_navigation`] receives. Library callers of
/// `ripr::render_check` keep this legacy all-findings form's per-finding
/// blocks byte-for-byte (`human_full_preserves_legacy_all_findings_output`);
/// a trailing note opens after one blank line, as on the CLI (#14318).
pub(crate) fn render_full_with_config(output: &CheckOutput, config: &RiprConfig) -> String {
    render_full_with_config_and_navigation(output, config, None)
}

/// Full human form. With `drill_in`, every rendered finding carries its own
/// `ripr explain` / `ripr context` drill-in pair (or, for a `--worktree` run
/// without an artifact, the one-line replay route), so rerunning with
/// `--format human-full` as the digest suggests never loses the commands the
/// digest printed (#4379, #4321).
pub(crate) fn render_full_with_config_and_navigation(
    output: &CheckOutput,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
) -> String {
    // The body returns early for a run with no findings; every return passes here.
    let report = render_full_unescaped(output, config, drill_in);
    crate::output::path::LineBreakNames::of_findings(&output.root, &output.findings)
        .keep_on_one_line(report)
}

fn render_full_unescaped(
    output: &CheckOutput,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
) -> String {
    let mut out = render_header_summary(output, config, false, false);

    render_analysis_outcome_disclosure(&mut out, output, false);
    render_outside_root_scope_note(&mut out, output);
    render_suppression_policy_block(&mut out, output);
    render_owner_opt_out_block(&mut out, output);
    render_partial_scope_disclosure(&mut out, output);

    if output.findings.is_empty() {
        out.push_str(&no_findings_line(output, drill_in));
        out.push_str(&no_behavior_base_hint(output));
        // RIPR-SPEC-0083: disclose when no analysis scope was provided
        // (#4012: or when the established range is empty — the note then
        // names the compared base instead of claiming no scope).
        // Suppressed while uncommitted working-tree edits are unanalyzed:
        // the working-tree note owns the guidance there (f752562fb).
        if let Some(note) = empty_scope_note(output, false) {
            out.push_str(&note);
        }
        // RIPR-SPEC-0112: disclose when a committed-history diff left uncommitted working-tree
        // changes were NOT analyzed. An empty result here does NOT mean those changes
        // are covered — they were excluded from the committed-history diff.
        render_working_tree_disclosure(&mut out, output, false);
        render_preview_language_advisories(&mut out, output, config);
        render_language_runs(&mut out, output);
        return out;
    }

    // #13819: owner opt-outs are withheld exactly like policy suppression.
    let suppressed_ids: BTreeSet<&str> = output.withheld_finding_ids();
    let visible: Vec<_> = output
        .findings
        .iter()
        .filter(|finding| !suppressed_ids.contains(finding.id.as_str()))
        .collect();
    // Navigation is the established CLI/library compatibility boundary. Build
    // sharing only from visible donors; public library legacy bytes stay exact.
    // Decide once to avoid rescanning the catalogue for each finding.
    let shared = drill_in
        .map(|_| shared::SharedReport::build_with_origins(&visible, Some(&output.value_origins)))
        .filter(shared::SharedReport::is_shared);
    if let Some(shared) = &shared {
        shared.render_catalogue(&mut out, &visible);
    }
    let findings_rendered = visible.len();
    for (ordinal, finding) in visible.iter().enumerate() {
        let shared_sections = shared.as_ref().map(|shared| &shared.findings[ordinal]);
        if shared_sections.is_some() {
            out.push_str(&format!("Finding {}: ", ordinal + 1));
        }
        out.push_str(&sections::render_finding_with_shared_sections(
            finding,
            config,
            &output.root,
            JsonPointerWording::CheckFlag,
            shared_sections,
            shown_value_files(&output.value_origins, finding).as_deref(),
            sections::FindingBlockStyle {
                plain_repair_card_wording: false,
                full_record_command: None,
            },
        ));
        // #13502: a candidate-tree subject cannot be replayed by `explain`.
        if let Some(FindingDrillIn::Commands(navigation)) = drill_in
            && !navigation.finding_routes_withheld()
        {
            out.push_str("Drill in:\n");
            // #12431: the same finding-id label the bounded digest prints,
            // through the same shared helper so the two blocks cannot drift.
            push_labeled_commands(
                &mut out,
                "  ",
                FINDING_ID_COMMAND_LABEL,
                &[
                    navigation.explain_command(&finding.id),
                    navigation.context_command(&finding.id),
                ],
            );
        }
        out.push('\n');
    }
    // #4924: when policy suppresses every finding, no block (and no id)
    // printed above, so the per-finding commands never rendered. Keep a
    // route to the same run's ids without pointing at ids that are absent.
    if findings_rendered == 0
        && let Some(FindingDrillIn::Commands(navigation)) = drill_in
        && !navigation.finding_routes_withheld()
    {
        out.push_str(&format!(
            "Drill in: every finding in this run is suppressed by policy, so none printed above. List this run's finding ids with:\n  {}\n\n",
            navigation.list_command()
        ));
    }
    // #14318: each finding block ends with a blank line, so the trailing
    // notes join through the same paragraph rule as the bounded report.
    let mut tail = String::new();
    render_all_no_path_disclosure(&mut tail, output);
    // RIPR-SPEC-0112: disclose when a committed-history diff left uncommitted working-tree
    // changes were NOT analyzed. Fires whether or not the committed diff had findings —
    // those uncommitted edits are still unanalyzed regardless.
    render_working_tree_disclosure(&mut tail, output, false);
    render_preview_language_advisories(&mut tail, output, config);
    render_language_runs(&mut tail, output);
    push_after_paragraph(&mut out, &tail);
    out
}

/// Put an excluded untracked path and count beside the Git revisions. The
/// compact view gives the repair once, in Start here for an empty range and
/// in this line otherwise. Full output keeps its committed-history header.
fn untracked_header_line(output: &CheckOutput, bounded: bool) -> Option<String> {
    if !has_untracked_header(output) || (!bounded && !output.unanalyzed_working_tree) {
        return None;
    }
    // #20437: a file whose tests this run read is named apart, never as
    // "not analyzed" beside a result its test decided.
    let reading = untracked_reading(output);
    let untracked = &reading.rest;
    let noun = |count: usize| if count == 1 { "file" } else { "files" };
    let mut lines = String::new();
    if !untracked.is_empty() {
        let listing =
            crate::output::analyzed_revisions::name_paths(untracked, escape_terminal_display);
        let mut header = format!(
            "untracked: {} {} not analyzed ({listing})",
            untracked.len(),
            noun(untracked.len())
        );
        if reading.rest_may_hold_tests {
            header = format!(
                "untracked: {} {} not analyzed as changed code ({listing}); {}",
                untracked.len(),
                noun(untracked.len()),
                crate::output::analyzed_revisions::UNTRACKED_MAY_HOLD_TESTS
            );
        }
        if !bounded {
            lines.push_str(&format!(
                "{header}; run `git add -N <paths>` then `ripr check --worktree`, or pass `--diff PATH`\n"
            ));
        } else if untracked_repair_in_start_here(output) {
            lines.push_str(&format!("{header}\n"));
        } else {
            lines.push_str(&format!("{header}; {}\n", untracked_repair(output)));
        }
    }
    if !reading.read.is_empty() {
        let listing =
            crate::output::analyzed_revisions::name_paths(&reading.read, escape_terminal_display);
        lines.push_str(&format!(
            "untracked tests read: {} {} ({listing}); their tests {} these results but Git does not hold them; run `git add <paths>` before you commit, or a committed read will not see them\n",
            reading.read.len(),
            noun(reading.read.len()),
            crate::output::analyzed_revisions::UNTRACKED_READ_VERB
        ));
    }
    Some(lines)
}

/// How this run used its untracked files. Only a working-tree read relates
/// tests from files Git does not hold; any other read used none of them.
fn untracked_reading(output: &CheckOutput) -> crate::output::analyzed_revisions::UntrackedReading {
    if !crate::output::analyzed_revisions::is_working_tree_read(output) {
        return crate::output::analyzed_revisions::UntrackedReading {
            read: Vec::new(),
            rest: output.untracked_working_tree_source_paths.clone(),
            rest_may_hold_tests: false,
        };
    }
    crate::output::analyzed_revisions::untracked_reading(
        &output.findings,
        &output.untracked_working_tree_source_paths,
    )
}

/// Name the analyzed base and head (RIPR-SPEC-0116 amendment): a live
/// repository diff names its base ref and commit and whether it ended at
/// `HEAD` or at the working tree; a candidate-tree subject names its two
/// trees. A diff read from a file or stdin carries no revisions ripr could
/// verify, so its header is unchanged.
fn render_analyzed_revisions(out: &mut String, output: &CheckOutput, bounded: bool) {
    use crate::output::analyzed_revisions::{base_label, head_label};
    if let Some(revisions) = output.analyzed_revisions.as_ref() {
        out.push_str(&format!(
            "base: {}\nhead: {}\n",
            base_label(revisions),
            head_label(revisions)
        ));
        if let Some(line) = untracked_header_line(output, bounded) {
            out.push_str(&line);
        }
        return;
    }
    if let Some(subject) = output
        .analysis_outcome
        .as_ref()
        .and_then(|outcome| outcome.identity.git_candidate_subject.as_ref())
    {
        let short = |id: &str| id.get(..7).unwrap_or(id).to_string();
        out.push_str(&format!(
            "base: tree {}\nhead: candidate tree {}\n",
            short(&subject.base_tree),
            short(&subject.candidate_tree)
        ));
    }
}

/// `plain` selects the bounded (default) human wording (#8165): plain words
/// only, no schema tokens. `human-full` passes `false` and keeps the schema
/// summary byte-for-byte.
pub(super) fn render_header_summary(
    output: &CheckOutput,
    config: &RiprConfig,
    plain: bool,
    all_clear: bool,
) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "ripr static RIPR exposure analysis\nmode: {}\nroot: {}\n",
        output.mode.as_str(),
        // #7728: one session shows one spelling — the same `human_path`
        // renderer doctor's root line uses, so a backslash-typed or
        // drive-letter verbatim `\\?\`-prefixed root does not leak raw
        // `Path::display` bytes here while every sibling surface renders the
        // forward-slash form. UNC verbatim prefixes fold to `\\server\share`
        // and volume GUID prefixes keep their raw spelling, per the shared
        // `human_path_text` owner (#8754).
        crate::output::path::human_path(&output.root)
    ));
    // RIPR-SPEC-0255 (#7536): name the ripr.toml that governed the run, in
    // the header CI logs keep. Absence is the explicit built-in-defaults
    // signal — never a fake path.
    if let Some(path) = config.source_path() {
        out.push_str(&format!(
            "config: {}\n",
            crate::output::path::human_path(path)
        ));
    }
    render_analyzed_revisions(&mut out, output, plain);
    out.push('\n');
    // #4322: the only per-run denominator line a human sees must match the
    // finding vocabulary. All seven classes render with their canonical
    // `ExposureClass::as_str()` tokens (no `weak`/`unrevealed` abbreviations,
    // no summed unknown bucket — the unknown split is exactly what tells the
    // reader which discriminator machinery is missing), and the
    // unsuppressed/total denominator discloses suppression: per-class buckets
    // count unsuppressed findings only, while `summary.findings` stays the
    // total.
    // #5017: the denominator word is `unsuppressed`, never `shown` — the
    // bounded digest renders exactly one finding and names the rest under
    // `Hidden:`, so "shown" reads as "rendered" and contradicts the omitted
    // count on the same page ("6 of 6 shown" next to "5 omitted"). The
    // full render prints every unsuppressed finding, so the same word stays
    // truthful on both surfaces.
    let suppressed = output
        .suppression
        .as_ref()
        .map_or(0, |suppression| suppression.suppressed.len());
    // #13819: findings withheld by an owner opt-out are neither suppressed
    // by the policy nor actionable; the Summary names them separately.
    let withheld = output.owner_opt_outs.len();
    let unsuppressed = output
        .summary
        .findings
        .saturating_sub(suppressed)
        .saturating_sub(withheld);
    let base_side = base_side_summary_note(output);
    let owner_opt_out = owner_opt_out_summary_note(output, plain);
    if plain {
        // #8165 / #10691: plain words only, no schema tokens and no internal
        // nouns (probe, finding, unsuppressed). `found` (never `shown` or
        // `reported`, per the #5017 rule above: the bounded digest renders one
        // finding) counts the unsuppressed findings. The three unknown classes share
        // the one plain word `unclear`, so their counts sum into one bucket
        // named only when non-zero. The numbers are the same producer counts;
        // only the words changed.
        let s = &output.summary;
        if s.probes == 0 {
            // Counts are shown only when a caller supplied findings or
            // suppression data without probes (never from the analysis
            // pipeline, where findings derive from probes).
            let counts = if unsuppressed > 0 || suppressed > 0 {
                format!(". {unsuppressed} found, {suppressed} suppressed by your settings")
            } else {
                String::new()
            };
            out.push_str(&format!(
                "Summary: 0 changed behaviors checked{counts}{base_side}\n\n"
            ));
        } else {
            let unknown = s
                .infection_unknown
                .saturating_add(s.propagation_unknown)
                .saturating_add(s.static_unknown);
            // #15295: both of these bucket names claim a test gets to the
            // change. Say how many findings in each rest on a link ripr could
            // not confirm, so the line agrees with the reason under them.
            // A finding a policy or an owner opt-out withholds has already
            // left its bucket, so it must not be counted here either: the
            // note would land on a finding whose reach is established.
            let withheld = output.withheld_finding_ids();
            // #18346: the qualifier also says what the unconfirmed link means
            // for the bucket's own word, so "partly noticed" never stands as
            // a claim that some test notices the change.
            let unconfirmed = |class: crate::domain::ExposureClass, bucket: usize, known: &str| {
                let count = output
                    .findings
                    .iter()
                    .filter(|finding| {
                        finding.class == class
                            && !withheld.contains(finding.id.as_str())
                            && sections::reach_claim_is_unsupported(&finding.class, &finding.ripr)
                    })
                    .count()
                    .min(bucket);
                if count == 0 {
                    String::new()
                } else {
                    let it = if count == 1 { "it" } else { "them" };
                    format!(
                        " ({count} only through a test link ripr could not confirm, so no test is known to {known} {it})"
                    )
                }
            };
            // The same for "no test path": a finding whose producer named a
            // test entry it could not trace to the change does not claim that
            // no test reaches it.
            let untraced = output
                .findings
                .iter()
                .filter(|finding| {
                    !withheld.contains(finding.id.as_str())
                        && sections::untraced_reach_no_path_finding(finding)
                })
                .count()
                .min(s.no_static_path);
            let untraced = if untraced == 0 {
                String::new()
            } else {
                format!(" ({untraced} through a call path ripr could not trace)")
            };
            let mut classes = summary_line::class_buckets(&[
                (s.exposed, "appear noticed by tests", String::new()),
                (
                    s.weakly_exposed,
                    "partly noticed",
                    unconfirmed(
                        crate::domain::ExposureClass::WeaklyExposed,
                        s.weakly_exposed,
                        "notice",
                    ),
                ),
                (
                    s.reachable_unrevealed,
                    "reached but not noticed",
                    unconfirmed(
                        crate::domain::ExposureClass::ReachableUnrevealed,
                        s.reachable_unrevealed,
                        "reach",
                    ),
                ),
                (s.no_static_path, "no test path", untraced),
                (unknown, "unclear", String::new()),
            ]);
            // #12921: "no test path" is not "no guard of any kind". Say how many of
            // them are reached only by a verifier harness ripr does not evaluate.
            if s.proof_harness_only > 0 {
                classes.push_str(&format!(
                    " ({} of the no test path only have a proof harness that ripr does not evaluate, which is not test coverage)",
                    s.proof_harness_only
                ));
            }
            // #15313: two checks (a predicate and a return value) can sit on one
            // edited line. Name the line count, so a reader can match "2 changed
            // behaviors" to their one-line edit.
            let on_lines = shared_line_note(output);
            // #15313: `found` means "listed for review", and a reader takes it as a
            // gap count. `all_clear` is the decision behind the Start here
            // `State: no test gap found` (`triage::reads_all_clear`); the Summary
            // says so in the same words, and only then.
            let listed = summary_line::listed_clause(s.probes, unsuppressed, suppressed, all_clear);
            out.push_str(&format!(
                "Summary: {} changed {} checked{on_lines}{classes}{listed}{owner_opt_out}{base_side}\n\n",
                s.probes,
                if s.probes == 1 { "behavior" } else { "behaviors" },
            ));
        }
    } else {
        out.push_str(&format!(
            "Summary: {} changed behavior(s) checked: {} exposed, {} weakly_exposed, {} reachable_unrevealed, \
             {} no_static_path, {} infection_unknown, {} propagation_unknown, {} static_unknown; \
             {} of {} finding(s) unsuppressed{owner_opt_out}{proof_only}{base_side}\n",
            output.summary.probes,
            output.summary.exposed,
            output.summary.weakly_exposed,
            output.summary.reachable_unrevealed,
            output.summary.no_static_path,
            output.summary.infection_unknown,
            output.summary.propagation_unknown,
            output.summary.static_unknown,
            unsuppressed,
            output.summary.findings,
            proof_only = proof_harness_only_note(&output.summary),
        ));
        // #10691: the stable tokens stay (they are the schema vocabulary);
        // each is glossed once so the line reads without the specs.
        out.push_str(&wrap_human_prose(
            "Terms: exposed = tests appear to notice the change; weakly_exposed = linked to a test, but checked only loosely; reachable_unrevealed = linked to a test, but nothing appears to notice a change (both can rest on a test link ripr could not confirm; the reach stage says which); no_static_path = no test path found; infection_unknown, propagation_unknown, static_unknown = ripr could not tell from the code (analysis limited, not a verdict); finding = one reported gap; unsuppressed = not hidden by your suppression policy",
            "",
            "  ",
        ));
        out.push_str("\n\n");
    }
    render_language_file_breakdown(&mut out, output);
    if let Some(count) = output
        .summary
        .typescript_repo_scope_excluded_files
        .filter(|&n| n > 0)
    {
        let noun = if count == 1 { "file" } else { "files" };
        out.push_str(&format!("Repo scope excluded {count} discovered TypeScript/JavaScript {noun} by role (declarations, docs-site files, tool configs or root `scripts/` files).\n\n"));
    }
    out
}

/// #15313: names the candidate-line count when several checks share a line
/// (" on 1 candidate line"). Empty when each check has its own line or the run
/// carries no analysis outcome. The count is the producer's own
/// `candidate_line_count`.
fn shared_line_note(output: &CheckOutput) -> String {
    let Some(outcome) = &output.analysis_outcome else {
        return String::new();
    };
    let lines = outcome.counts.candidate_line_count;
    if lines == 0 || lines >= outcome.counts.probe_count {
        return String::new();
    }
    format!(
        " on {lines} candidate {}",
        if lines == 1 { "line" } else { "lines" }
    )
}

/// #8389: base-side findings (`base_deleted`, `moved_or_renamed`) are counted
/// in the probe and finding totals but are never candidate edit targets, so
/// the Summary names how many of the counted findings are base-side instead
/// of leaving a pure-deletion diff reading as that many actionable findings.
/// Empty when none are present; the totals themselves are unchanged.
fn base_side_summary_note(output: &CheckOutput) -> String {
    let base_side = output
        .findings
        .iter()
        .filter(|finding| finding.source_currentness.is_base_side())
        .count();
    if base_side == 0 {
        String::new()
    } else {
        format!(" ({base_side} base-side evidence, not candidate edit targets)")
    }
}

/// #17537: a nested analysis root whose own diff was analyzed still leaves out
/// the changed files elsewhere in the repository. Say so next to the outcome so
/// the result does not read as complete for the whole diff. The unchanged-root
/// case is the next action's job (#16956).
fn render_outside_root_scope_note(out: &mut String, output: &CheckOutput) {
    let Some(changes) = output
        .outside_root_changes
        .as_ref()
        .filter(|changes| changes.root_has_changes())
    else {
        return;
    };
    out.push_str(&format!(
        "Scope note: {}.\n\n",
        escape_terminal_display(&changes.partial_scope_sentence())
    ));
}

/// Render the producer-owned completeness contract before any empty-finding
/// message. A limitation is therefore visible even when the parser produced
/// no source findings; zero findings never upgrades an incomplete run.
fn render_analysis_outcome_disclosure(out: &mut String, output: &CheckOutput, plain: bool) {
    let Some(outcome) = &output.analysis_outcome else {
        return;
    };
    if plain {
        // #8165: plain wording only; the `(; <kind token>)` suffix stays on
        // the `human-full` surface below.
        out.push_str(&format!(
            // #7756: labelled field line — no trailing period.
            "Analysis outcome: {} ({})\n",
            outcome.kind.plain_label(),
            if outcome.kind.is_complete() {
                "analysis complete"
            } else {
                "analysis incomplete"
            },
        ));
    } else {
        out.push_str(&format!(
            // #7756: labelled field line — no trailing period.
            "Analysis outcome: {} ({}; {})\n",
            outcome.kind.plain_label(),
            if outcome.kind.is_complete() {
                "analysis complete"
            } else {
                "analysis incomplete"
            },
            outcome.kind.as_str()
        ));
    }
    if outcome.limitations.is_empty() {
        if plain {
            out.push_str(&summary_line::counts_line(
                outcome.counts.changed_file_count,
                outcome.counts.changed_line_count,
                outcome.counts.candidate_line_count,
                outcome.counts.probe_count,
            ));
            out.push('\n');
            return;
        }
        out.push_str(&format!(
            // #7756: labelled field line — no trailing period.
            "  Counts: {} changed file(s), {} changed line(s), {} candidate line(s), {} changed behavior(s) checked, {} finding(s)\n\n",
            outcome.counts.changed_file_count,
            outcome.counts.changed_line_count,
            outcome.counts.candidate_line_count,
            outcome.counts.probe_count,
            outcome.counts.finding_count,
        ));
        return;
    }
    // The "zero findings" hedge only makes sense when there are zero findings;
    // a partial run with findings gets the scope caveat instead. #4952: the
    // EOL-only churn disclosure does not scope the analysis down, so the
    // incomplete-scope hedges stay off when it is the only limitation.
    let scoped_down = outcome
        .limitations
        .iter()
        .any(|limitation| !limitation.kind.is_advisory_disclosure());
    if scoped_down {
        if output.findings.is_empty() {
            out.push_str(
                "  Zero findings is not a clean result because the analyzed scope is incomplete.\n",
            );
        } else {
            out.push_str(&format!(
                "  The {} finding(s) below cover only the analyzed scope; behavior outside it has no finding.\n",
                output.findings.len()
            ));
        }
    }
    let mut named_not_analyzed_printed = false;
    // #20297: a limitation that names one file is about this change more often
    // than a project-wide count. On a project with 521 example tests that ripr
    // does not index, that count hid the two changed files it had skipped.
    let (named, project_wide): (Vec<_>, Vec<_>) = outcome
        .limitations
        .iter()
        .partition(|limitation| limitation.path.is_some());
    for limitation in named.into_iter().chain(project_wide) {
        // Plain words lead; on the full surface the schema tokens follow in
        // parentheses so the line still greps against JSON and docs (#4323).
        // The bounded surface drops the tokens (#8165).
        if plain
            && limitation.kind
                == crate::analysis_outcome::AnalysisLimitationKind::LanguageAdapterUnavailable
        {
            // #10691: the preview-language note below names the real recovery
            // (the `ripr.toml` block to add), so the default view drops the
            // stage/kind-flavoured Limitation line and keeps one plain pointer.
            // #14152: that pointer is only true when such a note follows. No
            // note is written without a preview advisory, and none covers
            // Rust switched off in `[languages]`, so those print the
            // producer's own recovery instead of pointing at nothing.
            let note_follows = !output.preview_language_advisories.is_empty()
                && !limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(crate::analysis::is_rust_excluded_by_config_detail);
            let subject = match limitation.affected_items {
                Some(count) => format!("{count} changed file(s)"),
                None => "changed files".to_string(),
            };
            if note_follows {
                // #15288: one line naming every language that is off, not one
                // identical anonymous line per language. Only the
                // advisory-derived limitations (they carry a file count) fold
                // into it; an enabled adapter whose run was unavailable or
                // invalid (no count) keeps its own line.
                match (
                    not_analyzed_languages_line(output),
                    limitation.affected_items,
                ) {
                    (Some(line), Some(_)) => {
                        if !named_not_analyzed_printed {
                            named_not_analyzed_printed = true;
                            out.push_str(&line);
                        }
                    }
                    _ => out.push_str(&format!(
                        "  Not analyzed: {subject} in a language ripr is not set up to analyze (see the note below).\n"
                    )),
                }
            } else {
                out.push_str(&format!(
                    "  Not analyzed: {subject} in a language ripr is not set up to analyze.\n  Fix: {}\n",
                    crate::output::path::prose_path_text(&limitation.recovery.detail)
                ));
            }
            continue;
        }
        if limitation.kind.is_requested_scope_note() {
            // #13894: the operator's own scope request, not a limitation.
            out.push_str(&format!(
                "  Scope note: {}.\n",
                crate::output::path::prose_path_text(
                    limitation
                        .bounded_detail
                        .as_deref()
                        .unwrap_or_else(|| limitation.kind.plain_label())
                        .trim_end_matches('.')
                )
            ));
            continue;
        }
        if plain {
            out.push_str(&format!(
                "  Limitation: {} during {}",
                limitation.plain_label(),
                limitation.producer_stage.plain_label(),
            ));
        } else {
            out.push_str(&format!(
                "  Limitation: {} during {} ({} at {})",
                limitation.plain_label(),
                limitation.producer_stage.plain_label(),
                limitation.kind.as_str(),
                limitation.producer_stage.as_str()
            ));
        }
        if let Some(path) = &limitation.path {
            // #16455: a line break in the name must not split the line.
            out.push_str(&format!(
                "; file: {}",
                crate::output::path::prose_path_text(path)
            ));
        }
        if let Some(count) = limitation.affected_items {
            out.push_str(&format!("; affected items: {count}"));
        }
        // The producer's bounded cause (for example, the parser reported
        // syntax errors) is what makes the recovery actionable; JSON, SARIF
        // and the editor sentence already carry it (#14398).
        if let Some(detail) = &limitation.bounded_detail {
            let detail = if plain {
                plain_limitation_detail(detail, limitation.path.as_deref())
            } else {
                detail.trim_end_matches('.')
            };
            // A producer's cause can quote a file name; the row stays one
            // line whichever producer wrote it (#17514).
            out.push_str(&format!(
                "; {}",
                crate::output::path::prose_path_text(detail)
            ));
        }
        let recovery = limitation.recovery.kind;
        let recovery_label = if plain || recovery.plain_label() == recovery.as_str() {
            recovery.plain_label().to_string()
        } else {
            format!("{} ({})", recovery.plain_label(), recovery.as_str())
        };
        out.push_str(&format!(
            "; recovery: {recovery_label} — {}.\n",
            // The recovery detail is often a full sentence; the line supplies
            // its own terminal period.
            crate::output::path::prose_path_text(limitation.recovery.detail.trim_end_matches('.'))
        ));
    }
    out.push('\n');
}

/// The bounded surface keeps no schema tokens (#8165, RIPR-SPEC-0122): a
/// producer detail that leads with its snake_case code (optionally after
/// `static limit `) loses that prefix, and a trailing `: <path>` that repeats
/// the line's `file:` part is dropped (#14398).
fn plain_limitation_detail<'a>(detail: &'a str, path: Option<&str>) -> &'a str {
    let mut text = detail.trim_end_matches('.');
    let unprefixed = text.strip_prefix("static limit ").unwrap_or(text);
    if let Some((code, rest)) = unprefixed.split_once(": ")
        && code.contains('_')
        && code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        && !rest.is_empty()
    {
        text = rest;
    }
    if let Some(path) = path
        && let Some(head) = text
            .strip_suffix(path)
            .and_then(|head| head.strip_suffix(": "))
        && !head.is_empty()
    {
        text = head;
    }
    text
}

/// Emit a per-language changed-file breakdown only when a non-Rust language
/// has at least one changed file, whether its adapter counted it or the
/// path-routed count was recorded because no adapter did (#2103, #10719). Pure-Rust runs emit nothing, so
/// Rust-only output stays byte-identical. `changed_rust_files` itself now
/// carries the Rust adapter's count only; this line shows the full split.
fn render_language_file_breakdown(out: &mut String, output: &CheckOutput) {
    let counts = &output.summary.changed_files_by_language;
    let has_non_rust = counts
        .iter()
        .any(|count| count.language != "rust" && count.files > 0);
    if !has_non_rust {
        return;
    }
    // Zero-count languages add nothing and read as noise ("rust: 0" on a
    // pure-Python change).
    let parts = counts
        .iter()
        .filter(|count| count.files > 0)
        // #7755: `=` keeps the key/value boundary readable without a second
        // colon under the "Changed file(s) by language:" field label.
        .map(|count| format!("{} = {}", count.language, count.files))
        .collect::<Vec<_>>()
        .join(", ");
    // #7756: labelled field line — no trailing period.
    out.push_str(&format!("Changed file(s) by language: {parts}\n\n"));
}

/// The Summary clause naming findings withheld by an owner opt-out (#13819),
/// with the stable reason token (plain mode names the attribute instead of the
/// token). Empty when none are withheld, so default output is unchanged.
fn owner_opt_out_summary_note(output: &CheckOutput, plain: bool) -> String {
    let Some(first) = output.owner_opt_outs.first() else {
        return String::new();
    };
    if plain {
        return format!(
            ", {} skipped because the changed function or an enclosing scope carries #[mutants::skip]",
            output.owner_opt_outs.len()
        );
    }
    format!(
        ", {} withheld by owner opt-out ({})",
        output.owner_opt_outs.len(),
        first.reason.as_str()
    )
}

/// Emit the owner opt-out block (#13819): how many findings were withheld
/// because their changed owner carries `#[mutants::skip]`, under the stable
/// reason token, and which ones (compact one-liners, so nothing goes silently
/// missing). Static vocabulary only: the opt-out is the team's recorded
/// intent, not a claim about what tests would catch. Emits nothing when no
/// owner opted out.
fn render_owner_opt_out_block(out: &mut String, output: &CheckOutput) {
    let Some(first) = output.owner_opt_outs.first() else {
        return;
    };
    out.push_str(&format!(
        "Withheld by owner opt-out ({}): {} finding(s); the changed owner or a scope enclosing it carries `#[mutants::skip]`, so ripr does not list it as a gap. Remove the attribute to see these findings.\n",
        first.reason.as_str(),
        output.owner_opt_outs.len()
    ));
    for opt_out in &output.owner_opt_outs {
        if let Some(finding) = output
            .findings
            .iter()
            .find(|finding| finding.id == opt_out.finding_id)
        {
            out.push_str(&format!(
                "  - {}:{} {} (owner: {}, scope: {}, reason: {})\n",
                crate::output::path::human_location_text(
                    &output.root,
                    &finding.probe.location.file
                ),
                finding.probe.location.line,
                finding.class.as_str(),
                opt_out.owner,
                owner_opt_out_scope_phrase(opt_out),
                opt_out.reason.as_str()
            ));
        }
    }
    out.push('\n');
}

/// The `ripr explain` statement for a finding the check run withheld by an
/// owner opt-out (#13910), followed by a blank line. The caller passes the
/// run's own [`CheckOutput::owner_opt_outs`] entry, so explain states the
/// same decision `check` made rather than deriving its own.
pub(crate) fn render_owner_opt_out_explain_line(
    opt_out: &crate::analysis::owner_opt_out::OwnerOptOut,
) -> String {
    terminal_safe(format!("{}\n\n", owner_opt_out_explain_text(opt_out)))
}

/// `fn`, `fn outer`, `impl Cart`, `module a`, `file`: an opt-out's scope as
/// one phrase.
fn owner_opt_out_scope_phrase(opt_out: &crate::analysis::owner_opt_out::OwnerOptOut) -> String {
    if opt_out.scope_label.is_empty() {
        opt_out.scope.as_str().to_string()
    } else {
        format!("{} {}", opt_out.scope.as_str(), opt_out.scope_label)
    }
}

/// The one-line statement `ripr explain` prints for a withheld finding.
fn owner_opt_out_explain_text(opt_out: &crate::analysis::owner_opt_out::OwnerOptOut) -> String {
    use crate::analysis::owner_opt_out::OwnerOptOutScope;
    let marked = "marked #[mutants::skip]";
    let reason = opt_out.reason.as_str();
    let owner = &opt_out.owner;
    match opt_out.scope {
        OwnerOptOutScope::Fn if opt_out.scope_label.is_empty() => {
            format!("Withheld: owner `{owner}` is {marked} ({reason})")
        }
        OwnerOptOutScope::File => {
            format!("Withheld: owner `{owner}` is in a file {marked} ({reason})")
        }
        scope => format!(
            "Withheld: owner `{owner}` is inside {} `{}` {marked} ({reason})",
            scope.as_str(),
            opt_out.scope_label
        ),
    }
}

/// Emit the `--suppression-policy` application block (#1441): which policy
/// ran, which findings it suppressed (compact one-liners — suppression stays
/// visible, not hidden), and any expired/unmatched policy warnings. Emits
/// nothing when no policy was supplied, so default output is unchanged.
fn render_suppression_policy_block(out: &mut String, output: &CheckOutput) {
    let Some(suppression) = &output.suppression else {
        return;
    };
    out.push_str(&format!(
        "Suppressed by policy ({}): {} finding(s)\n",
        suppression.policy_path,
        suppression.suppressed.len()
    ));
    for entry in &suppression.suppressed {
        if let Some(finding) = output
            .findings
            .iter()
            .find(|finding| finding.id == entry.finding_id)
        {
            out.push_str(&format!(
                "  - {}:{} {} (selector: {})\n",
                crate::output::path::human_location_text(
                    &output.root,
                    &finding.probe.location.file
                ),
                finding.probe.location.line,
                finding.class.as_str(),
                entry.selector
            ));
        }
    }
    for warning in &suppression.warnings {
        out.push_str(&format!("  policy warning: {warning}\n"));
    }
    out.push('\n');
}

/// Emit the `limited_partial_scope` run-state disclosure (RIPR-PROP-0019,
/// #1999). The partial result must never be presented as complete: the block
/// names the budget that stopped the run with its effective size, the
/// findings produced before the stop, the exact selected partition, the
/// lower-bound uninspected scope (never a bare "at least 0"), the stop
/// reason, gate ineligibility, and the only continuation route (raising the
/// named budget override).
fn render_partial_scope_disclosure(out: &mut String, output: &CheckOutput) {
    let Some(scope) = &output.partial_scope else {
        return;
    };
    let budget_env = scope.stop_reason.budget_env();
    let budget = scope.stopping_budget();
    let stopped_at = match scope.stop_reason {
        crate::analysis::PartialDiffStopReason::FileBudget => {
            format!("the file budget of {budget} changed file(s) ({budget_env}={budget})")
        }
        crate::analysis::PartialDiffStopReason::LineBudget => {
            format!("the line budget of {budget} changed line(s) ({budget_env}={budget})")
        }
        crate::analysis::PartialDiffStopReason::LineBudgetExceededOnFirstFile => format!(
            "the line budget of {budget} changed line(s) ({budget_env}={budget}); \
             the first selected file alone exceeded it and was analyzed whole"
        ),
        crate::analysis::PartialDiffStopReason::FileExceedsAnalysisLimit => format!(
            "the changed-line limit ({}); every enabled-language file that fits was selected \
             and {} file(s) that each exceed their language's limit on their own were left out",
            scope.over_limit_envs().join(", "),
            scope.over_limit_files.len()
        ),
    };
    out.push_str(&format!(
        "Partial scope: run state {} — analysis stopped at {stopped_at}; \
         analyzed {} changed file(s) ({} changed line(s)) of the diff; stop reason: {}.\n",
        scope.run_status,
        scope.selected_files.len(),
        scope.selected_changed_lines,
        scope.stop_reason.as_str(),
    ));
    let found = output.findings.len();
    if scope.has_known_uninspected_scope() {
        out.push_str(&format!(
            "  Found {found} finding(s) before stopping. NOT inspected: at least {} changed file(s) \
             and at least {} changed line(s); more findings may exist beyond the budget.\n",
            scope.uninspected_files_lower_bound, scope.uninspected_changed_lines_lower_bound,
        ));
    } else {
        out.push_str(&format!(
            "  Found {found} finding(s) before stopping. Every changed file ripr's language \
             adapters read was selected, but the budget was exceeded, so this result stays \
             partial and is not a complete-scope claim.\n",
        ));
    }
    for file in &scope.selected_files {
        // Paths come from the diff text: a crafted filename with control
        // bytes could forge report lines or emit terminal escape sequences.
        // The raw path stays on the scope record for identities/JSON; only
        // the terminal-facing display is escaped (#2142 review).
        out.push_str(&format!("  selected: {}\n", escape_terminal_display(file)));
    }
    for file in &scope.over_limit_files {
        out.push_str(&format!(
            "  over limit (not analyzed): {} ({} changed lines over {}={})\n",
            escape_terminal_display(&file.path),
            file.changed_lines,
            file.limit_env,
            file.limit
        ));
    }
    for disclosure in &scope.budget_disclosures {
        out.push_str(&format!("  budget: {disclosure}\n"));
    }
    out.push_str(&format!(
        "  This partial result is not eligible as a gate, baseline, badge, or RIPR Zero input \
         (gate_eligibility: {}).\n",
        crate::analysis::PartialDiffScope::GATE_ELIGIBILITY,
    ));
    // RIPR-PROP-0019 decision 6: raising the explicit overrides is the only
    // continuation route; the budget has no off switch (zero is rejected).
    // The widen wording is shared with JSON, LSP and the analysis outcome.
    // #15484: when no raise can select the whole diff, the raise alone adds
    // one file per run; name the route that completes.
    let narrow = scope
        .narrow_diff_route()
        .map_or(String::new(), |route| format!(" {route}."));
    out.push_str(&format!(
        "  To widen the analyzed partition, {}.{narrow} Overrides above the analysis-cost limit \
         are clamped, the budget cannot be switched off, and named partition continuation is \
         not available.\n  partition_identity: {}\n\n",
        scope.widen_instruction(),
        scope.partition_identity,
    ));
}

/// Escape a diff-supplied string for terminal display: control bytes
/// (including ESC, which opens terminal escape sequences) render as
/// `\u{XX}` so a crafted diff path cannot forge report lines or inject
/// terminal control. The raw value is unchanged for identities and JSON
/// (#2142 review).
fn escape_terminal_display(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch.is_control() {
            out.push_str(&format!("\\u{{{:02x}}}", ch as u32));
        } else {
            out.push(ch);
        }
    }
    out
}

/// Emit an advisory note when every finding is no-path or unknown (zero
/// exposed/weakly_exposed/reachable_unrevealed). See RIPR-SPEC-0090.
///
/// Called unconditionally after the findings loop; emits nothing when:
/// - there are zero findings (a different case handled elsewhere), or
/// - at least one finding is exposed/weakly_exposed/reachable_unrevealed
///   (the per-finding output already carries the signal).
///
/// This is a pure ABSENCE-OF-PATH statement, not a coverage or adequacy claim.
fn render_all_no_path_disclosure(out: &mut String, output: &CheckOutput) {
    let s = &output.summary;
    let all_no_path_count =
        s.no_static_path + s.infection_unknown + s.propagation_unknown + s.static_unknown;
    if s.findings == 0 {
        return;
    }
    if s.exposed > 0 || s.weakly_exposed > 0 || s.reachable_unrevealed > 0 {
        return;
    }
    if all_no_path_count != s.findings {
        return;
    }
    // Honesty guard (dogfood: anyhow `Chain::len`): the unknown classes
    // (`static_unknown` / `infection_unknown` / `propagation_unknown`) can carry
    // `reach: yes` — a test DOES reach the change, ripr just could not classify
    // or propagate it. Claiming "no static test path" for the diff then
    // contradicts the finding's own reach evidence. A reaching test IS a static
    // test path, so suppress the all-no-path note whenever any finding reaches.
    if output
        .findings
        .iter()
        .any(|finding| finding.ripr.reach.state == crate::domain::StageState::Yes)
    {
        return;
    }
    let retained_related_tests = output
        .findings
        .iter()
        .flat_map(|finding| finding.related_tests.iter())
        .map(|test| {
            (
                test.file.to_string_lossy().into_owned(),
                test.name.clone(),
                test.line,
            )
        })
        .collect::<BTreeSet<_>>()
        .len();
    // Each finding's "Related test (1 of N matched rows)" line counts matched
    // related-test rows before bounded packing (#5146, #6807), and one test
    // can contribute many rows. When packing hid rows, the retained distinct
    // tests are a floor and the row total is reported as rows, not as tests.
    // Across findings the packed-away rows cannot be deduplicated, so the
    // largest per-finding total is itself a floor.
    let packed_related_tests = output
        .findings
        .iter()
        .map(Finding::related_tests_total)
        .max()
        .unwrap_or(0);
    let any_packed = output
        .findings
        .iter()
        .any(|finding| finding.related_tests_total() > finding.related_tests.len());
    let related_tests_count = if !any_packed
        && retained_related_tests > 0
        && no_path_note::all_rows_lack_call_path(output)
    {
        format!(
            "{retained_related_tests} related test(s) with no established call path to the changed code"
        )
    } else if !any_packed {
        format!("{retained_related_tests} statically linked related test(s)")
    } else {
        let rows = if output.findings.len() == 1 {
            packed_related_tests.to_string()
        } else {
            format!(
                "at least {}",
                packed_related_tests.max(retained_related_tests)
            )
        };
        format!(
            "at least {retained_related_tests} statically linked related test(s) across {rows} matched related-test row(s)"
        )
    };
    let scope_summary = if s.changed_rust_files > 0 {
        format!(
            "Scope analyzed: {} changed Rust file(s), {} changed expression(s), and {}.",
            s.changed_rust_files, all_no_path_count, related_tests_count
        )
    } else {
        format!(
            "Scope analyzed: {} changed expression(s) and {}.",
            all_no_path_count, related_tests_count
        )
    };
    // Language bindings are tested from the other language, so when every
    // finding names the cross-language limitation the same-language repair
    // advice would contradict each finding's own next step. ripr has no
    // evidence that such tests exist yet, so the advice covers adding them.
    let cross_language_count = output
        .findings
        .iter()
        .filter(|finding| {
            finding.static_limit_kind
                == Some(crate::domain::StaticLimitKind::CrossLanguageOracleVisibilityUnresolved)
        })
        .count();
    // #9173: a root build script no package source includes cannot be called
    // by a test; its findings carry their own remedy.
    let build_script_count = output
        .findings
        .iter()
        .filter(|finding| {
            finding.recommended_next_step.as_deref()
                == Some(crate::domain::BUILD_SCRIPT_NO_STATIC_PATH_NEXT_STEP)
        })
        .count();
    // #23112: a test runs a program, it does not call its `main`.
    let program_entry_only = !output.findings.is_empty()
        && output.findings.iter().all(|finding| {
            finding.recommended_next_step.as_deref() == Some(crate::domain::PROGRAM_ENTRY_NEXT_STEP)
        });
    let repair = if program_entry_only {
        "add a test under `tests/` that runs the program, or move the changed code into a function that a test can call"
    } else if build_script_count == output.findings.len() && build_script_count > 0 {
        "build the package and inspect the build script's output or effect, or move the logic into a library function that a test can call"
    } else if cross_language_count == output.findings.len() {
        "add or check tests in the bindings' other language that observe the changed behavior"
    } else if cross_language_count > 0 {
        "add co-located tests that observe the changed behavior, or, for a language binding, tests in the binding's other language"
    } else {
        "add co-located tests that observe the changed behavior"
    };
    // #17336: a finding whose next step says tests cannot close its analyzer
    // limitation must not be told here to add tests; the route comes from the
    // shared next-step owner, never a second judgment in this renderer.
    let analyzer_limited_count = output
        .findings
        .iter()
        .filter(|finding| crate::output::next_step::tests_cannot_close_limitation(finding))
        .count();
    let tail = if analyzer_limited_count == output.findings.len() && analyzer_limited_count > 0 {
        "tests through the public API cannot close ripr's tracing limitation, so add a test only if an independent check (for example running the real tests) confirms none does".to_string()
    } else if analyzer_limited_count > 0 {
        format!(
            "if none does, {repair}; where a finding's next step says tests through the public API cannot close its limitation, add a test only for an independently confirmed gap"
        )
    } else {
        format!("if none does, {repair}")
    };
    // #8389: the lead sentence follows the classes, not the reach rollup. A
    // `no_static_path` finding is the only class that asserts absence of a
    // path; the three unknown classes mean ripr could not classify the change,
    // so a header reading `0 no_static_path ... 1 static_unknown` must not be
    // followed by a footer claiming ripr "found no static test path".
    let unclassified = s.infection_unknown + s.propagation_unknown + s.static_unknown;
    let lead = if unclassified == 0 {
        format!(
            "ripr found no static test path for any of the {all_no_path_count} changed expression(s) in this diff."
        )
    } else if s.no_static_path == 0 {
        format!(
            "ripr could not classify any of the {all_no_path_count} changed expression(s) in this diff well enough to establish a static test path."
        )
    } else {
        format!(
            "ripr established no static test path for any of the {all_no_path_count} changed expression(s) in this diff ({} found no path, {unclassified} could not be classified).",
            s.no_static_path
        )
    };
    let mut note = if let Some(first) = no_path_note::shared_first_test(&output.findings) {
        format!("Note: {lead} {scope_summary} {}.", first.no_tests)
    } else if output
        .findings
        .iter()
        .any(crate::output::next_step::partial_reach_search)
    {
        format!(
            "Note: {lead} {scope_summary} Some files were outside the search. Follow each finding's next step and rerun with a wider index before deciding whether a test is missing."
        )
    } else {
        format!(
            "Note: {lead} {scope_summary} This is not a coverage assessment. A test may already exercise these changes through macros, helper-call chains, or integration tests that ripr's static model does not yet trace; {tail}."
        )
    };
    if s.no_static_path > 0 && s.changed_rust_files > 0 {
        note.push_str(&no_path_note::unread_workspace_packages(&output.root));
    }
    // #6340: name the tests ripr cannot link to a Rust change. Human output
    // only; the verdict and every other format are unchanged.
    if s.no_static_path > 0
        && s.changed_rust_files > 0
        && let Some(python) = &output.unlinked_python_tests
    {
        let lower_bound = if python.at_least { "at least " } else { "" };
        note.push_str(&format!(
            " This repo also has {lower_bound}{} Python test file(s) (for example {}); ripr does not link Python tests to Rust changes, so a change they alone cover reads as no static path. Check those tests with your Python test runner, or add a Rust test that observes the behavior.",
            python.count,
            escape_terminal_display(&super::path::path_display_lossy(&python.example))
        ));
    }
    out.push('\n');
    out.push_str(&wrap_human_prose(&note, "", "  "));
    out.push('\n');
}

/// #12921: the non-plain summary names findings reached only by an unevaluated
/// proof harness (a subset of `no_static_path`; never test coverage).
fn proof_harness_only_note(summary: &crate::domain::Summary) -> String {
    if summary.proof_harness_only == 0 {
        return String::new();
    }
    format!(
        "; {} of the no_static_path finding(s) reached only by a proof harness ripr does not evaluate (proof_harness_only; not test coverage)",
        summary.proof_harness_only
    )
}

const HUMAN_PROSE_WRAP_COLUMN: usize = 100;

pub(super) fn is_wrappable_advisory_prose(value: &str) -> bool {
    value.starts_with("ripr saw a test reaching public API that may call toward this change")
        || value.starts_with(
            "ripr saw a test reaching a Rust entry point whose path toward this change",
        )
}

pub(super) fn wrap_human_prose(
    value: &str,
    first_prefix: &str,
    continuation_prefix: &str,
) -> String {
    let mut rendered = String::new();
    let mut line_len = first_prefix.chars().count();
    let mut prefix = first_prefix;
    for word in value.split_whitespace() {
        let word_len = word.chars().count();
        let separator_len = usize::from(line_len > prefix.chars().count());
        if line_len + separator_len + word_len > HUMAN_PROSE_WRAP_COLUMN
            && line_len > prefix.chars().count()
        {
            rendered.push('\n');
            rendered.push_str(continuation_prefix);
            prefix = continuation_prefix;
            line_len = prefix.chars().count();
        }
        if line_len > prefix.chars().count() {
            rendered.push(' ');
            line_len += 1;
        }
        rendered.push_str(word);
        line_len += word_len;
    }
    format!("{first_prefix}{rendered}")
}

/// Emit preview-language advisory notes when preview-language files were
/// in the analyzed scope.
///
/// Called unconditionally; emits nothing when `preview_language_advisories`
/// is empty (pure-Rust scope). See RIPR-SPEC-0082.
///
/// Three wordings per the producer-owned completion state:
///
/// - enabled and completed — the preview adapter ran; the empty/partial result
///   is advisory and may be incomplete, not an all-clear.
/// - enabled but failed — the files were routed but not analyzed to adapter
///   completion; the typed `language_runs` status is disclosed.
/// - not enabled — the files were detected but not analyzed because the
///   preview adapter is not enabled in `ripr.toml`; the empty result must not
///   be read as clean. A copy-paste-ready TOML block is appended so enabling
///   the adapter is a single edit.
fn render_preview_language_advisories(out: &mut String, output: &CheckOutput, config: &RiprConfig) {
    // One combined snippet per run (#15288): applying a per-language snippet
    // one at a time would switch the other languages back off.
    let snippet_count = enable_snippet_advisories(output).count();
    for advisory in &output.preview_language_advisories {
        let (language, file_language) = advisory_language_names(advisory);
        let file_label = if advisory.file_count == 1 {
            format!("{file_language} file")
        } else {
            format!("{file_language} files")
        };
        if advisory.analyzed(&output.language_runs, &output.dispatched_preview_languages) {
            // The empty-result caveat only applies when there is no finding.
            let caveat = if output.findings.is_empty() {
                "An empty result here is not an all-clear."
            } else {
                "Treat its findings as advisory."
            };
            out.push_str(&format!(
                "\nNote: {} {} analyzed under preview support — preview evidence is advisory and may be incomplete. {caveat}\n",
                advisory.file_count, file_label,
            ));
        } else if let Some(recovery) = advisory.unavailable_adapter_recovery() {
            // The adapter is not compiled into this binary: a `ripr.toml`
            // edit cannot enable it (config load rejects it), so name the
            // real prerequisites instead of the TOML block.
            out.push_str(&format!(
                "\nNote: this diff contains {} {}. The {} adapter is not compiled into this ripr binary, so these files were not analyzed — this is not an all-clear. {recovery}.\n",
                advisory.file_count, file_label, language,
            ));
        } else if !advisory.enabled {
            out.push_str(&format!(
                "\nNote: this diff contains {} {}. The {} adapter is preview and not enabled, so these files were not analyzed — this is not an all-clear. Enable it in ripr.toml [languages] to analyze them.\n",
                advisory.file_count, file_label, language,
            ));
            if let Some(reason) = crate::output::not_enabled_reason::not_enabled_reason(
                &advisory.language,
                &output.root,
                config,
            ) {
                out.push_str(&format!("\n{reason}\n"));
            }
            if snippet_count == 1 {
                out.push_str(&enable_snippet_block(output, config));
            }
            if let Some(hint) = crate::output::nested_python_preview::disclosure_from_advisory(
                advisory,
                &output.root,
            )
            .and_then(|disclosure| disclosure.human_hint())
            {
                out.push_str(&hint);
            }
            if advisory.language == "typescript" && advisory.javascript_file_count > 0 {
                out.push_str("\n(\"typescript\" enables the adapter for JavaScript files too.)\n");
            }
            if let Some(prerequisite) = crate::domain::LanguageId::from_wire(&advisory.language)
                .and_then(crate::domain::LanguageId::enable_prerequisite)
            {
                out.push_str(&format!("\n{prerequisite}.\n"));
            }
        } else if let Some(run) = advisory.non_success_run(&output.language_runs) {
            let verb = if advisory.file_count == 1 {
                "was"
            } else {
                "were"
            };
            out.push_str(&format!(
                "\nNote: the {language} preview adapter did not complete successfully ({}), so {} {} {verb} not analyzed — this is not an all-clear.\n",
                run.status.as_str(), advisory.file_count, file_label,
            ));
        } else {
            // Enabled with routed files and no failed run, but no dispatch
            // evidence in the completeness view: never claim the adapter ran.
            out.push_str(&format!(
                "\nNote: the {language} preview adapter was enabled but ripr has no completion evidence that the {file_label} were analyzed, so this is not an all-clear.\n"
            ));
        }
    }
    if snippet_count > 1 {
        out.push_str(&enable_snippet_block(output, config));
    }
}

/// The default-view "Not analyzed" line that points at the preview notes,
/// naming each language that is off (`1 changed Python file and 1 changed
/// TypeScript file`). `None` when no advisory names a language that is off,
/// so the caller keeps the limitation's own count line.
fn not_analyzed_languages_line(output: &CheckOutput) -> Option<String> {
    let parts: Vec<String> = output
        .preview_language_advisories
        .iter()
        .filter(|advisory| {
            !advisory.analyzed(&output.language_runs, &output.dispatched_preview_languages)
                && (!advisory.enabled || advisory.unavailable_adapter_recovery().is_some())
        })
        .map(|advisory| {
            let (_, file_language) = advisory_language_names(advisory);
            let noun = if advisory.file_count == 1 {
                "file"
            } else {
                "files"
            };
            format!("{} changed {file_language} {noun}", advisory.file_count)
        })
        .collect();
    match parts.as_slice() {
        [] => None,
        [one] => Some(format!(
            "  Not analyzed: {one}, a language ripr is not set up to analyze (see the note below).\n"
        )),
        many => Some(format!(
            "  Not analyzed: {}, languages ripr is not set up to analyze (see the notes below).\n",
            many.join(" and ")
        )),
    }
}

/// Advisories whose adapter is compiled in but not enabled: the ones one
/// `[languages]` edit can turn on.
fn enable_snippet_advisories(
    output: &CheckOutput,
) -> impl Iterator<Item = &crate::analysis::PreviewLanguageAdvisory> {
    output
        .preview_language_advisories
        .iter()
        .filter(|advisory| {
            !advisory.analyzed(&output.language_runs, &output.dispatched_preview_languages)
                && advisory.unavailable_adapter_recovery().is_none()
                && !advisory.enabled
        })
}

fn enable_snippet_block(output: &CheckOutput, config: &RiprConfig) -> String {
    use crate::config::MissingLanguageListEdit;

    let target = if config.source_path().is_some() {
        "the configuration listed above"
    } else if config.source_text().is_some() {
        "the candidate tree's ripr.toml"
    } else {
        "ripr.toml"
    };
    if crate::config::languages_enabled_is_explicit(config) {
        let mut additions = Vec::new();
        for advisory in enable_snippet_advisories(output) {
            let language = match advisory.language.as_str() {
                "javascript" => "typescript",
                language => language,
            };
            if !additions.contains(&language) {
                additions.push(language);
            }
        }
        let items = additions
            .iter()
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(", ");
        return format!(
            "\nTo enable, append {items} to the existing `languages.enabled` array in {target}.\n"
        );
    }
    let enabled_line = preview_enablement_toml(output, config);
    match crate::config::missing_language_list_edit(config) {
        MissingLanguageListEdit::AppendTable => {
            format!("\nTo enable, add to {target}:\n\n[languages]\n{enabled_line}\n")
        }
        MissingLanguageListEdit::PrependDottedKey => {
            format!(
                "\nTo enable, add this line at the start of {target}:\n\nlanguages.{enabled_line}\n"
            )
        }
        MissingLanguageListEdit::SetTableField => format!(
            "\nTo enable, set the `enabled` field of `languages` in {target}:\n\n{enabled_line}\n"
        ),
    }
}

/// Copy-paste `[languages] enabled` line for a not-enabled preview advisory.
/// Names Rust only when the analyzed root has Rust markers or a crate nested
/// below it (#7648): a root with `backend/Cargo.toml` has its Rust files
/// analyzed, and a list without `rust` would switch that off.
///
fn preview_enablement_toml(output: &CheckOutput, config: &RiprConfig) -> String {
    let keep_rust = crate::domain::enablement_tip_keeps_rust(&output.root);
    // Keep the preview languages this diff shows are already on (their
    // advisories say so), then add every language still off, so one edit
    // enables them all (#15288).
    let wire_id = |wire: &str| match crate::domain::LanguageId::from_wire(wire) {
        Some(crate::domain::LanguageId::JavaScript) => Some(crate::domain::LanguageId::TypeScript),
        other => other,
    };
    let mut enabled: Vec<crate::domain::LanguageId> = if keep_rust {
        vec![crate::domain::LanguageId::Rust]
    } else {
        Vec::new()
    };
    for advisory in output
        .preview_language_advisories
        .iter()
        .filter(|a| a.enabled)
    {
        if let Some(id) = wire_id(&advisory.language)
            && !enabled.contains(&id)
        {
            enabled.push(id);
        }
    }
    // An explicit list replaces detection, so a language detection turned on
    // for this root must be in the list too, also when this diff changes none
    // of its files (#22768).
    for id in config.languages().enabled() {
        if *id != crate::domain::LanguageId::Rust && !enabled.contains(id) {
            enabled.push(*id);
        }
    }
    let mut to_add = Vec::new();
    let mut unknown: Vec<&str> = Vec::new();
    for advisory in enable_snippet_advisories(output) {
        match wire_id(&advisory.language) {
            Some(id) => to_add.push(id),
            None => unknown.push(&advisory.language),
        }
    }
    let suggestion = crate::domain::enablement_tip_languages(&enabled, keep_rust, to_add);
    let mut names: Vec<&str> = suggestion
        .iter()
        .map(crate::domain::LanguageId::as_str)
        .collect();
    for wire in unknown {
        if !names.contains(&wire) {
            names.push(wire);
        }
    }
    crate::domain::format_languages_enabled_toml(&names)
}

/// Render per-language run-status lines for languages that did not complete
/// successfully (non-abort contract, Campaign 31 PR 10, #1403). Silent when
/// every language ran to completion.
fn render_language_runs(out: &mut String, output: &CheckOutput) {
    for run in &output.language_runs {
        let language = language_display_name(&run.language);
        let completion = if run.status == crate::analysis::LanguageRunStatus::Partial {
            "returned a partial result"
        } else {
            "analysis did not complete"
        };
        match &run.reason {
            Some(reason) => out.push_str(&format!(
                "\nNote: {} {} (status: {}). Other languages' findings are still shown above. Reason: {}\n",
                language,
                completion,
                run.status.as_str(),
                reason,
            )),
            None => out.push_str(&format!(
                "\nNote: {} {} (status: {}). Other languages' findings are still shown above.\n",
                language,
                completion,
                run.status.as_str(),
            )),
        }
    }
}

/// Prose names for a preview advisory: the adapter it ran under and the kind
/// of files it counted. The TypeScript adapter also analyzes JavaScript, so a
/// JavaScript-only diff is "JavaScript files" under the "TypeScript/JavaScript"
/// adapter, and a mixed one is "TypeScript/JavaScript files" (#4555).
/// Shared with the GitHub annotation stream so the surfaces cannot drift.
pub(crate) fn advisory_language_names(
    advisory: &crate::analysis::PreviewLanguageAdvisory,
) -> (String, String) {
    advisory.prose_names()
}

/// Prose name for a language wire string (`typescript` -> `TypeScript`),
/// owned by [`crate::domain::LanguageId::display_name`].
fn language_display_name(wire: &str) -> String {
    crate::domain::LanguageId::display_name_for_wire(wire)
        .map(str::to_string)
        .unwrap_or_else(|| capitalize_first(wire))
}

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

/// Render one finding section for the human-readable CLI output.
pub fn render_finding(finding: &Finding) -> String {
    let out = render_finding_with_config(
        finding,
        &RiprConfig::default(),
        Path::new("."),
        JsonPointerWording::CheckFlag,
    );
    let names = crate::output::path::LineBreakNames::of_findings(Path::new("."), [finding]);
    terminal_safe(names.keep_on_one_line(out))
}

/// Render one finding with the bounded context follow-up for the selected
/// finding. Production routes (`explain`) call the `_and_files` form directly.
#[cfg(test)]
pub(crate) fn render_finding_with_context_command(
    finding: &Finding,
    config: &RiprConfig,
    context_command: &str,
    root: &Path,
) -> String {
    render_finding_with_context_command_and_files(
        finding,
        config,
        ExplainCommands {
            context: context_command,
            full_record: "ripr check --format human-full",
        },
        root,
        None,
    )
}

/// The scoped follow-up commands an `explain` render names.
#[derive(Clone, Copy)]
pub(crate) struct ExplainCommands<'a> {
    /// `ripr context ... --at <selector>`, printed as the Next step.
    pub(crate) context: &'a str,
    /// `ripr check ... --format human-full`, where a trimmed preview
    /// actionability record points for the full record (#18348).
    pub(crate) full_record: &'a str,
}

pub(crate) fn render_finding_with_context_command_and_files(
    finding: &Finding,
    config: &RiprConfig,
    commands: ExplainCommands<'_>,
    root: &Path,
    files: Option<&[Option<&Path>]>,
) -> String {
    let context_command = commands.context;
    // #7476: explain reuses check's evidence window, but rejects the
    // `--format` flag that window names. The pointer wording is selected while
    // the evidence lines are built (`ExplainNamesCheck`), so it names check as
    // prose without rewriting anything else in the rendered finding — quoted
    // source fragments keep their exact bytes.
    let mut out = sections::render_finding_with_shared_sections(
        finding,
        config,
        root,
        JsonPointerWording::ExplainNamesCheck,
        None,
        files,
        sections::FindingBlockStyle {
            plain_repair_card_wording: true,
            full_record_command: Some(commands.full_record),
        },
    );
    // #7796: project the owner's observed call shape (the same producer
    // `ripr agent stub` reads) into the verdict-change recipe. Only when the
    // finding's recorded source still owns the analyzed root's checkout:
    // for a base-deleted/moved/unresolved finding, or an analyzed candidate
    // tree that is not the checkout, the on-disk file cannot speak for the
    // finding and the recipe keeps the name-only form. The render itself
    // never reads source files.
    let owner_signature = match finding.source_currentness {
        crate::domain::SourceCurrentness::CandidateCurrent => {
            crate::analysis::owner_call_shape_at_line(
                root,
                &finding.probe.location.file,
                finding.probe.location.line,
            )
        }
        _ => None,
    };
    out.push_str(&sections::name_finding_language(
        finding,
        explain::render_verdict_explanation(finding, owner_signature.as_deref()),
    ));
    out.push_str(&format!("\nNext: {context_command}\n"));
    push_powershell_variant(&mut out, "", context_command);
    terminal_safe(
        crate::output::path::LineBreakNames::of_findings(root, [finding]).keep_on_one_line(out),
    )
}

/// Follow a bash command line with its PowerShell form when PowerShell needs a
/// different one, so a path or ref with an apostrophe still pastes as one
/// argument. Commands that run unchanged print nothing extra, which keeps the
/// ordinary output byte-identical. Commands with no honest translation print
/// the shared unavailable disclosure so a PowerShell reader is not left with
/// silent Bash (#5422).
fn push_powershell_variant(out: &mut String, indent: &str, command: &str) {
    if let Some(line) = crate::output::markdown::powershell_text_variant(command) {
        out.push_str(&format!("{indent}(PowerShell) {line}\n"));
    }
}

/// The consumer label for drill-in commands whose selector is the finding id
/// (#12431): `ripr explain` and `ripr context` key on the content-addressed
/// probe fingerprint, the same token the JSON `id` field carries.
pub(crate) const FINDING_ID_COMMAND_LABEL: &str = "(finding id, for explain/context)";

/// The consumer label for the drill-in repair start whose selector is the
/// seam id (#12431): `ripr repair` keys on the stable spot identity the
/// repair resolver accepts, not the finding id. Plain glossary words only —
/// "probe" and "seam" are banned on default human output
/// (docs/USER_TEXT_GLOSSARY.md); the pasted identifiers themselves stay
/// exempt data.
pub(crate) const SPOT_ID_COMMAND_LABEL: &str = "(spot id, for repair)";

/// Longest rendered gap identity (characters) on the human and GitHub
/// surfaces. A gap id embeds a slug of the changed expression, so one huge
/// generated line would otherwise echo ~100 KB into a report or a GitHub
/// annotation (#13660). JSON and agent output keep the full id.
pub(crate) const MAX_RENDERED_IDENTITY_CHARS: usize = 240;

/// Cap an echoed identity/source snippet at [`MAX_RENDERED_IDENTITY_CHARS`],
/// ending a cut value with an explicit ellipsis marker.
pub(crate) fn cap_rendered_identity(value: &str) -> String {
    if value.chars().count() <= MAX_RENDERED_IDENTITY_CHARS {
        return value.to_string();
    }
    let mut capped = value
        .chars()
        .take(MAX_RENDERED_IDENTITY_CHARS)
        .collect::<String>();
    capped.push_str("… (truncated; full id in --format json)");
    capped
}

/// Print the consumer label naming the id domain of a drill-in command group
/// (#12431), then each runnable command line byte-identical, then the
/// PowerShell twin when it needs a different form. The label sits on its own
/// line above the group — never inside a command — so copy-paste and
/// downstream line parsing of the printed command (the pypi consumer captures
/// the printed explain line and executes it verbatim, reading the last
/// whitespace-separated token as the finding id) keep working, mirroring how
/// `Gap ID (for scripts):` labels its own id domain. One shared owner keeps
/// the bounded triage screen and the human-full per-finding block from
/// drifting apart (ADR 0019).
pub(crate) fn push_labeled_commands(
    out: &mut String,
    indent: &str,
    label: &str,
    commands: &[String],
) {
    out.push_str(&format!("{indent}{label}\n"));
    for command in commands {
        out.push_str(&format!("{indent}{command}\n"));
        push_powershell_variant(out, indent, command);
    }
}

mod agent;
#[cfg(test)]
mod agent_tests;
mod evidence_lines;
/// The glossary rewrite of internal reason phrases, for app-built refusals
/// that quote a classifier reason in default human text.
pub(crate) use evidence_lines::plain_internal_wording;
pub(crate) use evidence_lines::shown_value_files;
mod explain;
#[cfg(test)]
mod hidden_locations_tests;
mod no_path_note;
mod sections;
mod shared;
mod summary_line;
mod triage;
pub(crate) use triage::lead_finding;
pub(crate) use triage::lead_finding_with_ranking_context;
pub(crate) use triage::python_no_repair_packet_reason;

/// Whether a finding's class names a reaching test while its reach stage does
/// not establish one (#15295, #18028). The shared owner of that question for
/// prose outside human output, so a refusal reason cannot claim reach the
/// per-finding hint and Summary line withhold.
pub(crate) fn finding_reach_claim_is_unsupported(finding: &crate::domain::Finding) -> bool {
    sections::reach_claim_is_unsupported(&finding.class, &finding.ripr)
}

/// The agent-format refusal record for a refused check run (#14452).
/// `retry` is a timed run's bounded replay command, when one exists.
pub(crate) fn render_agent_refusal(
    notice: &crate::core_error::RefusalNotice,
    retry: Option<&str>,
) -> String {
    agent::render_refusal(notice, retry)
}

/// `ripr check --format agent` (#11580): the compact agent projection of the
/// human triage. Library callers without navigation get bare finding ids.
pub(crate) fn render_agent_with_config_and_navigation(
    output: &CheckOutput,
    config: &RiprConfig,
    drill_in: Option<&FindingDrillIn>,
    provenance: CheckDiffProvenance,
) -> String {
    agent::render(output, config, drill_in, provenance)
}

/// `ripr explain --format agent` (#12104): the compact agent projection of one
/// selected finding, with an explicit `done=` / `open=` / `stop=` terminal line.
pub(crate) fn render_finding_agent(
    finding: &Finding,
    root: &Path,
    context_command: &str,
    suppressed: bool,
) -> String {
    terminal_safe(agent::render_finding(
        finding,
        root,
        context_command,
        suppressed,
    ))
}

pub(crate) use evidence_lines::{
    JsonPointerWording, plain_observation_wording, plain_repair_card_user_wording,
    plain_stop_condition,
};
pub(crate) use sections::HUMAN_EVIDENCE_LEGEND;
pub(crate) use sections::render_finding_with_config;
pub(crate) use triage::{
    has_unresolved_strong_calls, last_commit_retry_applies, last_commit_retry_command,
    multi_comparison_predicate, python_no_card_generic_reason,
    uncredited_assertion_reason_and_step, uncredited_boundary_test, unresolved_boundary_operand,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod limitation_detail_tests;
