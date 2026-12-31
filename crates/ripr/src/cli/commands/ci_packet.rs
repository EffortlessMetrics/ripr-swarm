//! `ripr reports ci-packet`: produce the generated workflow's RIPR artifact
//! packet in one command (#4696).
//!
//! The `ripr init --ci github` workflow used to carry about thirty shell
//! steps, each running one ripr command when its input artifacts existed.
//! This command runs the same commands in the same order, under the same
//! conditions, as child processes of the running ripr binary, so the
//! adopter's workflow carries one step instead of a step graph. Each stage
//! keeps its retired step's name as a log group and keeps that step's
//! failure role:
//!
//! - an advisory stage (the step had `continue-on-error: true`) logs its
//!   failure and the packet continues;
//! - the diff capture and the gate evaluation had no `continue-on-error`,
//!   and the PR guidance and SARIF renders had it only in an advisory
//!   `RIPR_GATE_MODE`, so their failure makes the command exit `2` once
//!   the rest of the packet is written, or `3` when the only such failure is
//!   a gate that blocked (#14841);
//! - a stage whose step had no `always()` is skipped after such a failure,
//!   as GitHub skipped the step.
//!
//! The command reads the workflow settings (`RIPR_GATE_MODE`,
//! `RIPR_GATE_BASELINE`, `RIPR_COMMENT_MODE`, `RIPR_UPLOAD_SARIF`) and the
//! GitHub Actions run (`GITHUB_EVENT_NAME`, `GITHUB_BASE_REF`,
//! `GITHUB_EVENT_PATH`, `GITHUB_REPOSITORY`, `GITHUB_ACTOR`) from its
//! environment, as the steps did. It never receives the job token: posting
//! inline comments stays a workflow step that holds it.

use crate::agent::loop_commands::{
    EDITOR_AGENT_BRIEF_ARTIFACT, EDITOR_AGENT_PACKET_ARTIFACT, PILOT_BEFORE_SNAPSHOT_ARTIFACT,
    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT, WORKFLOW_AGENT_BRIEF_ARTIFACT,
    WORKFLOW_AGENT_PACKET_ARTIFACT, WORKFLOW_AGENT_RECEIPT_ARTIFACT,
    WORKFLOW_AGENT_REVIEW_SUMMARY_ARTIFACT, WORKFLOW_AGENT_REVIEW_SUMMARY_MARKDOWN_ARTIFACT,
    WORKFLOW_AGENT_SEAM_PACKETS_ARTIFACT, WORKFLOW_AGENT_STATUS_ARTIFACT,
    WORKFLOW_AGENT_STATUS_MARKDOWN_ARTIFACT, WORKFLOW_AGENT_VERIFY_ARTIFACT,
    WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT, shell_arg,
};
use crate::cli::CommandError;
use crate::cli::parse::{reconcile_root, reconcile_value};
use crate::cli::suggest::unknown_argument;
use crate::output::ci_summary::annotations::render_workflow_annotations;
use crate::output::ci_summary::effective_comment_mode;
use crate::output::ci_summary::gate_verdict::GateVerdict;
use crate::output::first_pr::base_fetch_refspec;
use crate::output::gap_decision_ledger::DEFAULT_GAP_DECISION_LEDGER_OUT as GAP_LEDGER;
use crate::process_owner::OwnedProcess;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::non_empty_string_arg;
use crate::output::json::CHECK_FINDINGS_BYTES_ENV;
use crate::output::sarif::{SARIF_RESULTS_BYTES_ENV, sarif_results_cut};

#[path = "ci_packet/sarif_upload.rs"]
mod sarif_upload;
#[path = "ci_packet/suppression_policy.rs"]
mod suppression_policy;

/// The diff SARIF the workflow uploads to code scanning on a pull request.
const DIFF_SARIF: &str = "target/ripr/reports/ripr-findings.sarif";

const COMMAND: &str = "reports ci-packet";

const REPORTS: &str = "target/ripr/reports";
const COMMENTS_JSON: &str = "target/ripr/review/comments.json";
const REPO_EXPOSURE: &str = "target/ripr/reports/repo-exposure.json";
const GATE_DECISION: &str = "target/ripr/reports/gate-decision.json";
const BASELINE_DELTA: &str = "target/ripr/reports/baseline-debt-delta.json";
const ZERO_STATUS: &str = "target/ripr/reports/ripr-zero-status.json";
const PR_LEDGER: &str = "target/ripr/reports/pr-evidence-ledger.json";
const LABELS_JSON: &str = "target/ci/labels.json";
const RECOMMENDATION_CALIBRATION: &str = "target/ripr/reports/recommendation-calibration.json";
const MUTATION_CALIBRATION: &str = "target/ripr/reports/mutation-calibration.json";
const COVERAGE_FRONTIER: &str = "target/ripr/reports/coverage-grip-frontier.json";
const ASSISTANT_PROOF: &str = "target/ripr/reports/test-oracle-assistant-proof.json";
const POLICY_OPERATIONS: &str = "target/ripr/reports/policy-operations.json";
const PR_CHECK: &str = "target/ripr/pr/check.json";
const PR_GAP_LEDGER: &str = "target/ripr/pr/gap-decision-ledger.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CiPacketOptions {
    pub(super) root: PathBuf,
    /// `--step NAME`: run only these steps, each still under its condition,
    /// to reproduce one step's failure without the rest of the packet.
    pub(super) steps: Vec<String>,
    /// `--quiet`: the flag twin of `RIPR_QUIET`. Each child step runs with
    /// `RIPR_QUIET=1`, so their `ripr progress:` and `wrote <path>` lines
    /// drop; step log groups, failures and the exit code are unchanged.
    pub(super) quiet: bool,
    /// `--suppression-policy PATH`: explicit suppression policy for check and
    /// review-comments producers (#21851).
    pub(super) suppression_policy: Option<String>,
}

/// String-error form for the family parsers and tests; the binary dispatches
/// through [`ci_packet_command`] so a blocked gate keeps exit `3`.
pub(super) fn ci_packet(args: &[String]) -> Result<(), String> {
    ci_packet_command(args).map_err(|error| error.message().to_string())
}

/// `ripr reports ci-packet` with its exit contract: `0` when every required
/// step passed, `3` when the only failed required step is a gate evaluation
/// that blocked (its child exited `3` after writing its report), and `2` for
/// anything else, so a blocking gate is not reported as a could-not-complete
/// failure and an operational failure is never softened into a decision.
pub(super) fn ci_packet_command(args: &[String]) -> Result<(), CommandError> {
    let options = parse_ci_packet_options(args)?;
    // #14222: a mistyped `--root` is refused by the shared validator instead of
    // being created as a new directory tree.
    crate::cli::commands_context::ensure_command_root(&options.root, COMMAND)?;
    crate::atomic_file::ensure_report_output_contained(&options.root)?;
    let exe = std::env::current_exe()
        .map_err(|err| format!("{COMMAND} cannot locate the running ripr binary: {err}; install ripr again, or run it by its full path"))?;
    let settings = CiSettings::from_env()?;
    let suppression = if options.suppression_policy.is_some() {
        suppression_policy::resolve_suppression_policy(
            &options.root,
            options.suppression_policy.as_deref(),
            "",
        )
    } else {
        let env =
            suppression_policy::read_suppression_policy_env().map_err(CommandError::Failure)?;
        suppression_policy::resolve_suppression_policy(&options.root, None, &env)
    }
    .map_err(CommandError::Failure)?;
    let mut run = PacketRun {
        root: options.root,
        exe,
        settings,
        only: options.steps,
        seen: Vec::new(),
        top_seam: None,
        failed: Vec::new(),
        gate_blocked: false,
        quiet: options.quiet,
        suppression_policy: suppression,
        recorded: None,
        suppression_settings_written: false,
        packet_materialized: false,
        suppression_policy_applied: false,
    };
    run.all_stages();
    let unknown = run
        .only
        .iter()
        .filter(|step| !run.seen.iter().any(|(name, _, _)| name == *step))
        .cloned()
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        return Err(CommandError::Failure(format!(
            "{COMMAND}: unknown --step {}; the steps are: {}; pass one of those names to --step",
            unknown.join(", "),
            run.seen
                .iter()
                .map(|(name, _, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    run.finalize_suppression_settings()
        .map_err(CommandError::Failure)?;
    run.outcome()
}

pub(super) fn parse_ci_packet_options(args: &[String]) -> Result<CiPacketOptions, String> {
    let mut options = CiPacketOptions {
        root: PathBuf::from("."),
        steps: Vec::new(),
        quiet: false,
        suppression_policy: None,
    };
    let mut root_explicit = false;
    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        i += 1;
        match flag {
            "--root" => {
                let value = non_empty_string_arg(args, i, flag, COMMAND)?;
                let reconciled = reconcile_root(&options.root, root_explicit, &value, COMMAND)?;
                options.root = reconciled;
                root_explicit = true;
            }
            "--step" => options
                .steps
                .push(non_empty_string_arg(args, i, flag, COMMAND)?),
            "--quiet" => {
                options.quiet = true;
                continue;
            }
            "--suppression-policy" => {
                let value = non_empty_string_arg(args, i, flag, COMMAND)?;
                reconcile_value(options.suppression_policy.as_deref(), flag, &value, COMMAND)?;
                options.suppression_policy = Some(value);
            }
            other => return Err(unknown_argument(COMMAND, other)),
        }
        i += 1;
    }
    Ok(options)
}

/// The workflow settings and GitHub run facts the retired steps read
/// through `env.*` and `github.*` expressions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CiSettings {
    pub(super) gate_mode: String,
    pub(super) gate_baseline: String,
    pub(super) comment_mode: String,
    pub(super) upload_sarif: String,
    /// `RIPR_PILOT_TIMEOUT_MS`: the pilot deadline in milliseconds, passed
    /// to `ripr pilot --timeout-ms` (#11205). `None` keeps pilot's default
    /// deadline and its automatic cold-run extension.
    pub(super) pilot_timeout_ms: Option<u64>,
    /// `github.event_name`.
    pub(super) event_name: String,
    /// `github.base_ref`: empty outside a pull request.
    pub(super) base_ref: String,
    /// `github.event.repository.default_branch`.
    pub(super) default_branch: String,
    /// `github.event.pull_request.number`.
    pub(super) pr_number: String,
    /// `github.event.number`.
    pub(super) event_number: String,
    /// `github.event.pull_request.head.repo.full_name`.
    pub(super) head_repo: String,
    /// `github.repository`.
    pub(super) repository: String,
    /// `github.actor`.
    pub(super) actor: String,
    /// `github.event.pull_request.user.login`.
    pub(super) pr_author: String,
    /// `.pull_request.labels[]?.name` of the event, or why it could not be
    /// read.
    pub(super) labels: Result<Vec<Value>, String>,
}

impl Default for CiSettings {
    fn default() -> Self {
        Self {
            gate_mode: String::new(),
            gate_baseline: String::new(),
            comment_mode: String::new(),
            upload_sarif: String::new(),
            pilot_timeout_ms: None,
            event_name: String::new(),
            base_ref: String::new(),
            default_branch: String::new(),
            pr_number: String::new(),
            event_number: String::new(),
            head_repo: String::new(),
            repository: String::new(),
            actor: String::new(),
            pr_author: String::new(),
            labels: Ok(Vec::new()),
        }
    }
}

impl CiSettings {
    pub(super) fn from_env() -> Result<Self, String> {
        let var = |name: &str| std::env::var(name).unwrap_or_default();
        let event_path = var("GITHUB_EVENT_PATH");
        let event = if event_path.is_empty() {
            Ok(Value::Null)
        } else {
            match crate::bounded_input::read_repository_file_bytes(&event_path) {
                Ok(bytes) => serde_json::from_slice(&bytes).map_err(|err| {
                    format!("GITHUB_EVENT_PATH {event_path} is not JSON: {err}; point GITHUB_EVENT_PATH at the event payload file GitHub Actions provides")
                }),
                Err(err) => {
                    let message = format!(
                        "cannot read GITHUB_EVENT_PATH {event_path}: {err}; run inside a GitHub Actions pull_request job, or unset GITHUB_EVENT_PATH"
                    );
                    // The byte reader refuses a non-file or oversize input before
                    // any packet step. Ordinary I/O and JSON errors still belong
                    // to the advisory label capture, which can be skipped.
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::InvalidInput | std::io::ErrorKind::InvalidData
                    ) {
                        return Err(message);
                    }
                    Err(message)
                }
            }
        };
        let mut settings = Self::from_event(event.as_ref().unwrap_or(&Value::Null));
        if let Err(err) = event {
            settings.labels = Err(err);
        }
        settings.gate_mode = var("RIPR_GATE_MODE");
        settings.gate_baseline = var("RIPR_GATE_BASELINE");
        settings.comment_mode = var("RIPR_COMMENT_MODE");
        settings.upload_sarif = var("RIPR_UPLOAD_SARIF");
        settings.pilot_timeout_ms = parse_pilot_timeout_ms(&var("RIPR_PILOT_TIMEOUT_MS"))?;
        settings.event_name = var("GITHUB_EVENT_NAME");
        settings.base_ref = var("GITHUB_BASE_REF");
        settings.repository = var("GITHUB_REPOSITORY");
        settings.actor = var("GITHUB_ACTOR");
        Ok(settings)
    }

    /// The `github.event.*` facts, read the way an expression reads them:
    /// a missing field is empty.
    pub(super) fn from_event(event: &Value) -> Self {
        let text = |pointer: &str| match event.pointer(pointer) {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Number(number)) => number.to_string(),
            _ => String::new(),
        };
        let labels = match event.pointer("/pull_request/labels") {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(items)) => items
                .iter()
                .map(|label| match label {
                    Value::Object(map) => Ok(map.get("name").cloned().unwrap_or(Value::Null)),
                    Value::Null => Ok(Value::Null),
                    _ => Err("a pull_request label is not an object; check GITHUB_EVENT_PATH points at an unmodified pull_request event payload".to_string()),
                })
                .collect(),
            Some(Value::Object(map)) => Ok(map
                .values()
                .map(|label| label.get("name").cloned().unwrap_or(Value::Null))
                .collect()),
            Some(_) => Ok(Vec::new()),
        };
        Self {
            default_branch: text("/repository/default_branch"),
            pr_number: text("/pull_request/number"),
            event_number: text("/number"),
            head_repo: text("/pull_request/head/repo/full_name"),
            pr_author: text("/pull_request/user/login"),
            labels,
            ..Self::default()
        }
    }

    pub(super) fn pull_request(&self) -> bool {
        self.event_name == "pull_request"
    }

    /// The jobs-level `continue-on-error` expression: the gate is advisory
    /// unless `RIPR_GATE_MODE` names a blocking mode.
    fn advisory(&self) -> bool {
        self.gate_mode.is_empty() || self.gate_mode == "visible-only"
    }
}

