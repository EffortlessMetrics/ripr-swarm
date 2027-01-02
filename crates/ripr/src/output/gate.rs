mod baseline_change;
mod baseline_match;
mod causal;
mod console;
mod exception_policy;
mod guidance_currentness;
mod input;
mod model;
mod presentation;
mod repair_route;
mod structured_acknowledgements;

use super::gap_decision_ledger::{self, GapRecord};
use super::review_comments::SUMMARY_REASON_NO_SAFE_PLACEMENT;
use crate::domain::DeltaAttribution;
use baseline_match::{BaselineIndex, BaselineMatch, BaselineRelocationContext, match_baseline};
use causal::CausalDeltaAuthority;
pub(crate) use console::gate_decision_console_lines;
use model::*;
pub(crate) use model::{GateEvaluateInput, GateMode, GuidanceOrigin};
pub(crate) use presentation::gate_decision_baseline_change;
pub(crate) use presentation::{
    GATE_DECISION_MARKDOWN_TITLE, gate_decision_inline_detail, gate_decision_other_commit_warning,
    gate_decision_should_fail, gate_decision_status, gate_decision_unavailable_inputs,
    gate_decision_unjudged_files, markdown_path_for, render_gate_decision_json,
    render_gate_decision_markdown,
};
use repair_route::{
    GateRouteSource, build_gate_repair_route, gate_repair_route_is_complete, normalize_route_source,
};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const DEFAULT_GATE_OUT: &str = "target/ripr/reports/gate-decision.json";
/// Top-level report status when evaluation could not complete. The CLI maps
/// this token to process exit 2 (`docs/EXIT_CODES.md`); `help --json` uses
/// the same bytes as the `gate_evaluate` serde key.
pub(crate) const GATE_STATUS_CONFIG_ERROR: &str = "config_error";
/// Top-level report status when evaluation completed and blocked. The CLI
/// maps this token to process exit 3 (`docs/EXIT_CODES.md`); `help --json`
/// uses the same bytes as the `gate_evaluate` serde key.
pub(crate) const GATE_STATUS_BLOCKED: &str = "blocked";
/// Top-level status for a completed non-blocking run that is not a clean
/// enforcing `pass`: advisory evidence was recorded, or the mode is
/// visible-only (which never blocks on findings and so never reads `pass`).
const GATE_STATUS_ADVISORY: &str = "advisory";
/// The warning that marks a calibrated-gate block caused by a changed file the
/// parser declined (#14485). The inline CLI detail looks for it.
pub(crate) const UNPARSED_BLOCK_WARNING: &str = "gate mode calibrated-gate blocks while a changed file was not parsed: no seam was judged for it, so the absence of a gate candidate is not evidence that the change is tested; make the file parse, or run in a mode that does not block on unjudged changes";

/// The warning that marks a calibrated-gate block caused by a changed file
/// missing from the working tree the analysis read (#17231).
pub(crate) const ABSENT_BLOCK_WARNING: &str = "gate mode calibrated-gate blocks while a changed file is absent from the working tree: no seam was judged for it, so the absence of a gate candidate is not evidence that the change is tested; check out the file, or run in a mode that does not block on unjudged changes";

/// The warning that marks a calibrated-gate block caused by guidance that was
/// read from files other than the head commit's (#21184).
pub(crate) const HEAD_UNBOUND_BLOCK_WARNING: &str = "gate mode calibrated-gate blocks while the PR guidance was not shown to be read from the head commit: a gap in that commit can be missing from it, so the listed decisions are not evidence that the change is tested; check out the head commit with no uncommitted changes to tracked files and no untracked source files and rerun, or run in a mode that does not block on unjudged changes";

/// The warning that marks a calibrated-gate block caused by the review cap
/// dropping seams that a card would place on a changed line (#21204).
pub(crate) const CAP_BLOCK_WARNING: &str = "gate mode calibrated-gate blocks while the review cap may have left seams in the changed code out of the gate input: no decision was made for the omitted seams, so the listed decisions are not evidence that the whole change is tested; split the change so each diff touches fewer functions, or run in a mode that does not block on unjudged changes";
/// The closed top-level `status` set a gate decision may carry
/// (`schemas/ripr/gate-decision.schema.json`, in schema order), mirrored
/// from the `top_level_status` producer. Consumers validating an unknown
/// producer document reject anything outside this set instead of treating
/// an out-of-contract status as a completed evaluation (#6770 review).
pub(crate) const GATE_DECISION_KNOWN_STATUSES: [&str; 5] = [
    "pass",
    "advisory",
    "acknowledged",
    "blocked",
    "config_error",
];
const SCHEMA_VERSION: &str = "0.1";
const DEFAULT_THRESHOLD: &str = "high_confidence_new_gap";
const DEFAULT_ACKNOWLEDGEMENT_LABEL: &str = "ripr-waive";
const LIMITS_NOTE: &str = "Optional policy over static RIPR evidence; advisory by default; runtime mutation calibration is used only when supplied.";

/// Evaluate inputs that earlier commands wrote.
#[cfg(test)]
pub(crate) fn build_gate_decision_report(
    input: &GateEvaluateInput,
) -> Result<GateDecisionReport, String> {
    build_gate_decision_report_for(input, &GuidanceOrigin::EarlierCommand)
}

