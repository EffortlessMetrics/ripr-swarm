//! Render projected review comments, analysis scope and suppressions as Markdown.

use crate::agent::loop_commands::{display_path, shell_arg};
use crate::app::Mode;
use crate::output::markdown::{code_span, inline_prose};
use crate::output::review_comments::config_scope::config_scope_markdown;
use serde_json::Value;
use std::path::Path;

pub(super) fn render_review_comments_markdown_value(
    root: &Path,
    base: &str,
    head: &str,
    mode: &Mode,
    value: &Value,
    python_changed: bool,
) -> String {
    let summary = value.get("summary").and_then(Value::as_object);
    let comments = summary
        .and_then(|summary| summary.get("comments"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let summary_only = summary
        .and_then(|summary| summary.get("summary_only"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let suppressed = summary
        .and_then(|summary| summary.get("suppressed"))
        .and_then(Value::as_u64)
        .unwrap_or(0);

    let mut lines = vec![
        "# RIPR PR Guidance".to_string(),
        String::new(),
        format!("- root: {}", display_path(root)),
        format!("- base: {base}"),
        format!("- head: {head}"),
        format!("- mode: {}", mode.as_str()),
        format!("- line annotations: {comments}"),
        format!("- summary-only recommendations: {summary_only}"),
        format!("- suppressed recommendations: {suppressed}"),
    ];
    push_analysis_scope_summary(
        &mut lines,
        value.get("analysis_scope"),
        python_changed.then_some(base),
    );
    push_analysis_outcome_summary(&mut lines, value.get("analysis_outcome"));
    lines.push(String::new());
    lines.push(
        "Advisory static evidence only. RIPR does not edit source, generate tests, run mutation testing, or make CI blocking by default."
            .to_string(),
    );
    if value.get("status").and_then(Value::as_str) == Some("incomplete") {
        lines.push(
            "Incomplete producer input is not a clean or zero-finding result; follow the recovery route before relying on this guidance."
                .to_string(),
        );
    }
    lines.push(String::new());

    push_markdown_items(&mut lines, "Line Annotations", value.get("comments"));
    push_markdown_items(
        &mut lines,
        "Summary-Only Recommendations",
        value.get("summary_only"),
    );
    push_suppressed_items(&mut lines, value.get("suppressed"));
    lines.push(String::new());
    lines.join("\n")
}

fn push_analysis_outcome_summary(lines: &mut Vec<String>, outcome: Option<&Value>) {
    let Some(outcome) = outcome else {
        return;
    };
    let analysis_complete = outcome
        .get("analysis_complete")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let kind = outcome
        .get("outcome")
        .and_then(|value| value.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    lines.push(format!("- producer analysis outcome: {kind}"));
    lines.push(format!("- producer analysis complete: {analysis_complete}"));
    if let Some(limitations) = outcome
        .get("outcome")
        .and_then(|value| value.get("limitations"))
        .and_then(Value::as_array)
    {
        for limitation in limitations {
            let limitation_kind = limitation
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let recovery = limitation
                .get("recovery")
                .and_then(|value| value.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            lines.push(format!(
                "- producer limitation: {limitation_kind}; recovery: {recovery}"
            ));
        }
    }
}

pub(super) fn push_markdown_items(lines: &mut Vec<String>, heading: &str, value: Option<&Value>) {
    lines.push(format!("## {heading}"));
    lines.push(String::new());
    let items = value.and_then(Value::as_array);
    let Some(items) = items.filter(|items| !items.is_empty()) else {
        lines.push("- None.".to_string());
        lines.push(String::new());
        return;
    };

    for item in items {
        let seam_id = string_field(item, "seam_id")
            .or_else(|| string_field(item, "gap_id"))
            .unwrap_or("unknown");
        let reason = string_field(item, "reason").unwrap_or("No reason available.");
        let source_location = markdown_source_location(item);
        let state = string_field(item, "gap_state")
            .or_else(|| string_field(item, "grip_class"))
            .unwrap_or("unknown");
        let command = item
            .get("llm_guidance")
            .and_then(|guidance| string_field(guidance, "command"))
            .unwrap_or("ripr agent brief --root . --seam-id <id> --json");
        lines.push(format!(
            "- {} @ {}: {}",
            code_span(seam_id),
            code_span(&source_location),
            inline_prose(reason)
        ));
        let canonical_gap_id = string_field(item, "canonical_gap_id")
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("null");
        lines.push(format!(
            "  - canonical_gap_id: {}",
            code_span(canonical_gap_id)
        ));
        if let Some(attribution) = string_field(item, "delta_attribution") {
            lines.push(format!("  - delta_attribution: {}", code_span(attribution)));
        }
        lines.push(format!("  - state: {}", code_span(state)));
        if let Some(route) = repair_route_kind(item) {
            lines.push(format!("  - repair_route: {}", code_span(route)));
        }
        if let Some(route) = string_field(item, "limitation_route") {
            lines.push(format!("  - limitation_route: {}", code_span(route)));
        }
        if let Some(target) = item.get("navigation_only_target") {
            push_navigation_only_target_markdown(lines, target);
        }
        if source_location == "unknown:unknown" {
            lines.push(
                "  - limitation: `source_location_unresolved`; repair_route: `analysis/source-location-resolution`"
                    .to_string(),
            );
        }
        push_markdown_command(lines, "command", command);
        if let Some(guidance) = item.get("llm_guidance")
            && let Some(outcome) = string_field(guidance, "analysis_outcome_command")
        {
            push_markdown_command(lines, "analysis_outcome_command", outcome);
            if let Some(verify) = string_field(guidance, "verify_command") {
                push_markdown_command(lines, "verify_command", verify);
            }
            if let Some(receipt) = string_field(item, "receipt_command") {
                push_markdown_command(lines, "receipt_command", receipt);
            }
        }
    }
    lines.push(String::new());
}

/// One card command line plus its PowerShell pair from the shared translator
/// (#15378 put these cards under `--root`, where the paste harness reads them).
/// No pair when PowerShell runs the Bash spelling unchanged.
fn push_markdown_command(lines: &mut Vec<String>, label: &str, command: &str) {
    lines.push(format!("  - {label}: {}", code_span(command)));
    if let Some(form) = crate::output::markdown::powershell_text_variant(command) {
        lines.push(format!("  - {label} (PowerShell): {}", code_span(&form)));
    }
}

fn push_navigation_only_target_markdown(lines: &mut Vec<String>, target: &Value) {
    let location = markdown_location_from_fields(
        target.get("file").and_then(Value::as_str),
        target.get("line").and_then(Value::as_u64),
    );
    let language = string_field(target, "language").unwrap_or("external");
    let ready = target
        .get("repair_packet_ready")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    lines.push(format!(
        "  - navigation_only_target: {} ({language}; repair_packet_ready={ready})",
        code_span(&location)
    ));
    if let Some(test_name) = string_field(target, "test_name") {
        lines.push(format!("  - external_observer: {}", code_span(test_name)));
    }
}

pub(super) fn push_analysis_scope_summary(
    lines: &mut Vec<String>,
    value: Option<&Value>,
    python_base: Option<&str>,
) {
    let Some(scope) = value.and_then(Value::as_object) else {
        return;
    };
    let scope_name = scope
        .get("scope")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let run_status = scope
        .get("run_status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let considered = scope
        .get("production_files_considered")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let classified = scope
        .get("classified_seams_considered")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total_production = scope
        .get("total_production_files")
        .and_then(Value::as_u64)
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".to_string());
    lines.push(format!("- analysis scope: `{scope_name}`"));
    lines.push(format!("- run status: `{run_status}`"));
    lines.push(format!(
        "- scoped production files: {considered}/{total_production}"
    ));
    lines.push(format!("- classified seams considered: {classified}"));
    if let Some(rows) = scope.get("excluded_languages").and_then(Value::as_array) {
        for row in rows {
            if let (Some(language), Some(status)) =
                (row["language"].as_str(), row["status"].as_str())
            {
                lines.push(format!("- excluded language: {language} ({status})"));
            }
        }
    }
    if let Some(unevaluated) = scope.get("unevaluated_seams").and_then(Value::as_u64) {
        lines.push(format!(
            "- scoped seams not evaluated: {unevaluated} (changed-line seams filled every review slot)"
        ));
    }
    if let Some(stopped) = scope.get("budget_stopped_seams").and_then(Value::as_u64) {
        lines.push(format!(
            "- scoped seams not evaluated: {stopped} (the review budget ran out; only seams on \
             changed lines and in changed owner functions are listed, so this is not an all-clear \
             for related-test or same-file seams)"
        ));
    }
    lines.extend(value.map(config_scope_markdown).unwrap_or_default());
    if let Some(absent) = scope
        .get("absent_changed_files")
        .and_then(Value::as_array)
        .filter(|files| !files.is_empty())
    {
        let listed = absent
            .iter()
            .filter_map(Value::as_str)
            .map(code_span)
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "- limitation: `changed_file_absent_from_worktree`; dropped file(s): {listed}"
        ));
        lines.push(
            "- repair: check out the missing file, or disable sparse checkout for it, then re-run"
                .to_string(),
        );
    }
    if let Some(declined) = scope
        .get("parser_declined_files")
        .and_then(Value::as_array)
        .filter(|files| !files.is_empty())
    {
        let listed = declined
            .iter()
            .filter_map(Value::as_str)
            .map(code_span)
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "- limitation: `parser_declined_files`; no seams were extracted from: {listed}, so a baselined gap in them is not evaluated, not resolved"
        ));
        lines.push(
            "- repair: split the file below the Rust parse budget, fix the parse error or save it as UTF-8, then re-run"
                .to_string(),
        );
    }
    if let Some(base) = python_base {
        lines.push(
            "- Python changes receive no line annotations because base/head review annotates Rust seams only. For advisory Python analysis, run the following command from the reviewed workspace root with the head revision checked out and Python preview enabled."
                .to_string(),
        );
        push_markdown_command(
            lines,
            "Python preview",
            &format!("ripr check --root . --base {} --committed", shell_arg(base)),
        );
        if considered == 0 {
            return;
        }
    }
    if let (Some(limitation), Some(route)) = (
        scope.get("limitation").and_then(Value::as_str),
        scope.get("repair_route").and_then(Value::as_str),
    ) {
        lines.push(format!(
            "- limitation: `{limitation}`; repair_route: `{route}`"
        ));
    }
}

fn markdown_source_location(item: &Value) -> String {
    if let Some(source) = item.get("source_location").and_then(Value::as_object) {
        return markdown_location_from_fields(
            source.get("file").and_then(Value::as_str),
            source.get("line").and_then(Value::as_u64),
        );
    }
    if let Some(seam) = item.get("seam").and_then(Value::as_object) {
        return markdown_location_from_fields(
            seam.get("file").and_then(Value::as_str),
            seam.get("line").and_then(Value::as_u64),
        );
    }
    if let Some(placement) = item.get("placement").and_then(Value::as_object) {
        return markdown_location_from_fields(
            placement.get("path").and_then(Value::as_str),
            placement.get("line").and_then(Value::as_u64),
        );
    }
    "unknown:unknown".to_string()
}

fn markdown_location_from_fields(file: Option<&str>, line: Option<u64>) -> String {
    let file = file
        .map(str::trim)
        .filter(|file| !file.is_empty())
        .unwrap_or("unknown");
    let line = line
        .map(|line| line.to_string())
        .unwrap_or_else(|| "unknown".to_string());
    format!("{file}:{line}")
}

fn repair_route_kind(item: &Value) -> Option<&str> {
    item.get("repair_card")
        .and_then(|card| card.get("repair_route"))
        .and_then(|route| string_field(route, "route_kind"))
}

fn push_suppressed_items(lines: &mut Vec<String>, value: Option<&Value>) {
    lines.push("## Suppressed".to_string());
    lines.push(String::new());
    let items = value.and_then(Value::as_array);
    let Some(items) = items.filter(|items| !items.is_empty()) else {
        lines.push("- None.".to_string());
        return;
    };
    for item in items {
        let seam_id = string_field(item, "seam_id")
            .or_else(|| string_field(item, "gap_id"))
            .unwrap_or("unknown");
        let reason = string_field(item, "reason").unwrap_or("unknown");
        // A policy suppression names its entry in `message`; show it so the
        // reader can see which entry silenced the seam (#13895).
        let detail = match string_field(item, "message") {
            Some(message)
                if matches!(
                    reason,
                    super::SUPPRESSED_BY_POLICY_REASON | super::UNAVAILABLE_TYPESCRIPT_PACKAGE_ROOT
                ) =>
            {
                format!("{reason} ({message})")
            }
            // #21204: a full card under `summary_cap` was cut from the lists
            // above for space only. The gate judges it like a listed item,
            // so it must not read as silenced.
            _ if reason == "summary_cap" && string_field(item, "grip_class").is_some() => {
                let place = item
                    .get("placement")
                    .and_then(Value::as_object)
                    .and_then(|placement| {
                        Some(format!(
                            " at {}:{}",
                            placement.get("path").and_then(Value::as_str)?,
                            placement.get("line").and_then(Value::as_u64)?
                        ))
                    })
                    .unwrap_or_default();
                format!(
                    "{reason} (not suppressed: past the review list limit{place}; `ripr gate` still judges it)"
                )
            }
            _ => reason.to_string(),
        };
        lines.push(format!(
            "- {}: {}",
            code_span(seam_id),
            inline_prose(&detail)
        ));
    }
}

fn string_field<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
    value.get(field).and_then(Value::as_str)
}
