use crate::agent::loop_commands::{
    WORKFLOW_AGENT_RECEIPT_ARTIFACT, WORKFLOW_AGENT_VERIFY_ARTIFACT, WORKFLOW_MANIFEST_ARTIFACT,
    display_path,
};
use crate::app::agent_status::{self, AgentStatusCommand, AgentStatusReport};
use crate::output::agent_receipt::AGENT_RECEIPT_STATUS_ADVISORY;
use serde_json::Value;
use std::path::Path;

use super::artifacts::{
    LSP_COCKPIT_ARTIFACT, OPERATOR_COCKPIT_ARTIFACT, REPO_EXPOSURE_ARTIFACT, agent_status_surface,
    ci_artifacts, read_analysis_outcome, read_json_surface,
};
use super::receipt::{ReceiptSnapshot, receipt_snapshot};
use super::types::AgentReviewNextAction;
use super::types::{
    AGENT_REVIEW_SUMMARY_SCHEMA_VERSION, AgentReviewLimits, AgentReviewStaticMovement,
    AgentReviewSummaryReport, AgentReviewSurface, AgentReviewTargetSeam, AgentReviewTextSummary,
};
use super::util::string_field;

/// Plain-language early-state copy for Markdown when check has not run (#10696).
pub(crate) const NO_ANALYSIS_YET: &str = "No analysis yet. Run `ripr check` first.";

/// Plain copy when the analysis outcome and receipt are unavailable (#10696).
pub(crate) const FRESH_REVIEW_SUMMARY_HEADLINE: &str =
    "Review incomplete: analysis outcome and repair receipt are unavailable.";

/// What remains when the receipt that supplied the movement is not advisory.
pub(crate) const NON_ADVISORY_RECEIPT_REMAINING: &str =
    "Reissue the receipt over a complete analysis outcome before using it in review.";

/// Whether no receipt file exists at the workflow receipt path. A receipt
/// file that is present but yields no movement (unreadable, not JSON, or no
/// seam) is not absent, and must not be described as missing.
fn receipt_file_absent(surfaces: &[AgentReviewSurface]) -> bool {
    surfaces
        .iter()
        .any(|surface| surface.name == "agent_receipt" && surface.state == "missing")
}

pub(crate) fn review_summary_is_fresh_early_state(
    surfaces: &[AgentReviewSurface],
    analysis_outcome: Option<&crate::analysis_outcome::AnalysisOutcome>,
    movement: &AgentReviewStaticMovement,
) -> bool {
    review_summary_before_analysis_artifact(surfaces, analysis_outcome)
        && movement.state == "missing_artifact"
        && movement.evidence_artifact.is_none()
}

pub(crate) fn review_summary_before_analysis_artifact(
    surfaces: &[AgentReviewSurface],
    analysis_outcome: Option<&crate::analysis_outcome::AnalysisOutcome>,
) -> bool {
    analysis_outcome.is_none()
        && surfaces
            .iter()
            .any(|surface| surface.name == "analysis_outcome" && surface.state == "missing")
}

pub(crate) fn reviewer_summary_headline_markdown(
    status: &str,
    target_seam: Option<&AgentReviewTargetSeam>,
    movement: &AgentReviewStaticMovement,
    analysis_outcome: Option<&crate::analysis_outcome::AnalysisOutcome>,
    surfaces: &[AgentReviewSurface],
) -> String {
    if review_summary_is_fresh_early_state(surfaces, analysis_outcome, movement) {
        return FRESH_REVIEW_SUMMARY_HEADLINE.to_string();
    }
    if review_summary_before_analysis_artifact(surfaces, analysis_outcome) {
        return match target_seam {
            Some(seam) => format!(
                "No analysis yet for {}. Run `ripr check` first.",
                seam.seam_id
            ),
            None => NO_ANALYSIS_YET.to_string(),
        };
    }
    let target = target_seam
        .map(|seam| seam.seam_id.as_str())
        .unwrap_or("unknown seam");
    reviewer_summary_headline(status, target, movement, analysis_outcome, surfaces)
}

