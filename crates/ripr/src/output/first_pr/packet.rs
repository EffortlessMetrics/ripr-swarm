//! Read first-pr evidence and assemble the start-here packet.

use super::freshness::producing_ripr_version;
use super::options::FirstPrOptions;
use super::preflight::{FirstPrPreflight, first_pr_preflight};
use super::review_cards::review_comments_regeneration_command;
use super::selection::Selection;
use super::{
    SCHEMA_VERSION, direct_check_output_bound_to_root, is_check_output_derived,
    is_first_run_repairable_gap, missing_gap_ledger_selection, regenerate_gap_ledger_command,
    resolve_path, select_from_gap_ledger, uses_check_output_gap_ledger, with_extension,
};
use crate::agent::loop_commands::shell_arg;
use crate::output::first_run_ledger;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn render_start_here_packet(root: &Path, options: &FirstPrOptions) -> Value {
    let gap_path = resolve_path(root, &options.gap_ledger);
    let mut warnings = Vec::new();
    let (selection, ledger_digest) = match read_json_with_digest(&gap_path) {
        Ok((gap_ledger, digest)) => (
            select_from_gap_ledger(&gap_ledger, root, options),
            Some(digest),
        ),
        Err(ArtifactReadError::Missing) => (missing_gap_ledger_selection(root, options), None),
        Err(ArtifactReadError::Malformed(message)) if options.gap_ledger_explicit => (
            Selection::Blocked {
                state: "malformed_artifact".to_string(),
                message: format!(
                    "The gap decision ledger could not be parsed: {message}. Choose a new output path for the regenerated ledger and pass that path with --gap-ledger on your next run. Leave the original file unchanged."
                ),
                next_command: None,
                reason_code: None,
                withhold_gap_ledger_regeneration: true,
            },
            None,
        ),
        Err(ArtifactReadError::Malformed(message)) => (
            Selection::blocked(
                "malformed_artifact",
                format!("The gap decision ledger could not be parsed: {message}"),
                Some(format!(
                    "Regenerate the gap ledger with `{}` before assigning repair work.",
                    regenerate_gap_ledger_command(root, options)
                )),
            ),
            None,
        ),
    };
    if let Some(warning) = selection.warning() {
        warnings.push(warning);
    }
    let preflight = options.preflight.then(|| first_pr_preflight(root, options));
    if let Some(preflight) = &preflight {
        warnings.extend(preflight.warnings());
    }

    let bind_ledger = matches!(&selection, Selection::NoAction { .. })
        || matches!(&selection, Selection::TopGap(gap)
            if gap.language.as_deref() == Some("python") && gap.source_artifact == options.gap_ledger);
    let mut packet =
        render_start_here_packet_with_selection(root, options, selection, warnings, preflight);
    if bind_ledger && let Some(digest) = ledger_digest {
        packet["inputs"]["gap_ledger_sha256"] = Value::String(digest);
    }
    packet
}