/// `RIPR_PILOT_TIMEOUT_MS`: unset or empty keeps pilot's default deadline;
/// anything else must be a positive integer of milliseconds. An invalid value
/// is refused up front instead of silently running with the default deadline,
/// because the variable is the control the step summary tells a PR author to
/// raise after a pilot timeout (#11205).
fn parse_pilot_timeout_ms(value: &str) -> Result<Option<u64>, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    match value.parse::<u64>() {
        Ok(ms) if ms > 0 => Ok(Some(ms)),
        _ => Err(format!(
            "{COMMAND}: RIPR_PILOT_TIMEOUT_MS must be a positive integer of milliseconds; got {value:?}; set it to whole milliseconds such as 600000, or unset it"
        )),
    }
}

/// The pilot step's argv. An explicit deadline is a hard limit with no
/// automatic extension, exactly as `ripr pilot --timeout-ms` (#11205).
fn pilot_argv(base_ref: &str, timeout_ms: Option<u64>) -> Vec<String> {
    let mut argv = args(&[
        "pilot",
        "--root",
        ".",
        "--out",
        "target/ripr/pilot",
        "--mode",
        "ready",
        "--max-seams",
        "5",
    ]);
    // #17423: on a pull request, pilot's current change uses the same base
    // as check, review-comments and first-pr; without it pilot detected the
    // default branch, so a PR into another branch got a different change.
    if !base_ref.is_empty() {
        argv.push("--base".to_string());
        argv.push(format!("origin/{base_ref}"));
    }
    if let Some(ms) = timeout_ms {
        argv.push("--timeout-ms".to_string());
        argv.push(ms.to_string());
    }
    argv
}

/// How a retired step's failure counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    /// `continue-on-error: true`.
    Advisory,
    /// `continue-on-error` only while the gate is advisory (#2009).
    GateCritical,
    /// No `continue-on-error`.
    Required,
}

/// Whether a retired step ran after an earlier failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum When {
    /// `if: always() && ...`.
    Always,
    /// No `always()`: skipped after a failure.
    Success,
}

struct PacketRun {
    root: PathBuf,
    exe: PathBuf,
    settings: CiSettings,
    suppression_policy: Option<suppression_policy::AppliedSuppressionPolicy>,
    /// `--step` names; empty runs every step.
    only: Vec<String>,
    /// Every step, in order, whether or not it ran.
    seen: Vec<(String, When, Role)>,
    top_seam: Option<String>,
    /// Names of failed steps whose failure fails the job.
    failed: Vec<String>,
    /// The gate evaluation ran and blocked (its child exited `3`). A blocked
    /// gate is a decision, not a could-not-complete failure (EXIT_CODES.md).
    gate_blocked: bool,
    /// `--quiet`: run every child with `RIPR_QUIET=1`.
    quiet: bool,
    /// Test seam: when set, child commands and the diff capture are recorded
    /// as command lines instead of run, so tests can hold each step's argv.
    recorded: Option<std::cell::RefCell<Vec<String>>>,
    /// Whether `target/ripr/reports/ci-packet-settings.json` was written.
    suppression_settings_written: bool,
    /// True once any packet step body actually ran (#21851).
    packet_materialized: bool,
    /// True after a producer child actually started with `--suppression-policy`.
    suppression_policy_applied: bool,
}

impl PacketRun {
    fn finalize_suppression_settings(&mut self) -> StageResult {
        if !self.packet_materialized || self.suppression_policy_applied {
            return Ok(());
        }
        suppression_policy::write_settings(
            &self.root,
            self.suppression_policy.as_ref(),
            false,
            false,
        )?;
        self.suppression_settings_written = true;
        Ok(())
    }

    fn push_suppression_policy(&mut self, argv: &mut Vec<String>) -> StageResult {
        if let Some(policy) = &self.suppression_policy {
            if !self.suppression_policy_applied && !self.suppression_settings_written {
                suppression_policy::write_settings(&self.root, Some(policy), false, true)?;
                self.suppression_settings_written = true;
            }
            suppression_policy::append_suppression_policy(argv, policy);
        }
        Ok(())
    }

    fn complete_suppression_policy_handoff(&mut self, args: &[String]) -> StageResult {
        if self.suppression_policy_applied {
            return Ok(());
        }
        let forwarded = args
            .windows(2)
            .any(|window| window[0] == "--suppression-policy");
        if !forwarded {
            return Ok(());
        }
        let Some(policy) = self.suppression_policy.as_ref() else {
            return Ok(());
        };
        suppression_policy::write_settings(&self.root, Some(policy), true, false)?;
        self.suppression_policy_applied = true;
        self.suppression_settings_written = true;
        Ok(())
    }

    fn resume_workflow_commands(token: &str) {
        // The marker starts its own line even when the child's last line had
        // no newline; a marker glued to that line would leave every later
        // command of the step unread.
        println!("\n::{token}::");
        let _ = std::io::stdout().flush();
    }
}

type StageResult = Result<(), String>;

/// The log-group name of the gate evaluation stage.
const GATE_STAGE: &str = "Evaluate RIPR gate decision";

