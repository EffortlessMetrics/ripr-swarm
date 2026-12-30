//! Build the selected gap repair and explain the static evidence behind it.

use super::ledger_commands::{regenerate_gap_ledger_command, static_recheck_command};
use super::options::FirstPrOptions;
use super::{
    TopGapSelection, command_like_path, first_string_array_item, is_receipt_write_command,
    selected_receipt_path, string_from_sources, string_path, u64_from_sources,
};
use crate::agent::loop_commands::shell_arg;
use crate::app::receipt::receipt_path_in;
use crate::domain::EvidenceState;
use crate::output::gap_decision_ledger::projection_eligible_from_value;
use crate::output::path::human_path;
use crate::output::receipt_lifecycle::receipt_lifecycle_state;
use crate::output::receipt_write::receipt_write_command;
use serde_json::Value;
use std::path::Path;

pub(super) fn is_first_run_repairable_gap(record: &&Value) -> bool {
    first_pr_language_is_supported(record)
        && string_path(record, &["scope"]).is_some_and(|value| value == "pr_local")
        && string_path(record, &["gap_state"])
            .is_some_and(|value| value == EvidenceState::Actionable.as_str())
        && string_path(record, &["repairability"]).is_some_and(|value| value == "repairable")
        && string_path(record, &["policy_state"])
            .is_some_and(|value| value == "new" || value == "reintroduced")
        && record.get("repair_route").is_some()
        && first_string_array_item(record, &["verification_commands"]).is_some()
        && (!matches!(
            (
                string_path(record, &["language"]).as_deref(),
                string_path(record, &["language_status"]).as_deref(),
            ),
            (Some("python"), Some("preview"))
        ) || projection_eligible_from_value(record, "agent_packet"))
}

pub(super) fn first_pr_language_is_supported(record: &Value) -> bool {
    matches!(
        (
            string_path(record, &["language"]).as_deref(),
            string_path(record, &["language_status"]).as_deref(),
        ),
        (Some("rust"), Some("stable"))
            | (Some("python"), Some("preview"))
            | (Some("typescript"), Some("preview"))
            | (Some("javascript"), Some("preview"))
    )
}

