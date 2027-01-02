//! Render a compact agent verification receipt.
//!
//! `ripr agent receipt` consumes the JSON emitted by `ripr agent verify` and
//! narrows it to one seam so an agent can attach a small handoff artifact to a
//! focused test change. It does not run analysis, generate tests, or interpret
//! runtime mutation output.

use crate::analysis_outcome::AnalysisOutcome;
use crate::app::analysis_outcome_artifact::{
    analysis_outcome_projection, unavailable_analysis_outcome_projection,
};
use serde_json::Value;

use super::receipt_lifecycle::{
    RECEIPT_MOVEMENT_IMPROVED, receipt_lifecycle_state_from_movement,
    receipt_lifecycle_state_from_receipt_value,
};

pub(crate) const AGENT_RECEIPT_SCHEMA_VERSION: &str = "0.5";

/// Identify the current writer's document for diagnostic routing only. No
/// path or command from the input is run, and this establishes no evidence.
pub(crate) fn is_agent_workflow_receipt(value: &Value) -> bool {
    let text = |pointer| {
        value
            .pointer(pointer)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
    };
    let Some(seam_id) = text("/seam/seam_id") else {
        return false;
    };
    let Some(status) =
        expected_agent_receipt_status_for_projection(text("/analysis_outcome_status"))
    else {
        return false;
    };

    value["tool"] == "ripr"
        && value["schema_version"] == AGENT_RECEIPT_SCHEMA_VERSION
        && value["status"] == status
        && [
            "kind",
            "canonical_gap_id",
            "verify_command",
            "verify_status",
            "current_head",
            "written_at",
        ]
        .iter()
        .all(|key| value.get(key).is_none())
        && text("/provenance/seam_id") == Some(seam_id)
        && text("/verification/status") == Some(VERIFICATION_NOT_RUN)
        && value["verification"]["commands_run"]
            .as_array()
            .is_some_and(|commands| commands.iter().all(Value::is_string))
        && analysis_outcome_matches_projection(value)
        && text("/seam/change").is_some_and(|change| Some(change) == text("/provenance/movement"))
        && text("/summary/next_action/kind").is_some()
        && value
            .get("test_changed")
            .is_some_and(|v| v.is_null() || v.is_string())
        && [
            ("before", "before_artifact"),
            ("after", "after_artifact"),
            ("agent_verify_json", "verify_artifact"),
        ]
        .iter()
        .all(|(input, artifact)| {
            let path = &value["inputs"][input];
            let recorded = &value["provenance"][artifact];
            path.as_str().is_some_and(|s| !s.trim().is_empty())
                && recorded["path"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())
                && recorded["sha256"]
                    .as_str()
                    .and_then(|s| s.strip_prefix("sha256:"))
                    .is_some_and(|hex| {
                        hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
                    })
        })
}

/// The producer pairs `analysis_outcome_status` with the outcome it projects:
/// `complete` and `incomplete` carry the outcome object; `missing` and
/// `invalid` carry `null` and an error string
/// (`analysis_outcome_projection`, `unavailable_analysis_outcome_projection`).
/// Any other pairing is not producer output, so it gets the generic refusal
/// (#16329).
fn analysis_outcome_matches_projection(value: &Value) -> bool {
    let outcome = value.get("analysis_outcome");
    match value["analysis_outcome_status"].as_str() {
        Some("complete" | "incomplete") => outcome.is_some_and(Value::is_object),
        Some("missing" | "invalid") => {
            outcome.is_some_and(Value::is_null) && value["analysis_outcome_error"].is_string()
        }
        _ => false,
    }
}

/// RIPR-SPEC-0135 verification-axis state for a receipt that ran no command.
pub(crate) const VERIFICATION_NOT_RUN: &str = "verification_not_run";
/// RIPR-SPEC-0135 non-claim every static-only receipt carries.
const STATIC_ONLY_ASSURANCE: &str = "static_only_assurance";

/// Receipt `status` for a receipt issued over a complete, valid producer
/// analysis outcome. `incomplete` and `invalid` receipts carry static movement
/// but no completeness evidence.
pub(crate) const AGENT_RECEIPT_STATUS_ADVISORY: &str = "advisory";