fn reviewer_summary_headline(
    status: &str,
    target: &str,
    movement: &AgentReviewStaticMovement,
    analysis_outcome: Option<&crate::analysis_outcome::AnalysisOutcome>,
    surfaces: &[AgentReviewSurface],
) -> String {
    match (movement.state.as_str(), analysis_outcome) {
        (_, None) => format!(
            "Review packet is incomplete for {target}: producer analysis outcome is unavailable."
        ),
        (_, Some(outcome)) if !outcome.kind.is_complete() => format!(
            "Review packet is incomplete for {target}: producer analysis is {}.",
            outcome.kind.as_str()
        ),
        ("missing_artifact", _) => format!("Review packet is incomplete for {target}."),
        _ => match non_advisory_receipt_reason(movement, surfaces) {
            Some(reason) => format!("Review packet is incomplete for {target}: {reason}."),
            None => format!("Review packet is {status} for seam {target}."),
        },
    }
}

/// Why a receipt that supplied the static movement is not review evidence,
/// as a fixed phrase. The receipt owner issues `advisory` only over a
/// complete, valid producer analysis outcome
/// (`agent_receipt_status_for_outcome`); an `invalid` or `incomplete`
/// receipt, or one that records no such status, carries a movement that is
/// not review evidence. The receipt surface carries the receipt's own
/// `status`, so the summary reads it instead of re-deriving it. The phrase
/// never echoes file content: an unknown status is reported as unrecognized.
pub(crate) fn non_advisory_receipt_reason(
    movement: &AgentReviewStaticMovement,
    surfaces: &[AgentReviewSurface],
) -> Option<&'static str> {
    movement.evidence_artifact.as_ref()?;
    let receipt = surfaces
        .iter()
        .find(|surface| surface.name == "agent_receipt" && surface.state == "present")?;
    match receipt.status.as_str() {
        AGENT_RECEIPT_STATUS_ADVISORY => None,
        "invalid" => Some("the agent receipt status is invalid, not advisory"),
        "incomplete" => Some("the agent receipt status is incomplete, not advisory"),
        _ => Some("the agent receipt does not record an advisory status"),
    }
}

pub(crate) fn build_agent_review_summary_report(
    root: &Path,
    root_argument: &Path,
) -> AgentReviewSummaryReport {
    let root_display = display_path(root_argument);
    let agent_status = agent_status::build_agent_status_report(root, root_argument);
    let workflow = read_json_surface(
        root,
        "agent_workflow",
        "Agent workflow",
        WORKFLOW_MANIFEST_ARTIFACT,
        false,
    );
    let receipt = read_json_surface(
        root,
        "agent_receipt",
        "Agent receipt",
        WORKFLOW_AGENT_RECEIPT_ARTIFACT,
        true,
    );
    let operator_cockpit = read_json_surface(
        root,
        "operator_cockpit",
        "Operator cockpit",
        OPERATOR_COCKPIT_ARTIFACT,
        false,
    );
    let repo_exposure = read_json_surface(
        root,
        "repo_exposure",
        "Repo exposure",
        REPO_EXPOSURE_ARTIFACT,
        false,
    );
    let lsp_cockpit = read_json_surface(
        root,
        "lsp_cockpit",
        "LSP cockpit",
        LSP_COCKPIT_ARTIFACT,
        false,
    );
    let (analysis_outcome, analysis_outcome_surface) = read_analysis_outcome(root, &root_display);

    let receipt_snapshot = receipt.value.as_ref().and_then(receipt_snapshot);
    let target_seam = target_seam(
        receipt_snapshot.as_ref(),
        &agent_status,
        workflow.value.as_ref(),
    );
    let static_movement = static_movement(
        receipt_snapshot.as_ref(),
        receipt.surface.state == "missing",
    );
    let next_command = agent_status.next_command.clone();
    let mut surfaces = vec![agent_status_surface(&agent_status, root_argument)];
    surfaces.extend([
        workflow.surface,
        receipt.surface,
        operator_cockpit.surface,
        repo_exposure.surface,
        lsp_cockpit.surface,
        analysis_outcome_surface,
    ]);
    let ci_artifacts = ci_artifacts(root);
    let status = review_status(
        &agent_status,
        &static_movement,
        analysis_outcome.as_ref(),
        &surfaces,
    );
    let reviewer_summary = reviewer_summary(
        &status,
        target_seam.as_ref(),
        &static_movement,
        analysis_outcome.as_ref(),
        &next_command,
        &surfaces,
    );

    AgentReviewSummaryReport {
        schema_version: AGENT_REVIEW_SUMMARY_SCHEMA_VERSION.to_string(),
        tool: "ripr".to_string(),
        status,
        root: root_display,
        target_seam,
        static_movement,
        analysis_outcome,
        next_command,
        surfaces,
        ci_artifacts,
        reviewer_summary,
        limits: AgentReviewLimits {
            static_artifact_relationship: true,
            runtime_mutation_execution: false,
            automatic_edits: false,
            generated_tests: false,
        },
    }
}

