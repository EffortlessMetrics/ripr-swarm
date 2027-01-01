mod agent;
mod command;
mod command_catalog;
mod command_metadata;
pub(crate) mod commands;
mod commands_agent_support;
mod commands_context;
mod commands_numeric;
mod commands_options;
mod commands_timestamps;
mod execute;
#[cfg(kani)]
mod exit_kani;
#[cfg(any(test, kani))]
mod exit_proof_domain;
pub(crate) mod help;
mod help_flags;
mod help_json;
mod help_leaf;
pub(crate) mod interrupt;
mod parse;
pub(crate) mod progress;
mod rerun;
mod suggest;
mod usage_refusal;
mod workflow_catalog;

pub(crate) use parse::expect_value;
pub(crate) use parse::reconcile_root;
#[doc(hidden)]
pub use parse::{extract_global_verbose, split_long_flag_values};
pub(crate) use suggest::unknown_argument;

#[doc(hidden)]
pub use commands::impacted_evidence_command::run_impacted_evidence_at;
#[doc(hidden)]
pub use commands_context::{CLOSED_PIPE_MARKERS, is_closed_stdout_error};

/// The command completed. Shared by `Ok(())` paths and by the
/// `help --json` exit contract (`docs/EXIT_CODES.md`).
pub(crate) const EXIT_COMPLETED: i32 = 0;
/// The command could not complete. Maps from [`CommandError::Failure`].
pub(crate) const EXIT_COULD_NOT_COMPLETE: i32 = 2;
/// The command reached a blocking decision or typed refusal. Maps from
/// [`CommandError::Decision`].
pub(crate) const EXIT_DECISION_OR_REFUSAL: i32 = 3;

/// Top-level error of command dispatch, carrying the process exit-code
/// contract documented in `docs/EXIT_CODES.md`.
///
/// Most command layers keep producing plain `String` errors; `From<String>`
/// maps them to [`CommandError::Failure`]. Decision/refusal adapters use
/// code 3, and the standalone interruption adapter uses code 130.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    /// The command could not complete: usage, parse, operational, or
    /// internal error. Maps to `EXIT_COULD_NOT_COMPLETE`.
    Failure(String),
    /// The command ran successfully and reached a blocking decision or a
    /// typed refusal. Maps to `EXIT_DECISION_OR_REFUSAL`, so orchestrators
    /// can branch on `0` (completed), `3` (decision/refusal), and `2`
    /// (could not complete) without parsing output.
    Decision(String),
    /// Standalone check analysis was interrupted after an owned cleanup attempt. Exit 130.
    Interrupted(String),
}

impl CommandError {
    /// The raw error message; `Display` is the terminal-safe rendering.
    pub fn message(&self) -> &str {
        match self {
            Self::Failure(message) | Self::Decision(message) | Self::Interrupted(message) => {
                message
            }
        }
    }

    /// The process exit code this error maps to (2, 3 or 130).
    pub const fn exit_code(&self) -> i32 {
        match self {
            Self::Failure(_) => EXIT_COULD_NOT_COMPLETE,
            Self::Decision(_) => EXIT_DECISION_OR_REFUSAL,
            Self::Interrupted(_) => 130,
        }
    }
}

impl From<String> for CommandError {
    fn from(message: String) -> Self {
        Self::Failure(message)
    }
}

/// Display is what reaches stderr, and messages quote repository text (config
/// values, paths, refs), so control and bidi characters print as `\u{XX}`.
/// [`CommandError::message`] stays the raw value for programmatic callers.
impl std::fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&crate::output::human::terminal_safe(
            self.message().to_string(),
        ))
    }
}

impl std::error::Error for CommandError {}

use crate::agent::loop_commands::{
    WORKFLOW_AGENT_BRIEF_ARTIFACT, WORKFLOW_AGENT_PACKET_ARTIFACT,
    WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT, WORKFLOW_COMMANDS_MARKDOWN_ARTIFACT,
    WORKFLOW_MANIFEST_ARTIFACT,
};
use crate::app::repair_attempt::BeforeArtifactSource;
use std::fs::File;
use std::path::Path;
use std::time::Instant;

pub fn run(args: Vec<String>) -> Result<(), CommandError> {
    run_with_policy(args, false)
}

/// Standalone process entry with Unix first-SIGINT handling for ordinary
/// single-output checks. Call once per process; signal ownership lasts until
/// process exit. Embedders retain their signal policy through [`run`].
pub fn run_with_interrupt_handling(args: Vec<String>) -> Result<(), CommandError> {
    run_with_policy(args, true)
}

fn run_with_policy(args: Vec<String>, interrupt_handling: bool) -> Result<(), CommandError> {
    // #11584: under an explicit JSON request a usage-class failure also writes
    // a standalone `cli_refusal` document to stdout; exit code and stderr
    // prose are unchanged. The argv copy is only read for that request check.
    usage_refusal::reset();
    // #14292: `--name=value` means `--name value` on every command family;
    // the rewrite runs once here, before every reader of argv below.
    let args = parse::split_long_flag_values(args);
    let argv = args.clone();
    let outcome = run_command(args, interrupt_handling);
    if let Err(error) = &outcome {
        usage_refusal::emit_for(&argv, error);
    }
    // #17514: a refusal quotes repository file names. The JSON document above
    // keeps them raw; the printed message keeps each name on one line.
    let outcome = outcome.map_err(|error| keep_error_names_on_one_line(&argv, error));
    // #5213: observe this process's own CPU time and peak resident memory
    // once the command has finished, so the peak covers rendering and
    // serialization instead of stopping at the analysis boundary. Emits
    // nothing unless the existing opt-in trace family is enabled, so the
    // default stdout JSON and default stderr stay byte-identical.
    crate::analysis::resource_cost::emit_run_resource_cost();
    crate::analysis::resource_cost::emit_run_private_memory();
    // #17484: real-parse counts for the per-change parse budget, same gate.
    crate::analysis::work_counts::emit_run_work_counts();
    outcome
}

