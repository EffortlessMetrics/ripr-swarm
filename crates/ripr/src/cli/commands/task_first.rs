//! Task-first repair façade (#6305): `ripr repair`, `ripr continue`, and
//! `ripr status`.
//!
//! This is the CLI adapter layer only. Selection decisions live in
//! `crate::app::task_first`, the before/after/status execution in the shared
//! agent-route services, and rendering in the shared status/card/next-action
//! renderers. This module owns argument parsing, outcome dispatch, and the
//! three help bodies. `ripr agent repair` and `ripr agent status` stay
//! available as the advanced spellings of the same services.

use std::path::PathBuf;

use crate::app::task_first::{
    ContinueSelection, RepairRefusalCode, RepairStartDecision, RepairSubject, resolve_repair_start,
    resolve_repair_subject, select_continue_attempt,
};
use crate::cli::CommandError;
use crate::cli::agent::{
    AgentCardOptions, AgentRepairOptions, AgentRepairPhase, AgentStatusOptions,
};
use crate::cli::commands_context::ensure_command_root;
use crate::cli::help;
use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::unknown_argument;

pub(in crate::cli) const REPAIR_HELP: &str = r#"Start a repair attempt from a Rust gap, or select a gap to repair.

Usage: ripr repair [<item>] [--root PATH] [--base REF] [--json] [--quiet]

Options:
  --root PATH      Workspace root. Defaults to the current directory, then
                   walks up to the enclosing workspace or package, or the git
                   top level; `--root .` pins this directory.
  --base REF       Diff base used to find the lines you changed, as in
                   `ripr check --base`. Without it, repair infers the base
                   the way `ripr check` does. Only for a start ripr picks;
                   not allowed with an item.
  --json           Print the repair packet JSON, including
                   `repair_attempt.attempt_id`, instead of the summary and
                   card. A repeated start prints the existing attempt's
                   status JSON. A refusal keeps its stderr prose and exit
                   code and prints the `cli_refusal` JSON document on
                   stdout with its reason `code` and `disposition`. An
                   unknown flag prints that document beside its exit 2
                   stderr prose.
  --quiet          Drop the start's progress narration and `wrote <path>`
                   lines from stderr. Refusal prose, the attempt id, the
                   next command and the warning to write output outside the
                   repo stay. `RIPR_QUIET` (any value except empty, `0` or
                   `false`) does the same.

Without an item, repair starts only when exactly one repair-eligible gap
is visible under the selected root. Several eligible gaps print a bounded
selection list with a retry command instead of selecting one implicitly;
no eligible gap prints the honest setup or limitation action. With an
item — a gap ID, a `ripr check` finding ID (`probe:` / `repo-probe:`), a
canonical gap ID, or a `file:line` location naming exactly one
repair-eligible gap — repair starts the before phase for that exact
subject. A cross-namespace ID the current gaps no longer map refuses with
the recovery route instead of guessing a gap. For a Python or TypeScript
diff gap, use the gap-bound start printed by `ripr check`, when offered;
this command does not reuse that check's diff or base.

Run from a workspace member, a `file:line` item is bound to that member and
is refused (fail closed) when a workspace-root file with the same path suffix
exists, even if the root has no finding there; use `--root .` or a gap or
gap ID instead.

A successful start prints the before-phase summary and the compact repair
card for the gap. If the card cannot render after the start published,
repair refuses with exit 3 and empty stdout, naming the retained attempt
and its recovery instead of printing a partial success. Repair never edits
source files and never runs project verification; make the focused test
edit, then run `ripr continue`.

This is the ordinary route into the repair transaction. The advanced
spelling `ripr agent repair --seam-id ID --phase before` runs the same
before phase with explicit phase vocabulary."#;

pub(in crate::cli) const CONTINUE_HELP: &str = r#"After the test edit, check whether it closed the gap.

Run this after `ripr repair` has named a gap (changed behavior no current test
appears to check) and you have edited the focused test it pointed at. ripr
re-reads your tests, compares the evidence with what it recorded when the
repair started, and writes a receipt: a JSON record of the before and after
result. ripr does not run your tests and never edits your source or test files.

Usage: ripr continue [--attempt ID] [--root PATH] [--json] [--quiet]

Options:
  --attempt ID     Continue this repair attempt. Without it, continue runs
                   only when exactly one current attempt exists under the
                   root; with several it lists them with a retry command
                   and picks none.
  --root PATH      Workspace root. Defaults to the current directory, then
                   walks up to the enclosing workspace or package, or the git
                   top level; `--root .` pins this directory.
  --json           Print the result as JSON, or the attempt's status JSON
                   when it is already complete. A refusal or failure inside
                   the check also prints its JSON document on stdout
                   (`repair_after_refusal`, `repair_after_failure`, or the
                   verify document) beside the stderr prose and the same
                   exit code. Refusals that stop before the check (no
                   current attempt, several attempts, an ended attempt, a
                   blocked baseline, an unanchored root) print the
                   `cli_refusal` JSON document with their reason `code`
                   and `disposition`; operational errors before the verify
                   step keep stdout empty. An unknown flag or stray
                   argument prints the `cli_refusal` JSON document on
                   stdout beside its exit 2 stderr prose.
  --quiet          Drop progress lines and `wrote <path>` lines from stderr.
                   Refusals and the result stay. `RIPR_QUIET` does the same.

What it checks, in order:
  1. Nothing moved underneath: HEAD and the analysis inputs still match the
     start of the attempt.
  2. Only the test file (or inline test module) the repair allowed changed.
  3. Whether the static evidence now shows a test that would notice the
     changed behavior being wrong. The receipt records the answer.
A moved HEAD, changed analysis input, or refused verification stops with a
named refusal and the command to restart or recover.

An attempt that is already confirmed complete prints its status and exits 0
without running again. One that ended without a receipt (stale, failed, or
incomparable), or finished without a receipt that confirms it (unissued,
unavailable, or compatibility-only), prints its state and exits 3; no
completion is claimed.

Exit status:
  0  the check ran and wrote its result, or the attempt was already complete
  2  usage or operational error, or the edit check rejected the attempt:
     files outside the allowed test changed, HEAD moved, or the files could
     not be compared (that attempt is over; start again with `ripr repair`)
  3  a named refusal, such as no edit yet (make it and rerun); for a coded
     refusal, stderr ends with `ripr: refusal code=<code> disposition=<disposition>`

The advanced spelling `ripr agent repair --attempt ID --phase after` runs the
same step."#;

pub(in crate::cli) const STATUS_HELP: &str = r#"Show where the current repair stands and what to run next.

Usage: ripr status [--attempt ID] [--root PATH] [--json] [--quiet]

Options:
  --attempt ID     Select exactly one repair attempt by ID and report its
                   typed state, currentness posture, and one exact next or
                   recovery action. Without it, status lists every attempt in
                   the store and selects a next command only when that choice
                   is unambiguous.
  --root PATH      Workspace root. Defaults to the current directory, then
                   walks up to the enclosing workspace or package, or the git
                   top level; `--root .` pins this directory.
  --json           Emit the machine-readable status report. Human Markdown is the default.
  --quiet          Accepted for uniformity with `repair` and `continue`;
                   status writes no progress or `wrote` lines.

Status projects the repair-attempt state with its canonical next action.
Human and JSON forms derive from one semantic state. The command is
read-only: it never finishes, restarts, rewrites, or deletes an attempt.

This is the ordinary route to repair state. The advanced spelling
`ripr agent status` reports the same state with explicit agent vocabulary."#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RepairFacadeOptions {
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8767).
    pub(super) root_explicit: bool,
    pub(super) item: Option<String>,
    /// `--base`: the diff base for scoping an automatic start, as in
    /// `ripr check --base` (#11246). `None` infers it the way check does.
    pub(super) base: Option<String>,
    /// `--json` (#11584): print the packet JSON (or the resumed attempt's
    /// status JSON) instead of the summary and card.
    pub(super) json: bool,
    /// `--quiet` (#11598): drop the start's progress narration and `wrote`
    /// lines; refusal prose and the result lines stay.
    pub(super) quiet: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ContinueFacadeOptions {
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8767).
    pub(super) root_explicit: bool,
    pub(super) attempt_id: Option<String>,
    /// `--json` (#11584), as for `repair`.
    pub(super) json: bool,
    /// `--quiet` (#11598), as for `repair`.
    pub(super) quiet: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StatusFacadeOptions {
    pub(super) root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8767).
    pub(super) root_explicit: bool,
    pub(super) attempt_id: Option<String>,
    pub(super) json: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RepairFacadeCommand {
    Help,
    Repair(RepairFacadeOptions),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ContinueFacadeCommand {
    Help,
    Continue(ContinueFacadeOptions),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum StatusFacadeCommand {
    Help,
    Status(StatusFacadeOptions),
}

pub(super) fn parse_repair_args(args: &[String]) -> Result<RepairFacadeCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(RepairFacadeCommand::Help);
    }
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut item: Option<String> = None;
    let mut base: Option<String> = None;
    let mut json = false;
    let mut quiet = false;
    let mut index = 0usize;
    while index < args.len() {
        match args[index].as_str() {
            "--root" => {
                index += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, index, "--root")?,
                    "repair",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--json" => json = true,
            "--quiet" => quiet = true,
            "--base" => {
                index += 1;
                let value = expect_value(args, index, "--base")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--base",
                        "repair requires a non-empty --base; pass a git ref right after --base",
                    ));
                }
                base = Some(value.to_string());
            }
            other if other.starts_with('-') => {
                return Err(unknown_argument("repair", other));
            }
            other => {
                if other.trim().is_empty() {
                    return Err(
                        "repair requires a non-empty item; pass the finding or seam ID to repair"
                            .to_string(),
                    );
                }
                if item.is_some() {
                    return Err(format!(
                        "repair accepts one item at most; already selected `{}`",
                        item.as_deref().unwrap_or_default()
                    ));
                }
                item = Some(other.to_string());
            }
        }
        index += 1;
    }
    if item.is_some() && base.is_some() {
        return Err(
            "repair --base only scopes an automatic start; drop `--base` when naming an item"
                .to_string(),
        );
    }
    Ok(RepairFacadeCommand::Repair(RepairFacadeOptions {
        root,
        root_explicit,
        item,
        base,
        json,
        quiet,
    }))
}

