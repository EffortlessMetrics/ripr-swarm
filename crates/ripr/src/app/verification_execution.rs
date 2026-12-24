//! Bounded execution of one producer-owned verification route.
//!
//! This module is an explicit process boundary. It accepts a canonical
//! producer-shaped agent packet and executes the single direct `ripr agent
//! verify` route it declares. It never invokes a shell, never executes display
//! text, and never issues a repair receipt.
//!
//! # How route authority is established
//!
//! Authority is layered, because packet self-consistency alone is not
//! provenance — every field of a packet is caller-supplied, so a caller who
//! rewrites all copies of the route coherently would otherwise be accepted.
//!
//! 1. **Consistency** ([`validate_packet_route`]) — the typed
//!    `command_specs.verify` array must be exactly reproducible from the
//!    packet's own `verification_commands`, and the headline `verify_command`
//!    must resolve to the same route. This buys one property: the command a
//!    reviewer reads is the command that runs. On its own it proves nothing
//!    about origin.
//! 2. **Provenance** ([`bind_producer_route`]) — the route's `--before` and
//!    `--after` inputs must each pass the landed repo-exposure provenance
//!    contract: canonical shape, `ripr` producer identity, a repository root
//!    equal to the selected root, a full-SHA HEAD, and a recomputed content
//!    commitment. RIPR then **recomputes** the canonical verify route over
//!    those validated artifacts and requires the packet's route to equal it.
//!
//! The packet therefore chooses *which validated producer artifacts to
//! compare*; it never authors the command. A coherently rewritten packet
//! pointing at anything that is not a provenance-valid producer artifact is
//! refused.
//!
//! The child is spawned through the shared [`OwnedProcess`] owner (#3803). On
//! Windows a Job Object owns the whole tree, so timeout, cancellation, output
//! overflow and normal exit all end any descendant before the output readers
//! are joined. Other platforms keep the direct-child kill: no process-group
//! substrate is available under the workspace `unsafe_code` and dependency
//! policy. There the authority boundary compensates structurally — the only
//! executable route is one leaf `ripr agent verify` invocation, and
//! termination is asserted against that owned child.

use crate::agent::artifact::current_git_head;
use crate::agent::command_specs::{agent_command_spec_from_display, agent_verify_command_spec};
use crate::domain::{
    CancellationPolicy, CommandAuthorityBoundary, CommandExecutionMode, CommandRole, CommandSpec,
    EnvironmentPolicy, ExpectedResultParser, NetworkPolicy, StdinPolicy, VerificationCurrentnessV1,
    VerificationExecutionResultV1, VerificationProcessDispositionV1,
};
use crate::process_owner::OwnedProcess;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PACKET_SCHEMA_VERSION: &str = crate::app::AGENT_SEAM_PACKET_SCHEMA_VERSION;
const MAX_OUTPUT_BYTES: u64 = 1_048_576;
const MAX_CANCEL_AFTER_MS: u64 = 3_600_000;
const RESPONSE_SCHEMA_VERSION: &str = "1";

const CLAIM_BOUNDARY: &str = "Process observation only; this does not prove mutation adequacy, correctness, coverage, requirement satisfaction, or merge approval.";
const STATIC_EVIDENCE_BOUNDARY: &str =
    "Static before/after movement remains separate from verification process disposition.";
#[cfg(windows)]
const DESCENDANT_CONTAINMENT: &str = "job_object: the owned child runs inside a Windows Job Object assigned before execution; timeout, cancellation, output overflow and exit terminate every process in it.";
#[cfg(not(windows))]
const DESCENDANT_CONTAINMENT: &str = "owned_child_only: no process-group substrate is available under the workspace unsafe_code and dependency policy; the authority boundary admits only one leaf verify route.";

/// Variable names allowed to cross into the child, values taken from the parent.
///
/// `EnvironmentPolicy::Clean` means "no ambient application or credential
/// variables", not "an empty environment block". The verify route invokes `git`,
/// so clearing `PATH` outright makes a passing observation unreachable on every
/// real repository — the child fails with `program not found` and every run
/// reports a false negative. Only this platform floor crosses the boundary, and
/// it is disclosed in the preflight so the posture is auditable rather than
/// implied.
const ENVIRONMENT_FLOOR: &[&str] = &[
    "PATH",
    // Windows platform essentials. Without SystemRoot/windir, process and
    // socket initialization fails outright on Windows.
    "SystemRoot",
    "SystemDrive",
    "windir",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
    // The Windows counterpart of HOME. Git for Windows finds its global
    // configuration through HOME, then HOMEDRIVE+HOMEPATH, then USERPROFILE;
    // HOME is normally unset there, so without these the child's git ran
    // without the user's global config (safe.directory, core.autocrlf) while
    // the same route on Unix read it.
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    // Unix platform essentials. HOME is required for git to resolve its own
    // configuration; it is ambient but not a credential.
    "HOME",
    "TMPDIR",
    "LANG",
    "LC_ALL",
];

/// Build the child environment: an empty block plus the disclosed floor.
///
/// Anything not named in [`ENVIRONMENT_FLOOR`] — tokens, cloud credentials, CI
/// secrets — is dropped, so ambient secrets cannot reach the child or its
/// captured output.
fn child_environment() -> Vec<(String, String)> {
    ENVIRONMENT_FLOOR
        .iter()
        .filter_map(|name| {
            std::env::var(name)
                .ok()
                .map(|value| ((*name).to_string(), value))
        })
        .collect()
}