/// `error` with the file names under the command's `--root` kept on one line
/// ([`crate::app::printed_names`]). Its exit code is unchanged.
fn keep_error_names_on_one_line(argv: &[String], error: CommandError) -> CommandError {
    let root = command_root(argv);
    let keep = |message| crate::app::printed_names::keep_listed_names_on_one_line(&root, message);
    match error {
        CommandError::Failure(message) => CommandError::Failure(keep(message)),
        CommandError::Decision(message) => CommandError::Decision(keep(message)),
        CommandError::Interrupted(message) => CommandError::Interrupted(message),
    }
}

/// The `--root` the command line names, or the working directory.
fn command_root(argv: &[String]) -> std::path::PathBuf {
    argv.iter()
        .position(|arg| arg == "--root")
        .and_then(|at| argv.get(at + 1))
        .map_or_else(|| std::path::PathBuf::from("."), std::path::PathBuf::from)
}

/// `ripr help --json`: the strict one-flag machine-discovery route (#4825).
fn machine_discovery_route(args: &[String]) -> bool {
    // `args` still carries argv[0]; the command body starts at index 1.
    args.get(1).is_some_and(|arg| arg == "help") && args.get(2).is_some_and(|arg| arg == "--json")
}

/// Routes where the `RIPR_VERBOSE` environment twin may apply: never a
/// version query in any position (`ripr lsp --version` included) and never
/// the machine-discovery route.
fn env_verbose_applies(args: &[String]) -> bool {
    !machine_discovery_route(args)
        && !args
            .iter()
            .skip(1)
            .any(|arg| matches!(arg.as_str(), "--version" | "-V"))
}

/// Whether `RIPR_VERBOSE` asks for the global verbose diagnostics. Shared by
/// the CLI dispatch and the binary's MCP route so both read one switch.
#[doc(hidden)]
pub fn verbose_requested_by_env() -> bool {
    let value = std::env::var(progress::VERBOSE_ENV).ok();
    progress::verbose_env_value(value.as_deref())
}

fn run_command(mut args: Vec<String>, interrupt_handling: bool) -> Result<(), CommandError> {
    let version_requested = parse::top_level_version_requested(&args);
    // #2610: the global --verbose/-v spelling is extracted before command
    // dispatch so it works with any subcommand. #5009: the extraction has
    // one owner (`parse::extract_global_verbose`) and removes every
    // occurrence, so a repeat is idempotent on every command family — the
    // old first-occurrence-only strip made `ripr -v -v check` fail while
    // `ripr -v -v mcp` routed. Version is a side-effect-free identity
    // query, so it must not emit the verbose diagnostic even when callers
    // append or prepend the flag.
    let argv_before_extraction = args.clone();
    let verbose_flag = !version_requested && parse::extract_global_verbose(&mut args);
    if verbose_flag {
        crate::set_verbose(true);
        // #4825: the machine-discovery route has a strict one-flag grammar and
        // a silent-stderr contract. Combining it with the global verbosity
        // flag is a usage error — the flag must not be silently extracted,
        // leaving a plausible document plus a stderr diagnostic.
        // `args` still carries argv[0]; the command body starts at index 1.
        if args.get(1).is_some_and(|arg| arg == "help")
            && args.get(2).is_some_and(|arg| arg == "--json")
        {
            // The extraction removed the flag, so the stray argument is
            // the first token of the original argv that is not one of the
            // two route tokens (#16072). That is the verbosity flag itself
            // unless another extra precedes it.
            let mut route = ["help", "--json"].into_iter().peekable();
            let stray = argv_before_extraction
                .iter()
                .skip(1)
                .find(|arg| route.next_if(|token| arg.as_str() == *token).is_none())
                .cloned();
            return Err(CommandError::from(command::strict_route_usage(
                "help --json",
                stray.as_slice(),
            )));
        }
        eprintln!("ripr: verbose mode enabled");
    } else if env_verbose_applies(&args) && verbose_requested_by_env() {
        // `RIPR_VERBOSE` turns on only the stderr diagnostics. It prints no
        // notice of its own and never changes stdout, so an exported variable
        // leaves completions, machine-discovery and parsed-stdout routes as
        // they are.
        crate::set_stderr_diagnostics(true);
    }
    // Selection is side-effect-free parsing; the lock is acquired before the
    // first side-effecting step (workflow execution and attempt publication),
    // so a lock loser fails closed without producing any workflow artifacts.
    let before_attempt = before_repair_attempt(&args)?;
    if let Some(options) = before_attempt {
        drive_before_phase(options)?;
    } else {
        match (parse::parse_args(args)?, interrupt_handling) {
            (command::CliCommand::Check(args), true) => interrupt::check(&args)?,
            (command::CliCommand::Doctor(args), true) => interrupt::doctor(&args)?,
            (command, _) => execute::execute(command)?,
        }
    }
    Ok(())
}