pub(super) fn top_gap_from_record(
    record: &Value,
    gap_ledger: &Value,
    root: &Path,
    options: &FirstPrOptions,
) -> TopGapSelection {
    let repair_route = record.get("repair_route");
    let anchor = record.get("anchor");
    let gap_id = string_path(record, &["gap_id"]).unwrap_or_else(|| "unknown-gap".to_string());
    let kind = string_path(record, &["kind"]).unwrap_or_else(|| "Unknown".to_string());
    let language = string_path(record, &["language"]);
    let language_status = string_path(record, &["language_status"]);
    let changed_behavior = string_from_sources(&[
        (repair_route, &["changed_behavior"]),
        (Some(record), &["changed_behavior"]),
    ]);
    let verify_command = first_string_array_item(record, &["verification_commands"])
        .unwrap_or_else(|| regenerate_gap_ledger_command(root, options));
    let ledger_receipt_command = string_path(record, &["receipt_command"]);
    let ledger_receipt_or_path_command = command_like_path(record, &["receipt_command_or_path"]);
    let ledger_command = ledger_receipt_command
        .map(|command| (command, "gap_ledger.receipt_command"))
        .or_else(|| {
            ledger_receipt_or_path_command
                .map(|command| (command, "gap_ledger.receipt_command_or_path"))
        });
    let canonical_gap_id_for_receipt =
        string_path(record, &["canonical_gap_id"]).unwrap_or_else(|| gap_id.clone());
    let receipt_path = selected_receipt_path(
        record,
        ledger_command.as_ref().map(|(command, _)| command.as_str()),
    )
    .unwrap_or_else(|| {
        human_path(&receipt_path_in(
            Path::new(&options.receipts_dir),
            &canonical_gap_id_for_receipt,
        ))
    });
    let (receipt_command, receipt_command_source) = match ledger_command {
        Some((command, source)) => (command, source.to_string()),
        None => (
            receipt_write_command(
                &canonical_gap_id_for_receipt,
                &verify_command,
                Some(&receipt_path),
            ),
            "first_pr.default_receipt_write_command".to_string(),
        ),
    };
    let command_context = crate::output::markdown::selected_nested_verify_command_context(
        root,
        record,
        &verify_command,
        &receipt_command,
    );
    let static_recheck_command = if is_receipt_write_command(&receipt_command) {
        static_recheck_command(gap_ledger, root, options)
    } else {
        None
    };
    let (recommended_repair_command, repair_start_withheld) =
        match recommended_gap_repair_command(record, gap_ledger, options) {
            Some(command) => match subdirectory_root_refusal(options) {
                Some(reason) => (None, Some(reason)),
                None => (Some(command), None),
            },
            None => (None, None),
        };
    let repair_route_kind = string_from_sources(&[(repair_route, &["route_kind"])])
        .unwrap_or_else(|| "RepairRouteUnavailable".to_string());
    let target_file = string_from_sources(&[(repair_route, &["target_file"])]);
    let related_test = string_from_sources(&[(repair_route, &["related_test"])]);
    let suggested_assertion = string_from_sources(&[(repair_route, &["assertion_shape"])]);
    let missing_discriminator = if matches!(
        language.as_deref(),
        Some("python" | "typescript" | "javascript")
    ) {
        string_from_sources(&[
            (repair_route, &["missing_discriminator"]),
            (Some(record), &["missing_discriminator"]),
        ])
    } else {
        None
    }
    .unwrap_or_else(|| missing_discriminator_for_gap(&kind, suggested_assertion.as_deref()));
    let first_python_test = agent_packet_reason(record).as_deref()
        == Some(crate::output::gap_decision_ledger::PYTHON_NEW_FUNCTION_TEST);
    TopGapSelection {
        gap_id: gap_id.clone(),
        canonical_gap_id: string_path(record, &["canonical_gap_id"]),
        language: language.clone(),
        language_status: language_status.clone(),
        kind: kind.clone(),
        source_artifact: options.gap_ledger.clone(),
        changed_behavior,
        current_evidence_strength: if first_python_test {
            "Static evidence found no Python test that calls the new function.".to_string()
        } else {
            current_evidence_strength_for_gap(&kind, language.as_deref())
        },
        missing_discriminator,
        focused_proof_intent: new_python_test_intent(
            record,
            target_file.as_deref(),
            suggested_assertion.as_deref(),
            related_test.as_deref(),
        )
        .unwrap_or_else(|| {
            focused_proof_intent(
                &repair_route_kind,
                target_file.as_deref(),
                suggested_assertion.as_deref(),
                related_test.as_deref(),
            )
        }),
        why: if first_python_test {
            "The change adds this function, and nothing in the workspace calls it.".to_string()
        } else {
            why_for_gap(&kind, language.as_deref())
        },
        repair_route: repair_route_kind,
        target_file,
        related_test,
        suggested_assertion,
        anchor_file: string_from_sources(&[(anchor, &["file"])]),
        anchor_line: u64_from_sources(&[(anchor, &["line"])]),
        anchor_owner: string_from_sources(&[(anchor, &["owner"])]),
        dedupe_fingerprint: string_from_sources(&[(anchor, &["dedupe_fingerprint"])]),
        analysis_outcome_command: None,
        verify_command,
        receipt_command,
        command_context: Some(command_context),
        receipt_path: Some(receipt_path),
        receipt_command_source,
        receipt_state: string_path(record, &["receipt", "state"])
            .or_else(|| string_path(record, &["receipt", "movement"]))
            .map(|state| receipt_lifecycle_state(Some(&state))),
        static_limit_kind: string_path(record, &["static_limit_kind"]),
        static_limit_detail: string_path(record, &["static_limit_detail"]),
        repair_command: None,
        static_recheck_command,
        recommended_repair_command,
        repair_start_withheld,
        agent_packet_command: Some(format!(
            "ripr agent packet --root {} --gap-ledger {} --gap-id {} --json > {}",
            shell_arg(&options.command_root()),
            options.anchored_arg(&options.gap_ledger),
            shell_arg(&gap_id),
            // Issue #3872: the shell redirect anchors at --root like every
            // other funnel redirect, so the pasted packet command reproduces
            // the validated write location from any working directory (and
            // the derived PowerShell WriteAllText form inherits the anchor).
            options.anchored_arg(&options.agent_packet)
        )),
    }
}

