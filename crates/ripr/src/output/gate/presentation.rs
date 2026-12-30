use super::exception_policy::ExceptionPolicyReport;
use super::model::{
    CalibrationEvidence, GateDecision, GateDecisionInputs, GateDecisionReport, GatePlacement,
    GatePolicy, GateRepairRoute, GateRepairTarget, GateSummary, NewUnsuppressed,
};
use super::{LIMITS_NOTE, SCHEMA_VERSION};
use crate::agent::loop_commands::{
    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT, WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT, WORKFLOW_DIR,
};
use crate::app::causal_projection::insert_canonical_delta_fields;
use crate::output::first_pr::{ProofPathLabels, REPAIR_AFTER_PHASE_LABEL, REPAIR_AFTER_PHASE_STEP};
use crate::output::markdown::{code_span, inline_prose, table_cell_text};
use crate::output::review_comments::LLM_PROMPT_VERIFY_SENTENCE;
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub(crate) fn render_gate_decision_json(report: &GateDecisionReport) -> Result<String, String> {
    let mut document = json!({
        "schema_version": SCHEMA_VERSION,
        "tool": "ripr",
        "status": report.status,
        "mode": report.mode.as_str(),
        "root": report.root,
        "inputs": inputs_json(&report.inputs),
        "subject": subject_json(&report.subject),
        "policy": policy_json(&report.policy),
        "summary": summary_json(&report.summary),
        "new_unsuppressed": new_unsuppressed_json(&report.new_unsuppressed),
        "decisions": report.decisions.iter().map(decision_json).collect::<Vec<_>>(),
        "warnings": report.warnings,
        "config_errors": report.config_errors,
        "limits_note": LIMITS_NOTE,
    });
    // Additive: present only when `--exception-policy` was supplied (#1442),
    // so existing gate-decision consumers and goldens see identical output.
    if let Some(exception_policy) = &report.exception_policy
        && let Some(object) = document.as_object_mut()
    {
        object.insert(
            "exception_policy".to_string(),
            exception_policy_json(exception_policy),
        );
    }
    if let Some(projection) = &report.causal_projection
        && let Some(object) = document.as_object_mut()
    {
        projection.insert_comparison_fields(object);
    }
    // Additive (issue #9301 F2): present only when the candidate source
    // disclosed its analysis scope, so older consumers see identical output.
    if let Some(scope) = &report.analysis_scope
        && let Some(object) = document.as_object_mut()
    {
        object.insert("analysis_scope".to_string(), scope.clone());
    }
    serde_json::to_string_pretty(&document)
        .map_err(|err| format!("failed to render gate decision JSON: {err}; this is a ripr bug, report it with the command you ran"))
}

/// Subject identity block (#5263): which build produced the decision and
/// which input bytes it consumed. `content_hash` stays null when the bytes
/// could not be read, and `producer_subject` appears only when the input
/// document itself carried a resolved producer receipt.
fn subject_json(subject: &super::model::GateSubject) -> Value {
    let inputs = subject
        .inputs
        .iter()
        .map(|(name, input)| {
            let mut entry = json!({
                "content_hash": input.content_hash,
            });
            if let Some(producer) = &input.producer_subject
                && let Some(object) = entry.as_object_mut()
            {
                let mut subject = json!({
                    "root_identity": producer.root_identity,
                    "base_sha": producer.base_sha,
                    "head_sha": producer.head_sha,
                    "reusable_cache_identity": producer.reusable_cache_identity,
                });
                // #19107: present only when the receipt is not bound to its
                // head commit, so a bound receipt renders as it always has.
                if let Some(limitation) = producer.worktree_limitation
                    && let Some(fields) = subject.as_object_mut()
                {
                    fields.insert(
                        "worktree_limitation".to_string(),
                        Value::String(limitation.category().to_string()),
                    );
                }
                object.insert("producer_subject".to_string(), subject);
            }
            (name.clone(), entry)
        })
        .collect::<serde_json::Map<String, Value>>();
    let mut rendered = json!({
        "analyzer_version": subject.analyzer_version,
        "inputs": Value::Object(inputs),
    });
    if let Some(labels_sha256) = &subject.labels_sha256
        && let Some(object) = rendered.as_object_mut()
    {
        object.insert(
            "labels_sha256".to_string(),
            Value::String(labels_sha256.clone()),
        );
    }
    rendered
}

