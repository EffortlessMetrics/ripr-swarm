use super::{
    ProofPathLabels, RECEIPT_BOUNDARY_LABEL, RECEIPT_BOUNDARY_STEP, RECEIPT_STATUS_LABEL,
    REPAIR_AFTER_PHASE_LABEL, REPAIR_AFTER_PHASE_STEP, STATIC_EVIDENCE_BOUNDARY,
    STATIC_RECHECK_LABEL, receipt_status_step, string_path,
};
use crate::agent::loop_commands::display_path;
use crate::output::markdown::{
    PowershellForm, code_span, powershell_command, powershell_form, push_context_command,
    translated_form_claim, unchanged_form_claim,
};
use crate::output::start_here_state::{
    START_HERE_MANUAL_REVIEW_NEEDED, START_HERE_PREVIEW_LIMITED, normalize_start_here_output_state,
};
use serde_json::Value;
use std::path::Path;

pub(super) fn render_start_here_markdown_named(command: &str, packet: &Value) -> String {
    let selected = packet.get("selected").unwrap_or(&Value::Null);
    let state = string_path(selected, &["state"]).unwrap_or_else(|| "unknown".to_string());
    let mut out = String::new();
    out.push_str("# RIPR First PR Start Here\n\n");
    out.push_str("Status: advisory\n");
    out.push_str(&format!(
        "State: {}\n\n",
        packet
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
    ));

    // #7372: when preflight reports needs_attention (for example the
    // git_diff check on an empty `base..head`), a bare "stop on no-action"
    // headline contradicts it and can be vacuous; the headline must defer
    // to the preflight instead.
    let preflight_needs_attention =
        string_path(packet, &["preflight", "status"]).as_deref() == Some("needs_attention");
    match state.as_str() {
        "top_gap" => render_top_gap_markdown(selected, &mut out),
        "missing_artifact" => render_missing_artifact_markdown(command, selected, &mut out),
        "empty_diff" | "no_action" => {
            render_no_action_markdown(selected, preflight_needs_attention, &mut out);
        }
        "manual_review" => render_manual_review_markdown(selected, &mut out),
        _ => render_blocked_markdown(selected, &mut out),
    }

    render_preflight_markdown(command, packet, &mut out);

    out.push_str("\n## Artifacts\n\n");
    if let Some(artifacts) = packet.get("artifacts").and_then(Value::as_array) {
        for artifact in artifacts {
            let label = artifact
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("artifact");
            let path = artifact.get("path").and_then(Value::as_str).unwrap_or("");
            let status = artifact
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            out.push_str(&format!("- {label}: `{path}` ({status})\n"));
        }
    }

    out.push_str("\n## Authority\n\n");
    out.push_str(
        "This packet is advisory. Pass/fail authority remains with explicit gate-decision artifacts when configured.\n",
    );

    out.push_str("\n## Limits\n\n");
    if let Some(limits) = packet.get("limits").and_then(Value::as_array) {
        for limit in limits.iter().filter_map(Value::as_str) {
            out.push_str(&format!("- {limit}\n"));
        }
    }
    out
}

