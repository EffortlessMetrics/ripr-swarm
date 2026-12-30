//! Candidate-bound, offline subprocesses for guide and source-package checks.
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

#[path = "help_capture_io.rs"]
mod help_capture_io;

pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(label: &str) -> Result<Self, String> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("scratch nonce clock relative to UNIX epoch: {error}"))?
            .as_nanos();
        Ok(Self(help_capture_io::exclusive_scratch_root(label, nonce)?))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!(
                "failed to remove owned scratch {}: {error}",
                self.0.display()
            );
        }
    }
}

fn capture(command: Command, budget: Duration, group: bool) -> Result<Output, String> {
    capture_with_cleanup(command, budget, group, |_, _| {})
}

// The process-contract target observes/injects cleanup outcomes only after both
// real cleanup attempts; its failure controls never replace process ownership.
pub(super) fn capture_with_cleanup(
    mut command: Command,
    budget: Duration,
    group: bool,
    cleanup_observer: impl FnOnce(&mut Result<(), String>, &mut Result<(), String>),
) -> Result<Output, String> {
    #[cfg(not(unix))]
    let _ = group;
    let scratch = Scratch::new("help-command")?;
    let stdout = scratch.0.join("stdout");
    let stderr = scratch.0.join("stderr");
    command
        .stdin(Stdio::null())
        .stdout(help_capture_io::exclusive_capture(&stdout)?)
        .stderr(help_capture_io::exclusive_capture(&stderr)?);
    #[cfg(unix)]
    if group {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let spawn_context = help_capture_io::spawn_context(&command, &scratch.0);
    let mut child = ripr::process_owner::OwnedProcess::spawn(command)
        .map_err(|error| help_capture_io::io_error(&spawn_context, &scratch.0, error))?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < budget => {
                std::thread::sleep(Duration::from_millis(10));
            }
            observation => {
                // Cargo/rustc descendants share this owned Unix process group;
                // Windows containment belongs to OwnedProcess's Job Object.
                #[cfg(unix)]
                let mut group_cleanup = if group {
                    let mut kill = Command::new("kill");
                    kill.args(["-KILL", "--", &format!("-{}", child.id())]);
                    capture(kill, Duration::from_secs(5), false)
                        .and_then(|out| require_success(out, "owned process-group termination"))
                        .map(|_| ())
                } else {
                    Ok(())
                };
                #[cfg(not(unix))]
                let mut group_cleanup: Result<(), String> = Ok(());
                let mut reap = child.terminate_tree();
                cleanup_observer(&mut group_cleanup, &mut reap);
                let mut error = match observation {
                    Ok(None) => stall_error(budget),
                    observation => format!(
                        "help proof command exceeded {budget:?} or could not be observed: {observation:?}"
                    ),
                };
                if let Err(cleanup) = group_cleanup {
                    error.push_str(&format!("; process-group cleanup failed: {cleanup}"));
                }
                if let Err(cleanup) = reap {
                    error.push_str(&format!("; primary cleanup failed: {cleanup}"));
                }
                return Err(error);
            }
        }
    };
    Ok(Output {
        status,
        stdout: help_capture_io::read_capture(&stdout)?,
        stderr: help_capture_io::read_capture(&stderr)?,
    })
}

/// Budget for one help command or prepared-custody check on a quiet runner.
const HELP_BUDGET: Duration = Duration::from_secs(30);
/// Budget for the single retry after a first attempt that never exited.
const HELP_RETRY_BUDGET: Duration = Duration::from_mins(2);