fn exception_policy_json(report: &ExceptionPolicyReport) -> Value {
    json!({
        "path": report.path,
        "ledger_status": report.ledger_status,
        "ledger_owner": report.ledger_owner,
        "due_review": report.due_review.as_str(),
        "active_count": report.active.len(),
        "active": report.active.iter().map(|entry| json!({
            "id": entry.id,
            "kind": entry.kind,
            "scope": entry.scope,
            "owner": entry.owner,
            "reason": entry.reason,
            "review_after": entry.review_after,
            "expires": entry.expires,
        })).collect::<Vec<_>>(),
        "violations": report.violations.iter().map(|violation| json!({
            "kind": violation.kind,
            "exception_id": violation.exception_id,
            "detail": violation.detail,
            "blocking": violation.blocking,
        })).collect::<Vec<_>>(),
    })
}

/// Shown when a visible-only report reads `advisory` with nothing recorded:
/// the status token then describes the mode, not this run's findings (#7445).
pub(super) const VISIBLE_ONLY_POSTURE_NOTE: &str = "Visible-only mode never blocks on findings, so a completed run reads `advisory` whatever it found. This run recorded no advisory, suppressed, acknowledged or blocking candidates and no warnings, so the status reflects the mode, not a finding. For an enforcing `pass` or `blocked` result, pass `--mode acknowledgeable`, `--mode baseline-check` or `--mode calibrated-gate`.";

/// The printed commands redirect into this directory, and a shell does not
/// create it. `gate` creates it beside its own reports; the note is for a
/// reader who runs the commands in another checkout (#21180).
const WORKFLOW_DIRECTORY_NOTE: &str = "The commands below write into `target/ripr/workflow`. \
    Create that directory first if this checkout does not have it.";

/// Whether a decision this report renders with its route carries a command
/// that redirects into the workflow directory.
pub(crate) fn gate_decision_prints_workflow_commands(report: &GateDecisionReport) -> bool {
    report
        .decisions
        .iter()
        .filter(|decision| decision_shows_repair_route(decision))
        .flat_map(|decision| {
            let route = &decision.repair_route;
            [
                &route.analysis_outcome_command,
                &route.verify_command,
                &route.receipt_command,
                &route.inspection_command,
            ]
        })
        .flatten()
        .any(|command| {
            command.contains(&format!("> {WORKFLOW_DIR}/"))
                || snapshot_commands_for_verify(command).is_some()
        })
}

fn decision_shows_repair_route(decision: &GateDecision) -> bool {
    matches!(
        decision.decision.as_str(),
        "blocking" | "acknowledged" | "advisory"
    )
}

/// The commands that write the two snapshots a carried `agent verify`
/// command reads, before and after the test edit. `None` for any command
/// that does not read exactly those two files.
fn snapshot_commands_for_verify(verify: &str) -> Option<(String, String)> {
    let arguments = verify.strip_prefix("ripr agent verify ")?;
    let snapshots = format!(
        " --before {WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT} --after {WORKFLOW_AFTER_SNAPSHOT_ARTIFACT} "
    );
    let (root, _) = arguments.split_once(snapshots.as_str())?;
    let command = |artifact: &str| {
        format!("ripr check {root} --mode draft --format repo-exposure-json > {artifact}")
    };
    Some((
        command(WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT),
        command(WORKFLOW_AFTER_SNAPSHOT_ARTIFACT),
    ))
}

/// The first line of the Markdown report.
pub(crate) const GATE_DECISION_MARKDOWN_TITLE: &str = "# RIPR Gate Decision";