/// Public dispositions for this command surface. Every terminal outcome is
/// reported on stdout as one of these tokens.
const DISPOSITION_PASS: &str = "verification_executed_pass";
const DISPOSITION_FAIL: &str = "verification_executed_fail";
const DISPOSITION_NOT_FOUND: &str = "verification_command_not_found";
const DISPOSITION_REJECTED: &str = "verification_rejected_policy";
const DISPOSITION_WRONG_ROOT: &str = "verification_wrong_root";
const DISPOSITION_TIMED_OUT: &str = "verification_timed_out";
const DISPOSITION_CANCELLED: &str = "verification_cancelled";
const DISPOSITION_OUTPUT_LIMITED: &str = "verification_output_limited";
const DISPOSITION_REPOSITORY_CHANGED: &str = "verification_repository_changed";
const DISPOSITION_WRITE_FAILED: &str = "verification_result_write_failed";

/// A pre-execution refusal carrying the public disposition it maps to.
#[derive(Clone, Debug)]
struct Refusal {
    disposition: &'static str,
    reason: String,
    /// True for a deliberate policy refusal (exit code 3): a typed refusal
    /// RIPR declined to commit. False for an operational failure reading or
    /// resolving execution state (exit code 2).
    typed: bool,
}

impl Refusal {
    fn new(disposition: &'static str, reason: impl Into<String>) -> Self {
        Self {
            disposition,
            reason: reason.into(),
            typed: true,
        }
    }

    fn operational(disposition: &'static str, reason: impl Into<String>) -> Self {
        Self {
            disposition,
            reason: reason.into(),
            typed: false,
        }
    }
}

/// Lets tests and callers that only need the human reason use `?` directly.
impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        format!("{}: {}", refusal.disposition, refusal.reason)
    }
}

fn rejected(reason: impl Into<String>) -> Refusal {
    Refusal::new(DISPOSITION_REJECTED, reason)
}

fn operationally_rejected(reason: impl Into<String>) -> Refusal {
    Refusal::operational(DISPOSITION_REJECTED, reason)
}

fn wrong_root(reason: impl Into<String>) -> Refusal {
    Refusal::new(DISPOSITION_WRONG_ROOT, reason)
}

#[derive(Clone, Debug, Serialize)]
struct InputIdentity {
    flag: &'static str,
    path: String,
    sha256: String,
    /// Provenance fields copied from the validated repo-exposure artifact.
    artifact_input_identity: String,
    artifact_snapshot_identity: String,
    artifact_repository_head: String,
    artifact_currentness: &'static str,
}

#[derive(Clone, Debug)]
struct ValidatedPacket {
    command_spec: CommandSpec,
    source_artifact: String,
    inputs: Vec<InputIdentity>,
}

/// A packet route that passed the consistency and route-class checks but has
/// not yet been bound to provenance-validated producer artifacts.
#[derive(Clone, Debug)]
struct CandidateRoute {
    command_spec: CommandSpec,
    source_artifact: String,
    declared_before: String,
    declared_after: String,
    before_path: PathBuf,
    after_path: PathBuf,
}

#[derive(Clone, Debug, Serialize)]
struct Preflight<'a> {
    program: &'a str,
    args: &'a [String],
    cwd: String,
    timeout_ms: u64,
    network_policy: String,
    environment_policy: String,
    stdin_policy: String,
    expected_writes: &'a [String],
    expected_exit_codes: &'a [i32],
    cost_class: String,
    side_effect_class: &'static str,
    /// Names — never values — of the variables allowed into the child.
    environment_floor: Vec<&'static str>,
    descendant_containment: &'static str,
}

#[derive(Debug)]
struct OutputCapture {
    bytes: Vec<u8>,
    truncated: bool,
}

#[derive(Debug)]
struct ProcessObservation {
    disposition: VerificationProcessDispositionV1,
    exit_status: Option<i32>,
    observed_exit_status: Option<i32>,
    exit_signal: Option<i32>,
    duration_ms: u64,
    stdout: OutputCapture,
    stderr: OutputCapture,
    cancellation_requested: bool,
}

#[derive(Serialize)]
struct ExecutionResponse<'a> {
    schema_version: &'static str,
    disposition: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
    executed: bool,
    result_committed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_artifact: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inputs: Option<&'a [InputIdentity]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preflight: Option<Preflight<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    command_spec: Option<&'a CommandSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<&'a VerificationExecutionResultV1>,
    /// Present when the terminal disposition forced `exit_status` to be dropped
    /// from the committed result to satisfy the transported-result invariant.
    #[serde(skip_serializing_if = "Option::is_none")]
    observed_exit_status: Option<i32>,
    descendant_containment: &'static str,
    static_evidence_boundary: &'static str,
    claim_boundary: &'static str,
}

/// The rendered public outcome of one execution attempt.
pub(crate) struct ExecutionOutcome {
    pub(crate) rendered: String,
    pub(crate) disposition: &'static str,
    /// True when RIPR could not produce and commit a bounded observation.
    pub(crate) failed: bool,
    /// True when the terminal state is a typed refusal (the bounded
    /// observation RIPR declined to commit), as opposed to an operational
    /// failure such as `verification_result_write_failed`. The CLI maps typed
    /// refusals to the decision exit code 3.
    pub(crate) refused: bool,
}