pub(super) fn start_here_cli_summary(
    command: &str,
    packet: &Value,
    json_path: &Path,
    markdown_path: &Path,
) -> String {
    let selected = packet.get("selected").unwrap_or(&Value::Null);
    let state = string_path(selected, &["state"]).unwrap_or_else(|| "unknown".to_string());
    let mut out = String::new();
    out.push_str(&format!("Start here: {}\n", display_path(markdown_path)));
    let label = if state == "manual_review" {
        "manual review needed"
    } else if matches!(
        selected["reason_code"].as_str(),
        Some("changed_gaps_without_repair_start" | "source_currentness_unavailable")
    ) {
        // Legacy `blocked_artifact` packets and preview currentness limits still
        // read as manual review on the CLI (#21854, #20681).
        "manual review needed"
    } else {
        cli_state_label(&state)
    };
    out.push_str(&format!("State: {label}\n"));
    // The snake_case `output_state` token stays in the JSON and Markdown packet
    // (#10696); the `State:` line above already says the same in words.
    if let Some(limit) = cli_evidence_limit(selected) {
        out.push_str(&format!("Evidence boundary: {limit}\n"));
    }
    // #7372: see render_no_action_markdown — a needs_attention preflight
    // gates the CLI "stop" phrasing the same way it gates the markdown.
    let preflight_needs_attention =
        string_path(packet, &["preflight", "status"]).as_deref() == Some("needs_attention");
    out.push_str(&format!(
        "Safe next action: {}\n",
        cli_safe_next_action(&state, selected, preflight_needs_attention)
    ));
    match state.as_str() {
        "top_gap" => {
            if let Some(kind) = string_path(selected, &["kind"]) {
                out.push_str(&format!("Top actionable gap: {}\n", sentence_case(&kind)));
            }
            if let Some(changed) = string_path(selected, &["changed_behavior"]) {
                out.push_str(&format!("Changed behavior: `{}`\n", changed.trim()));
            }
            if let Some(why) = string_path(selected, &["why"]) {
                out.push_str(&format!("Why this matters: {why}\n"));
            }
            if let Some(strength) = string_path(selected, &["current_evidence_strength"]) {
                out.push_str(&format!("Current evidence strength: {strength}\n"));
            }
            if let Some(discriminator) = string_path(selected, &["missing_discriminator"]) {
                out.push_str(&format!("Missing check: {discriminator}\n"));
            }
            if let Some(intent) = string_path(selected, &["focused_proof_intent"]) {
                out.push_str(&format!("Test to add: {intent}\n"));
            }
            // The carried review-card repair start (#3906) leads the proof
            // path; its before phase prints the after-phase command, which
            // runs verify and writes the receipt.
            let labels = proof_path_labels(selected);
            if let Some(command) = string_path(selected, &["repair_command"]) {
                let command = crate::output::evidence_record::displayed_repair_start(&command);
                out.push_str(&format!("Start repair: `{command}`\n"));
                out.push_str(&format!(
                    "{REPAIR_AFTER_PHASE_LABEL}: {REPAIR_AFTER_PHASE_STEP}\n"
                ));
            }
            if !push_context_command(
                &mut out,
                selected.get("command_context"),
                "verify",
                labels.verify,
            ) && let Some(command) = string_path(selected, &["verify_command"])
            {
                out.push_str(&format!("{}: `{command}`\n", labels.verify));
            }
            if let Some(command) = string_path(selected, &["receipt_command"]) {
                if !push_context_command(
                    &mut out,
                    selected.get("command_context"),
                    "receipt",
                    labels.receipt,
                ) {
                    out.push_str(&format!("{}: `{command}`\n", labels.receipt));
                }
                if let Some(step) = receipt_status_step(&command) {
                    out.push_str(&format!("{RECEIPT_STATUS_LABEL}: {step}\n"));
                }
            }
            if let Some(command) = string_path(selected, &["static_recheck_command"]) {
                push_recovery_command(&mut out, STATIC_RECHECK_LABEL, &command);
                out.push_str(&format!(
                    "{RECEIPT_BOUNDARY_LABEL}: {RECEIPT_BOUNDARY_STEP}\n"
                ));
            }
            if let Some(path) = string_path(selected, &["receipt_path"]) {
                out.push_str(&format!("Receipt path: `{path}`\n"));
            }
        }
        "missing_artifact" => {
            let artifact = selected.get("artifact").unwrap_or(&Value::Null);
            if let Some(label) = string_path(artifact, &["label"]) {
                let path =
                    string_path(artifact, &["path"]).unwrap_or_else(|| "unknown".to_string());
                out.push_str(&format!("Missing artifact: {label} at `{path}`\n"));
            }
            if let Some(command) = string_path(selected, &["regeneration_command"]) {
                push_recovery_command(&mut out, "Regeneration command", &command);
            }
            if let Some(line) = later_steps_line(command, selected) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        "empty_diff" | "no_action" => {
            if let Some(reason) = string_path(selected, &["reason"]) {
                out.push_str(&format!("Reason: {reason}\n"));
            }
        }
        "manual_review" => {
            if let Some(message) = string_path(selected, &["message"]) {
                out.push_str(&format!("Reason: {message}\n"));
            }
            if let Some(command) = string_path(selected, &["next_command"]) {
                push_recovery_command(&mut out, "Next command", &command);
            }
        }
        _ => {
            if let Some(message) = string_path(selected, &["message"]) {
                out.push_str(&format!("Recovery reason: {message}\n"));
            }
            if let Some(command) = string_path(selected, &["next_command"]) {
                push_recovery_command(&mut out, "Next command", &command);
            }
        }
    }
    out.push_str(&format!(
        "Artifacts: `{}`, `{}`\n",
        display_path(json_path),
        display_path(markdown_path)
    ));
    // The Markdown packet keeps the full boundary sentence (#10696); the screen
    // says the same in everyday words.
    out.push_str(
        "Note: ripr reads code; it does not run your tests. This is not proof your tests are good enough and not approval to merge.\n",
    );
    out
}

fn selected_output_state(selected: &Value, state: &str) -> String {
    string_path(selected, &["output_state"])
        .unwrap_or_else(|| expected_output_state_for_selected(state, selected).to_string())
}

pub(super) fn expected_output_state_for_selected(state: &str, selected: &Value) -> &'static str {
    if state == "manual_review" {
        START_HERE_MANUAL_REVIEW_NEEDED
    } else if state == "top_gap"
        && (string_path(selected, &["language_status"]).as_deref() == Some("preview")
            || selected
                .get("static_limit_kind")
                .and_then(Value::as_str)
                .is_some())
    {
        START_HERE_PREVIEW_LIMITED
    } else {
        normalize_start_here_output_state(state)
    }
}

