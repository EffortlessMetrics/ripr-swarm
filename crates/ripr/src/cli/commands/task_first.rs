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
    resolve_repair_start_with_progress, resolve_repair_subject, select_continue_attempt,
};
use crate::cli::CommandError;
use crate::cli::agent::{
    AgentCardOptions, AgentRepairOptions, AgentRepairPhase, AgentStatusOptions,
};
use crate::cli::commands_context::ensure_command_root_noted;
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
  --json           Emit the machine-readable status report. Human Markdown is
                   the default.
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
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(args, "repair", &["--base"], &["--root"])?;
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
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(args, "continue", &["--attempt"], &["--root"])?;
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
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(args, "status", &["--attempt"], &["--root"])?;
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

fn run_facade_repair(options: RepairFacadeOptions) -> Result<(), CommandError> {
    // The tracked answer cannot change while this one command runs (#21874).
    // Selection and the start phase share it instead of asking Git again for
    // every per-seam cache they open.
    crate::analysis::seam_cache::with_one_answer_per_cache_base(|| {
        run_facade_repair_uncached(options)
    })
}

fn run_facade_repair_uncached(mut options: RepairFacadeOptions) -> Result<(), CommandError> {
    // #8767: same implicit root `ripr check` uses; `--root .` opts out.
    // #12417: where no project anchors the directory the gate refuses instead
    // of retaining it, so the selector never reads an unrelated tree.
    let prefix = super::check::resolve_implicit_command_root_refusing(
        &mut options.root,
        options.root_explicit,
    )
    .map_err(|message| typed_decision(RepairRefusalCode::UnanchoredRoot, message))?;
    ensure_command_root_noted(&options.root, "repair")?;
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
            // #15616: with no readable change the selector classifies the
            // whole repository (minutes on a large workspace), so its
            // inventory reports the shared progress stages on stderr. The
            // progress run covers the inventory only and ends here, so a
            // start, menu or refusal below prints after `completed`.
            let progress = repair_start_progress_sink(options.quiet, options.json);
            let resolved = resolve_repair_start_with_progress(
                &options.root,
                options.base.as_deref(),
                progress
                    .as_deref()
                    .map(|sink| sink as &dyn crate::app::AnalysisProgressSink),
            )
            .map_err(CommandError::from)?;
            if let Some(sink) = progress {
                sink.commit_success();
            }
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
                            crate::app::printed_names::keep_listed_names_on_one_line(
                                &options.root,
                                crate::app::task_first::render_repair_choice(
                                    &candidates,
                                    total,
                                    &bound
                                )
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
                        crate::app::printed_names::keep_listed_names_on_one_line(
                            &options.root,
                            crate::output::next_action::render_next_action_human_at_root(
                                &action,
                                &options.root
                            )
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
            options.base.as_deref(),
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
            // The card's witness compares against the same base the selection
            // was asked for (#17670); an unresolvable base binds no witness.
            base: options.base.clone(),
            json: false,
        },
        &before_stdout,
    )
    .map_err(|error| {
        // The held start summary is the only copy of the edit target, cage
        // and next command on this route (#13803 dropped the stderr copies),
        // so a card failure moves it to stderr; stdout stays empty (#7032).
        eprint!(
            "{}",
            crate::app::printed_names::keep_listed_names_on_one_line(
                &options.root,
                before_stdout.clone()
            )
        );
        CommandError::Decision(crate::app::task_first::card_after_publish_message(
            &attempt_id,
            &seam_id,
            &crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
                &options.root.to_string_lossy(),
            )),
            error.message(),
        ))
    })?;
    print!(
        "{}",
        crate::app::printed_names::keep_listed_names_on_one_line(&options.root, before_stdout)
    );
    print!("{card_stdout}");
    Ok(())
}