/// Execute one validated producer-owned verification packet.
///
/// Every terminal state — including pre-execution refusals — is rendered as a
/// typed JSON response so the public disposition is observable on stdout.
pub(crate) fn execute_verify_packet(
    root: &Path,
    packet_path: &Path,
    result_path: &Path,
    authorized: bool,
    cancel_after_ms: Option<u64>,
) -> ExecutionOutcome {
    match run(root, packet_path, result_path, authorized, cancel_after_ms) {
        Ok(outcome) => outcome,
        Err(refusal) => refusal_outcome(&refusal),
    }
}

/// Keep the adapter's root-admission diagnostic in the existing response shape.
/// Admission failed before packet execution, so no observation was committed.
pub(crate) fn render_unusable_root(reason: &str) -> String {
    refusal_outcome(&Refusal::operational(DISPOSITION_WRONG_ROOT, reason)).rendered
}

fn refusal_outcome(refusal: &Refusal) -> ExecutionOutcome {
    let response = ExecutionResponse {
        schema_version: RESPONSE_SCHEMA_VERSION,
        disposition: refusal.disposition,
        reason: Some(refusal.reason.as_str()),
        executed: false,
        result_committed: false,
        source_artifact: None,
        inputs: None,
        preflight: None,
        command_spec: None,
        result: None,
        observed_exit_status: None,
        descendant_containment: DESCENDANT_CONTAINMENT,
        static_evidence_boundary: STATIC_EVIDENCE_BOUNDARY,
        claim_boundary: CLAIM_BOUNDARY,
    };
    ExecutionOutcome {
        rendered: render(&response),
        disposition: refusal.disposition,
        failed: true,
        refused: refusal.typed,
    }
}

/// Render a response, falling back to a minimal hand-built object so this
/// surface never loses its public disposition to a serializer error.
fn render(response: &ExecutionResponse<'_>) -> String {
    match serde_json::to_string_pretty(response) {
        Ok(text) => text + "\n",
        Err(_) => format!(
            "{{\n  \"schema_version\": \"{}\",\n  \"disposition\": \"{}\"\n}}\n",
            RESPONSE_SCHEMA_VERSION, response.disposition
        ),
    }
}