fn cli_state_label(state: &str) -> &'static str {
    match state {
        "top_gap" => "top gap",
        "missing_artifact" => "missing artifact",
        "malformed_artifact" => "malformed artifact",
        "stale_artifact" => "stale evidence",
        "wrong_root" => "wrong root",
        "timeout" => "timeout partial",
        "empty_diff" => "empty diff",
        "no_action" => "no actionable gap",
        "manual_review" => "manual review needed",
        "blocked_artifact" => "blocked artifact",
        _ => "blocked artifact",
    }
}

fn cli_safe_next_action(state: &str, selected: &Value, preflight_needs_attention: bool) -> String {
    match state {
        "top_gap" => {
            let identity = string_path(selected, &["canonical_gap_id"])
                .or_else(|| string_path(selected, &["gap_id"]))
                .unwrap_or_else(|| "the selected gap".to_string());
            let intent = string_path(selected, &["focused_proof_intent"])
                .unwrap_or_else(|| "add one focused proof for the selected gap".to_string());
            match string_path(selected, &["recommended_repair_command"]) {
                // #10709: one recommended route, stated once; the by-hand
                // proof path below is the one named alternative.
                Some(command) => format!(
                    "repair one named gap `{identity}`: {intent} Recommended: start the repair with `{command}` (commit any uncommitted production change first; the start refuses otherwise); alternative, by hand: add the test yourself and use the verify and receipt commands below."
                ),
                None => match string_path(selected, &["repair_start_withheld"]) {
                    // #15488: name why no start is printed instead of
                    // silently dropping the recommendation.
                    Some(reason) => format!(
                        "repair one named gap `{identity}`: {intent} {}.",
                        capitalize_first(&reason)
                    ),
                    None => format!("repair one named gap `{identity}`: {intent}"),
                },
            }
        }
        "missing_artifact" => "regenerate the missing artifact before repair work".to_string(),
        "malformed_artifact" => "regenerate the malformed artifact before repair work".to_string(),
        "stale_artifact" => "refresh stale evidence before repair work".to_string(),
        "wrong_root" => "rerun from the matching workspace root before repair work".to_string(),
        "timeout" => "rerun with a bounded refresh command before repair work".to_string(),
        // #7372: with preflight at needs_attention (the usual empty-diff
        // case), "no repair action selected" is exactly wrong; defer to the
        // preflight and point at the real PR base.
        "empty_diff" if preflight_needs_attention => {
            "resolve the preflight needs-attention items before treating this conclusion as final; the printed base may not cover the work — pass the real PR base (for example `--base HEAD~1`)"
                .to_string()
        }
        "empty_diff" => {
            "no repair action selected; choose a head with changes or rerun after PR work"
                .to_string()
        }
        "no_action" if preflight_needs_attention => {
            "resolve the preflight needs-attention items before treating this conclusion as final; an empty or mis-scoped `base..head` diff makes a no-action headline vacuous"
                .to_string()
        }
        "no_action" => {
            "no repair action selected; inspect supporting evidence or rerun after relevant changes"
                .to_string()
        }
        "manual_review" => {
            "inspect the changed behavior and its tests with the diff check below".to_string()
        }
        "blocked_artifact" if selected["reason_code"] == "changed_gaps_without_repair_start" => "inspect the changed behavior and its tests with the diff check below".to_string(),
        "blocked_artifact" if selected["reason_code"] == "source_currentness_unavailable" => {
            if string_path(selected, &["next_command"]).is_some() {
                "read the findings with the check below; first-pr has no repair to hand you"
                    .to_string()
            } else {
                "read the findings by hand; first-pr has no repair to hand you".to_string()
            }
        }
        // The recovery reason below prints the message once.
        _ if string_path(selected, &["message"]).is_some()
            && string_path(selected, &["next_command"]).is_some() =>
        {
            "run the next command below; the recovery reason says why".to_string()
        }
        _ => string_path(selected, &["message"]).unwrap_or_else(|| {
            "resolve the blocked start-here state before repair work".to_string()
        }),
    }
}