pub(crate) fn build_gate_decision_report_for(
    input: &GateEvaluateInput,
    guidance_origin: &GuidanceOrigin,
) -> Result<GateDecisionReport, String> {
    let mut consumed = input::ConsumedInputHashes::default();
    let mut pr_guidance_bytes: Vec<u8> = Vec::new();
    let mut warnings = Vec::new();
    let mut config_errors = Vec::new();
    let labels = read_labels(input, &mut warnings, &mut consumed)?;
    if input.pr_guidance.is_none() && input.gap_ledger.is_none() {
        config_errors
            .push("gate evaluate requires --pr-guidance <path> or --gap-ledger <path>".to_string());
    }
    let pr_guidance = match (input.pr_guidance.as_ref(), guidance_origin) {
        // The report is read on its own in CI, so it names the failure rather
        // than the internal file that is missing because of it (#20358).
        (Some(_), GuidanceOrigin::ThisRunFailed(failure)) => {
            config_errors.push(format!(
                "`ripr review-comments` could not complete, so there is no PR guidance to evaluate. Fix this failure, then rerun `ripr gate check --base <rev>`: {failure}"
            ));
            Value::Null
        }
        (Some(path), GuidanceOrigin::EarlierCommand | GuidanceOrigin::ThisRun) => {
            // Read once: the bytes parsed here are the bytes the subject
            // hashes, so the receipt cannot bind the decision to contents
            // it never evaluated (review round 1, #5263).
            let read = input::contained_input_path(&input.root, path)
                .map_err(|reason| {
                    format!(
                        "read {} failed: it {reason}; then rerun",
                        display_path(path)
                    )
                })
                .and_then(|resolved| read_json_value_and_bytes_with_display(&resolved, path));
            match read {
                Ok((value, bytes)) => {
                    pr_guidance_bytes = bytes;
                    if let Some(defect) = pr_guidance_document_defect(&value) {
                        config_errors.push(format!(
                            "pr-guidance {} is not a recognized review-comments guidance document: {defect}",
                            display_path(path)
                        ));
                        Value::Null
                    } else if let Some(bound_error) =
                        findings_bound_input_error(&value, path, "gate input")
                    {
                        // Same fail-closed shape for a `limited_findings_bound`
                        // producer run (#5203): an omitted finding can hide an
                        // exposed sink, so a bounded denominator never passes
                        // as a complete gate input. Checked before the older
                        // limited states so a bounded document names its own
                        // budget repair; no existing document carries the new
                        // entry, so older refusals are unchanged.
                        config_errors.push(bound_error);
                        Value::Null
                    } else if let Some(partial_error) = partial_scope_input_error(&value, path) {
                        // The document is structurally valid but discloses a
                        // `limited_partial_scope` producer run (RIPR-PROP-0019
                        // decision 5): a partial denominator must never pass
                        // as a complete gate input. Fail closed exactly like
                        // a malformed or incomplete producer document.
                        config_errors.push(partial_error);
                        Value::Null
                    } else if let Some(refusal_error) =
                        refusal_input_error(&value, path, "gate input")
                    {
                        // #10733: a producer refusal (exit 2, empty findings,
                        // `downstream_consumable: false`) is not a denominator
                        // at all; fail closed instead of deriving `pass` from
                        // zero evaluated records.
                        config_errors.push(refusal_error);
                        Value::Null
                    } else if let Some(producer_error) = pr_guidance_producer_error(&value, path) {
                        // The document is structurally valid but the producer
                        // disclosed it did not complete (status=error/incomplete/
                        // timeout, or a tool_error/timeout warning kind).  Treat
                        // as config_error so the gate fails-closed — exactly as
                        // malformed JSON does — rather than deriving `pass` from
                        // zero candidates.
                        config_errors.push(producer_error);
                        Value::Null
                    } else {
                        value
                    }
                }
                Err(error) => {
                    config_errors.push(format!(
                        "required PR guidance input {} is invalid: {error}",
                        display_path(path)
                    ));
                    Value::Null
                }
            }
        }
        (None, _) => Value::Null,
    };
    let mut gap_ledger_coverage = None;
    let mut gap_ledger_refusal: Vec<String> = Vec::new();
    let mut gap_ledger_owner_opt_outs = None;
    let gap_ledger = read_gap_ledger(
        input,
        &mut config_errors,
        &mut consumed,
        &mut gap_ledger_coverage,
        &mut gap_ledger_refusal,
        &mut gap_ledger_owner_opt_outs,
    );
    warn_for_optional_json(
        &input.root,
        input.repo_exposure.as_ref(),
        "repo_exposure",
        &mut warnings,
    );
    warn_for_optional_json(
        &input.root,
        input.sarif_policy.as_ref(),
        "sarif_policy",
        &mut warnings,
    );
    warn_for_optional_json(
        &input.root,
        input.agent_verify.as_ref(),
        "agent_verify",
        &mut warnings,
    );
    warn_for_optional_json(
        &input.root,
        input.agent_receipt.as_ref(),
        "agent_receipt",
        &mut warnings,
    );

    let recommendation_calibration =
        read_recommendation_calibration(input, &mut warnings, &mut consumed);
    let mutation_calibration = read_mutation_calibration(input, &mut warnings, &mut consumed);
    let mut baseline = read_baseline(input, &mut warnings, &mut config_errors, &mut consumed);
    let baseline_comparison = baseline_change::honor_base_identities(
        &input.root,
        input.baseline.as_deref(),
        producer_subject_from_pr_guidance(&pr_guidance).as_ref(),
        &mut baseline,
    );
    if *guidance_origin == GuidanceOrigin::EarlierCommand {
        warnings.extend(other_commit_guidance_warning(input, &pr_guidance));
    }
    // #18061: the workspace canonical delta applies only to the run it
    // describes. The PR guidance receipt names this run's resolved base and
    // head; without one, the checkout's HEAD is the only identity in hand.
    // #19107: a receipt that is not bound to its head commit is disclosed
    // here, which also keeps the status off `pass`: a clean result read from
    // other files is not a clean result for that commit.
    // #21184: in calibrated-gate it also blocks, by the rule for a changed file
    // nobody judged. The other modes keep the warning.
    let mut head_unbound_blocking = 0usize;
    if let Some(producer) = producer_subject_from_pr_guidance(&pr_guidance)
        && let Some(limitation) = producer.worktree_limitation
    {
        if input.mode == GateMode::CalibratedGate {
            head_unbound_blocking = 1;
            warnings.push(HEAD_UNBOUND_BLOCK_WARNING.to_string());
        }
        warnings.push(limitation.warning(&producer.head_sha));
    }
    let causal_subject = causal_delta_subject(&input.root, &pr_guidance);
    let mut causal_delta_refused = false;
    let causal_delta = match CausalDeltaAuthority::load(&input.root, causal_subject.as_ref()) {
        Ok(load) => {
            let (authority, ignored) = load.into_parts();
            warnings.extend(ignored);
            authority
        }
        Err(error) => {
            config_errors.push(error);
            causal_delta_refused = true;
            None
        }
    };
    // A canonical delta the authority load refused (unreadable, malformed, or
    // resolving outside the root) is not read a second time for the
    // projection: the refusal above is the one report of it.
    let causal_projection = if causal_delta_refused {
        None
    } else {
        match crate::app::causal_projection::CausalDeltaArtifact::load(
            &input.root,
            causal_subject.as_ref(),
        ) {
            // The authority load above already disclosed an ignored artifact;
            // both apply the same subject check to the same file.
            Ok(load) => load.loaded(),
            Err(error) => {
                config_errors.push(error);
                None
            }
        }
    };
    if let Some(authority) = &causal_delta
        && !authority.is_complete()
    {
        warnings.push(authority.disclosure());
    }
    // #1442: an explicitly requested exception ledger fails closed — a
    // missing or malformed ledger is a config_error, never a silently
    // ignored input. Warn-severity violations (past-due review under
    // `due_review = "warn"`) surface through the shared warnings list.
    let exception_policy = match input.exception_policy.as_ref() {
        Some(path) => {
            let display = display_path(path);
            let ledger_result = consumed
                .read_toml_text_and_record(&input.root, path, &display, "--exception-policy")
                .and_then(|(text, digest)| {
                    consumed.exception_policy = Some(digest);
                    exception_policy::load_exception_ledger_from_text(&text, &display)
                });
            match ledger_result {
                Ok(ledger) => {
                    let today = crate::output::suppressions::current_iso_date();
                    let report =
                        exception_policy::evaluate_exception_ledger(&ledger, &today, &display);
                    warnings.extend(report.warning_details());
                    Some(report)
                }
                Err(error) => {
                    config_errors.push(error);
                    None
                }
            }
        }
        None => None,
    };
    let structured_acknowledgements = match input.acknowledgements.as_ref() {
        Some(path) => {
            let display = display_path(path);
            let ledger_result = consumed
                .read_toml_text_and_record(&input.root, path, &display, "--acknowledgements")
                .and_then(|(text, digest)| {
                    consumed.acknowledgements = Some(digest);
                    structured_acknowledgements::load_structured_acknowledgements_from_text(
                        &text, &display,
                    )
                });
            match ledger_result {
                Ok(ledger) => {
                    if config_errors.is_empty() {
                        if let Err(error) = structured_acknowledgements::validate_ledger_root(
                            &ledger,
                            &display_path(&input.root),
                            &display,
                        ) {
                            config_errors.push(error);
                            None
                        } else {
                            Some(ledger)
                        }
                    } else {
                        Some(ledger)
                    }
                }
                Err(error) => {
                    config_errors.push(error);
                    None
                }
            }
        }
        None => None,
    };
    let mut judged_beside_ledger = false;
    let candidates = if config_errors.is_empty() {
        if let Some(records) = gap_ledger.as_ref() {
            let mut candidates = candidates_from_gap_ledger(records);
            // #21215, #21652: the ledger's records are the candidates, but a
            // guidance finding must not go undecided because the ledger holds
            // no record for it (an empty ledger beside blocking guidance read
            // `pass`) or holds only a record the gate will not judge (every
            // repo-exposure record is `repo_scoped_not_pr_local`). Such a
            // finding is judged from the guidance, exactly as it is without a
            // ledger, and the warning keeps the result off `pass`.
            let from_guidance = guidance_candidates_outside_ledger(&pr_guidance, &candidates);
            warnings.extend(unrecorded_guidance_warning(&from_guidance));
            // A review rendered from a ledger leaves out ledger records only,
            // and the ledger supplies those itself (#21622). It is the ledger
            // of this run as long as no finding is missing from it.
            let rendered_from_ledger = pr_guidance
                .pointer("/analysis_scope/scope")
                .and_then(Value::as_str)
                == Some("gap_ledger_artifact");
            judged_beside_ledger = !from_guidance.unrecorded.is_empty()
                || !(from_guidance.declined.is_empty() || rendered_from_ledger);
            // The declined records would be second, `not_applicable` decisions
            // for the findings the guidance candidates now decide.
            let mut index = 0;
            candidates.retain(|_| {
                index += 1;
                !from_guidance.declined_records.contains(&(index - 1))
            });
            candidates.extend(from_guidance.unrecorded);
            candidates.extend(from_guidance.declined);
            candidates
        } else {
            candidates_from_pr_guidance(&pr_guidance)
        }
    } else {
        Vec::new()
    };
    // Issue #9301 F2: disclose which files the candidate source analyzed. A
    // diff-scoped review-comments document evaluates only the changed files,
    // so a baseline entry elsewhere is not evidence of resolution.
    let mut analysis_scope = if config_errors.is_empty() {
        match gap_ledger.as_ref() {
            Some(records) => {
                let mut scope = crate::output::review_comments::gap_ledger_analysis_scope_json(
                    records,
                    gap_ledger_coverage.as_ref(),
                    &gap_ledger_refusal,
                    gap_ledger_owner_opt_outs.as_ref(),
                );
                // The ledger owns its coverage. The accompanying diff guidance owns
                // its own changed-file measurements and exclusions. Preserve even
                // malformed disclosures so downstream consumers can fail closed.
                for key in [
                    "parser_declined_files",
                    "absent_changed_files",
                    super::review_comments::CONFIG_EXCLUDED_FILES,
                    super::review_comments::GITATTRIBUTES_EXCLUDED_FILES,
                    super::review_comments::CONFIG_CHANGED_FILES,
                    "excluded_languages",
                    "diff_review_file_counts",
                ] {
                    if let Some(disclosed) = pr_guidance
                        .get("analysis_scope")
                        .and_then(|scope| scope.get(key))
                    {
                        scope[key] = disclosed.clone();
                    }
                }
                // #21681: findings judged from the guidance are cut short by
                // the review's own limits, ledger or not. When the ledger
                // decides every finding, those limits left nothing out.
                if judged_beside_ledger {
                    for key in REVIEW_LIMIT_KEYS {
                        if let Some(disclosed) =
                            pr_guidance.pointer(&format!("/analysis_scope/{key}"))
                        {
                            scope[key] = disclosed.clone();
                        }
                    }
                }
                Some(scope)
            }
            None => {
                let scope = pr_guidance
                    .get("analysis_scope")
                    .filter(|scope| scope.is_object())
                    .cloned();
                // #9599: `rust_workspace_complete` is emitted only from a
                // verified, fresh gap-ledger coverage disclosure. A PR
                // guidance document never produced one, so a scope of that
                // kind arriving here is dropped and the baseline stays
                // fail-closed (not evaluated).
                if scope
                    .as_ref()
                    .and_then(|scope| scope.get("scope"))
                    .and_then(Value::as_str)
                    == Some("rust_workspace_complete")
                {
                    warnings.push(
                        "pr_guidance analysis_scope claimed rust_workspace_complete, which only \
                         a verified fresh gap-ledger coverage disclosure may carry; the scope was \
                         dropped and baselined gaps stay not evaluated"
                            .to_string(),
                    );
                    None
                } else {
                    scope
                }
            }
        }
    } else {
        None
    };
    // Cap omissions are disclosed from the guidance document itself and must
    // warn even when baseline or other inputs left `config_errors` nonempty
    // (#21622). When a gap ledger is present it already supplies gate
    // candidates; render-cap omissions in the accompanying guidance artifact
    // are display-only and must not count as unjudged seams (#21622).
    if gap_ledger.is_none() && pr_guidance.is_object() {
        disclose_cap_omitted_seams_from_guidance_suppressed(&mut analysis_scope, &pr_guidance);
    }
    // #14082: a changed file the parser declined yields no seams, and a seam
    // withheld as a static limitation never becomes a candidate, so zero
    // candidates from either is not a clean result. The warnings keep the
    // top-level status off `pass` and reach the Markdown warnings section.
    let mut unjudged_blocking = 0usize;
    let trust_producer_scope_statements = producer_scope_statements_trusted(&pr_guidance);
    if let Some(warning) = pr_guidance_producer_build_warning(&pr_guidance) {
        warnings.push(warning);
    }
    if let Some(scope) = analysis_scope.as_ref() {
        let declined = parser_declined_scope_warning(scope);
        // #14485: calibrated-gate is the mode whose job is to stop a merge, so
        // a changed file nobody judged blocks there instead of only warning.
        // baseline-check keeps the advisory outcome: its contract is that
        // only new debt blocks, and the baseline delta already tracks debt in
        // a declined file (#9598). The malformed case blocks too, because
        // coverage of the changed files is then not established.
        if declined.is_some() && input.mode == GateMode::CalibratedGate {
            unjudged_blocking = 1;
            warnings.push(UNPARSED_BLOCK_WARNING.to_string());
        }
        warnings.extend(declined);
        // #17231: a changed file absent from the working tree was not read at
        // all, so nothing was judged for it either: the same warning, and the
        // same calibrated-gate block, as a declined file.
        let absent = absent_changed_scope_warning(scope);
        if absent.is_some() && input.mode == GateMode::CalibratedGate {
            unjudged_blocking = 1;
            warnings.push(ABSENT_BLOCK_WARNING.to_string());
        }
        warnings.extend(absent);
        // #21218: ripr has no adapter for these files. Warning-only in every
        // mode: making the change judgeable is not in the author's hands, so a
        // block would stop every change to them for good.
        warnings.extend(excluded_language_scope_warning(scope));
        // #21216: files `ripr.toml` left out, and a `ripr.toml` the range
        // itself changes. Configured scope never blocks, but it is not a
        // clean result either.
        warnings.extend(super::review_comments::config_scope_warnings(scope));
        warnings.extend(static_limited_scope_warning(scope));
        // #20315: changed-line `ripr check` findings the seam route did not
        // project are suppressed candidates; name them so the run says why.
        // With a gap ledger the decisions come from its records, so those
        // rows are not listed as suppressed decisions.
        if input.gap_ledger.is_none() {
            warnings.extend(unprojected_check_findings_warning(&pr_guidance));
        }
        // #12940: a review stopped by its budget listed only changed-line and
        // changed-owner seams; warning-only like the static limitation, since
        // the changed lines themselves were judged. With a gap ledger this
        // applies only when a finding was judged from the review (#21681).
        warnings.extend(budget_stopped_scope_warning(scope));
        // #21204: the review lists at most its cap of seams, and the gate
        // judges only what is listed. A seam the cap dropped from a changed
        // line got no decision, so a blocking gap can be among the dropped
        // ones. Never a silent result: a warning in every mode, and a block in
        // calibrated-gate by the rule for an unparsed or absent file. With a
        // gap ledger that decides every finding (#21681),
        // the review's count is not carried into that scope.
        let capped = cap_omitted_scope_warning(scope, trust_producer_scope_statements);
        if capped.is_some() && input.mode == GateMode::CalibratedGate {
            unjudged_blocking = 1;
            warnings.push(CAP_BLOCK_WARNING.to_string());
        }
        warnings.extend(capped);
    }
    // #20346: the guidance says outside `analysis_scope` that it left changed
    // preview-language files out. Carried verbatim, so zero candidates from
    // such a document never reads as `pass`. No candidate changes and nothing
    // blocks because of it.
    warnings.extend(
        preview_unlisted_warnings(&pr_guidance)
            .into_iter()
            .map(str::to_string),
    );
    // #21186: a tag and a branch share the name of `--base` or `--head`, so the
    // review may have compared other commits than the user meant.
    warnings.extend(ambiguous_name_warnings(&pr_guidance).map(str::to_string));
    let policy = GatePolicy {
        mode: input.mode,
        threshold: DEFAULT_THRESHOLD.to_string(),
        acknowledgement_labels: acknowledgement_labels(input),
        default_workflow_posture: "advisory".to_string(),
    };
    let gate_root = display_path(&input.root);
    let today = crate::output::suppressions::current_iso_date();
    // #21179: a change that only takes assertions out of tests has no changed
    // behavior to judge. It never blocks, and it never reads as `pass`.
    warnings.extend(weakened_tests_warnings(&pr_guidance).map(str::to_string));
    let legacy_acknowledgement_label = acknowledgement_label(&policy, &labels);
    let mut acknowledgement_match_counters = structured_acknowledgements::MatchCounters::default();
    let structured_loaded = structured_acknowledgements.is_some();
    let baseline_relocation = BaselineRelocationContext::new(&input.root);
    let baseline_matches = match_baseline(&candidates, &baseline, &baseline_relocation);
    let mut decisions = candidates
        .iter()
        .zip(&baseline_match::follow_moved_files(
            &candidates,
            &baseline,
            baseline_matches,
            &input.root,
        ))
        .map(|(candidate, baseline_match)| {
            gate_decision(
                candidate,
                &policy,
                &labels,
                legacy_acknowledgement_label.as_deref(),
                structured_acknowledgements.as_ref(),
                structured_loaded,
                &mut acknowledgement_match_counters,
                &today,
                &gate_root,
                &recommendation_calibration,
                &mutation_calibration,
                baseline_match,
                (causal_delta.as_ref(), causal_projection.as_ref()),
            )
        })
        .collect::<Vec<_>>();
    decisions.sort_by(|left, right| left.id.cmp(&right.id));
    // #21193: say which baseline entries this change could not use to waive
    // its own gaps, or that the comparison was not possible.
    let baseline_change = input.baseline.as_ref().and_then(|path| {
        baseline_change::disclose(
            baseline_comparison,
            &display_path(path),
            policy.acknowledgement_labels.first().map(String::as_str),
            &mut decisions,
            &mut warnings,
        )
    });
    // DISCLOSE-FIRST (issue #1934, RIPR-SPEC-0014 § Baseline Comparison):
    // every fallback-only baseline match is a reviewable compatibility event.
    // Blocking stays suppressed during the compatibility window, but the
    // match can no longer remain silent. Mirrors the baseline-debt-delta
    // warning vocabulary (RIPR-SPEC-0016).
    for decision in &decisions {
        if decision.baseline_match_kind.as_deref()
            == Some(BASELINE_MATCH_KIND_LEGACY_PATH_LINE_CLASS)
            && let Some(identity) = fallback_identity_for(
                decision.placement.path.as_deref(),
                decision.placement.line,
                decision.static_class.as_deref(),
            )
        {
            warnings.push(format!(
                "gate candidate {} matched baseline evidence by fallback path/line/static_class identity `{identity}`; disclosed as baseline_match_kind=legacy_path_line_class — a legacy compatibility match, not a canonical identity match",
                decision.source_id
            ));
        }
    }
    warnings.extend(policy_entry_warnings(
        &decisions,
        structured_acknowledgements.as_ref(),
        &pr_guidance,
        &gate_root,
        &today,
    ));
    let summary = summarize_decisions(&decisions);
    let new_unsuppressed = compute_new_unsuppressed(
        &decisions,
        &config_errors,
        input.mode,
        causal_delta.as_ref(),
    );
    let subject = build_gate_subject(
        input,
        // `Value::Null` stands in for an absent or rejected pr-guidance
        // document; the producer-subject read treats it as absent.
        (!pr_guidance.is_null()).then_some(&pr_guidance),
        (!pr_guidance_bytes.is_empty()).then_some(pr_guidance_bytes.as_slice()),
        &consumed,
    );
    let exception_blocking = exception_policy
        .as_ref()
        .map(|report| report.blocking_count())
        .unwrap_or(0);
    let status = top_level_status(
        &summary,
        &warnings,
        &config_errors,
        input.mode,
        exception_blocking + unjudged_blocking + head_unbound_blocking,
    )
    .to_string();
    Ok(GateDecisionReport {
        status,
        mode: input.mode,
        root: display_path(&input.root),
        inputs: GateDecisionInputs {
            repo_exposure: input.repo_exposure.as_ref().map(|path| display_path(path)),
            pr_guidance: input.pr_guidance.as_ref().map(|path| display_path(path)),
            gap_ledger: input.gap_ledger.as_ref().map(|path| display_path(path)),
            sarif_policy: input.sarif_policy.as_ref().map(|path| display_path(path)),
            labels_json: input.labels_json.as_ref().map(|path| display_path(path)),
            labels,
            agent_verify: input.agent_verify.as_ref().map(|path| display_path(path)),
            agent_receipt: input.agent_receipt.as_ref().map(|path| display_path(path)),
            recommendation_calibration: input
                .recommendation_calibration
                .as_ref()
                .map(|path| display_path(path)),
            mutation_calibration: input
                .mutation_calibration
                .as_ref()
                .map(|path| display_path(path)),
            baseline: input.baseline.as_ref().map(|path| display_path(path)),
            exception_policy: input
                .exception_policy
                .as_ref()
                .map(|path| display_path(path)),
            acknowledgements: input
                .acknowledgements
                .as_ref()
                .map(|path| display_path(path)),
        },
        subject,
        policy,
        summary,
        new_unsuppressed,
        decisions,
        warnings,
        config_errors,
        causal_delta,
        causal_projection,
        exception_policy,
        analysis_scope,
        baseline_change,
    })
}