pub(super) fn parse_continue_args(args: &[String]) -> Result<ContinueFacadeCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(ContinueFacadeCommand::Help);
    }
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut attempt_id: Option<String> = None;
    let mut json = false;
    let mut quiet = false;
    let mut index = 0usize;
    while index < args.len() {
        match args[index].as_str() {
            "--root" => {
                index += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, index, "--root")?,
                    "continue",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--json" => json = true,
            "--quiet" => quiet = true,
            "--attempt" => {
                index += 1;
                let value = expect_value(args, index, "--attempt")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--attempt",
                        "continue --attempt requires a non-empty ID; pass a value right after --attempt",
                    ));
                }
                attempt_id = Some(value.to_string());
            }
            other => return Err(unknown_argument("continue", other)),
        }
        index += 1;
    }
    Ok(ContinueFacadeCommand::Continue(ContinueFacadeOptions {
        root,
        root_explicit,
        attempt_id,
        json,
        quiet,
    }))
}

pub(super) fn parse_status_args(args: &[String]) -> Result<StatusFacadeCommand, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(StatusFacadeCommand::Help);
    }
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut attempt_id: Option<String> = None;
    let mut json = false;
    let mut index = 0usize;
    while index < args.len() {
        match args[index].as_str() {
            "--root" => {
                index += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, index, "--root")?,
                    "status",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--attempt" => {
                index += 1;
                let value = expect_value(args, index, "--attempt")?;
                if value.trim().is_empty() {
                    return Err(crate::cli::usage_refusal::empty_value(
                        "--attempt",
                        "status --attempt requires a non-empty ID; pass a value right after --attempt",
                    ));
                }
                attempt_id = Some(value.to_string());
            }
            "--json" => json = true,
            // #11598: status writes no progress and no `wrote` lines, so the
            // flag changes nothing; it is accepted so `--quiet` is uniform
            // across the task-first commands.
            "--quiet" => {}
            other => return Err(unknown_argument("status", other)),
        }
        index += 1;
    }
    Ok(StatusFacadeCommand::Status(StatusFacadeOptions {
        root,
        root_explicit,
        attempt_id,
        json,
    }))
}

pub(in crate::cli) fn repair(args: &[String]) -> Result<(), CommandError> {
    match parse_repair_args(args).map_err(CommandError::from)? {
        RepairFacadeCommand::Help => {
            println!("{}", help::render_command_help(REPAIR_HELP, &[]));
            Ok(())
        }
        RepairFacadeCommand::Repair(options) => run_facade_repair(options),
    }
}

pub(in crate::cli) fn continue_repair(args: &[String]) -> Result<(), CommandError> {
    match parse_continue_args(args).map_err(CommandError::from)? {
        ContinueFacadeCommand::Help => {
            println!("{}", help::render_command_help(CONTINUE_HELP, &[]));
            Ok(())
        }
        ContinueFacadeCommand::Continue(options) => run_facade_continue(options),
    }
}

pub(in crate::cli) fn status(args: &[String]) -> Result<(), CommandError> {
    match parse_status_args(args).map_err(CommandError::from)? {
        StatusFacadeCommand::Help => {
            println!("{}", help::render_command_help(STATUS_HELP, &[]));
            Ok(())
        }
        StatusFacadeCommand::Status(options) => run_facade_status(options),
    }
}

/// A façade decision (exit 3) carrying its typed reason code: the code line
/// follows the unchanged prose, so the first line stays plain words (#11597,
/// #12193).
///
/// Under `--json` the same refusal is also the `cli_refusal` document on
/// stdout, with the code and its disposition as fields (#14931); the
/// boundary writes it only when this decision is the error that escaped.
fn typed_decision(code: RepairRefusalCode, message: String) -> CommandError {
    crate::cli::usage_refusal::note_typed_refusal(code, message.trim_end());
    CommandError::Decision(code.message_with_stderr_line(&message))
}

/// [`typed_decision`] for a refusal whose prose names one next command the
/// caller composed from the bound root; the document carries it as `next`
/// (#15260).
fn typed_decision_with_next(code: RepairRefusalCode, message: String, next: &str) -> CommandError {
    crate::cli::usage_refusal::note_typed_refusal_with_next(code, message.trim_end(), next);
    CommandError::Decision(code.message_with_stderr_line(&message))
}

/// [`typed_decision`] for a selection refusal: the document also carries the
/// choice commands the caller composed from the typed ids it just listed on
/// stderr (#14980).
fn typed_choice_decision(
    code: RepairRefusalCode,
    message: String,
    choices: crate::output::refusal::RefusalChoices,
) -> CommandError {
    crate::cli::usage_refusal::note_typed_refusal_with_choices(
        code,
        message.trim_end(),
        Some(choices),
    );
    CommandError::Decision(code.message_with_stderr_line(&message))
}

fn run_facade_repair(mut options: RepairFacadeOptions) -> Result<(), CommandError> {
    // #8767: same implicit root `ripr check` uses; `--root .` opts out.
    // #12417: where no project anchors the directory the gate refuses instead
    // of retaining it, so the selector never reads an unrelated tree.
    let prefix = super::check::resolve_implicit_command_root_refusing(
        &mut options.root,
        options.root_explicit,
    )
    .map_err(|message| typed_decision(RepairRefusalCode::UnanchoredRoot, message))?;
    ensure_command_root(&options.root, "repair")?;
    // #15488: a repair attempt starts only at the exact Git top-level, so a
    // start decided under a subdirectory root would refuse at the before
    // phase. Refuse here, before the selector reads or writes anything,
    // with the cage's own reason. (The app-level selector stays usable on
    // non-attempt roots; this façade is where a start becomes an attempt.)
    if let Some(refusal) = crate::edit_cage::subdirectory_attempt_root_refusal(&options.root) {
        return Err(typed_decision(
            RepairRefusalCode::SubdirectoryRoot,
            format!("repair start refused: {refusal}; rerun `ripr repair` from the Git top-level"),
        ));
    }
    let mut unscoped: Option<UnscopedSelection> = None;
    let seam_id = match options.item.as_deref() {
        Some(item) => {
            let item =
                super::check::bind_member_selector_item(prefix.as_deref(), &options.root, item)?;
            match resolve_repair_subject(&options.root, &item).map_err(CommandError::from)? {
                RepairSubject::Seam(seam_id) => seam_id,
                RepairSubject::Decision(code, message) => {
                    return Err(typed_decision(code, message));
                }
            }
        }
        None => {
            let resolved = resolve_repair_start(&options.root, options.base.as_deref())
                .map_err(CommandError::from)?;
            // #13701: a start or menu chosen with no readable change says it is
            // not narrowed to the change and names the `--base` rerun.
            let bound = crate::agent::loop_commands::bound_root(&options.root.to_string_lossy());
            unscoped = resolved.unscoped_note.map(|note| UnscopedSelection {
                note,
                base_command: crate::app::task_first::unscoped_base_command(&bound),
            });
            match resolved.decision {
                RepairStartDecision::Start { seam_id } => {
                    if let Some(unscoped) = &unscoped {
                        eprintln!("{}", unscoped.human_line());
                    }
                    seam_id
                }
                RepairStartDecision::NoEligible {
                    total_seams,
                    change,
                    reasons,
                    reasons_total,
                } => {
                    // A deliberate named outcome, not a failure: the honest
                    // setup/limitation message on stderr, stdout empty.
                    return Err(typed_decision(
                        RepairRefusalCode::NoEligibleSeam,
                        no_eligible_seam_message(
                            &options.root,
                            options.base.as_deref(),
                            change,
                            total_seams,
                            resolved.zero_seam_check,
                            &reasons,
                            reasons_total,
                        ),
                    ));
                }
                RepairStartDecision::Action(action, candidates) => {
                    // A deliberate named outcome, not a failure: stderr, stdout
                    // empty (`cmd:repair` declares an empty-stdout refusal),
                    // decision exit code.
                    let selection_total = match action.stop() {
                        Some(crate::domain::NextActionStop::SelectItem { total, .. }) => {
                            Some(*total)
                        }
                        _ => None,
                    };
                    // #13701: the human menu leads with the unscoped note; under
                    // `--json` the `cli_refusal` message carries it instead, the
                    // way a no-eligible refusal's message carries it, and the
                    // boundary echoes that message on stderr, so it is said once.
                    let json_note = match (&unscoped, options.json) {
                        (Some(unscoped), true) => format!("; {}", unscoped.human_line()),
                        (Some(unscoped), false) => {
                            eprintln!("{}", unscoped.human_line());
                            String::new()
                        }
                        (None, _) => String::new(),
                    };
                    if let (Some(total), false) = (selection_total, candidates.is_empty()) {
                        // #10978 / #11111: a selection is told in plain words:
                        // where each change is, what a test must check for it,
                        // and the exact command that starts it. The typed stop
                        // ids and count are carried by those commands and the
                        // stated total, so the internal block is not repeated.
                        eprint!(
                            "{}",
                            crate::app::task_first::render_repair_choice(
                                &candidates,
                                total,
                                &bound
                            )
                        );
                        return Err(typed_choice_decision(
                            RepairRefusalCode::SeveralEligibleSeams,
                            format!("no repair started; run one of the commands above{json_note}"),
                            crate::app::task_first::repair_choice_items(&candidates, total),
                        ));
                    }
                    eprint!(
                        "{}",
                        crate::output::next_action::render_next_action_human_at_root(
                            &action,
                            &options.root
                        )
                    );
                    if action.action_class() == crate::domain::NextActionClass::ChooseItem {
                        print_retry_line(&format!(
                            "ripr repair {} --root {}",
                            crate::output::next_action::SELECT_ITEM_RETRY_PLACEHOLDER,
                            crate::agent::loop_commands::shell_arg(&bound)
                        ));
                    }
                    return Err(typed_decision(
                        RepairRefusalCode::RepairNeedsItem,
                        format!("repair selected no seam; rerun with an explicit item{json_note}"),
                    ));
                }
            }
        }
    };
    // A repeated start (a retried or context-lost agent re-running the
    // printed command) resumes the attempt already awaiting its edit at
    // this HEAD instead of preparing a duplicate that would make
    // `ripr continue` ambiguous (#8742).
    if let Some(existing) =
        crate::app::task_first::reusable_awaiting_attempt(&options.root, &seam_id)
    {
        return resume_awaiting_attempt(
            &options.root,
            &seam_id,
            &existing,
            options.json,
            unscoped.as_ref(),
        );
    }
    // The start's stdout is held until the handoff card renders too: a
    // card failure after publication is an untyped decision that writes no
    // `cli_refusal` document, so it must leave stdout empty — a refusal
    // preceded by a success document would hand an orchestrator
    // success-shaped output on a retry that already started (#7032).
    let (attempt_id, before_stdout) =
        crate::cli::drive_before_phase_deferring_stdout(facade_before_options(
            &options.root,
            &seam_id,
            options.base.as_deref(),
            options.json,
            options.quiet,
        ))?;
    // `--json` (#11584): the packet envelope with `repair_attempt` is the
    // whole document; the human card is not appended to it.
    if options.json {
        let document = with_repair_start_scope(before_stdout, unscoped.as_ref()).map_err(
            |error| {
                // The attempt is already published: name it and its recovery,
                // and leave stdout empty (#7032).
                CommandError::Decision(format!(
                    "repair started attempt `{attempt_id}` for gap `{seam_id}`, but its JSON document could not be completed: {error}. The attempt awaits its edit; inspect it with `ripr status --attempt {attempt_id} --root {root} --json`, or continue after editing with `ripr continue --attempt {attempt_id} --root {root}`",
                    root = crate::agent::loop_commands::shell_arg(
                        &crate::agent::loop_commands::bound_root(&options.root.to_string_lossy())
                    ),
                ))
            },
        )?;
        print!("{document}");
        return Ok(());
    }
    // The compact handoff renders through the same card service the
    // advanced route serves. The attempt is already published here, so a
    // card failure must name the started attempt and its recovery
    // instead of implying no attempt exists.
    let card_stdout = super::agent_card::agent_card_stdout_after_start(
        AgentCardOptions {
            root: options.root.clone(),
            root_explicit: true,
            seam_id: seam_id.clone(),
            json: false,
        },
        &before_stdout,
    )
    .map_err(|error| {
        // The held start summary is the only copy of the edit target, cage
        // and next command on this route (#13803 dropped the stderr copies),
        // so a card failure moves it to stderr; stdout stays empty (#7032).
        eprint!("{before_stdout}");
        CommandError::Decision(crate::app::task_first::card_after_publish_message(
            &attempt_id,
            &seam_id,
            &crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
                &options.root.to_string_lossy(),
            )),
            error.message(),
        ))
    })?;
    print!("{before_stdout}");
    print!("{card_stdout}");
    Ok(())
}