fn cli_evidence_limit(selected: &Value) -> Option<String> {
    let language = string_path(selected, &["language"]);
    let status = string_path(selected, &["language_status"]);
    let static_limit = string_path(selected, &["static_limit_kind"]);
    let static_detail = string_path(selected, &["static_limit_detail"]);
    if status.as_deref() == Some("preview") {
        let language = language.unwrap_or_else(|| "preview language".to_string());
        let limit = static_limit.unwrap_or_else(|| "preview_limited".to_string());
        return Some(format!(
            "preview-limited evidence for `{language}`; static limit `{limit}` appears before repair language"
        ));
    }
    static_limit.map(|limit| {
        let detail = static_detail
            .map(|detail| format!(" ({detail})"))
            .unwrap_or_default();
        format!("static limit `{limit}`{detail}")
    })
}

fn render_preflight_markdown(invoked: &str, packet: &Value, out: &mut String) {
    let Some(preflight) = packet.get("preflight").and_then(Value::as_object) else {
        return;
    };
    out.push_str("\n## Preflight\n\n");
    let status = preflight
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let mode = preflight
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    out.push_str(&format!("Status: `{status}`\n"));
    out.push_str(&format!("Mode: `{mode}`\n"));
    let recovery_commands = preflight
        .get("recovery_commands")
        .and_then(Value::as_array)
        .filter(|commands| !commands.is_empty());
    if recovery_commands.is_none()
        && let Some(command) = preflight.get("next_command").and_then(Value::as_str)
    {
        out.push_str(&format!(
            "Next command: {}\n",
            markdown_code_or_text(command)
        ));
    }
    // The producer carries guidance and executable commands separately, so
    // quoting is never recovered from prose. Legacy JSON remains unchanged.
    if let Some(commands) = recovery_commands {
        if let Some(guidance) = preflight.get("recovery_guidance").and_then(Value::as_str) {
            out.push_str(&format!("Recovery: {guidance}\n"));
        }
        for (index, command) in commands.iter().filter_map(Value::as_str).enumerate() {
            out.push('\n');
            if command.contains(['\r', '\n']) {
                out.push_str(&format!(
                    "Recovery step {} unavailable: use a single-line root/ref alias and rerun {invoked}.\n",
                    index + 1
                ));
                continue;
            }
            let label = format!("Recovery step {}", index + 1);
            out.push_str(&format!("{label}:\n{}\n", code_span(command)));
            match powershell_form(command) {
                PowershellForm::Translated(line) => {
                    out.push_str(&format!("{label} (PowerShell):\n{}\n", code_span(&line)));
                    out.push_str(translated_form_claim());
                    out.push('\n');
                }
                PowershellForm::SameAsBash => {
                    out.push_str(unchanged_form_claim());
                    out.push('\n');
                }
                PowershellForm::Unavailable => {
                    let tail = if cfg!(windows) {
                        "use the printed form."
                    } else {
                        "use the Bash form. cmd.exe is not supported."
                    };
                    out.push_str(&format!(
                        "{}; {tail}\n",
                        crate::output::markdown::POWERSHELL_UNAVAILABLE_DISCLOSURE
                    ));
                }
            }
        }
    }
    out.push('\n');
    if let Some(checks) = preflight.get("checks").and_then(Value::as_array) {
        for check in checks {
            let label = check
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("check");
            let status = check
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let message = check.get("message").and_then(Value::as_str).unwrap_or("");
            out.push_str(&format!("- {label}: `{status}` - {message}\n"));
        }
    }
}

pub(super) fn markdown_code_or_text(value: &str) -> String {
    if value.contains('`') {
        value.to_string()
    } else {
        format!("`{value}`")
    }
}