/// A saved Python ledger repair can outlive both its input ledger and the
/// checkout it described. Validate the same bytes that supplied the selection.
pub(in crate::output) fn saved_python_repair_is_stale(
    packet: &Value,
    root: &Path,
    requested_range: Option<(&str, &str)>,
    resolve_input: impl Fn(&str) -> Option<PathBuf>,
) -> bool {
    let selected = &packet["selected"];
    let inputs = &packet["inputs"];
    if packet["status"] != "actionable" || selected["language"] != "python" {
        return false;
    }
    let Some(path) = inputs["gap_ledger"].as_str() else {
        return true;
    };
    let Some(source) = selected["source_artifact"].as_str() else {
        return true;
    };
    if !crate::output::first_useful_action::same_artifact_path(root, source, path) {
        // A real review-card selection has its own source and currentness contract.
        return !inputs["review_comments"].as_str().is_some_and(|comments| {
            crate::output::first_useful_action::same_artifact_path(root, source, comments)
        });
    }
    let Some(path) = resolve_input(path) else {
        return true;
    };
    let Ok((ledger, digest)) = read_json_with_digest(&path) else {
        return true;
    };
    // Older non-check-output ledgers retain their existing display contract.
    if inputs["gap_ledger_sha256"].is_null() && !is_check_output_derived(&ledger) {
        return false;
    }
    if inputs["gap_ledger_sha256"].as_str() != Some(digest.as_str()) {
        return true;
    }
    if !is_check_output_derived(&ledger) {
        return false;
    }
    let (Some(base), Some(head)) = (inputs["base"].as_str(), inputs["head"].as_str()) else {
        return true;
    };
    if let Some((requested_base, requested_head)) = requested_range
        && (crate::agent::artifact::resolve_commit_rev(root, requested_base)
            .ok()
            .as_deref()
            != ledger["check_output_provenance"]["base_commit"].as_str()
            || crate::agent::artifact::resolve_commit_rev(root, requested_head)
                .ok()
                .as_deref()
                != ledger["check_output_provenance"]["head"]["commit"].as_str())
    {
        return true;
    }
    let range = Some((base, head));
    if let Some(check) = inputs["check_output"].as_str() {
        let Some(check) = resolve_input(check) else {
            return true;
        };
        let Ok(text) = crate::bounded_input::read_artifact_text(check) else {
            return true;
        };
        // Direct materialization records the CLI root spelling (often ".").
        // The original check still has to bind this checkout by absolute root.
        if ledger["root"] != packet["root"]
            || inputs["check_output_text_sha256"] != text_digest(&text)
        {
            return true;
        }
        let row = gap_records(&ledger)
            .into_iter()
            .find(is_first_run_repairable_gap);
        return row.is_none_or(|row| {
            row["gap_id"] != selected["gap_id"]
                || crate::output::first_useful_action::current_record_subject(
                    &ledger, root, row, range,
                )
                .is_none()
        });
    }
    crate::output::first_useful_action::current_python_gap(&ledger, root, range)
        .is_none_or(|row| row["gap_id"] != selected["gap_id"])
}

pub(super) fn render_start_here_recovery_packet(
    root: &Path,
    options: &FirstPrOptions,
    mut selection: Selection,
) -> Value {
    // A root or Git failure bypasses the ledger read. An explicit input is
    // therefore unverified and must not become a regeneration destination.
    if options.gap_ledger_explicit
        && options.check_output.is_none()
        && !options.run_chain
        && let Selection::Blocked {
            message,
            withhold_gap_ledger_regeneration,
            ..
        } = &mut selection
    {
        *withhold_gap_ledger_regeneration = true;
        message.push_str(" The supplied gap decision ledger was not inspected. Leave it unchanged. If it needs regeneration, choose a new output path and pass it with --gap-ledger.");
    }
    let mut warnings = selection.warning().into_iter().collect::<Vec<_>>();
    let preflight = options.preflight.then(|| first_pr_preflight(root, options));
    if let Some(preflight) = &preflight {
        warnings.extend(preflight.warnings());
    }
    render_start_here_packet_with_selection(root, options, selection, warnings, preflight)
}