/// Runs a help-proof command, retrying once with `retry_budget` only when the
/// first attempt never exited within `budget` and was cleaned up (#19637).
/// A 13 ms help call has stalled past 30 s on a merge-queue runner building
/// ~15 groups, ejecting the entry and every group behind it. A real hang still
/// fails after both budgets. Every other outcome, including a non-zero exit,
/// an observation error or a cleanup failure, returns at once.
///
/// When the retry answers, one recovery record goes into `record_dir` if that
/// directory exists (#19761): Nextest hides a passing test's output, so
/// without it a recovered stall looks like a first-attempt pass. CI uploads
/// `target/nextest/ci/build-metrics/` with every shard ([`recovery_record_dir`]).
/// A failed write is reported on stderr and never fails the proof.
pub(super) fn capture_retrying_a_stall(
    mut make: impl FnMut() -> Result<Command, String>,
    budget: Duration,
    retry_budget: Duration,
    record_dir: Option<&Path>,
) -> Result<Output, String> {
    let started = Instant::now();
    let first = match capture(make()?, budget, true) {
        Err(error) if error == stall_error(budget) => error,
        other => return other,
    };
    let first_elapsed = started.elapsed();
    let retried = Instant::now();
    let output = capture(make()?, retry_budget, true).map_err(|error| {
        format!(
            "{error}; this was the one retry, after a first attempt that \
             stopped at {first_elapsed:.1?} ({first}); retry ran {:.1?}. \
             Time the command on an idle machine: a repeat there is a real hang",
            retried.elapsed()
        )
    })?;
    if let Some(dir) = record_dir.filter(|dir| dir.is_dir())
        && let Err(error) =
            write_recovery_record(dir, &first, first_elapsed, retried.elapsed(), &output)
    {
        eprintln!(
            "help proof retry recovered, but its record could not be written under {}: {error}",
            dir.display()
        );
    }
    Ok(output)
}

/// Where CI keeps per-shard metrics it uploads even when every test passes.
pub(super) fn recovery_record_dir() -> PathBuf {
    workspace().join("target/nextest/ci/build-metrics")
}

/// One bounded JSON record of a stall the retry recovered from: both
/// attempts' elapsed times, the first attempt's stall outcome and the retry's
/// exit status.
fn write_recovery_record(
    dir: &Path,
    first: &str,
    first_elapsed: Duration,
    retry_elapsed: Duration,
    output: &Output,
) -> Result<(), String> {
    let value = serde_json::json!({
        "route": "help_retry_recovered",
        "test": std::env::var("NEXTEST_TEST_NAME").ok(),
        "first_attempt_elapsed_seconds": first_elapsed.as_secs_f64(),
        "first_attempt_outcome": first,
        "retry_elapsed_seconds": retry_elapsed.as_secs_f64(),
        "retry_exit_status": output.status.to_string(),
        "scope": "one help-proof command; elapsed includes waiting; records are not runner-minutes"
    });
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let path = dir.join(format!(
        "guide-help-retry-{}-{nonce}.json",
        std::process::id()
    ));
    let bytes = serde_json::to_vec(&value).map_err(|error| error.to_string())?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    std::io::Write::write_all(&mut file, &bytes)
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// The exact error `capture` returns for an attempt that never exited and
/// whose cleanup succeeded; anything longer carries a cleanup failure.
fn stall_error(budget: Duration) -> String {
    format!("help proof command exceeded {budget:?} or could not be observed: Ok(None)")
}

pub fn run(command: Command) -> Result<Output, String> {
    capture(command, STEP_BUDGET, true)
}

/// Budget for one child step of a help proof.
const STEP_BUDGET: Duration = Duration::from_mins(10);

/// One total budget shared by the child steps of a multi-step help proof
/// (#19806). Each step gets what is left of the total, capped at the usual
/// per-step budget, so a stall fails as the test that owns it, with the
/// step named and every step's elapsed time, before the job limit would
/// cancel the shard around it.
pub struct StepDeadline {
    start: Instant,
    total: Duration,
    steps: Vec<(&'static str, Duration)>,
}

impl StepDeadline {
    pub fn new(total: Duration) -> Self {
        Self {
            start: Instant::now(),
            total,
            steps: Vec::new(),
        }
    }

    /// Runs `command` as `step` within the remaining total budget.
    pub fn run(&mut self, step: &'static str, command: Command) -> Result<Output, String> {
        let remaining = self.total.saturating_sub(self.start.elapsed());
        if remaining.is_zero() {
            return Err(format!(
                "{step}: the {:?} total budget was spent before this step started ({})",
                self.total,
                self.timeline()
            ));
        }
        let began = Instant::now();
        let result = capture(command, remaining.min(STEP_BUDGET), true);
        self.steps.push((step, began.elapsed()));
        result.map_err(|error| format!("{step}: {error} ({})", self.timeline()))
    }

    /// A runner for helpers that take one, labelling each command `step`.
    pub fn runner(
        &mut self,
        step: &'static str,
    ) -> impl FnMut(Command) -> Result<Output, String> + '_ {
        move |command| self.run(step, command)
    }

    fn timeline(&self) -> String {
        let steps = self
            .steps
            .iter()
            .map(|(step, elapsed)| format!("{step} {:.1}s", elapsed.as_secs_f64()))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "steps so far: {steps}; {:.1}s of the {:?} total used",
            self.start.elapsed().as_secs_f64(),
            self.total
        )
    }
}