fn render_top_gap_markdown(selected: &Value, out: &mut String) {
    out.push_str("## Start Here\n\n");
    out.push_str("- State: `top_gap`\n");
    out.push_str(&format!(
        "- Output state: `{}`\n",
        selected_output_state(selected, "top_gap")
    ));
    out.push_str(&format!(
        "- Safe next action: repair one named {}.\n",
        top_gap_language_label(selected)
    ));
    // #10709: the same single recommended route the CLI Safe next action names.
    if let Some(command) = string_path(selected, &["recommended_repair_command"]) {
        out.push_str(&format!("- Recommended repair start: `{command}`\n"));
        out.push_str(
            "- Commit any uncommitted production change first; the start refuses otherwise.\n",
        );
        out.push_str(
            "- Alternative, by hand: add the test yourself and use the verify and receipt commands below.\n",
        );
    } else if let Some(reason) = string_path(selected, &["repair_start_withheld"]) {
        out.push_str(&format!("- {}.\n", capitalize_first(&reason)));
    }
    let kind = selected
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("gap");
    out.push_str(&format!("- Top actionable gap: {}\n", sentence_case(kind)));
    if let Some(changed) = selected.get("changed_behavior").and_then(Value::as_str) {
        out.push_str(&format!(
            "- Changed behavior: {}\n",
            code_span(changed.trim())
        ));
    }
    if let Some(why) = selected.get("why").and_then(Value::as_str) {
        out.push_str(&format!("- Why this matters: {why}\n"));
    }
    if let Some(strength) = selected
        .get("current_evidence_strength")
        .and_then(Value::as_str)
    {
        out.push_str(&format!("- Current evidence strength: {strength}\n"));
    }
    if let Some(discriminator) = selected
        .get("missing_discriminator")
        .and_then(Value::as_str)
    {
        out.push_str(&format!("- Missing discriminator: {discriminator}\n"));
    }
    if let Some(intent) = selected.get("focused_proof_intent").and_then(Value::as_str) {
        out.push_str(&format!("- Focused proof intent: {intent}\n"));
        crate::output::placeholder_assertion::push_fill_in_note(out, "  ", intent);
    }
    let labels = proof_path_labels(selected);
    if let Some(command) = string_path(selected, &["repair_command"]) {
        let command = crate::output::evidence_record::displayed_repair_start(&command);
        out.push_str(&format!("- Start repair: `{command}`\n"));
        out.push_str(&format!(
            "- {REPAIR_AFTER_PHASE_LABEL}: {REPAIR_AFTER_PHASE_STEP}\n"
        ));
    }
    if let Some(command) = selected
        .get("analysis_outcome_command")
        .and_then(Value::as_str)
    {
        out.push_str(&format!(
            "- Analysis outcome for the receipt: `{command}`\n"
        ));
    }
    if !push_context_command(
        out,
        selected.get("command_context"),
        "verify",
        &format!("- {}", labels.verify),
    ) && let Some(command) = selected.get("verify_command").and_then(Value::as_str)
    {
        out.push_str(&format!("- {}: `{command}`\n", labels.verify));
    }
    if let Some(command) = selected.get("receipt_command").and_then(Value::as_str) {
        if !push_context_command(
            out,
            selected.get("command_context"),
            "receipt",
            &format!("- {}", labels.receipt),
        ) {
            out.push_str(&format!("- {}: `{command}`\n", labels.receipt));
        }
        if let Some(step) = receipt_status_step(command) {
            out.push_str(&format!("- {RECEIPT_STATUS_LABEL}: {step}\n"));
        }
    }
    if let Some(command) = selected
        .get("static_recheck_command")
        .and_then(Value::as_str)
    {
        push_recovery_command(out, &format!("- {STATIC_RECHECK_LABEL}"), command);
        out.push_str(&format!(
            "- {RECEIPT_BOUNDARY_LABEL}: {RECEIPT_BOUNDARY_STEP}\n"
        ));
    }
    if let Some(path) = selected.get("receipt_path").and_then(Value::as_str) {
        out.push_str(&format!("- Receipt path: `{path}`\n"));
    }
    out.push_str(&format!("- Boundary: {STATIC_EVIDENCE_BOUNDARY}\n\n"));
    out.push_str("Evidence boundary:\n");
    if let Some(gap_id) = selected.get("canonical_gap_id").and_then(Value::as_str) {
        out.push_str(&format!("- Canonical gap: {}\n", code_span(gap_id)));
    } else if let Some(gap_id) = selected.get("gap_id").and_then(Value::as_str) {
        out.push_str(&format!("- Gap: {}\n", code_span(gap_id)));
    }
    let language = selected
        .get("language")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let language_status = selected
        .get("language_status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    out.push_str(&format!("- Language: `{language}` ({language_status})\n"));
    if let Some(limit) = selected.get("static_limit_kind").and_then(Value::as_str) {
        out.push_str(&format!("- Static limit: `{limit}`\n"));
        if let Some(detail) = selected.get("static_limit_detail").and_then(Value::as_str) {
            out.push_str(&format!("  - {detail}\n"));
        }
    }
    let receipt_state = selected
        .get("receipt_state")
        .and_then(Value::as_str)
        .unwrap_or("receipt_missing");
    out.push_str(&format!("- Receipt state: `{receipt_state}`\n\n"));
    if let Some(why) = selected.get("why").and_then(Value::as_str) {
        out.push_str("Why this matters:\n");
        out.push_str(why);
        out.push_str("\n\n");
    }
    if let Some(repair) = selected.get("repair").and_then(Value::as_object) {
        out.push_str("Repair:\n");
        if let Some(route) = repair.get("route").and_then(Value::as_str) {
            out.push_str(&format!("- Route: `{route}`\n"));
        }
        if let Some(target) = repair.get("target_file").and_then(Value::as_str) {
            out.push_str(&format!("- Target: `{target}`\n"));
        }
        if let Some(assertion) = repair.get("suggested_assertion").and_then(Value::as_str) {
            out.push_str(&format!(
                "- Assertion: {}\n",
                crate::output::markdown::code_span(assertion)
            ));
            crate::output::placeholder_assertion::push_fill_in_note(out, "  ", assertion);
        }
        out.push('\n');
    }
    if let Some(command) = string_path(selected, &["repair_command"]) {
        let command = crate::output::evidence_record::displayed_repair_start(&command);
        push_shell_command_pair(out, "Start repair", &command, true);
        out.push_str(&format!(
            "{REPAIR_AFTER_PHASE_LABEL}: {REPAIR_AFTER_PHASE_STEP}\n\n"
        ));
    }
    if let Some(command) = selected
        .get("analysis_outcome_command")
        .and_then(Value::as_str)
    {
        push_shell_command_pair(out, "Analysis outcome for the receipt", command, true);
    }
    if push_context_command(
        out,
        selected.get("command_context"),
        "verify",
        labels.verify,
    ) {
        out.push_str("The first form is written for Bash; cmd.exe is not supported.\n\n");
    } else if let Some(command) = selected.get("verify_command").and_then(Value::as_str) {
        push_shell_command_pair(out, labels.verify, command, true);
    }
    let agent_packet_command = selected.get("agent_packet_command").and_then(Value::as_str);
    if let Some(command) = selected.get("receipt_command").and_then(Value::as_str) {
        // A review-card selection has no agent packet block, so the receipt
        // block closes the section without a trailing blank line.
        if push_context_command(
            out,
            selected.get("command_context"),
            "receipt",
            labels.receipt,
        ) {
            out.push_str("The first form is written for Bash; cmd.exe is not supported.\n");
            if agent_packet_command.is_some() {
                out.push('\n');
            }
        } else {
            push_shell_command_pair(out, labels.receipt, command, agent_packet_command.is_some());
        }
    }
    if let Some(command) = agent_packet_command {
        push_shell_command_pair(out, "Agent packet command", command, false);
    }
}

/// Labels for the selected gap's low-level verify and receipt commands,
/// through the shared selector (#3906).
fn proof_path_labels(selected: &Value) -> ProofPathLabels {
    ProofPathLabels::for_repair_start(string_path(selected, &["repair_command"]).is_some())
}

/// Present one generated start-here command for both shells (#2628).
///
/// The bash form stays authoritative and byte-identical; the PowerShell form
/// derives through the shared `powershell_command` translation (never a second
/// quoting implementation), and a compound command under-emits to the
/// availability disclosure instead of an invalid line; the closing line states
/// the cmd.exe boundary, which has no translation. `trailing_blank_line` is
/// false for the last block in the section so the following heading keeps a
/// single separating blank line.
fn push_shell_command_pair(
    out: &mut String,
    label: &str,
    command: &str,
    trailing_blank_line: bool,
) {
    out.push_str(&format!("{label}:\n"));
    out.push_str(&format!("`{command}`\n\n"));
    match powershell_form(command) {
        PowershellForm::Translated(line) => {
            out.push_str(&format!("{label} (PowerShell):\n"));
            out.push_str(&format!("`{line}`\n\n"));
            out.push_str(translated_form_claim());
            out.push('\n');
        }
        PowershellForm::SameAsBash => {
            out.push_str(unchanged_form_claim());
            out.push('\n');
        }
        PowershellForm::Unavailable => {
            out.push_str(&format!(
                "{}: `{command}`\n\n",
                crate::output::markdown::POWERSHELL_UNAVAILABLE_DISCLOSURE
            ));
            out.push_str(translated_form_claim());
            out.push('\n');
        }
    }
    if trailing_blank_line {
        out.push('\n');
    }
}

/// Append one funnel recovery command with its per-shell forms (#3870,
/// #7387).
///
/// When the shared translator rewrites the command for PowerShell (a real
/// `>` redirect or POSIX single-quote quoting becomes a guarded BOM-free
/// UTF-8 write), both forms print, each labeled for its shell: the Bash form
/// is no longer left unlabeled above a "(PowerShell)" variant, so a
/// top-to-bottom reader on stock Windows PowerShell is not handed a
/// `>`-redirect line their shell turns into UTF-16 output that downstream
/// readers reject. The Bash form always prints first, on every host: the
/// `(PowerShell)` label pairs the variant with the command line immediately
/// before it, which is a reader and paste-extractor contract asserted by
/// `crates/ripr/tests/printed_command_paste.rs`, so host-dependent
/// reordering would mis-paste the raw Bash form into PowerShell. Commands
/// that run unchanged in both shells stay unlabeled (a "(Bash)" label would
/// falsely claim shell-specific semantics), and untranslatable compounds
/// keep their numbered-step variant, with the Bash line labeled only when a
/// variant was actually emitted.
fn push_recovery_command(out: &mut String, label: &str, command: &str) {
    match powershell_command(command) {
        Some(line) if line != command => {
            let bash = format!("{label} (Bash): `{command}`");
            let powershell = format!("{label} (PowerShell): `{line}`");
            out.push_str(&format!("{bash}\n{powershell}\n"));
        }
        None => {
            let mut variant = String::new();
            push_compound_powershell_variant(&mut variant, label, command);
            if variant.is_empty() {
                out.push_str(&format!("{label}: `{command}`\n"));
            } else {
                let bash = format!("{label} (Bash): `{command}`");
                out.push_str(&format!("{bash}\n"));
                out.push_str(&variant);
            }
        }
        Some(_) => out.push_str(&format!("{label}: `{command}`\n")),
    }
}

/// Append numbered PowerShell steps for the canonical two-step `&&`
/// recovery bridge (default Python/TypeScript check-then-ledger route).
///
/// The shared translator rejects compound Bash as one line, but each half
/// is independently translatable. Halves render as ordered steps because
/// `;`-joining would rerun the second half after a first-half failure.
/// Anything that is not exactly two translatable halves under-emits (no
/// variant): a mis-split quoted `&&` or an untranslatable half fails one
/// of the per-half translations and the bash-only line stands alone.
fn push_compound_powershell_variant(out: &mut String, label: &str, command: &str) {
    let halves: Vec<&str> = command.split(" && ").collect();
    if halves.len() != 2 {
        return;
    }
    let (Some(first), Some(second)) =
        (powershell_command(halves[0]), powershell_command(halves[1]))
    else {
        return;
    };
    if first == halves[0] && second == halves[1] {
        return;
    }
    out.push_str(&format!("{label} (PowerShell 1/2): `{first}`\n"));
    out.push_str(&format!("{label} (PowerShell 2/2): `{second}`\n"));
}

pub(super) fn top_gap_language_label(selected: &Value) -> &'static str {
    match (
        string_path(selected, &["language"]).as_deref(),
        string_path(selected, &["language_status"]).as_deref(),
    ) {
        (Some("python"), Some("preview")) => "preview Python gap",
        (Some("typescript"), Some("preview")) => "preview TypeScript gap",
        (Some("javascript"), Some("preview")) => "preview JavaScript gap",
        (Some("rust"), Some("stable")) => "stable Rust gap",
        _ => "gap",
    }
}