/// The gap-bound start `ripr check` recommends for a Python/TypeScript gap
/// (#10709), so `first-pr` and `check` name one route. The ledger record is
/// parsed back into the typed `GapRecord` and judged by the shared
/// `validate_agent_gap_record_packet`; nothing is decided here. A record that
/// does not parse, has no canonical gap id, is another language, or fails the
/// validator yields `None` and keeps the by-hand route alone. The command is
/// spelled as `check` spells it (`--base`, `--root`, `--phase before`). This
/// judges the ledger record and the ledger's recorded analysis outcome. Unlike
/// `check`, first-pr cannot see the working tree, so it does not decide
/// whether the start is currently available: the start itself still refuses a
/// dirty tree, and the rendered text says to commit first.
pub(super) fn recommended_gap_repair_command(
    record: &Value,
    gap_ledger: &Value,
    options: &FirstPrOptions,
) -> Option<String> {
    use crate::output::agent_seam_packets::validate_agent_gap_record_packet;
    use crate::output::gap_decision_ledger::GapRecord;
    let language = string_path(record, &["language"])?;
    if !matches!(language.as_str(), "python" | "typescript" | "javascript") {
        return None;
    }
    if string_path(record, &["gap_state"]).as_deref() != Some(EvidenceState::Actionable.as_str()) {
        return None;
    }
    if options.base.trim().is_empty() {
        return None;
    }
    // `check` withholds the start unless the producing run's analysis was
    // complete (`gap_bound_route`); the ledger carries that outcome, so read
    // it through the same predicate. Missing or incomplete fails closed, and
    // so does a bounded run (`run_limitations`).
    let outcome = gap_ledger.get("analysis_outcome");
    let analysis_complete = outcome
        .and_then(|value| value.get("analysis_complete"))
        .and_then(Value::as_bool);
    let document_complete = outcome
        .and_then(|value| value.get("document_complete"))
        .and_then(Value::as_bool);
    if !crate::agent::artifact::check_findings_outcome_is_complete(
        analysis_complete,
        document_complete,
    ) || gap_ledger
        .get("run_limitations")
        .and_then(Value::as_array)
        .is_some_and(|limits| !limits.is_empty())
    {
        return None;
    }
    // A canonical gap id shared by two records is ambiguous; `check` refuses
    // it for Python, so refuse it here for every language.
    let canonical = string_path(record, &["canonical_gap_id"])?;
    let sharing = gap_ledger
        .get("records")
        .and_then(Value::as_array)
        .map_or(0, |records| {
            records
                .iter()
                .filter(|other| {
                    string_path(other, &["canonical_gap_id"]).as_deref() == Some(canonical.as_str())
                })
                .count()
        });
    if sharing > 1 {
        return None;
    }
    let typed: GapRecord = serde_json::from_value(record.clone()).ok()?;
    if typed.canonical_gap_id.trim().is_empty() {
        return None;
    }
    validate_agent_gap_record_packet(&typed).ok()?;
    Some(format!(
        "ripr agent repair --gap-id {} --base {} --root {} --phase before",
        shell_arg(&typed.canonical_gap_id),
        shell_arg(&options.base),
        shell_arg(&options.command_root())
    ))
}

/// The `ripr check` refusal for a root below the exact Git top-level (#15488).
/// `ripr agent repair` refuses such a root before writing anything, so
/// first-pr names that top-level instead of printing a start that cannot run.
/// `None` at the top-level itself or when Git cannot place the root.
fn subdirectory_root_refusal(options: &FirstPrOptions) -> Option<String> {
    let top = crate::edit_cage::exact_git_top_level_above(Path::new(&options.root))?;
    Some(
        crate::app::RepairRouteRefusal::SubdirectoryRoot {
            top_level: crate::agent::loop_commands::root_path_display(&top),
        }
        .advisory("ripr check"),
    )
}