/// Why a bare `ripr repair` start or menu is not narrowed to the change
/// (#13701), and the `--base` rerun that would narrow it.
struct UnscopedSelection {
    note: String,
    base_command: String,
}

impl UnscopedSelection {
    /// The note, which already says to pass `--base <ref>` (or to check the
    /// named one), with the rerun given once as its example.
    fn human_line(&self) -> String {
        format!("{} (for example `{}`)", self.note, self.base_command)
    }
}

/// A `--json` start or resume document, with the additive
/// `repair_start_scope` block when the selection was not narrowed (#13701).
fn with_repair_start_scope(
    document: String,
    unscoped: Option<&UnscopedSelection>,
) -> Result<String, String> {
    match unscoped {
        Some(unscoped) => crate::output::agent_seam_packets::render_repair_start_scope_stdout(
            &document,
            &unscoped.note,
            &unscoped.base_command,
        ),
        None => Ok(document),
    }
}

/// Report the attempt a repeated `ripr repair` resumed (#8742): the same
/// narration the before phase ends with, naming the existing attempt, then
/// the same handoff card. Nothing is written.
fn resume_awaiting_attempt(
    root: &std::path::Path,
    seam_id: &str,
    existing: &crate::app::task_first::ReusableAttempt,
    json: bool,
    unscoped: Option<&UnscopedSelection>,
) -> Result<(), CommandError> {
    if json {
        // The existing attempt's typed status document, from the same
        // projection `ripr status --attempt <id> --json` prints (#11584).
        let attempt_id =
            crate::app::repair_attempt::RepairAttemptId::parse(existing.attempt_id.clone())
                .map_err(|error| CommandError::Decision(format!("repair attempt id: {error}")))?;
        let report =
            crate::app::agent_status::build_agent_attempt_status(root, root, None, &attempt_id)
                .map_err(CommandError::Decision)?;
        let rendered = crate::app::agent_status::render_agent_attempt_status_json(&report)
            .map_err(CommandError::Decision)?;
        // #13701: the resumed start is the same unscoped selection, so its
        // document carries the same block the first start's did.
        let rendered =
            with_repair_start_scope(rendered, unscoped).map_err(CommandError::Decision)?;
        eprintln!(
            "ripr: repair attempt {} for gap `{seam_id}` is already awaiting the focused test edit at this HEAD; no second attempt was started",
            existing.attempt_id
        );
        print!("{rendered}");
        return Ok(());
    }
    let follow_up = crate::agent::human_after_phase_follow_up(&existing.next_command);
    let card_stdout = super::agent_card::agent_card_stdout(AgentCardOptions {
        root: root.to_path_buf(),
        root_explicit: true,
        seam_id: seam_id.to_string(),
        json: false,
    })
    .map_err(|error| {
        CommandError::Decision(format!(
            "repair attempt `{}` for gap `{seam_id}` is already awaiting the focused test edit, but the handoff card is unavailable: {}; continue after editing with `{follow_up}`",
            existing.attempt_id,
            error.message()
        ))
    })?;
    eprintln!(
        "ripr: repair attempt {} for gap `{seam_id}` is already awaiting the focused test edit at this HEAD; no second attempt was started",
        existing.attempt_id
    );
    eprintln!("ripr: attempt next command: {follow_up}");
    if let Some(form) = crate::output::markdown::powershell_text_variant(&follow_up) {
        eprintln!("ripr: attempt next command (PowerShell): {form}");
    }
    print!("{card_stdout}");
    Ok(())
}

fn facade_before_options(
    root: &std::path::Path,
    seam_id: &str,
    base: Option<&str>,
    json: bool,
    quiet: bool,
) -> AgentRepairOptions {
    AgentRepairOptions {
        root: root.to_path_buf(),
        root_explicit: true,
        seam_id: Some(seam_id.to_string()),
        gap_id: None,
        base: base.map(str::to_owned),
        attempt_id: None,
        phase: AgentRepairPhase::Before,
        python_repair_trust: None,
        edit_authorization: crate::app::python_repair_binding::EditAuthorization {
            authorized: false,
            authority: None,
        },
        verify_authorization: crate::app::python_repair_verification::VerifyAuthorization {
            authorized: false,
            authority: None,
        },
        verify_rollback: false,
        test_result: None,
        store: None,
        json,
        quiet,
        facade_start: true,
    }
}