fn needed_when_suffix(artifact: &Value) -> String {
    string_path(artifact, &["needed_when"])
        .map(|condition| format!(" (needed when {condition})"))
        .unwrap_or_default()
}

/// #11298: a fresh repo gets one next command, not the whole regeneration
/// chain. The later inputs are named without commands so the operator knows
/// they exist; rerunning first-pr prints each command when it becomes next.
/// The packet JSON keeps the full `also_missing` chain for machine readers.
fn later_steps_line(command: &str, selected: &Value) -> Option<String> {
    let names: Vec<String> = selected
        .get("also_missing")
        .and_then(Value::as_array)?
        .iter()
        .map(|artifact| {
            let label = string_path(artifact, &["label"])
                .unwrap_or_else(|| "Required artifact".to_string());
            format!("{label}{}", needed_when_suffix(artifact))
        })
        .collect();
    if names.is_empty() {
        return None;
    }
    Some(format!(
        "Later steps (rerun `ripr {command}` after the command above; it prints each next command): {}",
        names.join("; ")
    ))
}

fn render_missing_artifact_markdown(command: &str, selected: &Value, out: &mut String) {
    out.push_str("## Start Here\n\n");
    out.push_str("- State: `missing_artifact`\n");
    out.push_str(&format!(
        "- Output state: `{}`\n",
        selected_output_state(selected, "missing_artifact")
    ));
    out.push_str(
        "- Safe next action: regenerate the missing artifact before assigning repair work.\n",
    );
    let artifact = selected.get("artifact").unwrap_or(&Value::Null);
    let label = artifact
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("required artifact");
    let path = artifact.get("path").and_then(Value::as_str).unwrap_or("");
    out.push_str(&format!("- Missing artifact: {label}\n"));
    out.push_str(&format!("- Artifact path: `{path}`\n"));
    if let Some(command) = selected.get("regeneration_command").and_then(Value::as_str) {
        push_recovery_command(out, "- Regeneration command", command);
    }
    if let Some(line) = later_steps_line(command, selected) {
        out.push_str(&format!("- {line}\n"));
    }
}