pub fn require_success(output: Output, label: &str) -> Result<Output, String> {
    if !output.status.success() {
        return Err(format!(
            "{label} failed ({})\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output)
}

fn cargo() -> Command {
    let mut command = Command::new(env!("CARGO"));
    command
        .current_dir(workspace())
        .env("RUSTUP_AUTO_INSTALL", "0");
    command
}

// Only explicitly prepared consumers use this target. Ordinary invocations
// retain Cargo's existing target selection and can reuse their normal warmup.
fn guide_candidate_target_dir(root: &Path) -> PathBuf {
    root.join("target").join("guide-candidate")
}

pub fn candidate_binary() -> Result<PathBuf, String> {
    candidate_binary_using(run)
}

/// [`candidate_binary`], running any build through `execute`. The first
/// caller builds; later callers reuse that result.
pub fn candidate_binary_using(
    execute: impl FnMut(Command) -> Result<Output, String>,
) -> Result<PathBuf, String> {
    if std::env::var_os("RIPR_PACKED_TEST_PARTITION").is_some()
        || std::env::var_os("RIPR_PACKED_CLI_SHA256").is_some()
        || std::env::var_os("RIPR_PACKED_PARTITION_TMP").is_some()
    {
        return packed_candidate_using(&workspace(), execute);
    }
    static BINARY: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    BINARY
        .get_or_init(|| {
            let prepared = std::env::var_os("RIPR_GUIDE_CANDIDATE_BINARY");
            build_candidate(&workspace(), prepared.as_deref(), execute)
        })
        .clone()
}

// The process-contract tests supply an exclusive tiny workspace and run this
// same Cargo path. No global environment, candidate cache or cwd is changed.
pub(super) fn build_candidate(
    root: &Path,
    prepared: Option<&OsStr>,
    mut execute: impl FnMut(Command) -> Result<Output, String>,
) -> Result<PathBuf, String> {
    let expected = if let Some(prepared) = prepared {
        let path = Path::new(prepared);
        if !path.is_file() {
            return Err(format!(
                "RIPR_GUIDE_CANDIDATE_BINARY is set to `{}` but that file does not exist; \
                 build the candidate binary there first (target/guide-candidate/debug) \
                 or unset the variable to build it here",
                path.display()
            ));
        }
        let supplied = path.canonicalize().map_err(|error| error.to_string())?;
        let expected_path = guide_candidate_target_dir(root)
            .join("debug")
            .join(format!("ripr{}", std::env::consts::EXE_SUFFIX));
        let expected = expected_path.canonicalize().map_err(|error| {
            format!(
                "RIPR_GUIDE_CANDIDATE_BINARY is set to `{}` but the expected candidate \
                 binary `{}` does not exist: {error}; build the candidate binary there first \
                 (target/guide-candidate/debug) or unset the variable to build it here",
                supplied.display(),
                expected_path.display()
            )
        })?;
        if supplied != expected {
            return Err(format!(
                "RIPR_GUIDE_CANDIDATE_BINARY is set to `{}` but the expected candidate \
                 binary for this workspace is `{}`; the prepared binary must be the one \
                 this workspace's private build produces (target/guide-candidate/debug), \
                 so build it there or unset the variable to build it here",
                supplied.display(),
                expected.display()
            ));
        }
        Some(expected)
    } else {
        None
    };
    // A canonical path is not freshness evidence. Every nextest process asks
    // Cargo to select/build the current candidate, including prepared consumers.
    // Windows refuses to replace ripr.exe while another test holds it (os error
    // 5); retain the existing bounded link retry and owned-process deadline.
    // Leave the job count to Cargo. `--jobs 1` also held rustc to one codegen
    // thread, so this build outran its step budget while every other test in
    // the shard waited for Cargo's build lock.
    let started = Instant::now();
    let mut attempt = 1;
    let output = loop {
        let mut command = cargo();
        command.current_dir(root).args([
            "build",
            "-p",
            "ripr",
            "--bin",
            "ripr",
            "--locked",
            "--offline",
            "--message-format=json",
        ]);
        if expected.is_some() {
            command
                .arg("--target-dir")
                .arg(guide_candidate_target_dir(root));
        }
        match require_success(execute(command)?, "candidate ripr build") {
            Err(error)
                if cfg!(windows)
                    && attempt < 12
                    && error.contains("failed to remove file")
                    && error.contains("Access is denied") =>
            {
                attempt += 1;
                std::thread::sleep(Duration::from_secs(5));
            }
            other => break other?,
        }
    };
    let selected = cargo_selected_executable(&output.stdout, expected.as_deref())?;
    record_help_observation(root, "normal_cargo", started, Some(&output.stdout));
    Ok(selected)
}

pub(super) fn cargo_selected_executable(
    stdout: &[u8],
    expected: Option<&Path>,
) -> Result<PathBuf, String> {
    let mut executables = BTreeSet::new();
    for line in stdout
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let value: serde_json::Value =
            serde_json::from_slice(line).map_err(|error| error.to_string())?;
        if value["reason"] == "compiler-artifact"
            && value["target"]["name"] == "ripr"
            && value["target"]["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"))
            && let Some(executable) = value["executable"].as_str()
        {
            executables.insert(
                PathBuf::from(executable)
                    .canonicalize()
                    .map_err(|error| error.to_string())?,
            );
        }
    }
    if executables.len() != 1 {
        return Err(format!(
            "Cargo selected {} ripr executables: {executables:?}",
            executables.len()
        ));
    }
    let executable = executables
        .into_iter()
        .next()
        .ok_or_else(|| "Cargo selected no ripr executable".to_string())?;
    if let Some(expected) = expected
        && executable != expected
    {
        return Err(format!(
            "Cargo selected `{}` instead of the prepared guide candidate `{}`",
            executable.display(),
            expected.display()
        ));
    }
    Ok(executable)
}

/// Closed help probes used by the repository guides. Unlisted arguments keep
/// the normal Cargo-selected route; this is not a product command registry.
pub fn prepared_help_arguments(args: &[&str]) -> bool {
    const HELP: &[&[&str]] = &[
        &[],
        &["--help"],
        &["-h"],
        &["agent", "--help"],
        &["agent", "brief", "--help"],
        &["agent", "card", "--help"],
        &["agent", "packet", "--help"],
        &["agent", "receipt", "--help"],
        &["agent", "repair", "--help"],
        &["agent", "review-summary", "--help"],
        &["agent", "start", "--help"],
        &["agent", "status", "--help"],
        &["agent", "stub", "--help"],
        &["agent", "verify", "--help"],
        &["agent", "verify-execute", "--help"],
        &["cache", "--help"],
        &["cache", "clear", "--help"],
        &["calibrate", "--help"],
        &["calibrate", "cargo-mutants", "--help"],
        &["check", "--help", "--all"],
        &["completions", "--help"],
        &["config", "--help"],
        &["config", "validate", "--help"],
        &["context", "--help"],
        &["continue", "--help"],
        &["doctor", "--help"],
        &["explain", "--help"],
        &["feedback", "--help"],
        &["feedback", "record", "--help"],
        &["first-pr", "--help"],
        &["gate", "--help"],
        &["gate", "check", "--help"],
        &["gate", "evaluate", "--help"],
        &["help"],
        &["help", "--help"],
        &["help", "check", "--help"],
        &["init", "--help"],
        &["lsp", "--help"],
        &["mcp", "--help"],
        &["outcome", "--help"],
        &["pilot", "--help"],
        &["pr-summary", "--help"],
        &["receipt", "--help"],
        &["receipt", "check", "--help"],
        &["repair", "--help"],
        &["reports", "--help"],
        &["reports", "ci-packet", "--help"],
        &["reports", "gap-ledger", "--help"],
        &["reports", "kani", "--help"],
        &["rerun", "--help"],
        &["review-comments", "--help"],
        &["status", "--help"],
    ];
    HELP.contains(&args)
}

fn record_help_observation(root: &Path, route: &str, started: Instant, cargo: Option<&[u8]>) {
    record_help_route(root, route, started, cargo, None);
}

/// [`record_help_observation`] with the custody script's own one-line reason,
/// so the record CI uploads names the check that ran out of time.
fn record_help_route(
    root: &Path,
    route: &str,
    started: Instant,
    cargo: Option<&[u8]>,
    reason: Option<&str>,
) {
    if std::env::var("RIPR_GUIDE_PREPARED_HELP").as_deref() != Ok("1") {
        return;
    }
    let mut fresh = 0;
    let mut rebuilt = 0;
    for line in cargo.unwrap_or_default().split(|byte| *byte == b'\n') {
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(line)
            && value["reason"] == "compiler-artifact"
        {
            match value["fresh"].as_bool() {
                Some(true) => fresh += 1,
                Some(false) => rebuilt += 1,
                None => {}
            }
        }
    }
    let value = serde_json::json!({
        "route": route, "elapsed_seconds": started.elapsed().as_secs_f64(),
        "test": std::env::var("NEXTEST_TEST_NAME").ok(),
        "cargo_records": cargo.map(|_| serde_json::json!({"fresh": fresh, "rebuilt": rebuilt})),
        "reason": reason,
        "scope": "one process selection; elapsed includes waiting; records are not runner-minutes"
    });
    let path = root
        .join("target/nextest/ci/build-metrics")
        .join(format!("guide-help-{}-{route}.json", std::process::id()));
    if let Ok(bytes) = serde_json::to_vec(&value)
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
    {
        let _ = std::io::Write::write_all(&mut file, &bytes);
    }
}

/// What one `guide-help.py verify` run says about the prepared help binary.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Custody {
    /// Current source and private product bytes were checked: use this copy.
    Prepared(PathBuf),
    /// No handoff was prepared in this job.
    Unavailable,
    /// The check ran out of time before it observed a mismatch or a match.
    Unobserved(String),
}