/// The stderr progress sink for a repair start's seam inventory (#15616),
/// silenced by `--quiet`, `RIPR_QUIET` and, off a terminal, `--json`, as
/// `ripr pilot`'s is.
fn repair_start_progress_sink(
    quiet: bool,
    json: bool,
) -> Option<std::sync::Arc<crate::cli::progress::CliProgressSink>> {
    if crate::cli::progress::progress_silenced(quiet, json) {
        return None;
    }
    Some(std::sync::Arc::new(
        crate::cli::progress::CliProgressSink::for_stderr(
            crate::cli::progress::stderr_interactive(),
            crate::cli::progress::ProgressPolicy::STANDARD,
        ),
    ))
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
    base: Option<&str>,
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
        // The retry's card compares against the base this retry was given,
        // the same comparison a first start with that base uses.
        base: base.map(str::to_owned),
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
    ensure_command_root_noted(&options.root, "continue")?;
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
                    crate::app::printed_names::keep_listed_names_on_one_line(
                        &options.root,
                        crate::app::agent_status::complete_summary::render_already_complete_summary(
                            &report, &root
                        )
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
                crate::app::printed_names::keep_listed_names_on_one_line(
                    &options.root,
                    crate::app::agent_status::render_agent_attempt_status_markdown(&report)
                )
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
                crate::app::printed_names::keep_listed_names_on_one_line(
                    &options.root,
                    crate::app::agent_status::render_agent_attempt_status_markdown(&report)
                )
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
                    crate::app::printed_names::keep_listed_names_on_one_line(
                        &options.root,
                        crate::app::agent_status::render_agent_attempt_status_markdown(report)
                    )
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
                    .map(|candidate| {
                        crate::output::refusal::RefusalChoice::new(
                            format!(
                                "repair attempt {} ({})",
                                candidate.attempt_id,
                                continue_candidate_subject(candidate)
                            ),
                            format!(
                                "ripr continue --attempt {} --root {root}",
                                crate::agent::loop_commands::shell_arg(
                                    candidate.attempt_id.as_str()
                                )
                            ),
                        )
                    })
                    .collect(),
            };
            let mut rendered = format!(
                "ripr: {} current attempts under {root}; select one explicitly:\n",
                candidates.len()
            );
            for candidate in candidates.iter().take(MAX_LISTED) {
                rendered.push_str(&format!(
                    "  {}  {}\n",
                    candidate.attempt_id,
                    continue_candidate_subject(candidate)
                ));
            }
            if candidates.len() > MAX_LISTED {
                rendered.push_str(&format!("  (and {} more)\n", candidates.len() - MAX_LISTED));
            }
            eprint!(
                "{}",
                crate::app::printed_names::keep_listed_names_on_one_line(&options.root, rendered)
            );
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

/// What an attempt offered for selection repairs (#15266): the changed
/// `file:line` from its retained packet, else its seam id with the missing
/// location said plainly.
fn continue_candidate_subject(candidate: &crate::app::task_first::ContinueCandidate) -> String {
    match &candidate.location {
        // Repository-derived text: escape control and bidi characters once so
        // the stderr line and the JSON label agree.
        Some(location) => format!("repairs {}", crate::terminal_text::single_line(location)),
        None => format!(
            "seam {}; changed location not retained",
            crate::terminal_text::single_line(&candidate.seam_id)
        ),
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
            mut reasons,
            mut reasons_total,
        } => {
            // #20589: `continue` answers one question, so it leaves the list of
            // reasons to `ripr repair`. With no spots at all, the reasons are
            // the answer and stay. They also stay under a subdirectory root,
            // where `ripr repair` refuses before it lists anything (#15488).
            let listed = !reasons.is_empty();
            if total_seams > 0
                && crate::edit_cage::subdirectory_attempt_root_refusal(root).is_none()
            {
                reasons.clear();
                reasons_total = 0;
            }
            let message = no_eligible_seam_message(
                root,
                None,
                change,
                total_seams,
                resolved.zero_seam_check,
                &reasons,
                reasons_total,
            );
            let mut text = format!("`ripr repair` starts nothing right now: {message}");
            if listed && reasons.is_empty() {
                // The spots counted above may not be the change's own. The note
                // names `--base`, which `continue` does not take, so the
                // command that does follows it. An open change already ends on
                // that command.
                let takes_base = match resolved.unscoped_note {
                    Some(note) => {
                        text.push_str(&format!(". {note}"));
                        " and takes `--base <ref>`"
                    }
                    None => "",
                };
                if change != crate::app::task_first::NoEligibleChange::OpenOnChange {
                    text.push_str(&format!(
                        ". `ripr repair --root {root_arg}` lists the reasons{takes_base}"
                    ));
                }
            }
            text
        }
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
    // One reason is one "Why:" row, whichever producer worded it.
    let reasons: Vec<String> = reasons
        .iter()
        .map(|reason| crate::output::path::prose_path_text(reason))
        .collect();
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
    // #23085: no test can run against a file with a syntax error.
    let fix_syntax = format!(
        "Next: run `cargo check`. If it shows a syntax error, fix it first and rerun `ripr repair --root {root}`. If it passes, ripr cannot read this Rust syntax yet: write a test for this change by hand"
    );
    if total_seams == 0 && change == NoEligibleChange::Unparsed {
        let notes = reasons.join("; ");
        return format!("no gaps visible under {root} ({notes}). {fix_syntax}");
    }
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
        NoEligibleChange::Unparsed => fix_syntax,
        NoEligibleChange::NoRepairableCode => by_hand.trim_start_matches(". ").to_string(),
        // Some changed spots may be checked already, and one may be startable
        // by its ID, so the listing decides what to write by hand.
        NoEligibleChange::OpenOnChange if reasons.is_empty() => format!(
            "Next: run `ripr repair --root {root}`, which says what the changed spots still need"
        ),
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
    // its lead scopes "none is ready" to the changed lines. `continue` prints no
    // reasons, so no row says that spots elsewhere are ready: whenever the
    // change decided the outcome, its lead is scoped too (#20589).
    let decided_by_change = change != NoEligibleChange::Other;
    let scope =
        if change == NoEligibleChange::OpenOnChange || (decided_by_change && reasons.is_empty()) {
            " on your changed lines"
        } else {
            ""
        };
    let mut message = format!(
        "ripr found {total_seams} {noun} in the code under {root}; none is ready for an automatic repair{scope}. {next}"
    );
    if !reasons.is_empty() {
        message.push_str("\nWhy:");
        for reason in &reasons {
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
    // Checked here so the refusal names `status`, the command typed, not
    // the shared `agent status` body.
    ensure_command_root_noted(&options.root, "status")?;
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
#[path = "task_first_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "task_first_facade_status_message_tests.rs"]
mod facade_status_message_tests;