impl PacketRun {
    /// The packet's exit once every stage ran: `3` only when the gate blocked
    /// and no other required step failed; any other required failure is `2`.
    fn outcome(&self) -> Result<(), CommandError> {
        if self.failed.is_empty() {
            return Ok(());
        }
        let failed = self.failed.join(", ");
        if self.gate_blocked && self.failed.iter().all(|step| step == GATE_STAGE) {
            return Err(CommandError::Decision(format!(
                "{COMMAND}: the RIPR gate blocked this pull request (gate exit 3). The rest of the packet was written; read target/ripr/reports/gate-decision.md for the blocking reasons and how to clear them."
            )));
        }
        Err(CommandError::Failure(format!(
            "{COMMAND}: required step(s) failed: {failed}. The rest of the packet was written; see each step's log group above."
        )))
    }
    /// A regular file, as `[ -f ]` and `hashFiles()` tested: a directory at
    /// an input path does not count.
    fn exists(&self, relative: &str) -> bool {
        self.root.join(relative).is_file()
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    fn mkdir(&self, relative: &str) -> StageResult {
        fs::create_dir_all(self.path(relative))
            .map_err(|err| format!("cannot create {relative}: {err}; check you can write under the output directory, then rerun"))
    }

    fn copy(&self, from: &str, to: &str) -> StageResult {
        // Read, then write through the symlink-refusing advisory writer: a
        // plain `fs::copy` follows a planted destination link.
        let bytes = crate::bounded_input::read_repository_file_bytes(self.path(from))
            .map_err(|err| format!("cannot copy {from} to {to}: {err}; check the source exists and the destination is writable, then rerun"))?;
        crate::output::file_write::write(&self.path(to), &bytes)
            .map_err(|err| format!("cannot copy {from} to {to}: {err}; check the source exists and the destination is writable, then rerun"))?;
        // `fs::copy` carried the source's permission bits; so does this.
        let permissions = fs::metadata(self.path(from))
            .map_err(|err| format!("cannot copy {from} to {to}: {err}; check the source exists and the destination is writable, then rerun"))?
            .permissions();
        fs::set_permissions(self.path(to), permissions)
            .map_err(|err| format!("cannot copy {from} to {to}: {err}; check the source exists and the destination is writable, then rerun"))
    }

    fn stage(
        &mut self,
        name: &str,
        when: When,
        role: Role,
        condition: bool,
        body: impl FnOnce(&mut Self) -> StageResult,
    ) {
        self.seen.push((name.to_string(), when, role));
        if !self.only.is_empty() && !self.only.iter().any(|step| step == name) {
            return;
        }
        if !condition || (when == When::Success && !self.failed.is_empty()) {
            // A step named with --step says why it did not run, so a skip
            // is not mistaken for a pass.
            if !self.only.is_empty() {
                let reason = if condition {
                    "an earlier required step failed"
                } else {
                    "its inputs or settings are absent"
                };
                println!("RIPR step \"{name}\" skipped: {reason}.");
            }
            return;
        }
        self.packet_materialized = true;
        println!("::group::{name}");
        let result = body(self);
        println!("::endgroup::");
        let Err(err) = result else {
            return;
        };
        let continues = match role {
            Role::Advisory => true,
            Role::GateCritical => self.settings.advisory(),
            Role::Required => false,
        };
        if continues {
            println!(
                "RIPR step \"{name}\" failed and is advisory; continuing: {}",
                workflow_data(&err)
            );
        } else {
            println!("::error title={name}::{}", workflow_data(&err));
            self.failed.push(name.to_string());
        }
    }

    /// `ripr ARGS` from the workspace root, its output in the job log.
    fn ripr(&mut self, args: &[String]) -> StageResult {
        self.spawn(args, None)
    }

    /// `ripr ARGS > OUT`: the file is truncated before the command runs, as
    /// the shell redirect did.
    /// #17422: code scanning posts each uploaded result on a changed line as
    /// a review comment, so the uploaded diff SARIF keeps judged findings
    /// only, and of those only the ones that name a gap (#18963), and states
    /// how many it left out (`sarif_upload`). A recorded run wrote no file
    /// and has nothing to rewrite.
    fn keep_judged_findings_for_upload(&self) -> StageResult {
        if self.recorded.is_some() {
            return Ok(());
        }
        let path = self.path(DIFF_SARIF);
        let text = fs::read_to_string(&path).map_err(|err| {
            format!("cannot read {DIFF_SARIF}: {err}; rerun the step so `ripr check --format sarif` writes it")
        })?;
        let (judged, omitted) = sarif_upload::judged_only(&text)
            .map_err(|err| format!("{err}; {DIFF_SARIF} was left as written"))?;
        crate::output::file_write::write(&path, judged.as_bytes()).map_err(|err| {
            format!(
                "cannot write {DIFF_SARIF}: {err}; check you can write to that path, then rerun"
            )
        })?;
        if omitted.unjudged > 0 {
            println!(
                "Left {} finding(s) ripr could not judge out of the uploaded SARIF, so code scanning does not comment on them; they stay in target/ripr/pr/check.json and the ripr-reports artifact.",
                omitted.unjudged
            );
        }
        if omitted.exposed > 0 {
            println!(
                "Left {} finding(s) that tests appear to notice out of the uploaded SARIF, so code scanning comments only where there is a gap; they stay in target/ripr/pr/check.json and the ripr-reports artifact.",
                omitted.exposed
            );
        }
        let cut = serde_json::from_str::<Value>(&judged)
            .ok()
            .and_then(|document| sarif_results_cut(&document));
        if let Some(cut) = cut {
            println!(
                "The uploaded SARIF was cut: {} of {} results did not fit the {}-byte results budget, so code scanning does not show all of them. Set {SARIF_RESULTS_BYTES_ENV} in the workflow `env:` to a larger byte count, or 0 to remove the cap.",
                cut.omitted, cut.total, cut.budget
            );
        }
        Ok(())
    }

    fn ripr_to(&mut self, args: &[String], out: &str) -> StageResult {
        self.ripr_to_env(args, out, &[])
    }

    /// `VAR=… ripr ARGS > OUT`: one child runs with explicit environment
    /// overrides while the packet's own environment is unchanged. Recorded
    /// lines carry the overrides as a `VAR=…` prefix so the override is
    /// visible in `--dry-run`-style packet transcripts.
    fn ripr_to_env(&mut self, args: &[String], out: &str, env: &[(&str, &str)]) -> StageResult {
        let target = self.path(out);
        // Same symlink-refusing owner as every other advisory write: refuse a
        // planted link or non-regular leaf, then truncate by replacing the
        // regular file with an exclusive no-follow create.
        crate::output::file_write::validate_destination(&target).map_err(|err| {
            format!("cannot write {out}: {err}; check you can write to that path, then rerun")
        })?;
        // `File::create` kept an existing file's mode; keep it across the
        // replace too.
        let previous_permissions = fs::metadata(&target).ok().map(|meta| meta.permissions());
        if target.exists() {
            fs::remove_file(&target).map_err(|err| {
                format!("cannot write {out}: {err}; check you can write to that path, then rerun")
            })?;
        }
        let file = crate::output::file_write::create_exclusive(&target).map_err(|err| {
            format!("cannot write {out}: {err}; check you can write to that path, then rerun")
        })?;
        if let Some(permissions) = previous_permissions {
            file.set_permissions(permissions).map_err(|err| {
                format!("cannot write {out}: {err}; check you can write to that path, then rerun")
            })?;
        }
        if let Some(recorded) = &self.recorded {
            let prefix = env
                .iter()
                .map(|(name, value)| format!("{name}={value} "))
                .collect::<String>();
            recorded
                .borrow_mut()
                .push(format!("{prefix}ripr {} > {out}", args.join(" ")));
            return self.complete_suppression_policy_handoff(args);
        }
        self.spawn_env(args, Some(file), env)
    }

    fn spawn(&mut self, args: &[String], stdout: Option<fs::File>) -> StageResult {
        self.spawn_env(args, stdout, &[])
    }

    fn spawn_env(
        &mut self,
        args: &[String],
        stdout: Option<fs::File>,
        env: &[(&str, &str)],
    ) -> StageResult {
        match self.spawn_code(args, stdout, env)? {
            Some(0) => Ok(()),
            Some(code) => Err(format!("`ripr {}` exited {code}", args.join(" "))),
            None => Err(format!(
                "`ripr {}` was terminated by a signal",
                args.join(" ")
            )),
        }
    }

    /// Runs one child and returns its exit code (`None` when a signal ended
    /// it). A recorded run reports `Some(0)`. `stdout` is the file the child's
    /// report goes to; `None` sends it to the job log.
    ///
    /// Everything the child sends to the job log sits inside a
    /// `::stop-commands::` window. A child's report and notices quote
    /// repository text (a path, an assertion, a test name), and a pull request
    /// can name a file `x<newline>::error::...`, which the runner would
    /// otherwise read as a workflow command. The child's stderr joins this
    /// process's stdout so both reach the runner as one ordered stream: the
    /// runner reads the two pipes independently, so a last stderr line could
    /// otherwise land after the resume marker.
    fn spawn_code(
        &mut self,
        args: &[String],
        stdout: Option<fs::File>,
        env: &[(&str, &str)],
    ) -> Result<Option<i32>, String> {
        if let Some(recorded) = &self.recorded {
            recorded
                .borrow_mut()
                .push(format!("ripr {}", args.join(" ")));
            self.complete_suppression_policy_handoff(args)?;
            return Ok(Some(0));
        }
        let token = workflow_command_pause_token();
        println!("::stop-commands::{token}");
        let _ = std::io::stdout().flush();
        let mut command = Command::new(&self.exe);
        command
            .args(args)
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .stdout(stdout.map_or_else(Stdio::inherit, Stdio::from))
            .stderr(Stdio::from(std::io::stdout()));
        if self.quiet {
            command.env(crate::cli::progress::QUIET_ENV, "1");
        }
        for (name, value) in env {
            command.env(name, value);
        }
        let shown = format!("ripr {}", args.join(" "));
        let mut child = match OwnedProcess::spawn(command) {
            Ok(child) => child,
            Err(err) => {
                Self::resume_workflow_commands(&token);
                return Err(format!(
                    "`{shown}` could not run: {err}; check that command is installed and on PATH"
                ));
            }
        };
        let handoff = self.complete_suppression_policy_handoff(args);
        let status = child.wait().map_err(|err| {
            format!("`{shown}` could not run: {err}; check that command is installed and on PATH")
        });
        Self::resume_workflow_commands(&token);
        handoff?;
        status.map(|value| value.code())
    }

    fn all_stages(&mut self) {
        let pr = self.settings.pull_request();

        self.stage(
            "Generate RIPR pilot packet",
            When::Success,
            Role::Advisory,
            true,
            |run| {
                let argv = pilot_argv(&run.settings.base_ref, run.settings.pilot_timeout_ms);
                run.ripr(&argv)
            },
        );

        self.stage(
            "Prepare RIPR editor-agent artifacts",
            When::Always,
            Role::Advisory,
            true,
            Self::prepare_editor_agent_artifacts,
        );

        // Run alone with --step, the agent loop reads the seam the prepare
        // step would have set; a full run keeps the prepare step's answer.
        let top_seam = if self.only.is_empty() {
            self.top_seam.clone()
        } else {
            crate::bounded_input::read_repository_file_bytes(
                self.path("target/ripr/pilot/pilot-summary.json"),
            )
            .ok()
            .and_then(|bytes| top_seam_id(&bytes))
        };
        self.stage(
            "Generate RIPR agent loop artifacts",
            When::Always,
            Role::Advisory,
            top_seam.is_some(),
            |run| run.agent_loop(top_seam.as_deref().unwrap_or_default()),
        );

        self.stage(
            "Render RIPR gap decision ledger",
            When::Always,
            Role::Advisory,
            self.exists(REPO_EXPOSURE),
            |run| {
                run.mkdir(REPORTS)?;
                run.first_run_child(&args(&[
                    "reports",
                    "gap-ledger",
                    "--root",
                    ".",
                    "--repo-exposure",
                    REPO_EXPOSURE,
                    "--out",
                    GAP_LEDGER,
                    "--out-md",
                    "target/ripr/reports/gap-decision-ledger.md",
                ]))
            },
        );

        self.stage(
            "Capture pull request diff",
            When::Success,
            Role::Required,
            pr,
            Self::capture_pull_request_diff,
        );

        self.stage(
            "Run RIPR PR guidance report",
            When::Success,
            Role::GateCritical,
            pr,
            Self::pr_guidance,
        );

        self.stage(
            "Plan RIPR inline comments",
            When::Always,
            Role::Advisory,
            // An empty mode means `off`, as `--comment-mode` documents and
            // `ci-summary` reads it (#11146); only a named mode is planned.
            pr && effective_comment_mode(&self.settings.comment_mode) != "off"
                && self.exists(COMMENTS_JSON),
            Self::plan_inline_comments,
        );

        self.stage(
            "Capture RIPR gate labels",
            When::Always,
            Role::Advisory,
            pr,
            Self::capture_labels,
        );

        let sarif = self.settings.upload_sarif == "true";
        self.stage(
            "Render RIPR diff SARIF",
            When::Success,
            Role::GateCritical,
            sarif && pr,
            |run| {
                let mut argv = args(&[
                    "check",
                    "--root",
                    ".",
                    "--diff",
                    "target/ripr/reports/pr.diff",
                    "--format",
                    "sarif",
                ]);
                run.push_suppression_policy(&mut argv)?;
                run.ripr_to(&argv, DIFF_SARIF)?;
                run.keep_judged_findings_for_upload()
            },
        );

        // The repo seam SARIF covers every seam in the repository. On a pull
        // request its alerts on changed lines repeat the diff SARIF's, so a
        // reviewer saw two or three code-scanning alerts on one line; it is
        // rendered (and uploaded) only on a manual run of the workflow.
        self.stage(
            "Render RIPR repo seam SARIF",
            When::Success,
            Role::GateCritical,
            sarif && !pr,
            |run| {
                run.mkdir(REPORTS)?;
                let argv = args(&[
                    "check",
                    "--root",
                    ".",
                    "--mode",
                    "ready",
                    "--format",
                    "repo-sarif",
                ]);
                // Repo SARIF uses the repository inventory projection; `check`
                // refuses `--suppression-policy` for this format (#15377).
                run.ripr_to(&argv, "target/ripr/reports/ripr-seams.sarif")
            },
        );

        // These files are uploaded with the run; they do not update a README
        // badge endpoint. Publishing a badge is a separate reviewed workflow
        // (docs/BADGE_ADOPTION.md).
        self.stage(
            "Render RIPR repo badge artifacts",
            When::Success,
            Role::Advisory,
            true,
            |run| {
                run.mkdir(REPORTS)?;
                run.ripr_to(
                    &args(&[
                        "check",
                        "--root",
                        ".",
                        "--mode",
                        "ready",
                        "--format",
                        "repo-badge-json",
                    ]),
                    "target/ripr/reports/repo-ripr-badge.json",
                )?;
                run.ripr_to(
                    &args(&[
                        "check",
                        "--root",
                        ".",
                        "--mode",
                        "ready",
                        "--format",
                        "repo-badge-shields",
                    ]),
                    "target/ripr/reports/repo-ripr-badge-shields.json",
                )
            },
        );

        self.stage(
            GATE_STAGE,
            When::Always,
            Role::Required,
            !self.settings.gate_mode.is_empty() && self.exists(COMMENTS_JSON),
            Self::evaluate_gate,
        );

        self.stage(
            "Render RIPR baseline debt delta",
            When::Always,
            Role::Advisory,
            !self.settings.gate_baseline.is_empty() && self.exists(GATE_DECISION),
            |run| {
                run.mkdir(REPORTS)?;
                let baseline = run.settings.gate_baseline.clone();
                run.ripr(&args(&[
                    "baseline",
                    "diff",
                    "--baseline",
                    &baseline,
                    "--current",
                    GATE_DECISION,
                    "--out",
                    BASELINE_DELTA,
                    "--out-md",
                    "target/ripr/reports/baseline-debt-delta.md",
                ]))
            },
        );

        self.stage(
            "Render RIPR Zero status",
            When::Always,
            Role::Advisory,
            self.exists(BASELINE_DELTA),
            |run| {
                run.mkdir(REPORTS)?;
                let mut argv = args(&[
                    "zero",
                    "status",
                    "--delta",
                    BASELINE_DELTA,
                    "--out",
                    ZERO_STATUS,
                    "--out-md",
                    "target/ripr/reports/ripr-zero-status.md",
                ]);
                if !run.settings.gate_baseline.is_empty() {
                    argv.extend(args(&["--baseline", &run.settings.gate_baseline]));
                }
                run.push_present(
                    &mut argv,
                    &[
                        ("--gate", GATE_DECISION),
                        ("--pr-guidance", COMMENTS_JSON),
                        ("--recommendation-calibration", RECOMMENDATION_CALIBRATION),
                    ],
                );
                run.ripr(&argv)
            },
        );

        self.stage(
            "Render RIPR PR evidence ledger",
            When::Always,
            Role::Advisory,
            pr && self.exists(COMMENTS_JSON),
            Self::pr_evidence_ledger,
        );

        self.stage(
            "Render RIPR waiver aging",
            When::Always,
            Role::Advisory,
            self.exists(PR_LEDGER),
            |run| {
                run.mkdir(REPORTS)?;
                let mut argv = args(&[
                    "policy",
                    "waiver-aging",
                    "--root",
                    ".",
                    "--ledger",
                    PR_LEDGER,
                    "--out",
                    "target/ripr/reports/waiver-aging.json",
                    "--out-md",
                    "target/ripr/reports/waiver-aging.md",
                ]);
                run.push_present(
                    &mut argv,
                    &[("--history", ".ripr/pr-evidence-ledger.jsonl")],
                );
                run.ripr(&argv)
            },
        );

        self.stage(
            "Render RIPR suppression health",
            When::Always,
            Role::Advisory,
            true,
            |run| {
                run.mkdir(REPORTS)?;
                run.ripr(&args(&[
                    "policy",
                    "suppression-health",
                    "--root",
                    ".",
                    "--out",
                    "target/ripr/reports/suppression-health.json",
                    "--out-md",
                    "target/ripr/reports/suppression-health.md",
                ]))
            },
        );

        self.stage(
            "Render RIPR policy readiness",
            When::Always,
            Role::Advisory,
            true,
            |run| {
                run.mkdir(REPORTS)?;
                let mut argv = args(&[
                    "policy",
                    "readiness",
                    "--root",
                    ".",
                    "--out",
                    "target/ripr/reports/policy-readiness.json",
                    "--out-md",
                    "target/ripr/reports/policy-readiness.md",
                ]);
                run.push_present(
                    &mut argv,
                    &[
                        ("--gate-decision", GATE_DECISION),
                        ("--baseline-delta", BASELINE_DELTA),
                        ("--recommendation-calibration", RECOMMENDATION_CALIBRATION),
                        ("--mutation-calibration", MUTATION_CALIBRATION),
                        ("--waiver-aging", "target/ripr/reports/waiver-aging.json"),
                        (
                            "--suppression-health",
                            "target/ripr/reports/suppression-health.json",
                        ),
                    ],
                );
                run.ripr(&argv)
            },
        );

        self.stage(
            "Render RIPR policy operations",
            When::Always,
            Role::Advisory,
            self.exists("target/ripr/reports/policy-readiness.json"),
            |run| {
                run.mkdir(REPORTS)?;
                let mut argv = args(&[
                    "policy",
                    "operations",
                    "--root",
                    ".",
                    "--policy-readiness",
                    "target/ripr/reports/policy-readiness.json",
                    "--out",
                    POLICY_OPERATIONS,
                    "--out-md",
                    "target/ripr/reports/policy-operations.md",
                ]);
                run.push_present(
                    &mut argv,
                    &[
                        ("--waiver-aging", "target/ripr/reports/waiver-aging.json"),
                        (
                            "--suppression-health",
                            "target/ripr/reports/suppression-health.json",
                        ),
                        ("--baseline-delta", BASELINE_DELTA),
                        ("--gate-decision", GATE_DECISION),
                        ("--recommendation-calibration", RECOMMENDATION_CALIBRATION),
                        ("--mutation-calibration", MUTATION_CALIBRATION),
                        ("--preview-boundary", REPO_EXPOSURE),
                    ],
                );
                run.ripr(&argv)
            },
        );

        self.stage(
            "Render RIPR policy history",
            When::Always,
            Role::Advisory,
            self.exists(POLICY_OPERATIONS),
            |run| {
                run.mkdir(REPORTS)?;
                // Record the analyzed commit. On a PR, GITHUB_SHA names the
                // merge commit, which the workflow does not check out.
                let commit = if run.recorded.is_some() {
                    "HEAD".to_string()
                } else {
                    crate::git::run_git(&run.root, &["rev-parse", "HEAD"])?
                };
                let mut argv = args(&[
                    "policy",
                    "history",
                    "--root",
                    ".",
                    "--current",
                    POLICY_OPERATIONS,
                    "--commit",
                    &commit,
                    "--out",
                    "target/ripr/reports/policy-history.json",
                    "--out-md",
                    "target/ripr/reports/policy-history.md",
                ]);
                run.push_present(&mut argv, &[("--history", ".ripr/policy-history.jsonl")]);
                if run.settings.pull_request() {
                    argv.extend(args(&["--pr-number", &run.settings.event_number]));
                }
                run.ripr(&argv)
            },
        );

        self.stage(
            "Render RIPR policy promotion packets",
            When::Always,
            Role::Advisory,
            self.exists(POLICY_OPERATIONS),
            |run| {
                run.mkdir(REPORTS)?;
                for target_mode in [
                    "visible-only",
                    "acknowledgeable",
                    "baseline-check",
                    "calibrated-gate",
                ] {
                    let mut argv = args(&[
                        "policy",
                        "promote",
                        "--to",
                        target_mode,
                        "--operations",
                        POLICY_OPERATIONS,
                        "--out",
                        &format!("target/ripr/reports/policy-promotion-{target_mode}.json"),
                        "--out-md",
                        &format!("target/ripr/reports/policy-promotion-{target_mode}.md"),
                    ]);
                    run.push_present(
                        &mut argv,
                        &[("--history", "target/ripr/reports/policy-history.json")],
                    );
                    run.ripr(&argv)?;
                }
                Ok(())
            },
        );

        self.stage(
            "Render RIPR preview promotion packets",
            When::Always,
            Role::Advisory,
            true,
            Self::preview_promotion_packets,
        );

        self.stage(
            "Render RIPR test-oracle assistant proof",
            When::Always,
            Role::Advisory,
            [
                COMMENTS_JSON,
                WORKFLOW_AGENT_BRIEF_ARTIFACT,
                WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
                WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
                WORKFLOW_AGENT_RECEIPT_ARTIFACT,
                PR_LEDGER,
            ]
            .iter()
            .all(|path| self.exists(path)),
            |run| {
                run.mkdir(REPORTS)?;
                let mut argv = args(&[
                    "assistant-loop",
                    "proof",
                    "--root",
                    ".",
                    "--pr-guidance",
                    COMMENTS_JSON,
                    "--agent-packet",
                    WORKFLOW_AGENT_BRIEF_ARTIFACT,
                    "--before",
                    WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
                    "--after",
                    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
                    "--receipt",
                    WORKFLOW_AGENT_RECEIPT_ARTIFACT,
                    "--ledger",
                    PR_LEDGER,
                    "--out",
                    ASSISTANT_PROOF,
                    "--out-md",
                    "target/ripr/reports/test-oracle-assistant-proof.md",
                ]);
                run.push_present(
                    &mut argv,
                    &[
                        ("--coverage-frontier", COVERAGE_FRONTIER),
                        ("--gate-decision", GATE_DECISION),
                    ],
                );
                run.ripr(&argv)
            },
        );

        self.stage(
            "Render RIPR assistant loop health",
            When::Always,
            Role::Advisory,
            self.exists(ASSISTANT_PROOF),
            |run| {
                run.mkdir(REPORTS)?;
                run.ripr(&args(&[
                    "assistant-loop",
                    "health",
                    "--root",
                    ".",
                    "--proof",
                    ASSISTANT_PROOF,
                    "--out",
                    "target/ripr/reports/assistant-loop-health.json",
                    "--out-md",
                    "target/ripr/reports/assistant-loop-health.md",
                ]))
            },
        );

        self.stage(
            "Render RIPR first useful action",
            When::Always,
            Role::Advisory,
            true,
            |run| run.first_useful_action(GAP_LEDGER),
        );

        self.stage(
            "Render RIPR PR review front panel",
            When::Always,
            Role::Advisory,
            true,
            Self::pr_review_front_panel,
        );

        // first-pr checks its base resolves and that the review cards were
        // built for the same base. Without --base it resolves the default
        // branch, which is not the base of a PR into another branch, so pass
        // the PR base. A manual run has no PR base; use the default branch.
        self.stage(
            "Render RIPR first-pr start-here",
            When::Always,
            Role::Advisory,
            true,
            |run| {
                run.mkdir(REPORTS)?;
                // Fail closed before composing (#7368): when neither
                // base_ref nor default_branch is present in the event
                // payload, `origin/{base}` would be the literal `origin/`,
                // and the start-here recovery command would carry an invalid
                // refspec (`+refs/heads/:refs/remotes/origin/`) that git
                // rejects outright. Skip with an explicit note instead of
                // writing a start-here whose next action cannot succeed.
                let Some(base) = run.first_run_base() else {
                    // A reused target/ripr/reports can still hold a
                    // start-here packet from an earlier run whose base was
                    // derivable; leaving it in place would let the index and
                    // CI summary present the earlier packet as this run's
                    // guidance. Remove both outputs with the skip.
                    for stale in ["start-here.json", "start-here.md"] {
                        let _ = fs::remove_file(run.root.join(REPORTS).join(stale));
                    }
                    println!(
                        "RIPR step \"Render RIPR first-pr start-here\" skipped: no base derivable from the event payload (base_ref and default_branch are both empty); re-run with an event JSON that names the repository's default branch."
                    );
                    return Ok(());
                };
                run.first_run_child(&args(&[
                    "first-pr",
                    "--root",
                    ".",
                    "--base",
                    &base,
                    "--head",
                    "HEAD",
                    "--gap-ledger",
                    GAP_LEDGER,
                    "--first-action",
                    "target/ripr/reports/first-useful-action.json",
                    "--review-comments",
                    COMMENTS_JSON,
                    "--agent-packet",
                    WORKFLOW_AGENT_PACKET_ARTIFACT,
                    "--gate-decision",
                    GATE_DECISION,
                    "--receipts-dir",
                    "target/ripr/receipts",
                    "--output-dir",
                    REPORTS,
                ]))
            },
        );

        self.stage(
            "Render RIPR report packet index",
            When::Always,
            Role::Advisory,
            true,
            Self::report_packet_index,
        );

        self.stage(
            "Render RIPR LLM work-loop summaries",
            When::Always,
            Role::Advisory,
            true,
            |run| {
                run.mkdir("target/ripr/workflow")?;
                run.ripr_to(
                    &args(&["agent", "status", "--root", ".", "--json"]),
                    WORKFLOW_AGENT_STATUS_ARTIFACT,
                )?;
                run.ripr_to(
                    &args(&["agent", "status", "--root", "."]),
                    WORKFLOW_AGENT_STATUS_MARKDOWN_ARTIFACT,
                )?;
                run.ripr_to(
                    &args(&["agent", "review-summary", "--root", ".", "--json"]),
                    WORKFLOW_AGENT_REVIEW_SUMMARY_ARTIFACT,
                )?;
                run.ripr_to(
                    &args(&["agent", "review-summary", "--root", "."]),
                    WORKFLOW_AGENT_REVIEW_SUMMARY_MARKDOWN_ARTIFACT,
                )
            },
        );

        // Green-with-missing-artifacts is a real failure mode (#2009): report
        // it visibly without failing the advisory packet. This runs before
        // the annotations so GitHub's per-step annotation cap cannot drop it.
        self.stage(
            "Check RIPR advisory artifacts",
            When::Always,
            Role::Advisory,
            true,
            |run| {
                run.check_advisory_artifacts();
                Ok(())
            },
        );

        self.stage(
            "Emit RIPR PR guidance annotations",
            When::Always,
            Role::Advisory,
            self.exists(COMMENTS_JSON),
            Self::emit_annotations,
        );
    }

    /// Append `FLAG PATH` for each path that exists.
    fn push_present(&self, argv: &mut Vec<String>, optional: &[(&str, &str)]) {
        for (flag, path) in optional {
            if self.exists(path) {
                argv.push((*flag).to_string());
                argv.push((*path).to_string());
            }
        }
    }

    /// Append `FLAG PATH` for each path that exists, and say whether any did.
    fn push_inputs(&self, argv: &mut Vec<String>, optional: &[(&str, &str)]) -> bool {
        let before = argv.len();
        self.push_present(argv, optional);
        argv.len() > before
    }

    fn prepare_editor_agent_artifacts(&mut self) -> StageResult {
        self.mkdir(REPORTS)?;
        self.mkdir("target/ripr/agent")?;
        self.mkdir("target/ripr/workflow")?;
        if self.exists(PILOT_BEFORE_SNAPSHOT_ARTIFACT) {
            self.copy(PILOT_BEFORE_SNAPSHOT_ARTIFACT, REPO_EXPOSURE)?;
            self.copy(
                PILOT_BEFORE_SNAPSHOT_ARTIFACT,
                WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
            )?;
        }
        if self.exists("target/ripr/pilot/agent-seam-packets.json") {
            self.copy(
                "target/ripr/pilot/agent-seam-packets.json",
                WORKFLOW_AGENT_SEAM_PACKETS_ARTIFACT,
            )?;
        }
        if let Ok(bytes) = crate::bounded_input::read_repository_file_bytes(
            self.path("target/ripr/pilot/pilot-summary.json"),
        ) {
            self.top_seam = top_seam_id(&bytes);
        }
        Ok(())
    }

    /// CI writes the before side of the repair loop only: the workflow
    /// manifest, brief, and packet the focused-test edit starts from. The
    /// after snapshot, verify, and receipt need that edit between the
    /// snapshots, so the repair's `--attempt ... --phase after` command
    /// produces them where the edit happens (#3906). The packet lands through
    /// a temporary file so a failed render never leaves an empty JSON
    /// artifact for later stages or the upload.
    fn agent_loop(&mut self, seam: &str) -> StageResult {
        // `--step` can run this stage without the preparation stage, so it
        // creates both output directories itself.
        self.mkdir("target/ripr/workflow")?;
        self.mkdir("target/ripr/agent")?;
        let start = args(&[
            "agent",
            "start",
            "--root",
            ".",
            "--seam-id",
            seam,
            "--out",
            "target/ripr/workflow",
        ]);
        match self.spawn_code(&start, None, &[])? {
            Some(0) => {}
            // Exit 3 is "ripr declined" (docs/EXIT_CODES.md): ripr ran and
            // chose not to start a repair for this seam. That is an expected
            // outcome, not a failure; there is no brief to package (#11206).
            Some(3) => {
                println!(
                    "RIPR agent loop skipped: `ripr agent start` declined seam {seam} (exit 3). \
                     This is an expected decline, not a failure; the output above says why. \
                     No agent brief or packet was written for this seam."
                );
                return Ok(());
            }
            Some(code) => return Err(format!("`ripr {}` exited {code}", start.join(" "))),
            None => {
                return Err(format!(
                    "`ripr {}` was terminated by a signal",
                    start.join(" ")
                ));
            }
        }
        let pending = format!("{WORKFLOW_AGENT_PACKET_ARTIFACT}.partial");
        let rendered = self.ripr_to(
            &args(&[
                "agent",
                "packet",
                "--root",
                ".",
                "--seam-id",
                seam,
                "--json",
            ]),
            &pending,
        );
        if let Err(err) = rendered {
            let _ = fs::remove_file(self.path(&pending));
            return Err(err);
        }
        let packet = self.path(WORKFLOW_AGENT_PACKET_ARTIFACT);
        crate::atomic_file::replace_retry::rename_replacing(&self.path(&pending), &packet)
        .map_err(|err| crate::atomic_file::replace_retry::with_holder_hint(&packet, err))
        .map_err(|err| format!("cannot move the agent packet into place: {err}; check you can write under target/ripr, then rerun"))?;
        self.copy(WORKFLOW_AGENT_PACKET_ARTIFACT, EDITOR_AGENT_PACKET_ARTIFACT)?;
        self.copy(WORKFLOW_AGENT_BRIEF_ARTIFACT, EDITOR_AGENT_BRIEF_ARTIFACT)
    }

    /// Pinned diff contract (#4005): the same presentation pins as the
    /// production loaders. Ambient external-diff, textconv, color, context,
    /// path-quoting, and side-prefix configuration must not change the bytes
    /// RIPR analyzes.
    fn capture_pull_request_diff(&mut self) -> StageResult {
        self.mkdir(REPORTS)?;
        let base_ref = format!("origin/{}", self.settings.base_ref);
        if let Some(recorded) = &self.recorded {
            recorded.borrow_mut().push(format!(
                "capture {base_ref}...HEAD > target/ripr/reports/pr.diff"
            ));
            return Ok(());
        }
        let base_sha = crate::git::run_git(
            &self.root,
            &["rev-parse", "--verify", &format!("{base_ref}^{{commit}}")],
        )
        .map_err(|err| unresolved_base_message(&self.root, &base_ref, &err.to_string()))?;
        let head_sha = crate::git::run_git(&self.root, &["rev-parse", "--verify", "HEAD^{commit}"])
            .map_err(|err| format!("ripr: cannot resolve HEAD: {err}; run inside a git checkout that has at least one commit"))?;
        let range = format!("{base_sha}...{head_sha}");
        // The shared assembly owns the pinned argv (#9365): no restated
        // flags here, so an ambient rename limit, diff algorithm or
        // abbreviation cannot change the recorded bytes.
        let diff = crate::analysis::load_ci_packet_diff_bytes(&self.root, &range)
        .map_err(|err| format!("ripr: git diff failed for {range}: {err}; fetch the base ref (in CI, check out with full history), then rerun"))?;
        crate::output::file_write::write(&self.path("target/ripr/reports/pr.diff"), &diff)
            .map_err(|err| format!("cannot write target/ripr/reports/pr.diff: {err}; check you can write under target/ripr, then rerun"))?;
        let receipt = DiffReceipt {
            tool: "ripr",
            kind: "pr-diff-receipt",
            base_ref: &base_ref,
            base_sha: &base_sha,
            head_sha: &head_sha,
            byte_count: diff.len(),
            sha256: &hex(&Sha256::digest(&diff)),
        };
        let mut json = serde_json::to_string_pretty(&receipt)
            .map_err(|err| format!("cannot render the diff receipt: {err}; report this as a ripr bug with the command you ran"))?;
        json.push('\n');
        crate::output::file_write::write(
            &self.path("target/ripr/reports/pr-diff.receipt.json"),
            json.as_bytes(),
        )
        .map_err(|err| format!("cannot write target/ripr/reports/pr-diff.receipt.json: {err}; check you can write under target/ripr, then rerun"))?;
        if diff.is_empty() {
            let names = git_bytes(
                &self.root,
                &[
                    "-c",
                    "core.quotePath=true",
                    "diff",
                    "--name-only",
                    crate::git::SUBMODULE_POINTERS_ONLY,
                    "-z",
                    &range,
                ],
            )
            .map_err(|err| format!("ripr: git diff --name-only failed for {range}: {err}; fetch the base ref (in CI, check out with full history), then rerun"))?;
            let changed = names.iter().filter(|byte| **byte == 0).count();
            if changed != 0 {
                return Err(format!(
                    "ripr: empty patch but {changed} changed path(s); refusing an absent result; fetch full git history and rerun, or report this as a ripr bug with the command you ran"
                ));
            }
        }
        Ok(())
    }

    /// Gate-critical producer (#2009): advisory by default, but a blocking
    /// `RIPR_GATE_MODE` must not green-on-error past the gate's own input.
    /// The PR-guidance producer runs with the findings-array byte budget
    /// disabled (`RIPR_CHECK_FINDINGS_BYTES=0`, #11143): `review-comments`
    /// needs the complete document and applies its own brief caps, while the
    /// default 1 MB budget would hand it a `limited_findings_bound` prefix it
    /// must refuse fail-closed. No other packet child gets the override.
    fn pr_guidance(&mut self) -> StageResult {
        self.mkdir("target/ripr/pr")?;
        self.mkdir("target/ripr/review")?;
        let base = format!("origin/{}", self.settings.base_ref);
        let mut check_argv = args(&["check", "--root", ".", "--base", &base, "--format", "json"]);
        self.push_suppression_policy(&mut check_argv)?;
        if let Err(err) =
            self.ripr_to_env(&check_argv, PR_CHECK, &[(CHECK_FINDINGS_BYTES_ENV, "0")])
        {
            println!(
                "RIPR check did not produce a complete result ({}); review-comments will fail closed on the named artifact.",
                workflow_data(&err)
            );
        }
        let mut seam_route = args(&[
            "review-comments",
            "--root",
            ".",
            "--base",
            &base,
            "--head",
            "HEAD",
            "--check-output",
            PR_CHECK,
            "--out",
            COMMENTS_JSON,
        ]);
        self.push_suppression_policy(&mut seam_route)?;
        let seam_route = seam_route;
        self.ripr(&seam_route)?;
        self.preview_gap_ledger_route(&base, &seam_route)
    }

    /// #17926: the base/head route projects Rust seams only. When it says
    /// changed preview-language files were left out and it had no Rust
    /// production file to judge, the pull request's own `check --base`
    /// result is rendered through the route that route's warning names:
    /// a gap ledger from `check.json`, then `review-comments --gap-ledger`
    /// into the same `comments.json`. The summary comment, the annotations,
    /// the inline-comment plan and the gate then read the Python or
    /// TypeScript cards. A pull request that also changed Rust keeps the
    /// base/head report and its warning.
    ///
    /// The ledger is written under `target/ripr/pr`, apart from the
    /// repository gap ledger. If either child fails, the base/head report
    /// is written again, so `comments.json` and its run receipt still
    /// describe one run.
    fn preview_gap_ledger_route(&mut self, base: &str, seam_route: &[String]) -> StageResult {
        let report = fs::read(self.path(COMMENTS_JSON))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        if !report.as_ref().is_some_and(preview_only_seam_report) {
            return Ok(());
        }
        println!(
            "RIPR changed preview-language files only: rendering the review comments from the pull request's gap ledger."
        );
        let gap_route = args(&[
            "review-comments",
            "--root",
            ".",
            "--base",
            base,
            "--head",
            "HEAD",
            "--gap-ledger",
            PR_GAP_LEDGER,
            "--out",
            COMMENTS_JSON,
        ]);
        // #21851: ledger records carry suppression state from the policy-aware
        // `check` above; `--suppression-policy` is refused with `--gap-ledger`.
        let routed = self
            .ripr(&args(&[
                "reports",
                "gap-ledger",
                "--root",
                ".",
                "--check-output",
                PR_CHECK,
                "--out",
                PR_GAP_LEDGER,
                "--out-md",
                "target/ripr/pr/gap-decision-ledger.md",
            ]))
            .and_then(|()| self.ripr(&gap_route));
        if let Err(err) = routed {
            println!(
                "RIPR kept the base/head review comments: the gap-ledger route failed ({}).",
                workflow_data(&err)
            );
            return self.ripr(seam_route);
        }
        Ok(())
    }

    fn plan_inline_comments(&mut self) -> StageResult {
        self.mkdir("target/ripr/review")?;
        let settings = &self.settings;
        let mut argv = args(&[
            "pr-comments",
            "plan",
            "--root",
            ".",
            "--pr-guidance",
            COMMENTS_JSON,
            "--mode",
            effective_comment_mode(&settings.comment_mode),
            "--event-name",
            &settings.event_name,
            "--pull-request",
            &settings.pr_number,
            "--head-repo",
            &settings.head_repo,
            "--base-repo",
            &settings.repository,
            "--out",
            "target/ripr/review/comment-publish-plan.json",
            "--out-md",
            "target/ripr/review/comment-publish-plan.md",
        ]);
        self.push_present(
            &mut argv,
            &[(
                "--existing-comments",
                "target/ripr/review/existing-comments.json",
            )],
        );
        // The publish step holds the job token (`github.token`), which GitHub
        // always provides; this command never sees the token itself.
        argv.push("--token-available".to_string());
        // GitHub gives Dependabot runs a read-only token whatever the
        // permissions block says, so the plan must not claim write. Check
        // the PR author too: a maintainer who reopens a Dependabot PR is the
        // event actor, and the run can still carry the read-only token.
        if settings.actor == "dependabot[bot]" || settings.pr_author == "dependabot[bot]" {
            argv.push("--no-write-permission".to_string());
        } else {
            argv.push("--write-permission".to_string());
        }
        self.ripr(&argv)
    }

    fn capture_labels(&mut self) -> StageResult {
        self.mkdir("target/ci")?;
        let labels = self.settings.labels.clone()?;
        let mut json = serde_json::to_string(&serde_json::json!({ "labels": labels }))
            .map_err(|err| format!("cannot render the labels: {err}; report this as a ripr bug with the command you ran"))?;
        json.push('\n');
        crate::output::file_write::write(&self.path(LABELS_JSON), json.as_bytes()).map_err(|err| {
            format!(
                "cannot write {LABELS_JSON}: {err}; check you can write under target/ci, then rerun"
            )
        })
    }

    fn evaluate_gate(&mut self) -> StageResult {
        // #14081: the gate's own refusal of an unknown mode, as the step's
        // error, instead of a child command line and an exit code.
        if let Some(verdict) = GateVerdict::from_mode(&self.settings.gate_mode) {
            return Err(verdict.annotation());
        }
        self.mkdir(REPORTS)?;
        let mut argv = args(&[
            "gate",
            "evaluate",
            "--root",
            ".",
            "--pr-guidance",
            COMMENTS_JSON,
            "--mode",
            &self.settings.gate_mode,
            "--out",
            GATE_DECISION,
            "--out-md",
            "target/ripr/reports/gate-decision.md",
        ]);
        self.push_present(
            &mut argv,
            &[
                ("--repo-exposure", REPO_EXPOSURE),
                ("--labels-json", LABELS_JSON),
                ("--sarif-policy", "target/ripr/reports/sarif-policy.json"),
                ("--agent-verify", WORKFLOW_AGENT_VERIFY_ARTIFACT),
                ("--agent-receipt", WORKFLOW_AGENT_RECEIPT_ARTIFACT),
                ("--recommendation-calibration", RECOMMENDATION_CALIBRATION),
                ("--mutation-calibration", MUTATION_CALIBRATION),
            ],
        );
        if !self.settings.gate_baseline.is_empty() {
            argv.extend(args(&["--baseline", &self.settings.gate_baseline]));
        }
        let code = self.spawn_code(&argv, None, &[])?;
        // #14841: a blocked gate keeps exit 3 for the packet.
        self.gate_blocked = code == Some(3);
        gate_stage_result(
            code,
            &argv,
            &self.settings.gate_mode,
            crate::bounded_input::read_repository_file_bytes(self.path(GATE_DECISION))
                .ok()
                .as_deref(),
        )
    }

    fn pr_evidence_ledger(&mut self) -> StageResult {
        self.mkdir(REPORTS)?;
        let mut argv = args(&[
            "pr-ledger",
            "record",
            "--pr-number",
            &self.settings.pr_number,
            "--base",
            &format!("origin/{}", self.settings.base_ref),
            "--head",
            "HEAD",
            "--pr-guidance",
            COMMENTS_JSON,
            "--out",
            PR_LEDGER,
            "--out-md",
            "target/ripr/reports/pr-evidence-ledger.md",
        ]);
        self.push_present(
            &mut argv,
            &[
                ("--gate", GATE_DECISION),
                ("--baseline-delta", BASELINE_DELTA),
                ("--zero-status", ZERO_STATUS),
                ("--recommendation-calibration", RECOMMENDATION_CALIBRATION),
                ("--agent-receipt", WORKFLOW_AGENT_RECEIPT_ARTIFACT),
                ("--coverage", "target/ripr/reports/coverage-summary.json"),
                ("--history", ".ripr/pr-evidence-ledger.jsonl"),
            ],
        );
        for label in recorded_labels(&self.path(LABELS_JSON)) {
            argv.push("--label".to_string());
            argv.push(label);
        }
        self.ripr(&argv)
    }

    fn preview_promotion_packets(&mut self) -> StageResult {
        self.mkdir(REPORTS)?;
        let languages = match crate::config::load_for_root(&self.root) {
            Ok(config) => config
                .languages()
                .enabled()
                .iter()
                .map(|language| language.as_str().to_string())
                .filter(|language| language == "typescript" || language == "python")
                .collect::<std::collections::BTreeSet<_>>(),
            Err(err) => {
                println!(
                    "Reading the language configuration failed ({err}); preview promotion packets were not generated. Run `ripr doctor --root .` locally for the underlying error."
                );
                return Ok(());
            }
        };
        if languages.is_empty() {
            println!(
                "No TypeScript or Python preview languages are configured; preview promotion packets were not generated."
            );
            return Ok(());
        }
        for language in languages {
            let mut argv = args(&[
                "policy",
                "preview-promote",
                "--language",
                &language,
                "--class",
                "boundary_gap",
                "--out",
                &format!("target/ripr/reports/preview-promotion-{language}-boundary-gap.json"),
                "--out-md",
                &format!("target/ripr/reports/preview-promotion-{language}-boundary-gap.md"),
            ]);
            self.push_present(
                &mut argv,
                &[(
                    "--evidence",
                    "target/ripr/reports/preview-promotion-evidence.json",
                )],
            );
            self.ripr(&argv)?;
        }
        Ok(())
    }

    fn first_run_child(&mut self, argv: &[String]) -> StageResult {
        self.spawn_env(
            argv,
            None,
            &[(
                crate::output::first_run_ledger::PACKET_BASE,
                self.first_run_base().as_deref().unwrap_or(""),
            )],
        )
    }

    fn first_run_base(&self) -> Option<String> {
        [&self.settings.base_ref, &self.settings.default_branch]
            .into_iter()
            .find(|name| !name.is_empty())
            .map(|name| format!("origin/{name}"))
    }

    fn first_useful_action(&mut self, gap_ledger: &str) -> StageResult {
        self.mkdir(REPORTS)?;
        let mut argv = args(&[
            "first-action",
            "--root",
            ".",
            "--out",
            "target/ripr/reports/first-useful-action.json",
            "--out-md",
            "target/ripr/reports/first-useful-action.md",
        ]);
        let has_input = self.push_inputs(
            &mut argv,
            &[
                ("--pr-guidance", COMMENTS_JSON),
                ("--assistant-proof", ASSISTANT_PROOF),
                ("--gap-ledger", gap_ledger),
                ("--ledger", PR_LEDGER),
                ("--baseline-delta", BASELINE_DELTA),
                ("--receipt", WORKFLOW_AGENT_RECEIPT_ARTIFACT),
                ("--gate-decision", GATE_DECISION),
                ("--coverage-frontier", COVERAGE_FRONTIER),
                (
                    "--editor-context",
                    "target/ripr/workflow/evidence-context.json",
                ),
            ],
        );
        if self.exists(gap_ledger)
            && let Some(base) = self.first_run_base()
        {
            argv.extend(["--gap-base".to_string(), base]);
        }
        if has_input {
            self.first_run_child(&argv)
        } else {
            println!("No RIPR first-useful-action inputs were available.");
            println!(
                "Safe next action: run `ripr first-action --root . --pr-guidance target/ripr/review/comments.json --out target/ripr/reports/first-useful-action.json --out-md target/ripr/reports/first-useful-action.md` after attaching at least one explicit input."
            );
            Ok(())
        }
    }

    fn pr_review_front_panel(&mut self) -> StageResult {
        self.mkdir(REPORTS)?;
        let mut argv = args(&[
            "pr-review",
            "front-panel",
            "--root",
            ".",
            "--out",
            "target/ripr/reports/pr-review-front-panel.json",
            "--out-md",
            "target/ripr/reports/pr-review-front-panel.md",
        ]);
        let has_input = self.push_inputs(
            &mut argv,
            &[
                ("--pr-guidance", COMMENTS_JSON),
                (
                    "--first-action",
                    "target/ripr/reports/first-useful-action.json",
                ),
                ("--assistant-proof", ASSISTANT_PROOF),
                (
                    "--assistant-health",
                    "target/ripr/reports/assistant-loop-health.json",
                ),
                ("--ledger", PR_LEDGER),
                ("--baseline-delta", BASELINE_DELTA),
                ("--zero-status", ZERO_STATUS),
                ("--gate-decision", GATE_DECISION),
                ("--recommendation-calibration", RECOMMENDATION_CALIBRATION),
                ("--mutation-calibration", MUTATION_CALIBRATION),
                ("--coverage-frontier", COVERAGE_FRONTIER),
                ("--receipt", WORKFLOW_AGENT_RECEIPT_ARTIFACT),
            ],
        );
        if has_input {
            self.ripr(&argv)
        } else {
            println!("No RIPR PR review front-panel inputs were available.");
            println!(
                "Safe next action: run `ripr pr-review front-panel --root . --pr-guidance target/ripr/review/comments.json --out target/ripr/reports/pr-review-front-panel.json --out-md target/ripr/reports/pr-review-front-panel.md` after attaching at least one explicit input."
            );
            Ok(())
        }
    }

    fn report_packet_index(&mut self) -> StageResult {
        self.mkdir(REPORTS)?;
        let index_inputs = [
            "target/ripr/reports/start-here.md",
            "target/ripr/reports/pr-review-front-panel.md",
            "target/ripr/reports/first-useful-action.md",
            "target/ripr/review/comments.md",
            COMMENTS_JSON,
            "target/ripr/review/comment-publish-plan.md",
            "target/ripr/reports/test-oracle-assistant-proof.md",
            "target/ripr/reports/assistant-loop-health.md",
            "target/ripr/reports/pr-evidence-ledger.md",
            "target/ripr/reports/waiver-aging.md",
            "target/ripr/reports/suppression-health.md",
            "target/ripr/reports/policy-readiness.md",
            "target/ripr/reports/policy-operations.md",
            "target/ripr/reports/policy-history.md",
            "target/ripr/reports/policy-promotion-visible-only.md",
            "target/ripr/reports/policy-promotion-acknowledgeable.md",
            "target/ripr/reports/policy-promotion-baseline-check.md",
            "target/ripr/reports/policy-promotion-calibrated-gate.md",
            "target/ripr/reports/preview-promotion-typescript-boundary-gap.md",
            "target/ripr/reports/preview-promotion-python-boundary-gap.md",
            "target/ripr/reports/baseline-debt-delta.md",
            "target/ripr/reports/ripr-zero-status.md",
            "target/ripr/reports/gate-decision.md",
            "target/ripr/reports/recommendation-calibration.md",
            "target/ripr/reports/mutation-calibration.md",
            "target/ripr/reports/coverage-grip-frontier.md",
            WORKFLOW_AGENT_RECEIPT_ARTIFACT,
            "target/ripr/reports/pr-summary.md",
            "target/ripr/reports/check-pr.md",
            "target/ripr/reports/ripr.sarif.json",
            "target/ripr/reports/ripr-badge.json",
        ];
        let regenerate = args(&[
            "reports",
            "index",
            "--root",
            ".",
            "--reports-dir",
            REPORTS,
            "--review-dir",
            "target/ripr/review",
            "--receipts-dir",
            "target/ripr/receipts",
            "--workflow-dir",
            "target/ripr/workflow",
            "--agent-dir",
            "target/ripr/agent",
            "--pilot-dir",
            "target/ripr/pilot",
            "--ci-dir",
            "target/ci",
            "--out",
            "target/ripr/reports/index.json",
            "--out-md",
            "target/ripr/reports/index.md",
        ]);
        if index_inputs.iter().any(|path| self.path(path).is_file()) {
            self.ripr(&regenerate)
        } else {
            println!("No RIPR report-packet index inputs were available.");
            println!("Regenerate command: `ripr {}`.", regenerate.join(" "));
            Ok(())
        }
    }

    fn check_advisory_artifacts(&self) {
        let mut missing = [
            "target/ripr/reports/start-here.md",
            "target/ripr/reports/index.json",
        ]
        .into_iter()
        .filter(|artifact| !self.path(artifact).is_file())
        .map(str::to_string)
        .collect::<Vec<_>>();
        if !self.settings.gate_mode.is_empty()
            && !self.path(GATE_DECISION).is_file()
            && self.path(COMMENTS_JSON).is_file()
        {
            missing.push(format!("{GATE_DECISION} (RIPR_GATE_MODE is set)"));
        }
        if !missing.is_empty() {
            println!(
                "::warning::Some RIPR advisory artifacts are missing (upstream step failed softly):"
            );
            for artifact in missing {
                println!("  - {artifact}");
            }
        }
    }

    fn emit_annotations(&mut self) -> StageResult {
        let bytes = crate::bounded_input::read_repository_file_bytes(self.path(COMMENTS_JSON))
            .map_err(|err| format!("cannot read {COMMENTS_JSON}: {err}; run the review-comments step that writes it first, then rerun"))?;
        let document = serde_json::from_slice::<Value>(&bytes).map_err(|err| {
            format!(
                "{COMMENTS_JSON} is not JSON: {err}; rerun the review-comments step that writes it"
            )
        })?;
        let (printed, result) = match render_workflow_annotations(&document) {
            Ok(lines) => (lines, Ok(())),
            Err((lines, err)) => (lines, Err(err)),
        };
        print!("{printed}");
        let _ = std::io::stdout().flush();
        result
    }
}

#[derive(Serialize)]
struct DiffReceipt<'a> {
    tool: &'a str,
    kind: &'a str,
    base_ref: &'a str,
    base_sha: &'a str,
    head_sha: &'a str,
    byte_count: usize,
    sha256: &'a str,
}