fn target_seam(
    receipt: Option<&ReceiptSnapshot>,
    status: &AgentStatusReport,
    workflow: Option<&Value>,
) -> Option<AgentReviewTargetSeam> {
    if let Some(receipt) = receipt {
        return Some(AgentReviewTargetSeam {
            seam_id: receipt.seam_id.clone(),
            source: "agent_receipt".to_string(),
            file: receipt.file.clone(),
            line: receipt.line,
            seam_kind: receipt.seam_kind.clone(),
        });
    }
    if let Some(seam_id) = workflow
        .and_then(|value| value.get("seam"))
        .and_then(|seam| string_field(seam, "seam_id"))
    {
        return Some(AgentReviewTargetSeam {
            seam_id,
            source: "agent_workflow".to_string(),
            file: workflow
                .and_then(|value| value.get("seam"))
                .and_then(|seam| string_field(seam, "file")),
            line: workflow
                .and_then(|value| value.get("seam"))
                .and_then(|seam| seam.get("line"))
                .and_then(Value::as_u64),
            seam_kind: workflow
                .and_then(|value| value.get("seam"))
                .and_then(|seam| string_field(seam, "seam_kind")),
        });
    }
    status.seam.as_ref().map(|seam| AgentReviewTargetSeam {
        seam_id: seam.seam_id.clone(),
        source: seam.source.clone(),
        file: None,
        line: None,
        seam_kind: None,
    })
}

/// The movement recovered from the receipt. `receipt_absent` separates "no
/// receipt file" from "a receipt file that yields no movement" (unreadable,
/// not JSON, or no seam): both leave the movement unavailable, but only the
/// first may say the receipt is missing.
fn static_movement(
    receipt: Option<&ReceiptSnapshot>,
    receipt_absent: bool,
) -> AgentReviewStaticMovement {
    let Some(receipt) = receipt else {
        let (summary, action_summary, recommended_action) = if receipt_absent {
            (
                "Agent receipt is missing; static movement is not available.",
                "Agent receipt is missing.",
                "Run the next command listed by agent status.",
            )
        } else {
            (
                "Agent receipt is unreadable or invalid; static movement is not available.",
                "Agent receipt is unreadable or invalid.",
                "Inspect the receipt file, then reissue it: rerun `ripr agent verify`, then `ripr agent receipt`.",
            )
        };
        return AgentReviewStaticMovement {
            state: "missing_artifact".to_string(),
            before_class: None,
            after_class: None,
            grip_class: None,
            evidence_artifact: None,
            verify_artifact: None,
            summary: summary.to_string(),
            next_action: Some(AgentReviewNextAction {
                kind: "missing_artifact".to_string(),
                summary: action_summary.to_string(),
                recommended_action: recommended_action.to_string(),
            }),
            scope_statement: None,
        };
    };

    let before = receipt.before_class.as_deref().unwrap_or("unknown");
    let after = receipt.after_class.as_deref().unwrap_or("unknown");
    AgentReviewStaticMovement {
        state: receipt.movement.clone(),
        before_class: receipt.before_class.clone(),
        after_class: receipt.after_class.clone(),
        grip_class: receipt.grip_class.clone(),
        evidence_artifact: Some(WORKFLOW_AGENT_RECEIPT_ARTIFACT.to_string()),
        verify_artifact: receipt.verify_artifact.clone(),
        // #23777: the movement of a seam-file receipt is never stated
        // without what its comparison covered.
        summary: format!(
            "Static movement is {} ({before} -> {after}).{}",
            receipt.movement,
            receipt
                .scope_statement
                .as_deref()
                .map(|statement| format!(" {statement}"))
                .unwrap_or_default()
        ),
        next_action: receipt.next_action.clone(),
        scope_statement: receipt.scope_statement.clone(),
    }
}