pub(super) fn render_start_here_packet_with_selection(
    root: &Path,
    options: &FirstPrOptions,
    selection: Selection,
    warnings: Vec<String>,
    preflight: Option<FirstPrPreflight>,
) -> Value {
    let mut artifacts = Vec::new();
    if let Some(check_output) = options.check_output.as_deref() {
        artifacts.push(artifact_status(
            root,
            "check_output",
            "Check output",
            check_output,
            (!selection.is_unbound_no_action_limit()
                || direct_check_output_bound_to_root(root, options))
            .then(|| {
                format!(
                    "ripr check --root {} --base {} --json > {}",
                    shell_arg(&options.command_root()),
                    shell_arg(&options.base),
                    options.anchored_arg(check_output)
                )
            }),
        ));
    }
    artifacts.extend([
        artifact_status(
            root,
            "gap_ledger",
            "Gap decision ledger",
            &options.gap_ledger,
            selection.gap_ledger_regeneration_command(root, options),
        ),
        artifact_status(
            root,
            "first_action",
            "First useful action",
            &options.first_action,
            Some(format!(
                "ripr first-action --root {} --gap-ledger {} --out {} --out-md {}",
                shell_arg(&options.command_root()),
                options.anchored_arg(&options.gap_ledger),
                options.anchored_arg(&options.first_action),
                options.anchored_arg(&with_extension(&options.first_action, "md"))
            )),
        ),
        artifact_status(
            root,
            "review_comments",
            "PR repair cards",
            &options.review_comments,
            Some(review_comments_regeneration_command(root, options)),
        ),
        artifact_status(
            root,
            "agent_packet",
            "Agent repair packet",
            &options.agent_packet,
            selection.agent_packet_command(),
        ),
        artifact_status(
            root,
            "gate_decision",
            "Gate decision",
            &options.gate_decision,
            Some(format!(
                "ripr gate evaluate --gap-ledger {} --out {} --out-md {}",
                options.anchored_arg(&options.gap_ledger),
                options.anchored_arg(&options.gate_decision),
                options.anchored_arg(&with_extension(&options.gate_decision, "md"))
            )),
        ),
    ]);

    let mut inputs = json!({
        "gap_ledger": options.gap_ledger,
        "base": options.base,
        "head": options.head,
        "first_action": options.first_action,
        "review_comments": options.review_comments,
        "agent_packet": options.agent_packet,
        "gate_decision": options.gate_decision,
        "receipts_dir": options.receipts_dir
    });
    if let Some(check_output) = options.check_output.as_deref()
        && let Some(inputs) = inputs.as_object_mut()
    {
        inputs.insert(
            "check_output".to_string(),
            Value::String(check_output.to_string()),
        );
    }

    let mut selected = selection.to_json();
    // The repo-exposure report, gap ledger and PR repair cards form one Rust
    // recovery chain. Keep the primary recovery route, but disclose every
    // later missing input in dependency order now (#3905) instead of making
    // the operator discover each on the next invocation. This reads artifact
    // presence only; it runs no analysis. Other artifact rows are optional
    // until a particular selection needs them.
    // The chain only applies to missing-artifact selections: any other
    // selection has no `artifact` id and falls through to the empty arm.
    let chain: &[&str] = match selected["artifact"]["id"].as_str() {
        Some("repo_exposure") => &["gap_ledger", "review_comments"],
        Some("gap_ledger") => &["review_comments"],
        _ => &[],
    };
    if !chain.is_empty() && !uses_check_output_gap_ledger(root) {
        let also_missing = chain
            .iter()
            .filter_map(|id| {
                artifacts
                    .iter()
                    .find(|artifact| artifact["id"] == *id && artifact["status"] == "missing")
            })
            .map(|artifact| {
                let mut entry = json!({
                    "id": artifact["id"],
                    "label": artifact["label"],
                    "path": artifact["path"],
                    "regeneration_command": artifact["regeneration_command"]
                });
                // The cards are only consulted when the ledger names no
                // repair start, so say so instead of implying a fixed step.
                if artifact["id"] == "review_comments" {
                    entry["needed_when"] = json!("the gap ledger names no repair start");
                }
                entry
            })
            .collect::<Vec<_>>();
        if !also_missing.is_empty() {
            selected["also_missing"] = Value::Array(also_missing);
        }
    }

    let mut packet = json!({
        "schema_version": SCHEMA_VERSION,
        "tool": "ripr",
        "kind": "first_pr_start_here",
        "ripr_version": producing_ripr_version(),
        "status": selection.status(),
        "posture": "advisory",
        "root": options.root,
        "inputs": inputs,
        "selected": selected,
        "commands": selection.commands_json(root, options),
        "artifacts": artifacts,
        "authority": {
            "status": "advisory",
            "gate_decision": options.gate_decision,
            "boundary": "Pass/fail authority remains with explicit gate-decision artifacts when configured; this first-run packet does not gate."
        },
        "warnings": warnings,
        "limits": [
            "Composes explicit RIPR artifacts only.",
            "Does not run hidden analysis.",
            "Does not edit source or generate tests.",
            "Does not run mutation testing.",
            "Does not change CI blocking or gate policy."
        ]
    });
    if let Some(preflight) = preflight {
        packet["preflight"] = preflight.to_json();
    }
    packet
}

impl Selection {
    fn is_unbound_no_action_limit(&self) -> bool {
        matches!(self, Self::Blocked { reason_code: Some(code), .. }
            if matches!(code.as_str(), "check_output_wrong_root" | "source_currentness_unavailable"))
    }

    fn agent_packet_command(&self) -> Option<String> {
        let Self::TopGap(top_gap) = self else {
            return None;
        };
        top_gap.agent_packet_command.clone()
    }