fn run(
    root: &Path,
    packet_path: &Path,
    result_path: &Path,
    authorized: bool,
    cancel_after_ms: Option<u64>,
) -> Result<ExecutionOutcome, Refusal> {
    if !authorized {
        return Err(rejected("execution requires explicit --authorize"));
    }
    let root = canonical_directory(root, "verification execution root")?;
    let packet_path = confined_existing_file(&root, packet_path, "--packet")?;
    let result_path = confined_output_path(&root, result_path, "--result-json")?;
    let validated = validate_packet(&root, &packet_path)?;
    if let Some(delay) = cancel_after_ms
        && (delay == 0 || delay > MAX_CANCEL_AFTER_MS || delay >= validated.command_spec.timeout_ms)
    {
        return Err(rejected(format!(
            "--cancel-after-ms must be between 1 and {MAX_CANCEL_AFTER_MS} and less than the command timeout"
        )));
    }

    let spec = &validated.command_spec;
    let root_identity = display_path(&root);
    let head_before = current_git_head(&root).map_err(|error| {
        operationally_rejected(format!("read HEAD before execution failed: {error}"))
    })?;
    let dirty_before = git_worktree_dirty(&root)?;

    // Disclosure is derived from the validated spec, never asserted as fixed
    // text, so it cannot drift away from what is actually executed.
    let preflight = Preflight {
        program: spec.program.as_str(),
        args: spec.args.as_slice(),
        cwd: root_identity.clone(),
        timeout_ms: spec.timeout_ms,
        network_policy: format!("{:?}", spec.network_policy),
        environment_policy: format!("{:?}", spec.environment_policy),
        stdin_policy: format!("{:?}", spec.stdin),
        expected_writes: spec.expected_writes.as_slice(),
        expected_exit_codes: spec.expected_exit_codes.as_slice(),
        cost_class: format!("{:?}", spec.cost_class),
        side_effect_class: "read_only_observation",
        environment_floor: ENVIRONMENT_FLOOR
            .iter()
            .filter(|name| std::env::var(name).is_ok())
            .copied()
            .collect(),
        descendant_containment: DESCENDANT_CONTAINMENT,
    };
    if let Ok(disclosure) = serde_json::to_string(&preflight) {
        eprintln!("verification preflight: {disclosure}");
    }

    let executable = std::env::current_exe().map_err(|error| {
        operationally_rejected(format!("resolve ripr executable failed: {error}"))
    })?;
    let observation = run_process(&executable, spec, &root, cancel_after_ms)?;
    let head_after = current_git_head(&root).map_err(|error| {
        operationally_rejected(format!("read HEAD after execution failed: {error}"))
    })?;
    let dirty_after = git_worktree_dirty(&root)?;
    let currentness = if head_before != head_after {
        VerificationCurrentnessV1::HistoricalNoncurrent
    } else if dirty_before || dirty_after {
        VerificationCurrentnessV1::DirtyWorktree
    } else {
        VerificationCurrentnessV1::Current
    };
    let result = VerificationExecutionResultV1 {
        schema_version: VerificationExecutionResultV1::SCHEMA_VERSION.to_string(),
        root_identity,
        head_before: head_before.clone(),
        head_after: head_after.clone(),
        command_spec_sha256: crate::domain::command_spec_sha256(spec).map_err(|error| {
            operationally_rejected(format!("command spec digest failed: {error}"))
        })?,
        process_disposition: observation.disposition,
        exit_status: observation.exit_status,
        stdout_sha256: digest(&observation.stdout.bytes),
        stderr_sha256: digest(&observation.stderr.bytes),
        currentness,
        duration_ms: observation.duration_ms,
        exit_signal: observation.exit_signal,
        stdout_bytes: observation.stdout.bytes.len() as u64,
        stderr_bytes: observation.stderr.bytes.len() as u64,
        stdout_truncated: observation.stdout.truncated,
        stderr_truncated: observation.stderr.truncated,
        cancellation_requested: observation.cancellation_requested,
    };
    result
        .validate_against(spec, &result.root_identity, &head_before, &head_after)
        .map_err(|error| rejected(format!("result failed transported validation: {error}")))?;

    let disposition = response_disposition(&result, spec);
    // `exit_status` is dropped from the committed result whenever a limit or
    // termination state wins, because the transported contract forbids pairing
    // one with the other. The raw code stays visible here instead of vanishing.
    let observed_exit_status = if result.exit_status.is_none() {
        observation.observed_exit_status
    } else {
        None
    };
    let mut response = ExecutionResponse {
        schema_version: RESPONSE_SCHEMA_VERSION,
        disposition,
        reason: None,
        executed: true,
        result_committed: false,
        source_artifact: Some(validated.source_artifact.as_str()),
        inputs: Some(validated.inputs.as_slice()),
        preflight: Some(preflight),
        command_spec: Some(spec),
        result: Some(&result),
        observed_exit_status,
        descendant_containment: DESCENDANT_CONTAINMENT,
        static_evidence_boundary: STATIC_EVIDENCE_BOUNDARY,
        claim_boundary: CLAIM_BOUNDARY,
    };

    // Commit first, then report what was committed. Set `result_committed`
    // before serializing so the artifact on disk and the stdout render agree
    // (#2396 review: serializing with `false` then flipping to `true` for
    // stdout contradicts the committed file).
    response.result_committed = true;
    let committed = atomic_write(&result_path, render(&response).as_bytes());
    match committed {
        Ok(()) => Ok(ExecutionOutcome {
            rendered: render(&response),
            disposition,
            failed: false,
            refused: false,
        }),
        Err(reason) => {
            response.result_committed = false;
            response.disposition = DISPOSITION_WRITE_FAILED;
            response.reason = Some(reason.as_str());
            Ok(ExecutionOutcome {
                rendered: render(&response),
                disposition: DISPOSITION_WRITE_FAILED,
                failed: true,
                refused: false,
            })
        }
    }
}

/// Validate one canonical producer-shaped envelope and re-derive its typed
/// verify spec from the packet's own display commands.
///
/// The typed `command_specs.verify` array must equal exactly what
/// `agent_command_spec_from_display` yields for the packet's
/// `verification_commands`, so a caller cannot display one route and execute
/// another. This is a consistency check, not a provenance check — see the
/// module documentation for what it does not establish.
fn validate_packet(root: &Path, packet_path: &Path) -> Result<ValidatedPacket, Refusal> {
    let candidate = validate_packet_route(root, packet_path)?;
    bind_producer_route(root, candidate)
}