fn run_facade_continue(mut options: ContinueFacadeOptions) -> Result<(), CommandError> {
    // #8767: same implicit root `ripr check` uses; `--root .` opts out.
    // #12417: where no project anchors the directory the gate refuses before
    // the attempt lookup or the repair-start explanation can read the tree.
    super::check::resolve_implicit_command_root_refusing(&mut options.root, options.root_explicit)
        .map_err(|message| typed_decision(RepairRefusalCode::UnanchoredRoot, message))?;
    ensure_command_root(&options.root, "continue")?;
    match select_continue_attempt(&options.root, options.attempt_id.as_deref()).map_err(
        |error| {
            CommandError::from(super::agent::repair_attempt_input_error(
                &options.root,
                None,
                options.attempt_id.as_deref(),
                error,
            ))
        },
    )? {
        ContinueSelection::Proceed { attempt_id } => super::agent::run_agent_repair_with_identity(
            AgentRepairOptions {
                root: options.root,
                root_explicit: true,
                seam_id: None,
                gap_id: None,
                base: None,
                attempt_id: Some(attempt_id.as_str().to_string()),
                phase: AgentRepairPhase::After,
                python_repair_trust: None,
                edit_authorization: crate::app::python_repair_binding::EditAuthorization {
                    authorized: false,
                    authority: None,
                },
                verify_authorization: crate::app::python_repair_verification::VerifyAuthorization {
                    authorized: false,
                    authority: None,
                },
                verify_rollback: false,
                test_result: None,
                store: None,
                json: options.json,
                quiet: options.quiet,
                facade_start: false,
            },
            None,
        ),
        ContinueSelection::AlreadyComplete { report } => {
            if options.json {
                let rendered = crate::app::agent_status::render_agent_attempt_status_json(&report)
                    .map_err(CommandError::Failure)?;
                print!("{rendered}");
            } else {
                // A short summary, not the whole status page (#15282 item 7):
                // `ripr status --attempt` keeps the full page.
                let root = crate::agent::loop_commands::shell_arg(
                    &crate::agent::loop_commands::bound_root(&options.root.to_string_lossy()),
                );
                print!(
                    "{}",
                    crate::app::agent_status::complete_summary::render_already_complete_summary(
                        &report, &root
                    )
                );
            }
            eprintln!(
                "ripr: repair attempt `{}` is already complete ({}); no new attempt was created",
                report.attempt.attempt_id, report.attempt.status_class
            );
            Ok(())
        }
        ContinueSelection::EndedUnsuccessfully { report } => {
            // The facts print like status but on stderr: this arm is a
            // typed refusal: under `--json` stdout carries only the
            // `cli_refusal` document (#14931; `cmd:continue` declares
            // `EXIT_TYPED_REFUSAL_JSON_OPTIONAL_STDOUT`), while stderr
            // carries both the state and the refusal.
            // A stale, failed, or incomparable attempt ended without a
            // receipt, so exit 3 and no completion claim.
            eprint!(
                "{}",
                crate::app::agent_status::render_agent_attempt_status_markdown(&report)
            );
            let root = crate::agent::loop_commands::shell_arg(
                &crate::agent::loop_commands::bound_root(&options.root.to_string_lossy()),
            );
            Err(typed_decision(
                RepairRefusalCode::AttemptEndedWithoutReceipt,
                format!(
                    "repair attempt `{}` ended {} without a receipt; no completion is claimed. Inspect: `ripr status --attempt {} --root {root}`; {}",
                    report.attempt.attempt_id,
                    report.attempt.status_class,
                    report.attempt.attempt_id,
                    start_fresh_clause(
                        &options.root,
                        &root,
                        report.attempt.seam_id.as_deref(),
                        &format!("start fresh: `ripr repair --root {root}`")
                    )
                ),
            ))
        }
        ContinueSelection::EndedUnconfirmed { report } => {
            // The after phase committed, but the status authority's
            // fail-closed projection cannot confirm a compliant receipt
            // (unissued, unbound, unavailable, or compatibility-only).
            // Like the unsuccessful arm, the facts print on stderr while
            // this selection-arm refusal's stdout is only the `cli_refusal`
            // document under `--json` (#14931), exit 3, no completion
            // claim: a `ready_to_finish` manifest alone is not one.
            eprint!(
                "{}",
                crate::app::agent_status::render_agent_attempt_status_markdown(&report)
            );
            let root = crate::agent::loop_commands::shell_arg(
                &crate::agent::loop_commands::bound_root(&options.root.to_string_lossy()),
            );
            Err(typed_decision(
                RepairRefusalCode::AttemptCompletionUnconfirmed,
                format!(
                    "repair attempt `{}` ended `{}` without confirming completion; no completion is claimed. Inspect: `ripr status --attempt {} --root {root}`; {}",
                    report.attempt.attempt_id,
                    report.attempt.status_class,
                    report.attempt.attempt_id,
                    start_fresh_clause(
                        &options.root,
                        &root,
                        report.attempt.seam_id.as_deref(),
                        &format!("start fresh when appropriate: `ripr repair --root {root}`")
                    )
                ),
            ))
        }
        ContinueSelection::BaselineBlocked { reports, total } => {
            // Readiness is the shared status reading; observing it never
            // rewrites state or invokes the advanced after authority.
            for report in &reports {
                eprint!(
                    "{}",
                    crate::app::agent_status::render_agent_attempt_status_markdown(report)
                );
            }
            if total > reports.len() {
                let root = crate::agent::loop_commands::shell_arg(
                    &crate::agent::loop_commands::bound_root(&options.root.to_string_lossy()),
                );
                eprintln!(
                    "ripr: {} additional baseline-limited attempts are omitted from this bounded status summary. Inspect the full inventory with `ripr status --root {root}`, then select an exact attempt with `ripr status --root {root} --attempt <attempt-id>`",
                    total - reports.len()
                );
            }
            Err(typed_decision(
                RepairRefusalCode::AttemptBaselineBlocked,
                format!(
                    "repair continuation did not run: {} retained before baseline(s) are ambiguous or unavailable. Resolve the cause and follow the admitted recovery in the status above; no completion is claimed",
                    total
                ),
            ))
        }
        ContinueSelection::NoneAvailable {
            prepared,
            terminal,
            trust_bound,
        } => {
            let root = crate::agent::loop_commands::shell_arg(
                &crate::agent::loop_commands::bound_root(&options.root.to_string_lossy()),
            );
            let next = format!("ripr status --root {root}");
            Err(typed_decision_with_next(
                RepairRefusalCode::NoCurrentAttempt,
                format!(
                    "no current attempt to continue under {root}: {}. Next: `{next}`; {}",
                    none_available_detail(prepared, terminal, trust_bound, &root),
                    start_with_repair_clause(&options.root, &root)
                ),
                &next,
            ))
        }
        ContinueSelection::Ambiguous { candidates } => {
            let root = crate::agent::loop_commands::shell_arg(
                &crate::agent::loop_commands::bound_root(&options.root.to_string_lossy()),
            );
            const MAX_LISTED: usize = 8;
            let choices = crate::output::refusal::RefusalChoices {
                total: candidates.len(),
                items: candidates
                    .iter()
                    .take(MAX_LISTED)
                    .map(|id| {
                        crate::output::refusal::RefusalChoice::new(
                            format!("repair attempt {id}"),
                            format!(
                                "ripr continue --attempt {} --root {root}",
                                crate::agent::loop_commands::shell_arg(id.as_str())
                            ),
                        )
                    })
                    .collect(),
            };
            let mut rendered = format!(
                "ripr: {} current attempts under {root}; select one explicitly:\n",
                candidates.len()
            );
            for id in candidates.iter().take(MAX_LISTED) {
                rendered.push_str(&format!("  {id}\n"));
            }
            if candidates.len() > MAX_LISTED {
                rendered.push_str(&format!("  (and {} more)\n", candidates.len() - MAX_LISTED));
            }
            eprint!("{rendered}");
            print_retry_line(&format!(
                "ripr continue --attempt <attempt-id> --root {root}"
            ));
            Err(typed_choice_decision(
                RepairRefusalCode::AmbiguousAttempts,
                "continue selected no attempt; rerun with --attempt".to_string(),
                choices,
            ))
        }
    }
}

/// The "start fresh" tail of a `continue` refusal for a known seam (#8766):
/// the recorded start command only when the shared repair gate admits the
/// seam, otherwise the by-hand remaining work.
fn start_fresh_clause(
    root: &std::path::Path,
    root_arg: &str,
    seam_id: Option<&str>,
    start: &str,
) -> String {
    // An attempt that names no seam cannot be checked against the gate, so
    // the start is whatever the auto selector would actually do.
    let Some(seam_id) = seam_id else {
        return start_with_repair_clause(root, root_arg);
    };
    match crate::app::task_first::repair_start_refusal(root, seam_id) {
        Some(refusal) => crate::app::task_first::repair_start_withheld_note(
            &crate::agent::loop_commands::bound_root(&root.to_string_lossy()),
            seam_id,
            &refusal,
        ),
        None => start.to_string(),
    }
}

/// The "start with `ripr repair`" tail when `continue` has no attempt (#8766):
/// consults the same auto selector `ripr repair` runs, so a start the build
/// would refuse is not offered.
fn start_with_repair_clause(root: &std::path::Path, root_arg: &str) -> String {
    let resolved = match resolve_repair_start(root, None) {
        Ok(resolved) => resolved,
        Err(error) => {
            return format!(
                "could not verify a repair start ({error}); rerun `ripr check --root {root_arg}` to re-read the current gaps"
            );
        }
    };
    match resolved.decision {
        RepairStartDecision::NoEligible {
            total_seams,
            change,
            reasons,
            reasons_total,
        } => format!(
            "`ripr repair` starts nothing right now: {}",
            no_eligible_seam_message(
                root,
                None,
                change,
                total_seams,
                resolved.zero_seam_check,
                &reasons,
                reasons_total
            )
        ),
        // The auto selector uses only the packet-eligibility gate; the start
        // itself also applies the edit-target and held-inline checks, so the
        // picked seam goes through the same shared gate before it is offered.
        RepairStartDecision::Start { seam_id } => {
            match crate::app::task_first::repair_start_refusal(root, &seam_id) {
                Some(refusal) => crate::app::task_first::repair_start_withheld_note(
                    &crate::agent::loop_commands::bound_root(&root.to_string_lossy()),
                    &seam_id,
                    &refusal,
                ),
                None => format!("start with `ripr repair --root {root_arg}`"),
            }
        }
        // The auto selector needs a named seam: `ripr repair` alone would
        // not start one, so it is not printed as the start.
        RepairStartDecision::Action(..) => format!(
            "`ripr repair` cannot choose a start by itself right now; run `ripr pilot --root {root_arg}` to list current repair IDs and name one"
        ),
    }
}

/// The selected root as a shell-quoted `--root` argument relative to the
/// working directory (`.` for the working directory itself), or `None` when
/// the root lies outside it or the working directory cannot be read, so the
/// caller keeps the absolute spelling (#13790).
fn cwd_relative_root_arg(root: &std::path::Path) -> Option<String> {
    let cwd = std::env::current_dir().ok()?;
    cwd_relative_root_arg_from(root, &cwd)
}

fn cwd_relative_root_arg_from(root: &std::path::Path, cwd: &std::path::Path) -> Option<String> {
    use crate::agent::loop_commands::{bound_root_path, root_path_display, shell_arg};
    let root = bound_root_path(root);
    let cwd = bound_root_path(cwd);
    let rest = root.strip_prefix(&cwd).ok()?;
    if rest.as_os_str().is_empty() {
        return Some(".".to_string());
    }
    Some(shell_arg(&root_path_display(rest)))
}

fn no_eligible_seam_message(
    root: &std::path::Path,
    base: Option<&str>,
    change: crate::app::task_first::NoEligibleChange,
    total_seams: usize,
    prior: Option<crate::app::diff_source::DefaultBranchCheck>,
    reasons: &[String],
    reasons_total: usize,
) -> String {
    let root_path = root;
    let root = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &root.to_string_lossy(),
    ));
    // The closing `ripr check` reads the same base this run used, so "reports
    // the same" holds for the command the reader actually runs.
    let check = match base {
        Some(base) => format!(
            "ripr check --root {root} --base {}",
            crate::agent::loop_commands::shell_arg(base)
        ),
        None => format!("ripr check --root {root}"),
    };
    use crate::app::task_first::NoEligibleChange;
    let by_hand = format!(
        ". Next: write a test for this change by hand; `{check}` shows what ripr can tell about it"
    );
    if total_seams == 0 {
        let changed_non_rust =
            crate::app::task_first::changed_non_rust_languages(root_path, base, prior);
        if !changed_non_rust.is_empty() {
            // #13790: the reader runs the printed `ripr check` from here, so
            // name the root relative to the working directory when it is
            // inside it.
            let relative = cwd_relative_root_arg(root_path).unwrap_or_else(|| root.clone());
            return crate::app::task_first::non_rust_repair_guidance(
                root_path,
                &relative,
                &changed_non_rust,
            );
        }
        // A readable change on lines with no repairable code (#11111
        // burn-down): the lead already says so; close with the hand-written
        // test, not the repository-seam route.
        if change == NoEligibleChange::NoRepairableCode {
            let notes = reasons.join("; ");
            return format!("no gaps visible under {root} ({notes}){by_hand}");
        }
        // #11246: with no seams there is no list to narrow, but a missing diff
        // still decides what the reader may conclude, so the unscoped note
        // (the only reason a zero-seam run carries) leads the message.
        let unscoped = reasons
            .iter()
            .map(|reason| format!(" ({reason})"))
            .collect::<String>();
        return format!(
            "no gaps visible under {root}{unscoped}; `ripr repair` selects repository gaps and does not reuse the diff or base from an earlier `ripr check`. If that check printed a gap-bound repair start, use the start printed by that check; rerun the same check, including its original --base if supplied, if needed. To explore repository gaps, run `ripr pilot --root {root}`"
        );
    }
    let noun = if total_seams == 1 { "spot" } else { "spots" };
    // The closing step follows what the outcome says about the change
    // (#11111 burn-down): nothing to do when every changed spot is already
    // checked, a hand-written test when the change touches no repairable
    // code, and otherwise the repository-wide route first, since `repair`
    // inventories saved repository seams while `check` reads a diff.
    let next = match change {
        NoEligibleChange::AlreadyChecked => format!(
            "Nothing to do for this change: the existing tests already check it, and `{check}` reports the same. To look for gaps elsewhere in the repository, run `ripr pilot --root {root}`"
        ),
        NoEligibleChange::NoRepairableCode => by_hand.trim_start_matches(". ").to_string(),
        NoEligibleChange::OpenOnChange => format!(
            "Next: each changed spot below says what it still needs; write that test by hand (`{check}` shows the detail)"
        ),
        NoEligibleChange::Other => format!(
            "Next: `ripr pilot --root {root}` explores the whole repository; when this branch has changed code, `{check}` names a gap in it to test by hand"
        ),
    };
    // #11883: the next step leads on its own sentence and the reasons follow
    // as one bullet each, instead of one unwrapped line with the command last.
    // #15615: an open change may sit beside repairable spots outside it, so
    // its lead scopes "none is ready" to the changed lines.
    let scope = if change == NoEligibleChange::OpenOnChange {
        " on your changed lines"
    } else {
        ""
    };
    let mut message = format!(
        "ripr looked at {total_seams} {noun} in the code under {root}; none is ready for an automatic repair{scope}. {next}"
    );
    if !reasons.is_empty() {
        message.push_str("\nWhy:");
        for reason in reasons {
            message.push_str(&format!("\n  - {reason}"));
        }
        // The list is bounded (#8728): when the total count exceeds what
        // was rendered, disclose the remainder instead of letting three
        // read as the whole story.
        if reasons_total > reasons.len() {
            let more = reasons_total - reasons.len();
            // #15615: the rows past the cap are spots on the change, which
            // the same-base check shows; pilot tours the whole repository.
            if change == NoEligibleChange::OpenOnChange {
                message.push_str(&format!(
                    "\n  (and {more} more on your changed lines; `{check}` shows the change's findings)"
                ));
            } else {
                message.push_str(&format!(
                    "\n  (and {more} more; run `ripr pilot --root {root}` for per-seam detail)"
                ));
            }
        }
    }
    message
}