/// Drive one before phase through the locked publication path: serialize
/// against concurrent before phases, prepare the attempt identity, run the
/// shared workflow, and persist the attempt. Shared by the advanced
/// `agent repair --phase before` spelling and the task-first `ripr repair`
/// façade (#6305), so both produce the same attempt from the same subject.
/// Returns the published attempt id so the façade can name the started
/// attempt when its follow-on card render fails (#7032).
pub(in crate::cli) fn drive_before_phase(
    options: agent::AgentRepairOptions,
) -> Result<String, CommandError> {
    // The advanced spelling keeps its failure semantics for the held-target
    // refusal; only the task-first façade maps it to a decision (#9033).
    let root = options.root.clone();
    let json = options.json;
    let (attempt_id, stdout_document) =
        drive_before_phase_inner(options).map_err(|error| match error {
            BeforePhaseError::Refused(message) => CommandError::Failure(message),
            BeforePhaseError::Other(error) => error,
        })?;
    // The advanced spelling prints its success document immediately; only
    // the façade holds stdout across its follow-on card render (#7032).
    // The `--json` document is printed as serialized; only the summary is prose.
    let stdout_document = if json {
        stdout_document
    } else {
        crate::app::printed_names::keep_listed_names_on_one_line(&root, stdout_document)
    };
    print!("{stdout_document}");
    Ok(attempt_id)
}

/// The publication path of [`drive_before_phase`] with the success stdout
/// returned instead of printed: the published attempt id plus the exact
/// document the immediate route would have written. The task-first façade
/// composes this with its card render so `cmd:repair` can keep
/// `EXIT_TYPED_REFUSAL_EMPTY_STDOUT` honest when the card refuses after
/// the attempt already exists (#7032).
pub(in crate::cli) fn drive_before_phase_deferring_stdout(
    options: agent::AgentRepairOptions,
) -> Result<(String, String), CommandError> {
    drive_before_phase_inner(options).map_err(|error| match error {
        // A deliberate typed refusal: the façade exits with the decision code.
        BeforePhaseError::Refused(message) => {
            // The start refusal already carries its code line; note the
            // same typed document `typed_decision` would, so `--json` on the
            // façade sees it too (#14931).
            if let Some((code, prose)) =
                crate::app::task_first::RepairRefusalCode::split_stderr_line(&message)
            {
                crate::cli::usage_refusal::note_typed_refusal(code, prose);
            }
            CommandError::Decision(message)
        }
        BeforePhaseError::Other(error) => error,
    })
}

/// Why a before phase did not start: a deliberate start refusal that wrote
/// nothing (#9033), or any other command error.
pub(in crate::cli) enum BeforePhaseError {
    Refused(String),
    Other(CommandError),
}

impl<E: Into<CommandError>> From<E> for BeforePhaseError {
    fn from(error: E) -> Self {
        Self::Other(error.into())
    }
}