/// Consistency and route-class layer.
///
/// Checks the envelope shape, that the typed specs are reproducible from the
/// packet's own display commands, that exactly one route is executable, and that
/// the inputs resolve under the root. Passing this does **not** make a route
/// producer-owned — see [`bind_producer_route`].
fn validate_packet_route(root: &Path, packet_path: &Path) -> Result<CandidateRoute, Refusal> {
    let text = fs::read_to_string(packet_path).map_err(|error| {
        let error = crate::bounded_input::read_failure_detail(&error);
        rejected(format!("read packet failed: {error}"))
    })?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| rejected(format!("parse packet failed: {error}")))?;
    if value.get("schema_version").and_then(Value::as_str) != Some(PACKET_SCHEMA_VERSION) {
        return Err(rejected(format!(
            "packet schema_version must be {PACKET_SCHEMA_VERSION}"
        )));
    }
    let packets = value
        .get("packets")
        .and_then(Value::as_array)
        .ok_or_else(|| rejected("packet envelope must contain a packets array"))?;
    if packets.len() != 1 {
        return Err(rejected(format!(
            "exactly one packet is required for execution; found {}",
            packets.len()
        )));
    }
    let packet = packets
        .first()
        .and_then(Value::as_object)
        .ok_or_else(|| rejected("packet entry must be an object"))?;

    let displays = packet
        .get("verification_commands")
        .and_then(Value::as_array)
        .ok_or_else(|| rejected("packet verification_commands is required"))?
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| rejected("verification_commands entries must be strings"))
        })
        .collect::<Result<Vec<_>, _>>()?;

    // Reproduce the producer projection. This is the same derivation the
    // producer performs, so any divergence is caller authorship.
    let reproduced = displays
        .iter()
        .filter_map(|display| agent_command_spec_from_display(display, root))
        .collect::<Vec<_>>();

    let typed_value = packet
        .get("command_specs")
        .and_then(|specs| specs.get("verify"))
        .ok_or_else(|| rejected("producer command_specs.verify is required"))?;
    let typed_array = typed_value
        .as_array()
        .ok_or_else(|| rejected("command_specs.verify must be an array of typed specs"))?;
    let typed: Vec<CommandSpec> = typed_array
        .iter()
        .map(|entry| {
            serde_json::from_value(entry.clone())
                .map_err(|error| rejected(format!("parse typed verify spec failed: {error}")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if typed != reproduced {
        return Err(rejected(
            "typed command_specs.verify is not reproducible from the packet verification_commands; the displayed route and the typed route must agree",
        ));
    }

    // Exactly one executable route. Zero means nothing in this packet is
    // executable; more than one is ambiguous and is refused rather than guessed.
    let mut executable = typed
        .iter()
        .filter(|spec| is_executable_verify_route(spec).is_ok())
        .cloned()
        .collect::<Vec<_>>();
    if executable.len() != 1 {
        let detail = typed
            .iter()
            .map(|spec| match is_executable_verify_route(spec) {
                Ok(()) => "executable".to_string(),
                Err(reason) => reason,
            })
            .collect::<Vec<_>>()
            .join("; ");
        return Err(rejected(format!(
            "exactly one executable verify route is required; found {} of {} typed specs [{}]",
            executable.len(),
            typed.len(),
            detail
        )));
    }
    let command_spec = executable.remove(0);

    // The packet's headline display route must be the same route we execute, so
    // the command a reviewer reads is the command that ran.
    let headline = packet
        .get("verify_command")
        .and_then(Value::as_str)
        .ok_or_else(|| rejected("packet verify_command is required"))?;
    let headline_spec = agent_command_spec_from_display(headline, root)
        .ok_or_else(|| rejected("packet verify_command is not a canonical route"))?;
    if headline_spec != command_spec {
        return Err(rejected(
            "packet verify_command does not match the single executable typed verify route",
        ));
    }

    command_spec
        .validate()
        .map_err(|error| rejected(format!("invalid command spec: {error}")))?;
    is_executable_verify_route(&command_spec).map_err(rejected)?;

    if route_arg_path(&command_spec.args, "--root")?.as_path() != Path::new(".") {
        return Err(wrong_root(
            "command must select the invocation root with --root .",
        ));
    }
    let before = route_arg_path(&command_spec.args, "--before")?;
    let after = route_arg_path(&command_spec.args, "--after")?;
    let before_path = confined_existing_file(root, &before, "verify --before")?;
    let after_path = confined_existing_file(root, &after, "verify --after")?;

    Ok(CandidateRoute {
        command_spec,
        source_artifact: display_path(packet_path),
        declared_before: path_arg_text(&before),
        declared_after: path_arg_text(&after),
        before_path,
        after_path,
    })
}

/// Bind a candidate route to provenance-validated producer artifacts.
///
/// This is what makes the executed route producer-owned rather than merely
/// self-consistent. Both `--before` and `--after` must pass the landed
/// repo-exposure provenance contract — canonical shape, `ripr` producer
/// identity, a repository root equal to the selected root, a full-SHA HEAD, and
/// a recomputed content commitment. RIPR then **recomputes** the canonical
/// verify route over those validated artifacts and requires the packet's route
/// to equal it. The packet therefore selects which validated artifacts to
/// compare; it does not get to author the command.
fn bind_producer_route(root: &Path, candidate: CandidateRoute) -> Result<ValidatedPacket, Refusal> {
    let before = validated_artifact(root, &candidate.before_path, "before")?;
    let after = validated_artifact(root, &candidate.after_path, "after")?;
    if before.artifact.base_revision != after.artifact.base_revision {
        return Err(rejected(format!(
            "verify inputs are incomparable: base revisions differ ({:?} vs {:?})",
            before.artifact.base_revision, after.artifact.base_revision
        )));
    }

    // The authority step: the route is constructed here, not accepted.
    // The recomputed display binds the selected root (#3999); the packet's
    // display may be the portable `--root .` shape or a root-bound one, so
    // the comparison is route identity, which excludes the display.
    let recomputed = agent_verify_command_spec(
        &root.to_string_lossy(),
        &candidate.declared_before,
        &candidate.declared_after,
        None,
    );
    if !candidate.command_spec.same_route(&recomputed) {
        return Err(rejected(
            "packet route does not equal the canonical verify route recomputed from the validated producer artifacts",
        ));
    }

    Ok(ValidatedPacket {
        command_spec: recomputed,
        source_artifact: candidate.source_artifact,
        inputs: vec![
            input_identity("--before", &candidate.declared_before, before),
            input_identity("--after", &candidate.declared_after, after),
        ],
    })
}

struct ArtifactBinding {
    artifact: crate::agent::artifact::ValidatedArtifact,
    sha256: String,
}

fn validated_artifact(
    root: &Path,
    path: &Path,
    label: &'static str,
) -> Result<ArtifactBinding, Refusal> {
    let bytes = fs::read(path).map_err(|error| {
        let error = crate::bounded_input::read_failure_detail(&error);
        wrong_root(format!("read {label} input failed: {error}"))
    })?;
    let raw = String::from_utf8(bytes.clone())
        .map_err(|error| rejected(format!("{label} input is not valid UTF-8: {error}")))?;
    let artifact = crate::agent::artifact::validate_repo_exposure_artifact(root, &raw, label)
        .map_err(|error| {
            rejected(format!(
                "{label} input failed provenance validation: {error}"
            ))
        })?;
    Ok(ArtifactBinding {
        artifact,
        sha256: digest(&bytes),
    })
}

fn input_identity(flag: &'static str, declared: &str, binding: ArtifactBinding) -> InputIdentity {
    InputIdentity {
        flag,
        path: declared.to_string(),
        sha256: binding.sha256,
        artifact_input_identity: binding.artifact.input_identity,
        artifact_snapshot_identity: binding.artifact.snapshot_identity,
        artifact_repository_head: binding.artifact.repository_head,
        artifact_currentness: match binding.artifact.currentness {
            crate::agent::artifact::ArtifactCurrentness::Current => "current",
            crate::agent::artifact::ArtifactCurrentness::DirtyWorktree => "dirty_worktree",
            crate::agent::artifact::ArtifactCurrentness::Historical => "historical",
        },
    }
}

/// Render a declared route path exactly as the producer wrote it, so the
/// recomputed route can be compared byte-for-byte.
fn path_arg_text(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The executable subset of verify routes: one direct, clean-environment,
/// no-network, no-write `ripr agent verify ... --json` invocation.
fn is_executable_verify_route(spec: &CommandSpec) -> Result<(), String> {
    if spec.role != CommandRole::Verify {
        return Err("role is not verify; regenerate the packet with `ripr agent repair`".into());
    }
    if spec.authority_boundary != CommandAuthorityBoundary::VerificationRouteOnly {
        return Err("authority boundary is not verification-route-only; regenerate the packet with `ripr agent repair`".into());
    }
    if spec.execution_mode != CommandExecutionMode::Direct {
        return Err(
            "execution mode is not direct; regenerate the packet with `ripr agent repair`".into(),
        );
    }
    if spec.program != "ripr" {
        return Err("program is not ripr; regenerate the packet with `ripr agent repair`".into());
    }
    if spec.cwd != "." {
        return Err(
            "cwd is not the invocation root; regenerate the packet with `ripr agent repair`".into(),
        );
    }
    if spec.environment_policy != EnvironmentPolicy::Clean
        || !spec.env_set.is_empty()
        || !spec.env_passthrough.is_empty()
    {
        return Err(
            "environment policy is not clean; regenerate the packet with `ripr agent repair`"
                .into(),
        );
    }
    if spec.stdin != StdinPolicy::Null {
        return Err(
            "stdin policy is not null; regenerate the packet with `ripr agent repair`".into(),
        );
    }
    if spec.network_policy != NetworkPolicy::Forbidden {
        return Err(
            "network policy is not forbidden; regenerate the packet with `ripr agent repair`"
                .into(),
        );
    }
    if spec.cancellation != CancellationPolicy::Allowed {
        return Err(
            "cancellation is not allowed; regenerate the packet with `ripr agent repair`".into(),
        );
    }
    if spec.expected_result_parser != ExpectedResultParser::DeclaredJson {
        return Err("expected result parser is not declared JSON; regenerate the packet with `ripr agent repair`".into());
    }
    if !spec.expected_writes.is_empty() {
        return Err("route declares writes; regenerate the packet with `ripr agent repair`".into());
    }
    if !spec.expected_exit_codes.contains(&0) {
        return Err(
            "route does not accept exit code 0; regenerate the packet with `ripr agent repair`"
                .into(),
        );
    }
    if spec.timeout_ms == 0 {
        return Err("route has no timeout; regenerate the packet with `ripr agent repair`".into());
    }
    if spec.args.first().map(String::as_str) != Some("agent")
        || spec.args.get(1).map(String::as_str) != Some("verify")
        || spec.args.last().map(String::as_str) != Some("--json")
    {
        return Err("args are not the canonical agent verify route; regenerate the packet with `ripr agent repair`".into());
    }
    Ok(())
}

fn route_arg_path(args: &[String], flag: &str) -> Result<PathBuf, Refusal> {
    let index = args
        .iter()
        .position(|arg| arg == flag)
        .ok_or_else(|| rejected(format!("command is missing {flag}")))?;
    if args.iter().filter(|arg| arg.as_str() == flag).count() != 1 {
        return Err(rejected(format!("command repeats {flag}")));
    }
    let value = args
        .get(index + 1)
        .ok_or_else(|| rejected(format!("command is missing a value for {flag}")))?;
    if value.is_empty() || value.contains('\0') {
        return Err(rejected(format!("invalid value for {flag}")));
    }
    Ok(PathBuf::from(value))
}

fn run_process(
    executable: &Path,
    spec: &CommandSpec,
    root: &Path,
    cancel_after_ms: Option<u64>,
) -> Result<ProcessObservation, Refusal> {
    let started = Instant::now();
    let mut command = Command::new(executable);
    command
        .args(&spec.args)
        .current_dir(root)
        .env_clear()
        .envs(child_environment())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match OwnedProcess::spawn(command) {
        Ok(child) => child,
        Err(error) => {
            return Ok(ProcessObservation {
                disposition: VerificationProcessDispositionV1::FailedToStart,
                exit_status: None,
                observed_exit_status: None,
                exit_signal: None,
                duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                stdout: OutputCapture {
                    bytes: Vec::new(),
                    truncated: false,
                },
                stderr: OutputCapture {
                    bytes: format!("spawn failed: {error} (kind {:?})", error.kind()).into_bytes(),
                    truncated: false,
                },
                cancellation_requested: false,
            });
        }
    };
    let stdout = child
        .stdout_pipe()
        .take()
        .ok_or_else(|| rejected("stdout pipe unavailable"))?;
    let stderr = child
        .stderr_pipe()
        .take()
        .ok_or_else(|| rejected("stderr pipe unavailable"))?;
    let (stdout_rx, stdout_thread) = spawn_capture(stdout);
    let (stderr_rx, stderr_thread) = spawn_capture(stderr);
    let deadline = started + Duration::from_millis(spec.timeout_ms);
    let cancel_deadline = cancel_after_ms.map(|value| started + Duration::from_millis(value));

    // Exactly one loop exit wins. Order is deliberate: an exit already observed
    // is terminal; otherwise cancellation precedes the timeout, and an output
    // overflow is checked last so a process that finished under the cap is not
    // reclassified.
    let mut exited: Option<(Option<i32>, Option<i32>)> = None;
    let terminal;
    let mut cancellation_requested = false;
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| rejected(format!("wait failed: {error}")))?
        {
            exited = Some((status.code(), exit_signal(&status)));
            terminal = VerificationProcessDispositionV1::Completed;
            break;
        }
        if let Some(cancel_deadline) = cancel_deadline
            && Instant::now() >= cancel_deadline
        {
            kill_child(&mut child)?;
            terminal = VerificationProcessDispositionV1::Cancelled;
            cancellation_requested = true;
            break;
        }
        if Instant::now() >= deadline {
            kill_child(&mut child)?;
            terminal = VerificationProcessDispositionV1::TimedOut;
            break;
        }
        if stdout_rx.try_recv().is_ok() || stderr_rx.try_recv().is_ok() {
            kill_child(&mut child)?;
            terminal = VerificationProcessDispositionV1::OutputLimitExceeded;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    // Every terminal path ends the owned tree and reaps the primary before
    // the reader joins: on Windows the Job Object takes down a descendant
    // that still holds an output pipe, so the joins reach EOF instead of
    // waiting on it. A failed termination refuses rather than joining behind
    // a process that may never close the pipe.
    kill_child(&mut child)?;
    drop(child);
    let stdout = stdout_thread
        .join()
        .map_err(|_panic| rejected("stdout reader panicked"))?
        .map_err(rejected)?;
    let stderr = stderr_thread
        .join()
        .map_err(|_panic| rejected("stderr reader panicked"))?
        .map_err(rejected)?;

    // Truncation discovered only after the reader drained supersedes a clean
    // exit: the observation is incomplete, so it must not read as a pass.
    let truncated = stdout.truncated || stderr.truncated;
    let disposition = if terminal == VerificationProcessDispositionV1::Completed && truncated {
        VerificationProcessDispositionV1::OutputLimitExceeded
    } else {
        terminal
    };
    let observed_exit_status = exited.and_then(|(code, _)| code);
    let exit_signal = exited.and_then(|(_, signal)| signal);
    // The transported contract forbids an exit status on any non-completed
    // disposition, so it is dropped here and surfaced separately.
    let exit_status = if disposition == VerificationProcessDispositionV1::Completed {
        observed_exit_status
    } else {
        None
    };
    let exit_signal = if disposition == VerificationProcessDispositionV1::Completed {
        exit_signal
    } else {
        None
    };
    Ok(ProcessObservation {
        disposition,
        exit_status,
        observed_exit_status,
        exit_signal,
        duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        stdout,
        stderr,
        cancellation_requested,
    })
}

fn spawn_capture<R: Read + Send + 'static>(
    mut reader: R,
) -> (
    Receiver<bool>,
    thread::JoinHandle<Result<OutputCapture, String>>,
) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut buffer = [0_u8; 8192];
        let mut truncated = false;
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|error| format!("read process output failed: {error}; rerun `ripr agent verify-execute`, and report a repeat as a ripr bug with this message"))?;
            if read == 0 {
                break;
            }
            let remaining = MAX_OUTPUT_BYTES.saturating_sub(bytes.len() as u64) as usize;
            if read > remaining {
                bytes.extend_from_slice(buffer.get(..remaining).unwrap_or_default());
                truncated = true;
                let _ = tx.send(true);
                break;
            }
            bytes.extend_from_slice(buffer.get(..read).unwrap_or_default());
        }
        Ok(OutputCapture { bytes, truncated })
    });
    (rx, handle)
}