pub(crate) fn render_gate_decision_markdown(report: &GateDecisionReport) -> String {
    let mut out = String::new();
    out.push_str(GATE_DECISION_MARKDOWN_TITLE);
    out.push_str("\n\n");
    out.push_str(&format!("Decision: {}\n", report.status));
    out.push_str(&format!("Mode: {}\n", report.mode.as_str()));
    out.push_str(&format!("Evaluated: {}\n", report.summary.evaluated));
    out.push_str(&format!("Blocking: {}\n", report.summary.blocking));
    out.push_str(&format!("Acknowledged: {}\n", report.summary.acknowledged));
    out.push_str(&format!("Advisory: {}\n\n", report.summary.advisory));
    if let Some(counts) = report
        .analysis_scope
        .as_ref()
        .and_then(|scope| scope.get("diff_review_file_counts"))
        .and_then(Value::as_object)
    {
        out.push_str("| Diff review language | Changed production files reviewed | Changed files without an adapter |\n");
        out.push_str("| --- | ---: | ---: |\n");
        for (language, row) in counts {
            if let (Some(reviewed), Some(unsupported)) = (
                row["reviewed_changed_production_files"].as_u64(),
                row["unsupported_changed_files"].as_u64(),
            ) {
                let label = table_cell_text(&code_span(language));
                let _ = writeln!(out, "| {label} | {reviewed} | {unsupported} |");
            }
        }
        out.push('\n');
    }
    if super::advisory_from_visible_only_posture_alone(report) {
        out.push_str(VISIBLE_ONLY_POSTURE_NOTE);
        out.push_str("\n\n");
    }

    if gate_decision_prints_workflow_commands(report) {
        out.push_str(WORKFLOW_DIRECTORY_NOTE);
        out.push_str("\n\n");
    }

    push_decision_section(&mut out, "Blocking", &report.decisions, "blocking");
    push_decision_section(&mut out, "Acknowledged", &report.decisions, "acknowledged");
    push_decision_section(&mut out, "Advisory", &report.decisions, "advisory");
    push_decision_section(&mut out, "Suppressed", &report.decisions, "suppressed");
    push_decision_section(
        &mut out,
        "Not Applicable",
        &report.decisions,
        "not_applicable",
    );

    if let Some(exception_policy) = &report.exception_policy {
        out.push_str("## Exception Policy\n\n");
        out.push_str(&format!(
            "Ledger: {} (status: {}, due_review: {})\n",
            inline_prose(&exception_policy.path),
            inline_prose(&exception_policy.ledger_status),
            exception_policy.due_review.as_str()
        ));
        out.push_str(&format!(
            "Active exceptions: {}\n\n",
            exception_policy.active.len()
        ));
        for entry in &exception_policy.active {
            out.push_str(&format!(
                "- active {} ({}) review_after {} expires {}\n",
                code_span(&entry.id),
                inline_prose(&entry.kind),
                inline_prose(&entry.review_after),
                inline_prose(&entry.expires)
            ));
        }
        for violation in &exception_policy.violations {
            let severity = if violation.blocking {
                "BLOCKING"
            } else {
                "warning"
            };
            out.push_str(&format!(
                "- {severity} {}: {}\n",
                inline_prose(&violation.kind),
                inline_prose(&violation.detail)
            ));
        }
        out.push('\n');
    }
    if !report.config_errors.is_empty() {
        out.push_str("## Config Errors\n\n");
        for error in &report.config_errors {
            out.push_str(&format!("- {}\n", inline_prose(error)));
        }
        out.push('\n');
    }
    if !report.warnings.is_empty() {
        out.push_str("## Warnings\n\n");
        for warning in &report.warnings {
            out.push_str(&format!("- {}\n", inline_prose(warning)));
        }
        out.push('\n');
    }
    // #10166: coverage accepted on in-tree inputs only says so in plain words.
    if let Some(note) = report
        .analysis_scope
        .as_ref()
        .filter(|scope| {
            scope
                .get("workspace_inputs_compared")
                .and_then(Value::as_str)
                == Some("in_tree_only")
        })
        .and_then(|scope| scope.get("workspace_inputs_note").and_then(Value::as_str))
    {
        out.push_str("## Workspace inputs compared\n\n");
        out.push_str(&inline_prose(note));
        out.push_str("\n\n");
    }
    out.push_str("## Limits\n\n");
    out.push_str(LIMITS_NOTE);
    out.push('\n');
    out
}

pub(crate) fn gate_decision_should_fail(report: &GateDecisionReport) -> bool {
    status_fails_gate(&report.status)
}

/// Fail closed: only the known non-failing statuses (`pass`, `advisory`,
/// `acknowledged`) pass the gate. `blocked` and `config_error` fail, and so
/// does any unknown token — a future or corrupt producer status must never
/// silently exit 0.
pub(super) fn status_fails_gate(status: &str) -> bool {
    !matches!(status, "pass" | "advisory" | "acknowledged")
}

pub(crate) fn gate_decision_status(report: &GateDecisionReport) -> &str {
    &report.status
}

/// The warnings that name changed files nothing was judged in: not parsed,
/// not on disk, or in a language ripr does not read.
pub(crate) fn gate_decision_unjudged_files(report: &GateDecisionReport) -> Vec<&str> {
    const DISCLOSURES: [&str; 3] = [
        "parser_declined_files",
        "absent_changed_files",
        "excluded_languages",
    ];
    report
        .warnings
        .iter()
        .map(String::as_str)
        .filter(|warning| {
            DISCLOSURES
                .iter()
                .any(|name| warning.starts_with(&format!("analysis_scope lists {name}")))
        })
        .collect()
}