/// The gap binding for a published gap-bound attempt: the base commit is the
/// one the retained before snapshot recorded (#9103).
fn gap_binding_from_snapshot(
    base: &str,
    snapshot: &std::path::Path,
) -> Result<crate::app::repair_attempt::RepairAttemptGapBinding, String> {
    let raw = std::fs::read_to_string(snapshot).map_err(|error| {
        format!(
            "read {} failed: {error}; check the file exists and you can read it, then rerun",
            snapshot.display()
        )
    })?;
    let document: serde_json::Value = serde_json::from_str(&raw).map_err(|error| {
        format!(
            "parse {} failed: {error}; regenerate it with `ripr check --json`, then rerun",
            snapshot.display()
        )
    })?;
    let base_commit = document
        .pointer("/artifact/analysis/base_revision")
        .and_then(serde_json::Value::as_str)
        .filter(|commit| {
            commit.len() == 40
                && commit
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
        .ok_or_else(|| {
            format!(
                "{} does not record the full base commit the gap-bound start resolved",
                snapshot.display()
            )
        })?;
    Ok(crate::app::repair_attempt::RepairAttemptGapBinding {
        base: base.to_string(),
        base_commit: Some(base_commit.to_string()),
    })
}

fn drive_before_phase_inner(
    mut options: agent::AgentRepairOptions,
) -> Result<(String, String), BeforePhaseError> {
    // #8166 residual: a cross-namespace `--seam-id` (a `probe:` finding ID,
    // a canonical `gap:` ID, or a `file:line` location) that names exactly
    // one seam proceeds under that seam's ID, so the attempt identity, the
    // packet, and every later seam reference agree. Translation happens
    // before the lock and the identity preparation: a refused mapping
    // writes no workflow artifact and starts no attempt.
    // #9103 (RIPR-SPEC-0311): a gap-bound start names its subject by the
    // canonical TypeScript gap id, which the TypeScript preview adapter owns
    // and the Rust seam inventory cannot translate. The gap id is the attempt
    // identity (the manifest's seam slot); the seam translator is skipped,
    // and `--seam-id gap:...` keeps its translating behaviour untouched.
    // #15249: a missing or non-directory `--root` is the shared root refusal,
    // not a git failure from the seam translation or the workflow lock below.
    commands_context::ensure_command_root_noted(&options.root, "agent repair --phase before")?;
    if let Some(gap_id) = options.gap_id.clone() {
        options.seam_id = Some(gap_id);
    } else if let Some(seam_id) = options.seam_id.clone() {
        options.seam_id = Some(commands::translate_agent_repair_seam_id(
            &options.root,
            &seam_id,
        )?);
    }
    // A repair attempt exists only at the exact Git top-level (#15363). Refuse
    // a subdirectory root after the write-free seam translation (so a stale
    // `--seam-id` still names itself) and before the locks or any workflow
    // write create state under that root's `target/ripr`.
    if let Some(refusal) = crate::edit_cage::subdirectory_attempt_root_refusal(&options.root) {
        return Err(refusal.into());
    }
    let _workflow_lock = lock_repair_workflow(&options.root)?;
    let _before_lock = lock_before_repair_attempt(&options.root)?;
    let seam_id = options
        .seam_id
        .as_deref()
        .ok_or_else(|| "before-phase repair attempt is missing its seam identity; report this as a ripr bug with the command you ran".to_string())?;
    let identity =
        crate::app::repair_attempt::BeforeRepairAttemptIdentity::prepare(&options.root, seam_id)?;
    // #9103: remember the shared gap-bound workflow artifacts as this
    // invocation found them, so a refusal restores exactly that state.
    let prior_artifacts = options
        .gap_id
        .is_some()
        .then(|| GapWorkflowArtifactBackup::capture(&options.root));
    let published = match commands::run_before_repair_with_identity(options.clone(), &identity) {
        Ok(()) => {
            persist_before_repair_attempt(&options, &identity).map_err(BeforePhaseError::from)
        }
        Err(error) => Err(error),
    };
    let stdout_document = match published {
        Ok(document) => document,
        Err(error) => {
            if let Some(prior) = prior_artifacts
                && let Err(restore_error) = prior.restore()
            {
                // Rollback itself failed: the start did not complete and
                // prior state may be clobbered, so this is not a clean
                // refusal — surface both failures as one could-not-complete.
                let original = match &error {
                    BeforePhaseError::Refused(message) => message.clone(),
                    BeforePhaseError::Other(error) => error.message().to_owned(),
                };
                return Err(BeforePhaseError::Other(CommandError::Failure(format!(
                    "{original}; failed to restore prior workflow artifacts: {restore_error}; remove target/ripr/workflow by hand, then rerun the repair command"
                ))));
            }
            return Err(error);
        }
    };
    Ok((identity.attempt_id().to_string(), stdout_document))
}

/// The shared workflow artifacts a gap-bound start may write, as found before
/// the start (#9103). A refused start restores each to that state: a prior
/// file keeps its bytes (a refusal before any write touches nothing), and only
/// a file this invocation created is removed. An earlier gap projection or a
/// seam workflow baseline therefore survives a stale-gap, not-ready or
/// dirty-premise refusal and a partial publication failure.
struct GapWorkflowArtifactBackup {
    entries: Vec<(std::path::PathBuf, Option<Vec<u8>>)>,
}

impl GapWorkflowArtifactBackup {
    const ARTIFACTS: [&'static str; 3] = [
        "target/ripr/workflow/before.check-findings.json",
        crate::app::gap_bound_repair::GAP_BOUND_PACKET_ARTIFACT,
        "target/ripr/workflow/attempt-baseline.json",
    ];

    fn capture(root: &Path) -> Self {
        let entries = Self::ARTIFACTS
            .iter()
            .filter_map(|artifact| {
                let path = root.join(artifact);
                match std::fs::read(&path) {
                    Ok(bytes) => Some((path, Some(bytes))),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        Some((path, None))
                    }
                    // Unreadable or not a regular file: not ours to touch.
                    Err(_) => None,
                }
            })
            .collect();
        Self { entries }
    }

    fn restore(self) -> Result<(), String> {
        // Attempt every entry: a failed restore of one artifact must not
        // leave the others unrestored, and no failure may pass silently —
        // the caller promises a refused start leaves prior state intact.
        let mut failures: Vec<String> = Vec::new();
        for (path, prior) in self.entries {
            match prior {
                Some(bytes) => {
                    // Replace, never rewrite in place: an interrupted restore
                    // then leaves the overwritten file or the prior one, not a
                    // truncated copy of the prior evidence.
                    if std::fs::read(&path).ok().as_deref() != Some(bytes.as_slice())
                        && let Err(error) =
                            crate::atomic_file::write(&path, &bytes, "prior workflow artifact")
                    {
                        failures.push(format!("restore {} failed: {error}", path.display()));
                    }
                }
                None => match std::fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        failures.push(format!("restore {} failed: {error}", path.display()));
                    }
                },
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures.join("; "))
        }
    }
}

/// Serialize the shared repair projections across before and after phases,
/// including explicit attempt stores. The per-worktree Git directory is not
/// removed by ordinary workflow cleanup and is distinct for linked worktrees.
/// Never remove this lock file: unlinking a held lock permits a second inode
/// to be locked concurrently.
fn lock_repair_workflow(root: &Path) -> Result<File, String> {
    let git_dir = crate::agent::artifact::git_output(root, &["rev-parse", "--absolute-git-dir"])?;
    let git_dir = Path::new(git_dir.trim());
    let lock_path = git_dir.join("ripr-repair-workflow.lock");
    let lock = crate::output::file_write::open_lock(&lock_path).map_err(|error| {
        format!(
            "create {} failed: {error}; check you can write under the git directory, then rerun",
            lock_path.display()
        )
    })?;
    if let Err(error) = lock.try_lock() {
        if matches!(error, std::fs::TryLockError::WouldBlock) {
            return Err("another repair phase is using the shared workflow artifacts; retry after it finishes".to_string());
        }
        return Err(format!(
            "lock {} failed: {error}; wait for any other ripr repair to finish, then rerun",
            lock_path.display()
        ));
    }
    Ok(lock)
}

