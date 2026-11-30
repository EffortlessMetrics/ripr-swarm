use crate::agent::loop_commands::{
    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT, WORKFLOW_AGENT_BRIEF_ARTIFACT,
    WORKFLOW_AGENT_PACKET_ARTIFACT, WORKFLOW_AGENT_RECEIPT_ARTIFACT,
    WORKFLOW_AGENT_REVIEW_SUMMARY_ARTIFACT, WORKFLOW_AGENT_REVIEW_SUMMARY_MARKDOWN_ARTIFACT,
    WORKFLOW_AGENT_STATUS_ARTIFACT, WORKFLOW_AGENT_STATUS_MARKDOWN_ARTIFACT,
    WORKFLOW_AGENT_VERIFY_ARTIFACT, WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT,
    WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT, agent_brief_command, agent_packet_command,
    agent_receipt_command, agent_review_summary_command, agent_review_summary_markdown_command,
    agent_status_command, agent_status_markdown_command, agent_verify_command,
    anchored_redirect_target, bound_root, check_analysis_outcome_command,
    check_repo_exposure_command, display_path, root_path_display, shell_arg,
};
use crate::app::repair_attempt::{
    AfterPhaseHeadAdmission, AttemptTerminalReceipt, CanonicalAdmission, DivergedHeadRecovery,
    REPAIR_ATTEMPT_DIRECTORY, RepairAttemptBaselineReading, RepairAttemptId,
    RepairAttemptInventoryEntry, RepairAttemptManifest, RepairAttemptState,
    RepairAttemptStoreAccess, RepairAttemptStoreCurrentness, RepairAttemptStoreLocationClass,
    canonically_admit_terminal_pair, diverged_head_recovery_for_subject,
    inventory_repair_attempts_from, load_attempt_terminal_receipt,
    load_repair_attempt_manifest_from, quoted_store_flag, repair_attempt_baseline_reading,
    repair_attempt_head_reading, repair_attempt_state_label, resolve_store,
    validate_issued_receipt_evidence,
};
use crate::app::task_first::{RepairStartGate, RepairStartRefusal, repair_start_withheld_note};
use crate::domain::{
    CanonicalNextActionV1, NextActionAttemptView, NextActionClass, NextActionCurrentness,
    NextActionDiffSource, NextActionInput, NextActionProducer, current_command_platform,
    select_canonical_next_action,
};
use crate::output::agent_receipt::AgentReceiptReading;
use crate::output::markdown::{
    PowershellForm, agent_status_shell_disclosure, command_shell_disclosure, powershell_form,
};
use serde_json::Value;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) mod complete_summary;
pub(crate) mod test_run;

pub(crate) const AGENT_STATUS_SCHEMA_VERSION: &str = "0.1";

/// Unresolved seam placeholder a status command embeds when no seam id is
/// known (#13244). A command carrying this token verbatim is a template, not a
/// runnable command: executing it fails closed with `seam_id_unknown`.
pub(crate) const UNRESOLVED_SEAM_ID_PLACEHOLDER: &str = "<seam-id>";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct AgentStatusArtifactDef {
    name: &'static str,
    label: &'static str,
    path: &'static str,
}

const ARTIFACTS: &[AgentStatusArtifactDef] = &[
    AgentStatusArtifactDef {
        name: "before_snapshot",
        label: "before snapshot",
        path: WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
    },
    AgentStatusArtifactDef {
        name: "after_snapshot",
        label: "after snapshot",
        path: WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
    },
    AgentStatusArtifactDef {
        name: "analysis_outcome",
        label: "analysis outcome",
        path: WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT,
    },
    AgentStatusArtifactDef {
        name: "agent_brief",
        label: "agent brief",
        path: WORKFLOW_AGENT_BRIEF_ARTIFACT,
    },
    AgentStatusArtifactDef {
        name: "agent_packet",
        label: "agent packet",
        path: WORKFLOW_AGENT_PACKET_ARTIFACT,
    },
    AgentStatusArtifactDef {
        name: "agent_verify",
        label: "agent verify",
        path: WORKFLOW_AGENT_VERIFY_ARTIFACT,
    },
    AgentStatusArtifactDef {
        name: "agent_receipt",
        label: "agent receipt",
        path: WORKFLOW_AGENT_RECEIPT_ARTIFACT,
    },
];

/// Artifacts whose repository-global copies the repair-attempt authority
/// supersedes while a repair attempt is present. Per
/// `docs/REPAIR_ATTEMPT.md` ("Durable location" and "Compatibility
/// outputs"), repository-global workflow files remain compatibility
/// projections and are not repair-attempt identity: the attempt retains its
/// own digest-bound before artifacts under `target/ripr/repair-attempts/`,
/// and the manifest records that after-phase verify and receipt outputs
/// remain mirrored through the workflow compatibility paths. Status must not
/// report a projection the active loop mode does not enforce as `required`.
///
/// Shared with `app::agent_workflow`: the workflow manifest is the agent
/// loop's machine-readable contract, so its `required` flags must follow the
/// same rule instead of claiming the legacy loop is enforced while an
/// attempt is present. Both owners consume `artifact_required_by_active_loop`.
pub(crate) const REPAIR_ATTEMPT_SUPERSEDED_ARTIFACTS: &[&str] = &[
    "before_snapshot",
    "after_snapshot",
    "analysis_outcome",
    "agent_brief",
    "agent_packet",
    "agent_verify",
    "agent_receipt",
];

/// Whether the active loop mode requires this artifact: every artifact is
/// required by the legacy artifact loop when no repair attempt is present;
/// artifacts the repair-attempt authority supersedes are not required while
/// an attempt is present, because the attempt directory holds the enforced
/// identity and the global files are compatibility projections.
///
/// `pub(crate)` because `app::agent_workflow` computes the same per-artifact
/// `required` classification for the workflow manifest contract.
pub(crate) fn artifact_required_by_active_loop(name: &str, repair_attempt_present: bool) -> bool {
    !(repair_attempt_present && REPAIR_ATTEMPT_SUPERSEDED_ARTIFACTS.contains(&name))
}

const MISSING_COMMAND_ORDER: &[&str] = &[
    "before_snapshot",
    "agent_packet",
    "agent_brief",
    "after_snapshot",
    "analysis_outcome",
    "agent_verify",
    "agent_receipt",
];

/// Loop steps that need a snapshot taken after the focused test edit.
///
/// Before that edit, the after snapshot equals the before snapshot and
/// verify has no movement to compare (#3906), so human renderings label
/// these steps instead of presenting them as runnable now.
const AFTER_TEST_EDIT_STEPS: &[&str] = &[
    "after_snapshot",
    "analysis_outcome",
    "agent_verify",
    "agent_receipt",
];

/// Human note printed with a next command that belongs after the test edit.
pub(crate) const AFTER_TEST_EDIT_NOTE: &str = "Run this after the focused test edit, not before: it needs a snapshot taken after the edit. Inside a repair transaction, the after-phase command the before phase prints runs this step instead.";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentStatusReport {
    pub(crate) root: String,
    pub(crate) seam: Option<AgentStatusSeam>,
    pub(crate) artifacts: Vec<AgentStatusArtifact>,
    pub(crate) repair_attempts: Vec<AgentStatusRepairAttempt>,
    pub(crate) missing_commands: Vec<AgentStatusCommand>,
    /// The one command status recommends, or `None` when it cannot choose
    /// honestly (the warnings then say why). Selection order is documented in
    /// RIPR-SPEC-0011: a current awaiting repair attempt first, then a new
    /// attempt for a seam whose attempts ended without a receipt, then the
    /// legacy artifact loop, which never emits a placeholder seam or a redirect
    /// into a directory that does not exist.
    pub(crate) next_command: Option<AgentStatusCommand>,
    pub(crate) warnings: Vec<AgentStatusWarning>,
}

/// One repair attempt as status sees it. `disposition` is status's reading of
/// the manifest against the current `HEAD` and, for a finished attempt,
/// against the receipt issued for it; `command` is what would move that
/// attempt forward, if anything.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentStatusRepairAttempt {
    pub(crate) attempt_id: String,
    pub(crate) seam_id: String,
    /// The recorded diff base of a gap-bound attempt (#9103); `seam_id` then
    /// holds its canonical gap id. `None` for a seam-bound attempt.
    pub(crate) gap_base: Option<String>,
    /// A gap-bound attempt from the C2a build that never recorded the
    /// immutable base commit: its after phase refuses and the next action is a
    /// fresh start (#9103).
    pub(crate) legacy_gap_binding: bool,
    pub(crate) state: &'static str,
    pub(crate) head_current: Option<bool>,
    pub(crate) disposition: &'static str,
    pub(crate) baseline: RepairAttemptBaselineReading,
    pub(crate) manifest: String,
    pub(crate) command: Option<String>,
    /// True when `command` was a repair start that the shared repair gate
    /// withheld (#8766): the attempt still counts as an open seam, but the
    /// start is not printed.
    pub(crate) start_withheld: bool,
    /// The HEAD the attempt's evidence describes (its after phase's HEAD when
    /// it has one, otherwise its before phase's).
    pub(crate) evidence_head: String,
    pub(crate) receipt: AgentStatusAttemptReceipt,
    /// The refusal the attempt's most recent after phase recorded, if any.
    pub(crate) last_after_refusal: Option<AgentStatusAfterRefusal>,
    /// For an attempt awaiting its edit whose HEAD no longer descends from
    /// its prepared head: the recovery its after phase would print when it
    /// refuses (attempt authority's narration).
    pub(crate) diverged_recovery: Option<DivergedHeadRecovery>,
    /// For an interrupted focused finish with no retained terminal evidence:
    /// the recovery limitation status reports instead of reading the shared
    /// compatibility receipt as this attempt's.
    pub(crate) focused_recovery: Option<FocusedRecovery>,
}

/// One route for an interrupted focused finish: either retry the after phase
/// with the same caller-reported result, or start a new attempt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct FocusedRecovery {
    pub(crate) limitation: &'static str,
    /// Whether the after phase can recover this finish when it is re-run
    /// with the same `--test-result FILE`.
    pub(crate) retry_same_result: bool,
}

/// The workflow receipt read against one attempt. Only a `ready_to_finish`
/// attempt can have a receipt issued for it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum AgentStatusAttemptReceipt {
    /// The attempt has no compliant, current after verdict to issue against.
    NotApplicable,
    /// No receipt at the workflow receipt path is bound to this attempt's
    /// after verdict (the file is absent, or it parses but belongs to other
    /// work). A receipt whose JSON cannot be read at all is `Unreadable`,
    /// not `NotIssued`: conflating them would tell an orchestrator the
    /// receipt was never issued. Used only for legacy manifests that never
    /// retained an attempt-local result.
    NotIssued,
    /// The workflow receipt is bound to a different repair attempt, and this
    /// attempt has no retained terminal receipt to read instead (legacy
    /// one-slot projection). A later attempt's after phase replaced the
    /// compatibility file; the earlier outcome can no longer be reconstructed
    /// from it.
    Superseded { by_attempt_id: String },
    /// The receipt file at the workflow receipt path exists but is not
    /// parseable JSON, so status cannot tell whether it was issued for this
    /// attempt's after verdict. Distinct from `NotIssued`, which means no
    /// receipt file is there (or the readable file belongs to other work).
    /// Used only when this attempt did not retain a local result.
    Unreadable,
    /// This attempt's result cannot be projected: a declared terminal
    /// retention that is missing, digest-mismatched, escaped, or unbound, or
    /// a bound legacy compatibility receipt whose verify document is missing
    /// or fails verdict binding. Status must not fall back to another
    /// attempt's compatibility receipt.
    Unavailable {
        path: Option<String>,
        reason: String,
    },
    /// The receipt bound to this attempt's after verdict, read through the
    /// receipt owner. `path` is the exact artifact that was read.
    Issued {
        path: String,
        reading: Box<AgentReceiptReading>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentStatusAfterRefusal {
    pub(crate) reason: String,
    pub(crate) recorded_unix_ms: u64,
    /// Total after-phase refusals the attempt recorded (not capped).
    pub(crate) refusal_count: u32,
    /// True once the attempt spent its after-phase retry budget.
    pub(crate) retry_budget_exhausted: bool,
    /// Bounded earlier-to-latest history as `(recorded_unix_ms, reason)`.
    pub(crate) history: Vec<(u64, String)>,
}

impl AgentStatusAfterRefusal {
    fn json(&self) -> Value {
        serde_json::json!({
            "reason": self.reason,
            "recorded_unix_ms": self.recorded_unix_ms,
            "refusal_count": self.refusal_count,
            "retry_budget_exhausted": self.retry_budget_exhausted,
            "history": self.history.iter().map(|(recorded_unix_ms, reason)| serde_json::json!({
                "reason": reason,
                "recorded_unix_ms": recorded_unix_ms
            })).collect::<Vec<_>>()
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentStatusSeam {
    pub(crate) seam_id: String,
    pub(crate) source: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentStatusArtifact {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) path: String,
    pub(crate) present: bool,
    pub(crate) bytes: Option<u64>,
    pub(crate) modified: Option<SystemTime>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentStatusCommand {
    pub(crate) step: String,
    pub(crate) artifact: String,
    pub(crate) reason: String,
    pub(crate) command: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentStatusWarning {
    pub(crate) kind: String,
    pub(crate) artifact: String,
    pub(crate) message: String,
}

impl AgentStatusCommand {
    /// Whether this step only makes sense after the focused test edit.
    pub(crate) fn runs_after_test_edit(&self) -> bool {
        AFTER_TEST_EDIT_STEPS.contains(&self.step.as_str())
    }

    /// #13244: whether the rendered command still embeds the unresolved
    /// `<seam-id>` placeholder because status recovered no seam id. Such a
    /// command is a template requiring substitution, not a runnable command;
    /// the JSON surfaces mark it `requires_substitution: true` so a machine
    /// consumer never executes the placeholder verbatim. Commands without the
    /// token are ready to run as-is.
    pub(crate) fn requires_substitution(&self) -> bool {
        self.command.contains(UNRESOLVED_SEAM_ID_PLACEHOLDER)
    }
}

impl AgentStatusReport {
    /// Every issued receipt that records no ripr-run test, paired with its
    /// attempt id, most telling first (#14146): a caller-reported failure,
    /// then `none recorded`, then a caller-reported pass, attempt order within
    /// each. A cold agent reads `status: complete` plus movement `improved` as
    /// a pass, even when the focused test fails; this names the test-run axis
    /// explicitly, and one attempt's `none recorded` never hides another
    /// attempt's reported failure.
    pub(crate) fn unrun_test_receipts(&self) -> Vec<(&str, &AgentReceiptReading)> {
        let mut readings = self
            .repair_attempts
            .iter()
            .filter_map(|attempt| match &attempt.receipt {
                AgentStatusAttemptReceipt::Issued { reading, .. } if reading.test_not_run() => {
                    Some((attempt.attempt_id.as_str(), &**reading))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        readings.sort_by_key(|(_, reading)| test_run::aggregate_rank(reading));
        readings
    }

    /// The one test-run reading the aggregate JSON `test_run` object reports:
    /// the most telling of [`Self::unrun_test_receipts`].
    pub(crate) fn unrun_test_receipt(&self) -> Option<(&str, &AgentReceiptReading)> {
        self.unrun_test_receipts().into_iter().next()
    }

    /// #10984: a current gap-bound attempt that finished with its own retained
    /// receipt showing the gap closed. A gap-bound route never writes the
    /// legacy seam workflow files, so their absence says nothing about it.
    /// Only a non-legacy gap binding, a `finished` disposition at a current
    /// head and a receipt issued from retained terminal evidence qualify;
    /// every pending, refused, stale, unconfirmed or unavailable attempt
    /// keeps absent legacy artifacts counted.
    fn has_current_finished_gap_attempt(&self) -> bool {
        self.repair_attempts.iter().any(|attempt| {
            attempt.gap_base.is_some()
                && !attempt.legacy_gap_binding
                && attempt.disposition == "finished"
                && attempt.head_current == Some(true)
                && matches!(
                    &attempt.receipt,
                    AgentStatusAttemptReceipt::Issued { reading, .. } if reading.shows_gap_closed()
                )
        })
    }

    pub(crate) fn status(&self) -> &'static str {
        let artifact_absent = self.artifacts.iter().any(|artifact| !artifact.present)
            && !self.has_current_finished_gap_attempt();
        if self.next_command.is_some() || artifact_absent {
            "incomplete"
        } else if self.warnings.is_empty() {
            "complete"
        } else {
            "warning"
        }
    }
}

pub(crate) fn build_agent_status_report(root: &Path, root_argument: &Path) -> AgentStatusReport {
    build_agent_status_report_from(root, root_argument, None)
}

pub(crate) fn build_agent_status_report_from(
    root: &Path,
    root_argument: &Path,
    store: Option<&Path>,
) -> AgentStatusReport {
    let root_display = display_path(root_argument);
    // #3999/#6313: bind command identity from the native root before rendering;
    // the report's `root` field keeps its existing display presentation.
    let command_root = bound_root(&root_path_display(root_argument));
    keep_follow_up_templates_reachable(&command_root);
    let artifacts = ARTIFACTS
        .iter()
        .map(|artifact| inspect_artifact(root, artifact))
        .collect::<Vec<_>>();
    let mut warnings = Vec::new();
    let seam = recover_seam_id(root, &artifacts, &mut warnings);
    warnings.extend(stale_warnings(&artifacts));
    // #9103: the legacy seam workflow (`agent packet`/`brief`/`receipt`
    // `--seam-id`) cannot run for a gap-bound subject, whose verify document
    // names a canonical gap id; offering those commands would send a reader
    // to a start the Rust seam inventory refuses. The attempt rows below own
    // the gap-bound next step.
    let gap_bound_seam = seam
        .as_ref()
        .is_some_and(|seam| crate::app::gap_bound_repair::is_gap_bound_subject(&seam.seam_id));
    let missing_commands = if gap_bound_seam {
        Vec::new()
    } else {
        missing_commands(root_argument, seam.as_ref(), &artifacts)
    };
    let receipt = read_workflow_receipt(root);
    // One lazily loaded repair-admission gate per status read (#8766).
    let gate = RepairStartGate::new(root).read_only();
    let repair_attempts =
        inspect_repair_attempts(root, &command_root, &receipt, &mut warnings, store, &gate);
    let (store_flag, store_locator) = match resolve_store(
        root,
        store,
        crate::app::repair_attempt::RepairAttemptStoreAccess::Open,
    ) {
        Ok(resolved) => (resolved.quoted_store_flag(), resolved.locator().to_string()),
        Err(_) => (
            quoted_store_flag(store),
            store
                .map(|path| path.to_string_lossy().replace('\\', "/"))
                .filter(|locator| !locator.is_empty())
                .unwrap_or_else(|| REPAIR_ATTEMPT_DIRECTORY.to_string()),
        ),
    };
    let next_command = select_next_command(
        &command_root,
        seam.as_ref(),
        repair_attempts.as_ref(),
        &missing_commands,
        &mut warnings,
        StoreFollowUp {
            locator: &store_locator,
            flag: &store_flag,
        },
        &gate,
    );

    AgentStatusReport {
        root: root_display,
        seam,
        artifacts,
        repair_attempts: repair_attempts.unwrap_or_default(),
        missing_commands,
        next_command,
        warnings,
    }
}

/// Reads every repair attempt through the attempt authority. `None` means the
/// inventory could not be trusted (an unreadable directory or manifest), in
/// which case a warning says so and status selects no command.
fn inspect_repair_attempts(
    root: &Path,
    root_display: &str,
    receipt: &WorkflowReceiptRead,
    warnings: &mut Vec<AgentStatusWarning>,
    store: Option<&Path>,
    gate: &RepairStartGate,
) -> Option<Vec<AgentStatusRepairAttempt>> {
    let resolved = match resolve_store(root, store, RepairAttemptStoreAccess::Open) {
        Ok(resolved) => resolved,
        Err(error) => {
            warnings.push(AgentStatusWarning {
                kind: "repair_attempt_unreadable".to_string(),
                artifact: store
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| REPAIR_ATTEMPT_DIRECTORY.to_string()),
                message: format!("could not open repair attempt store: {error}"),
            });
            return None;
        }
    };
    let store_label = resolved.locator().to_string();
    let entries = match inventory_repair_attempts_from(root, store) {
        Ok(entries) => entries,
        Err(error) => {
            warnings.push(AgentStatusWarning {
                kind: "repair_attempt_unreadable".to_string(),
                artifact: store_label,
                message: format!("could not list repair attempts: {error}"),
            });
            return None;
        }
    };
    if entries.is_empty() {
        return Some(Vec::new());
    }
    let current_head = crate::agent::artifact::current_git_head(root).ok();
    // Finished attempts re-read one worktree; share a capture per policy for
    // this call only (#9823).
    let _capture_scope = crate::edit_cage::ReevaluationMemoScope::begin();
    let mut attempts = Vec::new();
    let mut trusted = true;
    for entry in entries {
        match entry {
            RepairAttemptInventoryEntry::Valid(manifest) => attempts.push(status_repair_attempt(
                root_display,
                &store_label,
                &resolved.quoted_store_flag(),
                &manifest,
                current_head.as_deref(),
                receipt,
                gate,
            )),
            RepairAttemptInventoryEntry::Invalid { directory, error } => {
                trusted = false;
                warnings.push(AgentStatusWarning {
                    kind: "repair_attempt_unreadable".to_string(),
                    artifact: format!("{store_label}/{directory}/attempt.json"),
                    message: format!(
                        "repair attempt `{directory}` was refused ({error}); status selects no next command until it is repaired or removed"
                    ),
                });
            }
        }
    }
    if trusted {
        warnings.extend(finished_attempt_warnings(
            gate,
            root_display,
            &attempts,
            current_head.as_deref(),
            &resolved.quoted_store_flag(),
        ));
    }
    trusted.then_some(attempts)
}

/// The workflow receipt read against one attempt's after verdict. Status
/// reads the receipt only to match it against a finished attempt's after
/// verdict; a receipt whose JSON cannot be parsed keeps its own state so a
/// malformed file is never reported as "never issued".
#[derive(Clone, Debug, Eq, PartialEq)]
enum WorkflowReceiptRead {
    /// No receipt file exists at the workflow receipt path.
    Missing,
    /// The receipt file exists but is not parseable JSON.
    Unreadable,
    Parsed(Value),
}

/// The workflow receipt, when it exists and parses. Status reads it only to
/// match it against a finished attempt's after verdict.
fn read_workflow_receipt(root: &Path) -> WorkflowReceiptRead {
    let text = match std::fs::read_to_string(root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT)) {
        Ok(text) => text,
        Err(error) => {
            return if error.kind() == std::io::ErrorKind::NotFound {
                WorkflowReceiptRead::Missing
            } else {
                // The file exists but cannot be read (permissions, race with
                // a rewrite, ...): that is an unreadable receipt, never a
                // missing one — reporting it as Missing would claim the
                // receipt was never issued.
                WorkflowReceiptRead::Unreadable
            };
        }
    };
    match serde_json::from_str(&text) {
        Ok(value) => WorkflowReceiptRead::Parsed(value),
        Err(_) => WorkflowReceiptRead::Unreadable,
    }
}

/// Whether a receipt was issued for exactly this attempt's after verdict.
///
/// Status prefers the attempt-local terminal receipt. The one-slot
/// compatibility file is used only for legacy manifests that never retained
/// a local result. A declared-but-unusable local result never falls back to
/// another attempt's projection.
fn attempt_receipt(
    root: &Path,
    manifest: &RepairAttemptManifest,
    receipt: &WorkflowReceiptRead,
) -> AgentStatusAttemptReceipt {
    let Some(after) = manifest
        .after
        .as_ref()
        .filter(|_| manifest.state == RepairAttemptState::ReadyToFinish)
    else {
        return AgentStatusAttemptReceipt::NotApplicable;
    };
    match load_attempt_terminal_receipt(root, manifest) {
        AttemptTerminalReceipt::Issued { path, value } => AgentStatusAttemptReceipt::Issued {
            path,
            reading: Box::new(test_run::issued_reading(manifest, &value)),
        },
        AttemptTerminalReceipt::Unavailable { path, reason } => {
            AgentStatusAttemptReceipt::Unavailable { path, reason }
        }
        // #9103: a gap-bound attempt's receipt is issued with retained
        // terminal evidence (above). One finished without it (by the C2b build,
        // which issued none) never consults the one-slot compatibility file,
        // which another attempt's receipt may occupy.
        AttemptTerminalReceipt::NotRetained
            if manifest.gap_binding.is_some() || after.focused_result.is_some() =>
        {
            // A focused finish records its complete evidence under the
            // attempt. A standalone compatibility receipt cannot stand in for
            // the after phase's durable evaluation outcome.
            AgentStatusAttemptReceipt::NotIssued
        }
        AttemptTerminalReceipt::NotRetained => {
            legacy_workflow_attempt_receipt(root, manifest, after, receipt)
        }
    }
}

fn legacy_workflow_attempt_receipt(
    root: &Path,
    manifest: &RepairAttemptManifest,
    after: &crate::app::repair_attempt::RepairAttemptAfter,
    receipt: &WorkflowReceiptRead,
) -> AgentStatusAttemptReceipt {
    let receipt = match receipt {
        WorkflowReceiptRead::Missing => return AgentStatusAttemptReceipt::NotIssued,
        WorkflowReceiptRead::Unreadable => return AgentStatusAttemptReceipt::Unreadable,
        WorkflowReceiptRead::Parsed(value) => value,
    };
    let bound = |pointer: &str, expected: &str| {
        receipt.pointer(pointer).and_then(Value::as_str) == Some(expected)
    };
    if !(bound("/repair_attempt/attempt_id", after.attempt_id.as_str())
        && bound("/repair_attempt/after_head", &after.repository_head)
        && bound("/repair_attempt/delta_sha256", &after.delta_sha256)
        && bound("/repair_attempt/packet_sha256", &after.packet_sha256))
    {
        if let Some(other) = receipt
            .pointer("/repair_attempt/attempt_id")
            .and_then(Value::as_str)
            .filter(|other| *other != after.attempt_id.as_str())
        {
            return AgentStatusAttemptReceipt::Superseded {
                by_attempt_id: other.to_string(),
            };
        }
        return AgentStatusAttemptReceipt::NotIssued;
    }
    // The one-slot compatibility file carries no digest of its own, so a
    // 4-field match alone must not issue a reading: the workflow verify
    // document must exist and the receipt's verdict must bind to it through
    // the shared evidence authority (#5256). Anything else is unavailable —
    // status reports `unconfirmed` with the reason instead of `finished`.
    let verify_bytes = match std::fs::read(root.join(WORKFLOW_AGENT_VERIFY_ARTIFACT)) {
        Ok(bytes) => bytes,
        Err(_) => {
            return AgentStatusAttemptReceipt::Unavailable {
                path: Some(WORKFLOW_AGENT_RECEIPT_ARTIFACT.to_string()),
                reason: format!(
                    "the workflow receipt is bound to this attempt but its verify document at `{WORKFLOW_AGENT_VERIFY_ARTIFACT}` cannot be read, so the verdict is unconfirmed"
                ),
            };
        }
    };
    if let Err(reason) = validate_issued_receipt_evidence(root, manifest, receipt, &verify_bytes) {
        return AgentStatusAttemptReceipt::Unavailable {
            path: Some(WORKFLOW_AGENT_RECEIPT_ARTIFACT.to_string()),
            reason,
        };
    }
    // Canonical admission for a never-promoted projection: the pair's
    // basis is live by construction (it was just minted from these
    // snapshots or hand-shaped against them), so the workflow verify
    // document must be their canonical render. This defeats
    // never-promoted and jointly rewritten projections at the
    // compatibility fallback. A missing basis is unconfirmed too: the
    // validator does not check after-path existence, so a pair naming a
    // missing snapshot would otherwise read issued. Only an admitted
    // pair issues here. Retained pairs are NOT re-admitted: their basis
    // is historical and the live snapshots legitimately advance (#5256).
    match canonically_admit_terminal_pair(root, &verify_bytes) {
        CanonicalAdmission::Admitted => {}
        CanonicalAdmission::Refused { reason } | CanonicalAdmission::Unavailable { reason } => {
            return AgentStatusAttemptReceipt::Unavailable {
                path: Some(WORKFLOW_AGENT_RECEIPT_ARTIFACT.to_string()),
                reason,
            };
        }
    }
    AgentStatusAttemptReceipt::Issued {
        path: WORKFLOW_AGENT_RECEIPT_ARTIFACT.to_string(),
        reading: Box::new(AgentReceiptReading::from_value(receipt)),
    }
}

/// Status's reading of one attempt. `head_current` asks the question the
/// attempt's next step depends on: for an attempt awaiting its edit, whether
/// its after phase would evaluate the current HEAD as the attempt's (the
/// attempt authority's lineage rule: the prepared head, or for an ordinary
/// attempt a commit that descends from it); for an attempt with an after
/// verdict, whether HEAD is still the head that verdict recorded.
fn status_repair_attempt(
    root_display: &str,
    store_locator: &str,
    store_flag: &str,
    manifest: &RepairAttemptManifest,
    current_head: Option<&str>,
    receipt: &WorkflowReceiptRead,
    gate: &RepairStartGate,
) -> AgentStatusRepairAttempt {
    let root = gate.root();
    let gap_base = gap_base_of(manifest);
    let restart_command =
        new_repair_attempt_command(root_display, &manifest.seam_id, gap_base, store_flag);
    let restart = Some(restart_command.clone());
    let receipt = attempt_receipt(root, manifest, receipt);
    let head_reading = repair_attempt_head_reading(root, manifest, current_head);
    let baseline = repair_attempt_baseline_reading(root, manifest);
    let evidence_head = head_reading.evidence_head;
    let mut diverged_recovery = None;
    let legacy_gap_binding = manifest
        .gap_binding
        .as_ref()
        .is_some_and(crate::app::repair_attempt::RepairAttemptGapBinding::is_legacy);
    let (head_current, (state, disposition, command)) = match manifest.state {
        // The retained before capture owns this immutable limitation. A moved
        // HEAD, retry, or fresh session cannot make that capture comparable.
        RepairAttemptState::AwaitingEdit | RepairAttemptState::Prepared
            if !baseline.permits_continuation() =>
        {
            (
                head_reading.head_current,
                (
                    repair_attempt_state_label(&manifest.state),
                    match &baseline {
                        RepairAttemptBaselineReading::Ambiguous => "baseline_ambiguous",
                        _ => "baseline_unavailable",
                    },
                    restart,
                ),
            )
        }
        // A legacy (C2a) gap marker has no immutable base commit: its after
        // phase refuses, so the only next action is a fresh start.
        RepairAttemptState::AwaitingEdit if legacy_gap_binding => (
            head_reading.head_current,
            ("awaiting_edit", "prepared_at_other_head", restart),
        ),
        RepairAttemptState::AwaitingEdit => {
            match head_reading.after_admission {
                // #8726: a spent after-phase retry budget makes the recorded
                // after command a refusal, so it is never offered; the
                // fresh start goes through the same repair gate below.
                Some(AfterPhaseHeadAdmission::Current { .. })
                    if crate::app::repair_attempt::after_refusal_budget_exhausted(manifest) =>
                {
                    (Some(true), ("awaiting_edit", "retry_budget_spent", restart))
                }
                Some(AfterPhaseHeadAdmission::Current { .. }) => (
                    Some(true),
                    (
                        "awaiting_edit",
                        "resumable",
                        Some(crate::agent::human_after_phase_follow_up_for_display(
                            &manifest.next_command,
                            root_display,
                        )),
                    ),
                ),
                // A spent budget dominates a moved head: the after phase stops
                // on the budget before it looks at HEAD, so the diverged-head
                // reset-then-rerun recipe would offer the refused command.
                Some(AfterPhaseHeadAdmission::RefusedDiverged { .. })
                    if crate::app::repair_attempt::after_refusal_budget_exhausted(manifest) =>
                {
                    (
                        Some(false),
                        ("awaiting_edit", "retry_budget_spent", restart),
                    )
                }
                Some(AfterPhaseHeadAdmission::FinishesStale { .. }) => (
                    Some(false),
                    ("awaiting_edit", "prepared_at_other_head", restart),
                ),
                Some(AfterPhaseHeadAdmission::RefusedDiverged { current_head }) => {
                    diverged_recovery = Some(diverged_head_recovery_for_subject(
                        root_display,
                        manifest.repair_attempt_id.as_str(),
                        &manifest.seam_id,
                        &manifest.repository_head,
                        &current_head,
                        store_flag,
                        gap_base,
                    ));
                    (
                        Some(false),
                        ("awaiting_edit", "prepared_at_other_head", restart),
                    )
                }
                // HEAD unreadable, or its lineage to the prepared head could not
                // be established: status cannot tell what the after phase would do.
                None => (None, ("awaiting_edit", "head_unknown", None)),
            }
        }
        _ => (
            head_reading.head_current,
            status_after_disposition(manifest, &receipt, restart),
        ),
    };
    // #8766: the per-attempt `command` is a repair start whenever it is the
    // restart; it is carried only while the shared repair gate admits the
    // seam, so `repair_attempts[].command` never prints a start the same
    // build refuses (the withheld note rides the warnings / claim boundary).
    let command_is_restart = command.as_deref() == Some(restart_command.as_str());
    // The recorded refusal text and the diverged-head recovery also embed a
    // restart recipe (`... --phase before`); they are consulted only when one
    // is present, so the gate loads at most once and only when needed.
    let carries_start_recipe = diverged_recovery.is_some()
        || manifest
            .last_after_refusal
            .as_ref()
            .is_some_and(|refusal| start_recipe_offset(&refusal.reason).is_some())
        || matches!(
            &receipt,
            AgentStatusAttemptReceipt::Issued { reading, .. }
                if reading
                    .recommended_action
                    .as_deref()
                    .is_some_and(|action| start_recipe_offset(action).is_some())
        );
    let seam_refused =
        (command_is_restart || carries_start_recipe) && gate.check(&manifest.seam_id).is_some();
    let withheld = command_is_restart && seam_refused;
    let command = if withheld { None } else { command };
    if seam_refused && let Some(recovery) = diverged_recovery.as_mut() {
        // Keep the reset route; the new-attempt route is withheld.
        recovery.restart = String::new();
    }
    let mut receipt = receipt;
    if seam_refused
        && let AgentStatusAttemptReceipt::Issued { reading, .. } = &mut receipt
        && let Some(action) = reading.recommended_action.as_mut()
    {
        *action = without_start_recipe(action);
    }
    AgentStatusRepairAttempt {
        attempt_id: manifest.repair_attempt_id.as_str().to_string(),
        seam_id: manifest.seam_id.clone(),
        gap_base: gap_base.map(str::to_string),
        legacy_gap_binding,
        state,
        head_current,
        disposition,
        baseline,
        manifest: format!(
            "{store_locator}/{}/attempt.json",
            manifest.repair_attempt_id.as_str()
        ),
        command,
        start_withheld: withheld,
        evidence_head,
        receipt,
        last_after_refusal: manifest.last_after_refusal.as_ref().map(|refusal| {
            AgentStatusAfterRefusal {
                reason: if seam_refused {
                    without_start_recipe(&refusal.reason)
                } else {
                    refusal.reason.clone()
                },
                recorded_unix_ms: refusal.recorded_unix_ms,
                refusal_count: crate::app::repair_attempt::after_refusal_total(manifest),
                retry_budget_exhausted: crate::app::repair_attempt::after_refusal_budget_exhausted(
                    manifest,
                ),
                history: manifest
                    .after_refusal_history
                    .iter()
                    .map(|entry| {
                        let reason = if seam_refused {
                            without_start_recipe(&entry.reason)
                        } else {
                            entry.reason.clone()
                        };
                        (entry.recorded_unix_ms, reason)
                    })
                    .collect(),
            }
        }),
        diverged_recovery,
        focused_recovery: focused_receipt_recovery(root, manifest),
    }
}

/// Recorded or narrated recovery text with the new-attempt recipe removed
/// (#8766). Recovery text ends its `to recover:` / `otherwise,` / `Then start
/// a new attempt:` sentences with a recipe that runs
/// `ripr agent repair ... --phase before`; when the repair gate does not
/// admit a new start, only that recipe is replaced by a statement that no
/// new attempt is offered. The undo and inspect guidance before it, any
/// sentence after it, and every `--phase after` rerun stay: the recipe is
/// bounded to its own sentence, starts at a recipe marker (or at the nearest
/// `rerun` / `run` before the command), and never reaches back across a
/// `--phase after` command.
pub(crate) fn without_start_recipe(text: &str) -> String {
    text.split('\n')
        .map(without_start_recipe_in_line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Byte offsets of every ". " sentence break that is outside a backtick span.
fn sentence_breaks(line: &str) -> impl Iterator<Item = usize> + '_ {
    line.match_indices(". ")
        .map(|(i, _)| i)
        .filter(|&i| line[..i].matches('`').count().is_multiple_of(2))
}

/// Start recipes include the bare compatibility hint recorded by receipt
/// refusal, not only the fully spelled before-phase command. Match prose
/// markers without changing the original path or command bytes.
fn start_recipe_offset(line: &str) -> Option<usize> {
    let lower = line.to_ascii_lowercase();
    let bare = [
        "start a new attempt with `ripr agent repair",
        "start a new attempt with `ripr repair",
    ]
    .into_iter()
    .filter_map(|marker| {
        lower
            .find(marker)
            .map(|at| at + marker.find('`').unwrap_or(0) + 1)
    })
    .min();
    line.find("--phase before").into_iter().chain(bare).min()
}

/// What replaces a withheld new-attempt recipe (#8766).
pub(crate) const START_RECIPE_WITHHELD: &str =
    "a new attempt is not offered: the repair gate does not admit a new start";

fn without_start_recipe_in_line(line: &str) -> String {
    const WITHHELD: &str = START_RECIPE_WITHHELD;
    const MARKERS: [&str; 6] = [
        "Then start a new attempt",
        "To keep the change,",
        "start a fresh attempt",
        "start a new attempt",
        "otherwise, prepare a new attempt",
        "set your test edit aside",
    ];
    const FALLBACKS: [&str; 4] = [
        ", then rerun ",
        " then rerun ",
        "rerun ",
        "run `ripr agent repair",
    ];
    const AFTER: &str = "--phase after";
    let mut line = line.to_string();
    while let Some(at) = start_recipe_offset(&line) {
        // The recipe lives in one sentence; a sentence ends at ". " outside
        // a backtick span (a command can contain `--root . --store x`).
        let sentence_start = sentence_breaks(&line)
            .filter(|&i| i < at)
            .last()
            .map_or(0, |i| i + 2);
        // Never reach back across a `--phase after` command.
        let window_start = line[sentence_start..at]
            .rfind(AFTER)
            .map_or(sentence_start, |i| {
                let mut end = sentence_start + i + AFTER.len();
                if line[end..].starts_with('`') {
                    end += 1;
                }
                end
            });
        let window = &line[window_start..at];
        let lower_window = window.to_ascii_lowercase();
        let start = MARKERS
            .iter()
            .filter_map(|marker| lower_window.find(&marker.to_ascii_lowercase()))
            .min()
            .or_else(|| FALLBACKS.iter().find_map(|marker| window.rfind(marker)))
            .map_or(at, |i| window_start + i);
        let tail = &line[at..];
        let sentence_end = sentence_breaks(&line)
            .find(|&i| i >= at)
            .map(|i| i - at)
            .unwrap_or_else(|| {
                if tail.ends_with('.') {
                    tail.len() - 1
                } else {
                    tail.len()
                }
            });
        // When a runnable `--phase after` command follows in the same
        // sentence it is kept: the recipe ends at its own closing backtick.
        let after_command_follows = tail[..sentence_end].contains("ripr agent repair")
            && tail[..sentence_end].contains(AFTER);
        let end = if after_command_follows {
            at + tail.find('`').map_or(sentence_end, |i| i + 1)
        } else {
            at + sentence_end
        };
        let kept = line[..start].trim_end_matches([' ', ',']);
        let separator = if kept.is_empty() { "" } else { " " };
        line = format!("{kept}{separator}({WITHHELD}){}", &line[end..]);
    }
    line
}

/// The recovery route for an attempt whose prepared head moved, offered when
/// the new-attempt route is withheld (#8766): restore the prepared head, then
/// rerun the attempt's after phase. The reason carries the cause, the reset
/// recipe and why no new attempt is offered.
fn diverged_recovery_command(
    root_display: &str,
    store_flag: &str,
    attempt_id: &str,
    artifact: &str,
    recovery: &DivergedHeadRecovery,
) -> AgentStatusCommand {
    AgentStatusCommand {
        step: "repair_attempt_after".to_string(),
        artifact: artifact.to_string(),
        reason: format!(
            "repair attempt `{attempt_id}` is awaiting an edit, but its after phase would refuse: {} {} A new attempt is not offered (see the repair_start_withheld note)",
            recovery.cause, recovery.reset
        ),
        command: format!(
            "ripr agent repair --root {}{store_flag} --attempt {} --phase after",
            shell_arg(root_display),
            shell_arg(attempt_id)
        ),
    }
}

/// State, disposition, and command for an attempt that is not awaiting its
/// edit.
fn status_after_disposition(
    manifest: &RepairAttemptManifest,
    receipt: &AgentStatusAttemptReceipt,
    restart: Option<String>,
) -> (&'static str, &'static str, Option<String>) {
    match manifest.state {
        RepairAttemptState::AwaitingEdit => ("awaiting_edit", "head_unknown", None),
        RepairAttemptState::Prepared => ("prepared", "not_published", restart),
        // `ready_to_finish` only says the edit cage admitted the edit. The
        // attempt reads `finished` only when the receipt issued for this
        // attempt is advisory with static grip improved (receipt owner). A
        // receipt whose grip did not rise leaves the gap open, so the seam is
        // restarted; any other reading is reported, never called finished.
        RepairAttemptState::ReadyToFinish => match receipt {
            AgentStatusAttemptReceipt::Issued { reading, .. } if reading.shows_gap_closed() => {
                ("ready_to_finish", "finished", None)
            }
            AgentStatusAttemptReceipt::Issued { reading, .. } if reading.leaves_gap_open() => {
                ("ready_to_finish", "gap_open", restart)
            }
            _ => ("ready_to_finish", "unconfirmed", None),
        },
        RepairAttemptState::Stale => ("stale", "ended", restart),
        RepairAttemptState::Incomparable => ("incomparable", "ended", restart),
        RepairAttemptState::Failed => ("failed", "ended", restart),
    }
}

/// Warnings for finished attempts whose receipt does not let status call the
/// loop complete. A seam with a new attempt awaiting its edit, or with a
/// `finished` attempt (advisory receipt, static grip improved) still at the
/// HEAD its after phase recorded, needs no warning. That after head may
/// itself descend from the prepared head (a committed focused test). Otherwise
/// each finished attempt whose evidence describes another HEAD is stale, and
/// each attempt whose receipt does not report improved grip says why.
fn finished_attempt_warnings(
    gate: &RepairStartGate,
    root_display: &str,
    attempts: &[AgentStatusRepairAttempt],
    current_head: Option<&str>,
    store_flag: &str,
) -> Vec<AgentStatusWarning> {
    let settled_seams = attempts
        .iter()
        .filter(|attempt| {
            attempt.disposition == "resumable"
                || (attempt.disposition == "finished" && attempt.head_current == Some(true))
        })
        .map(|attempt| attempt.seam_id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let mut warnings = Vec::new();
    for attempt in attempts {
        if settled_seams.contains(attempt.seam_id.as_str()) {
            continue;
        }
        match attempt.disposition {
            "baseline_ambiguous" | "baseline_unavailable" => {
                if let Some(message) = attempt.baseline.limitation() {
                    warnings.push(AgentStatusWarning {
                        kind: format!("repair_attempt_{}", attempt.disposition),
                        artifact: attempt.manifest.clone(),
                        message,
                    });
                }
            }
            "finished" => warnings.push(AgentStatusWarning {
                kind: "repair_receipt_stale".to_string(),
                artifact: WORKFLOW_AGENT_RECEIPT_ARTIFACT.to_string(),
                message: format!(
                    "the receipt for repair attempt `{}` (gap `{}`) reports static grip improved (receipt advisory) at HEAD `{}`, the head its after phase recorded, but {}; status does not report the loop complete. Re-read the current inputs with `ripr check --root {}` before relying on it",
                    attempt.attempt_id,
                    attempt.seam_id,
                    attempt.evidence_head,
                    match (current_head, attempt.head_current) {
                        (Some(head), _) if head != attempt.evidence_head => format!("the repository HEAD is now `{head}` and its static evidence is stale against HEAD"),
                        (Some(_), Some(false)) => "bound inputs no longer match the recorded evidence".to_string(),
                        _ => "currentness of the bound evidence could not be established".to_string(),
                    },
                    shell_arg(root_display)
                ),
            }),
            "unconfirmed" => warnings.push(AgentStatusWarning {
                kind: "repair_receipt_unconfirmed".to_string(),
                artifact: WORKFLOW_AGENT_RECEIPT_ARTIFACT.to_string(),
                message: format!(
                    "repair `{}` (gap `{}`) changed only the files the repair allows, but {}; status does not report the loop complete{}{}",
                    attempt.attempt_id,
                    attempt.seam_id,
                    unconfirmed_receipt_reason(attempt),
                    match &attempt.receipt {
                        // #8766: the start is named only when the repair gate admits it.
                        AgentStatusAttemptReceipt::Superseded { .. } => {
                            match gate.check(&attempt.seam_id) {
                                Some(refusal) => format!(
                                    ". {}",
                                    repair_start_withheld_note(
                                        root_display,
                                        &attempt.seam_id,
                                        &refusal
                                    )
                                ),
                                None => format!(
                                    ". If `{}` still has its gap open, start a new attempt with `{}`",
                                    attempt.seam_id,
                                    new_repair_attempt_command(
                                        root_display,
                                        &attempt.seam_id,
                                        attempt.gap_base.as_deref(),
                                        store_flag
                                    )
                                ),
                            }
                        }
                        _ => String::new(),
                    },
                    match &attempt.last_after_refusal {
                        Some(refusal) => format!(
                            ". Its last after phase was refused: {}",
                            refusal.reason
                        ),
                        None => String::new(),
                    }
                ) + &match attempt.focused_recovery {
                    // An interrupted focused finish has no issued receipt;
                    // say why. A retryable finish names only the same-result
                    // retry; any other names the new-attempt route the gate
                    // admits.
                    Some(recovery) if recovery.retry_same_result => {
                        format!(". {}", recovery.limitation)
                    }
                    Some(FocusedRecovery { limitation, .. }) => format!(
                        ". {limitation}{}",
                        match gate.check(&attempt.seam_id) {
                            Some(refusal) => format!(
                                ". {}",
                                repair_start_withheld_note(root_display, &attempt.seam_id, &refusal)
                            ),
                            None => format!(
                                ". Start a new attempt with `{}`",
                                new_repair_attempt_command(
                                    root_display,
                                    &attempt.seam_id,
                                    attempt.gap_base.as_deref(),
                                    store_flag
                                )
                            ),
                        }
                    ),
                    None => String::new(),
                },
            }),
            _ => {}
        }
    }
    warnings
}

fn unconfirmed_receipt_reason(attempt: &AgentStatusRepairAttempt) -> String {
    match &attempt.receipt {
        AgentStatusAttemptReceipt::Issued { reading, .. } if !reading.is_advisory() => format!(
            "its receipt is `{}`{} and an invalid or incomplete receipt does not show the gap closed (movement `{}`)",
            reading.status.as_deref().unwrap_or("unknown"),
            reading
                .analysis_outcome_error
                .as_deref()
                .map(|error| format!(" ({})", error.trim_end_matches('.')))
                .unwrap_or_default(),
            reading.movement.as_deref().unwrap_or("unknown")
        ),
        AgentStatusAttemptReceipt::Issued { reading, .. } => format!(
            "its receipt reports movement `{}`, which does not show the gap closed{}",
            reading.movement.as_deref().unwrap_or("unknown"),
            reading
                .recommended_action
                .as_deref()
                .map(|action| format!(
                    "; the receipt's next action: {}",
                    action.trim_end_matches('.')
                ))
                .unwrap_or_default()
        ),
        AgentStatusAttemptReceipt::Superseded { by_attempt_id } => format!(
            "the receipt its after phase wrote to `{WORKFLOW_AGENT_RECEIPT_ARTIFACT}` was superseded by the receipt for repair attempt `{by_attempt_id}` (the workflow keeps one receipt), so status can no longer read this attempt's outcome"
        ),
        AgentStatusAttemptReceipt::Unreadable => format!(
            "the receipt at `{WORKFLOW_AGENT_RECEIPT_ARTIFACT}` exists but could not be parsed as JSON, so status cannot tell whether it was issued for this attempt's after verdict"
        ),
        AgentStatusAttemptReceipt::Unavailable { reason, .. } => {
            format!(
                "{reason}; status does not reconstruct the outcome from another attempt's compatibility receipt"
            )
        }
        // #9103: a gap-bound attempt finished without retained terminal
        // evidence (the C2b build issued no receipt) reports its closure only
        // in the after-phase verify document, which status does not retain per
        // attempt, so it stays unconfirmed here.
        AgentStatusAttemptReceipt::NotIssued if attempt.gap_base.is_some() => format!(
            "this gap-bound attempt finished without a retained receipt (retention did not complete, or an earlier build issued none); its closure is the `bound_gap` of that run's verify document (`{WORKFLOW_AGENT_VERIFY_ARTIFACT}`), which status does not retain per attempt"
        ),
        _ => format!(
            "no receipt at `{WORKFLOW_AGENT_RECEIPT_ARTIFACT}` was issued for its after verdict"
        ),
    }
}

/// The warning that replaces a refused repair-start command (#8766).
fn repair_start_withheld_warning(
    root_display: &str,
    seam_id: &str,
    refusal: &RepairStartRefusal,
    artifact: &str,
) -> AgentStatusWarning {
    AgentStatusWarning {
        kind: "repair_start_withheld".to_string(),
        artifact: artifact.to_string(),
        message: repair_start_withheld_note(root_display, seam_id, refusal),
    }
}

/// The documented start of the repair transaction. It creates every artifact
/// it needs, so it never depends on a workflow directory already existing.
///
/// `gap_base` is the recorded diff base of a gap-bound attempt (#9103): its
/// start names `--gap-id`/`--base` instead of `--seam-id`.
fn new_repair_attempt_command(
    root_display: &str,
    seam_id: &str,
    gap_base: Option<&str>,
    store_flag: &str,
) -> String {
    crate::app::gap_bound_repair::repair_start_command(root_display, store_flag, seam_id, gap_base)
}

/// The recorded diff base of a gap-bound attempt, `None` for a seam-bound one.
fn gap_base_of(manifest: &RepairAttemptManifest) -> Option<&str> {
    manifest
        .gap_binding
        .as_ref()
        .map(|binding| binding.base.as_str())
}

struct StoreFollowUp<'a> {
    locator: &'a str,
    flag: &'a str,
}

/// Project the inventory-level decision through the canonical selector
/// (#6986, inventory slice). `resumable` are the attempts awaiting an edit at
/// the current HEAD; `open_seams` are the seams whose attempts all ended
/// without a receipt. The inventory owns the lifecycle reading; the selector
/// owns whether the state needs a choice (`choose_attempt`/`choose_item`) or
/// binds one attempt. Per-surface warning and command prose stays here.
fn canonical_next_action_for_inventory(
    root_display: &str,
    store: &StoreFollowUp<'_>,
    resumable: &[&AgentStatusRepairAttempt],
    open_seams: &[&str],
    gate: &RepairStartGate,
) -> Result<CanonicalNextActionV1, String> {
    let attempts = resumable
        .iter()
        .map(|attempt| NextActionAttemptView {
            id: attempt.attempt_id.clone(),
            terminal: false,
            awaits_edit: true,
            restart_recommended: false,
            // Not recommended, so no before-phase start is handed over.
            restart_route: String::new(),
            receipt_ref: Some(attempt.manifest.clone()),
        })
        .collect::<Vec<_>>();
    let item_id = match resumable {
        [attempt] => attempt.seam_id.clone(),
        _ => String::new(),
    };
    let item_candidates: Vec<String> = open_seams.iter().map(|seam| (*seam).to_string()).collect();
    let item_candidate_labels: Vec<String> = open_seams
        .iter()
        .map(|seam| gate.select_item_label_for_seam(seam).unwrap_or_default())
        .collect();
    select_canonical_next_action(&NextActionInput {
        producer: NextActionProducer::RepairAttemptStatus,
        root: root_display.to_string(),
        diff_source: NextActionDiffSource::Committed {
            base: None,
            head: resumable
                .first()
                .map(|attempt| attempt.evidence_head.clone()),
        },
        item_id,
        check_item: None,
        card_item: None,
        item_candidates,
        item_candidate_labels,
        attempts,
        currentness: NextActionCurrentness {
            head_expected: None,
            head_observed: None,
            config_expected: None,
            config_observed: None,
        },
        offered_command: None,
        route_admitted: true,
        route_refusal: None,
        missing_input: None,
        platform: current_command_platform(),
        limitation: None,
        limitation_route: None,
        detail_route: store.locator.to_string(),
        transition_from: "inventory".to_string(),
        transition_to: None,
        restart_route: store.locator.to_string(),
        check_case: None,
        check_repair_route: None,
        check_scope_route: None,
        doctor_recovery: None,
        pilot_delegation: None,
        alternatives: Vec::new(),
        limitations: Vec::new(),
    })
}

/// Whether the inventory requires choosing among several attempts or seams.
/// The canonical decision decides; when the projection cannot be built (for
/// example an unbound root) the shared count fallback applies, which is the
/// exact reading this surface used before the selector owned it.
fn inventory_requires_choice(
    decision: &Result<CanonicalNextActionV1, String>,
    choose: NextActionClass,
    candidate_count: usize,
) -> bool {
    match decision {
        Ok(action) => action.action_class() == choose,
        Err(_) => candidate_count > 1,
    }
}

/// Inventory-level command selection across attempts. The multi-attempt and
/// multi-seam ambiguity branches refuse to choose (see the
/// `ambiguous_repair_attempts` / `multiple_open_repair_seams` warnings); that
/// refusal follows the canonical decision (`choose_attempt` / `choose_item`),
/// with the candidate count as the shared fallback. The single-attempt path
/// behind [`selected_attempt_status_reading`] routes through
/// [`canonical_next_action_for_attempt`].
fn select_next_command(
    root_display: &str,
    seam: Option<&AgentStatusSeam>,
    repair_attempts: Option<&Vec<AgentStatusRepairAttempt>>,
    missing_commands: &[AgentStatusCommand],
    warnings: &mut Vec<AgentStatusWarning>,
    store: StoreFollowUp<'_>,
    gate: &RepairStartGate,
) -> Option<AgentStatusCommand> {
    let root = gate.root();
    // An inventory status could not read is not an empty one: choosing a
    // command past it could resume or restart the wrong transaction.
    let attempts = repair_attempts?;

    let resumable = attempts
        .iter()
        .filter(|attempt| attempt.disposition == "resumable")
        .collect::<Vec<_>>();
    let resumable_decision = if resumable.is_empty() {
        Err("no resumable attempt; start one with `ripr agent start`".to_string())
    } else {
        canonical_next_action_for_inventory(root_display, &store, &resumable, &[], gate)
    };
    let choose_attempt = inventory_requires_choice(
        &resumable_decision,
        NextActionClass::ChooseAttempt,
        resumable.len(),
    );
    match (choose_attempt, resumable.as_slice()) {
        (false, [attempt]) => {
            let reason = match &attempt.last_after_refusal {
                // The same command is still the only way forward for this
                // attempt, but status must not present it as if it had never
                // run: it names the refusal the attempt recorded.
                Some(refusal) => {
                    refused_after_phase_reason(&attempt.attempt_id, &attempt.seam_id, refusal)
                }
                None => format!(
                    "repair `{}` for gap `{}` is waiting for your test; once the test is in place, run the next command the repair printed",
                    attempt.attempt_id, attempt.seam_id
                ),
            };
            let reason = with_focused_result_requirement(reason, attempt.command.as_deref());
            return Some(AgentStatusCommand {
                step: "repair_attempt_after".to_string(),
                artifact: attempt.manifest.clone(),
                reason,
                command: attempt.command.clone().unwrap_or_default(),
            });
        }
        (_, []) => {}
        (_, several) => {
            warnings.push(AgentStatusWarning {
                kind: "ambiguous_repair_attempts".to_string(),
                artifact: store.locator.to_string(),
                message: format!(
                    "{} repair attempts are awaiting an edit at the current HEAD; status does not choose between them. Run the after phase of the attempt you edited: {}",
                    several.len(),
                    attempt_command_list(several)
                ),
            });
            return None;
        }
    }

    let head_unknown = attempts
        .iter()
        .filter(|attempt| attempt.disposition == "head_unknown")
        .collect::<Vec<_>>();
    if !head_unknown.is_empty() {
        warnings.push(AgentStatusWarning {
            kind: "repair_attempt_head_unknown".to_string(),
            artifact: store.locator.to_string(),
            message: format!(
                "the current Git HEAD could not be read or related to the head its attempt was prepared at, so status cannot tell whether {} repair(s) in progress are still current",
                head_unknown.len()
            ),
        });
        return None;
    }

    // A seam is open when none of its attempts finished and at least one ended,
    // went stale, or finished with a receipt that leaves the gap open.
    // Grouping by seam rather than picking "the latest" attempt keeps status
    // from reading creation order into the inventory. A finished attempt whose
    // receipt status cannot read as closed or open is not restarted: the
    // warnings say why instead.
    let finished_seams = attempts
        .iter()
        .filter(|attempt| matches!(attempt.disposition, "finished" | "unconfirmed"))
        .map(|attempt| attempt.seam_id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let mut open = std::collections::BTreeMap::<&str, Vec<&AgentStatusRepairAttempt>>::new();
    for attempt in attempts {
        if (attempt.command.is_some() || attempt.start_withheld)
            && !finished_seams.contains(attempt.seam_id.as_str())
        {
            open.entry(attempt.seam_id.as_str())
                .or_default()
                .push(attempt);
        }
    }
    let open_seam_ids = open.keys().copied().collect::<Vec<_>>();
    let open_decision = if open_seam_ids.is_empty() {
        Err("no open gap in the attempt inventory; start one with `ripr agent start`".to_string())
    } else {
        canonical_next_action_for_inventory(root_display, &store, &[], &open_seam_ids, gate)
    };
    let choose_seam = inventory_requires_choice(
        &open_decision,
        NextActionClass::ChooseItem,
        open_seam_ids.len(),
    );
    let mut open_seams = open.into_iter();
    match (open_seams.next(), open_seams.next()) {
        (Some((seam_id, ended)), None) if !choose_seam => {
            // #8766: never print a start the same build refuses.
            // Only the restart is withheld: a diverged-head attempt keeps its
            // reset-and-rerun-after recovery route.
            if let Some(refusal) = gate.check(seam_id) {
                warnings.push(repair_start_withheld_warning(
                    root_display,
                    seam_id,
                    &refusal,
                    store.locator,
                ));
                return ended.iter().find_map(|attempt| {
                    attempt.diverged_recovery.as_ref().map(|recovery| {
                        diverged_recovery_command(
                            root_display,
                            store.flag,
                            &attempt.attempt_id,
                            &attempt.manifest,
                            recovery,
                        )
                    })
                });
            }
            return Some(open_seam_restart_command(
                root_display,
                seam_id,
                &ended,
                &store,
            ));
        }
        (Some(first), second) => {
            let mut all_seams = vec![first];
            all_seams.extend(second);
            all_seams.extend(open_seams);
            // #8766: a seam the repair gate refuses is named by its own
            // warning instead of listed with a start command.
            let mut seams = Vec::new();
            let open_total = all_seams.len();
            for (seam_id, ended) in all_seams {
                match gate.check(seam_id) {
                    Some(refusal) => warnings.push(repair_start_withheld_warning(
                        root_display,
                        seam_id,
                        &refusal,
                        store.locator,
                    )),
                    None => seams.push((seam_id, ended)),
                }
            }
            // With the refused seams named by their own warnings, exactly one
            // startable seam is no longer a choice: select it like the
            // single-open-seam case.
            if let [(seam_id, ended)] = seams.as_slice() {
                return Some(open_seam_restart_command(
                    root_display,
                    seam_id,
                    ended,
                    &store,
                ));
            }
            if seams.is_empty() {
                return None;
            }
            warnings.push(AgentStatusWarning {
                kind: "multiple_open_repair_seams".to_string(),
                artifact: store.locator.to_string(),
                message: format!(
                    "repair attempts for {open_total} gaps ended without a receipt; status does not choose between them. Start a new attempt for the gap you mean ({} of them can be started): {}",
                    seams.len(),
                    seams
                        .iter()
                        .map(|(seam_id, ended)| format!("`{}`", new_repair_attempt_command(root_display, seam_id, ended.first().and_then(|attempt| attempt.gap_base.as_deref()), store.flag)))
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            });
            return None;
        }
        (None, _) => {}
    }

    legacy_next_command(
        root,
        root_display,
        seam,
        missing_commands,
        warnings,
        store,
        gate,
    )
}

/// Where `ripr pilot` writes its summary by default, relative to the root.
const PILOT_SUMMARY_ARTIFACT: &str = "target/ripr/pilot/pilot-summary.json";
const PILOT_REPO_EXPOSURE_ARTIFACT: &str = "target/ripr/pilot/repo-exposure.json";

/// The seam-selection route status offers before any seam is known. `ripr
/// pilot` resolves a relative `--out` against the working directory, not
/// `--root`, so the command names the pilot directory under the selected root
/// explicitly; pasted from any directory it writes the summary status reads
/// next (#4000).
///
/// The root is bound here, once (#4287): a caller may pass the raw `--root`
/// or an already bound one. Binding is idempotent for an absolute root, so
/// `--root` and `--out` always name the same bound directory and the pilot
/// directory is never anchored twice.
pub(crate) fn pilot_select_command(root: &str) -> String {
    let root = bound_root(root);
    format!(
        "ripr pilot --root {} --out {}",
        shell_arg(&root),
        shell_arg(&anchored_redirect_target(&root, "target/ripr/pilot"))
    )
}

/// The repair start `ripr pilot` recorded for its top seam (#3906), carried
/// verbatim. Pilot fills `next.repair_command` only past the repair-packet
/// flip, so status repeats that decision instead of re-deriving it. A missing,
/// unreadable, `null`, or non-repair value leaves status on `select_seam`.
/// A start pilot withheld over its dirty premise (#16409) is never read here:
/// pilot's own gate refused it, so status does not offer it as runnable
/// ([`pilot_withheld_repair_start`] names why instead).
fn pilot_repair_command(root: &Path) -> Option<PilotRepairStart> {
    let text = std::fs::read_to_string(root.join(PILOT_SUMMARY_ARTIFACT)).ok()?;
    let summary = serde_json::from_str::<Value>(&text).ok()?;
    let command = summary
        .pointer("/next/repair_command")
        .and_then(Value::as_str)
        .filter(|command| command.starts_with("ripr agent repair "))
        .map(str::to_string)?;
    // Pilot records `next.repair_command` for its first ranked seam, so that
    // seam's producer-owned id (not the command text) is the gate's subject.
    let seam_id = summary
        .pointer("/top_actionable_seams/0/seam_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    Some(PilotRepairStart { command, seam_id })
}

/// The warning for a repair start the last `ripr pilot` run withheld over its
/// dirty premise (#16409): `next.repair_command` is `null` and
/// `next.repair_start_premise.state` withholds the start. Status repeats
/// pilot's decision and never the withheld start. For `commit_required` it
/// names the commit prerequisite pilot printed, then a pilot rerun, which
/// records the start once the premise is clean. The files may have changed
/// since pilot ran, so status rechecks them with one read per file
/// (`edit_cage::safe_paths_differing_from_head`): the commit is echoed only
/// while the path-commit law pilot ran finds no hazard, and only over the
/// listed files that still differ from HEAD. A hazard, a check that cannot
/// run, or every file committed or reverted since names a pilot rerun and no
/// commit; a later unstaged edit keeps the commit. Both forms name the pilot
/// rerun for the selected root ([`pilot_select_command`]). The
/// echoed commit is rebuilt from the current root and exactly those files, with pilot's own builder
/// ([`crate::app::commit_prerequisite_command`]), never copied from the
/// artifact, so the command and the check cannot name different files or
/// roots. `None` for any other summary, including
/// `no_known_block` and `not_observed`, whose start stays in
/// `next.repair_command`.
fn pilot_withheld_repair_start(root: &Path, root_display: &str) -> Option<AgentStatusWarning> {
    let text = std::fs::read_to_string(root.join(PILOT_SUMMARY_ARTIFACT)).ok()?;
    let summary = serde_json::from_str::<Value>(&text).ok()?;
    if !summary
        .pointer("/next/repair_command")
        .is_some_and(Value::is_null)
    {
        return None;
    }
    let premise = summary.pointer("/next/repair_start_premise")?;
    let text_field = |name: &str| premise.get(name).and_then(Value::as_str);
    let state = text_field("state")?;
    let message = match state {
        "commit_required" => {
            let files = premise
                .get("files")
                .and_then(Value::as_array)
                .and_then(|files| {
                    files
                        .iter()
                        .map(|file| file.as_str().map(str::to_string))
                        .collect::<Option<Vec<_>>>()
                })
                .filter(|files| {
                    // Pilot prints a commit only for files inside the exact
                    // root, each on one line.
                    !files.is_empty()
                        && files.iter().all(|file| {
                            !file.is_empty()
                                && file != ".."
                                && !file.starts_with("../")
                                && !Path::new(file).is_absolute()
                                && !file.contains(['\n', '\r'])
                        })
                });
            let commit = files.as_ref().and_then(|files| {
                let root = std::fs::canonicalize(root).ok()?;
                // One read per file answers both questions: no hazard, and
                // something left to record. Files already committed or
                // reverted (equal to HEAD) are left out; none left, or any
                // hazard, means a rerun.
                let pending = crate::edit_cage::safe_paths_differing_from_head(&root, files)?;
                crate::app::commit_prerequisite_command(
                    &bound_root(&crate::agent::loop_commands::root_path_display(&root)),
                    &pending,
                )
            });
            match commit {
                Some(commit) => format!(
                    "the last `ripr pilot` run withheld its repair start until your uncommitted changes are committed: run `{commit}`, then rerun `{}` to record the start",
                    pilot_select_command(root_display)
                ),
                _ => format!(
                    "the last `ripr pilot` run withheld its repair start until your uncommitted changes were committed, but the commit it printed no longer applies to those files as they are (a recheck found a file a path commit would not record as you have it, could not read them, or found every file committed or reverted since): rerun `{}` before committing anything",
                    pilot_select_command(root_display)
                ),
            }
        }
        "path_commit_unsafe" | "start_withheld" | "premise_unknown" => {
            let advisory = text_field("advisory")?;
            format!("the last `ripr pilot` run withheld its repair start: {advisory}")
        }
        _ => return None,
    };
    Some(AgentStatusWarning {
        kind: "pilot_repair_start_premise_withheld".to_string(),
        artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
        message,
    })
}

/// The repair start `ripr pilot` recorded and the seam it was recorded for.
struct PilotRepairStart {
    command: String,
    /// `None` when the summary names no top seam id; the gate then cannot
    /// verify the start and withholds it.
    seam_id: Option<String>,
}

/// Whether a complete `ripr pilot` run ranked a top seam and recorded no
/// repair start for it (`next.repair_command` is an explicit `null`). Sending the
/// user back to pilot then only ranks the same seam again (#4216 row 3).
/// A missing, unreadable, timed-out, or non-null summary is not this fact.
fn pilot_found_no_repair_target(root: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(root.join(PILOT_SUMMARY_ARTIFACT)) else {
        return false;
    };
    let Ok(summary) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    summary.pointer("/status").and_then(Value::as_str) == Some("complete")
        && summary
            .pointer("/top_actionable_seams")
            .and_then(Value::as_array)
            .is_some_and(|seams| !seams.is_empty())
        && summary
            .pointer("/next/repair_command")
            .is_some_and(Value::is_null)
}

/// Pilot's recorded corrected-root recovery when its selected scope was
/// incomplete. `Some(None)` means the summary is honestly incomplete but has
/// no currently verified ancestor-root fact; status must still not loop the
/// same narrow pilot command. Mutable command text is never replayed: the
/// root must still be an absolute Cargo ancestor within this Git work tree,
/// then the shared quoting owner reconstructs the command.
fn pilot_incomplete_scope_recovery(root: &Path) -> Option<Option<String>> {
    let text = std::fs::read_to_string(root.join(PILOT_SUMMARY_ARTIFACT)).ok()?;
    let summary = serde_json::from_str::<Value>(&text).ok()?;
    if summary.pointer("/analysis_status").and_then(Value::as_str) != Some("incomplete") {
        return None;
    }
    let recovery = || {
        if summary
            .pointer("/analysis_scope/limited_scope")
            .and_then(Value::as_str)
            != Some("current_change_package_attribution")
        {
            return None;
        }
        let limitations = summary
            .pointer("/analysis_scope/limitations")
            .and_then(Value::as_array)?;
        let selected = std::fs::canonicalize(root).ok()?;
        let repository = crate::git::discovered_work_tree_toplevel(
            &selected,
            std::time::Duration::from_secs(5),
        )?;
        limitations.iter().find_map(|limitation| {
            let recorded = Path::new(limitation.get("recovery_root")?.as_str()?);
            if !recorded.is_absolute() {
                return None;
            }
            let corrected = std::fs::canonicalize(recorded).ok()?;
            corrected.to_str()?;
            if corrected == selected
                || !selected.starts_with(&corrected)
                || !corrected.starts_with(&repository)
                || !corrected.join("Cargo.toml").is_file()
            {
                return None;
            }
            Some(pilot_select_command(
                &crate::agent::loop_commands::root_path_display(&corrected),
            ))
        })
    };
    Some(recovery())
}

/// The Python preview repair card a complete `ripr pilot` run recorded when
/// it ranked no seam and recorded no repair start (`python_first_use.status`
/// is `ready`). `ripr agent repair` targets ranked seams only, so sending the
/// user back to pilot only records the same card again (onboarding Python
/// walk, #4227). Returns the card's missing discriminator and verify command
/// when the summary carries them.
struct PilotPythonCard {
    missing_discriminator: Option<String>,
    verify_command: Option<String>,
}

fn pilot_python_repair_card_ready(root: &Path) -> Option<PilotPythonCard> {
    let text = std::fs::read_to_string(root.join(PILOT_SUMMARY_ARTIFACT)).ok()?;
    let summary = serde_json::from_str::<Value>(&text).ok()?;
    let complete = summary.pointer("/status").and_then(Value::as_str) == Some("complete");
    let no_seams = summary
        .pointer("/top_actionable_seams")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    let no_repair_start = summary
        .pointer("/next/repair_command")
        .is_some_and(Value::is_null);
    let first_use = summary.pointer("/python_first_use")?;
    let ready = first_use.get("status").and_then(Value::as_str) == Some("ready")
        && first_use
            .get("repair_cards_total")
            .and_then(Value::as_u64)
            .is_some_and(|total| total > 0);
    if !(complete && no_seams && no_repair_start && ready) {
        return None;
    }
    let card = first_use.get("top_repair_card");
    let text_at = |pointer: &str| {
        card.and_then(|card| card.pointer(pointer))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
    };
    // #15302: a nested project's command is relative to its `verify_cwd`.
    let verify_cwd = text_at("/verify_cwd");
    Some(PilotPythonCard {
        missing_discriminator: text_at("/missing_discriminator"),
        verify_command: text_at("/verify_command").map(|command| {
            crate::output::python_repair_card::rooted_verify_display(
                verify_cwd.as_deref(),
                &command,
            )
        }),
    })
}

fn pilot_python_repair_card_message(
    card: &PilotPythonCard,
    root_display: &str,
    gap_start: Option<&PilotGapStart>,
) -> String {
    let mut message = "the last complete `ripr pilot` run ranked no gap but produced a Python preview repair card".to_string();
    if let Some(discriminator) = &card.missing_discriminator {
        message.push_str(&format!(" for the missing check `{discriminator}`"));
    }
    // `ripr check` admits a gap-bound start for its selected Python finding
    // (#10373), so the warning must not say `agent repair` cannot run.
    if let Some(start) = gap_start {
        let start = start.rendered();
        message.push_str(&format!(
            "; `ripr check --root {root}` prints the gap-bound start {start} for its selected finding, which runs the delegated before/after loop for that gap. Run that start, or follow the card from `ripr first-pr --root {root}` by hand",
            root = shell_arg(root_display)
        ));
        if let Some(verify) = &card.verify_command {
            message.push_str(&format!(" (`{verify}`)"));
        }
        message.push_str(&format!(
            ". If the workspace changed since that run, rerun `{}`",
            pilot_select_command(root_display)
        ));
        return message;
    }
    message.push_str(&format!(
        "; status could not confirm a gap-bound start, and running pilot again unchanged records the same card. Run `ripr check --root {root}` for the current route and any reason it is unavailable; the card from `ripr first-pr --root {root}` names the test and its verify command",
        root = shell_arg(root_display)
    ));
    if let Some(verify) = &card.verify_command {
        message.push_str(&format!(" (`{verify}`)"));
    }
    message.push_str(&format!(
        ", then rerun `ripr check --root {}` to see whether static evidence now finds the check",
        shell_arg(root_display)
    ));
    message.push_str(&format!(
        ". If the workspace changed since that run, rerun `{}`",
        pilot_select_command(root_display)
    ));
    message
}

/// Rust files a complete `ripr pilot` run excluded because Rust is not in
/// the effective `[languages] enabled` set (#5205). The packet carries no
/// seams and no routed state, so without a dedicated check status would
/// fall through to `select_seam` and loop pilot forever.
struct PilotRustExclusion {
    file_count: u64,
}

fn pilot_rust_excluded_from_scope(root: &Path) -> Option<PilotRustExclusion> {
    let text = std::fs::read_to_string(root.join(PILOT_SUMMARY_ARTIFACT)).ok()?;
    let summary = serde_json::from_str::<Value>(&text).ok()?;
    let complete = summary.pointer("/status").and_then(Value::as_str) == Some("complete");
    let no_seams = summary
        .pointer("/top_actionable_seams")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    let no_repair_start = summary
        .pointer("/next/repair_command")
        .is_some_and(Value::is_null);
    let file_count = summary
        .pointer("/language_routes/rust_excluded_from_scope/file_count")
        .and_then(Value::as_u64)?;
    if !(complete && no_seams && no_repair_start) {
        return None;
    }
    Some(PilotRustExclusion { file_count })
}

fn pilot_rust_excluded_message(excluded: &PilotRustExclusion) -> String {
    let files = if excluded.file_count == 1 {
        "1 file".to_string()
    } else {
        format!("{} files", excluded.file_count)
    };
    // The shared guidance already names the config edit and the rerun, so
    // no trailing pilot command: rerunning unchanged is exactly the loop.
    format!(
        "the last complete `ripr pilot` run ranked no Rust gap because Rust is not enabled in `ripr.toml [languages]` ({files} not analyzed), and running pilot again unchanged ranks nothing again: {}",
        crate::output::pilot::RUST_EXCLUDED_GUIDANCE,
    )
}

/// Seams a complete `ripr pilot` run withheld as static limitations when it
/// ranked none and recorded no repair start (#5497). Running pilot again
/// unchanged withholds them again, so status must not send the user back.
/// A missing, unreadable, timed-out, seam-ranking or zero-withheld summary
/// is not this fact.
fn pilot_withheld_every_seam(root: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(root.join(PILOT_SUMMARY_ARTIFACT)).ok()?;
    let summary = serde_json::from_str::<Value>(&text).ok()?;
    let complete = summary.pointer("/status").and_then(Value::as_str) == Some("complete");
    let no_seams = summary
        .pointer("/top_actionable_seams")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    let no_repair_start = summary
        .pointer("/next/repair_command")
        .is_some_and(Value::is_null);
    let withheld = summary
        .pointer("/withheld_static_limitations_total")
        .and_then(Value::as_u64)
        .filter(|withheld| *withheld > 0)?;
    (complete && no_seams && no_repair_start).then_some(withheld)
}

/// Rust files a complete `ripr pilot` run declined with a parse limit when it
/// ranked no seam, withheld none and recorded no repair start (#9371). A
/// rerun declines the same files again, so status must name them instead.
struct PilotDeclinedOnly {
    file_count: u64,
    files: Vec<String>,
    /// A seam limit also cut the run, so seams past the cut were never
    /// classified and splitting the files alone leaves the scan incomplete.
    seam_limit_applied: bool,
    /// The evidence pass failed (#13340), read from the summary's
    /// `inventory_evidence_limitations` or the repo exposure report: the
    /// run's counts are not a settled result, whatever the declined files say.
    evidence_failed: bool,
}

/// Paths a complete `ripr pilot` run skipped because they were unreadable
/// (#13624), read from the summary's `inventory_evidence_limitations`. Pilot
/// ranks and offers nothing then, so a rerun changes nothing until read
/// access is restored. Not a failed evidence pass and not transient.
fn pilot_unreadable_paths(root: &Path) -> Option<(usize, Vec<String>)> {
    let text = std::fs::read_to_string(root.join(PILOT_SUMMARY_ARTIFACT)).ok()?;
    let summary = serde_json::from_str::<Value>(&text).ok()?;
    let complete = summary.pointer("/status").and_then(Value::as_str) == Some("complete");
    let no_seams = summary
        .pointer("/top_actionable_seams")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    let no_repair_start = summary
        .pointer("/next/repair_command")
        .is_some_and(Value::is_null);
    if !(complete && no_seams && no_repair_start) {
        return None;
    }
    let entries = summary
        .pointer("/inventory_evidence_limitations")
        .and_then(Value::as_array)?
        .iter()
        .filter(|entry| {
            entry.pointer("/category").and_then(Value::as_str)
                == Some(
                    crate::analysis_outcome::AnalysisLimitationKind::LanguageScopeUnsupported
                        .as_str(),
                )
        })
        .collect::<Vec<_>>();
    // A refused name (for example `C:locked.rs`) degrades to a pathless entry;
    // it still counts, and is described without a name.
    let paths = entries
        .iter()
        .filter_map(|entry| entry.pointer("/path").and_then(Value::as_str))
        .map(|path| crate::terminal_text::terminal_safe(path.to_string()))
        .collect::<Vec<_>>();
    (!entries.is_empty()).then_some((entries.len(), paths))
}

fn pilot_unreadable_paths_message(total: usize, paths: &[String]) -> String {
    let unnamed = total.saturating_sub(paths.len());
    let mut parts = paths.iter().take(3).cloned().collect::<Vec<_>>();
    if paths.len() > 3 {
        parts.push(format!("{} more", paths.len() - 3));
    }
    if unnamed > 0 {
        parts.push(format!("{unnamed} path(s) whose name could not be shown"));
    }
    let listed = parts.join(", ");
    format!(
        "the last complete `ripr pilot` run ranked no gap because it could not read {listed}: a gap may only be a test hidden in an unreadable path, so none is ranked or offered. This is an unreadable path, not a failed evidence pass: restore read access, then rerun `ripr pilot`. `target/ripr/pilot/pilot-summary.json` lists them under `inventory_evidence_limitations`"
    )
}

fn pilot_declined_only(root: &Path) -> Option<PilotDeclinedOnly> {
    let text = std::fs::read_to_string(root.join(PILOT_SUMMARY_ARTIFACT)).ok()?;
    let summary = serde_json::from_str::<Value>(&text).ok()?;
    let complete = summary.pointer("/status").and_then(Value::as_str) == Some("complete");
    let no_seams = summary
        .pointer("/top_actionable_seams")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    let no_repair_start = summary
        .pointer("/next/repair_command")
        .is_some_and(Value::is_null);
    if !(complete && no_seams && no_repair_start) {
        return None;
    }
    let file_count = summary
        .pointer("/declined_rust_files/file_count")
        .and_then(Value::as_u64)
        .filter(|count| *count > 0)?;
    let files = summary
        .pointer("/declined_rust_files/files")
        .and_then(Value::as_array)
        .map(|files| {
            files
                .iter()
                .filter_map(|file| file.pointer("/path").and_then(Value::as_str))
                .map(|path| crate::terminal_text::terminal_safe(path.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let seam_limit_applied = summary
        .pointer("/seam_limit")
        .is_some_and(|limit| !limit.is_null());
    let evidence_failed = summary
        .pointer("/inventory_evidence_limitations")
        .and_then(Value::as_array)
        .is_some_and(|entries| !entries.is_empty())
        || pilot_repo_exposure_limits(root).is_some_and(|limits| limits.evidence_failed);
    Some(PilotDeclinedOnly {
        file_count,
        files,
        seam_limit_applied,
        evidence_failed,
    })
}

fn pilot_declined_only_message(declined: &PilotDeclinedOnly, root_display: &str) -> String {
    let named = declined
        .files
        .iter()
        .map(|path| format!("`{path}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let more = declined
        .file_count
        .saturating_sub(declined.files.len() as u64);
    let files = match (declined.file_count, named.is_empty()) {
        (1, false) => format!("1 Rust file ({named})"),
        (count, false) if more > 0 => format!("{count} Rust files ({named} and {more} more)"),
        (count, false) => format!("{count} Rust files ({named})"),
        (1, true) => "1 Rust file".to_string(),
        (count, true) => format!("{count} Rust files"),
    };
    // The rerun follows the repair: rerunning unchanged declines them again.
    let seam_limit = if declined.seam_limit_applied {
        " A gap limit also cut the gaps it analyzed, so raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT before the rerun."
    } else {
        ""
    };
    // The failure may be transient, unlike the parse limit: it is its own
    // step, never folded into the declined-files repair.
    let evidence = if declined.evidence_failed {
        " The evidence pass also failed (`producer_failure`, `run_status: limited_seam_evidence` in `target/ripr/pilot/repo-exposure.json`), so the zero-gap result is a failed pass, not a settled result and not a verdict on the spots; it may be transient, so read the limitation's `repair_route` in that file."
    } else {
        ""
    };
    format!(
        "the last complete `ripr pilot` run ranked no gap because a parse limit declined {files}, so their gaps are not fully analyzed and running pilot again unchanged declines them again. Split the file(s) below the Rust parse budget (or save them as UTF-8), then rerun `{}`.{seam_limit}{evidence} `target/ripr/pilot/pilot-summary.json` lists them as `declined_rust_files`",
        pilot_select_command(root_display)
    )
}

/// What the pilot run's repo exposure report says limited the walk, read from
/// `limitations[]` categories as well as `run_status`, because the failed
/// seam-evidence status (#13340) outranks a seam cap or declined files in
/// `run_status` while their entries still appear.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PilotRepoExposureLimits {
    /// A seam limit cut the classified seams, so seams past the cut were
    /// never classified.
    seam_limit_applied: bool,
    /// A parse limit declined Rust files (#9308). Their seams were never
    /// analyzed, and raising a seam limit cannot restore them.
    declined_files: bool,
    /// The seam-evidence pass failed (#13340): every seam carries the opaque
    /// stand-in, so the withheld count is a failed pass, not a result.
    evidence_failed: bool,
}

/// `None` when the report is missing, unreadable or has no `run_status`:
/// status cannot tell what limited the run.
fn pilot_repo_exposure_limits(root: &Path) -> Option<PilotRepoExposureLimits> {
    let text = std::fs::read_to_string(root.join(PILOT_REPO_EXPOSURE_ARTIFACT)).ok()?;
    let report = serde_json::from_str::<Value>(&text).ok()?;
    let run_status = report.pointer("/run_status").and_then(Value::as_str)?;
    let entries = report.pointer("/limitations").and_then(Value::as_array);
    let has_category = |category: &str, pass_wide: bool| {
        entries.is_some_and(|entries| {
            entries.iter().any(|entry| {
                entry.get("category").and_then(Value::as_str) == Some(category)
                    && (!pass_wide
                        || entry.get("scope").and_then(Value::as_str) == Some("pass_wide"))
            })
        })
    };
    Some(PilotRepoExposureLimits {
        seam_limit_applied: run_status == "seam_limit_applied"
            || !crate::output::repo_exposure::seam_limit_cut_controls_from_parts(
                Some(run_status),
                entries,
            )
            .is_empty(),
        declined_files: run_status == "limited_declined_files"
            || has_category(
                crate::output::repo_exposure::GeneratedRustSkip::DECLINED_CATEGORY,
                false,
            ),
        evidence_failed: run_status == crate::output::repo_exposure::EVIDENCE_FAILED_RUN_STATUS
            || has_category(
                crate::analysis_outcome::AnalysisLimitationKind::ProducerFailure.as_str(),
                true,
            ),
    })
}

fn pilot_withheld_message(withheld: u64, limits: Option<PilotRepoExposureLimits>) -> String {
    let items = if withheld == 1 {
        "1 item".to_string()
    } else {
        format!("{withheld} items")
    };
    let inspect = "Inspect them in `target/ripr/pilot/repo-exposure.md`, where each one names the stage ripr could not resolve";
    let Some(limits) = limits else {
        // Fail closed: without the report, status cannot rule out a cut.
        return format!(
            "the last complete `ripr pilot` run ranked no gap: it withheld {items} whose static evidence is unknown or opaque, so they are static limitations, not gaps. `target/ripr/pilot/repo-exposure.json` is missing or unreadable, so status cannot tell whether an analysis limit cut the run; rerun pilot, and if it reports an analysis limit, raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT. {inspect}"
        );
    };
    if limits.evidence_failed {
        // The opacity is a failed evidence pass, usually transient, so
        // neither "withheld again" nor "no repair applies" is established,
        // and the other limits that fired still stand.
        let seam_limit = if limits.seam_limit_applied {
            " A limit on how many spots ripr analyzes also cut the run, so after the rerun raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT if it reports a cut."
        } else {
            ""
        };
        let declined = if limits.declined_files {
            " It also declined Rust files with a parse limit (named in `target/ripr/pilot/pilot-summary.json` as `declined_rust_files`): split those files below the Rust parse budget."
        } else {
            ""
        };
        return format!(
            "the last complete `ripr pilot` run ranked no gap: it withheld {items} whose static evidence is unknown or opaque, so they are static limitations, not gaps. The evidence pass failed (`producer_failure`, `run_status: limited_seam_evidence` in `target/ripr/pilot/repo-exposure.json`), so that opacity is a failed pass, not a settled result and not a verdict on the spots, and no repair applies yet. The failure may be transient: rerun `ripr pilot` after the producer recovers, and read the limitation's `repair_route` in `target/ripr/pilot/repo-exposure.json`.{seam_limit}{declined}"
        );
    }
    if limits.seam_limit_applied {
        // A gap may sit past the cut, so "no repair applies" would claim an
        // absence the run did not establish; raising the limit is the step.
        return format!(
            "the last complete `ripr pilot` run ranked no gap: it withheld at least {items} whose static evidence is unknown or opaque, so they are static limitations, not gaps. A limit on how many spots ripr analyzes cut the run short, so repairable gaps may sit past the cut: raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT, then rerun pilot. {inspect}"
        );
    }
    if limits.declined_files {
        // Seams in the declined files were never analyzed, so "no repair
        // applies" would claim an absence the run did not establish.
        return format!(
            "the last complete `ripr pilot` run ranked no gap: it withheld {items} whose static evidence is unknown or opaque, so they are static limitations, not gaps. It also declined Rust files with a parse limit (named in `target/ripr/pilot/pilot-summary.json` as `declined_rust_files`), so spots in them were never analyzed: split those files below the Rust parse budget, then rerun pilot. {inspect}"
        );
    }
    format!(
        "the last complete `ripr pilot` run ranked no gap: it withheld {items} whose static evidence is unknown or opaque, so they are static limitations, not gaps, and running pilot again unchanged withholds them again. {inspect}; no repair attempt applies until a gap ranks"
    )
}

/// Python first-use statuses that record "pilot produced no repair card"
/// (`output::pilot::types::PilotPythonFirstUseStatus`). `analysis_unavailable`
/// is a failed analysis, not that fact, and `ready` has repair cards.
const PILOT_NO_REPAIR_CARD_PYTHON_STATUSES: &[&str] = &["no_python_findings", "no_repair_cards"];

/// The diff-first routes a complete `ripr pilot` run recorded when it ranked
/// no seam, produced no repair card, and recorded no repair start.
struct PilotCheckRoutes {
    /// Languages whose route is enabled in `[languages]`, with their
    /// distinct recorded check commands.
    enabled_languages: Vec<String>,
    commands: Vec<String>,
    /// Routed languages the effective config does not enable, as the
    /// `[languages] enabled` entry that turns each on.
    disabled_config_languages: Vec<String>,
}

/// Reads the retained pilot summary (#4216, Python and TypeScript
/// re-walks): `status: complete`, empty `top_actionable_seams`, an explicit
/// null `next.repair_command`, `language_routes.state: required` (pilot
/// itself sends the code to `ripr check`), and no repair card
/// (`python_first_use` absent, null, or
/// a no-repair-card status). Sending the user back to pilot then only routes
/// them to `ripr check` again, for any routed language. A missing,
/// unreadable, timed-out, seam-ranking, repair-card-bearing,
/// analysis-unavailable, or command-less summary is not this fact.
fn pilot_routed_changed_code_to_check(root: &Path) -> Option<PilotCheckRoutes> {
    let text = std::fs::read_to_string(root.join(PILOT_SUMMARY_ARTIFACT)).ok()?;
    let summary = serde_json::from_str::<Value>(&text).ok()?;
    let complete = summary.pointer("/status").and_then(Value::as_str) == Some("complete");
    let no_seams = summary
        .pointer("/top_actionable_seams")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    let no_repair_start = summary
        .pointer("/next/repair_command")
        .is_some_and(Value::is_null);
    let routes_required = summary
        .pointer("/language_routes/state")
        .and_then(Value::as_str)
        == Some("required");
    let no_repair_cards = summary
        .pointer("/python_first_use")
        .filter(|first_use| !first_use.is_null())
        .is_none_or(|first_use| {
            first_use
                .get("status")
                .and_then(Value::as_str)
                .is_some_and(|status| PILOT_NO_REPAIR_CARD_PYTHON_STATUSES.contains(&status))
        });
    if !(complete && no_seams && no_repair_start && routes_required && no_repair_cards) {
        return None;
    }
    let mut routes = PilotCheckRoutes {
        enabled_languages: Vec::new(),
        commands: Vec::new(),
        disabled_config_languages: Vec::new(),
    };
    for route in summary
        .pointer("/language_routes/routes")
        .and_then(Value::as_array)?
    {
        let Some(command) = route.get("command").and_then(Value::as_str) else {
            continue;
        };
        let language = route.get("language").and_then(Value::as_str);
        if route.get("enabled").and_then(Value::as_bool) == Some(true) {
            if let Some(language) = language {
                routes.enabled_languages.push(language.to_string());
            }
            if !routes.commands.iter().any(|known| known == command) {
                routes.commands.push(command.to_string());
            }
        } else if let Some(language) = language {
            // JavaScript runs through the TypeScript-family adapter, which
            // the `typescript` entry turns on (pilot `language_routes`).
            let config_language = if language == "javascript" {
                "typescript"
            } else {
                language
            };
            if !routes
                .disabled_config_languages
                .iter()
                .any(|known| known == config_language)
            {
                routes
                    .disabled_config_languages
                    .push(config_language.to_string());
            }
        }
    }
    (!routes.commands.is_empty() || !routes.disabled_config_languages.is_empty()).then_some(routes)
}

/// "the python, typescript code", or "the code" for an empty list.
fn routed_code_phrase(languages: &[String]) -> String {
    if languages.is_empty() {
        "the code".to_string()
    } else {
        format!("the {} code", languages.join(", "))
    }
}

/// The gap-bound `ripr agent repair` start the next routed `ripr check` would
/// print, or `None` (#10001). Status consults the same admission check uses
/// ([`default_check_gap_start`], which ends in the shared agent-packet
/// validator) rather than assuming the route offers no start; only a
/// TypeScript-family or Python route can be admitted (#10373). An unconfirmed
/// route is reported as such instead of claiming there is no
/// start (fail-closed).
///
/// [`default_check_gap_start`]: crate::app::gap_bound_repair::default_check_gap_start
fn pilot_routed_gap_start(
    root: &Path,
    root_display: &str,
    routes: &PilotCheckRoutes,
) -> Option<PilotGapStart> {
    // No enabled route command means the warning never names `ripr check`
    // as a route, so no start claim is made and no analysis is run.
    if routes.commands.is_empty()
        || !routes
            .enabled_languages
            .iter()
            .any(|language| matches!(language.as_str(), "typescript" | "javascript" | "python"))
    {
        return None;
    }
    let route = crate::app::gap_bound_repair::default_check_gap_start(root)?;
    Some(PilotGapStart::from_route(root_display, &route))
}

/// A gap-bound start with the commit step it needs on a dirty tree (#10698).
/// The start refuses to begin while tracked production files differ from
/// HEAD, so the pilot-routing messages name the commit the same way
/// `ripr check` does instead of printing a bare start.
struct PilotGapStart {
    command: String,
    prerequisite: Option<String>,
}

impl PilotGapStart {
    fn from_route(root_display: &str, route: &crate::app::GapRepairRoute) -> Self {
        Self {
            command: crate::app::gap_bound_repair::gap_bound_start_command(
                root_display,
                "",
                &route.gap_id,
                &route.base,
            ),
            prerequisite: route.commit_prerequisite(root_display),
        }
    }

    /// The start in backticks, preceded by its commit step when one is needed.
    fn rendered(&self) -> String {
        match &self.prerequisite {
            Some(commit) => format!(
                "`{}` after first committing your production change with `{commit}` (the start refuses to begin while it is uncommitted)",
                self.command
            ),
            None => format!("`{}`", self.command),
        }
    }
}

fn pilot_routed_to_check_message(
    routes: &PilotCheckRoutes,
    root_display: &str,
    gap_start: Option<&PilotGapStart>,
) -> String {
    let mut message =
        "the last complete `ripr pilot` run ranked no gap and produced no repair card".to_string();
    if !routes.commands.is_empty() {
        let commands = routes
            .commands
            .iter()
            .map(|command| format!("`{command}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let code = routed_code_phrase(&routes.enabled_languages);
        match gap_start {
            // `ripr check` admits a gap-bound start for its selected finding,
            // so the warning must not say it offers none (#10001).
            Some(start) => {
                let start = start.rendered();
                message.push_str(&format!(
                ": it routed {code} to {commands}, which reviews changes diff-first and prints the gap-bound start {start} for its selected finding, and running pilot again unchanged routes there again. Run {commands} and that start, or add or strengthen a test for the changed behavior by hand and rerun {commands} to see whether static evidence now finds a check"
                ))
            }
            None => message.push_str(&format!(
                ": it routed {code} to {commands}, which reviews changes diff-first; status could not confirm a gap-bound start. Running pilot again unchanged routes there again. Run {commands} for the current finding and any reason a start is unavailable"
            )),
        }
    }
    if !routes.disabled_config_languages.is_empty() {
        let entries = routes
            .disabled_config_languages
            .iter()
            .map(|language| format!("\"{language}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let lead = if routes.commands.is_empty() {
            ": "
        } else {
            ". Also, "
        };
        message.push_str(&format!(
            "{lead}{} is not enabled in ripr.toml [languages], so `ripr check` does not analyze it yet: add {entries} to `[languages] enabled` in ripr.toml, then run `ripr check --root {}`",
            routed_code_phrase(&routes.disabled_config_languages),
            shell_arg(root_display)
        ));
    }
    message.push_str(&format!(
        ". If the workspace changed since that run, rerun `{}`",
        pilot_select_command(root_display)
    ));
    message
}

/// The legacy seven-artifact loop, kept for `agent start` and manual users,
/// with three refusals: it never recommends a command that needs a seam status
/// does not know, never a redirect into a directory that does not exist, and
/// never `ripr pilot` again after a complete pilot run found no repair start.
fn legacy_next_command(
    root: &Path,
    root_display: &str,
    seam: Option<&AgentStatusSeam>,
    missing_commands: &[AgentStatusCommand],
    warnings: &mut Vec<AgentStatusWarning>,
    store: StoreFollowUp<'_>,
    gate: &RepairStartGate,
) -> Option<AgentStatusCommand> {
    let first = missing_commands.first()?;
    let Some(seam) = seam else {
        if let Some(PilotRepairStart { command, seam_id }) = pilot_repair_command(root) {
            // #8766: the recorded pilot start was decided when pilot ran; it
            // is repeated only while the repair gate still admits its seam.
            if let Some(refusal) = gate.check_optional(seam_id.as_deref()) {
                warnings.push(repair_start_withheld_warning(
                    root_display,
                    seam_id.as_deref().unwrap_or_default(),
                    &refusal,
                    PILOT_SUMMARY_ARTIFACT,
                ));
                return None;
            }
            return Some(AgentStatusCommand {
                step: "repair_attempt_before".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                reason:
                    "`ripr pilot` selected a gap that can be repaired; start its repair attempt"
                        .to_string(),
                command,
            });
        }
        if let Some(withheld) = pilot_withheld_repair_start(root, root_display) {
            warnings.push(withheld);
            return None;
        }
        if let Some(recovery) = pilot_incomplete_scope_recovery(root) {
            match recovery {
                Some(command) => {
                    return Some(AgentStatusCommand {
                        step: "correct_pilot_scope".to_string(),
                        artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                        reason: "the last `ripr pilot` run was incomplete at its selected root; rerun at the verified Cargo ancestor with the reconstructed command".to_string(),
                        command,
                    });
                }
                None => {
                    warnings.push(AgentStatusWarning {
                        kind: "pilot_scope_incomplete_no_repair_target".to_string(),
                        artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                        message: "the last `ripr pilot` run was incomplete at its selected root, and pilot could not verify an ancestor-root recovery command; inspect the producer failure in `target/ripr/pilot/pilot-summary.json` before treating its ranking as complete. Running the same narrow pilot command again does not add the missing scope".to_string(),
                    });
                    return None;
                }
            }
        }
        if pilot_found_no_repair_target(root) {
            warnings.push(AgentStatusWarning {
                kind: "pilot_found_no_repair_target".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                message: "the last complete `ripr pilot` run offered no repair attempt: its top gap is not eligible for `ripr agent repair`, and running pilot again unchanged ranks the same gaps. Read `target/ripr/pilot/pilot-summary.md` for that gap, add a test for it by hand in the crate that owns it, then rerun `ripr pilot` to rank the gaps against that test".to_string(),
            });
            return None;
        }
        if let Some(routes) = pilot_routed_changed_code_to_check(root) {
            warnings.push(AgentStatusWarning {
                kind: "pilot_routed_to_check_no_repair_target".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                message: pilot_routed_to_check_message(
                    &routes,
                    root_display,
                    pilot_routed_gap_start(root, root_display, &routes).as_ref(),
                ),
            });
            // #5205/#5248 review: a packet can route preview files to check
            // AND exclude Rust (Rust disabled while preview files are
            // present). The route warning alone would drop the exclusion's
            // config remedy, so emit both and still stop.
            if let Some(excluded) = pilot_rust_excluded_from_scope(root) {
                warnings.push(AgentStatusWarning {
                    kind: "pilot_rust_excluded_no_repair_target".to_string(),
                    artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                    message: pilot_rust_excluded_message(&excluded),
                });
            }
            return None;
        }
        if let Some(card) = pilot_python_repair_card_ready(root) {
            warnings.push(AgentStatusWarning {
                kind: "pilot_python_repair_card_no_agent_repair".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                message: pilot_python_repair_card_message(
                    &card,
                    root_display,
                    crate::app::gap_bound_repair::default_check_gap_start(root)
                        .map(|route| PilotGapStart::from_route(root_display, &route))
                        .as_ref(),
                ),
            });
            // #5205/#5248 review: a Python card and a Rust exclusion
            // coexist (Python-only workspace with Rust files present).
            // The card stays the preferred action; the exclusion's config
            // remedy rides alongside, as in the routed branch above.
            if let Some(excluded) = pilot_rust_excluded_from_scope(root) {
                warnings.push(AgentStatusWarning {
                    kind: "pilot_rust_excluded_no_repair_target".to_string(),
                    artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                    message: pilot_rust_excluded_message(&excluded),
                });
            }
            return None;
        }
        // #13624: pilot skipped an unreadable Rust path and ranked nothing,
        // so a rerun changes nothing until read access is restored.
        if let Some((total, paths)) = pilot_unreadable_paths(root) {
            warnings.push(AgentStatusWarning {
                kind: "pilot_unreadable_rust_path_no_repair_target".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                message: pilot_unreadable_paths_message(total, &paths),
            });
            return None;
        }
        // #5497: pilot withheld every seam as a static limitation, so a
        // rerun ranks nothing again; name the inspection route instead.
        if let Some(withheld) = pilot_withheld_every_seam(root) {
            warnings.push(AgentStatusWarning {
                kind: "pilot_withheld_static_limitations_no_repair_target".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                message: pilot_withheld_message(withheld, pilot_repo_exposure_limits(root)),
            });
            return None;
        }
        // #9371: a complete run that ranked and withheld nothing because a
        // parse limit declined Rust files; a rerun declines them again.
        if let Some(declined) = pilot_declined_only(root) {
            warnings.push(AgentStatusWarning {
                kind: "pilot_declined_rust_files_no_repair_target".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                message: pilot_declined_only_message(&declined, root_display),
            });
            return None;
        }
        // #5205 (Codex P1): a Rust-disabled packet carries no seams and no
        // routed state, so without this it falls to `select_seam` and tells
        // the user to rerun the same pilot indefinitely. Name the exclusion
        // and its config-edit remedy instead. Last of the specific checks so
        // only previously-looping packets divert here.
        if let Some(excluded) = pilot_rust_excluded_from_scope(root) {
            warnings.push(AgentStatusWarning {
                kind: "pilot_rust_excluded_no_repair_target".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                message: pilot_rust_excluded_message(&excluded),
            });
            return None;
        }
        // #11395: `ripr pilot` refuses a root with no Cargo.toml and no source
        // to inspect, so status must not recommend it there. The verdict is the
        // one pilot itself uses; `ripr doctor` names the same missing manifest.
        if crate::analysis::root_has_no_inspectable_workspace(root) {
            warnings.push(AgentStatusWarning {
                kind: "no_workspace_to_inspect".to_string(),
                artifact: root_display.to_string(),
                message: format!(
                    "{} has no Cargo.toml and no source files to inspect, so there is nothing to repair yet. Run `ripr doctor --root {}` to see what is missing, or pass `--root <dir>` for the directory that contains your workspace",
                    root_display,
                    shell_arg(root_display)
                ),
            });
            return None;
        }
        return Some(AgentStatusCommand {
            step: "select_seam".to_string(),
            artifact: "target/ripr/pilot".to_string(),
            reason: "no repair gap is known yet; `ripr pilot` inspects the workspace and selects the gap to repair".to_string(),
            command: pilot_select_command(root_display),
        });
    };
    let target_directory_exists = Path::new(&first.artifact)
        .parent()
        .is_none_or(|parent| root.join(parent).is_dir());
    if !target_directory_exists {
        // #8766: never print a start the same build refuses.
        if let Some(refusal) = gate.check(&seam.seam_id) {
            warnings.push(repair_start_withheld_warning(
                root_display,
                &seam.seam_id,
                &refusal,
                store.locator,
            ));
            return None;
        }
        return Some(AgentStatusCommand {
            step: "repair_attempt_before".to_string(),
            artifact: store.locator.to_string(),
            reason: format!(
                "{}; start a repair attempt for gap `{}`, which writes the workflow artifacts itself",
                first.reason, seam.seam_id
            ),
            command: new_repair_attempt_command(root_display, &seam.seam_id, None, store.flag),
        });
    }
    Some(first.clone())
}

/// The restart command for a seam whose attempts all ended without a usable
/// result: why none can continue, and the new-attempt start (#8766: only
/// offered for a seam the repair gate admits).
fn open_seam_restart_command(
    root_display: &str,
    seam_id: &str,
    ended: &[&AgentStatusRepairAttempt],
    store: &StoreFollowUp<'_>,
) -> AgentStatusCommand {
    let restart = if ended
        .iter()
        .any(|attempt| attempt.disposition == "gap_open")
    {
        "the gap is still open, so start a new attempt and strengthen the focused test before its after phase"
    } else if ended
        .iter()
        .any(|attempt| attempt.diverged_recovery.is_some())
    {
        "restore the prepared head as described to continue that attempt, or start a new attempt while the gap still exists"
    } else {
        "start a new attempt"
    };
    // A terminal attempt can carry the recorded after-phase refusal
    // the inventory projection persisted (#7378); the default path
    // must project it into the restart reason too, or a fresh
    // session restarts blind to the cause the refusal names — the
    // `--attempt` path already does through `restart_attempt_command`.
    let refusal_note = ended
        .iter()
        .filter_map(|attempt| {
            attempt.last_after_refusal.as_ref().map(|refusal| {
                format!(
                    "attempt `{}`'s recorded refusal explains why it ended: {}",
                    attempt.attempt_id,
                    refusal.reason.trim_end_matches('.')
                )
            })
        })
        .collect::<Vec<_>>()
        .join("; ");
    AgentStatusCommand {
        step: "repair_attempt_before".to_string(),
        artifact: store.locator.to_string(),
        reason: format!(
            "no repair attempt for gap `{seam_id}` can continue at the current HEAD ({}); {restart}{}",
            ended
                .iter()
                .map(|attempt| format!(
                    "`{}` is {}",
                    attempt.attempt_id,
                    attempt_condition(attempt)
                ))
                .collect::<Vec<_>>()
                .join(", "),
            if refusal_note.is_empty() {
                String::new()
            } else {
                format!(". {refusal_note}")
            }
        ),
        command: new_repair_attempt_command(
            root_display,
            seam_id,
            ended
                .first()
                .and_then(|attempt| attempt.gap_base.as_deref()),
            store.flag,
        ),
    }
}

fn attempt_condition(attempt: &AgentStatusRepairAttempt) -> String {
    match attempt.disposition {
        "baseline_ambiguous" | "baseline_unavailable" => attempt
            .baseline
            .limitation()
            .unwrap_or_else(|| "before baseline readiness is unavailable".to_string()),
        "prepared_at_other_head" if attempt.legacy_gap_binding => {
            "awaiting an edit, but it was started by an earlier ripr build that did not record the immutable base commit, so its after phase refuses; start a fresh attempt".to_string()
        }
        "prepared_at_other_head" => match &attempt.diverged_recovery {
            Some(recovery) => format!(
                "awaiting an edit, but its after phase would refuse: {} {}",
                recovery.cause,
                recovery.reset.trim_end_matches('.')
            ),
            None => "awaiting an edit but was prepared at a different HEAD".to_string(),
        },
        "not_published" => "prepared but never published".to_string(),
        "retry_budget_spent" => {
            "awaiting an edit, but it spent its after-phase retry budget and its after phase now refuses"
                .to_string()
        }
        "gap_open" => {
            let AgentStatusAttemptReceipt::Issued { reading, .. } = &attempt.receipt else {
                return attempt.state.to_string();
            };
            let mut condition = format!(
                "finished, but its receipt (status `{}`, movement `{}`) does not show the gap closed",
                reading.status.as_deref().unwrap_or("unknown"),
                reading.movement.as_deref().unwrap_or("unknown")
            );
            match attempt.head_current {
                Some(false) => condition.push_str(", and its evidence is no longer current"),
                None => condition.push_str(", and its evidence currentness is unknown"),
                Some(true) => {}
            }
            if let Some(action) = &reading.recommended_action {
                condition.push_str(&format!(
                    "; the receipt's next action: {}",
                    action.trim_end_matches('.')
                ));
            }
            condition
        }
        _ => attempt.state.to_string(),
    }
}

/// One-cell summary of what an attempt produced, for the Markdown table.
fn attempt_outcome(attempt: &AgentStatusRepairAttempt) -> String {
    let mut parts = Vec::new();
    match &attempt.receipt {
        AgentStatusAttemptReceipt::Issued { reading, .. } => parts.push(format!(
            "receipt `{}`, movement `{}`",
            reading.status.as_deref().unwrap_or("unknown"),
            reading.movement.as_deref().unwrap_or("unknown")
        )),
        AgentStatusAttemptReceipt::NotIssued => {
            parts.push("no receipt issued for this attempt".to_string());
        }
        AgentStatusAttemptReceipt::Superseded { by_attempt_id } => {
            parts.push(format!("receipt superseded by attempt `{by_attempt_id}`"));
        }
        AgentStatusAttemptReceipt::Unreadable => {
            parts.push("receipt present but unreadable".to_string());
        }
        AgentStatusAttemptReceipt::Unavailable { .. } => {
            parts.push("retained receipt unavailable".to_string());
        }
        AgentStatusAttemptReceipt::NotApplicable => {}
    }
    match attempt.disposition {
        "finished" => parts.push("static grip improved (receipt advisory)".to_string()),
        "gap_open" => parts.push("gap still open".to_string()),
        "unconfirmed" => parts.push("gap closure not confirmed".to_string()),
        _ => {}
    }
    if attempt.receipt != AgentStatusAttemptReceipt::NotApplicable {
        match attempt.head_current {
            Some(true) => {}
            Some(false) => parts.push("evidence no longer current".to_string()),
            None => parts.push("evidence currentness unknown".to_string()),
        }
    }
    if attempt.last_after_refusal.is_some() {
        parts.push("last step refused".to_string());
    }
    if parts.is_empty() {
        "-".to_string()
    } else {
        parts.join("; ")
    }
}

fn attempt_command_list(attempts: &[&AgentStatusRepairAttempt]) -> String {
    attempts
        .iter()
        .map(|attempt| {
            format!(
                "`{}` (gap `{}`): `{}`",
                attempt.attempt_id,
                attempt.seam_id,
                attempt.command.as_deref().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn keep_follow_up_templates_reachable(root: &str) {
    drop((
        agent_status_command(root, Some(WORKFLOW_AGENT_STATUS_ARTIFACT)),
        agent_status_markdown_command(root, Some(WORKFLOW_AGENT_STATUS_MARKDOWN_ARTIFACT)),
        agent_review_summary_command(root, Some(WORKFLOW_AGENT_REVIEW_SUMMARY_ARTIFACT)),
        agent_review_summary_markdown_command(
            root,
            Some(WORKFLOW_AGENT_REVIEW_SUMMARY_MARKDOWN_ARTIFACT),
        ),
    ));
}

pub(crate) fn render_agent_status_json(report: &AgentStatusReport) -> Result<String, String> {
    let next_command = report.next_command.as_ref().map(agent_status_command_json);
    let repair_attempt_present = !report.repair_attempts.is_empty();
    let artifacts = report
        .artifacts
        .iter()
        .map(|artifact| agent_status_artifact_json(artifact, repair_attempt_present))
        .collect::<Vec<_>>();
    let value = serde_json::json!({
        "schema_version": AGENT_STATUS_SCHEMA_VERSION,
        "tool": "ripr",
        "status": report.status(),
        "root": report.root,
        "seam": report.seam.as_ref().map(agent_status_seam_json),
        "artifacts": artifacts,
        "repair_attempts": report.repair_attempts.iter().map(agent_status_repair_attempt_json).collect::<Vec<_>>(),
        "missing_commands": report.missing_commands.iter().map(agent_status_command_json).collect::<Vec<_>>(),
        "next_command": next_command,
        "test_run": report.unrun_test_receipt().map(|(attempt_id, reading)| test_run::aggregate_test_run_json(attempt_id, reading)),
        "warnings": report.warnings.iter().map(agent_status_warning_json).collect::<Vec<_>>()
    });
    serde_json::to_string_pretty(&value)
        .map(|mut rendered| {
            rendered.push('\n');
            rendered
        })
        .map_err(|err| format!("failed to render agent status JSON: {err}; this is a ripr bug, report it with the command you ran"))
}

pub(crate) fn render_agent_status_markdown(report: &AgentStatusReport) -> String {
    let mut rendered = String::new();
    rendered.push_str("# RIPR Agent Status\n\n");
    rendered.push_str(&format!("Status: {}\n", report.status()));
    rendered.push_str(&format!("Root: {}\n", report.root));
    // #10696: before any repair step has run there is no gap or artifact to
    // report, so say that in a sentence instead of a table of `missing` rows.
    let nothing_started = report.seam.is_none()
        && report.repair_attempts.is_empty()
        && report.artifacts.iter().all(|artifact| !artifact.present);
    match &report.seam {
        Some(seam) => rendered.push_str(&format!("Seam: {} ({})\n", seam.seam_id, seam.source)),
        None if nothing_started => rendered.push_str("No repair in progress.\n"),
        None => rendered.push_str("Seam: unknown\n"),
    }
    let test_runs = report.unrun_test_receipts();
    match test_runs.as_slice() {
        [(_, reading)] => rendered.push_str(&format!("{}\n", test_run::test_run_line(reading))),
        // #14146: several finished attempts each speak for themselves, so a
        // reported failure on one is never hidden behind another's reading.
        several => {
            for (attempt_id, reading) in several {
                rendered.push_str(&format!(
                    "{}\n",
                    test_run::attempt_test_run_line(attempt_id, reading)
                ));
            }
        }
    }

    if !nothing_started {
        rendered.push_str("\n## Artifacts\n\n");
        rendered.push_str("| Artifact | State | Path |\n");
        rendered.push_str("| --- | --- | --- |\n");
        for artifact in &report.artifacts {
            let state = if artifact.present {
                "present"
            } else {
                "missing"
            };
            rendered.push_str(&format!(
                "| {} | {} | `{}` |\n",
                artifact.label, state, artifact.path
            ));
        }
    }

    if !report.repair_attempts.is_empty() {
        rendered.push_str("\n## Repair Attempts\n\n");
        rendered.push_str("| Attempt | Seam | State | Status reading | Outcome |\n");
        rendered.push_str("| --- | --- | --- | --- | --- |\n");
        for attempt in &report.repair_attempts {
            rendered.push_str(&format!(
                "| `{}` | `{}` | {} | {} | {} |\n",
                attempt.attempt_id,
                attempt.seam_id,
                attempt.state,
                attempt.disposition,
                attempt_outcome(attempt)
            ));
        }
    }

    if let Some(next) = &report.next_command {
        rendered.push_str("\n## Next Command\n\n");
        rendered.push_str(&format!("{}\n\n", next.reason));
        if next.runs_after_test_edit() {
            rendered.push_str(&format!("{AFTER_TEST_EDIT_NOTE}\n\n"));
        }
        // #13242: status is the quickstart's polling surface, so the default
        // render carries a one-line host boundary note; the global
        // -v/--verbose flag restores the full legacy disclosure for a reader
        // who needs the quoting essay.
        let form = powershell_form(&next.command);
        rendered.push_str(agent_status_shell_disclosure(
            matches!(form, PowershellForm::SameAsBash),
            cfg!(windows),
            crate::is_verbose(),
        ));
        rendered.push_str("```bash\n");
        rendered.push_str(&next.command);
        rendered.push_str("\n```\n");
        match form {
            PowershellForm::Translated(line) => {
                rendered.push_str("\n```powershell\n");
                rendered.push_str(&line);
                rendered.push_str("\n```\n");
            }
            PowershellForm::SameAsBash => {}
            PowershellForm::Unavailable => rendered.push_str(&format!(
                "{}: `{}`\n",
                crate::output::markdown::POWERSHELL_UNAVAILABLE_DISCLOSURE,
                next.command
            )),
        }
    } else if report.missing_commands.is_empty() && report.warnings.is_empty() {
        rendered.push_str("\nNo missing agent-loop artifacts were detected.\n");
    } else if report.missing_commands.is_empty() {
        rendered.push_str("\nNo missing agent-loop artifacts were detected, but status does not report the loop complete; the warnings below say why.\n");
    } else {
        rendered.push_str("\n## Next Command\n\nStatus selects no next command; the warnings below say why and list the choices.\n");
    }

    if !report.warnings.is_empty() {
        rendered.push_str("\n## Warnings\n\n");
        for warning in &report.warnings {
            rendered.push_str(&format!(
                "- {}: {} (`{}`)\n",
                warning.kind, warning.message, warning.artifact
            ));
        }
    }

    rendered.push_str("\n## Limits\n\n");
    rendered.push_str("- Reads existing artifacts only.\n");
    rendered.push_str("- No repo analysis is run by this command, apart from the eligibility re-check that guards a named repair start.\n");
    rendered.push_str("- No runtime mutation execution.\n");
    rendered.push_str("- No automatic source edits.\n");
    rendered.push_str("- No generated tests.\n");
    rendered
}

fn agent_status_seam_json(seam: &AgentStatusSeam) -> Value {
    serde_json::json!({
        "seam_id": seam.seam_id,
        "source": seam.source
    })
}

fn agent_status_artifact_json(
    artifact: &AgentStatusArtifact,
    repair_attempt_present: bool,
) -> Value {
    serde_json::json!({
        "name": artifact.name,
        "label": artifact.label,
        "path": artifact.path,
        "required": artifact_required_by_active_loop(&artifact.name, repair_attempt_present),
        "state": if artifact.present { "present" } else { "missing" },
        "bytes": artifact.bytes,
        "modified_unix_ms": modified_unix_ms(artifact.modified)
    })
}

fn agent_status_repair_attempt_json(attempt: &AgentStatusRepairAttempt) -> Value {
    serde_json::json!({
        "attempt_id": attempt.attempt_id,
        "seam_id": attempt.seam_id,
        "state": attempt.state,
        "head_current": attempt.head_current,
        "disposition": attempt.disposition,
        "baseline_ambiguous": attempt.baseline.ambiguous(),
        "baseline_unavailable_reason": attempt.baseline.unavailable_reason(),
        "manifest": attempt.manifest,
        "command": attempt.command,
        "receipt": attempt_receipt_json(&attempt.receipt),
        "last_after_refusal": attempt.last_after_refusal.as_ref().map(AgentStatusAfterRefusal::json)
    })
}

fn attempt_receipt_json(receipt: &AgentStatusAttemptReceipt) -> Value {
    let (path, reading, superseded_by, unreadable, unavailable) = match receipt {
        AgentStatusAttemptReceipt::NotApplicable => return Value::Null,
        AgentStatusAttemptReceipt::NotIssued => {
            (WORKFLOW_AGENT_RECEIPT_ARTIFACT, None, None, false, None)
        }
        AgentStatusAttemptReceipt::Superseded { by_attempt_id } => (
            WORKFLOW_AGENT_RECEIPT_ARTIFACT,
            None,
            Some(by_attempt_id.as_str()),
            false,
            None,
        ),
        AgentStatusAttemptReceipt::Unreadable => {
            (WORKFLOW_AGENT_RECEIPT_ARTIFACT, None, None, true, None)
        }
        AgentStatusAttemptReceipt::Unavailable { path, reason } => (
            path.as_deref().unwrap_or(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
            None,
            None,
            false,
            Some(reason.as_str()),
        ),
        AgentStatusAttemptReceipt::Issued { path, reading } => {
            (path.as_str(), Some(&**reading), None, false, None)
        }
    };
    serde_json::json!({
        "path": path,
        "issued_for_attempt": reading.is_some(),
        "unreadable": unreadable,
        "unavailable": unavailable.is_some(),
        "unavailable_reason": unavailable,
        "superseded_by": superseded_by,
        "status": reading.and_then(|reading| reading.status.as_deref()),
        "movement": reading.and_then(|reading| reading.movement.as_deref()),
        "receipt_state": reading.map(|reading| reading.receipt_state.as_str()),
        "shows_gap_closed": reading.is_some_and(AgentReceiptReading::shows_gap_closed),
        "recommended_action": reading.and_then(|reading| reading.recommended_action.as_deref()),
        "verification_status": reading.and_then(|reading| reading.verification_status.as_deref()),
        "analysis_outcome_error": reading.and_then(|reading| reading.analysis_outcome_error.as_deref())
    })
}

/// One sentence for a repair receipt that records no test run: what the
/// receipt does not establish and the step that still decides whether the
/// test is kept. It speaks for the receipt only; a separate verification
/// receipt (the trust-bound `--phase verify` route) is not read here.
fn test_not_run_next_step(reading: &AgentReceiptReading) -> String {
    let target = reading
        .test_changed
        .as_deref()
        // The receipt's `test_changed` is whatever `--test` named: a path or a
        // test identifier, so it is quoted, not presented as a file.
        .map(|test| format!("the focused test (`{test}`)"))
        .unwrap_or_else(|| "the focused test".to_string());
    format!(
        "The repair receipt compares static evidence only and records no run of {target}; run it with the project's test command and keep it only if it passes. A failing test can still show movement `improved`."
    )
}

fn test_not_run_json(reading: &AgentReceiptReading) -> Value {
    serde_json::json!({
        "status": "not_recorded",
        "test_changed": reading.test_changed,
        "next_step": test_not_run_next_step(reading)
    })
}

fn agent_status_command_json(command: &AgentStatusCommand) -> Value {
    let mut value = serde_json::json!({
        "step": command.step,
        "artifact": command.artifact,
        "reason": command.reason,
        "command": command.command
    });
    // #13244: mark template commands so a machine consumer can filter them
    // out mechanically instead of parsing angle brackets out of the command
    // string. Absent means the command is ready to run as-is.
    if command.requires_substitution() {
        value["requires_substitution"] = serde_json::json!(true);
    }
    value
}

fn agent_status_warning_json(warning: &AgentStatusWarning) -> Value {
    serde_json::json!({
        "kind": warning.kind,
        "artifact": warning.artifact,
        "message": warning.message
    })
}

/// Schema version of the one-attempt status document (`ripr agent status
/// --attempt <id> --json`). It is distinct from the inventory document's
/// schema: selecting one exact attempt changes the result shape from a list
/// to one typed attempt state (#4798).
pub(crate) const AGENT_ATTEMPT_STATUS_SCHEMA_VERSION: &str = "0.1";

/// The status-class vocabulary one selected attempt projects to (#4798).
/// Operational state, static movement, focused execution, edit-cage verdict,
/// receipt strength, and currentness remain separate facts on the DTO; this
/// class is the resume surface's honest summary of them and is never
/// stronger than the receipt the attempt actually retained.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the class list is the published vocabulary; tests pin it"
    )
)]
pub(crate) const ATTEMPT_STATUS_CLASSES: &[&str] = &[
    "awaiting_edit",
    "prepared",
    "finished_current",
    "finished_historical",
    "stale",
    "incomparable",
    "failed",
    "limited",
    "corrupt_or_unavailable",
    "legacy_compatibility_only",
];

/// Read-only non-claim every one-attempt status carries: inspecting an
/// attempt never mutates it.
const ATTEMPT_STATUS_READ_ONLY_NON_CLAIM: &str =
    "status is read-only: inspecting this attempt did not finish, restart, rewrite, or delete it";

/// The store view of a one-attempt status report: the same typed identity
/// the #4797 resolver produced, not a re-derived path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentAttemptStatusStore {
    pub(crate) locator: String,
    pub(crate) location_class: &'static str,
    pub(crate) currentness: &'static str,
}

/// One attempt's typed state as `ripr agent status --attempt <id>` reports
/// it. `state` is the manifest's operational state; `status_class` is the
/// #4798 projection; `None` fields mark the `corrupt_or_unavailable` result,
/// where the manifest could not be validated at all.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentAttemptStatusAttempt {
    pub(crate) attempt_id: String,
    pub(crate) seam_id: Option<String>,
    pub(crate) manifest: String,
    pub(crate) state: Option<&'static str>,
    pub(crate) status_class: &'static str,
    pub(crate) baseline_ambiguous: Option<bool>,
    pub(crate) baseline_unavailable_reason: Option<String>,
    pub(crate) head_current: Option<bool>,
    pub(crate) currentness: &'static str,
    pub(crate) evidence_head: Option<String>,
    pub(crate) receipt: Option<AgentStatusAttemptReceipt>,
    pub(crate) last_after_refusal: Option<AgentStatusAfterRefusal>,
    pub(crate) diverged_recovery: Option<DivergedHeadRecovery>,
    /// Why the selected attempt could not be validated, when it could not.
    pub(crate) unreadable_reason: Option<String>,
}

/// The one-attempt status DTO behind `ripr agent status --attempt <id>`.
/// Human and JSON renderings derive from this one normalized value, so the
/// two surfaces cannot drift in state, ordering, or claim boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AgentAttemptStatusReport {
    pub(crate) root: String,
    pub(crate) store: AgentAttemptStatusStore,
    pub(crate) attempt: AgentAttemptStatusAttempt,
    pub(crate) next_action: Option<AgentStatusCommand>,
    pub(crate) canonical_next_action: Option<CanonicalNextActionV1>,
    pub(crate) test_run: Option<AgentReceiptReading>,
    pub(crate) claim_boundary: Vec<String>,
    pub(crate) limitations: Vec<String>,
    pub(crate) non_claims: Vec<String>,
}

fn store_location_class_label(class: RepairAttemptStoreLocationClass) -> &'static str {
    match class {
        RepairAttemptStoreLocationClass::DefaultRepository => "default_repository",
        RepairAttemptStoreLocationClass::ExplicitRepository => "explicit_repository",
    }
}

fn store_currentness_label(currentness: RepairAttemptStoreCurrentness) -> &'static str {
    match currentness {
        RepairAttemptStoreCurrentness::Present => "present",
        RepairAttemptStoreCurrentness::Missing => "missing",
    }
}

fn attempt_currentness_label(head_current: Option<bool>) -> &'static str {
    match head_current {
        Some(true) => "current",
        Some(false) => "historical",
        None => "unknown",
    }
}

/// Read-only selected-attempt facts and its exact next/recovery action.
pub(crate) struct SelectedAttemptStatusReading {
    pub(crate) view: AgentStatusRepairAttempt,
    pub(crate) status_class: &'static str,
    pub(crate) currentness: &'static str,
    pub(crate) next_action: Option<AgentStatusCommand>,
    /// The canonical decision (#6304) behind `next_action`. `None` only when
    /// the producer state cannot bind a subject, in which case `next_action`
    /// is `None` too.
    pub(crate) canonical_next_action: Option<CanonicalNextActionV1>,
    /// Set when a restart would be recommended but the shared repair gate
    /// refuses the seam (#8766): the by-hand remaining work, in prose.
    pub(crate) restart_withheld: Option<String>,
}

/// One validated manifest's selected-attempt interpretation, shared by CLI
/// status and durable MCP reads. HEAD applicability, retained receipt state
/// and the exact next/recovery action are composed here; adapters never use
/// the stored after command as a substitute for this decision.
/// `command_root` is the rendered `--root` spelling for every next-action,
/// recovery, and withheld-restart string this reading produces. The CLI
/// passes the bound host root ([`bound_root`] of the user's argument) so its
/// paste-and-run display names the selected repository; bounded projections
/// (MCP, ADR 0022) pass the portable root `.` because they never execute the
/// display and must not leak the host-local checkout path.
pub(crate) fn selected_attempt_status_reading(
    root: &Path,
    command_root: &str,
    store_locator: &str,
    store_flag: &str,
    manifest: &RepairAttemptManifest,
    current_head: Option<&str>,
) -> SelectedAttemptStatusReading {
    let workflow_receipt = read_workflow_receipt(root);
    let gate = RepairStartGate::new(root).read_only();
    let view = status_repair_attempt(
        command_root,
        store_locator,
        store_flag,
        manifest,
        current_head,
        &workflow_receipt,
        &gate,
    );
    let status_class = attempt_status_class(manifest, &view);
    let manifest_label = format!(
        "{}/{}/attempt.json",
        store_locator,
        manifest.repair_attempt_id.as_str()
    );
    // #8766: a restart is recommended only when the shared repair gate
    // admits the seam; otherwise status names the by-hand work instead.
    let restart_withheld = if restart_recommended_for(status_class, &view) {
        gate.check(&manifest.seam_id)
            .map(|refusal| repair_start_withheld_note(command_root, &manifest.seam_id, &refusal))
    } else {
        None
    };
    let withheld = restart_withheld.is_some();
    let next_action = if withheld {
        // Only the restart is withheld; a diverged-head attempt keeps its
        // reset-and-rerun-after recovery route.
        view.diverged_recovery.as_ref().map(|recovery| {
            diverged_recovery_command(
                command_root,
                store_flag,
                manifest.repair_attempt_id.as_str(),
                &manifest_label,
                recovery,
            )
        })
    } else {
        attempt_next_action(
            manifest,
            &view,
            status_class,
            command_root,
            &manifest_label,
            store_flag,
        )
    };
    let canonical_next_action = canonical_next_action_for_attempt(
        manifest,
        &view,
        status_class,
        command_root,
        &manifest_label,
        store_flag,
        withheld,
    )
    .ok();
    SelectedAttemptStatusReading {
        currentness: attempt_currentness_label(view.head_current),
        view,
        status_class,
        next_action,
        canonical_next_action,
        restart_withheld,
    }
}

/// Builds the one-attempt status DTO behind `ripr agent status --attempt
/// <id>`. Read-only: nothing here finishes, restarts, rewrites, or deletes
/// an attempt. A store-level failure (an escaping or missing explicit store)
/// is an error: there is no attempt view to type. A missing, malformed, or
/// unbound attempt record is not an error either - it is the typed
/// `corrupt_or_unavailable` result, so a caller scripting a resume never has
/// to parse prose to tell "no such attempt" apart from "attempt is fine",
/// and one malformed row never weakens or strengthens another row.
pub(crate) fn build_agent_attempt_status(
    root: &Path,
    root_argument: &Path,
    store: Option<&Path>,
    attempt_id: &RepairAttemptId,
) -> Result<AgentAttemptStatusReport, String> {
    let root_display = display_path(root_argument);
    let resolved = resolve_store(root, store, RepairAttemptStoreAccess::Open)?;
    let store_view = AgentAttemptStatusStore {
        locator: resolved.locator().to_string(),
        location_class: store_location_class_label(resolved.location_class()),
        currentness: store_currentness_label(resolved.currentness()),
    };
    let manifest_label = format!(
        "{}/{}/attempt.json",
        resolved.locator(),
        attempt_id.as_str()
    );
    let manifest = match load_repair_attempt_manifest_from(root, store, attempt_id) {
        Ok(manifest) => manifest,
        Err(reason) => {
            return Ok(corrupt_attempt_status(
                &root_display,
                store_view,
                attempt_id,
                &manifest_label,
                reason,
                resolved.limitations(),
            ));
        }
    };
    let current_head = crate::agent::artifact::current_git_head(root).ok();
    let store_flag = resolved.quoted_store_flag();
    // #3999: restart and recovery commands bind the selected repository, not
    // the invocation spelling, so a command pasted from any working directory
    // resumes this attempt. The report's `root` field keeps the user's
    // spelling.
    let command_root = bound_root(&root_path_display(root_argument));
    let SelectedAttemptStatusReading {
        view,
        status_class,
        currentness,
        next_action,
        canonical_next_action,
        restart_withheld,
    } = selected_attempt_status_reading(
        root,
        &command_root,
        resolved.locator(),
        &store_flag,
        &manifest,
        current_head.as_deref(),
    );
    let test_run = match &view.receipt {
        AgentStatusAttemptReceipt::Issued { reading, .. } if reading.test_not_run() => {
            Some((**reading).clone())
        }
        _ => None,
    };
    let mut claim_boundary = vec![
        ATTEMPT_STATUS_READ_ONLY_NON_CLAIM.to_string(),
        "a finished result is retained static evidence; it does not establish that the proposed repair is correct or that any project test ran".to_string(),
    ];
    claim_boundary.extend(restart_withheld);
    match status_class {
        "finished_historical" => claim_boundary.push(
            "historical validity and current applicability are reported separately: this retained result is readable but is not current proof".to_string(),
        ),
        "legacy_compatibility_only" => claim_boundary.push(
            "this legacy manifest is visible only at its earned compatibility strength: the one-slot compatibility receipt a later finish replaces cannot reconstruct its outcome".to_string(),
        ),
        "corrupt_or_unavailable" => claim_boundary.push(
            "no state was inferred from another attempt's receipt or from the store's other rows; the failure names the unreadable or unbound artifact".to_string(),
        ),
        _ => {}
    }
    let mut limitations = manifest.limitations.clone();
    if let Some(limitation) = focused_receipt_recovery_limitation(root, &manifest) {
        limitations.push(limitation.to_string());
    }
    if matches!(
        manifest.state,
        RepairAttemptState::Prepared | RepairAttemptState::AwaitingEdit
    ) && let Some(limitation) = view.baseline.limitation()
    {
        limitations.insert(0, limitation);
    }
    limitations.extend(resolved.limitations().iter().cloned());
    if view.head_current.is_none() {
        limitations.push(if current_head.is_none() {
            "the current Git HEAD could not be read; this attempt's currentness is unknown"
                .to_string()
        } else {
            "this attempt's currentness could not be established from its bound evidence"
                .to_string()
        });
    }
    Ok(AgentAttemptStatusReport {
        root: root_display,
        store: store_view,
        attempt: AgentAttemptStatusAttempt {
            attempt_id: manifest.repair_attempt_id.as_str().to_string(),
            seam_id: Some(manifest.seam_id.clone()),
            manifest: manifest_label,
            state: Some(repair_attempt_state_label(&manifest.state)),
            status_class,
            baseline_ambiguous: view.baseline.ambiguous(),
            baseline_unavailable_reason: view.baseline.unavailable_reason().map(str::to_string),
            head_current: view.head_current,
            currentness,
            evidence_head: Some(view.evidence_head.clone()),
            receipt: Some(view.receipt.clone()),
            last_after_refusal: view.last_after_refusal.clone(),
            diverged_recovery: view.diverged_recovery.clone(),
            unreadable_reason: None,
        },
        next_action,
        canonical_next_action,
        test_run,
        claim_boundary,
        limitations,
        non_claims: manifest.non_claims.clone(),
    })
}

/// The typed result for a selected attempt whose manifest cannot be
/// validated (missing store row, malformed JSON, broken before commitment,
/// unbound artifact, or identity mismatch). The requested ID and store are
/// still reported — the caller selected them — but no state, receipt, or
/// next action is invented.
fn corrupt_attempt_status(
    root_display: &str,
    store_view: AgentAttemptStatusStore,
    attempt_id: &RepairAttemptId,
    manifest_label: &str,
    reason: String,
    store_limitations: &[String],
) -> AgentAttemptStatusReport {
    let mut limitations = store_limitations.to_vec();
    limitations.push(
        "the selected attempt could not be validated; the reason names the refused manifest or artifact"
            .to_string(),
    );
    AgentAttemptStatusReport {
        root: root_display.to_string(),
        store: store_view,
        attempt: AgentAttemptStatusAttempt {
            attempt_id: attempt_id.as_str().to_string(),
            seam_id: None,
            manifest: manifest_label.to_string(),
            state: None,
            status_class: "corrupt_or_unavailable",
            baseline_ambiguous: None,
            baseline_unavailable_reason: Some(reason.clone()),
            head_current: None,
            currentness: "unknown",
            evidence_head: None,
            receipt: None,
            last_after_refusal: None,
            diverged_recovery: None,
            unreadable_reason: Some(reason),
        },
        next_action: None,
        canonical_next_action: None,
        test_run: None,
        claim_boundary: vec![
            ATTEMPT_STATUS_READ_ONLY_NON_CLAIM.to_string(),
            "no state was inferred from another attempt's receipt or from the store's other rows"
                .to_string(),
        ],
        limitations,
        non_claims: Vec::new(),
    }
}

/// An unfinished focused evidence set is not a legacy compatibility result.
/// Status cannot assume the shared receipt is the accepted one; the after
/// phase verifies the exact durable digests before recovering it.
pub(crate) fn focused_receipt_recovery_limitation(
    root: &Path,
    manifest: &RepairAttemptManifest,
) -> Option<&'static str> {
    focused_receipt_recovery(root, manifest).map(|recovery| recovery.limitation)
}

/// The recovery route for an interrupted focused finish, matching what the
/// after phase enforces: it recovers only a durable-v1 finish with no
/// evaluation or an accepted one whose receipt and verify files exist with the
/// accepted digests, and only when re-run with the same `--test-result FILE`.
pub(crate) fn focused_receipt_recovery(
    root: &Path,
    manifest: &RepairAttemptManifest,
) -> Option<FocusedRecovery> {
    let new_attempt = |limitation| {
        Some(FocusedRecovery {
            limitation,
            retry_same_result: false,
        })
    };
    let retry = |limitation| {
        Some(FocusedRecovery {
            limitation,
            retry_same_result: true,
        })
    };
    if manifest.state != RepairAttemptState::ReadyToFinish
        || !manifest.terminal_artifacts.is_empty()
    {
        return None;
    }
    let pending = manifest.after.as_ref()?.focused_result.as_ref()?;
    if manifest.last_after_refusal.is_some() {
        return new_attempt(
            "the focused finish ended in a recorded refusal; inspect that refusal and start a new attempt",
        );
    }
    if pending.receipt_protocol.as_deref() != Some("durable-v1") {
        return new_attempt(
            "the focused receipt recovery protocol is not durable-v1, so the after phase cannot restore it; start a new attempt",
        );
    }
    match &manifest.focused_receipt_evaluation {
        None => retry(
            "no focused receipt evaluation is recorded yet; if the after phase is no longer running, retry with the same --test-result FILE and, for a trust-bound attempt, its original edit authority",
        ),
        Some(crate::app::repair_attempt::FocusedReceiptEvaluation::Started) => new_attempt(
            "focused receipt evaluation has started but no outcome is recorded; if the after phase is no longer running, inspect the attempt and start a new attempt",
        ),
        Some(crate::app::repair_attempt::FocusedReceiptEvaluation::Accepted { .. })
            if !crate::app::repair_attempt::focused_accepted_projection_present(root, manifest) =>
        {
            new_attempt(
                "the focused receipt decision was committed but its receipt and verify files are not present with the accepted digests, so the after phase cannot recover it; if the after phase is no longer running, start a new attempt",
            )
        }
        Some(crate::app::repair_attempt::FocusedReceiptEvaluation::Accepted { .. })
            if crate::app::repair_attempt::trust_apply_record_blocks_focused_recovery(
                root, manifest,
            ) =>
        {
            new_attempt(
                "the focused receipt decision was committed, but this trust-bound attempt's apply record path is already occupied, so the after phase cannot recover it; if the after phase is no longer running, start a new attempt",
            )
        }
        Some(crate::app::repair_attempt::FocusedReceiptEvaluation::Accepted { .. }) => retry(
            "the focused receipt decision was committed; if the after phase is no longer running, retry with the same --test-result FILE (an after phase without it is refused) and, for a trust-bound attempt, its original edit authority; recovery rechecks that result against the current HEAD, the attempt and its test file and the exact committed receipt and verify bytes",
        ),
    }
}

/// The #4798 status-class projection for one validated attempt. It composes
/// the manifest's operational state, the receipt the attempt actually
/// retained (never another attempt's compatibility projection), and
/// currentness — and stays fail-closed: an unknown HEAD or an unreadable
/// receipt can only downgrade the class, never upgrade it.
fn attempt_status_class(
    manifest: &RepairAttemptManifest,
    view: &AgentStatusRepairAttempt,
) -> &'static str {
    match manifest.state {
        RepairAttemptState::Prepared if !view.baseline.permits_continuation() => "limited",
        RepairAttemptState::Prepared => "prepared",
        RepairAttemptState::AwaitingEdit => match view.disposition {
            "resumable" => "awaiting_edit",
            "prepared_at_other_head" => "stale",
            // HEAD unreadable or not relatable: status cannot tell what the
            // after phase would do, so the class names the bound, not a
            // resumable state.
            _ => "limited",
        },
        RepairAttemptState::ReadyToFinish => {
            if manifest.terminal_artifacts.is_empty()
                && manifest
                    .after
                    .as_ref()
                    .is_some_and(|after| after.focused_result.is_some())
            {
                "limited"
            } else if manifest.terminal_artifacts.is_empty() {
                // Finished before attempt-local terminal retention existed:
                // any reading travels through the one-slot compatibility
                // projection, which is exactly the strength it has earned
                // (#4798 control: legacy manifests stay compatibility-only).
                "legacy_compatibility_only"
            } else {
                match &view.receipt {
                    AgentStatusAttemptReceipt::Issued { reading, .. }
                        if reading.shows_gap_closed() =>
                    {
                        match view.head_current {
                            Some(true) => "finished_current",
                            Some(false) => "finished_historical",
                            None => "limited",
                        }
                    }
                    // The receipt issued but does not show the gap closed, or
                    // no receipt state can be read at all: the attempt
                    // finished but this status cannot claim more than that.
                    AgentStatusAttemptReceipt::Issued { .. } => "limited",
                    AgentStatusAttemptReceipt::Unavailable { .. } => "corrupt_or_unavailable",
                    _ => "limited",
                }
            }
        }
        RepairAttemptState::Stale => "stale",
        RepairAttemptState::Incomparable => "incomparable",
        RepairAttemptState::Failed => "failed",
    }
}

/// Whether this status class would recommend a fresh before phase, before the
/// repair gate is consulted (#8766).
fn restart_recommended_for(status_class: &str, view: &AgentStatusRepairAttempt) -> bool {
    match status_class {
        "prepared" | "stale" | "incomparable" | "failed" | "corrupt_or_unavailable" => true,
        "limited" => {
            matches!(
                view.disposition,
                "retry_budget_spent" | "baseline_ambiguous" | "baseline_unavailable"
            ) || matches!(
                &view.receipt,
                AgentStatusAttemptReceipt::Issued { reading, .. } if reading.leaves_gap_open()
            )
        }
        "legacy_compatibility_only" => {
            !matches!(&view.receipt, AgentStatusAttemptReceipt::Issued { .. })
        }
        _ => false,
    }
}

/// Project the status producer's canonical action for one validated
/// attempt. Status owns the lifecycle reading (terminality, edit obligation,
/// restart recommendation); the selector owns the class decision. Status
/// never offers a [`CommandSpec`]: its commands are recorded lines, so the
/// decision is never executable and the typed stop names the real route.
///
/// [`CommandSpec`]: crate::domain::CommandSpec
fn canonical_next_action_for_attempt(
    manifest: &RepairAttemptManifest,
    view: &AgentStatusRepairAttempt,
    status_class: &str,
    root_display: &str,
    manifest_label: &str,
    store_flag: &str,
    restart_withheld: bool,
) -> Result<CanonicalNextActionV1, String> {
    let id = manifest.repair_attempt_id.as_str();
    let seam = manifest.seam_id.as_str();
    let restart_recommended = restart_recommended_for(status_class, view) && !restart_withheld;
    // The before-phase start is handed to the selector only when it is
    // recommended, so a withheld start cannot reach the canonical decision.
    let restart_route = if restart_recommended {
        new_repair_attempt_command(root_display, seam, gap_base_of(manifest), store_flag)
    } else {
        String::new()
    };
    // The subject root is the caller's bound root (#3999), never the
    // manifest's recorded spelling: the before phase may have stored a
    // working-directory-relative value ("." in fixtures), while the
    // recorded restart/after commands bind the absolute root.
    let root = root_display.to_string();
    let item = if seam.trim().is_empty() {
        id.to_string()
    } else {
        seam.to_string()
    };
    let mut limitations = manifest.limitations.clone();
    if matches!(
        manifest.state,
        RepairAttemptState::Prepared | RepairAttemptState::AwaitingEdit
    ) && let Some(limitation) = view.baseline.limitation()
    {
        limitations.insert(0, limitation);
    }
    select_canonical_next_action(&NextActionInput {
        producer: NextActionProducer::RepairAttemptStatus,
        root,
        diff_source: NextActionDiffSource::Committed {
            base: None,
            head: Some(view.evidence_head.clone()),
        },
        item_id: item,
        check_item: None,
        card_item: None,
        item_candidates: Vec::new(),
        item_candidate_labels: Vec::new(),
        attempts: vec![NextActionAttemptView {
            id: id.to_string(),
            // A finished attempt is terminal whether current or
            // historical (RIPR-SPEC-0242 acceptance): the receipt is
            // retained evidence, not a claim the gap stays closed at
            // today's HEAD. The historical qualification travels in the
            // sibling status fields and prose; terminal DTOs
            // structurally carry no transition.
            terminal: matches!(status_class, "finished_current" | "finished_historical"),
            awaits_edit: status_class == "awaiting_edit",
            restart_recommended,
            restart_route: restart_route.clone(),
            receipt_ref: Some(manifest_label.to_string()),
        }],
        // The producer's class already compared the prepared and current
        // heads; the selector branches on that reading, never re-deriving
        // lifecycle from raw heads. The observed axis stays unbound on
        // purpose: the attempt authority adjudicates currentness by
        // ancestry (repair_attempt_head_reading), while the selector's
        // divergence gate adjudicates by equality and runs before the
        // attempt fan-out — binding observed here would flip
        // ancestry-admitted and historical attempts into a retry the
        // authority did not order. Currency stays disclosed via the
        // sibling status fields (`status_class`, `currentness`,
        // `head_current`, `evidence_head`) adjacent to the embedded
        // decision — terminal DTOs structurally carry no transition.
        currentness: NextActionCurrentness {
            head_expected: Some(manifest.repository_head.clone()),
            head_observed: None,
            config_expected: None,
            config_observed: None,
        },
        offered_command: None,
        route_admitted: true,
        route_refusal: None,
        missing_input: None,
        platform: current_command_platform(),
        limitation: None,
        limitation_route: None,
        detail_route: manifest_label.to_string(),
        transition_from: status_class.to_string(),
        transition_to: None,
        restart_route,
        check_case: None,
        check_repair_route: None,
        check_scope_route: None,
        doctor_recovery: None,
        pilot_delegation: None,
        alternatives: Vec::new(),
        limitations,
    })
}

/// The one exact next or recovery action for a selected attempt. `None`
/// means the class is terminal (`finished_current`, `finished_historical`)
/// or status cannot honestly name an action (`limited` with an unknown
/// HEAD); the claim boundary and limitations say which.
///
/// The canonical decision selects the arm; the status class keeps owning the
/// arm's prose, so rendered bytes are unchanged while the decision has one
/// authority.
fn attempt_next_action(
    manifest: &RepairAttemptManifest,
    view: &AgentStatusRepairAttempt,
    status_class: &str,
    root_display: &str,
    manifest_label: &str,
    store_flag: &str,
) -> Option<AgentStatusCommand> {
    let canonical = canonical_next_action_for_attempt(
        manifest,
        view,
        status_class,
        root_display,
        manifest_label,
        store_flag,
        false,
    )
    .ok()?;
    match canonical.action_class() {
        NextActionClass::SatisfyPrerequisite => {
            Some(after_attempt_command(manifest, view, manifest_label))
        }
        NextActionClass::RetryCurrentSubject => restart_attempt_command(
            manifest,
            view,
            status_class,
            root_display,
            manifest_label,
            store_flag,
        ),
        _ => None,
    }
}

/// Status reason for an awaiting attempt whose after phase already refused.
/// It discloses the refusal count, and once the retry budget is spent it names
/// the stop state instead of presenting another retry as progress.
fn refused_after_phase_reason(id: &str, seam: &str, refusal: &AgentStatusAfterRefusal) -> String {
    let reason = refusal.reason.trim_end_matches('.');
    if refusal.retry_budget_exhausted {
        return format!(
            "the last step of repair `{id}` for gap `{seam}` was refused {} times and its retry limit is used up; the latest refusal was: {reason}. Stop retrying this repair: it now refuses without running. Inspect the recorded refusal history in the repair's manifest, fix the cause, then start a new repair while the gap is still open",
            refusal.refusal_count
        );
    }
    format!(
        "the last step of repair `{id}` for gap `{seam}` was refused: {reason} (refusal {} of a {}-refusal retry limit). The repair still waits for your test; the command below repeats that step and refuses again until the cause the refusal names is resolved",
        refusal.refusal_count,
        crate::app::repair_attempt::REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET
    )
}

/// The recorded after phase for an attempt awaiting its focused test edit.
fn after_attempt_command(
    manifest: &RepairAttemptManifest,
    view: &AgentStatusRepairAttempt,
    manifest_label: &str,
) -> AgentStatusCommand {
    let id = manifest.repair_attempt_id.as_str();
    let seam = manifest.seam_id.as_str();
    let reason = match &view.last_after_refusal {
        Some(refusal) => refused_after_phase_reason(id, seam, refusal),
        None => format!(
            "repair `{id}` for gap `{seam}` is waiting for your test; once the test is in place, run the next command the repair printed"
        ),
    };
    AgentStatusCommand {
        step: "repair_attempt_after".to_string(),
        artifact: manifest_label.to_string(),
        reason: with_focused_result_requirement(reason, view.command.as_deref()),
        command: view.command.clone().unwrap_or_default(),
    }
}

/// #16164: an attempt that follows a new-test proposal committed an after
/// command naming `--test-result FILE` when it began; the after-phase reason
/// then says how to produce FILE, in the finish gate's own words. Any other
/// attempt's reason is returned unchanged.
fn with_focused_result_requirement(reason: String, command: Option<&str>) -> String {
    if command.is_some_and(|command| {
        command.ends_with(crate::app::focused_run::PROPOSAL_FOCUSED_RESULT_FLAG)
    }) {
        format!(
            "{reason}. {}",
            crate::app::focused_run::proposal_focused_result_requirement("This attempt", None)
        )
    } else {
        reason
    }
}

/// A fresh before phase for an attempt that ended without a usable result.
/// The reason stays per-class; the canonical retry decision selects this arm.
/// Classes the retry decision never names fail closed to `None`.
fn restart_attempt_command(
    manifest: &RepairAttemptManifest,
    view: &AgentStatusRepairAttempt,
    status_class: &str,
    root_display: &str,
    manifest_label: &str,
    store_flag: &str,
) -> Option<AgentStatusCommand> {
    let id = manifest.repair_attempt_id.as_str();
    let seam = manifest.seam_id.as_str();
    // A terminal attempt can carry a recorded refusal (the edit cage's
    // refused paths and rule, an incomparable finish's cause) that the
    // per-class reason below cannot repeat; status must project it so a
    // fresh session never restarts blind (#7378).
    let with_recorded_refusal = |reason: String| match &view.last_after_refusal {
        Some(refusal) => format!(
            "{reason}. Its recorded refusal explains why it ended: {}",
            refusal.reason.trim_end_matches('.')
        ),
        None => reason,
    };
    let restart = |reason: String| {
        Some(AgentStatusCommand {
            step: "repair_attempt_before".to_string(),
            artifact: manifest_label.to_string(),
            reason: with_recorded_refusal(reason),
            command: new_repair_attempt_command(
                root_display,
                seam,
                gap_base_of(manifest),
                store_flag,
            ),
        })
    };
    match status_class {
        "prepared" => restart(format!(
            "repair attempt `{id}` for gap `{seam}` was prepared but never published as awaiting its edit; start a new attempt while the gap is still open"
        )),
        "stale" => {
            let legacy_gap = manifest
                .gap_binding
                .as_ref()
                .is_some_and(crate::app::repair_attempt::RepairAttemptGapBinding::is_legacy);
            let reason = if manifest.state == RepairAttemptState::AwaitingEdit && legacy_gap {
                format!(
                    "repair attempt `{id}` for gap `{seam}` was started by an earlier ripr build that did not record the immutable base commit, so its after phase refuses; start a new attempt while the gap is still open"
                )
            } else if manifest.state == RepairAttemptState::AwaitingEdit {
                match &view.diverged_recovery {
                    Some(recovery) => format!(
                        "repair attempt `{id}` for gap `{seam}` was prepared at another HEAD; its after phase would refuse it. Restore the prepared head with `{}` or start a new attempt while the gap is still open",
                        recovery.reset
                    ),
                    None => format!(
                        "repair attempt `{id}` for gap `{seam}` was prepared at another HEAD and its after phase would finish stale; start a new attempt while the gap is still open"
                    ),
                }
            } else {
                format!(
                    "repair attempt `{id}` for gap `{seam}` ended stale because its analysis inputs moved; start a new attempt while the gap is still open"
                )
            };
            restart(reason)
        }
        "incomparable" => restart(format!(
            "repair attempt `{id}` for gap `{seam}` ended incomparable; start a new attempt while the gap is still open"
        )),
        "failed" => restart(format!(
            "repair `{id}` for gap `{seam}` ended failed; start a new repair while the gap is still open"
        )),
        "limited"
            if matches!(view.disposition, "baseline_ambiguous" | "baseline_unavailable") =>
        {
            view.baseline.limitation().and_then(|limitation| {
                restart(format!(
                    "repair attempt `{id}` for gap `{seam}` cannot continue from its before capture: {limitation}. Set any test edit aside, resolve the cause, and start a fresh before phase from a clean state while the gap is still open"
                ))
            })
        }
        "limited" if view.disposition == "retry_budget_spent" => restart(format!(
            "repair `{id}` for gap `{seam}` used up its retry limit, so it now refuses without running; start a new repair while the gap is still open"
        )),
        "limited" => match &view.receipt {
            AgentStatusAttemptReceipt::Issued { reading, .. } if reading.leaves_gap_open() => {
                restart(format!(
                    "the receipt for repair attempt `{id}` reports movement `{}`, which leaves the gap open; start a new attempt for gap `{seam}` and strengthen the focused test before its after phase",
                    reading.movement.as_deref().unwrap_or("unknown")
                ))
            }
            // HEAD unknown, or the receipt does not confirm the gap either
            // way: no honest action names itself.
            _ => None,
        },
        "corrupt_or_unavailable" => restart(format!(
            "the retained terminal evidence of repair attempt `{id}` is missing, tampered, or unbound; status does not reconstruct the outcome from another attempt's compatibility receipt. Start a new attempt for gap `{seam}` while the gap is still open"
        )),
        "legacy_compatibility_only" => match &view.receipt {
            AgentStatusAttemptReceipt::Issued { .. } => None,
            _ => restart(format!(
                "repair attempt `{id}` for gap `{seam}` finished before attempt-local terminal retention existed and its outcome cannot be reconstructed from the one-slot compatibility receipt; start a new attempt while the gap is still open"
            )),
        },
        // Terminal, after-continuation, and closed-limited classes never reach
        // the restart arm through the canonical retry decision; fail closed.
        _ => None,
    }
}

pub(crate) fn render_agent_attempt_status_json(
    report: &AgentAttemptStatusReport,
) -> Result<String, String> {
    let attempt = &report.attempt;
    let receipt = attempt
        .receipt
        .as_ref()
        .map(attempt_receipt_json)
        .unwrap_or(Value::Null);
    let diverged_recovery = attempt.diverged_recovery.as_ref().map(|recovery| {
        serde_json::json!({
            "cause": recovery.cause,
            "reset": recovery.reset,
            "restart": (!recovery.restart.is_empty()).then_some(recovery.restart.as_str()),
        })
    });
    let value = serde_json::json!({
        "schema_version": AGENT_ATTEMPT_STATUS_SCHEMA_VERSION,
        "tool": "ripr",
        "kind": "agent_attempt_status",
        "root": report.root,
        "store": {
            "locator": report.store.locator,
            "location_class": report.store.location_class,
            "currentness": report.store.currentness,
        },
        "attempt": {
            "attempt_id": attempt.attempt_id,
            "seam_id": attempt.seam_id,
            "manifest": attempt.manifest,
            "state": attempt.state,
            "status_class": attempt.status_class,
            "baseline_ambiguous": attempt.baseline_ambiguous,
            "baseline_unavailable_reason": attempt.baseline_unavailable_reason,
            "head_current": attempt.head_current,
            "currentness": attempt.currentness,
            "evidence_head": attempt.evidence_head,
            "unreadable_reason": attempt.unreadable_reason,
            "receipt": receipt,
            "last_after_refusal": attempt.last_after_refusal.as_ref().map(AgentStatusAfterRefusal::json),
            "diverged_recovery": diverged_recovery,
        },
        "next_action": report.next_action.as_ref().map(agent_status_command_json),
        "canonical_next_action": report.canonical_next_action.as_ref().map(|action| {
            crate::output::next_action::render_next_action_json_value(action)
        }),
        "test_run": report.test_run.as_ref().map(test_run::test_run_json),
        "claim_boundary": report.claim_boundary,
        "limitations": report.limitations,
        "non_claims": report.non_claims,
    });
    serde_json::to_string_pretty(&value)
        .map(|mut rendered| {
            rendered.push('\n');
            rendered
        })
        .map_err(|err| format!("failed to render agent attempt status JSON: {err}; this is a ripr bug, report it with the command you ran"))
}

/// The re-check an unreadable attempt's status points at (#15903): the
/// selected root only, because nothing the attempt recorded is trusted.
fn unreadable_attempt_recheck_command(root_display: &str) -> String {
    format!("ripr check --root {}", shell_arg(root_display))
}

/// The one-line receipt reading shared by the status page and the
/// already-complete `continue` summary (#15282).
fn receipt_summary(receipt: &AgentStatusAttemptReceipt) -> String {
    match receipt {
        AgentStatusAttemptReceipt::Issued { path, reading } => format!(
            "issued (`{}`, status `{}`, movement `{}`)",
            path,
            reading.status.as_deref().unwrap_or("unknown"),
            reading.movement.as_deref().unwrap_or("unknown")
        ),
        AgentStatusAttemptReceipt::NotApplicable => "not applicable".to_string(),
        AgentStatusAttemptReceipt::NotIssued => "not issued".to_string(),
        AgentStatusAttemptReceipt::Superseded { by_attempt_id } => {
            format!("superseded by `{by_attempt_id}`")
        }
        AgentStatusAttemptReceipt::Unreadable => "unreadable".to_string(),
        AgentStatusAttemptReceipt::Unavailable { reason, .. } => {
            format!("unavailable: {reason}")
        }
    }
}

pub(crate) fn render_agent_attempt_status_markdown(report: &AgentAttemptStatusReport) -> String {
    let attempt = &report.attempt;
    let mut rendered = String::new();
    rendered.push_str("# RIPR Repair Attempt Status\n\n");
    rendered.push_str(&format!("Attempt: `{}`\n", attempt.attempt_id));
    rendered.push_str(&format!("Status: {}\n", attempt.status_class));
    rendered.push_str(&format!("Root: {}\n", report.root));
    rendered.push_str(&format!(
        "Store: `{}` ({})\n",
        report.store.locator, report.store.location_class
    ));
    if let Some(seam_id) = &attempt.seam_id {
        rendered.push_str(&format!("Seam: `{seam_id}`\n"));
    }
    if let Some(state) = attempt.state {
        rendered.push_str(&format!("Operational state: {state}\n"));
    }
    rendered.push_str(&format!("Currentness: {}\n", attempt.currentness));
    if let Some(evidence_head) = &attempt.evidence_head {
        rendered.push_str(&format!("Evidence HEAD: `{evidence_head}`\n"));
    }
    if let Some(reason) = &attempt.unreadable_reason {
        rendered.push_str(&format!("Unreadable: {reason}\n"));
    }
    if attempt.baseline_ambiguous == Some(true) {
        rendered
            .push_str("Before baseline: ambiguous; no comparable after continuation is offered.\n");
    }
    if let Some(reason) = &attempt.baseline_unavailable_reason {
        rendered.push_str(&format!(
            "Before baseline: unavailable ({reason}); ambiguity is unknown.\n"
        ));
    }
    if let Some(receipt) = &attempt.receipt {
        rendered.push_str(&format!("Receipt: {}\n", receipt_summary(receipt)));
    }

    if let Some(next) = &report.next_action {
        rendered.push_str("\n## Next Action\n\n");
        rendered.push_str(&format!("{}\n\n", next.reason));
        if next.runs_after_test_edit() {
            rendered.push_str(&format!("{AFTER_TEST_EDIT_NOTE}\n\n"));
        }
        rendered.push_str(command_shell_disclosure());
        rendered.push_str("```bash\n");
        rendered.push_str(&next.command);
        rendered.push_str("\n```\n");
        match powershell_form(&next.command) {
            PowershellForm::Translated(line) => {
                rendered.push_str("\n```powershell\n");
                rendered.push_str(&line);
                rendered.push_str("\n```\n");
            }
            PowershellForm::SameAsBash => {}
            PowershellForm::Unavailable => rendered.push_str(&format!(
                "{}: `{}`\n",
                crate::output::markdown::POWERSHELL_UNAVAILABLE_DISCLOSURE,
                next.command
            )),
        }
    } else {
        rendered.push_str("\nStatus names no next action; the claim boundary below says why.\n");
        // #15903: an attempt status cannot validate (a missing before
        // snapshot, a broken manifest) has no gap status may trust, so no
        // restart is named. `ripr check` trusts nothing from the attempt and
        // reads the tree as it is now, so it is the one honest way forward.
        if report.attempt.unreadable_reason.is_some() {
            rendered.push_str(&format!(
                "\nThis attempt cannot be finished and cannot produce a receipt. To read the current state without it, run `{}`. If the gap is still open and the check can offer a repair, it prints a new start; set any test edit aside before you run that start, then reapply the edit. If it prints no start, it says why. If the gap already reads as noticed, the test is in place and only the receipt is missing.\n",
                unreadable_attempt_recheck_command(&report.root)
            ));
        }
    }

    if let Some(reading) = &report.test_run {
        rendered.push_str(&format!("\n{}\n", test_run::test_run_line(reading)));
    }

    rendered.push_str("\n## Claim Boundary\n\n");
    for claim in &report.claim_boundary {
        rendered.push_str(&format!("- {claim}\n"));
    }
    if !report.limitations.is_empty() {
        rendered.push_str("\n## Limitations\n\n");
        for limitation in &report.limitations {
            rendered.push_str(&format!("- {limitation}\n"));
        }
    }
    if !report.non_claims.is_empty() {
        rendered.push_str("\n## Non-claims\n\n");
        for non_claim in &report.non_claims {
            rendered.push_str(&format!("- {non_claim}\n"));
        }
    }
    rendered
}

fn inspect_artifact(root: &Path, artifact: &AgentStatusArtifactDef) -> AgentStatusArtifact {
    let path = root.join(artifact.path);
    match std::fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() => AgentStatusArtifact {
            name: artifact.name.to_string(),
            label: artifact.label.to_string(),
            path: artifact.path.to_string(),
            present: true,
            bytes: Some(metadata.len()),
            modified: metadata.modified().ok(),
        },
        _ => AgentStatusArtifact {
            name: artifact.name.to_string(),
            label: artifact.label.to_string(),
            path: artifact.path.to_string(),
            present: false,
            bytes: None,
            modified: None,
        },
    }
}

fn recover_seam_id(
    root: &Path,
    artifacts: &[AgentStatusArtifact],
    warnings: &mut Vec<AgentStatusWarning>,
) -> Option<AgentStatusSeam> {
    for (artifact_name, source) in [
        ("agent_receipt", "agent_receipt"),
        ("agent_verify", "agent_verify"),
        ("agent_packet", "agent_packet"),
        ("agent_brief", "agent_brief"),
    ] {
        let Some(artifact) = artifact_by_name(artifacts, artifact_name).filter(|a| a.present)
        else {
            continue;
        };
        let path = root.join(&artifact.path);
        let Some(value) = read_json_artifact(&path, artifact, warnings) else {
            continue;
        };
        if let Some(seam_id) = seam_id_from_source(&value, source) {
            return Some(AgentStatusSeam {
                seam_id,
                source: source.to_string(),
            });
        }
    }
    None
}

fn read_json_artifact(
    path: &Path,
    artifact: &AgentStatusArtifact,
    warnings: &mut Vec<AgentStatusWarning>,
) -> Option<Value> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) => {
            warnings.push(AgentStatusWarning {
                kind: "artifact_json_unreadable".to_string(),
                artifact: artifact.name.clone(),
                message: format!("could not read {}: {err}", artifact.path),
            });
            return None;
        }
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(value) => Some(value),
        Err(err) => {
            warnings.push(AgentStatusWarning {
                kind: "artifact_json_unreadable".to_string(),
                artifact: artifact.name.clone(),
                message: format!("could not parse {} as JSON: {err}", artifact.path),
            });
            None
        }
    }
}

fn seam_id_from_source(value: &Value, source: &str) -> Option<String> {
    match source {
        "agent_receipt" => value
            .get("seam")
            .and_then(|seam| string_field(seam, "seam_id")),
        "agent_verify" => seam_id_from_verify(value),
        "agent_packet" => value
            .get("packets")
            .and_then(Value::as_array)
            .and_then(|packets| packets.first())
            .and_then(|packet| string_field(packet, "seam_id")),
        "agent_brief" => value
            .get("working_set")
            .and_then(|working_set| string_field(working_set, "seam_id"))
            .or_else(|| {
                value
                    .get("top_seams")
                    .and_then(Value::as_array)
                    .and_then(|seams| seams.first())
                    .and_then(|seam| string_field(seam, "seam_id"))
            }),
        _ => None,
    }
}

fn seam_id_from_verify(value: &Value) -> Option<String> {
    for bucket in [
        "changed_seams",
        "unchanged_seams",
        "new_gaps",
        "resolved_gaps",
    ] {
        let Some(seam_id) = value
            .get(bucket)
            .and_then(Value::as_array)
            .and_then(|seams| seams.first())
            .and_then(|seam| string_field(seam, "seam_id"))
        else {
            continue;
        };
        return Some(seam_id);
    }
    None
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
}

fn stale_warnings(artifacts: &[AgentStatusArtifact]) -> Vec<AgentStatusWarning> {
    let mut warnings = Vec::new();
    push_snapshot_order_warning(artifacts, &mut warnings);
    push_stale_warning(
        artifacts,
        "agent_verify",
        "before_snapshot",
        "agent verify is older than the before snapshot; rerun verify after refreshing snapshots",
        &mut warnings,
    );
    push_stale_warning(
        artifacts,
        "agent_verify",
        "after_snapshot",
        "agent verify is older than the after snapshot; rerun verify after refreshing snapshots",
        &mut warnings,
    );
    push_stale_warning(
        artifacts,
        "agent_receipt",
        "agent_verify",
        "agent receipt is older than agent verify; rerun receipt after refreshing verify",
        &mut warnings,
    );
    warnings
}

fn push_snapshot_order_warning(
    artifacts: &[AgentStatusArtifact],
    warnings: &mut Vec<AgentStatusWarning>,
) {
    let Some(before) = artifact_by_name(artifacts, "before_snapshot").filter(|a| a.present) else {
        return;
    };
    let Some(after) = artifact_by_name(artifacts, "after_snapshot").filter(|a| a.present) else {
        return;
    };
    let (Some(before_modified), Some(after_modified)) = (before.modified, after.modified) else {
        return;
    };
    if before_modified > after_modified {
        warnings.push(AgentStatusWarning {
            kind: "stale_artifact".to_string(),
            artifact: before.name.clone(),
            message: "before snapshot is newer than after snapshot; the before artifact may have been overwritten after editing".to_string(),
        });
    }
}

fn push_stale_warning(
    artifacts: &[AgentStatusArtifact],
    stale_candidate: &str,
    newer_input: &str,
    message: &str,
    warnings: &mut Vec<AgentStatusWarning>,
) {
    let Some(candidate) = artifact_by_name(artifacts, stale_candidate).filter(|a| a.present) else {
        return;
    };
    let Some(input) = artifact_by_name(artifacts, newer_input).filter(|a| a.present) else {
        return;
    };
    let (Some(candidate_modified), Some(input_modified)) = (candidate.modified, input.modified)
    else {
        return;
    };
    if candidate_modified.duration_since(input_modified).is_err() {
        warnings.push(AgentStatusWarning {
            kind: "stale_artifact".to_string(),
            artifact: candidate.name.clone(),
            message: message.to_string(),
        });
    }
}

fn missing_commands(
    root_argument: &Path,
    seam: Option<&AgentStatusSeam>,
    artifacts: &[AgentStatusArtifact],
) -> Vec<AgentStatusCommand> {
    let mut commands = Vec::new();
    for artifact_name in MISSING_COMMAND_ORDER {
        let Some(artifact) = artifact_by_name(artifacts, artifact_name) else {
            continue;
        };
        if artifact.present {
            continue;
        }
        commands.push(AgentStatusCommand {
            step: artifact.name.clone(),
            artifact: artifact.path.clone(),
            reason: format!("{} artifact is missing", artifact.label),
            command: command_for_missing_artifact(root_argument, seam, artifact),
        });
    }
    commands
}

fn command_for_missing_artifact(
    root_argument: &Path,
    seam: Option<&AgentStatusSeam>,
    artifact: &AgentStatusArtifact,
) -> String {
    let root = bound_root(&root_path_display(root_argument));
    let seam_id = seam
        .map(|seam| seam.seam_id.as_str())
        .unwrap_or(UNRESOLVED_SEAM_ID_PLACEHOLDER);
    match artifact.name.as_str() {
        "before_snapshot" => {
            check_repo_exposure_command(&root, "draft", WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT)
        }
        "after_snapshot" => {
            check_repo_exposure_command(&root, "draft", WORKFLOW_AFTER_SNAPSHOT_ARTIFACT)
        }
        "analysis_outcome" => {
            check_analysis_outcome_command(&root, "draft", WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT)
        }
        "agent_packet" => agent_packet_command(&root, seam_id, WORKFLOW_AGENT_PACKET_ARTIFACT),
        "agent_brief" => agent_brief_command(&root, seam_id, WORKFLOW_AGENT_BRIEF_ARTIFACT),
        "agent_verify" => agent_verify_command(
            &root,
            WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
            WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
            Some(WORKFLOW_AGENT_VERIFY_ARTIFACT),
        ),
        "agent_receipt" => agent_receipt_command(
            &root,
            WORKFLOW_AGENT_VERIFY_ARTIFACT,
            seam_id,
            Some(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
        ),
        _ => String::new(),
    }
}

fn artifact_by_name<'a>(
    artifacts: &'a [AgentStatusArtifact],
    name: &str,
) -> Option<&'a AgentStatusArtifact> {
    artifacts.iter().find(|artifact| artifact.name == name)
}

fn modified_unix_ms(time: Option<SystemTime>) -> Option<u64> {
    let millis = time?.duration_since(UNIX_EPOCH).ok()?.as_millis();
    u64::try_from(millis).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn pilot_withheld_items_are_not_called_gaps() {
        let limits = |seam_limit_applied, declined_files, evidence_failed| {
            Some(PilotRepoExposureLimits {
                seam_limit_applied,
                declined_files,
                evidence_failed,
            })
        };
        for limit in [
            None,
            limits(true, false, false),
            limits(false, true, false),
            limits(false, false, false),
            limits(false, false, true),
            limits(true, true, true),
        ] {
            for (count, noun) in [(1, "1 item"), (2, "2 items")] {
                let message = pilot_withheld_message(count, limit);
                assert!(
                    message.contains(&format!(
                        "{noun} whose static evidence is unknown or opaque"
                    )) || message.contains(&format!(
                        "at least {noun} whose static evidence is unknown or opaque"
                    )),
                    "{message}"
                );
                assert!(
                    message.contains("static limitations, not gaps"),
                    "{message}"
                );
                assert!(!message.contains(&format!("{count} gap")), "{message}");
            }
        }
    }

    #[test]
    fn pilot_withheld_message_separates_declined_files_from_a_seam_cut() {
        // #9308: raising a seam limit cannot restore a declined file's seams.
        let declined = pilot_withheld_message(
            2,
            Some(PilotRepoExposureLimits {
                declined_files: true,
                ..PilotRepoExposureLimits::default()
            }),
        );
        assert!(declined.contains("declined_rust_files"), "{declined}");
        assert!(!declined.contains("RIPR_PILOT_SEAM_BUDGET"), "{declined}");
        let cut = pilot_withheld_message(
            2,
            Some(PilotRepoExposureLimits {
                seam_limit_applied: true,
                ..PilotRepoExposureLimits::default()
            }),
        );
        assert!(cut.contains("RIPR_PILOT_SEAM_BUDGET"), "{cut}");
        let plain = pilot_withheld_message(2, Some(PilotRepoExposureLimits::default()));
        assert!(plain.contains("no repair attempt applies"), "{plain}");
    }

    /// #13340: a failed seam-evidence warm is a transient pass failure, not
    /// the settled opaque-evidence story: it never says a rerun withholds
    /// again or that no repair applies, and it keeps the other limits.
    #[test]
    fn pilot_withheld_message_names_a_failed_evidence_warm() {
        let failed = pilot_withheld_message(
            3,
            Some(PilotRepoExposureLimits {
                evidence_failed: true,
                ..PilotRepoExposureLimits::default()
            }),
        );
        for expected in [
            "withheld 3 items",
            "producer_failure",
            "limited_seam_evidence",
            "rerun `ripr pilot` after the producer recovers",
        ] {
            assert!(failed.contains(expected), "{failed}");
        }
        for banned in [
            "withholds them again",
            "no repair attempt applies",
            "RIPR_PILOT_SEAM_BUDGET",
            "declined_rust_files",
        ] {
            assert!(!failed.contains(banned), "{failed}");
        }
        let mixed = pilot_withheld_message(
            3,
            Some(PilotRepoExposureLimits {
                seam_limit_applied: true,
                declined_files: true,
                evidence_failed: true,
            }),
        );
        for expected in [
            "producer_failure",
            "RIPR_PILOT_SEAM_BUDGET",
            "declined_rust_files",
        ] {
            assert!(mixed.contains(expected), "{mixed}");
        }
        assert!(!mixed.contains("withholds them again"), "{mixed}");
    }

    use super::*;
    use crate::app::repair_attempt::diverged_head_recovery;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    /// #11395: a root with no Cargo.toml and no source is not something
    /// `ripr pilot` will inspect, so status must not recommend it. The positive
    /// control (a Cargo.toml root) still gets the pilot command.
    #[test]
    fn status_does_not_recommend_pilot_where_pilot_refuses() -> Result<(), String> {
        let empty = unique_agent_status_test_dir("no-workspace");
        write_file(&empty.join("README.md"), "hi\n")?;
        let report = build_agent_status_report(&empty, Path::new("."));
        assert!(report.next_command.is_none(), "{:?}", report.next_command);
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "no_workspace_to_inspect")
            .ok_or_else(|| "expected a no_workspace_to_inspect warning".to_string())?;
        assert!(
            warning.message.contains("ripr doctor"),
            "{}",
            warning.message
        );
        assert!(warning.message.contains("--root"), "{}", warning.message);
        // The suggested doctor command is bound to the selected root (a root
        // with a space is shell-quoted), not left to default to `.`.
        let spaced = unique_agent_status_test_dir("no workspace spaced");
        write_file(&spaced.join("README.md"), "hi\n")?;
        let spaced_display = spaced.to_string_lossy().into_owned();
        let report = build_agent_status_report(&spaced, &spaced);
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "no_workspace_to_inspect")
            .ok_or_else(|| "expected a warning for the spaced root".to_string())?;
        assert!(
            warning.message.contains(&format!(
                "`ripr doctor --root {}`",
                shell_arg(&crate::agent::loop_commands::bound_root(&spaced_display))
            )),
            "{}",
            warning.message
        );
        assert!(
            shell_arg(&spaced_display).starts_with(['\'', '"']),
            "the spaced root must be quoted: {spaced_display}"
        );
        std::fs::remove_dir_all(&spaced).map_err(|err| format!("remove: {err}"))?;

        let cargo = unique_agent_status_test_dir("with-cargo");
        write_file(&cargo.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
        let report = build_agent_status_report(&cargo, Path::new("."));
        let next = report
            .next_command
            .as_ref()
            .ok_or_else(|| "a Cargo workspace keeps the pilot route".to_string())?;
        assert_eq!(next.step, "select_seam");
        assert!(
            !report
                .warnings
                .iter()
                .any(|warning| warning.kind == "no_workspace_to_inspect")
        );
        std::fs::remove_dir_all(&empty).map_err(|err| format!("remove: {err}"))?;
        std::fs::remove_dir_all(&cargo).map_err(|err| format!("remove: {err}"))?;
        Ok(())
    }

    /// #13624: a named and a pathless (refused name) unreadable-path
    /// limitation are both detected by category, and neither reads as a failed
    /// evidence pass or a "rerun pilot" recommendation.
    #[test]
    fn pilot_unreadable_paths_detects_named_and_pathless_entries() -> Result<(), String> {
        let root = unique_agent_status_test_dir("unreadable-paths");
        let summary = |limitations: &str| {
            format!(
                r#"{{"status":"complete","top_actionable_seams":[],"next":{{"repair_command":null}},"inventory_evidence_limitations":[{limitations}]}}"#
            )
        };
        let named = r#"{"category":"language_scope_unsupported","path":"src/locked"}"#;
        let pathless = r#"{"category":"language_scope_unsupported"}"#;
        let other = r#"{"category":"producer_failure"}"#;
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &summary(&format!("{named},{pathless}")),
        )?;
        let (total, paths) = pilot_unreadable_paths(&root).ok_or("both entries must match")?;
        let message = pilot_unreadable_paths_message(total, &paths);
        assert_eq!((total, paths.clone()), (2, vec!["src/locked".to_string()]));
        assert!(
            message.contains("src/locked, 1 path(s) whose name could not be shown"),
            "{message}"
        );
        assert!(message.contains("restore read access"), "{message}");
        assert!(!message.contains("transient"), "{message}");
        write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &summary(pathless))?;
        let (total, paths) = pilot_unreadable_paths(&root).ok_or("pathless must match")?;
        assert_eq!((total, paths.len()), (1, 0));
        assert!(pilot_unreadable_paths_message(total, &paths).contains("1 path(s) whose name"));
        write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &summary(other))?;
        assert!(pilot_unreadable_paths(&root).is_none());
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove: {err}"))?;
        Ok(())
    }

    fn unique_agent_status_test_dir(label: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "ripr-agent-status-{label}-{}-{stamp}",
            std::process::id()
        ))
    }

    fn write_file(path: &Path, text: &str) -> Result<(), String> {
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).map_err(|err| format!("create parent: {err}"))?;
        }
        std::fs::write(path, text).map_err(|err| format!("write {}: {err}", path.display()))
    }

    fn artifact(name: &str, present: bool, modified: Option<SystemTime>) -> AgentStatusArtifact {
        AgentStatusArtifact {
            name: name.to_string(),
            label: name.replace('_', " "),
            path: format!("target/ripr/{name}.json"),
            present,
            bytes: Some(1),
            modified,
        }
    }

    /// #4287: `pilot_select_command` binds its root once, so a raw root and an
    /// already bound root render the same command and the pilot directory is
    /// anchored exactly once under the bound root.
    #[test]
    fn pilot_select_command_binds_raw_and_bound_roots_once() {
        let bound = bound_root(".");
        let command = pilot_select_command(&bound);
        assert_eq!(pilot_select_command("."), command);
        assert_eq!(pilot_select_command(&bound_root(&bound)), command);
        assert_eq!(
            command,
            format!(
                "ripr pilot --root {} --out {}",
                shell_arg(&bound),
                shell_arg(&format!("{bound}/target/ripr/pilot"))
            )
        );
        assert_eq!(command.matches("target/ripr/pilot").count(), 1, "{command}");
    }

    #[test]
    fn agent_status_reports_missing_artifacts_and_next_commands() -> Result<(), String> {
        let root = unique_agent_status_test_dir("missing");
        // #11395: status withholds the pilot route for a root pilot would refuse.
        write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;

        let report = build_agent_status_report(&root, Path::new("."));
        let rendered = render_agent_status_json(&report)?;
        let value: Value =
            serde_json::from_str(&rendered).map_err(|err| format!("parse status JSON: {err}"))?;

        assert_eq!(value["schema_version"], AGENT_STATUS_SCHEMA_VERSION);
        assert_eq!(value["status"], "incomplete");
        assert_eq!(value["seam"], Value::Null);
        assert_eq!(value["artifacts"].as_array().map(Vec::len), Some(7));
        // No repair attempt is present, so the legacy artifact loop is the
        // active mode and every workflow artifact is required
        // (docs/LEARNINGS.md, 2026-07-25 false-confidence gates).
        let artifacts = value["artifacts"]
            .as_array()
            .ok_or_else(|| "status JSON must carry an artifacts array".to_string())?;
        for artifact in artifacts {
            assert_eq!(
                artifact["required"], true,
                "legacy loop must require `{}`",
                artifact["name"]
            );
        }
        assert_eq!(value["missing_commands"].as_array().map(Vec::len), Some(7));
        assert_eq!(value["repair_attempts"], serde_json::json!([]));
        // A fresh workspace knows no seam and has no workflow directory, so the
        // next command is the product route that selects a seam, not a
        // redirect into `target/ripr/workflow/` (#3906).
        assert_eq!(value["next_command"]["step"], "select_seam");
        assert_eq!(
            value["next_command"]["command"],
            pilot_select_command(&bound_root("."))
        );

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #13244: `missing_commands[]` entries whose command embeds the
    /// unresolved `<seam-id>` placeholder (no seam could be recovered) carry
    /// `requires_substitution: true` in the JSON surface, so a blind-executing
    /// agent can filter template commands mechanically instead of parsing
    /// angle brackets out of the command string. Ready-to-run entries carry
    /// no marker, and the fresh-workspace `next_command` routes to pilot
    /// (`select_seam`), never a template.
    #[test]
    fn agent_status_marks_unresolved_seam_command_templates() -> Result<(), String> {
        let root = unique_agent_status_test_dir("template-marker");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;

        let report = build_agent_status_report(&root, Path::new("."));
        let rendered = render_agent_status_json(&report)?;
        let value: Value =
            serde_json::from_str(&rendered).map_err(|err| format!("parse status JSON: {err}"))?;

        let commands = value["missing_commands"]
            .as_array()
            .ok_or_else(|| "status JSON must carry a missing_commands array".to_string())?;
        assert_eq!(commands.len(), 7);
        let mut marked = 0;
        for entry in commands {
            let command = entry["command"]
                .as_str()
                .ok_or_else(|| "missing_commands entry must carry a command string".to_string())?;
            if command.contains(UNRESOLVED_SEAM_ID_PLACEHOLDER) {
                assert_eq!(
                    entry["requires_substitution"], true,
                    "placeholder command must be marked non-executable: {command}"
                );
                marked += 1;
            } else {
                assert!(
                    entry.get("requires_substitution").is_none(),
                    "ready-to-run command must not carry the marker: {command}"
                );
            }
        }
        // Only the seam-bound steps (packet, brief, receipt) embed the
        // placeholder when no seam is known.
        assert_eq!(marked, 3, "unexpected marked set:\n{rendered}");
        // The mechanical consumer filter: entries without the marker are
        // exactly the executable ones.
        let executable = commands
            .iter()
            .filter(|entry| entry.get("requires_substitution") != Some(&serde_json::json!(true)))
            .count();
        assert_eq!(executable, 4, "unexpected executable set:\n{rendered}");
        assert!(
            value["next_command"].get("requires_substitution").is_none(),
            "the pilot select route must stay unmarked:\n{rendered}"
        );

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #13244: the marker tracks the unresolved `<seam-id>` placeholder on the
    /// DTO itself, and the JSON renderer emits it only for template commands,
    /// so every surface rendering `AgentStatusCommand` agrees.
    #[test]
    fn agent_status_command_json_marks_templates_only() {
        let template = AgentStatusCommand {
            step: "agent_packet".to_string(),
            artifact: WORKFLOW_AGENT_PACKET_ARTIFACT.to_string(),
            reason: "agent packet artifact is missing".to_string(),
            command: "ripr agent packet --root . --seam-id \"<seam-id>\" --json > out".to_string(),
        };
        assert!(template.requires_substitution());
        assert_eq!(
            agent_status_command_json(&template)["requires_substitution"],
            true
        );
        let ready = AgentStatusCommand {
            command: "ripr agent packet --root . --seam-id 67fc764ba37d77bd --json > out"
                .to_string(),
            ..template
        };
        assert!(!ready.requires_substitution());
        assert!(
            agent_status_command_json(&ready)
                .get("requires_substitution")
                .is_none()
        );
    }

    /// The artifact `required` flags must claim no more than the active loop
    /// mode enforces (docs/LEARNINGS.md, 2026-07-25 false-confidence gates).
    /// With no repair attempt present the legacy artifact loop is active and
    /// requires every workflow artifact; with a trusted repair attempt
    /// present the attempt authority supersedes the repository-global
    /// projections (docs/REPAIR_ATTEMPT.md, "Durable location" and
    /// "Compatibility outputs"), so none of them is required.
    #[test]
    fn agent_status_artifact_required_flags_follow_the_enforced_loop_mode() -> Result<(), String> {
        let root = unique_agent_status_test_dir("required-flags-repair");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        write_file(&root.join("README.md"), "# test\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        prepare_attempt_fixture(&root, "seam:status-honesty")?;

        let report = build_agent_status_report(&root, &root);
        assert_eq!(
            report.repair_attempts.len(),
            1,
            "the prepared attempt must be the active loop mode"
        );
        let rendered = render_agent_status_json(&report)?;
        let value: Value =
            serde_json::from_str(&rendered).map_err(|err| format!("parse status JSON: {err}"))?;
        let artifacts = value["artifacts"]
            .as_array()
            .ok_or_else(|| "status JSON must carry an artifacts array".to_string())?;
        for artifact in artifacts {
            assert_eq!(
                artifact["required"], false,
                "repair loop must not require the superseded projection `{}`",
                artifact["name"]
            );
        }

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// Status consumes the same store resolver as before/after. An attempt in
    /// an explicit store is invisible to the default store, and a missing
    /// explicit store does not fall back to the default inventory.
    #[test]
    fn agent_status_reads_only_the_selected_store() -> Result<(), String> {
        let root = unique_agent_status_test_dir("selected-store");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        write_file(&root.join("README.md"), "# test\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        let alt = Path::new("target/ripr/alt-attempts");
        prepare_attempt_fixture_in(&root, "seam:explicit-store", Some(alt))?;

        let default_report = build_agent_status_report(&root, &root);
        if !default_report.repair_attempts.is_empty() {
            let _ = std::fs::remove_dir_all(&root);
            return Err(format!(
                "default status saw explicit-store attempts: {:?}",
                default_report.repair_attempts
            ));
        }

        let explicit_report = build_agent_status_report_from(&root, &root, Some(alt));
        if explicit_report.repair_attempts.len() != 1 {
            let _ = std::fs::remove_dir_all(&root);
            return Err(format!(
                "explicit status missed the prepared attempt: {:?}",
                explicit_report.repair_attempts
            ));
        }
        let attempt = &explicit_report.repair_attempts[0];
        if !attempt.manifest.starts_with("target/ripr/alt-attempts/")
            || attempt.manifest.contains(REPAIR_ATTEMPT_DIRECTORY)
        {
            let _ = std::fs::remove_dir_all(&root);
            return Err(format!(
                "status projected the default store path for an explicit attempt: {}",
                attempt.manifest
            ));
        }
        let restart = explicit_report
            .next_command
            .as_ref()
            .map(|command| command.command.as_str())
            .or(attempt.command.as_deref())
            .unwrap_or("");
        if !restart.contains("--store") || !restart.contains("target/ripr/alt-attempts") {
            let _ = std::fs::remove_dir_all(&root);
            return Err(format!(
                "explicit status follow-up lost --store: restart={restart:?} next={:?}",
                explicit_report.next_command
            ));
        }

        let missing = Path::new("target/ripr/missing-store");
        let missing_report = build_agent_status_report_from(&root, &root, Some(missing));
        let warned = missing_report.warnings.iter().any(|warning| {
            warning.kind == "repair_attempt_unreadable"
                && warning.message.contains("does not fall back")
        });
        if !missing_report.repair_attempts.is_empty() || !warned {
            let _ = std::fs::remove_dir_all(&root);
            return Err(format!(
                "missing explicit store fell back or stayed silent: attempts={:?} warnings={:?}",
                missing_report.repair_attempts, missing_report.warnings
            ));
        }

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// The #4798 exact-attempt surface: a fresh process selects one attempt
    /// by ID and gets its typed state, currentness, and the exact after
    /// command the before phase retained — never a newest/first guess and
    /// never state inferred from prose.
    #[test]
    fn agent_attempt_status_selects_and_resumes_an_awaiting_attempt() -> Result<(), String> {
        let root = unique_agent_status_test_dir("attempt-status-resume");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let result = (|| {
            run_git(&root, &["init"])?;
            run_git(
                &root,
                &["config", "user.email", "ripr-test@example.invalid"],
            )?;
            run_git(&root, &["config", "user.name", "RIPR Test"])?;
            write_file(&root.join("README.md"), "# test\n")?;
            run_git(&root, &["add", "."])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
            prepare_attempt_fixture(&root, "seam:attempt-resume")?;
            let attempt_id = only_attempt_id(&root, None)?;

            let report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
            if report.attempt.status_class != "awaiting_edit"
                || report.attempt.state != Some("awaiting_edit")
                || report.attempt.head_current != Some(true)
                || report.attempt.currentness != "current"
            {
                return Err(format!("unexpected attempt status: {:?}", report.attempt));
            }
            let next = report.next_action.as_ref().ok_or_else(|| {
                "an awaiting attempt must name its retained after command".to_string()
            })?;
            if next.step != "repair_attempt_after"
                || !next.command.starts_with("ripr continue --root ")
                || !next.command.contains("--attempt")
                || !next.command.contains(attempt_id.as_str())
                || next.command.contains("--phase after")
            {
                return Err(format!(
                    "next action must name ordinary `ripr continue`, not `--phase after`: {next:?}"
                ));
            }

            let rendered = render_agent_attempt_status_json(&report)?;
            let again = render_agent_attempt_status_json(&report)?;
            if rendered != again {
                return Err("attempt status JSON was not byte-stable across reads".to_string());
            }
            let value: Value = serde_json::from_str(&rendered)
                .map_err(|err| format!("parse attempt status JSON: {err}"))?;
            if value["schema_version"] != AGENT_ATTEMPT_STATUS_SCHEMA_VERSION
                || value["kind"] != "agent_attempt_status"
            {
                return Err(format!("attempt status JSON lost its envelope: {value}"));
            }
            if value["attempt"]["status_class"] != "awaiting_edit"
                || value["attempt"]["attempt_id"] != attempt_id.as_str()
                || value["attempt"]["currentness"] != "current"
            {
                return Err(format!("attempt JSON disagreed with the DTO: {value}"));
            }
            if value["next_action"]["command"] != next.command {
                return Err(format!("JSON next action diverged from the DTO: {value}"));
            }
            if !report
                .claim_boundary
                .iter()
                .any(|claim| claim.contains("read-only"))
            {
                return Err(format!(
                    "attempt status omitted its read-only claim boundary: {:?}",
                    report.claim_boundary
                ));
            }
            let markdown = render_agent_attempt_status_markdown(&report);
            if !markdown.contains("awaiting_edit") || !markdown.contains(&next.command) {
                return Err(format!(
                    "markdown rendering dropped the typed state or command:\n{markdown}"
                ));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// An empty store is not a generic clean result and not an opaque error:
    /// selecting an attempt that is not there is the typed
    /// `corrupt_or_unavailable` result naming the missing manifest.
    #[test]
    fn agent_attempt_status_types_a_missing_attempt_instead_of_erroring() -> Result<(), String> {
        let root = unique_agent_status_test_dir("attempt-status-missing");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let result = (|| {
            run_git(&root, &["init"])?;
            run_git(
                &root,
                &["config", "user.email", "ripr-test@example.invalid"],
            )?;
            run_git(&root, &["config", "user.name", "RIPR Test"])?;
            write_file(&root.join("README.md"), "# test\n")?;
            run_git(&root, &["add", "."])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
            let attempt_id =
                RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567".to_string())?;

            let report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
            if report.attempt.status_class != "corrupt_or_unavailable" {
                return Err(format!(
                    "missing attempt was not typed corrupt_or_unavailable: {:?}",
                    report.attempt
                ));
            }
            let reason = report.attempt.unreadable_reason.as_deref().ok_or_else(|| {
                "corrupt_or_unavailable must name why the attempt was refused".to_string()
            })?;
            if !reason.contains("not found") {
                return Err(format!("missing-attempt reason was opaque: {reason}"));
            }
            if report.next_action.is_some() || report.attempt.receipt.is_some() {
                return Err(format!(
                    "a missing attempt invented action or receipt: {:?}",
                    report.attempt
                ));
            }
            let rendered = render_agent_attempt_status_json(&report)?;
            let value: Value = serde_json::from_str(&rendered)
                .map_err(|err| format!("parse attempt status JSON: {err}"))?;
            if value["attempt"]["status_class"] != "corrupt_or_unavailable" {
                return Err(format!("JSON dropped the corrupt class: {value}"));
            }
            // #15903: the human status still invents no restart, but it no
            // longer ends in a dead end: it names the one command that reads
            // the current state without trusting the unreadable attempt.
            let human = render_agent_attempt_status_markdown(&report);
            let recheck = format!("ripr check --root {}", shell_arg(&report.root));
            if !human.contains(&recheck) || !human.contains("cannot produce a receipt") {
                return Err(format!(
                    "unreadable attempt status named no way forward:\n{human}"
                ));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// Exact selection consumes the same typed store resolver as the
    /// inventory: an attempt in an explicit store is `corrupt_or_unavailable`
    /// through the default store (never silently resolved), and resumable
    /// through its own store with the `--store` flag repeated on the next
    /// command.
    #[test]
    fn agent_attempt_status_uses_only_the_selected_store() -> Result<(), String> {
        let root = unique_agent_status_test_dir("attempt-status-store");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let result = (|| {
            run_git(&root, &["init"])?;
            run_git(
                &root,
                &["config", "user.email", "ripr-test@example.invalid"],
            )?;
            run_git(&root, &["config", "user.name", "RIPR Test"])?;
            write_file(&root.join("README.md"), "# test\n")?;
            run_git(&root, &["add", "."])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
            let alt = Path::new("target/ripr/alt-attempts");
            prepare_attempt_fixture_in(&root, "seam:attempt-explicit", Some(alt))?;
            let attempt_id = only_attempt_id(&root, Some(alt))?;

            let default_report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
            if default_report.attempt.status_class != "corrupt_or_unavailable" {
                return Err(format!(
                    "default store resolved an explicit-store attempt: {:?}",
                    default_report.attempt
                ));
            }

            let explicit = build_agent_attempt_status(&root, &root, Some(alt), &attempt_id)?;
            if explicit.attempt.status_class != "awaiting_edit"
                || explicit.store.location_class != "explicit_repository"
                || explicit.store.locator != "target/ripr/alt-attempts"
            {
                return Err(format!(
                    "explicit selection lost the typed store identity: {:?}",
                    explicit
                ));
            }
            let next = explicit.next_action.as_ref().ok_or_else(|| {
                "an awaiting explicit-store attempt must name its after command".to_string()
            })?;
            if !next.command.contains("--store") || !next.command.contains("alt-attempts") {
                return Err(format!(
                    "explicit-store resume lost the --store flag: {next:?}"
                ));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// A resumed attempt never receives stronger state than its evidence:
    /// once HEAD moves off the attempt's prepared head, the class is `stale`
    /// with a recovery action, not `awaiting_edit`.
    #[test]
    fn agent_attempt_status_never_claims_resumable_past_a_moved_head() -> Result<(), String> {
        let root = unique_agent_status_test_dir("attempt-status-stale");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let result = (|| {
            run_git(&root, &["init"])?;
            run_git(
                &root,
                &["config", "user.email", "ripr-test@example.invalid"],
            )?;
            run_git(&root, &["config", "user.name", "RIPR Test"])?;
            write_file(&root.join("README.md"), "# test\n")?;
            run_git(&root, &["add", "."])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
            prepare_attempt_fixture(&root, "seam:attempt-stale")?;
            let attempt_id = only_attempt_id(&root, None)?;
            run_git(
                &root,
                &[
                    "commit",
                    "--amend",
                    "--allow-empty",
                    "--no-gpg-sign",
                    "-m",
                    "rewritten history",
                ],
            )?;

            let report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
            if report.attempt.status_class != "stale"
                || report.attempt.head_current != Some(false)
                || report.attempt.currentness != "historical"
            {
                return Err(format!(
                    "moved-head attempt kept too strong a state: {:?}",
                    report.attempt
                ));
            }
            let next = report
                .next_action
                .as_ref()
                .ok_or_else(|| "a stale attempt must name its recovery action".to_string())?;
            if next.step != "repair_attempt_before" || !next.command.contains("--phase before") {
                return Err(format!("stale recovery was not a restart: {next:?}"));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// #9103 (RIPR-SPEC-0311): a gap-bound attempt's recovery and restart text
    /// names `--gap-id`/`--base`, never a `--seam-id`, and the Rust seam gate
    /// does not withhold it.
    #[test]
    fn gap_bound_attempt_status_recovers_with_a_gap_start_not_a_seam_id() -> Result<(), String> {
        use crate::app::repair_attempt::{
            BeforeArtifactSource, BeforeRepairAttemptIdentity, BeginRepairAttemptOptions,
            RepairAttemptGapBinding, begin_gap_bound_repair_attempt_with_identity,
            edit_cage_policy_from_packet, write_edit_cage_baseline,
        };
        const GAP: &str = "gap:typescript:typescript_preview:1a2b3c4d";
        let root = unique_agent_status_test_dir("gap-bound-status");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let result = (|| {
            run_git(&root, &["init"])?;
            run_git(
                &root,
                &["config", "user.email", "ripr-test@example.invalid"],
            )?;
            run_git(&root, &["config", "user.name", "RIPR Test"])?;
            write_file(&root.join("README.md"), "# test\n")?;
            run_git(&root, &["add", "."])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
            let workflow = root.join("target/ripr/workflow");
            std::fs::create_dir_all(&workflow)
                .map_err(|err| format!("create {}: {err}", workflow.display()))?;
            let before = workflow.join("before.check-findings.json");
            let packet = workflow.join("gap-repair-packet.json");
            let baseline = workflow.join("attempt-baseline.json");
            write_file(&before, "{}\n")?;
            let packet_text = serde_json::json!({
                "packets": [{
                    "seam_id": GAP,
                    "allowed_edit_surface": ["test/pricing.test.ts"],
                    "forbidden_files": ["src/pricing.ts"]
                }]
            })
            .to_string();
            write_file(&packet, &packet_text)?;
            let policy = edit_cage_policy_from_packet(&packet_text, GAP)?;
            write_edit_cage_baseline(&root, &baseline, &policy)?;
            let identity = BeforeRepairAttemptIdentity::prepare(&root, GAP)?;
            begin_gap_bound_repair_attempt_with_identity(
                BeginRepairAttemptOptions {
                    root: &root,
                    root_argument: &root,
                    seam_id: GAP,
                    sources: &[
                        BeforeArtifactSource {
                            role: "before_check_findings",
                            path: &before,
                        },
                        BeforeArtifactSource {
                            role: "agent_packet",
                            path: &packet,
                        },
                        BeforeArtifactSource {
                            role: "edit_cage_baseline",
                            path: &baseline,
                        },
                    ],
                    expected_repository_head: None,
                    next_command_suffix: None,
                    store: None,
                },
                &identity,
                RepairAttemptGapBinding {
                    base: "HEAD~1".to_string(),
                    base_commit: Some("b".repeat(40)),
                },
            )?;
            let attempt_id = only_attempt_id(&root, None)?;
            run_git(
                &root,
                &[
                    "commit",
                    "--amend",
                    "--allow-empty",
                    "--no-gpg-sign",
                    "-m",
                    "rewritten history",
                ],
            )?;

            let report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
            let next = report
                .next_action
                .as_ref()
                .ok_or_else(|| "a stale gap-bound attempt must name a recovery".to_string())?;
            if next.step != "repair_attempt_before"
                || !next
                    .command
                    .contains(&format!("--gap-id {GAP} --base {}", shell_arg("HEAD~1")))
                || !next.command.ends_with("--phase before")
                || next.command.contains("--seam-id")
            {
                return Err(format!("gap-bound recovery is not a gap start: {next:?}"));
            }
            let inventory = render_agent_status_json(&build_agent_status_report(&root, &root))?;
            // The attempt's own routes (next command, per-attempt command and
            // the reasons) never name `--seam-id`; the legacy-artifact loop's
            // missing-artifact placeholders are a separate projection.
            let document: serde_json::Value =
                serde_json::from_str(&inventory).map_err(|error| error.to_string())?;
            let attempt_routes = [
                document["next_command"].to_string(),
                document["repair_attempts"].to_string(),
                document["seam"].to_string(),
            ]
            .join("\n");
            if attempt_routes.contains("--seam-id") {
                return Err(format!("attempt routes leak --seam-id:\n{attempt_routes}"));
            }
            // The inventory is JSON text, so match the JSON-escaped spelling:
            // on Windows `shell_arg` double-quotes `HEAD~1`, which JSON
            // writes as `\"HEAD~1\"` (#9272).
            let gap_start =
                serde_json::to_string(&format!("--gap-id {GAP} --base {}", shell_arg("HEAD~1")))
                    .map_err(|error| error.to_string())?;
            let gap_start = gap_start.trim_matches('"');
            if !inventory.contains(gap_start) {
                return Err(format!("inventory status names no gap start:\n{inventory}"));
            }
            // The seam-inventory gate has no verdict on a gap subject, while
            // it still refuses a seam it cannot find.
            let gate = RepairStartGate::preloaded(&root, Vec::new());
            if gate.check(GAP).is_some() || gate.check("seam:missing").is_none() {
                return Err(
                    "the seam gate must pass a gap subject and refuse a missing seam".to_string(),
                );
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// #9103: a gap-bound attempt at its current head and still awaiting the
    /// edit names the executable gap-bound `--phase after` continuation
    /// (C2b), never a seam-bound command.
    #[test]
    fn current_gap_bound_attempt_status_offers_the_executable_continuation() -> Result<(), String> {
        use crate::app::repair_attempt::{
            BeforeArtifactSource, BeforeRepairAttemptIdentity, BeginRepairAttemptOptions,
            RepairAttemptGapBinding, begin_gap_bound_repair_attempt_with_identity,
            edit_cage_policy_from_packet, write_edit_cage_baseline,
        };
        const GAP: &str = "gap:typescript:typescript_preview:1a2b3c4d";
        let root = unique_agent_status_test_dir("gap-bound-current-status");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let result = (|| {
            run_git(&root, &["init"])?;
            run_git(
                &root,
                &["config", "user.email", "ripr-test@example.invalid"],
            )?;
            run_git(&root, &["config", "user.name", "RIPR Test"])?;
            write_file(&root.join("README.md"), "# test\n")?;
            run_git(&root, &["add", "."])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
            let workflow = root.join("target/ripr/workflow");
            std::fs::create_dir_all(&workflow)
                .map_err(|err| format!("create {}: {err}", workflow.display()))?;
            let before = workflow.join("before.check-findings.json");
            let packet = workflow.join("gap-repair-packet.json");
            let baseline = workflow.join("attempt-baseline.json");
            write_file(&before, "{}\n")?;
            let packet_text = serde_json::json!({
                "packets": [{
                    "seam_id": GAP,
                    "allowed_edit_surface": ["test/pricing.test.ts"],
                    "forbidden_files": ["src/pricing.ts"]
                }]
            })
            .to_string();
            write_file(&packet, &packet_text)?;
            let policy = edit_cage_policy_from_packet(&packet_text, GAP)?;
            write_edit_cage_baseline(&root, &baseline, &policy)?;
            let identity = BeforeRepairAttemptIdentity::prepare(&root, GAP)?;
            begin_gap_bound_repair_attempt_with_identity(
                BeginRepairAttemptOptions {
                    root: &root,
                    root_argument: &root,
                    seam_id: GAP,
                    sources: &[
                        BeforeArtifactSource {
                            role: "before_check_findings",
                            path: &before,
                        },
                        BeforeArtifactSource {
                            role: "agent_packet",
                            path: &packet,
                        },
                        BeforeArtifactSource {
                            role: "edit_cage_baseline",
                            path: &baseline,
                        },
                    ],
                    expected_repository_head: None,
                    next_command_suffix: None,
                    store: None,
                },
                &identity,
                RepairAttemptGapBinding {
                    base: "HEAD~1".to_string(),
                    base_commit: Some("b".repeat(40)),
                },
            )?;
            let attempt_id = only_attempt_id(&root, None)?;
            let attempt_report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
            let attempt_command = attempt_report
                .next_action
                .as_ref()
                .map(|next| next.command.clone())
                .unwrap_or_default();
            // The gap-bound after phase is executable, so the ordinary
            // continuation is offered; no seam-bound start is.
            if !attempt_command.contains("--attempt") || attempt_command.contains("--seam-id") {
                return Err(format!(
                    "attempt status offers no gap-bound continuation: {attempt_command}"
                ));
            }
            let rendered = render_agent_status_json(&build_agent_status_report(&root, &root))?;
            if !rendered.contains("\"resumable\"") {
                return Err(format!("the attempt must be resumable:\n{rendered}"));
            }
            if rendered.contains(&format!("--seam-id {GAP}")) {
                return Err(format!("status names a seam start for a gap:\n{rendered}"));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// #9103: a C2a-era gap marker (no recorded base commit) is readable, and
    /// status names a fresh gap-bound start, never an `--phase after` its
    /// run would refuse and never a re-resolution of the symbolic base.
    #[test]
    fn legacy_gap_bound_attempt_status_names_a_fresh_start_not_an_after_phase() -> Result<(), String>
    {
        use crate::app::repair_attempt::{
            BeforeArtifactSource, BeforeRepairAttemptIdentity, BeginRepairAttemptOptions,
            RepairAttemptGapBinding, begin_gap_bound_repair_attempt_with_identity,
            edit_cage_policy_from_packet, write_edit_cage_baseline,
        };
        const GAP: &str = "gap:typescript:typescript_preview:1a2b3c4d";
        let root = unique_agent_status_test_dir("gap-bound-legacy-status");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let result = (|| {
            run_git(&root, &["init"])?;
            run_git(
                &root,
                &["config", "user.email", "ripr-test@example.invalid"],
            )?;
            run_git(&root, &["config", "user.name", "RIPR Test"])?;
            write_file(&root.join("README.md"), "# test\n")?;
            run_git(&root, &["add", "."])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
            let workflow = root.join("target/ripr/workflow");
            std::fs::create_dir_all(&workflow)
                .map_err(|err| format!("create {}: {err}", workflow.display()))?;
            let before = workflow.join("before.check-findings.json");
            let packet = workflow.join("gap-repair-packet.json");
            let baseline = workflow.join("attempt-baseline.json");
            write_file(&before, "{}\n")?;
            let packet_text = serde_json::json!({
                "packets": [{
                    "seam_id": GAP,
                    "allowed_edit_surface": ["test/pricing.test.ts"],
                    "forbidden_files": ["src/pricing.ts"]
                }]
            })
            .to_string();
            write_file(&packet, &packet_text)?;
            let policy = edit_cage_policy_from_packet(&packet_text, GAP)?;
            write_edit_cage_baseline(&root, &baseline, &policy)?;
            let identity = BeforeRepairAttemptIdentity::prepare(&root, GAP)?;
            begin_gap_bound_repair_attempt_with_identity(
                BeginRepairAttemptOptions {
                    root: &root,
                    root_argument: &root,
                    seam_id: GAP,
                    sources: &[
                        BeforeArtifactSource {
                            role: "before_check_findings",
                            path: &before,
                        },
                        BeforeArtifactSource {
                            role: "agent_packet",
                            path: &packet,
                        },
                        BeforeArtifactSource {
                            role: "edit_cage_baseline",
                            path: &baseline,
                        },
                    ],
                    expected_repository_head: None,
                    next_command_suffix: None,
                    store: None,
                },
                &identity,
                RepairAttemptGapBinding {
                    base: "HEAD~1".to_string(),
                    base_commit: None,
                },
            )?;
            let attempt_id = only_attempt_id(&root, None)?;
            let attempt_report = build_agent_attempt_status(&root, &root, None, &attempt_id)?;
            let attempt_command = attempt_report
                .next_action
                .as_ref()
                .map(|next| next.command.clone())
                .unwrap_or_default();
            let report = build_agent_status_report(&root, &root);
            let rendered = render_agent_status_json(&report)?;
            if attempt_command.contains("--phase after")
                || attempt_command.contains("--seam-id")
                || !attempt_command.contains(&format!("--gap-id {GAP} --base"))
                || !attempt_command.ends_with("--phase before")
            {
                return Err(format!(
                    "legacy attempt status is not a fresh gap start: {attempt_command}\n{rendered}"
                ));
            }
            if rendered.contains("corrupt_or_unavailable") || rendered.contains("\"resumable\"") {
                return Err(format!(
                    "legacy attempt must be readable and not resumable:\n{rendered}"
                ));
            }
            if !rendered.contains("did not record the immutable base commit") {
                return Err(format!("status omits the legacy explanation:\n{rendered}"));
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// Normalized JSON is byte-stable: rendering the same report twice, and
    /// the inventory discovery document across repeated reads of the same
    /// store, produces identical bytes (the inventory is ordered by attempt
    /// identity, so directory traversal order cannot leak into output).
    #[test]
    fn agent_attempt_status_renders_byte_stable_across_repeated_reads() -> Result<(), String> {
        let root = unique_agent_status_test_dir("attempt-status-stable");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let result = (|| {
            run_git(&root, &["init"])?;
            run_git(
                &root,
                &["config", "user.email", "ripr-test@example.invalid"],
            )?;
            run_git(&root, &["config", "user.name", "RIPR Test"])?;
            write_file(&root.join("README.md"), "# test\n")?;
            run_git(&root, &["add", "."])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
            prepare_attempt_fixture(&root, "seam:stable-a")?;
            prepare_attempt_fixture(&root, "seam:stable-b")?;

            let inventory_first =
                render_agent_status_json(&build_agent_status_report(&root, &root))?;
            let inventory_second =
                render_agent_status_json(&build_agent_status_report(&root, &root))?;
            if inventory_first != inventory_second {
                return Err("inventory status JSON was not byte-stable across reads".to_string());
            }
            for entry in inventory_repair_attempts_from(&root, None)? {
                let RepairAttemptInventoryEntry::Valid(manifest) = entry else {
                    return Err("a fixture attempt was refused".to_string());
                };
                let report =
                    build_agent_attempt_status(&root, &root, None, &manifest.repair_attempt_id)?;
                let first = render_agent_attempt_status_json(&report)?;
                let second = render_agent_attempt_status_json(&report)?;
                if first != second {
                    return Err(format!(
                        "attempt status JSON was not byte-stable for {}",
                        manifest.repair_attempt_id.as_str()
                    ));
                }
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// The published status-class vocabulary stays distinct and matches the
    /// spec document, so a refactor cannot silently merge two classes.
    #[test]
    fn agent_attempt_status_classes_are_distinct_and_documented() {
        let mut sorted = ATTEMPT_STATUS_CLASSES.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(
            sorted.len(),
            ATTEMPT_STATUS_CLASSES.len(),
            "status classes must not contain duplicates"
        );
        for required in [
            "awaiting_edit",
            "prepared",
            "finished_current",
            "finished_historical",
            "stale",
            "incomparable",
            "failed",
            "limited",
            "corrupt_or_unavailable",
            "legacy_compatibility_only",
        ] {
            assert!(
                ATTEMPT_STATUS_CLASSES.contains(&required),
                "status class `{required}` left the vocabulary"
            );
        }
    }

    /// Every artifact status reports on must carry an explicit classification
    /// for the repair-attempt loop mode, so a newly added artifact cannot
    /// silently inherit an all-`true` or all-`false` claim.
    #[test]
    fn agent_status_every_artifact_has_a_loop_mode_classification() {
        let reported = ARTIFACTS
            .iter()
            .map(|artifact| artifact.name)
            .collect::<Vec<_>>();
        assert_eq!(
            REPAIR_ATTEMPT_SUPERSEDED_ARTIFACTS, reported,
            "each reported artifact needs an explicit active-loop classification"
        );
    }

    /// Reading the workflow receipt must distinguish a missing file from a
    /// malformed one: they are different facts, and only the second makes the
    /// receipt's content unreachable.
    #[test]
    fn agent_status_receipt_read_distinguishes_missing_from_malformed() -> Result<(), String> {
        let root = unique_agent_status_test_dir("receipt-read");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;

        assert_eq!(
            read_workflow_receipt(&root),
            WorkflowReceiptRead::Missing,
            "no receipt file must read as missing"
        );

        write_file(&root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT), "{not json")?;
        assert_eq!(
            read_workflow_receipt(&root),
            WorkflowReceiptRead::Unreadable,
            "a malformed receipt file must read as unreadable, not missing"
        );

        write_file(&root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT), "{}")?;
        match read_workflow_receipt(&root) {
            WorkflowReceiptRead::Parsed(_) => {}
            other => return Err(format!("a valid receipt must parse, got {other:?}")),
        }

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// A read failure that is not simple absence (e.g. the receipt path is a
    /// directory, or permissions deny the read) must read as `Unreadable`,
    /// never as `Missing` — `Missing` claims the receipt was never issued.
    #[test]
    fn agent_status_receipt_read_treats_io_errors_as_unreadable() -> Result<(), String> {
        let root = unique_agent_status_test_dir("receipt-read-io-error");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        // A directory at the receipt path makes read_to_string fail with a
        // non-NotFound error on every supported platform.
        std::fs::create_dir_all(root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT))
            .map_err(|err| format!("create receipt-dir: {err}"))?;
        assert_eq!(
            read_workflow_receipt(&root),
            WorkflowReceiptRead::Unreadable,
            "an unreadable receipt path must not be reported as missing"
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// A `ready_to_finish` attempt whose workflow receipt file is malformed
    /// must report the typed receipt as `Unreadable`, not `NotIssued`: an
    /// orchestrator's next-command decision needs "a receipt exists but
    /// cannot be read", not "no receipt was ever issued".
    #[test]
    fn agent_status_ready_to_finish_attempt_reports_unreadable_receipt() -> Result<(), String> {
        let manifest = ready_to_finish_manifest()?;

        assert_eq!(
            attempt_receipt(Path::new("."), &manifest, &WorkflowReceiptRead::Unreadable),
            AgentStatusAttemptReceipt::Unreadable
        );
        assert_eq!(
            attempt_receipt(Path::new("."), &manifest, &WorkflowReceiptRead::Missing),
            AgentStatusAttemptReceipt::NotIssued,
            "a missing receipt file stays not issued"
        );
        let unbound = serde_json::json!({});
        assert_eq!(
            attempt_receipt(
                Path::new("."),
                &manifest,
                &WorkflowReceiptRead::Parsed(unbound)
            ),
            AgentStatusAttemptReceipt::NotIssued,
            "a readable receipt bound to other work stays not issued"
        );

        // The JSON rendering exposes the distinction machine-readably.
        let unreadable = attempt_receipt_json(&AgentStatusAttemptReceipt::Unreadable);
        assert_eq!(unreadable["unreadable"], true);
        assert_eq!(unreadable["issued_for_attempt"], false);
        let not_issued = attempt_receipt_json(&AgentStatusAttemptReceipt::NotIssued);
        assert_eq!(not_issued["unreadable"], false);
        Ok(())
    }

    /// A finished attempt that never retained `terminal_artifacts` still reads
    /// the one-slot compatibility file — but only with valid verify evidence.
    /// An exact match backed by the workflow verify document is issued; a
    /// receipt bound to another attempt stays superseded and is not
    /// reconstructed; a bound receipt whose verdict disagrees with its verify
    /// document is unavailable.
    #[test]
    fn agent_status_legacy_manifest_does_not_reconstruct_a_superseded_receipt() -> Result<(), String>
    {
        use crate::app::repair_attempt::RepairAttemptAfter;
        use crate::edit_cage::{EditCageVerdict, EditCageVerdictStatus};
        let manifest = ready_to_finish_manifest()?;
        let after = manifest
            .after
            .as_ref()
            .ok_or_else(|| "fixture after missing".to_string())?;
        let other = serde_json::json!({
            "repair_attempt": {
                "attempt_id": "repair-attempt-aaaaaaaaaaaaaaaaaaaaaaaa",
                "after_head": after.repository_head,
                "delta_sha256": after.delta_sha256,
                "packet_sha256": after.packet_sha256
            }
        });
        assert_eq!(
            attempt_receipt(
                Path::new("."),
                &manifest,
                &WorkflowReceiptRead::Parsed(other)
            ),
            AgentStatusAttemptReceipt::Superseded {
                by_attempt_id: "repair-attempt-aaaaaaaaaaaaaaaaaaaaaaaa".to_string()
            }
        );
        let superseded = attempt_receipt_json(&AgentStatusAttemptReceipt::Superseded {
            by_attempt_id: "repair-attempt-aaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
        });
        assert_eq!(superseded["issued_for_attempt"], false);
        assert_eq!(superseded["unavailable"], false);
        assert_eq!(
            superseded["superseded_by"],
            "repair-attempt-aaaaaaaaaaaaaaaaaaaaaaaa"
        );

        // The issued half needs a real finished attempt: a synthetic manifest
        // carries no retained before snapshot to bind the verify document to.
        // The manifest below is legacy-shaped (no `terminal_artifacts`) with
        // a compliant after verdict attached in memory.
        let root = unique_agent_status_test_dir("legacy-issued");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        write_file(&root.join("README.md"), "# test\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        prepare_attempt_fixture(&root, "seam:legacy")?;
        let attempt_id = only_attempt_id(&root, None)?;
        let stored = load_repair_attempt_manifest_from(&root, None, &attempt_id)?;
        let mut legacy = stored.clone();
        legacy.state = RepairAttemptState::ReadyToFinish;
        legacy.after = Some(RepairAttemptAfter {
            attempt_id: legacy.repair_attempt_id.clone(),
            repository_head: stored.repository_head.clone(),
            delta_sha256: "sha256:fixture-delta".to_string(),
            delta_binding: None,
            receipt_projection_predecessor: None,
            focused_result: None,
            packet_sha256: "sha256:fixture-packet".to_string(),
            line_ending_only_paths: Vec::new(),
            current: true,
            verdict: EditCageVerdict {
                status: EditCageVerdictStatus::Compliant,
                changed_paths: vec!["tests/target.rs".to_string()],
                violations: Vec::new(),
            },
        });
        // The issued half needs a genuinely canonical pair: mint the
        // verify from real before/after snapshots so canonical admission
        // admits it. A fabricated pair with no evaluable basis reads
        // unavailable now (missing-basis pairs stay unconfirmed).
        write_file(&root.join("tests/target.rs"), "// focused test\n")?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "focused test"])?;
        let after_path = root.join("target/ripr/workflow/after.json");
        let after_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
            &root,
            serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
                "seam:legacy",
                "predicate_boundary",
                "src/lib.rs",
                1,
                "weakly_gripped",
            )]),
        )?;
        write_file(&after_path, &after_snapshot)?;
        let retained_before = root.join(
            &crate::app::repair_attempt::find_manifest_artifact_by_role(&legacy, "before_snapshot")
                .ok_or_else(|| "fixture manifest has no before_snapshot".to_string())?
                .path,
        );
        let verify = crate::testing::verify_fixture::mint_canonical_verify(
            &root,
            &retained_before,
            &after_path,
        )?;
        let verify_bytes = verify.into_bytes();
        let digest = {
            use sha2::Digest;
            let sum = sha2::Sha256::digest(&verify_bytes);
            let mut rendered = String::from("sha256:");
            for byte in sum {
                rendered.push_str(&format!("{byte:02x}"));
            }
            rendered
        };
        let receipt_bytes =
            crate::testing::verify_fixture::mint_bound_receipt(&legacy, "unchanged", &digest)?;
        write_file(
            &root.join(WORKFLOW_AGENT_VERIFY_ARTIFACT),
            std::str::from_utf8(&verify_bytes).map_err(|err| format!("verify not UTF-8: {err}"))?,
        )?;
        let matching: Value = serde_json::from_slice(&receipt_bytes)
            .map_err(|err| format!("parse matching receipt: {err}"))?;
        match attempt_receipt(&root, &legacy, &WorkflowReceiptRead::Parsed(matching)) {
            AgentStatusAttemptReceipt::Issued { path, .. } => {
                assert_eq!(path, WORKFLOW_AGENT_RECEIPT_ARTIFACT);
            }
            other => {
                return Err(format!(
                    "an exact matching legacy receipt must stay issued, not {other:?}"
                ));
            }
        }
        // A bound receipt whose verdict disagrees with its verify document
        // is unavailable, never issued.
        let mut forged: Value = serde_json::from_slice(&receipt_bytes)
            .map_err(|err| format!("parse forged receipt: {err}"))?;
        forged["seam"]["change"] = Value::String("improved".to_string());
        match attempt_receipt(&root, &legacy, &WorkflowReceiptRead::Parsed(forged)) {
            AgentStatusAttemptReceipt::Unavailable { .. } => {}
            other => {
                return Err(format!(
                    "a legacy receipt with a forged verdict must be unavailable, not {other:?}"
                ));
            }
        }
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    #[test]
    fn gap_bound_attempt_without_retained_receipt_never_reads_the_shared_receipt()
    -> Result<(), String> {
        let root = std::env::temp_dir().join(format!("ripr-gap-receipt-{}", std::process::id()));
        let mut manifest = ready_to_finish_manifest()?;
        manifest.gap_binding = Some(crate::app::repair_attempt::RepairAttemptGapBinding {
            base: "HEAD~1".to_string(),
            base_commit: Some("a".repeat(40)),
        });
        // Unreadable and other-attempt shared receipts would surface as
        // `Unreadable` / `Superseded` through the legacy path; a gap-bound
        // attempt must ignore both and stay `NotIssued`.
        let other_attempt = WorkflowReceiptRead::Parsed(serde_json::json!({
            "repair_attempt": {"attempt_id": "repair-attempt-ffffffffffffffffffffffff"}
        }));
        for (label, shared) in [
            ("unreadable", WorkflowReceiptRead::Unreadable),
            ("other_attempt", other_attempt),
        ] {
            match attempt_receipt(&root, &manifest, &shared) {
                AgentStatusAttemptReceipt::NotIssued => {}
                other => {
                    return Err(format!(
                        "{label}: a gap-bound attempt must be NotIssued, got {other:?}"
                    ));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn legacy_gap_attempt_restart_names_the_missing_base_commit() -> Result<(), String> {
        let mut manifest = canonical_test_manifest(RepairAttemptState::AwaitingEdit)?;
        manifest.gap_binding = Some(crate::app::repair_attempt::RepairAttemptGapBinding {
            base: "HEAD~1".to_string(),
            base_commit: None,
        });
        let view = synthetic_attempt("a", "seam", "prepared_at_other_head", None);
        let command =
            restart_attempt_command(&manifest, &view, "stale", "root", "manifest", "--store x")
                .ok_or("no restart command")?;
        if !command
            .reason
            .contains("did not record the immutable base commit")
            || command.reason.contains("another HEAD")
        {
            return Err(format!("unexpected reason: {}", command.reason));
        }
        Ok(())
    }

    /// #13203: an accepted, trust-bound focused finish is recoverable only while
    /// nothing exists at the apply-record compatibility path, so status offers
    /// the same-result retry only then and the new-attempt route otherwise.
    #[test]
    fn trust_bound_focused_retry_is_withheld_when_the_apply_record_path_is_occupied()
    -> Result<(), String> {
        use crate::app::repair_attempt::{FocusedReceiptEvaluation, PendingFocusedResult};
        use sha2::{Digest, Sha256};
        let digest = |bytes: &[u8]| {
            let mut rendered = String::from("sha256:");
            for byte in Sha256::digest(bytes) {
                rendered.push_str(&format!("{byte:02x}"));
            }
            rendered
        };
        let root = unique_agent_status_test_dir("trust-apply-occupied");
        let receipt = b"{\"receipt\":true}\n";
        let verify = b"{\"verify\":true}\n";
        write_file(
            &root.join(crate::agent::loop_commands::WORKFLOW_AGENT_RECEIPT_ARTIFACT),
            std::str::from_utf8(receipt).map_err(|error| error.to_string())?,
        )?;
        write_file(
            &root.join(crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT),
            std::str::from_utf8(verify).map_err(|error| error.to_string())?,
        )?;
        let mut manifest = ready_to_finish_manifest()?;
        if let Some(after) = manifest.after.as_mut() {
            after.focused_result = Some(PendingFocusedResult {
                record: "{}".to_string(),
                custody: "test".to_string(),
                receipt_protocol: Some("durable-v1".to_string()),
            });
        }
        manifest.focused_receipt_evaluation = Some(FocusedReceiptEvaluation::Accepted {
            receipt_sha256: digest(receipt),
            verify_sha256: digest(verify),
        });
        // Without a trust binding the occupied path is irrelevant.
        let apply = root.join(crate::app::python_repair_binding::APPLY_RECORD_COMPAT_PATH);
        write_file(&apply, "{\"earlier\":true}\n")?;
        let untrusted = focused_receipt_recovery(&root, &manifest);
        assert!(
            untrusted.is_some_and(|recovery| recovery.retry_same_result),
            "{untrusted:?}"
        );
        manifest
            .artifacts
            .push(crate::app::repair_attempt::RepairAttemptArtifact {
                role: crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE.to_string(),
                path: "target/ripr/repair-attempts/x/artifacts/binding.json".to_string(),
                sha256: "sha256:binding".to_string(),
                bytes: 1,
            });
        let occupied = focused_receipt_recovery(&root, &manifest);
        assert!(
            occupied.is_some_and(|recovery| !recovery.retry_same_result
                && recovery
                    .limitation
                    .contains("apply record path is already occupied")),
            "{occupied:?}"
        );
        std::fs::remove_file(&apply).map_err(|error| error.to_string())?;
        let free = focused_receipt_recovery(&root, &manifest);
        assert!(
            free.is_some_and(|recovery| recovery.retry_same_result),
            "{free:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    fn ready_to_finish_manifest() -> Result<RepairAttemptManifest, String> {
        use crate::app::repair_attempt::{RepairAttemptAfter, RepairAttemptId};
        use crate::edit_cage::{EditCageVerdict, EditCageVerdictStatus};
        let attempt_id = RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")
            .map_err(|err| format!("parse attempt id: {err}"))?;
        let schema_version = crate::app::repair_attempt::REPAIR_ATTEMPT_SCHEMA_VERSION;
        let head = "0123456789abcdef0123456789abcdef01234567".to_string();
        Ok(RepairAttemptManifest {
            schema_version: schema_version.to_string(),
            kind: "repair_attempt".to_string(),
            repair_attempt_id: attempt_id.clone(),
            state: RepairAttemptState::ReadyToFinish,
            root: ".".to_string(),
            repository_head: head.clone(),
            producer_version: "test".to_string(),
            seam_id: "seam-a".to_string(),
            gap_binding: None,
            created_unix_ms: 0,
            artifacts: Vec::new(),
            next_command: "ripr agent repair --root . --seam-id seam-a --phase after".to_string(),
            limitations: Vec::new(),
            non_claims: Vec::new(),
            after: Some(RepairAttemptAfter {
                attempt_id,
                repository_head: head,
                delta_sha256: "sha256:delta".to_string(),
                delta_binding: None,
                receipt_projection_predecessor: None,
                focused_result: None,
                packet_sha256: "sha256:packet".to_string(),
                line_ending_only_paths: Vec::new(),
                current: true,
                verdict: EditCageVerdict {
                    status: EditCageVerdictStatus::Compliant,
                    changed_paths: vec!["tests/target.rs".to_string()],
                    violations: Vec::new(),
                },
            }),
            focused_receipt_evaluation: None,
            last_after_refusal: None,
            after_refusal_count: 0,
            after_refusal_history: Vec::new(),
            terminal_artifacts: Vec::new(),
            store: None,
        })
    }

    fn run_git(root: &Path, args: &[&str]) -> Result<(), String> {
        crate::testing::fixture_git::fixture_git_ok(root, args)
    }

    /// Publishes one real repair attempt the way the before phase does, so
    /// status reads a trusted attempt directory rather than a synthetic one.
    fn prepare_attempt_fixture(root: &Path, seam_id: &str) -> Result<(), String> {
        prepare_attempt_fixture_in(root, seam_id, None)
    }

    fn prepare_attempt_fixture_in(
        root: &Path,
        seam_id: &str,
        store: Option<&Path>,
    ) -> Result<(), String> {
        use crate::app::repair_attempt::{
            BeforeArtifactSource, BeginRepairAttemptOptions, begin_repair_attempt_with,
            edit_cage_policy_from_packet, write_edit_cage_baseline,
        };
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow)
            .map_err(|err| format!("create {}: {err}", workflow.display()))?;
        // The selected external test file is pure-insertion confined (#8710),
        // so the baseline needs it committed and clean at HEAD.
        if !root.join("tests/target.rs").exists() {
            write_file(&root.join("tests/target.rs"), "#[test]\nfn existing() {}\n")?;
            run_git(root, &["add", "tests/target.rs"])?;
            run_git(
                root,
                &["commit", "--no-gpg-sign", "-m", "baseline external test"],
            )?;
        }
        let before = workflow.join("before-status-honesty.json");
        let packet = workflow.join("packet-status-honesty.json");
        let baseline = workflow.join("baseline-status-honesty.json");
        // Evidence-grade before snapshot: legacy receipt reads bind the
        // verify document to its recomputed content commitment.
        let before_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
            root,
            serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
                seam_id,
                "predicate_boundary",
                "src/lib.rs",
                1,
                "weakly_gripped",
            )]),
        )?;
        write_file(&before, &before_snapshot)?;
        let packet_text = serde_json::json!({
            "seam_id": seam_id,
            "allowed_edit_surface": ["tests/target.rs"],
            "forbidden_files": []
        })
        .to_string();
        write_file(&packet, &packet_text)?;
        let policy = edit_cage_policy_from_packet(&packet_text, seam_id)?;
        write_edit_cage_baseline(root, &baseline, &policy)?;
        begin_repair_attempt_with(BeginRepairAttemptOptions {
            root,
            root_argument: root,
            seam_id,
            sources: &[
                BeforeArtifactSource {
                    role: "before_snapshot",
                    path: &before,
                },
                BeforeArtifactSource {
                    role: "agent_packet",
                    path: &packet,
                },
                BeforeArtifactSource {
                    role: "edit_cage_baseline",
                    path: &baseline,
                },
            ],
            expected_repository_head: None,
            next_command_suffix: None,
            store,
        })?;
        Ok(())
    }

    /// The single prepared attempt's ID, for tests that select it exactly.
    fn only_attempt_id(root: &Path, store: Option<&Path>) -> Result<RepairAttemptId, String> {
        let entries = inventory_repair_attempts_from(root, store)?;
        match entries.as_slice() {
            [RepairAttemptInventoryEntry::Valid(manifest)] => {
                Ok(manifest.repair_attempt_id.clone())
            }
            other => Err(format!("expected exactly one valid attempt, got {other:?}")),
        }
    }

    #[test]
    fn agent_status_reports_complete_when_all_artifacts_are_present() -> Result<(), String> {
        let root = unique_agent_status_test_dir("complete");
        write_file(&root.join(WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT), "{}")?;
        write_file(&root.join(WORKFLOW_AFTER_SNAPSHOT_ARTIFACT), "{}")?;
        write_file(&root.join(WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT), "{}")?;
        write_file(&root.join(WORKFLOW_AGENT_BRIEF_ARTIFACT), "{}")?;
        write_file(&root.join(WORKFLOW_AGENT_PACKET_ARTIFACT), "{}")?;
        write_file(
            &root.join(WORKFLOW_AGENT_VERIFY_ARTIFACT),
            r#"{
  "changed_seams": [],
  "unchanged_seams": [{"seam_id": "from-verify"}],
  "new_gaps": [],
  "resolved_gaps": []
}"#,
        )?;
        write_file(
            &root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
            r#"{"seam":{"seam_id":"from-receipt"}}"#,
        )?;

        let report = build_agent_status_report(&root, Path::new("."));
        let rendered = render_agent_status_json(&report)?;
        let value: Value =
            serde_json::from_str(&rendered).map_err(|err| format!("parse status JSON: {err}"))?;

        assert_eq!(value["status"], "complete");
        assert_eq!(value["seam"]["seam_id"], "from-receipt");
        assert_eq!(value["seam"]["source"], "agent_receipt");
        assert_eq!(value["missing_commands"].as_array().map(Vec::len), Some(0));
        assert_eq!(value["next_command"], Value::Null);
        assert_eq!(
            value["artifacts"][0]["state"],
            serde_json::Value::String("present".to_string())
        );
        assert!(value["artifacts"][0]["bytes"].as_u64().is_some());
        assert!(value["artifacts"][0]["modified_unix_ms"].as_u64().is_some());

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #10696 review: the artifact table is hidden only while nothing has
    /// started; one present artifact brings it (and the `Seam:` line) back.
    #[test]
    fn agent_status_markdown_keeps_artifact_table_once_an_artifact_exists() -> Result<(), String> {
        let root = unique_agent_status_test_dir("table-returns");
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow).map_err(|err| format!("create workflow: {err}"))?;
        std::fs::write(workflow.join("before.repo-exposure.json"), "{}")
            .map_err(|err| format!("write artifact: {err}"))?;

        let report = build_agent_status_report(&root, Path::new("."));
        let rendered = render_agent_status_markdown(&report);

        assert!(!rendered.contains("No repair in progress."), "{rendered}");
        assert!(rendered.contains("Seam: unknown"), "{rendered}");
        assert!(
            rendered.contains("| before snapshot | present |"),
            "{rendered}"
        );

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    #[test]
    fn agent_status_markdown_names_next_command_and_limits() -> Result<(), String> {
        let root = unique_agent_status_test_dir("markdown");
        // #11395: status withholds the pilot route for a root pilot would refuse.
        write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;

        let report = build_agent_status_report(&root, Path::new("."));
        let rendered = render_agent_status_markdown(&report);

        assert!(rendered.contains("# RIPR Agent Status"));
        assert!(rendered.contains("Status: incomplete"));
        // #10696: nothing has run yet, so no table of `missing` rows.
        assert!(rendered.contains("No repair in progress."), "{rendered}");
        assert!(!rendered.contains("| before snapshot |"), "{rendered}");
        assert!(!rendered.contains("Seam: unknown"), "{rendered}");
        assert!(rendered.contains("## Next Command"));
        assert!(rendered.contains(&pilot_select_command(&bound_root("."))));
        assert!(rendered.contains("No runtime mutation execution."));
        assert!(rendered.contains("No generated tests."));

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #3906 (F60-2): a next command that needs a snapshot taken after the
    /// focused test edit carries the post-edit note; any other command does
    /// not. The labeller is checked over every loop step on constructed
    /// commands, so the contract does not depend on which step status routes
    /// a given artifact set to.
    #[test]
    fn agent_status_command_labels_only_post_edit_steps() {
        let command = |step: &str| AgentStatusCommand {
            step: step.to_string(),
            artifact: "target/ripr/workflow/x.json".to_string(),
            reason: format!("{step} is missing"),
            command: format!("ripr {step}"),
        };
        for step in AFTER_TEST_EDIT_STEPS {
            assert!(command(step).runs_after_test_edit(), "{step}");
        }
        // Pre-edit loop steps, and the routes a status that reads repair
        // attempts or pilot may select instead (#3931): none is post-edit.
        for step in [
            "before_snapshot",
            "agent_start",
            "agent_brief",
            "agent_packet",
            "select_seam",
            "repair_attempt_before",
            "repair_attempt_after",
        ] {
            assert!(!command(step).runs_after_test_edit(), "{step}");
        }
    }

    /// #3906 (F60-2): the rendered Next Command places the post-edit note
    /// between the reason and the command when, and only when, that command
    /// runs after the test edit. The before-side fixture names its seam in
    /// the packet and keeps the workflow directory, so the after snapshot is
    /// the next step whether status reads only the artifact loop or also
    /// repair attempts and pilot (#3931); an empty root's next command is a
    /// pre-edit step in both.
    #[test]
    fn agent_status_markdown_labels_post_edit_next_commands() -> Result<(), String> {
        let empty = unique_agent_status_test_dir("markdown-before-side-missing");
        std::fs::create_dir_all(&empty).map_err(|err| format!("create root: {err}"))?;
        let report = build_agent_status_report(&empty, Path::new("."));
        let rendered = render_agent_status_markdown(&report);
        assert!(rendered.contains("## Next Command"), "{rendered}");
        assert!(!rendered.contains(AFTER_TEST_EDIT_NOTE), "{rendered}");
        std::fs::remove_dir_all(&empty).map_err(|err| format!("remove root: {err}"))?;

        let root = unique_agent_status_test_dir("markdown-before-side-present");
        write_file(&root.join(WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT), "{}")?;
        write_file(
            &root.join(WORKFLOW_AGENT_PACKET_ARTIFACT),
            r#"{"packets":[{"seam_id":"seam-a"}]}"#,
        )?;
        write_file(&root.join(WORKFLOW_AGENT_BRIEF_ARTIFACT), "{}")?;
        let report = build_agent_status_report(&root, Path::new("."));
        let steps = report
            .missing_commands
            .iter()
            .map(|command| (command.step.as_str(), command.runs_after_test_edit()))
            .collect::<Vec<_>>();
        assert_eq!(
            steps,
            vec![
                ("after_snapshot", true),
                ("analysis_outcome", true),
                ("agent_verify", true),
                ("agent_receipt", true),
            ]
        );
        let rendered = render_agent_status_markdown(&report);
        let reason = rendered
            .find("after snapshot artifact is missing")
            .ok_or_else(|| format!("next-command reason missing:\n{rendered}"))?;
        let note = rendered
            .find(AFTER_TEST_EDIT_NOTE)
            .ok_or_else(|| format!("post-edit note missing:\n{rendered}"))?;
        let fence = rendered
            .find(&format!(
                "```bash\n{}\n```",
                check_repo_exposure_command(
                    &bound_root("."),
                    "draft",
                    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT
                )
            ))
            .ok_or_else(|| format!("after-snapshot command missing:\n{rendered}"))?;
        assert!(reason < note && note < fence, "{rendered}");

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// The agent-status Next Command block must offer both shells (#2628): the
    /// bash fence stays byte-identical, the PowerShell fence derives through
    /// the shared `powershell_command` translation (redirect becomes a UTF-8
    /// .NET write; the quoted root survives as a single-quoted literal), and
    /// the cmd.exe boundary is stated.
    #[test]
    fn agent_status_markdown_next_command_offers_powershell_variant() -> Result<(), String> {
        let root = unique_agent_status_test_dir("markdown-powershell");
        // A known seam and an existing workflow directory keep the legacy
        // redirect route selected, which is the translation this pins.
        write_file(
            &root.join(WORKFLOW_AGENT_PACKET_ARTIFACT),
            r#"{"packets":[{"seam_id":"seam-a"}]}"#,
        )?;

        let report = build_agent_status_report(&root, Path::new("repo root"));
        let rendered = render_agent_status_markdown(&report);

        // Issue #3872: the next-command redirect anchors at the resolved
        // --root, so both presented forms build from the same builder output
        // (the anchor math itself is pinned in loop_commands tests).
        let next = check_repo_exposure_command(
            &bound_root("repo root"),
            "draft",
            WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
        );
        let bash_form = format!("```bash\n{next}\n```\n");
        assert!(
            rendered.contains(bash_form.as_str()),
            "bash next command drifted:\n{rendered}"
        );
        let powershell_form = format!(
            "```powershell\n{}\n```\n",
            crate::output::markdown::powershell_command(&next)
                .ok_or_else(|| "redirect commands gain a powershell variant".to_string())?
        );
        assert!(
            rendered.contains(powershell_form.as_str()),
            "powershell next command missing or drifted:\n{rendered}"
        );
        let bash_fence = rendered
            .find(bash_form.as_str())
            .ok_or_else(|| format!("bash fence must exist: {rendered}"))?;
        let powershell_fence = rendered
            .find(powershell_form.as_str())
            .ok_or_else(|| format!("powershell fence must exist: {rendered}"))?;
        assert!(
            bash_fence < powershell_fence,
            "bash form must be presented before the PowerShell variant"
        );
        // Host-aware shell boundary (#7729): off Windows the disclosure
        // states cmd.exe is unsupported; on Windows the commands are
        // double-quoted for the Windows console, so the disclosure names
        // the consoles they paste into instead.
        let boundary_disclosed = if cfg!(windows) {
            rendered.contains("Windows console")
        } else {
            rendered.contains("cmd.exe is not supported.")
        };
        assert!(
            boundary_disclosed,
            "next command presentation must state the host shell boundary:\n{rendered}"
        );

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #13242: plain `ripr status` is the quickstart's polling surface, so the
    /// default markdown render must not repeat the full shell-quoting essay on
    /// every poll. The one-line note keeps the host boundary claim and names
    /// the `-v`/`--verbose` route to the full disclosure; the command fence
    /// and its per-command PowerShell variant are unchanged.
    #[test]
    fn agent_status_markdown_poll_note_stays_short_and_points_at_verbose() -> Result<(), String> {
        let root = unique_agent_status_test_dir("markdown-poll-note");
        write_file(
            &root.join(WORKFLOW_AGENT_PACKET_ARTIFACT),
            r#"{"packets":[{"seam_id":"seam-a"}]}"#,
        )?;

        let report = build_agent_status_report(&root, Path::new("repo root"));
        let rendered = render_agent_status_markdown(&report);

        // The full essay markers are gone from the default poll surface.
        assert!(
            !rendered.contains("WSL bash is not a drop-in substitute"),
            "full essay must not repeat on the polling surface:\n{rendered}"
        );
        // The one-line note replaces them and names the verbose route.
        let note = crate::output::markdown::status_poll_shell_note(cfg!(windows));
        assert!(rendered.contains(note.trim_end()), "{rendered}");
        assert!(
            rendered.contains("`-v`/`--verbose`"),
            "route to the full disclosure missing:\n{rendered}"
        );
        // Host boundary claim survives, pinned like the variant test above.
        let boundary = if cfg!(windows) {
            "Windows console"
        } else {
            "cmd.exe is not supported."
        };
        assert!(
            rendered.contains(boundary),
            "host shell boundary claim lost:\n{rendered}"
        );
        // The command presentation itself is untouched.
        let next = check_repo_exposure_command(
            &bound_root("repo root"),
            "draft",
            WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
        );
        assert!(
            rendered.contains(&format!("```bash\n{next}\n```")),
            "bash fence must survive:\n{rendered}"
        );
        assert!(
            rendered.contains("```powershell\n"),
            "per-command PowerShell variant must survive:\n{rendered}"
        );

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    #[test]
    fn agent_status_recovers_seam_id_from_receipt() -> Result<(), String> {
        let root = unique_agent_status_test_dir("receipt");
        write_file(
            &root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
            r#"{"seam":{"seam_id":"67fc764ba37d77bd"}}"#,
        )?;

        let report = build_agent_status_report(&root, Path::new("repo root"));
        let seam = report
            .seam
            .as_ref()
            .ok_or_else(|| "expected recovered seam".to_string())?;

        assert_eq!(seam.seam_id, "67fc764ba37d77bd");
        assert_eq!(seam.source, "agent_receipt");
        assert!(report.missing_commands.iter().any(|command| {
            command.step == "agent_packet"
                && command.command
                    == agent_packet_command(
                        &bound_root("repo root"),
                        "67fc764ba37d77bd",
                        WORKFLOW_AGENT_PACKET_ARTIFACT,
                    )
        }));

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    #[test]
    fn agent_status_warns_for_malformed_present_json() -> Result<(), String> {
        let root = unique_agent_status_test_dir("malformed");
        write_file(&root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT), "{not json")?;

        let report = build_agent_status_report(&root, Path::new("."));

        assert!(report.seam.is_none());
        assert!(report.warnings.iter().any(|warning| {
            warning.kind == "artifact_json_unreadable" && warning.artifact == "agent_receipt"
        }));

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    #[test]
    fn agent_status_recovers_seam_id_from_verify_packet_or_brief() {
        let verify: Value = serde_json::json!({
            "changed_seams": [],
            "unchanged_seams": [{"seam_id": "from-verify"}],
            "new_gaps": [],
            "resolved_gaps": []
        });
        let packet: Value = serde_json::json!({
            "packets": [{"seam_id": "from-packet"}]
        });
        let brief: Value = serde_json::json!({
            "working_set": {"seam_id": "from-brief"},
            "top_seams": [{"seam_id": "from-top-seam"}]
        });

        assert_eq!(
            seam_id_from_source(&verify, "agent_verify"),
            Some("from-verify".to_string())
        );
        assert_eq!(
            seam_id_from_source(&packet, "agent_packet"),
            Some("from-packet".to_string())
        );
        assert_eq!(
            seam_id_from_source(&brief, "agent_brief"),
            Some("from-brief".to_string())
        );
    }

    #[test]
    fn agent_status_recovers_brief_top_seam_without_working_set_seam() {
        let brief: Value = serde_json::json!({
            "working_set": {"seam_id": null},
            "top_seams": [{"seam_id": "from-top-seam"}]
        });

        assert_eq!(
            seam_id_from_source(&brief, "agent_brief"),
            Some("from-top-seam".to_string())
        );
    }

    #[test]
    fn agent_status_warns_when_verify_or_receipt_look_stale() {
        let early = UNIX_EPOCH + Duration::from_secs(1);
        let middle = UNIX_EPOCH + Duration::from_secs(2);
        let late = UNIX_EPOCH + Duration::from_secs(3);
        let warnings = stale_warnings(&[
            artifact("before_snapshot", true, Some(late)),
            artifact("after_snapshot", true, Some(late)),
            artifact("agent_verify", true, Some(middle)),
            artifact("agent_receipt", true, Some(early)),
        ]);

        assert_eq!(warnings.len(), 3);
        assert!(warnings.iter().any(|warning| {
            warning.artifact == "agent_verify"
                && warning.message.contains("older than the before snapshot")
        }));
        assert!(warnings.iter().any(|warning| {
            warning.artifact == "agent_receipt"
                && warning.message.contains("older than agent verify")
        }));
    }

    #[test]
    fn agent_status_warns_when_before_snapshot_is_newer_than_after() {
        let after = UNIX_EPOCH + Duration::from_secs(2);
        let before = UNIX_EPOCH + Duration::from_secs(3);
        let completed = UNIX_EPOCH + Duration::from_secs(4);
        let warnings = stale_warnings(&[
            artifact("before_snapshot", true, Some(before)),
            artifact("after_snapshot", true, Some(after)),
            artifact("agent_verify", true, Some(completed)),
            artifact("agent_receipt", true, Some(completed)),
        ]);

        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].artifact, "before_snapshot");
        assert!(
            warnings[0]
                .message
                .contains("before snapshot is newer than after snapshot")
        );
    }

    fn synthetic_attempt(
        id: &str,
        seam: &str,
        disposition: &'static str,
        command: Option<&str>,
    ) -> AgentStatusRepairAttempt {
        AgentStatusRepairAttempt {
            attempt_id: id.to_string(),
            seam_id: seam.to_string(),
            gap_base: None,
            legacy_gap_binding: false,
            state: "failed",
            head_current: Some(true),
            disposition,
            baseline: RepairAttemptBaselineReading::Unambiguous,
            manifest: format!("{REPAIR_ATTEMPT_DIRECTORY}/{id}/attempt.json"),
            command: command.map(str::to_string),
            start_withheld: false,
            evidence_head: "0123456789abcdef0123456789abcdef01234567".to_string(),
            receipt: AgentStatusAttemptReceipt::NotApplicable,
            last_after_refusal: None,
            diverged_recovery: None,
            focused_recovery: None,
        }
    }

    #[test]
    fn agent_status_refuses_to_choose_between_open_seams() -> Result<(), String> {
        let root = unique_agent_status_test_dir("open-seams");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let attempts = vec![
            synthetic_attempt("a", "seam-a", "ended", Some("restart a")),
            synthetic_attempt("b", "seam-b", "ended", Some("restart b")),
        ];
        let mut warnings = Vec::new();
        let next = select_next_command(
            ".",
            None,
            Some(&attempts),
            &[],
            &mut warnings,
            StoreFollowUp {
                locator: REPAIR_ATTEMPT_DIRECTORY,
                flag: "",
            },
            &RepairStartGate::new(&root),
        );
        assert_eq!(next, None);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].kind, "multiple_open_repair_seams");
        assert!(warnings[0].message.contains("--seam-id seam-a"));
        assert!(warnings[0].message.contains("--seam-id seam-b"));
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    fn inventory_store() -> StoreFollowUp<'static> {
        StoreFollowUp {
            locator: REPAIR_ATTEMPT_DIRECTORY,
            flag: "",
        }
    }

    /// #6986 inventory slice: the inventory's choose-vs-continue refusal
    /// follows the canonical decision for each state, and the render keeps
    /// its per-surface prose.
    #[test]
    fn inventory_render_follows_the_canonical_decision() -> Result<(), String> {
        let root = unique_agent_status_test_dir("inventory-canonical");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let one = synthetic_attempt("a", "seam-a", "resumable", Some("after a"));
        let two = synthetic_attempt("b", "seam-b", "resumable", Some("after b"));

        // Several resumable attempts: the decision is a choice, the render
        // refuses to pick one and names every after command.
        let gate = RepairStartGate::new(&root);
        let decision = canonical_next_action_for_inventory(
            ".",
            &inventory_store(),
            &[&one, &two],
            &[],
            &gate,
        )?;
        assert_eq!(decision.action_class(), NextActionClass::ChooseAttempt);
        let mut warnings = Vec::new();
        let next = select_next_command(
            ".",
            None,
            Some(&vec![one.clone(), two.clone()]),
            &[],
            &mut warnings,
            inventory_store(),
            &RepairStartGate::new(&root),
        );
        assert_eq!(next, None);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].kind, "ambiguous_repair_attempts");
        assert!(warnings[0].message.contains("`after a`"));
        assert!(warnings[0].message.contains("`after b`"));

        // One resumable attempt: the decision binds it and awaits its edit,
        // and the render offers that attempt's recorded after command.
        let gate = RepairStartGate::new(&root);
        let decision =
            canonical_next_action_for_inventory(".", &inventory_store(), &[&one], &[], &gate)?;
        assert_eq!(
            decision.action_class(),
            NextActionClass::SatisfyPrerequisite
        );
        assert_eq!(decision.subject().item.as_deref(), Some("seam-a"));
        let mut warnings = Vec::new();
        let next = select_next_command(
            ".",
            None,
            Some(&vec![one.clone()]),
            &[],
            &mut warnings,
            inventory_store(),
            &RepairStartGate::new(&root),
        )
        .ok_or_else(|| "one resumable attempt must name its after command".to_string())?;
        assert_eq!(next.step, "repair_attempt_after");
        assert_eq!(next.command, "after a");
        assert!(warnings.is_empty(), "{warnings:?}");

        // Several open seams: the decision is an item choice.
        let gate = RepairStartGate::new(&root);
        let decision = canonical_next_action_for_inventory(
            ".",
            &inventory_store(),
            &[],
            &["seam-a", "seam-b"],
            &gate,
        )?;
        assert_eq!(decision.action_class(), NextActionClass::ChooseItem);
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// When the projection cannot be built (an unbound root), the shared
    /// count fallback keeps the same refusal and the same continue.
    #[test]
    fn inventory_render_falls_back_when_the_projection_cannot_be_built() -> Result<(), String> {
        let root = unique_agent_status_test_dir("inventory-fallback");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let one = synthetic_attempt("a", "seam-a", "resumable", Some("after a"));
        let two = synthetic_attempt("b", "seam-b", "resumable", Some("after b"));
        let gate = RepairStartGate::new(&root);
        assert!(
            canonical_next_action_for_inventory("", &inventory_store(), &[&one], &[], &gate)
                .is_err(),
            "an unbound root must not produce a decision"
        );
        let mut warnings = Vec::new();
        let next = select_next_command(
            "",
            None,
            Some(&vec![one.clone(), two.clone()]),
            &[],
            &mut warnings,
            inventory_store(),
            &RepairStartGate::new(&root),
        );
        assert_eq!(next, None);
        assert_eq!(warnings[0].kind, "ambiguous_repair_attempts");
        let mut warnings = Vec::new();
        let next = select_next_command(
            "",
            None,
            Some(&vec![one]),
            &[],
            &mut warnings,
            inventory_store(),
            &RepairStartGate::new(&root),
        )
        .ok_or_else(|| "fallback must still continue one resumable attempt".to_string())?;
        assert_eq!(next.command, "after a");
        let open = vec![
            synthetic_attempt("c", "seam-c", "ended", Some("restart c")),
            synthetic_attempt("d", "seam-d", "ended", Some("restart d")),
        ];
        let mut warnings = Vec::new();
        let next = select_next_command(
            "",
            None,
            Some(&open),
            &[],
            &mut warnings,
            inventory_store(),
            &RepairStartGate::new(&root),
        );
        assert_eq!(next, None);
        assert_eq!(warnings[0].kind, "multiple_open_repair_seams");
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// Control 9 for the inventory surface: the inventory report has no
    /// canonical JSON field, so the human and JSON projections of the one
    /// inventory DTO are pinned directly and must name the same class and
    /// candidates.
    #[test]
    fn inventory_decision_human_and_json_agree_from_one_dto() -> Result<(), String> {
        let root = unique_agent_status_test_dir("inventory-dto-agree");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let one = synthetic_attempt("a", "seam-a", "resumable", Some("after a"));
        let two = synthetic_attempt("b", "seam-b", "resumable", Some("after b"));
        let gate = RepairStartGate::new(&root);
        let decision = canonical_next_action_for_inventory(
            ".",
            &inventory_store(),
            &[&one, &two],
            &[],
            &gate,
        )?;
        let json = crate::output::next_action::render_next_action_json_value(&decision);
        let human = crate::output::next_action::render_next_action_human(&decision);
        assert_eq!(json["action_class"], "choose_attempt");
        assert!(human.contains("next action: choose_attempt"), "{human}");
        assert_eq!(json["stop"]["total"], 2);
        let candidates = json["stop"]["candidates"]
            .as_array()
            .ok_or_else(|| format!("candidates missing: {json}"))?;
        assert_eq!(candidates.len(), 2);
        for candidate in candidates {
            let id = candidate
                .as_str()
                .ok_or_else(|| format!("candidate not a string: {candidate}"))?;
            assert!(human.contains(id), "human lost candidate {id}: {human}");
        }
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #9006: open-seam inventory decisions carry file:line labels beside seam
    /// ids in the canonical select_item stop.
    #[test]
    fn inventory_select_item_stop_labels_open_seams_from_the_gate() -> Result<(), String> {
        use crate::analysis::seams::SeamGripClass;
        let root = unique_agent_status_test_dir("inventory-select-item-labels");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let first = crate::app::task_first::tests::gate_entry(SeamGripClass::Ungripped, Vec::new());
        let second =
            crate::app::task_first::tests::gate_entry(SeamGripClass::Ungripped, Vec::new());
        let first_id = first.seam.id().as_str().to_string();
        let second_id = second.seam.id().as_str().to_string();
        let gate = RepairStartGate::preloaded(&root, vec![first, second]);
        let decision = canonical_next_action_for_inventory(
            ".",
            &inventory_store(),
            &[],
            &[first_id.as_str(), second_id.as_str()],
            &gate,
        )?;
        assert_eq!(decision.action_class(), NextActionClass::ChooseItem);
        let stop = decision
            .stop()
            .ok_or_else(|| "choose_item must carry a stop".to_string())?;
        let crate::domain::NextActionStop::SelectItem { labels, .. } = stop else {
            return Err(format!("expected select_item stop, got {stop:?}"));
        };
        assert_eq!(labels.len(), 2);
        assert!(
            labels[0].contains("src/pricing.rs:") && labels[1].contains("src/pricing.rs:"),
            "labels must name file:line rows: {labels:?}"
        );
        let human = crate::output::next_action::render_next_action_human(&decision);
        assert!(
            human.contains(&format!("{first_id} (src/pricing.rs:")),
            "human must show id with location:\n{human}"
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #8766: with a gate that refuses the open seam (route not ready) or
    /// cannot verify it (stale seam id), the default status path prints no
    /// start, names the withheld seam in a `repair_start_withheld` warning,
    /// and the multi-seam branch lists no start either.
    #[test]
    fn agent_status_withholds_a_start_the_repair_gate_refuses() -> Result<(), String> {
        use crate::analysis::seams::SeamGripClass;
        let root = unique_agent_status_test_dir("withheld-start");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let refused = crate::app::task_first::tests::gate_entry(
            SeamGripClass::WeaklyGripped,
            vec![crate::app::task_first::tests::weak_related_test()],
        );
        let refused_id = refused.seam.id().as_str().to_string();
        let gate = RepairStartGate::preloaded(&root, vec![refused]);
        let store = || StoreFollowUp {
            locator: REPAIR_ATTEMPT_DIRECTORY,
            flag: "",
        };

        // One open seam, refused with "repair route not ready".
        let attempts = vec![synthetic_attempt(
            "a",
            &refused_id,
            "ended",
            Some("restart a"),
        )];
        let mut warnings = Vec::new();
        let next = select_next_command(
            ".",
            None,
            Some(&attempts),
            &[],
            &mut warnings,
            store(),
            &gate,
        );
        assert!(
            next.is_none(),
            "a refused seam must not get a start: {next:?}"
        );
        let kinds = warnings.iter().map(|w| w.kind.as_str()).collect::<Vec<_>>();
        assert_eq!(kinds, ["repair_start_withheld"], "{warnings:?}");
        assert!(
            warnings[0].message.contains("repair route not ready")
                && warnings[0].message.contains("by hand")
                && !warnings[0].message.contains("--phase before"),
            "{}",
            warnings[0].message
        );

        // Several open seams: one refused, one the inventory no longer
        // names (unverified); neither is listed with a start command.
        let attempts = vec![
            synthetic_attempt("a", &refused_id, "ended", Some("restart a")),
            synthetic_attempt("b", "stale-seam-id", "ended", Some("restart b")),
        ];
        let mut warnings = Vec::new();
        let next = select_next_command(
            ".",
            None,
            Some(&attempts),
            &[],
            &mut warnings,
            store(),
            &gate,
        );
        assert!(next.is_none(), "{next:?}");
        let rendered = warnings
            .iter()
            .map(|w| w.message.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            warnings.iter().all(|w| w.kind == "repair_start_withheld")
                && warnings.len() == 2
                && rendered.contains("could not verify")
                && !rendered.contains("--phase before"),
            "{warnings:?}"
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #13216: baseline recovery obeys the existing start gate even when its
    /// real retained capture is ambiguous. No reset/after alternative can
    /// evade that immutable limitation.
    #[test]
    fn ambiguous_baseline_recovery_obeys_the_repair_start_gate() -> Result<(), String> {
        use crate::analysis::seams::SeamGripClass;
        let root = unique_agent_status_test_dir("baseline-gate");
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let result = (|| -> Result<(), String> {
            run_git(&root, &["init"])?;
            run_git(
                &root,
                &["config", "user.email", "ripr-test@example.invalid"],
            )?;
            run_git(&root, &["config", "user.name", "RIPR Test"])?;
            write_file(&root.join("README.md"), "fixture\n")?;
            run_git(&root, &["add", "."])?;
            run_git(&root, &["commit", "--no-gpg-sign", "-m", "baseline gate"])?;
            crate::testing::fixture_git::stage_case_collision_index_entries(&root)?;
            let refused = crate::app::task_first::tests::gate_entry(
                SeamGripClass::WeaklyGripped,
                vec![crate::app::task_first::tests::weak_related_test()],
            );
            let seam = refused.seam.id().as_str().to_string();
            prepare_attempt_fixture(&root, &seam)?;
            let id = only_attempt_id(&root, None)?;
            let manifest = load_repair_attempt_manifest_from(&root, None, &id)?;
            let gate = RepairStartGate::preloaded(&root, vec![refused]);
            let head = crate::agent::artifact::current_git_head(&root)?;
            let view = status_repair_attempt(
                ".",
                REPAIR_ATTEMPT_DIRECTORY,
                "",
                &manifest,
                Some(&head),
                &WorkflowReceiptRead::Missing,
                &gate,
            );
            assert_eq!(view.disposition, "baseline_ambiguous");
            assert_eq!(attempt_status_class(&manifest, &view), "limited");
            assert!(view.start_withheld);
            assert!(view.command.is_none());
            assert!(view.diverged_recovery.is_none());
            let decision = canonical_next_action_for_attempt(
                &manifest,
                &view,
                "limited",
                ".",
                &view.manifest,
                "",
                true,
            )?;
            assert!(!matches!(
                decision.action_class(),
                NextActionClass::RetryCurrentSubject | NextActionClass::SatisfyPrerequisite
            ));
            let attempts = vec![view];
            let mut warnings = Vec::new();
            let next = select_next_command(
                ".",
                None,
                Some(&attempts),
                &[],
                &mut warnings,
                inventory_store(),
                &gate,
            );
            assert!(next.is_none());
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.kind == "repair_start_withheld")
            );
            assert!(
                warnings
                    .iter()
                    .all(|warning| !warning.message.contains("--phase before"))
            );
            // Isolate decoding after the binding check: only this reader's
            // in-memory descriptor is rebound, not the durable commitment.
            // Unavailable evidence must not smuggle restart advice around
            // the very same closed gate through its diagnostic prose.
            use sha2::{Digest, Sha256};
            let mut malformed = manifest.clone();
            let artifact = malformed
                .artifacts
                .iter_mut()
                .find(|entry| entry.role == "edit_cage_baseline")
                .ok_or_else(|| "fixture lost its baseline".to_string())?;
            let bytes = b"{malformed baseline";
            std::fs::write(root.join(&artifact.path), bytes).map_err(|error| error.to_string())?;
            artifact.bytes = u64::try_from(bytes.len()).map_err(|error| error.to_string())?;
            artifact.sha256 = format!("sha256:{:x}", Sha256::digest(bytes));
            let unavailable = status_repair_attempt(
                ".",
                REPAIR_ATTEMPT_DIRECTORY,
                "",
                &malformed,
                Some(&head),
                &WorkflowReceiptRead::Missing,
                &gate,
            );
            assert_eq!(unavailable.disposition, "baseline_unavailable");
            assert!(unavailable.start_withheld && unavailable.command.is_none());
            let reason = unavailable
                .baseline
                .unavailable_reason()
                .ok_or_else(|| "malformed baseline lost its diagnostic".to_string())?;
            assert!(reason.contains("decode edit-cage baseline failed"));
            let limitation = unavailable
                .baseline
                .limitation()
                .ok_or_else(|| "malformed baseline lost its limitation".to_string())?;
            for disclosure in [reason, limitation.as_str()] {
                assert!(!disclosure.contains("ripr agent repair"));
                assert!(!disclosure.contains("start a new attempt"));
                assert!(!disclosure.contains("--phase before"));
            }
            let decision = canonical_next_action_for_attempt(
                &malformed,
                &unavailable,
                "limited",
                ".",
                &unavailable.manifest,
                "",
                true,
            )?;
            assert!(!matches!(
                decision.action_class(),
                NextActionClass::RetryCurrentSubject | NextActionClass::SatisfyPrerequisite
            ));
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    /// #8766: the recorded-refusal sanitizer cuts the `--phase before` recipe
    /// but keeps the undo guidance before it, on both recorded line shapes and
    /// on the diverged-head restart line.
    #[test]
    fn without_start_recipe_cuts_the_recipe_and_keeps_the_guidance() {
        let edit_cage = "refused paths: stray.txt\nto recover: undo the refused changes, check for a git-invisible line-ending flip (`core.autocrlf` can rewrite CRLF), set your test edit aside (for example `git stash`), run `ripr agent repair --root '/r' --seam-id abc --phase before` while the gap still exists, restore the test edit (`git stash pop`), then run the new --attempt command it prints.";
        let cleaned = without_start_recipe(edit_cage);
        assert!(
            !cleaned.contains("--phase before")
                && cleaned.contains("refused paths: stray.txt")
                && cleaned.contains("undo the refused changes")
                && cleaned.contains("`core.autocrlf` can rewrite CRLF")
                && cleaned.contains("a new attempt is not offered"),
            "{cleaned}"
        );

        let fresh = "to recover: start a fresh attempt from a clean state: set your test edit aside, run `ripr agent repair --root '/r' --seam-id abc --phase before` from the clean state, restore your test edit, then run the new --attempt command it prints.";
        let cleaned = without_start_recipe(fresh);
        assert!(
            !cleaned.contains("--phase before") && cleaned.contains("a new attempt is not offered"),
            "{cleaned}"
        );

        let recovery = diverged_head_recovery(".", "attempt-1", "seam-1", "aaaa", "bbbb", "");
        let cleaned = without_start_recipe(&recovery.restart);
        assert!(!cleaned.contains("--phase before"), "{cleaned}");

        // Text with no recipe is untouched.
        assert_eq!(without_start_recipe("plain refusal."), "plain refusal.");
    }

    /// #8766: the sanitizer cuts only the `--phase before` recipe's own
    /// clause. It never cuts mid-word, never drops a legitimate
    /// `--phase after` rerun, and keeps the guidance after the recipe, on the
    /// recorded shapes the after phase and the before phase print.
    #[test]
    fn without_start_recipe_cuts_only_the_before_clause_on_every_recorded_shape() {
        let cut = "a new attempt is not offered";
        // Cage-input change (cli/commands/agent.rs): a legitimate after-phase
        // rerun, then a keep-the-change sentence carrying the recipe.
        let inputs = "to recover: restore those files to their before-phase state (for example `git checkout abc -- <path>`), then rerun `ripr agent repair --root '/r' --attempt id --phase after`. To keep the change, set your test edit aside, run `ripr agent repair --root '/r' --seam-id abc --phase before`, restore the edit, then run the new --attempt command it prints.";
        let cleaned = without_start_recipe(inputs);
        assert!(
            cleaned
                .contains("then rerun `ripr agent repair --root '/r' --attempt id --phase after`")
                && cleaned.contains("restore those files to their before-phase state")
                && !cleaned.contains("--phase before`")
                && !cleaned.contains("then re ")
                && cleaned.contains(cut),
            "{cleaned}"
        );

        // Dirty-premise start refusal: the recipe is the tail of a clause and
        // a later sentence must survive.
        let dirty = "ripr repair needs your source changes committed first, so it can tell your new test apart from them. Uncommitted: src/lib.rs. Commit them (for example `git commit -- src/lib.rs`) or restore them, then rerun `ripr agent repair --root '/r' --seam-id abc --phase before`. A test file you are still editing is fine. Nothing was started.";
        let cleaned = without_start_recipe(dirty);
        assert!(
            !cleaned.contains("--phase before")
                && cleaned.contains("or restore them")
                && cleaned.contains("Nothing was started.")
                && cleaned.contains(cut),
            "{cleaned}"
        );

        // Before-phase gitignore refusal (no `ripr agent repair` in the
        // recipe): the guidance after it is kept.
        let ignore = "Rust repair requires Cargo's build directory `target` to be Git-ignored before the test edit. Add `/target` to the repository's .gitignore (or an equivalent Git exclude rule), then rerun --phase before. A rule for only a child directory is insufficient: Cargo also writes files at the build-directory root.";
        let cleaned = without_start_recipe(ignore);
        assert!(
            !cleaned.contains("--phase before")
                && cleaned.contains("Add `/target` to the repository's .gitignore")
                && cleaned.contains("A rule for only a child directory is insufficient")
                && cleaned.contains(cut),
            "{cleaned}"
        );

        // `Then start a new attempt:` sentence after inspect guidance.
        let moved = "to recover: first inspect what moved (`git diff -- <path>`). Only `git checkout abc -- <path>` restores the before-phase content. Then start a new attempt: set your test edit aside (`git stash`), run `ripr agent repair --root '/r' --seam-id abc --phase before` while the gap still exists, restore the test edit (`git stash pop`), and run the new --attempt command it prints.";
        let cleaned = without_start_recipe(moved);
        assert!(
            !cleaned.contains("--phase before")
                && cleaned.contains("first inspect what moved")
                && cleaned.contains("restores the before-phase content")
                && cleaned.contains(cut),
            "{cleaned}"
        );

        // Receipt recommended action: the generic after-phase command mention
        // belongs to the new attempt and goes with it.
        let receipt = "This receipt is not review evidence; rerun agent verify and agent receipt; in the repair loop, start a new attempt with `ripr agent repair --seam-id <seam-id> --phase before` and run the after-phase command it prints.";
        let cleaned = without_start_recipe(receipt);
        assert!(
            !cleaned.contains("--phase before")
                && cleaned.contains("rerun agent verify and agent receipt")
                && cleaned.contains(cut),
            "{cleaned}"
        );
    }

    /// #8766: with several open seams, the refused one is named by its own
    /// warning and the single remaining startable seam is selected with the
    /// normal restart command instead of leaving status with no next step.
    #[test]
    fn agent_status_selects_the_one_admitted_seam_among_refused_ones() -> Result<(), String> {
        use crate::analysis::seams::SeamGripClass;
        let root = unique_agent_status_test_dir("mixed-open-seams");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let refused = crate::app::task_first::tests::gate_entry(
            SeamGripClass::WeaklyGripped,
            vec![crate::app::task_first::tests::weak_related_test()],
        );
        let refused_id = refused.seam.id().as_str().to_string();
        let gate = RepairStartGate::preloaded_admitting(&root, vec![refused], &["seam-ok"]);
        let attempts = vec![
            synthetic_attempt("a", &refused_id, "ended", Some("restart a")),
            synthetic_attempt("b", "seam-ok", "ended", Some("restart b")),
        ];
        let mut warnings = Vec::new();
        let next = select_next_command(
            ".",
            None,
            Some(&attempts),
            &[],
            &mut warnings,
            StoreFollowUp {
                locator: REPAIR_ATTEMPT_DIRECTORY,
                flag: "",
            },
            &gate,
        )
        .ok_or("the one admitted seam must be selected")?;
        assert_eq!(next.step, "repair_attempt_before");
        assert_eq!(
            next.command,
            "ripr agent repair --root . --seam-id seam-ok --phase before"
        );
        let kinds = warnings.iter().map(|w| w.kind.as_str()).collect::<Vec<_>>();
        assert_eq!(kinds, ["repair_start_withheld"], "{warnings:?}");
        assert!(
            warnings[0].message.contains(&refused_id),
            "{}",
            warnings[0].message
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    #[test]
    fn agent_status_does_not_restart_a_seam_that_finished() -> Result<(), String> {
        let root = unique_agent_status_test_dir("finished-seam");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let attempts = vec![
            synthetic_attempt("a", "seam-a", "ended", Some("restart a")),
            synthetic_attempt("b", "seam-a", "finished", None),
            synthetic_attempt("c", "seam-b", "ended", Some("restart c")),
        ];
        let mut warnings = Vec::new();
        let next = select_next_command(
            ".",
            None,
            Some(&attempts),
            &[],
            &mut warnings,
            StoreFollowUp {
                locator: REPAIR_ATTEMPT_DIRECTORY,
                flag: "",
            },
            &RepairStartGate::new(&root),
        )
        .ok_or_else(|| "expected a restart for the one open seam".to_string())?;
        assert_eq!(next.step, "repair_attempt_before");
        assert_eq!(
            next.command,
            "ripr agent repair --root . --seam-id seam-b --phase before"
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// The default status path (no `--attempt`) builds the restart reason in
    /// `select_next_command`; a terminal attempt's recorded after-phase
    /// refusal (#7378) must reach that reason too, not only the `--attempt`
    /// path's, and the reason must stay refusal-free when nothing recorded one.
    #[test]
    fn agent_status_default_restart_names_the_recorded_refusal() -> Result<(), String> {
        let root = unique_agent_status_test_dir("default-refusal-restart");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let mut refused = synthetic_attempt("a", "seam-a", "ended", Some("restart a"));
        refused.last_after_refusal = Some(AgentStatusAfterRefusal {
            reason: "the edit cage refused 1 path(s): src/lib.rs (ForbiddenPath)".to_string(),
            recorded_unix_ms: 1_700_000_000_000,
            refusal_count: 1,
            retry_budget_exhausted: false,
            history: Vec::new(),
        });
        let store = || StoreFollowUp {
            locator: REPAIR_ATTEMPT_DIRECTORY,
            flag: "",
        };
        let mut warnings = Vec::new();
        let next = select_next_command(
            ".",
            None,
            Some(&vec![refused]),
            &[],
            &mut warnings,
            store(),
            &RepairStartGate::new(&root),
        )
        .ok_or_else(|| "expected a restart for the one open seam".to_string())?;
        assert_eq!(next.step, "repair_attempt_before");
        if !next.reason.contains("recorded refusal") || !next.reason.contains("ForbiddenPath") {
            return Err(format!(
                "the default restart reason lost the recorded refusal: {}",
                next.reason
            ));
        }

        let plain = synthetic_attempt("b", "seam-b", "ended", Some("restart b"));
        let mut warnings = Vec::new();
        let next = select_next_command(
            ".",
            None,
            Some(&vec![plain]),
            &[],
            &mut warnings,
            store(),
            &RepairStartGate::new(&root),
        )
        .ok_or_else(|| "expected a restart for the one open seam".to_string())?;
        if next.reason.contains("recorded refusal") {
            return Err(format!(
                "the default restart reason invented a refusal: {}",
                next.reason
            ));
        }
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }
    /// recorded rather than sending the user back to pilot. A summary whose
    /// top seam did not pass the flip (`null`) leaves status on `select_seam`.
    #[test]
    fn agent_status_continues_from_the_pilot_repair_start() -> Result<(), String> {
        let root = unique_agent_status_test_dir("after-pilot");
        // #11395: status withholds the pilot route for a root pilot would refuse.
        write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
        let command = "ripr agent repair --root . --seam-id 8f7fa8644fd12280 --phase before";
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &serde_json::json!({"next": {"repair_command": command}}).to_string(),
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        let next = report
            .next_command
            .as_ref()
            .ok_or_else(|| "expected a next command".to_string())?;
        assert_eq!(next.step, "repair_attempt_before");
        assert_eq!(next.command, command);
        assert_eq!(next.artifact, PILOT_SUMMARY_ARTIFACT);

        // #16409: a start pilot withheld over its dirty premise is never
        // offered as runnable; status names pilot's reason instead (and, for
        // `commit_required`, the commit prerequisite), not "no repair target".
        let commit = "git -C . --literal-pathspecs commit -m \"<message>\" -- src/lib.rs";
        let advisory = "no repair start offered: no commit ripr can print records your files as they are: `src/lib.rs` has staged changes that differ from its working copy";
        // This root is not a Git repository, so status cannot re-check that
        // the recorded commit still records the files: it names a pilot
        // rerun, never the commit (an integration test covers the echo).
        let rerun = format!("rerun `{}`", pilot_select_command(&bound_root(".")));
        for (state, prerequisite, expected) in [
            ("commit_required", Some(commit), rerun.as_str()),
            ("path_commit_unsafe", None, advisory),
            ("start_withheld", None, advisory),
            ("premise_unknown", None, advisory),
        ] {
            write_file(
                &root.join(PILOT_SUMMARY_ARTIFACT),
                &serde_json::json!({
                    "status": "complete",
                    "top_actionable_seams": [{"seam_id": "8f7fa8644fd12280"}],
                    "next": {
                        "repair_start_premise": {
                            "state": state,
                            "commit_prerequisite_command": prerequisite,
                            "advisory": (state != "commit_required").then_some(advisory),
                            "withheld_repair_command": command,
                        },
                        "repair_command": null,
                    }
                })
                .to_string(),
            )?;
            let report = build_agent_status_report(&root, Path::new("."));
            assert_eq!(
                report.next_command, None,
                "{state}: {:?}",
                report.next_command
            );
            let warning = report
                .warnings
                .iter()
                .find(|warning| warning.kind == "pilot_repair_start_premise_withheld")
                .ok_or_else(|| {
                    format!(
                        "{state}: expected a withheld warning: {:?}",
                        report.warnings
                    )
                })?;
            assert!(
                warning.message.contains(expected),
                "{state}: {}",
                warning.message
            );
            assert!(
                !warning.message.contains("ripr agent repair"),
                "{state}: the withheld start is not offered: {}",
                warning.message
            );
            assert!(
                !report
                    .warnings
                    .iter()
                    .any(|warning| warning.kind == "pilot_found_no_repair_target"),
                "{state}: {:?}",
                report.warnings
            );
            let rendered = render_agent_status_markdown(&report);
            assert!(!rendered.contains(command), "{state}: {rendered}");
        }
        // Negative: `no_known_block` keeps the start in `repair_command`, and
        // status repeats it unchanged.
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &serde_json::json!({"next": {
                "repair_start_premise": {"state": "no_known_block"},
                "repair_command": command,
            }})
            .to_string(),
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        let next = report
            .next_command
            .as_ref()
            .ok_or_else(|| "expected a next command".to_string())?;
        assert_eq!(next.step, "repair_attempt_before");
        assert_eq!(next.command, command);
        assert!(
            !report
                .warnings
                .iter()
                .any(|warning| warning.kind == "pilot_repair_start_premise_withheld"),
            "{:?}",
            report.warnings
        );

        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            r#"{"next": {"repair_command": null}}"#,
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        let next = report
            .next_command
            .as_ref()
            .ok_or_else(|| "expected a next command".to_string())?;
        assert_eq!(next.step, "select_seam");
        assert_eq!(next.command, pilot_select_command(&bound_root(".")));

        // #4216 row 3: a complete pilot run that ranked a top seam and
        // recorded no repair start is terminal for status. Sending the user
        // back to `ripr pilot` would only rank the same seam again.
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            r#"{"status": "complete", "top_actionable_seams": [{"seam_id": "601d0f60f676a636"}], "next": {"repair_command": null}}"#,
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert_eq!(report.next_command, None, "{:?}", report.next_command);
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_found_no_repair_target")
            .ok_or_else(|| format!("expected a no-repair-target warning: {:?}", report.warnings))?;
        assert_eq!(warning.artifact, PILOT_SUMMARY_ARTIFACT);
        assert!(
            warning
                .message
                .contains("add a test for it by hand in the crate that owns it"),
            "{}",
            warning.message
        );
        let rendered = render_agent_status_markdown(&report);
        assert!(!rendered.contains("ripr pilot --root"), "{rendered}");

        // A pilot run that timed out is not that fact: rerunning pilot is
        // still the way forward.
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            r#"{"status": "timed_out", "top_actionable_seams": [{"seam_id": "601d0f60f676a636"}], "next": {"repair_command": null}}"#,
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        let next = report
            .next_command
            .as_ref()
            .ok_or_else(|| "expected a next command".to_string())?;
        assert_eq!(next.step, "select_seam");

        // Status repeats the pilot value as its next command, so only a repair
        // start may pass. Any other string, even another ripr command, leaves
        // status on `select_seam`, exactly as `null` does. `ripr pilot` never
        // writes such a value, so no end-to-end run reaches this case.
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            r#"{"next": {"repair_command": "ripr check --root ."}}"#,
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        let next = report
            .next_command
            .as_ref()
            .ok_or_else(|| "expected a next command".to_string())?;
        assert_eq!(next.step, "select_seam");
        assert_eq!(next.command, pilot_select_command(&bound_root(".")));

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #4216 (Python and TypeScript re-walks): a complete pilot run that
    /// ranked no seam, produced no repair card, and routed the code to
    /// `ripr check` is terminal for status, whatever the language. Status
    /// names the hand step and the recorded check command instead of looping
    /// back to pilot; a route not enabled in `[languages]` names the enable
    /// step instead of promising a discriminator. Every other summary still
    /// routes to pilot.
    #[test]
    fn agent_status_stops_when_pilot_routed_changed_code_to_check() -> Result<(), String> {
        let root = unique_agent_status_test_dir("pilot-routed-to-check");
        // #11395: status withholds the pilot route for a root pilot would refuse.
        write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
        let enabled_routes = r#"[{"language": "typescript", "enabled": true, "command": "ripr check --root ."}, {"language": "python", "enabled": true, "command": "ripr check --root ."}]"#;
        let summary = |status: &str, state: &str, first_use: &str, routes: &str, repair: &str| {
            format!(
                r#"{{"status": "{status}", "top_actionable_seams": [], {first_use} "language_routes": {{"state": "{state}", "routes": {routes}}}, "next": {{"repair_command": {repair}}}}}"#
            )
        };
        let stopped = |text: &str| -> Result<String, String> {
            write_file(&root.join(PILOT_SUMMARY_ARTIFACT), text)?;
            let report = build_agent_status_report(&root, Path::new("."));
            if report.next_command.is_some() {
                return Err(format!(
                    "expected no next command for {text}: {:?}",
                    report.next_command
                ));
            }
            let warning = report
                .warnings
                .iter()
                .find(|warning| warning.kind == "pilot_routed_to_check_no_repair_target")
                .ok_or_else(|| {
                    format!("expected a routed-to-check warning: {:?}", report.warnings)
                })?;
            assert_eq!(warning.artifact, PILOT_SUMMARY_ARTIFACT);
            let rendered = render_agent_status_markdown(&report);
            assert!(
                !rendered.contains("```bash\nripr pilot --root"),
                "{rendered}"
            );
            assert!(!warning.message.contains("  "), "{}", warning.message);
            Ok(warning.message.clone())
        };

        // Positive: python_first_use null, missing key, or a no-repair-card
        // status; the enabled routes name the check command and hand step.
        for first_use in [
            r#""python_first_use": null,"#,
            "",
            r#""python_first_use": {"status": "no_repair_cards", "repair_cards_total": 0},"#,
            r#""python_first_use": {"status": "no_python_findings", "repair_cards_total": 0},"#,
        ] {
            let message = stopped(&summary(
                "complete",
                "required",
                first_use,
                enabled_routes,
                "null",
            ))?;
            // The carried route keeps the pilot artifact's text; the rerun
            // hint status generates binds the selected root (#4000).
            for expected in [
                "routed the typescript, python code to `ripr check --root .`".to_string(),
                "status could not confirm a gap-bound start".to_string(),
                format!(
                    "If the workspace changed since that run, rerun `{}`",
                    pilot_select_command(&bound_root("."))
                ),
            ] {
                assert!(message.contains(&expected), "{message}");
            }
        }

        // A route not enabled in `[languages]` names the enable step and
        // promises no discriminator.
        let message = stopped(&summary(
            "complete",
            "required",
            "",
            r#"[{"language": "javascript", "enabled": false, "command": "ripr check --root ."}]"#,
            "null",
        ))?;
        assert!(
            message.contains("the typescript code is not enabled in ripr.toml [languages]"),
            "{message}"
        );
        assert!(
            message.contains(r#"add "typescript" to `[languages] enabled` in ripr.toml"#),
            "{message}"
        );
        assert!(!message.contains("discriminator"), "{message}");

        // A route without a language renders without a double space.
        let message = stopped(&summary(
            "complete",
            "required",
            "",
            r#"[{"enabled": true, "command": "ripr check --root ."}]"#,
            "null",
        ))?;
        assert!(
            message.contains("routed the code to `ripr check --root .`"),
            "{message}"
        );

        // Controls: every other summary keeps status on `select_seam`.
        for control in [
            summary("timed_out", "required", "", enabled_routes, "null"),
            summary("complete", "supplementary", "", enabled_routes, "null"),
            summary("complete", "not_detected", "", enabled_routes, "null"),
            summary(
                "complete",
                "required",
                r#""python_first_use": {"status": "analysis_unavailable", "repair_cards_total": 0},"#,
                enabled_routes,
                "null",
            ),
            summary(
                "complete",
                "required",
                "",
                enabled_routes,
                r#""ripr check --root .""#,
            ),
            summary(
                "complete",
                "required",
                "",
                r#"[{"language": "perl", "enabled": false, "command": null}]"#,
                "null",
            ),
            "{ not json".to_string(),
        ] {
            write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &control)?;
            let report = build_agent_status_report(&root, Path::new("."));
            let next = report
                .next_command
                .as_ref()
                .ok_or_else(|| format!("expected pilot for control {control}"))?;
            assert_eq!(next.step, "select_seam", "{control}");
            assert_eq!(
                next.command,
                pilot_select_command(&bound_root(".")),
                "{control}"
            );
        }
        std::fs::remove_file(root.join(PILOT_SUMMARY_ARTIFACT))
            .map_err(|err| format!("remove summary: {err}"))?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert_eq!(
            report.next_command.as_ref().map(|next| next.step.as_str()),
            Some("select_seam")
        );

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #5205 (Codex P1): a complete pilot run that excluded Rust ranks no
    /// seam and records no routed state, which used to fall through to
    /// `select_seam` — rerunning the same pilot forever. Status now stops
    /// and names the config-edit remedy.
    #[test]
    fn agent_status_stops_when_pilot_excluded_rust_from_scope() -> Result<(), String> {
        let root = unique_agent_status_test_dir("pilot-rust-excluded");
        let summary = |status: &str, seams: &str, repair: &str, excluded: &str| {
            format!(
                r#"{{"status": "{status}", "top_actionable_seams": {seams}, "language_routes": {{"state": "not_detected", "routes": []{excluded}}}, "next": {{"repair_command": {repair}}}}}"#
            )
        };
        // Positive: complete, no seams, no repair, exclusion present.
        let text = summary(
            "complete",
            "[]",
            "null",
            r#", "rust_excluded_from_scope": {"language": "rust", "file_count": 3, "enabled": false, "guidance": "g"}"#,
        );
        write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &text)?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert!(
            report.next_command.is_none(),
            "exclusion must stop, not loop: {:?}",
            report.next_command
        );
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_rust_excluded_no_repair_target")
            .ok_or_else(|| format!("expected an exclusion warning: {:?}", report.warnings))?;
        assert_eq!(warning.artifact, PILOT_SUMMARY_ARTIFACT);
        for expected in [
            "ranked no Rust gap because Rust is not enabled",
            "3 files not analyzed",
            crate::output::pilot::RUST_EXCLUDED_GUIDANCE,
        ] {
            assert!(warning.message.contains(expected), "{}", warning.message);
        }
        assert!(!warning.message.contains("  "), "{}", warning.message);

        // Controls: the exclusion member alone never stops an otherwise
        // actionable packet; each control keeps routing as before.
        let excluded = r#", "rust_excluded_from_scope": {"language": "rust", "file_count": 3, "enabled": false, "guidance": "g"}"#;
        for control in [
            // Missing member: the pre-#5205 shape still loops to select_seam.
            summary("complete", "[]", "null", ""),
            // Non-complete, ranked, or repairing packets divert elsewhere.
            summary("timed_out", "[]", "null", excluded),
            summary("complete", r#"[{"seam_id": "s"}]"#, "null", excluded),
            summary("complete", "[]", r#""ripr check --root .""#, excluded),
        ] {
            write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &control)?;
            let report = build_agent_status_report(&root, Path::new("."));
            assert!(
                !report
                    .warnings
                    .iter()
                    .any(|warning| warning.kind == "pilot_rust_excluded_no_repair_target"),
                "control must not raise the exclusion warning: {control}"
            );
        }

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #13340: status reads the failed evidence warm from the retained
    /// `repo-exposure.json` (typed fixtures: the consumer only reads the file),
    /// including a failure that coexists with a seam cap, and leaves the
    /// healthy shapes byte-identical.
    #[test]
    fn agent_status_reads_a_failed_evidence_warm_in_the_pilot_report() -> Result<(), String> {
        let root = unique_agent_status_test_dir("pilot-withheld-failed-warm");
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            r#"{"status": "complete", "top_actionable_seams": [], "withheld_static_limitations_total": 9, "next": {"repair_command": null}}"#,
        )?;
        let failure = r#"{"category": "producer_failure", "producer_stage": "seam_evidence", "scope": "pass_wide", "repair_route": "rerun"}"#;
        let cap = r#"{"category": "pilot_seam_budget_applied", "seams_analyzed": 5, "seams_total": 9, "limit_source": "default", "control": "RIPR_PILOT_SEAM_BUDGET", "repair_route": "raise"}"#;
        let warning_for = |report: &str| -> Result<String, String> {
            write_file(&root.join(PILOT_REPO_EXPOSURE_ARTIFACT), report)?;
            let status = build_agent_status_report(&root, Path::new("."));
            if status.next_command.is_some() {
                return Err(format!("must stop: {:?}", status.next_command));
            }
            status
                .warnings
                .iter()
                .find(|warning| {
                    warning.kind == "pilot_withheld_static_limitations_no_repair_target"
                })
                .map(|warning| warning.message.clone())
                .ok_or_else(|| format!("expected a withheld warning: {:?}", status.warnings))
        };

        let failed = warning_for(&format!(
            r#"{{"run_status": "limited_seam_evidence", "limitations": [{failure}]}}"#
        ))?;
        assert!(failed.contains("producer_failure"), "{failed}");
        assert!(
            failed.contains("rerun `ripr pilot` after the producer recovers"),
            "{failed}"
        );
        assert!(!failed.contains("withholds them again"), "{failed}");
        assert!(!failed.contains("no repair attempt applies"), "{failed}");
        assert!(!failed.contains("RIPR_PILOT_SEAM_BUDGET"), "{failed}");

        // Mixed: the failure outranks the cap in run_status, but the cap
        // entry still names its control.
        let mixed = warning_for(&format!(
            r#"{{"run_status": "limited_seam_evidence", "limitations": [{cap}, {failure}]}}"#
        ))?;
        assert!(mixed.contains("producer_failure"), "{mixed}");
        assert!(mixed.contains("RIPR_PILOT_SEAM_BUDGET"), "{mixed}");
        assert!(!mixed.contains("withholds them again"), "{mixed}");

        // The category alone is enough when run_status is a different status.
        let by_category = warning_for(&format!(
            r#"{{"run_status": "seam_limit_applied", "limitations": [{cap}, {failure}]}}"#
        ))?;
        assert!(by_category.contains("producer_failure"), "{by_category}");

        // A per-file producer_failure (no pass_wide scope) is not the
        // pass-wide failure, and a healthy report keeps the opaque story.
        let per_file = warning_for(
            r#"{"run_status": "complete", "limitations": [{"category": "producer_failure", "path": "src/lib.rs"}]}"#,
        )?;
        assert!(per_file.contains("withholds them again"), "{per_file}");
        let healthy = warning_for(r#"{"run_status": "complete"}"#)?;
        assert!(healthy.contains("no repair attempt applies"), "{healthy}");
        assert!(!healthy.contains("producer_failure"), "{healthy}");

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #5497: a complete pilot run that withheld every seam as a static
    /// limitation ranks nothing, so `select_seam` would rerun the same pilot
    /// forever. Status stops and names the inspection route.
    #[test]
    fn agent_status_stops_when_pilot_withheld_every_seam() -> Result<(), String> {
        let root = unique_agent_status_test_dir("pilot-withheld");
        let summary = |status: &str, seams: &str, repair: &str, withheld: &str| {
            format!(
                r#"{{"status": "{status}", "top_actionable_seams": {seams}, "withheld_static_limitations_total": {withheld}, "next": {{"repair_command": {repair}}}}}"#
            )
        };
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &summary("complete", "[]", "null", "138"),
        )?;
        write_file(
            &root.join(PILOT_REPO_EXPOSURE_ARTIFACT),
            r#"{"run_status": "complete"}"#,
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert!(
            report.next_command.is_none(),
            "withheld-only pilot must stop, not loop: {:?}",
            report.next_command
        );
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_withheld_static_limitations_no_repair_target")
            .ok_or_else(|| format!("expected a withheld warning: {:?}", report.warnings))?;
        assert_eq!(warning.artifact, PILOT_SUMMARY_ARTIFACT);
        for expected in [
            "withheld 138 items whose static evidence is unknown or opaque",
            "target/ripr/pilot/repo-exposure.md",
            "no repair attempt applies until a gap ranks",
        ] {
            assert!(warning.message.contains(expected), "{}", warning.message);
        }

        // A seam limit cut the classified seams: gaps may sit past the cut,
        // so the warning names raising the limit, not "no repair applies".
        write_file(
            &root.join(PILOT_REPO_EXPOSURE_ARTIFACT),
            r#"{"run_status": "seam_limit_applied"}"#,
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert!(report.next_command.is_none(), "{:?}", report.next_command);
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_withheld_static_limitations_no_repair_target")
            .ok_or_else(|| format!("expected a withheld warning: {:?}", report.warnings))?;
        for expected in [
            "withheld at least 138 items",
            "repairable gaps may sit past the cut",
            "raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT",
        ] {
            assert!(warning.message.contains(expected), "{}", warning.message);
        }
        assert!(
            !warning.message.contains("no repair attempt applies"),
            "{}",
            warning.message
        );
        std::fs::remove_file(root.join(PILOT_REPO_EXPOSURE_ARTIFACT))
            .map_err(|err| format!("remove repo exposure: {err}"))?;

        // Without the repo exposure report status cannot rule out a cut, so
        // it fails closed: no "no repair applies", and the limit is named.
        let report = build_agent_status_report(&root, Path::new("."));
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_withheld_static_limitations_no_repair_target")
            .ok_or_else(|| format!("expected a withheld warning: {:?}", report.warnings))?;
        for expected in [
            "is missing or unreadable, so status cannot tell whether an analysis limit cut the run",
            "raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT",
        ] {
            assert!(warning.message.contains(expected), "{}", warning.message);
        }
        assert!(
            !warning.message.contains("no repair attempt applies"),
            "{}",
            warning.message
        );

        // Controls: nothing withheld (the old empty ranking), a pre-0.3
        // summary without the field, a timed-out run, and a ranked seam all
        // keep their previous routing.
        for control in [
            summary("complete", "[]", "null", "0"),
            r#"{"status": "complete", "top_actionable_seams": [], "next": {"repair_command": null}}"#
                .to_string(),
            summary("timed_out", "[]", "null", "null"),
            // Only the status differs from the stopping summary.
            summary("partial", "[]", "null", "138"),
            summary("complete", r#"[{"seam_id": "s"}]"#, "null", "5"),
        ] {
            write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &control)?;
            let report = build_agent_status_report(&root, Path::new("."));
            assert!(
                !report.warnings.iter().any(|warning| warning.kind
                    == "pilot_withheld_static_limitations_no_repair_target"),
                "control must not raise the withheld warning: {control}"
            );
        }

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #9371: a complete pilot run that ranked and withheld nothing because a
    /// parse limit declined Rust files must name them, not rerun pilot.
    #[test]
    fn agent_status_names_declined_files_when_pilot_ranks_and_withholds_nothing()
    -> Result<(), String> {
        let root = unique_agent_status_test_dir("pilot-declined-only");
        let summary = |status: &str, seams: &str, repair: &str, declined: &str| {
            format!(
                r#"{{"status": "{status}", "top_actionable_seams": {seams}, "withheld_static_limitations_total": 0, "next": {{"repair_command": {repair}}}{declined}}}"#
            )
        };
        let declined = r#", "declined_rust_files": {"file_count": 3, "files": [{"path": "src/deep.rs", "reason": "rust_nesting_budget"}, {"path": "src/b.rs", "reason": "x"}], "files_omitted": 1, "guidance": "g"}"#;
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &summary("complete", "[]", "null", declined),
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert!(
            report.next_command.is_none(),
            "declined-only pilot must stop, not loop: {:?}",
            report.next_command
        );
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target")
            .ok_or_else(|| format!("expected a declined warning: {:?}", report.warnings))?;
        assert_eq!(warning.artifact, PILOT_SUMMARY_ARTIFACT);
        for expected in [
            "3 Rust files (`src/deep.rs`, `src/b.rs` and 1 more)",
            "Split the file(s) below the Rust parse budget",
            "declines them again",
            "then rerun `ripr pilot --root ",
        ] {
            assert!(warning.message.contains(expected), "{}", warning.message);
        }

        assert!(
            !warning.message.contains("RIPR_PILOT_SEAM_BUDGET"),
            "{}",
            warning.message
        );

        // A seam limit that also cut the run keeps its remedy.
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &summary(
                "complete",
                "[]",
                "null",
                &declined.replacen(
                    "\"declined_rust_files\"",
                    "\"seam_limit\": {\"analyzed\": 1, \"total\": 2, \"source\": \"s\"}, \"declined_rust_files\"",
                    1,
                ),
            ),
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target")
            .ok_or_else(|| format!("expected a declined warning: {:?}", report.warnings))?;
        for expected in [
            "Split the file(s) below the Rust parse budget",
            "raise or remove RIPR_PILOT_SEAM_BUDGET and RIPR_REPO_EXPOSURE_SEAM_LIMIT",
        ] {
            assert!(warning.message.contains(expected), "{}", warning.message);
        }

        // #13340: a failed evidence pass named by the summary (or the repo
        // exposure report) adds its own transient step beside the repair.
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &summary("complete", "[]", "null", declined),
        )?;
        let plain = build_agent_status_report(&root, Path::new("."));
        let plain = plain
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target")
            .ok_or("expected a declined warning")?
            .message
            .clone();
        assert!(!plain.contains("producer_failure"), "{plain}");
        let failure = r#"{"category": "producer_failure", "producer_stage": "seam_evidence", "scope": "pass_wide", "repair_route": "rerun"}"#;
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &summary(
                "complete",
                "[]",
                "null",
                &declined.replacen(
                    "\"declined_rust_files\"",
                    &format!(
                        "\"inventory_evidence_limitations\": [{failure}], \"declined_rust_files\""
                    ),
                    1,
                ),
            ),
        )?;
        let by_summary = build_agent_status_report(&root, Path::new("."));
        let by_summary = by_summary
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target")
            .ok_or("expected a declined warning")?
            .message
            .clone();
        assert!(by_summary.contains("producer_failure"), "{by_summary}");
        assert!(by_summary.contains("may be transient"), "{by_summary}");
        assert!(by_summary.contains("Split the file(s)"), "{by_summary}");
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &summary("complete", "[]", "null", declined),
        )?;
        write_file(
            &root.join(PILOT_REPO_EXPOSURE_ARTIFACT),
            &format!(r#"{{"run_status": "limited_seam_evidence", "limitations": [{failure}]}}"#),
        )?;
        let by_report = build_agent_status_report(&root, Path::new("."));
        let by_report = by_report
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target")
            .ok_or("expected a declined warning")?
            .message
            .clone();
        assert!(by_report.contains("may be transient"), "{by_report}");
        // A healthy report beside the same summary keeps the plain message.
        write_file(
            &root.join(PILOT_REPO_EXPOSURE_ARTIFACT),
            r#"{"run_status": "limited_declined_files"}"#,
        )?;
        let healthy = build_agent_status_report(&root, Path::new("."));
        let healthy = healthy
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target")
            .ok_or("expected a declined warning")?
            .message
            .clone();
        assert_eq!(healthy, plain);

        // Controls: each keeps its previous routing.
        for control in [
            // Nothing declined, and a zero count.
            summary("complete", "[]", "null", ""),
            summary(
                "complete",
                "[]",
                "null",
                r#", "declined_rust_files": {"file_count": 0, "files": []}"#,
            ),
            // Non-complete, ranked, or repairing packets divert elsewhere.
            summary("timed_out", "[]", "null", declined),
            summary("complete", r#"[{"seam_id": "s"}]"#, "null", declined),
            summary("complete", "[]", r#""ripr check --root .""#, declined),
        ] {
            write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &control)?;
            let report = build_agent_status_report(&root, Path::new("."));
            assert!(
                !report
                    .warnings
                    .iter()
                    .any(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target"),
                "control must not raise the declined warning: {control}"
            );
        }

        // Withheld seams keep the withheld warning, which already names the
        // declined files.
        write_file(
            &root.join(PILOT_REPO_EXPOSURE_ARTIFACT),
            r#"{"run_status": "limited_declined_files"}"#,
        )?;
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &summary("complete", "[]", "null", declined).replace(
                "\"withheld_static_limitations_total\": 0",
                "\"withheld_static_limitations_total\": 4",
            ),
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert!(
            report.warnings.iter().any(|warning| warning.kind
                == "pilot_withheld_static_limitations_no_repair_target"
                && warning
                    .message
                    .contains("declined Rust files with a parse limit"))
                && !report
                    .warnings
                    .iter()
                    .any(|warning| warning.kind == "pilot_declined_rust_files_no_repair_target"),
            "{:?}",
            report.warnings
        );

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #5205/#5248 review: a packet that routes preview files to check AND
    /// excludes Rust keeps both warnings — the route hand-off and the
    /// exclusion's config remedy — instead of dropping the remedy.
    #[test]
    fn agent_status_keeps_rust_exclusion_alongside_check_routes() -> Result<(), String> {
        let root = unique_agent_status_test_dir("pilot-routed-plus-excluded");
        let text = r#"{"status": "complete", "top_actionable_seams": [], "language_routes": {"state": "required", "routes": [{"language": "python", "enabled": true, "command": "ripr check --root ."}], "rust_excluded_from_scope": {"language": "rust", "file_count": 2, "enabled": false, "guidance": "g"}}, "next": {"repair_command": null}}"#;
        write_file(&root.join(PILOT_SUMMARY_ARTIFACT), text)?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert!(
            report.next_command.is_none(),
            "routed plus excluded must stop: {:?}",
            report.next_command
        );
        for kind in [
            "pilot_routed_to_check_no_repair_target",
            "pilot_rust_excluded_no_repair_target",
        ] {
            assert!(
                report.warnings.iter().any(|warning| warning.kind == kind),
                "expected {kind}: {:?}",
                report.warnings
            );
        }

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #5205/#5248 review: a Python repair card plus a Rust exclusion keeps
    /// the card as the preferred action and the exclusion's config remedy
    /// alongside it.
    #[test]
    fn agent_status_keeps_rust_exclusion_alongside_python_card() -> Result<(), String> {
        let root = unique_agent_status_test_dir("pilot-card-plus-excluded");
        let text = r#"{"status": "complete", "top_actionable_seams": [], "python_first_use": {"status": "ready", "repair_cards_total": 1, "top_repair_card": {"missing_discriminator": "d", "verify_command": "v"}}, "language_routes": {"rust_excluded_from_scope": {"language": "rust", "file_count": 3, "enabled": false, "guidance": "g"}}, "next": {"repair_command": null}}"#;
        write_file(&root.join(PILOT_SUMMARY_ARTIFACT), text)?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert!(
            report.next_command.is_none(),
            "card plus excluded must stop: {:?}",
            report.next_command
        );
        for kind in [
            "pilot_python_repair_card_no_agent_repair",
            "pilot_rust_excluded_no_repair_target",
        ] {
            assert!(
                report.warnings.iter().any(|warning| warning.kind == kind),
                "expected {kind}: {:?}",
                report.warnings
            );
        }

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #4227 onboarding Python walk: a complete pilot run that ranked no seam
    /// and recorded no repair start but produced a Python preview repair card
    /// used to send status back to `ripr pilot`, which records the same card
    /// again. Status now stops and names the first-pr route for the card.
    #[test]
    fn agent_status_routes_a_pilot_python_repair_card_to_first_pr() -> Result<(), String> {
        let root = unique_agent_status_test_dir("pilot-python-card");
        // #11395: status withholds the pilot route for a root pilot would refuse.
        write_file(&root.join("Cargo.toml"), "[package]\nname = \"x\"\n")?;
        let summary = |status: &str, seams: &str, first_use: &str, repair: &str| {
            format!(
                r#"{{"status": "{status}", "top_actionable_seams": {seams}, "python_first_use": {first_use}, "language_routes": {{"state": "required", "routes": [{{"language": "python", "enabled": true, "command": "ripr check --root ."}}]}}, "next": {{"repair_command": {repair}}}}}"#
            )
        };
        let ready = r#"{"status": "ready", "repair_cards_total": 1, "top_repair_card": {"missing_discriminator": "amount == DISCOUNT_THRESHOLD", "verify_command": "pytest tests/test_pricing.py::test_discount"}}"#;
        write_file(
            &root.join(PILOT_SUMMARY_ARTIFACT),
            &summary("complete", "[]", ready, "null"),
        )?;
        let report = build_agent_status_report(&root, Path::new("."));
        assert!(report.next_command.is_none(), "{:?}", report.next_command);
        let warning = report
            .warnings
            .iter()
            .find(|warning| warning.kind == "pilot_python_repair_card_no_agent_repair")
            .ok_or_else(|| format!("expected a Python card warning: {:?}", report.warnings))?;
        assert_eq!(warning.artifact, PILOT_SUMMARY_ARTIFACT);
        for expected in [
            "produced a Python preview repair card for the missing check `amount == DISCOUNT_THRESHOLD`",
            "running pilot again unchanged records the same card",
            "`ripr first-pr --root",
            "(`pytest tests/test_pricing.py::test_discount`)",
            "then rerun `ripr check --root",
            "If the workspace changed since that run, rerun `ripr pilot --root",
        ] {
            assert!(warning.message.contains(expected), "{}", warning.message);
        }
        // The card names the gap as "the missing check", never the internal term.
        assert!(
            !warning.message.contains("discriminator"),
            "{}",
            warning.message
        );
        let rendered = render_agent_status_markdown(&report);
        assert!(
            !rendered.contains("```bash\nripr pilot --root"),
            "{rendered}"
        );

        // #15302: a nested project's card names its directory.
        #[cfg(not(windows))]
        {
            let nested = r#"{"status": "ready", "repair_cards_total": 1, "top_repair_card": {"missing_discriminator": "qty >= 5", "verify_command": "python -m pytest tests/test_price.py::test_discount", "verify_cwd": "py"}}"#;
            write_file(
                &root.join(PILOT_SUMMARY_ARTIFACT),
                &summary("complete", "[]", nested, "null"),
            )?;
            let report = build_agent_status_report(&root, Path::new("."));
            let warning = report
                .warnings
                .iter()
                .find(|warning| warning.kind == "pilot_python_repair_card_no_agent_repair")
                .ok_or_else(|| format!("expected a nested card warning: {:?}", report.warnings))?;
            assert!(
                warning.message.contains(
                    "(`(cd -- py && python -m pytest tests/test_price.py::test_discount)`)"
                ),
                "{}",
                warning.message
            );
        }

        // Controls: a ranked seam, a recorded repair start, an incomplete run,
        // or a ready status without cards keeps status on `select_seam`.
        for control in [
            summary("timed_out", "[]", ready, "null"),
            summary("complete", "[]", ready, r#""ripr check --root .""#),
            summary(
                "complete",
                "[]",
                r#"{"status": "ready", "repair_cards_total": 0}"#,
                "null",
            ),
        ] {
            write_file(&root.join(PILOT_SUMMARY_ARTIFACT), &control)?;
            let report = build_agent_status_report(&root, Path::new("."));
            let next = report
                .next_command
                .as_ref()
                .ok_or_else(|| format!("expected pilot for control {control}"))?;
            assert_eq!(next.step, "select_seam", "{control}");
        }

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    /// #10698: the pilot-routing messages print the gap-bound start bare on
    /// a clean tree, but name the commit step first when the analyzed tree has
    /// uncommitted production files, since the start refuses to begin then.
    #[test]
    fn pilot_routing_messages_name_the_commit_before_a_start_on_a_dirty_tree() -> Result<(), String>
    {
        let route = |uncommitted: &[&str]| crate::app::GapRepairRoute {
            finding_id: "f".to_string(),
            gap_id: "gap-1".to_string(),
            base: "main".to_string(),
            uncommitted_files: uncommitted.iter().map(|file| file.to_string()).collect(),
        };
        let routes = PilotCheckRoutes {
            commands: vec!["ripr check --root .".to_string()],
            enabled_languages: vec!["python".to_string()],
            disabled_config_languages: Vec::new(),
        };
        let card = PilotPythonCard {
            missing_discriminator: None,
            verify_command: None,
        };
        let start = "ripr agent repair --gap-id gap-1 --base main --root . --phase before";
        let clean = PilotGapStart::from_route(".", &route(&[]));
        let dirty = PilotGapStart::from_route(".", &route(&["src/pricing.py"]));
        let commit = "git -C . --literal-pathspecs commit -m \"<message>\" -- src/pricing.py";

        // A decoy-cwd user needs the commit anchored at the analyzed root.
        // The expectation goes through the same production quoting the
        // producer uses (`shell_arg` renders console-quoted on Windows and
        // single-quoted on Unix, the #10833 expectation pattern), so the
        // anchored commit step stays discriminated on both hosts (#10996).
        let anchored = PilotGapStart::from_route("/repo root", &route(&["src/[ab].py"]));
        let anchored_message =
            pilot_routed_to_check_message(&routes, "/repo root", Some(&anchored));
        let anchored_commit = format!(
            "git -C {} --literal-pathspecs commit -m \"<message>\" -- {}",
            shell_arg("/repo root"),
            shell_arg("src/[ab].py")
        );
        assert!(
            anchored_message.contains(&anchored_commit),
            "Expected message to contain:\n{anchored_commit}\n\nActual message:\n{anchored_message}"
        );

        let clean_routed = pilot_routed_to_check_message(&routes, ".", Some(&clean));
        let clean_card = pilot_python_repair_card_message(&card, ".", Some(&clean));
        for message in [&clean_routed, &clean_card] {
            assert!(message.contains(&format!("`{start}`")), "{message}");
            assert!(!message.contains("git commit"), "{message}");
        }
        let dirty_routed = pilot_routed_to_check_message(&routes, ".", Some(&dirty));
        let dirty_card = pilot_python_repair_card_message(&card, ".", Some(&dirty));
        for message in [&dirty_routed, &dirty_card] {
            let start_at = message
                .find(&format!("`{start}`"))
                .ok_or_else(|| format!("start missing: {message}"))?;
            assert!(
                message[start_at..].contains(&format!(
                    "first committing your production change with `{commit}`"
                )),
                "{message}"
            );
        }
        Ok(())
    }

    /// A seam known only from the receipt, with no workflow directory: the
    /// first missing artifact would be a redirect into that missing directory,
    /// so status starts a repair attempt instead.
    #[test]
    fn agent_status_never_redirects_into_a_missing_workflow_directory() -> Result<(), String> {
        let root = unique_agent_status_test_dir("receipt-only");
        write_file(
            &root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
            r#"{"seam":{"seam_id":"from-receipt"}}"#,
        )?;

        let report = build_agent_status_report(&root, Path::new("repo root"));
        let next = report
            .next_command
            .as_ref()
            .ok_or_else(|| "expected a next command".to_string())?;
        assert_eq!(report.missing_commands[0].step, "before_snapshot");
        assert_eq!(next.step, "repair_attempt_before");
        assert_eq!(
            next.command,
            format!(
                "ripr agent repair --root {} --seam-id from-receipt --phase before",
                shell_arg(&bound_root("repo root"))
            )
        );
        assert!(!next.command.contains('>'));

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        Ok(())
    }

    #[test]
    fn agent_status_emits_all_missing_command_templates() {
        let artifacts = ARTIFACTS
            .iter()
            .map(|def| AgentStatusArtifact {
                name: def.name.to_string(),
                label: def.label.to_string(),
                path: def.path.to_string(),
                present: false,
                bytes: None,
                modified: None,
            })
            .collect::<Vec<_>>();
        let seam = AgentStatusSeam {
            seam_id: "seam-a".to_string(),
            source: "agent_verify".to_string(),
        };
        let commands = missing_commands(Path::new("."), Some(&seam), &artifacts);

        assert_eq!(commands.len(), 7);
        assert!(commands.iter().any(|command| {
            command.step == "after_snapshot"
                && command.command
                    == check_repo_exposure_command(
                        &bound_root("."),
                        "draft",
                        WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
                    )
        }));
        assert!(commands.iter().any(|command| {
            command.step == "analysis_outcome"
                && command.command
                    == check_analysis_outcome_command(
                        &bound_root("."),
                        "draft",
                        WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT,
                    )
        }));
        assert!(commands.iter().any(|command| {
            command.step == "agent_brief"
                && command.command
                    == agent_brief_command(
                        &bound_root("."),
                        "seam-a",
                        WORKFLOW_AGENT_BRIEF_ARTIFACT,
                    )
        }));
        assert!(commands.iter().any(|command| {
            command.step == "agent_verify"
                && command.command
                    == agent_verify_command(
                        &bound_root("."),
                        WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
                        WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
                        Some(WORKFLOW_AGENT_VERIFY_ARTIFACT),
                    )
        }));
        assert!(commands.iter().any(|command| {
            command.step == "agent_receipt"
                && command.command
                    == format!(
                        "ripr agent receipt --root {} --verify-json target/ripr/workflow/agent-verify.json --seam-id seam-a --json --out target/ripr/reports/agent-receipt.json",
                        shell_arg(&bound_root("."))
                    )
        }));
    }

    #[test]
    fn agent_status_quotes_paths_with_spaces() {
        // Issue #3872: the redirect anchors at the resolved root, so the
        // quoted expectation names the anchored absolute target. The quoting
        // form is host-dependent (#7729): single quotes off Windows, double
        // quotes on it.
        let quote = |value: &str| shell_arg(value);
        let command = agent_packet_command("repo root", "seam-a", WORKFLOW_AGENT_PACKET_ARTIFACT);
        assert!(
            command.starts_with(&format!(
                "ripr agent packet --root {} --seam-id seam-a --json > ",
                quote("repo root")
            )),
            "root must stay host-quoted: {command}"
        );
        assert!(
            command.ends_with(&format!(
                "/repo root/target/ripr/workflow/agent-packet.json{}",
                if cfg!(windows) { "\"" } else { "'" }
            )),
            "redirect must anchor under the resolved root: {command}"
        );
    }

    fn canonical_test_manifest(state: RepairAttemptState) -> Result<RepairAttemptManifest, String> {
        Ok(RepairAttemptManifest {
            schema_version: "0.1".to_string(),
            kind: "repair".to_string(),
            repair_attempt_id: RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")
                .map_err(|error| error.to_string())?,
            state,
            root: ".".to_string(),
            repository_head: "abc123".to_string(),
            producer_version: "test".to_string(),
            seam_id: "seam:demo".to_string(),
            gap_binding: None,
            created_unix_ms: 0,
            artifacts: Vec::new(),
            next_command: "ripr agent repair --phase after".to_string(),
            limitations: Vec::new(),
            non_claims: Vec::new(),
            after: None,
            focused_receipt_evaluation: None,
            last_after_refusal: None,
            after_refusal_count: 0,
            after_refusal_history: Vec::new(),
            terminal_artifacts: Vec::new(),
            store: None,
        })
    }

    fn canonical_test_view() -> AgentStatusRepairAttempt {
        AgentStatusRepairAttempt {
            attempt_id: "repair-attempt-0123456789abcdef01234567".to_string(),
            seam_id: "seam:demo".to_string(),
            gap_base: None,
            legacy_gap_binding: false,
            state: "awaiting_edit",
            head_current: Some(true),
            disposition: "resumable",
            baseline: RepairAttemptBaselineReading::Unambiguous,
            manifest: "target/ripr/repair-attempts/repair-attempt-01/attempt.json".to_string(),
            command: Some("ripr agent repair --phase after".to_string()),
            start_withheld: false,
            evidence_head: "abc123".to_string(),
            receipt: AgentStatusAttemptReceipt::NotApplicable,
            last_after_refusal: None,
            diverged_recovery: None,
            focused_recovery: None,
        }
    }

    fn open_gap_reading() -> AgentReceiptReading {
        AgentReceiptReading {
            status: Some("advisory".to_string()),
            movement: Some("unchanged".to_string()),
            receipt_state: "unchanged".to_string(),
            recommended_action: None,
            analysis_outcome_error: None,
            verification_status: None,
            test_changed: None,
            reported_test_run: None,
        }
    }

    /// #10984: the aggregate status of a current finished gap-bound attempt
    /// is not `incomplete` solely because legacy seam files are absent, and
    /// every unconfirmed variant keeps the absence counted.
    #[test]
    fn finished_gap_attempt_is_not_incomplete_for_absent_legacy_artifacts() {
        let improved = || AgentReceiptReading {
            movement: Some("improved".to_string()),
            receipt_state: crate::output::receipt_lifecycle::RECEIPT_MOVEMENT_IMPROVED.to_string(),
            ..open_gap_reading()
        };
        assert!(
            improved().shows_gap_closed(),
            "positive reading must close the gap"
        );
        assert!(
            !open_gap_reading().shows_gap_closed(),
            "unchanged reading must not close the gap"
        );
        let finished = || {
            let mut attempt = canonical_test_view();
            attempt.gap_base = Some("0d2028aa".to_string());
            attempt.state = "ready_to_finish";
            attempt.disposition = "finished";
            attempt.command = None;
            attempt.receipt = AgentStatusAttemptReceipt::Issued {
                path: "receipt.json".to_string(),
                reading: Box::new(improved()),
            };
            attempt
        };
        let report = |attempt: AgentStatusRepairAttempt| AgentStatusReport {
            root: ".".to_string(),
            seam: None,
            artifacts: vec![AgentStatusArtifact {
                name: "agent_brief".to_string(),
                label: "agent brief".to_string(),
                path: "target/ripr/workflow/agent-brief.md".to_string(),
                present: false,
                bytes: None,
                modified: None,
            }],
            repair_attempts: vec![attempt],
            missing_commands: Vec::new(),
            next_command: None,
            warnings: Vec::new(),
        };
        assert_eq!(report(finished()).status(), "complete");

        let mut seam_bound = finished();
        seam_bound.gap_base = None;
        assert_eq!(report(seam_bound).status(), "incomplete");

        let mut legacy = finished();
        legacy.legacy_gap_binding = true;
        assert_eq!(report(legacy).status(), "incomplete");

        let mut historical = finished();
        historical.head_current = Some(false);
        assert_eq!(report(historical).status(), "incomplete");

        let mut unknown_head = finished();
        unknown_head.head_current = None;
        assert_eq!(report(unknown_head).status(), "incomplete");

        let mut unavailable = finished();
        unavailable.receipt = AgentStatusAttemptReceipt::Unavailable {
            path: None,
            reason: "retained terminal evidence is missing".to_string(),
        };
        assert_eq!(report(unavailable).status(), "incomplete");

        let mut not_advisory = finished();
        not_advisory.receipt = AgentStatusAttemptReceipt::Issued {
            path: "receipt.json".to_string(),
            reading: Box::new(AgentReceiptReading {
                status: Some("invalid".to_string()),
                ..improved()
            }),
        };
        assert_eq!(report(not_advisory).status(), "incomplete");

        let mut open_gap = finished();
        open_gap.receipt = AgentStatusAttemptReceipt::Issued {
            path: "receipt.json".to_string(),
            reading: Box::new(open_gap_reading()),
        };
        assert_eq!(report(open_gap).status(), "incomplete");
    }

    /// Every status class routes its arm through the canonical decision:
    /// the DTO class selects after/restart/none, and the arm prose is
    /// unchanged. The (class, DTO class, step) rows below are the mapping
    /// contract.
    #[test]
    fn canonical_decision_selects_the_status_arm() -> Result<(), String> {
        struct Row {
            status_class: &'static str,
            manifest_state: RepairAttemptState,
            receipt: fn() -> AgentStatusAttemptReceipt,
            dto_class: crate::domain::NextActionClass,
            step: Option<&'static str>,
        }
        let rows = vec![
            Row {
                status_class: "awaiting_edit",
                manifest_state: RepairAttemptState::AwaitingEdit,
                receipt: || AgentStatusAttemptReceipt::NotApplicable,
                dto_class: crate::domain::NextActionClass::SatisfyPrerequisite,
                step: Some("repair_attempt_after"),
            },
            Row {
                status_class: "prepared",
                manifest_state: RepairAttemptState::Prepared,
                receipt: || AgentStatusAttemptReceipt::NotApplicable,
                dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
                step: Some("repair_attempt_before"),
            },
            Row {
                status_class: "stale",
                manifest_state: RepairAttemptState::Stale,
                receipt: || AgentStatusAttemptReceipt::NotApplicable,
                dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
                step: Some("repair_attempt_before"),
            },
            Row {
                status_class: "incomparable",
                manifest_state: RepairAttemptState::Incomparable,
                receipt: || AgentStatusAttemptReceipt::NotApplicable,
                dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
                step: Some("repair_attempt_before"),
            },
            Row {
                status_class: "failed",
                manifest_state: RepairAttemptState::Failed,
                receipt: || AgentStatusAttemptReceipt::NotApplicable,
                dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
                step: Some("repair_attempt_before"),
            },
            Row {
                status_class: "limited",
                manifest_state: RepairAttemptState::ReadyToFinish,
                receipt: || AgentStatusAttemptReceipt::Issued {
                    path: "receipt.json".to_string(),
                    reading: Box::new(open_gap_reading()),
                },
                dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
                step: Some("repair_attempt_before"),
            },
            Row {
                status_class: "limited",
                manifest_state: RepairAttemptState::AwaitingEdit,
                receipt: || AgentStatusAttemptReceipt::NotApplicable,
                dto_class: crate::domain::NextActionClass::InspectDetails,
                step: None,
            },
            Row {
                status_class: "corrupt_or_unavailable",
                manifest_state: RepairAttemptState::ReadyToFinish,
                receipt: || AgentStatusAttemptReceipt::Unreadable,
                dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
                step: Some("repair_attempt_before"),
            },
            Row {
                status_class: "legacy_compatibility_only",
                manifest_state: RepairAttemptState::ReadyToFinish,
                receipt: || AgentStatusAttemptReceipt::NotIssued,
                dto_class: crate::domain::NextActionClass::RetryCurrentSubject,
                step: Some("repair_attempt_before"),
            },
            Row {
                status_class: "legacy_compatibility_only",
                manifest_state: RepairAttemptState::ReadyToFinish,
                receipt: || AgentStatusAttemptReceipt::Issued {
                    path: "receipt.json".to_string(),
                    reading: Box::new(open_gap_reading()),
                },
                dto_class: crate::domain::NextActionClass::InspectDetails,
                step: None,
            },
            Row {
                status_class: "finished_current",
                manifest_state: RepairAttemptState::ReadyToFinish,
                receipt: || AgentStatusAttemptReceipt::Issued {
                    path: "receipt.json".to_string(),
                    reading: Box::new(open_gap_reading()),
                },
                dto_class: crate::domain::NextActionClass::TerminalNoAction,
                step: None,
            },
            Row {
                status_class: "finished_historical",
                manifest_state: RepairAttemptState::ReadyToFinish,
                receipt: || AgentStatusAttemptReceipt::Issued {
                    path: "receipt.json".to_string(),
                    reading: Box::new(open_gap_reading()),
                },
                dto_class: crate::domain::NextActionClass::TerminalNoAction,
                step: None,
            },
        ];
        for row in rows {
            let manifest = canonical_test_manifest(row.manifest_state)?;
            let mut view = canonical_test_view();
            view.receipt = (row.receipt)();
            let manifest_label = "store/repair-attempt-01/attempt.json";
            let canonical = canonical_next_action_for_attempt(
                &manifest,
                &view,
                row.status_class,
                ".",
                manifest_label,
                "",
                false,
            )
            .map_err(|error| format!("{} must project: {error}", row.status_class))?;
            if canonical.action_class() != row.dto_class {
                return Err(format!(
                    "{} decided {}, expected {}",
                    row.status_class,
                    canonical.action_class().as_str(),
                    row.dto_class.as_str()
                ));
            }
            // The canonical decision is never executable: status commands
            // are recorded lines, not specs.
            if canonical.is_executable() || canonical.command().is_some() {
                return Err(format!(
                    "{} decision must not be executable",
                    row.status_class
                ));
            }
            let action =
                attempt_next_action(&manifest, &view, row.status_class, ".", manifest_label, "");
            match (action.as_ref(), row.step) {
                (Some(command), Some(step)) if command.step == step => {}
                (None, None) => {}
                (got, want) => {
                    return Err(format!(
                        "{} armed {:?}, expected step {want:?}",
                        row.status_class,
                        got.map(|command| command.step.as_str())
                    ));
                }
            }
        }
        Ok(())
    }

    /// A terminal attempt's recorded after-phase refusal (the edit cage's
    /// narration, persisted beside the verdict, #7378) must reach the
    /// restart reason `agent status` prints: without the projection the
    /// message can only repeat "ended failed" and a fresh session restarts
    /// blind to the cause the refusal names.
    #[test]
    fn failed_restart_reason_projects_the_recorded_terminal_refusal() -> Result<(), String> {
        let manifest = canonical_test_manifest(RepairAttemptState::Failed)?;
        let mut view = canonical_test_view();
        view.last_after_refusal = Some(AgentStatusAfterRefusal {
            reason: "the edit cage refused 1 path(s); only the packet's allowed test surface may change: src/lib.rs (ForbiddenPath). To recover: undo the refused changes, then start a new attempt.".to_string(),
            recorded_unix_ms: 1_700_000_000_000,
            refusal_count: 1,
            retry_budget_exhausted: false,
            history: Vec::new(),
        });
        let action = attempt_next_action(
            &manifest,
            &view,
            "failed",
            ".",
            "store/repair-attempt-01/attempt.json",
            "",
        )
        .ok_or_else(|| "the failed class must arm a restart command".to_string())?;
        if action.step != "repair_attempt_before" {
            return Err(format!("unexpected step: {}", action.step));
        }
        if !action.reason.contains("ended failed") || !action.reason.contains("ForbiddenPath") {
            return Err(format!(
                "the restart reason lost the recorded refusal: {}",
                action.reason
            ));
        }
        Ok(())
    }

    #[test]
    fn canonical_subject_root_uses_the_bound_root_not_the_manifest() -> Result<(), String> {
        // The fixture manifest records "." (the before phase's spelling);
        // the subject must name the caller's bound root (#3999), matching
        // the recorded restart/after commands.
        let manifest = canonical_test_manifest(RepairAttemptState::ReadyToFinish)?;
        let view = canonical_test_view();
        let canonical = canonical_next_action_for_attempt(
            &manifest,
            &view,
            "finished_current",
            "/repo/checkout",
            "store/repair-attempt-01/attempt.json",
            "",
            false,
        )?;
        if canonical.subject().root.as_str() != "/repo/checkout" {
            return Err(format!(
                "subject root must be the bound root, got {:?}",
                canonical.subject().root
            ));
        }
        Ok(())
    }

    #[test]
    fn canonical_terminal_status_carries_receipt_details() -> Result<(), String> {
        let manifest = canonical_test_manifest(RepairAttemptState::ReadyToFinish)?;
        let view = canonical_test_view();
        let manifest_label = "store/repair-attempt-01/attempt.json";
        let canonical = canonical_next_action_for_attempt(
            &manifest,
            &view,
            "finished_current",
            ".",
            manifest_label,
            "",
            false,
        )?;
        match canonical.stop() {
            Some(crate::domain::NextActionStop::TerminalComplete { receipt_ref })
                if receipt_ref == manifest_label => {}
            other => {
                return Err(format!(
                    "terminal status stop must name the manifest, got {other:?}"
                ));
            }
        }
        if canonical.alternatives().is_empty() {
            return Err("terminal status must carry its details alternative".to_string());
        }
        if attempt_next_action(
            &manifest,
            &view,
            "finished_current",
            ".",
            manifest_label,
            "",
        )
        .is_some()
        {
            return Err("terminal status armed a continue command".to_string());
        }
        Ok(())
    }

    #[test]
    fn canonical_status_json_embeds_the_decision() -> Result<(), String> {
        let manifest = canonical_test_manifest(RepairAttemptState::AwaitingEdit)?;
        let view = canonical_test_view();
        let report = AgentAttemptStatusReport {
            root: ".".to_string(),
            store: AgentAttemptStatusStore {
                locator: "target/ripr/repair-attempts".to_string(),
                location_class: "default_repository",
                currentness: "present",
            },
            attempt: AgentAttemptStatusAttempt {
                attempt_id: "repair-attempt-0123456789abcdef01234567".to_string(),
                seam_id: Some("seam:demo".to_string()),
                manifest: "store/repair-attempt-01/attempt.json".to_string(),
                state: Some("awaiting_edit"),
                status_class: "awaiting_edit",
                baseline_ambiguous: Some(false),
                baseline_unavailable_reason: None,
                head_current: Some(true),
                currentness: "current",
                evidence_head: Some("abc123".to_string()),
                receipt: None,
                last_after_refusal: None,
                diverged_recovery: None,
                unreadable_reason: None,
            },
            next_action: attempt_next_action(
                &manifest,
                &view,
                "awaiting_edit",
                ".",
                "store/repair-attempt-01/attempt.json",
                "",
            ),
            canonical_next_action: canonical_next_action_for_attempt(
                &manifest,
                &view,
                "awaiting_edit",
                ".",
                "store/repair-attempt-01/attempt.json",
                "",
                false,
            )
            .ok(),
            test_run: None,
            claim_boundary: Vec::new(),
            limitations: Vec::new(),
            non_claims: Vec::new(),
        };
        let rendered = render_agent_attempt_status_json(&report)?;
        let value: Value = serde_json::from_str(&rendered)
            .map_err(|error| format!("parse status JSON: {error}"))?;
        if value["canonical_next_action"]["action_class"] != "satisfy_prerequisite" {
            return Err(format!(
                "status JSON must embed the canonical decision: {rendered}"
            ));
        }
        if value["canonical_next_action"]["stop"]["kind"] != "provide_input" {
            return Err(format!(
                "status JSON must embed the canonical stop: {rendered}"
            ));
        }
        if value["next_action"]["step"] != "repair_attempt_after" {
            return Err(format!("status JSON lost the after arm: {rendered}"));
        }
        Ok(())
    }

    /// Control 9 (#6305, renderer half): human and JSON status derive from
    /// one semantic state for every attempt state. Both renderers consume
    /// the same report value, so the attempt identity, operational state,
    /// status class, and receipt presence must agree on both surfaces; the
    /// process half (`status_human_and_json_agree_on_live_attempts`) pins
    /// live attempts through the façade binary.
    #[test]
    fn status_projections_agree_for_every_attempt_state() -> Result<(), String> {
        struct Row {
            state: Option<&'static str>,
            status_class: &'static str,
            receipt: Option<AgentStatusAttemptReceipt>,
        }
        let rows = vec![
            Row {
                state: Some("prepared"),
                status_class: "prepared",
                receipt: None,
            },
            Row {
                state: Some("awaiting_edit"),
                status_class: "awaiting_edit",
                receipt: None,
            },
            Row {
                state: Some("ready_to_finish"),
                status_class: "finished_current",
                receipt: Some(AgentStatusAttemptReceipt::Issued {
                    path:
                        "target/ripr/repair-attempts/repair-attempt-01/artifacts/agent-receipt.json"
                            .to_string(),
                    reading: Box::new(open_gap_reading()),
                }),
            },
            Row {
                state: Some("stale"),
                status_class: "stale",
                receipt: None,
            },
            Row {
                state: Some("incomparable"),
                status_class: "incomparable",
                receipt: Some(AgentStatusAttemptReceipt::Unavailable {
                    path: None,
                    reason: "retention unreadable".to_string(),
                }),
            },
            Row {
                state: Some("failed"),
                status_class: "failed",
                receipt: None,
            },
            Row {
                state: None,
                status_class: "corrupt_or_unavailable",
                receipt: None,
            },
        ];
        for row in rows {
            let report = AgentAttemptStatusReport {
                root: ".".to_string(),
                store: AgentAttemptStatusStore {
                    locator: "target/ripr/repair-attempts".to_string(),
                    location_class: "default_repository",
                    currentness: "present",
                },
                attempt: AgentAttemptStatusAttempt {
                    attempt_id: "repair-attempt-0123456789abcdef01234567".to_string(),
                    seam_id: Some("seam:demo".to_string()),
                    manifest: "store/repair-attempt-01/attempt.json".to_string(),
                    state: row.state,
                    status_class: row.status_class,
                    baseline_ambiguous: None,
                    baseline_unavailable_reason: None,
                    head_current: Some(true),
                    currentness: "current",
                    evidence_head: Some("abc123".to_string()),
                    receipt: row.receipt,
                    last_after_refusal: None,
                    diverged_recovery: None,
                    unreadable_reason: None,
                },
                next_action: None,
                canonical_next_action: None,
                test_run: None,
                claim_boundary: Vec::new(),
                limitations: Vec::new(),
                non_claims: Vec::new(),
            };
            let human = render_agent_attempt_status_markdown(&report);
            let rendered = render_agent_attempt_status_json(&report)?;
            let value: Value = serde_json::from_str(&rendered)
                .map_err(|error| format!("parse status JSON: {error}"))?;
            let label = row.status_class;
            if value["attempt"]["attempt_id"] != "repair-attempt-0123456789abcdef01234567" {
                return Err(format!("{label}: JSON lost the attempt id: {rendered}"));
            }
            if !human.contains("repair-attempt-0123456789abcdef01234567") {
                return Err(format!("{label}: human lost the attempt id:\n{human}"));
            }
            if value["attempt"]["status_class"] != label {
                return Err(format!("{label}: JSON lost the class: {rendered}"));
            }
            if !human.contains(&format!("Status: {label}")) {
                return Err(format!("{label}: human lost the class:\n{human}"));
            }
            match row.state {
                Some(state) => {
                    if value["attempt"]["state"] != state {
                        return Err(format!("{label}: JSON lost the state: {rendered}"));
                    }
                    if !human.contains(&format!("Operational state: {state}")) {
                        return Err(format!("{label}: human lost the state:\n{human}"));
                    }
                }
                None => {
                    if !value["attempt"]["state"].is_null() {
                        return Err(format!("{label}: JSON must null the state: {rendered}"));
                    }
                    if human.contains("Operational state:") {
                        return Err(format!("{label}: human must omit the state:\n{human}"));
                    }
                }
            }
            let receipt_present = !value["attempt"]["receipt"].is_null();
            if receipt_present != human.contains("Receipt:") {
                return Err(format!(
                    "{label}: receipt presence disagrees (json={receipt_present}):\n{human}\n{rendered}"
                ));
            }
            if !human.contains("Status names no next action") {
                return Err(format!(
                    "{label}: human lost the empty next action:\n{human}"
                ));
            }
            // #15903 control: the re-check sentence belongs to an attempt
            // status could not read, never to a readable one.
            if human.contains("cannot produce a receipt") {
                return Err(format!(
                    "{label}: a readable attempt got the unreadable-attempt recovery:\n{human}"
                ));
            }
        }
        Ok(())
    }

    /// #14146: with several finished attempts, the aggregate test-run reading
    /// names the attempt it speaks for, and one attempt's `none recorded`
    /// never hides another attempt's caller-reported failure.
    #[test]
    fn aggregate_test_run_names_each_attempt_and_never_hides_a_reported_failure()
    -> Result<(), String> {
        use crate::output::agent_receipt::ReportedTestRun;
        let issued = |id: &str, run: Option<ReportedTestRun>| {
            let mut reading = AgentReceiptReading::from_value(&serde_json::json!({
                "verification": {"status": "verification_not_run"},
                "test_changed": "tests/p.rs"
            }));
            reading.reported_test_run = run;
            let mut attempt = synthetic_attempt(id, &format!("seam-{id}"), "finished", None);
            attempt.receipt = AgentStatusAttemptReceipt::Issued {
                path: format!("{id}/receipt.json"),
                reading: Box::new(reading),
            };
            attempt
        };
        let report_of = |repair_attempts: Vec<AgentStatusRepairAttempt>| AgentStatusReport {
            root: ".".to_string(),
            seam: None,
            artifacts: Vec::new(),
            repair_attempts,
            missing_commands: Vec::new(),
            next_command: None,
            warnings: Vec::new(),
        };
        let failing = ReportedTestRun {
            file: "tests/p.rs".to_string(),
            ran: 1,
            passed: 0,
            failed: 1,
            edited_test: None,
        };

        // A (earlier, no run recorded) and B (reported failure): the reading
        // first in attempt order is A's, which the old aggregate printed alone.
        let report = report_of(vec![issued("a", None), issued("b", Some(failing.clone()))]);
        let markdown = render_agent_status_markdown(&report);
        if !markdown.contains("Test run (attempt `a`): none recorded. ") {
            return Err(format!("A's reading must name its attempt:\n{markdown}"));
        }
        if !markdown.contains(
            "Test run (attempt `b`): reported by the caller, not run by ripr: 1 test(s) ran in `tests/p.rs` (0 passed, 1 failed). The reported run has a failing test",
        ) {
            return Err(format!("B's reported failure must be shown:\n{markdown}"));
        }
        if markdown.find("attempt `b`") > markdown.find("attempt `a`") {
            return Err(format!("the reported failure must come first:\n{markdown}"));
        }
        let json: Value = serde_json::from_str(&render_agent_status_json(&report)?)
            .map_err(|error| format!("parse status JSON: {error}"))?;
        if json["test_run"]["attempt_id"] != "b"
            || json["test_run"]["status"] != "caller_reported"
            || json["test_run"]["failed"] != 1
        {
            return Err(format!(
                "JSON must report B's failure: {}",
                json["test_run"]
            ));
        }

        // One finished attempt keeps the unlabeled line; JSON names it.
        let report = report_of(vec![issued("a", None)]);
        let markdown = render_agent_status_markdown(&report);
        if !markdown.contains("\nTest run: none recorded. ")
            || markdown.contains("Test run (attempt")
        {
            return Err(format!("one attempt keeps the plain line:\n{markdown}"));
        }
        let json: Value = serde_json::from_str(&render_agent_status_json(&report)?)
            .map_err(|error| format!("parse status JSON: {error}"))?;
        if json["test_run"]["attempt_id"] != "a" || json["test_run"]["status"] != "not_recorded" {
            return Err(format!(
                "JSON must name the one attempt: {}",
                json["test_run"]
            ));
        }

        // A reported pass ranks behind a missing run on another attempt.
        let passing = ReportedTestRun {
            passed: 1,
            failed: 0,
            edited_test: None,
            ..failing
        };
        let report = report_of(vec![issued("a", Some(passing)), issued("b", None)]);
        let json: Value = serde_json::from_str(&render_agent_status_json(&report)?)
            .map_err(|error| format!("parse status JSON: {error}"))?;
        if json["test_run"]["attempt_id"] != "b" || json["test_run"]["status"] != "not_recorded" {
            return Err(format!(
                "a missing run outranks a reported pass: {}",
                json["test_run"]
            ));
        }
        Ok(())
    }
}