/// Static movements for a seam present in both snapshots whose grip class did
/// not rise: the gap the receipt names is still open.
const GAP_OPEN_MOVEMENTS: &[&str] = &["unchanged", "changed", "regressed"];

/// An issued agent receipt read back through the vocabulary this module
/// renders, so consumers such as `ripr agent status` do not re-derive what a
/// receipt means. It reads recorded fields only; it does not re-validate the
/// receipt's inputs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentReceiptReading {
    pub(crate) status: Option<String>,
    pub(crate) movement: Option<String>,
    pub(crate) receipt_state: String,
    pub(crate) recommended_action: Option<String>,
    pub(crate) analysis_outcome_error: Option<String>,
    /// `verification.status`: whether any test ran for this receipt. The
    /// ordinary repair path always records `verification_not_run`.
    pub(crate) verification_status: Option<String>,
    /// The test file the edit cage measured changing, when one was named.
    pub(crate) test_changed: Option<String>,
    /// The focused test run the caller reported at finish (`--test-result`),
    /// when the attempt retained one (#14079). The receipt never carries it:
    /// the attempt reader fills it from the manifest's committed record, so
    /// `from_value` leaves it `None`.
    pub(crate) reported_test_run: Option<ReportedTestRun>,
    /// The one production file the receipt's snapshots covered (#23777);
    /// `None` for a whole-repository pair. The movement then speaks for this
    /// receipt's seam within that file's comparison only.
    pub(crate) snapshot_scope_file: Option<String>,
}

/// A caller-reported focused test run retained with a finished attempt. ripr
/// checked the result's shape and its binding to the attempt, HEAD and test
/// file; it did not run or observe the tests, so this is the caller's claim
/// and a separate axis from the receipt's static movement.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ReportedTestRun {
    pub(crate) file: String,
    /// Unique tests that ran in the selected file or module.
    pub(crate) ran: usize,
    pub(crate) passed: usize,
    pub(crate) failed: usize,
    /// Whether a ran test is one the attempt's edit added or changed
    /// (#16311): `covered`, `not_covered` or `unknown`; `None` for a record
    /// retained before that reading existed.
    pub(crate) edited_test: Option<&'static str>,
}

impl AgentReceiptReading {
    pub(crate) fn from_value(receipt: &Value) -> Self {
        let text = |pointer: &str| {
            receipt
                .pointer(pointer)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        Self {
            status: text("/status"),
            movement: text("/provenance/movement").or_else(|| text("/seam/change")),
            receipt_state: receipt_lifecycle_state_from_receipt_value(receipt),
            recommended_action: text("/summary/next_action/recommended_action"),
            analysis_outcome_error: text("/analysis_outcome_error"),
            verification_status: text("/verification/status"),
            test_changed: text("/test_changed"),
            reported_test_run: None,
            snapshot_scope_file: text("/snapshot_scope/file"),
        }
    }

    /// No test ran for this receipt: its movement is static evidence only, and
    /// a failing test can still show `improved`.
    pub(crate) fn test_not_run(&self) -> bool {
        self.verification_status.as_deref() == Some(VERIFICATION_NOT_RUN)
    }

    /// The receipt was issued over a complete, valid producer analysis outcome.
    pub(crate) fn is_advisory(&self) -> bool {
        self.status.as_deref() == Some(AGENT_RECEIPT_STATUS_ADVISORY)
    }

    /// The only reading that shows the targeted gap closed: an advisory
    /// receipt whose static grip improved. Anything else (an `invalid` or
    /// `incomplete` receipt, or any other movement) does not.
    pub(crate) fn shows_gap_closed(&self) -> bool {
        self.is_advisory() && self.receipt_state == RECEIPT_MOVEMENT_IMPROVED
    }

    /// The sentence a reader prints when the receipt's comparison covered one
    /// file's seams (#23777); `None` for a whole-repository pair.
    pub(crate) fn snapshot_scope_statement(&self) -> Option<String> {
        self.snapshot_scope_file
            .as_deref()
            .map(super::outcome::seam_file_scope_statement)
    }

    /// The seam is in both snapshots and its grip class did not rise, so the
    /// gap is still open whatever the receipt's status.
    pub(crate) fn leaves_gap_open(&self) -> bool {
        self.movement
            .as_deref()
            .is_some_and(|movement| GAP_OPEN_MOVEMENTS.contains(&movement))
    }
}

/// The verdict fields a receipt issued from one verify document for one seam
/// must carry: the seam's recorded change plus the lifecycle state and
/// guidance kind the renderer derives from it. Readers bind a stored
/// receipt's verdict to its verify document through this expectation instead
/// of trusting the receipt's verdict strings on their own (#5256).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ExpectedReceiptVerdict {
    pub(crate) change: String,
    pub(crate) receipt_state: String,
    pub(crate) guidance_kind: String,
}

