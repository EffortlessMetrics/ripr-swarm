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
use crate::output::pilot::{CheckBlocker, RustNotAnalyzed};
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
    /// The human row, where it differs from `message`: a command `message`
    /// keeps raw for JSON is not one a reader can run from a printed row.
    pub(crate) prose_message: Option<String>,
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

    /// Only a nonempty inventory made entirely of current, finished gap-bound
    /// attempts with retained evidence of closure can ignore absent legacy
    /// artifacts (#10984). One such receipt speaks only for its own attempt.
    fn only_current_finished_gap_attempts(&self) -> bool {
        !self.repair_attempts.is_empty() && self.repair_attempts.iter().all(|attempt| {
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
            && !self.only_current_finished_gap_attempts();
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
        // #20825: a root inside a Cargo package analyzes nothing, so the
        // commands that produce the missing artifacts name the root plain
        // `ripr check` resolves, and each reason says so.
        match crate::analysis::rust_subdirectory_of_cargo_package(root) {
            Some(enclosing) => {
                let analysis_root = crate::path_text::human_path(&enclosing.analysis_root);
                let mut commands =
                    missing_commands(Path::new(&analysis_root), seam.as_ref(), &artifacts);
                for command in &mut commands {
                    command.reason.push_str(&format!(
                        " under the selected root, which is inside the {} at {} and analyzes no Rust as a root; the command names {} and `ripr status --root {}` reads what it writes",
                        enclosing.noun(),
                        crate::path_text::human_path(&enclosing.package_root),
                        analysis_root,
                        shell_arg(&analysis_root)
                    ));
                }
                commands
            }
            None => missing_commands(root_argument, seam.as_ref(), &artifacts),
        }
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
                prose_message: None,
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
                prose_message: None,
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
                    prose_message: None,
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

/// A report an earlier `ripr` run left for status to repeat. One that Git
/// tracks came with the repository, not from a run here, so it reads as absent
/// (#17514).
fn read_repository_status_text(root: &Path, relative: &str) -> Option<String> {
    let path = root.join(relative);
    let text = crate::bounded_input::read_repository_artifact(&path).ok()?;
    status_report_is_local(&path).then_some(text)
}

/// Whether Git tracks nothing in the directory of `report`. An answer Git
/// cannot give counts as no.
fn status_report_is_local(report: &Path) -> bool {
    report
        .parent()
        .is_some_and(|directory| matches!(crate::git::tracked_files_under(directory), Ok(false)))
}

/// Says why status does not use a `ripr pilot` summary that is there.
fn tracked_pilot_summary_warning(root: &Path) -> Option<AgentStatusWarning> {
    let path = root.join(PILOT_SUMMARY_ARTIFACT);
    (path.is_file() && !status_report_is_local(&path)).then(|| AgentStatusWarning {
        kind: "pilot_summary_not_local".to_string(),
        artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
        message: "status does not use the last `ripr pilot` summary, because Git tracks files in its directory or could not say whether it does; keep `target/` out of Git (`git rm -r --cached target/ripr`), then rerun `ripr pilot`"
            .to_string(),
    })
}

/// Whether `command` is the repair start `ripr pilot` writes: one command with
/// a root, a seam id and nothing else.
fn is_pilot_repair_start(command: &str) -> bool {
    use crate::agent::command_specs::rendered_shell_arg;
    command
        .strip_prefix("ripr agent repair --root ")
        .and_then(|rest| rest.strip_suffix(" --phase before"))
        .and_then(|rest| rest.rsplit_once(" --seam-id "))
        .is_some_and(|(root, seam)| {
            rendered_shell_arg(root).is_some() && rendered_shell_arg(seam).is_some()
        })
}

fn read_pilot_summary_text(root: &Path) -> Option<String> {
    read_repository_status_text(root, PILOT_SUMMARY_ARTIFACT)
}

/// The workflow receipt, when it exists and parses. Status reads it only to
/// match it against a finished attempt's after verdict.
fn read_workflow_receipt(root: &Path) -> WorkflowReceiptRead {
    match crate::bounded_input::read_repository_artifact(root.join(WORKFLOW_AGENT_RECEIPT_ARTIFACT))
    {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(value) => WorkflowReceiptRead::Parsed(value),
            Err(_) => WorkflowReceiptRead::Unreadable,
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => WorkflowReceiptRead::Missing,
        Err(_) => {
            // The file exists but cannot be read (permissions, race with
            // a rewrite, a non-regular planted path, ...): that is an
            // unreadable receipt, never a missing one — reporting it as
            // Missing would claim the receipt was never issued.
            WorkflowReceiptRead::Unreadable
        }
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
    let verify_bytes = match crate::bounded_input::read_repository_file_bytes(
        root.join(WORKFLOW_AGENT_VERIFY_ARTIFACT),
    ) {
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
                        prose_message: None,
                        kind: format!("repair_attempt_{}", attempt.disposition),
                        artifact: attempt.manifest.clone(),
                        message,
                    });
                }
            }
            "finished" => warnings.push(AgentStatusWarning {
                prose_message: None,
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
                prose_message: None,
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

/// The refusal for a gap whose attempts ended with it still open, naming the
/// test an ended attempt's issued receipt says it edited (#17339): the
/// remaining by-hand work is that test, not an existing related test the
/// edit cage forbids changing.
fn with_edited_test(
    mut refusal: RepairStartRefusal,
    ended: &[&AgentStatusRepairAttempt],
) -> RepairStartRefusal {
    if let Some((edited, attempt)) = ended
        .iter()
        .filter(|attempt| attempt.disposition == "gap_open")
        .find_map(|attempt| match &attempt.receipt {
            AgentStatusAttemptReceipt::Issued { reading, .. } => {
                reading.test_changed.clone().map(|edited| (edited, attempt))
            }
            _ => None,
        })
    {
        refusal.edited_test = Some(edited);
        refusal.recheck_base = attempt.gap_base.clone();
    }
    refusal
}

/// The warning that replaces a refused repair-start command (#8766).
fn repair_start_withheld_warning(
    root_display: &str,
    seam_id: &str,
    refusal: &RepairStartRefusal,
    artifact: &str,
) -> AgentStatusWarning {
    AgentStatusWarning {
        prose_message: None,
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
                prose_message: None,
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
            prose_message: None,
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
                    &with_edited_test(refusal, &ended),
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
                        &with_edited_test(refusal, &ended),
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
                prose_message: None,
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

/// The root a pilot rerun names after a pilot that analyzed nothing: a root
/// inside a Cargo package analyzes nothing again, so the rerun names the root
/// plain `ripr check` resolves from there (#20825).
fn pilot_rerun_root(root: &Path, root_display: &str) -> String {
    crate::analysis::rust_subdirectory_of_cargo_package(root).map_or_else(
        || root_display.to_string(),
        |enclosing| crate::path_text::human_path(&enclosing.analysis_root),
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
    let text = read_pilot_summary_text(root)?;
    let summary = serde_json::from_str::<Value>(&text).ok()?;
    let command = summary
        .pointer("/next/repair_command")
        .and_then(Value::as_str)
        .filter(|command| is_pilot_repair_start(command))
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
    let text = read_pilot_summary_text(root)?;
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
        prose_message: None,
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
    let Some(text) = read_pilot_summary_text(root) else {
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

/// Why the last `ripr pilot` run analyzed no code, when it recorded that
/// (#20253). The wording is pilot's own.
fn pilot_analyzed_nothing(root: &Path) -> Option<RustNotAnalyzed> {
    let summary: Value = serde_json::from_str(&read_pilot_summary_text(root)?).ok()?;
    let scope = summary.pointer("/analysis_scope")?;
    if scope.get("limited_scope").and_then(Value::as_str) != Some("no_source_analyzed") {
        return None;
    }
    let count = |name: &str| {
        scope
            .get(name)
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
            .unwrap_or_default()
    };
    Some(RustNotAnalyzed {
        rust_file_count: count("rust_file_count"),
        generated_file_count: count("generated_file_count"),
        skipped_by_name_only: scope
            .get("skipped_by_name_only")
            .and_then(Value::as_bool)
            .unwrap_or_default(),
        generated_files: scope
            .get("generated_files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(3)
            .map(str::to_string)
            .collect(),
    })
}

/// Pilot's recorded corrected-root recovery when its selected scope was
/// incomplete. `Some(None)` means the summary is honestly incomplete but has
/// no currently verified ancestor-root fact; status must still not loop the
/// same narrow pilot command. Mutable command text is never replayed: the
/// root must still be an absolute Cargo ancestor within this Git work tree,
/// then the shared quoting owner reconstructs the command.
fn pilot_incomplete_scope_recovery(root: &Path) -> Option<Option<String>> {
    let text = read_pilot_summary_text(root)?;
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
    let text = read_pilot_summary_text(root)?;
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
    let text = read_pilot_summary_text(root)?;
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
    let text = read_pilot_summary_text(root)?;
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
    let text = read_pilot_summary_text(root)?;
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
    let text = read_pilot_summary_text(root)?;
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
    let text = read_repository_status_text(root, PILOT_REPO_EXPOSURE_ARTIFACT)?;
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
    let text = read_pilot_summary_text(root)?;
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

/// Pilot's next step when it ranked no gap and `ripr check` cannot run at this
/// root, so it recorded no route command (#21095). The step is rebuilt from
/// the root as it is now, never copied from the artifact: once the root is a
/// Git work tree there is nothing to warn about and pilot is run again.
fn pilot_blocked_check_warning(root: &Path) -> Option<AgentStatusWarning> {
    let summary: Value = serde_json::from_str(&read_pilot_summary_text(root)?).ok()?;
    let is = |pointer: &str, expected: &str| {
        summary.pointer(pointer).and_then(Value::as_str) == Some(expected)
    };
    let blocked = is("/status", "complete")
        && is("/language_routes/state", "required")
        && summary
            .pointer("/top_actionable_seams")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        && summary
            .pointer("/next/repair_command")
            .is_some_and(Value::is_null)
        && summary
            .pointer("/language_routes/routes")
            .and_then(Value::as_array)
            .is_some_and(|routes| {
                routes.iter().any(|route| {
                    route.get("route").and_then(Value::as_str) == Some("needs_git_work_tree")
                })
            });
    if !blocked {
        return None;
    }
    Some(AgentStatusWarning {
        prose_message: None,
        kind: "pilot_check_blocked_no_repair_target".to_string(),
        artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
        message: format!(
            "the last `ripr pilot` run ranked no gap and leaves the other languages here to `ripr check`, which cannot run yet: {}",
            CheckBlocker::probe(root)?.route_text(root)
        ),
    })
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
    pilot_root: &str,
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
        pilot_select_command(pilot_root)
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
        warnings.extend(tracked_pilot_summary_warning(root));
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
        if let Some(not_analyzed) = pilot_analyzed_nothing(root) {
            warnings.push(AgentStatusWarning {
                prose_message: None,
                kind: "pilot_found_no_code_to_analyze".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                message: format!(
                    "the last `ripr pilot` run: {} {} To rerun: `{}`",
                    not_analyzed.markdown_verdict(),
                    not_analyzed.next_step(),
                    pilot_select_command(&pilot_rerun_root(root, root_display))
                ),
            });
            // Pilot's other-language routes still apply.
            if let Some(blocked) = pilot_blocked_check_warning(root) {
                warnings.push(blocked);
            }
            if let Some(routes) = pilot_routed_changed_code_to_check(root) {
                warnings.push(AgentStatusWarning {
                    prose_message: None,
                    kind: "pilot_routed_to_check_no_repair_target".to_string(),
                    artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                    message: pilot_routed_to_check_message(
                        &routes,
                        root_display,
                        &pilot_rerun_root(root, root_display),
                        pilot_routed_gap_start(root, root_display, &routes).as_ref(),
                    ),
                });
            }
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
                        prose_message: None,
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
                prose_message: None,
                kind: "pilot_found_no_repair_target".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                message: "the last complete `ripr pilot` run offered no repair attempt: its top gap is not eligible for `ripr agent repair`, and running pilot again unchanged ranks the same gaps. Read `target/ripr/pilot/pilot-summary.md` for that gap, add a test for it by hand in the crate that owns it, then rerun `ripr pilot` to rank the gaps against that test".to_string(),
            });
            return None;
        }
        // A blocked `ripr check` route says nothing about Rust, so pilot's
        // reasons below still apply beside it (#21095).
        let check_blocked = pilot_blocked_check_warning(root);
        let rerun_changes_nothing = check_blocked.is_some();
        warnings.extend(check_blocked);
        if let Some(routes) = pilot_routed_changed_code_to_check(root) {
            warnings.push(AgentStatusWarning {
                prose_message: None,
                kind: "pilot_routed_to_check_no_repair_target".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                message: pilot_routed_to_check_message(
                    &routes,
                    root_display,
                    &pilot_rerun_root(root, root_display),
                    pilot_routed_gap_start(root, root_display, &routes).as_ref(),
                ),
            });
            // #5205/#5248 review: a packet can route preview files to check
            // AND exclude Rust (Rust disabled while preview files are
            // present). The route warning alone would drop the exclusion's
            // config remedy, so emit both and still stop.
            if let Some(excluded) = pilot_rust_excluded_from_scope(root) {
                warnings.push(AgentStatusWarning {
                    prose_message: None,
                    kind: "pilot_rust_excluded_no_repair_target".to_string(),
                    artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                    message: pilot_rust_excluded_message(&excluded),
                });
            }
            return None;
        }
        if let Some(card) = pilot_python_repair_card_ready(root) {
            let message = pilot_python_repair_card_message(
                &card,
                root_display,
                crate::app::gap_bound_repair::default_check_gap_start(root)
                    .map(|route| PilotGapStart::from_route(root_display, &route))
                    .as_ref(),
            );
            // #17514: a command the printed row could not keep as it must
            // be typed is not printed; JSON keeps it.
            let prose_message = card
                .verify_command
                .as_ref()
                .filter(|command| {
                    crate::output::python_repair_card::one_line_command((*command).clone())
                        .is_none()
                })
                .map(|command| {
                    message.replace(
                        &format!("(`{command}`)"),
                        &format!(
                            "({})",
                            crate::output::python_repair_card::NO_VERIFIED_COMMAND
                        ),
                    )
                });
            warnings.push(AgentStatusWarning {
                kind: "pilot_python_repair_card_no_agent_repair".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                message,
                prose_message,
            });
            // #5205/#5248 review: a Python card and a Rust exclusion
            // coexist (Python-only workspace with Rust files present).
            // The card stays the preferred action; the exclusion's config
            // remedy rides alongside, as in the routed branch above.
            if let Some(excluded) = pilot_rust_excluded_from_scope(root) {
                warnings.push(AgentStatusWarning {
                    prose_message: None,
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
                prose_message: None,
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
                prose_message: None,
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
                prose_message: None,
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
                prose_message: None,
                kind: "pilot_rust_excluded_no_repair_target".to_string(),
                artifact: PILOT_SUMMARY_ARTIFACT.to_string(),
                message: pilot_rust_excluded_message(&excluded),
            });
            return None;
        }
        if rerun_changes_nothing {
            return None;
        }
        // #11395: `ripr pilot` refuses a root with no Cargo.toml and no source
        // to inspect, so status must not recommend it there. The verdict is the
        // one pilot itself uses; `ripr doctor` names the same missing manifest.
        if crate::analysis::root_has_no_inspectable_workspace(root) {
            warnings.push(AgentStatusWarning {
                prose_message: None,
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
        // #20825: a root inside a Cargo package analyzes nothing, so pilot
        // there ranks nothing. Name the root plain `ripr check` resolves, by
        // the owner `check`, `init` and `doctor` ask.
        if let Some(enclosing) = crate::analysis::rust_subdirectory_of_cargo_package(root) {
            let analysis_root = crate::path_text::human_path(&enclosing.analysis_root);
            return Some(AgentStatusCommand {
                step: "select_seam".to_string(),
                artifact: "target/ripr/pilot".to_string(),
                reason: format!(
                    "no repair gap is known yet, and the selected root is inside the {} at {}, which analyzes nothing as a root; `ripr pilot` at {} inspects the workspace and selects the gap to repair. Afterwards run `ripr status --root {}`, which reads what that pilot writes",
                    enclosing.noun(),
                    crate::path_text::human_path(&enclosing.package_root),
                    analysis_root,
                    shell_arg(&analysis_root)
                ),
                command: pilot_select_command(&analysis_root),
            });
        }
        return Some(AgentStatusCommand {
            step: "select_seam".to_string(),
            artifact: "target/ripr/pilot".to_string(),
            reason: "no repair gap is known yet; `ripr pilot` inspects the workspace and selects the gap to repair".to_string(),
            command: pilot_select_command(root_display),
        });
    };
    // #20825: a seam recovered from artifacts left under a root inside a
    // Cargo package. The missing commands write under the analysis root, where
    // this read does not look, so none of them is offered as the next step.
    if let Some(enclosing) = crate::analysis::rust_subdirectory_of_cargo_package(root) {
        let analysis_root = crate::path_text::human_path(&enclosing.analysis_root);
        warnings.push(AgentStatusWarning {
            kind: "selected_root_inside_cargo_package".to_string(),
            artifact: root_display.to_string(),
            message: format!(
                "the selected root is inside the {} at {}, and the commands that produce the missing artifacts write under {}; run `ripr status --root {}` for the next step",
                enclosing.noun(),
                crate::path_text::human_path(&enclosing.package_root),
                analysis_root,
                shell_arg(&analysis_root)
            ),
        });
        return None;
    }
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
                warning.kind,
                // One warning is one row; the JSON field keeps the raw text.
                crate::output::path::prose_path_text(
                    warning.prose_message.as_ref().unwrap_or(&warning.message)
                ),
                warning.artifact
            ));
        }
    }

    rendered.push_str("\n## Limits\n\n");
    rendered.push_str("- Reads existing artifacts only.\n");
    rendered.push_str("- No repo analysis is run by this command, apart from the eligibility re-check that guards a named repair start.\n");
    rendered.push_str("- No runtime mutation execution.\n");
    rendered.push_str("- No automatic source edits.\n");
    rendered.push_str("- No generated tests.\n");
    // #17514: repository text, such as a command in a warning, may hold a
    // control character.
    crate::terminal_text::terminal_safe(rendered)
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
        // #17339: the same edited-test reading the inventory path uses, so
        // `status --attempt` and MCP name the test this attempt added.
        gate.check(&manifest.seam_id).map(|refusal| {
            repair_start_withheld_note(
                command_root,
                &manifest.seam_id,
                &with_edited_test(refusal, &[&view]),
            )
        })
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
    crate::terminal_text::terminal_safe(rendered)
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
    let text = match crate::bounded_input::read_repository_artifact(path) {
        Ok(text) => text,
        Err(err) => {
            warnings.push(AgentStatusWarning {
                prose_message: None,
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
                prose_message: None,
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
            prose_message: None,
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
            prose_message: None,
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
mod tests;