/// Optional inputs the caller named that could not be read, so the CLI can say
/// so on stderr rather than only inside the decision JSON. Each warning is
/// listed once even when two readers recorded it (`--mutation-calibration`).
/// A `--labels-json` file that parsed but was not read as labels is listed
/// too (#21198): a block for a "missing" label is otherwise all a CI log
/// shows when the file holds the label in a shape the gate does not read.
pub(crate) fn gate_decision_unavailable_inputs(report: &GateDecisionReport) -> Vec<&str> {
    let mut inputs: Vec<&str> = Vec::new();
    for warning in &report.warnings {
        if (warning.starts_with("optional labels_json ")
            || (warning.starts_with("optional ") && warning.contains(" is unavailable: ")))
            && !inputs.contains(&warning.as_str())
        {
            inputs.push(warning.as_str());
        }
    }
    inputs
}

/// The warning that the guidance describes another commit, for stderr (#20359).
pub(crate) fn gate_decision_other_commit_warning(report: &GateDecisionReport) -> Option<&str> {
    report
        .warnings
        .iter()
        .find(|warning| warning.starts_with(super::OTHER_COMMIT_GUIDANCE))
        .map(String::as_str)
}

/// Extract the first actionable detail from a failing gate report so the
/// CLI can surface it inline instead of only pointing at the JSON artifact
/// (#2599).
///
/// For `config_error`: the first config error message. For `blocked`: the
/// first blocking decision enriched with the exact seam location,
/// classification, a concrete fix sketch, and the producer-owned
/// inspection command (#1440) — so the point of failure names what to fix
/// and how to inspect it instead of forcing artifact archaeology. When
/// exception policy is the blocker: the count and first blocking
/// exception-policy violation.
/// Returns an empty string when no useful detail is available.
pub(crate) fn gate_decision_inline_detail(report: &GateDecisionReport) -> String {
    if report.status == super::GATE_STATUS_CONFIG_ERROR
        && let Some(first) = report.config_errors.first()
    {
        return format!(": {first}");
    }
    if report.status == super::GATE_STATUS_BLOCKED {
        let blocking: Vec<&GateDecision> = report
            .decisions
            .iter()
            .filter(|d| d.decision == "blocking")
            .collect();
        if let Some(first) = blocking.first() {
            let mut detail = format!(
                ": {} blocking gap(s); first: {}",
                blocking.len(),
                first.gate_reason
            );
            match (first.placement.path.as_deref(), first.placement.line) {
                (Some(path), Some(line)) => {
                    let _ = write!(detail, " [{path}:{line}]");
                }
                (Some(path), None) => {
                    let _ = write!(detail, " [{path}]");
                }
                (None, Some(line)) => {
                    let _ = write!(detail, " [(no file anchor):{line}]");
                }
                (None, None) => {}
            }
            if let Some(class) = &first.static_class {
                let _ = write!(detail, " ({class})");
            }
            let behavior = first
                .repair_route
                .missing_discriminator
                .as_deref()
                .or(first.repair_route.test_intent.as_deref())
                .or(first.repair_route.changed_behavior.as_deref());
            match (first.repair_route.repair_target.as_ref(), behavior) {
                (Some(GateRepairTarget::ProductionCaller { owner, .. }), Some(behavior)) => {
                    let _ = write!(
                        detail,
                        "; add a test that drives `{owner}` so it observes {behavior}"
                    );
                }
                (_, Some(behavior)) => {
                    let _ = write!(
                        detail,
                        "; add a test that observes {behavior} at the flagged seam"
                    );
                }
                (_, None) => {}
            }
            // An eligible seam's route starts the repair transaction, which
            // prints its own after-phase command (#3906); the inspection
            // brief stays the route for everything else.
            if let Some(command) = first.repair_route.repair_command.as_deref() {
                let _ = write!(detail, "; start the repair with `{command}`");
            } else if let Some(command) = first.repair_route.inspection_command.as_deref() {
                let _ = write!(detail, "; inspect with `{command}`");
            }
            return detail;
        }
        if let Some(exception_policy) = &report.exception_policy {
            let mut blocking_violations = exception_policy
                .violations
                .iter()
                .filter(|violation| violation.blocking);
            if let Some(first) = blocking_violations.next() {
                let count = 1 + blocking_violations.count();
                return format!(
                    ": {count} blocking exception-policy violation(s); first: {}: {}",
                    first.kind, first.detail
                );
            }
        }
        // #14485: calibrated-gate blocks on a changed file the parser
        // declined; no candidate or violation carries that reason, so name
        // it from the warnings, with the disclosure that lists the files.
        if report
            .warnings
            .iter()
            .any(|warning| warning == super::UNPARSED_BLOCK_WARNING)
        {
            let files = report
                .warnings
                .iter()
                .find(|warning| warning.contains("parser_declined_files"))
                .map(String::as_str)
                .unwrap_or("");
            return format!(
                ": a changed file was not parsed, so nothing was judged for it; {files}"
            );
        }
        // #17231: the same block for a changed file absent from the working tree.
        if report
            .warnings
            .iter()
            .any(|warning| warning == super::ABSENT_BLOCK_WARNING)
        {
            let files = report
                .warnings
                .iter()
                .find(|warning| warning.contains("absent_changed_files"))
                .map(String::as_str)
                .unwrap_or("");
            return format!(
                ": a changed file is absent from the working tree, so nothing was judged for it; {files}"
            );
        }
        // #21204: the same block for seams in the changed code that the
        // review cap left out of the gate input.
        if report
            .warnings
            .iter()
            .any(|warning| warning == super::CAP_BLOCK_WARNING)
        {
            let omitted = super::gate_decision_cap_omission_notice(report).unwrap_or_default();
            return format!(
                ": the review cap may have left seams in the changed code out of the gate input, and nothing was judged for the omitted seams; {omitted}"
            );
        }
    }
    String::new()
}