/// The gate step's result for the child's exit `code` (#14081). A failing
/// exit is worded from the decision the child just wrote, so the step's
/// `::error` annotation states the verdict. The decision is used only when
/// it belongs to this run: it must be readable, name this run's mode, and
/// state the status that exit code means (3 blocked, 2 config_error per
/// docs/EXIT_CODES.md). Anything else keeps the command line and exit code.
fn gate_stage_result(
    code: Option<i32>,
    argv: &[String],
    gate_mode: &str,
    decision: Option<&[u8]>,
) -> StageResult {
    let shown = format!("`ripr {}`", argv.join(" "));
    let code = match code {
        Some(0) => return Ok(()),
        Some(code) => code,
        None => return Err(format!("{shown} was terminated by a signal")),
    };
    let verdict = decision
        .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        .filter(|decision| decision["mode"].as_str() == Some(gate_mode))
        .and_then(|decision| GateVerdict::from_decision(&decision))
        .filter(|verdict| {
            matches!(
                (code, verdict),
                (3, GateVerdict::Blocked { .. }) | (2, GateVerdict::ConfigError { .. })
            )
        });
    Err(match verdict {
        Some(verdict) => verdict.annotation(),
        // #14841's wording when the decision cannot state the block itself.
        None if code == 3 => {
            format!("{shown} exited 3: the gate blocked; see target/ripr/reports/gate-decision.md")
        }
        None => format!("{shown} exited {code}"),
    })
}