fn none_available_detail(
    prepared: usize,
    terminal: usize,
    trust_bound: usize,
    root_display: &str,
) -> String {
    let mut detail = match (prepared, terminal, trust_bound) {
        (0, 0, 0) => "no attempts recorded".to_string(),
        // A trust-bound-only store is not empty: the awaiting rows are
        // named by the authorization route below, so "no attempts
        // recorded" would contradict it (#7032).
        (0, 0, _) => String::new(),
        (prepared, 0, 0) => format!("{prepared} prepared, none awaiting"),
        (0, terminal, 0) => format!("{terminal} terminal, none awaiting"),
        (prepared, terminal, 0) => {
            format!("{prepared} prepared and {terminal} terminal, none awaiting")
        }
        // With trust-bound rows also awaiting, "none awaiting" would
        // contradict the same route; name only the unbound rows here.
        (prepared, 0, _) => format!("{prepared} prepared"),
        (0, terminal, _) => format!("{terminal} terminal"),
        (prepared, terminal, _) => {
            format!("{prepared} prepared and {terminal} terminal")
        }
    };
    // A trust-bound attempt can never continue on this route: the
    // façade passes no edit authorization. Name the exact advanced
    // spelling instead of leaving a dead end.
    if trust_bound > 0 {
        let noun = if trust_bound == 1 {
            "1 awaiting attempt requires".to_string()
        } else {
            format!("{trust_bound} awaiting attempts require")
        };
        let lead = if detail.is_empty() { "" } else { "; " };
        detail.push_str(&format!(
            "{lead}{noun} edit authorization, which `ripr continue` cannot supply: run `ripr agent repair --attempt <id> --phase after --edit-authorized --edit-authority <identity> --root {root_display}` (IDs in `ripr status --root {root_display}`)"
        ));
    }
    detail
}

fn run_facade_status(mut options: StatusFacadeOptions) -> Result<(), CommandError> {
    // #8767: same implicit root `ripr check` uses; `--root .` opts out.
    // #12417: where no project anchors the directory, status refuses instead
    // of reporting "no repair state" about a tree that is not a project.
    super::check::resolve_implicit_command_root_refusing(&mut options.root, options.root_explicit)
        .map_err(|message| typed_decision(RepairRefusalCode::UnanchoredRoot, message))?;
    super::agent::run_agent_status(AgentStatusOptions {
        out_dir: None,
        root: options.root,
        // Already resolved above; the agent dispatch must not resolve again.
        root_explicit: true,
        json: options.json,
        store: None,
        attempt_id: options.attempt_id,
    })
    .map_err(|message| CommandError::from(facade_status_message(message)))
}

/// #11600: the façade's `status --attempt` shares the agent status body, whose
/// errors name `agent status`; name the command the caller actually typed.
fn facade_status_message(message: String) -> String {
    let message = match message.strip_prefix("agent status --attempt") {
        Some(rest) => format!("status --attempt{rest}"),
        None => message,
    };
    // The shared ID error also tells the caller where IDs are listed; point
    // at the command they typed.
    message.replace("`ripr agent status`", "`ripr status`")
}

/// Print one retry template and, when PowerShell needs a different spelling
/// (or has none), that spelling. The template keeps a placeholder, never a
/// filled candidate: filling one would be the implicit selection the façade
/// refuses to make.
fn print_retry_line(retry: &str) {
    for line in retry_lines(retry) {
        eprintln!("{line}");
    }
}