/// The TypeScript-family wording, with JavaScript named for JavaScript records.
fn current_evidence_strength_for_gap(kind: &str, language: Option<&str>) -> String {
    if language == Some("javascript") {
        return current_evidence_strength_for_gap_inner(kind, Some("typescript"))
            .replace("TypeScript", "JavaScript");
    }
    current_evidence_strength_for_gap_inner(kind, language)
}

fn current_evidence_strength_for_gap_inner(kind: &str, language: Option<&str>) -> String {
    match (language, kind) {
        (Some("python"), "MissingBoundaryAssertion")
        | (Some("python"), "MissingValueAssertion")
        | (Some("python"), "MissingErrorDiscriminator") => {
            "Static evidence found related Python test context, but the current proof is weak because the discriminator is missing.".to_string()
        }
        (Some("python"), "MissingSideEffectObserver") => {
            "Static evidence found related Python test context, but the current proof does not observe the changed output or side effect.".to_string()
        }
        (Some("typescript"), "MissingBoundaryAssertion")
        | (Some("typescript"), "MissingValueAssertion")
        | (Some("typescript"), "MissingErrorDiscriminator") => {
            "Static evidence found related TypeScript test context, but the current proof is weak because the discriminator is missing.".to_string()
        }
        (Some("typescript"), "MissingSideEffectObserver") => {
            "Static evidence found related TypeScript test context, but the current proof does not observe the changed output or side effect.".to_string()
        }
        (_, "MissingBoundaryAssertion")
        | (_, "MissingValueAssertion")
        | (_, "MissingErrorDiscriminator") => {
            "Static evidence found related Rust test context, but the current proof is weak because the discriminator is missing.".to_string()
        }
        (_, "MissingOutputContract") => {
            "Static evidence found changed user-facing output, but no checked output or golden proof is attached.".to_string()
        }
        _ => {
            let language_label = match language {
                Some("python") => "preview Python",
                Some("typescript") => "preview TypeScript",
                Some("rust") | None => "stable Rust",
                Some(other) => other,
            };
            format!(
                "The gap ledger marked this PR-local {language_label} gap as actionable and repairable; no runtime proof is claimed."
            )
        }
    }
}

