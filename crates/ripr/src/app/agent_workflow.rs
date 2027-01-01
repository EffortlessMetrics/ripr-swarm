use crate::agent::command_specs::{AgentArtifactRoute, agent_regeneration_command_spec};
use crate::agent::loop_commands::{
    WORKFLOW_AGENT_RECEIPT_ARTIFACT, WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT,
    WORKFLOW_COMMANDS_MARKDOWN_ARTIFACT, WORKFLOW_MANIFEST_ARTIFACT, agent_brief_command,
    agent_packet_command, agent_receipt_command, agent_seam_packets_command, agent_start_command,
    agent_verify_command, bound_root, check_analysis_outcome_command, check_repo_exposure_command,
    display_path, root_path_display, workflow_artifact_path,
};
use crate::app::Mode;
use crate::app::agent_status::artifact_required_by_active_loop;
use crate::app::repair_attempt::{RepairAttemptInventoryEntry, inventory_repair_attempts};
use crate::domain::CommandSpec;
use serde_json::Value;
use std::path::Path;

pub(crate) const AGENT_WORKFLOW_SCHEMA_VERSION: &str = "0.1";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentWorkflowManifest {
    pub(crate) root: String,
    pub(crate) mode: String,
    pub(crate) out_dir: String,
    pub(crate) seam: AgentWorkflowSeam,
    pub(crate) outputs: AgentWorkflowOutputs,
    pub(crate) artifacts: Vec<AgentWorkflowArtifact>,
    pub(crate) commands: Vec<AgentWorkflowCommand>,
    pub(crate) missing_inputs: Vec<AgentWorkflowCommand>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentWorkflowSeam {
    pub(crate) seam_id: String,
    pub(crate) file: Option<String>,
    pub(crate) line: Option<u64>,
    pub(crate) seam_kind: Option<String>,
    pub(crate) grip_class: Option<String>,
    pub(crate) why: Option<String>,
    pub(crate) missing_discriminator: Option<String>,
    pub(crate) assertion_shape: Option<String>,
    /// The brief's note on a drafted expected value (#20774).
    pub(crate) assertion_note: Option<String>,
    pub(crate) recommended_test_file: Option<String>,
    pub(crate) recommended_test_name: Option<String>,
    pub(crate) related_test_to_imitate: Option<String>,
    /// The test above was not seen calling the changed function, so only the
    /// form of its assertion is worth copying (#21103).
    pub(crate) imitate_form_only: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentWorkflowOutputs {
    pub(crate) workflow_manifest: String,
    pub(crate) commands_markdown: String,
    pub(crate) agent_brief: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentWorkflowArtifact {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) path: String,
    /// Whether the active loop mode requires this artifact. Computed with the
    /// same superseded-artifact rule as `ripr agent status`
    /// (`app::agent_status::artifact_required_by_active_loop`), so the
    /// manifest never claims the legacy loop enforces a repository-global
    /// projection the repair-attempt authority has superseded.
    pub(crate) required: bool,
    pub(crate) state: AgentWorkflowArtifactState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AgentWorkflowArtifactState {
    Present,
    Missing,
}

impl AgentWorkflowArtifactState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Missing => "missing",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentWorkflowCommand {
    pub(crate) step: String,
    pub(crate) artifact: String,
    pub(crate) purpose: String,
    pub(crate) command: String,
    /// FIX #1617: the typed, direct-execution-safe form of the route where a
    /// producer owns one (regeneration routes for the packet/brief steps);
    /// `None` leaves the step legacy-string-only.
    pub(crate) command_spec: Option<CommandSpec>,
}

pub(crate) fn build_agent_workflow_manifest(
    root: &Path,
    root_argument: &Path,
    mode: &Mode,
    out_dir: &Path,
    seam_id: &str,
    agent_brief_json: &str,
) -> Result<AgentWorkflowManifest, String> {
    let root_display = display_path(root_argument);
    let out_display = root_path_display(out_dir);
    let paths = AgentWorkflowPaths::new(out_dir);
    let seam = workflow_seam_from_brief(agent_brief_json, seam_id)?;
    // #3999: copy/paste commands bind the selected root once, here; the
    // manifest's `root` field keeps the invocation spelling.
    let commands = workflow_commands(&bound_root(&root_display), mode, &paths, seam_id);
    let repair_attempt_present = repair_attempt_present(root);
    let artifacts = workflow_artifacts(root, &paths, repair_attempt_present);
    let missing_inputs = commands
        .iter()
        .filter(|command| {
            artifacts
                .iter()
                .find(|artifact| artifact.path == command.artifact)
                .map(|artifact| artifact.state == AgentWorkflowArtifactState::Missing)
                .unwrap_or(false)
        })
        .cloned()
        .collect();

    Ok(AgentWorkflowManifest {
        root: root_display,
        mode: mode.as_str().to_string(),
        out_dir: out_display,
        seam,
        outputs: AgentWorkflowOutputs {
            workflow_manifest: paths.workflow_manifest,
            commands_markdown: paths.commands_markdown,
            agent_brief: paths.agent_brief,
        },
        artifacts,
        commands,
        missing_inputs,
    })
}

struct AgentWorkflowPaths {
    out_dir: String,
    workflow_manifest: String,
    commands_markdown: String,
    before_snapshot: String,
    after_snapshot: String,
    analysis_outcome: String,
    agent_seam_packets: String,
    agent_packet: String,
    agent_brief: String,
    agent_verify: String,
    agent_receipt: String,
}

impl AgentWorkflowPaths {
    fn new(out_dir: &Path) -> Self {
        Self {
            out_dir: root_path_display(out_dir),
            workflow_manifest: workflow_artifact_path_with_default(
                out_dir,
                "workflow.json",
                WORKFLOW_MANIFEST_ARTIFACT,
            ),
            commands_markdown: workflow_artifact_path_with_default(
                out_dir,
                "commands.md",
                WORKFLOW_COMMANDS_MARKDOWN_ARTIFACT,
            ),
            before_snapshot: workflow_artifact_path(out_dir, "before.repo-exposure.json"),
            after_snapshot: workflow_artifact_path(out_dir, "after.repo-exposure.json"),
            analysis_outcome: workflow_artifact_path_with_default(
                out_dir,
                "analysis-outcome.json",
                WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT,
            ),
            agent_seam_packets: workflow_artifact_path(out_dir, "agent-seam-packets.json"),
            agent_packet: workflow_artifact_path(out_dir, "agent-packet.json"),
            agent_brief: workflow_artifact_path(out_dir, "agent-brief.json"),
            agent_verify: workflow_artifact_path(out_dir, "agent-verify.json"),
            agent_receipt: WORKFLOW_AGENT_RECEIPT_ARTIFACT.to_string(),
        }
    }
}

fn workflow_commands(
    root: &str,
    mode: &Mode,
    paths: &AgentWorkflowPaths,
    seam_id: &str,
) -> Vec<AgentWorkflowCommand> {
    vec![
        workflow_manifest_command(root, seam_id, paths),
        before_snapshot_command(root, mode, paths),
        agent_seam_packets_command_item(root, mode, paths),
        agent_packet_command_item(root, seam_id, paths),
        agent_brief_command_item(root, seam_id, paths),
        after_snapshot_command(root, mode, paths),
        analysis_outcome_command_item(root, mode, paths),
        agent_verify_command_item(root, paths),
        agent_receipt_command_item(root, seam_id, paths),
    ]
}

fn workflow_manifest_command(
    root: &str,
    seam_id: &str,
    paths: &AgentWorkflowPaths,
) -> AgentWorkflowCommand {
    AgentWorkflowCommand {
        step: "workflow_manifest".to_string(),
        command_spec: None,
        artifact: paths.workflow_manifest.clone(),
        purpose: "Regenerate this source-edit-free workflow manifest.".to_string(),
        command: agent_start_command(root, seam_id, &paths.out_dir),
    }
}

fn before_snapshot_command(
    root: &str,
    mode: &Mode,
    paths: &AgentWorkflowPaths,
) -> AgentWorkflowCommand {
    AgentWorkflowCommand {
        step: "before_snapshot".to_string(),
        command_spec: None,
        artifact: paths.before_snapshot.clone(),
        purpose: "Capture static seam evidence before editing tests.".to_string(),
        command: check_repo_exposure_command(root, mode.as_str(), &paths.before_snapshot),
    }
}

fn agent_seam_packets_command_item(
    root: &str,
    mode: &Mode,
    paths: &AgentWorkflowPaths,
) -> AgentWorkflowCommand {
    AgentWorkflowCommand {
        step: "agent_seam_packets".to_string(),
        command_spec: None,
        artifact: paths.agent_seam_packets.clone(),
        purpose: "Render the full agent seam packet set for reference.".to_string(),
        command: agent_seam_packets_command(root, mode.as_str(), &paths.agent_seam_packets),
    }
}

fn agent_packet_command_item(
    root: &str,
    seam_id: &str,
    paths: &AgentWorkflowPaths,
) -> AgentWorkflowCommand {
    AgentWorkflowCommand {
        step: "agent_packet".to_string(),
        artifact: paths.agent_packet.clone(),
        purpose: "Expand the selected seam into a bounded agent packet.".to_string(),
        command: agent_packet_command(root, seam_id, &paths.agent_packet),
        command_spec: regeneration_spec_if_root_relative(
            AgentArtifactRoute::Packet,
            root,
            seam_id,
            &paths.agent_packet,
        ),
    }
}

/// FIX (round-1 review): the typed regeneration spec binds root-relative
/// expected writes; an absolute workflow output directory would produce an
/// invalid spec, so those steps stay legacy-string-only instead.
fn regeneration_spec_if_root_relative(
    route: AgentArtifactRoute,
    root: &str,
    seam_id: &str,
    out_path: &str,
) -> Option<CommandSpec> {
    // FIX (round-3 review): the workflow must never advertise a spec that
    // fails its own validation (an absolute or `..`-traversing output path,
    // for instance) — those steps stay legacy-string-only instead.
    let spec = agent_regeneration_command_spec(route, root, seam_id, out_path);
    spec.validate().ok()?;
    Some(spec)
}

fn agent_brief_command_item(
    root: &str,
    seam_id: &str,
    paths: &AgentWorkflowPaths,
) -> AgentWorkflowCommand {
    AgentWorkflowCommand {
        step: "agent_brief".to_string(),
        artifact: paths.agent_brief.clone(),
        purpose: "Refresh this seam's working-set brief.".to_string(),
        command: agent_brief_command(root, seam_id, &paths.agent_brief),
        command_spec: regeneration_spec_if_root_relative(
            AgentArtifactRoute::Brief,
            root,
            seam_id,
            &paths.agent_brief,
        ),
    }
}

fn after_snapshot_command(
    root: &str,
    mode: &Mode,
    paths: &AgentWorkflowPaths,
) -> AgentWorkflowCommand {
    AgentWorkflowCommand {
        step: "after_snapshot".to_string(),
        command_spec: None,
        artifact: paths.after_snapshot.clone(),
        purpose: "Capture static seam evidence after adding one focused test.".to_string(),
        command: check_repo_exposure_command(root, mode.as_str(), &paths.after_snapshot),
    }
}

fn agent_verify_command_item(root: &str, paths: &AgentWorkflowPaths) -> AgentWorkflowCommand {
    AgentWorkflowCommand {
        step: "agent_verify".to_string(),
        command_spec: None,
        artifact: paths.agent_verify.clone(),
        purpose: "Compare before and after static evidence for the agent loop.".to_string(),
        command: agent_verify_command(
            root,
            &paths.before_snapshot,
            &paths.after_snapshot,
            Some(&paths.agent_verify),
        ),
    }
}

fn analysis_outcome_command_item(
    root: &str,
    mode: &Mode,
    paths: &AgentWorkflowPaths,
) -> AgentWorkflowCommand {
    AgentWorkflowCommand {
        step: "analysis_outcome".to_string(),
        command_spec: None,
        artifact: paths.analysis_outcome.clone(),
        purpose:
            "Capture the producer-backed diff completeness outcome after the focused test change."
                .to_string(),
        command: check_analysis_outcome_command(root, mode.as_str(), &paths.analysis_outcome),
    }
}

fn agent_receipt_command_item(
    root: &str,
    seam_id: &str,
    paths: &AgentWorkflowPaths,
) -> AgentWorkflowCommand {
    AgentWorkflowCommand {
        step: "agent_receipt".to_string(),
        command_spec: None,
        artifact: paths.agent_receipt.clone(),
        purpose: "Write a review handoff receipt for the selected seam.".to_string(),
        command: agent_receipt_command(
            root,
            &paths.agent_verify,
            seam_id,
            Some(&paths.agent_receipt),
        ),
    }
}

fn workflow_artifact_path_with_default(
    out_dir: &Path,
    file_name: &str,
    default_path: &str,
) -> String {
    if out_dir == Path::new("target/ripr/workflow") {
        default_path.to_string()
    } else {
        workflow_artifact_path(out_dir, file_name)
    }
}

/// Whether a trusted repair attempt is present, mirroring
/// `app::agent_status`: an attempt is present when the inventory lists at
/// least one valid manifest, and an inventory that cannot be read reports no
/// attempt, exactly as status's `required` flags treat it. While an attempt
/// is present the attempt authority supersedes the repository-global
/// workflow projections (docs/REPAIR_ATTEMPT.md, "Durable location" and
/// "Compatibility outputs").
fn repair_attempt_present(root: &Path) -> bool {
    inventory_repair_attempts(root)
        .map(|entries| {
            entries
                .iter()
                .any(|entry| matches!(entry, RepairAttemptInventoryEntry::Valid(_)))
        })
        .unwrap_or(false)
}

fn workflow_artifacts(
    root: &Path,
    paths: &AgentWorkflowPaths,
    repair_attempt_present: bool,
) -> Vec<AgentWorkflowArtifact> {
    [
        ("before_snapshot", "before snapshot", &paths.before_snapshot),
        (
            "agent_seam_packets",
            "agent seam packets",
            &paths.agent_seam_packets,
        ),
        ("agent_packet", "agent packet", &paths.agent_packet),
        ("agent_brief", "agent brief", &paths.agent_brief),
        ("after_snapshot", "after snapshot", &paths.after_snapshot),
        (
            "analysis_outcome",
            "analysis outcome",
            &paths.analysis_outcome,
        ),
        ("agent_verify", "agent verify", &paths.agent_verify),
        ("agent_receipt", "agent receipt", &paths.agent_receipt),
    ]
    .into_iter()
    .map(|(name, label, path)| AgentWorkflowArtifact {
        name: name.to_string(),
        label: label.to_string(),
        path: path.to_string(),
        required: artifact_required_by_active_loop(name, repair_attempt_present),
        state: if root.join(path).is_file() {
            AgentWorkflowArtifactState::Present
        } else {
            AgentWorkflowArtifactState::Missing
        },
    })
    .collect()
}

fn workflow_seam_from_brief(
    agent_brief_json: &str,
    requested_seam_id: &str,
) -> Result<AgentWorkflowSeam, String> {
    let value: Value = serde_json::from_str(agent_brief_json)
        .map_err(|err| format!("failed to parse generated agent brief JSON: {err}; this is a ripr bug, report it with the command you ran"))?;
    let top_seams = value
        .get("top_seams")
        .and_then(Value::as_array)
        .ok_or_else(|| "generated agent brief JSON is missing top_seams array; this is a ripr bug, report it with the command you ran".to_string())?;
    let seam = top_seams
        .iter()
        .find(|seam| string_field(seam, "seam_id").as_deref() == Some(requested_seam_id))
        .ok_or_else(|| {
            format!("agent start seam_id {requested_seam_id} was not returned by agent brief")
        })?;

    Ok(AgentWorkflowSeam {
        seam_id: requested_seam_id.to_string(),
        file: string_field(seam, "file"),
        line: seam.get("line").and_then(Value::as_u64),
        seam_kind: string_field(seam, "seam_kind"),
        grip_class: string_field(seam, "grip_class"),
        why: seam
            .get("why_now")
            .and_then(|why_now| string_field(why_now, "evidence")),
        missing_discriminator: first_nested_string(seam, "missing_discriminators", "value"),
        assertion_shape: seam
            .get("assertion_shape")
            .and_then(|shape| string_field(shape, "example")),
        assertion_note: seam
            .get("assertion_shape")
            .and_then(|shape| string_field(shape, "note")),
        recommended_test_file: seam
            .get("recommended_test")
            .and_then(|test| string_field(test, "file")),
        recommended_test_name: seam
            .get("recommended_test")
            .and_then(|test| string_field(test, "name")),
        related_test_to_imitate: seam
            .get("nearest_strong_test_to_imitate")
            .and_then(|test| string_field(test, "name")),
        imitate_form_only: seam
            .get("nearest_strong_test_to_imitate")
            .and_then(|test| string_field(test, "relation_reason"))
            .is_some_and(|reason| crate::output::agent_seam_packets::imitate_form_only(&reason)),
    })
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
}

fn first_nested_string(value: &Value, array_key: &str, field: &str) -> Option<String> {
    value
        .get(array_key)
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .and_then(|item| string_field(item, field))
}

#[cfg(test)]
mod tests;