/// `guide-help.py verify` exits with this when one of its checks ran out of
/// time (`UNOBSERVED_EXIT` there).
const CUSTODY_UNOBSERVED_EXIT: i32 = 3;

/// Reads one custody run. Every help-test process repeats the whole check
/// (every tracked file, six child commands and the private product bytes)
/// beside the rest of its shard, and a loaded runner has held one git call
/// past its 10 s limit (#19637). Running out of time is not evidence that
/// source or product changed, so the caller keeps the normal Cargo route, as
/// it does when no handoff exists; the prepared copy is never used
/// unverified. Any other non-zero exit, a changed source included, still
/// fails the proof.
pub(super) fn custody_selection(output: Output) -> Result<Custody, String> {
    if output.status.code() == Some(CUSTODY_UNOBSERVED_EXIT) {
        let reason = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if output.stdout.is_empty() && reason.starts_with("guide_help=verify_unobserved reason=") {
            return Ok(Custody::Unobserved(reason));
        }
    }
    let output = require_success(output, "prepared guide help custody")?;
    let selected = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
    let selected = selected.trim();
    if selected.is_empty() {
        return Ok(Custody::Unavailable);
    }
    if selected.lines().count() != 1 {
        return Err("prepared guide help selected multiple paths".into());
    }
    Ok(Custody::Prepared(PathBuf::from(selected)))
}