fn missing_discriminator_for_gap(kind: &str, suggested_assertion: Option<&str>) -> String {
    match kind {
        "MissingBoundaryAssertion" => {
            "Equality-boundary assertion for the changed behavior.".to_string()
        }
        "MissingOutputContract" => {
            "Checked output or golden proof for the changed text.".to_string()
        }
        "MissingValueAssertion" => "Exact value assertion for the changed behavior.".to_string(),
        "MissingErrorDiscriminator" => {
            "Error discriminator assertion for the changed behavior.".to_string()
        }
        _ => suggested_assertion
            .map(|assertion| {
                format!(
                    "Assertion or output proof shaped as {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| {
                "Specific assertion or output proof that observes the changed behavior.".to_string()
            }),
    }
}

fn agent_packet_reason(record: &Value) -> Option<String> {
    string_path(
        record,
        &["projection_eligibility", "agent_packet", "reason"],
    )
}

/// The repair of a changed Python `raise` no test checks, or of a new function
/// no test calls: a new test, with the one beside it left as it is (#22006,
/// #21206).
fn new_python_test_intent(
    record: &Value,
    target_file: Option<&str>,
    suggested_assertion: Option<&str>,
    related_test: Option<&str>,
) -> Option<String> {
    let reason = agent_packet_reason(record)?;
    use crate::output::gap_decision_ledger::{PYTHON_NEW_ERROR_TEST, PYTHON_NEW_FUNCTION_TEST};
    if ![PYTHON_NEW_ERROR_TEST, PYTHON_NEW_FUNCTION_TEST].contains(&reason.as_str()) {
        return None;
    }
    let span = crate::output::markdown::code_span;
    Some(format!(
        "Add a new test beside {} in {}, which stays as it is: {}.",
        span(related_test?),
        span(target_file?),
        span(suggested_assertion?)
    ))
}

pub(super) fn focused_proof_intent(
    repair_route: &str,
    target_file: Option<&str>,
    suggested_assertion: Option<&str>,
    related_test: Option<&str>,
) -> String {
    let target = target_file
        .or(related_test)
        .map(|target| format!(" in {}", crate::output::markdown::code_span(target)))
        .unwrap_or_default();
    match repair_route {
        "AddOutputGolden" => suggested_assertion
            .map(|assertion| {
                format!(
                    "Add or update the output proof{target} so {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add or update the output proof{target}.")),
        "AddBoundaryAssertion" => suggested_assertion
            .map(|assertion| {
                format!(
                    "Add a focused boundary assertion{target}: {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add a focused boundary assertion{target}.")),
        "StrengthenExistingTest" => suggested_assertion
            .map(|assertion| {
                format!(
                    "Strengthen the existing related test{target}: {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Strengthen the existing related test{target}.")),
        "AddValueAssertion" => suggested_assertion
            .map(|assertion| {
                format!(
                    "Add a focused value assertion{target}: {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add a focused value assertion{target}.")),
        "AddErrorDiscriminator" => suggested_assertion
            .map(|assertion| {
                format!(
                    "Add a focused error-path assertion{target}: {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add a focused error-path assertion{target}.")),
        _ => suggested_assertion
            .map(|assertion| {
                format!(
                    "Add the focused proof{target}: {}.",
                    crate::output::markdown::code_span(assertion)
                )
            })
            .unwrap_or_else(|| format!("Add the focused proof{target}.")),
    }
}

/// The TypeScript-family wording, with JavaScript named for JavaScript records.
fn why_for_gap(kind: &str, language: Option<&str>) -> String {
    if language == Some("javascript") {
        return why_for_gap_inner(kind, Some("typescript")).replace("TypeScript", "JavaScript");
    }
    why_for_gap_inner(kind, language)
}

fn why_for_gap_inner(kind: &str, language: Option<&str>) -> String {
    match (language, kind) {
        (Some("python"), "MissingBoundaryAssertion") => {
            "A related Python test reaches this change, but no boundary discriminator was found for the changed behavior.".to_string()
        }
        (Some("python"), "MissingValueAssertion") => {
            "A related Python test reaches this change, but no exact value assertion was found for the changed behavior.".to_string()
        }
        (Some("python"), "MissingErrorDiscriminator") => {
            "A related Python test reaches this error path, but no error discriminator was found for the changed behavior.".to_string()
        }
        (Some("python"), "MissingSideEffectObserver") => {
            "A related Python test reaches this change, but no output or side-effect observer was found for the changed behavior.".to_string()
        }
        (Some("typescript"), "MissingBoundaryAssertion") => {
            "A related TypeScript test reaches this change, but no boundary discriminator was found for the changed behavior.".to_string()
        }
        (Some("typescript"), "MissingValueAssertion") => {
            "A related TypeScript test reaches this change, but no exact value assertion was found for the changed behavior.".to_string()
        }
        (Some("typescript"), "MissingErrorDiscriminator") => {
            "A related TypeScript test reaches this error path, but no error discriminator was found for the changed behavior.".to_string()
        }
        (Some("typescript"), "MissingSideEffectObserver") => {
            "A related TypeScript test reaches this change, but no output or side-effect observer was found for the changed behavior.".to_string()
        }
        (_, "MissingBoundaryAssertion") => {
            "A related Rust test reaches this change, but no equality-boundary assertion was found for the changed behavior.".to_string()
        }
        (_, "MissingOutputContract") => {
            "User-facing output changed, but the gap ledger did not find checked output or golden evidence for the changed text.".to_string()
        }
        (_, "MissingValueAssertion") => {
            "A related Rust test reaches this change, but no exact value assertion was found for the changed behavior.".to_string()
        }
        (_, "MissingErrorDiscriminator") => {
            "A related Rust test reaches this error path, but no error discriminator was found for the changed behavior.".to_string()
        }
        _ => {
            let language_label = match language {
                Some("python") => "preview Python",
                Some("typescript") => "preview TypeScript",
                Some("rust") | None => "stable Rust",
                Some(other) => other,
            };
            format!(
                "The gap ledger marked this PR-local {language_label} gap as repairable and policy-targeted."
            )
        }
    }
}