/// Serialize before-phase execution and attempt publication per repository.
/// The workflow artifacts under `target/ripr/workflow` are repository-global,
/// so a concurrent before phase could otherwise publish this invocation's
/// copies under its own attempt identity. Acquisition is non-blocking: a
/// concurrent before phase gets a bounded error instead of waiting on the
/// lock. The lock is an OS file-handle lock, so it is released on drop or
/// process exit and cannot go stale.
fn lock_before_repair_attempt(root: &Path) -> Result<File, String> {
    let directory = root.join(crate::app::repair_attempt::REPAIR_ATTEMPT_DIRECTORY);
    std::fs::create_dir_all(&directory).map_err(|error| {
        format!(
            "create {} failed: {error}; check you can write under target/ripr, then rerun",
            directory.display()
        )
    })?;
    let lock_path = directory.join(".before.lock");
    // Refuse a planted symlink or other non-file, and never truncate: the
    // no-follow writer's Windows share mode would turn a held lock into a
    // sharing violation before `try_lock` could name it.
    crate::output::file_write::validate_destination(&lock_path).map_err(|error| {
        format!(
            "create {} failed: {error}; remove that path if it is not a plain file, then rerun",
            lock_path.display()
        )
    })?;
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|error| {
            format!(
                "create {} failed: {error}; check you can write under target/ripr, then rerun",
                lock_path.display()
            )
        })?;
    if let Err(error) = lock.try_lock() {
        if matches!(error, std::fs::TryLockError::WouldBlock) {
            return Err(
                "another before-phase repair attempt is in progress for this repository; retry after it finishes"
                    .to_string(),
            );
        }
        return Err(format!(
            "lock {} failed: {error}; wait for any other ripr repair to finish, then rerun",
            lock_path.display()
        ));
    }
    Ok(lock)
}

fn before_repair_attempt(args: &[String]) -> Result<Option<agent::AgentRepairOptions>, String> {
    if args.get(1).map(String::as_str) != Some("agent")
        || args.get(2).map(String::as_str) != Some("repair")
    {
        return Ok(None);
    }
    match agent::parse_agent_args(&args[2..])? {
        agent::AgentCommand::Repair(mut options)
            if options.phase == agent::AgentRepairPhase::Before =>
        {
            // #8872: this route bypasses the `agent` dispatch, so it resolves
            // the implicit workspace root here; `--root .` opts out.
            commands::resolve_agent_repair_root(&mut options)?;
            Ok(Some(options))
        }
        _ => Ok(None),
    }
}

/// The before-phase disclosure for an attempt whose captured baseline is
/// already ambiguous (#7204): the cage cannot prove the exact worktree state
/// the attempt measures, so the attempt can never earn a compliant verdict.
/// Printed in place of the unqualified "Next: add ..." edit directive, so an
/// ambiguous attempt opens with one coherent route instead of contradictory
/// next steps; the attempt manifest records the same limitation.
fn baseline_ambiguous_disclosure_lines(baseline_path: &Path) -> Vec<String> {
    vec![
        format!(
            "warning: the captured edit-cage baseline for this attempt records `ambiguous: true` ({}); the cage cannot prove the exact worktree state the attempt measures, so its after phase can refuse the attempt as Incomparable with an empty violations list even when the edit stays inside the allowed test surface.",
            baseline_path.display()
        ),
        "the attempt manifest records this limitation. To invest the edit in a scorable attempt instead, resolve the workspace condition that made the baseline ambiguous (a stale target/ state is a common Windows trigger) and run the same --phase before command again from the clean state; continuing with this attempt ends in a terminal refusal either way."
            .to_string(),
    ]
}

/// The before phase's stderr attempt lines (waiting state, manifest path,
/// and the `ripr: attempt next command:` protocol line), printed only when
/// stdout does not already carry the start result (#13803).
fn before_phase_attempt_stderr(
    attempt_id: &str,
    manifest_path: &Path,
    next_command: &str,
    baseline_ambiguous: bool,
    focused_result_requirement: Option<&str>,
) {
    if baseline_ambiguous {
        eprintln!(
            "ripr: repair attempt {attempt_id} is waiting for your test, though its unclear starting state (above) means ripr cannot score this attempt either way; for a scorable attempt, restart from a clean state as described above."
        );
    } else {
        eprintln!("ripr: repair attempt {attempt_id} is waiting for your test");
    }
    eprintln!(
        "{}",
        crate::output::human::terminal_safe(format!(
            "ripr: attempt manifest: {}",
            crate::output::path::human_path(manifest_path)
        ))
    );
    // Human next-step lines teach `ripr continue` for ordinary attempts
    // (#7879). The persisted manifest and JSON continuation keep the
    // advanced `--phase after` spelling.
    // #16164: a proposal attempt's requirement precedes the command naming it.
    if let Some(requirement) = focused_result_requirement {
        eprintln!("ripr: {requirement}");
    }
    let follow_up = crate::agent::human_after_phase_follow_up(next_command);
    eprintln!("ripr: attempt next command: {follow_up}");
    if let Some(form) = crate::output::markdown::powershell_text_variant(&follow_up) {
        eprintln!("ripr: attempt next command (PowerShell): {form}");
    }
}