/// A base/head review-comments report that says changed preview-language
/// files were left out and had no Rust production file in scope (#17926).
pub(super) fn preview_only_seam_report(report: &Value) -> bool {
    let warned = crate::output::review_comments::digest::preview_files_unlisted(report);
    let no_rust = report
        .pointer("/analysis_scope/changed_production_files")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    warned && no_rust
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The error for a pull request base that is not in the checkout, naming the
/// cause and the repair instead of Git's raw `Needed a single revision`.
///
/// The usual cause is a shallow `actions/checkout` (its default `fetch-depth`
/// is 1), which fetches the head commit only. `ripr check` already names that
/// repair; the packet is the step a first-time adopter reads when the job
/// turns red, so it names it too. Git's own last line stays at the end for
/// causes this wording does not cover.
fn unresolved_base_message(root: &Path, base_ref: &str, detail: &str) -> String {
    let branch = base_ref.strip_prefix("origin/").unwrap_or(base_ref);
    let repair = if branch.is_empty() {
        // `GITHUB_BASE_REF` is empty (not a pull_request event payload), so
        // the base is `origin/` and no fetch can name a branch.
        "GITHUB_BASE_REF is empty, so there is no base branch to compare against; run this \
         on a pull_request event."
            .to_string()
    } else if crate::analysis::is_shallow_repository(root, None) {
        let refspec = shell_arg(&base_fetch_refspec(branch));
        format!(
            "This is most likely a shallow clone: set `fetch-depth: 0` on actions/checkout (or \
             run `git fetch --unshallow origin {refspec}`), then re-run."
        )
    } else {
        let refspec = shell_arg(&base_fetch_refspec(branch));
        format!(
            "Fetch the base branch (`git fetch origin {refspec}`; actions/checkout with \
             `fetch-depth: 0` fetches every branch), then re-run."
        )
    };
    format!(
        "ripr: the pull request base `{base_ref}` is not in this checkout (the analysis did not \
         run). {repair} Git said: {}",
        detail.lines().last().unwrap_or(detail).trim()
    )
}

/// Raw stdout of a successful git invocation; the diff is bytes, not text.
fn git_bytes(root: &Path, git_args: &[&str]) -> Result<Vec<u8>, String> {
    let output = crate::git::run_git_output_with_deadline(root, git_args, None)?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// `.top_actionable_seams[0].seam_id // empty` of the pilot summary, minus
/// the literal "null"; an unreadable summary names no seam.
pub(super) fn top_seam_id(bytes: &[u8]) -> Option<String> {
    let summary = serde_json::from_slice::<Value>(bytes).ok()?;
    let seam = summary.pointer("/top_actionable_seams/0/seam_id")?;
    let seam = match seam {
        Value::String(text) => text.clone(),
        Value::Null | Value::Bool(false) => return None,
        other => other.to_string(),
    };
    (!seam.is_empty() && seam != "null").then_some(seam)
}

/// `.labels[]? // empty` of the recorded labels, minus empty and "null".
fn recorded_labels(path: &Path) -> Vec<String> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    let Ok(document) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    let labels = match document.get("labels") {
        Some(Value::Array(items)) => items.clone(),
        Some(Value::Object(map)) => map.values().cloned().collect(),
        _ => Vec::new(),
    };
    labels
        .into_iter()
        .filter_map(|label| match label {
            Value::String(text) => Some(text),
            Value::Null | Value::Bool(false) => None,
            other => Some(other.to_string()),
        })
        .filter(|label| !label.is_empty() && label != "null")
        .collect()
}

/// A fresh resume token for one `::stop-commands::` window. The pull request's
/// content is fixed before the run, so a token it cannot predict is one it
/// cannot print; `RandomState` draws its keys from the operating system.
fn workflow_command_pause_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let draw = || {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
    };
    format!("ripr-{:016x}{:016x}", draw(), draw())
}