/// Subject identity of this evaluation (#5263): the writing binary's build
/// identity plus, per consumed input, a `sha256` content hash — every
/// CLI-supplied input that can change the decision (candidates, baseline,
/// labels, calibration, receipts, policy ledgers) is covered, not only the
/// candidate sources (review round 1), and each hashes exactly the bytes its
/// reader parsed (review round 2). Only the warn-only inputs no reader
/// parses take a fresh read at subject-build time; the read model is
/// documented in the output contract.
///
/// The auto-loaded causal artifacts are outside this block by boundary, not
/// omission: they are workspace-durable files, not invocation inputs. The
/// canonical delta records the base and head commits it compared, and the
/// gate applies it only when they match this run (#18061); a mismatched file
/// is ignored with a warning.
///
/// Hashing is best-effort: an unreadable input leaves `content_hash` absent
/// while the read failure itself already surfaces as a `config_error` or a
/// warning, so the subject never invents an identity for bytes it did not
/// see. Entries are keyed in a `BTreeMap`, so the rendered block is
/// deterministic for identical inputs.
fn build_gate_subject(
    input: &GateEvaluateInput,
    pr_guidance: Option<&Value>,
    pr_guidance_bytes: Option<&[u8]>,
    consumed: &input::ConsumedInputHashes,
) -> GateSubject {
    let mut inputs = BTreeMap::new();
    for (name, path) in [
        ("gap_ledger", input.gap_ledger.as_ref()),
        ("pr_guidance", input.pr_guidance.as_ref()),
        ("repo_exposure", input.repo_exposure.as_ref()),
        ("sarif_policy", input.sarif_policy.as_ref()),
        ("labels_json", input.labels_json.as_ref()),
        ("agent_verify", input.agent_verify.as_ref()),
        ("agent_receipt", input.agent_receipt.as_ref()),
        (
            "recommendation_calibration",
            input.recommendation_calibration.as_ref(),
        ),
        ("mutation_calibration", input.mutation_calibration.as_ref()),
        ("baseline", input.baseline.as_ref()),
        ("exception_policy", input.exception_policy.as_ref()),
        ("acknowledgements", input.acknowledgements.as_ref()),
    ] {
        let Some(path) = path else {
            continue;
        };
        // The consumed-bytes hash wins where the reader captured them; a
        // fresh read only ever backs the advisory optional inputs.
        // The consumed-bytes hash wins for every reader-parsed input; the
        // fresh read only backs the warn-only inputs no reader parses.
        let content_hash = match name {
            "pr_guidance" => {
                pr_guidance_bytes.map(|bytes| format!("sha256:{:x}", Sha256::digest(bytes)))
            }
            "gap_ledger" => consumed.gap_ledger.clone(),
            "labels_json" => consumed.labels_json.clone(),
            "recommendation_calibration" => consumed.recommendation_calibration.clone(),
            "mutation_calibration" => consumed.mutation_calibration.clone(),
            "baseline" => consumed.baseline.clone(),
            "exception_policy" => consumed.exception_policy.clone(),
            "acknowledgements" => consumed.acknowledgements.clone(),
            // repo_exposure, sarif_policy, agent_verify, agent_receipt are
            // validated readable but not parsed for decisions; they hash a
            // fresh read at subject-build time.
            _ => input::contained_input_path(&input.root, path)
                .ok()
                .and_then(|resolved| crate::bounded_input::read_regular_bytes(resolved).ok())
                .map(|bytes| format!("sha256:{:x}", Sha256::digest(bytes))),
        };
        let producer_subject = if name == "pr_guidance" {
            pr_guidance.and_then(producer_subject_from_pr_guidance)
        } else {
            None
        };
        inputs.insert(
            name.to_string(),
            GateSubjectInput {
                content_hash,
                producer_subject,
            },
        );
    }
    let labels_sha256 = (!input.labels.is_empty()).then(|| {
        let mut hasher = Sha256::new();
        for label in &input.labels {
            hasher.update(label.as_bytes());
            hasher.update([0]);
        }
        format!("sha256:{:x}", hasher.finalize())
    });
    GateSubject {
        analyzer_version: crate::build_identity::cache_identity().to_string(),
        inputs,
        labels_sha256,
    }
}

/// How a warning that the guidance describes another commit begins, so the CLI
/// can repeat it on stderr.
const OTHER_COMMIT_GUIDANCE: &str = "PR guidance describes another commit: ";

/// Guidance written for another commit is evaluated as given, because a
/// workflow may gate one checkout with another's guidance on purpose, but the
/// decision says so and never reads as a plain `pass` (#20359).
fn other_commit_guidance_warning(input: &GateEvaluateInput, pr_guidance: &Value) -> Option<String> {
    let path = input.pr_guidance.as_ref()?;
    let producer = producer_subject_from_pr_guidance(pr_guidance)?;
    let head = guidance_currentness::checkout_head_unlike(&input.root, &producer.head_sha)?;
    Some(format!(
        "{OTHER_COMMIT_GUIDANCE}{} was written for head {} (base {}), but this checkout is at {head}, so this decision is not about the checked-out code; rerun `ripr review-comments` for this checkout, or run `ripr gate check --base <rev>`, which writes and evaluates the guidance in one command",
        display_path(path),
        producer.head_sha,
        producer.base_sha
    ))
}

/// The subject the workspace canonical delta must describe (#18061): the PR
/// guidance receipt's resolved base and head when it records both, otherwise
/// the checkout's `HEAD` with no base claim.
fn causal_delta_subject(
    root: &Path,
    pr_guidance: &Value,
) -> Option<crate::app::causal_projection::CausalDeltaSubject> {
    match producer_subject_from_pr_guidance(pr_guidance) {
        Some(producer) => Some(crate::app::causal_projection::CausalDeltaSubject::new(
            producer.head_sha,
            Some(producer.base_sha),
        )),
        None => crate::app::causal_projection::CausalDeltaSubject::checkout_head(root),
    }
}

/// Copy the input document's `run_receipt` identity verbatim (#5263). The
/// receipt must carry resolved base/head SHAs to count as a producer
/// subject; a receipt missing them is treated as absent rather than partly
/// quoted, so no field here is ever inferred from a different field.
/// The shas name the committed diff range. Whether the evidence was read from
/// the head commit is a separate fact the receipt's limitations record, and
/// it is carried as `worktree_limitation` (#19107).
fn producer_subject_from_pr_guidance(value: &Value) -> Option<GateProducerSubject> {
    let receipt = value.get("run_receipt")?;
    let base_sha = receipt.get("base_sha").and_then(Value::as_str)?;
    let head_sha = receipt.get("head_sha").and_then(Value::as_str)?;
    if base_sha.is_empty() || head_sha.is_empty() {
        return None;
    }
    Some(GateProducerSubject {
        root_identity: receipt
            .get("root_identity")
            .and_then(Value::as_str)
            .map(str::to_string),
        base_sha: base_sha.to_string(),
        head_sha: head_sha.to_string(),
        reusable_cache_identity: receipt
            .get("reusable_cache_identity")
            .and_then(Value::as_str)
            .map(str::to_string),
        worktree_limitation: crate::output::review_comments_receipt::HeadUnbound::of_receipt(
            receipt,
        ),
    })
}

fn read_labels(
    input: &GateEvaluateInput,
    warnings: &mut Vec<String>,
    consumed: &mut input::ConsumedInputHashes,
) -> Result<Vec<String>, String> {
    Ok(input::read_labels_impl(input, warnings, consumed))
}

fn warn_for_optional_json(
    root: &Path,
    path: Option<&PathBuf>,
    name: &str,
    warnings: &mut Vec<String>,
) {
    input::warn_for_optional_json_impl(root, path, name, warnings);
}

fn read_gap_ledger(
    input: &GateEvaluateInput,
    config_errors: &mut Vec<String>,
    consumed: &mut input::ConsumedInputHashes,
    coverage: &mut Option<Value>,
    refusal: &mut Vec<String>,
    owner_opt_outs: &mut Option<Value>,
) -> Option<Vec<GapRecord>> {
    input::read_gap_ledger_impl(
        input,
        config_errors,
        consumed,
        coverage,
        refusal,
        owner_opt_outs,
    )
}

fn read_recommendation_calibration(
    input: &GateEvaluateInput,
    warnings: &mut Vec<String>,
    consumed: &mut input::ConsumedInputHashes,
) -> CalibrationIndex {
    input::read_recommendation_calibration_impl(input, warnings, consumed)
}

fn read_mutation_calibration(
    input: &GateEvaluateInput,
    warnings: &mut Vec<String>,
    consumed: &mut input::ConsumedInputHashes,
) -> CalibrationIndex {
    input::read_mutation_calibration_impl(input, warnings, consumed)
}

fn read_baseline(
    input: &GateEvaluateInput,
    warnings: &mut Vec<String>,
    config_errors: &mut Vec<String>,
    consumed: &mut input::ConsumedInputHashes,
) -> BaselineIndex {
    input::read_baseline_impl(input, warnings, config_errors, consumed)
}

/// Counts `suppressed[]` cards the review renderer dropped past its cap (#21622).
fn count_summary_cap_suppressed(pr_guidance: &Value) -> u64 {
    let count = pr_guidance
        .get("suppressed")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("reason").and_then(Value::as_str) == Some("summary_cap"))
        .count();
    u64::try_from(count).unwrap_or(u64::MAX)
}

/// When the producer did not record `cap_omitted_seams` but the guidance
/// document lists cap-suppressed cards, disclose the count on the scope the
/// gate reports and warns from (#21622). Never overrides an existing
/// `cap_omitted_seams` key, so scope and `suppressed[]` cannot double-count.
fn disclose_cap_omitted_seams_from_guidance_suppressed(
    analysis_scope: &mut Option<Value>,
    pr_guidance: &Value,
) {
    let count = count_summary_cap_suppressed(pr_guidance);
    if count == 0 {
        return;
    }
    match analysis_scope {
        Some(scope) if scope.get("cap_omitted_seams").is_some() => {}
        Some(scope) => {
            if let Some(object) = scope.as_object_mut() {
                object.insert("cap_omitted_seams".to_string(), Value::Number(count.into()));
                if !object.contains_key("cap_omitted_seams_may_include_changed_lines") {
                    object.insert(
                        "cap_omitted_seams_may_include_changed_lines".to_string(),
                        Value::Bool(true),
                    );
                }
            }
        }
        None => {
            let mut object = serde_json::Map::new();
            object.insert("cap_omitted_seams".to_string(), Value::Number(count.into()));
            object.insert(
                "cap_omitted_seams_may_include_changed_lines".to_string(),
                Value::Bool(true),
            );
            *analysis_scope = Some(Value::Object(object));
        }
    }
}

fn candidates_from_pr_guidance(value: &Value) -> Vec<GateCandidate> {
    let mut candidates = Vec::new();
    for source in ["comments", "summary_only"] {
        for item in value
            .get(source)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            candidates.push(candidate_from_guidance_item(source, item, false));
        }
    }
    for item in value
        .get("suppressed")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        candidates.push(candidate_from_guidance_item("suppressed", item, true));
    }
    candidates
}

/// The `analysis_scope` members that say what a review left unjudged.
const REVIEW_LIMIT_KEYS: [&str; 4] = [
    "cap_omitted_seams",
    "cap_omitted_seams_may_include_changed_lines",
    "static_limited_omitted_seams",
    "budget_stopped_seams",
];

/// The PR-guidance findings the gate judges from the guidance although a gap
/// ledger was supplied in the same run.
struct GuidanceOutsideLedger {
    /// Findings the ledger holds no record for (#21215).
    unrecorded: Vec<GateCandidate>,
    /// Findings whose only ledger records are ones the gate does not judge
    /// (#21652), for example `repo_scoped_not_pr_local`.
    declined: Vec<GateCandidate>,
    /// Why the first declined finding's ledger record is not judged.
    declined_reason: Option<String>,
    /// Positions, in the ledger candidates, of the records naming a declined
    /// finding. None of them is one the ledger decides.
    declined_records: Vec<usize>,
}

/// Whether the ledger decides this record's gap itself: the gate judges the
/// record (`candidate_is_policy_eligible`), or the record is suppressed or
/// configured off, which is a decision that must stay visible and cannot
/// block (RIPR-SPEC-0014).
fn ledger_decides(record: &GateCandidate) -> bool {
    record.suppressed || record.configured_off || candidate_is_policy_eligible(record)
}

/// Why the gate does not judge a ledger record that `ledger_decides` rejects.
fn ledger_record_unjudged_reason(record: &GateCandidate) -> String {
    if !record.gap_ledger_gate_candidate {
        format!(
            "the record is not gate-candidate eligible (`{}`)",
            record
                .gap_ledger_gate_reason
                .as_deref()
                .unwrap_or("not_gate_candidate")
        )
    } else if !record.gap_ledger_safe_gate_predicate {
        "the record does not satisfy the safe gate predicate".to_string()
    } else {
        "the record lacks a complete repair route".to_string()
    }
}

/// Whether a guidance candidate and a ledger candidate name one gap: by seam,
/// by canonical gap identity or by gap id.
fn names_same_gap(finding: &GateCandidate, record: &GateCandidate) -> bool {
    let same = |a: &Option<String>, b: &Option<String>| a.is_some() && a == b;
    same(&finding.seam_id, &record.seam_id)
        || same(&finding.canonical_gap_id, &record.canonical_gap_id)
        || same(&finding.gap_id, &record.gap_id)
}