pub(crate) fn markdown_path_for(out: &Path) -> PathBuf {
    let mut path = out.to_path_buf();
    path.set_extension("md");
    path
}

fn inputs_json(inputs: &GateDecisionInputs) -> Value {
    let mut value = json!({
        "repo_exposure": inputs.repo_exposure,
        "pr_guidance": inputs.pr_guidance,
        "sarif_policy": inputs.sarif_policy,
        "labels_json": inputs.labels_json,
        "labels": inputs.labels,
        "agent_verify": inputs.agent_verify,
        "agent_receipt": inputs.agent_receipt,
        "recommendation_calibration": inputs.recommendation_calibration,
        "mutation_calibration": inputs.mutation_calibration,
        "baseline": inputs.baseline,
    });
    if let Some(gap_ledger) = &inputs.gap_ledger
        && let Some(object) = value.as_object_mut()
    {
        object.insert("gap_ledger".to_string(), Value::String(gap_ledger.clone()));
    }
    if let Some(exception_policy) = &inputs.exception_policy
        && let Some(object) = value.as_object_mut()
    {
        object.insert(
            "exception_policy".to_string(),
            Value::String(exception_policy.clone()),
        );
    }
    if let Some(acknowledgements) = &inputs.acknowledgements
        && let Some(object) = value.as_object_mut()
    {
        object.insert(
            "acknowledgements".to_string(),
            Value::String(acknowledgements.clone()),
        );
    }
    value
}

fn policy_json(policy: &GatePolicy) -> Value {
    json!({
        "mode": policy.mode.as_str(),
        "threshold": policy.threshold,
        "acknowledgement_labels": policy.acknowledgement_labels,
        "default_workflow_posture": policy.default_workflow_posture,
    })
}

fn insert_optional_string(
    object: &mut serde_json::Map<String, Value>,
    key: &str,
    value: Option<&str>,
) {
    if let Some(value) = value {
        object.insert(key.to_string(), Value::String(value.to_string()));
    }
}

fn summary_json(summary: &GateSummary) -> Value {
    json!({
        "evaluated": summary.evaluated,
        "blocking": summary.blocking,
        "acknowledged": summary.acknowledged,
        "advisory": summary.advisory,
        "suppressed": summary.suppressed,
        "not_applicable": summary.not_applicable,
        "unknown_confidence": summary.unknown_confidence,
    })
}

