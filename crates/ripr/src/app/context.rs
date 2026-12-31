use super::check::check_with_progress_core;
use super::progress::{AnalysisProgressScope, AnalysisProgressSink};
use super::selector::FindingSelection;
use super::{CheckInput, OutputFormat};
use crate::config::RiprConfig;
use crate::output;
use std::path::Path;

/// Produces a compact JSON context packet for one selected finding.
pub fn collect_context(
    root: &Path,
    selector: &str,
    max_related_tests: usize,
) -> Result<String, String> {
    collect_context_with_input(
        CheckInput {
            root: root.to_path_buf(),
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        selector,
        max_related_tests,
    )
}

/// Like [`collect_context`] but allows overriding the full check input.
pub fn collect_context_with_input(
    input: CheckInput,
    selector: &str,
    max_related_tests: usize,
) -> Result<String, String> {
    collect_context_with_config(input, selector, max_related_tests, &RiprConfig::default())
}

pub fn collect_context_with_config(
    input: CheckInput,
    selector: &str,
    max_related_tests: usize,
    config: &RiprConfig,
) -> Result<String, String> {
    collect_context_with_config_and_worktree(
        input,
        selector,
        max_related_tests,
        config,
        false,
        false,
    )
    // Public String compatibility wrapper: the typed core owns the
    // refusal families (#7331); Display is a pure projection, so callers
    // see the same prose either way.
    .map_err(|err| err.to_string())
}

/// [`collect_context_with_config`] over the working tree when `worktree` is
/// set (`ripr context --worktree`), so a finding `ripr check --worktree`
/// listed from uncommitted edits can be selected.
///
/// The typed core preserves the pipeline's refusal families (#10720), with
/// `analysis_failed` reserved for failures the producer leaves untyped. The
/// selector-not-found branch is `SelectorMiss` — usage-class, so the CLI
/// keeps it prose-only instead of enveloping it (#7331).
pub(crate) fn collect_context_with_config_and_worktree(
    input: CheckInput,
    selector: &str,
    max_related_tests: usize,
    config: &RiprConfig,
    worktree: bool,
    mode_explicit: bool,
) -> Result<String, crate::core_error::CoreError> {
    collect_context_with_config_worktree_and_progress(
        input,
        selector,
        max_related_tests,
        config,
        worktree,
        false,
        mode_explicit,
        None,
    )
}

/// [`collect_context_with_config_and_worktree`] with a progress sink on the
/// fresh pipeline run (#7352): `explain` and `context` re-run the full
/// check pipeline without `--from`, and on a cold large repository that
/// work was invisible — no stage lines, heartbeats, or cost disclosure —
/// for the same tens-of-seconds-to-minutes window `ripr check` discloses.
/// The shared sink projects the same producer-owned stage lines `check`
/// promises; `None` reproduces the legacy silent behavior for library
/// callers. The `--from` artifact path runs no pipeline and takes no sink.
#[allow(
    clippy::too_many_arguments,
    reason = "the CLI progress route carries the check input, selector, render knob, config, mode flags, sink, and diff source together; splitting the packet would misalign the drill-in contract"
)]
pub(crate) fn collect_context_with_config_worktree_and_progress(
    input: CheckInput,
    selector: &str,
    max_related_tests: usize,
    config: &RiprConfig,
    worktree: bool,
    worktree_from_default: bool,
    mode_explicit: bool,
    sink: Option<&dyn AnalysisProgressSink>,
) -> Result<String, crate::core_error::CoreError> {
    let input = CheckInput {
        format: OutputFormat::Json,
        ..input
    };
    let navigation = super::finding_navigation_with_worktree(&input, None, mode_explicit, worktree);
    let root = input.root.clone();
    // See the explain fresh path: the retry binds this run's root/base and
    // stays silent for supplied scopes (#7328 review).
    let worktree_navigation =
        super::finding_navigation_with_worktree(&input, None, mode_explicit, true);
    let retry_command = worktree_navigation.context_command(selector);
    let worktree_list_command = worktree_navigation.list_command();
    let committed_list_command =
        super::finding_navigation_with_worktree(&input, None, mode_explicit, false).list_command();
    let committed_history = input.diff_file.is_none() && input.git_candidate.is_none();
    let output = if worktree {
        check_with_progress_core(input, config, AnalysisProgressScope::Worktree, sink, false)?
    } else {
        check_with_progress_core(input, config, AnalysisProgressScope::Diff, sink, false)?
    };
    match super::selector::select_finding_with_seam_reverse(
        &output.findings,
        &root,
        config,
        selector,
    ) {
        FindingSelection::Unique(finding) => Ok(output::json::render_selected_context_packet(
            finding,
            max_related_tests,
            config,
            Some(navigation.explain_command(&finding.id)),
            &output.root,
            // The same run's owner opt-out decision, as `explain` reads it:
            // a withheld finding stays stopped when an agent follows the
            // explanation's `next=` pointer here (#14133).
            output
                .owner_opt_outs
                .iter()
                .find(|entry| entry.finding_id == finding.id),
        )),
        FindingSelection::Ambiguous(candidates) => Err(
            crate::core_error::CoreError::selector_miss(super::explain::ambiguous_finding_match(
                selector,
                &candidates,
                &navigation.list_command(),
            )),
        ),
        FindingSelection::Undecided(limitation) => {
            Err(crate::core_error::CoreError::selector_miss(
                super::explain::selector_limitation_fresh_run(
                    selector,
                    &navigation.list_command(),
                    &limitation,
                ),
            ))
        }
        FindingSelection::NoMatch => Err(crate::core_error::CoreError::selector_miss(
            super::explain::no_finding_matched_fresh_run(
                selector,
                &navigation.list_command(),
                &root,
                worktree,
                committed_history,
                &retry_command,
                &worktree_list_command,
                &committed_list_command,
                worktree_from_default,
                &output,
            ),
        )),
    }
}