enum CustodyCheck {
    Help,
    PackedPackage,
}

fn custody_command(root: &Path, check: CustodyCheck) -> Command {
    let mut command = Command::new("python3");
    command.arg("-I").current_dir(root);
    match check {
        CustodyCheck::Help => {
            command
                .arg(root.join("tools/ci/guide-help.py"))
                .args(["verify", "--root"])
                .arg(root);
        }
        CustodyCheck::PackedPackage => {
            command
                .arg(root.join("tools/ci/packed-nextest.py"))
                .arg("select-guide");
        }
    }
    command
}

// A packed reader already has the locked, offline, package-only build. Even a
// fresh nested Cargo invocation can replace the workspace CLI at the same path.
pub(super) fn packed_candidate_using(
    root: &Path,
    mut execute: impl FnMut(Command) -> Result<Output, String>,
) -> Result<PathBuf, String> {
    let expected = root
        .canonicalize()
        .map_err(|error| error.to_string())?
        .join("target/nextest/ci/prepared/ripr");
    let output = execute(custody_command(root, CustodyCheck::PackedPackage))?;
    match custody_selection(output)? {
        Custody::Prepared(path) if path == expected && path.is_file() && !path.is_symlink() => {
            Ok(path)
        }
        _ => Err("missing or foreign packed guide candidate".into()),
    }
}