fn kill_child(child: &mut OwnedProcess) -> Result<(), Refusal> {
    child
        .terminate_tree()
        .map_err(|error| rejected(format!("terminate child failed: {error}")))
}

fn response_disposition(
    result: &VerificationExecutionResultV1,
    spec: &CommandSpec,
) -> &'static str {
    if result.head_before != result.head_after {
        return DISPOSITION_REPOSITORY_CHANGED;
    }
    match result.process_disposition {
        VerificationProcessDispositionV1::FailedToStart => DISPOSITION_NOT_FOUND,
        VerificationProcessDispositionV1::TimedOut => DISPOSITION_TIMED_OUT,
        VerificationProcessDispositionV1::Cancelled => DISPOSITION_CANCELLED,
        VerificationProcessDispositionV1::OutputLimitExceeded => DISPOSITION_OUTPUT_LIMITED,
        VerificationProcessDispositionV1::Completed => match result.exit_status {
            Some(code) if spec.expected_exit_codes.contains(&code) => DISPOSITION_PASS,
            _ => DISPOSITION_FAIL,
        },
    }
}

fn digest(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let mut rendered = String::from("sha256:");
    for byte in hasher.finalize() {
        rendered.push_str(&format!("{byte:02x}"));
    }
    rendered
}

/// Read tracked-file dirtiness through the shared git helper, which is the
/// single production spawn point for git in this crate.
fn git_worktree_dirty(root: &Path) -> Result<bool, Refusal> {
    let status = crate::git::run_git(root, &["status", "--porcelain", "--untracked-files=no"])
        .map_err(|error| {
            Refusal::new(
                DISPOSITION_REPOSITORY_CHANGED,
                format!("read worktree status failed: {error}"),
            )
        })?;
    Ok(!status.trim().is_empty())
}