    fn gap_ledger_regeneration_command(
        &self,
        root: &Path,
        options: &FirstPrOptions,
    ) -> Option<String> {
        // The normal generator writes to the selected ledger path, so it
        // cannot be offered for an explicitly supplied malformed or unread input.
        (!self.is_unbound_no_action_limit()
            && !matches!(
                self,
                Self::Blocked {
                    withhold_gap_ledger_regeneration: true,
                    ..
                }
            ))
        .then(|| regenerate_gap_ledger_command(root, options))
    }

    pub(super) fn commands_json(&self, root: &Path, options: &FirstPrOptions) -> Value {
        let mut commands = Map::new();
        if let Some(command) = self.gap_ledger_regeneration_command(root, options) {
            commands.insert("regenerate_gap_ledger".to_string(), Value::String(command));
        }
        match self {
            Self::TopGap(top_gap) => {
                if let Some(command) = &top_gap.agent_packet_command {
                    commands.insert("agent_packet".to_string(), Value::String(command.clone()));
                }
                // The review card's repair start stays on `selected` only: the
                // editor's first-pr projection fails the whole packet closed on
                // a `commands` value outside its allowlist, and `agent repair`
                // is not on it.
                // The carried analysis-outcome step also stays in selected
                // metadata and Markdown: `ripr check` is outside that editor
                // allowlist. Do not make an otherwise usable packet unsafe.
                commands.insert(
                    "verify".to_string(),
                    Value::String(top_gap.verify_command.clone()),
                );
                commands.insert(
                    "receipt".to_string(),
                    Value::String(top_gap.receipt_command.clone()),
                );
            }
            Self::MissingArtifact {
                regeneration_command,
                ..
            } => {
                commands.insert(
                    "next".to_string(),
                    Value::String(regeneration_command.clone()),
                );
            }
            Self::Blocked { next_command, .. } => {
                if let Some(command) = next_command {
                    commands.insert("next".to_string(), Value::String(command.clone()));
                }
            }
            Self::NoAction { .. } => {}
        }
        Value::Object(commands)
    }
}

/// The derived `--gap-ledger` file needs its parent directory. A file in the
/// way (or an unwritable location) is a wrong `--gap-ledger` value, so the
/// refusal names the flag and the fix instead of a bare OS error.
fn create_gap_ledger_parent(parent: &Path) -> Result<(), String> {
    fs::create_dir_all(parent).map_err(|err| {
        format!(
            "first-pr --gap-ledger directory {} cannot be created: {}; pass a --gap-ledger \
             path whose parent is a writable directory (or can be created as one)",
            crate::output::path::human_path(parent),
            crate::bounded_input::read_failure_detail(&err)
        )
    })
}

fn text_digest(text: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(text.as_bytes()))
}

pub(super) fn materialize_check_output_gap_ledger(
    root: &Path,
    options: &FirstPrOptions,
    transaction: Option<&first_run_ledger::Transaction>,
) -> Result<Option<String>, String> {
    let Some(check_output) = options.check_output.as_deref() else {
        return Ok(None);
    };
    let check_output_path = resolve_path(root, check_output);
    let contents = crate::bounded_input::read_artifact_text(&check_output_path).map_err(|err| {
        format!(
            "{} --check-output {} {}",
            options.command,
            check_output_path.display(),
            crate::bounded_input::unreadable_input_phrase(
                &err,
                "pass the file written by `ripr check --json`"
            )
        )
    })?;
    let digest = text_digest(&contents);
    let mut report = crate::output::gap_decision_ledger::build_gap_decision_ledger_report(
        crate::output::gap_decision_ledger::GapDecisionLedgerInput {
            root: options.root.clone(),
            generated_at: "first-pr-check-output".to_string(),
            source_kind:
                crate::output::gap_decision_ledger::GapDecisionLedgerSourceKind::CheckOutput,
            records_path: check_output.to_string(),
            records_json: Ok(contents),
        },
    );
    crate::output::gap_decision_ledger::stamp_gap_decision_ledger_source_subject(
        &mut report,
        root,
    )?;
    let json = crate::output::gap_decision_ledger::render_gap_decision_ledger_json(&report)?;
    let markdown = crate::output::gap_decision_ledger::render_gap_decision_ledger_markdown(&report);
    let gap_ledger_path = resolve_path(root, &options.gap_ledger);
    if let Some(parent) = gap_ledger_path.parent() {
        create_gap_ledger_parent(parent)?;
    }
    if let Some(owner) = transaction {
        owner.begin(&gap_ledger_path, json.as_bytes(), None)?;
    }
    crate::output::file_write::write(&gap_ledger_path, json.as_bytes())
        .map_err(|err| crate::output::file_write::write_failure_message(&gap_ledger_path, &err))?;
    let gap_ledger_markdown = resolve_path(root, &with_extension(&options.gap_ledger, "md"));
    if let Some(parent) = gap_ledger_markdown.parent() {
        create_gap_ledger_parent(parent)?;
    }
    crate::output::file_write::write(&gap_ledger_markdown, markdown.as_bytes()).map_err(|err| {
        crate::output::file_write::write_failure_message(&gap_ledger_markdown, &err)
    })?;
    if let Some(owner) = transaction {
        owner.finish(json.as_bytes(), None)?;
    }
    Ok(Some(digest))
}