/// Like [`collect_context_with_config`] but loads the finding set from a
/// previously written check artifact (`--from`, RIPR-SPEC-0140) instead of
/// re-running the pipeline. The artifact identity gate is fail-closed; on a
/// verified hit, selection and rendering are identical to the fresh path.
/// `max_related_tests` is a render-time knob: it is not part of the artifact
/// identity and is honored fresh, including beyond the `check --json`
/// render cap, because the artifact stores the uncapped related-tests list.
///
/// The typed error carries the refusal family (`check_artifact_unusable`,
/// #7331) so the CLI refusal envelope names it; the selector-not-found
/// branch is `SelectorMiss` — usage-class, so the CLI keeps it prose-only
/// instead of enveloping it (no artifact defect is claimed).
pub(crate) fn collect_context_from_artifact(
    input: CheckInput,
    selector: &str,
    max_related_tests: usize,
    config: &RiprConfig,
    artifact_path: &Path,
    asserted_base: Option<&str>,
    mode_explicit: bool,
) -> Result<String, crate::core_error::CoreError> {
    let artifact =
        super::check_artifact::load_for_reuse(artifact_path, &input, config, asserted_base)?;
    let findings = artifact.findings;
    // The artifact records each withheld finding's decision; replay uses it
    // rather than the current source's attributes (#14133).
    let owner_opt_outs = artifact.owner_opt_outs;
    // As in `explain --from`, the navigation names the artifact: replaying
    // it keeps the verified identity without re-running the pipeline.
    // An explicit Draft must survive replay over a non-Draft repo default,
    // just as it does on the fresh context and artifact explain routes.
    let navigation = super::finding_navigation(&input, Some(artifact_path), mode_explicit);
    // Same seam-side reverse lookups as the fresh path, over the current
    // root's classified seams: seam IDs and hash-form canonical gap IDs
    // spell the same finding on every context surface (#8688).
    match super::selector::select_finding_with_seam_reverse(
        &findings,
        &input.root,
        config,
        selector,
    ) {
        FindingSelection::Unique(finding) => Ok(output::json::render_selected_context_packet(
            finding,
            max_related_tests,
            config,
            Some(navigation.explain_command(&finding.id)),
            // The artifact records the analyzed root; the packet location
            // renders against it like every fresh route (#5996).
            input.root.as_path(),
            owner_opt_outs
                .iter()
                .find(|entry| entry.finding_id == finding.id),
        )),
        FindingSelection::Ambiguous(candidates) => {
            Err(crate::core_error::CoreError::selector_miss(
                super::explain::ambiguous_finding_match(selector, &candidates, "ripr check --json"),
            ))
        }
        // `select_finding` never inventories seams, so it cannot produce a
        // limitation; the arm keeps the match exhaustive and renders the
        // honest state if a future producer starts carrying one.
        FindingSelection::Undecided(limitation) => {
            Err(crate::core_error::CoreError::selector_miss(
                super::explain::selector_limitation_fresh_run(
                    selector,
                    "ripr check --json",
                    &limitation,
                ),
            ))
        }
        FindingSelection::NoMatch => {
            let mut message =
                super::explain::no_finding_matched(selector, "ripr check --json", None);
            // #14384: same location hint as `explain --from`.
            if let Some(hint) = super::selector::location_miss_hint(
                &findings,
                &input.root,
                selector,
                // #14440: the artifact records findings, not whether
                // its run was complete.
                super::selector::ScopeCompleteness::Unrecorded,
            ) {
                message.push('.');
                message.push_str(&hint);
            }
            Err(crate::core_error::CoreError::selector_miss(message))
        }
    }
}

#[cfg(test)]
mod tests;