pub(crate) fn expected_receipt_verdict(
    verify: &Value,
    seam_id: &str,
) -> Result<ExpectedReceiptVerdict, String> {
    let seam = find_receipt_seam(verify, seam_id)?;
    let guidance = receipt_guidance(&seam.change);
    Ok(ExpectedReceiptVerdict {
        receipt_state: receipt_lifecycle_state_from_movement(Some(seam.change.as_str())),
        guidance_kind: guidance.kind.to_string(),
        change: seam.change,
    })
}

pub(crate) use crate::app::analysis_outcome_artifact::AnalysisOutcomeUnavailableStatus as AgentReceiptUnavailableStatus;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum AgentReceiptAnalysisOutcome {
    Present(Box<AnalysisOutcome>),
    Unavailable {
        status: AgentReceiptUnavailableStatus,
        reason: String,
    },
}

/// The one owner of the receipt `status` vocabulary: only a complete, valid
/// producer analysis outcome is `advisory` evidence. Both the renderer and
/// the stored-receipt validator derive the status through this mapping, so a
/// flipped `/status` cannot survive the receipt's own recorded projection.
pub(crate) fn agent_receipt_status_for_outcome(
    analysis_outcome: &AgentReceiptAnalysisOutcome,
) -> &'static str {
    match analysis_outcome {
        AgentReceiptAnalysisOutcome::Present(outcome) if outcome.kind.is_complete() => {
            AGENT_RECEIPT_STATUS_ADVISORY
        }
        AgentReceiptAnalysisOutcome::Present(_) => "incomplete",
        AgentReceiptAnalysisOutcome::Unavailable {
            status: AgentReceiptUnavailableStatus::Missing,
            ..
        } => "incomplete",
        AgentReceiptAnalysisOutcome::Unavailable { .. } => "invalid",
    }
}