/// Publish one before attempt and return its success stdout: the exact
/// document the caller prints (or holds, façade-side, until its follow-on
/// card renders). Composing the document without printing keeps one owner
/// for the bytes, so the immediate and deferred routes cannot drift
/// (#7032).
fn persist_before_repair_attempt(
    options: &agent::AgentRepairOptions,
    identity: &crate::app::repair_attempt::BeforeRepairAttemptIdentity,
) -> Result<String, String> {
    let persist_started = Instant::now();
    let root = &options.root;
    let seam_id = options
        .seam_id
        .as_deref()
        .ok_or_else(|| "before-phase repair attempt is missing its seam identity; report this as a ripr bug with the command you ran".to_string())?;
    let workflow_manifest = root.join(WORKFLOW_MANIFEST_ARTIFACT);
    let commands_markdown = root.join(WORKFLOW_COMMANDS_MARKDOWN_ARTIFACT);
    let agent_brief = root.join(WORKFLOW_AGENT_BRIEF_ARTIFACT);
    let before_snapshot = root.join(WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT);
    let agent_packet = if options.gap_id.is_some() {
        root.join(crate::app::gap_bound_repair::GAP_BOUND_PACKET_ARTIFACT)
    } else {
        root.join(WORKFLOW_AGENT_PACKET_ARTIFACT)
    };
    let packet_bytes =
        crate::bounded_input::read_regular_bytes(&agent_packet).map_err(|error| {
            format!(
                "read {} failed: {error}; rerun the before phase to regenerate the packet",
                agent_packet.display()
            )
        })?;
    let packet_text = String::from_utf8(packet_bytes.clone()).map_err(|error| {
        format!(
            "agent packet is not UTF-8: {error}; rerun the before phase to regenerate the packet"
        )
    })?;
    let mut policy =
        crate::app::repair_attempt::edit_cage_policy_from_packet_in(root, &packet_text, seam_id)?;
    crate::app::repair_attempt::include_resolved_explicit_store_operational_write(
        &mut policy,
        root,
        options.store.as_deref(),
        Some(&crate::app::repair_attempt::RepairAttemptId::parse(
            identity.attempt_id(),
        )?),
        crate::app::repair_attempt::RepairAttemptStoreAccess::Open,
    )?;
    // Recheck immediately before baseline capture so ignore-rule drift observed
    // during preparation stops attempt publication.
    crate::edit_cage::check_build_output_precondition(root, &policy).map_err(|error| {
        let rerun = if options.gap_id.is_some() {
            "the same `ripr agent repair --phase before` command".to_string()
        } else {
            format!("`{}`", crate::app::task_first::repair_rerun_command(root, seam_id))
        };
        // #13452: this recheck runs after the before phase already rewrote
        // shared workflow files, so it can never be the clean "nothing was
        // started" refusal the early admission gives: the shared files may
        // already differ from before. Both outcomes are operational failures
        // that say so.
        let detail = crate::app::task_first::build_output_precondition_detail(error);
        format!(
            "{} No repair attempt was started, but shared workflow files under target/ripr/workflow may already have been rewritten.\nnext: once the build directory is Git-ignored and inspectable, rerun {rerun}",
            detail.trim_end()
        )
    })?;
    let edit_cage_baseline = root.join("target/ripr/workflow/attempt-baseline.json");
    crate::app::repair_attempt::write_edit_cage_baseline(root, &edit_cage_baseline, &policy)?;

    // The Python repair-trust binding (#3568, RIPR-SPEC-0176) is verified
    // BEFORE the durable attempt is published: every drift, ambiguity, unsafe
    // surface, or missing authorization fails here, before any edit
    // transaction can begin. The verified record is then staged into the
    // attempt as a digest-pinned artifact. The binding's head pin is passed
    // into the publication transaction, so a HEAD move between preparation
    // and publication refuses before any attempt record exists.
    let binding = match &options.python_repair_trust {
        Some(selection) => Some(crate::app::python_repair_binding::prepare_binding(
            root,
            seam_id,
            &policy,
            &before_snapshot,
            &packet_bytes,
            selection,
            &options.edit_authorization,
        )?),
        None => None,
    };

    // #9103 (RIPR-SPEC-0311): a gap-bound attempt retains the
    // check-findings before snapshot, the packet and the edit-cage baseline
    // only. It has no seam workflow manifest, command sheet or brief, and its
    // snapshot carries its own role so no consumer reads it as a repo-exposure
    // document.
    let gap_binding = match (&options.gap_id, &options.base) {
        // The base commit is read back from the before snapshot the start
        // just wrote, never re-resolved from the caller's ref: a ref that
        // moved between the two reads cannot split the snapshot's base from
        // the manifest's.
        (Some(_), Some(base)) => Some(gap_binding_from_snapshot(
            base,
            &root
                .join("target/ripr/workflow")
                .join(crate::app::gap_bound_repair::GAP_BOUND_BEFORE_SNAPSHOT_FILE),
        )?),
        _ => None,
    };
    let gap_before_snapshot = root
        .join("target/ripr/workflow")
        .join(crate::app::gap_bound_repair::GAP_BOUND_BEFORE_SNAPSHOT_FILE);
    let mut sources = if gap_binding.is_some() {
        vec![
            BeforeArtifactSource {
                role: crate::app::gap_bound_repair::GAP_BOUND_BEFORE_SNAPSHOT_ROLE,
                path: &gap_before_snapshot,
            },
            BeforeArtifactSource {
                role: "agent_packet",
                path: &agent_packet,
            },
            BeforeArtifactSource {
                role: "edit_cage_baseline",
                path: &edit_cage_baseline,
            },
        ]
    } else {
        vec![
            BeforeArtifactSource {
                role: "workflow_manifest",
                path: &workflow_manifest,
            },
            BeforeArtifactSource {
                role: "commands_markdown",
                path: &commands_markdown,
            },
            BeforeArtifactSource {
                role: "agent_brief",
                path: &agent_brief,
            },
            BeforeArtifactSource {
                role: "before_snapshot",
                path: &before_snapshot,
            },
            BeforeArtifactSource {
                role: "agent_packet",
                path: &agent_packet,
            },
            BeforeArtifactSource {
                role: "edit_cage_baseline",
                path: &edit_cage_baseline,
            },
        ]
    };
    if let Some(binding) = &binding {
        sources.push(crate::app::repair_attempt::BeforeArtifactSource {
            role: crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE,
            path: &binding.record_path,
        });
    }
    // #16164: an attempt that follows a new-test proposal finishes only with a
    // focused result, so its published after command names the flag up front
    // instead of letting the first after phase learn it from a refusal. The
    // cage policy derived from this packet is the one proposal authority.
    let next_command_suffix = format!(
        "{}{}",
        binding
            .as_ref()
            .map(|_| crate::agent::PYTHON_REPAIR_AUTHORIZATION_SUFFIX)
            .unwrap_or_default(),
        if policy.new_test_proposal.is_some() {
            crate::app::focused_run::PROPOSAL_FOCUSED_RESULT_FLAG
        } else {
            ""
        }
    );
    let begin_options = crate::app::repair_attempt::BeginRepairAttemptOptions {
        root,
        root_argument: root,
        seam_id,
        sources: &sources,
        expected_repository_head: binding
            .as_ref()
            .map(|binding| binding.verified.head.as_str()),
        // The after phase of a trust-bound attempt always re-verifies the
        // explicit authorization, so the published follow-up must name
        // the required flags with an explicit placeholder identity — the
        // driver never persists a granted authorization.
        next_command_suffix: (!next_command_suffix.is_empty())
            .then_some(next_command_suffix.as_str()),
        store: options.store.as_deref(),
    };
    let result = match gap_binding {
        Some(gap_binding) => {
            crate::app::repair_attempt::begin_gap_bound_repair_attempt_with_identity(
                begin_options,
                identity,
                gap_binding,
            )?
        }
        None => {
            crate::app::repair_attempt::begin_repair_attempt_with_identity(begin_options, identity)?
        }
    };
    // #7204: the staged baseline artifact — read back through the
    // publication result, the same authority that decided the manifest's
    // limitations entry — is the one disclosure source. Narration, the
    // continuation, and the manifest cannot drift apart when the
    // workflow-path capture is replaced between capture and staging.
    let baseline_ambiguous = result.baseline_ambiguous;
    // The persist total stops at publication: everything below is success
    // narration and stdout rendering, and a slow stdout reader must not
    // inflate the persistence measurement (#6917).
    crate::edit_cage::trace_persist_latency("persist_before_attempt", persist_started.elapsed());
    // The before-phase success stdout is one document, printed only after the
    // attempt is published, so a refusal above is never preceded by a success
    // document. With `--json` it is the packet envelope carrying the additive
    // `repair_attempt` continuation (#4329) — attempt id, manifest path,
    // packet path, and the exact `--phase after` command — so a driver that
    // captures only stdout can complete before → edit → after without reading
    // stderr. Without it, the human summary plus the one command a reader of
    // stdout alone needs next.
    let typescript_test_cache_guidance = !baseline_ambiguous
        && options.gap_id.is_some()
        && matches!(
            std::path::Path::new(policy.selected_target.path())
                .extension()
                .and_then(std::ffi::OsStr::to_str),
            Some("ts" | "tsx" | "js" | "jsx" | "mts" | "cts" | "mjs" | "cjs")
        );
    let packet = serde_json::from_str::<serde_json::Value>(&packet_text).ok();
    let first_packet = packet
        .as_ref()
        .and_then(|value| value.pointer("/packets/0"));
    let continuation = crate::output::agent_seam_packets::BeforePhaseAttemptContinuation {
        attempt_id: result.manifest.repair_attempt_id.as_str().to_string(),
        manifest_path: crate::agent::loop_commands::display_path(&result.manifest_path),
        next_command: result.manifest.next_command.clone(),
        packet_path: crate::agent::loop_commands::display_path(&agent_packet),
        baseline_ambiguous,
        typescript_test_cache_guidance,
        focused_test_command: first_packet.and_then(|item| focused_test_command(root, item)),
        declared_cargo_test_target: policy.declared_cargo_test_target,
        // #16186: name the command resolved for the proposed file's own
        // package and target when it can be established.
        focused_result_requirement: policy.new_test_proposal.as_ref().map(|proposal| {
            let resolved = (proposal.kind
                == crate::analysis::new_test_target::NewTestKind::Integration)
                .then(|| crate::app::test_stub::focused_result_run_command(root, &proposal.file))
                .flatten();
            crate::app::focused_run::proposal_focused_result_requirement(
                "This attempt",
                resolved
                    .as_deref()
                    .map(|command| (command, proposal.file.as_str())),
            )
        }),
    };
    if let Some(binding) = &binding {
        eprintln!(
            "ripr: python repair-trust binding staged for selection attempt `{}` (selection digest {})",
            binding.verified.attempt_id, binding.verified.selection_digest
        );
    }
    // #13803: without `--json` the stdout summary already names the target,
    // the one edit surface with its terminality, the packet path, and the
    // one next command. Stderr then keeps only what stdout does not say
    // (progress narration and the redirect warning), so an agent reading
    // both streams sees one copy of the next command instead of two. The
    // gap-bound start keeps its stderr route: its directive (commit the
    // test; closure is checked first) is not in the stdout summary.
    let stdout_owns_start = options.gap_id.is_none()
        && commands::before_phase_stdout_owns_start_result(
            &packet_text,
            options.json,
            &continuation,
        );
    // #7204: an attempt whose captured baseline is already ambiguous can
    // never be scored, so the disclosure comes BEFORE any edit directive and
    // the ambiguous branch replaces the unqualified "Next: add ..." line —
    // one coherent route instead of contradictory next steps.
    if baseline_ambiguous {
        for line in baseline_ambiguous_disclosure_lines(&edit_cage_baseline) {
            eprintln!(
                "{}",
                crate::output::human::terminal_safe(format!("ripr: {line}"))
            );
        }
        // #15902: when unignored untracked files alone exceed the capture
        // budget, say so and name the fix instead of leaving the generic
        // "resolve the workspace condition" text as the only guidance.
        if let Some(cause) = crate::edit_cage::oversized_untracked_cause(root) {
            eprintln!(
                "{}",
                crate::output::human::terminal_safe(format!("ripr: {cause}"))
            );
        }
    } else if options.gap_id.is_some() {
        // #9103: the gap-bound after phase enforces this cage, so the
        // guidance matches the seam-bound one except for the committed test.
        let edit = if first_packet.and_then(existing_python_repair_test).is_some() {
            "strengthen the named existing test in the packet's test file and commit it"
        } else if policy.external_test_file_target {
            // #17030: a Rust test-file cage admits only newly inserted test
            // functions, so "strengthen" an existing test fails the attempt.
            "add one new focused test function to the packet's test file, leave existing tests unchanged, and commit it"
        } else {
            "add or strengthen one focused test in the packet's test file and commit it"
        };
        eprintln!(
            "ripr: repair started. Next: {edit} (leave production code unchanged), then run the command printed below. The after phase checks closure first: a gap that does not read exposed is refused and the attempt stays retryable; once the gap reads exposed, the attempt fails if any file outside that test file changed."
        );
    } else if stdout_owns_start {
        // The stdout summary carries this seam route's edit directive.
    } else if policy.inline_test_module_target {
        // #5210: the cage admits only new test functions inserted into the
        // target's inline test module, so "strengthen" an existing test, or
        // any other byte of the production file, would fail the attempt.
        eprintln!(
            "ripr: repair started. Next: add one new focused test function inside the existing `#[cfg(test)]` module of {} (leave production code, the module declaration, and existing tests unchanged), then run the command printed below. Any other edit fails the attempt.",
            crate::terminal_text::single_line(policy.selected_target.path())
        );
    } else if policy.external_test_file_target {
        // #17030: the external Rust test-file cage admits only a pure
        // insertion of new test functions (#8710).
        eprintln!(
            "ripr: repair started. Next: add one new focused test function to {} (leave production code and existing tests unchanged), then run the command printed below. Any other edit fails the attempt.",
            crate::terminal_text::single_line(policy.selected_target.path())
        );
    } else {
        eprintln!(
            "ripr: repair started. Next: add or strengthen one focused test (leave production code unchanged), then run the command printed below. Editing any file outside that test file fails the attempt."
        );
    }
    let packet_location = if options.gap_id.is_some() {
        crate::app::gap_bound_repair::GAP_BOUND_PACKET_ARTIFACT
    } else {
        "target/ripr/workflow/agent-packet.json"
    };
    let redirect_guidance = "ripr: write this command's output outside the repo to avoid counting a log as an edit. Only the before phase supports redirecting under target/ripr/. For `ripr continue`, keep stdout and stderr outside the repo. For example, from the repository root, use fresh files in its parent (`> ../ripr-continue.out 2> ../ripr-continue.err`).";
    if stdout_owns_start {
        // The stdout summary already names the packet path.
        eprintln!("{redirect_guidance}");
    } else {
        eprintln!("{redirect_guidance} The packet is already at {packet_location}.");
        // With `--json` (or an unreadable or ambiguous summary) stderr keeps
        // the protocol-bearing attempt lines; otherwise stdout's
        // `Next, after the test edit:` line is the one copy, and the
        // manifest stays reachable through `ripr agent status`.
        before_phase_attempt_stderr(
            result.manifest.repair_attempt_id.as_str(),
            &result.manifest_path,
            &result.manifest.next_command,
            baseline_ambiguous,
            continuation.focused_result_requirement.as_deref(),
        );
    }
    // The stdout document owns its trailer: the after-edit directive, or the
    // #7204 ambiguity warning and clean-state restart for an unscorable
    // attempt.
    commands::before_phase_stdout(
        &packet_text,
        &crate::output::path::human_path(&agent_packet),
        options.json,
        &continuation,
    )
}

/// The existing Python test selected by the gap packet's repair route.
fn existing_python_repair_test(item: &serde_json::Value) -> Option<&str> {
    if item.get("language")?.as_str()? != "python"
        || item.pointer("/repair_route/route_kind")?.as_str()? != "StrengthenExistingTest"
    {
        return None;
    }
    let name = item.pointer("/recommended_test/name")?.as_str()?.trim();
    (!name.is_empty()).then_some(name)
}

/// The exact native command for the packet's suggested Rust test (#14320),
/// read from the first packet's `recommended_test`. `None` when the packet
/// names no file or test name, or no exact command can be established.
fn focused_test_command(root: &std::path::Path, item: &serde_json::Value) -> Option<String> {
    let test = item.get("recommended_test")?;
    // The packet spells the file as stable path text; the manifest lookup
    // compares native names (`spec/discount%.rs`, not `spec/discount%25.rs`).
    let file = crate::analysis::decode_stable_path_text(test.get("file")?.as_str()?);
    let name = test.get("name")?.as_str()?;
    crate::app::test_stub::focused_test_run_command(root, file.to_str()?, name)
}

#[cfg(test)]
mod tests;