fn review_status(
    agent_status: &AgentStatusReport,
    movement: &AgentReviewStaticMovement,
    analysis_outcome: Option<&crate::analysis_outcome::AnalysisOutcome>,
    surfaces: &[AgentReviewSurface],
) -> String {
    if movement.state == "missing_artifact"
        || analysis_outcome.is_none()
        || analysis_outcome.is_some_and(|outcome| !outcome.kind.is_complete())
        || non_advisory_receipt_reason(movement, surfaces).is_some()
    {
        return "incomplete".to_string();
    }
    if agent_status.status() != "complete"
        || surfaces.iter().any(|surface| {
            surface.state == "invalid_json"
                || surface.state == "invalid"
                || surface.status == "warning"
        })
    {
        return "warning".to_string();
    }
    "ready".to_string()
}

fn reviewer_summary(
    status: &str,
    seam: Option<&AgentReviewTargetSeam>,
    movement: &AgentReviewStaticMovement,
    analysis_outcome: Option<&crate::analysis_outcome::AnalysisOutcome>,
    next_command: &Option<AgentStatusCommand>,
    surfaces: &[AgentReviewSurface],
) -> AgentReviewTextSummary {
    let target = seam
        .map(|seam| seam.seam_id.as_str())
        .unwrap_or("unknown seam");
    let fresh = review_summary_is_fresh_early_state(surfaces, analysis_outcome, movement);
    let headline = if fresh {
        FRESH_REVIEW_SUMMARY_HEADLINE.to_string()
    } else {
        reviewer_summary_headline(status, target, movement, analysis_outcome, surfaces)
    };
    let what_changed = if fresh {
        FRESH_REVIEW_SUMMARY_HEADLINE.to_string()
    } else if analysis_outcome.is_none() {
        "No producer-backed completeness result is available; static review evidence cannot be treated as complete.".to_string()
    } else if let Some(outcome) = analysis_outcome.filter(|outcome| !outcome.kind.is_complete()) {
        format!(
            "Producer analysis is {} and remains incomplete; static movement is not a clean-result claim.",
            outcome.kind.as_str()
        )
    } else if movement.state == "missing_artifact"
        && movement.evidence_artifact.is_none()
        && !receipt_file_absent(surfaces)
    {
        "No static before/after movement is available because the agent receipt is unreadable or invalid."
            .to_string()
    } else if movement.state == "missing_artifact" {
        "No static before/after movement is available because the agent receipt is missing."
            .to_string()
    } else if let Some(reason) = non_advisory_receipt_reason(movement, surfaces) {
        format!(
            "The recorded static movement is not review evidence: {reason}. Reissue the receipt over a complete analysis outcome."
        )
    } else {
        movement.summary.clone()
    };
    let evidence = movement
        .evidence_artifact
        .as_ref()
        .map(|artifact| {
            let verify = movement
                .verify_artifact
                .as_deref()
                .unwrap_or(WORKFLOW_AGENT_VERIFY_ARTIFACT);
            format!("Review {artifact} with {verify}.")
        })
        .unwrap_or_else(|| "Run agent receipt after verify to create review evidence.".to_string());
    // A receipt that is not advisory may still carry "include this receipt in
    // review" guidance; repeating it next to the caveat would contradict it.
    let receipt_guidance = if non_advisory_receipt_reason(movement, surfaces).is_some() {
        Some(NON_ADVISORY_RECEIPT_REMAINING.to_string())
    } else {
        movement
            .next_action
            .as_ref()
            .map(|action| action.recommended_action.clone())
    };
    let remaining = receipt_guidance
        .or_else(|| {
            next_command
                .as_ref()
                .map(|command| format!("Next missing input: {}", command.reason))
        })
        .unwrap_or_else(|| {
            "No next action was recovered from the available artifacts.".to_string()
        });
    let mut reviewer_should_inspect = vec![
        WORKFLOW_AGENT_RECEIPT_ARTIFACT.to_string(),
        WORKFLOW_AGENT_VERIFY_ARTIFACT.to_string(),
    ];
    reviewer_should_inspect
        .push(crate::agent::loop_commands::WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT.to_string());
    for surface in surfaces {
        if (surface.name == "operator_cockpit" || surface.name == "repo_exposure")
            && let Some(path) = &surface.path
        {
            reviewer_should_inspect.push(path.clone());
        }
    }
    AgentReviewTextSummary {
        headline,
        what_changed,
        evidence,
        remaining,
        reviewer_should_inspect,
    }
}