fn decision_json(decision: &GateDecision) -> Value {
    let mut value = json!({
        "id": decision.id,
        "source": decision.source,
        "decision": decision.decision,
        "gate_reason": decision.gate_reason,
        "seam_id": decision.seam_id,
        "source_id": decision.source_id,
        "gap_state": decision.gap_state,
        "static_class": decision.static_class,
        "severity": decision.severity,
        "placement": {
            "path": decision.placement.path,
            "line": decision.placement.line,
        },
        "policy": {
            "mode": decision.policy.mode.as_str(),
            "threshold": decision.policy.threshold,
            "acknowledgement_label": decision.policy.acknowledgement_label,
            "baseline_identity": decision.policy.baseline_identity,
        },
        "repair_route": repair_route_json(&decision.repair_route),
        "evidence": {
            "missing_discriminator": decision.evidence.missing_discriminator,
            "assertion_shape": decision.evidence.assertion_shape,
            "candidate_values": decision.evidence.candidate_values,
            "recommended_test": decision.evidence.recommended_test,
            "nearby_test_changed": decision.evidence.nearby_test_changed,
            "suppressed": decision.evidence.suppressed,
            "configured_off": decision.evidence.configured_off,
            "recommendation_calibration": calibration_json(&decision.evidence.recommendation_calibration),
            "mutation_calibration": calibration_json(&decision.evidence.mutation_calibration),
        }
    });
    if let Some(repair_route) = &decision.evidence.repair_route
        && let Some(evidence) = value.get_mut("evidence").and_then(Value::as_object_mut)
    {
        evidence.insert("repair_route".to_string(), json!(repair_route));
    }
    if !decision.evidence.verification_commands.is_empty()
        && let Some(evidence) = value.get_mut("evidence").and_then(Value::as_object_mut)
    {
        evidence.insert(
            "verification_commands".to_string(),
            json!(decision.evidence.verification_commands),
        );
    }
    if let Some(canonical_gap_id) = &decision.canonical_gap_id
        && let Some(object) = value.as_object_mut()
    {
        object.insert(
            "canonical_gap_id".to_string(),
            Value::String(canonical_gap_id.clone()),
        );
    }
    if let Some(check_gap_id) = &decision.check_gap_id
        && let Some(object) = value.as_object_mut()
    {
        object.insert(
            "check_gap_id".to_string(),
            Value::String(check_gap_id.clone()),
        );
    }
    if let Some(delta) = &decision.causal_delta
        && let Some(object) = value.as_object_mut()
    {
        insert_canonical_delta_fields(object, delta);
    }
    if let Some(gap_id) = &decision.gap_id
        && let Some(object) = value.as_object_mut()
    {
        object.insert("gap_id".to_string(), Value::String(gap_id.clone()));
    }
    if let Some(gap_kind) = &decision.gap_kind
        && let Some(object) = value.as_object_mut()
    {
        object.insert("gap_kind".to_string(), Value::String(gap_kind.clone()));
    }
    // Additive (issue #1934): present only on legacy fallback-only baseline
    // matches, so canonical-match and baseline-new decisions render
    // byte-identical to before the disclosure existed.
    if let Some(match_kind) = &decision.baseline_match_kind
        && let Some(object) = value.as_object_mut()
    {
        object.insert(
            "baseline_match_kind".to_string(),
            Value::String(match_kind.clone()),
        );
    }
    if let Some(policy_object) = value.get_mut("policy").and_then(Value::as_object_mut) {
        insert_optional_string(
            policy_object,
            "acknowledgement_id",
            decision.policy.acknowledgement_id.as_deref(),
        );
        insert_optional_string(
            policy_object,
            "acknowledgement_match_kind",
            decision.policy.acknowledgement_match_kind.as_deref(),
        );
        insert_optional_string(
            policy_object,
            "acknowledgement_actor",
            decision.policy.acknowledgement_actor.as_deref(),
        );
        insert_optional_string(
            policy_object,
            "acknowledgement_reason",
            decision.policy.acknowledgement_reason.as_deref(),
        );
        insert_optional_string(
            policy_object,
            "acknowledgement_expires_at",
            decision.policy.acknowledgement_expires_at.as_deref(),
        );
        insert_optional_string(
            policy_object,
            "acknowledgement_review_after",
            decision.policy.acknowledgement_review_after.as_deref(),
        );
        if let Some(global_scope) = decision.policy.acknowledgement_global_scope {
            policy_object.insert(
                "acknowledgement_global_scope".to_string(),
                Value::Bool(global_scope),
            );
        }
        insert_optional_string(
            policy_object,
            "acknowledgement_limitation",
            decision.policy.acknowledgement_limitation.as_deref(),
        );
    }
    value
}