/// Splits the PR-guidance findings the ledger does not decide from the ones
/// it does. A finding is decided by the ledger when a record naming it is one
/// the ledger decides (`ledger_decides`). A finding with no record (#21215),
/// or with only records the gate does not judge (#21652), is returned as a
/// guidance candidate, so the gate judges it as it does without a ledger: a
/// supplied ledger never leaves a guidance finding less judged.
fn guidance_candidates_outside_ledger(
    pr_guidance: &Value,
    ledger_candidates: &[GateCandidate],
) -> GuidanceOutsideLedger {
    let mut outside = GuidanceOutsideLedger {
        unrecorded: Vec::new(),
        declined: Vec::new(),
        declined_reason: None,
        declined_records: Vec::new(),
    };
    let sources = [
        ("comments", false),
        ("summary_only", false),
        ("suppressed", true),
    ];
    let items_of = |source: &str| {
        pr_guidance
            .get(source)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let finding_seams: BTreeSet<String> = sources
        .iter()
        .flat_map(|(source, suppressed)| {
            items_of(source)
                .filter_map(|item| candidate_from_guidance_item(source, item, *suppressed).seam_id)
        })
        .collect();
    let record_seams: BTreeSet<&str> = ledger_candidates
        .iter()
        .filter_map(|record| record.seam_id.as_deref())
        .collect();
    // #22086: one function can hold the same comparison twice, and then two
    // seams share one canonical gap. A record for the other of the two does
    // not name this finding. Two seam ids alone do not show that, because an
    // edit moves a seam: either the ledger has a record for this finding's own
    // seam, or the record's seam is another finding here.
    let names_the_other_seam = |finding: &GateCandidate, record: &GateCandidate| {
        let (Some(own), Some(other)) = (&finding.seam_id, &record.seam_id) else {
            return false;
        };
        own != other && (record_seams.contains(own.as_str()) || finding_seams.contains(other))
    };
    for (source, suppressed) in sources {
        for item in items_of(source) {
            let candidate = candidate_from_guidance_item(source, item, suppressed);
            // Match on the item's own gap id even where the candidate
            // withholds it.
            let item_gap_id = string_field(item.get("gap_id"));
            let records: Vec<(usize, &GateCandidate)> = ledger_candidates
                .iter()
                .enumerate()
                .filter(|(_, record)| {
                    !names_the_other_seam(&candidate, record)
                        && (names_same_gap(&candidate, record)
                            || (item_gap_id.is_some() && item_gap_id == record.gap_id))
                })
                .collect();
            let Some((_, first)) = records.first() else {
                outside.unrecorded.push(candidate);
                continue;
            };
            if records.iter().any(|(_, record)| ledger_decides(record)) {
                continue;
            }
            // A suppressed row that names its gap only by gap id is the
            // ledger's own record restated, for example the
            // `not_pr_comment_eligible` row `ripr review-comments
            // --gap-ledger` writes for a record it declines. It cannot block
            // and carries no seam or canonical identity, so judging it in
            // the record's place would trade an identified decision for an
            // anonymous one that a baseline diff reads as a resolved gap.
            // The ledger keeps its record.
            if suppressed && candidate.seam_id.is_none() && candidate.canonical_gap_id.is_none() {
                continue;
            }
            if outside.declined_reason.is_none() {
                outside.declined_reason = Some(ledger_record_unjudged_reason(first));
            }
            outside
                .declined_records
                .extend(records.iter().map(|(index, _)| *index));
            outside.declined.push(candidate);
        }
    }
    outside
}

/// The gate warning for guidance findings judged from the guidance beside a
/// gap ledger (#21215, #21652): the counts, the first location of each kind,
/// and what was done with them.
fn unrecorded_guidance_warning(outside: &GuidanceOutsideLedger) -> Option<String> {
    let place = |candidates: &[GateCandidate]| {
        let first = candidates.first()?;
        Some(match (&first.placement.path, first.placement.line) {
            (Some(path), Some(line)) => format!(" (first: {path}:{line})"),
            (Some(path), None) => format!(" (first: {path})"),
            _ => String::new(),
        })
    };
    let mut parts = Vec::new();
    if let Some(place) = place(&outside.unrecorded) {
        parts.push(format!(
            "{} finding(s){place} that the gap ledger has no record for",
            outside.unrecorded.len()
        ));
    }
    if let Some(place) = place(&outside.declined) {
        let reason = outside
            .declined_reason
            .as_deref()
            .map(|reason| format!(": {reason}"))
            .unwrap_or_default();
        parts.push(format!(
            "{} finding(s){place} whose gap ledger record the gate does not judge{reason}",
            outside.declined.len()
        ));
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!(
        "pr_guidance holds {}; the gate judged them from the guidance, as it does without \
         `--gap-ledger`, so this result is not the ledger's alone; run `ripr gate evaluate` \
         without `--gap-ledger` to judge every guidance finding that way",
        parts.join(" and ")
    ))
}

/// What the policy files say about the decisions beyond the decisions
/// themselves (#21201): an acknowledgement past its `review_after` date, a
/// ledger row that names a blocking gap but was not applied to it, and an
/// expired suppression when something blocks. None changes a decision.
fn policy_entry_warnings(
    decisions: &[GateDecision],
    ledger: Option<&structured_acknowledgements::StructuredAcknowledgementLedger>,
    pr_guidance: &Value,
    gate_root: &str,
    today: &str,
) -> Vec<String> {
    let mut warnings = BTreeSet::new();
    for decision in decisions {
        if let (Some(id), Some(date)) = (
            decision.policy.acknowledgement_id.as_deref(),
            decision.policy.acknowledgement_review_after.as_deref(),
        ) && date <= today
        {
            warnings.insert(format!(
                "acknowledgement `{id}` was due for review on {date} and still applies; review it, then move `review_after` or remove the row"
            ));
        }
        if decision.decision == "blocking"
            && let Some(ledger) = ledger
            && let Some(canonical) = decision.canonical_gap_id.as_deref()
        {
            warnings.extend(ledger.rows_not_applied(
                canonical,
                decision.seam_id.as_deref(),
                decision.repair_route.changed_behavior.as_deref(),
                gate_root,
            ));
        }
    }
    if decisions
        .iter()
        .any(|decision| decision.decision == "blocking")
    {
        warnings.extend(
            pr_guidance
                .get("warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|warning| warning.get("message").and_then(Value::as_str))
                .filter(|message| message.starts_with("expired exposure_gap suppression "))
                .map(str::to_string),
        );
    }
    warnings.into_iter().collect()
}

fn candidates_from_gap_ledger(records: &[GapRecord]) -> Vec<GateCandidate> {
    records.iter().map(candidate_from_gap_record).collect()
}

/// Whether the producer named a changed test that reaches this card's owner
/// (#13893). Only this per-card evidence keeps a candidate advisory: the
/// PR-wide `summary.unchanged_tests` flag says some test changed somewhere,
/// not that the change touches this gap, and a card without the field (an
/// older producer) gets no waiver.
fn guidance_item_has_changed_reaching_test(item: &Value) -> bool {
    item.get("changed_reaching_tests")
        .and_then(Value::as_array)
        .is_some_and(|tests| {
            tests
                .iter()
                .any(|test| test.as_str().is_some_and(|name| !name.trim().is_empty()))
        })
}

fn candidate_from_guidance_item(source: &str, item: &Value, suppressed: bool) -> GateCandidate {
    let nearby_test_changed = guidance_item_has_changed_reaching_test(item);
    let route_facts = normalize_route_source(GateRouteSource::ReviewCard(item));
    let withheld_gap_id = (suppressed
        && item["reason"] == super::review_comments::UNAVAILABLE_TYPESCRIPT_PACKAGE_ROOT)
        .then(|| string_field(item.get("gap_id")))
        .flatten();
    let source_id = item
        .get("id")
        .and_then(Value::as_str)
        .or_else(|| item.get("dedupe_key").and_then(Value::as_str))
        .or_else(|| item.get("seam_id").and_then(Value::as_str))
        .or(withheld_gap_id.as_deref())
        .unwrap_or("unknown")
        .to_string();
    let placement = GatePlacement {
        path: string_field(item.pointer("/placement/path"))
            .or_else(|| string_field(item.pointer("/seam/file")))
            // Flat suppressed entries (withheld changed gaps #13892, summary-cap
            // and nearby-test entries) carry a flat file/line.
            .or_else(|| string_field(item.get("file"))),
        line: item
            .pointer("/placement/line")
            .and_then(Value::as_u64)
            .or_else(|| item.pointer("/seam/line").and_then(Value::as_u64))
            .or_else(|| item.get("line").and_then(Value::as_u64)),
    };
    let recommended_file = item
        .pointer("/suggested_test/recommended_file")
        .and_then(Value::as_str);
    let near_test = item
        .pointer("/suggested_test/near_test")
        .and_then(Value::as_str);
    let recommended_test = match (recommended_file, near_test) {
        (Some(file), Some(test)) => Some(format!("{file}::{test}")),
        (Some(file), None) => Some(file.to_string()),
        (None, Some(test)) => Some(test.to_string()),
        (None, None) => None,
    };
    let suppression_reason = item
        .get("reason")
        .and_then(Value::as_str)
        .or_else(|| item.get("suppression_reason").and_then(Value::as_str))
        .map(ToOwned::to_owned);
    // #21201: a policy-suppressed item names its policy file and entry, and
    // keeps its class.
    let policy_suppression = (suppressed
        && suppression_reason.as_deref()
            == Some(super::review_comments::SUPPRESSED_BY_POLICY_REASON))
    .then_some(item);
    let suppression_detail = policy_suppression.and_then(|item| string_field(item.get("message")));
    let summary_reason = string_field(item.get("summary_reason"));
    let why_not_actionable = (route_facts.gap_state.as_deref() == Some("static_limitation"))
        .then(|| string_field(item.get("why_not_actionable")))
        .flatten();
    GateCandidate {
        source: source.to_string(),
        source_id,
        gap_id: withheld_gap_id,
        gap_kind: None,
        canonical_gap_id: route_facts.canonical_gap_id.clone(),
        check_gap_id: check_gap_id_from_card(item),
        seam_id: route_facts.seam_id.clone(),
        gap_state: route_facts.gap_state.clone(),
        static_class: route_facts
            .classification
            .clone()
            .or_else(|| policy_suppression.and_then(|item| string_field(item.get("class")))),
        severity: string_field(item.get("severity")),
        placement,
        missing_discriminator: route_facts.missing_discriminator.clone(),
        route_facts,
        assertion_shape: string_field(item.pointer("/suggested_test/assertion_shape")),
        candidate_values: item
            .pointer("/suggested_test/candidate_values")
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        recommended_test,
        repair_route: None,
        verification_commands: Vec::new(),
        nearby_test_changed,
        suppressed,
        configured_off: suppression_reason.as_deref()
            == Some(crate::app::agent_brief::SEVERITY_OFF_CHANGED_GAP_REASON),
        suppression_reason,
        suppression_detail,
        summary_reason,
        why_not_actionable,
        gap_ledger_gate_candidate: false,
        gap_ledger_gate_reason: None,
        gap_ledger_safe_gate_predicate: false,
    }
}

/// A review card carries the seam it was built from, which is what the id
/// `ripr check` prints is minted from.
fn check_gap_id_from_card(item: &Value) -> Option<String> {
    crate::analysis::canonical_gap::check_gap_id_for_seam(
        item.pointer("/seam/file")?.as_str()?,
        item.get("owner")?.as_str()?,
        item.get("kind")?.as_str()?,
        item.pointer("/seam/expression")?.as_str()?,
    )
}

fn candidate_from_gap_record(record: &GapRecord) -> GateCandidate {
    let route_facts = normalize_route_source(GateRouteSource::GapRecord(record));
    let gap_id = non_empty_string(&record.gap_id);
    let canonical_gap_id = non_empty_string(&record.canonical_gap_id);
    let source_id = gap_id
        .clone()
        .or_else(|| canonical_gap_id.clone())
        .unwrap_or_else(|| "unknown".to_string());
    let projection = record.projection_eligibility.get("gate_candidate");
    // Shared eligibility authority (#3281): a non-candidate-current record
    // is never a gate candidate even if a stale ledger map says eligible.
    let gate_candidate =
        crate::output::gap_decision_ledger::projection_eligible(record, "gate_candidate");
    let gate_reason = projection
        .and_then(|projection| non_empty_string(&projection.reason))
        .or_else(|| Some("not_gate_candidate".to_string()));
    let repair_route = record.repair_route.clone();
    let assertion_shape = repair_route
        .as_ref()
        .and_then(|route| route.assertion_shape.clone());
    let recommended_test = repair_route
        .as_ref()
        .and_then(|route| route.related_test.clone())
        .or_else(|| {
            repair_route
                .as_ref()
                .and_then(|route| route.target_file.clone())
        });
    let placement = GatePlacement {
        path: record
            .anchor
            .as_ref()
            .and_then(|anchor| anchor.file.clone()),
        line: record.anchor.as_ref().and_then(|anchor| anchor.line),
    };
    GateCandidate {
        source: "gap_decision_ledger".to_string(),
        source_id,
        gap_id,
        gap_kind: non_empty_string(&record.kind),
        canonical_gap_id: route_facts.canonical_gap_id.clone(),
        check_gap_id: None,
        seam_id: route_facts.seam_id.clone(),
        gap_state: route_facts.gap_state.clone(),
        static_class: route_facts.classification.clone(),
        severity: Some("warning".to_string()),
        placement,
        missing_discriminator: route_facts.missing_discriminator.clone(),
        route_facts,
        assertion_shape,
        candidate_values: Vec::new(),
        recommended_test,
        repair_route,
        verification_commands: record.verification_commands.clone(),
        nearby_test_changed: false,
        suppressed: record.policy_state == "suppressed"
            || record
                .safe_gate_predicate
                .as_ref()
                .is_some_and(|predicate| predicate.suppressed),
        // `not_policy_targeted` also describes already-observed/no-action
        // records. The ledger has no explicit configured-off fact to carry.
        configured_off: false,
        suppression_reason: (record.policy_state == "suppressed").then(|| "suppressed".to_string()),
        suppression_detail: None,
        summary_reason: None,
        why_not_actionable: None,
        gap_ledger_gate_candidate: gate_candidate,
        gap_ledger_gate_reason: gate_reason,
        gap_ledger_safe_gate_predicate: gap_decision_ledger::safe_gate_predicate_satisfied(record),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "policy:1966: gate decision threads policy, baseline, causal, and acknowledgement state for one candidate"
)]
fn gate_decision(
    candidate: &GateCandidate,
    policy: &GatePolicy,
    _labels: &[String],
    legacy_acknowledgement_label: Option<&str>,
    structured_acknowledgements: Option<
        &structured_acknowledgements::StructuredAcknowledgementLedger,
    >,
    structured_loaded: bool,
    acknowledgement_match_counters: &mut structured_acknowledgements::MatchCounters,
    today: &str,
    gate_root: &str,
    recommendation_calibration: &CalibrationIndex,
    mutation_calibration: &CalibrationIndex,
    baseline_match: &BaselineMatch,
    causal_inputs: (
        Option<&CausalDeltaAuthority>,
        Option<&crate::app::causal_projection::CausalDeltaArtifact>,
    ),
) -> GateDecision {
    let (causal_delta, causal_projection) = causal_inputs;
    let recommendation_calibration =
        calibration_for_candidate(candidate, recommendation_calibration);
    let mutation_calibration = calibration_for_candidate(candidate, mutation_calibration);
    let eligible = candidate_is_policy_eligible(candidate);
    let baseline_identity = baseline_identity(candidate);
    let is_baseline_new = baseline_match.is_new();
    // DISCLOSE-FIRST (issue #1934, RIPR-SPEC-0014 § Baseline Comparison): a
    // fallback-only match still suppresses blocking during the legacy
    // compatibility window, but it can no longer stay silent — the decision
    // carries `baseline_match_kind` and the report emits a warning (see
    // build_gate_decision_report). Flipping fallback-only matches to
    // `is_baseline_new = true` is the deferred deprecation question.
    let baseline_match_kind = (*baseline_match == BaselineMatch::LegacyFallback)
        .then(|| BASELINE_MATCH_KIND_LEGACY_PATH_LINE_CLASS.to_string());
    let causal_attribution = causal_delta
        .map(|authority| authority.attribution_for(candidate.canonical_gap_id.as_deref()));
    let causal_allows_blocking = causal_attribution
        .map(CausalDeltaAuthority::allows_blocking)
        .unwrap_or(true);
    let would_block = candidate_would_block(
        candidate,
        policy.mode,
        eligible,
        is_baseline_new,
        &recommendation_calibration,
        &mutation_calibration,
        causal_allows_blocking,
    );
    let acknowledgement_resolution = if would_block {
        structured_acknowledgements::resolve_candidate_acknowledgement(
            structured_acknowledgements,
            acknowledgement_match_counters,
            today,
            gate_root,
            candidate.canonical_gap_id.as_deref(),
            candidate.seam_id.as_deref(),
            candidate.route_facts.changed_behavior.as_deref(),
            legacy_acknowledgement_label,
            structured_loaded,
        )
    } else {
        structured_acknowledgements::CandidateAcknowledgement::None
    };
    let (
        acknowledgement_label,
        acknowledgement_id,
        acknowledgement_match_kind,
        acknowledgement_actor,
        acknowledgement_reason,
        acknowledgement_expires_at,
        acknowledgement_review_after,
        acknowledgement_global_scope,
        acknowledgement_limitation,
    ) = match &acknowledgement_resolution {
        structured_acknowledgements::CandidateAcknowledgement::Applied(applied) => (
            legacy_acknowledgement_label.map(str::to_string),
            Some(applied.acknowledgement_id.clone()),
            Some(applied.match_kind.clone()),
            Some(applied.actor.clone()),
            Some(applied.reason.clone()),
            applied.expires_at.clone(),
            applied.review_after.clone(),
            Some(applied.global_scope),
            None,
        ),
        structured_acknowledgements::CandidateAcknowledgement::LegacyGlobal { label } => (
            Some(label.clone()),
            None,
            Some(structured_acknowledgements::MATCH_KIND_LEGACY_LABEL.to_string()),
            None,
            None,
            None,
            None,
            Some(true),
            None,
        ),
        structured_acknowledgements::CandidateAcknowledgement::Limitation { kind, detail } => (
            legacy_acknowledgement_label.map(str::to_string),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(format!("{kind}: {detail}")),
        ),
        structured_acknowledgements::CandidateAcknowledgement::None => (
            legacy_acknowledgement_label.map(str::to_string),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ),
    };
    let acknowledged = matches!(
        acknowledgement_resolution,
        structured_acknowledgements::CandidateAcknowledgement::Applied(_)
            | structured_acknowledgements::CandidateAcknowledgement::LegacyGlobal { .. }
    );
    let route_limited = candidate_is_policy_eligible_without_route(candidate)
        && !gate_repair_route_is_complete(candidate);
    let decision = if candidate.suppressed || candidate.configured_off {
        "suppressed"
    } else if !eligible
        && (candidate.static_class.is_none() || candidate.source == "gap_decision_ledger")
        && !route_limited
    {
        "not_applicable"
    } else if would_block && acknowledged {
        "acknowledged"
    } else if would_block {
        "blocking"
    } else {
        "advisory"
    }
    .to_string();
    let gate_reason = gate_reason(
        candidate,
        GateReasonContext {
            mode: policy.mode,
            decision: &decision,
            eligible,
            baseline_match,
            recommendation_calibration: &recommendation_calibration,
            mutation_calibration: &mutation_calibration,
            acknowledgement_label: acknowledgement_label.as_deref(),
            acknowledgement_id: acknowledgement_id.as_deref(),
            acknowledgement_global_scope,
            acknowledgement_limitation: acknowledgement_limitation.as_deref(),
        },
        // #2640: the configured labels travel alongside the matched one so a
        // blocking reason can name the label that would have acknowledged it.
        &policy.acknowledgement_labels,
    );
    let repair_route = build_gate_repair_route(candidate);
    let changed_line_anchored = !candidate_lacks_changed_line_placement(candidate);
    GateDecision {
        id: format!("ripr-gate-{}", stable_identity(candidate)),
        source: if candidate.source == "summary_only" {
            "pr_guidance_summary".to_string()
        } else if candidate.source == "gap_decision_ledger" {
            "gap_decision_ledger".to_string()
        } else {
            "pr_guidance".to_string()
        },
        decision,
        gate_reason,
        gap_id: candidate.gap_id.clone(),
        gap_kind: candidate.gap_kind.clone(),
        canonical_gap_id: candidate.canonical_gap_id.clone(),
        check_gap_id: candidate.check_gap_id.clone(),
        seam_id: candidate.seam_id.clone(),
        gap_state: candidate.gap_state.clone(),
        source_id: candidate.source_id.clone(),
        static_class: candidate.static_class.clone(),
        severity: candidate.severity.clone(),
        placement: candidate.placement.clone(),
        policy: GateDecisionPolicy {
            mode: policy.mode,
            threshold: policy.threshold.clone(),
            acknowledgement_label,
            baseline_identity,
            acknowledgement_id,
            acknowledgement_match_kind,
            acknowledgement_actor,
            acknowledgement_reason,
            acknowledgement_expires_at,
            acknowledgement_review_after,
            acknowledgement_global_scope,
            acknowledgement_limitation,
        },
        evidence: GateEvidence {
            missing_discriminator: candidate.missing_discriminator.clone(),
            assertion_shape: candidate.assertion_shape.clone(),
            candidate_values: candidate.candidate_values.clone(),
            recommended_test: candidate.recommended_test.clone(),
            repair_route: candidate.repair_route.clone(),
            verification_commands: candidate.verification_commands.clone(),
            nearby_test_changed: candidate.nearby_test_changed,
            suppressed: candidate.suppressed,
            configured_off: candidate.configured_off,
            recommendation_calibration,
            mutation_calibration,
        },
        repair_route,
        changed_line_anchored,
        is_baseline_new,
        baseline_match_kind,
        moved_from_gap_id: baseline_match.moved_from_gap_id().map(str::to_string),
        delta_attribution: causal_attribution,
        causal_delta: causal_projection
            .and_then(|projection| projection.delta_for(candidate.canonical_gap_id.as_deref()))
            .cloned(),
    }
}

fn calibration_for_candidate(
    candidate: &GateCandidate,
    calibration: &CalibrationIndex,
) -> CalibrationEvidence {
    candidate
        .seam_id
        .as_ref()
        .and_then(|seam_id| calibration.by_seam_id.get(seam_id))
        .or_else(|| calibration.by_source_id.get(&candidate.source_id))
        .cloned()
        .unwrap_or_else(|| CalibrationEvidence {
            available: false,
            outcome: None,
            confidence_effect: "not_used".to_string(),
        })
}

fn candidate_is_policy_eligible(candidate: &GateCandidate) -> bool {
    candidate_is_policy_eligible_without_route(candidate)
        && gate_repair_route_is_complete(candidate)
}

fn candidate_is_policy_eligible_without_route(candidate: &GateCandidate) -> bool {
    if candidate.source == "gap_decision_ledger" {
        return !candidate.suppressed
            && !candidate.configured_off
            && candidate.gap_ledger_gate_candidate
            && candidate.gap_ledger_safe_gate_predicate
            && candidate.repair_route.is_some()
            && !candidate.verification_commands.is_empty()
            && candidate.placement.path.is_some()
            && candidate.placement.line.is_some();
    }
    // A `summary_only` item demoted solely because the inline display cap was
    // reached (`summary_reason=inline_comment_cap_reached`) retains a valid
    // changed-line placement and concrete guidance — it is block-eligible just
    // as it would be if it had landed in the `comments` array.  Items demoted
    // for `no_safe_changed_line_placement` or
    // `navigation_only_cross_language_target` lack a safe placement anchor and
    // remain advisory-only.
    let demoted_by_cap = candidate.source == "summary_only"
        && candidate.summary_reason.as_deref() == Some("inline_comment_cap_reached");
    let placement_excluded = candidate.source == "summary_only" && !demoted_by_cap;
    !candidate.suppressed
        && !candidate.configured_off
        && candidate_class_is_policy_eligible(candidate.static_class.as_deref())
        && has_concrete_guidance(candidate)
        && !candidate.nearby_test_changed
        && candidate.placement.path.is_some()
        && candidate.placement.line.is_some()
        && !placement_excluded
}

/// A PR-guidance summary item the review producer demoted because it found
/// no safe changed-line placement (RIPR-SPEC-0012). The seam is not anchored
/// to this PR's changed lines, so it stays advisory and is never presented
/// as changed code.
fn candidate_lacks_changed_line_placement(candidate: &GateCandidate) -> bool {
    candidate.source == "summary_only"
        && candidate.summary_reason.as_deref() == Some(SUMMARY_REASON_NO_SAFE_PLACEMENT)
}

fn candidate_class_is_policy_eligible(class: Option<&str>) -> bool {
    matches!(
        class,
        Some("weakly_gripped" | "ungripped" | "reachable_unrevealed" | "weakly_exposed")
    )
}

fn has_concrete_guidance(candidate: &GateCandidate) -> bool {
    candidate.missing_discriminator.is_some()
        || candidate.assertion_shape.is_some()
        || !candidate.candidate_values.is_empty()
        || candidate.recommended_test.is_some()
}

/// The identity a decision reports: the canonical domain identity when there is
/// one, then the legacy selectors.
fn baseline_identity(candidate: &GateCandidate) -> Option<String> {
    candidate
        .canonical_gap_id
        .clone()
        .or_else(|| candidate.gap_id.clone())
        .or_else(|| candidate.seam_id.clone())
        .or_else(|| (!candidate.source_id.is_empty()).then(|| candidate.source_id.clone()))
        .or_else(|| baseline_fallback_identity(candidate))
}

/// The legacy `path:line:static_class` baseline selector — the least stable
/// identity. A distinct gap that shares the anchor, or a stale entry left
/// behind by a source edit, collides with it. A baseline match on this
/// selector alone is a legacy compatibility event that must be disclosed
/// (issue #1934, RIPR-SPEC-0014 § Baseline Comparison).
fn baseline_fallback_identity(candidate: &GateCandidate) -> Option<String> {
    fallback_identity_for(
        candidate.placement.path.as_deref(),
        candidate.placement.line,
        candidate.static_class.as_deref(),
    )
}

fn fallback_identity_for(
    path: Option<&str>,
    line: Option<u64>,
    static_class: Option<&str>,
) -> Option<String> {
    match (path, line) {
        // Normalize through the baseline stored-string owner
        // (`baseline::normalize_fallback_path`): a candidate reported as
        // `./src/x.rs` or `src\x.rs` must still match the legacy entry. A
        // missing static class renders as `unknown` (gate-only behavior).
        (Some(path), Some(line)) => Some(format!(
            "{}:{line}:{}",
            crate::output::baseline::normalize_fallback_path(path),
            static_class.unwrap_or("unknown")
        )),
        _ => None,
    }
}

fn stable_identity(candidate: &GateCandidate) -> String {
    baseline_identity(candidate)
        .unwrap_or_else(|| candidate.source_id.clone())
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .collect()
}

fn acknowledgement_label(policy: &GatePolicy, labels: &[String]) -> Option<String> {
    policy
        .acknowledgement_labels
        .iter()
        .find(|label| labels.iter().any(|present| present == *label))
        .cloned()
}

fn candidate_would_block(
    candidate: &GateCandidate,
    mode: GateMode,
    eligible: bool,
    is_baseline_new: bool,
    recommendation_calibration: &CalibrationEvidence,
    mutation_calibration: &CalibrationEvidence,
    causal_allows_blocking: bool,
) -> bool {
    if !eligible || !causal_allows_blocking {
        return false;
    }
    match mode {
        GateMode::VisibleOnly => false,
        GateMode::Acknowledgeable => true,
        GateMode::BaselineCheck => is_baseline_new,
        GateMode::CalibratedGate => {
            is_baseline_new
                && (recommendation_calibration.confidence_effect == "supports_static_gap"
                    || mutation_calibration.confidence_effect == "supports_static_gap")
                && candidate.severity.as_deref() == Some("warning")
        }
    }
}

/// Append the `(expected: \`label\`, ...)` suffix to a blocking reason when
/// acknowledgement labels are configured. Shared by the gap-decision-ledger arm
/// and the catch-all arm so the hint is reachable for every blocking source.
fn append_expected_label(base: &str, labels: &[String]) -> String {
    if labels.is_empty() {
        return base.to_string();
    }
    let expected = labels
        .iter()
        .map(|label| format!("`{label}`"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{base} without a matching acknowledgement label (expected: {expected})")
}

fn gate_reason(
    candidate: &GateCandidate,
    context: GateReasonContext<'_>,
    configured_acknowledgement_labels: &[String],
) -> String {
    if candidate.suppression_reason.as_deref() == Some("static_limitation") {
        return "changed gap withheld from repair guidance as `static_limitation`; \
                preserved as advisory, not resolved"
            .to_string();
    }
    if candidate.configured_off {
        return "changed gap switched off by severity settings in ripr.toml; \
                kept visible as suppressed, not resolved"
            .to_string();
    }
    if candidate.suppressed
        && candidate.suppression_reason.as_deref()
            == Some(super::review_comments::UNAVAILABLE_TYPESCRIPT_PACKAGE_ROOT)
    {
        return super::review_comments::PACKAGE_ROOT_RECOVERY.to_string();
    }
    if let Some(detail) = candidate.suppression_detail.as_deref() {
        return detail.to_string();
    }
    if candidate.suppressed || candidate.configured_off {
        return format!(
            "configured-hidden or suppressed candidate preserved as `{}`",
            candidate
                .suppression_reason
                .as_deref()
                .unwrap_or("suppressed")
        );
    }
    if !context.eligible {
        if candidate_is_policy_eligible_without_route(candidate)
            && let Some(limitation) = build_gate_repair_route(candidate).limitation
        {
            return format!(
                "{}: missing {}",
                limitation.kind,
                limitation.missing_fields.join(", ")
            );
        }
        if candidate.source == "gap_decision_ledger" {
            // A closed gap needs no action whatever eligibility its projection claims.
            if candidate.gap_state.as_deref() == Some("already_observed") {
                return "gap decision ledger record is already observed; no action required"
                    .to_string();
            }
            if !candidate.gap_ledger_gate_candidate {
                return format!(
                    "gap decision ledger record is not gate-candidate eligible: {}",
                    candidate
                        .gap_ledger_gate_reason
                        .as_deref()
                        .unwrap_or("not_gate_candidate")
                );
            }
            if !candidate.gap_ledger_safe_gate_predicate {
                return "gap decision ledger record does not satisfy the safe gate predicate"
                    .to_string();
            }
            if candidate.repair_route.is_none() || candidate.verification_commands.is_empty() {
                return "gap decision ledger record is missing repair route or verification command"
                    .to_string();
            }
            if candidate.placement.path.is_none() || candidate.placement.line.is_none() {
                return "gap decision ledger record is missing a stable file and line anchor"
                    .to_string();
            }
        }
        if candidate_lacks_changed_line_placement(candidate) {
            return "seam is outside this PR's changed lines, so the summary-only recommendation remains visible and advisory".to_string();
        }
        if candidate.source == "summary_only" {
            return "summary-only recommendation remains visible and advisory".to_string();
        }
        // The producer already declared this card non-actionable and named
        // why (for example, no existing test reaches the changed owner).
        // That per-card reason outranks the PR-wide nearby-test flag, which
        // would otherwise claim a focused test changed near an owner no test
        // reaches (#4216 row 2). Eligibility is unchanged; only the stated
        // reason follows the producer.
        if let Some(why) = candidate.why_not_actionable.as_deref() {
            return format!("static limitation keeps this candidate advisory: {why}");
        }
        if candidate.nearby_test_changed {
            return "a test changed in this PR reaches this owner, so the candidate stays advisory"
                .to_string();
        }
        if !has_concrete_guidance(candidate) {
            return "candidate is missing concrete focused-test guidance".to_string();
        }
        return "candidate is outside the initial policy-eligible class or placement scope"
            .to_string();
    }
    match context.decision {
        "acknowledged" => {
            if let Some(id) = context.acknowledgement_id {
                format!("policy-eligible gap acknowledged by structured record `{id}`")
            } else {
                let label = context
                    .acknowledgement_label
                    .unwrap_or(DEFAULT_ACKNOWLEDGEMENT_LABEL);
                if context.acknowledgement_global_scope == Some(true) {
                    format!(
                        "policy-eligible gap acknowledged by {label} (global_scope=true legacy compatibility)"
                    )
                } else {
                    format!("policy-eligible gap acknowledged by {label}")
                }
            }
        }
        "blocking" if context.acknowledgement_limitation.is_some() => format!(
            "policy-eligible gap blocks under acknowledgeable mode ({})",
            context
                .acknowledgement_limitation
                .unwrap_or("acknowledgement_limitation")
        ),
        "blocking"
            if candidate.source == "gap_decision_ledger"
                && context.mode == GateMode::BaselineCheck
                && context.baseline_match.is_new() =>
        {
            format!(
                "new repairable {} gap blocks under baseline-check from gap decision ledger{}",
                candidate.gap_kind.as_deref().unwrap_or("Rust"),
                context.baseline_match.reason_suffix().unwrap_or_default()
            )
        }
        "blocking"
            if context.mode == GateMode::BaselineCheck && context.baseline_match.is_new() =>
        {
            format!(
                "new policy-eligible gap blocks under baseline-check{}",
                context.baseline_match.reason_suffix().unwrap_or_default()
            )
        }
        "blocking" if candidate.source == "gap_decision_ledger" => {
            let base = format!(
                "new repairable {} gap blocks from gap decision ledger",
                candidate.gap_kind.as_deref().unwrap_or("Rust")
            );
            append_expected_label(&base, configured_acknowledgement_labels)
        }
        "blocking" if context.mode == GateMode::CalibratedGate => {
            if context.mutation_calibration.confidence_effect == "supports_static_gap" {
                "new policy-eligible gap has supporting imported mutation calibration".to_string()
            } else {
                "new policy-eligible gap has supporting recommendation calibration".to_string()
            }
        }
        "blocking" => {
            let base = "policy-eligible gap blocks under acknowledgeable mode";
            append_expected_label(base, configured_acknowledgement_labels)
        }
        _ if context.mode == GateMode::VisibleOnly => {
            "visible-only mode records evidence without blocking".to_string()
        }
        _ if let Some(gap_id) = context.baseline_match.moved_from_gap_id() => {
            format!(
                "the explicit baseline lists this gap as {gap_id}, in the file its function moved from"
            )
        }
        _ if !context.baseline_match.is_new() => {
            "candidate identity is already present in the explicit baseline".to_string()
        }
        _ if context.recommendation_calibration.available
            && context.recommendation_calibration.confidence_effect == "keeps_advisory" =>
        {
            "recommendation calibration keeps this candidate advisory".to_string()
        }
        _ if context.mutation_calibration.available
            && context.mutation_calibration.confidence_effect == "keeps_advisory" =>
        {
            "imported mutation calibration keeps this candidate advisory".to_string()
        }
        // #21194: this mode blocks a new gap only on supporting calibration, so
        // say that none was found for it and which inputs carry it.
        _ if context.mode == GateMode::CalibratedGate
            && !context.recommendation_calibration.available
            && !context.mutation_calibration.available =>
        {
            "new gap stays advisory: calibrated-gate blocks a gap only when calibration \
             supports it, and no calibration result was supplied for this one; pass \
             `--recommendation-calibration PATH` or `--mutation-calibration PATH`, or use \
             `--mode baseline-check` to block every new gap"
                .to_string()
        }
        _ => "candidate remains advisory under current policy inputs".to_string(),
    }
}

fn summarize_decisions(decisions: &[GateDecision]) -> GateSummary {
    let mut summary = GateSummary {
        evaluated: decisions.len(),
        ..GateSummary::default()
    };
    for decision in decisions {
        match decision.decision.as_str() {
            "blocking" => summary.blocking += 1,
            "acknowledged" => summary.acknowledged += 1,
            "advisory" => summary.advisory += 1,
            "suppressed" => summary.suppressed += 1,
            "not_applicable" => summary.not_applicable += 1,
            _ => {}
        }
        if decision.decision == "advisory"
            && decision
                .evidence
                .recommendation_calibration
                .confidence_effect
                == "not_used"
            && candidate_class_is_policy_eligible(decision.static_class.as_deref())
        {
            summary.unknown_confidence += 1;
        }
    }
    summary
}

/// Compute the `new_unsuppressed` receipt field: a canonical count of
/// policy-eligible, unhandled decisions that a downstream thresholder can use
/// as a single stable number (`max_new_unsuppressed=0`).
///
/// Fail-closed: when `config_errors` is non-empty, analysis did not run and we
/// return `basis=None, count=0, reason=<first error>` rather than a zero that
/// looks like a clean pass.
fn compute_new_unsuppressed(
    decisions: &[GateDecision],
    config_errors: &[String],
    mode: GateMode,
    causal_delta: Option<&CausalDeltaAuthority>,
) -> NewUnsuppressed {
    // Fail-closed: analysis did not run.
    if let Some(first_error) = config_errors.first() {
        return NewUnsuppressed {
            basis: None,
            count: 0,
            reason: Some(format!("analysis did not run: {first_error}")),
        };
    }
    // Determine basis: baseline-aware modes that actually have a baseline use
    // "baseline"; everything else is "diff" (all surviving candidates are new).
    let use_baseline_basis = matches!(mode, GateMode::BaselineCheck | GateMode::CalibratedGate);
    let basis = if use_baseline_basis {
        "baseline"
    } else {
        "diff"
    };
    // Count: decisions d where:
    //   - candidate_class_is_policy_eligible(d.static_class) is true, AND
    //   - d.decision ∈ {"blocking", "advisory"} (suppressed/acknowledged/not_applicable excluded), AND
    //   - d.repair_route has no named limitation, AND
    //   - if basis=="baseline": d.is_baseline_new is true.
    let count = decisions
        .iter()
        .filter(|d| {
            candidate_class_is_policy_eligible(d.static_class.as_deref())
                && matches!(d.decision.as_str(), "blocking" | "advisory")
                && d.repair_route.limitation.is_none()
                && causal_delta
                    .map(|_| {
                        CausalDeltaAuthority::allows_blocking(
                            d.delta_attribution
                                .unwrap_or(DeltaAttribution::ComparisonUnknown),
                        )
                    })
                    .unwrap_or(true)
                && (!use_baseline_basis || d.is_baseline_new)
        })
        .count();
    NewUnsuppressed {
        basis: Some(basis.to_string()),
        count: count as u64,
        reason: causal_delta.map(CausalDeltaAuthority::disclosure),
    }
}

/// The gate warning for an analysis scope that discloses parser-declined
/// files (#9598): nesting budget, parse error or non-UTF-8 sent them to the
/// lexical fallback, which extracts no seams. `None` when the key is absent
/// or an empty list; a malformed value warns too, because coverage of the
/// changed files is then not established.
fn parser_declined_scope_warning(scope: &Value) -> Option<String> {
    let files = match scope.get("parser_declined_files")? {
        Value::Array(items) if items.is_empty() => return None,
        Value::Array(items) => items
            .iter()
            .map(|item| item.as_str().map(|file| format!("`{file}`")))
            .collect::<Option<Vec<_>>>(),
        _ => None,
    };
    Some(match files {
        Some(files) => format!(
            "analysis_scope lists parser_declined_files (not parsed: nesting budget, parse \
             error or non-UTF-8): {}; no seams were extracted from them, so the absence of \
             a gate candidate there is not evidence that their changes are tested; fix each \
             file so it parses, then rerun",
            files.join(", ")
        ),
        None => "analysis_scope has a malformed parser_declined_files, so which changed \
                 files were parsed is not established and the absence of a gate candidate \
                 is not evidence that the changes are tested; regenerate the gate input, \
                 then rerun"
            .to_string(),
    })
}

/// The gate warning for an analysis scope that discloses changed source files
/// absent from the working tree the analysis read (`absent_changed_files`,
/// #17231): sparse checkout, a local delete, a symlink or an unread patch side
/// prefix. Nothing was read from them, so zero candidates is not a clean
/// result. `None` when the key is absent or an empty list; a malformed value
/// warns too, by the `parser_declined_files` rule.
fn absent_changed_scope_warning(scope: &Value) -> Option<String> {
    let files = match scope.get("absent_changed_files")? {
        Value::Array(items) if items.is_empty() => return None,
        Value::Array(items) => items
            .iter()
            .map(|item| item.as_str().map(|file| format!("`{file}`")))
            .collect::<Option<Vec<_>>>(),
        _ => None,
    };
    Some(match files {
        Some(files) => format!(
            "analysis_scope lists absent_changed_files (changed, but missing from the working \
             tree the analysis read: sparse checkout, local delete or symlink): {}; nothing was \
             read from them, so the absence of a gate candidate there is not evidence that \
             their changes are tested; check out each file, then rerun",
            files.join(", ")
        ),
        None => "analysis_scope has a malformed absent_changed_files, so which changed files \
                 were read is not established and the absence of a gate candidate is not \
                 evidence that the changes are tested; regenerate the gate input, then rerun"
            .to_string(),
    })
}

/// The gate warning for an analysis scope that discloses changed files in a
/// language ripr does not read (`excluded_languages`, #6589, #21218). `None`
/// when the key is absent or an empty list; a malformed value warns too, by
/// the `parser_declined_files` rule.
fn excluded_language_scope_warning(scope: &Value) -> Option<String> {
    let languages = match scope.get("excluded_languages")? {
        Value::Array(rows) if rows.is_empty() => return None,
        Value::Array(rows) => rows
            .iter()
            .map(|row| {
                let language = row.get("language")?.as_str()?.trim();
                (!language.is_empty()).then(|| format!("`{language}`"))
            })
            .collect::<Option<Vec<_>>>(),
        _ => None,
    };
    Some(match languages {
        Some(languages) => format!(
            "analysis_scope lists excluded_languages: {}; ripr does not read these languages, \
             so nothing was judged in the changed files and the absence of a gate candidate \
             there is not evidence that their changes are tested; review them by hand",
            languages.join(", ")
        ),
        None => "analysis_scope has a malformed excluded_languages, so which changed files were \
                 left out is not established and the absence of a gate candidate is not evidence \
                 that the changes are tested; regenerate the gate input, then rerun"
            .to_string(),
    })
}

/// Whether `analysis_scope` statements whose meaning can change across ripr
/// builds may be taken at face value (#21666). Guidance without a
/// `run_receipt` is unchanged legacy input (fixtures and minimal tests).
fn producer_scope_statements_trusted(pr_guidance: &Value) -> bool {
    let Some(receipt) = pr_guidance.get("run_receipt") else {
        return true;
    };
    match receipt
        .get("analyzer_version")
        .and_then(Value::as_str)
        .filter(|version| !version.is_empty())
    {
        Some(producer) => producer == crate::build_identity::cache_identity(),
        None => false,
    }
}

/// Warn when saved guidance was written by another build or predates build
/// identity on the receipt (#21666).
fn pr_guidance_producer_build_warning(pr_guidance: &Value) -> Option<String> {
    let receipt = pr_guidance.get("run_receipt")?;
    let evaluator = crate::build_identity::cache_identity();
    match receipt
        .get("analyzer_version")
        .and_then(Value::as_str)
        .filter(|version| !version.is_empty())
    {
        None => Some(format!(
            "PR guidance run_receipt carries no analyzer_version (producing build identity); \
             this gate evaluates with `{evaluator}`, so analysis_scope statements that depend on \
             producer build semantics are not established; regenerate the guidance with the \
             same ripr build you use for `ripr gate evaluate`, or run `ripr gate check` to write \
             and evaluate in one command"
        )),
        Some(producer) if producer == evaluator => None,
        Some(producer) => Some(format!(
            "PR guidance producer build `{producer}` differs from the evaluating build \
             `{evaluator}`; analysis_scope statements that depend on producer build semantics \
             are not established; regenerate the guidance with the same ripr build you use for \
             `ripr gate evaluate`, or run `ripr gate check` to write and evaluate in one command"
        )),
    }
}

/// The gate warning for an analysis scope that discloses reviewed-scope seams
/// withheld as static limitations (`static_limited_omitted_seams`, present
/// only when nonzero): ripr could not judge them, so they are not blocking
/// candidates (the changed-scope gap seams among them are evaluated as
/// `suppressed`, #13892) and their absence is not a clean result. A value that is not a
/// non-negative integer warns too.
fn static_limited_scope_warning(scope: &Value) -> Option<String> {
    let value = scope.get("static_limited_omitted_seams")?;
    Some(match value.as_u64() {
        Some(0) => return None,
        Some(count) => format!(
            "analysis_scope lists static_limited_omitted_seams: {count} seam(s) in the reviewed \
             scope were withheld because their static evidence is opaque or unknown at a \
             stage; they are not blocking candidates (changed-scope gap seams among them are \
             listed as suppressed decisions), so the absence of a blocking candidate for \
             them is not evidence that the changes are tested; run `ripr check` on the same diff to \
             inspect them"
        ),
        None => "analysis_scope has a malformed static_limited_omitted_seams, so how many \
                 seams were withheld as static limitations is not established and \
                 the absence of a gate candidate is not evidence that the changes are \
                 tested; regenerate the gate input, then rerun"
            .to_string(),
    })
}

/// The gate warning for `suppressed` rows that carry a check finding id and
/// no seam: `ripr check` reported them and review guidance has no entry for
/// them (#20315). Seam rows are counted by [`static_limited_scope_warning`].
fn unprojected_check_findings_warning(pr_guidance: &Value) -> Option<String> {
    let count = pr_guidance["suppressed"]
        .as_array()?
        .iter()
        .filter(|row| row["reason"] == "static_limitation" && row["id"].is_string())
        .count();
    (count > 0).then(|| {
        format!(
            "{count} changed-line finding(s) from `ripr check` have no review guidance; they are \
             listed as suppressed decisions, are not blocking candidates, and are not evidence \
             that the changes are tested; inspect them in the `ripr check` output"
        )
    })
}

/// The gate warning for a review-comments scope whose cap dropped seams
/// (`cap_omitted_seams`, #21204). The gate judges only the listed seams, so a
/// dropped seam got no decision. Silent when the key is absent (a scope that
/// is not a capped review, or an older producer), when the count is zero, or
/// when the producer states that no dropped seam would be placed on a changed
/// line (`cap_omitted_seams_may_include_changed_lines: false`, #17806). Only a
/// card placed on a changed line can block: the seam's own line changed, or
/// another line of its function did, and the producer's statement covers
/// both. A count that is not a non-negative integer warns too, and so does a
/// statement that is not a boolean.
fn cap_omitted_scope_warning(
    scope: &Value,
    trust_producer_scope_statements: bool,
) -> Option<String> {
    let value = scope.get("cap_omitted_seams")?;
    let may_include_changed_lines = scope.get("cap_omitted_seams_may_include_changed_lines");
    Some(match value.as_u64() {
        Some(0) => return None,
        Some(_) if trust_producer_scope_statements
            && may_include_changed_lines == Some(&Value::Bool(false)) =>
        {
            return None
        }
        Some(count) if may_include_changed_lines.is_none_or(|statement| statement.is_boolean()) => {
            format!(
                "analysis_scope lists cap_omitted_seams: {count} seam(s) in the reviewed scope \
                 were left out by the review cap and may sit on changed lines or in changed \
                 functions; no gate decision was made for them, so the decisions listed here \
                 are not evidence that the whole change is tested; split the change so each \
                 diff touches fewer functions, then rerun (a single function with more seams \
                 than the cap, or a change inside a nested function, cannot be judged in full yet)"
            )
        }
        Some(_) => "analysis_scope has a malformed cap_omitted_seams_may_include_changed_lines, \
                    so whether the review cap left out a seam in the changed code is not established \
                    and the decisions listed here are not evidence that the whole change is \
                    tested; regenerate the gate input, then rerun"
            .to_string(),
        None => "analysis_scope has a malformed cap_omitted_seams, so how many seams the \
                 review cap left out is not established and the decisions listed here are \
                 not evidence that the whole change is tested; regenerate the gate input, \
                 then rerun"
            .to_string(),
    })
}

/// Prefix of the scope disclosure copied into `report.warnings` when cap
/// omissions must surface (#21204). The notice is read back from that list so
/// mismatched producer builds (#21666) keep stderr and inline detail aligned.
const CAP_OMISSION_DISCLOSURE_PREFIX: &str = "analysis_scope lists cap_omitted_seams:";

/// The warning for seams the review cap left out of the gate input (#21204),
/// read from the warnings the evaluator already recorded. The CLI prints it
/// on stderr, so a run that exits 0 does not keep it only in the written
/// report.
pub(crate) fn gate_decision_cap_omission_notice(report: &GateDecisionReport) -> Option<String> {
    report
        .warnings
        .iter()
        .find(|warning| {
            warning.starts_with(CAP_OMISSION_DISCLOSURE_PREFIX)
                || warning.starts_with("analysis_scope has a malformed cap_omitted_seams")
        })
        .cloned()
}

/// The gate warning for a review-comments scope whose second stage stopped
/// on its budget (`budget_stopped_seams`, present only when nonzero, #12940):
/// related-test and same-file seams were not evaluated, so the absence of a
/// gate candidate for them is not a clean result. A value that is not a
/// non-negative integer warns too.
fn budget_stopped_scope_warning(scope: &Value) -> Option<String> {
    let value = scope.get("budget_stopped_seams")?;
    Some(match value.as_u64() {
        Some(0) => return None,
        Some(count) => format!(
            "analysis_scope lists budget_stopped_seams: {count} scoped seam(s) were not \
             evaluated because the review budget ran out; only seams on changed lines and in \
             changed owner functions were judged, so the absence of a gate candidate for \
             related-test or same-file seams is not evidence that the changes are tested; \
             rerun `ripr review-comments` with a longer `--timeout-ms` to evaluate them"
        ),
        None => "analysis_scope has a malformed budget_stopped_seams, so how many scoped \
                 seams the review budget left unevaluated is not established and the \
                 absence of a gate candidate is not evidence that the changes are tested; \
                 regenerate the gate input, then rerun"
            .to_string(),
    })
}

/// True for the review-comments warning that says changed preview-language
/// files were not projected. The producer owns the token and opens its message
/// with it, followed by `:`.
pub(crate) fn is_preview_unlisted_warning(message: &str) -> bool {
    message
        .strip_prefix(crate::output::review_comments::digest::PREVIEW_NOT_PROJECTED)
        .is_some_and(|rest| rest.starts_with(':'))
}

/// The guidance document's preview-language warnings, in producer order.
fn preview_unlisted_warnings(pr_guidance: &Value) -> Vec<&str> {
    pr_guidance
        .get("warnings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|warning| warning["message"].as_str().or_else(|| warning.as_str()))
        .filter(|message| is_preview_unlisted_warning(message))
        .collect()
}

/// The guidance document's warnings about a `--base` or `--head` name that is
/// both a tag and a branch.
fn ambiguous_name_warnings(pr_guidance: &Value) -> impl Iterator<Item = &str> {
    pr_guidance
        .get("warnings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|warning| warning["message"].as_str())
        .filter(|message| crate::app::ambiguous_revision::is_ambiguous_name_warning(message))
}

fn top_level_status(
    summary: &GateSummary,
    warnings: &[String],
    config_errors: &[String],
    mode: GateMode,
    non_candidate_blocking: usize,
) -> &'static str {
    if !config_errors.is_empty() {
        GATE_STATUS_CONFIG_ERROR
    } else if summary.blocking > 0 || non_candidate_blocking > 0 {
        GATE_STATUS_BLOCKED
    } else if summary.acknowledged > 0 {
        "acknowledged"
    } else if mode == GateMode::VisibleOnly || has_advisory_evidence(summary, warnings) {
        GATE_STATUS_ADVISORY
    } else {
        "pass"
    }
}

/// Evidence that reads `advisory` in every mode: an advisory, suppressed or
/// unknown-confidence candidate, or a warning.
fn has_advisory_evidence(summary: &GateSummary, warnings: &[String]) -> bool {
    summary.advisory > 0
        || summary.suppressed > 0
        || summary.unknown_confidence > 0
        || !warnings.is_empty()
}

/// The guidance document's warning about tests that lost assertions.
fn weakened_tests_warnings(pr_guidance: &Value) -> impl Iterator<Item = &str> {
    pr_guidance
        .get("warnings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|warning| warning["message"].as_str())
        .filter(|message| {
            super::review_comments::test_weakening::is_weakened_tests_warning(message)
        })
}

/// Whether a report reads `advisory` only because visible-only mode never
/// blocks on findings: the run recorded no advisory evidence and no
/// exception-policy violation. `top_level_status` owns the status; this names
/// the one case where the token says nothing about findings, so the renderer
/// can disclose it (#7445) without changing the status vocabulary.
pub(super) fn advisory_from_visible_only_posture_alone(report: &GateDecisionReport) -> bool {
    report.status == GATE_STATUS_ADVISORY
        && report.mode == GateMode::VisibleOnly
        && !has_advisory_evidence(&report.summary, &report.warnings)
        && report
            .exception_policy
            .as_ref()
            .is_none_or(|policy| policy.violations.is_empty())
}

fn acknowledgement_labels(input: &GateEvaluateInput) -> Vec<String> {
    if input.acknowledgement_labels.is_empty() {
        vec![DEFAULT_ACKNOWLEDGEMENT_LABEL.to_string()]
    } else {
        input.acknowledgement_labels.clone()
    }
}

/// Bytes-once reader: the returned bytes are exactly what the returned
/// value was parsed from, so a subject hash over them identifies the
/// content the evaluation consumed.
fn read_json_value_and_bytes_with_display(
    path: &Path,
    display: &Path,
) -> Result<(Value, Vec<u8>), String> {
    let display = display_path(display);
    let bytes = crate::bounded_input::read_regular_bytes(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!("read {display} failed: not found")
        } else {
            format!("read {display} failed: {err}")
        }
    })?;
    // The subject hash covers the bytes as written; the parse reads the same
    // bytes decoded from a PowerShell 5.1 encoding when one is marked (#15936).
    let text = crate::bounded_input::decode_artifact_text(&bytes).map_err(|err| {
        format!("read {display} failed: {err}; save the file as UTF-8, then rerun")
    })?;
    let value =
        serde_json::from_str(&text).map_err(|err| format!("parse {display} failed: {err}"))?;
    Ok((value, bytes))
}

fn read_json_value_with_display(path: &Path, display: &Path) -> Result<Value, String> {
    let display = display_path(display);
    let text = crate::bounded_input::read_regular_artifact_text(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!("read {display} failed: not found")
        } else {
            format!("read {display} failed: {err}")
        }
    })?;
    serde_json::from_str(&text).map_err(|err| format!("parse {display} failed: {err}"))
}

fn string_field(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

fn non_empty_string(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.to_string())
}

fn canonical_gap_id_from_value(value: &Value) -> Option<String> {
    string_field(value.get("canonical_gap_id"))
        .or_else(|| string_field(value.pointer("/identity/canonical_gap_id")))
        .or_else(|| string_field(value.pointer("/evidence_record/canonical_gap_id")))
}

/// Statuses `ripr review-comments` writes (or its schema admits) at the
/// top level of a guidance document. `advisory` is the healthy producer run;
/// `incomplete` / `error` / `timeout` are recognized failure states that
/// [`pr_guidance_producer_error`] then fails closed on with a specific
/// message. Any other value means the document did not come from the
/// review-comments producer.
const PR_GUIDANCE_KNOWN_STATUSES: [&str; 4] = ["advisory", "incomplete", "error", "timeout"];

/// Returns `Some(defect_description)` if `value` is not a recognized
/// `ripr review-comments` guidance document, or `None` if it is valid.
///
/// A valid guidance document must have:
/// - `schema_version`: the version `ripr review-comments` writes. Another
///   version may mean other things by the same fields (#20359)
/// - `tool`: exactly `"ripr"` (the producer marker)
/// - `status`: one of [`PR_GUIDANCE_KNOWN_STATUSES`]
/// - `comments`: a JSON array (the primary findings list consumed by the gate)
///
/// `analysis_outcome` is deliberately not required: the gap-ledger
/// review-comments path emits none.
///
/// A valid document with an empty `comments` array is accepted — that is a
/// legitimate "zero findings" result and must still produce `status=advisory`.
fn pr_guidance_document_defect(value: &Value) -> Option<String> {
    let has_schema_version = value
        .get("schema_version")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let has_comments_array = value.get("comments").is_some_and(|v| v.is_array());
    let mut missing = Vec::new();
    if !has_schema_version {
        missing.push("`schema_version`");
    }
    if !has_comments_array {
        missing.push("`comments` (expected a JSON array)");
    }
    if !missing.is_empty() {
        let noun = if missing.len() == 1 {
            "field"
        } else {
            "fields"
        };
        return Some(format!("missing required {noun} {}", missing.join(" and ")));
    }
    match value.get("tool") {
        Some(Value::String(tool)) if tool == "ripr" => {}
        Some(other) => {
            return Some(format!(
                "field `tool` is {other}, expected \"ripr\" (not a ripr review-comments document)"
            ));
        }
        None => return Some("missing required field `tool` (expected \"ripr\")".to_string()),
    }
    let supported = super::review_comments::REVIEW_COMMENTS_SCHEMA_VERSION;
    if let Some(version) = value.get("schema_version")
        && version.as_str() != Some(supported)
    {
        return Some(format!(
            "unsupported schema_version {version}; expected \"{supported}\"; regenerate it with this ripr's `ripr review-comments`"
        ));
    }
    match value.get("status") {
        Some(Value::String(status)) if PR_GUIDANCE_KNOWN_STATUSES.contains(&status.as_str()) => {
            None
        }
        Some(other) => Some(format!(
            "field `status` is {other}, expected one of {}",
            PR_GUIDANCE_KNOWN_STATUSES.join(", ")
        )),
        None => Some(format!(
            "missing required field `status` (expected one of {})",
            PR_GUIDANCE_KNOWN_STATUSES.join(", ")
        )),
    }
}

/// Returns `Some(error_message)` when a structurally-valid guidance document
/// discloses that the producer did not complete successfully.
///
/// The producer writes `status: "error"` (or `"incomplete"` / `"timeout"`) and
/// populates `warnings` with a `tool_error` or `timeout` entry when it crashes
/// or times out.  The document is schema-valid (has `schema_version` + `comments`
/// array) but its `comments` array is empty *because the producer failed*, not
/// because there genuinely are no gaps.  If the gate consumed it without
/// inspecting `status` it would derive `pass` from zero candidates — a
/// fake-clean.
///
/// Matching any one of these signals is sufficient to fail-close:
/// - top-level `status` ∈ { "error", "incomplete", "timeout" }
/// - any entry in top-level `warnings` array with `kind` ∈ { "tool_error", "timeout" }
///
/// A `status` of `"advisory"` or `"complete"` with no error-kind warnings is
/// treated as a healthy producer run and returns `None`.
fn pr_guidance_producer_error(value: &Value, path: &Path) -> Option<String> {
    let status = value.get("status").and_then(Value::as_str).unwrap_or("");
    let error_status = matches!(status, "error" | "incomplete" | "timeout");

    let warning_error = value
        .get("warnings")
        .and_then(Value::as_array)
        .is_some_and(|warnings| {
            warnings.iter().any(|w| {
                matches!(
                    w.get("kind").and_then(Value::as_str),
                    Some("tool_error" | "timeout")
                )
            })
        });

    if error_status || warning_error {
        let reason = if error_status {
            format!("producer status={status:?}")
        } else {
            "producer warnings contain tool_error or timeout".to_string()
        };
        Some(format!(
            "pr-guidance {} discloses producer did not complete ({reason}); \
             gate fails-closed to prevent a fake-clean pass on zero candidates",
            display_path(path)
        ))
    } else {
        None
    }
}

/// Returns `Some(error_message)` when a structurally-valid gate input
/// document discloses a `limited_partial_scope` analysis run
/// (RIPR-PROP-0019 decision 5). A partial result marks
/// `gate_eligibility: ineligible`; the gate must fail closed on it rather
/// than treating a partial denominator as complete and deriving `pass` from
/// the selected partition's findings.
///
/// Detection covers the run-state vocabulary partial results carry:
/// - top-level `run_status` == `limited_partial_scope`
/// - `analysis_scope.run_status` == `limited_partial_scope`
/// - any `run_limitations[]` entry whose `run_status` or `category` is
///   `limited_partial_scope`
/// - any `language_runs[]` entry with `status` == `partial`
fn partial_scope_input_error(value: &Value, path: &Path) -> Option<String> {
    if discloses_limited_partial_scope(value) {
        Some(format!(
            "gate input {} discloses a {} analysis run (gate_eligibility: {}); \
             a partial denominator is never a gate, baseline, badge, or RIPR Zero input — \
             re-run with a wider partial budget (RIPR_PARTIAL_DIFF_FILE_BUDGET / \
             RIPR_PARTIAL_DIFF_LINE_BUDGET) or a narrower diff before gating",
            display_path(path),
            crate::analysis::PartialDiffScope::RUN_STATUS,
            crate::analysis::PartialDiffScope::GATE_ELIGIBILITY,
        ))
    } else if discloses_incomplete_analysis_outcome(value) {
        let kind = incomplete_analysis_outcome_kind(value);
        Some(format!(
            "gate input {} discloses an incomplete analysis outcome ({kind}); \
             an incomplete or unsupported denominator is never a gate, baseline, \
             badge, or RIPR Zero input — follow the producer recovery limitation \
             before gating",
            display_path(path),
        ))
    } else {
        None
    }
}

/// The named producer refusal a check document discloses (#11161): the
/// typed run status when the document carries a known one, the producer's
/// own first limitation message, and its repair route. `Some` exactly when
/// the document carries an explicit non-consumable record
/// (`downstream_consumable: false` from either the `analysis_scope` or the
/// `run_limitations[]` position) — the RIPR-SPEC-0362 refusal identity — so
/// a complete, absent, or malformed document, or a consumable envelope
/// without an outcome, yields `None` and keeps its downstream generic
/// handling. Runs after the typed bounded/partial/incomplete checks in
/// every consumer so those keep their own named repairs.
#[derive(Debug, PartialEq)]
pub(crate) struct ProducerRefusal {
    pub(crate) status: Option<String>,
    pub(crate) message: String,
    pub(crate) repair_route: String,
}

/// See [`ProducerRefusal`].
pub(crate) fn producer_refusal(value: &Value) -> Option<ProducerRefusal> {
    if !discloses_non_consumable_record(value) {
        return None;
    }
    let status = refusal_run_status(value).map(str::to_string);
    // Message and route come from ONE refusal-bearing record so a
    // multi-record envelope never pairs an unrelated message with the
    // refusal's route: first the refusal-bearing `run_limitations[]` entry
    // (non-consumable or carrying the refusal status), then any entry.
    let limitations: Vec<&Value> = value
        .get("run_limitations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let non_empty = |record: &Value, key: &str| {
        record
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .map(str::to_string)
    };
    let refusal_entry = limitations
        .iter()
        .find(|entry| {
            entry.get("downstream_consumable").and_then(Value::as_bool) == Some(false)
                || (status.is_some()
                    && entry.get("run_status").and_then(Value::as_str) == status.as_deref())
        })
        .copied();
    let scope = value.get("analysis_scope");
    let scope_refuses = scope
        .and_then(|scope| scope.get("downstream_consumable"))
        .and_then(Value::as_bool)
        == Some(false);
    let message = refusal_entry
        .and_then(|entry| non_empty(entry, "message"))
        .or_else(|| {
            if refusal_entry.is_none() {
                limitations
                    .iter()
                    .find_map(|entry| non_empty(entry, "message"))
            } else {
                None
            }
        })
        .unwrap_or_else(|| "no producer message recorded".to_string());
    let repair_route = refusal_entry
        .and_then(|entry| non_empty(entry, "repair_route"))
        .or_else(|| {
            scope
                .filter(|_| scope_refuses || refusal_entry.is_none())
                .and_then(|scope| non_empty(scope, "repair_route"))
        })
        .or_else(|| {
            if refusal_entry.is_none() {
                limitations
                    .iter()
                    .find_map(|entry| non_empty(entry, "repair_route"))
            } else {
                None
            }
        })
        .unwrap_or_else(|| "not recorded".to_string());
    Some(ProducerRefusal {
        status,
        message,
        repair_route,
    })
}

/// Whether a JSON document discloses the `limited_partial_scope` run state in
/// any of the positions the run-state vocabulary uses.
pub(crate) fn discloses_limited_partial_scope(value: &Value) -> bool {
    let run_status = crate::analysis::PartialDiffScope::RUN_STATUS;
    if value.get("run_status").and_then(Value::as_str) == Some(run_status) {
        return true;
    }
    if value
        .pointer("/analysis_scope/run_status")
        .and_then(Value::as_str)
        == Some(run_status)
    {
        return true;
    }
    if value
        .get("language_runs")
        .and_then(Value::as_array)
        .is_some_and(|runs| {
            runs.iter()
                .any(|run| run.get("status").and_then(Value::as_str) == Some("partial"))
        })
    {
        return true;
    }
    value
        .get("run_limitations")
        .and_then(Value::as_array)
        .is_some_and(|limitations| {
            limitations.iter().any(|entry| {
                entry.get("run_status").and_then(Value::as_str) == Some(run_status)
                    || entry.get("category").and_then(Value::as_str) == Some(run_status)
            })
        })
}

/// Whether a JSON document discloses the `limited_findings_bound` run state
/// (#5203): the producer rendered a findings-array bounded subset, not the full
/// analysis set. The producer emits exactly one position (`run_limitations[]`,
/// the only slot the check schema opens for this state), so only that
/// position is read; a future producer adding positions extends this predicate.
pub(crate) fn discloses_limited_findings_bound(value: &Value) -> bool {
    let run_status = crate::output::json::FINDINGS_BOUND_RUN_STATUS;
    value
        .get("run_limitations")
        .and_then(Value::as_array)
        .is_some_and(|limitations| {
            limitations.iter().any(|entry| {
                entry.get("run_status").and_then(Value::as_str) == Some(run_status)
                    || entry.get("category").and_then(Value::as_str) == Some(run_status)
            })
        })
}

/// Fail-closed refusal for gate inputs built from a findings-bounded producer
/// run (#5203). An omitted finding can hide an exposed sink, so a bounded
/// denominator is never a gate, baseline, badge, or RIPR Zero input — exactly
/// like a partial-scope denominator, with the findings-budget repair route.
fn findings_bound_input_error(value: &Value, path: &Path, role: &str) -> Option<String> {
    if discloses_limited_findings_bound(value) {
        Some(format!(
            "gate input {} discloses a {} producer run; a bounded denominator is never a {} — \
             re-run with a larger {} budget or =0 for the full set before gating",
            display_path(path),
            crate::output::json::FINDINGS_BOUND_RUN_STATUS,
            role,
            crate::output::json::CHECK_FINDINGS_BYTES_ENV,
        ))
    } else {
        None
    }
}

/// Producer refusal run statuses: the typed identities the limited-check
/// renderers emit when the producer refused to run (exit 2, nothing
/// analyzed, empty findings, `downstream_consumable: false`). These are the
/// scope guards (`crates/ripr/src/output/limited_check.rs`); the
/// post-argv-parse refusal envelope (#6834) uses other typed identities and
/// is caught by the generic non-consumable record check.
const REFUSAL_RUN_STATUSES: [&str; 2] = ["diff_scope_oversized", "repo_scope_oversized"];

fn as_refusal_run_status(status: &str) -> Option<&'static str> {
    REFUSAL_RUN_STATUSES
        .iter()
        .find(|known| **known == status)
        .copied()
}

/// The typed producer refusal status a document discloses, if any (#10733).
/// Positions mirror `discloses_limited_partial_scope`: top-level
/// `run_status`, `analysis_scope.run_status`, and
/// `run_limitations[].run_status` / `category`.
pub(crate) fn refusal_run_status(value: &Value) -> Option<&'static str> {
    if let Some(status) = value
        .get("run_status")
        .and_then(Value::as_str)
        .and_then(as_refusal_run_status)
    {
        return Some(status);
    }
    if let Some(status) = value
        .pointer("/analysis_scope/run_status")
        .and_then(Value::as_str)
        .and_then(as_refusal_run_status)
    {
        return Some(status);
    }
    value
        .get("run_limitations")
        .and_then(Value::as_array)
        .and_then(|limitations| {
            limitations.iter().find_map(|entry| {
                ["run_status", "category"].iter().find_map(|key| {
                    entry
                        .get(*key)
                        .and_then(Value::as_str)
                        .and_then(as_refusal_run_status)
                })
            })
        })
}