/// Render a path for comparison and for the recorded identity.
///
/// `canonicalize` yields a `\\?\C:\...` verbatim prefix on Windows. Leaving it
/// in place makes every `starts_with` comparison against a non-canonical root
/// fail and leaks an unstable identity into the result, so drive-letter
/// verbatim prefixes are stripped. UNC verbatim paths are left untouched
/// because stripping theirs changes their meaning.
fn normalize(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

fn display_path(path: &Path) -> String {
    crate::output::path::fold_verbatim_on_host(normalize(path).to_string_lossy().replace('\\', "/"))
}

fn canonical_directory(path: &Path, label: &str) -> Result<PathBuf, Refusal> {
    let canonical = path.canonicalize().map_err(|error| {
        let error = crate::bounded_input::read_failure_detail(&error);
        wrong_root(format!("canonicalize {label} failed: {error}"))
    })?;
    if !canonical.is_dir() {
        return Err(wrong_root(format!("{label} is not a directory")));
    }
    Ok(normalize(&canonical))
}

fn confined_existing_file(root: &Path, path: &Path, label: &str) -> Result<PathBuf, Refusal> {
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let canonical = candidate.canonicalize().map_err(|error| {
        wrong_root(format!(
            "{label} {} {}",
            display_path(path),
            crate::bounded_input::unreadable_input_phrase(
                &error,
                "pass an existing file under --root"
            )
        ))
    })?;
    let canonical = normalize(&canonical);
    if !canonical.starts_with(root) || !canonical.is_file() {
        return Err(wrong_root(format!("{label} must be a file under root")));
    }
    Ok(canonical)
}

fn confined_output_path(root: &Path, path: &Path, label: &str) -> Result<PathBuf, Refusal> {
    if path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(wrong_root(format!(
            "{label} must be a root-relative path without .."
        )));
    }
    let candidate = root.join(path);
    let parent = candidate
        .parent()
        .ok_or_else(|| wrong_root(format!("{label} has no parent")))?;
    let parent = parent.canonicalize().map_err(|error| {
        wrong_root(format!(
            "{label} {}: its parent directory {}",
            display_path(path),
            crate::bounded_input::unreadable_input_phrase(
                &error,
                "create it, or pass a path in an existing directory under --root"
            )
        ))
    })?;
    let parent = normalize(&parent);
    if !parent.starts_with(root) {
        return Err(wrong_root(format!("{label} must stay under root")));
    }
    Ok(parent.join(
        candidate
            .file_name()
            .ok_or_else(|| wrong_root(format!("{label} has no file name")))?,
    ))
}

fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "result path has no parent directory; pass `--result-json` a file path inside a directory".to_string())?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("clock failed: {error}; fix the system clock and rerun"))?
        .as_nanos();
    let temporary = parent.join(format!(
        ".{}.{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id(),
        stamp
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|error| format!("create temporary result failed: {error}; make the `--result-json` directory writable and rerun"))?;
    if let Err(error) = file.write_all(contents).and_then(|_| file.sync_all()) {
        let _ = fs::remove_file(&temporary);
        return Err(format!(
            "write temporary result failed: {error}; make the `--result-json` directory writable or free disk space, then rerun"
        ));
    }
    if path.exists() {
        let _ = fs::remove_file(&temporary);
        return Err("refusing to overwrite an existing result; remove it or pass a new `--result-json` path".into());
    }
    crate::atomic_file::replace_retry::rename_replacing(&temporary, path).map_err(|error| {
        let error = crate::atomic_file::replace_retry::with_holder_hint(path, error);
        let _ = fs::remove_file(&temporary);
        format!("commit result failed: {error}")
    })
}

#[cfg(unix)]
fn exit_signal(status: &std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.signal()
}

#[cfg(not(unix))]
fn exit_signal(_status: &std::process::ExitStatus) -> Option<i32> {
    None
}

#[cfg(test)]
mod tests;