pub(super) fn repair_route_json(route: &GateRepairRoute) -> Value {
    let repair_target = route.repair_target.as_ref().map(|target| match target {
        GateRepairTarget::RelatedTest { name, file, line } => json!({
            "kind": "related_test",
            "name": name,
            "file": file,
            "line": line,
        }),
        GateRepairTarget::Proposed {
            proposal_kind,
            file,
            owner,
        } => json!({
            "kind": "proposed",
            "proposal_kind": proposal_kind,
            "file": file,
            "owner": owner,
            "provenance": "producer_owned",
        }),
        GateRepairTarget::ProductionCaller { owner, file, line } => json!({
            "kind": "production_caller",
            "owner": owner,
            "file": file,
            "line": line,
        }),
    });
    let limitation = route.limitation.as_ref().map(|limitation| {
        json!({
            "kind": limitation.kind,
            "missing_fields": limitation.missing_fields,
            "detail": limitation.detail,
        })
    });
    let mut value = json!({
        "canonical_gap_id": route.canonical_gap_id,
        "seam_id": route.seam_id,
        "classification": route.classification,
        "changed_owner": route.changed_owner,
        "changed_behavior": route.changed_behavior,
        "missing_discriminator": route.missing_discriminator,
        "repair_target": repair_target,
        "test_intent": route.test_intent,
        "repair_command": route.repair_command,
        "verify_command": route.verify_command,
        "receipt_command": route.receipt_command,
        "inspection_command": route.inspection_command,
        "authority_boundary": route.authority_boundary,
        "limitation": limitation,
    });
    if let Some(command) = &route.analysis_outcome_command {
        value["analysis_outcome_command"] = Value::String(command.clone());
    }
    value
}

fn calibration_json(evidence: &CalibrationEvidence) -> Value {
    json!({
        "available": evidence.available,
        "outcome": evidence.outcome,
        "confidence_effect": evidence.confidence_effect,
    })
}

fn new_unsuppressed_json(nu: &NewUnsuppressed) -> Value {
    json!({
        "basis": nu.basis,
        "count": nu.count,
        "reason": nu.reason,
    })
}

fn push_decision_section(
    out: &mut String,
    title: &str,
    decisions: &[GateDecision],
    decision_value: &str,
) {
    let section = decisions
        .iter()
        .filter(|decision| decision.decision == decision_value)
        .collect::<Vec<_>>();
    if section.is_empty() {
        return;
    }
    out.push_str(&format!("## {title}\n\n"));
    for decision in section {
        out.push_str(&format!(
            "- {} {} — {}\n",
            decision_location(&decision.placement),
            inline_prose(decision.static_class.as_deref().unwrap_or("unknown")),
            inline_prose(&decision.gate_reason)
        ));
        if decision_shows_repair_route(decision) {
            push_optional_code(out, "Gap state", decision.gap_state.as_deref());
            push_optional_code(
                out,
                "Delta attribution",
                decision
                    .delta_attribution
                    .map(|attribution| attribution.as_str()),
            );
            push_repair_route(out, &decision.repair_route, decision.changed_line_anchored);
        }
    }
    out.push('\n');
}

fn push_repair_route(out: &mut String, route: &GateRepairRoute, changed_line_anchored: bool) {
    // A seam outside the PR's changed lines keeps its owner and behavior
    // visible but is not labeled changed (RIPR-SPEC-0012 placement).
    let (owner_label, behavior_label) = if changed_line_anchored {
        ("Changed owner", "Changed behavior")
    } else {
        ("Owner", "Behavior")
    };
    push_optional_code(out, "Gap", route.canonical_gap_id.as_deref());
    push_optional_code(out, "Seam", route.seam_id.as_deref());
    push_optional_code(out, "Classification", route.classification.as_deref());
    push_optional_code(out, owner_label, route.changed_owner.as_deref());
    push_optional_text(out, behavior_label, route.changed_behavior.as_deref());
    push_optional_text(
        out,
        "Why it remains open",
        route.missing_discriminator.as_deref(),
    );
    push_repair_target(out, route.repair_target.as_ref());
    // #3906 (F60-14): a carried repair start leads the route as one
    // transaction: start, the test to add, then the after phase, which runs
    // verify and writes the receipt. The low-level pair follows as the
    // manual alternative, labelled by the shared selector; without a start
    // it is labelled as running after the test edit. JSON is unchanged.
    let labels = ProofPathLabels::for_repair_start(route.repair_command.is_some());
    push_optional_code(out, "Start repair", route.repair_command.as_deref());
    push_optional_text(out, "Add", route_test_intent(route).as_deref());
    if route.repair_command.is_some() {
        out.push_str(&format!(
            "  - {REPAIR_AFTER_PHASE_LABEL}: {REPAIR_AFTER_PHASE_STEP}\n"
        ));
    }
    push_optional_code(
        out,
        "Analysis outcome for the receipt",
        route.analysis_outcome_command.as_deref(),
    );
    // `agent verify` compares two snapshots. A repair start takes them itself;
    // without one the reader has to, the first before the edit (#21180).
    let snapshots = route
        .verify_command
        .as_deref()
        .filter(|_| route.repair_command.is_none())
        .and_then(snapshot_commands_for_verify);
    if let Some((before, after)) = &snapshots {
        push_optional_code(out, "Snapshot before the test edit", Some(before));
        push_optional_code(out, "Snapshot after the test edit", Some(after));
    }
    push_optional_code(out, labels.verify, route.verify_command.as_deref());
    push_optional_code(out, labels.receipt, route.receipt_command.as_deref());
    push_optional_code(out, "Inspect", route.inspection_command.as_deref());
    out.push_str(&format!(
        "  - Boundary: {}\n",
        code_span(&route.authority_boundary)
    ));
    if let Some(limitation) = &route.limitation {
        out.push_str(&format!(
            "  - Repair route limitation: {}\n",
            code_span(limitation.kind)
        ));
        out.push_str(&format!(
            "  - Missing route fields: {}\n",
            code_span(&limitation.missing_fields.join(", "))
        ));
        out.push_str(&format!(
            "  - Limitation detail: {}\n",
            inline_prose(limitation.detail)
        ));
    }
}