fn render_no_action_markdown(selected: &Value, preflight_needs_attention: bool, out: &mut String) {
    out.push_str("## Start Here\n\n");
    let state = selected
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("no_action");
    out.push_str(&format!("- State: `{state}`\n"));
    out.push_str(&format!(
        "- Output state: `{}`\n",
        selected_output_state(selected, state)
    ));
    // #7372: preflight `needs_attention` (empty `base..head`, unavailable
    // git, ...) gates the "stop" language; a vacuous no-action headline must
    // not tell a newcomer they are done while preflight disagrees.
    if preflight_needs_attention {
        out.push_str(
            "- Safe next action: preflight below reports `needs_attention`; resolve it before treating this no-action conclusion as final — an empty or mis-scoped `base..head` diff makes the headline vacuous.\n",
        );
    } else {
        out.push_str(
            "- Safe next action: stop on no-action; refresh evidence only after relevant PR changes.\n",
        );
    }
    let reason = selected
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("No repairable PR-local Rust gap was selected.");
    out.push_str(&format!("- Reason: {reason}\n"));
    out.push_str("- Boundary: no actionable gap is not runtime, coverage, or mutation adequacy.\n");
}

fn render_manual_review_markdown(selected: &Value, out: &mut String) {
    out.push_str("## Start Here\n\n");
    out.push_str("- State: `manual_review`\n");
    out.push_str(&format!(
        "- Output state: `{}`\n",
        selected_output_state(selected, "manual_review")
    ));
    out.push_str("- Safe next action: inspect the changed behavior and its tests with the diff check below.\n");
    let message = selected
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Analysis finished; a person must review the finding before repair work.");
    out.push_str(&format!("- Reason: {message}\n"));
    if let Some(command) = selected.get("next_command").and_then(Value::as_str) {
        push_recovery_command(out, "- Next command", command);
    }
}