/// The status a stored receipt must carry for its recorded
/// `analysis_outcome_status` projection. This inverts
/// [`agent_receipt_status_for_outcome`] through the projection vocabulary
/// (`analysis_outcome_projection` / `unavailable_analysis_outcome_projection`):
/// `complete` is the only advisory arm; `incomplete` and `missing` render
/// `incomplete`; `invalid` renders `invalid`. A missing or unknown projection
/// maps to no status: the producer always records one of the four tokens, so
/// anything else is not an issued receipt. (A present-but-unserializable
/// outcome would project `invalid` while rendering `incomplete`, but
/// serializing a validated outcome cannot fail, so no producer output takes
/// that corner.)
pub(crate) fn expected_agent_receipt_status_for_projection(
    analysis_outcome_status: Option<&str>,
) -> Option<&'static str> {
    match analysis_outcome_status {
        Some("complete") => Some(AGENT_RECEIPT_STATUS_ADVISORY),
        Some("incomplete" | "missing") => Some("incomplete"),
        Some("invalid") => Some("invalid"),
        _ => None,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentReceiptInputPaths {
    pub(crate) before: String,
    pub(crate) after: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentReceiptArtifactProvenance {
    pub(crate) path: String,
    pub(crate) sha256: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentReceiptProvenance {
    pub(crate) ripr_version: String,
    pub(crate) repo_root: String,
    pub(crate) config_fingerprint: Option<String>,
    pub(crate) command_template_version: String,
    pub(crate) generated_at: String,
    pub(crate) workflow_artifact: Option<AgentReceiptArtifactProvenance>,
    pub(crate) before_artifact: AgentReceiptArtifactProvenance,
    pub(crate) after_artifact: AgentReceiptArtifactProvenance,
    pub(crate) verify_artifact: AgentReceiptArtifactProvenance,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct AgentReceiptSeam {
    seam_id: String,
    seam_kind: String,
    file: String,
    line: usize,
    before: Option<String>,
    after: Option<String>,
    grip_class: Option<String>,
    change: String,
    evidence_delta: Vec<String>,
    /// #5250: presence-aware. `None` means the verify document predates
    /// the after-signals, so guidance must stay generic; `Some([])` means
    /// the after side genuinely has no missing discriminators / open legs.
    /// `after_discriminate_state` is `Some` only when the verify row
    /// records the leg: `None` covers both predating documents and
    /// after-sides that never recorded the discriminate state.
    after_missing_discriminators: Option<Vec<String>>,
    after_discriminate_state: Option<String>,
    after_open_legs: Option<Vec<String>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct AgentReceiptGuidance {
    remaining_gap: &'static str,
    next_recommendation: &'static str,
    kind: &'static str,
    summary: &'static str,
    recommended_action: &'static str,
}

#[cfg(test)]
pub(crate) fn render_agent_receipt_json(
    agent_verify_json: &str,
    agent_verify_path: String,
    seam_id: &str,
    test_changed: Option<&str>,
    commands_run: &[String],
    provenance: AgentReceiptProvenance,
) -> Result<String, String> {
    let verify: Value = serde_json::from_str(agent_verify_json)
        .map_err(|err| format!("failed to parse agent verify JSON: {err}"))?;
    let analysis_outcome = test_complete_analysis_outcome()?;
    render_agent_receipt_value_json(
        &verify,
        agent_verify_path,
        seam_id,
        test_changed,
        commands_run,
        provenance,
        AgentReceiptAnalysisOutcome::Present(Box::new(analysis_outcome)),
    )
}

pub(crate) fn render_agent_receipt_value_json(
    verify: &Value,
    agent_verify_path: String,
    seam_id: &str,
    test_changed: Option<&str>,
    commands_run: &[String],
    provenance: AgentReceiptProvenance,
    analysis_outcome: AgentReceiptAnalysisOutcome,
) -> Result<String, String> {
    let input_paths = agent_receipt_input_paths_from_value(verify)?;
    let seam = find_receipt_seam(verify, seam_id)?;
    let guidance = receipt_guidance(&seam.change);
    let guidance_note = receipt_guidance_note(&seam);
    let receipt_state = receipt_lifecycle_state_from_movement(Some(seam.change.as_str()));
    let provenance = provenance_json(&provenance, &seam);
    let analysis_projection = match &analysis_outcome {
        AgentReceiptAnalysisOutcome::Present(outcome) => {
            analysis_outcome_projection(Some(outcome), true)
        }
        AgentReceiptAnalysisOutcome::Unavailable { status, reason } => {
            unavailable_analysis_outcome_projection(*status, reason)
        }
    };
    let status = agent_receipt_status_for_outcome(&analysis_outcome);
    let (next_recommendation, recommended_action) = receipt_next_step(
        status,
        analysis_projection.status,
        analysis_projection.error.as_deref(),
        &guidance,
        guidance_note.as_ref(),
    );

    let mut value = serde_json::json!({
        "schema_version": AGENT_RECEIPT_SCHEMA_VERSION,
        "tool": "ripr",
        "status": status,
        "analysis_outcome_status": analysis_projection.status,
        "analysis_outcome_error": analysis_projection.error,
        "analysis_outcome": analysis_projection.outcome,
        "inputs": {
            "agent_verify_json": agent_verify_path,
            "before": input_paths.before,
            "after": input_paths.after
        },
        "provenance": provenance,
        "seam": {
            "seam_id": seam.seam_id,
            "seam_kind": seam.seam_kind,
            "file": seam.file,
            "line": seam.line,
            "before": seam.before,
            "after": seam.after,
            "grip_class": seam.grip_class,
            "change": seam.change,
            "evidence_delta": seam.evidence_delta,
            "guidance_note": guidance_note.as_ref().map(|note| note.note.as_str())
        },
        "test_changed": test_changed,
        // The receipt never executes a command: `commands_run` is what the
        // caller reports, so the verification axis stays `not_run` (SPEC-0135)
        // whatever that list holds.
        "verification": {
            "status": VERIFICATION_NOT_RUN,
            "commands_run": commands_run,
            "non_claims": [STATIC_ONLY_ASSURANCE]
        },
        "summary": {
            "receipt_state": receipt_state,
            "remaining_gap": guidance.remaining_gap,
            "next_recommendation": next_recommendation,
            "next_action": {
                "kind": guidance.kind,
                "summary": guidance.summary,
                "recommended_action": recommended_action
            }
        }
    });
    // A gap-bound receipt (#9103) names the one gap its verify document closed.
    // The member is copied only when the verify document's bound gap is this
    // receipt's seam: a receipt for any other seam never claims a gap.
    if let Some(bound_gap) = bound_gap_for_seam(verify, seam_id)
        && let Some(object) = value.as_object_mut()
    {
        object.insert("bound_gap".to_string(), bound_gap);
    }
    // #23777: a receipt from a seam-file pair states that scope. The member
    // is the verify document's own, which the receipt path re-rendered from
    // the two validated snapshots before this call; absent for a whole pair.
    if let Some(scope) = snapshot_scope(verify)
        && let Some(object) = value.as_object_mut()
    {
        object.insert("snapshot_scope".to_string(), scope.clone());
    }
    super::json::render_pretty_with_newline(&value, "agent receipt")
}

/// The `snapshot_scope` object of a verify or receipt document (#23777):
/// present only when the compared snapshots covered one production file.
pub(crate) fn snapshot_scope(document: &Value) -> Option<&Value> {
    document
        .get("snapshot_scope")
        .filter(|scope| scope.is_object())
}

/// The plain sentence a reader prints for a scoped verify or receipt
/// document: the comparison covered one file's seams and no others.
pub(crate) fn snapshot_scope_statement(document: &Value) -> Option<String> {
    let file = snapshot_scope(document)?.get("file")?.as_str()?;
    Some(super::outcome::seam_file_scope_statement(file))
}

/// The verify document's `bound_gap` object when it closes `seam_id`: the
/// named gap equals the seam and the document records `closed: true`.
pub(crate) fn bound_gap_for_seam(verify: &Value, seam_id: &str) -> Option<Value> {
    let bound = verify.get("bound_gap")?;
    let names_seam = bound.get("gap_id").and_then(Value::as_str) == Some(seam_id);
    let closed = bound.get("closed").and_then(Value::as_bool) == Some(true);
    (names_seam && closed).then(|| bound.clone())
}

#[cfg(test)]
pub(crate) fn agent_receipt_input_paths(
    agent_verify_json: &str,
) -> Result<AgentReceiptInputPaths, String> {
    let verify: Value = serde_json::from_str(agent_verify_json)
        .map_err(|err| format!("failed to parse agent verify JSON: {err}"))?;
    agent_receipt_input_paths_from_value(&verify)
}

pub(crate) fn agent_receipt_input_paths_from_value(
    verify: &Value,
) -> Result<AgentReceiptInputPaths, String> {
    let inputs = verify
        .get("inputs")
        .ok_or_else(|| "agent verify JSON is missing `inputs`; pass the unedited JSON that `ripr agent verify` wrote as --verify-json".to_string())?;
    Ok(AgentReceiptInputPaths {
        before: required_string(inputs, "before", "agent verify inputs")?,
        after: required_string(inputs, "after", "agent verify inputs")?,
    })
}

fn provenance_json(
    provenance: &AgentReceiptProvenance,
    seam: &AgentReceiptSeam,
) -> serde_json::Value {
    let (before_class, after_class) = receipt_class_pair(seam);
    serde_json::json!({
        "ripr_version": provenance.ripr_version.as_str(),
        "repo_root": provenance.repo_root.as_str(),
        "config_fingerprint": provenance.config_fingerprint.as_deref(),
        "command_template_version": provenance.command_template_version.as_str(),
        "generated_at": provenance.generated_at.as_str(),
        "workflow_artifact": provenance.workflow_artifact.as_ref().map(artifact_provenance_json),
        "before_artifact": artifact_provenance_json(&provenance.before_artifact),
        "after_artifact": artifact_provenance_json(&provenance.after_artifact),
        "verify_artifact": artifact_provenance_json(&provenance.verify_artifact),
        "seam_id": seam.seam_id.as_str(),
        "before_class": before_class,
        "after_class": after_class,
        "movement": seam.change.as_str(),
        "limits": {
            "static_artifact_relationship": true,
            "runtime_mutation_execution": false,
            "runtime_adequacy_claim": false
        }
    })
}

fn artifact_provenance_json(artifact: &AgentReceiptArtifactProvenance) -> serde_json::Value {
    serde_json::json!({
        "path": artifact.path.as_str(),
        "sha256": artifact.sha256.as_str()
    })
}

fn receipt_class_pair(seam: &AgentReceiptSeam) -> (Option<String>, Option<String>) {
    match seam.change.as_str() {
        "new" => (None, seam.grip_class.clone()),
        "resolved" => (seam.grip_class.clone(), None),
        _ => (seam.before.clone(), seam.after.clone()),
    }
}

fn find_receipt_seam(verify: &Value, seam_id: &str) -> Result<AgentReceiptSeam, String> {
    for bucket in ["changed_seams", "unchanged_seams"] {
        for seam in array_field(verify, bucket)? {
            if required_string(seam, "seam_id", bucket)? == seam_id {
                return matched_receipt_seam(seam, seam_id, bucket);
            }
        }
    }

    for bucket in ["new_gaps", "resolved_gaps"] {
        for seam in array_field(verify, bucket)? {
            if required_string(seam, "seam_id", bucket)? == seam_id {
                return one_sided_receipt_seam(seam, seam_id, bucket);
            }
        }
    }

    Err(format!(
        "agent receipt seam_id {seam_id} was not found in agent verify JSON; pass a --seam-id that the verify JSON lists"
    ))
}

fn matched_receipt_seam(
    seam: &Value,
    seam_id: &str,
    bucket: &str,
) -> Result<AgentReceiptSeam, String> {
    Ok(AgentReceiptSeam {
        seam_id: seam_id.to_string(),
        seam_kind: required_string(seam, "seam_kind", bucket)?,
        file: required_string(seam, "file", bucket)?,
        line: required_usize(seam, "line", bucket)?,
        before: Some(required_string(seam, "before", bucket)?),
        after: Some(required_string(seam, "after", bucket)?),
        grip_class: None,
        change: required_string(seam, "change", bucket)?,
        evidence_delta: string_array_field(seam, "evidence_delta"),
        after_missing_discriminators: optional_string_array_field(
            seam,
            "after_missing_discriminators",
        ),
        after_discriminate_state: seam
            .get("after_discriminate_state")
            .and_then(Value::as_str)
            .map(str::to_string),
        after_open_legs: optional_string_array_field(seam, "after_open_legs"),
    })
}

fn one_sided_receipt_seam(
    seam: &Value,
    seam_id: &str,
    bucket: &str,
) -> Result<AgentReceiptSeam, String> {
    Ok(AgentReceiptSeam {
        seam_id: seam_id.to_string(),
        seam_kind: required_string(seam, "seam_kind", bucket)?,
        file: required_string(seam, "file", bucket)?,
        line: required_usize(seam, "line", bucket)?,
        before: None,
        after: None,
        grip_class: Some(required_string(seam, "grip_class", bucket)?),
        change: required_string(seam, "change", bucket)?,
        evidence_delta: Vec::new(),
        after_missing_discriminators: None,
        after_discriminate_state: None,
        after_open_legs: None,
    })
}

/// The receipt's next step, as `(next_recommendation, recommended_action)`.
///
/// This is the one owner of the rule that only an `advisory` receipt is review
/// evidence: only it carries the movement guidance, which may recommend
/// including the receipt in review. Any other status replaces both fields with
/// a statement that the receipt is not review evidence and the recovery for
/// its analysis outcome. The `agent repair` after phase prints this field
/// rather than restating the rule.
fn receipt_next_step(
    status: &str,
    analysis_outcome_status: &str,
    analysis_outcome_error: Option<&str>,
    guidance: &AgentReceiptGuidance,
    guidance_note: Option<&UnchangedGuidanceNote>,
) -> (String, String) {
    if status == "advisory" {
        // #5250: when the static add-discriminator lines would repeat a
        // satisfied instruction or dangle over an empty missing list, the
        // refined note carries the replacement for both next-step lines.
        if let Some(next_steps) = guidance_note.and_then(|note| note.next_steps.clone()) {
            return (next_steps.clone(), next_steps);
        }
        return (
            guidance.next_recommendation.to_string(),
            guidance.recommended_action.to_string(),
        );
    }
    let reason = match analysis_outcome_error {
        Some(error) => format!(" ({})", error.trim_end_matches('.')),
        None if analysis_outcome_status == "incomplete" => {
            " (the analysis outcome is not complete; see `analysis_outcome`)".to_string()
        }
        None => String::new(),
    };
    let recovery = if analysis_outcome_status == "incomplete" {
        "Resolve what kept the analysis from completing"
    } else {
        "Regenerate the analysis outcome for this workspace with `ripr check --format json`, written beside the agent verify JSON"
    };
    let step = format!(
        "This receipt is not review evidence because its status is `{status}`{reason}; do not include it in review. {recovery}, then rerun agent verify and agent receipt; in the repair loop, start a new attempt with `ripr agent repair --seam-id <seam-id> --phase before` and run the after-phase command it prints."
    );
    (step.clone(), step)
}

fn receipt_guidance(change: &str) -> AgentReceiptGuidance {
    match change {
        "improved" => AgentReceiptGuidance {
            remaining_gap: "No remaining static gap is named by this receipt; inspect the current seam packet if review needs final assertion detail.",
            next_recommendation: "Run the focused test with the project's test command and keep it only if it passes; ripr compared static evidence and did not run it. Then attach this receipt with the agent verify JSON.",
            kind: "improved",
            summary: "Static grip improved.",
            recommended_action: "Run the focused test and keep it only if it passes; ripr did not run it. Then include this receipt in review.",
        },
        "changed" => AgentReceiptGuidance {
            remaining_gap: "Static evidence changed without a higher grip class; inspect the evidence delta and current seam packet.",
            next_recommendation: "Strengthen the discriminator named by the seam packet, then rerun agent verify.",
            kind: "changed",
            summary: "Static evidence changed without a higher grip class.",
            recommended_action: "Inspect the evidence delta and strengthen the discriminator named by the packet.",
        },
        "regressed" => AgentReceiptGuidance {
            remaining_gap: "The after snapshot ranks this seam lower than before.",
            next_recommendation: "Revisit the targeted test or changed behavior before relying on this patch.",
            kind: "regressed",
            summary: "Static grip regressed.",
            recommended_action: "Revisit the test or code change before merge.",
        },
        "unchanged" => AgentReceiptGuidance {
            remaining_gap: "Static grip class did not move.",
            next_recommendation: "Add or strengthen the missing discriminator named by the seam packet, then rerun agent verify.",
            kind: "unchanged",
            summary: "Static grip did not improve.",
            recommended_action: "Add the missing discriminator or stronger assertion named by the packet.",
        },
        "new" => AgentReceiptGuidance {
            remaining_gap: "A new static seam gap is present in the after snapshot.",
            next_recommendation: "Run agent brief or agent packet for this seam before merging the change.",
            kind: "new_gap",
            summary: "A new static seam gap is present.",
            recommended_action: "Generate a fresh packet or brief for this seam.",
        },
        "resolved" => AgentReceiptGuidance {
            remaining_gap: "The seam is absent from the after snapshot; this may mean the behavior changed or the gap was resolved.",
            next_recommendation: "Confirm the seam disappeared for the intended reason, then keep the before/after artifacts with review evidence.",
            kind: "resolved",
            summary: "The seam disappeared from the after snapshot.",
            recommended_action: "Confirm the seam disappeared intentionally before relying on this receipt.",
        },
        _ => AgentReceiptGuidance {
            remaining_gap: "Static receipt guidance is unknown for this change bucket.",
            next_recommendation: "Inspect the agent verify JSON and current seam packet before relying on this patch.",
            kind: "unknown",
            summary: "Static receipt guidance is unknown for this movement bucket.",
            recommended_action: "Inspect the agent verify JSON and current seam packet before relying on this patch.",
        },
    }
}

fn array_field<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("agent verify JSON is missing `{key}` array; pass the unedited JSON that `ripr agent verify` wrote as --verify-json"))
}

fn required_string(value: &Value, key: &str, context: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("{context} is missing string field `{key}`; pass the unedited JSON that `ripr agent verify` wrote as --verify-json"))
}

fn required_usize(value: &Value, key: &str, context: &str) -> Result<usize, String> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|line| usize::try_from(line).ok())
        .ok_or_else(|| format!("{context} is missing numeric field `{key}`; pass the unedited JSON that `ripr agent verify` wrote as --verify-json"))
}