fn push_repair_target(out: &mut String, target: Option<&GateRepairTarget>) {
    match target {
        Some(GateRepairTarget::RelatedTest { name, file, line }) => {
            out.push_str(&format!(
                "  - Near test: {} at {}\n",
                code_span(name),
                code_span(&format!("{file}:{line}"))
            ));
        }
        Some(GateRepairTarget::Proposed {
            proposal_kind,
            file,
            owner,
        }) => {
            out.push_str(&format!(
                "  - Proposed test: {} in {} (owner {})\n",
                code_span(proposal_kind),
                code_span(file),
                code_span(owner),
            ));
        }
        Some(GateRepairTarget::ProductionCaller { owner, file, line }) => {
            out.push_str(&format!("  - Production caller: {}", code_span(owner)));
            match (file.as_deref(), line) {
                (Some(file), Some(line)) => {
                    out.push_str(&format!(" at {}", code_span(&format!("{file}:{line}"))));
                }
                (Some(file), None) => {
                    out.push_str(&format!(" at {}", code_span(file)));
                }
                (None, Some(line)) => out.push_str(&format!(" at line `{line}`")),
                (None, None) => {}
            }
            out.push('\n');
        }
        None => {}
    }
}

/// The route's test intent for the Markdown `Add` line. With a carried
/// repair start the after phase runs verify, so the review card prompt's
/// closing low-level verify sentence would be a peer step; it is dropped
/// there. Any other intent renders unchanged.
fn route_test_intent(route: &GateRepairRoute) -> Option<String> {
    let intent = route.test_intent.as_deref()?;
    if route.repair_command.is_some()
        && let Some(stripped) = intent.strip_suffix(LLM_PROMPT_VERIFY_SENTENCE)
    {
        return Some(stripped.trim_end().to_string());
    }
    Some(intent.to_string())
}

fn push_optional_code(out: &mut String, label: &str, value: Option<&str>) {
    if let Some(value) = value {
        out.push_str(&format!("  - {label}: {}\n", code_span(value)));
    }
}

fn push_optional_text(out: &mut String, label: &str, value: Option<&str>) {
    if let Some(value) = value {
        out.push_str(&format!("  - {label}: {}\n", inline_prose(value)));
    }
}

/// Render the decision's source location for the Markdown report.
///
/// A decision does not always have a changed-line anchor: `path` and `line`
/// come from independent producer fallbacks and any combination is reachable.
/// The absent cases previously rendered as `<no path>:?`, which reads as a
/// broken renderer rather than as a decision that has no line to anchor on
/// (#2641). Each case now names the fact the renderer actually holds.
///
/// This states only what the placement contains. The *reason* a decision is
/// summary-only lives in `GateCandidate::summary_reason`, which is not carried
/// onto `GateDecision`; inferring it from an absent path here would be renderer
/// guesswork. The per-decision `gate_reason` already carries that explanation.
fn decision_location(placement: &GatePlacement) -> String {
    match (placement.path.as_deref(), placement.line) {
        (Some(path), Some(line)) => format!("{}:{}", inline_prose(path), line),
        (Some(path), None) => format!("{} (no line anchor)", inline_prose(path)),
        (None, Some(line)) => format!("(no file anchor):{line}"),
        (None, None) => "(no changed-line anchor)".to_string(),
    }
}

#[cfg(test)]
mod tests;