fn prepared_help_binary() -> Result<Option<PathBuf>, String> {
    static PREPARED: OnceLock<Result<Option<PathBuf>, String>> = OnceLock::new();
    PREPARED
        .get_or_init(|| {
            let root = workspace();
            let started = Instant::now();
            let custody = || Ok(custody_command(&root, CustodyCheck::Help));
            let output = capture_retrying_a_stall(
                custody,
                HELP_BUDGET,
                HELP_RETRY_BUDGET,
                Some(&recovery_record_dir()),
            )?;
            let (route, selected, reason) = match custody_selection(output)? {
                Custody::Prepared(binary) => ("prepared_help", Some(binary), None),
                Custody::Unavailable => ("prepared_unavailable", None, None),
                // Nextest hides a passing test's output, so the reason goes
                // into the route record CI uploads with every shard.
                Custody::Unobserved(reason) => ("prepared_unobserved", None, Some(reason)),
            };
            record_help_route(&root, route, started, None, reason.as_deref());
            Ok(selected)
        })
        .clone()
}

fn help_binary(args: &[&str]) -> Result<PathBuf, String> {
    if cfg!(target_os = "linux")
        && prepared_help_arguments(args)
        && std::env::var("RIPR_GUIDE_PREPARED_HELP").as_deref() == Ok("1")
        && std::env::var_os("RIPR_GUIDE_CANDIDATE_BINARY").is_none()
        && let Some(binary) = prepared_help_binary()?
    {
        return Ok(binary);
    }
    candidate_binary()
}