/// Whether any disclosed record of the producer run is explicitly
/// non-consumable (`downstream_consumable: false`) in the positions the
/// check schema opens for it: `analysis_scope` and `run_limitations[]`
/// entries (#10733). Complete producers never write the member, so an
/// explicit `false` is a refusal regardless of whether this reader knows
/// the typed run status.
pub(crate) fn discloses_non_consumable_record(value: &Value) -> bool {
    value
        .pointer("/analysis_scope/downstream_consumable")
        .and_then(Value::as_bool)
        == Some(false)
        || value
            .get("run_limitations")
            .and_then(Value::as_array)
            .is_some_and(|limitations| {
                limitations.iter().any(|entry| {
                    entry.get("downstream_consumable").and_then(Value::as_bool) == Some(false)
                })
            })
}

/// Fail-closed refusal for gate inputs that disclose a producer refusal
/// (#10733). A refused run produced no denominator at all, so it must never
/// reach the evaluation — an empty refusal envelope would otherwise pass as
/// a zero-finding run. Names the typed refusal status when the document
/// carries one; otherwise names the generic `downstream_consumable: false`
/// record. Runs after the typed bounded/partial/incomplete checks so those
/// keep their own named repairs; the generic check also sees partial and
/// bounded envelopes, which is exactly why the order matters.
///
/// RIPR-SPEC-0362 identity: the explicit `downstream_consumable: false` is
/// required — from either the `analysis_scope` or the `run_limitations[]`
/// position. A known refusal status WITHOUT the explicit flag is the healthy
/// complete shape (a complete producer never writes the member), so it is
/// admitted here, exactly like any other consumable document; refusing it
/// would report a refusal the document does not disclose.
pub(crate) fn refusal_input_error(value: &Value, path: &Path, role: &str) -> Option<String> {
    if !discloses_non_consumable_record(value) {
        return None;
    }
    if let Some(status) = refusal_run_status(value) {
        Some(format!(
            "gate input {} discloses a producer refusal (run_status: {status}, \
             downstream_consumable: false); nothing was analyzed, so a refusal is never a \
             {role} — follow the refusal's repair_route (narrower diff or scope budget) \
             and re-run before gating",
            display_path(path),
        ))
    } else if discloses_non_consumable_record(value) {
        Some(format!(
            "gate input {} discloses a non-consumable producer record \
             (downstream_consumable: false) with no known typed run status; a refused or \
             limited document is never a {role} — follow its repair_route and re-run before \
             gating",
            display_path(path),
        ))
    } else {
        None
    }
}