/// The retry lines [`print_retry_line`] prints. A `<placeholder>` the user
/// replaces would read to the PowerShell translator as a redirection, so it
/// is swapped for a plain token while the rest of the command (its quoted
/// root) is translated, then restored (#11111). The disclosure that no form
/// exists then describes the command, never the placeholder.
fn retry_lines(retry: &str) -> Vec<String> {
    const TOKEN: &str = "riprplaceholder";
    let mut placeholders = Vec::new();
    let mut masked = String::new();
    let mut rest = retry;
    while let Some(open) = rest.find('<') {
        let Some(len) = rest[open..].find('>') else {
            break;
        };
        let name = &rest[open..=open + len];
        if !name[1..name.len() - 1]
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        {
            break;
        }
        masked.push_str(&rest[..open]);
        masked.push_str(&format!("{TOKEN}{}", placeholders.len()));
        placeholders.push(name);
        rest = &rest[open + len + 1..];
    }
    masked.push_str(rest);
    let mut lines = vec![format!("retry: {retry}")];
    if let Some(mut form) = crate::output::markdown::powershell_text_variant(&masked) {
        // Restore from the highest index so `…1` never matches inside `…10`.
        for (index, name) in placeholders.iter().enumerate().rev() {
            form = form.replace(&format!("{TOKEN}{index}"), name);
        }
        lines.push(format!("retry (PowerShell): {form}"));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    #[cfg(unix)]
    fn cwd_relative_root_arg_is_relative_inside_and_absent_outside() {
        // #13790: the working directory itself is `.`, a child is its
        // relative path, and a root outside the working directory keeps the
        // caller's absolute spelling.
        let cwd = Path::new("/work/repo");
        assert_eq!(
            cwd_relative_root_arg_from(Path::new("/work/repo"), cwd),
            Some(".".to_string())
        );
        assert_eq!(
            cwd_relative_root_arg_from(Path::new("/work/repo/svc/shop"), cwd),
            Some("svc/shop".to_string())
        );
        assert_eq!(
            cwd_relative_root_arg_from(Path::new("/work/repo/my shop"), cwd),
            Some("'my shop'".to_string())
        );
        assert_eq!(
            cwd_relative_root_arg_from(Path::new("/elsewhere"), cwd),
            None
        );
        assert_eq!(
            cwd_relative_root_arg_from(Path::new("/work/repository"), cwd),
            None
        );
    }

    fn parsed_repair(words: &[&str]) -> Result<RepairFacadeOptions, String> {
        match parse_repair_args(&args(words))? {
            RepairFacadeCommand::Repair(options) => Ok(options),
            RepairFacadeCommand::Help => Err("expected options, got help".to_string()),
        }
    }

    /// #11246: `--base` is optional, carried as given, and only scopes an
    /// automatic start.
    #[test]
    fn repair_base_is_optional_and_never_combines_with_an_item() -> Result<(), String> {
        assert_eq!(parsed_repair(&[])?.base, None);
        assert_eq!(
            parsed_repair(&["--base", "origin/dev"])?.base.as_deref(),
            Some("origin/dev")
        );
        assert!(
            matches!(parsed_repair(&["--base", " "]), Err(message) if message.contains("non-empty"))
        );
        assert!(matches!(parsed_repair(&["--base"]), Err(message) if !message.is_empty()));
        let both = parsed_repair(&["seam-a", "--base", "main"]);
        assert!(
            matches!(&both, Err(message) if message.contains("drop `--base` when naming an item")),
            "{both:?}"
        );
        Ok(())
    }

    /// #11111: a retry template keeps its placeholder, yet a root that quotes
    /// differently in PowerShell still gets its PowerShell line; an ordinary
    /// root prints only the Bash line.
    #[test]
    fn retry_template_translates_root_around_its_placeholder() {
        let root = crate::agent::loop_commands::shell_arg("/home/o'neil/proj");
        let mut expected = vec![format!(
            "retry: ripr continue --attempt <attempt-id> --root {root}"
        )];
        if cfg!(windows) {
            // The Windows console form is double-quoted, which PowerShell
            // reads unchanged, so no second line is printed.
            assert_eq!(root, "\"/home/o'neil/proj\"");
        } else {
            expected.push(
                "retry (PowerShell): ripr continue --attempt <attempt-id> --root '/home/o''neil/proj'"
                    .to_string(),
            );
        }
        assert_eq!(
            retry_lines(&format!(
                "ripr continue --attempt <attempt-id> --root {root}"
            )),
            expected
        );
        assert_eq!(
            retry_lines("ripr repair <item-id> --root /work/proj"),
            vec!["retry: ripr repair <item-id> --root /work/proj".to_string()]
        );
    }

    #[test]
    fn repair_parse_defaults_to_cwd_without_item() -> Result<(), String> {
        match parse_repair_args(&args(&[]))? {
            RepairFacadeCommand::Repair(options) => {
                if options.root != Path::new(".") || options.item.is_some() {
                    return Err(format!("unexpected repair defaults: {options:?}"));
                }
                Ok(())
            }
            RepairFacadeCommand::Help => Err("empty args must not print help".to_string()),
        }
    }

    /// #8728: a bounded reason list whose total exceeds what was rendered
    /// discloses the remainder and the per-gap detail route; a list at its
    /// total reads unchanged.
    #[test]
    fn no_eligible_message_discloses_truncated_reasons() -> Result<(), String> {
        let reasons = vec![
            "repair route not ready".to_string(),
            "cross-language oracle visibility unresolved".to_string(),
            "repair target unresolved".to_string(),
        ];
        let truncated = no_eligible_seam_message(
            Path::new("."),
            None,
            crate::app::task_first::NoEligibleChange::Other,
            9,
            None,
            &reasons,
            5,
        );
        for expected in ["(and 2 more", "ripr pilot"] {
            if !truncated.contains(expected) {
                return Err(format!(
                    "truncated list must disclose {expected:?}: {truncated}"
                ));
            }
        }
        let complete = no_eligible_seam_message(
            Path::new("."),
            None,
            crate::app::task_first::NoEligibleChange::Other,
            9,
            None,
            &reasons,
            3,
        );
        if complete.contains("and 2 more") {
            return Err(format!(
                "complete list must not claim a remainder: {complete}"
            ));
        }
        // #15615: an open change's remainder is more changed spots, which the
        // same-base check shows; the lead scopes "none is ready" to the change.
        let open = no_eligible_seam_message(
            Path::new("."),
            Some("main"),
            crate::app::task_first::NoEligibleChange::OpenOnChange,
            9,
            None,
            &reasons,
            5,
        );
        for expected in [
            "none is ready for an automatic repair on your changed lines.",
            "(and 2 more on your changed lines; `ripr check --root ",
            " --base main` shows the change's findings)",
        ] {
            if !open.contains(expected) {
                return Err(format!("open change must carry {expected:?}: {open}"));
            }
        }
        if open.contains("ripr pilot") {
            return Err(format!("open change remainder must not tour: {open}"));
        }
        Ok(())
    }

    #[test]
    fn repair_parse_accepts_item_and_root_in_any_order() -> Result<(), String> {
        for argv in [
            args(&["seam-1", "--root", "proj"]),
            args(&["--root", "proj", "seam-1"]),
        ] {
            match parse_repair_args(&argv)? {
                RepairFacadeCommand::Repair(options) => {
                    if options.root != Path::new("proj")
                        || options.item.as_deref() != Some("seam-1")
                    {
                        return Err(format!("bad repair parse: {options:?}"));
                    }
                }
                RepairFacadeCommand::Help => {
                    return Err("an item must not print help".to_string());
                }
            }
        }
        Ok(())
    }

    /// #11598: `--quiet` is accepted by all three task-first commands and
    /// defaults off; a typo of it still fails closed.
    #[test]
    fn quiet_flag_parses_on_repair_continue_and_status() -> Result<(), String> {
        match parse_repair_args(&args(&["--quiet", "seam-a"]))? {
            RepairFacadeCommand::Repair(options) if options.quiet && options.item.is_some() => {}
            other => return Err(format!("repair --quiet lost: {other:?}")),
        }
        match parse_repair_args(&args(&["seam-a"]))? {
            RepairFacadeCommand::Repair(options) if !options.quiet => {}
            other => return Err(format!("repair must default to loud: {other:?}")),
        }
        match parse_continue_args(&args(&["--attempt", "a", "--quiet"]))? {
            ContinueFacadeCommand::Continue(options) if options.quiet => {}
            other => return Err(format!("continue --quiet lost: {other:?}")),
        }
        match parse_continue_args(&args(&[]))? {
            ContinueFacadeCommand::Continue(options) if !options.quiet => {}
            other => return Err(format!("continue must default to loud: {other:?}")),
        }
        match parse_status_args(&args(&["--quiet", "--json"]))? {
            StatusFacadeCommand::Status(options) if options.json => {}
            other => return Err(format!("status --quiet lost: {other:?}")),
        }
        match parse_repair_args(&args(&["--json", "seam-a"]))? {
            RepairFacadeCommand::Repair(options) if options.json => {}
            other => return Err(format!("repair --json lost: {other:?}")),
        }
        match parse_repair_args(&args(&["seam-a"]))? {
            RepairFacadeCommand::Repair(options) if !options.json => {}
            other => return Err(format!("repair must default to human: {other:?}")),
        }
        match parse_continue_args(&args(&["--json"]))? {
            ContinueFacadeCommand::Continue(options) if options.json => {}
            other => return Err(format!("continue --json lost: {other:?}")),
        }
        match parse_continue_args(&args(&[]))? {
            ContinueFacadeCommand::Continue(options) if !options.json => {}
            other => return Err(format!("continue must default to human: {other:?}")),
        }
        for bad in ["--quite", "--quiet=1", "--json=1"] {
            if parse_continue_args(&args(&[bad])).is_ok()
                || parse_repair_args(&args(&[bad])).is_ok()
                || parse_status_args(&args(&[bad])).is_ok()
            {
                return Err(format!("`{bad}` must stay an unknown argument"));
            }
        }
        Ok(())
    }

    #[test]
    fn repair_parse_fails_closed() -> Result<(), String> {
        for argv in [
            args(&["one", "two"]),
            args(&[""]),
            args(&["   "]),
            args(&["--phase", "before"]),
            args(&["--root"]),
            args(&["--attempt", "id"]),
        ] {
            if parse_repair_args(&argv).is_ok() {
                return Err(format!("repair accepted {argv:?}"));
            }
        }
        for argv in [args(&["--help"]), args(&["-h"])] {
            if parse_repair_args(&argv)? != RepairFacadeCommand::Help {
                return Err(format!("{argv:?} must print help"));
            }
        }
        Ok(())
    }

    #[test]
    fn continue_parse_handles_identity_and_help() -> Result<(), String> {
        match parse_continue_args(&args(&["--attempt", "id-1", "--root", "proj"]))? {
            ContinueFacadeCommand::Continue(options) => {
                if options.root != Path::new("proj")
                    || options.attempt_id.as_deref() != Some("id-1")
                {
                    return Err(format!("bad continue parse: {options:?}"));
                }
            }
            ContinueFacadeCommand::Help => return Err("flags must not print help".to_string()),
        }
        match parse_continue_args(&args(&[]))? {
            ContinueFacadeCommand::Continue(options) => {
                if options.root != Path::new(".") || options.attempt_id.is_some() {
                    return Err(format!("unexpected continue defaults: {options:?}"));
                }
            }
            ContinueFacadeCommand::Help => {
                return Err("empty args must not print help".to_string());
            }
        }
        for argv in [args(&["--help"]), args(&["-h"])] {
            if parse_continue_args(&argv)? != ContinueFacadeCommand::Help {
                return Err(format!("{argv:?} must print help"));
            }
        }
        for argv in [
            args(&["positional"]),
            args(&["--attempt"]),
            args(&["--attempt", "  "]),
            args(&["--json=1"]),
        ] {
            if parse_continue_args(&argv).is_ok() {
                return Err(format!("continue accepted {argv:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn status_parse_handles_identity_json_and_help() -> Result<(), String> {
        match parse_status_args(&args(&["--attempt", "id-1", "--json"]))? {
            StatusFacadeCommand::Status(options) => {
                if !options.json || options.attempt_id.as_deref() != Some("id-1") {
                    return Err(format!("bad status parse: {options:?}"));
                }
            }
            StatusFacadeCommand::Help => return Err("flags must not print help".to_string()),
        }
        for argv in [args(&["--help"]), args(&["-h"])] {
            if parse_status_args(&argv)? != StatusFacadeCommand::Help {
                return Err(format!("{argv:?} must print help"));
            }
        }
        for argv in [
            args(&["positional"]),
            args(&["--attempt"]),
            args(&["--store", "x"]),
        ] {
            if parse_status_args(&argv).is_ok() {
                return Err(format!("status accepted {argv:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn facade_help_bodies_document_their_exact_surface() -> Result<(), String> {
        for (body, usage, flags) in [
            (
                REPAIR_HELP,
                "Usage: ripr repair [<item>] [--root PATH] [--base REF] [--json] [--quiet]",
                &["--root", "--base", "--json", "--quiet"][..],
            ),
            (
                CONTINUE_HELP,
                "Usage: ripr continue [--attempt ID] [--root PATH] [--json] [--quiet]",
                &["--attempt", "--root", "--json", "--quiet"][..],
            ),
            (
                STATUS_HELP,
                "Usage: ripr status [--attempt ID] [--root PATH] [--json] [--quiet]",
                &["--attempt", "--root", "--json", "--quiet"][..],
            ),
        ] {
            if !body.contains(usage) {
                return Err(format!("help body lost its usage line: {usage}"));
            }
            for flag in flags {
                if !body.contains(flag) {
                    return Err(format!("help body lost {flag}"));
                }
            }
        }
        Ok(())
    }

    /// Control 12 (catalog half): the façade rows are ordinary public and
    /// canonical; the agent spellings stay supported as advanced routes.
    #[test]
    fn facade_rows_are_the_ordinary_public_repair_route() -> Result<(), String> {
        use crate::cli::command_catalog::{
            CommandClass, CommandRelation, DiscoveryPosture, catalog,
        };
        for path in ["repair", "continue", "status"] {
            let Some(entry) = catalog().iter().find(|entry| entry.path == path) else {
                return Err(format!("catalog lost {path:?}"));
            };
            if entry.class != CommandClass::Public
                || entry.discovery != DiscoveryPosture::OrdinaryPublic
                || entry.relation != CommandRelation::Canonical
            {
                return Err(format!(
                    "{path:?} must be public/ordinary/canonical, got {:?}/{:?}/{:?}",
                    entry.class, entry.discovery, entry.relation
                ));
            }
        }
        for path in ["agent repair", "agent status"] {
            let Some(entry) = catalog().iter().find(|entry| entry.path == path) else {
                return Err(format!("catalog lost {path:?}"));
            };
            if entry.class != CommandClass::Advanced
                || entry.discovery != DiscoveryPosture::Advanced
                || entry.relation != CommandRelation::Canonical
            {
                return Err(format!(
                    "{path:?} must stay supported as an advanced route, got {:?}/{:?}/{:?}",
                    entry.class, entry.discovery, entry.relation
                ));
            }
        }
        Ok(())
    }

    /// Control 12 (routing half): no ordinary-public row may recommend an
    /// internal phase command as the ordinary next step. The `agent` family
    /// index is exempt: it is the advanced surface's own table of contents,
    /// so its internal routes are coherent.
    #[test]
    fn ordinary_rows_never_route_to_the_advanced_repair_spellings() -> Result<(), String> {
        use crate::cli::command_catalog::{DiscoveryPosture, catalog};
        use crate::cli::command_metadata::metadata;
        for row in metadata() {
            let Some(entry) = catalog().iter().find(|entry| entry.id == row.id) else {
                continue;
            };
            if entry.discovery != DiscoveryPosture::OrdinaryPublic || entry.path == "agent" {
                continue;
            }
            let mut routed = vec![row.example];
            routed.extend(row.next_routes.iter().copied());
            for route in routed {
                if route.contains("agent repair") || route.contains("agent status") {
                    return Err(format!(
                        "ordinary row {} routes to the advanced spelling: {route:?}",
                        row.id
                    ));
                }
            }
        }
        Ok(())
    }

    /// Control 12 (workflow half): the repair workflow starts at the façade
    /// and keeps the agent spellings as advanced alternatives.
    #[test]
    fn repair_workflow_starts_at_the_facade() -> Result<(), String> {
        use crate::cli::workflow_catalog::workflow_catalog;
        let Some(row) = workflow_catalog().iter().find(|row| row.id == "repair-gap") else {
            return Err("workflow catalog lost repair-gap".to_string());
        };
        if row.first_command != "cmd:repair" {
            return Err(format!(
                "repair-gap must start at cmd:repair, got {:?}",
                row.first_command
            ));
        }
        for expected in ["cmd:agent.repair", "cmd:agent.status"] {
            if !row.advanced_alternatives.contains(&expected) {
                return Err(format!(
                    "repair-gap lost the advanced alternative {expected}"
                ));
            }
        }
        Ok(())
    }

    /// Review repair (#7032): a trust-bound awaiting attempt names the
    /// exact advanced spelling, since `continue` cannot supply edit
    /// authorization. The unbound rows keep their legacy text, and a
    /// trust-bound store never reads as empty or awaiting-free.
    #[test]
    fn none_available_detail_names_the_trust_bound_route() -> Result<(), String> {
        if none_available_detail(0, 0, 0, "ROOT") != "no attempts recorded" {
            return Err("empty detail must keep its legacy text".to_string());
        }
        if none_available_detail(1, 2, 0, "ROOT") != "1 prepared and 2 terminal, none awaiting" {
            return Err("unbound detail must keep its legacy text".to_string());
        }
        for (prepared, terminal, trust_bound) in [(0, 0, 1), (0, 0, 2), (1, 0, 1), (0, 2, 1)] {
            let detail = none_available_detail(prepared, terminal, trust_bound, "ROOT");
            if detail.contains("no attempts recorded") {
                return Err(format!(
                    "a store with {trust_bound} trust-bound rows is not empty:\n{detail}"
                ));
            }
            if trust_bound > 0 && prepared + terminal > 0 && detail.contains("none awaiting") {
                return Err(format!(
                    "the awaiting trust-bound rows contradict \"none awaiting\":\n{detail}"
                ));
            }
        }
        let detail = none_available_detail(0, 0, 1, "ROOT");
        for expected in [
            "1 awaiting attempt requires edit authorization",
            "ripr agent repair --attempt <id> --phase after --edit-authorized --edit-authority <identity> --root ROOT",
            "ripr status --root ROOT",
        ] {
            if !detail.contains(expected) {
                return Err(format!(
                    "trust-bound detail must carry {expected:?}:\n{detail}"
                ));
            }
        }
        let mixed = none_available_detail(1, 2, 1, "ROOT");
        for expected in ["1 prepared and 2 terminal", "1 awaiting attempt requires"] {
            if !mixed.contains(expected) {
                return Err(format!("mixed detail must carry {expected:?}:\n{mixed}"));
            }
        }
        let plural = none_available_detail(0, 0, 2, "ROOT");
        if !plural.contains("2 awaiting attempts require edit authorization") {
            return Err(format!("trust-bound detail must pluralize:\n{plural}"));
        }
        Ok(())
    }

    /// #11111 burn-down: the closing step follows what the outcome says
    /// about the change, so an exposed change is not sent to look for a gap.
    #[test]
    fn no_eligible_closing_step_follows_the_change() -> Result<(), String> {
        use crate::app::task_first::NoEligibleChange;
        let root = Path::new("/ripr-task-first-root");
        let reasons = ["the code at src/lib.rs:2 `x`: existing tests already check it".to_string()];
        let checked = no_eligible_seam_message(
            root,
            None,
            NoEligibleChange::AlreadyChecked,
            1,
            None,
            &reasons,
            1,
        );
        let no_code = no_eligible_seam_message(
            root,
            None,
            NoEligibleChange::NoRepairableCode,
            1,
            None,
            &reasons,
            1,
        );
        let other =
            no_eligible_seam_message(root, None, NoEligibleChange::Other, 1, None, &reasons, 1);
        if !checked.contains("Nothing to do for this change")
            || checked.contains("names a gap in it")
        {
            return Err(format!("already-checked tail: {checked}"));
        }
        if !no_code.contains("Next: write a test for this change by hand")
            || no_code.contains("names a gap in it")
        {
            return Err(format!("no-repairable-code tail: {no_code}"));
        }
        if !other.contains("names a gap in it to test by hand") {
            return Err(format!("generic tail: {other}"));
        }
        // The closing check carries the base this run used; without one it
        // names none.
        let based = no_eligible_seam_message(
            root,
            Some("origin/release"),
            NoEligibleChange::AlreadyChecked,
            1,
            None,
            &reasons,
            1,
        );
        if !based.contains("--base origin/release` reports the same") || checked.contains("--base")
        {
            return Err(format!("the closing check must keep the base: {based}"));
        }
        // No seams at all, but a readable change on lines with no
        // repairable code: the lead and a hand-written test, not the
        // repository-seam route.
        let lead = ["your changed lines (src/lib.rs:2) touch no code ripr can start a repair on, the same as `ripr check`".to_string()];
        let zero = no_eligible_seam_message(
            root,
            Some("main"),
            NoEligibleChange::NoRepairableCode,
            0,
            None,
            &lead,
            1,
        );
        if !zero.starts_with("no gaps visible under ")
            || !zero.contains("touch no code ripr can start a repair on")
            || !zero.contains("write a test for this change by hand")
            || !zero.contains("--base main`")
            || zero.contains("does not reuse the diff")
        {
            return Err(format!("zero seams with a change: {zero}"));
        }
        Ok(())
    }

    /// The no-eligible message separates the zero-seam setup outcome from
    /// the limitation outcome, pluralizes the noun, and carries the named
    /// reasons only when there are some.
    #[test]
    fn open_on_change_closes_on_the_reasons_not_the_repository_tour() -> Result<(), String> {
        use crate::app::task_first::NoEligibleChange;
        let root = Path::new("/ripr-task-first-root");
        let reasons = ["the code at src/lib.rs:2 `x`: repair route not ready".to_string()];
        let open = no_eligible_seam_message(
            root,
            None,
            NoEligibleChange::OpenOnChange,
            2,
            None,
            &reasons,
            1,
        );
        let other =
            no_eligible_seam_message(root, None, NoEligibleChange::Other, 2, None, &reasons, 1);
        let checked = no_eligible_seam_message(
            root,
            None,
            NoEligibleChange::AlreadyChecked,
            2,
            None,
            &reasons,
            1,
        );
        if !open.contains("Next: each changed spot below says what it still needs; write that test by hand (`ripr check --root ")
            || open.contains("explores the whole repository")
            || !open.contains("\n  - the code at src/lib.rs:2")
        {
            return Err(format!("OpenOnChange wording:\n{open}"));
        }
        if !other.contains("explores the whole repository")
            || other.contains("each changed spot below")
        {
            return Err(format!("Other keeps the repository route:\n{other}"));
        }
        if !checked.contains("Nothing to do for this change")
            || checked.contains("each changed spot below")
        {
            return Err(format!("AlreadyChecked keeps nothing-to-do:\n{checked}"));
        }
        Ok(())
    }

    #[test]
    fn no_eligible_seam_message_separates_setup_from_limitation() -> Result<(), String> {
        let root = Path::new("/ripr-task-first-root");
        let setup = no_eligible_seam_message(
            root,
            None,
            crate::app::task_first::NoEligibleChange::Other,
            0,
            None,
            &["unscoped note".to_string()],
            1,
        );
        if !setup.starts_with("no gaps visible under ")
            || setup.contains("automatic repair")
            || !setup.contains(" (unscoped note); ")
            || !setup.contains("`ripr pilot --root ")
        {
            return Err(format!("zero seams must be the setup outcome:\n{setup}"));
        }
        let one = no_eligible_seam_message(
            root,
            None,
            crate::app::task_first::NoEligibleChange::Other,
            1,
            None,
            &[],
            0,
        );
        if !one.starts_with("ripr looked at 1 spot in the code under ") || one.contains("spots in")
        {
            return Err(format!("one seam must be singular:\n{one}"));
        }
        if one.contains("Why:") || one.contains('\n') {
            return Err(format!("no reasons must print no reason list:\n{one}"));
        }
        let several = no_eligible_seam_message(
            root,
            None,
            crate::app::task_first::NoEligibleChange::Other,
            3,
            None,
            &[
                "repair route not ready".to_string(),
                "configured off".to_string(),
            ],
            2,
        );
        for expected in [
            "ripr looked at 3 spots in the code under ",
            "none is ready for an automatic repair. Next:",
            "\n  - repair route not ready\n  - configured off",
            "`ripr check --root ",
        ] {
            if !several.contains(expected) {
                return Err(format!("limitation must carry {expected:?}:\n{several}"));
            }
        }
        // #11883: next step on the first line, then `Why:` and one indented
        // bullet per reason.
        let lines: Vec<&str> = several.lines().collect();
        if lines.len() != 4
            || !lines[0].contains("Next:")
            || lines[1] != "Why:"
            || lines[2] != "  - repair route not ready"
            || lines[3] != "  - configured off"
        {
            return Err(format!("layout must be next step then bullets:\n{several}"));
        }
        // A bounded reason list discloses the omitted remainder (#8728).
        let bounded = no_eligible_seam_message(
            root,
            None,
            crate::app::task_first::NoEligibleChange::Other,
            5,
            None,
            &["repair route not ready".to_string()],
            4,
        );
        if !bounded
            .lines()
            .last()
            .is_some_and(|l| l.starts_with("  (and 3 more; run `ripr pilot --root "))
            || !bounded.contains("\n  (and 3 more; run `ripr pilot --root ")
        {
            return Err(format!(
                "bounded reasons must disclose the rest:\n{bounded}"
            ));
        }
        Ok(())
    }

    /// The count-only branches of the none-available detail, plus the
    /// `; ` join when a trust-bound row accompanies the counts.
    #[test]
    fn none_available_detail_counts_unbound_attempts() -> Result<(), String> {
        for (prepared, terminal, expected) in [
            (2, 0, "2 prepared, none awaiting"),
            (0, 3, "3 terminal, none awaiting"),
        ] {
            let detail = none_available_detail(prepared, terminal, 0, "ROOT");
            if detail != expected {
                return Err(format!("expected {expected:?}, got {detail:?}"));
            }
        }
        let with_bound = none_available_detail(2, 0, 1, "ROOT");
        if !with_bound.starts_with("2 prepared; 1 awaiting attempt requires") {
            return Err(format!(
                "prepared + bound must join with `; `:\n{with_bound}"
            ));
        }
        let terminal_bound = none_available_detail(0, 3, 1, "ROOT");
        if !terminal_bound.starts_with("3 terminal; 1 awaiting attempt requires") {
            return Err(format!(
                "terminal + bound must join with `; `:\n{terminal_bound}"
            ));
        }
        Ok(())
    }

    /// Owns a temp test root so a mid-test failure cleans up instead of
    /// leaking the directory; mirrors the app-level facade guard.
    struct TempRootGuard {
        root: std::path::PathBuf,
    }

    impl Drop for TempRootGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// Review repair (#7032, post-start card refusal): the façade composes
    /// its stdout from `drive_before_phase_deferring_stdout` plus
    /// `agent_card_stdout`, printing only when both succeed. This control
    /// drives that exact composition against a real fixture: a card
    /// refusal after publication surfaces as a typed decision naming the
    /// seam, the held document was never printed, and the attempt stays
    /// inspectable in the store. A card failure cannot be injected from
    /// outside one process, so the composition — not a spawned CLI — is
    /// what is under test here; the refusal message and the store facts
    /// are pinned end to end by the facade integration suite.
    #[test]
    fn facade_holds_stdout_until_the_card_renders() -> Result<(), String> {
        use crate::testing::fixture_git::fixture_git_ok as run_git;

        const FIXTURE_CARGO_TOML: &str = "[package]\nname = \"boundary_gap_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nname = \"boundary_gap_fixture\"\npath = \"src/lib.rs\"\n";
        const FIXTURE_LIB: &str = "pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n    if amount >= discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n";
        const FIXTURE_WEAK_TEST: &str = "use boundary_gap_fixture::discounted_total;\n\n#[test]\nfn below_threshold_has_no_discount() {\n    assert_eq!(discounted_total(50, 100), 50);\n}\n\n#[test]\nfn far_above_threshold_discounts() {\n    assert_eq!(discounted_total(10_000, 100), 9_990);\n}\n";
        // The boundary fixture's stable seam identity.
        const FIXTURE_SEAM: &str = "67fc764ba37d77bd";

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("test clock failed: {error}"))?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-task-first-card-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create src failed: {error}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create tests failed: {error}"))?;
        std::fs::write(root.join("Cargo.toml"), FIXTURE_CARGO_TOML)
            .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), FIXTURE_LIB)
            .map_err(|error| format!("write lib.rs failed: {error}"))?;
        std::fs::write(root.join("tests/pricing.rs"), FIXTURE_WEAK_TEST)
            .map_err(|error| format!("write pricing.rs failed: {error}"))?;
        let root = root
            .canonicalize()
            .map_err(|error| format!("canonicalize {} failed: {error}", root.display()))?;
        let _guard = TempRootGuard { root: root.clone() };
        run_git(&root, &["init"])?;
        // Ordinary Rust repair fixtures meet the build-output precondition
        // through the local Git exclude, like the facade integration suite.
        std::fs::write(root.join(".git/info/exclude"), "/target/\n")
            .map_err(|error| format!("write git exclude: {error}"))?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        run_git(&root, &["config", "core.autocrlf", "false"])?;
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "fixture"])?;

        // The start holds its document: it comes back as a value, so
        // nothing reaches stdout before the card has rendered.
        let (attempt_id, before_stdout) = crate::cli::drive_before_phase_deferring_stdout(
            facade_before_options(&root, FIXTURE_SEAM, None, false, false),
        )
        .map_err(|error| error.to_string())?;
        if before_stdout.trim().is_empty() {
            return Err("the held before-phase stdout must not be empty".to_string());
        }
        if !before_stdout.contains("Next, after the test edit:") {
            return Err(format!(
                "the held stdout must carry the after-step pointer:\n{before_stdout}"
            ));
        }
        let attempts_in_store = || -> Result<usize, String> {
            Ok(crate::app::repair_attempt::inventory_repair_attempts_from(&root, None)?.len())
        };
        if attempts_in_store()? != 1 {
            return Err("the start must publish exactly one attempt".to_string());
        }

        // Remove the seam from the live tree, so the card's fresh
        // inventory no longer finds it: a refusal after publication, the
        // window the façade must survive with stdout empty.
        std::fs::write(root.join("src/lib.rs"), "// no public behavior yet\n")
            .map_err(|error| format!("rewrite lib.rs failed: {error}"))?;
        match crate::cli::commands::agent_card::agent_card_stdout(AgentCardOptions {
            root: root.clone(),
            root_explicit: true,
            seam_id: FIXTURE_SEAM.to_string(),
            json: false,
        }) {
            Ok(_) => return Err("a vanished seam must refuse the card".to_string()),
            Err(error) => {
                if error.exit_code() != crate::cli::EXIT_DECISION_OR_REFUSAL {
                    return Err(format!(
                        "the post-publication card refusal must be a typed decision, got exit {}: {error}",
                        error.exit_code()
                    ));
                }
                if !error.message().contains(FIXTURE_SEAM) {
                    return Err(format!("the card refusal must name the seam:\n{error}"));
                }
            }
        }
        if attempts_in_store()? != 1 {
            return Err("a refused card must retain the started attempt".to_string());
        }
        let named = crate::app::task_first::card_after_publish_message(
            &attempt_id,
            FIXTURE_SEAM,
            "ROOT",
            "card refused",
        );
        if !named.contains(&attempt_id) {
            return Err("the refusal message must name the started attempt".to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod facade_status_message_tests {
    use super::{
        ContinueFacadeCommand, RepairFacadeCommand, StatusFacadeCommand, facade_status_message,
        parse_continue_args, parse_repair_args, parse_status_args,
    };
    use std::path::Path;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn status_facade_errors_name_the_status_command() {
        assert_eq!(
            facade_status_message(
                "agent status --attempt: repair attempt ID must start with `repair-attempt-`"
                    .to_string()
            ),
            "status --attempt: repair attempt ID must start with `repair-attempt-`"
        );
    }

    #[test]
    fn the_id_hint_names_status_not_agent_status() {
        assert_eq!(
            facade_status_message(
                "agent status --attempt: bad; copy the ID that `ripr agent repair` printed or `ripr agent status` lists"
                    .to_string()
            ),
            "status --attempt: bad; copy the ID that `ripr agent repair` printed or `ripr status` lists"
        );
    }

    #[test]
    fn unrelated_messages_pass_through_unchanged() {
        assert_eq!(
            facade_status_message("could not read store".to_string()),
            "could not read store"
        );
    }

    /// A second, different `--root` is refused with the owning command's name;
    /// an identical repeat is absorbed. Each facade command names itself.
    #[test]
    fn conflicting_roots_are_refused_naming_the_command() -> Result<(), String> {
        let conflict = |parse: Result<(), String>, command: &str| match parse {
            Err(message) if message.contains(&format!("{command} takes --root once")) => Ok(()),
            other => Err(format!(
                "{command}: expected a --root conflict, got {other:?}"
            )),
        };
        let argv = args(&["--root", "a", "--root", "b"]);
        conflict(parse_repair_args(&argv).map(|_| ()), "repair")?;
        conflict(parse_continue_args(&argv).map(|_| ()), "continue")?;
        conflict(parse_status_args(&argv).map(|_| ()), "status")?;
        let same = args(&["--root", "a", "--root", "a"]);
        match parse_status_args(&same)? {
            StatusFacadeCommand::Status(options) => {
                assert_eq!(options.root, Path::new("a"));
                assert!(options.root_explicit);
            }
            StatusFacadeCommand::Help => return Err("roots must not print help".to_string()),
        }
        Ok(())
    }

    /// Refusal prose names the offending input so the caller can correct it.
    #[test]
    fn repair_refusals_name_the_offending_input() {
        let second = parse_repair_args(&args(&["one", "two"]));
        assert!(
            matches!(&second, Err(m) if m.contains("already selected `one`")),
            "{second:?}"
        );
        let blank = parse_repair_args(&args(&["  "]));
        assert!(
            matches!(&blank, Err(m) if m.contains("non-empty item")),
            "{blank:?}"
        );
        let blank_base = parse_repair_args(&args(&["--base", ""]));
        assert!(
            matches!(&blank_base, Err(m) if m.contains("non-empty --base")),
            "{blank_base:?}"
        );
        let missing = parse_repair_args(&args(&["--root"]));
        assert!(
            matches!(&missing, Err(m) if m.contains("missing value for --root")),
            "{missing:?}"
        );
        // Negative control: a single, well-formed item parses.
        assert!(matches!(
            parse_repair_args(&args(&["one"])),
            Ok(RepairFacadeCommand::Repair(options)) if options.item.as_deref() == Some("one")
        ));
    }

    /// A blank `--attempt` is refused with the owning command's name, and
    /// `root_explicit` stays false until `--root` is typed.
    #[test]
    fn blank_attempt_and_default_root_flags() {
        let blank = parse_status_args(&args(&["--attempt", "  "]));
        assert!(
            matches!(&blank, Err(m) if m.contains("status --attempt requires a non-empty ID")),
            "{blank:?}"
        );
        let blank = parse_continue_args(&args(&["--attempt", ""]));
        assert!(
            matches!(&blank, Err(m) if m.contains("continue --attempt requires a non-empty ID")),
            "{blank:?}"
        );
        assert!(matches!(
            parse_status_args(&args(&[])),
            Ok(StatusFacadeCommand::Status(o)) if !o.root_explicit && !o.json && o.attempt_id.is_none()
        ));
        assert!(matches!(
            parse_continue_args(&args(&["--root", "."])),
            Ok(ContinueFacadeCommand::Continue(o)) if o.root_explicit && !o.quiet
        ));
    }
}