pub fn run_ripr(args: &[&str]) -> Result<Output, String> {
    let binary = help_binary(args)?;
    let help = || {
        let mut command = Command::new(&binary);
        command.args(args).current_dir(workspace());
        Ok(command)
    };
    capture_retrying_a_stall(
        help,
        HELP_BUDGET,
        HELP_RETRY_BUDGET,
        Some(&recovery_record_dir()),
    )
}

pub fn rendered_help(args: &[&str]) -> Result<String, String> {
    let output = require_success(run_ripr(args)?, "candidate rendered help")?;
    String::from_utf8(output.stdout).map_err(|error| error.to_string())
}

pub fn extracted_package(
    root: &Path,
    mut execute: impl FnMut(Command) -> Result<Output, String>,
) -> Result<PathBuf, String> {
    static ARCHIVE: OnceLock<Result<Vec<u8>, String>> = OnceLock::new();
    let bytes = ARCHIVE
        .get_or_init(|| {
            let scratch = Scratch::new("help-package")?;
            let mut command = cargo();
            // ADR 0027: `ripr` depends on the lockstep support crate
            // `ripr-contract`, which is not on crates.io yet, so packaging
            // `ripr` alone cannot resolve it offline. Package both crates
            // (Cargo resolves the interdependent pair from the workspace)
            // and keep the `ripr` archive.
            command
                .args([
                    "package",
                    "-p",
                    "ripr-contract",
                    "-p",
                    "ripr",
                    "--locked",
                    "--offline",
                    "--no-verify",
                    "--allow-dirty",
                    "--target-dir",
                ])
                .arg(&scratch.0);
            require_success(execute(command)?, "source package creation")?;
            let mut archives = std::fs::read_dir(scratch.0.join("package"))
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name().is_some_and(|name| {
                        let name = name.to_string_lossy();
                        name.starts_with("ripr-") && !name.starts_with("ripr-contract-")
                    })
                })
                .collect::<Vec<_>>();
            if archives.len() != 1 {
                return Err(format!("expected one actual ripr .crate, got {archives:?}"));
            }
            std::fs::read(archives.remove(0)).map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)?;
    let decoder = flate2::read::GzDecoder::new(bytes.as_slice());
    let mut archive = tar::Archive::new(decoder);
    let mut paths = BTreeSet::new();
    let mut roots = BTreeSet::new();
    for entry in archive.entries().map_err(|error| error.to_string())? {
        let mut entry = entry.map_err(|error| error.to_string())?;
        let path = entry
            .path()
            .map_err(|error| error.to_string())?
            .into_owned();
        if !entry.header().entry_type().is_file()
            || path
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
            || !paths.insert(path.clone())
        {
            return Err(format!("unexpected package member: {}", path.display()));
        }
        let first = path
            .components()
            .next()
            .ok_or_else(|| "empty package member".to_string())?;
        roots.insert(PathBuf::from(first.as_os_str()));
        entry.unpack_in(root).map_err(|error| error.to_string())?;
    }
    if roots.len() != 1 || paths.is_empty() {
        return Err(format!("expected one nonempty package root, got {roots:?}"));
    }
    let package = root.join(
        roots
            .into_iter()
            .next()
            .ok_or_else(|| "no package root".to_string())?,
    );
    if !package.join("Cargo.toml").is_file() {
        return Err("extracted package has no manifest".to_string());
    }
    Ok(package)
}

pub fn compile_portable(
    package: &Path,
    candidate: &Path,
    output: &Path,
    mut execute: impl FnMut(Command) -> Result<Output, String>,
) -> Result<Output, String> {
    let mut command = Command::new("rustc");
    command
        .current_dir(package)
        .args([
            "--edition=2024",
            "--test",
            "tests/cli_help_hierarchy.rs",
            "-o",
        ])
        .arg(output)
        .env("CARGO_BIN_EXE_ripr", candidate)
        .env("RUSTUP_AUTO_INSTALL", "0");
    execute(command)
}
