//! Dispatch for `ripr agent` (including the legacy `ripr agent receipt`
//! alias).
//!
//! This is the CLI adapter layer only. Analysis, evaluation, and rendering
//! semantics live in `crate::app`, `crate::analysis`, and `crate::output`.
//! This module owns subcommand dispatch, output destination selection, and
//! exit mapping for the agent command family.

use crate::analysis;
use crate::app::agent_brief::{
    AgentBriefPolicy, AgentBriefResolvedWorkingSet, AgentBriefSelection, select_agent_brief_seams,
};
use crate::app::{self, OutputFormat};
use crate::cli::CommandError;
use crate::cli::agent::{
    AgentBriefOptions, AgentBriefWorkingSet, AgentCommand, AgentPacketOptions, AgentReceiptOptions,
    AgentRepairOptions, AgentRepairPhase, AgentReviewSummaryOptions, AgentStartOptions,
    AgentStatusOptions, AgentVerifyExecuteOptions, AgentVerifyOptions, SEAM_ID_SOURCE_HINT,
    parse_agent_args,
};
use crate::cli::commands_agent_support::{
    agent_identity_path, build_agent_receipt_provenance, read_agent_verify_snapshot,
    resolve_agent_brief_working_set, validate_agent_receipt_verify_path,
    validate_agent_verify_snapshot_path,
};
use crate::cli::commands_context::{
    config_load_refusal, ensure_command_root, load_root_input_and_config, refuse_json_envelope,
    refuse_json_envelope_checked,
};
use crate::config::{RiprConfig, load_for_root};
use crate::core_error::CoreError;
use crate::output;
use crate::output::human::terminal_safe;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use super::agent_dispatch;
use super::agent_gap_packet::render_agent_packet_from_gap_ledger;
use super::check::{bind_member_selector_file, resolve_implicit_command_root_refusing};
use super::write_text_file;

/// Schema version of the `ripr agent repair --phase after` success envelope
/// (`kind: "repair_after_result"`). The envelope is its own versioned
/// contract: the agent verify 0.3 document rides unchanged under `verify`
/// and the agent status 0.1 document under `agent_status`, so every stdout
/// document's shape is identifiable from its `schema_version`. Refusals
/// after the verify render keep printing the bare agent verify 0.3 document
/// instead; typed refusals before it print `repair_after_refusal`.
const REPAIR_AFTER_RESULT_SCHEMA_VERSION: &str = "0.1";

/// Schema version of the `ripr agent repair --phase after` typed-refusal
/// document (`kind: "repair_after_refusal"`). A deliberate named refusal that
/// happens before any verify document exists (a diverged HEAD, drifted
/// analysis inputs, a no-movement verify refusal) exits 3 with this document
/// on stdout, so the phase keeps its one-stdout-document contract on every
/// exit-3 path. Its version is distinct from the success envelope's `0.1`
/// and the bare verify document's `0.3`, so every after-phase stdout shape
/// stays identifiable from `schema_version` alone.
const REPAIR_AFTER_REFUSAL_SCHEMA_VERSION: &str = "0.2";

/// The `repair_after_failure` stdout envelope (#6033): an after phase whose
/// edit cage finished the attempt as not receipt-ready (violated,
/// incomparable, stale). Its own version keeps every after-phase stdout
/// shape identifiable from `schema_version` alone; the exit code for this
/// path stays `2` — the attempt is terminal and the recovery is a new
/// attempt, not a retry of this one.
const REPAIR_AFTER_FAILURE_SCHEMA_VERSION: &str = "0.4";

/// #8872: the before phase is driven from `cli::run` before dispatch reaches
/// [`agent`], so it resolves the root through this same owner there.
pub(in crate::cli) fn resolve_agent_repair_root(
    options: &mut AgentRepairOptions,
) -> Result<(), String> {
    let prefix = super::check::resolve_implicit_command_root_refusing(
        &mut options.root,
        options.root_explicit,
    )?;
    // A member-relative `file:line` selector binds to the invocation directory
    // before subject translation, locking or publication, so it can never
    // suffix-match a sibling member. Structured ids pass through unchanged.
    if let Some(item) = options.seam_id.take() {
        options.seam_id = Some(super::check::bind_member_selector_item(
            prefix.as_deref(),
            &options.root,
            &item,
        )?);
    }
    Ok(())
}

/// #8872: the same implicit workspace root `ripr check` uses, for the agent
/// subcommands that default `--root` to `.`; `--root .` opts out. Relative
/// `verify` snapshot paths typed from a member directory stay bound to that
/// directory. Runs after the help short-circuit so `--help` stays inert.
///
/// #12417: the gate refusal of the `status` spelling is the same typed
/// decision the façade's `ripr status` emits (code `unanchored_root`, exit 3,
/// empty stdout); the other spellings keep their root-resolution error
/// convention (exit 2, the plain cause on stderr, no code line).
fn resolve_agent_command_root(command: &mut AgentCommand) -> Result<(), CommandError> {
    match command {
        AgentCommand::Start(options) => {
            resolve_implicit_command_root_refusing(&mut options.root, options.root_explicit)?;
        }
        AgentCommand::Card(options) => {
            resolve_implicit_command_root_refusing(&mut options.root, options.root_explicit)?;
        }
        AgentCommand::Status(options) => {
            resolve_implicit_command_root_refusing(&mut options.root, options.root_explicit)
                .map_err(|message| {
                    CommandError::Decision(
                        crate::app::task_first::RepairRefusalCode::UnanchoredRoot
                            .message_with_stderr_line(&message),
                    )
                })?;
        }
        AgentCommand::Repair(options) => resolve_agent_repair_root(options)?,
        // #8902: the artifact-consuming siblings. A `--json` run that fails to
        // resolve the root is a post-argv failure, so it still writes the
        // #7331 refusal envelope (keyed to the root as typed) before stderr.
        AgentCommand::Brief(options) => {
            let base = match &options.working_set {
                AgentBriefWorkingSet::Base(base) => Some(base.clone()),
                _ => None,
            };
            let prefix = resolve_json_command_root(
                &mut options.root,
                options.root_explicit,
                output::agent_brief::AGENT_BRIEF_SCHEMA_VERSION,
                base.as_deref(),
                options.json,
            )?;
            // `--diff` and `--files` are root-relative inputs of the brief:
            // an existing member-relative file binds to the invocation
            // directory; a missing one is passed through so the brief's own
            // confinement/read diagnostics stay reachable.
            match &mut options.working_set {
                AgentBriefWorkingSet::Diff(path) => {
                    bind_existing_member_file(prefix.as_deref(), &options.root, path);
                }
                AgentBriefWorkingSet::Files(paths) => {
                    for path in paths {
                        bind_existing_member_file(prefix.as_deref(), &options.root, path);
                    }
                }
                AgentBriefWorkingSet::Base(_) | AgentBriefWorkingSet::SeamId(_) => {}
            }
        }
        AgentCommand::Packet(options) => {
            resolve_json_command_root(
                &mut options.root,
                options.root_explicit,
                app::AGENT_SEAM_PACKET_SCHEMA_VERSION,
                None,
                options.json,
            )?;
            // `--gap-ledger` is read as typed from the invocation directory,
            // the same file the operator named, so it needs no rebinding.
        }
        AgentCommand::VerifyExecute(options) => {
            let prefix = match resolve_implicit_command_root_refusing(
                &mut options.root,
                options.root_explicit,
            ) {
                Ok(prefix) => prefix,
                Err(error) => {
                    // The typed disposition is the contract on every
                    // terminal state, so an unresolvable root answers in
                    // that shape.
                    print!(
                        "{}",
                        app::verification_execution::render_unusable_root(&error)
                    );
                    return Err(CommandError::Failure(error));
                }
            };
            bind_existing_member_file(prefix.as_deref(), &options.root, &mut options.packet);
        }
        AgentCommand::Receipt(options) => {
            let prefix =
                resolve_implicit_command_root_refusing(&mut options.root, options.root_explicit)?;
            bind_existing_member_file(prefix.as_deref(), &options.root, &mut options.verify_json);
        }
        AgentCommand::ReviewSummary(options) => {
            resolve_implicit_command_root_refusing(&mut options.root, options.root_explicit)?;
        }
        AgentCommand::Verify(options) => {
            let prefix =
                resolve_implicit_command_root_refusing(&mut options.root, options.root_explicit)?;
            for path in [&mut options.before, &mut options.after] {
                let bound = bind_member_selector_file(
                    prefix.as_deref(),
                    &options.root,
                    &path.to_string_lossy(),
                )?;
                *path = PathBuf::from(bound);
            }
        }
        _ => {}
    }
    Ok(())
}

/// #8902: bind a member-relative input file to the invocation directory when
/// it exists there; a file that does not exist is left as typed so the
/// command's own read/confinement diagnostic names it.
fn bind_existing_member_file(prefix: Option<&str>, root: &Path, path: &mut PathBuf) {
    if let Ok(bound) = bind_member_selector_file(prefix, root, &path.to_string_lossy()) {
        *path = PathBuf::from(bound);
    }
}

/// Resolve the implicit root for a command whose `--json` mode answers a
/// root-resolution failure with the #7331 refusal envelope (root-unusable
/// family), keyed to the root as typed; prose runs return the bare error.
fn resolve_json_command_root(
    root: &mut PathBuf,
    root_explicit: bool,
    schema_version: &'static str,
    base: Option<&str>,
    json: bool,
) -> Result<Option<String>, String> {
    let typed_root = root.clone();
    resolve_implicit_command_root_refusing(root, root_explicit).map_err(|error| {
        if !json {
            return error;
        }
        refuse_json_envelope(
            schema_version,
            "repo",
            None,
            &typed_root,
            base,
            CoreError::repository_root_unusable(error),
        )
    })
}

pub(in crate::cli) fn agent(args: &[String]) -> Result<(), CommandError> {
    let mut command = parse_agent_args(args)?;
    if let Some(result) = agent_dispatch::run_agent_help_command(&command) {
        return result.map_err(CommandError::from);
    }
    resolve_agent_command_root(&mut command)?;

    match command {
        // An unknown `--seam-id` is a typed refusal (exit 3), like `agent
        // card`, `agent stub` and `agent packet`; other failures stay exit 2.
        AgentCommand::Start(options) => run_agent_start(options),
        AgentCommand::Brief(options) => run_agent_brief(options).map_err(CommandError::from),
        AgentCommand::Packet(options) => run_agent_packet(options),
        // #5007: `agent card` refusals are typed like its siblings: the
        // adapter classifies deliberate named refusals (rendering the
        // versioned `agent_card_refusal` envelope on stdout under `--json`,
        // with the prose on stderr)
        // and maps them to the decision exit code 3; operational failures
        // stay exit 2.
        AgentCommand::Card(options) => super::agent_card::run_agent_card(options),
        // A named stub refusal is a decision (exit 3); a failed read or
        // analysis stays exit 2.
        AgentCommand::Stub(options) => super::agent_stub::run_agent_stub(options),
        // A deliberate named refusal (drifted analysis inputs, no movement)
        // maps to exit code 3, as it does inside `repair --phase after`.
        // Stdout stays empty on every refusal: the release negative corpus
        // (RIPR-SPEC-0134) treats a rendered stdout on rejection as a breach,
        // because the verify command's stdout is the verify artifact.
        AgentCommand::Verify(options) => {
            run_agent_verify(options).map_err(AgentVerifyError::into_command_error)
        }
        // Typed refusals carry the Decision variant (exit code 3).
        AgentCommand::VerifyExecute(options) => run_agent_verify_execute(options),
        AgentCommand::Receipt(options) => run_agent_receipt(options).map_err(CommandError::from),
        AgentCommand::Status(options) => run_agent_status(options).map_err(CommandError::from),
        AgentCommand::ReviewSummary(options) => {
            run_agent_review_summary(options).map_err(CommandError::from)
        }
        // After-phase refusals carry the Decision variant (exit code 3).
        AgentCommand::Repair(options) => run_agent_repair(options),
        help_command @ (AgentCommand::Help
        | AgentCommand::StartHelp
        | AgentCommand::BriefHelp
        | AgentCommand::PacketHelp
        | AgentCommand::CardHelp
        | AgentCommand::StubHelp
        | AgentCommand::VerifyHelp
        | AgentCommand::VerifyExecuteHelp
        | AgentCommand::ReceiptHelp
        | AgentCommand::StatusHelp
        | AgentCommand::ReviewSummaryHelp
        | AgentCommand::RepairHelp) => agent_dispatch::run_agent_help_command(&help_command)
            .unwrap_or_else(|| Err("agent help command was not dispatched".to_string()))
            .map_err(CommandError::from),
    }
}

/// The refusal for a known seam that `agent start` selection excluded: a
/// policy omission names the policy reason and its inspection hint; a seam
/// policy permits (a static limitation: opaque or `*_unknown`) has no
/// repairable gap, so no workflow starts, and the recovery is its inspection
/// packet (#10712).
fn known_seam_start_refusal(
    root: &Path,
    seam_id: &str,
    class: crate::analysis::seams::SeamGripClass,
    policy: AgentBriefPolicy<'_>,
    file: Option<&Path>,
) -> CoreError {
    match policy.omission_reason_for_class(class, file) {
        Some(reason) => CoreError::seam_policy_omitted(format!(
            "agent start seam_id {seam_id} {reason}. {}",
            policy_omitted_seam_hint(root, seam_id)
        )),
        None => CoreError::seam_not_actionable(format!(
            "agent start seam_id {seam_id} is {}, a static limitation with no repairable gap, so no workflow starts. Inspect it with `ripr agent packet --root {} --seam-id {} --json`.",
            class.as_str(),
            crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
                &root.to_string_lossy()
            )),
            crate::agent::loop_commands::shell_arg(seam_id)
        )),
    }
}

/// A seam-selection typed refusal (exit 3): the id is unknown, or the seam is
/// known but agent policy withholds it (#10712).
fn is_seam_refusal(error: &CoreError) -> bool {
    matches!(
        error.check_failure_kind(),
        Some(
            crate::core_error::CheckFailureKind::SeamIdUnknown
                | crate::core_error::CheckFailureKind::SeamPolicyOmitted
                | crate::core_error::CheckFailureKind::SeamNotActionable
        )
    )
}

fn run_agent_start(options: AgentStartOptions) -> Result<(), CommandError> {
    let json = options.json;
    let written = write_agent_start(options).map_err(|error| {
        if is_seam_refusal(&error) {
            CommandError::Decision(String::from(error))
        } else {
            CommandError::Failure(String::from(error))
        }
    })?;
    if json {
        // Machine-readable mode: one JSON document with the same information
        // the prose lines carry. The prose output remains the default.
        let rendered = render_agent_start_json(&written).map_err(CommandError::Failure)?;
        print!("{rendered}");
        return Ok(());
    }
    for line in agent_start_prose_lines(&written) {
        println!("{line}");
    }
    Ok(())
}

/// The default human output of `agent start`: one `Wrote <path>` line per
/// written workflow artifact, then the first missing-input command when one
/// exists.
fn agent_start_prose_lines(written: &AgentStartWritten) -> Vec<String> {
    let mut lines = written
        .paths
        .iter()
        .map(|path| format!("Wrote {}", output::path::human_path(path)))
        .collect::<Vec<_>>();
    if let Some(next) = &written.next_command {
        lines.push(format!("Next: {next}"));
    }
    lines
}

/// Render the `ripr agent start --json` document. Field names match the
/// workflow manifest's `outputs` block (`workflow_manifest`,
/// `commands_markdown`, `agent_brief`) and the agent status `next_command`
/// name; `next_command` is `null` when every workflow input is present.
fn render_agent_start_json(written: &AgentStartWritten) -> Result<String, String> {
    use crate::agent::loop_commands::{
        WORKFLOW_AGENT_BRIEF_ARTIFACT, WORKFLOW_COMMANDS_MARKDOWN_ARTIFACT,
        WORKFLOW_MANIFEST_ARTIFACT,
    };
    let paths = &written.paths;
    // Match each path by artifact identity, not write order: a future
    // reorder (or an added artifact) in `write_agent_start` must not
    // silently remap fields.
    let path_for = |artifact: &str| -> Option<String> {
        let file_name = std::path::Path::new(artifact).file_name()?;
        paths
            .iter()
            .find(|path| path.file_name() == Some(file_name))
            .map(|path| path.display().to_string())
    };
    let value = serde_json::json!({
        "schema_version": app::agent_workflow::AGENT_WORKFLOW_SCHEMA_VERSION,
        "tool": "ripr",
        "kind": "agent_start",
        "workflow": {
            "workflow_manifest": path_for(WORKFLOW_MANIFEST_ARTIFACT),
            "commands_markdown": path_for(WORKFLOW_COMMANDS_MARKDOWN_ARTIFACT),
            "agent_brief": path_for(WORKFLOW_AGENT_BRIEF_ARTIFACT),
        },
        "next_command": written.next_command,
    });
    output::json::render_pretty_with_newline(&value, "agent start")
}

/// The one agent-side inventory load (#13340). A walk whose evidence warm
/// failed carries opaque stand-ins for every seam, so no agent packet, start,
/// before phase or snapshot may be built from it: the shared
/// `require_complete_evidence` owner refuses with the `producer_failure` error.
fn complete_agent_seam_inventory(
    root: &Path,
    config: &RiprConfig,
    consumer: &str,
) -> Result<analysis::ClassifiedSeamsReport, String> {
    let report = analysis::inventory_classified_seams_report_at_with_config(root, config)?;
    report.require_complete_evidence(consumer)?;
    Ok(report)
}

/// Files written by `agent start` and the first missing-input command.
struct AgentStartWritten {
    paths: Vec<PathBuf>,
    next_command: Option<String>,
}

fn write_agent_start(options: AgentStartOptions) -> Result<AgentStartWritten, CoreError> {
    ensure_command_root(&options.root, "agent start")?;
    ensure_agent_start_out_contained(&options.root, &options.out_dir)?;
    let (input, config) = load_root_input_and_config(&options.root)?;
    let report = complete_agent_seam_inventory(&input.root, &config, "agent start")?;
    write_agent_start_with_report(&options, &input, &config, &report)
}

/// `write_agent_start` over one caller-supplied inventory (#5301 item 1):
/// the before phase shares a single `ClassifiedSeamsReport` across packet,
/// start, and snapshot instead of reloading the same classified seams three
/// times. The standalone route above loads its own report; the bytes are
/// identical either way because the root and config are the same.
fn write_agent_start_with_report(
    options: &AgentStartOptions,
    input: &app::CheckInput,
    config: &RiprConfig,
    report: &analysis::ClassifiedSeamsReport,
) -> Result<AgentStartWritten, CoreError> {
    let working_set = AgentBriefResolvedWorkingSet::seam_id(options.seam_id.clone());
    let mut selection = select_agent_brief_seams(
        &report.classified,
        &working_set,
        1,
        AgentBriefPolicy::from_config(config),
    );
    if selection.top_seams.is_empty() {
        // Like `agent packet`: an id absent from the inventory is the unknown
        // refusal, and a known seam that agent policy withholds is the
        // policy-omitted refusal naming the policy reason. Both are typed
        // refusals (exit 3), never a "not found" for a seam the inventory has.
        let entry = report
            .classified
            .iter()
            .find(|entry| entry.seam.id().as_str() == options.seam_id);
        let Some(entry) = entry else {
            return Err(CoreError::seam_id_unknown(format!(
                "agent start seam_id {} was not found. {}",
                options.seam_id,
                unknown_seam_id_hint(&options.root, &options.seam_id)
            )));
        };
        return Err(known_seam_start_refusal(
            &options.root,
            &options.seam_id,
            entry.class,
            AgentBriefPolicy::from_config(config),
            Some(entry.seam.file()),
        ));
    }
    // The shared repair-admission gate decides every other start: a seam
    // `ripr repair` and `agent card` report as not repair-ready must not
    // write a workflow either (#10712).
    if let Some(entry) = report
        .classified
        .iter()
        .find(|entry| entry.seam.id().as_str() == options.seam_id)
        && let Some(refusal) = app::task_first::repair_start_refusal_for_entry(
            &options.root,
            entry,
            AgentBriefPolicy::from_config(config),
        )
    {
        let reason = refusal.reason;
        return Err(CoreError::seam_not_actionable(format!(
            "agent start seam_id {} is not repair-eligible: {reason}; no workflow starts. Inspect it with `ripr agent packet --root {} --seam-id {} --json`.",
            options.seam_id,
            crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
                &options.root.to_string_lossy()
            )),
            crate::agent::loop_commands::shell_arg(&options.seam_id)
        )));
    }
    add_agent_brief_provenance_warning(&input.root, &mut selection);
    // #14683: the started brief names a head-only arm seam's result, as
    // `agent brief --json` does for the same seam.
    crate::app::agent_brief::attach_agent_brief_arm_results(&input.root, &mut selection);

    let out_dir = resolve_agent_start_out_dir(&input.root, &options.out_dir);
    std::fs::create_dir_all(&out_dir).map_err(|err| {
        format!(
            "create {} failed: {err}; check you can create files under that directory, then rerun",
            out_dir.display()
        )
    })?;

    let agent_brief_json = output::agent_brief::render_agent_brief_json(
        &input.root,
        &input.mode,
        config,
        &working_set,
        &selection,
    )?;
    let agent_brief_path = out_dir.join("agent-brief.json");
    write_text_file(&agent_brief_path, &agent_brief_json)?;

    let manifest = app::agent_workflow::build_agent_workflow_manifest(
        &input.root,
        &options.root,
        &input.mode,
        &out_dir,
        &options.seam_id,
        &agent_brief_json,
    )?;
    let workflow_json = output::agent_workflow::render_agent_workflow_json(&manifest)?;
    let commands_md = output::agent_workflow::render_agent_workflow_commands_md(&manifest);
    let workflow_path = out_dir.join("workflow.json");
    let commands_path = out_dir.join("commands.md");
    write_text_file(&workflow_path, &workflow_json)?;
    write_text_file(&commands_path, &commands_md)?;

    Ok(AgentStartWritten {
        paths: vec![workflow_path, commands_path, agent_brief_path],
        next_command: manifest
            .missing_inputs
            .first()
            .map(|next| next.command.clone()),
    })
}

fn run_agent_brief(options: AgentBriefOptions) -> Result<(), String> {
    let json = options.json;
    match render_agent_brief(&options) {
        Ok(rendered) => {
            println!("{rendered}");
            Ok(())
        }
        // #7331: a `--json` brief that fails after argv parsing writes the
        // shared refusal envelope (keyed with the agent brief schema
        // version) before the prose error reaches stderr.
        Err(error) => Err(refuse_agent_brief(&options, error, json)),
    }
}

/// The refusal envelope context for `agent brief --json` (#7331): the
/// brief's own schema version, repo scope, and the caller-supplied base
/// echoed when the working set selected one.
fn refuse_agent_brief(options: &AgentBriefOptions, error: CoreError, json: bool) -> String {
    if !json {
        return error.to_string();
    }
    let base = match &options.working_set {
        crate::cli::agent::AgentBriefWorkingSet::Base(base) => Some(base.as_str()),
        _ => None,
    };
    refuse_json_envelope(
        output::agent_brief::AGENT_BRIEF_SCHEMA_VERSION,
        "repo",
        None,
        &options.root,
        base,
        error,
    )
}

fn render_agent_brief(options: &AgentBriefOptions) -> Result<String, CoreError> {
    ensure_command_root(&options.root, "agent brief")
        .map_err(CoreError::repository_root_unusable)?;
    let (input, config) = load_root_input_and_config(&options.root)
        .map_err(|err| config_load_refusal(&options.root, err))?;

    let working_set = resolve_agent_brief_working_set(&input.root, &options.working_set)?;
    let (classified, _) = analysis::inventory_classified_seams_at_with_config(&input.root, &config)
        .map_err(CoreError::from)?;
    let mut selection = select_agent_brief_seams(
        &classified,
        &working_set,
        options.max_seams,
        AgentBriefPolicy::from_config(&config),
    );
    route_preview_only_empty_brief(&input.root, &config, &working_set, &mut selection);
    add_agent_brief_provenance_warning(&input.root, &mut selection);
    crate::app::agent_brief::attach_agent_brief_arm_results(&input.root, &mut selection);
    let render = if options.line_ranges {
        output::agent_brief::render_agent_brief_line_ranges_json
    } else {
        output::agent_brief::render_agent_brief_json
    };
    render(&input.root, &input.mode, &config, &working_set, &selection).map_err(CoreError::from)
}

/// #13791: an empty brief over a scope whose changed code is TypeScript or
/// Python preview only says so in one line and names the route that works,
/// instead of "under the current config", which implies a config change
/// would help. The seam inventory is Rust-only, so none would. Only the
/// empty-scope warning is replaced; a brief that shows seams, or a scope
/// with Rust or other changed code, keeps its wording. The #13571 sibling
/// branch below covers the opposite case — Python code whose adapter is
/// not enabled at all — where a config change is exactly the fix.
///
/// The route's `check` replays the brief's own input: a saved patch through
/// `--diff` (resolved by the brief's diff path owner), a base through
/// `--base`, and a `--files` selection as the current diff, worded so it is
/// not presented as equivalent. A diff-derived scope classifies every path
/// the diff changed, so a Rust file whose hunks only remove lines keeps the
/// generic wording; a diff that deletes a whole file keeps it too.
fn route_preview_only_empty_brief(
    root: &Path,
    config: &RiprConfig,
    working_set: &AgentBriefResolvedWorkingSet,
    selection: &mut AgentBriefSelection<'_>,
) {
    if !selection.top_seams.is_empty() {
        return;
    }
    use app::agent_brief::AgentBriefWorkingSetSource;
    let scope_paths = match working_set.source {
        AgentBriefWorkingSetSource::Diff | AgentBriefWorkingSetSource::Base => {
            match working_set.changed_paths.as_deref() {
                Some(paths) => paths,
                None => return,
            }
        }
        AgentBriefWorkingSetSource::Files | AgentBriefWorkingSetSource::SeamId => {
            &working_set.files
        }
    };
    let languages =
        app::task_first::preview_only_scope_languages(scope_paths, &config.languages.enabled);
    // #13571: when the preview predicate stays empty because Python is not
    // enabled at all (a flat-layout repo with no marker and no `ripr.toml`),
    // the generic "under the current config" line is misleading in the
    // other direction: a config change is exactly what would help, and
    // `ripr check` analyzed none of the change. Name that enable step
    // before the `check` route, mirroring `agent_status`'s
    // disabled-language wording; never claim no config change adds a seam.
    let disabled_python = if languages.is_empty() {
        app::task_first::disabled_python_scope_languages(scope_paths, &config.languages.enabled)
    } else {
        Vec::new()
    };
    if languages.is_empty() && disabled_python.is_empty() {
        return;
    }
    let resolved_diff = match working_set.diff.as_deref() {
        Some(diff) => {
            match crate::cli::commands_agent_support::validate_agent_brief_diff_path(root, diff) {
                Ok(resolved) => Some(resolved),
                Err(_) => return,
            }
        }
        None => None,
    };
    let input = match (
        working_set.source,
        &resolved_diff,
        working_set.base.as_deref(),
    ) {
        (_, Some(diff), _) => app::task_first::PreviewCheckInput::Diff(diff),
        (_, None, Some(base)) => app::task_first::PreviewCheckInput::Base(base),
        (AgentBriefWorkingSetSource::Files, None, None) => {
            app::task_first::PreviewCheckInput::CurrentDiffNotFiles
        }
        _ => app::task_first::PreviewCheckInput::Default,
    };
    let prefix = "No seams matched the requested scope (source: ";
    let Some(warning) = selection
        .warnings
        .iter_mut()
        .find(|warning| warning.starts_with(prefix))
    else {
        return;
    };
    if !languages.is_empty() {
        *warning = format!(
            "No seams matched the requested scope (source: {}): the changed code is {} preview code; {}.",
            working_set.source.as_str(),
            languages.join(" and "),
            app::task_first::preview_seam_route(root, input, &languages)
        );
    } else {
        *warning = format!(
            "No seams matched the requested scope (source: {}): the changed code is Python, but Python is not enabled in ripr.toml [languages], so ripr did not analyze it; add \"python\" to `[languages] enabled` in ripr.toml, then run `{}` {}.",
            working_set.source.as_str(),
            app::task_first::preview_check_command(root, input),
            app::task_first::preview_check_findings(input)
        );
    }
}

fn add_agent_brief_provenance_warning(root: &Path, selection: &mut AgentBriefSelection<'_>) {
    // A supplied diff has no base even in a committed Git checkout. Probe the
    // same HEAD/worktree adapters used by the artifact producer instead of
    // inferring verification provenance from either brief route's selector.
    let provenance = crate::agent::artifact::current_git_head(root)
        .and_then(|_| crate::agent::artifact::current_git_worktree_status(root));
    if let Err(error) = provenance {
        selection.warnings.push(format!(
            "{} This root's Git/revision provenance is unavailable: {error}. Saved-patch analysis and agent brief remain supported; use an existing Git checkout with a committed HEAD and available worktree status for the snapshot/verify flow.",
            crate::agent::artifact::VERIFY_GIT_PROVENANCE_REQUIREMENT,
        ));
    }
}

fn run_agent_packet(options: AgentPacketOptions) -> Result<(), CommandError> {
    let json = options.json;
    // #7331 review: the root check is below argv parsing, so a `--json`
    // packet run with an unusable `--root` refuses through the same
    // envelope instead of exiting 2 with empty stdout.
    if let Err(err) = ensure_command_root(&options.root, "agent packet") {
        let error = CoreError::repository_root_unusable(err);
        let message = refuse_agent_packet(&options, error, json).unwrap_or_else(|failure| failure);
        return Err(CommandError::Failure(message));
    }
    match render_agent_packet(&options) {
        Ok(rendered) => {
            print!("{rendered}");
            Ok(())
        }
        // #7331: a `--json` packet that fails after argv parsing writes the
        // shared refusal envelope (keyed with the packet schema version)
        // before the prose error reaches stderr. This is the exact step
        // `agent brief`'s documented `next.inspect_packet` loop drives, so
        // the machine channel survives the failure.
        //
        // An unknown `--seam-id` is a typed refusal, not a could-not-complete
        // failure: exit 3, like `agent card` and `agent stub` for the same
        // cause. Every other packet failure stays exit 2.
        Err(error) => {
            let unknown_seam = is_seam_refusal(&error);
            match refuse_agent_packet(&options, error, json) {
                Ok(message) if unknown_seam => Err(CommandError::Decision(message)),
                Ok(message) | Err(message) => Err(CommandError::Failure(message)),
            }
        }
    }
}

/// The refusal envelope context for `agent packet --json` (#7331): the
/// packet schema version and repo scope.
///
/// `Err` means the envelope could not be rendered or written to stdout, so no
/// machine answer was delivered (an operational failure even for an unknown
/// seam); `Ok` is the prose error for stderr.
fn refuse_agent_packet(
    options: &AgentPacketOptions,
    error: CoreError,
    json: bool,
) -> Result<String, String> {
    if !json {
        return Ok(error.to_string());
    }
    refuse_json_envelope_checked(
        app::AGENT_SEAM_PACKET_SCHEMA_VERSION,
        "repo",
        None,
        &options.root,
        None,
        error,
    )
}

/// Recovery for an unknown `--seam-id`. Cold agents most often pass one of
/// the IDs `ripr check` prints (`probe:...` finding ID, `gap:...` canonical
/// gap ID); the error must name that family mismatch and the equivalent
/// command that accepts the ID — `ripr repair` resolves both namespaces to
/// the repair seam (#8166) — plus where seam IDs come from, instead of
/// leaving "not found" as a dead end. The pilot command names the same root
/// the failing call used.
pub(super) fn unknown_seam_id_hint(root: &Path, seam_id: &str) -> String {
    // `bound_root` over the raw path, like the LSP routes: `display_path`
    // would turn a literal backslash in a Unix path into a separator (#4287).
    let root = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &root.to_string_lossy(),
    ));
    let pilot = format!(
        "`ripr pilot --root {root}` to list current repair IDs with their exact `ripr agent repair` commands."
    );
    if seam_id.starts_with("probe:") {
        format!(
            "`probe:...` is a `ripr check` finding ID, not a seam ID; `ripr repair <finding-id> --root {root}` resolves it to its repair seam, or run {pilot}"
        )
    } else if seam_id.starts_with("repo-probe:") {
        format!(
            "`repo-probe:...` is a `ripr check` finding ID, not a seam ID; `ripr repair <finding-id> --root {root}` resolves it to its repair seam, or run {pilot}"
        )
    } else if seam_id.starts_with("gap:") {
        format!(
            "`gap:...` is a `ripr check` canonical gap ID, not a seam ID; `ripr repair <gap-id> --root {root}` resolves it to its repair seam, or run {pilot}"
        )
    } else {
        format!("Run {pilot}")
    }
}

/// Translate a cross-namespace `--seam-id` for `agent repair --phase
/// before` (#8166 residual): a `probe:`/`repo-probe:` finding ID, a canonical
/// `gap:` ID, or a `file:line` location that names exactly one seam through
/// the shared repair resolver proceeds under that seam's ID. An exact seam
/// ID (and any other shape) keeps the existing flow untouched, so its
/// packet-owned not-found refusal is unchanged. Ambiguous and ineligible
/// mappings are deliberate decisions naming the equivalent
/// `ripr agent repair --seam-id` retry; a stale mapping is a deliberate
/// refusal in this command's own terms — the shared resolver has just run
/// and returned `Unknown`, so promising the `ripr repair` route again would
/// be circular. The packet surface's not-found wording
/// ([`unknown_seam_id_hint`]) stays for the surfaces that do not translate.
pub(in crate::cli) fn translate_agent_repair_seam_id(
    root: &Path,
    seam_id: &str,
) -> Result<String, crate::cli::CommandError> {
    // A stale id is the same typed unknown-seam refusal (exit 3) that a plain
    // unknown seam id, `agent card`, `agent stub`, `agent start` and
    // `agent packet` give (docs/EXIT_CODES.md); only an operational failure
    // of the resolver exits 2.
    translate_seam_id_for(SeamIdSurface::Repair, root, seam_id).map_err(|error| match error {
        SeamIdTranslateError::Refused(message) | SeamIdTranslateError::Stale(message) => {
            crate::cli::CommandError::Decision(message)
        }
        SeamIdTranslateError::Operational(message) => crate::cli::CommandError::Failure(message),
    })
}

/// Why [`translate_seam_id_for`] did not produce a seam id. Only the first two
/// are statements about the id; an operational failure (a broken `ripr.toml`,
/// a truncated inventory, an analysis error) says nothing about the id, so a
/// surface keeps handling it the way it did before translating.
#[derive(Debug)]
pub(in crate::cli) enum SeamIdTranslateError {
    /// The id names several gaps, or a gap that is not repair-eligible.
    Refused(String),
    /// No current seam carries the id.
    Stale(String),
    /// The resolver could not run.
    Operational(String),
}

impl SeamIdTranslateError {
    pub(in crate::cli) fn message(&self) -> &str {
        match self {
            Self::Refused(message) | Self::Stale(message) | Self::Operational(message) => message,
        }
    }
}

/// The command that is asking the shared repair resolver to translate a
/// `--seam-id`. Only the refusal wording differs by surface (its own name and
/// its own equivalent retry); the resolver and its outcomes are shared, so
/// `agent card` and `agent packet` accept exactly the ids `agent repair` does.
#[derive(Clone, Copy)]
pub(in crate::cli) enum SeamIdSurface {
    Repair,
    Card,
    Packet,
}

impl SeamIdSurface {
    fn label(self) -> &'static str {
        match self {
            Self::Repair => "agent repair",
            Self::Card => "agent card",
            Self::Packet => "agent packet",
        }
    }

    /// The retry that names one explicit seam on this surface.
    fn retry(self, root_arg: &str) -> String {
        match self {
            Self::Repair => {
                format!("ripr agent repair --seam-id <seam-id> --root {root_arg} --phase before")
            }
            Self::Card => format!("ripr agent card --seam-id <seam-id> --root {root_arg}"),
            // `agent packet` refuses to parse without `--json`.
            Self::Packet => {
                format!("ripr agent packet --seam-id <seam-id> --root {root_arg} --json")
            }
        }
    }

    /// Only a repair starts an attempt, so only it can say none was started.
    fn no_attempt_note(self) -> &'static str {
        match self {
            Self::Repair => "; no repair attempt was started",
            Self::Card | Self::Packet => "",
        }
    }
}

/// Whether `--seam-id` has a shape the shared repair resolver translates: a
/// `probe:`/`repo-probe:` finding ID, a `gap:` ID, or a `file:line` location
/// (a non-empty file, then `:`, then a positive decimal line, as the resolver's
/// `selector_matches_file_line` reads it). Any other id, even one containing a
/// colon, goes to normal seam lookup untouched.
fn names_cross_namespace_id(seam_id: &str) -> bool {
    if seam_id.starts_with("probe:")
        || seam_id.starts_with("repo-probe:")
        || seam_id.starts_with("gap:")
    {
        return true;
    }
    seam_id.rsplit_once(':').is_some_and(|(file, line)| {
        !file.is_empty()
            && line.bytes().all(|byte| byte.is_ascii_digit())
            && line.bytes().any(|byte| byte != b'0')
    })
}

/// [`translate_agent_repair_seam_id`] for any surface that accepts the same id
/// shapes. An exact seam id (and any other shape) passes through untouched.
pub(in crate::cli) fn translate_seam_id_for(
    surface: SeamIdSurface,
    root: &Path,
    seam_id: &str,
) -> Result<String, SeamIdTranslateError> {
    let label = surface.label();
    if !names_cross_namespace_id(seam_id) {
        return Ok(seam_id.to_string());
    }
    use crate::app::task_first::RepairSubjectOutcome;
    match crate::app::task_first::resolve_repair_subject_outcome(root, seam_id) {
        Ok(RepairSubjectOutcome::Seam(resolved)) => Ok(resolved),
        Ok(RepairSubjectOutcome::Ineligible {
            seam_id: resolved,
            reason,
            ..
        }) => {
            let root_arg = crate::agent::loop_commands::shell_arg(
                &crate::agent::loop_commands::bound_root(&root.to_string_lossy()),
            );
            let note = surface.no_attempt_note();
            Err(SeamIdTranslateError::Refused(format!(
                "{label}: repair ID `{seam_id}` resolves to gap `{resolved}`, which is not repair-eligible: {reason}{note}. Run `ripr pilot --root {root_arg}` to list current repair IDs"
            )))
        }
        Ok(RepairSubjectOutcome::Ambiguous {
            seam_ids,
            descriptions,
        }) => {
            const MAX_LISTED: usize = 8;
            let mut listed: Vec<&str> = descriptions
                .iter()
                .map(String::as_str)
                .take(MAX_LISTED)
                .collect();
            listed.sort_unstable();
            let mut message = format!(
                "{label} seam_id `{seam_id}` names {} gaps; select one explicitly: {}",
                seam_ids.len(),
                listed.join(", ")
            );
            if seam_ids.len() > MAX_LISTED {
                message.push_str(&format!(" (and {} more)", seam_ids.len() - MAX_LISTED));
            }
            let root_arg = crate::agent::loop_commands::shell_arg(
                &crate::agent::loop_commands::bound_root(&root.to_string_lossy()),
            );
            message.push_str(&format!(". Retry: `{}`", surface.retry(&root_arg)));
            Err(SeamIdTranslateError::Refused(message))
        }
        Ok(RepairSubjectOutcome::Unknown) => {
            let root_arg = crate::agent::loop_commands::shell_arg(
                &crate::agent::loop_commands::bound_root(&root.to_string_lossy()),
            );
            if matches!(surface, SeamIdSurface::Repair)
                && let Some(hint) = crate::app::task_first::static_unknown_repair_hint(seam_id)
            {
                return Err(SeamIdTranslateError::Refused(format!(
                    "{label} --seam-id `{seam_id}` cannot start a repair: {hint}"
                )));
            }
            let list = format!("`ripr pilot --root {root_arg}` to list current repair IDs");
            // The shared resolver just ran and returned `Unknown`, so the
            // packet surface's `ripr repair <finding-id>` recovery route
            // would repeat the refusal that failed; name the stale state in
            // this command's terms instead (#8685).
            let language = crate::app::task_first::non_rust_item_language(seam_id);
            let preview = crate::app::task_first::preview_item_language(seam_id)
                .filter(|_| matches!(surface, SeamIdSurface::Card | SeamIdSurface::Packet));
            let message = if let Some(language) = preview {
                // #13791: the inspection surfaces name the id's family (a
                // finding or gap id, not a seam id) by its shape alone, so the
                // wording says "shaped like" rather than vouching that the
                // finding still exists, and name the working preview
                // route in one line, so an agent can tell this from a truly
                // unknown id. The start stays conditional on `check`
                // printing it: the shared readiness owner decides that.
                let family = if seam_id.starts_with("gap:") {
                    "canonical gap ID"
                } else {
                    "finding ID"
                };
                format!(
                    "{label} --seam-id `{seam_id}` is shaped like a {language} preview {family} from ripr check, not a seam ID; {}",
                    crate::app::task_first::preview_seam_route(
                        root,
                        crate::app::task_first::PreviewCheckInput::Default,
                        &[language]
                    )
                )
            } else if let Some(language) = language {
                format!(
                    "{label} --seam-id `{seam_id}` names no current seam in the selected root: {}{}",
                    crate::app::task_first::no_seam_inventory_reason(language, ""),
                    crate::app::task_first::gap_bound_start_pointer(language)
                )
            } else if seam_id.starts_with("probe:") || seam_id.starts_with("repo-probe:") {
                format!(
                    "{label} --seam-id `{seam_id}` names no current seam in the selected root; the `ripr check` finding ID is stale or maps to no current seam; run {list}"
                )
            } else {
                format!(
                    "{label} --seam-id `{seam_id}` names no current seam in the selected root; run {list}"
                )
            };
            Err(SeamIdTranslateError::Stale(message))
        }
        Err(error) => Err(SeamIdTranslateError::Operational(error)),
    }
}

/// Policy omission needs inspection of the policy, not a new seam listing.
/// Shared with the card's typed remedy so prose and machine guidance agree.
pub(super) fn policy_omitted_seam_remedy_route(root: &Path, seam_id: &str) -> String {
    let root = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &root.to_string_lossy(),
    ));
    format!(
        "ripr agent brief --root {root} --seam-id {} --json",
        crate::agent::loop_commands::shell_arg(seam_id)
    )
}

pub(super) fn policy_omitted_seam_hint(root: &Path, seam_id: &str) -> String {
    let remedy = policy_omitted_seam_remedy_route(root, seam_id);
    format!(
        "Inspect the agent policy with `{remedy}`; re-listing cannot change this policy decision."
    )
}

fn render_agent_packet(options: &AgentPacketOptions) -> Result<String, CoreError> {
    let root = crate::agent::loop_commands::bound_root(&options.root.to_string_lossy());
    render_agent_packet_with_context(
        options,
        output::agent_seam_packets::PacketCommandContext::Standalone { root: &root },
    )
}

fn render_agent_packet_with_context(
    options: &AgentPacketOptions,
    context: output::agent_seam_packets::PacketCommandContext<'_>,
) -> Result<String, CoreError> {
    if let (Some(gap_ledger), Some(gap_id)) = (&options.gap_ledger, &options.gap_id) {
        return render_agent_packet_from_gap_ledger(&options.root, gap_ledger, gap_id)
            .map_err(CoreError::from);
    }

    let seam_id = options.seam_id.as_deref().ok_or_else(|| {
        CoreError::from(format!("agent packet requires --seam-id or --gap-ledger with --gap-id; pass `--seam-id <id>`, or pass both `--gap-ledger <path>` and `--gap-id <id>`. {SEAM_ID_SOURCE_HINT}"))
    })?;
    // Any id `ripr check` or `ripr pilot` prints works: the shared repair
    // resolver maps a finding id, gap id or `file:line` to its seam, and an
    // exact seam id passes through. A refused mapping is a typed refusal.
    // A broken config is the config refusal it always was, not a statement
    // about the id, so it is read before the resolver runs.
    load_for_root(&options.root).map_err(|err| config_load_refusal(&options.root, err))?;
    let seam_id =
        translate_seam_id_for(SeamIdSurface::Packet, &options.root, seam_id).map_err(|error| {
            match error {
                SeamIdTranslateError::Operational(message) => CoreError::from(message),
                other => CoreError::seam_id_unknown(other.message().to_string()),
            }
        })?;
    let seam_id = seam_id.as_str();
    let config =
        load_for_root(&options.root).map_err(|err| config_load_refusal(&options.root, err))?;
    let report = complete_agent_seam_inventory(&options.root, &config, "agent packet")
        .map_err(CoreError::from)?;
    render_agent_packet_for_seam_with_report(
        &options.root,
        seam_id,
        &config,
        &report,
        context,
        "agent packet seam_id",
    )
}

/// The `--seam-id` packet route over one caller-supplied inventory (#5301
/// item 1): the before phase shares a single `ClassifiedSeamsReport` across
/// packet, start, and snapshot instead of reloading the same classified
/// seams three times. The standalone route above loads its own report; the
/// bytes are identical either way because the root and config are the same.
fn render_agent_packet_for_seam_with_report(
    root: &Path,
    seam_id: &str,
    config: &RiprConfig,
    report: &analysis::ClassifiedSeamsReport,
    context: output::agent_seam_packets::PacketCommandContext<'_>,
    // The command the user ran, so a refusal names it: the before phase of
    // `agent repair` shares this renderer but is not `agent packet` (#15257).
    surface: &str,
) -> Result<String, CoreError> {
    let entry = report
        .classified
        .iter()
        .find(|entry| entry.seam.id().as_str() == seam_id)
        .ok_or_else(|| {
            // A capped inventory can lack a seam the repair resolver found after
            // widening its own cap, so "not found" would send the reader to a
            // listing that cannot show it: say the inventory was cut.
            if let Some(info) = report.limit_info.as_ref().filter(|info| info.is_truncated()) {
                return CoreError::seam_id_unknown(format!(
                    "{surface} {seam_id} was not found in the truncated seam inventory ({} of {} seams analyzed); {}",
                    info.analyzed,
                    info.total,
                    crate::app::task_first::WIDEN_SEAM_BUDGET
                ));
            }
            CoreError::seam_id_unknown(format!(
                "{surface} {seam_id} was not found. {}",
                unknown_seam_id_hint(root, seam_id)
            ))
        })?;

    let policy = AgentBriefPolicy::from_config(config);
    if let Some(reason) = policy.omission_reason_for_class(entry.class, Some(entry.seam.file())) {
        return Err(CoreError::seam_policy_omitted(format!(
            "{surface} {seam_id} {reason}. {}",
            policy_omitted_seam_hint(root, seam_id)
        )));
    }

    Ok(output::agent_seam_packets::render_agent_seam_packet_json_with_context(entry, context))
}

fn run_agent_verify(options: AgentVerifyOptions) -> Result<(), AgentVerifyError> {
    let rendered = render_agent_verify(&options)?;
    print!("{rendered}");
    Ok(())
}

/// Deliberate named refusals from `render_agent_verify`; exit mapping reads
/// this type, not message prefixes (#12102). The no-movement refusal is
/// classified from the producer's typed `AgentVerifyMovementError` (#14021),
/// so a reworded rendering can no longer flip its class; drift and gap-binding
/// stay prose-keyed (#12102) until their producers carry types too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AgentVerifyRefusalKind {
    InputDrift,
    NoMovement,
    GapBinding,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AgentVerifyError {
    Operational(String),
    Refusal {
        kind: AgentVerifyRefusalKind,
        message: String,
    },
}

impl AgentVerifyError {
    pub(super) fn message(&self) -> &str {
        match self {
            Self::Operational(message) | Self::Refusal { message, .. } => message,
        }
    }

    pub(super) fn into_command_error(self) -> CommandError {
        match self {
            Self::Operational(message) => CommandError::Failure(message),
            Self::Refusal { message, .. } => CommandError::Decision(message),
        }
    }
}

impl std::fmt::Display for AgentVerifyError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

impl From<String> for AgentVerifyError {
    fn from(message: String) -> Self {
        Self::Operational(message)
    }
}

impl From<AgentVerifyError> for String {
    fn from(error: AgentVerifyError) -> Self {
        error.message().to_string()
    }
}

/// Exact `render_agent_verify` error for drifted analysis inputs.
const AGENT_VERIFY_INPUT_DRIFT_ERROR: &str =
    "agent verify artifacts are incomparable: analysis input identities differ";

pub(super) fn classify_incomparable_pair_error(error: String) -> AgentVerifyError {
    if error == "analysis input identities differ" {
        AgentVerifyError::Refusal {
            kind: AgentVerifyRefusalKind::InputDrift,
            message: AGENT_VERIFY_INPUT_DRIFT_ERROR.to_string(),
        }
    } else {
        AgentVerifyError::Operational(format!("agent verify artifacts are incomparable: {error}"))
    }
}

/// #14021: the no-movement refusal classifies from the producer's typed
/// `AgentVerifyMovementError`, not a substring of the rendered message. The
/// producer carries exactly one variant today; the match is exhaustive so a
/// new variant must choose its own refusal class here instead of being read
/// as no-movement. The rendered text stays byte-identical to the prose the
/// old `format!` added.
pub(super) fn classify_verify_movement_error(
    error: crate::agent::artifact::AgentVerifyMovementError,
) -> AgentVerifyError {
    use crate::agent::artifact::AgentVerifyMovementError;
    let kind = match &error {
        AgentVerifyMovementError::NoMovement { .. } => AgentVerifyRefusalKind::NoMovement,
    };
    AgentVerifyError::Refusal {
        kind,
        message: format!("agent verify {error}"),
    }
}

pub(super) fn classify_gap_binding_error(error: String) -> AgentVerifyError {
    if error.starts_with(crate::agent::artifact::GAP_BINDING_REFUSAL_PREFIX) {
        AgentVerifyError::Refusal {
            kind: AgentVerifyRefusalKind::GapBinding,
            message: error,
        }
    } else {
        AgentVerifyError::Operational(error)
    }
}

pub(super) fn render_agent_verify(
    options: &AgentVerifyOptions,
) -> Result<String, AgentVerifyError> {
    let before_path =
        validate_agent_verify_snapshot_path(&options.root, &options.before, "--before")?;
    let after_path = validate_agent_verify_snapshot_path(&options.root, &options.after, "--after")?;
    let before_json = read_agent_verify_snapshot(&before_path, "before")?;
    let after_json = read_agent_verify_snapshot(&after_path, "after")?;
    let before_identity =
        crate::agent::artifact::validate_verify_snapshot(&options.root, &before_json, "before")?;
    let after_identity =
        crate::agent::artifact::validate_verify_snapshot(&options.root, &after_json, "after")?;
    crate::agent::artifact::validate_comparable_pair(&before_identity, &after_identity)
        .map_err(classify_incomparable_pair_error)?;
    crate::agent::artifact::validate_pair_lineage(&options.root, &before_identity, &after_identity)
        .map_err(|error| {
            AgentVerifyError::Operational(format!(
                "agent verify artifacts are incomparable: {error}"
            ))
        })?;
    crate::agent::artifact::validate_verify_movement(&before_identity, &after_identity)
        .map_err(classify_verify_movement_error)?;
    // `--gap-id` adds a positive closure requirement on top of the pair
    // checks: the named gap must be open before and `exposed` after.
    let bound_gap = options
        .gap_id
        .as_deref()
        .map(|gap_id| {
            crate::agent::artifact::verify_gap_closure(
                &options.root,
                &before_json,
                &after_json,
                gap_id,
            )
            .map_err(classify_gap_binding_error)
        })
        .transpose()?;
    let before_produced_from_dirty = before_identity.historical_produced_from_dirty();
    let after_produced_from_dirty = after_identity.historical_produced_from_dirty();
    let artifact_currentness = crate::agent::artifact::pair_currentness_label(
        &before_identity.currentness,
        &after_identity.currentness,
    );
    // Both snapshots validated above, so the report reuses the validated
    // heads instead of re-parsing each document a fourth time (#5301
    // item 7).
    let report = output::outcome::targeted_test_outcome_report_from_json_with_heads(
        &before_json,
        &after_json,
        agent_identity_path(&options.before),
        agent_identity_path(&options.after),
        Some(before_identity.repository_head),
        Some(after_identity.repository_head),
    )?;
    // Bind the verify result to the exact artifact bytes it compared (#2922
    // PR B): the validated content commitments ride in canonical output so a
    // later byte change to either artifact is detectable downstream.
    let binding = output::outcome::AgentVerifyArtifactBinding {
        before_content_sha256: before_identity.content_sha256,
        after_content_sha256: after_identity.content_sha256,
        before_produced_from_dirty,
        after_produced_from_dirty,
    };
    let bound_gap = bound_gap.map(|closure| output::outcome::AgentVerifyBoundGap {
        gap_id: closure.gap_id,
        before_classification: closure.before_classification,
        after_classification: closure.after_classification,
        file: closure.file,
        line: closure.line,
    });
    output::outcome::render_agent_verify_json_with_bound_gap(
        &report,
        Some(artifact_currentness),
        &binding,
        bound_gap.as_ref(),
    )
    .map_err(AgentVerifyError::from)
}

fn run_agent_verify_execute(options: AgentVerifyExecuteOptions) -> Result<(), CommandError> {
    if let Err(error) = ensure_command_root(&options.root, "agent verify-execute") {
        print!(
            "{}",
            app::verification_execution::render_unusable_root(&error)
        );
        return Err(CommandError::Failure(error));
    }
    let outcome = app::verification_execution::execute_verify_packet(
        &options.root,
        &options.packet,
        &options.result_json,
        options.authorize,
        options.cancel_after_ms,
    );
    // The typed disposition is the contract, so it reaches stdout on every
    // terminal state — including refusals. A typed refusal is a successfully
    // rendered blocking answer: it maps to the decision exit code 3 so an
    // orchestrator can branch on `0` executed, `3` refused (read the stdout
    // JSON), `2` could not complete. Only an uncommitted observation
    // (`verification_result_write_failed`) remains a Failure.
    print!("{}", outcome.rendered);
    if outcome.refused {
        return Err(CommandError::Decision(outcome.disposition.to_string()));
    }
    if outcome.failed {
        return Err(CommandError::from(outcome.disposition.to_string()));
    }
    Ok(())
}

fn run_agent_receipt(options: AgentReceiptOptions) -> Result<(), String> {
    // #4332: an explicit `--attempt` binds against that attempt's retained
    // packet — the same authority the after phase consumes — instead of the
    // repository-global compatibility packet a later attempt replaces. The
    // seam id still travels with it, so a mismatched pair refuses with the
    // ownership diagnostic instead of silently selecting.
    if let Some(attempt_id) = options.attempt_id.clone() {
        let packet_path = app::repair_attempt::retained_attempt_packet_path(
            &options.root,
            &options.seam_id,
            &attempt_id,
        )?;
        return run_agent_receipt_for_attempt(
            options,
            Some(&attempt_id),
            Some(&packet_path),
            None,
            None,
        )
        .map_err(|error| error.message());
    }
    run_agent_receipt_for_attempt(options, None, None, None, None).map_err(|error| error.message())
}

fn run_agent_receipt_for_attempt(
    options: AgentReceiptOptions,
    attempt_id: Option<&str>,
    attempt_packet_path: Option<&Path>,
    store: Option<&Path>,
    focused_finish: Option<(
        &crate::app::repair_attempt::RepairAttemptAfter,
        &mut crate::app::repair_attempt::FocusedEvaluationCustody,
    )>,
) -> Result<(), crate::app::repair_attempt::ReceiptBindingError> {
    ensure_command_root(&options.root, "agent receipt")?;

    let verify_path = validate_agent_receipt_verify_path(&options.root, &options.verify_json)?;
    // Keep the bytes as written: the receipt's provenance hashes the file,
    // and the focused-finish custody check compares against those bytes.
    // Only the parse reads them decoded, so a PowerShell 5.1 redirect
    // (UTF-16 or a UTF-8 mark) parses as the UTF-8 file (#15936).
    let (verify_bytes, verify_json) =
        crate::bounded_input::read_artifact_bytes_and_text(&verify_path).map_err(|err| {
            format!(
                "read agent receipt verify JSON {} failed: {err}",
                output::outcome::display_path(&verify_path)
            )
        })?;
    let validated =
        app::agent_receipt::validate_agent_receipt_verify_json(&options.root, &verify_json)?;
    // #9103 (RIPR-SPEC-0311): a receipt for a gap is issued only over a verify
    // document that closed that gap on positive evidence (open before,
    // `exposed` after). The canonical validation above recomputed the closure
    // from the snapshots; this requires it to be present for the receipt's
    // subject, so an unbound pair can never be issued as a gap's receipt.
    let gap_subject = app::gap_bound_repair::is_gap_bound_subject(&options.seam_id)
        || match attempt_id {
            Some(attempt_id) => crate::app::repair_attempt::attempt_gap_binding_from(
                &options.root,
                store,
                attempt_id,
            )?
            .is_some(),
            None => false,
        };
    if gap_subject
        && output::agent_receipt::bound_gap_for_seam(&validated.verify, &options.seam_id).is_none()
    {
        return Err(crate::app::repair_attempt::ReceiptBindingError::Other(
            format!(
                "agent receipt for gap `{}` requires an agent verify document bound to that gap (`ripr agent verify --gap-id`) that records it closed; an unbound pair, an open gap or an absent gap is not closure evidence",
                options.seam_id
            ),
        ));
    }
    if let Some(attempt_id) = attempt_id {
        let before_sha256 = validated
            .verify
            .get("inputs")
            .and_then(|inputs| inputs.get("before_content_sha256"))
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "agent verify JSON is missing before_content_sha256; regenerate it with `ripr agent verify --json` from this ripr version".to_string())?;
        crate::app::repair_attempt::validate_verify_binding_from(
            &options.root,
            store,
            attempt_id,
            &validated.input_paths.before,
            before_sha256,
        )?;
    }
    let compatibility_packet_path = options.root.join("target/ripr/workflow/agent-packet.json");
    let packet_path = attempt_packet_path.unwrap_or(&compatibility_packet_path);
    let attempts_root = options
        .root
        .join(crate::app::repair_attempt::REPAIR_ATTEMPT_DIRECTORY);
    let repair_attempt_binding = if packet_path.exists() || attempts_root.exists() {
        Some(crate::app::repair_attempt::receipt_binding_from(
            &options.root,
            store,
            &options.seam_id,
            packet_path,
            attempt_id,
        )?)
    } else {
        None
    };
    let input_paths = &validated.input_paths;
    let provenance = build_agent_receipt_provenance(
        &options.root,
        &options.verify_json,
        &verify_path,
        input_paths,
    )?;
    let root_display = output::outcome::display_path(&options.root);
    let analysis_outcome_path =
        app::analysis_outcome_artifact::analysis_outcome_artifact_path_for_verify(&verify_path)?;
    let analysis_outcome = match app::analysis_outcome_artifact::read_analysis_outcome_artifact_at(
        &options.root,
        &root_display,
        &analysis_outcome_path,
    ) {
        Ok(outcome) => {
            output::agent_receipt::AgentReceiptAnalysisOutcome::Present(Box::new(outcome))
        }
        Err(error) => {
            let status = match &error {
                app::analysis_outcome_artifact::AnalysisOutcomeArtifactError::Missing(_) => {
                    output::agent_receipt::AgentReceiptUnavailableStatus::Missing
                }
                app::analysis_outcome_artifact::AnalysisOutcomeArtifactError::Invalid(_) => {
                    output::agent_receipt::AgentReceiptUnavailableStatus::Invalid
                }
            };
            output::agent_receipt::AgentReceiptAnalysisOutcome::Unavailable {
                status,
                reason: error.to_string(),
            }
        }
    };
    let rendered = output::agent_receipt::render_agent_receipt_value_json(
        &validated.verify,
        agent_identity_path(&options.verify_json),
        &options.seam_id,
        options.test_changed.as_deref(),
        &options.commands_run,
        provenance,
        analysis_outcome,
    )?;
    let mut receipt: serde_json::Value = serde_json::from_str(&rendered)
        .map_err(|error| format!("parse rendered agent receipt failed: {error}; report this as a ripr bug with the command you ran"))?;
    if let Some(binding) = repair_attempt_binding {
        receipt["repair_attempt"] = binding;
    }
    let rendered = serde_json::to_string_pretty(&receipt)
        .map_err(|error| format!("serialize bound agent receipt failed: {error}; report this as a ripr bug with the command you ran"))?
        + "\n";

    if let Some((expected, custody)) = focused_finish {
        crate::app::repair_attempt::accept_focused_receipt_evaluation_from(
            &options.root,
            store,
            &expected.attempt_id,
            expected,
            rendered.as_bytes(),
            &verify_bytes,
            custody,
        )?;
    }
    match options.out {
        Some(path) => {
            let path = resolve_agent_receipt_out_path(&options.root, &path)?;
            super::write_text_file(&path, &rendered)?;
            Ok(())
        }
        None => {
            print!("{rendered}");
            Ok(())
        }
    }
}

/// Whether lexical `..` resolution can disagree with the filesystem: true
/// when a component that `lexically_clean` would pop is itself a symlink
/// the kernel follows before the later `..` (or when a relative path keeps
/// a leading `..` that cannot be checked at all). Callers that accepted a
/// path on a lexical comparison must refuse in that case — the spelled path
/// and the cleaned path can then name different real directories (#10624
/// review).
fn parent_dir_follows_symlink(path: &Path) -> bool {
    let mut walked = PathBuf::new();
    let mut stack: Vec<std::ffi::OsString> = Vec::new();
    let is_absolute = path.is_absolute();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if stack.pop().is_some() {
                    // `walked` currently ends at the popped component, so it
                    // is exactly the path the kernel would follow first.
                    if crate::agent::loop_commands::is_symlink(&walked) {
                        return true;
                    }
                    walked.pop();
                } else if !is_absolute {
                    // lexically_clean preserves a leading relative `..`;
                    // there is nothing on disk to prove it against.
                    return true;
                }
            }
            std::path::Component::Normal(name) => {
                walked.push(name);
                stack.push(name.to_owned());
            }
            std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                walked.push(component.as_os_str())
            }
        }
    }
    false
}

/// Anchor a relative `agent receipt --out` at the resolved `--root` (issue
/// #3967): the product renders `--out` relative next to an absolute
/// `--root`, so resolving it at the paste-site process CWD wrote genuine
/// receipts outside the selected root. An absolute `--out` passes through;
/// a relative one joins `--root`, resolved against the process working
/// directory exactly as `--root` itself resolves (mirrors the input-side
/// `validate_agent_receipt_artifact_path` root join and the #3872 redirect
/// anchor rule). Sibling `--out` surfaces keep their own contracts.
fn resolve_agent_receipt_out_path(root: &Path, out: &Path) -> Result<PathBuf, String> {
    if out.is_absolute() {
        return Ok(out.to_path_buf());
    }
    let base = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|err| format!("resolve agent receipt --out root failed: {err}; pass an --out path whose directory exists"))?
            .join(root)
    };
    Ok(base.join(out))
}

/// Shared with the task-first `ripr status` façade (#6305): both spellings
/// build and render the same status services.
pub(in crate::cli) fn run_agent_status(options: AgentStatusOptions) -> Result<(), String> {
    ensure_command_root(&options.root, "agent status")?;

    // The report inspects the fixed `target/ripr/workflow` and
    // `target/ripr/reports` artifact paths under `--root`, and its second
    // argument is the root as the user should retype it in the printed next
    // commands. Passing the workflow directory there rendered
    // `--root ./target/ripr/workflow`, a command that cannot run (#3893).
    // A non-default `--out` is refused rather than silently ignored until
    // the inspected paths can follow it. The comparison is lexical, not raw
    // `PathBuf` equality: `--out ./target/ripr/workflow` names exactly the
    // accepted directory and must not fail on its `./` spelling (#10542).
    if let Some(dir) = &options.out_dir {
        let requested = resolve_agent_start_out_dir(&options.root, dir);
        let default_dir = options.root.join("target/ripr/workflow");
        if crate::agent::loop_commands::lexically_clean(&requested)
            != crate::agent::loop_commands::lexically_clean(&default_dir)
        {
            return Err(format!(
                "agent status --out {} is not supported: agent status reads the workflow artifacts under {}; omit --out, or pass the default workflow directory",
                dir.display(),
                default_dir.display()
            ));
        }
        // Lexical equality is unsound when a `..` follows a symlink: the
        // filesystem resolves `..` after the symlink target, not after the
        // spelled component, so the accepted spelling can name a different
        // real directory than the default (#10624 review). Refuse unless
        // lexical resolution provably matches filesystem resolution.
        if parent_dir_follows_symlink(&requested) {
            return Err(format!(
                "agent status --out {} is not supported: a symlink before `..` resolves to a different directory than its spelling; agent status reads the workflow artifacts under {}; omit --out, or pass the default workflow directory",
                dir.display(),
                default_dir.display()
            ));
        }
    }
    if let Some(attempt) = options.attempt_id.as_deref() {
        return run_agent_attempt_status(&options, attempt);
    }
    let report = app::agent_status::build_agent_status_report_from(
        &options.root,
        &options.root,
        options.store.as_deref(),
    );
    if options.json {
        let rendered = app::agent_status::render_agent_status_json(&report)?;
        print!("{rendered}");
    } else {
        let rendered = app::agent_status::render_agent_status_markdown(&report);
        print!("{rendered}");
    }
    Ok(())
}

/// The #4798 exact-attempt surface: `ripr agent status --attempt <id>`
/// returns one typed attempt state, its currentness posture, and one exact
/// next or recovery action, from repository artifacts alone. Read-only like
/// the inventory status; it never finishes, restarts, rewrites, or deletes
/// the attempt it inspects. The ID is validated up front so a malformed
/// selector fails closed instead of reading anything.
fn run_agent_attempt_status(options: &AgentStatusOptions, attempt: &str) -> Result<(), String> {
    let attempt_id = crate::app::repair_attempt::RepairAttemptId::parse(attempt.to_string())
        .map_err(|error| {
            // #15260: under `--json` the malformed ID is a typed refusal whose
            // `next` is the command that lists attempt IDs, composed from the
            // bound root, never from the typed value.
            let root = crate::agent::loop_commands::shell_arg(
                &crate::agent::loop_commands::bound_root(&options.root.to_string_lossy()),
            );
            crate::cli::usage_refusal::invalid_value_with_next(
                attempt,
                &format!("agent status --attempt: {error}"),
                &format!(
                    "ripr agent status --root {root}{}",
                    crate::app::repair_attempt::quoted_store_flag(options.store.as_deref())
                ),
            )
        })?;
    let report = app::agent_status::build_agent_attempt_status(
        &options.root,
        &options.root,
        options.store.as_deref(),
        &attempt_id,
    )?;
    if options.json {
        let rendered = app::agent_status::render_agent_attempt_status_json(&report)?;
        print!("{rendered}");
    } else {
        let rendered = app::agent_status::render_agent_attempt_status_markdown(&report);
        print!("{rendered}");
    }
    Ok(())
}

fn run_agent_review_summary(options: AgentReviewSummaryOptions) -> Result<(), String> {
    ensure_command_root(&options.root, "agent review-summary")?;

    let report =
        app::agent_review_summary::build_agent_review_summary_report(&options.root, &options.root);
    if options.json {
        let rendered = app::agent_review_summary::render_agent_review_summary_json(&report)?;
        print!("{rendered}");
    } else {
        let rendered = app::agent_review_summary::render_agent_review_summary_markdown(&report);
        print!("{rendered}");
    }
    Ok(())
}

/// Two-phase agent repair loop (#2443). Composes the existing 7 subcommands
/// into 2 phases:
/// - `--phase before`: runs before-snapshot + packet (the agent then edits in
///   the workspace between phases) and publishes a durable attempt ID.
/// - `--phase after`: consumes that exact attempt's retained inputs, then runs
///   after-snapshot + verify + receipt + status.
///
/// This reduces the 7-command loop to 2 while preserving the agent's control
/// over the edit step and the transaction's identity across fresh sessions.
///
/// When the before phase was bound to a Python repair-trust selection
/// (RIPR-SPEC-0176, #3568), the after phase re-verifies the retained binding
/// by digest before recording the applied edit, and publishes the apply-phase
/// record. The driver records no verification result, no static movement, and
/// no closure; #3570 owns the verification phase.
///
/// When an after phase refuses after it selected its attempt, the refusal is
/// recorded on that attempt through the attempt authority, so `ripr agent
/// status` reports it instead of repeating the refused command unannotated.
fn run_agent_repair(options: AgentRepairOptions) -> Result<(), CommandError> {
    run_agent_repair_with_identity(options, None)
}

/// Selection has not established that the attempt can resume. Offer only
/// read-only inspection, preserving the authority's error and classification.
pub(super) fn repair_attempt_input_error(
    root: &Path,
    store: Option<&Path>,
    attempt_id: Option<&str>,
    error: String,
) -> String {
    let Some(id) = attempt_id else {
        return error;
    };
    // State refusals (for example an ended attempt) already end with their own
    // `ripr agent status` or façade `ripr status` next step; adding another
    // would duplicate guidance.
    if error.contains("ripr agent status") || error.contains("ripr status") {
        return error;
    }
    if crate::app::repair_attempt::RepairAttemptId::parse(id.to_string()).is_err() {
        return error;
    }
    use crate::agent::loop_commands::{bound_root, shell_arg};
    let root_arg = shell_arg(&bound_root(&root.to_string_lossy()));
    let store_flag = crate::app::repair_attempt::quoted_store_flag(store);
    let attempt_arg = shell_arg(id);
    format!(
        "{error}. For repair attempt `{id}`, inspect it with `ripr agent status --root {root_arg}{store_flag} --attempt {attempt_arg}`. No new repair attempt was started."
    )
}

pub(in crate::cli) fn run_before_repair_with_identity(
    options: AgentRepairOptions,
    identity: &crate::app::repair_attempt::BeforeRepairAttemptIdentity,
) -> Result<(), crate::cli::BeforePhaseError> {
    if options.phase != AgentRepairPhase::Before {
        return Err(CommandError::Failure(
            "prepared before identity requires the before phase; report this as a ripr bug with the command you ran".to_string(),
        )
        .into());
    }
    let (result, start_refused) = run_agent_repair_with_identity_ctx(options, Some(identity));
    match result {
        Err(error) if start_refused => Err(crate::cli::BeforePhaseError::Refused(
            error.message().to_string(),
        )),
        other => other.map_err(Into::into),
    }
}

/// Shared with the task-first `ripr continue` façade (#6305): both
/// spellings run the same after-phase service with the same refusal
/// recording and artifact resolution.
pub(in crate::cli) fn run_agent_repair_with_identity(
    options: AgentRepairOptions,
    identity: Option<&crate::app::repair_attempt::BeforeRepairAttemptIdentity>,
) -> Result<(), CommandError> {
    run_agent_repair_with_identity_ctx(options, identity).0
}

/// [`run_agent_repair_with_identity`] plus whether a before phase refused to
/// start with nothing written (#9033), so the façade can map that refusal to
/// the decision exit code while the advanced spelling keeps its failure code.
fn run_agent_repair_with_identity_ctx(
    options: AgentRepairOptions,
    identity: Option<&crate::app::repair_attempt::BeforeRepairAttemptIdentity>,
) -> (Result<(), CommandError>, bool) {
    // Keep the repository-wide lock until after the shared projections have
    // been resolved, not merely until the attempt manifest is committed.
    let _workflow_lock = if options.phase == AgentRepairPhase::After {
        if let Err(error) = ensure_command_root(&options.root, "agent repair --phase after") {
            return (Err(CommandError::Failure(error)), false);
        }
        match crate::cli::lock_repair_workflow(&options.root) {
            Ok(lock) => Some(lock),
            Err(error) => return (Err(CommandError::Failure(error)), false),
        }
    } else {
        None
    };
    let json = options.json;
    let mut refusal = AfterPhaseRefusalContext::default();
    let mut result = run_agent_repair_phase(options, &mut refusal, identity);
    // One outcome resolution for the after phase's shared workflow
    // artifacts (#6033): whatever the exit path, the pre-attempt backups are
    // either restored or discarded exactly once.
    if let Some(artifacts) = refusal.workflow_artifacts.take() {
        let terminal = refusal.terminal_finish.is_some();
        if let Err(error) = artifacts.resolve(result.is_ok(), terminal, refusal.tail_reached) {
            let previous = result
                .err()
                .map(|message| format!("; prior phase failure: {message}"))
                .unwrap_or_default();
            result = Err(format!(
                "resolve shared workflow artifacts failed: {error}{previous}; remove target/ripr/workflow by hand, then rerun the repair command"
            ));
            refusal.typed = false;
            refusal.code = None;
            refusal.pending_stdout = if json {
                match (&result, &refusal.selected_attempt) {
                    (Err(error), Some((_, _, attempt_id))) => render_repair_after_refusal_json(
                        attempt_id.as_str(),
                        error,
                        &refusal.narration,
                    )
                    .ok(),
                    _ => None,
                }
            } else {
                None
            };
            refusal.stdout_document_printed = refusal.pending_stdout.is_some();
        }
    }
    if let (Err(error), Some((root, store, attempt_id))) = (&result, &refusal.selected_attempt)
        && !refusal.stop_unrecorded
        && let Err(record_error) = record_after_phase_refusal(
            root,
            store.as_deref(),
            attempt_id,
            error,
            &after_refusal_reason(error, &refusal.narration),
            refusal.terminal_finish.is_some(),
            refusal.trusted_surface_receipt,
        )
    {
        eprintln!(
            "ripr: note: after-phase refusal narration was not persisted on attempt `{}` for `ripr agent status`: {record_error}",
            attempt_id.as_str()
        );
    }
    if let Some(document) = refusal.pending_stdout.take() {
        print!("{document}");
    }
    if result.is_ok() {
        for line in &refusal.pending_success_lines {
            eprintln!("ripr: {line}");
        }
        if let Some(path) = &refusal.success_receipt_path {
            eprintln!(
                "ripr: after phase complete. Receipt: {}",
                crate::output::path::human_path(path)
            );
        }
    }
    // A deliberate named refusal (typed) is recorded above and maps to the
    // decision exit code 3. Operational errors after selection stay ordinary
    // failures: exit 2. The before phase selects no attempt, so a typed
    // before-phase refusal (a policy-omitted or unknown seam, #10712) takes
    // the same decision mapping with nothing recorded.
    if json
        && refusal.typed
        && !refusal.stdout_document_printed
        && let (Err(error), Some((_, _, attempt_id))) = (&result, &refusal.selected_attempt)
    {
        // Exit 3 means "read the stdout JSON document for the answer"
        // (docs/EXIT_CODES.md): a typed refusal before any verify document
        // exists still prints exactly one document, naming the cause and the
        // recovery the narration gave on stderr.
        match render_repair_after_refusal_json(attempt_id.as_str(), error, &refusal.narration) {
            Ok(rendered) => print!("{rendered}"),
            Err(render_error) => eprintln!("ripr: {render_error}"),
        }
    }
    // #12193: the machine line follows the prose the caller prints, so the
    // first stderr line stays the plain-words reason.
    let result = match (result, refusal.code) {
        (Err(error), Some(code)) => Err(code.message_with_stderr_line(&error)),
        (other, _) => other,
    };
    let start_refused = refusal.start_refused;
    let result = if refusal.typed {
        result.map_err(CommandError::Decision)
    } else {
        result.map_err(CommandError::Failure)
    };
    (result, start_refused)
}

/// Records a refused after phase on its attempt, choosing the authority by the
/// refusal family. A receipt refused on trusted-surface grounds (#5262) fires
/// only after the durable finish committed the after verdict, so the
/// resumable authority would refuse the write ("already has an after
/// verdict"); the terminal authority records that observation beside the
/// verdict it describes, which is what `agent status` reads for a finished
/// attempt whose receipt is missing. Every other recorded refusal happens
/// while the attempt is still resumable and keeps the resumable authority and
/// its concurrent-finish guard.
///
/// `observed_terminal_finish` must attest that THIS invocation reached the
/// durable finish: the resumable authority's "already has an after verdict"
/// tail is also the shape a losing concurrent after phase meets after a
/// sibling phase committed the verdict under it — routing that narration to
/// the terminal authority would attribute the loser's refusal to the winner's
/// verdict. Only a phase whose own tail committed the verdict may record
/// beside it (#7378 review).
fn record_after_phase_refusal(
    root: &Path,
    store: Option<&Path>,
    attempt_id: &crate::app::repair_attempt::RepairAttemptId,
    _error: &str,
    reason: &str,
    observed_terminal_finish: bool,
    trusted_surface_receipt: bool,
) -> Result<(), String> {
    // #12102: the record authority routes on the typed refusal class the
    // receipt publication produced, not on the refusal tail appearing in the
    // flattened message text; rewording the message cannot move the record.
    if trusted_surface_receipt {
        crate::app::repair_attempt::record_repair_attempt_terminal_receipt_refusal_from(
            root, store, attempt_id, reason,
        )
    } else {
        match crate::app::repair_attempt::record_repair_attempt_after_refusal_from(
            root, store, attempt_id, reason,
        ) {
            Ok(()) => Ok(()),
            // A terminal failure — the edit cage refusing the delta, an
            // incomparable finish — commits the after verdict before the
            // refusal records, so the resumable authority refuses the write
            // by design; the narration still belongs beside the verdict,
            // where `agent status` reads it (#7378). The fallback is gated on
            // this phase having reached that finish itself: the same tail
            // from the resumable authority is also what a concurrent after
            // phase that LOST the finish commit meets, and its narration must
            // not land beside a verdict a sibling phase committed. Any other
            // refusal is genuine and surfaces unchanged.
            Err(record_error)
                if observed_terminal_finish
                    && record_error.contains(
                        crate::app::repair_attempt::AFTER_VERDICT_RESUMABLE_REFUSAL_TAIL,
                    ) =>
            {
                crate::app::repair_attempt::record_repair_attempt_terminal_after_refusal_from(
                    root, store, attempt_id, reason,
                )
            }
            Err(record_error) => Err(record_error),
        }
    }
}

/// What an after phase that refuses leaves for the attempt record: the
/// attempt it selected, the narration it printed before the final error
/// (the named cause and the recovery), so `ripr agent status` can repeat the
/// same explanation instead of only the terse final error, and whether the
/// refusal was a deliberate named refusal rather than an operational error.
#[derive(Default)]
struct AfterPhaseRefusalContext {
    selected_attempt: Option<(
        PathBuf,
        Option<PathBuf>,
        crate::app::repair_attempt::RepairAttemptId,
    )>,
    narration: Vec<String>,
    /// Set only at a deliberate named refusal (diverged HEAD, drifted
    /// analysis inputs, a no-movement verify refusal, a replaced
    /// trust-binding manifest, or a receipt refused on trusted-surface
    /// grounds #5262): a refusal the command narrates with its
    /// cause and recovery before returning. Only this maps to the decision
    /// exit code 3; operational errors after attempt selection (an
    /// unreadable retained packet or manifest, a failed snapshot write,
    /// failed receipt or apply-record publication) stay exit code 2.
    typed: bool,
    /// Set when the receipt publication refused on trusted-surface grounds
    /// (#5262), from the typed [`crate::app::repair_attempt::ReceiptBindingError`]
    /// class — never re-detected from the flattened error text (#12102). The
    /// refusal record routes to the terminal receipt-refusal authority on
    /// this flag.
    trusted_surface_receipt: bool,
    /// Set when a before phase refused to start because the selected inline
    /// target is an uncommitted production file (#9033), before any
    /// workflow artifact or attempt existed.
    start_refused: bool,
    /// The typed reason of the refusal (#11597), printed once on stderr
    /// beside the unchanged prose when the phase ends in an error.
    code: Option<crate::app::task_first::RepairRefusalCode>,
    /// Set once the phase printed its one stdout document (the bare verify
    /// document on a post-verify refusal), so a refusal never prints a
    /// second document.
    stdout_document_printed: bool,
    /// Hold after-phase output until shared artifact resolution succeeds.
    pending_stdout: Option<String>,
    pending_success_lines: Vec<String>,
    success_receipt_path: Option<PathBuf>,
    /// Set when the tail reached the durable finish and the attempt ended
    /// non-receipt-ready (violated, incomparable, or stale): the phase then
    /// prints the typed `repair_after_failure` envelope instead of the bare
    /// success-shaped verify document, and withdraws the shared workflow
    /// artifacts it wrote, so `agent status` does not present them as
    /// current loop artifacts beside a terminal attempt (#6033).
    terminal_finish: Option<TerminalAttemptFinish>,
    /// Set when the after phase tracked the shared workflow artifacts (an
    /// attempt was selected and the phase began publishing). The outcome
    /// resolver runs once on the phase result and decides whether the
    /// pre-attempt backups are restored or discarded.
    workflow_artifacts: Option<SharedWorkflowArtifacts>,
    /// Set when the after phase's tail began running, so a failure after
    /// artifact publication keeps the fresh projections for a retryable
    /// attempt while a pre-tail failure restores the pre-attempt state.
    tail_reached: bool,
    /// Set when the after phase stopped on a spent retry budget: that stop is
    /// a state observation, so it is not recorded as another refusal (which
    /// would push the real refusals out of the bounded history).
    stop_unrecorded: bool,
}

/// What a finished-but-refused attempt carries into the failure envelope.
struct TerminalAttemptFinish {
    attempt_id: String,
    attempt_state: &'static str,
    edit_cage_verdict: &'static str,
}

/// The shared workflow artifacts an after phase writes as projections for a
/// loop that reaches its receipt. When the cage refuses the attempt instead,
/// the artifacts this phase created are withdrawn (#6033) so `agent status`
/// does not list them as present loop artifacts next to a terminal attempt.
/// Artifacts that already existed before this phase stay untouched: an
/// earlier attempt's projections are not this phase's to clean.
struct SharedWorkflowArtifacts {
    paths: Vec<PathBuf>,
    /// For a path that already existed when the phase began: the backup the
    /// original bytes were copied to. `None` when the path was absent, so
    /// the phase's own artifact is fresh and is withdrawn on a terminal
    /// refusal.
    backups: Vec<Option<PathBuf>>,
    original_identities: Vec<Option<WorkflowFileIdentity>>,
    written_identities: Vec<Option<WorkflowFileIdentity>>,
}

const WORKFLOW_ARTIFACT_BACKUP_SUFFIX: &str = ".ripr-preattempt-backup";

fn workflow_digest(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Clone, Eq, PartialEq)]
struct WorkflowFileIdentity {
    digest: String,
    mode: u32,
}

#[cfg(unix)]
fn workflow_mode(metadata: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    metadata.permissions().mode()
}

#[cfg(not(unix))]
fn workflow_mode(metadata: &std::fs::Metadata) -> u32 {
    u32::from(metadata.permissions().readonly())
}

#[cfg(unix)]
fn workflow_change_time(metadata: &std::fs::Metadata) -> (i64, i64) {
    use std::os::unix::fs::MetadataExt as _;
    (metadata.ctime(), metadata.ctime_nsec())
}

#[cfg(not(unix))]
fn workflow_change_time(_metadata: &std::fs::Metadata) -> (i64, i64) {
    (0, 0)
}

fn read_workflow_file(path: &Path) -> Result<Option<(Vec<u8>, WorkflowFileIdentity)>, String> {
    use std::io::Read as _;
    let mut file = match output::file_write::open_regular_read(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "open {} failed: {error}; check the path exists and you can read it, then rerun",
                path.display()
            ));
        }
    };
    let before = file.metadata().map_err(|error| {
        format!(
            "inspect {} failed: {error}; check the path exists and you can read it, then rerun",
            path.display()
        )
    })?;
    if before.len() > crate::edit_cage::MAX_CAPTURE_FILE_BYTES {
        return Err(format!(
            "workflow artifact {} exceeds the edit-cage capture limit; inspect it before retrying, and leave it in place",
            path.display()
        ));
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(crate::edit_cage::MAX_CAPTURE_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            format!(
                "read {} failed: {error}; check the path exists and you can read it, then rerun",
                path.display()
            )
        })?;
    if bytes.len() as u64 > crate::edit_cage::MAX_CAPTURE_FILE_BYTES {
        return Err(format!(
            "workflow artifact {} exceeds the edit-cage capture limit; remove or shrink that file, then rerun",
            path.display()
        ));
    }
    let after = file.metadata().map_err(|error| {
        format!(
            "reinspect {} failed: {error}; check the path exists and you can read it, then rerun",
            path.display()
        )
    })?;
    let leaf = std::fs::symlink_metadata(path).map_err(|error| {
        format!(
            "reinspect {} failed: {error}; check the path exists and you can read it, then rerun",
            path.display()
        )
    })?;
    if !leaf.file_type().is_file()
        || !crate::edit_cage::same_file_object(&after, &leaf)
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
        || workflow_change_time(&before) != workflow_change_time(&after)
        || workflow_mode(&before) != workflow_mode(&after)
    {
        return Err(format!(
            "workflow artifact {} changed while read",
            path.display()
        ));
    }
    let identity = WorkflowFileIdentity {
        digest: workflow_digest(&bytes),
        mode: workflow_mode(&after),
    };
    Ok(Some((bytes, identity)))
}

impl SharedWorkflowArtifacts {
    fn track(root: &Path, gap_bound: bool) -> Result<Self, String> {
        // A gap-bound attempt (#9103) writes the check-findings after
        // snapshot instead of the repo-exposure one.
        let after_snapshot = if gap_bound {
            crate::app::gap_bound_repair::GAP_BOUND_AFTER_SNAPSHOT_FILE
        } else {
            "after.repo-exposure.json"
        };
        let paths = vec![
            root.join("target/ripr/workflow").join(after_snapshot),
            root.join("target/ripr/workflow/agent-verify.json"),
            root.join(crate::agent::loop_commands::WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT),
        ];
        let backup_paths = paths
            .iter()
            .map(|path| {
                let mut backup_name = path
                    .extension()
                    .map(|extension| extension.to_os_string())
                    .unwrap_or_default();
                backup_name.push(WORKFLOW_ARTIFACT_BACKUP_SUFFIX);
                path.with_extension(backup_name)
            })
            .collect::<Vec<_>>();
        // A suffix is not proof of an abandoned transaction. In particular,
        // never delete or restore an unknown file merely because it has that
        // name. Check all destinations before preserving any original.
        for (path, backup) in paths.iter().zip(&backup_paths) {
            for candidate in [path, backup] {
                let relative = candidate.strip_prefix(root).map_err(|error| {
                    format!(
                        "workflow path {} is outside the root: {error}",
                        candidate.display()
                    )
                })?;
                if !crate::edit_cage::workflow_path_components_are_safe(root, relative)? {
                    return Err(format!(
                        "workflow path {} has a symlink, reparse point or hard-linked component",
                        candidate.display()
                    ));
                }
            }
            match std::fs::symlink_metadata(backup) {
                Ok(_) => {
                    return Err(format!(
                        "unresolved workflow backup {} exists; inspect it before retrying",
                        backup.display()
                    ));
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!(
                        "inspect {} failed: {error}; check the path exists and you can read it, then rerun",
                        backup.display()
                    ));
                }
            }
            match std::fs::symlink_metadata(path) {
                Ok(metadata) if !metadata.file_type().is_file() => {
                    return Err(format!(
                        "workflow artifact {} is not a regular file; replace it with a regular file or remove it, then rerun",
                        path.display()
                    ));
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!(
                        "inspect {} failed: {error}; check the path exists and you can read it, then rerun",
                        path.display()
                    ));
                }
            }
        }
        let copy_result = (|| -> Result<_, String> {
            let mut backups = Vec::with_capacity(paths.len());
            let mut original_identities = Vec::with_capacity(paths.len());
            for (path, backup) in paths.iter().zip(&backup_paths) {
                if let Some((bytes, identity)) = read_workflow_file(path)? {
                    // An exclusive create, rather than rename-over-destination,
                    // ensures an intervening unknown suffix is never clobbered.
                    // Keep the visible original in place until its producer
                    // publishes the replacement. Failed copies are retained for
                    // inspection instead of deleting uncertain evidence.
                    let source = output::file_write::open_regular_read(path)
                        .map_err(|error| format!("open {} failed: {error}; check the path exists and you can read it, then rerun", path.display()))?;
                    let source_metadata = source
                        .metadata()
                        .map_err(|error| format!("inspect {} failed: {error}; check the path exists and you can read it, then rerun", path.display()))?;
                    if workflow_mode(&source_metadata) != identity.mode {
                        return Err(format!(
                            "workflow artifact {} changed while preserved",
                            path.display()
                        ));
                    }
                    let mut destination =
                        output::file_write::create_exclusive(backup).map_err(|error| {
                            format!("create backup {} failed: {error}", backup.display())
                        })?;
                    destination.write_all(&bytes)
                    .and_then(|_| destination.set_permissions(source_metadata.permissions()))
                    .and_then(|_| destination.sync_all())
                    .map_err(|error| format!("preserve workflow artifact {} failed: {error}; inspect {} before retrying", path.display(), backup.display()))?;
                    drop(destination);
                    if read_workflow_file(backup)?.map(|(_, observed)| observed)
                        != Some(identity.clone())
                        || read_workflow_file(path)?.map(|(_, observed)| observed)
                            != Some(identity.clone())
                    {
                        return Err(format!(
                            "workflow artifact {} changed while copied; backups retained for inspection",
                            path.display()
                        ));
                    }
                    original_identities.push(Some(identity));
                    backups.push(Some(backup.clone()));
                } else {
                    backups.push(None);
                    original_identities.push(None);
                }
            }
            Ok((backups, original_identities))
        })();
        let (backups, original_identities) = copy_result.map_err(|error| {
            let names = backup_paths
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            format!("{error}; inspect any retained workflow backups before retrying: {names}")
        })?;
        let written_identities = vec![None; paths.len()];
        Ok(Self {
            paths,
            backups,
            original_identities,
            written_identities,
        })
    }

    /// A captured after-phase projection must fit the same bound used to
    /// restore and validate it. Reject before touching the destination so a
    /// producer-sized payload cannot leave an unresolvable transaction.
    fn write(&mut self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        if !self.paths.iter().any(|tracked| tracked == path) {
            return Err(format!("untracked workflow output {}", path.display()));
        }
        if bytes.len() as u64 > crate::edit_cage::MAX_CAPTURE_FILE_BYTES {
            return Err(format!(
                "workflow output {} exceeds capture limit of {} bytes; remove the oversized file under target/ripr/workflow, then rerun",
                path.display(),
                crate::edit_cage::MAX_CAPTURE_FILE_BYTES
            ));
        }
        output::file_write::write(path, bytes).map_err(|error| {
            format!(
                "publish {} failed: {error}; check you can write to that path, then rerun",
                path.display()
            )
        })?;
        self.note_write(path, bytes)
    }

    fn note_write(&mut self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        let index = self
            .paths
            .iter()
            .position(|candidate| candidate == path)
            .ok_or_else(|| format!("untracked workflow output {}", path.display()))?;
        let identity = read_workflow_file(path)?
            .map(|(_, identity)| identity)
            .ok_or_else(|| format!("workflow output {} disappeared", path.display()))?;
        if identity.digest != workflow_digest(bytes) {
            return Err(format!(
                "workflow output {} changed after publication",
                path.display()
            ));
        }
        self.written_identities[index] = Some(identity);
        Ok(())
    }

    fn owned_backups(&self, root: &Path) -> Result<Vec<(PathBuf, String, bool)>, String> {
        self.backups
            .iter()
            .zip(&self.original_identities)
            .filter_map(|(path, identity)| path.as_ref().zip(identity.as_ref()))
            .map(|(path, identity)| {
                Ok((
                    path.strip_prefix(root)
                        .map_err(|error| {
                            format!("backup {} is outside the root: {error}", path.display())
                        })?
                        .to_path_buf(),
                    identity.digest.clone(),
                    cfg!(unix) && identity.mode & 0o111 != 0,
                ))
            })
            .collect()
    }

    /// One resolution for the phase result: on success the fresh artifacts
    /// stand; on a terminal refusal the fresh artifacts are withdrawn and
    /// the pre-attempt state restored; on a retryable failure after the
    /// tail the fresh artifacts stand for the retry; and any earlier
    /// failure restores the pre-attempt state.
    fn resolve(self, phase_ok: bool, terminal: bool, tail_reached: bool) -> Result<(), String> {
        let restore = !phase_ok && (terminal || !tail_reached);
        let mut plans = Vec::with_capacity(self.paths.len());
        // Validate the entire set before touching any file. Otherwise a
        // conflict in the last slot can discard an earlier slot's only copy.
        for (((path, backup), original), written) in self
            .paths
            .iter()
            .zip(&self.backups)
            .zip(&self.original_identities)
            .zip(&self.written_identities)
        {
            let current = read_workflow_file(path)?.map(|(_, identity)| identity);
            let backup_bytes = if let Some(backup) = backup {
                let (bytes, identity) = read_workflow_file(backup)?
                    .ok_or_else(|| format!("workflow backup {} disappeared", backup.display()))?;
                if Some(identity) != *original {
                    return Err(format!(
                        "workflow backup {} changed; it was retained",
                        backup.display()
                    ));
                }
                Some(bytes)
            } else {
                None
            };
            if !restore && current != written.clone().or_else(|| original.clone()) {
                return Err(format!(
                    "workflow artifact {} changed outside this phase; backups retained",
                    path.display()
                ));
            }
            if restore && current != *original && (current != *written || written.is_none()) {
                return Err(format!(
                    "workflow artifact {} changed outside this phase; backups retained",
                    path.display()
                ));
            }
            plans.push((
                path.clone(),
                backup.clone(),
                original.clone(),
                current,
                backup_bytes,
            ));
        }
        // Leave every backup in place until all restorations have succeeded.
        for (path, backup, original, current, backup_bytes) in &plans {
            if restore && current != original {
                if read_workflow_file(path)?
                    .map(|(_, identity)| identity)
                    .as_ref()
                    != current.as_ref()
                {
                    return Err(format!(
                        "workflow artifact {} changed during resolution; backups retained",
                        path.display()
                    ));
                }
                if let Some(bytes) = backup_bytes {
                    let permissions = output::file_write::open_regular_read(
                        backup.as_ref().ok_or("workflow backup missing; report this as a ripr bug with the command you ran")?,
                    )
                    .and_then(|file| file.metadata())
                    .map_err(|error| format!("inspect backup permissions failed: {error}; check permissions on target/ripr/workflow, then rerun"))?
                    .permissions();
                    crate::app::repair_attempt::replace_file_atomically(path, bytes)?;
                    std::fs::set_permissions(path, permissions).map_err(|error| {
                        format!(
                            "restore permissions on {} failed: {error}; backup retained",
                            path.display()
                        )
                    })?;
                } else {
                    std::fs::remove_file(path)
                        .map_err(|error| format!("remove {} failed: {error}; check you can write to that path, then rerun", path.display()))?;
                }
            }
        }
        // Recheck every slot before any backup is discarded. This detects
        // ordinary non-cooperating writes but is not a filesystem CAS.
        for (path, backup, original, current, _) in &plans {
            let expected = if restore { original } else { current };
            if read_workflow_file(path)?
                .map(|(_, identity)| identity)
                .as_ref()
                != expected.as_ref()
            {
                return Err(format!(
                    "workflow artifact {} changed during resolution; backups retained",
                    path.display()
                ));
            }
            if let Some(backup) = backup
                && read_workflow_file(backup)?
                    .map(|(_, identity)| identity)
                    .as_ref()
                    != original.as_ref()
            {
                return Err(format!(
                    "workflow backup {} changed during resolution; backups retained",
                    backup.display()
                ));
            }
        }
        for (_, backup, _, _, _) in &plans {
            if let Some(backup) = backup {
                #[cfg(windows)]
                #[allow(
                    clippy::permissions_set_readonly_false,
                    reason = "Windows-only: clearing the readonly flag is the platform way to make a backup removable; the Unix world-writable concern does not apply"
                )]
                {
                    let mut permissions = std::fs::metadata(backup)
                        .map_err(|error| {
                            format!("inspect backup {} failed: {error}; check permissions on that path, then rerun", backup.display())
                        })?
                        .permissions();
                    if permissions.readonly() {
                        #[expect(
                            clippy::permissions_set_readonly_false,
                            reason = "Windows-only backup cleanup clears FILE_ATTRIBUTE_READONLY, not Unix write permission bits."
                        )]
                        permissions.set_readonly(false);
                        std::fs::set_permissions(backup, permissions).map_err(|error| {
                            format!("make backup {} removable failed: {error}", backup.display())
                        })?;
                    }
                }
                std::fs::remove_file(backup).map_err(|error| {
                    format!("remove backup {} failed: {error}", backup.display())
                })?;
            }
        }
        Ok(())
    }
}

/// The typed-refusal stdout document of an after phase that refused with a
/// named cause before any verify document existed: the attempt, the final
/// error, and the narrated cause and recovery lines (the same lines stderr
/// carries and the attempt record keeps).
fn render_repair_after_refusal_json(
    attempt_id: &str,
    error: &str,
    narration: &[String],
) -> Result<String, String> {
    let document = serde_json::json!({
        "schema_version": REPAIR_AFTER_REFUSAL_SCHEMA_VERSION,
        "kind": "repair_after_refusal",
        "attempt_id": attempt_id,
        "error": error.trim(),
        "narration": narration,
        // The next step the error and its recovery narration state in prose.
        "remedy": crate::domain::RefusalRemedy::from_prose(&format!(
            "{}\n{}",
            error.trim(),
            narration.join("\n")
        )),
    });
    serde_json::to_string_pretty(&document)
        .map(|rendered| format!("{rendered}\n"))
        .map_err(|error| format!("serialize after-phase refusal document failed: {error}; report this as a ripr bug with the command you ran"))
}

/// The typed-failure stdout document of an after phase whose edit cage
/// finished the attempt as not receipt-ready (#6033). This is the only
/// failure shape that used to emit the success-shaped verify document:
/// `status: advisory` with a gap-closed movement summary beside a terminal
/// attempt. The envelope names the terminal attempt state and the cage
/// verdict instead, so a driver that captures only stdout cannot read the
/// refused phase as a green repair.
fn render_repair_after_failure_json(
    finish: &TerminalAttemptFinish,
    error: &str,
    narration: &[String],
) -> Result<String, String> {
    let document = serde_json::json!({
        "schema_version": REPAIR_AFTER_FAILURE_SCHEMA_VERSION,
        "kind": "repair_after_failure",
        "attempt_id": finish.attempt_id,
        "attempt_state": finish.attempt_state,
        "edit_cage_verdict": finish.edit_cage_verdict,
        "error": error.trim(),
        "narration": narration,
    });
    serde_json::to_string_pretty(&document)
        .map(|rendered| format!("{rendered}\n"))
        .map_err(|error| format!("serialize after-phase failure document failed: {error}; report this as a ripr bug with the command you ran"))
}

impl AfterPhaseRefusalContext {
    /// Prints one narration line and keeps it for the refusal record.
    fn narrate(&mut self, line: String) {
        let line = self.without_refused_start(line);
        eprintln!("ripr: {line}");
        self.narration.push(line);
    }

    /// #8766: a narrated recovery that names a new `--phase before` attempt
    /// is printed (and recorded) without that recipe when the shared repair
    /// gate does not admit a new start for the attempt's seam. `ripr
    /// continue`'s in-process after phase narrates through here too.
    fn without_refused_start(&self, line: String) -> String {
        if !line.contains("--phase before") {
            return line;
        }
        let Some((root, store, attempt_id)) = &self.selected_attempt else {
            return line;
        };
        let Ok(manifest) = crate::app::repair_attempt::load_repair_attempt_manifest_from(
            root,
            store.as_deref(),
            attempt_id,
        ) else {
            return line;
        };
        match crate::app::task_first::repair_start_refusal(root, &manifest.seam_id) {
            // The only hold is the uncommitted target, which the refused
            // changes themselves may be: undoing them lifts it, so the gate
            // has not refused the tree the recovery leaves behind.
            Some(refusal) if refusal.held_by_uncommitted_target() => {
                start_recipe_undecided(root, &line)
            }
            Some(_) => crate::app::agent_status::without_start_recipe(&line),
            None => line,
        }
    }
}

/// The opening of the edit-cage recovery line for refused changes.
const UNDO_REFUSED_CHANGES: &str = "undo the refused changes";

/// A narrated recovery whose new-attempt recipe is withheld only because the
/// attempt's inline test target has uncommitted changes. On the edit-cage
/// line those can be the refused changes themselves, so the line points at
/// the command that asks the gate again once they are undone, instead of
/// stating that no new attempt is offered.
fn start_recipe_undecided(root: &Path, line: &str) -> String {
    let cleaned = crate::app::agent_status::without_start_recipe(line);
    // The `ripr repair` facade has no `--store`, so for a custom-store attempt
    // it would ask about, and start in, the default store instead; keep the
    // withheld wording there.
    if !line.contains(UNDO_REFUSED_CHANGES) || line.contains(" --store ") {
        return cleaned;
    }
    let ask_again = format!(
        "no new attempt can start while the refused changes are in place; once they are undone, `ripr repair --root {}` says whether one can start",
        crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
            &root.to_string_lossy()
        ))
    );
    cleaned.replace(crate::app::agent_status::START_RECIPE_WITHHELD, &ask_again)
}

/// The recorded refusal: the final error, then the narration that named its
/// cause and recovery, preserving source case and line structure. The attempt
/// authority bounds its length.
fn after_refusal_reason(error: &str, narration: &[String]) -> String {
    let mut reason = error.trim().to_string();
    for line in narration {
        let line = line.trim_end();
        if line.trim().is_empty() {
            continue;
        }
        reason.push('\n');
        reason.push_str(line);
    }
    reason
}

/// Runs one repair phase. `refusal` receives the attempt the after phase
/// selected and the narration it printed, so a refusal past that point can
/// be recorded on the attempt with its named cause and recovery.
fn run_agent_repair_phase(
    options: AgentRepairOptions,
    refusal: &mut AfterPhaseRefusalContext,
    identity: Option<&crate::app::repair_attempt::BeforeRepairAttemptIdentity>,
) -> Result<(), String> {
    let AgentRepairOptions {
        root,
        root_explicit: _,
        seam_id,
        gap_id,
        base,
        attempt_id,
        phase,
        // The before-phase half runs the workflow only; the digest-bound
        // binding is produced in `cli::run` once the workflow artifacts exist
        // (see `persist_before_repair_attempt`).
        python_repair_trust,
        edit_authorization,
        verify_authorization,
        verify_rollback,
        test_result,
        store,
        json,
        quiet,
        facade_start,
    } = options;
    // #11598: `--quiet` / `RIPR_QUIET` drop this phase's progress narration
    // and `wrote <path>` lines. Refusal prose, the attempt id, the next
    // command and the output-location warning (#15282: a redirect into the
    // worktree fails the attempt) always print.
    // `--json` here does not imply quiet: the phase narration is the
    // protocol-bearing stderr (attempt command, refusal prose) that agents
    // read, so only `--quiet` / `RIPR_QUIET` drop the progress and `wrote`
    // lines. The machine-format default belongs to the check-style stream.
    let quiet = crate::cli::progress::progress_silenced(quiet, false);
    let store_ref = store.as_deref();

    match phase {
        AgentRepairPhase::Before => {
            // #9103 (RIPR-SPEC-0311): a gap-bound start has its own subject
            // resolution; the seam-bound arm below stays byte-identical.
            if let Some(gap_id) = gap_id.as_deref() {
                let base = base
                    .as_deref()
                    .ok_or_else(|| "agent repair --gap-id lost its parsed --base".to_string())?;
                let identity = identity.ok_or_else(|| {
                    "repair before requires its identity from the locked CLI publication driver"
                        .to_string()
                })?;
                return run_gap_bound_before_phase(
                    &root, gap_id, base, store_ref, quiet, refusal, identity,
                );
            }
            let seam_id = seam_id.ok_or_else(|| {
                "agent repair --phase before lost its parsed seam identity".to_string()
            })?;
            ensure_command_root(&root, "agent repair --phase before")?;
            let identity = identity.ok_or_else(|| {
                "repair before requires its identity from the locked CLI publication driver"
                    .to_string()
            })?;
            // #11458: policy-free dirty-premise preflight. An obviously
            // production dirty file refuses here in git time, before the
            // seam inventory below; any doubt falls through to the exact
            // policy check, which refuses late with the same text.
            if let Ok(preflight_head) = crate::agent::artifact::current_git_head(&root)
                && let Ok(preflight_attempt) =
                    crate::app::repair_attempt::RepairAttemptId::parse(identity.attempt_id())
                && let Ok(preflight_violations) =
                    crate::app::repair_attempt::conservative_dirty_premise_violations(
                        &root,
                        &preflight_head,
                        store_ref,
                        Some(&preflight_attempt),
                    )
                && !preflight_violations.is_empty()
            {
                return Err(dirty_premise_hold(
                    refusal,
                    crate::app::repair_attempt::seam_dirty_premise_refusal(
                        &seam_id,
                        &root,
                        store_ref,
                        facade_start,
                        &preflight_violations,
                    ),
                ));
            }
            if !quiet {
                eprintln!(
                    "{}",
                    terminal_safe(format!(
                        "ripr: agent repair --phase before for seam `{seam_id}` at {}",
                        crate::output::path::human_path(&root)
                    ))
                );
            }

            // Render and admit the packet first (F15-12): a seam whose repair
            // packet names no test file ripr may edit refuses here, before any
            // workflow artifact is written, so neither this phase nor
            // `ripr agent status` reads as a started repair.
            //
            // #5301 item 1: one inventory for the whole before phase. Packet,
            // start, and snapshot each resolved the same (root, config) and
            // reloaded the same classified seams; the shared report below
            // feeds all three, so a warm before phase pays one cache load
            // instead of three. The load precedes admission but writes no
            // workflow artifact, so F15-12 still holds.
            let packet_root = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
            let (before_input, before_config) = load_root_input_and_config(&root)?;
            let before_report = complete_agent_seam_inventory(
                &before_input.root,
                &before_config,
                "agent before phase",
            )?;
            if let Some(reason) = app::task_first::changed_seam_no_path_start_refusal(
                &before_input.root,
                base.as_deref(),
                &before_config,
                &seam_id,
                &before_report.classified,
            ) {
                let code = app::task_first::RepairRefusalCode::SeamNotRepairEligible;
                let message = format!(
                    "seam `{seam_id}` is not repair-eligible: {reason}. No repair attempt was started."
                );
                refusal.typed = true;
                refusal.code = Some(code);
                if facade_start {
                    crate::cli::usage_refusal::note_typed_refusal(code, &message);
                }
                return Err(message);
            }
            let packet = render_agent_packet_for_seam_with_report(
                &root,
                &seam_id,
                &before_config,
                &before_report,
                output::agent_seam_packets::PacketCommandContext::Prepared {
                    root: &packet_root,
                    attempt_id: identity.attempt_id(),
                    authorization_suffix: python_repair_trust
                        .as_ref()
                        .map(|_| crate::agent::PYTHON_REPAIR_AUTHORIZATION_SUFFIX),
                },
                "agent repair --seam-id",
            )
            .map_err(|error| {
                // #10712 residual: a seam the inventory has but agent policy
                // withholds (or an unknown id) is the same typed refusal the
                // standalone packet/start/card surfaces give (exit 3), not an
                // operational failure. The error text is unchanged — nothing
                // was written yet, so there is no attempt to record it on —
                // and only the exit mapping below honors the flag.
                if is_seam_refusal(&error) {
                    refusal.typed = true;
                }
                error.to_string()
            })?;
            // #9033: the selected inline target must be the committed file.
            // Checked on the inventory loaded above, before the cage policy,
            // the lock-protected publication or any workflow artifact, so a
            // refused start leaves nothing for `ripr status` to read.
            if let Some(file) = crate::app::task_first::held_inline_start_file(
                &root,
                &seam_id,
                &before_report.classified,
            ) {
                refusal.start_refused = true;
                refusal.code =
                    Some(crate::app::task_first::RepairRefusalCode::StartRefusedUncommittedTarget);
                return Err(crate::app::task_first::uncommitted_start_refusal_message(
                    &crate::app::repair_attempt::seam_start_command(
                        &seam_id,
                        &root,
                        store_ref,
                        facade_start,
                    ),
                    &file,
                ));
            }
            // #15265: the same hold for a selected external test file, so the
            // refusal is typed (exit 3, `cli_refusal` under `--json`) and is
            // given before any workflow artifact is written.
            if let Some(file) = crate::app::task_first::held_external_test_start_file(
                &root,
                &seam_id,
                &before_report.classified,
            ) {
                refusal.start_refused = true;
                refusal.code =
                    Some(crate::app::task_first::RepairRefusalCode::StartRefusedUncommittedTarget);
                return Err(
                    crate::app::task_first::uncommitted_test_start_refusal_message(
                        &crate::app::repair_attempt::seam_start_command(
                            &seam_id,
                            &root,
                            store_ref,
                            facade_start,
                        ),
                        &file,
                    ),
                );
            }
            let mut policy = crate::app::repair_attempt::edit_cage_policy_from_packet_in(
                &root, &packet, &seam_id,
            )
            .map_err(|error| {
                // Only a packet that names no editable test target gets
                // the plain next-step text; a malformed packet or an
                // invalid edit surface keeps its own diagnostic.
                if !crate::app::task_first::is_missing_edit_target_error(&error) {
                    return error;
                }
                refusal.code = Some(crate::app::task_first::RepairRefusalCode::NoTestRoute);
                // #10978: say where the change is and what to do next.
                // The exact diagnostic stays last, because `ripr agent
                // card` reports the same text as its blocker.
                let seam = before_report
                    .classified
                    .iter()
                    .find(|entry| entry.seam.id().as_str() == seam_id);
                let source = seam
                    .and_then(|entry| std::fs::read_to_string(root.join(entry.seam.file())).ok());
                let plain = crate::app::task_first::no_test_route_refusal(
                    &root,
                    &seam_id,
                    seam,
                    source.as_deref(),
                );
                format!("{plain} (Detail: {error})")
            })?;
            crate::app::repair_attempt::include_resolved_explicit_store_operational_write(
                &mut policy,
                &root,
                store_ref,
                Some(&crate::app::repair_attempt::RepairAttemptId::parse(
                    identity.attempt_id(),
                )?),
                crate::app::repair_attempt::RepairAttemptStoreAccess::Open,
            )?;
            let build_output_rerun = format!(
                "`{}`",
                crate::app::task_first::repair_rerun_command(&root, &seam_id)
            );
            admit_build_output_before_write(&root, &policy, &build_output_rerun, refusal)?;

            // Fail early on a dirty production premise (#5262): the repair
            // loop pins the repository at its before phase, so tracked
            // content that already differs from HEAD outside the allowed
            // test surface would silently pass the edit cage (the baseline
            // records it as the before state) and only refuse the receipt
            // after the whole attempt was consumed. The inventory is the
            // receipt's own, so its boundary is identical: a dirty focused
            // test file inside the allowed surface stays allowed.
            let premise_head = crate::agent::artifact::current_git_head(&root)?;
            let premise_violations = crate::app::repair_attempt::trusted_head_surface_violations(
                &root,
                &policy,
                &[],
                &premise_head,
            )?;
            if !premise_violations.is_empty() {
                return Err(dirty_premise_hold(
                    refusal,
                    crate::app::repair_attempt::seam_dirty_premise_refusal(
                        &seam_id,
                        &root,
                        store_ref,
                        facade_start,
                        &premise_violations,
                    ),
                ));
            }

            // #13452: the dirty-premise inventory above can take real time, so
            // the ignore rules are admitted again immediately before the first
            // shared workflow write. A drift refuses here, while nothing has
            // been overwritten, instead of at the late attempt-publication
            // recheck after the shared files were already replaced.
            admit_build_output_before_write(&root, &policy, &build_output_rerun, refusal)?;

            // Compose existing commands: start (creates workflow + brief) +
            // packet. The start step's `Next: ripr check ...` hint is dropped
            // because this phase writes that before snapshot itself; printing
            // it sent users to redo it.
            let started = write_agent_start_with_report(
                &AgentStartOptions {
                    root: root.clone(),
                    root_explicit: true,
                    seam_id: seam_id.clone(),
                    out_dir: std::path::PathBuf::from("target/ripr/workflow"),
                    json: false,
                },
                &before_input,
                &before_config,
                &before_report,
            )
            .map_err(String::from)?;
            for path in started.paths.iter().filter(|_| !quiet) {
                eprintln!(
                    "{}",
                    terminal_safe(format!("ripr: wrote {}", output::path::human_path(path)))
                );
            }

            let before = root.join("target/ripr/workflow/before.repo-exposure.json");
            write_agent_repo_exposure_snapshot_with_report(
                &root,
                &before_config,
                before_report,
                &before,
                None,
            )?;

            let packet_path = root.join("target/ripr/workflow/agent-packet.json");
            write_text_file(&packet_path, &packet)?;
            if !quiet {
                eprintln!(
                    "{}",
                    terminal_safe(format!(
                        "ripr: wrote {}",
                        output::path::human_path(&packet_path)
                    ))
                );
            }
            // Nothing prints on stdout here. The before-phase success stdout —
            // with `--json` the packet document carrying the additive
            // `repair_attempt` continuation (#4329), without it the short
            // summary — prints once, only after the attempt exists
            // (`cli::persist_before_repair_attempt`), the same ordering rule
            // as the stderr narration: a refusal there is never preceded by a
            // completion line or a success document.
            Ok(())
        }
        AgentRepairPhase::After => {
            ensure_command_root(&root, "agent repair --phase after")?;
            // Internal artifact paths are passed to consumers that resolve
            // relative paths against the root. Anchor the root once so a
            // caller's relative spelling is not applied a second time.
            let caller_root = root.clone();
            let root = root.canonicalize().map_err(|error| {
                format!(
                    "canonicalize agent repair root {} failed: {error}; pass an existing directory as --root",
                    root.display()
                )
            })?;
            if let Some(id) = attempt_id.as_deref() {
                // Revalidate a proposal's focused claim before any historical
                // recovery. Older B normalized records did not preserve suite
                // framing. Under the C gate a proposal finish must hold a
                // passing focused claim, so one without a claim (from an
                // earlier producer) is not promoted.
                if let Ok(parsed_id) =
                    crate::app::repair_attempt::RepairAttemptId::parse(id.to_string())
                    && let Ok(manifest) =
                        crate::app::repair_attempt::load_repair_attempt_manifest_from(
                            &root, store_ref, &parsed_id,
                        )
                    && let Some(after) = manifest.after.as_ref()
                    && manifest.state
                        == crate::app::repair_attempt::RepairAttemptState::ReadyToFinish
                {
                    let mut policy = crate::app::repair_attempt::load_edit_cage_policy_from(
                        &root, store_ref, &parsed_id,
                    )?;
                    if policy.new_test_proposal.is_some() {
                        refusal.selected_attempt =
                            Some((root.clone(), store.clone(), parsed_id.clone()));
                        refusal.stop_unrecorded = true;
                        refusal.typed = true;
                        let status = format!(
                            "ripr agent status --root {}{} --attempt {}",
                            crate::agent::loop_commands::shell_arg(
                                &crate::agent::loop_commands::bound_root(
                                    &caller_root.to_string_lossy()
                                )
                            ),
                            crate::app::repair_attempt::quoted_store_flag(store_ref),
                            crate::agent::loop_commands::shell_arg(id)
                        );
                        let inline_baseline =
                            inline_proposal_baseline_tests(&root, store_ref, &parsed_id, &policy)
                                .map_err(|error| format!("{error}; inspect `{status}`"))?;
                        let pending = after.focused_result.as_ref().ok_or_else(|| format!("the proposal finish retained no focused test result; inspect `{status}` before starting a new attempt"))?;
                        crate::app::focused_run::require_passing_recorded_run(
                            &pending.record,
                            id,
                            inline_baseline.as_ref(),
                        )
                        .map_err(|error| format!("{error}; inspect `{status}`"))?;
                        let path = test_result.as_deref().ok_or_else(|| format!("proposal recovery needs a --test-result FILE matching the retained normalized claim to validate reported completion; inspect `{status}` before retrying"))?;
                        crate::app::repair_attempt::include_resolved_explicit_store_operational_write(&mut policy, &root, store_ref, Some(&parsed_id), crate::app::repair_attempt::RepairAttemptStoreAccess::Open)?;
                        let supplied =
                            validate_focused_run_input(&root, store_ref, &parsed_id, &policy, path)
                                .map_err(|error| format!("{error}; inspect `{status}`"))?;
                        if !crate::app::focused_run::same_focused_claim(
                            &supplied.identity.record,
                            &pending.record,
                        ) {
                            return Err(format!(
                                "the supplied focused result differs from the finished proposal; use a --test-result FILE matching the retained normalized claim, or inspect `{status}` before starting a new attempt"
                            ));
                        }
                        crate::app::focused_run::require_passing_run(
                            Some(&supplied.record),
                            id,
                            inline_baseline.as_ref(),
                        )?;
                        refusal.typed = false;
                    }
                }
                // A refusal recorded beside a focused finish is a decision,
                // not evidence of an interrupted publication. Do not promote
                // or roll back that verdict on a later invocation.
                if let Ok(parsed_id) =
                    crate::app::repair_attempt::RepairAttemptId::parse(id.to_string())
                    && let Ok(manifest) =
                        crate::app::repair_attempt::load_repair_attempt_manifest_from(
                            &root, store_ref, &parsed_id,
                        )
                    && manifest.terminal_artifacts.is_empty()
                    && manifest
                        .after
                        .as_ref()
                        .is_some_and(|after| after.focused_result.is_some())
                    && let Some(previous) = manifest.last_after_refusal.as_ref()
                {
                    refusal.selected_attempt = Some((root.clone(), store.clone(), parsed_id));
                    refusal.stop_unrecorded = true;
                    refusal.typed = true;
                    return Err(format!(
                        "the focused attempt already ended in a refusal: {}; run `ripr agent status` and start a new attempt",
                        previous.reason
                    ));
                }
                // A retry may carry a new input path. Validate it before a
                // pending focused retention can commit, so a different claim
                // is never silently reported as the one being recovered. A
                // focused finish is promoted only after this recheck: omitting
                // the file is never less strict than supplying it.
                let mut focused_claim_rechecked = false;
                if let Some(result_path) = test_result.as_deref()
                    && let Ok(parsed_id) =
                        crate::app::repair_attempt::RepairAttemptId::parse(id.to_string())
                    && let Ok(manifest) =
                        crate::app::repair_attempt::load_repair_attempt_manifest_from(
                            &root, store_ref, &parsed_id,
                        )
                    && manifest.terminal_artifacts.is_empty()
                    && let Some(pending) = manifest
                        .after
                        .as_ref()
                        .and_then(|after| after.focused_result.as_ref())
                    && crate::app::repair_attempt::find_manifest_artifact_by_role(
                        &manifest,
                        crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE,
                    )
                    .is_none()
                {
                    let policy = crate::app::repair_attempt::load_edit_cage_policy_from(
                        &root, store_ref, &parsed_id,
                    )?;
                    let checked = validate_focused_run_input(
                        &root,
                        store_ref,
                        &parsed_id,
                        &policy,
                        result_path,
                    );
                    let mismatch = match checked {
                        Ok(supplied) if crate::app::focused_run::same_focused_claim(&supplied.identity.record, &pending.record) => None,
                        Ok(_) => Some("the supplied focused result differs from the interrupted finish; retry with the original --test-result FILE".to_string()),
                        Err(error) => Some(format!("the interrupted focused result was refused: {error}; retry with the original --test-result FILE")),
                    };
                    if let Some(error) = mismatch {
                        refusal.selected_attempt = Some((root.clone(), store.clone(), parsed_id));
                        refusal.stop_unrecorded = true;
                        refusal.typed = true;
                        return Err(error);
                    }
                    focused_claim_rechecked = true;
                }
                // A trust-bound result can promote the already accepted receipt
                // only after the original claim and authority are rechecked and
                // only while the apply projection is absent. Its exclusive
                // recovery path below performs the final locked checks again.
                let mut trust_promoted = false;
                if let Ok(parsed_id) =
                    crate::app::repair_attempt::RepairAttemptId::parse(id.to_string())
                    && let Ok(manifest) =
                        crate::app::repair_attempt::load_repair_attempt_manifest_from(
                            &root, store_ref, &parsed_id,
                        )
                    && manifest.terminal_artifacts.is_empty()
                    && matches!(
                        manifest.focused_receipt_evaluation,
                        Some(crate::app::repair_attempt::FocusedReceiptEvaluation::Accepted { .. })
                    )
                    && let Some(pending) = manifest
                        .after
                        .as_ref()
                        .and_then(|after| after.focused_result.as_ref())
                    && let Some(result_path) = test_result.as_deref()
                    && let Some(binding) =
                        crate::app::python_repair_binding::load_retained_binding_from(
                            &root, store_ref, &parsed_id,
                        )?
                {
                    let apply_relative =
                        Path::new(crate::app::python_repair_binding::APPLY_RECORD_COMPAT_PATH);
                    if !crate::edit_cage::workflow_path_components_are_safe(&root, apply_relative)?
                    {
                        return Err("apply-record recovery path has a symlink, reparse point or hard-linked component; inspect it before retrying".to_string());
                    }
                    match std::fs::symlink_metadata(root.join(apply_relative)) {
                        Ok(_) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            refusal.selected_attempt =
                                Some((root.clone(), store.clone(), parsed_id.clone()));
                            refusal.stop_unrecorded = true;
                            let mut policy =
                                crate::app::repair_attempt::load_edit_cage_policy_from(
                                    &root, store_ref, &parsed_id,
                                )?;
                            crate::app::repair_attempt::include_resolved_explicit_store_operational_write(&mut policy, &root, store_ref, Some(&parsed_id), crate::app::repair_attempt::RepairAttemptStoreAccess::Open)?;
                            let supplied = validate_focused_run_input(&root, store_ref, &parsed_id, &policy, result_path).map_err(|error| {
                                refusal.typed = true;
                                format!("the finished focused result was refused: {error}; retry with the original --test-result FILE")
                            })?;
                            if !crate::app::focused_run::same_focused_claim(
                                &supplied.identity.record,
                                &pending.record,
                            ) {
                                refusal.typed = true;
                                return Err("the supplied focused result differs from the finished attempt; retry with the original --test-result FILE".to_string());
                            }
                            let packet = crate::app::repair_attempt::find_manifest_artifact_by_role(&manifest, "agent_packet").ok_or("repair attempt is missing its retained agent packet; run `ripr agent status` and start a new attempt")?;
                            let packet_path = root.join(&packet.path);
                            let packet_bytes =
                                crate::bounded_input::read(&packet_path).map_err(|error| {
                                    format!(
                                        "read retained repair packet {} failed: {error}",
                                        packet.path
                                    )
                                })?;
                            crate::app::repair_attempt::receipt_binding_from(
                                &root,
                                store_ref,
                                &manifest.seam_id,
                                &packet_path,
                                Some(id),
                            )
                            .map_err(|error| error.to_string())?;
                            crate::app::python_repair_binding::reverify_for_apply(
                                &manifest.seam_id,
                                &policy,
                                &packet_bytes,
                                &binding,
                                &edit_authorization,
                            )?;
                            crate::app::python_repair_binding::confirm_manifest_unchanged(&binding)
                                .map_err(|error| {
                                    if matches!(error, crate::app::python_repair_binding::ManifestConfirmationError::Replaced(_)) {
                                        refusal.typed = true;
                                    }
                                    error.message().to_string()
                                })?;
                            trust_promoted = crate::app::repair_attempt::complete_pending_terminal_retention_authorized_from(&root, store_ref, id, true)?;
                        }
                        Err(error) => {
                            return Err(format!(
                                "inspect apply-record recovery path failed: {error}; check its permissions, then retry"
                            ));
                        }
                    }
                }
                let completed = if trust_promoted {
                    false
                } else {
                    crate::app::repair_attempt::complete_pending_terminal_retention_authorized_from(
                        &root,
                        store_ref,
                        id,
                        focused_claim_rechecked,
                    )
                    .map_err(|error| {
                        repair_attempt_input_error(&caller_root, store_ref, Some(id), error)
                    })?
                };
                if completed
                    && let Ok(parsed_id) =
                        crate::app::repair_attempt::RepairAttemptId::parse(id.to_string())
                    && let Ok(manifest) =
                        crate::app::repair_attempt::load_repair_attempt_manifest_from(
                            &root, store_ref, &parsed_id,
                        )
                    && manifest
                        .after
                        .as_ref()
                        .is_some_and(|after| after.focused_result.is_some())
                {
                    let (document, summary, receipt_path) =
                        crate::app::repair_attempt::with_locked_terminal_manifest_from(
                            &root,
                            store_ref,
                            &parsed_id,
                            &manifest,
                            || recovered_focused_after_output(&root, store_ref, &manifest, json),
                        )?;
                    refusal.pending_stdout = Some(document);
                    refusal.stdout_document_printed = true;
                    if json {
                        refusal.pending_success_lines = summary;
                    }
                    refusal.success_receipt_path = Some(receipt_path);
                    return Ok(());
                }
                // Retention may have committed before the preceding process
                // could render its response. A caller supplying the original
                // claim can recover that response without changing the finish.
                if !completed
                    && let Ok(parsed_id) =
                        crate::app::repair_attempt::RepairAttemptId::parse(id.to_string())
                    && let Ok(manifest) =
                        crate::app::repair_attempt::load_repair_attempt_manifest_from(
                            &root, store_ref, &parsed_id,
                        )
                    && !manifest.terminal_artifacts.is_empty()
                    && let Some(pending) = manifest
                        .after
                        .as_ref()
                        .and_then(|after| after.focused_result.as_ref())
                    && let Some(result_path) = test_result.as_deref()
                    && crate::app::repair_attempt::find_manifest_artifact_by_role(
                        &manifest,
                        crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE,
                    )
                    .is_none()
                {
                    refusal.selected_attempt =
                        Some((root.clone(), store.clone(), parsed_id.clone()));
                    refusal.stop_unrecorded = true;
                    let (document, summary, receipt_path) =
                        crate::app::repair_attempt::with_locked_terminal_manifest_from(
                            &root,
                            store_ref,
                            &parsed_id,
                            &manifest,
                            || {
                                let mut policy =
                                    crate::app::repair_attempt::load_edit_cage_policy_from(
                                        &root, store_ref, &parsed_id,
                                    )?;
                                crate::app::repair_attempt::include_resolved_explicit_store_operational_write(
                                &mut policy, &root, store_ref, Some(&parsed_id),
                                crate::app::repair_attempt::RepairAttemptStoreAccess::Open,
                            )?;
                                let supplied = validate_focused_run_input(&root, store_ref, &parsed_id, &policy, result_path).map_err(|error| {
                                refusal.typed = true;
                                format!("the finished focused result was refused: {error}; retry with the original --test-result FILE")
                            })?;
                                if !crate::app::focused_run::same_focused_claim(
                                    &supplied.identity.record,
                                    &pending.record,
                                ) {
                                    refusal.typed = true;
                                    return Err("the supplied focused result differs from the finished attempt; retry with the original --test-result FILE".to_string());
                                }
                                let packet = crate::app::repair_attempt::find_manifest_artifact_by_role(&manifest, "agent_packet")
                                .ok_or("repair attempt is missing its retained agent packet; run `ripr agent status` and start a new attempt")?;
                                crate::app::repair_attempt::receipt_binding_from(
                                    &root,
                                    store_ref,
                                    &manifest.seam_id,
                                    &root.join(&packet.path),
                                    Some(id),
                                )
                                .map_err(|error| error.to_string())?;
                                recovered_focused_after_output(&root, store_ref, &manifest, json)
                            },
                        )?;
                    refusal.pending_stdout = Some(document);
                    refusal.stdout_document_printed = true;
                    if json {
                        refusal.pending_success_lines = summary;
                    }
                    refusal.success_receipt_path = Some(receipt_path);
                    return Ok(());
                }
                // If the process stopped after retaining focused evidence but
                // before the trust apply projection, recover only a missing
                // projection. Revalidate the claim, authorization, retained
                // receipt and live cage binding before publishing it with an
                // exclusive create, so another producer's file is never
                // replaced by this retry.
                if !completed
                    && let Ok(parsed_id) =
                        crate::app::repair_attempt::RepairAttemptId::parse(id.to_string())
                    && let Ok(manifest) =
                        crate::app::repair_attempt::load_repair_attempt_manifest_from(
                            &root, store_ref, &parsed_id,
                        )
                    && !manifest.terminal_artifacts.is_empty()
                    && let Some(after) = manifest.after.as_ref()
                    && let Some(pending) = after.focused_result.as_ref()
                    && let Some(result_path) = test_result.as_deref()
                    && crate::app::repair_attempt::find_manifest_artifact_by_role(
                        &manifest,
                        crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE,
                    )
                    .is_some()
                {
                    let apply_path =
                        root.join(crate::app::python_repair_binding::APPLY_RECORD_COMPAT_PATH);
                    if !crate::edit_cage::workflow_path_components_are_safe(
                        &root,
                        Path::new(crate::app::python_repair_binding::APPLY_RECORD_COMPAT_PATH),
                    )? {
                        return Err("apply-record recovery path has a symlink, reparse point or hard-linked component; inspect it before retrying".to_string());
                    }
                    let missing = match std::fs::symlink_metadata(&apply_path) {
                        Ok(_) => false,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
                        Err(error) => {
                            return Err(format!(
                                "inspect {} failed: {error}; check its permissions, then retry",
                                apply_path.display()
                            ));
                        }
                    };
                    if missing {
                        refusal.selected_attempt =
                            Some((root.clone(), store.clone(), parsed_id.clone()));
                        refusal.stop_unrecorded = true;
                        crate::app::repair_attempt::with_locked_terminal_manifest_from(
                            &root,
                            store_ref,
                            &parsed_id,
                            &manifest,
                            || {
                                let mut policy =
                                    crate::app::repair_attempt::load_edit_cage_policy_from(
                                        &root, store_ref, &parsed_id,
                                    )?;
                                crate::app::repair_attempt::include_resolved_explicit_store_operational_write(
                            &mut policy, &root, store_ref, Some(&parsed_id),
                            crate::app::repair_attempt::RepairAttemptStoreAccess::Open,
                        )?;
                                let supplied = validate_focused_run_input(
                            &root,
                            store_ref,
                            &parsed_id,
                            &policy,
                            result_path,
                        ).map_err(|error| {
                            refusal.typed = true;
                            format!("the finished focused result was refused: {error}; retry with the original --test-result FILE")
                        })?;
                                if !crate::app::focused_run::same_focused_claim(
                                    &supplied.identity.record,
                                    &pending.record,
                                ) {
                                    refusal.typed = true;
                                    return Err("the supplied focused result differs from the finished attempt; retry with the original --test-result FILE".to_string());
                                }
                                let packet =
                                    crate::app::repair_attempt::find_manifest_artifact_by_role(
                                        &manifest,
                                        "agent_packet",
                                    )
                                    .ok_or("repair attempt is missing its retained agent packet; run `ripr agent status` and start a new attempt")?;
                                let packet_path = root.join(&packet.path);
                                let packet_bytes = crate::bounded_input::read(&packet_path)
                                    .map_err(|error| {
                                        format!(
                                            "read retained repair packet {} failed: {error}",
                                            packet.path
                                        )
                                    })?;
                                crate::app::repair_attempt::receipt_binding_from(
                                    &root,
                                    store_ref,
                                    &manifest.seam_id,
                                    &packet_path,
                                    Some(id),
                                )
                                .map_err(|error| error.to_string())?;
                                let binding =
                                    crate::app::python_repair_binding::load_retained_binding_from(
                                        &root, store_ref, &parsed_id,
                                    )?
                                    .ok_or(
                                        "repair attempt is missing its retained trust binding; run `ripr agent status` and start a new attempt",
                                    )?;
                                let verified =
                                    crate::app::python_repair_binding::reverify_for_apply(
                                        &manifest.seam_id,
                                        &policy,
                                        &packet_bytes,
                                        &binding,
                                        &edit_authorization,
                                    )?;
                                crate::app::python_repair_binding::confirm_manifest_unchanged(&binding)
                            .map_err(|error| {
                                if matches!(error, crate::app::python_repair_binding::ManifestConfirmationError::Replaced(_)) {
                                    refusal.typed = true;
                                }
                                error.message().to_string()
                            })?;
                                let (document, summary, receipt_path) =
                                    recovered_focused_after_output(
                                        &root, store_ref, &manifest, json,
                                    )?;
                                crate::app::python_repair_binding::recover_missing_apply_record_from(
                            &root,
                            store_ref,
                            &parsed_id,
                            &binding.artifact_sha256,
                            &verified,
                            edit_authorization.authority.as_deref().unwrap_or_default(),
                            after,
                        )?;
                                refusal.pending_stdout = Some(document);
                                refusal.stdout_document_printed = true;
                                if json {
                                    refusal.pending_success_lines = summary;
                                }
                                refusal.success_receipt_path = Some(receipt_path);
                                Ok(())
                            },
                        )?;
                        return Ok(());
                    }
                }
                // The workflow lock is held for the whole after phase. If a
                // prior process died before completing recoverable evidence,
                // it cannot still be writing; restore only its exact focused
                // finish and only after the caller has re-supplied the same
                // validated claim. A missing or changed claim leaves it intact.
                if !completed
                    && let Ok(parsed_id) =
                        crate::app::repair_attempt::RepairAttemptId::parse(id.to_string())
                    && let Ok(manifest) =
                        crate::app::repair_attempt::load_repair_attempt_manifest_from(
                            &root, store_ref, &parsed_id,
                        )
                    && manifest.terminal_artifacts.is_empty()
                    && let Some(after) = manifest.after.as_ref()
                    && let Some(pending) = after.focused_result.as_ref()
                {
                    refusal.selected_attempt =
                        Some((root.clone(), store.clone(), parsed_id.clone()));
                    refusal.stop_unrecorded = true;
                    if test_result.is_none()
                        && matches!(
                            manifest.focused_receipt_evaluation,
                            Some(
                                crate::app::repair_attempt::FocusedReceiptEvaluation::Accepted { .. }
                            )
                        )
                    {
                        refusal.typed = true;
                        return Err("recovery of a committed focused receipt needs the same --test-result FILE; if no valid receipt is available, inspect the attempt with `ripr agent status` and start a new attempt".to_string());
                    }
                    if pending.receipt_protocol.as_deref() != Some("durable-v1")
                        || manifest.focused_receipt_evaluation.is_some()
                    {
                        refusal.typed = true;
                        return Err("the interrupted focused receipt evaluation has no safely recoverable outcome; inspect the attempt with `ripr agent status` and start a new attempt".to_string());
                    }
                    let Some(result_path) = test_result.as_deref() else {
                        refusal.typed = true;
                        return Err("the interrupted focused finish needs a retry; use the same --test-result FILE to restore the attempt".to_string());
                    };
                    let mut policy = crate::app::repair_attempt::load_edit_cage_policy_from(
                        &root,
                        store_ref,
                        &manifest.repair_attempt_id,
                    )?;
                    crate::app::repair_attempt::include_resolved_explicit_store_operational_write(
                        &mut policy,
                        &root,
                        store_ref,
                        Some(&manifest.repair_attempt_id),
                        crate::app::repair_attempt::RepairAttemptStoreAccess::Open,
                    )?;
                    let supplied = validate_focused_run_input(
                        &root,
                        store_ref,
                        &manifest.repair_attempt_id,
                        &policy,
                        result_path,
                    ).map_err(|error| {
                        refusal.typed = true;
                        format!("the interrupted focused result was refused: {error}; retry with the original --test-result FILE")
                    })?;
                    if !crate::app::focused_run::same_focused_claim(
                        &supplied.identity.record,
                        &pending.record,
                    ) {
                        refusal.typed = true;
                        return Err("the supplied focused result differs from the interrupted finish; retry with the original --test-result FILE".to_string());
                    }
                    // A trust-bound retry must re-affirm the original edit
                    // authority before it restores the durable finish.
                    if let Some(binding) =
                        crate::app::python_repair_binding::load_retained_binding_from(
                            &root,
                            store_ref,
                            &manifest.repair_attempt_id,
                        )?
                    {
                        let packet = crate::app::repair_attempt::find_manifest_artifact_by_role(
                            &manifest,
                            "agent_packet",
                        )
                        .ok_or("repair attempt is missing its retained agent packet; run `ripr agent status` and start a new attempt")?;
                        let packet_bytes = crate::bounded_input::read(root.join(&packet.path))
                            .map_err(|error| {
                                format!(
                                    "read retained repair packet {} failed: {error}",
                                    packet.path
                                )
                            })?;
                        crate::app::python_repair_binding::reverify_for_apply(
                            &manifest.seam_id,
                            &policy,
                            &packet_bytes,
                            &binding,
                            &edit_authorization,
                        )?;
                        crate::app::python_repair_binding::confirm_manifest_unchanged(&binding)
                            .map_err(|error| {
                                if matches!(error, crate::app::python_repair_binding::ManifestConfirmationError::Replaced(_)) {
                                    refusal.typed = true;
                                }
                                error.message().to_string()
                            })?;
                    }
                    crate::app::repair_attempt::restore_focused_finish_from(
                        &root,
                        store_ref,
                        &manifest.repair_attempt_id,
                        after,
                    )?;
                    refusal.stop_unrecorded = false;
                }
            }
            let attempt = crate::app::repair_attempt::resolve_awaiting_repair_attempt_from(
                &root,
                store_ref,
                attempt_id.as_deref(),
                seam_id.as_deref(),
            )
            .map_err(|error| {
                repair_attempt_input_error(&caller_root, store_ref, attempt_id.as_deref(), error)
            })?;
            refusal.selected_attempt =
                Some((root.clone(), store.clone(), attempt.attempt_id.clone()));
            if !quiet {
                eprintln!(
                    "ripr: agent repair --phase after for attempt `{}` (seam `{}`) at {}",
                    attempt.attempt_id.as_str(),
                    attempt.seam_id,
                    crate::output::path::human_path(&caller_root)
                );
            }
            // A C2a-era gap marker recorded only the symbolic base. It is not
            // re-resolved as if it were the original immutable base: the
            // attempt refuses with a fresh start instead.
            if attempt.gap_base.is_some() && attempt.gap_base_commit.is_none() {
                let store_flag = crate::app::repair_attempt::quoted_store_flag(store_ref);
                let start = crate::app::gap_bound_repair::repair_start_command(
                    &crate::agent::loop_commands::bound_root(&caller_root.to_string_lossy()),
                    &store_flag,
                    &attempt.seam_id,
                    attempt.gap_base.as_deref(),
                );
                refusal.narrate(format!(
                    "attempt `{}` was started by an earlier ripr build that recorded only the symbolic base `{}`, not the commit it named; the after phase will not re-resolve that ref as if it were the original base. Start a fresh attempt: `{start}`",
                    attempt.attempt_id.as_str(),
                    attempt.gap_base.as_deref().unwrap_or_default(),
                ));
                refusal.typed = true;
                return Err(format!(
                    "repair attempt `{}` has no recorded base commit (legacy gap-bound marker); start a fresh attempt",
                    attempt.attempt_id.as_str()
                ));
            }
            // The attempt authority owns the retry budget: a spent budget is a
            // stop state, not another retry.
            let prior_refusals = crate::app::repair_attempt::load_repair_attempt_manifest_from(
                &root,
                store_ref,
                &attempt.attempt_id,
            )
            .map_err(|error| {
                repair_attempt_input_error(&caller_root, store_ref, attempt_id.as_deref(), error)
            })?;
            if prior_refusals.state == crate::app::repair_attempt::RepairAttemptState::AwaitingEdit
                && crate::app::repair_attempt::after_refusal_budget_exhausted(&prior_refusals)
            {
                for line in repair_after_retry_budget_lines(
                    &caller_root,
                    store_ref,
                    &attempt,
                    crate::app::repair_attempt::after_refusal_total(&prior_refusals),
                ) {
                    refusal.narrate(line);
                }
                refusal.typed = true;
                refusal.code =
                    Some(crate::app::task_first::RepairRefusalCode::RetryBudgetExhausted);
                refusal.stop_unrecorded = true;
                return Err(format!(
                    "repair attempt `{}` has spent its after-phase retry budget ({} refusals); start a new attempt with `ripr agent repair --phase before`",
                    attempt.attempt_id.as_str(),
                    crate::app::repair_attempt::after_refusal_total(&prior_refusals)
                ));
            }
            let prior_refusals = crate::app::repair_attempt::after_refusal_total(&prior_refusals);
            if !quiet {
                eprintln!(
                    "ripr: consuming attempt manifest {}",
                    output::path::human_path(&attempt.manifest_path)
                );
            }
            // #6033: remember which shared workflow artifacts existed before
            // this phase wrote its own (preserving the previous projection's
            // bytes), so the outcome resolver can withdraw the fresh ones
            // and restore the pre-attempt state when the cage refuses.
            refusal.workflow_artifacts = Some(SharedWorkflowArtifacts::track(
                &root,
                attempt.gap_base.is_some(),
            )?);

            // The retained before snapshot and packet are the transaction's
            // authority. The repository-global after, verify, receipt, and
            // status paths remain compatibility projections for existing
            // review and cockpit consumers.
            let before = attempt.before_snapshot_path.clone();
            // #9103 (RIPR-SPEC-0311): a gap-bound attempt re-runs the same
            // diff-scoped check its before phase ran, against the commit the
            // base resolved to then, and compares by gap id. Seam-bound
            // attempts keep the repo-exposure snapshot.
            let gap_bound = attempt.gap_base.is_some();
            // The gap-bound after snapshot is also the analysis outcome its
            // receipt reads: the same complete, diff-scoped producer document
            // against the gap's own base, not a second run against a default
            // base that could disagree with the closure it certifies.
            let mut gap_analysis_outcome: Option<String> = None;
            let after = if let Some(base_commit) = attempt.gap_base_commit.as_deref() {
                let after = root
                    .join("target/ripr/workflow")
                    .join(crate::app::gap_bound_repair::GAP_BOUND_AFTER_SNAPSHOT_FILE);
                let snapshot = super::check::gap_check_findings_snapshot(&root, base_commit)?;
                refusal
                    .workflow_artifacts
                    .as_mut()
                    .ok_or("workflow tracking missing; report this as a ripr bug with the command you ran")?
                    .write(&after, snapshot.rendered.as_bytes())?;
                gap_analysis_outcome = Some(snapshot.rendered);
                after
            } else {
                let after = root.join("target/ripr/workflow/after.repo-exposure.json");
                let bytes = write_agent_repo_exposure_snapshot(&root, &after)?;
                refusal
                    .workflow_artifacts
                    .as_mut()
                    .ok_or("workflow tracking missing; report this as a ripr bug with the command you ran")?
                    .note_write(&after, &bytes)?;
                after
            };

            let packet_path = attempt.packet_path.clone();
            let packet_bytes = crate::bounded_input::read(&packet_path).map_err(|error| {
                format!(
                    "read retained repair packet {} failed: {error}",
                    crate::output::path::human_path(&packet_path)
                )
            })?;
            let packet_text = String::from_utf8(packet_bytes.clone())
                .map_err(|error| format!("retained repair packet is not UTF-8: {error}; start a new attempt with `ripr agent repair --phase before`"))?;
            let mut cage_policy = crate::app::repair_attempt::edit_cage_policy_from_packet_in(
                &root,
                &packet_text,
                &attempt.seam_id,
            )?;
            crate::app::repair_attempt::include_resolved_explicit_store_operational_write(
                &mut cage_policy,
                &root,
                store_ref,
                Some(&attempt.attempt_id),
                crate::app::repair_attempt::RepairAttemptStoreAccess::Open,
            )?;

            // The trust binding, when the attempt carries one, is re-verified
            // by digest immediately before the applied edit is recorded.
            let retained_binding = crate::app::python_repair_binding::load_retained_binding_from(
                &root,
                store_ref,
                &attempt.attempt_id,
            )?;
            let verified_binding = match &retained_binding {
                Some(binding) => Some(crate::app::python_repair_binding::reverify_for_apply(
                    &attempt.seam_id,
                    &cage_policy,
                    &packet_bytes,
                    binding,
                    &edit_authorization,
                )?),
                None => {
                    if edit_authorization.authorized {
                        return Err(
                            "agent repair --edit-authorized/--edit-authority require an attempt whose before phase recorded a python repair-trust binding; this attempt is not trust-bound; drop those flags, or start a trust-bound attempt with `--phase before`"
                                .to_string(),
                        );
                    }
                    None
                }
            };

            // An ordinary attempt admits commits made on top of its prepared
            // head (a committed focused test) and the edit cage evaluates
            // every committed path. A HEAD that no longer descends from the
            // prepared head is refused here, before anything is finished, so
            // the attempt stays awaiting the edit and the recovery below can
            // restore the prepared head. A trust-bound attempt keeps its
            // exact-head rule and its typed `stale` record. The rule is the
            // attempt authority's, which `ripr agent status` reads too.
            let head_movement =
                match crate::app::repair_attempt::after_phase_head_admission_by_id_from(
                    &root,
                    store_ref,
                    &attempt.attempt_id,
                )? {
                    crate::app::repair_attempt::AfterPhaseHeadAdmission::Current { movement } => {
                        movement
                    }
                    crate::app::repair_attempt::AfterPhaseHeadAdmission::FinishesStale {
                        ..
                    } => crate::edit_cage::HeadMovement::RequireBaselineHead,
                    crate::app::repair_attempt::AfterPhaseHeadAdmission::RefusedDiverged {
                        current_head,
                    } => {
                        for line in crate::app::repair_attempt::diverged_head_recovery_for_subject(
                            &crate::agent::loop_commands::bound_root(
                                &caller_root.to_string_lossy(),
                            ),
                            attempt.attempt_id.as_str(),
                            &attempt.seam_id,
                            &attempt.repository_head,
                            &current_head,
                            &crate::app::repair_attempt::quoted_store_flag(store_ref),
                            attempt.gap_base.as_deref(),
                        )
                        .lines()
                        {
                            refusal.narrate(line);
                        }
                        // A deliberate named refusal: narrated cause and recovery
                        // above, so it maps to the decision exit code 3.
                        refusal.typed = true;
                        return Err(format!(
                            "repair attempt `{}` cannot finish: HEAD {current_head} does not descend from its before-phase head {}; check out the before-phase head, or start a new attempt with `ripr agent repair --phase before`",
                            attempt.attempt_id.as_str(),
                            attempt.repository_head
                        ));
                    }
                };

            // #13203 slice B: a caller-supplied focused test result is
            // validated against this attempt before anything is finished, so
            // a refused result leaves the attempt awaiting its edit. ripr
            // does not run the tests; it checks the claim's shape, its binding
            // to this attempt and the HEAD this phase evaluates, and that a
            // test ran in the selected file or inline module.
            let focused_run = match test_result.as_deref() {
                None => None,
                Some(path) => {
                    match validate_focused_run_input(
                        &root,
                        store_ref,
                        &attempt.attempt_id,
                        &cage_policy,
                        path,
                    ) {
                        Ok(record) => Some(record),
                        Err(error) => {
                            refusal.narrate(format!("focused test result refused: {error}"));
                            let recovery = focused_result_recovery_lines(
                                &caller_root,
                                store_ref,
                                &attempt,
                                &cage_policy,
                                Some(prior_refusals),
                            );
                            for line in &recovery {
                                refusal.narrate(line.clone());
                            }
                            refusal.typed = true;
                            if prior_refusals.saturating_add(1)
                                >= crate::app::repair_attempt::REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET
                            {
                                refusal.code = Some(
                                    crate::app::task_first::RepairRefusalCode::RetryBudgetExhausted,
                                );
                            }
                            return Err(format!(
                                "repair attempt `{}` refused the focused test result: {error}; use these recovery instructions: {}",
                                attempt.attempt_id.as_str(),
                                recovery.join(" ")
                            ));
                        }
                    }
                }
            };

            // #13203 slice C: an attempt that follows a new-test proposal
            // finishes only with a recorded focused run that counted a test
            // and failed none. Refusing here leaves the attempt awaiting its
            // edit, like any refused result. A proposal whose file was never
            // created is left to the cage verdict, which names that.
            let inline_baseline = inline_proposal_baseline_tests(
                &root,
                store_ref,
                &attempt.attempt_id,
                &cage_policy,
            )?;
            if cage_policy.new_test_proposal.is_some()
                && root.join(cage_policy.selected_target.path()).is_file()
                && let Err(error) = crate::app::focused_run::require_passing_run(
                    focused_run.as_ref().map(|run| &run.record),
                    attempt.attempt_id.as_str(),
                    inline_baseline.as_ref(),
                )
            {
                // #16164: no result at all is a usage refusal, not a failed
                // attempt: it is typed and narrated like any other, but it
                // charges no retry. A supplied result this gate refuses
                // (zero-count, failing, not new) still counts.
                let charged = focused_run.is_some();
                refusal.narrate(format!("focused test result required: {error}"));
                let recovery = focused_result_recovery_lines(
                    &caller_root,
                    store_ref,
                    &attempt,
                    &cage_policy,
                    charged.then_some(prior_refusals),
                );
                for line in &recovery {
                    refusal.narrate(line.clone());
                }
                refusal.typed = true;
                if !charged {
                    refusal.stop_unrecorded = true;
                } else if prior_refusals.saturating_add(1)
                    >= crate::app::repair_attempt::REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET
                {
                    refusal.code =
                        Some(crate::app::task_first::RepairRefusalCode::RetryBudgetExhausted);
                }
                return Err(format!(
                    "repair attempt `{}` cannot finish: {error}; use these recovery instructions: {}",
                    attempt.attempt_id.as_str(),
                    recovery.join(" ")
                ));
            }

            // Review summaries consume the canonical diff-scoped producer
            // outcome. Generate it from the same current root before issuing
            // the receipt so the built-in repair route cannot report a clean
            // review packet without completeness evidence.
            let outcome_path =
                root.join(crate::agent::loop_commands::WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT);
            let outcome_bytes = match &gap_analysis_outcome {
                Some(rendered) => rendered.as_bytes().to_vec(),
                None => render_agent_analysis_outcome(&root)?,
            };
            refusal
                .workflow_artifacts
                .as_mut()
                .ok_or(
                    "workflow tracking missing; report this as a ripr bug with the command you ran",
                )?
                .write(&outcome_path, &outcome_bytes)?;

            let verify_options = AgentVerifyOptions {
                root: root.clone(),
                root_explicit: true,
                before,
                after,
                // Closure is positive evidence only: the shared verifier
                // requires this gap open before and `exposed` after.
                gap_id: gap_bound.then(|| attempt.seam_id.clone()),
                json: true,
            };

            let verify_json = root.join("target/ripr/workflow/agent-verify.json");
            let rendered_verify = match render_agent_verify(&verify_options) {
                Ok(rendered) => rendered,
                Err(error) => {
                    // Deliberate named refusals are typed (exit 3) from
                    // [`AgentVerifyError`], not message-prefix matching (#12102).
                    // The no-movement arm is producer-typed (#14021): the
                    // class rides on `AgentVerifyMovementError`, so a reworded
                    // rendering cannot reroute this narration.
                    if let AgentVerifyError::Refusal { kind, message } = &error {
                        match kind {
                            AgentVerifyRefusalKind::InputDrift => {
                                for line in repair_after_input_drift_lines(
                                    &caller_root,
                                    store_ref,
                                    &attempt,
                                ) {
                                    refusal.narrate(line);
                                }
                            }
                            AgentVerifyRefusalKind::GapBinding => {
                                refusal.narrate(format!("{message}."));
                                refusal.code = Some(no_movement_refusal_code(prior_refusals));
                                for line in repair_after_no_movement_lines(
                                    &caller_root,
                                    store_ref,
                                    &attempt,
                                    &cage_policy,
                                    prior_refusals,
                                ) {
                                    refusal.narrate(line);
                                }
                            }
                            AgentVerifyRefusalKind::NoMovement => {
                                refusal.code = Some(no_movement_refusal_code(prior_refusals));
                                for line in repair_after_no_movement_lines(
                                    &caller_root,
                                    store_ref,
                                    &attempt,
                                    &cage_policy,
                                    prior_refusals,
                                ) {
                                    refusal.narrate(line);
                                }
                            }
                        }
                        refusal.typed = true;
                    }
                    return Err(error.message().to_string());
                }
            };
            refusal
                .workflow_artifacts
                .as_mut()
                .ok_or(
                    "workflow tracking missing; report this as a ripr bug with the command you ran",
                )?
                .write(&verify_json, rendered_verify.as_bytes())?;

            // With --json, stdout carries exactly one JSON document on every
            // path, like every other agent command. The verify outcome is held until the
            // tail below settles: on success the single document is the
            // repair-after-result envelope carrying the verify result under
            // `verify` and the status report under `agent_status`; when the
            // tail refuses, the verify document alone is printed — the
            // refusal bytes this phase always produced, and still one document
            // an orchestrator can parse with one JSON.parse call. The one
            // #6033 exception: when the cage finished the attempt as not
            // receipt-ready, the printed document is the typed
            // `repair_after_failure` envelope, because a success-shaped
            // verify document beside a terminal attempt is exactly the green
            // repair story the driver cannot trust.
            let after_tail = |refusal: &mut AfterPhaseRefusalContext| -> Result<String, String> {
                // A failure past this point leaves the phase's fresh
                // projections standing when the attempt stays retryable
                // (the outcome resolver keys on this flag).
                refusal.tail_reached = true;
                use crate::app::python_repair_binding::{
                    ManifestConfirmationError, confirm_manifest_unchanged, write_apply_record_from,
                };
                use crate::app::repair_attempt::{
                    finish_repair_attempt_with_workflow_backups_from,
                    restore_repair_attempt_to_awaiting_edit_from,
                };

                // The retained binding's manifest bytes are confirmed again
                // immediately before the durable finish: the apply
                // verification ran before several expensive operations, and a
                // manifest replaced inside that window must refuse instead of
                // silently advancing the attempt against replaced trust data.
                // This is a deliberate named refusal: it maps to exit code 3.
                if let Some(binding) = &retained_binding
                    && let Err(error) = confirm_manifest_unchanged(binding)
                {
                    // Only a manifest replaced inside the late window is a
                    // deliberate named refusal (exit 3); a manifest or
                    // retained binding that cannot be read or validated is
                    // operational (exit 2).
                    if matches!(error, ManifestConfirmationError::Replaced(_)) {
                        refusal.typed = true;
                    }
                    return Err(error.into());
                }

                // Finish only after all command-owned after artifacts exist.
                // This makes the durable delta the exact delta the receipt
                // binds, while the receipt itself remains outside the measured
                // edit window.
                let owned_backups = refusal
                    .workflow_artifacts
                    .as_ref()
                    .ok_or("workflow tracking missing; report this as a ripr bug with the command you ran")?
                    .owned_backups(&root)?;
                let cage_after = match finish_repair_attempt_with_workflow_backups_from(
                    &root,
                    store_ref,
                    &attempt.attempt_id,
                    &packet_path,
                    head_movement,
                    &owned_backups,
                    focused_run.as_ref().map(|run| &run.identity),
                ) {
                    Ok(after) => after,
                    Err(error) => {
                        // A commit lost to a concurrent after phase is a
                        // deliberate named retry refusal (exit 3): nothing
                        // broke, the attempt simply moved underfoot, and the
                        // recovery is to retry. Other finish errors stay
                        // operational (exit 2).
                        if crate::app::repair_attempt::repair_attempt_focused_identity_is_retry_refusal(&error) {
                            refusal.narrate(error.clone());
                            refusal.typed = true;
                        } else if crate::app::repair_attempt::repair_attempt_proposal_focused_required_is_refusal(&error) {
                            // #13203 slice C at the finish authority: the
                            // proposal file appeared after the gate above
                            // looked. Narrate and type it like that gate,
                            // including its #16164 rule: a missing result
                            // charges no retry.
                            let charged = focused_run.is_some();
                            refusal.narrate(format!("focused test result required: {error}"));
                            for line in focused_result_recovery_lines(
                                &caller_root,
                                store_ref,
                                &attempt,
                                &cage_policy,
                                charged.then_some(prior_refusals),
                            ) {
                                refusal.narrate(line);
                            }
                            refusal.typed = true;
                            if !charged {
                                refusal.stop_unrecorded = true;
                            } else if prior_refusals.saturating_add(1)
                                >= crate::app::repair_attempt::REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET
                            {
                                refusal.code = Some(
                                    crate::app::task_first::RepairRefusalCode::RetryBudgetExhausted,
                                );
                            }
                        } else if crate::app::repair_attempt::repair_attempt_commit_error_is_retry_refusal(
                            &error,
                        ) {
                            for line in repair_after_commit_busy_lines(
                                &caller_root,
                                store_ref,
                                &attempt,
                                &error,
                            ) {
                                refusal.narrate(line);
                            }
                            refusal.typed = true;
                        }
                        return Err(error);
                    }
                };
                // #6033: record the terminal finish the moment the cage
                // lands non-Compliant, so the tail's error path can print
                // the typed failure envelope and withdraw this phase's
                // shared artifacts instead of the success-shaped document.
                if cage_after.verdict.status != crate::edit_cage::EditCageVerdictStatus::Compliant {
                    if focused_run.is_some() && !quiet {
                        eprintln!(
                            "ripr: focused test result not recorded: the edit cage did not finish compliant"
                        );
                    }
                    let finished_state =
                        crate::app::repair_attempt::repair_attempt_state_for_finish(&cage_after);
                    refusal.code = Some(
                        crate::app::task_first::RepairRefusalCode::for_finished_state(
                            &finished_state,
                        ),
                    );
                    refusal.terminal_finish = Some(TerminalAttemptFinish {
                        attempt_id: cage_after.attempt_id.as_str().to_string(),
                        attempt_state: finished_state.as_label(),
                        edit_cage_verdict: cage_after.verdict.status.as_label(),
                    });
                }
                if !quiet {
                    eprintln!(
                        "ripr: edit-cage verdict for attempt `{}`: {:?}",
                        cage_after.attempt_id.as_str(),
                        cage_after.verdict.status
                    );
                }
                if let Some(line) = line_ending_only_note(&cage_after) {
                    refusal.narrate(line);
                }
                for line in repair_after_cage_recovery_lines(
                    &caller_root,
                    store_ref,
                    &attempt.seam_id,
                    &attempt.repository_head,
                    &cage_after,
                    attempt.gap_base.as_deref(),
                ) {
                    refusal.narrate(line);
                }

                // The receipt can refuse (for example an escape verdict is not
                // receipt-ready). The refusal must not swallow the typed apply
                // evidence, so the outcome is carried to the end and the apply
                // record is published either way.
                let mut evaluation_custody = if cage_after.focused_result.is_some() {
                    match crate::app::repair_attempt::start_focused_receipt_evaluation_from(
                        &root,
                        store_ref,
                        &attempt.attempt_id,
                        &cage_after,
                    ) {
                        Ok(custody) => Some(custody),
                        Err(error) => {
                            // The finish is committed but evaluation never
                            // started; give the attempt back for a retry
                            // rather than stranding it ready_to_finish.
                            return match crate::app::repair_attempt::restore_focused_finish_from(
                                &root,
                                store_ref,
                                &attempt.attempt_id,
                                &cage_after,
                            ) {
                                Ok(()) => Err(format!(
                                    "{error}; the attempt was restored to awaiting_edit; fix the publication error and retry the after phase"
                                )),
                                Err(restore_error) => Err(format!(
                                    "{error}; restoring the attempt for retry also failed: {restore_error}; inspect the attempt before retrying"
                                )),
                            };
                        }
                    }
                } else {
                    None
                };
                let test_changed = authored_test_changed(&cage_policy, &cage_after.verdict);
                // #9103: a gap-bound attempt's receipt is bound to the gap its
                // verify document closed (`bound_gap`); a cage that did not
                // admit the edit is a terminal refusal with no closure
                // reported, so no receipt is attempted for it.
                let receipt_result: Result<(), crate::app::repair_attempt::ReceiptBindingError> =
                    if gap_bound
                        && cage_after.verdict.status
                            != crate::edit_cage::EditCageVerdictStatus::Compliant
                    {
                        Err(crate::app::repair_attempt::ReceiptBindingError::from(
                            gap_bound_rejected_attempt_message(
                                cage_after.attempt_id.as_str(),
                                cage_after.verdict.status,
                                &attempt.seam_id,
                            ),
                        ))
                    } else {
                        run_agent_receipt_for_attempt(
                            AgentReceiptOptions {
                                root: root.clone(),
                                root_explicit: true,
                                verify_json: verify_json.clone(),
                                seam_id: attempt.seam_id.clone(),
                                attempt_id: None,
                                test_changed,
                                commands_run: Vec::new(),
                                json: true,
                                out: Some(root.join("target/ripr/reports/agent-receipt.json")),
                            },
                            Some(cage_after.attempt_id.as_str()),
                            Some(&packet_path),
                            store_ref,
                            evaluation_custody
                                .as_mut()
                                .map(|custody| (&cage_after, custody)),
                        )
                    };

                if let Err(error) = &receipt_result
                    && cage_after.focused_result.is_some()
                    && !matches!(
                        error,
                        crate::app::repair_attempt::ReceiptBindingError::TrustedSurfaceUntrusted { .. }
                    )
                {
                    return match crate::app::repair_attempt::restore_owned_focused_evaluation_from(
                        &root,
                        store_ref,
                        &attempt.attempt_id,
                        &cage_after,
                        evaluation_custody
                            .take()
                            .ok_or("focused evaluation custody is missing; inspect the attempt")?,
                    ) {
                        Ok(()) => Err(format!(
                            "{error}; the attempt was restored to awaiting_edit; fix the publication error and retry the after phase"
                        )),
                        Err(restore_error) => Err(format!(
                            "{error}; restoring the attempt for retry also failed: {restore_error}; inspect the attempt before retrying"
                        )),
                    };
                }

                // Attempt-local copy of the just-written receipt and the
                // verify document it was built from. The compatibility
                // projection above can be replaced by a later finish; this
                // retain is the surviving authority for this attempt.
                let mut focused_retention_custody = None;
                if receipt_result.is_ok() {
                    let receipt_path = root.join("target/ripr/reports/agent-receipt.json");
                    let gap_after_path = root
                        .join("target/ripr/workflow")
                        .join(crate::app::gap_bound_repair::GAP_BOUND_AFTER_SNAPSHOT_FILE);
                    let focused_path = root
                        .join("target/ripr/workflow/focused-results")
                        .join(attempt.attempt_id.as_str())
                        .join(crate::app::focused_run::FOCUSED_RUN_ARTIFACT_FILE);
                    let mut sources = vec![
                        crate::app::repair_attempt::BeforeArtifactSource {
                            role: crate::app::repair_attempt::TERMINAL_RECEIPT_ROLE,
                            path: &receipt_path,
                        },
                        crate::app::repair_attempt::BeforeArtifactSource {
                            role: crate::app::repair_attempt::TERMINAL_VERIFY_ROLE,
                            path: &verify_json,
                        },
                    ];
                    if gap_bound {
                        sources.push(crate::app::repair_attempt::BeforeArtifactSource {
                            role: crate::app::repair_attempt::TERMINAL_GAP_AFTER_ROLE,
                            path: &gap_after_path,
                        });
                    }
                    // A compliant finish records the validated focused run
                    // beside the receipt and verify results.
                    let retention_result = (|| -> Result<(), String> {
                        if let Some(record) = &focused_run
                            && cage_after.verdict.status
                                == crate::edit_cage::EditCageVerdictStatus::Compliant
                        {
                            output::file_write::write(&focused_path, &record.record.render()?).map_err(
                            |error| {
                                format!(
                                    "publish {} failed: {error}; check you can write to that path, then rerun",
                                    focused_path.display()
                                )
                            },
                        )?;
                            sources.push(crate::app::repair_attempt::BeforeArtifactSource {
                                role: crate::app::repair_attempt::TERMINAL_FOCUSED_RUN_ROLE,
                                path: &focused_path,
                            });
                        }
                        let (_, custody) =
                            crate::app::repair_attempt::retain_terminal_evidence_with_custody_from(
                                &root,
                                store_ref,
                                &attempt.attempt_id,
                                &sources,
                                cage_after.focused_result.as_ref().map(|_| &cage_after),
                            )?;
                        focused_retention_custody = custody;
                        Ok(())
                    })();
                    if let Err(error) = retention_result {
                        if cage_after.focused_result.is_some() {
                            match crate::app::repair_attempt::restore_owned_focused_evaluation_from(
                                &root,
                                store_ref,
                                &attempt.attempt_id,
                                &cage_after,
                                evaluation_custody.take().ok_or(
                                    "focused evaluation custody is missing; inspect the attempt",
                                )?,
                            ) {
                                Ok(()) => {
                                    refusal.terminal_finish = None;
                                    return Err(format!(
                                        "{error}; the attempt was restored to awaiting_edit; fix the publication error and retry the after phase"
                                    ));
                                }
                                Err(restore_error) => {
                                    return Err(format!(
                                        "{error}; restoring the attempt for retry also failed: {restore_error}; inspect the attempt before retrying"
                                    ));
                                }
                            }
                        }
                        return Err(error);
                    }
                }

                // The status report the finished after phase embeds in its
                // single stdout document. Built here it reads exactly what
                // `ripr agent status --json` would print at this point: after
                // the finish and the receipt write, before the apply record.
                let status_report =
                    app::agent_status::build_agent_status_report_from(&root, &root, store_ref);
                let status_rendered = app::agent_status::render_agent_status_json(&status_report)?;

                // The apply record is published last: the receipt re-evaluates
                // the edit cage over the exact delta finish measured, so no
                // artifact write may land between finish and the receipt
                // binding.
                // The retained binding's manifest bytes are confirmed once
                // more immediately before the record write: the earlier
                // confirmation ran before the durable finish, so a manifest
                // replaced inside that finalize window must refuse here
                // instead of publishing an apply record against replaced trust
                // data. The refusal restores the attempt to awaiting_edit, so
                // the identical retry re-verifies everything.
                let mut apply_record_result: Result<(), String> = Ok(());
                let apply_inputs = (&retained_binding, &verified_binding);
                if let (Some(binding), Some(verified)) = apply_inputs {
                    // A manifest replaced inside the finalize window is a
                    // deliberate named refusal (exit code 3); a manifest or
                    // retained binding that cannot be read or validated, and
                    // a record write failure after a successful confirmation,
                    // are operational (exit code 2).
                    if let Err(error) = confirm_manifest_unchanged(binding) {
                        if matches!(error, ManifestConfirmationError::Replaced(_)) {
                            refusal.typed = true;
                        }
                        let message = error.message().to_string();
                        apply_record_result = if cage_after.focused_result.is_some() {
                            match focused_retention_custody.take() {
                                Some(custody) => match crate::app::repair_attempt::restore_owned_focused_retention_from(
                                    &root, store_ref, &attempt.attempt_id, &cage_after, custody,
                                ) {
                                    Ok(()) => Err(format!("{message}; the attempt was restored to awaiting_edit")),
                                    Err(restore_error) => Err(format!("{message}; restoring the attempt for retry also failed: {restore_error}; inspect the attempt before retrying")),
                                },
                                None => Err(message),
                            }
                        } else {
                            Err(message)
                        };
                    } else {
                        let record_outcome = write_apply_record_from(
                            &root,
                            store_ref,
                            &attempt.attempt_id,
                            &binding.artifact_sha256,
                            verified,
                            edit_authorization.authority.as_deref().unwrap_or_default(),
                            &cage_after,
                        );
                        match record_outcome {
                            Ok(apply_record_path) => {
                                if !quiet {
                                    eprintln!(
                                        "ripr: python repair-trust apply record: {}",
                                        crate::output::path::human_path(&apply_record_path)
                                    );
                                }
                            }
                            Err(error) => {
                                // Finish already advanced the durable state, so a
                                // failed record publication must restore the
                                // attempt to awaiting_edit: the identical retry is
                                // otherwise rejected and the record could never be
                                // recreated.
                                let restored = if cage_after.focused_result.is_some() {
                                    match focused_retention_custody.take() {
                                        Some(custody) => crate::app::repair_attempt::restore_owned_focused_retention_from(
                                            &root, store_ref, &attempt.attempt_id, &cage_after, custody,
                                        ),
                                        None => Err("focused terminal retention belongs to another writer; inspect the attempt before retrying".to_string()),
                                    }
                                } else {
                                    restore_repair_attempt_to_awaiting_edit_from(
                                        &root,
                                        store_ref,
                                        &attempt.attempt_id,
                                    )
                                };
                                match restored {
                                    Ok(()) => {
                                        eprintln!(
                                            "ripr: apply record publication failed; the attempt was restored to awaiting_edit for a retry"
                                        );
                                        // The durable state is retryable again,
                                        // so the terminal marker must not stand:
                                        // the error path would otherwise report
                                        // `failed` in the envelope and withdraw
                                        // artifacts a retry owns (#6701 review).
                                        refusal.terminal_finish = None;
                                        apply_record_result = Err(error);
                                    }
                                    Err(restore_error) => {
                                        apply_record_result = Err(
                                            if cage_after.focused_result.is_some() {
                                                format!(
                                                    "{error}; rolling the attempt back for a retry also failed: {restore_error}; inspect the attempt and retained evidence before retrying"
                                                )
                                            } else {
                                                format!(
                                                    "{error}; rolling the attempt back for a retry also failed: {restore_error}; remove target/ripr/workflow by hand, then rerun the repair command"
                                                )
                                            },
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                // The receipt's trusted-surface refusal is a deliberate named
                // refusal (#5262): the attempt is terminal, and the bare
                // one-liner never said the production premise must be
                // committed first. Narrate the cause and the restart route so
                // an agent that still hits it mid-loop can recover, and let
                // the narration ride into the attempt record that
                // `agent status` reports.
                if let Err(error) = &receipt_result
                    && matches!(
                        error,
                        crate::app::repair_attempt::ReceiptBindingError::TrustedSurfaceUntrusted { .. }
                    )
                {
                    for line in repair_after_trusted_surface_recovery_lines(
                        &caller_root,
                        store_ref,
                        &attempt,
                        &error.message(),
                    ) {
                        refusal.narrate(line);
                    }
                    // The class, not the message text, marks this refusal
                    // typed (#12102): rewording the narration cannot flip the
                    // exit code an agent branches on.
                    refusal.typed = true;
                    refusal.trusted_surface_receipt = true;
                }
                receipt_result.map_err(|error| error.message())?;
                apply_record_result?;

                if let Some(record) = &focused_run
                    && !quiet
                    && cage_after.verdict.status
                        == crate::edit_cage::EditCageVerdictStatus::Compliant
                {
                    eprintln!(
                        "ripr: focused test result recorded: {}",
                        record.record.summary()
                    );
                }

                Ok(status_rendered)
            };
            let status_rendered = match after_tail(&mut *refusal) {
                Ok(status_rendered) => status_rendered,
                Err(error) => {
                    // #6033: a cage-refused attempt must not read as a green
                    // repair on the documented stdout channel. The typed
                    // failure envelope names the terminal attempt state and
                    // the cage verdict; any other post-verify failure keeps
                    // the bare verify document this phase always printed.
                    if json {
                        let rendered = match refusal.terminal_finish.as_ref() {
                            Some(finish) => {
                                match render_repair_after_failure_json(
                                    finish,
                                    &error,
                                    &refusal.narration,
                                ) {
                                    Ok(rendered) => rendered,
                                    Err(render_error) => {
                                        eprintln!("ripr: {render_error}");
                                        rendered_verify.clone()
                                    }
                                }
                            }
                            None => rendered_verify.clone(),
                        };
                        refusal.pending_stdout = Some(rendered);
                        refusal.stdout_document_printed = true;
                    }
                    return Err(error);
                }
            };
            let document: serde_json::Value = serde_json::from_str(&rendered_verify)
                .map_err(|error| format!("parse rendered agent verify JSON failed: {error}; report this as a ripr bug with the command you ran"))?;
            let status_document: serde_json::Value = serde_json::from_str(&status_rendered)
                .map_err(|error| format!("parse rendered agent status JSON failed: {error}; report this as a ripr bug with the command you ran"))?;
            // The success output is its own versioned envelope
            // (`repair_after_result`), not a mutated verify document: the
            // verify outcome already owns the top-level `status` name
            // (`advisory`), so splicing `agent_status` into the 0.3 document
            // would leave two same-version documents with different shapes.
            // The verify document keeps every field, name, and value under
            // `verify`, and the status report rides beside it under
            // `agent_status`.
            // A gap-bound attempt (#9103) leads its narration with the gap
            // closure the verify document recorded; the receipt lines follow.
            let gap_lines = gap_closure_summary_lines(&document);
            let envelope = serde_json::json!({
                "schema_version": REPAIR_AFTER_RESULT_SCHEMA_VERSION,
                "kind": "repair_after_result",
                "verify": document,
                "agent_status": status_document,
            });
            let combined = serde_json::to_string_pretty(&envelope).map_err(|error| {
                format!("serialize after-phase result document failed: {error}; report this as a ripr bug with the command you ran")
            })?;
            let receipt_path = root.join("target/ripr/reports/agent-receipt.json");
            let mut summary_lines = gap_lines;
            // #14079: a finish that recorded the caller's focused result
            // reports it on the test-run line, not "none recorded".
            let reported_run = focused_run.as_ref().map(|run| run.record.reported());
            summary_lines.extend(repair_after_summary_lines(
                &receipt_path,
                reported_run.as_ref(),
            ));
            // The movement summary goes to stdout when stdout is the human
            // channel, and to stderr as narration beside the `--json`
            // document; never both, so a terminal shows it once.
            if json {
                refusal.pending_stdout = Some(format!("{combined}\n"));
                refusal.pending_success_lines = summary_lines;
            } else {
                refusal.pending_stdout = Some(after_phase_human_stdout(
                    &summary_lines,
                    &root.join("target/ripr/reports/agent-receipt.json"),
                    &verify_json,
                ));
            }
            refusal.success_receipt_path =
                Some(caller_root.join("target/ripr/reports/agent-receipt.json"));
            Ok(())
        }
        AgentRepairPhase::Verify => {
            ensure_command_root(&root, "agent repair --phase verify")?;
            let attempt_id = attempt_id.as_deref().ok_or_else(|| {
                "agent repair --phase verify lost its parsed attempt identity".to_string()
            })?;
            if !quiet {
                eprintln!(
                    "ripr: agent repair --phase verify for attempt `{attempt_id}` at {}",
                    crate::output::path::human_path(&root)
                );
            }
            let receipt_path = app::python_repair_verification::run_verification_phase(
                app::python_repair_verification::VerificationOptions {
                    root: &root,
                    attempt_id,
                    authorization: app::python_repair_verification::VerifyAuthorization {
                        authorized: verify_authorization.authorized,
                        authority: verify_authorization.authority.clone(),
                    },
                    rollback: verify_rollback,
                    store: store_ref,
                },
            )?;
            let rendered = std::fs::read_to_string(&receipt_path).map_err(|error| {
                format!(
                    "read verification receipt {} failed: {error}",
                    crate::output::path::human_path(&receipt_path)
                )
            })?;
            if json {
                print!("{rendered}");
            } else {
                println!(
                    "Verification receipt: {} (add --json to print it here)",
                    crate::agent::loop_commands::display_path(&receipt_path)
                );
            }
            if !quiet {
                eprintln!(
                    "ripr: verification receipt: {} (immutable; execution and static movement are separate observations)",
                    crate::output::path::human_path(&receipt_path)
                );
            }
            Ok(())
        }
    }
}

fn render_agent_analysis_outcome(root: &Path) -> Result<Vec<u8>, String> {
    let (mut input, config) = load_root_input_and_config(root)?;
    // Match the bare `ripr check --root <root> --format json` route used by
    // generated workflows: default-base resolution remains owned by the
    // analysis loader rather than being frozen to origin/main here.
    input.base = None;
    input.format = OutputFormat::Json;
    input.git_timeout = Some(app::default_cli_git_timeout());
    let output = app::check_workspace_with_config(input, &config)?;
    let rendered = app::render_check_with_config(&output, &OutputFormat::Json, &config)?;
    Ok(rendered.into_bytes())
}

fn write_agent_repo_exposure_snapshot(root: &Path, path: &Path) -> Result<Vec<u8>, String> {
    let config = load_for_root(root)?;
    let report = complete_agent_seam_inventory(root, &config, "agent repo-exposure snapshot")?;
    write_agent_repo_exposure_snapshot_with_report(
        root,
        &config,
        report,
        path,
        Some(crate::edit_cage::MAX_CAPTURE_FILE_BYTES),
    )?;
    read_workflow_file(path)?
        .map(|(bytes, _)| bytes)
        .ok_or_else(|| format!("snapshot {} disappeared after publication", path.display()))
}

/// `write_agent_repo_exposure_snapshot` over one caller-supplied inventory
/// (#5301 item 1): the before phase shares a single
/// `ClassifiedSeamsReport` across packet, start, and snapshot instead of
/// reloading the same classified seams three times. The report moves in as
/// the last consumer; the standalone and after-phase routes above load their
/// own report. The bytes are identical either way because the root and
/// config are the same.
fn write_agent_repo_exposure_snapshot_with_report(
    root: &Path,
    config: &RiprConfig,
    report: analysis::ClassifiedSeamsReport,
    path: &Path,
    max_capture_bytes: Option<u64>,
) -> Result<(), String> {
    let ts_guidance = output::render::detect_ts_full_repo_guidance_pub(root, &report.classified);
    let python_guidance =
        output::render::detect_python_repo_exposure_guidance_pub(root, &report.classified);
    let generated_skip = output::repo_exposure::GeneratedRustSkip::from_parts(
        report.skipped_generated,
        report.naming_only_skips,
        report.declined_rust_files,
    );
    let context = crate::agent::artifact::RepoExposureArtifactContext::for_repo_exposure(
        root.to_path_buf(),
        "ready".to_string(),
        None,
        config,
    )?
    .with_rust_inventory(
        report.corpus_key.as_ref(),
        &report.analyzed_production_files,
    );
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {} failed: {err}; check you can create files under that directory, then rerun", parent.display()))?;
    }
    // The before-phase snapshot is streamed without the bounded after-phase
    // backup reader. The shared output owner keeps the previous destination
    // intact if rendering or atomic publication fails.
    publish_agent_snapshot(path, max_capture_bytes, |writer| {
        output::repo_exposure::write_repo_exposure_json_with_context(
            &report.classified,
            report.limit_info.as_ref(),
            ts_guidance.as_ref(),
            python_guidance.as_ref(),
            generated_skip.as_ref(),
            &report.evidence_limitations,
            // Agent snapshots keep every seam (#14139 scope: `check --format repo-*`).
            crate::analysis::owner_opt_out::RepoOwnerOptOuts::default(),
            &context,
            writer,
        )
    })
}

fn publish_agent_snapshot(
    path: &Path,
    max_capture_bytes: Option<u64>,
    write_snapshot: impl FnOnce(&mut BufWriter<&mut std::fs::File>) -> Result<(), String>,
) -> Result<(), String> {
    output::file_write::write_with(path, |file| {
        let mut writer = BufWriter::new(&mut *file);
        write_snapshot(&mut writer).map_err(std::io::Error::other)?;
        writer.flush()?;
        drop(writer);
        // The after route must reject an uncapturable snapshot before the
        // atomic replacement, not after changing the tracked destination.
        if let Some(limit) = max_capture_bytes
            && file.metadata()?.len() > limit
        {
            return Err(std::io::Error::other(format!(
                "workflow snapshot exceeds capture limit of {limit} bytes"
            )));
        }
        Ok(())
    })
    .map_err(|error| {
        format!(
            "publish {} failed: {error}; check you can write to that path, then rerun",
            path.display()
        )
    })
}

/// Narration for the repair after phase: the receipt's summary, or a line
/// naming the receipt that could not be read so the gap is visible rather
/// than silently empty.
fn repair_after_summary_lines(
    receipt_path: &Path,
    reported_run: Option<&crate::output::agent_receipt::ReportedTestRun>,
) -> Vec<String> {
    match std::fs::read_to_string(receipt_path) {
        Ok(receipt) => repair_receipt_summary_lines(&receipt, reported_run),
        Err(error) => vec![format!(
            "could not read {} to summarize the result: {error}",
            crate::output::path::human_path(receipt_path)
        )],
    }
}

/// Upper bound on cage violations the after-phase narration lists; the attempt
/// manifest retains all of them.
const CAGE_RECOVERY_MAX_VIOLATIONS: usize = 10;

/// Names the files the edit cage left out of the attempt because their only
/// change was a git-invisible line-ending flip (#13833), so a file the user
/// knows was rewritten is not silently missing from the verdict. Bounded like
/// the violation list; the attempt manifest keeps every path.
fn line_ending_only_note(after: &crate::app::repair_attempt::RepairAttemptAfter) -> Option<String> {
    let paths = &after.line_ending_only_paths;
    if paths.is_empty() {
        return None;
    }
    let listed = paths
        .iter()
        .take(CAGE_RECOVERY_MAX_VIOLATIONS)
        // A repository file name is untrusted text: escape control characters
        // (a newline included) so a crafted name cannot forge another
        // narration line.
        .map(|path| {
            let shown: String = path
                .chars()
                .flat_map(|ch| {
                    if ch.is_control() {
                        ch.escape_default().collect::<Vec<_>>()
                    } else {
                        vec![ch]
                    }
                })
                .collect();
            format!("`{shown}`")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let more = if paths.len() > CAGE_RECOVERY_MAX_VIOLATIONS {
        format!(
            " (and {} more; see the attempt manifest)",
            paths.len() - CAGE_RECOVERY_MAX_VIOLATIONS
        )
    } else {
        String::new()
    };
    Some(format!(
        "not counted as edits: {listed}{more}; only the line endings changed, and Git normalizes these files (`core.autocrlf` or a `text` attribute), so `git status` does not show the change either."
    ))
}

/// The receipt's `test_changed` for an after phase: the attempt's selected
/// test file, named only when the edit cage measured it changing and found
/// nothing else wrong. The value is the cage's own normalized path; no test
/// name is inferred.
fn authored_test_changed(
    policy: &crate::edit_cage::EditCagePolicy,
    verdict: &crate::edit_cage::EditCageVerdict,
) -> Option<String> {
    if verdict.status == crate::edit_cage::EditCageVerdictStatus::Compliant {
        let target = policy.selected_target.path();
        if verdict.changed_paths.iter().any(|path| path == target) {
            return Some(target.to_string());
        }
    }
    None
}

/// Recovery narration for an after phase whose attempt did not finish
/// compliant and current. Such an attempt is terminal: re-running it, or the
/// receipt command `agent status` projects from the workflow artifacts,
/// refuses. With real violations the lines name each refused path (bounded)
/// and the undo route that recovers: a new attempt prepared while the gap
/// still exists. With an empty violations list nothing was refused (#7204),
/// so the lines name the incomparability cause the artifacts record — a
/// baseline born ambiguous when one was — and the fresh-attempt route from a
/// clean state.
///
/// #8991: when the refusal is the inline-region cage reporting that the
/// selected file does not parse after the attempt's edit, the first line is
/// the plain "`<file>` does not parse after this attempt's edit — fix the
/// syntax error and start the attempt again." statement; the refused-path
/// listing and the bounded-recovery detail below it are unchanged.
fn repair_after_cage_recovery_lines(
    root: &Path,
    store: Option<&Path>,
    seam_id: &str,
    before_head: &str,
    after: &crate::app::repair_attempt::RepairAttemptAfter,
    gap_base: Option<&str>,
) -> Vec<String> {
    use crate::agent::loop_commands::bound_root;
    use crate::edit_cage::EditCageVerdictStatus;

    if after.current && after.verdict.status == EditCageVerdictStatus::Compliant {
        return Vec::new();
    }
    let attempt_id = after.attempt_id.as_str();
    let mut lines = Vec::new();
    // #8991: when the inline-region observation reports the selected file
    // unparseable, lead with the plain statement. The observation parses the
    // whole file, so the failure may sit in the newly written test or in
    // production code beside it; the line names the file, not the test. The
    // bounded-recovery detail below is unchanged.
    if let Some(violation) = after
        .verdict
        .violations
        .iter()
        .find(|violation| crate::edit_cage::refusal_is_unparseable_selected_file(violation))
    {
        lines.push(format!(
            "`{}` does not parse after this attempt's edit — fix the syntax error and start the attempt again.",
            violation.path
        ));
    }
    if !after.current {
        lines.push(format!(
            "attempt `{attempt_id}` is stale: repository HEAD moved from {} to {} after the repair started.",
            short_head(before_head),
            short_head(&after.repository_head)
        ));
    }
    let violations = &after.verdict.violations;
    if !violations.is_empty() {
        lines.push(format!(
            "ripr rejected the attempt: {} file(s) outside the test files you may change were edited:",
            violations.len()
        ));
        for violation in violations.iter().take(CAGE_RECOVERY_MAX_VIOLATIONS) {
            lines.push(format!(
                "  {} ({:?}): {}",
                violation.path, violation.kind, violation.reason
            ));
        }
        if violations.len() > CAGE_RECOVERY_MAX_VIOLATIONS {
            lines.push(format!(
                "  ... and {} more; see the `after` block of the attempt manifest.",
                violations.len() - CAGE_RECOVERY_MAX_VIOLATIONS
            ));
        }
        lines.extend(untracked_output_hints(
            root,
            store,
            after,
            gap_base.is_some(),
        ));
    }
    let store_flag = crate::app::repair_attempt::quoted_store_flag(store);
    let restart = crate::app::gap_bound_repair::repair_start_command(
        &bound_root(&root.to_string_lossy()),
        &store_flag,
        seam_id,
        gap_base,
    );
    lines.push(format!(
        "attempt `{attempt_id}` is terminal and cannot produce a receipt; re-running it or `ripr agent receipt` will refuse."
    ));
    // A committed edit cannot be stashed: when HEAD moved, the recovery
    // first uncommits it so the rest of the route applies unchanged.
    let uncommit = if after.repository_head == before_head {
        ""
    } else {
        "if you committed the test edit or a refused change, uncommit it first (for example `git reset --soft HEAD~1` when it is the last commit; the changes stay in the worktree), "
    };
    // #7204: an empty violations list means nothing was refused. The refusal
    // is then the attempt's comparability, not a verdict on the edit: an
    // ambiguous baseline is the recorded cause when the artifacts carry one,
    // and any other incomparable delta still must not narrate refused
    // changes that do not exist. Both recover through a fresh attempt from a
    // clean state.
    if violations.is_empty() {
        let ambiguous_baseline = crate::app::repair_attempt::load_edit_cage_baseline_from(
            root,
            store,
            &after.attempt_id,
        )
        .map(|baseline| baseline.is_ambiguous())
        .unwrap_or(false);
        if ambiguous_baseline {
            lines.push("the attempt's before-phase baseline was recorded ambiguous (its `attempt-baseline.json` artifact has `\"ambiguous\": true`), so ripr cannot prove the exact file state the attempt started from and stopped before judging the edit; the attempt cannot be scored.".to_string());
        } else {
            lines.push("ripr could not compare the files before and after the attempt, so it cannot score the attempt; no file change was rejected.".to_string());
        }
        // An incomparable delta skips policy evaluation, so an empty
        // violations list is not a compliance finding: name every change the
        // cage never judged, so an outside-surface edit is not silently
        // carried into the next baseline. Untracked files survive a plain
        // `git stash`, so the route names them explicitly.
        if !after.verdict.changed_paths.is_empty() {
            let listed = after
                .verdict
                .changed_paths
                .iter()
                .take(CAGE_RECOVERY_MAX_VIOLATIONS)
                .map(|path| format!("`{path}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let more = if after.verdict.changed_paths.len() > CAGE_RECOVERY_MAX_VIOLATIONS {
                format!(
                    " (and {} more; see the attempt manifest)",
                    after.verdict.changed_paths.len() - CAGE_RECOVERY_MAX_VIOLATIONS
                )
            } else {
                String::new()
            };
            lines.push(format!(
                "the cage stopped before judging the attempt's {} changed path(s): {listed}{more}. Inspect every change outside the attempt's allowed test surface and remove or set it aside before restarting; note `git stash` leaves untracked files in place (use `git stash -u` or delete them).",
                after.verdict.changed_paths.len()
            ));
        }
        lines.push(format!(
            "to recover: {uncommit}start a fresh attempt from a clean state: set your test edit aside (for example `git stash -u`, which also takes untracked files), run `{restart}` from the clean state, restore your test edit (`git stash pop`), then run the new --attempt command it prints."
        ));
        return lines;
    }
    lines.push(format!(
        "to recover: {uncommit}{UNDO_REFUSED_CHANGES}, check for a git-invisible line-ending flip (`core.autocrlf` can rewrite CRLF sequences on checkout or `git stash pop` while `git status` stays clean; a pure flip on a path Git normalizes (`core.autocrlf` or a `text` attribute) is not counted as an edit, but one beside a real change hides it from `git stash`), set your test edit aside (for example `git stash`), run `{restart}` while the gap still exists, restore the test edit (`git stash pop`), then run the new --attempt command it prints."
    ));
    lines
}

/// Names refused untracked paths with recovery guidance for the declared
/// build directory and possible shell redirects elsewhere in the checkout.
/// The cage cannot attribute a path to a particular writer, so this narration
/// leaves its verdict unchanged. An unreadable baseline yields no hint.
fn untracked_output_hints(
    root: &Path,
    store: Option<&Path>,
    after: &crate::app::repair_attempt::RepairAttemptAfter,
    gap_bound: bool,
) -> Vec<String> {
    use crate::edit_cage::EditCageViolationKind;

    let Ok(baseline) =
        crate::app::repair_attempt::load_edit_cage_baseline_from(root, store, &after.attempt_id)
    else {
        return Vec::new();
    };
    let build_output = baseline.policy().ignored_build_output.as_ref();
    let (build_paths, other_paths): (Vec<_>, Vec<_>) = after
        .verdict
        .violations
        .iter()
        .filter(|violation| violation.kind == EditCageViolationKind::OutsideAllowedSurface)
        .filter(|violation| baseline.index_entry(&violation.path).is_none())
        .take(CAGE_RECOVERY_MAX_VIOLATIONS)
        .partition(|violation| build_output.is_some_and(|rule| rule.matches(&violation.path)));
    let mut hints = Vec::new();
    if let Some(rule) = build_output.filter(|_| !build_paths.is_empty()) {
        let paths = build_paths
            .iter()
            .map(|violation| format!("`{}`", violation.path))
            .collect::<Vec<_>>();
        hints.push(format!(
            "Refused untracked paths under Cargo's declared build directory `{}/`: {}. Check the effective Git ignore rules: generated build output must be ignored before starting a new repair (for example `/{}/` in .gitignore). Tracked files and untracked files that are not ignored still count as edits; these paths are not blamed on redirected ripr output.",
            rule.path(), paths.join(", "), rule.path()
        ));
    }
    let untracked = other_paths
        .iter()
        .map(|violation| format!("`{}`", violation.path))
        .collect::<Vec<_>>();
    if untracked.is_empty() {
        return hints;
    }
    let packet = if gap_bound {
        crate::app::gap_bound_repair::GAP_BOUND_PACKET_ARTIFACT
    } else {
        crate::agent::loop_commands::WORKFLOW_AGENT_PACKET_ARTIFACT
    };
    hints.push(format!(
        "{} {} not tracked by Git when the repair started. If {} a file you redirected ripr output into (for example `> packet.json` or `2> before.err`), it counts as an edit and fails the repair: delete it, and write `agent repair` output outside the checkout or under target/ripr/ (the first step already writes the packet to {packet}).",
        untracked.join(", "),
        if untracked.len() == 1 { "was" } else { "were" },
        if untracked.len() == 1 {
            "it is"
        } else {
            "one is"
        }
    ));
    hints
}

/// Recovery narration for an after phase refused because the analysis input
/// identity moved between the phases. The attempt is not finished, so it is
/// still awaiting the edit: the lines name the changed inputs and the rerun.
/// Narrated cause and recovery for a manifest commit lost to a concurrent
/// after phase. Both outcomes (lock contention now, or a commit that
/// landed mid-run) recover identically: wait for the other phase, retry
/// this command. The cause line names which one this error reports.
fn repair_after_commit_busy_lines(
    root: &Path,
    store: Option<&Path>,
    attempt: &crate::app::repair_attempt::ResolvedRepairAttempt,
    error: &str,
) -> Vec<String> {
    use crate::agent::loop_commands::{bound_root, shell_arg};

    let root_arg = shell_arg(&bound_root(&root.to_string_lossy()));
    let attempt_arg = shell_arg(attempt.attempt_id.as_str());
    let store_flag = crate::app::repair_attempt::quoted_store_flag(store);
    let cause = if error.contains(crate::app::repair_attempt::REPAIR_ATTEMPT_CONTENTION_TAIL) {
        format!(
            "attempt `{}` is being finished by another process; this after phase did not commit.",
            attempt.attempt_id.as_str()
        )
    } else {
        format!(
            "attempt `{}` changed while this after phase ran; this after phase did not commit.",
            attempt.attempt_id.as_str()
        )
    };
    vec![
        cause,
        format!(
            "to recover: wait for the other after phase to complete, then rerun `ripr agent repair --root {root_arg}{store_flag} --attempt {attempt_arg} --phase after`."
        ),
    ]
}

/// Preserve the attempt's root/store in focused-result recovery and use the
/// existing terminal restart guidance when this refusal spends the budget.
fn focused_result_recovery_lines(
    root: &Path,
    store: Option<&Path>,
    attempt: &crate::app::repair_attempt::ResolvedRepairAttempt,
    policy: &crate::edit_cage::EditCagePolicy,
    charged_prior_refusals: Option<u32>,
) -> Vec<String> {
    // `None`: this refusal charges no retry (#16164), so it never reads as
    // the one that spends the budget.
    if let Some(prior_refusals) = charged_prior_refusals
        && prior_refusals.saturating_add(1)
            >= crate::app::repair_attempt::REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET
    {
        return repair_after_no_movement_lines(root, store, attempt, policy, prior_refusals);
    }
    use crate::agent::loop_commands::{bound_root, shell_arg};
    let root_arg = shell_arg(&bound_root(&root.to_string_lossy()));
    let store_flag = crate::app::repair_attempt::quoted_store_flag(store);
    let attempt_arg = shell_arg(attempt.attempt_id.as_str());
    vec![format!(
        "to recover: rerun `ripr agent repair --root {root_arg}{store_flag} --attempt {attempt_arg} --phase after --test-result FILE`."
    )]
}

/// The typed code for a no-movement after refusal. The refusal that spends
/// the retry budget is terminal, matching the next call, which refuses without
/// running (`RetryBudgetExhausted`); earlier ones are retryable.
fn no_movement_refusal_code(prior_refusals: u32) -> crate::app::task_first::RepairRefusalCode {
    if prior_refusals.saturating_add(1)
        >= crate::app::repair_attempt::REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET
    {
        crate::app::task_first::RepairRefusalCode::RetryBudgetExhausted
    } else {
        crate::app::task_first::RepairRefusalCode::AwaitingEdit
    }
}

/// Recovery for the verify authority's no-movement refusal. The policy was
/// already validated from this attempt's retained packet; the compatibility
/// packet can belong to a later attempt and is never recovery authority.
fn repair_after_no_movement_lines(
    root: &Path,
    store: Option<&Path>,
    attempt: &crate::app::repair_attempt::ResolvedRepairAttempt,
    policy: &crate::edit_cage::EditCagePolicy,
    prior_refusals: u32,
) -> Vec<String> {
    use crate::agent::loop_commands::{bound_root, shell_arg};

    let root_arg = shell_arg(&bound_root(&root.to_string_lossy()));
    let attempt_arg = shell_arg(attempt.attempt_id.as_str());
    let store_flag = crate::app::repair_attempt::quoted_store_flag(store);
    let this_refusal = prior_refusals.saturating_add(1);
    let budget = crate::app::repair_attempt::REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET;
    let target = terminal_safe(policy.selected_target.path().to_string());
    let edit = if policy.inline_test_module_target {
        format!(
            "add new test functions inside the existing `#[cfg(test)]` module of `{target}`; leave production code, the module declaration, and existing tests unchanged"
        )
    } else {
        format!("make the focused test edit in `{target}`; leave production code unchanged")
    };
    if this_refusal >= budget {
        // The refusal that spends the budget must not advise another retry:
        // the next after phase stops without running.
        let restart = crate::app::gap_bound_repair::repair_start_command(
            &bound_root(&root.to_string_lossy()),
            &store_flag,
            &attempt.seam_id,
            attempt.gap_base.as_deref(),
        );
        return vec![
            format!(
                "attempt `{}` recorded after-phase refusal {this_refusal} and spent the {budget}-refusal retry budget for this attempt; its next after phase refuses without running.",
                attempt.attempt_id.as_str()
            ),
            format!(
                "to recover: set the failed edits aside, then start a new attempt with `{restart}` while the gap still exists."
            ),
            format!(
                "inspect the recorded refusals with `ripr agent status --root {root_arg}{store_flag} --attempt {attempt_arg}`."
            ),
        ];
    }
    let mut lines = vec![format!(
        "attempt `{}` remains `awaiting_edit` and still awaits the focused test edit.",
        attempt.attempt_id.as_str()
    )];
    if this_refusal > 1 {
        lines.push(format!(
            "this is after-phase refusal {this_refusal} of the {budget}-refusal retry budget for this attempt: earlier edits did not move the gap, so the discriminator may be wrong. Re-read the recorded refusals in the attempt manifest and the selected seam before editing again; at refusal {budget} the after phase stops and requires a new attempt."
        ));
    }
    lines.extend([
        format!("to recover: {edit}, then rerun the after phase."),
        format!(
            "inspect the selected attempt with `ripr agent status --root {root_arg}{store_flag} --attempt {attempt_arg}`."
        ),
    ]);
    lines
}

/// Stop narration once an attempt spent its after-phase retry budget: the
/// after phase refuses without running, and the recovery is a new attempt.
fn repair_after_retry_budget_lines(
    root: &Path,
    store: Option<&Path>,
    attempt: &crate::app::repair_attempt::ResolvedRepairAttempt,
    refusals: u32,
) -> Vec<String> {
    use crate::agent::loop_commands::{bound_root, shell_arg};

    let root_arg = shell_arg(&bound_root(&root.to_string_lossy()));
    let attempt_arg = shell_arg(attempt.attempt_id.as_str());
    let store_flag = crate::app::repair_attempt::quoted_store_flag(store);
    let restart = crate::app::gap_bound_repair::repair_start_command(
        &bound_root(&root.to_string_lossy()),
        &store_flag,
        &attempt.seam_id,
        attempt.gap_base.as_deref(),
    );
    vec![
        format!(
            "attempt `{}` recorded {refusals} after-phase refusals and spent its {}-refusal retry budget; the after phase did not run again.",
            attempt.attempt_id.as_str(),
            crate::app::repair_attempt::REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET
        ),
        format!(
            "inspect what was rejected and why with `ripr agent status --root {root_arg}{store_flag} --attempt {attempt_arg}` (the attempt manifest keeps the bounded refusal history)."
        ),
        format!(
            "to recover: set the failed edits aside, then start a new attempt with `{restart}` while the gap still exists."
        ),
    ]
}

fn repair_after_input_drift_lines(
    root: &Path,
    store: Option<&Path>,
    attempt: &crate::app::repair_attempt::ResolvedRepairAttempt,
) -> Vec<String> {
    use crate::agent::loop_commands::{bound_root, shell_arg};

    let root_arg = shell_arg(&bound_root(&root.to_string_lossy()));
    let attempt_arg = shell_arg(attempt.attempt_id.as_str());
    let store_flag = crate::app::repair_attempt::quoted_store_flag(store);
    let restart = crate::app::gap_bound_repair::repair_start_command(
        &bound_root(&root.to_string_lossy()),
        &store_flag,
        &attempt.seam_id,
        attempt.gap_base.as_deref(),
    );
    let mut lines = Vec::new();
    match crate::app::repair_attempt::analysis_input_changes_from(root, store, &attempt.attempt_id)
    {
        Ok(paths) if !paths.is_empty() => {
            lines.push(format!(
                "analysis inputs changed after the repair started: {}. The before and after snapshots must analyze the same Cargo manifests, Git-tracked Cargo.lock files, and ripr.toml (an untracked Cargo.lock that the build writes does not count).",
                paths.join(", ")
            ));
            lines.push(format!(
                "attempt `{}` was not finished and is still waiting for your test.",
                attempt.attempt_id.as_str()
            ));
            // A committed input change cannot be restored in the worktree
            // alone: the edit cage also reads the committed range.
            let uncommit = match crate::app::repair_attempt::attempt_head_lineage(
                root,
                &attempt.repository_head,
            ) {
                Ok(crate::app::repair_attempt::AttemptHeadLineage::Prepared) => String::new(),
                _ => format!(
                    "if a commit made after the before phase changed them, first run `git reset --soft {}` (the changes stay in the worktree); then ",
                    attempt.repository_head
                ),
            };
            // Name the untrack route only when a lockfile is among the
            // changed inputs; a manifest-only change has no lockfile to
            // untrack, and the advice would send the reader after the wrong
            // file.
            let untrack = paths
                .iter()
                .find(|path| Path::new(path.as_str()).file_name() == Some("Cargo.lock".as_ref()))
                .map(|path| {
                    format!(", or `git rm --cached {path}` for a lockfile that became tracked")
                })
                .unwrap_or_default();
            lines.push(format!(
                "to recover: {uncommit}restore those files to their before-phase state (for example `git checkout {} -- <path>`{untrack}), then rerun `ripr agent repair --root {root_arg}{store_flag} --attempt {attempt_arg} --phase after`. To keep the change, set your test edit aside, run `{restart}`, restore the edit, then run the new --attempt command it prints.",
                attempt.repository_head
            ));
        }
        Ok(_) => {
            lines.push(
                "no Cargo manifest, Git-tracked Cargo.lock, or ripr.toml changed after the before phase, so the analyzer build or its configuration differs (for example ripr was reinstalled between the phases)."
                    .to_string(),
            );
            lines.push(format!(
                "to recover: set your test edit aside, run `{restart}` with the ripr you will use for the after phase, restore the edit, then run the new --attempt command it prints."
            ));
        }
        Err(error) => lines.push(format!(
            "could not determine which analysis inputs changed: {error}"
        )),
    }
    lines
}

/// Recovery narration for an after phase whose finish passed the edit cage
/// but whose receipt was refused because tracked repository content differs
/// from the attempt's before-phase head outside the allowed test surface
/// (#5262). The attempt is terminal: the dominant cause is a production
/// change that was already uncommitted when the attempt started, which the
/// before phase now refuses up front; a production edit made during the loop
/// refuses identically. Names the refusal and the one route that recovers —
/// repair the premise, then start a new attempt — mirroring the sibling
/// refusal families' `to recover:` narration.
fn repair_after_trusted_surface_recovery_lines(
    root: &Path,
    store: Option<&Path>,
    attempt: &crate::app::repair_attempt::ResolvedRepairAttempt,
    error: &str,
) -> Vec<String> {
    use crate::agent::loop_commands::bound_root;

    let attempt_id = attempt.attempt_id.as_str();
    let store_flag = crate::app::repair_attempt::quoted_store_flag(store);
    let restart = crate::app::gap_bound_repair::repair_start_command(
        &bound_root(&root.to_string_lossy()),
        &store_flag,
        &attempt.seam_id,
        attempt.gap_base.as_deref(),
    );
    vec![
        format!("attempt `{attempt_id}` changed only the files the repair allows, but ripr could not accept its result: {error}."),
        "a tracked file outside the test files differs from where the attempt started: most often a source change that was uncommitted when the attempt started, or a source edit made during the repair, and ripr cannot count either as part of this attempt.".to_string(),
        format!(
            "to recover: first inspect what moved (`git diff -- <path>`). If the named file was already modified before the attempt started, commit that change (`git commit -- <path>`); if it changed during the loop, set it aside without losing it (`git stash`). Only `git checkout {} -- <path>` restores the before-phase content, and it discards uncommitted work irrecoverably, so run it only when the change is disposable. Then start a new attempt: set your test edit aside (`git stash`), run `{restart}` while the gap still exists, restore the test edit (`git stash pop`), and run the new --attempt command it prints.",
            attempt.repository_head
        ),
    ]
}

/// Why a gap-bound attempt gets no receipt when ripr did not accept its
/// changes. A violation and an incomparable measurement are different facts, so
/// the wording branches instead of claiming an edit that was never observed.
fn gap_bound_rejected_attempt_message(
    attempt_id: &str,
    status: crate::edit_cage::EditCageVerdictStatus,
    gap_id: &str,
) -> String {
    let why = match status {
        crate::edit_cage::EditCageVerdictStatus::Violated => {
            "it edited files outside the test files"
        }
        crate::edit_cage::EditCageVerdictStatus::Incomparable => {
            "ripr could not compare the files before and after it"
        }
        crate::edit_cage::EditCageVerdictStatus::Compliant => "ripr did not accept its changes",
    };
    format!(
        "repair attempt `{attempt_id}` was rejected because {why}; gap `{gap_id}` is not reported closed for a rejected attempt"
    )
}

/// Admit the Git-ignored build directory for a before phase, recording the
/// typed not-started refusal on `refusal`. Called at the early admission and
/// again immediately before the first shared workflow write (#13452), so both
/// share one mapping.
/// A dirty premise (tracked changes outside the allowed edit surface, usually
/// production source) is a typed not-started start hold (#15265):
/// `ripr repair` exits `3` with `start_refused_dirty_premise` (and the
/// `cli_refusal` document under `--json`) instead of an operational exit `2`
/// with empty stdout. The prose is unchanged.
fn dirty_premise_hold(refusal: &mut AfterPhaseRefusalContext, message: String) -> String {
    refusal.start_refused = true;
    refusal.code = Some(crate::app::task_first::RepairRefusalCode::StartRefusedDirtyPremise);
    message
}

fn admit_build_output_before_write(
    root: &Path,
    policy: &crate::edit_cage::EditCagePolicy,
    rerun: &str,
    refusal: &mut AfterPhaseRefusalContext,
) -> Result<(), String> {
    crate::edit_cage::check_build_output_precondition(root, policy).map_err(|error| {
        let (code, message) =
            crate::app::task_first::build_output_precondition_refusal(rerun, error);
        if let Some(code) = code {
            refusal.start_refused = true;
            refusal.code = Some(code);
        }
        message
    })
}

/// The gap-bound before phase (#9103, RIPR-SPEC-0311): resolve the canonical
/// TypeScript gap among the findings of the same diff-scoped check
/// `ripr check --base <base>` runs, admit it only through the shared
/// agent-packet validator, then prepare the same edit-cage inputs the
/// seam-bound phase prepares. The before snapshot is the
/// `check-findings-json` artifact (the gap's findings are diff-scoped, so the
/// base is part of the attempt). A refused admission check writes nothing. The
/// two workflow artifacts are written here, before the attempt is persisted;
/// the caller removes them when a later step refuses, so a refused start
/// leaves neither them nor an attempt manifest.
fn run_gap_bound_before_phase(
    root: &Path,
    gap_id: &str,
    base: &str,
    store_ref: Option<&Path>,
    quiet: bool,
    refusal: &mut AfterPhaseRefusalContext,
    identity: &crate::app::repair_attempt::BeforeRepairAttemptIdentity,
) -> Result<(), String> {
    use crate::agent::loop_commands::{bound_root, shell_arg};
    use crate::app::gap_bound_repair::{
        GAP_BOUND_BEFORE_SNAPSHOT_FILE, GapStartLookup, gap_bound_start_command, lookup_gap_start,
    };

    ensure_command_root(root, "agent repair --phase before")?;
    if !quiet {
        eprintln!(
            "{}",
            terminal_safe(format!(
                "ripr: agent repair --phase before for gap `{gap_id}` (base `{base}`) at {}",
                root.display()
            ))
        );
    }
    let root_display = bound_root(&root.to_string_lossy());
    let store_flag = crate::app::repair_attempt::quoted_store_flag(store_ref);
    let restart = gap_bound_start_command(&root_display, &store_flag, gap_id, base);
    // #11458: policy-free dirty-premise preflight, mirroring the seam arm:
    // refuse an obviously production dirty file before the gap snapshot;
    // any doubt falls through to the exact policy check below.
    if let Ok(preflight_head) = crate::agent::artifact::current_git_head(root)
        && let Ok(preflight_attempt) =
            crate::app::repair_attempt::RepairAttemptId::parse(identity.attempt_id())
        && let Ok(preflight_violations) =
            crate::app::repair_attempt::conservative_dirty_premise_violations(
                root,
                &preflight_head,
                store_ref,
                Some(&preflight_attempt),
            )
        && !preflight_violations.is_empty()
    {
        return Err(dirty_premise_hold(
            refusal,
            crate::app::repair_attempt::dirty_premise_refusal(
                root,
                &restart,
                &preflight_violations,
            ),
        ));
    }
    // The snapshot is produced against the commit the base resolves to, and
    // the after phase uses the same commit: the two artifacts record the same
    // base revision, and a relative spelling cannot drift between them.
    let base_commit = crate::agent::artifact::resolve_commit_rev(root, base).map_err(|error| {
        refusal.start_refused = true;
        format!("agent repair --gap-id `{gap_id}`: {error}. No repair attempt was started.")
    })?;
    let snapshot = super::check::gap_check_findings_snapshot(root, &base_commit)?;
    let python = crate::app::gap_bound_repair::is_python_gap_bound_subject(gap_id);
    let lookup = if python {
        crate::app::gap_bound_repair::lookup_python_gap_start(
            &snapshot.output.findings,
            &snapshot.rendered,
            &root_display,
            gap_id,
        )
    } else {
        lookup_gap_start(&snapshot.output.findings, gap_id)
    };
    let language = if python { "Python" } else { "TypeScript" };
    let record = match lookup {
        GapStartLookup::Ready(record) => *record,
        GapStartLookup::NoSuchGap => {
            refusal.start_refused = true;
            return Err(format!(
                "agent repair --gap-id `{gap_id}` names no current {language} gap in the diff against `{base}` in the selected root; the id is stale or belongs to another diff. Re-run `ripr check --root {} --base {}` and use the gap it prints. No repair attempt was started.",
                shell_arg(&root_display),
                shell_arg(base)
            ));
        }
        GapStartLookup::NotReady { reason } => {
            refusal.start_refused = true;
            return Err(format!(
                "agent repair --gap-id `{gap_id}`: the repair packet is not ready: {reason}. The gap, test node and verify command `ripr check` prints remain the manual route; no repair attempt was started."
            ));
        }
    };
    // An unknown or not-ready gap keeps its own, more specific refusal; a
    // ready gap is still refused while the run that produced it is incomplete.
    let analysis_complete = snapshot
        .output
        .analysis_outcome
        .as_ref()
        .map(|outcome| outcome.kind.is_complete());
    if !crate::agent::artifact::check_findings_outcome_is_complete(analysis_complete, None) {
        refusal.start_refused = true;
        let limitation = crate::app::task_first::incomplete_limitation_summary(&snapshot.output);
        return Err(format!(
            "agent repair --gap-id `{gap_id}`: analysis is incomplete ({limitation}). Resolve the limitation and rerun `ripr check --root {} --base {}`; no repair attempt was started.",
            shell_arg(&root_display),
            shell_arg(base)
        ));
    }
    let before_snapshot_display = format!("target/ripr/workflow/{GAP_BOUND_BEFORE_SNAPSHOT_FILE}");
    let packet = output::agent_seam_packets::render_gap_bound_repair_packet(
        &before_snapshot_display,
        &record,
    )
    .map_err(|error| {
        refusal.start_refused = true;
        format!(
            "agent repair --gap-id `{gap_id}`: the repair packet is not ready: {error}. No repair attempt was started."
        )
    })?;
    let mut policy = crate::app::repair_attempt::edit_cage_policy_from_packet_in(root, &packet, gap_id)
        .map_err(|error| {
            refusal.start_refused = true;
            format!(
                "gap `{gap_id}` has no test file ripr can route a repair to, so no repair attempt was started. Cause: {error}"
            )
        })?;
    crate::app::repair_attempt::include_resolved_explicit_store_operational_write(
        &mut policy,
        root,
        store_ref,
        Some(&crate::app::repair_attempt::RepairAttemptId::parse(
            identity.attempt_id(),
        )?),
        crate::app::repair_attempt::RepairAttemptStoreAccess::Open,
    )?;
    let build_output_rerun = format!("`{restart}`");
    admit_build_output_before_write(root, &policy, &build_output_rerun, refusal)?;
    let premise_head = crate::agent::artifact::current_git_head(root)?;
    let premise_violations = crate::app::repair_attempt::trusted_head_surface_violations(
        root,
        &policy,
        &[],
        &premise_head,
    )?;
    if !premise_violations.is_empty() {
        return Err(dirty_premise_hold(
            refusal,
            crate::app::repair_attempt::dirty_premise_refusal(root, &restart, &premise_violations),
        ));
    }

    // #13452: admit the ignore rules again immediately before the first shared
    // write (see the seam route).
    admit_build_output_before_write(root, &policy, &build_output_rerun, refusal)?;
    let workflow = root.join("target/ripr/workflow");
    std::fs::create_dir_all(&workflow)
        .map_err(|error| format!("create {} failed: {error}", workflow.display()))?;
    let before = workflow.join(GAP_BOUND_BEFORE_SNAPSHOT_FILE);
    write_text_file(&before, &snapshot.rendered)?;
    let packet_path = root.join(crate::app::gap_bound_repair::GAP_BOUND_PACKET_ARTIFACT);
    write_text_file(&packet_path, &packet)?;
    for path in [&before, &packet_path].into_iter().filter(|_| !quiet) {
        eprintln!(
            "{}",
            terminal_safe(format!("ripr: wrote {}", output::path::human_path(path)))
        );
    }
    Ok(())
}

/// What the before phase prints on stdout once its attempt is published: with
/// `--json`, the packet envelope augmented with the additive `repair_attempt`
/// continuation (#4329) so a driver that captures only stdout can complete
/// the loop; without it, a short summary. A packet the summary cannot read
/// falls back to a line naming the packet file, so nothing is hidden. The
/// trailer names the after-edit command — or, for an attempt born with an
/// ambiguous baseline (#7204), the ambiguity warning and the clean-state
/// restart route replace that directive.
pub(in crate::cli) fn before_phase_stdout(
    packet: &str,
    packet_path: &str,
    json: bool,
    continuation: &output::agent_seam_packets::BeforePhaseAttemptContinuation,
) -> Result<String, String> {
    if json {
        return output::agent_seam_packets::render_before_phase_attempt_stdout(
            packet,
            continuation,
        );
    }
    let mut document = before_phase_summary(
        packet,
        packet_path,
        !continuation.baseline_ambiguous,
        continuation.declared_cargo_test_target,
    )
    .unwrap_or_else(|| {
        format!("Repair packet (JSON): {packet_path}; add --json to print it here\n")
    });
    if continuation.typescript_test_cache_guidance {
        document.push_str(output::agent_seam_packets::TYPESCRIPT_TEST_CACHE_GUIDANCE);
        document.push('\n');
    }
    if continuation.baseline_ambiguous {
        document.push_str(&before_phase_ambiguous_stdout_lines(
            &crate::agent::human_after_phase_follow_up(&continuation.next_command),
        ));
    } else {
        let follow_up = crate::agent::human_after_phase_follow_up(&continuation.next_command);
        // #14320: name the exact native command for the suggested test, so
        // the developer does not have to work out the cargo target filter.
        if let Some(command) = &continuation.focused_test_command {
            document.push_str(&format!("Run the new test: {command}\n"));
        }
        // #16164: a proposal attempt names its required focused result
        // before the command that needs it.
        if let Some(requirement) = &continuation.focused_result_requirement {
            document.push_str(&format!("{requirement}\n"));
        }
        document.push_str(&format!("Next, after the test edit: {follow_up}\n"));
        if let Some(form) = crate::output::markdown::powershell_text_variant(&follow_up) {
            document.push_str(&format!("(PowerShell) {form}\n"));
        }
    }
    Ok(document)
}

/// Whether the human before-phase stdout already carries the whole start
/// result: the target, the one edit surface with its terminality, and the one
/// next command (#13803). Only then may stderr drop its copies of them, so an
/// agent reading both streams sees each fact once. `--json`, an ambiguous
/// baseline, or a packet the summary cannot read keeps the stderr lines.
pub(in crate::cli) fn before_phase_stdout_owns_start_result(
    packet: &str,
    json: bool,
    continuation: &output::agent_seam_packets::BeforePhaseAttemptContinuation,
) -> bool {
    // `edit_directive: true` matches the stdout producer, which passes
    // `!continuation.baseline_ambiguous`: this predicate already requires an
    // unambiguous baseline, so both calls render the same summary.
    !json
        && !continuation.baseline_ambiguous
        && before_phase_summary(packet, "", true, continuation.declared_cargo_test_target).is_some()
        && summary_target_is_the_cage_target(packet)
}

/// The stdout summary names `recommended_test.file`; the cage binds
/// `allowed_edit_surface[0]` when the packet carries one. Stderr may drop its
/// directive only when both name the same file, so the sole remaining
/// instruction never points at a file the cage refuses (#13803 review).
fn summary_target_is_the_cage_target(packet: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(packet) else {
        return false;
    };
    let Some(item) = value
        .get("packets")
        .and_then(serde_json::Value::as_array)
        .and_then(|packets| packets.first())
    else {
        return false;
    };
    let summary_target = item
        .pointer("/recommended_test/file")
        .and_then(serde_json::Value::as_str)
        .map(str::trim);
    match item.get("allowed_edit_surface") {
        None => summary_target.is_some(),
        Some(surface) => {
            let cage_target = surface
                .as_array()
                .and_then(|paths| paths.first())
                .and_then(serde_json::Value::as_str)
                .map(str::trim);
            summary_target.is_some() && summary_target == cage_target
        }
    }
}

/// The stdout trailer for an attempt born with an ambiguous baseline
/// (#7204): a driver that captures only stdout must not read the after
/// command as the unqualified next action, so the warning and the
/// clean-state restart route replace it and the continuation stays possible
/// only as an explicitly acknowledged fallback.
fn before_phase_ambiguous_stdout_lines(next_command: &str) -> String {
    format!(
        "warning: this attempt's captured edit-cage baseline records `ambiguous: true`; its after phase can refuse the attempt as Incomparable with an empty violations list even when the edit stays inside the allowed test surface.\nto invest the edit in a scorable attempt instead, resolve the workspace condition that made the baseline ambiguous and run the same --phase before command again from the clean state. if you continue with this attempt anyway, after the test edit run: {next_command}\n"
    )
}

/// Closure narration for a gap-bound after phase, from the verify document's
/// `bound_gap`. Empty when the document carries none (the verifier would have
/// refused before this point).
fn gap_closure_summary_lines(verify: &serde_json::Value) -> Vec<String> {
    let Some(gap) = verify.get("bound_gap") else {
        return Vec::new();
    };
    let text = |key: &str| {
        gap.get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
    };
    let line = gap
        .get("line")
        .and_then(serde_json::Value::as_u64)
        .map(|line| format!(":{line}"))
        .unwrap_or_default();
    vec![format!(
        "gap {} closed: {} -> {} at {}{line}.",
        text("gap_id"),
        text("before_classification"),
        text("after_classification"),
        text("file"),
    )]
}

/// Render a completed focused recovery from the attempt-local evidence, not
/// from the shared compatibility projections that a later attempt can replace.
fn recovered_focused_after_output(
    root: &Path,
    store: Option<&Path>,
    manifest: &crate::app::repair_attempt::RepairAttemptManifest,
    json: bool,
) -> Result<(String, Vec<String>, PathBuf), String> {
    use crate::app::repair_attempt::{
        AttemptTerminalReceipt, TERMINAL_FOCUSED_RUN_ROLE, TERMINAL_VERIFY_ROLE,
        find_terminal_artifact_by_role, load_attempt_terminal_receipt,
        read_terminal_artifact_bytes,
    };
    let pending = manifest
        .after
        .as_ref()
        .and_then(|after| after.focused_result.as_ref())
        .ok_or(
            "the finished attempt has no focused claim; run `ripr agent status` to inspect it",
        )?;
    let focused = find_terminal_artifact_by_role(manifest, TERMINAL_FOCUSED_RUN_ROLE)
        .ok_or("finished attempt has no retained focused result; run `ripr agent status` and start a new attempt")?;
    if read_terminal_artifact_bytes(root, manifest, focused)? != pending.record.as_bytes() {
        return Err("retained focused result does not match the finished attempt; run `ripr agent status` and start a new attempt".to_string());
    }
    let receipt_path = match load_attempt_terminal_receipt(root, manifest) {
        AttemptTerminalReceipt::Issued { path, .. } => root.join(path),
        _ => {
            return Err(
                "the retained receipt is unavailable; inspect the attempt before retrying"
                    .to_string(),
            );
        }
    };
    let verify = find_terminal_artifact_by_role(manifest, TERMINAL_VERIFY_ROLE)
        .ok_or("finished attempt has no retained verify document; run `ripr agent status` and start a new attempt")?;
    let verify_doc: serde_json::Value = serde_json::from_slice(&read_terminal_artifact_bytes(root, manifest, verify)?)
        .map_err(|error| format!("decode retained verify document failed: {error}; run `ripr agent status` and start a new attempt"))?;
    let status = app::agent_status::build_agent_status_report_from(root, root, store);
    let status_doc: serde_json::Value = serde_json::from_str(&app::agent_status::render_agent_status_json(&status)?)
        .map_err(|error| format!("decode agent status failed: {error}; rerun the command and report a repeat as a ripr bug"))?;
    let mut summary = gap_closure_summary_lines(&verify_doc);
    // #14079: a recovered finish reports the same retained caller run the
    // original finish printed, never `none recorded`.
    let reported_run = crate::app::repair_attempt::retained_run::retained_focused_run(manifest);
    summary.extend(repair_after_summary_lines(
        &receipt_path,
        reported_run.as_ref(),
    ));
    let document = if json {
        let envelope = serde_json::json!({"schema_version": REPAIR_AFTER_RESULT_SCHEMA_VERSION,
            "kind": "repair_after_result", "verify": verify_doc, "agent_status": status_doc});
        format!(
            "{}\n",
            serde_json::to_string_pretty(&envelope).map_err(|error| error.to_string())?
        )
    } else {
        after_phase_human_stdout(&summary, &receipt_path, &root.join(&verify.path))
    };
    Ok((document, summary, receipt_path))
}

/// Stdout of an after phase without `--json`: the movement line the receipt
/// owns, what was written, and the next step. With `--json` these lines are
/// stderr narration instead; stdout is what a caller that reads only stdout
/// keeps.
fn after_phase_human_stdout(
    summary_lines: &[String],
    receipt_path: &Path,
    verify_path: &Path,
) -> String {
    let mut out = String::new();
    for line in summary_lines {
        let mut chars = line.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
            out.push('\n');
        }
    }
    // Root-resolved, like the verify phase: a caller outside --root must
    // still find the files these lines name.
    out.push_str(&format!(
        "  receipt: {}\n  verify result (JSON): {}; add --json to print the result document here\n",
        crate::output::path::human_path(receipt_path),
        crate::output::path::human_path(verify_path)
    ));
    out
}

fn before_phase_summary(
    packet: &str,
    packet_path: &str,
    edit_directive: bool,
    declared_cargo_test_target: bool,
) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(packet).ok()?;
    let item = value.get("packets")?.as_array()?.first()?;
    let text = |pointer: &str| {
        item.pointer(pointer)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    let seam_id = text("/seam_id")?;
    let test_file = text("/recommended_test/file")?;
    let mut lines = Vec::new();
    let location = match (
        text("/file"),
        item.get("line").and_then(serde_json::Value::as_u64),
    ) {
        (Some(file), Some(line)) => format!(" at {file}:{line}"),
        (Some(file), None) => format!(" at {file}"),
        _ => String::new(),
    };
    let owner = text("/owner")
        .map(|owner| format!(" in {owner}"))
        .unwrap_or_default();
    lines.push(format!(
        "Repair prepared for seam {seam_id}{location}{owner}."
    ));
    if let Some(expression) = text("/changed_expression") {
        lines.push(format!("  changed behavior: {expression}"));
    }
    if let Some(missing) = text("/missing_discriminators/0/value") {
        lines.push(format!("  missing discriminator: {missing}"));
    }
    let inline_module_target =
        !declared_cargo_test_target && !crate::analysis::is_test_surface_path(test_file);
    // #7204: an unscorable attempt's summary may not hand out an unqualified
    // edit instruction; it names the target and defers to the baseline
    // warning instead.
    if edit_directive {
        match text("/recommended_test/name") {
            // #5210: a production file is routed only as its inline test module,
            // where the cage admits nothing but newly inserted test functions.
            Some(name) if inline_module_target => lines.push(format!(
                "  add one new test function (suggested `{name}`) inside the existing `#[cfg(test)]` module of {test_file}; leave production code, the module declaration, and existing tests unchanged"
            )),
            None if inline_module_target => lines.push(format!(
                "  add one new test function inside the existing `#[cfg(test)]` module of {test_file}; leave production code, the module declaration, and existing tests unchanged"
            )),
            Some(name) => lines.push(format!(
                "  edit one test file: {test_file} (suggested test `{name}`); leave production code unchanged"
            )),
            None => lines.push(format!(
                "  edit one test file: {test_file}; leave production code unchanged"
            )),
        }
    } else {
        lines.push(format!(
            "  the focused test edit would target {test_file}; see the ambiguous-baseline warning below before editing"
        ));
    }
    // #4330: state the terminality, not just the preference. The cage kills
    // the attempt when any other file changes, so the narration that names
    // the one test file must also name what violating it costs.
    lines.push(format!(
        "  {}",
        crate::output::agent_seam_packets::EDIT_CAGE_TERMINALITY_WARNING
    ));
    if let Some(assertion) = text("/suggested_assertions/0") {
        lines.push(format!("  assertion shape: {assertion}"));
        if let Some(note) =
            crate::output::placeholder_assertion::fill_in_note_line("    ", assertion)
        {
            lines.push(note);
        }
        // A drafted concrete assertion is not a verified one: the packet's
        // typed basis carries the draft, and the honesty note travels with
        // it verbatim.
        if text("/assertion_shape/basis")
            == Some(crate::repair_guidance::AssertionBasis::DraftedStaticFold.as_str())
        {
            lines.push(format!(
                "    ({})",
                crate::output::placeholder_assertion::DRAFTED_ASSERTION_NOTE
            ));
        }
    }
    lines.push(format!(
        "  full repair packet (JSON): {packet_path}; add --json to print it here"
    ));
    Some(lines.join("\n") + "\n")
}

fn short_head(head: &str) -> &str {
    head.get(..12).unwrap_or(head)
}

/// One-line human result for the repair after phase, read from the receipt
/// that owns it. The JSON streams on stdout carry the full evidence; this
/// names the movement so a person does not have to parse them. A receipt
/// missing these fields yields no summary rather than a guessed one.
fn repair_receipt_summary_lines(
    receipt: &str,
    reported_run: Option<&crate::output::agent_receipt::ReportedTestRun>,
) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(receipt) else {
        return Vec::new();
    };
    let text = |pointer: &str| value.pointer(pointer).and_then(serde_json::Value::as_str);
    let mut lines = Vec::new();
    if let (Some(seam_id), Some(before), Some(after), Some(movement)) = (
        text("/seam/seam_id"),
        text("/provenance/before_class"),
        text("/provenance/after_class"),
        text("/provenance/movement"),
    ) {
        let summary = text("/summary/next_action/summary")
            .map(|summary| format!(" {summary}"))
            .unwrap_or_default();
        // Lead with the plain words `ripr check` uses for the same gap
        // (`weak -> exposed`), then the grip schema values the JSON carries.
        let plain = |value: &str| {
            crate::analysis::seams::SeamGripClass::from_schema_value(value)
                .map(|class| class.plain_label())
        };
        let words = match (plain(before), plain(after)) {
            (Some(before_word), Some(after_word)) => {
                format!("{before_word} -> {after_word} ({before} -> {after}, {movement})")
            }
            _ => format!("{before} -> {after} ({movement})"),
        };
        lines.push(format!("result for gap `{seam_id}`: {words}.{summary}"));
    }
    // Static movement is not a test result: a failing focused test still
    // reads `improved`. Say so before the next step, not only inside it.
    // #14079: a focused result the caller reported and this finish recorded
    // is named with its counts (a reported failure included), never as "none
    // recorded". Either way ripr ran nothing.
    if let Some(run) = reported_run {
        lines.push(format!(
            "test run: reported by the caller, not run by ripr: {}. {}",
            crate::app::agent_status::test_run::reported_test_run_counts(run),
            crate::app::agent_status::test_run::reported_test_run_next_step(run)
        ));
    } else if text("/verification/status")
        == Some(crate::output::agent_receipt::VERIFICATION_NOT_RUN)
    {
        lines.push(
            "test run: none recorded. This receipt compares static evidence only; a failing test can still show `improved`."
                .to_string(),
        );
    }
    // The receipt producer owns which next step fits its status: only an
    // `advisory` receipt recommends including it in review, and any other
    // status states that it is not review evidence and how to recover. A
    // receipt without a status is not vouched for, so nothing is forwarded.
    if text("/status").is_some()
        && let Some(action) = text("/summary/next_action/recommended_action")
    {
        let action = crate::app::agent_status::test_run::next_step_after_reported_run(
            reported_run,
            text("/status"),
            text("/provenance/movement"),
            action,
        );
        lines.push(format!("next: {action}"));
    }
    lines
}

/// `agent start --out` is documented as relative to `--root`, so it is refused
/// when it escapes the root (parent traversal, or an absolute path outside it),
/// using the same containment test as the `--store` resolver (#15258).
fn ensure_agent_start_out_contained(root: &Path, out_dir: &Path) -> Result<(), String> {
    use std::path::Component;
    let has_parent = out_dir
        .components()
        .any(|component| matches!(component, Component::ParentDir));
    // `C:foo` and `\foo` carry a prefix or root but are not `is_absolute()` on
    // Windows, so `root.join` would re-anchor them outside `--root`: only a
    // fully absolute path inside the root may be rooted.
    let rooted = out_dir.has_root()
        || out_dir
            .components()
            .any(|component| matches!(component, Component::Prefix(_)));
    // Resolve the deepest existing ancestor and require it to stay under the
    // canonical root. This sees a symlink inside the root that points outside
    // it, and compares an absolute `--out` in canonical form so a Windows
    // verbatim root still matches a plain drive path inside it.
    // With `..` refused, the missing tail below that ancestor cannot climb out.
    let rooted_relative = rooted && !out_dir.is_absolute();
    let outside = !has_parent
        && !rooted_relative
        && match root.canonicalize() {
            Ok(canonical) => {
                let mut probe = resolve_agent_start_out_dir(root, out_dir);
                loop {
                    match probe.canonicalize() {
                        Ok(real) => break !real.starts_with(&canonical),
                        // A dangling symlink does not canonicalize; its
                        // target is unknown, so treat it as outside.
                        Err(_) if probe.symlink_metadata().is_ok() => break true,
                        Err(_) => {}
                    }
                    if !probe.pop() {
                        break true;
                    }
                }
            }
            Err(_) => {
                out_dir.is_absolute()
                    && crate::app::repair_attempt::path_escapes_root(root, out_dir)
            }
        };
    if has_parent || rooted_relative || outside {
        return Err(format!(
            "agent start --out {} is outside --root {}; pass --out naming a directory inside --root, for example `--out target/ripr/workflow`",
            out_dir.display(),
            root.display()
        ));
    }
    Ok(())
}

fn resolve_agent_start_out_dir(root: &Path, out_dir: &Path) -> PathBuf {
    if out_dir.is_absolute() {
        out_dir.to_path_buf()
    } else {
        root.join(out_dir)
    }
}

#[cfg(all(test, unix))]
#[path = "agent_root_tests.rs"]
mod root_tests;

#[cfg(test)]
#[path = "agent_refusal_tests.rs"]
mod refusal_tests;

#[cfg(test)]
mod tests {
    use super::gap_bound_rejected_attempt_message as rejected;
    use crate::edit_cage::EditCageVerdictStatus as Status;

    /// #14271 review: the `ripr repair` facade has no `--store`, so the
    /// ask-again pointer is offered only for a default-store attempt; a
    /// custom-store line keeps the withheld wording.
    #[test]
    fn refused_edit_ask_again_pointer_is_withheld_for_a_custom_store() {
        let root = std::path::Path::new("repo");
        let line = |store: &str| {
            format!(
                "to recover: {}, set your test edit aside (for example `git stash`), run `ripr agent repair --root repo --seam s{store} --phase before` while the gap still exists, restore the test edit (`git stash pop`), then run the new --attempt command it prints.",
                super::UNDO_REFUSED_CHANGES
            )
        };
        let default_store = super::start_recipe_undecided(root, &line(""));
        assert!(
            default_store.contains("`ripr repair --root"),
            "{default_store}"
        );
        let custom = line(" --store /tmp/attempts");
        let custom_store = super::start_recipe_undecided(root, &custom);
        assert!(
            !custom_store.contains("`ripr repair --root"),
            "{custom_store}"
        );
        assert_eq!(
            custom_store,
            crate::app::agent_status::without_start_recipe(&custom)
        );
    }

    /// The not-found hint for a gap-shaped id mentions `ripr check` only to
    /// say what a gap id is; the instructed step is `ripr repair <gap-id>`.
    #[test]
    fn gap_shaped_seam_id_remedy_is_repair_not_the_explanatory_check() {
        let hint = super::unknown_seam_id_hint(std::path::Path::new("."), "gap:x");
        let remedy = crate::domain::RefusalRemedy::from_prose(&hint);
        assert!(
            remedy
                .command
                .as_deref()
                .is_some_and(|c| c.starts_with("ripr repair <gap-id> --root")),
            "{remedy:?} from {hint}"
        );
        assert!(
            !remedy.alternatives.iter().any(|c| c == "ripr check"),
            "explanatory mention leaked: {remedy:?}"
        );
    }

    /// A violated verdict may claim an out-of-surface edit; an incomparable
    /// one never observed an edit and must not claim it.
    #[test]
    fn gap_bound_rejection_wording_branches_on_the_verdict() {
        let violated = rejected("a1", Status::Violated, "g1");
        assert!(
            violated.contains("edited files outside the test files"),
            "{violated}"
        );
        let incomparable = rejected("a1", Status::Incomparable, "g1");
        assert!(incomparable.contains("could not compare"), "{incomparable}");
        assert!(!incomparable.contains("edited files"), "{incomparable}");
        for text in [&violated, &incomparable] {
            assert!(
                !text.contains("violated") && !text.contains("incomparable"),
                "{text}"
            );
            assert!(text.contains("gap `g1` is not reported closed"), "{text}");
        }
    }

    use super::super::tests::{
        args, outcome_after_json, outcome_before_json, unique_command_test_dir,
        unique_repo_relative_test_dir,
    };
    use super::*;

    /// #13340: a failed evidence warm leaves every seam an opaque stand-in, so
    /// the agent start, packet, before-phase and snapshot loads refuse with the
    /// shared `producer_failure` error and write nothing; the unarmed control
    /// (separate root, so a cached healthy walk cannot answer) loads a complete
    /// inventory and still starts.
    #[test]
    fn failed_evidence_warm_refuses_agent_seam_inventory() -> Result<(), String> {
        use crate::analysis::test_grip_evidence::WarmPanicGuard;
        let source =
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n";
        let make_root = |name: &str| -> Result<PathBuf, String> {
            let root = unique_command_test_dir(name);
            std::fs::create_dir_all(root.join("src")).map_err(|err| format!("mkdir: {err}"))?;
            std::fs::write(root.join("src/foo.rs"), source)
                .map_err(|err| format!("write: {err}"))?;
            Ok(root)
        };
        let config = RiprConfig::default();

        let control = make_root("agent-failed-warm-control")?;
        let healthy = complete_agent_seam_inventory(&control, &config, "agent packet")?;
        assert!(
            !healthy.classified.is_empty(),
            "fixture must classify seams"
        );
        assert!(healthy.evidence_limitations.is_empty());
        let _ = std::fs::remove_dir_all(&control);

        for point in [1u8, 2u8] {
            let root = make_root(&format!("agent-failed-warm-{point}"))?;
            let refused = {
                let _armed = WarmPanicGuard::arm(point);
                complete_agent_seam_inventory(&root, &config, "agent packet")
            };
            let Err(message) = refused else {
                return Err(format!("point {point}: a failed walk must refuse"));
            };
            assert!(message.starts_with("agent packet refused"), "{message}");
            assert!(message.contains("producer_failure"), "{message}");
            assert!(message.contains("pass-wide"), "{message}");

            let out_dir = root.join("out");
            let started = {
                let _armed = WarmPanicGuard::arm(point);
                write_agent_start(AgentStartOptions {
                    root: root.clone(),
                    root_explicit: true,
                    seam_id: "any".to_string(),
                    out_dir: out_dir.clone(),
                    json: false,
                })
            };
            let Err(error) = started else {
                return Err(format!("point {point}: agent start must refuse"));
            };
            assert!(error.to_string().contains("producer_failure"), "{error}");
            assert!(!out_dir.exists(), "a refused start must write nothing");

            let snapshot_path = root.join("snapshot.json");
            let snapshot = {
                let _armed = WarmPanicGuard::arm(point);
                write_agent_repo_exposure_snapshot(&root, &snapshot_path)
            };
            let Err(snapshot_error) = snapshot else {
                return Err(format!("point {point}: the snapshot must refuse"));
            };
            assert!(
                snapshot_error.contains("producer_failure"),
                "{snapshot_error}"
            );
            assert!(!snapshot_path.exists());
            let _ = std::fs::remove_dir_all(&root);
        }
        Ok(())
    }

    /// #10712 review: a static-limitation seam that policy permits is not a
    /// policy omission, so `agent start` must not send the caller to policy
    /// inspection; a configured-off gap still is one.
    #[test]
    fn start_refusal_distinguishes_static_limitations_from_policy_omission() {
        use crate::analysis::seams::SeamGripClass;
        let config = RiprConfig::default();
        let policy = AgentBriefPolicy::from_config(&config);
        let root = Path::new(".");

        let limit = known_seam_start_refusal(root, "abc", SeamGripClass::Opaque, policy, None);
        assert_eq!(
            limit.check_failure_kind(),
            Some(crate::core_error::CheckFailureKind::SeamNotActionable)
        );
        let message = String::from(limit);
        assert!(message.contains("static limitation"), "{message}");
        assert!(message.contains("ripr agent packet"), "{message}");
        assert!(!message.contains("agent policy"), "{message}");
        assert!(!message.contains("configured off"), "{message}");

        let mut off = RiprConfig::default();
        off.severity.seams.weakly_gripped = crate::config::ConfigSeverity::Off;
        let omitted = known_seam_start_refusal(
            root,
            "abc",
            SeamGripClass::WeaklyGripped,
            AgentBriefPolicy::from_config(&off),
            None,
        );
        assert_eq!(
            omitted.check_failure_kind(),
            Some(crate::core_error::CheckFailureKind::SeamPolicyOmitted)
        );
        let message = String::from(omitted);
        assert!(
            message.contains("configured off for weakly_gripped seams"),
            "{message}"
        );
    }
    use crate::app::agent_brief::AgentBriefLine;
    use crate::cli::agent::AgentBriefWorkingSet;

    /// #8222: an ended-attempt refusal already carries its own
    /// `ripr agent status` next step; the retained-evidence wrapper must not
    /// append a second one, while a bare read failure still gets guidance.
    #[test]
    fn repair_attempt_input_error_does_not_duplicate_state_refusal_guidance() {
        let root = std::path::Path::new("repo");
        let id = "repair-attempt-000000000000000000000001";
        let refusal = "repair attempt x already finished. Next: `ripr agent status --root repo` reads the outcome".to_string();
        assert_eq!(
            repair_attempt_input_error(root, None, Some(id), refusal.clone()),
            refusal
        );
        let facade_refusal =
            "repair attempt x already finished. Inspect: `ripr status --attempt x --root repo`"
                .to_string();
        assert_eq!(
            repair_attempt_input_error(root, None, Some(id), facade_refusal.clone()),
            facade_refusal
        );
        assert!(
            crate::app::repair_attempt::RepairAttemptId::parse(id.to_string()).is_ok(),
            "fixture id must parse so the wrapping branch is exercised"
        );
        let read_failure = "canonicalize artifact a failed: missing".to_string();
        let wrapped = repair_attempt_input_error(root, None, Some(id), read_failure);
        assert_eq!(wrapped.matches("ripr agent status").count(), 1, "{wrapped}");
    }
    use crate::cli::commands_agent_support::{
        agent_brief_lines_from_diff, agent_brief_owners_for_lines, normalize_agent_brief_path,
    };

    /// Issue #3967: a relative `agent receipt --out` anchors at the resolved
    /// `--root` instead of the paste-site working directory, so the
    /// product-rendered command writes under the selected root from any
    /// CWD. An absolute `--out` passes through untouched.
    #[test]
    fn agent_receipt_out_path_anchors_relative_out_at_root() -> Result<(), String> {
        let cwd = std::env::current_dir()
            .map_err(|err| format!("read test working directory failed: {err}"))?;
        let absolute_root = cwd.join("receipt-anchor-root");
        let anchored = resolve_agent_receipt_out_path(
            &absolute_root,
            Path::new("target/ripr/reports/agent-receipt.json"),
        )?;
        let expected = absolute_root.join("target/ripr/reports/agent-receipt.json");
        if anchored != expected {
            return Err(format!(
                "relative --out must anchor at --root: {}",
                anchored.display()
            ));
        }
        let absolute_out = cwd.join("elsewhere").join("receipt.json");
        let passthrough = resolve_agent_receipt_out_path(&absolute_root, &absolute_out)?;
        if passthrough != absolute_out {
            return Err(format!(
                "absolute --out must pass through: {}",
                passthrough.display()
            ));
        }
        let relative_root = Path::new("some-checkout");
        let anchored_relative =
            resolve_agent_receipt_out_path(relative_root, Path::new("out.json"))?;
        let expected_relative = cwd.join(relative_root).join("out.json");
        if anchored_relative != expected_relative {
            return Err(format!(
                "relative --out under a relative --root must resolve through the process working directory: {}",
                anchored_relative.display()
            ));
        }
        Ok(())
    }

    #[test]
    fn agent_rejects_unknown_subcommands() {
        assert_eq!(
            agent(&args(&["unknown"])),
            Err(CommandError::Failure(
                "unknown agent subcommand \"unknown\". Accepted: start, brief, packet, card, stub, verify, verify-execute, receipt, status, review-summary, repair."
                    .to_string()
            ))
        );
    }

    #[test]
    fn agent_verify_execute_refusal_maps_to_decision_exit_code() -> Result<(), String> {
        let dir = unique_command_test_dir("agent-verify-execute-refusal");
        std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
        // A missing packet is a typed refusal (`verification_rejected_policy`),
        // printed as the stdout JSON document: the command ran successfully
        // and declined, so it maps to the decision exit code 3.
        let result = agent(&args(&[
            "verify-execute",
            "--root",
            &dir.display().to_string(),
            "--packet",
            &dir.join("missing-packet.json").display().to_string(),
            "--result-json",
            &dir.join("result.json").display().to_string(),
            "--json",
        ]));
        let Err(error) = result else {
            return Err("expected a typed refusal, got Ok".to_string());
        };
        assert!(
            matches!(
                &error,
                CommandError::Decision(message)
                    if message.contains("verification_rejected_policy")
            ),
            "typed refusal must carry the Decision variant: {error:?}"
        );
        assert_eq!(error.exit_code(), 3);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn agent_repair_failure_before_attempt_selection_stays_a_failure() {
        // A missing root refuses before the after phase selects its attempt,
        // so it is an ordinary Failure (exit code 2), not a Decision: only
        // errors after attempt selection are recorded refusals.
        assert!(matches!(
            agent(&args(&[
                "repair",
                "--root",
                "target/ripr/missing-agent-repair-root",
                "--seam-id",
                "seam-a",
                "--phase",
                "after",
            ])),
            Err(CommandError::Failure(message)) if message.contains("is not a directory")
        ));
    }

    #[test]
    fn repair_after_commit_busy_lines_name_cause_and_retry() -> Result<(), String> {
        use crate::app::repair_attempt::{
            REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL, REPAIR_ATTEMPT_CONTENTION_TAIL, RepairAttemptId,
            ResolvedRepairAttempt,
        };

        let attempt = ResolvedRepairAttempt {
            attempt_id: RepairAttemptId::parse(
                "repair-attempt-0123456789abcdef01234567".to_string(),
            )?,
            seam_id: "seam:sample".to_string(),
            repository_head: "abc".to_string(),
            manifest_path: PathBuf::from("attempt.json"),
            before_snapshot_path: PathBuf::from("before.json"),
            packet_path: PathBuf::from("packet.json"),
            gap_base: None,
            gap_base_commit: None,
        };
        let root = Path::new("some-checkout");
        let id = attempt.attempt_id.as_str();
        for (tail, cause_fragment) in [
            (
                REPAIR_ATTEMPT_CONTENTION_TAIL,
                "is being finished by another process",
            ),
            (
                REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL,
                "changed while this after phase ran",
            ),
        ] {
            let error = format!("repair attempt {id} {tail}");
            let lines = repair_after_commit_busy_lines(root, None, &attempt, &error);
            if lines.len() != 2 {
                return Err(format!("expected cause plus recovery lines, got {lines:?}"));
            }
            if !lines[0].contains(cause_fragment) || !lines[0].contains(id) {
                return Err(format!(
                    "cause line must name the outcome and attempt: {lines:?}"
                ));
            }
            if !lines[1].contains("--phase after") || !lines[1].contains(id) {
                return Err(format!(
                    "recovery line must rerun this after phase: {lines:?}"
                ));
            }
        }
        Ok(())
    }

    /// The late trusted-surface refusal narrates like its sibling refusal
    /// families (#5262): a cause line carrying the raw refusal, and a
    /// `to recover:` line with the commit-first premise repair and the full
    /// restart route. The narration is what `after_refusal_reason` folds into
    /// the attempt record `agent status` reports.
    #[test]
    fn repair_after_trusted_surface_lines_name_cause_and_commit_first_recovery()
    -> Result<(), String> {
        use crate::app::repair_attempt::{RepairAttemptId, ResolvedRepairAttempt};

        let attempt = ResolvedRepairAttempt {
            attempt_id: RepairAttemptId::parse(
                "repair-attempt-0123456789abcdef01234567".to_string(),
            )?,
            seam_id: "seam:sample".to_string(),
            repository_head: "abc123".to_string(),
            manifest_path: PathBuf::from("attempt.json"),
            before_snapshot_path: PathBuf::from("before.json"),
            packet_path: PathBuf::from("packet.json"),
            gap_base: None,
            gap_base_commit: None,
        };
        let root = Path::new("some-checkout");
        let error = format!(
            "repair receipt observed repository path {}: src/lib.rs",
            crate::app::repair_attempt::TRUSTED_SURFACE_REFUSAL_TAIL
        );
        let lines = repair_after_trusted_surface_recovery_lines(root, None, &attempt, &error);
        if lines.len() != 3 {
            return Err(format!(
                "expected cause, boundary, and recovery lines, got {lines:?}"
            ));
        }
        let joined = lines.join("\n");
        for fragment in [
            "src/lib.rs",
            "outside trusted edit surface",
            "to recover:",
            "git commit -- <path>",
            "--phase before",
            "abc123",
        ] {
            if !joined.contains(fragment) {
                return Err(format!("narration must name `{fragment}`:\n{joined}"));
            }
        }
        if !lines[2].starts_with("to recover:") {
            return Err(format!(
                "recovery must be the explicit to-recover line: {lines:?}"
            ));
        }
        Ok(())
    }

    /// Prepares and finishes one real attempt so the refusal-recording
    /// dispatch is exercised against durable manifests, not mocks.
    fn prepare_and_finish_sample_attempt(
        root: &Path,
        label: &str,
    ) -> Result<crate::app::repair_attempt::RepairAttemptManifest, String> {
        use crate::app::repair_attempt::{
            BeforeArtifactSource, BeginRepairAttemptOptions, begin_repair_attempt_with,
            edit_cage_policy_from_packet, finish_repair_attempt, write_edit_cage_baseline,
        };
        use crate::edit_cage::HeadMovement;

        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow)
            .map_err(|error| format!("create {} failed: {error}", workflow.display()))?;
        let before = workflow.join(format!("before-{label}.json"));
        let packet = workflow.join(format!("packet-{label}.json"));
        let baseline = workflow.join(format!("baseline-{label}.json"));
        std::fs::write(&before, b"{}")
            .map_err(|error| format!("write {} failed: {error}", before.display()))?;
        let packet_text = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["tests/target.rs"],
            "forbidden_files": []
        })
        .to_string();
        std::fs::write(&packet, packet_text.as_bytes())
            .map_err(|error| format!("write {} failed: {error}", packet.display()))?;
        let policy = edit_cage_policy_from_packet(&packet_text, "seam:sample")?;
        write_edit_cage_baseline(root, &baseline, &policy)?;
        let prepared = begin_repair_attempt_with(BeginRepairAttemptOptions {
            root,
            root_argument: root,
            seam_id: "seam:sample",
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
            store: None,
        })?;
        let test_path = root.join("tests/target.rs");
        std::fs::create_dir_all(
            test_path
                .parent()
                .ok_or_else(|| "test path has no parent".to_string())?,
        )
        .map_err(|error| format!("create tests dir failed: {error}"))?;
        std::fs::write(&test_path, "#[test]\nfn focused() {}\n")
            .map_err(|error| format!("write {} failed: {error}", test_path.display()))?;
        let retained_packet = root.join(
            crate::app::repair_attempt::find_manifest_artifact_by_role(
                &prepared.manifest,
                "agent_packet",
            )
            .ok_or("prepared attempt has no retained agent_packet")?
            .path
            .clone(),
        );
        finish_repair_attempt(
            root,
            &prepared.manifest.repair_attempt_id,
            &retained_packet,
            HeadMovement::AdmitDescendantCommits,
        )?;
        Ok(prepared.manifest)
    }

    /// Initializes the minimal real repository the attempt authority needs:
    /// an exact Git top-level with one committed file.
    fn init_sample_repo(root: &Path) -> Result<(), String> {
        use crate::testing::fixture_git::fixture_git_ok as run_git;
        run_git(root, &["init"]).map_err(|error| format!("fixture git init: {error}"))?;
        run_git(root, &["config", "user.email", "ripr-test@example.invalid"])
            .map_err(|error| format!("fixture git email: {error}"))?;
        run_git(root, &["config", "user.name", "RIPR Test"])
            .map_err(|error| format!("fixture git name: {error}"))?;
        std::fs::write(root.join("README.md"), "# test\n")
            .map_err(|error| format!("write README failed: {error}"))?;
        run_git(root, &["add", "."]).map_err(|error| format!("fixture git add: {error}"))?;
        run_git(root, &["commit", "--no-gpg-sign", "-m", "initial"])
            .map_err(|error| format!("fixture git commit: {error}"))?;
        Ok(())
    }

    /// The #7204 after-phase narration: an attempt whose baseline was born
    /// ambiguous finishes Incomparable with an empty violations list, even
    /// when the edit carries an outside-surface file the incomparable delta
    /// never judged. The narration must name the recorded ambiguity and that
    /// unjudged path, route to a fresh attempt from a clean state, and must
    /// not narrate refused changes that do not exist or claim compliance the
    /// cage never evaluated. The control keeps the undo narration for a
    /// genuinely violated attempt, where refused changes are real.
    #[test]
    fn incomparable_empty_violation_narration_names_the_ambiguous_baseline() -> Result<(), String> {
        use crate::app::repair_attempt::{
            BeforeArtifactSource, BeginRepairAttemptOptions, begin_repair_attempt_with,
            edit_cage_policy_from_packet, finish_repair_attempt, write_edit_cage_baseline,
        };
        use crate::edit_cage::{EditCageVerdictStatus, HeadMovement};

        let begin_attempt =
            |root: &Path,
             label: &str|
             -> Result<crate::app::repair_attempt::BeginRepairAttemptResult, String> {
                let workflow = root.join("target/ripr/workflow");
                std::fs::create_dir_all(&workflow)
                    .map_err(|error| format!("create {} failed: {error}", workflow.display()))?;
                let before = workflow.join(format!("before-{label}.json"));
                let packet = workflow.join(format!("packet-{label}.json"));
                let baseline = workflow.join(format!("baseline-{label}.json"));
                std::fs::write(&before, b"{}")
                    .map_err(|error| format!("write {} failed: {error}", before.display()))?;
                let packet_text = serde_json::json!({
                    "seam_id": "seam:sample",
                    "allowed_edit_surface": ["tests/target.rs"],
                    "forbidden_files": []
                })
                .to_string();
                std::fs::write(&packet, packet_text.as_bytes())
                    .map_err(|error| format!("write {} failed: {error}", packet.display()))?;
                let policy = edit_cage_policy_from_packet(&packet_text, "seam:sample")?;
                write_edit_cage_baseline(root, &baseline, &policy)?;
                begin_repair_attempt_with(BeginRepairAttemptOptions {
                    root,
                    root_argument: root,
                    seam_id: "seam:sample",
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
                    store: None,
                })
            };
        let make_allowed_edit = |root: &Path| -> Result<(), String> {
            let test_path = root.join("tests/target.rs");
            std::fs::create_dir_all(
                test_path
                    .parent()
                    .ok_or_else(|| "test path has no parent".to_string())?,
            )
            .map_err(|error| format!("create tests dir failed: {error}"))?;
            std::fs::write(&test_path, "#[test]\nfn focused() {}\n")
                .map_err(|error| format!("write {} failed: {error}", test_path.display()))
        };
        let finish_after_edit =
            |root: &Path,
             prepared: &crate::app::repair_attempt::BeginRepairAttemptResult|
             -> Result<crate::app::repair_attempt::RepairAttemptAfter, String> {
                let retained_packet = root.join(
                    crate::app::repair_attempt::find_manifest_artifact_by_role(
                        &prepared.manifest,
                        "agent_packet",
                    )
                    .ok_or("attempt has no retained agent_packet")?
                    .path
                    .clone(),
                );
                finish_repair_attempt(
                    root,
                    &prepared.manifest.repair_attempt_id,
                    &retained_packet,
                    HeadMovement::AdmitDescendantCommits,
                )
            };

        // The discriminating case: an ambiguous baseline makes the attempt
        // Incomparable with nothing refused, and the edit carries an
        // outside-surface file the incomparable delta never judged.
        let ambiguous_root = unique_command_test_dir("incomparable-ambiguous-narration");
        std::fs::create_dir_all(&ambiguous_root)
            .map_err(|error| format!("create {} failed: {error}", ambiguous_root.display()))?;
        let ambiguous_result = (|| -> Result<(), String> {
            init_sample_repo(&ambiguous_root)?;
            crate::testing::fixture_git::stage_case_collision_index_entries(&ambiguous_root)?;
            let prepared = begin_attempt(&ambiguous_root, "ambiguous")?;
            make_allowed_edit(&ambiguous_root)?;
            std::fs::create_dir_all(ambiguous_root.join("src"))
                .map_err(|error| format!("create src dir failed: {error}"))?;
            std::fs::write(ambiguous_root.join("src/extra.rs"), "fn extra() {}\n")
                .map_err(|error| format!("write outside edit failed: {error}"))?;
            let after = finish_after_edit(&ambiguous_root, &prepared)?;
            if after.verdict.status != EditCageVerdictStatus::Incomparable {
                return Err(format!(
                    "an ambiguous-baseline attempt must finish Incomparable, got {:?}",
                    after.verdict.status
                ));
            }
            if !after.verdict.violations.is_empty() {
                return Err(format!(
                    "the #7204 refusal carries no violations, got {:?}",
                    after.verdict.violations
                ));
            }
            let lines = repair_after_cage_recovery_lines(
                &ambiguous_root,
                None,
                "seam:sample",
                &prepared.manifest.repository_head,
                &after,
                None,
            );
            let joined = lines.join("\n");
            if joined.contains("undo the refused changes") {
                return Err(format!(
                    "an Incomparable refusal with empty violations must not narrate refused changes that do not exist:\n{joined}"
                ));
            }
            if joined.contains("broke no cage rule") {
                return Err(format!(
                    "an incomparable delta skipped policy evaluation, so the narration must not claim compliance:\n{joined}"
                ));
            }
            if !joined.contains("`src/extra.rs`") {
                return Err(format!(
                    "the narration must name the changed path the cage never judged:\n{joined}"
                ));
            }
            if !joined.contains("git stash -u") {
                return Err(format!(
                    "the narration must warn that a plain git stash leaves untracked files behind:\n{joined}"
                ));
            }
            if !joined.contains("ambiguous") {
                return Err(format!(
                    "the narration must name the recorded baseline ambiguity:\n{joined}"
                ));
            }
            if !joined.contains("--phase before") {
                return Err(format!(
                    "the narration must keep the fresh-attempt before-phase route:\n{joined}"
                ));
            }
            Ok(())
        })();
        std::fs::remove_dir_all(&ambiguous_root)
            .map_err(|error| format!("remove {} failed: {error}", ambiguous_root.display()))?;
        ambiguous_result?;

        // The control: a violated attempt has real refused changes and keeps
        // the undo narration.
        let violated_root = unique_command_test_dir("violated-keeps-undo-narration");
        std::fs::create_dir_all(&violated_root)
            .map_err(|error| format!("create {} failed: {error}", violated_root.display()))?;
        let violated_result = (|| -> Result<(), String> {
            init_sample_repo(&violated_root)?;
            let prepared = begin_attempt(&violated_root, "violated")?;
            // An edit outside the allowed test surface: real refused changes.
            std::fs::write(violated_root.join("outside.rs"), "fn stray() {}\n")
                .map_err(|error| format!("write outside edit failed: {error}"))?;
            let after = finish_after_edit(&violated_root, &prepared)?;
            if after.verdict.violations.is_empty() {
                return Err("the control edit must produce real violations".to_string());
            }
            let lines = repair_after_cage_recovery_lines(
                &violated_root,
                None,
                "seam:sample",
                &prepared.manifest.repository_head,
                &after,
                None,
            );
            let joined = lines.join("\n");
            if !joined.contains("undo the refused changes") {
                return Err(format!(
                    "a violated attempt with real violations keeps the undo narration:\n{joined}"
                ));
            }
            Ok(())
        })();
        std::fs::remove_dir_all(&violated_root)
            .map_err(|error| format!("remove {} failed: {error}", violated_root.display()))?;
        violated_result
    }

    /// The recording dispatch routes by attempt state as well as refusal
    /// family (#5262 review, #7378): the trusted-surface refusal — which only
    /// ever fires after the durable finish — records beside the committed
    /// after verdict through the terminal authority. Every other family keeps
    /// the resumable authority while the attempt is resumable; once a
    /// terminal failure (the edit cage, an incomparable finish) has
    /// committed the verdict, the resumable authority's guard refusal routes
    /// the narration to the terminal authority instead of dropping it, so
    /// `agent status` can say why the attempt ended.
    #[test]
    fn after_phase_refusal_recording_routes_trusted_surface_to_the_terminal_authority()
    -> Result<(), String> {
        use crate::app::repair_attempt::{
            RepairAttemptState, TRUSTED_SURFACE_REFUSAL_TAIL, load_repair_attempt_manifest,
        };
        use crate::testing::fixture_git::fixture_git_ok as run_git;

        // The attempt authority requires an exact Git top-level, so the
        // fixture is a real repository, not a plain temp directory.
        let root = unique_command_test_dir("refusal-recording-dispatch");
        std::fs::create_dir_all(&root)
            .map_err(|error| format!("create {} failed: {error}", root.display()))?;
        run_git(&root, &["init"]).map_err(|error| format!("fixture git init: {error}"))?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )
        .map_err(|error| format!("fixture git email: {error}"))?;
        run_git(&root, &["config", "user.name", "RIPR Test"])
            .map_err(|error| format!("fixture git name: {error}"))?;
        let readme = root.join("README.md");
        std::fs::write(&readme, "# test\n")
            .map_err(|error| format!("write {} failed: {error}", readme.display()))?;
        run_git(&root, &["add", "."]).map_err(|error| format!("fixture git add: {error}"))?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])
            .map_err(|error| format!("fixture git commit: {error}"))?;
        let result = (|| -> Result<(), String> {
            let manifest = prepare_and_finish_sample_attempt(&root, "dispatch")?;
            let attempt_id = &manifest.repair_attempt_id;

            let trusted_error = format!(
                "repair receipt observed repository path {TRUSTED_SURFACE_REFUSAL_TAIL}: src/lib.rs"
            );
            record_after_phase_refusal(
                &root,
                None,
                attempt_id,
                &trusted_error,
                "repair receipt observed repository path outside trusted edit surface: src/lib.rs. To recover: commit the production change, then start a new attempt.",
                false,
                true,
            )?;
            let recorded = load_repair_attempt_manifest(&root, attempt_id)?;
            let refusal = recorded
                .last_after_refusal
                .ok_or("the trusted-surface refusal was not recorded on the finished attempt")?;
            if !refusal.reason.contains("To recover") {
                return Err(format!("recorded refusal lost the recovery: {refusal:?}"));
            }
            if recorded.after.is_none() || recorded.state != RepairAttemptState::ReadyToFinish {
                return Err("the terminal record moved the attempt's finish".to_string());
            }

            // A terminal failure family (the edit cage's refusal is the
            // canonical case) records beside the committed verdict too: the
            // resumable authority's guard refusal routes it to the terminal
            // authority, so the narration reaches `agent status` (#7378). The
            // caller attests its own tail committed the verdict.
            let other_error =
                "repair attempt changed while the after phase ran; retry the after phase";
            record_after_phase_refusal(
                &root,
                None,
                attempt_id,
                other_error,
                "changed",
                true,
                false,
            )?;
            let rerouted = load_repair_attempt_manifest(&root, attempt_id)?;
            match rerouted.last_after_refusal {
                Some(refusal) if refusal.reason == "changed" => {}
                other => {
                    return Err(format!(
                        "the terminal family must record beside the verdict: {other:?}"
                    ));
                }
            }
            if rerouted.after.is_none() || rerouted.state != RepairAttemptState::ReadyToFinish {
                return Err("the terminal record moved the attempt's finish".to_string());
            }

            // A concurrent after phase that LOST the finish commit meets the
            // same resumable guard tail, but its tail never committed the
            // verdict: without its own terminal finish the fallback is
            // refused, so the loser's narration cannot attribute a refusal
            // to the winner's verdict (#7378 review).
            let lost = record_after_phase_refusal(
                &root,
                None,
                attempt_id,
                other_error,
                "losing phase narration",
                false,
                false,
            );
            if lost.is_ok() {
                return Err(
                    "a losing phase's refusal must not record beside a verdict it did not commit"
                        .to_string(),
                );
            }
            let guarded = load_repair_attempt_manifest(&root, attempt_id)?;
            match guarded.last_after_refusal {
                Some(refusal) if refusal.reason == "changed" => {}
                other => {
                    return Err(format!(
                        "the losing phase's narration replaced the winner's record: {other:?}"
                    ));
                }
            }
            Ok(())
        })();
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"))?;
        result
    }

    /// #12102 discriminator: the record authority routes on the typed refusal
    /// class, not the message text. A reworded narration that no longer
    /// carries the historical trusted-surface tail still records through the
    /// terminal receipt authority when the class says trusted-surface, and a
    /// message that still carries the tail no longer routes there when the
    /// class says otherwise — rewording the message cannot move the record.
    #[test]
    fn after_phase_refusal_recording_reads_the_typed_class_not_the_message() -> Result<(), String> {
        use crate::app::repair_attempt::{
            TRUSTED_SURFACE_REFUSAL_TAIL, load_repair_attempt_manifest,
        };
        use crate::testing::fixture_git::fixture_git_ok as run_git;

        let root = unique_command_test_dir("refusal-recording-typed-class");
        std::fs::create_dir_all(&root)
            .map_err(|error| format!("create {} failed: {error}", root.display()))?;
        run_git(&root, &["init"]).map_err(|error| format!("fixture git init: {error}"))?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )
        .map_err(|error| format!("fixture git email: {error}"))?;
        run_git(&root, &["config", "user.name", "RIPR Test"])
            .map_err(|error| format!("fixture git name: {error}"))?;
        let readme = root.join("README.md");
        std::fs::write(&readme, "# test\n")
            .map_err(|error| format!("write {} failed: {error}", readme.display()))?;
        run_git(&root, &["add", "."]).map_err(|error| format!("fixture git add: {error}"))?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])
            .map_err(|error| format!("fixture git commit: {error}"))?;
        let result = (|| -> Result<(), String> {
            let manifest = prepare_and_finish_sample_attempt(&root, "typed-class")?;
            let attempt_id = &manifest.repair_attempt_id;

            // Class trusted-surface with text that does NOT contain the
            // historical tail: the terminal receipt authority accepts the
            // record on the finished attempt, where the resumable authority
            // would refuse — so success proves the class routed it.
            record_after_phase_refusal(
                &root,
                None,
                attempt_id,
                "reworded trusted-surface narration without the historical tail",
                "reworded trusted-surface reason",
                false,
                true,
            )?;
            let recorded = load_repair_attempt_manifest(&root, attempt_id)?;
            match recorded.last_after_refusal {
                Some(refusal) if refusal.reason == "reworded trusted-surface reason" => {}
                other => {
                    return Err(format!(
                        "the typed trusted-surface class must route to the terminal receipt authority: {other:?}"
                    ));
                }
            }

            // Class other with text that DOES contain the tail: it must not
            // route to the receipt authority. On the finished attempt, without
            // a terminal finish attestation the resumable guard refuses, so an
            // error is the proof the tail text no longer routes.
            let tail_text = format!(
                "repair receipt observed repository path {TRUSTED_SURFACE_REFUSAL_TAIL}: src/lib.rs"
            );
            let misrouted = record_after_phase_refusal(
                &root,
                None,
                attempt_id,
                &tail_text,
                "tail text without the class",
                false,
                false,
            );
            if misrouted.is_ok() {
                return Err(
                    "tail text without the trusted-surface class must not reach the terminal receipt authority"
                        .to_string(),
                );
            }
            let guarded = load_repair_attempt_manifest(&root, attempt_id)?;
            match guarded.last_after_refusal {
                Some(refusal) if refusal.reason == "reworded trusted-surface reason" => {}
                other => {
                    return Err(format!(
                        "the tail-text call replaced the typed-class record: {other:?}"
                    ));
                }
            }
            Ok(())
        })();
        std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"))?;
        result
    }

    #[test]
    fn agent_start_rejects_missing_root_before_analysis() {
        assert_eq!(
            agent(&args(&[
                "start",
                "--root",
                "target/ripr/missing-agent-start-root",
                "--seam-id",
                "f3c9e4d21a0b7c88",
            ])),
            Err(CommandError::Failure(
                "agent start root target/ripr/missing-agent-start-root is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)"
                    .to_string()
            ))
        );
    }

    #[test]
    fn agent_status_rejects_missing_root_before_reading_artifacts() {
        assert_eq!(
            agent(&args(&[
                "status",
                "--root",
                "target/ripr/missing-agent-status-root",
                "--json",
            ])),
            Err(CommandError::Failure(
                "agent status root target/ripr/missing-agent-status-root is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)"
                    .to_string()
            ))
        );
    }

    #[test]
    fn agent_review_summary_rejects_missing_root_before_reading_artifacts() {
        assert_eq!(
            agent(&args(&[
                "review-summary",
                "--root",
                "target/ripr/missing-agent-review-summary-root",
                "--json",
            ])),
            Err(CommandError::Failure(
                "agent review-summary root target/ripr/missing-agent-review-summary-root is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)"
                    .to_string()
            ))
        );
    }

    #[test]
    fn agent_packet_rejects_missing_root_before_analysis() {
        assert_eq!(
            agent(&args(&[
                "packet",
                "--root",
                "target/ripr/missing-agent-packet-root",
                "--seam-id",
                "f3c9e4d21a0b7c88",
                "--json",
            ])),
            Err(CommandError::Failure(
                "agent packet root target/ripr/missing-agent-packet-root is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)"
                    .to_string()
            ))
        );
    }

    #[test]
    fn agent_verify_reports_read_failures() -> Result<(), String> {
        let dir = unique_command_test_dir("agent-verify-read");
        std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
        let before = dir.join("before.json");
        std::fs::write(&before, outcome_before_json())
            .map_err(|err| format!("write before snapshot: {err}"))?;

        let missing_before = agent(&args(&[
            "verify",
            "--root",
            &dir.display().to_string(),
            "--before",
            &dir.join("missing-before.json").display().to_string(),
            "--after",
            &dir.join("missing-after.json").display().to_string(),
            "--json",
        ]));
        assert!(matches!(
            missing_before,
            Err(CommandError::Failure(message))
                if message.contains("failed to read agent verify --before snapshot")
                    && !message.contains("canonicalize")
                    && message.contains("repo-exposure-json")
        ));

        let missing_after = agent(&args(&[
            "verify",
            "--root",
            &dir.display().to_string(),
            "--before",
            before.to_string_lossy().as_ref(),
            "--after",
            &dir.join("missing-after.json").display().to_string(),
            "--json",
        ]));
        assert!(matches!(
            missing_after,
            Err(CommandError::Failure(message))
                if message.contains("failed to read agent verify --after snapshot")
                    && !message.contains("canonicalize")
                    && message.contains("repo-exposure-json")
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn agent_verify_rejects_snapshots_outside_root() -> Result<(), String> {
        let root = unique_command_test_dir("agent-verify-root");
        let outside = unique_command_test_dir("agent-verify-outside");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root dir: {err}"))?;
        std::fs::create_dir_all(&outside).map_err(|err| format!("create outside dir: {err}"))?;
        let before = outside.join("before.json");
        let after = root.join("after.json");
        std::fs::write(&before, outcome_before_json())
            .map_err(|err| format!("write before snapshot: {err}"))?;
        std::fs::write(&after, outcome_after_json())
            .map_err(|err| format!("write after snapshot: {err}"))?;

        let result = agent(&args(&[
            "verify",
            "--root",
            &root.display().to_string(),
            "--before",
            before.to_string_lossy().as_ref(),
            "--after",
            after.to_string_lossy().as_ref(),
            "--json",
        ]));

        assert!(matches!(
            result,
            Err(CommandError::Failure(message)) if message.contains("must stay under root")
        ));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
        Ok(())
    }

    #[test]
    fn agent_receipt_reports_read_failures() -> Result<(), String> {
        let dir = unique_command_test_dir("agent-receipt-read");
        std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;

        let missing = agent(&args(&[
            "receipt",
            "--root",
            &dir.display().to_string(),
            "--verify-json",
            &dir.join("missing-agent-verify.json").display().to_string(),
            "--seam-id",
            "seam-a",
            "--json",
        ]));
        assert!(matches!(
            missing,
            Err(CommandError::Failure(message))
                if message.contains("agent receipt --verify-json")
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn agent_receipt_rejects_verify_json_outside_root() -> Result<(), String> {
        let root = unique_command_test_dir("agent-receipt-root");
        let outside = unique_command_test_dir("agent-receipt-outside");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root dir: {err}"))?;
        std::fs::create_dir_all(&outside).map_err(|err| format!("create outside dir: {err}"))?;
        let verify = outside.join("agent-verify.json");
        std::fs::write(&verify, "{}").map_err(|err| format!("write verify JSON: {err}"))?;

        let result = agent(&args(&[
            "receipt",
            "--root",
            &root.display().to_string(),
            "--verify-json",
            &verify.display().to_string(),
            "--seam-id",
            "seam-a",
            "--json",
        ]));

        assert!(matches!(
            result,
            Err(CommandError::Failure(message)) if message.contains("must stay under root")
        ));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
        Ok(())
    }

    #[test]
    fn agent_brief_rejects_missing_root_before_analysis() {
        assert_eq!(
            agent(&args(&[
                "brief",
                "--root",
                "target/ripr/missing-agent-brief-root",
                "--diff",
                "change.diff",
                "--json",
            ])),
            Err(CommandError::Failure(
                "agent brief root target/ripr/missing-agent-brief-root is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)"
                    .to_string()
            ))
        );
    }

    #[test]
    fn agent_brief_missing_diff_reads_like_explain_diff() -> Result<(), String> {
        let dir = unique_command_test_dir("agent-brief-missing-diff");
        std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;

        let missing = agent(&args(&[
            "brief",
            "--root",
            &dir.display().to_string(),
            "--diff",
            "missing-change.diff",
            "--json",
        ]));
        assert!(
            matches!(
                missing,
                Err(CommandError::Failure(ref message))
                    if message.contains("failed to read agent brief --diff file")
                        && !message.contains("canonicalize")
                        && message.contains("pass the path of an existing unified diff file")
            ),
            "missing brief diff must read like explain --diff, got {missing:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn agent_brief_diff_lines_are_normalized_to_requested_root() {
        let diff = "diff --git a/crates/ripr/examples/sample/src/lib.rs b/crates/ripr/examples/sample/src/lib.rs\n--- a/crates/ripr/examples/sample/src/lib.rs\n+++ b/crates/ripr/examples/sample/src/lib.rs\n@@ -8,1 +8,1 @@\n-old\n+new\n";
        let lines = agent_brief_lines_from_diff(Path::new("crates/ripr/examples/sample"), diff);

        assert_eq!(
            lines,
            vec![AgentBriefLine::new(PathBuf::from("src/lib.rs"), 8)]
        );
    }

    #[test]
    fn agent_brief_owner_lines_are_resolved_from_changed_lines() -> Result<(), String> {
        let root = unique_command_test_dir("agent-brief-owner-lines");
        std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn discounted_total(amount: i32) -> i32 {\n    let discount = 10;\n    amount - discount\n}\n",
        )
        .map_err(|err| format!("write src/lib.rs: {err}"))?;
        let lines = vec![AgentBriefLine::new(PathBuf::from("src/lib.rs"), 3)];

        let owners = agent_brief_owners_for_lines(&root, &lines);

        assert_eq!(owners.len(), 1);
        assert_eq!(owners[0].line, 3);
        assert!(owners[0].owner.ends_with("discounted_total"));
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn agent_brief_owner_lines_are_best_effort_for_missing_files() -> Result<(), String> {
        let root = unique_command_test_dir("agent-brief-owner-missing");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let lines = vec![AgentBriefLine::new(PathBuf::from("src/missing.rs"), 3)];

        let owners = agent_brief_owners_for_lines(&root, &lines);

        assert!(owners.is_empty());
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn agent_brief_normalizes_absolute_diff_paths_against_relative_root() -> Result<(), String> {
        let root = unique_repo_relative_test_dir("agent-brief-normalize");
        let src = root.join("src");
        std::fs::create_dir_all(&src).map_err(|err| format!("create src dir: {err}"))?;
        let absolute_file = std::env::current_dir()
            .map_err(|err| format!("read current dir: {err}"))?
            .join(&root)
            .join("src/lib.rs");

        assert_eq!(
            normalize_agent_brief_path(&root, &absolute_file),
            PathBuf::from("src/lib.rs")
        );

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn agent_brief_files_reject_parent_dir_escape() -> Result<(), String> {
        let root = unique_command_test_dir("agent-brief-files-escape");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;

        let result = resolve_agent_brief_working_set(
            &root,
            &AgentBriefWorkingSet::Files(vec![PathBuf::from("../../secret")]),
        );

        let Err(message) = result else {
            return Err("expected a confinement error, got Ok".to_string());
        };
        assert!(
            message.to_string().contains("must stay under root"),
            "unexpected error: {message}"
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn agent_brief_files_reject_absolute_path_outside_root() -> Result<(), String> {
        let root = unique_command_test_dir("agent-brief-files-abs");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        let outside = unique_command_test_dir("agent-brief-files-outside");

        let result = resolve_agent_brief_working_set(
            &root,
            &AgentBriefWorkingSet::Files(vec![outside.join("secret.rs")]),
        );

        let Err(message) = result else {
            return Err("expected a confinement error, got Ok".to_string());
        };
        assert!(
            message.to_string().contains("must stay under root"),
            "unexpected error: {message}"
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn agent_brief_files_accept_relative_and_absolute_under_root() -> Result<(), String> {
        let root = unique_repo_relative_test_dir("agent-brief-files-ok");
        let src = root.join("src");
        std::fs::create_dir_all(&src).map_err(|err| format!("create src dir: {err}"))?;
        let absolute_under_root = std::env::current_dir()
            .map_err(|err| format!("read current dir: {err}"))?
            .join(&root)
            .join("src/lib.rs");

        let resolved = resolve_agent_brief_working_set(
            &root,
            &AgentBriefWorkingSet::Files(vec![PathBuf::from("src/lib.rs"), absolute_under_root]),
        );

        let Ok(resolved) = resolved else {
            return Err(format!("expected confinement to accept, got {resolved:?}"));
        };
        // Output contract: both spellings resolve to the same confined
        // repo-relative path — not merely any non-empty path (#2100 review).
        assert_eq!(
            resolved.files,
            vec![PathBuf::from("src/lib.rs"), PathBuf::from("src/lib.rs")]
        );
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
        Ok(())
    }

    #[test]
    fn agent_brief_diff_path_must_stay_under_root() -> Result<(), String> {
        let root = unique_command_test_dir("agent-brief-root");
        let outside = unique_command_test_dir("agent-brief-outside");
        std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
        std::fs::create_dir_all(&outside).map_err(|err| format!("create outside: {err}"))?;
        let outside_diff = outside.join("change.diff");
        std::fs::write(&outside_diff, "diff --git a/src/lib.rs b/src/lib.rs\n")
            .map_err(|err| format!("write outside diff: {err}"))?;

        let result = resolve_agent_brief_working_set(
            &root,
            &AgentBriefWorkingSet::Diff(outside_diff.clone()),
        );
        let err = match result {
            Ok(_) => return Err("outside diff path should be rejected".to_string()),
            Err(err) => err,
        };

        assert!(
            err.to_string().contains("must stay under root"),
            "unexpected error: {err}"
        );

        std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
        std::fs::remove_dir_all(&outside).map_err(|err| format!("remove outside: {err}"))?;
        Ok(())
    }

    #[test]
    fn line_ending_only_note_names_skipped_files_and_stays_silent_without_them()
    -> Result<(), String> {
        let mut after = crate::app::repair_attempt::RepairAttemptAfter {
            attempt_id: crate::app::repair_attempt::RepairAttemptId::parse(
                "repair-attempt-0123456789abcdef01234567",
            )?,
            repository_head: "b".repeat(40),
            delta_sha256: format!("sha256:{}", "0".repeat(64)),
            delta_binding: None,
            receipt_projection_predecessor: None,
            focused_result: None,
            packet_sha256: format!("sha256:{}", "1".repeat(64)),
            line_ending_only_paths: Vec::new(),
            current: true,
            verdict: crate::edit_cage::EditCageVerdict {
                status: crate::edit_cage::EditCageVerdictStatus::Compliant,
                changed_paths: vec!["tests/target.rs".to_string()],
                violations: Vec::new(),
            },
        };
        if let Some(line) = line_ending_only_note(&after) {
            return Err(format!("no skipped file must narrate nothing: {line}"));
        }
        after.line_ending_only_paths = vec!["src/lib.rs".to_string()];
        let line = line_ending_only_note(&after).ok_or("a skipped file must be named")?;
        if !line.contains("`src/lib.rs`")
            || !line.contains("only the line endings changed")
            || line.contains("tests/target.rs")
            || line.contains("more")
        {
            return Err(format!("unexpected note: {line}"));
        }
        // The manifest records the list beside the verdict and round-trips
        // it; an attempt with no skipped file keeps its manifest bytes
        // unchanged (the key is absent).
        let recorded = serde_json::to_value(&after).map_err(|err| err.to_string())?;
        if recorded
            .pointer("/line_ending_only_paths/0")
            .and_then(|v| v.as_str())
            != Some("src/lib.rs")
            || recorded
                .pointer("/verdict/line_ending_only_paths")
                .is_some()
        {
            return Err(format!("unexpected manifest shape: {recorded}"));
        }
        let reread: crate::app::repair_attempt::RepairAttemptAfter =
            serde_json::from_value(recorded).map_err(|err| err.to_string())?;
        if reread != after {
            return Err("the recorded list must round-trip".to_string());
        }
        let mut none = after.clone();
        none.line_ending_only_paths.clear();
        let recorded = serde_json::to_value(&none).map_err(|err| err.to_string())?;
        if recorded.get("line_ending_only_paths").is_some() {
            return Err(format!("an empty list must not be serialized: {recorded}"));
        }
        after.line_ending_only_paths = vec!["src/a\nripr: forged.rs".to_string()];
        let line = line_ending_only_note(&after).ok_or("a skipped file must be named")?;
        if line.contains('\n') || !line.contains("`src/a\\nripr: forged.rs`") {
            return Err(format!("a control character must be escaped: {line:?}"));
        }
        after.line_ending_only_paths = (0..12).map(|index| format!("src/f{index}.rs")).collect();
        let line = line_ending_only_note(&after).ok_or("skipped files must be named")?;
        if !line.contains("`src/f9.rs`")
            || line.contains("`src/f10.rs`")
            || !line.contains("(and 2 more; see the attempt manifest)")
        {
            return Err(format!("the note must stay bounded: {line}"));
        }
        Ok(())
    }

    #[test]
    fn repair_after_cage_recovery_repeats_explicit_store() -> Result<(), String> {
        let after = crate::app::repair_attempt::RepairAttemptAfter {
            attempt_id: crate::app::repair_attempt::RepairAttemptId::parse(
                "repair-attempt-0123456789abcdef01234567",
            )?,
            repository_head: "b".repeat(40),
            delta_sha256: format!("sha256:{}", "0".repeat(64)),
            delta_binding: None,
            receipt_projection_predecessor: None,
            focused_result: None,
            packet_sha256: format!("sha256:{}", "1".repeat(64)),
            line_ending_only_paths: Vec::new(),
            current: false,
            verdict: crate::edit_cage::EditCageVerdict {
                status: crate::edit_cage::EditCageVerdictStatus::Violated,
                changed_paths: Vec::new(),
                violations: Vec::new(),
            },
        };
        let lines = repair_after_cage_recovery_lines(
            Path::new("."),
            Some(Path::new(".ripr/attempts")),
            "seam:sample",
            &"a".repeat(40),
            &after,
            None,
        );
        let joined = lines.join("\n");
        if !joined.contains("--store") || !joined.contains(".ripr/attempts") {
            return Err(format!("cage recovery lost --store: {joined}"));
        }
        if !joined.contains("--phase before") {
            return Err(format!(
                "cage recovery lost the before-phase restart: {joined}"
            ));
        }
        Ok(())
    }

    /// #8991: when the cage refusal is that the selected file does not parse
    /// after the attempt's edit, the narration leads with the plain
    /// fix-the-syntax-error statement naming the file, and the existing bounded-recovery
    /// detail — the refused-path listing, the region observation, and the
    /// CRLF-aware undo route — still follows verbatim below it.
    #[test]
    fn unparseable_selected_file_refusal_leads_with_the_plain_hint() -> Result<(), String> {
        let after = crate::app::repair_attempt::RepairAttemptAfter {
            attempt_id: crate::app::repair_attempt::RepairAttemptId::parse(
                "repair-attempt-0123456789abcdef01234567",
            )?,
            repository_head: "b".repeat(40),
            delta_sha256: format!("sha256:{}", "0".repeat(64)),
            delta_binding: None,
            receipt_projection_predecessor: None,
            focused_result: None,
            packet_sha256: format!("sha256:{}", "1".repeat(64)),
            line_ending_only_paths: Vec::new(),
            current: true,
            verdict: crate::edit_cage::EditCageVerdict {
                status: crate::edit_cage::EditCageVerdictStatus::Violated,
                changed_paths: vec!["src/lib.rs".to_string()],
                violations: vec![crate::edit_cage::EditCageViolation {
                    kind: crate::edit_cage::EditCageViolationKind::OutsideInlineTestRegion,
                    path: "src/lib.rs".to_string(),
                    reason: "the edit is not a pure insertion of test functions into the selected file's inline test module (`mod tests`: unparseable); production code, the module declaration, and existing tests must stay byte-identical".to_string(),
                }],
            },
        };
        let lines = repair_after_cage_recovery_lines(
            Path::new("."),
            None,
            "seam:sample",
            &"b".repeat(40),
            &after,
            None,
        );
        let first = lines
            .first()
            .ok_or_else(|| "the refusal must narrate at least one line".to_string())?;
        assert_eq!(
            first,
            "`src/lib.rs` does not parse after this attempt's edit — fix the syntax error and start the attempt again.",
            "the refusal must lead with the plain statement: {lines:?}"
        );
        let joined = lines.join("\n");
        for needle in [
            "ripr rejected the attempt: 1 file(s)",
            "`mod tests`: unparseable",
            "attempt `repair-attempt-0123456789abcdef01234567` is terminal",
            "undo the refused changes",
            "`core.autocrlf` can rewrite CRLF",
        ] {
            assert!(
                joined.contains(needle),
                "the recovery detail must follow the hint, missing `{needle}`: {joined}"
            );
        }
        Ok(())
    }

    /// Negative experiment: an inline-region refusal for any other reason
    /// (here a production edit) must not lead with the parse hint; without
    /// the region binding the hint would read as a general syntax complaint
    /// on a refusal that names no parse failure.
    #[test]
    fn other_inline_region_refusals_do_not_lead_with_the_parse_hint() -> Result<(), String> {
        let after = crate::app::repair_attempt::RepairAttemptAfter {
            attempt_id: crate::app::repair_attempt::RepairAttemptId::parse(
                "repair-attempt-0123456789abcdef01234567",
            )?,
            repository_head: "b".repeat(40),
            delta_sha256: format!("sha256:{}", "0".repeat(64)),
            delta_binding: None,
            receipt_projection_predecessor: None,
            focused_result: None,
            packet_sha256: format!("sha256:{}", "1".repeat(64)),
            line_ending_only_paths: Vec::new(),
            current: true,
            verdict: crate::edit_cage::EditCageVerdict {
                status: crate::edit_cage::EditCageVerdictStatus::Violated,
                changed_paths: vec!["src/lib.rs".to_string()],
                violations: vec![crate::edit_cage::EditCageViolation {
                    kind: crate::edit_cage::EditCageViolationKind::OutsideInlineTestRegion,
                    path: "src/lib.rs".to_string(),
                    reason: "the edit is not a pure insertion of test functions into the selected file's inline test module (`mod tests`: production_edit); production code, the module declaration, and existing tests must stay byte-identical".to_string(),
                }],
            },
        };
        let lines = repair_after_cage_recovery_lines(
            Path::new("."),
            None,
            "seam:sample",
            &"b".repeat(40),
            &after,
            None,
        );
        let joined = lines.join("\n");
        assert!(
            !joined.contains("does not parse"),
            "a non-parse refusal must not carry the parse hint: {joined}"
        );
        assert!(
            joined.contains("ripr rejected the attempt: 1 file(s)"),
            "the refusal keeps its existing narration: {joined}"
        );
        Ok(())
    }
}

#[cfg(test)]
mod repair_summary_tests {
    use super::{
        SharedWorkflowArtifacts, WORKFLOW_ARTIFACT_BACKUP_SUFFIX, gap_closure_summary_lines,
        repair_after_summary_lines, repair_receipt_summary_lines,
    };

    #[test]
    fn repair_after_summary_names_a_receipt_it_could_not_read() {
        let missing = std::env::temp_dir()
            .join(format!("ripr-missing-receipt-{}", std::process::id()))
            .join("agent-receipt.json");
        let lines = repair_after_summary_lines(&missing, None);
        assert_eq!(lines.len(), 1, "expected one read-failure line: {lines:?}");
        // Diagnostics print through human_path: `/` separators on Windows,
        // the native spelling on Unix.
        let printed = if cfg!(windows) {
            missing.display().to_string().replace('\\', "/")
        } else {
            missing.display().to_string()
        };
        let expected_prefix = format!("could not read {printed} to summarize the result: ");
        assert!(
            lines
                .first()
                .is_some_and(|line| line.starts_with(&expected_prefix)),
            "read failure must name the receipt path: {lines:?}"
        );
    }

    #[test]
    fn repair_summary_names_movement_and_next_action_from_the_receipt() {
        let receipt = r#"{
            "status": "advisory",
            "seam": {"seam_id": "67fc764ba37d77bd"},
            "provenance": {"before_class": "weakly_gripped", "after_class": "strongly_gripped", "movement": "improved"},
            "summary": {"next_action": {"summary": "Static grip improved.", "recommended_action": "Run the focused test and keep it only if it passes; ripr did not run it. Then include this receipt in review."}}
        }"#;
        assert_eq!(
            repair_receipt_summary_lines(receipt, None),
            vec![
                "result for gap `67fc764ba37d77bd`: weak -> exposed (weakly_gripped -> strongly_gripped, improved). Static grip improved.".to_string(),
                "next: Run the focused test and keep it only if it passes; ripr did not run it. Then include this receipt in review.".to_string(),
            ]
        );
    }

    /// #14079: a recorded caller-reported run replaces "none recorded" with
    /// its counts; a reported failure is named and is never a pass. Without
    /// one, a `verification_not_run` receipt keeps the "none recorded" line.
    #[test]
    fn repair_summary_reports_a_recorded_caller_run_instead_of_none_recorded() {
        use crate::output::agent_receipt::ReportedTestRun;
        let receipt = r#"{
            "seam": {"seam_id": "s"},
            "provenance": {"before_class": "weakly_gripped", "after_class": "strongly_gripped", "movement": "improved"},
            "verification": {"status": "verification_not_run"}
        }"#;
        let run = |passed, failed| ReportedTestRun {
            file: "tests/p.rs".to_string(),
            ran: passed + failed,
            passed,
            failed,
            edited_test: None,
        };
        let line = |run: Option<&ReportedTestRun>| {
            repair_receipt_summary_lines(receipt, run)
                .into_iter()
                .find(|line| line.starts_with("test run: "))
        };
        assert_eq!(
            line(None).as_deref(),
            Some(
                "test run: none recorded. This receipt compares static evidence only; a failing test can still show `improved`."
            )
        );
        assert_eq!(
            line(Some(&run(1, 0))).as_deref(),
            Some(
                "test run: reported by the caller, not run by ripr: 1 test(s) ran in `tests/p.rs` (1 passed, 0 failed). ripr checked that the result is bound to this attempt, its HEAD and the test file; it did not run or observe the tests, and the receipt's static movement is separate evidence."
            )
        );
        assert_eq!(
            line(Some(&run(0, 1))).as_deref(),
            Some(
                "test run: reported by the caller, not run by ripr: 1 test(s) ran in `tests/p.rs` (0 passed, 1 failed). The reported run has a failing test: make the focused test pass before keeping it. Static movement `improved` does not establish a passing test."
            )
        );
    }

    #[test]
    fn repair_summary_reports_unchanged_movement_verbatim() {
        let receipt = r#"{
            "seam": {"seam_id": "s"},
            "provenance": {"before_class": "weakly_gripped", "after_class": "weakly_gripped", "movement": "unchanged"}
        }"#;
        assert_eq!(
            repair_receipt_summary_lines(receipt, None),
            vec![
                "result for gap `s`: weak -> weak (weakly_gripped -> weakly_gripped, unchanged)."
                    .to_string()
            ]
        );
    }

    #[test]
    fn repair_summary_forwards_the_receipt_owned_next_step_for_a_non_advisory_receipt() {
        let movement = r#""seam": {"seam_id": "s"},
            "provenance": {"before_class": "weakly_gripped", "after_class": "strongly_gripped", "movement": "improved"}"#;
        let result =
            "result for gap `s`: weak -> exposed (weakly_gripped -> strongly_gripped, improved). Static grip improved."
                .to_string();
        let step = "This receipt is not review evidence because its status is `invalid` (Analysis outcome artifact base does not match its typed identity); do not include it in review.";
        let invalid = format!(
            r#"{{"status": "invalid", {movement}, "summary": {{"next_action": {{"summary": "Static grip improved.", "recommended_action": "{step}"}}}}}}"#
        );
        assert_eq!(
            repair_receipt_summary_lines(&invalid, None),
            vec![result.clone(), format!("next: {step}")]
        );
        // Without a status nothing vouches for the receipt, so its
        // recommendation is not forwarded.
        let unstated = format!(
            r#"{{{movement}, "summary": {{"next_action": {{"summary": "Static grip improved.", "recommended_action": "Run the focused test and keep it only if it passes; ripr did not run it. Then include this receipt in review."}}}}}}"#
        );
        assert_eq!(repair_receipt_summary_lines(&unstated, None), vec![result]);
    }

    #[test]
    fn repair_summary_is_empty_when_the_receipt_lacks_movement() {
        assert!(repair_receipt_summary_lines(r#"{"seam": {"seam_id": "s"}}"#, None).is_empty());
        assert!(repair_receipt_summary_lines("not json", None).is_empty());
    }

    fn temp_root(label: &str) -> Result<std::path::PathBuf, String> {
        Ok(std::env::temp_dir().join(format!(
            "ripr-gap-track-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_nanos()
        )))
    }

    /// A gap-bound after phase now writes its own analysis outcome (its
    /// receipt reads it), so it is tracked like the seam path: success keeps
    /// the fresh bytes and a terminal refusal restores the prior ones.
    #[test]
    fn gap_bound_tracking_covers_the_analysis_outcome_it_now_writes() -> Result<(), String> {
        let outcome_rel = crate::agent::loop_commands::WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT;
        for (label, phase_ok, terminal, expected) in [
            ("ok", true, false, b"fresh-outcome".as_slice()),
            ("refused", false, true, b"prior-outcome".as_slice()),
        ] {
            let root = temp_root(label)?;
            let outcome = root.join(outcome_rel);
            let parent = outcome.parent().ok_or("outcome has no parent")?;
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            std::fs::write(&outcome, b"prior-outcome").map_err(|error| error.to_string())?;
            let mut tracked = SharedWorkflowArtifacts::track(&root, true)?;
            std::fs::write(&outcome, b"fresh-outcome").map_err(|error| error.to_string())?;
            tracked.note_write(&outcome, b"fresh-outcome")?;
            tracked.resolve(phase_ok, terminal, true)?;
            let kept = std::fs::read(&outcome).map_err(|error| error.to_string());
            let leftovers = parent
                .read_dir()
                .map_err(|error| error.to_string())?
                .filter_map(Result::ok)
                .any(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .ends_with(WORKFLOW_ARTIFACT_BACKUP_SUFFIX)
                });
            let _ = std::fs::remove_dir_all(&root);
            if kept? != expected || leftovers {
                return Err(format!(
                    "{label}: gap-bound tracking left the wrong analysis outcome"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn tracking_refuses_unknown_backup_without_touching_either_file() -> Result<(), String> {
        let root = temp_root("collision")?;
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow).map_err(|error| error.to_string())?;
        let current = workflow.join("after.check-findings.json");
        let backup = workflow.join("after.check-findings.json.ripr-preattempt-backup");
        std::fs::write(&current, b"current").map_err(|error| error.to_string())?;
        std::fs::write(&backup, b"unknown").map_err(|error| error.to_string())?;
        let result = SharedWorkflowArtifacts::track(&root, true);
        let preserved = std::fs::read(&current).map_err(|error| error.to_string())? == b"current"
            && std::fs::read(&backup).map_err(|error| error.to_string())? == b"unknown";
        let _ = std::fs::remove_dir_all(&root);
        if result.is_ok() || !preserved {
            return Err("unknown backup was accepted or changed".to_string());
        }
        Ok(())
    }

    #[test]
    fn tracking_preserves_backup_when_another_writer_changes_projection() -> Result<(), String> {
        let root = temp_root("outside-write")?;
        let path = root.join("target/ripr/workflow/after.check-findings.json");
        std::fs::create_dir_all(path.parent().ok_or("missing parent")?)
            .map_err(|error| error.to_string())?;
        std::fs::write(&path, b"prior").map_err(|error| error.to_string())?;
        let mut tracked = SharedWorkflowArtifacts::track(&root, true)?;
        std::fs::write(&path, b"phase").map_err(|error| error.to_string())?;
        tracked.note_write(&path, b"phase")?;
        std::fs::write(&path, b"outside").map_err(|error| error.to_string())?;
        let backup = path.with_extension("json.ripr-preattempt-backup");
        let refused = tracked.resolve(false, true, true).is_err();
        let preserved = std::fs::read(&path).map_err(|error| error.to_string())? == b"outside"
            && std::fs::read(&backup).map_err(|error| error.to_string())? == b"prior";
        let _ = std::fs::remove_dir_all(&root);
        if !refused || !preserved {
            return Err("outside writer or backup was overwritten".to_string());
        }
        Ok(())
    }

    #[test]
    fn later_conflict_preserves_every_previously_validated_backup() -> Result<(), String> {
        let root = temp_root("later-conflict")?;
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow).map_err(|error| error.to_string())?;
        let first = workflow.join("after.check-findings.json");
        let second = workflow.join("agent-verify.json");
        std::fs::write(&first, b"first prior").map_err(|error| error.to_string())?;
        std::fs::write(&second, b"second prior").map_err(|error| error.to_string())?;
        let mut tracked = SharedWorkflowArtifacts::track(&root, true)?;
        std::fs::write(&first, b"first phase").map_err(|error| error.to_string())?;
        tracked.note_write(&first, b"first phase")?;
        std::fs::write(&second, b"second phase").map_err(|error| error.to_string())?;
        tracked.note_write(&second, b"second phase")?;
        std::fs::write(&second, b"outside").map_err(|error| error.to_string())?;
        let refused = tracked.resolve(true, false, true).is_err();
        let first_backup = workflow.join("after.check-findings.json.ripr-preattempt-backup");
        let second_backup = workflow.join("agent-verify.json.ripr-preattempt-backup");
        let preserved = std::fs::read(&first_backup).map_err(|error| error.to_string())?
            == b"first prior"
            && std::fs::read(&second_backup).map_err(|error| error.to_string())? == b"second prior"
            && std::fs::read(&second).map_err(|error| error.to_string())? == b"outside";
        let _ = std::fs::remove_dir_all(&root);
        if !refused || !preserved {
            return Err("later conflict lost an earlier backup".to_string());
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn failed_restore_keeps_the_original_backup() -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt as _;
        let root = temp_root("restore-denied")?;
        let path = root.join("target/ripr/workflow/after.check-findings.json");
        let directory = path.parent().ok_or("missing parent")?;
        std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        std::fs::write(&path, b"prior").map_err(|error| error.to_string())?;
        let mut tracked = SharedWorkflowArtifacts::track(&root, true)?;
        std::fs::write(&path, b"phase").map_err(|error| error.to_string())?;
        tracked.note_write(&path, b"phase")?;
        let permissions = std::fs::metadata(directory)
            .map_err(|error| error.to_string())?
            .permissions();
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o555))
            .map_err(|error| error.to_string())?;
        let probe = directory.join("restore-permission-probe");
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        {
            Ok(file) => {
                drop(file);
                std::fs::set_permissions(directory, permissions)
                    .map_err(|error| error.to_string())?;
                std::fs::remove_file(&probe).map_err(|error| error.to_string())?;
                tracked.resolve(false, true, true)?;
                let _ = std::fs::remove_dir_all(&root);
                eprintln!("permission-denial premise unavailable: workflow directory is writable");
                return Ok(());
            }
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
            Err(error) => {
                std::fs::set_permissions(directory, permissions)
                    .map_err(|error| error.to_string())?;
                return Err(format!("permission probe failed unexpectedly: {error}"));
            }
        }
        let result = tracked.resolve(false, true, true);
        std::fs::set_permissions(directory, permissions).map_err(|error| error.to_string())?;
        let backup = path.with_extension("json.ripr-preattempt-backup");
        let intact = std::fs::read(&backup).map_err(|error| error.to_string())? == b"prior"
            && std::fs::read(&path).map_err(|error| error.to_string())? == b"phase";
        let _ = std::fs::remove_dir_all(&root);
        if result.is_ok() || !intact {
            return Err(
                "denied restore lost the original backup or changed the phase output".to_string(),
            );
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn tracking_restores_original_mode_on_refusal() -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt as _;
        let root = temp_root("restore-mode")?;
        let path = root.join("target/ripr/workflow/after.check-findings.json");
        std::fs::create_dir_all(path.parent().ok_or("missing parent")?)
            .map_err(|error| error.to_string())?;
        std::fs::write(&path, b"prior").map_err(|error| error.to_string())?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o751))
            .map_err(|error| error.to_string())?;
        let mut tracked = SharedWorkflowArtifacts::track(&root, true)?;
        std::fs::write(&path, b"phase").map_err(|error| error.to_string())?;
        tracked.note_write(&path, b"phase")?;
        tracked.resolve(false, true, true)?;
        let restored = std::fs::read(&path).map_err(|error| error.to_string())? == b"prior"
            && std::fs::metadata(&path)
                .map_err(|error| error.to_string())?
                .permissions()
                .mode()
                & 0o777
                == 0o751;
        let _ = std::fs::remove_dir_all(&root);
        if !restored {
            return Err("prior bytes or mode not restored".to_string());
        }
        Ok(())
    }

    #[test]
    fn tracked_byte_outputs_refuse_oversize_before_mutation_and_resolve_cleanly()
    -> Result<(), String> {
        let oversized = vec![b'x'; crate::edit_cage::MAX_CAPTURE_FILE_BYTES as usize + 1];
        for gap_bound in [false, true] {
            for existed in [false, true] {
                let root = temp_root("tracked-output-size")?;
                std::fs::create_dir_all(root.join("target/ripr/workflow"))
                    .map_err(|error| error.to_string())?;
                let paths = [
                    root.join("target/ripr/workflow").join(if gap_bound {
                        "after.check-findings.json"
                    } else {
                        "after.repo-exposure.json"
                    }),
                    root.join("target/ripr/workflow/agent-verify.json"),
                    root.join("target/ripr/workflow/analysis-outcome.json"),
                ];
                if existed {
                    for path in &paths {
                        std::fs::write(path, b"prior").map_err(|error| error.to_string())?;
                    }
                }
                let mut tracked = SharedWorkflowArtifacts::track(&root, gap_bound)?;
                for path in &paths {
                    assert!(tracked.write(path, &oversized).is_err());
                    if existed {
                        assert_eq!(
                            std::fs::read(path).map_err(|error| error.to_string())?,
                            b"prior"
                        );
                    } else {
                        assert!(
                            !path.exists(),
                            "oversized output created {}",
                            path.display()
                        );
                    }
                }
                tracked.resolve(false, false, false)?;
                // A clean retry must not encounter an abandoned backup.
                SharedWorkflowArtifacts::track(&root, gap_bound)?.resolve(true, false, false)?;
                std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
            }
        }
        Ok(())
    }

    #[test]
    fn snapshot_publication_streams_before_and_bounds_after_before_replacement()
    -> Result<(), String> {
        use std::io::Write as _;
        let root = temp_root("snapshot-size-boundary")?;
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let path = root.join("snapshot.json");
        let limit = crate::edit_cage::MAX_CAPTURE_FILE_BYTES;
        let render = |writer: &mut std::io::BufWriter<&mut std::fs::File>| -> Result<(), String> {
            let block = [b'x'; 8192];
            for _ in 0..(limit / block.len() as u64) {
                writer
                    .write_all(&block)
                    .map_err(|error| error.to_string())?;
            }
            writer.write_all(b"x").map_err(|error| error.to_string())
        };
        super::publish_agent_snapshot(&path, None, render)?;
        assert_eq!(
            std::fs::metadata(&path)
                .map_err(|error| error.to_string())?
                .len(),
            limit + 1
        );
        std::fs::write(&path, b"prior snapshot").map_err(|error| error.to_string())?;
        let refused = super::publish_agent_snapshot(&path, Some(limit), render);
        assert!(refused.is_err(), "oversized after snapshot must refuse");
        assert_eq!(
            std::fs::read(&path).map_err(|error| error.to_string())?,
            b"prior snapshot"
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        Ok(())
    }

    #[test]
    fn tracking_refuses_an_oversized_projection_without_mutating_it() -> Result<(), String> {
        let root = temp_root("oversized")?;
        let path = root.join("target/ripr/workflow/after.check-findings.json");
        std::fs::create_dir_all(path.parent().ok_or("missing parent")?)
            .map_err(|error| error.to_string())?;
        let file = std::fs::File::create(&path).map_err(|error| error.to_string())?;
        file.set_len(crate::edit_cage::MAX_CAPTURE_FILE_BYTES + 1)
            .map_err(|error| error.to_string())?;
        drop(file);
        let result = SharedWorkflowArtifacts::track(&root, true);
        let unchanged = std::fs::metadata(&path)
            .map_err(|error| error.to_string())?
            .len()
            == crate::edit_cage::MAX_CAPTURE_FILE_BYTES + 1;
        let _ = std::fs::remove_dir_all(&root);
        if result.is_ok() || !unchanged {
            return Err("oversized projection was accepted or changed".to_string());
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn tracking_refuses_a_symlinked_workflow_ancestor() -> Result<(), String> {
        let root = temp_root("symlink-parent")?;
        let outside = temp_root("symlink-outside")?;
        std::fs::create_dir_all(root.join("target/ripr")).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(&outside).map_err(|error| error.to_string())?;
        let sentinel = outside.join("after.check-findings.json");
        std::fs::write(&sentinel, b"outside").map_err(|error| error.to_string())?;
        std::os::unix::fs::symlink(&outside, root.join("target/ripr/workflow"))
            .map_err(|error| error.to_string())?;
        let result = SharedWorkflowArtifacts::track(&root, true);
        let intact = std::fs::read(&sentinel).map_err(|error| error.to_string())? == b"outside";
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
        if result.is_ok() || !intact {
            return Err("symlinked workflow was accepted or changed".to_string());
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn tracking_removes_readonly_backup_after_unchanged_phase() -> Result<(), String> {
        let root = temp_root("readonly")?;
        let path = root.join("target/ripr/workflow/after.check-findings.json");
        std::fs::create_dir_all(path.parent().ok_or("missing parent")?)
            .map_err(|error| error.to_string())?;
        std::fs::write(&path, b"prior").map_err(|error| error.to_string())?;
        let original_permissions = std::fs::metadata(&path)
            .map_err(|error| error.to_string())?
            .permissions();
        let mut permissions = original_permissions.clone();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions).map_err(|error| error.to_string())?;
        let tracked = SharedWorkflowArtifacts::track(&root, true)?;
        let backup = path.with_extension("json.ripr-preattempt-backup");
        if !std::fs::metadata(&backup)
            .map_err(|error| error.to_string())?
            .permissions()
            .readonly()
        {
            return Err("readonly backup premise was not established".to_string());
        }
        tracked.resolve(true, false, false)?;
        if backup.exists() {
            return Err("readonly backup remained".to_string());
        }
        if std::fs::read(&path).map_err(|error| error.to_string())? != b"prior"
            || !std::fs::metadata(&path)
                .map_err(|error| error.to_string())?
                .permissions()
                .readonly()
        {
            return Err("unchanged readonly projection was modified".to_string());
        }
        std::fs::set_permissions(&path, original_permissions).map_err(|error| error.to_string())?;
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
        Ok(())
    }

    #[test]
    fn gap_closure_narration_names_the_gap_and_its_classifications() -> Result<(), String> {
        let verify = serde_json::json!({"bound_gap": {
            "gap_id": "g1", "before_classification": "weakly_exposed",
            "after_classification": "exposed", "file": "src/a.ts", "line": 7, "closed": true}});
        let lines = gap_closure_summary_lines(&verify);
        if lines != vec!["gap g1 closed: weakly_exposed -> exposed at src/a.ts:7.".to_string()] {
            return Err(format!("unexpected closure narration: {lines:?}"));
        }
        // An unbound verify document narrates no closure.
        if !gap_closure_summary_lines(&serde_json::json!({})).is_empty() {
            return Err("an unbound verify document narrated a closure".to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod before_phase_stdout_tests {
    use super::before_phase_stdout;
    use crate::output::agent_seam_packets::BeforePhaseAttemptContinuation;

    const PACKET: &str = r#"{
  "schema_version": "0.5",
  "packets": [
    {
      "seam_id": "0d196886bad1b124",
      "owner": "src/lib.rs::discounted_total",
      "file": "src/lib.rs",
      "line": 11,
      "changed_expression": "amount >= DISCOUNT_THRESHOLD",
      "recommended_test": {
        "name": "discounted_total_boundary_discriminator",
        "file": "tests/pricing.rs"
      },
      "missing_discriminators": [
        { "value": "DISCOUNT_THRESHOLD (equality boundary)" }
      ],
      "suggested_assertions": ["assert_eq!(discounted_total(10_000), 9_000)"]
    }
  ]
}"#;

    fn continuation() -> BeforePhaseAttemptContinuation {
        BeforePhaseAttemptContinuation {
            attempt_id: "repair-attempt-0123456789abcdef01234567".to_string(),
            manifest_path:
                "target/ripr/repair-attempts/repair-attempt-0123456789abcdef01234567/attempt.json"
                    .to_string(),
            next_command:
                "ripr agent repair --root . --attempt repair-attempt-0123456789abcdef01234567 --phase after"
                    .to_string(),
            packet_path: "target/ripr/workflow/agent-packet.json".to_string(),
            baseline_ambiguous: false,
            typescript_test_cache_guidance: false,
            focused_test_command: None,
            declared_cargo_test_target: false,
            focused_result_requirement: None,
        }
    }

    /// `--json` keeps every packet field and adds the additive
    /// `repair_attempt` continuation (#4329): a driver that parses stdout
    /// once can run the after phase without reading stderr.
    #[test]
    fn json_stdout_is_the_packet_document_with_the_attempt_continuation() -> Result<(), String> {
        let document = before_phase_stdout(
            PACKET,
            "target/ripr/workflow/agent-packet.json",
            true,
            &continuation(),
        )?;
        let value: serde_json::Value = serde_json::from_str(&document)
            .map_err(|error| format!("stdout document must parse: {error}"))?;
        assert_eq!(value["schema_version"], "0.5");
        assert_eq!(value["packets"][0]["seam_id"], "0d196886bad1b124");
        assert_eq!(
            value["repair_attempt"]["attempt_id"],
            "repair-attempt-0123456789abcdef01234567"
        );
        assert_eq!(
            value["repair_attempt"]["next_command"],
            "ripr agent repair --root . --attempt repair-attempt-0123456789abcdef01234567 --phase after"
        );
        assert_eq!(
            value["repair_attempt"]["manifest_path"],
            "target/ripr/repair-attempts/repair-attempt-0123456789abcdef01234567/attempt.json"
        );
        assert_eq!(
            value["repair_attempt"]["packet_path"],
            "target/ripr/workflow/agent-packet.json"
        );
        // A scorable baseline adds no ambiguity member: the scorable stdout
        // bytes stay exactly as before (#7204).
        assert!(value["repair_attempt"].get("baseline_ambiguous").is_none());
        Ok(())
    }

    /// #14320: the human summary names the exact native test command just
    /// before the continue step; `--json` stays the unchanged continuation.
    #[test]
    fn human_stdout_names_the_focused_test_command_when_known() -> Result<(), String> {
        let with_command = BeforePhaseAttemptContinuation {
            focused_test_command: Some(
                "cargo test --manifest-path Cargo.toml --test pricing t".to_string(),
            ),
            ..continuation()
        };
        let summary = before_phase_stdout(PACKET, "p", false, &with_command)?;
        let run = summary
            .find("Run the new test: cargo test --manifest-path Cargo.toml --test pricing t")
            .ok_or_else(|| format!("missing run line:\n{summary}"))?;
        let next = summary
            .find("Next, after the test edit:")
            .ok_or_else(|| format!("missing next line:\n{summary}"))?;
        assert!(run < next, "{summary}");
        let without = before_phase_stdout(PACKET, "p", false, &continuation())?;
        assert!(!without.contains("Run the new test"), "{without}");
        let json = before_phase_stdout(PACKET, "p", true, &with_command)?;
        assert!(!json.contains("Run the new test"), "{json}");
        let ambiguous = BeforePhaseAttemptContinuation {
            baseline_ambiguous: true,
            ..with_command
        };
        let ambiguous = before_phase_stdout(PACKET, "p", false, &ambiguous)?;
        assert!(!ambiguous.contains("Run the new test"), "{ambiguous}");
        Ok(())
    }

    /// #7204: a stdout-only driver must see the ambiguity, so the `--json`
    /// continuation carries the additive flag and the plain summary replaces
    /// the bare after-edit directive with the warning and the clean-state
    /// restart route.
    #[test]
    fn ambiguous_baseline_is_disclosed_on_stdout_in_both_modes() -> Result<(), String> {
        let ambiguous = BeforePhaseAttemptContinuation {
            baseline_ambiguous: true,
            ..continuation()
        };
        let document = before_phase_stdout(
            PACKET,
            "target/ripr/workflow/agent-packet.json",
            true,
            &ambiguous,
        )?;
        let value: serde_json::Value = serde_json::from_str(&document)
            .map_err(|error| format!("stdout document must parse: {error}"))?;
        assert_eq!(value["repair_attempt"]["baseline_ambiguous"], true);

        let summary = before_phase_stdout(
            PACKET,
            "target/ripr/workflow/agent-packet.json",
            false,
            &ambiguous,
        )?;
        assert!(!summary.contains("Next, after the test edit:"), "{summary}");
        // An unscorable attempt's summary must not hand out an unqualified
        // edit instruction (#7253 review).
        assert!(!summary.contains("edit one test file:"), "{summary}");
        assert!(
            summary.contains("the focused test edit would target tests/pricing.rs"),
            "{summary}"
        );
        for expected in [
            "ambiguous: true",
            "Incomparable",
            "--phase before command again from the clean state",
            "if you continue with this attempt anyway, after the test edit run:",
        ] {
            assert!(
                summary.contains(expected),
                "ambiguous stdout must name `{expected}`:\n{summary}"
            );
        }
        Ok(())
    }

    /// An envelope that is not the current packet contract fails closed:
    /// the publisher must never print a mislabeled stdout document.
    #[test]
    fn wrong_schema_version_fails_closed() {
        let packet = PACKET.replace("0.5", "0.4");
        assert!(
            before_phase_stdout(&packet, "p", true, &continuation())
                .err()
                .is_some_and(|error| error.contains("schema version"))
        );
    }

    /// F15-7: without `--json`, a terminal and a pipe alike get a short
    /// summary naming the seam, the one test file to edit, and where the
    /// full packet is, instead of ~13 KB of JSON.
    #[test]
    fn default_stdout_is_a_short_summary_of_the_same_packet() -> Result<(), String> {
        let summary = before_phase_stdout(
            PACKET,
            "target/ripr/workflow/agent-packet.json",
            false,
            &continuation(),
        )?;
        assert!(!summary.contains('{'), "{summary}");
        assert!(summary.lines().count() <= 8, "{summary}");
        for expected in [
            "Repair prepared for seam 0d196886bad1b124 at src/lib.rs:11 in src/lib.rs::discounted_total.",
            "  changed behavior: amount >= DISCOUNT_THRESHOLD",
            "  missing discriminator: DISCOUNT_THRESHOLD (equality boundary)",
            "  edit one test file: tests/pricing.rs (suggested test `discounted_total_boundary_discriminator`); leave production code unchanged",
            "  assertion shape: assert_eq!(discounted_total(10_000), 9_000)",
            "  full repair packet (JSON): target/ripr/workflow/agent-packet.json; add --json to print it here",
        ] {
            assert!(
                summary.lines().any(|line| line == expected),
                "missing `{expected}` in:\n{summary}"
            );
        }
        Ok(())
    }

    /// #9244 item 3: a remaining handoff line that still carries `/* ... */`
    /// placeholders names them a shape and says to fill them in, instead of
    /// reading as unfilled template text.
    #[test]
    fn placeholder_assertion_in_summary_gets_a_fill_in_note() -> Result<(), String> {
        let packet = PACKET.replace(
            "assert_eq!(discounted_total(10_000), 9_000)",
            "assert_eq!(discounted_total(/* boundary */), /* expected */)",
        );
        let summary = before_phase_stdout(
            &packet,
            "target/ripr/workflow/agent-packet.json",
            false,
            &continuation(),
        )?;
        assert!(
            summary.contains(
                "  assertion shape: assert_eq!(discounted_total(/* boundary */), /* expected */)"
            ),
            "{summary}"
        );
        assert!(
            summary.contains(
                "    (replace each /* ... */ comment with a real value from your test before using it; the expected value is what the changed code produces now)"
            ),
            "{summary}"
        );
        assert!(
            !summary.contains("assertion template"),
            "placeholder assertion must not be labelled a template:\n{summary}"
        );
        Ok(())
    }

    /// A packet the summary cannot read (no test file) still names where the
    /// packet is and how to print it, rather than an empty stdout. The
    /// trailer teaches `ripr continue` (#7879); JSON keeps the persisted
    /// `--phase after` spelling.
    #[test]
    fn unreadable_packet_points_at_the_packet_file() -> Result<(), String> {
        let packet = r#"{"packets":[{"seam_id":"x"}]}"#;
        assert_eq!(
            before_phase_stdout(packet, "p", false, &continuation())?,
            "Repair packet (JSON): p; add --json to print it here\nNext, after the test edit: ripr continue --root . --attempt repair-attempt-0123456789abcdef01234567\n"
        );
        Ok(())
    }

    /// Human before-phase stdout names the ordinary `ripr continue` route
    /// (#7879). JSON stdout keeps the persisted advanced spelling so a
    /// driver that already consumes `--phase after` is unchanged.
    #[test]
    fn ordinary_human_stdout_names_ripr_continue() -> Result<(), String> {
        let summary = before_phase_stdout(
            PACKET,
            "target/ripr/workflow/agent-packet.json",
            false,
            &continuation(),
        )?;
        assert!(
            summary.contains(
                "Next, after the test edit: ripr continue --root . --attempt repair-attempt-0123456789abcdef01234567"
            ),
            "{summary}"
        );
        assert!(
            !summary.contains("ripr agent repair"),
            "human stdout must not teach the advanced after spelling:\n{summary}"
        );

        let trust = BeforePhaseAttemptContinuation {
            next_command: format!(
                "{}{}",
                continuation().next_command,
                crate::agent::PYTHON_REPAIR_AUTHORIZATION_SUFFIX
            ),
            ..continuation()
        };
        let trust_summary = before_phase_stdout(
            PACKET,
            "target/ripr/workflow/agent-packet.json",
            false,
            &trust,
        )?;
        assert!(
            trust_summary.contains(&trust.next_command),
            "trust-bound after still names the authorization flags:\n{trust_summary}"
        );
        assert!(
            !trust_summary.contains("ripr continue --root"),
            "trust-bound after must not pretend `ripr continue` can supply authorization:\n{trust_summary}"
        );
        Ok(())
    }

    #[test]
    fn after_phase_default_stdout_leads_with_the_movement_and_names_the_artifacts() {
        let out = super::after_phase_human_stdout(
            &[
                "result for gap `s`: weak -> exposed (weakly_gripped -> strongly_gripped, improved)."
                    .to_string(),
                "next: Keep the focused test.".to_string(),
            ],
            std::path::Path::new("/repo/target/ripr/reports/agent-receipt.json"),
            std::path::Path::new("/repo/target/ripr/workflow/agent-verify.json"),
        );
        assert_eq!(
            out,
            "Result for gap `s`: weak -> exposed (weakly_gripped -> strongly_gripped, improved).\n\
             Next: Keep the focused test.\n  \
             receipt: /repo/target/ripr/reports/agent-receipt.json\n  \
             verify result (JSON): /repo/target/ripr/workflow/agent-verify.json; add --json to print the result document here\n"
        );
    }

    /// `PACKET` with one member of its first packet replaced or added.
    fn packet_with(member: &str, value: serde_json::Value) -> Result<String, String> {
        let mut document: serde_json::Value = serde_json::from_str(PACKET)
            .map_err(|error| format!("fixture packet must parse: {error}"))?;
        document
            .pointer_mut("/packets/0")
            .and_then(serde_json::Value::as_object_mut)
            .ok_or_else(|| "fixture packet must carry one packet object".to_string())?
            .insert(member.to_string(), value);
        serde_json::to_string(&document).map_err(|error| error.to_string())
    }

    fn owns_start_result(packet: &str) -> bool {
        super::before_phase_stdout_owns_start_result(packet, false, &continuation())
    }

    /// #13803: stderr may drop its copy of the start result only when the
    /// human stdout summary carries it for a scorable attempt.
    #[test]
    fn stdout_owns_the_start_result_only_for_a_human_scorable_readable_summary()
    -> Result<(), String> {
        assert!(
            owns_start_result(PACKET),
            "a readable packet on the human route owns the start result"
        );
        assert!(
            !super::before_phase_stdout_owns_start_result(PACKET, true, &continuation()),
            "--json prints the packet document, not the summary"
        );
        let ambiguous = BeforePhaseAttemptContinuation {
            baseline_ambiguous: true,
            ..continuation()
        };
        assert!(
            !super::before_phase_stdout_owns_start_result(PACKET, false, &ambiguous),
            "an ambiguous baseline keeps the stderr lines"
        );
        // Packets the stdout summary cannot read fall back to the one-line
        // pointer, which names neither the target nor the edit surface.
        assert!(!owns_start_result("not json"));
        assert!(!owns_start_result(r#"{"packets": []}"#));
        assert!(!owns_start_result(&packet_with(
            "recommended_test",
            serde_json::json!({ "name": "discounted_total_boundary_discriminator" }),
        )?));
        assert!(!owns_start_result(&packet_with(
            "seam_id",
            serde_json::json!("  "),
        )?));
        Ok(())
    }

    /// #13803 review: the summary names `recommended_test.file` while the cage
    /// binds `allowed_edit_surface[0]`; stdout owns the result only when both
    /// name the same file.
    #[test]
    fn stdout_does_not_own_the_start_result_when_the_cage_binds_another_file() -> Result<(), String>
    {
        let surface = |value: serde_json::Value| packet_with("allowed_edit_surface", value);

        let same = surface(serde_json::json!(["tests/pricing.rs"]))?;
        assert!(
            owns_start_result(&same),
            "the cage target is the summary target"
        );
        assert!(super::summary_target_is_the_cage_target(&same));

        for (label, other) in [
            (
                "another file",
                serde_json::json!(["tests/other_pricing.rs"]),
            ),
            (
                "the summary target is not first",
                serde_json::json!(["tests/other_pricing.rs", "tests/pricing.rs"]),
            ),
            ("an empty surface", serde_json::json!([])),
            ("a non-array surface", serde_json::json!("tests/pricing.rs")),
            ("a null surface", serde_json::Value::Null),
        ] {
            let packet = surface(other)?;
            // The summary itself still renders and names the recommended
            // file, so only the cage comparison can withhold ownership.
            let summary = before_phase_stdout(
                &packet,
                "target/ripr/workflow/agent-packet.json",
                false,
                &continuation(),
            )?;
            assert!(
                summary.contains("edit one test file: tests/pricing.rs"),
                "{label}: the summary must still name its target:\n{summary}"
            );
            assert!(
                !super::summary_target_is_the_cage_target(&packet),
                "{label}: the cage does not bind the summary target"
            );
            assert!(
                !owns_start_result(&packet),
                "{label}: stderr must keep its directive"
            );
        }
        Ok(())
    }

    #[test]
    fn cage_target_check_needs_a_first_packet_with_a_recommended_file() -> Result<(), String> {
        assert!(super::summary_target_is_the_cage_target(PACKET));
        assert!(!super::summary_target_is_the_cage_target("not json"));
        assert!(!super::summary_target_is_the_cage_target(
            r#"{"packets": []}"#
        ));
        assert!(!super::summary_target_is_the_cage_target(
            r#"{"packets": {}}"#
        ));
        // No recommended file and no surface: nothing to compare.
        let no_file = packet_with(
            "recommended_test",
            serde_json::json!({ "name": "discounted_total_boundary_discriminator" }),
        )?;
        assert!(!super::summary_target_is_the_cage_target(&no_file));
        Ok(())
    }
}

#[cfg(test)]
mod start_output_tests {
    use super::{AgentStartWritten, agent_start_prose_lines, render_agent_start_json};
    use std::path::PathBuf;

    fn written(next_command: Option<String>) -> AgentStartWritten {
        AgentStartWritten {
            paths: vec![
                PathBuf::from("target/ripr/workflow/workflow.json"),
                PathBuf::from("target/ripr/workflow/commands.md"),
                PathBuf::from("target/ripr/workflow/agent-brief.json"),
            ],
            next_command,
        }
    }

    #[test]
    fn agent_start_json_carries_workflow_paths_and_next_command() -> Result<(), String> {
        let rendered = render_agent_start_json(&written(Some(
            "ripr check --root . --format json > target/ripr/workflow/before.repo-exposure.json"
                .to_string(),
        )))?;
        let value: serde_json::Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("agent start JSON must parse: {err}"))?;
        assert_eq!(value["schema_version"], "0.1");
        assert_eq!(value["kind"], "agent_start");
        assert_eq!(
            value["workflow"]["workflow_manifest"],
            "target/ripr/workflow/workflow.json"
        );
        assert_eq!(
            value["workflow"]["commands_markdown"],
            "target/ripr/workflow/commands.md"
        );
        assert_eq!(
            value["workflow"]["agent_brief"],
            "target/ripr/workflow/agent-brief.json"
        );
        assert_eq!(
            value["next_command"],
            "ripr check --root . --format json > target/ripr/workflow/before.repo-exposure.json"
        );
        Ok(())
    }

    #[test]
    fn agent_start_json_next_command_is_null_when_every_input_is_present() -> Result<(), String> {
        let rendered = render_agent_start_json(&written(None))?;
        let value: serde_json::Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("agent start JSON must parse: {err}"))?;
        assert_eq!(value["next_command"], serde_json::Value::Null);
        assert!(value["workflow"]["agent_brief"].is_string());
        Ok(())
    }

    #[test]
    fn agent_start_prose_default_names_every_written_path() {
        let lines = agent_start_prose_lines(&written(Some("ripr pilot --root .".to_string())));
        assert_eq!(
            lines,
            vec![
                "Wrote target/ripr/workflow/workflow.json".to_string(),
                "Wrote target/ripr/workflow/commands.md".to_string(),
                "Wrote target/ripr/workflow/agent-brief.json".to_string(),
                "Next: ripr pilot --root .".to_string(),
            ]
        );
        let without_next = agent_start_prose_lines(&written(None));
        assert_eq!(without_next.len(), 3);
        assert!(!without_next.iter().any(|line| line.starts_with("Next:")));
    }
}

#[cfg(test)]
mod no_movement_code_tests {
    use super::no_movement_refusal_code;
    use crate::app::repair_attempt::REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET as BUDGET;
    use crate::app::task_first::{RepairRefusalCode, RepairRefusalDisposition};

    /// The refusal that spends the budget is terminal like the next call, which
    /// refuses without running; every earlier one stays retryable.
    #[test]
    fn the_budget_spending_refusal_is_terminal_and_earlier_ones_retryable() {
        for prior in 0..BUDGET - 1 {
            let code = no_movement_refusal_code(prior);
            assert_eq!(code, RepairRefusalCode::AwaitingEdit, "prior={prior}");
            assert_eq!(code.disposition(), RepairRefusalDisposition::Retryable);
        }
        let last = no_movement_refusal_code(BUDGET - 1);
        assert_eq!(last, RepairRefusalCode::RetryBudgetExhausted);
        assert_eq!(last.as_str(), "retry_budget_exhausted");
        assert_eq!(last.disposition(), RepairRefusalDisposition::Terminal);
    }
}

/// Reads and validates a caller-supplied focused test result against the
/// attempt: its id, the HEAD this phase evaluates, the selected test file and
/// (for an inline proposal) the governed module, and the file's current text.
struct ValidatedFocusedRun {
    record: crate::app::focused_run::FocusedRunRecord,
    identity: crate::app::repair_attempt::FocusedResultIdentity,
}

/// The test names an inline new-test proposal's file held when the attempt
/// began (#13203 C). `None` for any other attempt; an inline proposal without
/// a retained baseline region fails closed.
fn inline_proposal_baseline_tests(
    root: &std::path::Path,
    store: Option<&std::path::Path>,
    attempt_id: &crate::app::repair_attempt::RepairAttemptId,
    policy: &crate::edit_cage::EditCagePolicy,
) -> Result<Option<crate::app::focused_run::ProposalBaseline>, String> {
    let Some(proposal) = &policy.new_test_proposal else {
        return Ok(None);
    };
    if proposal.kind != crate::analysis::new_test_target::NewTestKind::InlineUnit {
        return Ok(None);
    }
    let baseline =
        crate::app::repair_attempt::load_edit_cage_baseline_from(root, store, attempt_id)?;
    let source = baseline.inline_test_region_source().ok_or_else(|| {
        format!(
            "attempt `{}` follows an inline proposal but retains no baseline text of `{}`; start a new attempt",
            attempt_id.as_str(),
            proposal.file
        )
    })?;
    crate::app::focused_run::baseline_test_names(&proposal.file, source).map(Some)
}

fn validate_focused_run_input(
    root: &std::path::Path,
    store: Option<&std::path::Path>,
    attempt_id: &crate::app::repair_attempt::RepairAttemptId,
    policy: &crate::edit_cage::EditCagePolicy,
    result_path: &std::path::Path,
) -> Result<ValidatedFocusedRun, String> {
    // A result saved inside the checkout is an untracked edit the cage would
    // judge, so refuse it up front rather than violate the attempt.
    if let (Ok(result), Ok(checkout)) = (result_path.canonicalize(), root.canonicalize())
        && result.starts_with(&checkout)
    {
        return Err(format!(
            "the focused test result {} is inside the checkout, where the edit cage would count it as an untracked file; save it outside the checkout (for example under the system temp directory) and pass that path",
            crate::output::path::human_path(result_path)
        ));
    }
    let raw = crate::bounded_input::read(result_path).map_err(|error| {
        format!(
            "read the focused test result {} failed: {error}",
            crate::output::path::human_path(result_path)
        )
    })?;
    let head = crate::agent::artifact::current_git_head(root)?;
    let file = policy.selected_target.path();
    let source = crate::bounded_input::read_to_string(root.join(file))
        .map_err(|error| format!("read the selected test file `{file}` failed: {error}"))?;
    let baseline =
        crate::app::repair_attempt::load_edit_cage_baseline_from(root, store, attempt_id)?;
    let inline_module = if policy.inline_test_module_target {
        Some(
            baseline
                .inline_test_module_name()
                .ok_or("the attempt retains no inline test module for its selected target")?,
        )
    } else {
        None
    };
    let record = crate::app::focused_run::validate_focused_run(
        &raw,
        &crate::app::focused_run::FocusedRunScope {
            attempt_id: attempt_id.as_str(),
            head: &head,
            file,
            file_source: &source,
            inline_module,
            baseline_source: crate::app::focused_run::edit_coverage::baseline_source(
                root, &baseline, file,
            )
            .as_deref(),
        },
    )?;
    let rendered = String::from_utf8(record.render()?)
        .map_err(|error| format!("focused test result is not UTF-8: {error}"))?;
    Ok(ValidatedFocusedRun {
        record,
        identity: crate::app::repair_attempt::FocusedResultIdentity {
            head,
            file: file.to_string(),
            worktree_digest: crate::edit_cage::inline_test_region::digest_bytes(source.as_bytes()),
            record: rendered,
        },
    })
}