fn render_blocked_markdown(selected: &Value, out: &mut String) {
    out.push_str("## Start Here\n\n");
    let state = selected
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("blocked_artifact");
    out.push_str(&format!("- State: `{state}`\n"));
    out.push_str(&format!(
        "- Output state: `{}`\n",
        selected_output_state(selected, state)
    ));
    if selected.get("reason_code").and_then(Value::as_str) == Some("source_currentness_unavailable")
    {
        if selected
            .get("next_command")
            .and_then(Value::as_str)
            .is_some()
        {
            out.push_str("- Safe next action: inspect a fresh check of the selected workspace; do not infer no action while corpus currentness is unavailable.\n");
        } else {
            out.push_str("- Safe next action: establish a checkout at the selected head and inspect its intended analysis; do not infer no action while corpus currentness is unavailable.\n");
        }
    } else if selected.get("reason_code").and_then(Value::as_str)
        == Some("check_output_relative_root")
        && selected
            .get("next_command")
            .and_then(Value::as_str)
            .is_some()
    {
        // #17618: the next command is the JSON route first-pr will bind.
        out.push_str("- Safe next action: run the next command; it writes a check JSON with an absolute root and reruns first-pr on it.\n");
    } else if selected["reason_code"] == "changed_gaps_without_repair_start" {
        out.push_str("- Safe next action: inspect the changed behavior and its tests with the diff check below.\n");
    } else {
        out.push_str(
            "- Safe next action: resolve this fail-closed state before assigning repair work.\n",
        );
    }
    let message = selected
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("First-run packet is blocked by unavailable evidence.");
    out.push_str(&format!("- Reason: {message}\n"));
    if let Some(command) = selected.get("next_command").and_then(Value::as_str) {
        push_recovery_command(out, "- Next command", command);
    }
}

/// `value` with its first character upper-cased, the rest unchanged.
fn capitalize_first(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn sentence_case(value: &str) -> String {
    let mut out = String::new();
    for (index, ch) in value.chars().enumerate() {
        if index > 0 && ch.is_uppercase() {
            out.push(' ');
        }
        out.push(ch.to_ascii_lowercase());
    }
    out
}

#[cfg(test)]
mod tests;
