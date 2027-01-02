//! Dispatch for `ripr agent`.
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
    config_load_refusal, ensure_command_root, ensure_command_root_noted,
    load_root_input_and_config, refuse_json_envelope, refuse_json_envelope_checked,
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
    ensure_command_root_noted(&options.root, "agent start")?;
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

    prepare_agent_brief_workflow_dir(&input.root, &mut selection);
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

/// `agent brief --out` must not replace the patch or a file that scopes the
/// brief. Each input is anchored the way the brief reads it.
fn refuse_brief_out_naming_input(options: &AgentBriefOptions) -> Result<(), String> {
    let Some(out) = &options.out else {
        return Ok(());
    };
    let out = resolve_agent_document_out_path(&options.root, out)?;
    let (flag, inputs) = match &options.working_set {
        // A patch that cannot be read is named by the brief's own refusal.
        crate::cli::agent::AgentBriefWorkingSet::Diff(diff) => (
            "--diff",
            crate::cli::commands_agent_support::validate_agent_brief_diff_path(&options.root, diff)
                .into_iter()
                .collect(),
        ),
        crate::cli::agent::AgentBriefWorkingSet::Files(files) => (
            "--files",
            files
                .iter()
                .map(|file| resolve_agent_document_out_path(&options.root, file))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        _ => return Ok(()),
    };
    inputs.iter().try_for_each(|input| {
        super::refuse_output_naming_input(
            "agent brief",
            &[("--out", &out)],
            &[(flag, Some(input.as_path()))],
        )
    })
}

fn run_agent_brief(options: AgentBriefOptions) -> Result<(), String> {
    let json = options.json;
    let rendered = refuse_brief_out_naming_input(&options)
        .map_err(CoreError::from)
        .and_then(|()| render_agent_brief(&options));
    match rendered {
        Ok(rendered) => write_agent_document(
            &options.root,
            options.out.as_deref(),
            &format!("{rendered}\n"),
        ),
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
    let policy = AgentBriefPolicy::from_config(&config);
    // #17504: a diff, base or file working set is answered from the
    // diff-scoped inventory, the route review-comments uses (#12940). The
    // complete inventory classified every seam in the repository (36 of 41 s
    // on tokio) and was cut at the repo seam limit before scoping, so a
    // changed file past the cut read as unmatched. It stays the route for an
    // explicit seam id and for the repo-wide fallback when nothing in scope
    // is visible.
    let scoped = if working_set.seam_id.is_none() && !working_set.files.is_empty() {
        let mut builder =
            app::agent_brief::BoundedAgentBrief::new(&working_set, options.max_seams, policy)
                .map_err(CoreError::from)?;
        let changed_owner_names = working_set
            .changed_owners
            .iter()
            .map(|owner| owner.owner.clone())
            .collect::<Vec<_>>();
        let inventory = analysis::inventory_diff_scoped_streamed_seams_at_with_config(
            &input.root,
            &config,
            &working_set.files,
            &changed_owner_names,
            &mut builder,
        )
        .map_err(CoreError::from)?;
        builder
            .matched_scope()
            .then_some((builder, inventory.unevaluated_seams))
    } else {
        None
    };
    let complete;
    let mut selection = match &scoped {
        Some((builder, unevaluated)) => {
            let mut selection = builder.selection().map_err(CoreError::from)?;
            note_unevaluated_agent_brief_seams(&mut selection, *unevaluated);
            selection
        }
        None => {
            complete = analysis::inventory_classified_seams_at_with_config(&input.root, &config)
                .map_err(CoreError::from)?
                .0;
            select_agent_brief_seams(&complete, &working_set, options.max_seams, policy)
        }
    };
    route_preview_only_empty_brief(&input.root, &config, &working_set, &mut selection);
    add_agent_brief_provenance_warning(&input.root, &mut selection);
    crate::app::agent_brief::attach_agent_brief_arm_results(&input.root, &mut selection);
    prepare_agent_brief_workflow_dir(&input.root, &mut selection);
    let render = if options.line_ranges {
        output::agent_brief::render_agent_brief_line_ranges_json
    } else {
        output::agent_brief::render_agent_brief_json
    };
    render(&input.root, &input.mode, &config, &working_set, &selection).map_err(CoreError::from)
}

/// A scoped brief whose changed lines and changed owners already filled the
/// cap leaves the other scoped seams unevaluated (#12940), so the cap count
/// covers only evaluated seams: it is a floor, and the brief says how many
/// were skipped instead of implying they were looked at.
fn note_unevaluated_agent_brief_seams(selection: &mut AgentBriefSelection<'_>, unevaluated: usize) {
    if unevaluated == 0 {
        return;
    }
    for warning in &mut selection.warnings {
        if warning.ends_with("omitted by the brief cap") {
            *warning = format!("at least {warning}");
        }
    }
    let (noun, verb) = if unevaluated == 1 {
        ("seam", "was")
    } else {
        ("seams", "were")
    };
    selection.warnings.push(format!(
        "{unevaluated} scoped {noun} outside changed lines and changed owner functions {verb} \
         not evaluated: seams on changed lines and in changed owners already filled all {} \
         brief slots",
        selection.returned
    ));
}

/// #13791: an empty brief over a scope whose changed code is TypeScript or
/// Python preview only says so in one line and names the route that works,
/// instead of "under the current config", which implies a config change
/// would help. The seam inventory is Rust-only, so none would. Only the
/// empty-scope warning is replaced; a brief that shows seams, or a scope
/// with Rust or other changed code, keeps its wording. The #13571 sibling
/// branch below covers the opposite case — Python code whose adapter is
/// disabled in config — where enabling it requires a Python-capable build.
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
    // other direction: Python needs to be enabled in a capable binary, and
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
        let build_step = crate::domain::LanguageId::Python
            .unavailable_adapter_notice()
            .map(|notice| format!("{notice} Then "))
            .unwrap_or_default();
        *warning = format!(
            "No seams matched the requested scope (source: {}): the changed code is Python, but Python is not enabled in ripr.toml [languages], so ripr did not analyze it; {build_step}add \"python\" to `[languages] enabled` in ripr.toml, then run `{}` {}.",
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

/// Create the directory the brief's `next` redirects write into, so each
/// printed command can be pasted first in a fresh checkout as one plain
/// command: no shell's redirect creates parent directories, and a `mkdir -p
/// &&` prefix does not run on cmd.exe or Windows PowerShell (#20656). A brief
/// with no seam prints no commands and creates nothing. A directory that
/// cannot be created, or that a link would place outside the root, is a brief
/// warning and not a refusal.
fn prepare_agent_brief_workflow_dir(root: &Path, selection: &mut AgentBriefSelection<'_>) {
    if selection.top_seams.is_empty() {
        return;
    }
    let artifact = Path::new(crate::agent::loop_commands::WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT);
    let Some(relative) = artifact.parent() else {
        return;
    };
    let dir = root.join(relative);
    // An existing directory needs nothing created, whatever its path
    // resolves through: the printed redirects already work.
    if dir.is_dir() {
        return;
    }
    let created = crate::atomic_file::ensure_path_within_root(
        root,
        &dir,
        "the agent brief workflow directory",
    )
    .and_then(|()| std::fs::create_dir_all(&dir).map_err(|error| error.to_string()));
    if let Err(error) = created {
        selection.warnings.push(format!(
            "could not create target/ripr/workflow under the analyzed root: {error}. Create that directory before running the `next` commands that redirect into it."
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
    // The ledger is read as typed; `--out` is anchored to the root.
    let guard = match &options.out {
        Some(out) => resolve_agent_document_out_path(&options.root, out).and_then(|out| {
            super::refuse_output_naming_input(
                "agent packet",
                &[("--out", &out)],
                &[("--gap-ledger", options.gap_ledger.as_deref())],
            )
        }),
        None => Ok(()),
    };
    let rendered = guard
        .map_err(CoreError::from)
        .and_then(|()| render_agent_packet(&options));
    match rendered {
        Ok(rendered) => write_agent_document(&options.root, options.out.as_deref(), &rendered)
            .map_err(CommandError::Failure),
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
            // A static_unknown finding or gap ID is current but never gains a
            // seam, so every surface names that terminal state and the
            // inspection route instead of calling the ID stale (#17156).
            if let Some(hint) = crate::app::task_first::static_unknown_repair_hint(seam_id) {
                let state = match surface {
                    SeamIdSurface::Repair => "cannot start a repair",
                    SeamIdSurface::Card | SeamIdSurface::Packet => "names no seam",
                };
                return Err(SeamIdTranslateError::Refused(format!(
                    "{label} --seam-id `{seam_id}` {state}: {hint}"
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
            } else if seam_id.starts_with("gap:") {
                // #16355: a `gap:` value is the canonical gap ID shape, so the
                // reader likely copied it from `ripr check --format json` or a
                // log. Say which spellings this flag takes instead of only
                // pointing at another listing. The explanation stays outside
                // backticks so `RefusalRemedy::from_prose` keeps the pilot
                // listing as the one instructed step.
                format!(
                    "{label} --seam-id `{seam_id}` names no current seam in the selected root; a canonical gap ID maps to no seam when it is stale, was not printed by ripr check --format json for this root, or names a finding without a repair seam (such as static_unknown). This flag takes the bare repair ID that ripr pilot prints after gap, a current canonical gap ID, or a file:line location; run {list}"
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
    if let Some(out) = &options.out {
        // `--out` can now replace a file, so it must not replace the evidence
        // it compares. Both sides are anchored the way they are read.
        let out = resolve_agent_document_out_path(&options.root, out)?;
        let before = resolve_agent_document_out_path(&options.root, &options.before)?;
        let after = resolve_agent_document_out_path(&options.root, &options.after)?;
        super::refuse_output_naming_input(
            "agent verify",
            &[("--out", &out)],
            &[("--before", Some(&before)), ("--after", Some(&after))],
        )?;
    }
    let rendered = render_agent_verify(&options)?;
    write_agent_document(&options.root, options.out.as_deref(), &rendered)?;
    Ok(())
}

/// Deliberate named refusals from `render_agent_verify`; exit mapping reads
/// this type, not message prefixes (#12102). The no-movement refusal is
/// classified from the producer's typed `AgentVerifyMovementError`, input drift
/// from `ComparablePairError` and gap-binding from `GapClosureError` (#14021),
/// so a reworded rendering can no longer flip any refusal class.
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

pub(super) fn classify_incomparable_pair_error(
    error: crate::agent::artifact::ComparablePairError,
) -> AgentVerifyError {
    use crate::agent::artifact::ComparablePairError;
    match error {
        ComparablePairError::InputDrift => AgentVerifyError::Refusal {
            kind: AgentVerifyRefusalKind::InputDrift,
            message: AGENT_VERIFY_INPUT_DRIFT_ERROR.to_string(),
        },
        reason @ (ComparablePairError::ScopeMismatch { .. } | ComparablePairError::Other(_)) => {
            AgentVerifyError::Operational(format!(
                "agent verify artifacts are incomparable: {reason}"
            ))
        }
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

pub(super) fn classify_gap_binding_error(
    error: crate::agent::artifact::GapClosureError,
) -> AgentVerifyError {
    use crate::agent::artifact::GapClosureError;
    match error {
        GapClosureError::Binding(message) => AgentVerifyError::Refusal {
            kind: AgentVerifyRefusalKind::GapBinding,
            message,
        },
        GapClosureError::Operational(message) => AgentVerifyError::Operational(message),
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
    ensure_command_root_noted(&options.root, "agent receipt")?;

    let verify_path = validate_agent_receipt_verify_path(&options.root, &options.verify_json)?;
    // Keep the bytes as written: the receipt's provenance hashes the file,
    // and the focused-finish custody check compares against those bytes.
    // Only the parse reads them decoded, so a PowerShell 5.1 redirect
    // (UTF-16 or a UTF-8 mark) parses as the UTF-8 file (#15936).
    let (verify_bytes, verify_json) = crate::bounded_input::read_regular_artifact_bytes_and_text(
        &verify_path,
    )
    .map_err(|err| {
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
    write_agent_document(&options.root, options.out.as_deref(), &rendered)?;
    Ok(())
}

/// Deliver one agent-loop document: to `--out`, creating its directory, or to
/// stdout. A shell redirect cannot create the directory, so a command that is
/// printed to be pasted names `--out` instead (#20525).
fn write_agent_document(root: &Path, out: Option<&Path>, document: &str) -> Result<(), String> {
    match out {
        Some(path) => {
            let path = resolve_agent_document_out_path(root, path)?;
            super::write_text_file(&path, document)
        }
        None => {
            print!("{document}");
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

/// Anchor a relative `--out` of an agent-loop document at the resolved
/// `--root` (issue #3967): the product renders `--out` relative next to an absolute
/// `--root`, so resolving it at the paste-site process CWD wrote genuine
/// receipts outside the selected root. An absolute `--out` passes through;
/// a relative one joins `--root`, resolved against the process working
/// directory exactly as `--root` itself resolves (mirrors the input-side
/// `validate_agent_receipt_artifact_path` root join and the #3872 redirect
/// anchor rule). Sibling `--out` surfaces keep their own contracts.
fn resolve_agent_document_out_path(root: &Path, out: &Path) -> Result<PathBuf, String> {
    if out.is_absolute() {
        return Ok(out.to_path_buf());
    }
    let base = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|err| {
                format!(
                    "resolve --out root failed: {err}; pass an --out path whose directory exists"
                )
            })?
            .join(root)
    };
    Ok(base.join(out))
}

/// Shared with the task-first `ripr status` façade (#6305): both spellings
/// build and render the same status services.
pub(in crate::cli) fn run_agent_status(options: AgentStatusOptions) -> Result<(), String> {
    ensure_command_root_noted(&options.root, "agent status")?;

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
        let matches_default = if dir.is_absolute() && options.root.is_relative() {
            let cwd = std::env::current_dir()
                .map_err(|err| format!(
                    "read the current directory to resolve agent status --root failed: {err}; pass an absolute --root, or run from an existing directory"
                ))?;
            // The root exists, but the workflow directory need not. Anchor
            // the root without collapsing a symlink followed by `..`.
            let expected = crate::agent::loop_commands::clean_bound_path(&cwd.join(&default_dir));
            // A mixed spelling is new acceptance. Only cancel `..` in the
            // supplied absolute path if it actually pops a directory.
            crate::agent::loop_commands::lexically_clean(dir) == expected
                && dir.ancestors().filter(|p| p.ends_with("..")).all(|p| {
                    p.parent().is_some_and(|popped| {
                        popped.symlink_metadata().is_ok_and(|entry| entry.is_dir())
                    })
                })
        } else {
            crate::agent::loop_commands::lexically_clean(&requested)
                == crate::agent::loop_commands::lexically_clean(&default_dir)
        };
        if !matches_default {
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
        print!(
            "{}",
            crate::app::printed_names::keep_listed_names_on_one_line(&options.root, rendered)
        );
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
        print!(
            "{}",
            crate::app::printed_names::keep_listed_names_on_one_line(&options.root, rendered)
        );
    }
    Ok(())
}

fn run_agent_review_summary(options: AgentReviewSummaryOptions) -> Result<(), String> {
    ensure_command_root_noted(&options.root, "agent review-summary")?;

    let report =
        app::agent_review_summary::build_agent_review_summary_report(&options.root, &options.root);
    if options.json {
        let rendered = app::agent_review_summary::render_agent_review_summary_json(&report)?;
        print!("{rendered}");
    } else {
        let rendered = app::agent_review_summary::render_agent_review_summary_markdown(&report);
        print!(
            "{}",
            crate::app::printed_names::keep_listed_names_on_one_line(&options.root, rendered)
        );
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
        if let Err(error) = ensure_command_root_noted(&options.root, "agent repair --phase after") {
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
            eprintln!("ripr: {}", crate::output::path::prose_path_text(line));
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
                "open {} failed: {detail}; check the path exists and you can read it, then rerun",
                path.display(),
                detail = crate::bounded_input::read_failure_detail(&error)
            ));
        }
    };
    let before = file.metadata().map_err(|error| {
        format!(
            "inspect {} failed: {detail}; check the path exists and you can read it, then rerun",
            path.display(),
            detail = crate::bounded_input::read_failure_detail(&error)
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
                "read {} failed: {detail}; check the path exists and you can read it, then rerun",
                path.display(),
                detail = crate::bounded_input::read_failure_detail(&error)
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
                        "inspect {} failed: {detail}; check the path exists and you can read it, then rerun",
                        path.display(),
                        detail = crate::bounded_input::read_failure_detail(&error)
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
        // One narrated line is one row, on the terminal and in the recorded
        // narration that `ripr agent status` reprints: a changed path in it
        // cannot start another.
        let line = crate::output::path::prose_path_text(&self.without_refused_start(line));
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
            ensure_command_root_noted(&root, "agent repair --phase before")?;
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
            // The task-first facade carries an automatic-selection base here;
            // when that base is unreadable the facade has already fallen back
            // to an honestly unscoped repository selection. Strict validation
            // is only for the explicit `agent repair --gap-id` comparison.
            if !facade_start && let Some(base) = base.as_deref() {
                crate::analysis::resolve_effective_base(&before_input.root, Some(base), None)
                    .map_err(|error| {
                        format!(
                            "agent repair --base `{base}` cannot be used for the seam admission comparison: {error}. No repair attempt was started. Pass a Git ref that exists in this repository to `--base` (or omit `--base` for a Rust gap id) and rerun `ripr agent repair`."
                        )
                    })?;
            }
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
            ensure_command_root_noted(&root, "agent repair --phase after")?;
            // Internal artifact paths are passed to consumers that resolve
            // relative paths against the root. Anchor the root once so a
            // caller's relative spelling is not applied a second time.
            let caller_root = root.clone();
            let root = root.canonicalize().map_err(|error| {
                format!(
                    "agent repair root {} cannot be resolved ({detail}); pass an existing directory as --root",
                    root.display(),
                    detail = crate::bounded_input::read_failure_detail(&error)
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
                            let packet_bytes = crate::bounded_input::read_regular_bytes(
                                &packet_path,
                            )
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
                out: None,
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
                                    RefusedEdit::Judged,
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
                                    RefusedEdit::NoneMade,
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
            let after_tail = |refusal: &mut AfterPhaseRefusalContext| -> Result<_, String> {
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

                let restart = open_attempt_end(&status_report, attempt.attempt_id.as_str(), &root);
                Ok((status_rendered, restart))
            };
            let (status_rendered, restart) = match after_tail(&mut *refusal) {
                Ok(finish) => finish,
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
            // #23045: a gap-bound closure is already check's own reading.
            let ask_check = gap_lines.is_empty();
            let mut summary_lines = gap_lines;
            // #14079: a finish that recorded the caller's focused result
            // reports it on the test-run line, not "none recorded".
            let reported_run = focused_run.as_ref().map(|run| run.record.reported());
            summary_lines.extend(repair_after_summary_lines(
                &receipt_path,
                reported_run.as_ref(),
                restart.as_ref(),
            ));
            if ask_check
                && let Some(line) =
                    super::agent_finish_check_reading::finish_line(&root, &receipt_path)
            {
                insert_after_result(&mut summary_lines, line);
            }
            // #17731: repeat the packet's test command under the next step.
            summary_lines.extend(super::agent_finish_verify_command::finish_line(
                &root,
                &receipt_path,
                reported_run.is_some(),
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
            ensure_command_root_noted(&root, "agent repair --phase verify")?;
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
            let rendered =
                crate::bounded_input::read_regular_input(&receipt_path).map_err(|error| {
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
        report.portable_workspace_identity.as_deref(),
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

/// An attempt that just finished with its gap still open (#17339): the
/// attempt is terminal, so the next step is either the restart status admits
/// or, when the shared repair gate withholds it, the by-hand route.
#[derive(Debug)]
pub(super) struct OpenAttemptEnd {
    /// The admitted restart; `None` when the repair gate withholds a start.
    restart: Option<String>,
    /// The shell-quoted root the by-hand recheck names.
    root_arg: String,
    /// The shell-quoted recorded diff base of a gap-bound attempt, which the
    /// by-hand recheck names when known instead of a placeholder.
    base_arg: Option<String>,
}

/// Read status's disposition for the attempt that just finished: `Some` only
/// when status reads its gap as open, with the same admitted restart status
/// prints (or none when the gate withholds it). An open attempt with neither
/// a restart nor a gate-withheld start is not read as withheld.
fn open_attempt_end(
    report: &app::agent_status::AgentStatusReport,
    attempt_id: &str,
    root: &Path,
) -> Option<OpenAttemptEnd> {
    let attempt = report
        .repair_attempts
        .iter()
        .find(|attempt| attempt.attempt_id == attempt_id && attempt.disposition == "gap_open")?;
    let restart = if attempt.start_withheld {
        None
    } else {
        Some(attempt.command.clone()?)
    };
    Some(OpenAttemptEnd {
        restart,
        root_arg: crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
            &root.to_string_lossy(),
        )),
        base_arg: attempt
            .gap_base
            .as_deref()
            .map(crate::agent::loop_commands::shell_arg),
    })
}

/// Narration for the repair after phase: the receipt's summary, or a line
/// naming the receipt that could not be read so the gap is visible rather
/// than silently empty.
fn repair_after_summary_lines(
    receipt_path: &Path,
    reported_run: Option<&crate::output::agent_receipt::ReportedTestRun>,
    ended: Option<&OpenAttemptEnd>,
) -> Vec<String> {
    match crate::bounded_input::read_regular_input(receipt_path) {
        Ok(receipt) => repair_receipt_summary_lines(&receipt, reported_run, ended),
        Err(error) => vec![format!(
            "could not read {} to summarize the result: {error}",
            crate::output::path::human_path(receipt_path)
        )],
    }
}

/// Puts `line` right under the movement line, which is the first one, so the
/// two are read together (#23045).
fn insert_after_result(lines: &mut Vec<String>, line: String) {
    let at = lines.len().min(1);
    lines.insert(at, line);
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
        "{} {} not tracked by Git when the repair started. If {} a file you redirected ripr output into (for example `> packet.json` or `2> before.err`), it counts as an edit and fails the repair: delete it, and redirect stdout and stderr outside the checkout for both phases (the first step already writes the packet to {packet}).",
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
        return repair_after_no_movement_lines(
            root,
            store,
            attempt,
            policy,
            prior_refusals,
            RefusedEdit::Judged,
        );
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

/// Whether the after phase that was refused had an edit to judge (#15266).
/// A refusal with nothing changed since the before phase still counts toward
/// the retry budget, but its narration must not speak of edits that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefusedEdit {
    /// The repository is exactly as the before phase left it.
    NoneMade,
    /// An edit or a supplied result was judged and refused.
    Judged,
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
    refused: RefusedEdit,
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
            match refused {
                RefusedEdit::Judged => format!(
                    "to recover: set the failed edits aside, then start a new attempt with `{restart}` while the gap still exists."
                ),
                RefusedEdit::NoneMade => format!(
                    "to recover: the repository is as the before phase left it, so there is nothing to set aside; start a new attempt with `{restart}` while the gap still exists, and make the test edit before running its after phase."
                ),
            },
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
        lines.push(match refused {
            RefusedEdit::Judged => format!(
                "this is after-phase refusal {this_refusal} of the {budget}-refusal retry budget for this attempt: earlier edits did not move the gap, so the discriminator may be wrong. Re-read the recorded refusals in the attempt manifest and the selected seam before editing again; at refusal {budget} the after phase stops and requires a new attempt."
            ),
            RefusedEdit::NoneMade => format!(
                "this is after-phase refusal {this_refusal} of the {budget}-refusal retry budget for this attempt, and the repository is as the before phase left it: an after phase run without a test edit in place still counts. Make the edit first; at refusal {budget} the after phase stops and requires a new attempt."
            ),
        });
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

    ensure_command_root_noted(root, "agent repair --phase before")?;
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
            // #19533: a gap the shared validator declines is a typed
            // not-started refusal (exit 3, `cli_refusal` under `--json`), the
            // same answer `ripr repair` gives for a seam that is not
            // repair-eligible. It is typed rather than `start_refused`, which
            // would map back to the operational exit 2 on this spelling.
            let reason = crate::app::gap_bound_repair::plain_not_ready_reason(&reason);
            refusal.typed = true;
            refusal.code = Some(crate::app::task_first::RepairRefusalCode::SeamNotRepairEligible);
            // Python check output prints the gap and test node as its
            // manual route, and a verify command only when it has one;
            // TypeScript prints a Next step. Each message is one literal so
            // the refusal floor test reads its next step.
            let message = if python {
                format!(
                    "agent repair --gap-id `{gap_id}`: the repair packet is not ready: {reason}. The gap and test node `ripr check` prints remain the manual route; use the verify command it printed, and if it printed none (`no verified command`), select and run a project test yourself; no repair attempt was started."
                )
            } else {
                format!(
                    "agent repair --gap-id `{gap_id}`: the repair packet is not ready: {reason}. `ripr check` offers no repair start for this finding: add or strengthen the test by hand from the finding's Next step, then rerun `ripr check`; no repair attempt was started."
                )
            };
            crate::cli::usage_refusal::note_typed_refusal(
                crate::app::task_first::RepairRefusalCode::SeamNotRepairEligible,
                &message,
            );
            return Err(message);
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
    // #11458: policy-free dirty-premise preflight, mirroring the seam arm:
    // refuse an obviously production dirty file before the packet; any doubt
    // falls through to the exact policy check below. #16958: this runs only
    // after the gap lookup and analysis-completeness refusals, so a gap that
    // can never start reports its own not-ready reason instead of a
    // "commit your source changes first" hold that a commit cannot satisfy.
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
        open_attempt_end(&status, manifest.repair_attempt_id.as_str(), root).as_ref(),
    ));
    if verify_doc.get("bound_gap").is_none()
        && let Some(line) = super::agent_finish_check_reading::finish_line(root, &receipt_path)
    {
        insert_after_result(&mut summary, line);
    }
    summary.extend(super::agent_finish_verify_command::finish_line(
        root,
        &receipt_path,
        reported_run.is_some(),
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
    // A Python or TypeScript gap packet carries one `missing_discriminator`
    // string instead of the Rust seam packet's list, so the start names the
    // missing check on either route instead of only in `ripr check`.
    if let Some(missing) =
        text("/missing_discriminators/0/value").or_else(|| text("/missing_discriminator"))
    {
        // Repository text: one packet value prints as one screen line.
        let missing = crate::terminal_text::single_line(missing);
        lines.push(format!("  missing discriminator: {missing}"));
    }
    let inline_module_target =
        !declared_cargo_test_target && !crate::analysis::is_test_surface_path(test_file);
    // #7204: an unscorable attempt's summary may not hand out an unqualified
    // edit instruction; it names the target and defers to the baseline
    // warning instead.
    if edit_directive {
        match text("/recommended_test/name") {
            Some(name) if crate::cli::existing_python_repair_test(item).is_some() => lines.push(format!(
                "  strengthen the existing test `{name}` in {test_file} by adding the assertion inside its body."
            )),
            // #5210: a production file is routed only as its inline test module,
            // where the cage admits nothing but newly inserted test functions.
            Some(name) if inline_module_target => lines.push(format!(
                "  add one new test function (suggested `{name}`) inside the existing `#[cfg(test)]` module of {test_file}; leave production code, the module declaration, and existing tests unchanged"
            )),
            None if inline_module_target => lines.push(format!(
                "  add one new test function inside the existing `#[cfg(test)]` module of {test_file}; leave production code, the module declaration, and existing tests unchanged"
            )),
            // #17030: a Rust test-file target is caged as a pure insertion of
            // new test functions (#8710), like the inline module above.
            Some(name) if test_file.ends_with(".rs") => lines.push(format!(
                "  add one new test function (suggested `{name}`) to {test_file}; leave production code and existing tests unchanged"
            )),
            None if test_file.ends_with(".rs") => lines.push(format!(
                "  add one new test function to {test_file}; leave production code and existing tests unchanged"
            )),
            Some(name) => lines.push(format!(
                "  edit one test file: {test_file} (suggested test `{name}`); leave production code unchanged"
            )),
            // #22006: the packet names no test to edit, only the one beside
            // which the new test goes.
            None if text("/language") == Some("python")
                && text("/repair_route/related_test").is_some() =>
            {
                let beside = crate::terminal_text::single_line(
                    text("/repair_route/related_test").unwrap_or_default(),
                );
                lines.push(format!(
                    "  add one new test beside `{beside}` in {test_file}; leave production code and existing tests unchanged"
                ));
            }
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
    // A TypeScript gap packet's `assertion_shape` is its suggested assertion
    // as text. The Rust seam packet's is an object, which `text` skips. The
    // Python existing-test route's is prose that offers a parametrize
    // decorator, which contradicts "inside its body", so it stays with the
    // missing discriminator above, as `ripr check` words it.
    let gap_assertion = || {
        if crate::cli::existing_python_repair_test(item).is_some() {
            None
        } else {
            text("/assertion_shape")
        }
    };
    if let Some(assertion) = text("/suggested_assertions/0").or_else(gap_assertion) {
        lines.push(format!(
            "  assertion shape: {}",
            crate::terminal_text::single_line(assertion)
        ));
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
    // One entry is one screen line: a path or expression from the packet
    // cannot start another.
    let lines: Vec<String> = lines
        .iter()
        .map(|line| crate::output::path::prose_path_text(line))
        .collect();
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
    ended: Option<&OpenAttemptEnd>,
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
    // #23777: a receipt from a seam-file pair says what was compared, so the
    // result above is never read as a statement about the whole repository.
    if let Some(statement) = crate::output::agent_receipt::snapshot_scope_statement(&value) {
        lines.push(format!("scope: {statement}"));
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
    // The attempt is terminal, so the receipt's own `rerun agent verify`
    // (the advanced verify flow's step) cannot run from here (#17339).
    if let Some(ended) = ended
        && text("/status") == Some(crate::output::agent_receipt::AGENT_RECEIPT_STATUS_ADVISORY)
        && text("/provenance/movement") == Some("unchanged")
        && let Some(target) = text("/test_changed")
    {
        if let Some(note) = text("/seam/guidance_note") {
            lines.push(crate::terminal_text::single_line(note));
        }
        let target = crate::terminal_text::single_line(target);
        match ended.restart.as_deref() {
            Some(restart) => {
                lines.push(format!(
                    "next: this attempt has ended. If `{target}` has uncommitted changes, stash only that file so it matches HEAD (use --include-untracked for a new file). Start a new attempt for the same gap with the command below. Restore any stashed edit, add a focused test that asserts the changed behavior, then run the new attempt's printed command."
                ));
                lines.push(format!("restart: {restart}"));
                if let Some(variant) = crate::output::markdown::powershell_text_variant(restart) {
                    lines.push(format!("restart (PowerShell): {variant}"));
                }
            }
            // The shared repair gate withholds a new attempt, so neither a
            // restart nor another `ripr continue` is offered; the gap stays
            // open and the remaining work is by hand.
            None => lines.push(format!(
                "next: this attempt has ended with the gap still open, and ripr offers no new repair attempt for it, so `ripr continue` has nothing left to run. By hand, make the test you added in `{target}` assert the exact value the change is meant to produce at the changed input (if the code produces something else, report it instead of asserting it), then rerun `ripr check --root {} --base {}` to re-read the gap; `ripr status --root {}` says why no new attempt is offered.",
                ended.root_arg,
                ended
                    .base_arg
                    .as_deref()
                    .unwrap_or("<commit before your source change>"),
                ended.root_arg
            )),
        }
    } else if text("/status").is_some()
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
#[path = "agent_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "agent_repair_summary_tests.rs"]
mod repair_summary_tests;

#[cfg(test)]
#[path = "agent_before_phase_stdout_tests.rs"]
mod before_phase_stdout_tests;

#[cfg(test)]
#[path = "agent_start_output_tests.rs"]
mod start_output_tests;

#[cfg(test)]
#[path = "agent_no_movement_code_tests.rs"]
mod no_movement_code_tests;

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
    let raw = crate::bounded_input::read_regular_bytes(result_path).map_err(|error| {
        format!(
            "read the focused test result {} failed: {error}",
            crate::output::path::human_path(result_path)
        )
    })?;
    let head = crate::agent::artifact::current_git_head(root)?;
    let file = policy.selected_target.path();
    // The selected test file is a checkout path the attempt chose, not a
    // user-named input, and the edit cage reads it with `open`; keep that
    // reader so the gate and the cage judge the same file (#19542).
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