fn artifact_status(
    root: &Path,
    id: &str,
    label: &str,
    path: &str,
    regeneration_command: Option<String>,
) -> Value {
    let resolved = resolve_path(root, path);
    let status = if resolved.exists() {
        "present"
    } else {
        "missing"
    };
    json!({
        "id": id,
        "label": label,
        "path": path,
        "status": status,
        "regeneration_command": regeneration_command
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum ArtifactReadError {
    Missing,
    Malformed(String),
}

pub(super) fn read_json(path: &Path) -> Result<Value, ArtifactReadError> {
    let text = crate::bounded_input::read_artifact_text(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ArtifactReadError::Missing
        } else {
            ArtifactReadError::Malformed(format!("read failed: {error}"))
        }
    })?;
    serde_json::from_str(&text).map_err(|err| ArtifactReadError::Malformed(err.to_string()))
}

/// Read and hash the same bytes that selection consumes. A later replacement
/// at the same path cannot validate an older no-action packet as current.
pub(super) fn read_json_with_digest(path: &Path) -> Result<(Value, String), ArtifactReadError> {
    let bytes = crate::bounded_input::read(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ArtifactReadError::Missing
        } else {
            ArtifactReadError::Malformed(format!("read failed: {error}"))
        }
    })?;
    // The digest covers the file as written; the parse decodes a PowerShell
    // 5.1 encoding of the same bytes when one is marked (#15936).
    let text = crate::bounded_input::decode_artifact_text(&bytes)
        .map_err(|error| ArtifactReadError::Malformed(format!("read failed: {error}")))?;
    let value = serde_json::from_str(&text)
        .map_err(|error| ArtifactReadError::Malformed(error.to_string()))?;
    Ok((value, format!("sha256:{:x}", Sha256::digest(&bytes))))
}

pub(super) fn gap_records(value: &Value) -> Vec<&Value> {
    if let Some(records) = value.as_array() {
        return records.iter().collect();
    }
    if let Some(records) = value.get("records").and_then(Value::as_array) {
        return records.iter().collect();
    }
    if let Some(records) = value.get("gap_records").and_then(Value::as_array) {
        return records.iter().collect();
    }
    value
        .get("cases")
        .and_then(Value::as_array)
        .map(|cases| {
            cases
                .iter()
                .filter_map(|case| case.get("expected_gap_record"))
                .collect()
        })
        .unwrap_or_default()
}

fn path_value<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = value;
    for segment in path {
        current = current.get(*segment)?;
    }
    Some(current)
}

pub(super) fn string_path(value: &Value, path: &[&str]) -> Option<String> {
    path_value(value, path)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(ToOwned::to_owned)
}

pub(super) fn string_from_sources(sources: &[(Option<&Value>, &[&str])]) -> Option<String> {
    sources
        .iter()
        .filter_map(|(value, path)| value.and_then(|value| string_path(value, path)))
        .find(|value| !value.trim().is_empty())
}

pub(super) fn u64_from_sources(sources: &[(Option<&Value>, &[&str])]) -> Option<u64> {
    sources
        .iter()
        .filter_map(|(value, path)| {
            let value = value.and_then(|value| path_value(value, path))?;
            value.as_u64()
        })
        .next()
}

pub(super) fn first_string_array_item(value: &Value, path: &[&str]) -> Option<String> {
    path_value(value, path)?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .find(|item| !item.trim().is_empty())
        .map(ToOwned::to_owned)
}

pub(super) fn bool_path(value: &Value, path: &[&str]) -> Option<bool> {
    path_value(value, path)?.as_bool()
}