fn string_array_field(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

/// #5250: presence-aware array parse. `None` means the verify document
/// predates the field, which guidance must treat as unknown rather than
/// as an empty after-side fact.
fn optional_string_array_field(value: &Value, key: &str) -> Option<Vec<String>> {
    value.get(key)?.as_array().map(|items| {
        items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect::<Vec<_>>()
    })
}

/// #5250: the refined guidance for an `unchanged` seam whose evidence
/// moved. The static [`receipt_guidance`] text cannot see the after side,
/// so it repeats the add-discriminator instruction even after the
/// discriminator is satisfied. `next_steps` carries the full replacement
/// for the static next-step lines when they would mislead (a repeated
/// satisfied instruction, or a packet reference dangling over an empty
/// missing list); `None` keeps the generic guidance and the note only
/// annotates the seam.
struct UnchangedGuidanceNote {
    note: String,
    next_steps: Option<String>,
}

/// #5250: refine the `unchanged` guidance from the after-side signals.
/// Stays `None` for true no-movement, for other buckets, and for verify
/// documents that predate the after-signals (fail-safe generic guidance).
/// An empty missing list alone never establishes satisfaction: several seam
/// kinds never name missing discriminators while their discriminate leg
/// stays weak, so the discriminate state decides alongside the list.
fn receipt_guidance_note(seam: &AgentReceiptSeam) -> Option<UnchangedGuidanceNote> {
    if seam.change != "unchanged" || seam.evidence_delta.is_empty() {
        return None;
    }
    let missing = seam.after_missing_discriminators.as_ref()?;
    let discriminate = seam.after_discriminate_state.as_deref();
    let open_legs = seam.after_open_legs.as_ref()?;
    let after = seam.after.as_deref().unwrap_or("unknown");
    if !missing.is_empty() {
        let first = missing.first().map(String::as_str).unwrap_or("unknown");
        let missing_clause = if missing.len() == 1 {
            format!("1 discriminator is still missing ({first}).")
        } else {
            format!(
                "{} discriminators are still missing ({first}).",
                missing.len()
            )
        };
        return Some(UnchangedGuidanceNote {
            note: format!(
                "Static evidence moved (see `seam.evidence_delta`) but the grip class stayed `{after}`; {missing_clause}"
            ),
            next_steps: None,
        });
    }
    match discriminate {
        Some("yes") => {
            let gate = if open_legs.is_empty() {
                "a leg outside the recorded states; inspect the seam packet".to_string()
            } else {
                open_legs.join(", ")
            };
            let note = format!(
                "The missing discriminators are satisfied and static evidence moved (see `seam.evidence_delta`), but the grip class stayed `{after}`; the class is gated by {gate}."
            );
            Some(UnchangedGuidanceNote {
                next_steps: Some(format!(
                    "{note} Investigate the gate, then rerun agent verify."
                )),
                note,
            })
        }
        Some(state) if !state.is_empty() => {
            let note = format!(
                "Static evidence moved (see `seam.evidence_delta`) but the grip class stayed `{after}`; the discriminate leg is still {state}."
            );
            Some(UnchangedGuidanceNote {
                next_steps: Some(format!(
                    "{note} Strengthen the oracle asserting the changed behavior, then rerun agent verify."
                )),
                note,
            })
        }
        _ => Some(UnchangedGuidanceNote {
            note: format!(
                "Static evidence moved (see `seam.evidence_delta`) but the grip class stayed `{after}`; the discriminate state was not recorded, so satisfaction is unknown; inspect the seam packet."
            ),
            next_steps: None,
        }),
    }
}

#[cfg(test)]
fn test_complete_analysis_outcome() -> Result<AnalysisOutcome, String> {
    AnalysisOutcome::new(
        crate::analysis_outcome::AnalysisOutcomeKind::CompleteNoFindings,
        crate::analysis_outcome::AnalysisIdentity::default(),
        crate::analysis_outcome::AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: 1,
            finding_count: 0,
        },
        Vec::new(),
    )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod identity_tests;