/// Whether a producer supplied the typed incomplete-analysis envelope.
///
/// This is intentionally separate from the older run-state vocabulary: an
/// unsupported input or another typed limitation is still an incomplete
/// denominator even when it does not use `limited_partial_scope`.
///
/// It also fails closed on `analysis_outcome.document_complete: false` (#9010):
/// the producer emits that additive member only when the findings array was
/// cut by the byte budget, so the analysis verdict can read complete while the
/// document holds just a bounded subset of the findings.
pub(crate) fn discloses_incomplete_analysis_outcome(value: &Value) -> bool {
    value
        .pointer("/analysis_outcome/analysis_complete")
        .and_then(Value::as_bool)
        == Some(false)
        || discloses_bounded_analysis_document(value)
}

/// Languages whose changed source the producer excluded from the analysis
/// denominator, as disclosed in `analysis_scope.excluded_languages[]` (#6589).
/// The review-guidance producer copies these rows from the same unsupported
/// outcome `check` reports; the gate decision and baseline delta carry the
/// scope verbatim. A consumer that certifies a clean denominator (RIPR Zero,
/// #6591) must treat any row as an incomplete changed scope, never as zero
/// debt. Rows without a usable `language` are reported by
/// [`discloses_malformed_excluded_languages`] instead.
pub(crate) fn disclosed_excluded_languages(value: &Value) -> Vec<String> {
    value
        .pointer("/analysis_scope/excluded_languages")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.get("language").and_then(Value::as_str))
                .map(str::trim)
                .filter(|language| !language.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a present `analysis_scope.excluded_languages` member has a shape
/// [`disclosed_excluded_languages`] cannot read: not an array, or an entry
/// that is not an object naming a non-blank `language`. A corrupt exclusion
/// list must never read as "nothing excluded".
pub(crate) fn discloses_malformed_excluded_languages(value: &Value) -> bool {
    let Some(member) = value.pointer("/analysis_scope/excluded_languages") else {
        return false;
    };
    let Some(rows) = member.as_array() else {
        return true;
    };
    rows.iter().any(|row| {
        row.get("language")
            .and_then(Value::as_str)
            .is_none_or(|language| language.trim().is_empty())
    })
}

/// Whether the check document discloses `analysis_outcome.document_complete:
/// false` (#9010): the rendered findings are a budget-bounded subset.
pub(crate) fn discloses_bounded_analysis_document(value: &Value) -> bool {
    // A present non-`true` member (including a malformed one) cannot
    // establish a complete document.
    value
        .pointer("/analysis_outcome/document_complete")
        .is_some_and(|member| member.as_bool() != Some(true))
}

/// Whether a gap-ledger document discloses a blocked producer run: the
/// producer's own `status: "blocked"` verdict carrying failure warnings.
/// `build_gap_decision_ledger_report` sets `blocked` whenever the record set
/// is empty, which also covers a genuinely empty zero-gap ledger — those
/// carry no warnings and stay a complete zero denominator. A blocked ledger
/// WITH warnings is a failed producer, never a denominator (#6095 review).
pub(crate) fn discloses_blocked_producer_outcome(value: &Value) -> bool {
    value.pointer("/status").and_then(Value::as_str) == Some("blocked")
        && value
            .pointer("/warnings")
            .and_then(Value::as_array)
            .is_some_and(|warnings| !warnings.is_empty())
}

/// The producer-owned warnings of a blocked ledger. Consumers surface these
/// verbatim instead of inventing a verdict from a failed producer.
pub(crate) fn blocked_producer_warnings(value: &Value) -> Vec<String> {
    value
        .pointer("/warnings")
        .and_then(Value::as_array)
        .map(|warnings| {
            warnings
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Return the producer-owned typed outcome kind for an incomplete envelope.
/// Consumers use this only for fail-closed diagnostics.
pub(crate) fn incomplete_analysis_outcome_kind(value: &Value) -> &str {
    if discloses_bounded_analysis_document(value)
        && value
            .pointer("/analysis_outcome/analysis_complete")
            .and_then(Value::as_bool)
            != Some(false)
    {
        return "findings_document_bounded";
    }
    value
        .pointer("/analysis_outcome/outcome/kind")
        .and_then(Value::as_str)
        .unwrap_or("incomplete")
}

fn resolve_root_path(root: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

fn display_path(path: &Path) -> String {
    let value =
        crate::output::path::fold_verbatim_on_host(path.display().to_string().replace('\\', "/"));
    if value.is_empty() {
        ".".to_string()
    } else {
        value.strip_prefix("./").unwrap_or(&value).to_string()
    }
}

#[cfg(test)]
mod summary_cap_warning_tests;
#[cfg(test)]
mod tests;

#[cfg(kani)]
mod gate_kani;