/// Workflow-command data encoding for an `::error` message.
fn workflow_data(text: &str) -> String {
    text.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// The command lines the packet would run for `settings` over the
/// artifacts present under `root`, with the steps that failed. Only the
/// child `ripr` commands and the diff capture are recorded; file copies and
/// reads run for real.
#[cfg(test)]
pub(super) fn recorded_commands(
    root: &Path,
    settings: CiSettings,
    suppression_policy: Option<suppression_policy::AppliedSuppressionPolicy>,
) -> (Vec<String>, Vec<String>) {
    let mut run = PacketRun {
        root: root.to_path_buf(),
        exe: PathBuf::from("ripr"),
        settings,
        suppression_policy,
        only: Vec::new(),
        seen: Vec::new(),
        top_seam: None,
        failed: Vec::new(),
        gate_blocked: false,
        quiet: false,
        recorded: Some(std::cell::RefCell::new(Vec::new())),
        suppression_settings_written: false,
        packet_materialized: false,
        suppression_policy_applied: false,
    };
    run.all_stages();
    let _ = run.finalize_suppression_settings();
    let commands = run
        .recorded
        .take()
        .map(std::cell::RefCell::into_inner)
        .unwrap_or_default();
    (commands, run.failed)
}

/// Every step the packet declares, in order, with how its failure counts
/// and whether it runs after one.
#[cfg(test)]
pub(super) fn stage_table() -> Vec<(String, When, Role)> {
    let mut run = PacketRun {
        root: std::env::temp_dir().join("ripr-ci-packet-stage-table-absent"),
        exe: PathBuf::from("ripr"),
        settings: CiSettings::default(),
        suppression_policy: None,
        only: vec![String::new()],
        seen: Vec::new(),
        top_seam: None,
        failed: Vec::new(),
        gate_blocked: false,
        quiet: false,
        recorded: Some(std::cell::RefCell::new(Vec::new())),
        suppression_settings_written: false,
        packet_materialized: false,
        suppression_policy_applied: false,
    };
    run.all_stages();
    run.seen
}

/// Every optional input the steps look for, so a recorded packet shows
/// every optional flag.
#[cfg(test)]
pub(super) const EVERY_OPTIONAL_INPUT: &[&str] = &[
    GAP_LEDGER,
    PILOT_BEFORE_SNAPSHOT_ARTIFACT,
    "target/ripr/pilot/agent-seam-packets.json",
    WORKFLOW_AGENT_BRIEF_ARTIFACT,
    COMMENTS_JSON,
    "target/ripr/review/existing-comments.json",
    GATE_DECISION,
    BASELINE_DELTA,
    ZERO_STATUS,
    PR_LEDGER,
    LABELS_JSON,
    "target/ripr/reports/sarif-policy.json",
    WORKFLOW_AGENT_VERIFY_ARTIFACT,
    WORKFLOW_AGENT_RECEIPT_ARTIFACT,
    RECOMMENDATION_CALIBRATION,
    MUTATION_CALIBRATION,
    "target/ripr/reports/coverage-summary.json",
    ".ripr/pr-evidence-ledger.jsonl",
    ".ripr/policy-history.jsonl",
    "target/ripr/reports/waiver-aging.json",
    "target/ripr/reports/suppression-health.json",
    "target/ripr/reports/policy-readiness.json",
    POLICY_OPERATIONS,
    "target/ripr/reports/policy-history.json",
    "target/ripr/reports/preview-promotion-evidence.json",
    WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
    ASSISTANT_PROOF,
    COVERAGE_FRONTIER,
    "target/ripr/reports/assistant-loop-health.json",
    "target/ripr/reports/first-useful-action.json",
    "target/ripr/workflow/evidence-context.json",
];

/// A pull request run with every setting on, as recorded command lines
/// joined by newlines, over a root holding [`EVERY_OPTIONAL_INPUT`] and a
/// pilot summary naming `seam-1`.
#[cfg(test)]
pub(super) fn recorded_full_packet() -> Result<(String, Vec<String>), String> {
    recorded_packet_with(full_packet_settings(), None)
}

/// The settings [`recorded_full_packet`] records under.
#[cfg(test)]
fn full_packet_settings() -> CiSettings {
    CiSettings {
        gate_mode: "acknowledgeable".to_string(),
        gate_baseline: ".ripr/gate-baseline.json".to_string(),
        comment_mode: "inline".to_string(),
        upload_sarif: "true".to_string(),
        pilot_timeout_ms: None,
        event_name: "pull_request".to_string(),
        base_ref: "main".to_string(),
        default_branch: "main".to_string(),
        pr_number: "7".to_string(),
        event_number: "7".to_string(),
        head_repo: "owner/repo".to_string(),
        repository: "owner/repo".to_string(),
        actor: "octocat".to_string(),
        pr_author: "octocat".to_string(),
        labels: Ok(vec![Value::from("ripr-waive")]),
    }
}

/// [`recorded_full_packet`]'s inputs, recorded under `settings`.
#[cfg(test)]
fn recorded_packet_with(
    settings: CiSettings,
    suppression_policy: Option<suppression_policy::AppliedSuppressionPolicy>,
) -> Result<(String, Vec<String>), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-recorded-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos()
    ));
    for input in EVERY_OPTIONAL_INPUT {
        let path = root.join(input);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(&path, "{\"comments\":[]}").map_err(|err| err.to_string())?;
    }
    fs::write(
        root.join("target/ripr/pilot/pilot-summary.json"),
        r#"{"top_actionable_seams":[{"seam_id":"seam-1"}]}"#,
    )
    .map_err(|err| err.to_string())?;
    let (commands, failed) = recorded_commands(&root, settings, suppression_policy);
    let _ = fs::remove_dir_all(&root);
    Ok((commands.join("\n"), failed))
}

#[cfg(test)]
pub(super) fn recorded_packet_with_policy(
    settings: CiSettings,
    suppression_policy: Option<suppression_policy::AppliedSuppressionPolicy>,
) -> Result<(String, Vec<String>), String> {
    recorded_packet_with(settings, suppression_policy)
}

#[cfg(test)]
#[path = "ci_packet_tests.rs"]
mod tests;
