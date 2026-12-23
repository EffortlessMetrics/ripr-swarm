use crate::analysis;
use crate::app::{self, CheckInput, Mode, OutputFormat};
use crate::cli::help;
use crate::cli::parse::{
    base_with_diff_conflict_error, disclose_attached_terminal_stdin_read, expect_path_value,
    expect_value, parse_mode, reconcile_root,
};
use crate::cli::suggest::{unknown_argument, unknown_value};
#[cfg(test)]
use crate::config::CONFIG_FILE_NAME;
use crate::config::{CheckInputExplicit, RiprConfig, apply_to_check_input, load_for_root};
use crate::output;
use std::path::{Path, PathBuf};

use crate::cli::commands_options::*;
use crate::cli::commands_timestamps::generated_at_unix_ms;

/// Missing-required-input refusals (#14076). Each names where the value comes
/// from, so the reader is not left at "requires X". The exact text is pinned
/// by `tests/cli_error_message_snapshots.rs`.
const PR_LEDGER_JSONL_COLLISION: &str = "pr-ledger record --out-jsonl must not be the same path as --out, --out-md, or an evidence input";
const ZERO_STATUS_REQUIRES_DELTA: &str = "zero status requires --delta <path>; pass the baseline debt delta JSON that `ripr baseline diff` writes, for example `--delta target/ripr/reports/baseline-debt-delta.json`";
const CALIBRATE_REQUIRES_MUTANTS_JSON: &str = "calibrate cargo-mutants requires --mutants-json <path>; run `cargo mutants` first, then pass its `mutants.out` directory or `mutants.out/outcomes.json`";
const CALIBRATE_REQUIRES_REPO_EXPOSURE_JSON: &str = "calibrate cargo-mutants requires --repo-exposure-json <path>; capture one with `ripr check --format repo-exposure-json > repo-exposure.json`, then pass `--repo-exposure-json repo-exposure.json`";
const PR_LEDGER_REQUIRES_PR_NUMBER: &str = "pr-ledger record requires --pr-number <value>; pass the pull request number or a local identifier, for example `--pr-number 123`";
const PR_LEDGER_REQUIRES_BASE: &str = "pr-ledger record requires --base <revision>; pass the pull request's base commit, for example `--base origin/main`";
const PR_LEDGER_REQUIRES_HEAD: &str = "pr-ledger record requires --head <revision>; pass the pull request's head commit, for example `--head HEAD`";
const PR_REVIEW_FRONT_PANEL_REQUIRES_INPUT: &str = "pr-review front-panel requires at least one explicit artifact input; pass one, for example `--pr-guidance target/ripr/review/comments.json` (run `ripr help pr-review` for the list)";

#[path = "commands/agent.rs"]
mod agent;
#[path = "commands/agent_card.rs"]
pub(crate) mod agent_card;
#[path = "commands/agent_dispatch.rs"]
mod agent_dispatch;
#[path = "commands/agent_finish_verify_command.rs"]
mod agent_finish_verify_command;
#[path = "commands/agent_gap_packet.rs"]
mod agent_gap_packet;
#[path = "commands/agent_stub.rs"]
pub(crate) mod agent_stub;
#[path = "commands/cache.rs"]
mod cache_command;
#[path = "commands/config.rs"]
mod config_command;
#[path = "commands/context.rs"]
mod context;
#[path = "commands/feedback.rs"]
mod feedback_command;
#[path = "commands/kani_report.rs"]
mod kani_report;
#[path = "commands/lsp.rs"]
mod lsp;
pub(super) use lsp::lsp;
#[path = "commands/policy.rs"]
mod policy_commands;
#[path = "commands/receipt.rs"]
mod receipt_command;
#[path = "commands/swarm/mod.rs"]
mod swarm_command;
#[path = "commands/task_first.rs"]
mod task_first;

pub(super) use agent::{
    SeamIdSurface, SeamIdTranslateError, agent, before_phase_stdout,
    before_phase_stdout_owns_start_result, resolve_agent_repair_root,
    run_before_repair_with_identity, translate_agent_repair_seam_id, translate_seam_id_for,
};
pub(super) use context::context;
// Flag-documenting help bodies live beside their parsers so `cli::help`
// suggestions mine the same text `--help` prints.
pub(super) use feedback_command::{FEEDBACK_EXPORT_HELP, FEEDBACK_RECORD_HELP};
#[cfg(test)]
use policy_commands::{
    parse_policy_history_options, parse_policy_operations_options,
    parse_policy_preview_promotion_options, parse_policy_promotion_options,
    parse_policy_readiness_options, parse_policy_suppression_health_options,
    parse_policy_waiver_aging_options, refuse_policy_history_output_naming_input,
};
use policy_commands::{
    policy_history, policy_operations, policy_preview_promotion, policy_promotion,
    policy_readiness, policy_suppression_health, policy_waiver_aging,
};
pub(super) use receipt_command::{RECEIPT_CHECK_HELP, RECEIPT_WRITE_HELP};
// Cache help bodies live beside the cache parser but are also the flag source
// for `ripr cache status|clear` suggestions, so `cli::help` needs a path to
// them. Removing this re-export must fail to compile.
pub(super) use cache_command::{CACHE_CLEAR_HELP, CACHE_EXPORT_HELP, CACHE_STATUS_HELP};
pub(super) use task_first::{
    CONTINUE_HELP, REPAIR_HELP, STATUS_HELP, continue_repair, repair, status,
};

pub(super) fn receipt(args: &[String]) -> Result<(), String> {
    receipt_command::run_receipt(args)
}

pub(super) fn feedback(args: &[String]) -> Result<(), String> {
    feedback_command::run_feedback(args)
}

pub(super) fn swarm(args: &[String]) -> Result<(), String> {
    swarm_command::run(args)
}

pub(super) fn cache(args: &[String]) -> Result<(), String> {
    cache_command::run(args)
}

pub(super) use config_command::config;

/// Anchor a typed default-or-relative output under the resolved command root
/// (#18180) after judging it against that root. The cwd guard in
/// [`write_text_file`] never sees an anchored (absolute) path, so a committed
/// `.ripr -> /elsewhere` or `target -> /elsewhere` link under a root found from
/// a subdirectory would otherwise redirect the write. A root of `.` keeps the
/// typed spelling and the cwd guard; an absolute output is the caller's choice.
/// A root that is not a directory is left for the command's own root check,
/// which names it and says what to pass.
pub(super) fn anchor_contained_output(root: &Path, out: &Path) -> Result<PathBuf, String> {
    let at_cwd = root.as_os_str().is_empty() || root == Path::new(".");
    if !out.is_absolute() && !at_cwd && root.is_dir() {
        crate::atomic_file::ensure_relative_output_contained_in(root, out)?;
    }
    Ok(output::path::anchor_under_root(root, out))
}

fn write_text_file(path: &Path, rendered: &str) -> Result<(), String> {
    crate::atomic_file::ensure_relative_output_contained(path)?;
    output::file_write::write(path, rendered.as_bytes()).map_err(|err| {
        format!(
            "write output {} failed: {err}; check you can write to that path, then rerun",
            output::outcome::display_path(path)
        )
    })
}

fn append_jsonl_record(path: &Path, record: &str) -> Result<(), String> {
    crate::atomic_file::ensure_relative_output_contained(path)?;
    output::file_write::append_line(path, record).map_err(|err| {
        format!(
            "append jsonl {} failed: {err}",
            output::outcome::display_path(path)
        )
    })
}

fn maybe_append_jsonl(path: Option<&Path>, record: &str) -> Result<(), String> {
    let Some(path) = path else {
        return Ok(());
    };
    append_jsonl_record(path, record)?;
    println!("Appended {}", path.display());
    Ok(())
}

#[path = "commands/baseline.rs"]
mod baseline;
pub(super) use baseline::baseline;

#[path = "commands/ci_packet.rs"]
mod ci_packet;
#[path = "commands/ci_summary.rs"]
mod ci_summary;
#[path = "commands/pr_comments_github.rs"]
mod pr_comments_github;

#[path = "commands/check.rs"]
mod check;
#[path = "commands/check_budget.rs"]
mod check_budget;
#[path = "commands/check_fanout.rs"]
mod check_fanout;
#[path = "commands/check_positional_scope.rs"]
mod check_positional_scope;
#[path = "commands/check_pr_target.rs"]
mod check_pr_target;
pub(super) use check::check;
#[cfg(unix)]
pub(super) use check::check_with_interrupt_flags;
pub(super) use check::{bind_member_selector_file, resolve_implicit_command_root};

#[path = "commands/review_comments.rs"]
mod review_comments;
mod review_guidance_index_handoff;
pub(super) use review_comments::review_comments;

#[path = "commands/annotations.rs"]
mod annotations_command;
#[path = "commands/assistant_loop.rs"]
mod assistant_loop;
#[path = "commands/first_action.rs"]
mod first_action;
#[path = "commands/first_pr.rs"]
pub(crate) mod first_pr;
#[path = "commands/impacted_evidence.rs"]
pub(crate) mod impacted_evidence_command;
#[path = "commands/pr_evidence.rs"]
pub(crate) mod pr_evidence_command;
#[path = "commands/pr_summary.rs"]
pub(crate) mod pr_summary_command;
#[path = "commands/reports.rs"]
mod reports;
#[path = "commands/ripr_plus.rs"]
pub(crate) mod ripr_plus_command;
pub(super) use assistant_loop::assistant_loop;
pub(super) use first_action::first_action;
pub(super) use first_pr::{first_pr, start_here};
#[cfg(test)]
pub(super) use reports::reports;
pub(super) use reports::reports_command;

#[path = "commands/capabilities.rs"]
mod capabilities;
pub(super) use capabilities::capabilities;

#[path = "commands/completions.rs"]
mod completions;
pub(super) use completions::completions;

#[path = "commands/doctor.rs"]
mod doctor;
pub(super) use doctor::doctor;

#[path = "commands/gate.rs"]
mod gate;
#[cfg(kani)]
mod gate_exit_kani;
pub(super) use gate::gate;

#[path = "commands/init.rs"]
mod init;
pub(super) use init::init;
#[cfg(test)]
use init::parse_init_options;

// The generated `ripr init --ci github` workflow template lives beside the
// init command; its tests here pin rendered placeholders against it.
#[path = "commands/init_agents.rs"]
mod init_agents;
#[path = "commands/init_codex_mcp.rs"]
mod init_codex_mcp;
#[path = "commands/init_workflow.rs"]
mod init_workflow;
#[cfg(test)]
use init_workflow::{generated_github_actions_workflow, generated_gitlab_ci_yaml};

#[path = "commands/pilot.rs"]
mod pilot;
#[path = "commands/pilot_timings.rs"]
mod pilot_timings;
pub(super) use pilot::pilot;

pub(super) fn outcome(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_outcome_help();
        return Ok(());
    }

    let options = parse_outcome_options(args)?;
    let before_json = read_calibration_text(
        &options.before,
        "outcome --before",
        SnapshotCaptureKind::Outcome,
    )?;
    let after_json = read_calibration_text(
        &options.after,
        "outcome --after",
        SnapshotCaptureKind::Outcome,
    )?;
    let report = output::outcome::targeted_test_outcome_report_from_json(
        &before_json,
        &after_json,
        output::outcome::display_path(&options.before),
        output::outcome::display_path(&options.after),
    )?;
    eprintln!("{}", report.head_provenance_disclosure());
    let rendered = match options.format {
        OutcomeFormat::Markdown => output::outcome::render_targeted_test_outcome_md(&report),
        OutcomeFormat::Json => output::outcome::render_targeted_test_outcome_json(&report)?,
    };

    match options.out {
        Some(path) => write_text_file(&path, &rendered),
        None => {
            print!("{rendered}");
            Ok(())
        }
    }
}

pub(super) fn evidence_health(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_evidence_health_help();
        return Ok(());
    }

    let mut options = parse_evidence_health_options(args)?;
    // #17768: resolve the workspace root the way `ripr check` does (a typed
    // `--root` is kept) and anchor the default and relative report paths to it.
    resolve_implicit_command_root(&mut options.root, options.root_explicit)?;
    options.out = output::path::anchor_under_root(&options.root, &options.out);
    options.out_md = output::path::anchor_under_root(&options.root, &options.out_md);
    // Compare the destinations as anchored: the typed spellings are not the
    // files the command opens and writes.
    refuse_output_naming_input(
        "evidence-health",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[(
            "--mutation-calibration",
            options.mutation_calibration.as_deref(),
        )],
    )?;
    // #15249: the shared root refusal (with its imperative next step); it also
    // checks the output containment the analysis below needs, because it
    // writes the seam cache under `target/ripr/cache`.
    crate::cli::commands_context::ensure_command_root(&options.root, "evidence-health")?;

    let config = load_for_root(&options.root)?;
    // #13055: the whole-workspace walk can run for minutes on a very large
    // source file. Disclose it with the same stderr stage lines and heartbeats
    // `ripr check` and `ripr explain` project, so a long run does not read as
    // a hang. `--quiet` / `RIPR_QUIET` silence it; stdout and the report files
    // are unchanged. The command writes files, so its output is not a machine
    // stream and only the quiet switches key the silencing.
    let progress = (!crate::cli::progress::progress_silenced(options.quiet, false)).then(|| {
        crate::cli::progress::CliProgressSink::for_stderr(
            crate::cli::progress::stderr_interactive(),
            crate::cli::progress::ProgressPolicy::STANDARD,
        )
    });
    let progress_sink = progress
        .as_ref()
        .map(|sink| sink as &dyn app::AnalysisProgressSink);
    let (classified, _) = app::repo_inventory_with_progress(
        progress_sink,
        || analysis::inventory_classified_seams_at_with_config(&options.root, &config),
        Ok,
    )?;
    let calibration = match &options.mutation_calibration {
        Some(path) => {
            let contents =
                crate::bounded_input::read_regular_artifact_text(path).map_err(|err| {
                    format!(
                        "read evidence-health calibration context {} failed: {err}",
                        output::outcome::display_path(path)
                    )
                })?;
            output::evidence_health::EvidenceHealthCalibration::from_json(
                output::outcome::display_path(path),
                &contents,
            )?
        }
        None => output::evidence_health::EvidenceHealthCalibration::not_provided(),
    };
    let report = output::evidence_health::build_evidence_health_report(
        &classified,
        output::outcome::display_path(&options.root),
        calibration,
    );
    let rendered_json = output::evidence_health::render_evidence_health_json(&report)?;
    let rendered_md = output::evidence_health::render_evidence_health_markdown(&report);
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    println!(
        "{}",
        output::evidence_health::render_evidence_health_headline(&report)
    );
    if let Some(progress) = &progress {
        progress.commit_success();
    }
    Ok(())
}

pub(super) fn zero(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_zero_help();
        return Ok(());
    }
    let Some((subcommand, rest)) = args.split_first() else {
        help::print_zero_help();
        return Ok(());
    };
    if subcommand != "status" {
        return Err(unknown_value("zero subcommand", subcommand, &["status"]));
    }
    ripr_zero_status(rest)
}

pub(super) fn policy(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_group_help("policy", args);
        return Ok(());
    }
    let Some((subcommand, rest)) = args.split_first() else {
        help::print_policy_help();
        return Ok(());
    };
    match subcommand.as_str() {
        "readiness" => policy_readiness(rest),
        "operations" => policy_operations(rest),
        "history" => policy_history(rest),
        "promote" => policy_promotion(rest),
        "preview-promote" => policy_preview_promotion(rest),
        "waiver-aging" => policy_waiver_aging(rest),
        "suppression-health" => policy_suppression_health(rest),
        _ => Err(unknown_value(
            "policy subcommand",
            subcommand,
            &[
                "readiness",
                "operations",
                "history",
                "promote",
                "preview-promote",
                "waiver-aging",
                "suppression-health",
            ],
        )),
    }
}

pub(super) fn pr_ledger(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_pr_ledger_help();
        return Ok(());
    }
    let Some((subcommand, rest)) = args.split_first() else {
        help::print_pr_ledger_help();
        return Ok(());
    };
    if subcommand != "record" {
        return Err(unknown_value(
            "pr-ledger subcommand",
            subcommand,
            &["record"],
        ));
    }
    pr_evidence_ledger_record(rest)
}

pub(super) fn pr_comments(args: &[String]) -> Result<(), String> {
    // The bare group prints its help, like every other group. It used to
    // imply `plan` (#2013, when `plan` was the only subcommand) and so wrote
    // the default plan files for a command that named no action (#15985).
    let Some((subcommand, rest)) = args.split_first() else {
        help::print_group_help("pr-comments", args);
        return Ok(());
    };
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_group_help("pr-comments", args);
        return Ok(());
    }
    let subcommand = subcommand.as_str();
    match subcommand {
        "plan" => pr_comments_plan(rest),
        "existing" => pr_comments_github::pr_comments_existing(rest),
        "requests" => pr_comments_github::pr_comments_requests(rest),
        "summary" => pr_comments_github::pr_comments_summary(rest),
        _ => Err(unknown_value(
            "pr-comments subcommand",
            subcommand,
            &["plan", "existing", "requests", "summary"],
        )),
    }
}

pub(super) fn pr_review(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_pr_review_help();
        return Ok(());
    }
    let Some((subcommand, rest)) = args.split_first() else {
        help::print_pr_review_help();
        return Ok(());
    };
    if subcommand != "front-panel" {
        return Err(unknown_value(
            "pr-review subcommand",
            subcommand,
            &["front-panel"],
        ));
    }
    pr_review_front_panel(rest)
}

pub(super) fn coverage_grip(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_coverage_grip_help();
        return Ok(());
    }
    let Some((subcommand, rest)) = args.split_first() else {
        help::print_coverage_grip_help();
        return Ok(());
    };
    if subcommand != "frontier" {
        return Err(unknown_value(
            "coverage-grip subcommand",
            subcommand,
            &["frontier"],
        ));
    }
    coverage_grip_frontier(rest)
}

fn ripr_zero_status(args: &[String]) -> Result<(), String> {
    let mut options = parse_ripr_zero_status_options(args)?;
    // #18180: resolve the workspace root the way `ripr check` does (a typed
    // `--root` is kept) and write the default and relative report paths under
    // it. Supplied input paths are read as typed from the current directory.
    resolve_implicit_command_root(&mut options.root, options.root_explicit)?;
    options.out = anchor_contained_output(&options.root, &options.out)?;
    options.out_md = anchor_contained_output(&options.root, &options.out_md)?;
    // Compare the destinations as anchored: the typed spellings are not the
    // files the command opens and writes.
    refuse_output_naming_input(
        "zero status",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[
            ("--baseline", options.baseline.as_deref()),
            ("--delta", Some(&options.delta)),
            ("--gap-ledger", options.gap_ledger.as_deref()),
            ("--gate", options.gate.as_deref()),
            ("--pr-guidance", options.pr_guidance.as_deref()),
            (
                "--recommendation-calibration",
                options.recommendation_calibration.as_deref(),
            ),
        ],
    )?;
    crate::cli::commands_context::ensure_command_root(&options.root, "zero status")?;
    crate::cli::commands_context::note_inputs_found_only_under_root(
        &options.root,
        &[
            ("--baseline", options.baseline.as_deref()),
            ("--delta", Some(&options.delta)),
            ("--gap-ledger", options.gap_ledger.as_deref()),
            ("--gate", options.gate.as_deref()),
            ("--pr-guidance", options.pr_guidance.as_deref()),
            (
                "--recommendation-calibration",
                options.recommendation_calibration.as_deref(),
            ),
        ],
    );
    let baseline_path = options
        .baseline
        .as_ref()
        .map(|path| output::ripr_zero_status::display_path(path));
    let gate_path = options
        .gate
        .as_ref()
        .map(|path| output::ripr_zero_status::display_path(path));
    let gap_ledger_path = options
        .gap_ledger
        .as_ref()
        .map(|path| output::ripr_zero_status::display_path(path));
    let pr_guidance_path = options
        .pr_guidance
        .as_ref()
        .map(|path| output::ripr_zero_status::display_path(path));
    let recommendation_calibration_path = options
        .recommendation_calibration
        .as_ref()
        .map(|path| output::ripr_zero_status::display_path(path));
    let mut reads = SuppliedInputReads::default();
    let input = output::ripr_zero_status::RiprZeroStatusInput {
        root: options.root.display().to_string(),
        // Zero status judges review deadlines and baseline age against this
        // stamp, so it stays on the wall clock under `RIPR_GENERATED_AT`.
        generated_at: crate::cli::commands_timestamps::wall_clock_unix_ms()?,
        baseline_path,
        delta_path: output::ripr_zero_status::display_path(&options.delta),
        gap_ledger_path,
        gate_path,
        pr_guidance_path,
        recommendation_calibration_path,
        baseline_json: options
            .baseline
            .as_ref()
            .map(|path| reads.read_json("--baseline", "baseline", path)),
        delta_json: reads.read_json("--delta", "baseline debt delta", &options.delta),
        gap_ledger_json: options
            .gap_ledger
            .as_ref()
            .map(|path| read_optional_text_for_report("gap decision ledger", path)),
        gate_json: options
            .gate
            .as_ref()
            .map(|path| read_optional_text_for_report("gate decision", path)),
        pr_guidance_json: options
            .pr_guidance
            .as_ref()
            .map(|path| read_optional_text_for_report("PR guidance", path)),
        recommendation_calibration_json: options
            .recommendation_calibration
            .as_ref()
            .map(|path| read_optional_text_for_report("recommendation calibration", path)),
    };
    let report = output::ripr_zero_status::build_ripr_zero_status_report(input);
    let rendered_json = output::ripr_zero_status::render_ripr_zero_status_json(&report)?;
    let rendered_md = output::ripr_zero_status::render_ripr_zero_status_markdown(&report);
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    // Missing-input warnings ride stderr like every other advisory surface
    // (#9856): a run that routed from nothing must not look like a healthy
    // run in the terminal or in `2>&1` CI logs.
    emit_report_warnings(output::ripr_zero_status::ripr_zero_status_warnings(&report));
    reads.finish("zero status")
}

fn pr_evidence_ledger_record(args: &[String]) -> Result<(), String> {
    let mut options = parse_pr_evidence_ledger_options(args)?;
    // #18180: resolve the workspace root the way `ripr check` does (a typed
    // `--root` is kept) and write the default and relative report paths under
    // it. Supplied input paths are read as typed from the current directory.
    resolve_implicit_command_root(&mut options.root, options.root_explicit)?;
    options.out = anchor_contained_output(&options.root, &options.out)?;
    options.out_md = anchor_contained_output(&options.root, &options.out_md)?;
    options.out_jsonl = options
        .out_jsonl
        .as_ref()
        .map(|path| anchor_contained_output(&options.root, path))
        .transpose()?;
    // `--history` is an input like the evidence files and is read as typed.
    refuse_pr_ledger_output_naming_input(&options)?;
    crate::cli::commands_context::ensure_command_root(&options.root, "pr-ledger record")?;
    crate::cli::commands_context::note_inputs_found_only_under_root(
        &options.root,
        &[
            ("--gate", options.gate.as_deref()),
            ("--baseline-delta", options.baseline_delta.as_deref()),
            ("--zero-status", options.zero_status.as_deref()),
            ("--pr-guidance", options.pr_guidance.as_deref()),
            ("--gap-ledger", options.gap_ledger.as_deref()),
            (
                "--recommendation-calibration",
                options.recommendation_calibration.as_deref(),
            ),
            ("--agent-receipt", options.agent_receipt.as_deref()),
            ("--coverage", options.coverage.as_deref()),
            ("--history", options.history.as_deref()),
        ],
    );
    let gate_path = options
        .gate
        .as_ref()
        .map(|path| output::pr_evidence_ledger::display_path(path));
    let baseline_delta_path = options
        .baseline_delta
        .as_ref()
        .map(|path| output::pr_evidence_ledger::display_path(path));
    let zero_status_path = options
        .zero_status
        .as_ref()
        .map(|path| output::pr_evidence_ledger::display_path(path));
    let pr_guidance_path = options
        .pr_guidance
        .as_ref()
        .map(|path| output::pr_evidence_ledger::display_path(path));
    let gap_ledger_path = options
        .gap_ledger
        .as_ref()
        .map(|path| output::pr_evidence_ledger::display_path(path));
    let recommendation_calibration_path = options
        .recommendation_calibration
        .as_ref()
        .map(|path| output::pr_evidence_ledger::display_path(path));
    let agent_receipt_path = options
        .agent_receipt
        .as_ref()
        .map(|path| output::pr_evidence_ledger::display_path(path));
    let coverage_path = options
        .coverage
        .as_ref()
        .map(|path| output::pr_evidence_ledger::display_path(path));
    let history_path = options
        .history
        .as_ref()
        .map(|path| output::pr_evidence_ledger::display_path(path));
    let input = output::pr_evidence_ledger::PrEvidenceLedgerInput {
        root: options.root.display().to_string(),
        generated_at: baseline_created_at()?,
        pr_number: options.pr_number,
        base: options.base,
        head: options.head,
        labels: options.labels,
        gate_path,
        baseline_delta_path,
        zero_status_path,
        pr_guidance_path,
        gap_ledger_path,
        recommendation_calibration_path,
        agent_receipt_path,
        coverage_path,
        history_path,
        gate_json: options
            .gate
            .as_ref()
            .map(|path| read_optional_text_for_report("gate decision", path)),
        baseline_delta_json: options
            .baseline_delta
            .as_ref()
            .map(|path| read_optional_text_for_report("baseline debt delta", path)),
        zero_status_json: options
            .zero_status
            .as_ref()
            .map(|path| read_optional_text_for_report("RIPR Zero status", path)),
        pr_guidance_json: options
            .pr_guidance
            .as_ref()
            .map(|path| read_optional_text_for_report("PR guidance", path)),
        gap_ledger_json: options
            .gap_ledger
            .as_ref()
            .map(|path| read_optional_text_for_report("gap decision ledger", path)),
        recommendation_calibration_json: options
            .recommendation_calibration
            .as_ref()
            .map(|path| read_optional_text_for_report("recommendation calibration", path)),
        agent_receipt_json: options
            .agent_receipt
            .as_ref()
            .map(|path| read_optional_text_for_report("agent receipt", path)),
        coverage_json: options
            .coverage
            .as_ref()
            .map(|path| read_optional_text_for_report("coverage", path)),
        history_json: options
            .history
            .as_ref()
            .map(|path| read_optional_text_for_report("history", path)),
    };
    let report = output::pr_evidence_ledger::build_pr_evidence_ledger_report(input);
    let rendered_json = output::pr_evidence_ledger::render_pr_evidence_ledger_json(&report)?;
    let rendered_md = output::pr_evidence_ledger::render_pr_evidence_ledger_markdown(&report);
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    maybe_append_jsonl(
        options.out_jsonl.as_deref(),
        &output::pr_evidence_ledger::render_pr_evidence_ledger_jsonl_record(&report)?,
    )?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    Ok(())
}

fn pr_comments_plan(args: &[String]) -> Result<(), String> {
    let mut options = parse_pr_comments_plan_options(args)?;
    // #18181: `--root` anchors the default and relative plan paths; the
    // guidance and existing-comments inputs are read as typed.
    let mut resolved_root = PathBuf::from(&options.root);
    resolve_implicit_command_root(&mut resolved_root, options.root_explicit)?;
    options.root = resolved_root.display().to_string();
    options.out = output::path::anchor_under_root(&resolved_root, &options.out);
    options.out_md = output::path::anchor_under_root(&resolved_root, &options.out_md);
    refuse_output_naming_input(
        "pr-comments plan",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[
            ("--pr-guidance", options.pr_guidance.as_deref()),
            ("--existing-comments", options.existing_comments.as_deref()),
        ],
    )?;
    crate::cli::commands_context::ensure_command_root(
        Path::new(&options.root),
        "pr-comments plan",
    )?;
    let pr_guidance_path = options
        .pr_guidance
        .as_ref()
        .map(|path| output::pr_inline_comment_publish_plan::display_path(path));
    let existing_comments_path = options
        .existing_comments
        .as_ref()
        .map(|path| output::pr_inline_comment_publish_plan::display_path(path));
    let input = output::pr_inline_comment_publish_plan::CommentPublishPlanInput {
        root: options.root,
        generated_at: comment_publish_plan_generated_at()?,
        mode: options.mode,
        max_inline_comments: options.max_inline_comments,
        pr_guidance_path,
        pr_guidance_json: options
            .pr_guidance
            .as_ref()
            .map(|path| read_optional_text_for_report("PR guidance", path)),
        existing_comments_path,
        existing_comments_json: options
            .existing_comments
            .as_ref()
            .map(|path| read_optional_text_for_report("existing comments", path)),
        permission: output::pr_inline_comment_publish_plan::CommentPermissionContext {
            pull_request: options.pull_request,
            event_name: options.event_name,
            head_repo: options.head_repo,
            base_repo: options.base_repo,
            token_available: options.token_available,
            write_permission: options.write_permission,
        },
    };
    let report = output::pr_inline_comment_publish_plan::build_comment_publish_plan_report(input);
    let rendered_json =
        output::pr_inline_comment_publish_plan::render_comment_publish_plan_json(&report)?;
    let rendered_md =
        output::pr_inline_comment_publish_plan::render_comment_publish_plan_markdown(&report);
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    Ok(())
}

fn pr_review_front_panel(args: &[String]) -> Result<(), String> {
    let options = parse_pr_review_front_panel_options(args)?;
    // #15249: the shared root refusal, before any artifact is read or a report
    // is written. `--root` is the report's label; its outputs follow `--out`.
    crate::cli::commands_context::ensure_command_root_dir(
        Path::new(&options.root),
        "pr-review front-panel",
    )?;
    let pr_guidance_path = options
        .pr_guidance
        .as_ref()
        .map(|path| output::pr_review_front_panel::display_path(path));
    let first_action_path = options
        .first_action
        .as_ref()
        .map(|path| output::pr_review_front_panel::display_path(path));
    let assistant_proof_path = options
        .assistant_proof
        .as_ref()
        .map(|path| output::pr_review_front_panel::display_path(path));
    let assistant_health_path = options
        .assistant_health
        .as_ref()
        .map(|path| output::pr_review_front_panel::display_path(path));
    let ledger_path = options
        .ledger
        .as_ref()
        .map(|path| output::pr_review_front_panel::display_path(path));
    let baseline_delta_path = options
        .baseline_delta
        .as_ref()
        .map(|path| output::pr_review_front_panel::display_path(path));
    let zero_status_path = options
        .zero_status
        .as_ref()
        .map(|path| output::pr_review_front_panel::display_path(path));
    let gate_decision_path = options
        .gate_decision
        .as_ref()
        .map(|path| output::pr_review_front_panel::display_path(path));
    let recommendation_calibration_path = options
        .recommendation_calibration
        .as_ref()
        .map(|path| output::pr_review_front_panel::display_path(path));
    let mutation_calibration_path = options
        .mutation_calibration
        .as_ref()
        .map(|path| output::pr_review_front_panel::display_path(path));
    let coverage_frontier_path = options
        .coverage_frontier
        .as_ref()
        .map(|path| output::pr_review_front_panel::display_path(path));
    let receipt_path = options
        .receipt
        .as_ref()
        .map(|path| output::pr_review_front_panel::display_path(path));
    let input = output::pr_review_front_panel::PrReviewFrontPanelInput {
        root: options.root,
        generated_at: pr_review_front_panel_generated_at()?,
        out_md_path: output::pr_review_front_panel::display_path(&options.out_md),
        pr_guidance_path,
        first_action_path,
        assistant_proof_path,
        assistant_health_path,
        ledger_path,
        baseline_delta_path,
        zero_status_path,
        gate_decision_path,
        recommendation_calibration_path,
        mutation_calibration_path,
        coverage_frontier_path,
        receipt_path,
        pr_guidance_json: options
            .pr_guidance
            .as_ref()
            .map(|path| read_report_input_plain("PR guidance", path)),
        first_action_json: options
            .first_action
            .as_ref()
            .map(|path| read_report_input_plain("first useful action", path)),
        assistant_proof_json: options
            .assistant_proof
            .as_ref()
            .map(|path| read_report_input_plain_typed("assistant proof", path)),
        assistant_health_json: options
            .assistant_health
            .as_ref()
            .map(|path| read_report_input_plain("assistant loop health", path)),
        ledger_json: options
            .ledger
            .as_ref()
            .map(|path| read_report_input_plain("PR evidence ledger", path)),
        baseline_delta_json: options
            .baseline_delta
            .as_ref()
            .map(|path| read_report_input_plain("baseline debt delta", path)),
        zero_status_json: options
            .zero_status
            .as_ref()
            .map(|path| read_report_input_plain("RIPR Zero status", path)),
        gate_decision_json: options
            .gate_decision
            .as_ref()
            .map(|path| read_report_input_plain("gate decision", path)),
        recommendation_calibration_json: options
            .recommendation_calibration
            .as_ref()
            .map(|path| read_report_input_plain("recommendation calibration", path)),
        mutation_calibration_json: options
            .mutation_calibration
            .as_ref()
            .map(|path| read_report_input_plain("mutation calibration", path)),
        coverage_frontier_json: options
            .coverage_frontier
            .as_ref()
            .map(|path| read_report_input_plain("coverage/grip frontier", path)),
        receipt_json: options
            .receipt
            .as_ref()
            .map(|path| read_report_input_plain("receipt", path)),
    };
    let report = output::pr_review_front_panel::build_pr_review_front_panel_report(input);
    let rendered_json = output::pr_review_front_panel::render_pr_review_front_panel_json(&report)?;
    let rendered_md = output::pr_review_front_panel::render_pr_review_front_panel_markdown(&report);
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    emit_report_warnings(
        &output::pr_review_front_panel::pr_review_front_panel_input_warnings(&report),
    );
    Ok(())
}

fn coverage_grip_frontier(args: &[String]) -> Result<(), String> {
    let options = parse_coverage_grip_frontier_options(args)?;
    let coverage_path = options
        .coverage
        .as_ref()
        .map(|path| output::coverage_grip_frontier::display_path(path));
    let ledger_path = options
        .ledger
        .as_ref()
        .map(|path| output::coverage_grip_frontier::display_path(path));
    let baseline_delta_path = options
        .baseline_delta
        .as_ref()
        .map(|path| output::coverage_grip_frontier::display_path(path));
    let zero_status_path = options
        .zero_status
        .as_ref()
        .map(|path| output::coverage_grip_frontier::display_path(path));
    let input = output::coverage_grip_frontier::CoverageGripFrontierInput {
        root: ".".to_string(),
        generated_at: baseline_created_at()?,
        coverage_path,
        ledger_path,
        baseline_delta_path,
        zero_status_path,
        coverage_json: options
            .coverage
            .as_ref()
            .map(|path| read_optional_text_for_report("coverage", path)),
        ledger_json: options
            .ledger
            .as_ref()
            .map(|path| read_optional_text_for_report("PR evidence ledger", path)),
        baseline_delta_json: options
            .baseline_delta
            .as_ref()
            .map(|path| read_optional_text_for_report("baseline debt delta", path)),
        zero_status_json: options
            .zero_status
            .as_ref()
            .map(|path| read_optional_text_for_report("RIPR Zero status", path)),
    };
    let report = output::coverage_grip_frontier::build_coverage_grip_frontier_report(input);
    let rendered_json =
        output::coverage_grip_frontier::render_coverage_grip_frontier_json(&report)?;
    let rendered_md =
        output::coverage_grip_frontier::render_coverage_grip_frontier_markdown(&report);
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    // A supplied input the report could not use means the frontier could not
    // complete (exit 2, docs/EXIT_CODES.md); the report is already written.
    let failures = output::coverage_grip_frontier::coverage_grip_frontier_input_failures(&report);
    if !failures.is_empty() {
        let supplied = [
            ("--coverage", &options.coverage),
            ("--ledger", &options.ledger),
            ("--baseline-delta", &options.baseline_delta),
            ("--zero-status", &options.zero_status),
        ]
        .iter()
        .filter_map(|(flag, path)| {
            path.as_ref().map(|path| {
                format!(
                    "{flag} {}",
                    output::coverage_grip_frontier::display_path(path)
                )
            })
        })
        .collect::<Vec<_>>()
        .join(", ");
        return Err(format!(
            "coverage-grip frontier could not use {} supplied input{}: {}; the report was written as `{status}`. Pass a readable --coverage, --ledger, --baseline-delta or --zero-status file produced by its owning command, or drop the flag to leave that input out (supplied: {supplied})",
            failures.len(),
            if failures.len() == 1 { "" } else { "s" },
            failures.join("; "),
            status = output::coverage_grip_frontier::coverage_grip_frontier_status(&report),
        ));
    }
    Ok(())
}

pub(super) fn calibrate(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_calibrate_help();
        return Ok(());
    }

    let Some((subcommand, rest)) = args.split_first() else {
        help::print_calibrate_help();
        return Ok(());
    };
    if subcommand != "cargo-mutants" {
        return Err(unknown_value(
            "calibrate subcommand",
            subcommand,
            &["cargo-mutants"],
        ));
    }

    let options = parse_calibrate_cargo_mutants_options(rest)?;
    let repo_exposure_json = read_calibration_text(
        &options.repo_exposure_json,
        "calibrate cargo-mutants --repo-exposure-json",
        SnapshotCaptureKind::RepoExposure,
    )?;
    let mutants_json = read_calibration_mutants_json(&options.mutants_json)?;
    let report = output::mutation_calibration::mutation_calibration_report_from_json(
        &repo_exposure_json,
        &mutants_json,
    )
    .map_err(|err| {
        name_calibration_input_error(
            err,
            &[
                (
                    "repo exposure input is not valid JSON",
                    "--repo-exposure-json",
                    &options.repo_exposure_json,
                ),
                (
                    "cargo-mutants input is not valid JSON",
                    "--mutants-json",
                    &options.mutants_json,
                ),
            ],
        )
    })?;
    // The report owns the input-head projection and its qualification on every surface.
    eprintln!("{}", report.head_provenance_disclosure());
    let rendered = match options.format {
        CalibrateFormat::Markdown => {
            output::mutation_calibration::render_mutation_calibration_md(&report)
        }
        CalibrateFormat::Json => {
            output::mutation_calibration::render_mutation_calibration_json(&report)?
        }
    };

    match options.out {
        Some(path) => write_text_file(&path, &rendered),
        None => {
            print!("{rendered}");
            Ok(())
        }
    }
}

fn parse_calibrate_cargo_mutants_options(args: &[String]) -> Result<CalibrateOptions, String> {
    let mut mutants_json: Option<PathBuf> = None;
    let mut repo_exposure_json: Option<PathBuf> = None;
    let mut format = CalibrateFormat::Markdown;
    let mut out: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--mutants-json" | "--cargo-mutants-json" | "--input" => {
                i += 1;
                mutants_json = Some(PathBuf::from(expect_value(args, i, "--mutants-json")?));
            }
            "--repo-exposure-json" | "--static-json" => {
                i += 1;
                repo_exposure_json = Some(PathBuf::from(expect_value(
                    args,
                    i,
                    "--repo-exposure-json",
                )?));
            }
            "--format" => {
                i += 1;
                format = parse_calibrate_format(expect_value(args, i, "--format")?)?;
            }
            "--out" => {
                i += 1;
                out = Some(PathBuf::from(expect_value(args, i, "--out")?));
            }
            other => {
                return Err(unknown_argument("calibrate cargo-mutants", other));
            }
        }
        i += 1;
    }

    let mutants_json = mutants_json.ok_or_else(|| CALIBRATE_REQUIRES_MUTANTS_JSON.to_string())?;
    let repo_exposure_json =
        repo_exposure_json.ok_or_else(|| CALIBRATE_REQUIRES_REPO_EXPOSURE_JSON.to_string())?;
    if let Some(out) = out.as_deref() {
        refuse_output_naming_input(
            "calibrate cargo-mutants",
            &[("--out", out)],
            &[
                ("--mutants-json", Some(&mutants_json)),
                // A cargo-mutants directory is read through these members.
                ("--mutants-json", Some(&mutants_json.join("outcomes.json"))),
                ("--mutants-json", Some(&mutants_json.join("mutants.json"))),
                ("--repo-exposure-json", Some(&repo_exposure_json)),
            ],
        )?;
    }
    Ok(CalibrateOptions {
        mutants_json,
        repo_exposure_json,
        format,
        out,
    })
}

fn parse_calibrate_format(value: &str) -> Result<CalibrateFormat, String> {
    const ACCEPTED: &[&str] = &["md", "markdown", "text", "json"];
    match value {
        "md" | "markdown" | "text" => Ok(CalibrateFormat::Markdown),
        "json" => Ok(CalibrateFormat::Json),
        _ => Err(unknown_value("calibrate format", value, ACCEPTED)),
    }
}

fn read_calibration_mutants_json(path: &Path) -> Result<String, String> {
    if path.is_dir() {
        let outcomes_path = path.join("outcomes.json");
        let mutants_path = path.join("mutants.json");
        let outcomes_exists = outcomes_path.exists();
        let mutants_exists = mutants_path.exists();

        if outcomes_exists && mutants_exists {
            let outcomes = read_json_value(&outcomes_path)?;
            let mutants = read_json_value(&mutants_path)?;
            return serde_json::to_string(&serde_json::Value::Array(vec![outcomes, mutants]))
                .map_err(|err| format!("failed to combine cargo-mutants directory JSON: {err}"));
        }

        if outcomes_exists {
            return read_calibration_text(
                &outcomes_path,
                "calibrate cargo-mutants --mutants-json",
                SnapshotCaptureKind::CargoMutants,
            );
        }
        if mutants_exists {
            return read_calibration_text(
                &mutants_path,
                "calibrate cargo-mutants --mutants-json",
                SnapshotCaptureKind::CargoMutants,
            );
        }
        return Err(format!(
            "calibrate cargo-mutants --mutants-json {} is a directory but contains neither outcomes.json nor mutants.json; pass the cargo-mutants output directory (usually `mutants.out`) or its `outcomes.json`",
            output::outcome::display_path(path)
        ));
    }
    read_calibration_text(
        path,
        "calibrate cargo-mutants --mutants-json",
        SnapshotCaptureKind::CargoMutants,
    )
}

fn read_json_value(path: &Path) -> Result<serde_json::Value, String> {
    let text = read_calibration_text(
        path,
        "calibrate cargo-mutants --mutants-json",
        SnapshotCaptureKind::CargoMutants,
    )?;
    serde_json::from_str(&text).map_err(|err| {
        format!(
            "failed to parse JSON from {}: {err}",
            output::outcome::display_path(path)
        )
    })
}

/// Capture command named when a snapshot path is missing, so first-run
/// `outcome` / `calibrate cargo-mutants` do not stop on a raw OS error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SnapshotCaptureKind {
    Outcome,
    RepoExposure,
    CargoMutants,
}

fn snapshot_capture_hint(kind: SnapshotCaptureKind, path: &Path) -> String {
    // Keep display-only normalization out of executable operands: on Unix a
    // literal backslash is part of the filename, not a directory separator.
    // CLI path arguments are UTF-8; retain their native spelling and quote it
    // as one shell token (#7349, #5188).
    let quoted_path = crate::agent::loop_commands::shell_arg(&path.to_string_lossy());
    match kind {
        SnapshotCaptureKind::Outcome => format!(
            "Run `ripr check --format repo-exposure-json > {quoted_path}` first, or pass a `ripr check --json` output."
        ),
        SnapshotCaptureKind::RepoExposure => {
            format!("Run `ripr check --format repo-exposure-json > {quoted_path}` first.")
        }
        SnapshotCaptureKind::CargoMutants => {
            "Run `cargo mutants` first, then pass its output directory or `outcomes.json`."
                .to_string()
        }
    }
}

/// Name the flag and file on a parse error raised by the pure report builder,
/// which only sees JSON text. `inputs` maps the builder's stable message prefix
/// to the flag and path that supplied that text.
fn name_calibration_input_error(err: String, inputs: &[(&str, &str, &Path)]) -> String {
    for (prefix, flag, path) in inputs {
        if let Some(rest) = err.strip_prefix(prefix) {
            return format!(
                "calibrate cargo-mutants {flag} {} is not valid JSON{rest}",
                output::outcome::display_path(path)
            );
        }
    }
    err
}

/// `flag` names the command and flag (`outcome --before`) so a directory
/// passed where a JSON file belongs is named in user words (#14313).
fn read_calibration_text(
    path: &Path,
    flag: &str,
    kind: SnapshotCaptureKind,
) -> Result<String, String> {
    // Checked before reading: a directory read fails with a host-specific
    // errno (`Is a directory` on Unix, access denied on Windows).
    if path.is_dir() {
        return Err(format!(
            "{flag} {} is a directory, not a JSON file; pass the file itself. {}",
            output::outcome::display_path(path),
            snapshot_capture_hint(kind, Path::new("snapshot.json"))
        ));
    }
    crate::bounded_input::read_regular_artifact_text(path).map_err(|err| {
        let displayed = output::outcome::display_path(path);
        if err.kind() == std::io::ErrorKind::NotFound {
            format!(
                "read {displayed} failed: not found. {}",
                snapshot_capture_hint(kind, path)
            )
        } else {
            format!("read {displayed} failed: {err}")
        }
    })
}

const OUTCOME_BEFORE_REFUSAL: &str = "outcome requires --before <path>; pass the snapshot saved before your edit (capture one with `ripr check --format repo-exposure-json > before.json` before editing, not after)";
const OUTCOME_AFTER_REFUSAL: &str = "outcome requires --after <path>; after your edit run `ripr check --format repo-exposure-json > after.json`, then pass `--after after.json`";

fn parse_outcome_options(args: &[String]) -> Result<OutcomeOptions, String> {
    let mut before: Option<PathBuf> = None;
    let mut after: Option<PathBuf> = None;
    let mut format = OutcomeFormat::Markdown;
    let mut out: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--before" => {
                i += 1;
                before = Some(PathBuf::from(expect_value(args, i, "--before")?));
            }
            "--after" => {
                i += 1;
                after = Some(PathBuf::from(expect_value(args, i, "--after")?));
            }
            "--format" => {
                i += 1;
                format = parse_outcome_format(expect_value(args, i, "--format")?)?;
            }
            "--out" => {
                i += 1;
                out = Some(PathBuf::from(expect_value(args, i, "--out")?));
            }
            other => return Err(unknown_argument("outcome", other)),
        }
        i += 1;
    }

    let before = before.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required("--before", OUTCOME_BEFORE_REFUSAL)
    })?;
    let after = after.ok_or_else(|| {
        crate::cli::usage_refusal::missing_required("--after", OUTCOME_AFTER_REFUSAL)
    })?;
    if let Some(out) = out.as_deref() {
        refuse_output_naming_input(
            "outcome",
            &[("--out", out)],
            &[("--before", Some(&before)), ("--after", Some(&after))],
        )?;
    }
    Ok(OutcomeOptions {
        before,
        after,
        format,
        out,
    })
}

fn parse_evidence_health_options(args: &[String]) -> Result<EvidenceHealthOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut out = PathBuf::from("target/ripr/reports/evidence-health.json");
    let mut out_md = PathBuf::from("target/ripr/reports/evidence-health.md");
    let mut mutation_calibration: Option<PathBuf> = None;
    let mut quiet = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--quiet" => quiet = true,
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_path_value(args, i, "--root")?,
                    "evidence-health",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--out" => {
                i += 1;
                out = PathBuf::from(expect_path_value(args, i, "--out")?);
            }
            "--out-md" => {
                i += 1;
                out_md = PathBuf::from(expect_path_value(args, i, "--out-md")?);
            }
            "--mutation-calibration" => {
                i += 1;
                mutation_calibration = Some(PathBuf::from(expect_path_value(
                    args,
                    i,
                    "--mutation-calibration",
                )?));
            }
            other => return Err(unknown_argument("evidence-health", other)),
        }
        i += 1;
    }

    Ok(EvidenceHealthOptions {
        root,
        root_explicit,
        out,
        out_md,
        mutation_calibration,
        quiet,
    })
}

fn parse_ripr_zero_status_options(args: &[String]) -> Result<RiprZeroStatusOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut baseline = None;
    let mut delta = None;
    let mut gap_ledger = None;
    let mut gate = None;
    let mut pr_guidance = None;
    let mut recommendation_calibration = None;
    let mut out = PathBuf::from(output::ripr_zero_status::DEFAULT_RIPR_ZERO_STATUS_OUT);
    let mut out_md = PathBuf::from(output::ripr_zero_status::DEFAULT_RIPR_ZERO_STATUS_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root = reconcile_root(
                    &root,
                    root_explicit,
                    expect_path_value(args, i, "--root")?,
                    "zero status",
                )?;
                root_explicit = true;
            }
            "--baseline" => {
                i += 1;
                baseline = Some(non_empty_path_arg(args, i, "--baseline", "zero status")?);
            }
            "--delta" => {
                i += 1;
                delta = Some(non_empty_path_arg(args, i, "--delta", "zero status")?);
            }
            "--gap-ledger" => {
                i += 1;
                gap_ledger = Some(non_empty_path_arg(args, i, "--gap-ledger", "zero status")?);
            }
            "--gate" => {
                i += 1;
                gate = Some(non_empty_path_arg(args, i, "--gate", "zero status")?);
            }
            "--pr-guidance" => {
                i += 1;
                pr_guidance = Some(non_empty_path_arg(args, i, "--pr-guidance", "zero status")?);
            }
            "--recommendation-calibration" => {
                i += 1;
                recommendation_calibration = Some(non_empty_path_arg(
                    args,
                    i,
                    "--recommendation-calibration",
                    "zero status",
                )?);
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "zero status")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "zero status")?;
            }
            other => return Err(unknown_argument("zero status", other)),
        }
        i += 1;
    }

    let delta = delta.ok_or_else(|| ZERO_STATUS_REQUIRES_DELTA.to_string())?;
    Ok(RiprZeroStatusOptions {
        root,
        root_explicit,
        baseline,
        delta,
        gap_ledger,
        gate,
        pr_guidance,
        recommendation_calibration,
        out,
        out_md,
    })
}

fn parse_pr_evidence_ledger_options(args: &[String]) -> Result<PrEvidenceLedgerOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut pr_number = None;
    let mut base = None;
    let mut head = None;
    let mut labels = Vec::new();
    let mut gate = None;
    let mut baseline_delta = None;
    let mut zero_status = None;
    let mut pr_guidance = None;
    let mut gap_ledger = None;
    let mut recommendation_calibration = None;
    let mut agent_receipt = None;
    let mut coverage = None;
    let mut history = None;
    let mut out = PathBuf::from(output::pr_evidence_ledger::DEFAULT_PR_EVIDENCE_LEDGER_OUT);
    let mut out_md = PathBuf::from(output::pr_evidence_ledger::DEFAULT_PR_EVIDENCE_LEDGER_MD_OUT);
    let mut out_jsonl = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                root = reconcile_root(
                    &root,
                    root_explicit,
                    expect_path_value(args, i, "--root")?,
                    "pr-ledger record",
                )?;
                root_explicit = true;
            }
            "--pr-number" => {
                i += 1;
                pr_number = Some(non_empty_string_arg(
                    args,
                    i,
                    "--pr-number",
                    "pr-ledger record",
                )?);
            }
            "--base" => {
                i += 1;
                base = Some(non_empty_string_arg(args, i, "--base", "pr-ledger record")?);
            }
            "--head" => {
                i += 1;
                head = Some(non_empty_string_arg(args, i, "--head", "pr-ledger record")?);
            }
            "--label" => {
                i += 1;
                labels.push(non_empty_string_arg(
                    args,
                    i,
                    "--label",
                    "pr-ledger record",
                )?);
            }
            "--gate" => {
                i += 1;
                gate = Some(non_empty_path_arg(args, i, "--gate", "pr-ledger record")?);
            }
            "--baseline-delta" => {
                i += 1;
                baseline_delta = Some(non_empty_path_arg(
                    args,
                    i,
                    "--baseline-delta",
                    "pr-ledger record",
                )?);
            }
            "--zero-status" => {
                i += 1;
                zero_status = Some(non_empty_path_arg(
                    args,
                    i,
                    "--zero-status",
                    "pr-ledger record",
                )?);
            }
            "--pr-guidance" => {
                i += 1;
                pr_guidance = Some(non_empty_path_arg(
                    args,
                    i,
                    "--pr-guidance",
                    "pr-ledger record",
                )?);
            }
            "--gap-ledger" => {
                i += 1;
                gap_ledger = Some(non_empty_path_arg(
                    args,
                    i,
                    "--gap-ledger",
                    "pr-ledger record",
                )?);
            }
            "--recommendation-calibration" => {
                i += 1;
                recommendation_calibration = Some(non_empty_path_arg(
                    args,
                    i,
                    "--recommendation-calibration",
                    "pr-ledger record",
                )?);
            }
            "--agent-receipt" => {
                i += 1;
                agent_receipt = Some(non_empty_path_arg(
                    args,
                    i,
                    "--agent-receipt",
                    "pr-ledger record",
                )?);
            }
            "--coverage" => {
                i += 1;
                coverage = Some(non_empty_path_arg(
                    args,
                    i,
                    "--coverage",
                    "pr-ledger record",
                )?);
            }
            "--history" => {
                i += 1;
                history = Some(non_empty_path_arg(
                    args,
                    i,
                    "--history",
                    "pr-ledger record",
                )?);
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "pr-ledger record")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "pr-ledger record")?;
            }
            "--out-jsonl" => {
                i += 1;
                out_jsonl = Some(non_empty_path_arg(
                    args,
                    i,
                    "--out-jsonl",
                    "pr-ledger record",
                )?);
            }
            other => return Err(unknown_argument("pr-ledger record", other)),
        }
        i += 1;
    }

    if gate.is_none()
        && baseline_delta.is_none()
        && zero_status.is_none()
        && pr_guidance.is_none()
        && gap_ledger.is_none()
    {
        return Err(
            "pr-ledger record requires at least one of --gate, --baseline-delta, --zero-status, --pr-guidance, or --gap-ledger"
                .to_string(),
        );
    }

    // The `--out-jsonl` collision checks wait for root anchoring
    // (`refuse_pr_ledger_output_naming_input`): typed spellings are not the
    // files written when `--root` moves relative outputs.

    Ok(PrEvidenceLedgerOptions {
        root,
        root_explicit,
        pr_number: pr_number.ok_or_else(|| PR_LEDGER_REQUIRES_PR_NUMBER.to_string())?,
        base: base.ok_or_else(|| PR_LEDGER_REQUIRES_BASE.to_string())?,
        head: head.ok_or_else(|| PR_LEDGER_REQUIRES_HEAD.to_string())?,
        labels,
        gate,
        baseline_delta,
        zero_status,
        pr_guidance,
        gap_ledger,
        recommendation_calibration,
        agent_receipt,
        coverage,
        history,
        out,
        out_md,
        out_jsonl,
    })
}

/// Refuse a report destination that would replace a supplied input (#18180).
/// Runs after the outputs are anchored to the resolved root, so
/// it compares the paths the command will actually open and write; a parse-time
/// check would compare the typed, cwd-relative spellings.
fn refuse_pr_ledger_output_naming_input(options: &PrEvidenceLedgerOptions) -> Result<(), String> {
    refuse_output_naming_input(
        "pr-ledger record",
        &[("--out", &options.out), ("--out-md", &options.out_md)],
        &[
            ("--gate", options.gate.as_deref()),
            ("--baseline-delta", options.baseline_delta.as_deref()),
            ("--zero-status", options.zero_status.as_deref()),
            ("--pr-guidance", options.pr_guidance.as_deref()),
            ("--gap-ledger", options.gap_ledger.as_deref()),
            (
                "--recommendation-calibration",
                options.recommendation_calibration.as_deref(),
            ),
            ("--agent-receipt", options.agent_receipt.as_deref()),
            ("--coverage", options.coverage.as_deref()),
            ("--history", options.history.as_deref()),
        ],
    )?;
    if let Some(jsonl) = options.out_jsonl.as_ref() {
        let mut forbidden = vec![&options.out, &options.out_md];
        for input in [
            options.gate.as_ref(),
            options.baseline_delta.as_ref(),
            options.zero_status.as_ref(),
            options.pr_guidance.as_ref(),
            options.gap_ledger.as_ref(),
            options.recommendation_calibration.as_ref(),
            options.agent_receipt.as_ref(),
            options.coverage.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            forbidden.push(input);
        }
        if forbidden.iter().any(|path| {
            output::path::same_output_leaf(jsonl, path)
                || output::path::output_replaces_input(jsonl, path)
        }) {
            return Err(PR_LEDGER_JSONL_COLLISION.to_string());
        }
    }
    Ok(())
}

fn parse_pr_comments_plan_options(args: &[String]) -> Result<PrCommentsPlanOptions, String> {
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut pr_guidance = None;
    let mut existing_comments = None;
    let mut mode = output::pr_inline_comment_publish_plan::CommentMode::Off;
    let mut pull_request = None;
    let mut token_seen: Option<bool> = None;
    let mut write_seen: Option<bool> = None;
    let mut event_name = None;
    let mut head_repo = None;
    let mut base_repo = None;
    let mut token_available = false;
    let mut write_permission = true;
    let mut max_inline_comments =
        output::pr_inline_comment_publish_plan::DEFAULT_MAX_INLINE_COMMENTS;
    let mut out =
        PathBuf::from(output::pr_inline_comment_publish_plan::DEFAULT_COMMENT_PUBLISH_PLAN_OUT);
    let mut out_md =
        PathBuf::from(output::pr_inline_comment_publish_plan::DEFAULT_COMMENT_PUBLISH_PLAN_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "pr-comments plan")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "pr-comments plan",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--pr-guidance" => {
                i += 1;
                pr_guidance = Some(non_empty_path_arg(
                    args,
                    i,
                    "--pr-guidance",
                    "pr-comments plan",
                )?);
            }
            "--existing-comments" => {
                i += 1;
                existing_comments = Some(non_empty_path_arg(
                    args,
                    i,
                    "--existing-comments",
                    "pr-comments plan",
                )?);
            }
            "--mode" => {
                i += 1;
                mode = output::pr_inline_comment_publish_plan::CommentMode::parse(expect_value(
                    args, i, "--mode",
                )?)?;
            }
            "--pull-request" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--pull-request", "pr-comments plan")?;
                pull_request = Some(crate::cli::commands_numeric::parse_positive_u64(
                    &value,
                    "--pull-request",
                )?);
            }
            "--event-name" => {
                i += 1;
                event_name = Some(non_empty_string_arg(
                    args,
                    i,
                    "--event-name",
                    "pr-comments plan",
                )?);
            }
            "--head-repo" => {
                i += 1;
                head_repo = Some(non_empty_string_arg(
                    args,
                    i,
                    "--head-repo",
                    "pr-comments plan",
                )?);
            }
            "--base-repo" => {
                i += 1;
                base_repo = Some(non_empty_string_arg(
                    args,
                    i,
                    "--base-repo",
                    "pr-comments plan",
                )?);
            }
            "--token-available" | "--no-token" => {
                let available = args[i] == "--token-available";
                if token_seen.is_some_and(|prior| prior != available) {
                    return Err(crate::cli::usage_refusal::conflicting_flags(
                        &args[i],
                        "pr-comments plan takes either --token-available or --no-token, not both; pass only one",
                    ));
                }
                token_seen = Some(available);
                token_available = available;
            }
            "--write-permission" | "--no-write-permission" => {
                let granted = args[i] == "--write-permission";
                if write_seen.is_some_and(|prior| prior != granted) {
                    return Err(crate::cli::usage_refusal::conflicting_flags(
                        &args[i],
                        "pr-comments plan takes either --write-permission or --no-write-permission, not both; pass only one",
                    ));
                }
                write_seen = Some(granted);
                write_permission = granted;
            }
            "--max-inline-comments" => {
                i += 1;
                let value =
                    non_empty_string_arg(args, i, "--max-inline-comments", "pr-comments plan")?;
                max_inline_comments = crate::cli::commands_numeric::parse_non_negative_usize(
                    &value,
                    "--max-inline-comments",
                )?;
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "pr-comments plan")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "pr-comments plan")?;
            }
            other => return Err(unknown_argument("pr-comments plan", other)),
        }
        i += 1;
    }

    if max_inline_comments == 0 {
        return Err("pr-comments plan --max-inline-comments must be greater than zero; pass a whole number of 1 or more".to_string());
    }

    Ok(PrCommentsPlanOptions {
        root,
        root_explicit,
        pr_guidance,
        existing_comments,
        mode,
        pull_request,
        event_name,
        head_repo,
        base_repo,
        token_available,
        write_permission,
        max_inline_comments,
        out,
        out_md,
    })
}

fn parse_pr_review_front_panel_options(
    args: &[String],
) -> Result<PrReviewFrontPanelOptions, String> {
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut pr_guidance = None;
    let mut first_action = None;
    let mut assistant_proof = None;
    let mut assistant_health = None;
    let mut ledger = None;
    let mut baseline_delta = None;
    let mut zero_status = None;
    let mut gate_decision = None;
    let mut recommendation_calibration = None;
    let mut mutation_calibration = None;
    let mut coverage_frontier = None;
    let mut receipt = None;
    let mut out = PathBuf::from(output::pr_review_front_panel::DEFAULT_PR_REVIEW_FRONT_PANEL_OUT);
    let mut out_md =
        PathBuf::from(output::pr_review_front_panel::DEFAULT_PR_REVIEW_FRONT_PANEL_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "pr-review front-panel")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "pr-review front-panel",
                )?;
                root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--pr-guidance" => {
                i += 1;
                pr_guidance = Some(non_empty_path_arg(
                    args,
                    i,
                    "--pr-guidance",
                    "pr-review front-panel",
                )?);
            }
            "--first-action" => {
                i += 1;
                first_action = Some(non_empty_path_arg(
                    args,
                    i,
                    "--first-action",
                    "pr-review front-panel",
                )?);
            }
            "--assistant-proof" => {
                i += 1;
                assistant_proof = Some(non_empty_path_arg(
                    args,
                    i,
                    "--assistant-proof",
                    "pr-review front-panel",
                )?);
            }
            "--assistant-health" => {
                i += 1;
                assistant_health = Some(non_empty_path_arg(
                    args,
                    i,
                    "--assistant-health",
                    "pr-review front-panel",
                )?);
            }
            "--ledger" => {
                i += 1;
                ledger = Some(non_empty_path_arg(
                    args,
                    i,
                    "--ledger",
                    "pr-review front-panel",
                )?);
            }
            "--baseline-delta" => {
                i += 1;
                baseline_delta = Some(non_empty_path_arg(
                    args,
                    i,
                    "--baseline-delta",
                    "pr-review front-panel",
                )?);
            }
            "--zero-status" => {
                i += 1;
                zero_status = Some(non_empty_path_arg(
                    args,
                    i,
                    "--zero-status",
                    "pr-review front-panel",
                )?);
            }
            "--gate-decision" => {
                i += 1;
                gate_decision = Some(non_empty_path_arg(
                    args,
                    i,
                    "--gate-decision",
                    "pr-review front-panel",
                )?);
            }
            "--recommendation-calibration" => {
                i += 1;
                recommendation_calibration = Some(non_empty_path_arg(
                    args,
                    i,
                    "--recommendation-calibration",
                    "pr-review front-panel",
                )?);
            }
            "--mutation-calibration" => {
                i += 1;
                mutation_calibration = Some(non_empty_path_arg(
                    args,
                    i,
                    "--mutation-calibration",
                    "pr-review front-panel",
                )?);
            }
            "--coverage-frontier" => {
                i += 1;
                coverage_frontier = Some(non_empty_path_arg(
                    args,
                    i,
                    "--coverage-frontier",
                    "pr-review front-panel",
                )?);
            }
            "--receipt" => {
                i += 1;
                receipt = Some(non_empty_path_arg(
                    args,
                    i,
                    "--receipt",
                    "pr-review front-panel",
                )?);
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "pr-review front-panel")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "pr-review front-panel")?;
            }
            other => return Err(unknown_argument("pr-review front-panel", other)),
        }
        i += 1;
    }

    if pr_guidance.is_none()
        && first_action.is_none()
        && assistant_proof.is_none()
        && assistant_health.is_none()
        && ledger.is_none()
        && baseline_delta.is_none()
        && zero_status.is_none()
        && gate_decision.is_none()
        && recommendation_calibration.is_none()
        && mutation_calibration.is_none()
        && coverage_frontier.is_none()
        && receipt.is_none()
    {
        return Err(PR_REVIEW_FRONT_PANEL_REQUIRES_INPUT.to_string());
    }

    refuse_output_naming_input(
        "pr-review front-panel",
        &[("--out", &out), ("--out-md", &out_md)],
        &[
            ("--pr-guidance", pr_guidance.as_deref()),
            ("--first-action", first_action.as_deref()),
            ("--assistant-proof", assistant_proof.as_deref()),
            ("--assistant-health", assistant_health.as_deref()),
            ("--ledger", ledger.as_deref()),
            ("--baseline-delta", baseline_delta.as_deref()),
            ("--zero-status", zero_status.as_deref()),
            ("--gate-decision", gate_decision.as_deref()),
            (
                "--recommendation-calibration",
                recommendation_calibration.as_deref(),
            ),
            ("--mutation-calibration", mutation_calibration.as_deref()),
            ("--coverage-frontier", coverage_frontier.as_deref()),
            ("--receipt", receipt.as_deref()),
        ],
    )?;
    Ok(PrReviewFrontPanelOptions {
        root,
        pr_guidance,
        first_action,
        assistant_proof,
        assistant_health,
        ledger,
        baseline_delta,
        zero_status,
        gate_decision,
        recommendation_calibration,
        mutation_calibration,
        coverage_frontier,
        receipt,
        out,
        out_md,
    })
}

fn parse_coverage_grip_frontier_options(
    args: &[String],
) -> Result<CoverageGripFrontierOptions, String> {
    let mut coverage = None;
    let mut ledger = None;
    let mut baseline_delta = None;
    let mut zero_status = None;
    let mut out = PathBuf::from(output::coverage_grip_frontier::DEFAULT_COVERAGE_GRIP_FRONTIER_OUT);
    let mut out_md =
        PathBuf::from(output::coverage_grip_frontier::DEFAULT_COVERAGE_GRIP_FRONTIER_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--coverage" => {
                i += 1;
                coverage = Some(non_empty_path_arg(
                    args,
                    i,
                    "--coverage",
                    "coverage-grip frontier",
                )?);
            }
            "--ledger" => {
                i += 1;
                ledger = Some(non_empty_path_arg(
                    args,
                    i,
                    "--ledger",
                    "coverage-grip frontier",
                )?);
            }
            "--baseline-delta" => {
                i += 1;
                baseline_delta = Some(non_empty_path_arg(
                    args,
                    i,
                    "--baseline-delta",
                    "coverage-grip frontier",
                )?);
            }
            "--zero-status" => {
                i += 1;
                zero_status = Some(non_empty_path_arg(
                    args,
                    i,
                    "--zero-status",
                    "coverage-grip frontier",
                )?);
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "coverage-grip frontier")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "coverage-grip frontier")?;
            }
            other => return Err(unknown_argument("coverage-grip frontier", other)),
        }
        i += 1;
    }

    if ledger.is_none() && baseline_delta.is_none() && zero_status.is_none() {
        return Err(crate::cli::usage_refusal::missing_required(
            "--ledger",
            "coverage-grip frontier requires at least one of --ledger, --baseline-delta, or --zero-status",
        ));
    }

    refuse_output_naming_input(
        "coverage-grip frontier",
        &[("--out", &out), ("--out-md", &out_md)],
        &[
            ("--coverage", coverage.as_deref()),
            ("--ledger", ledger.as_deref()),
            ("--baseline-delta", baseline_delta.as_deref()),
            ("--zero-status", zero_status.as_deref()),
        ],
    )?;
    Ok(CoverageGripFrontierOptions {
        coverage,
        ledger,
        baseline_delta,
        zero_status,
        out,
        out_md,
    })
}

fn baseline_created_at() -> Result<String, String> {
    generated_at_unix_ms()
}

fn pr_review_front_panel_generated_at() -> Result<String, String> {
    generated_at_unix_ms()
}

fn comment_publish_plan_generated_at() -> Result<String, String> {
    generated_at_unix_ms()
}

fn policy_readiness_generated_at() -> Result<String, String> {
    generated_at_unix_ms()
}

pub(super) fn read_optional_text_for_report(label: &str, path: &Path) -> Result<String, String> {
    read_report_input_plain(label, path)
}

/// Raw-errno variant for the policy history, operations and promotion reports,
/// which still classify a missing input by the host's errno text
/// (`policy_history.rs`, `policy_operations.rs`, `policy_promotion.rs`).
pub(super) fn read_optional_text_with_errno_for_report(
    label: &str,
    path: &Path,
) -> Result<String, String> {
    crate::bounded_input::read_regular_artifact_text(path).map_err(|err| {
        format!(
            "read {label} {} failed: {err}",
            output::baseline_delta::display_path(path)
        )
    })
}

/// Collects the explicitly supplied report inputs that could not be read, so a
/// command can write its report and then refuse with exit 2 instead of
/// printing only `Wrote ...` for a typo'd path. A flag whose file may
/// legitimately be absent (an append-target history) reads without recording.
#[derive(Default)]
pub(super) struct SuppliedInputReads {
    failures: Vec<String>,
}

impl SuppliedInputReads {
    pub(super) fn read(&mut self, flag: &str, label: &str, path: &Path) -> Result<String, String> {
        let read = read_optional_text_for_report(label, path);
        if let Err(err) = &read {
            self.failures.push(format!("{flag}: {err}"));
        }
        read
    }

    /// [`Self::read`] on the raw-errno reader, for a report that still
    /// classifies a missing input by the host's errno text.
    pub(super) fn read_with_errno(
        &mut self,
        flag: &str,
        label: &str,
        path: &Path,
    ) -> Result<String, String> {
        let read = read_optional_text_with_errno_for_report(label, path);
        if let Err(err) = &read {
            self.failures.push(format!("{flag}: {err}"));
        }
        read
    }

    /// [`Self::read`] for a flag that must hold JSON: readable-but-malformed
    /// text is recorded too. The text is still returned so the report builds
    /// and discloses the input the way it always did.
    pub(super) fn read_json(
        &mut self,
        flag: &str,
        label: &str,
        path: &Path,
    ) -> Result<String, String> {
        // A JSON flag names a ripr artifact a shell redirect may have
        // written, so read it in the PowerShell 5.1 encodings too (#15936).
        let read = crate::bounded_input::read_regular_artifact_text(path).map_err(|err| {
            format!(
                "read {label} {} failed: {}",
                output::baseline_delta::display_path(path),
                crate::bounded_input::read_failure_detail(&err)
            )
        });
        if let Err(err) = &read {
            self.failures.push(format!("{flag}: {err}"));
        }
        let read = read?;
        if let Err(err) = serde_json::from_str::<serde_json::Value>(&read) {
            self.failures.push(format!(
                "{flag}: {label} {} is not valid JSON: {err}",
                output::baseline_delta::display_path(path)
            ));
        }
        Ok(read)
    }

    pub(super) fn finish(self, command: &str) -> Result<(), String> {
        if self.failures.is_empty() {
            return Ok(());
        }
        Err(format!(
            "{command} could not read {} supplied input{}: {}; the report was still written with that input marked unavailable. Pass an existing file holding valid JSON (or the file type the flag names) to each flag named, or drop the flag to leave that input out",
            self.failures.len(),
            if self.failures.len() == 1 { "" } else { "s" },
            self.failures.join("; ")
        ))
    }
}

/// A missing file reads `not found` (#9851 vocabulary) instead of the host's
/// errno text; other failures drop the `(os error N)` suffix.
fn read_report_input_plain(label: &str, path: &Path) -> Result<String, String> {
    crate::bounded_input::read_regular_artifact_text(path).map_err(|err| {
        format!(
            "read {label} {} failed: {}",
            output::baseline_delta::display_path(path),
            crate::bounded_input::read_failure_detail(&err)
        )
    })
}

/// [`read_report_input_plain`] with the not-found case kept separate, so the
/// front panel can say "missing" only when the path is really absent (#14553).
fn read_report_input_plain_typed(
    label: &str,
    path: &Path,
) -> Result<String, output::pr_review_front_panel::PanelInputError> {
    crate::bounded_input::read_regular_artifact_text(path).map_err(|err| {
        let detail = crate::bounded_input::read_failure_detail(&err);
        let detail = match detail.find(" (os error ") {
            Some(index) => detail[..index].to_string(),
            None => detail,
        };
        output::pr_review_front_panel::PanelInputError {
            not_found: err.kind() == std::io::ErrorKind::NotFound,
            message: format!(
                "read {label} {} failed: {detail}",
                output::baseline_delta::display_path(path)
            ),
        }
    })
}

/// Render report warnings in the sibling `baseline create` stderr style
/// (#9824): a `Warnings: <n>` count line followed by one `Warning: <text>`
/// line per entry. Returns an empty string when there is nothing to warn
/// about. Split from emission so tests can pin the non-empty-stderr contract
/// without capturing process stderr.
fn render_report_warnings(warnings: &[String]) -> String {
    if warnings.is_empty() {
        return String::new();
    }
    let mut out = format!("Warnings: {}\n", warnings.len());
    for warning in warnings {
        out.push_str(&format!("Warning: {warning}\n"));
    }
    out
}

/// Echo a report's warnings to stderr. The recovery-router commands (#9856)
/// reuse this so a run that routed from missing inputs is visible to
/// interactive users and `2>&1` CI logs, not only inside the written report.
/// Exit codes and report contents are unchanged.
pub(super) fn emit_report_warnings(warnings: &[String]) {
    let rendered = render_report_warnings(warnings);
    if !rendered.is_empty() {
        eprint!("{rendered}");
    }
}

fn read_optional_manifest_for_report(
    root: &Path,
    manifest: &Path,
) -> Option<Result<String, String>> {
    if !manifest.is_absolute() {
        // The default manifest is checkout content: share the contained,
        // regular-file read the other suppressions loaders use (#15546).
        return crate::output::suppressions::read_root_manifest(root, manifest).transpose();
    }
    let read_path = manifest.to_path_buf();
    // The absolute path is the one the user names, so it is read through the
    // regular-file reader: the relative path above already refuses a
    // non-regular file, and one rule covers both (#19227).
    match crate::bounded_input::read_regular_input(&read_path) {
        Ok(text) => Some(Ok(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => Some(Err(format!(
            "read suppression manifest {} failed: {err}; check that the file is readable, or pass --manifest naming a readable manifest",
            output::suppression_health::display_path(&read_path)
        ))),
    }
}

/// Refuse, before anything is written, an output flag that names one of the
/// command's own input files (#14312): the write would silently replace the
/// evidence the user wants to rerun from. Shared by every artifact report
/// command so the rule and wording live in one place.
fn refuse_output_naming_input(
    command: &str,
    outputs: &[(&str, &Path)],
    inputs: &[(&str, Option<&Path>)],
) -> Result<(), String> {
    for (out_flag, out_path) in outputs {
        for (in_flag, in_path) in inputs {
            let Some(in_path) = in_path else {
                continue;
            };
            if output::path::output_replaces_input(out_path, in_path) {
                return Err(format!(
                    "{command} {out_flag} {} names the same file as {in_flag}; writing there would replace that input. Pass a different {out_flag} path",
                    output::path::human_path(out_path)
                ));
            }
        }
    }
    Ok(())
}

fn non_empty_path_arg(
    args: &[String],
    index: usize,
    flag: &str,
    command: &str,
) -> Result<PathBuf, String> {
    let value = non_empty_string_arg(args, index, flag, command)?;
    Ok(PathBuf::from(value))
}

fn non_empty_string_arg(
    args: &[String],
    index: usize,
    flag: &str,
    command: &str,
) -> Result<String, String> {
    let value = expect_value(args, index, flag)?;
    if value.trim().is_empty() {
        let message = format!("{command} {flag} requires a non-empty value");
        crate::cli::usage_refusal::note_missing_value(flag, &message);
        Err(message)
    } else {
        Ok(value.to_string())
    }
}

pub(super) const OUTCOME_FORMAT_NAMES: &[&str] = &["md", "markdown", "text", "json"];

fn parse_outcome_format(value: &str) -> Result<OutcomeFormat, String> {
    match value {
        "md" | "markdown" | "text" => Ok(OutcomeFormat::Markdown),
        "json" => Ok(OutcomeFormat::Json),
        _ => Err(unknown_value("outcome format", value, OUTCOME_FORMAT_NAMES)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiffReportFormat {
    Human,
    Json,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DiffOptions {
    root: PathBuf,
    /// `true` when `--root` was typed, so implicit workspace-root resolution
    /// must not rewrite `.` (#8872). Same opt-out as `ripr check`.
    root_explicit: bool,
    /// `None` when `--base` was omitted; resolved by the loader's base
    /// authority at run time, never defaulted to a literal branch here.
    base: Option<String>,
    head: String,
    mode: Mode,
    format: DiffReportFormat,
    include_unchanged_tests: bool,
    explicit: CheckInputExplicit,
}

/// The `ripr diff --json` refusal envelope keys its document with the diff
/// report's schema version (#7331). Owner: the `DiffReport.schema_version`
/// literal in `output/diff_report.rs` (pinned there by the output-contract
/// version gate), mirrored here because the report value exists only on the
/// success path.
const DIFF_REFUSAL_SCHEMA_VERSION: &str = "0.1";

pub(super) fn diff(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_diff_help();
        return Ok(());
    }
    let mut options = parse_diff_options(args)?;
    let json = matches!(options.format, DiffReportFormat::Json);
    // #8872: same implicit root `ripr check` uses; `--root .` opts out. A
    // resolution failure is a post-argv failure, so a JSON run still gets the
    // refusal envelope (#7331), keyed to the root as typed.
    let typed_root = options.root.clone();
    if let Err(error) = resolve_implicit_command_root(&mut options.root, options.root_explicit) {
        if !json {
            return Err(error);
        }
        return Err(crate::cli::commands_context::refuse_json_envelope(
            DIFF_REFUSAL_SCHEMA_VERSION,
            "diff",
            Some(options.mode.as_str()),
            &typed_root,
            options.base.as_deref(),
            crate::core_error::CoreError::from(error),
        ));
    }
    // #15249: a missing or non-directory `--root` is the shared root refusal
    // before config loading or default-base resolution, so it is not reported
    // as an unresolvable base (which would misdirect the caller to `--base`).
    if let Err(error) = crate::cli::commands_context::ensure_command_root(&options.root, "diff") {
        if !json {
            return Err(error);
        }
        return Err(crate::cli::commands_context::refuse_json_envelope(
            DIFF_REFUSAL_SCHEMA_VERSION,
            "diff",
            Some(options.mode.as_str()),
            &options.root,
            options.base.as_deref(),
            crate::core_error::CoreError::repository_root_unusable(error),
        ));
    }
    // #7331: every post-argv-parse failure of a JSON diff run writes the
    // shared refusal envelope (the diff report's own schema version) to
    // stdout before the prose error reaches stderr. Argv usage errors above
    // stay prose-only. Config loading comes first and has no merged mode
    // yet, so its refusal names the parsed mode.
    let config = load_for_root(&options.root).map_err(|err| {
        let error = crate::cli::commands_context::config_load_refusal(&options.root, err);
        if !json {
            return error.to_string();
        }
        crate::cli::commands_context::refuse_json_envelope(
            DIFF_REFUSAL_SCHEMA_VERSION,
            "diff",
            Some(options.mode.as_str()),
            &options.root,
            options.base.as_deref(),
            error,
        )
    })?;
    // Effective mode after config merging: `run_diff_check_from_file`
    // applies `config.analysis.mode()` unless `--mode` was explicit, and a
    // later refusal must name the mode the check actually ran with, not
    // the pre-merge default (#7331 review).
    let effective_mode = if options.explicit.mode {
        options.mode.clone()
    } else {
        config
            .analysis
            .mode()
            .cloned()
            .unwrap_or_else(|| options.mode.clone())
    };
    let refuse = |error: crate::core_error::CoreError| -> String {
        if !json {
            return error.to_string();
        }
        crate::cli::commands_context::refuse_json_envelope(
            DIFF_REFUSAL_SCHEMA_VERSION,
            "diff",
            Some(effective_mode.as_str()),
            &options.root,
            options.base.as_deref(),
            error,
        )
    };
    // #3952 / RIPR-SPEC-0084: an omitted --base resolves the repository's
    // default branch through the same authority as `ripr check`, and an
    // explicit one is verified there, instead of assuming `origin/main`.
    // The typed core keeps the refusal identity (`base_unresolvable` /
    // `repository_root_unusable`) that the String wrapper would flatten
    // (#7331); Display is a pure projection, so stderr prose is unchanged.
    let base = analysis::resolve_effective_base_core(&options.root, options.base.as_deref(), None)
        .map_err(&refuse)?;
    let diff_text = analysis::load_diff_range(&options.root, &base, &options.head)
        .map_err(|err| refuse(crate::core_error::CoreError::from(err)))?;
    let changed_files = diff_changed_files_from_text(&diff_text);
    let diff_file = crate::app::temp_diff::write_temporary_diff_file(&diff_text)
        .map_err(|err| refuse(crate::core_error::CoreError::from(err)))?;

    let check_result = run_diff_check_from_file(&options, &base, &config, &diff_file);
    let _ = std::fs::remove_file(&diff_file);
    // The temporary diff lives in a per-invocation private directory
    // (#2102); remove it too so runs do not accumulate empty dirs.
    if let Some(parent) = diff_file.parent() {
        let _ = std::fs::remove_dir(parent);
    }
    let output = check_result.map_err(|err| refuse(crate::core_error::CoreError::from(err)))?;

    let report = output::diff_report::build_diff_report(
        &output,
        &base,
        &options.head,
        changed_files,
        diff_receipt_path(&base, &options.head),
    );
    match options.format {
        DiffReportFormat::Human => {
            print!("{}", output::diff_report::render_diff_report_human(&report))
        }
        DiffReportFormat::Json => {
            print!("{}", output::diff_report::render_diff_report_json(&report)?)
        }
    }
    // Preserve the already-rendered report, including supported subjects in
    // an unsupported input. A second refusal would corrupt JSON stdout.
    crate::cli::commands_context::analysis_outcome_exit_result(
        "diff",
        output.analysis_outcome.as_ref(),
    )
}

fn parse_diff_options(args: &[String]) -> Result<DiffOptions, String> {
    let mut options = DiffOptions {
        root: PathBuf::from("."),
        root_explicit: false,
        base: None,
        head: "HEAD".to_string(),
        mode: Mode::Draft,
        format: DiffReportFormat::Human,
        include_unchanged_tests: true,
        explicit: CheckInputExplicit::default(),
    };

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &options.root,
                    options.root_explicit,
                    expect_value(args, i, "--root")?,
                    "diff",
                )?;
                options.root = reconciled;
                options.root_explicit = true;
            }
            "--base" => {
                i += 1;
                options.base = Some(expect_value(args, i, "--base")?.to_string());
            }
            "--head" => {
                i += 1;
                options.head = expect_value(args, i, "--head")?.to_string();
            }
            "--mode" => {
                i += 1;
                options.mode = parse_mode(expect_value(args, i, "--mode")?)?;
                options.explicit.mode = true;
            }
            "--format" => {
                i += 1;
                options.format = parse_diff_format(expect_value(args, i, "--format")?)?;
            }
            "--json" => options.format = DiffReportFormat::Json,
            "--no-unchanged-tests" => {
                options.include_unchanged_tests = false;
                options.explicit.include_unchanged_tests = true;
            }
            other => return Err(unknown_argument("diff", other)),
        }
        i += 1;
    }

    if options
        .base
        .as_deref()
        .is_some_and(|base| base.trim().is_empty())
    {
        return Err(crate::cli::usage_refusal::empty_value(
            "--base",
            "diff --base requires a non-empty revision",
        ));
    }
    if options.head.trim().is_empty() {
        return Err(crate::cli::usage_refusal::empty_value(
            "--head",
            "diff --head requires a non-empty revision",
        ));
    }

    Ok(options)
}

fn parse_diff_format(value: &str) -> Result<DiffReportFormat, String> {
    match value {
        "human" | "text" | "md" | "markdown" => Ok(DiffReportFormat::Human),
        "json" => Ok(DiffReportFormat::Json),
        // Share the enum-value diagnostic and near-miss suggestion with
        // pilot and outcome without changing diff's accepted aliases.
        _ => Err(unknown_value(
            "diff format",
            value,
            &["human", "text", "md", "markdown", "json"],
        )),
    }
}

fn run_diff_check_from_file(
    options: &DiffOptions,
    base: &str,
    config: &RiprConfig,
    diff_file: &Path,
) -> Result<app::CheckOutput, String> {
    let mut input = CheckInput {
        root: options.root.clone(),
        base: Some(base.to_string()),
        diff_file: Some(diff_file.to_path_buf()),
        mode: options.mode.clone(),
        format: OutputFormat::Json,
        include_unchanged_tests: options.include_unchanged_tests,
        perl_facts_path: None,
        suppression_policy: None,
        git_timeout: None,
        git_candidate: None,
        scope: crate::analysis::DiffScopeFilter::default(),
    };
    apply_to_check_input(&mut input, config, options.explicit);
    app::check_workspace_with_config(input, config)
}

fn diff_changed_files_from_text(diff_text: &str) -> Vec<output::diff_report::DiffChangedFile> {
    analysis::parse_unified_diff(diff_text)
        .into_iter()
        .map(|file| {
            let added_lines = file
                .added_lines
                .iter()
                .map(|line| line.line)
                .collect::<Vec<_>>();
            let removed_lines = file
                .removed_lines
                .iter()
                .map(|line| line.line)
                .collect::<Vec<_>>();
            output::diff_report::DiffChangedFile {
                // Rendering policy lives in the output layer; this stays an
                // adapter. The internal `PathBuf` remains platform-native for
                // filesystem joins.
                path: output::diff_report::portable_relative_path(&file.path),
                added_count: added_lines.len(),
                removed_count: removed_lines.len(),
                added_lines,
                removed_lines,
            }
        })
        .collect()
}

fn diff_receipt_path(base: &str, head: &str) -> String {
    format!(
        "target/ripr/receipts/diff-first-{}-{}.json",
        sanitize_ref_for_path(base),
        sanitize_ref_for_path(head)
    )
}

fn sanitize_ref_for_path(value: &str) -> String {
    let sanitized = value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    if sanitized.is_empty() {
        "ref".to_string()
    } else {
        sanitized
    }
}

/// A flag-shaped token can still name a file such as `-generated.rs:42`.
fn is_finding_selector_argument(value: &str) -> bool {
    !value.starts_with('-')
        || value.rsplit_once(':').is_some_and(|(file, line)| {
            !file.is_empty() && !line.is_empty() && line.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn take_flagged_finding_selector(
    command: &str,
    args: &[String],
    i: &mut usize,
    selector: &mut Option<String>,
) -> Result<(), String> {
    let flag = &args[*i];
    if selector.is_some() {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            flag,
            &format!("ripr {command} takes one finding selector; pass it only once"),
        ));
    }
    *i += 1;
    let value = expect_value(args, *i, flag)?;
    if value.trim().is_empty() || !is_finding_selector_argument(value) {
        return Err(crate::cli::parse::missing_value(flag));
    }
    *selector = Some(value.to_string());
    Ok(())
}

pub(super) fn explain(args: &[String]) -> Result<(), String> {
    let mut input = CheckInput::default();
    let mut explicit = CheckInputExplicit::default();
    let mut selector: Option<String> = None;
    // RIPR-SPEC-0140: `--from` loads a previously written check artifact
    // instead of re-running the pipeline. Scope flags passed alongside it
    // are assertions verified against the recording, not overrides.
    // `--mode` and `--no-unchanged-tests` feed the identity recomputation:
    // an artifact recorded with non-default values is only consumable when
    // the same values resolve here (flag or config).
    let mut from_artifact: Option<PathBuf> = None;
    let mut base_explicitly_provided = false;
    // `--worktree` matches `ripr check --worktree`: the finding may come
    // from uncommitted edits the committed-history diff never sees.
    let mut worktree = false;
    let mut committed = false;
    // #8739: same meaning as `ripr check --quiet`: stderr progress only.
    let mut quiet = false;
    // #12104: `--format human` (default) or `agent`.
    let mut format = app::ExplainFormat::Human;
    let mut root_explicitly_provided = false;
    // #9340: same `--path`/`--exclude` narrowing `ripr check` binds, so a
    // pasted drill-in from a scoped oversized-diff run re-analyzes the same
    // files instead of tripping `diff_scope_oversized`.
    let mut scope_include: Vec<String> = Vec::new();
    let mut scope_exclude: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--quiet" => quiet = true,
            "--format" => {
                i += 1;
                format = parse_explain_format(expect_value(args, i, "--format")?)?;
            }
            "--root" => {
                i += 1;
                let value = expect_value(args, i, "--root")?;
                let reconciled =
                    reconcile_root(&input.root, root_explicitly_provided, value, "explain")?;
                input.root = reconciled;
                root_explicitly_provided = true;
            }
            "--base" => {
                i += 1;
                input.base = Some(expect_value(args, i, "--base")?.to_string());
                base_explicitly_provided = true;
            }
            "--diff" => {
                i += 1;
                input.diff_file = Some(PathBuf::from(expect_value(args, i, "--diff")?));
            }
            "--from" => {
                i += 1;
                from_artifact = Some(PathBuf::from(expect_value(args, i, "--from")?));
            }
            "--worktree" => worktree = true,
            "--committed" => committed = true,
            "--mode" => {
                i += 1;
                input.mode = parse_mode(expect_value(args, i, "--mode")?)?;
                explicit.mode = true;
            }
            "--no-unchanged-tests" => {
                input.include_unchanged_tests = false;
                explicit.include_unchanged_tests = true;
            }
            "--perl-facts" => {
                i += 1;
                input.perl_facts_path = Some(PathBuf::from(expect_value(args, i, "--perl-facts")?));
            }
            "--suppression-policy" => {
                i += 1;
                input.suppression_policy = Some(PathBuf::from(expect_value(
                    args,
                    i,
                    "--suppression-policy",
                )?));
            }
            "--path" => {
                i += 1;
                scope_include.push(expect_value(args, i, "--path")?.to_string());
            }
            "--exclude" => {
                i += 1;
                scope_exclude.push(expect_value(args, i, "--exclude")?.to_string());
            }
            "--help" | "-h" => {
                help::print_explain_help();
                return Ok(());
            }
            "--at" => take_flagged_finding_selector("explain", args, &mut i, &mut selector)?,
            value if selector.is_none() && is_finding_selector_argument(value) => {
                selector = Some(value.to_string());
            }
            other => return Err(unknown_argument("explain", other)),
        }
        i += 1;
    }
    bind_diff_scope_flags(&mut input, scope_include, scope_exclude)?;
    // #4319: the synopsis reads `[--base REV|--diff PATH]` — alternatives —
    // but the loader gives `--diff` precedence and never validates `--base`
    // beside it, so both flags on one command line silently analyzed the
    // diff while appearing to assert the base. Fail at parse time, before
    // any pipeline run. Only the fresh path conflicts: beside `--from`, both
    // flags are assertions verified against the recording (RIPR-SPEC-0140),
    // so that verification path is intentionally left alone.
    if from_artifact.is_none() && base_explicitly_provided && input.diff_file.is_some() {
        return Err(base_with_diff_conflict_error("explain"));
    }
    drill_in_scope_conflict(
        "explain",
        worktree,
        committed,
        input.diff_file.is_some(),
        from_artifact.is_some(),
    )?;
    if selector.is_none() && !worktree && !committed {
        return Err(missing_selector_error(
            "missing finding selector",
            "ripr check --json",
        ));
    }
    // #8872: the implicit workspace root `ripr check` uses (this subsumes the
    // `--worktree` resolution); `--root .` opts out. A member-relative
    // `file:line` selector binds to the invocation directory.
    let prefix = resolve_implicit_command_root(&mut input.root, root_explicitly_provided)?;
    // With `--from` or `--diff` the named file need not exist in the working
    // tree (for example a file the diff deletes), so a selector that binds to
    // nothing is not refused. It is anchored to the invocation directory
    // instead (never left as a bare suffix that could match a sibling member's
    // finding); with an unmoved root it is used as typed.
    let replay = from_artifact.is_some() || input.diff_file.is_some();
    let selector = selector
        .map(|item| bind_member_drill_in_selector(prefix.as_deref(), &input.root, item, replay))
        .transpose()?;
    let config = load_for_root(&input.root)?;
    apply_to_check_input(&mut input, &config, explicit);
    let worktree_from_default =
        !worktree && dirty_tree_default_is_worktree(&input, from_artifact.is_some(), committed);
    let worktree = worktree || worktree_from_default;
    let Some(selector) = selector else {
        return Err(missing_selector_error(
            "missing finding selector",
            &app::finding_navigation_with_worktree(&input, None, explicit.mode, worktree)
                .list_command(),
        ));
    };
    let asserted_base = if base_explicitly_provided {
        input.base.clone()
    } else {
        None
    };
    // #4319: `--diff -` reads the diff from stdin. On an attached terminal
    // that blocks until EOF with no visible sign of why, so the cli adapter
    // discloses the read before dispatching; the analysis loader itself
    // stays silent for library callers.
    // #7352: a fresh explain run re-executes the full check pipeline to
    // resolve one finding id; on a cold large repository the silent window
    // looked like a hang. The same stderr-only stage lines `ripr check`
    // projects disclose the work without touching machine stdout. The
    // `--from` artifact path runs no pipeline and wires no sink.
    // `--quiet` / `RIPR_QUIET` always silence it. `--format agent` is the
    // compact report a coding agent reads, so it takes the same machine-format
    // default as `ripr check --format agent`: silent on a non-terminal stderr
    // unless `RIPR_PROGRESS` asks for the stream. The agent loop follows the
    // `next=ripr explain ...` line check prints, which carries no `--quiet`.
    if from_artifact.is_some()
        && input.suppression_policy.is_some()
        && format == app::ExplainFormat::Agent
    {
        return Err("`ripr explain --format agent` cannot apply `--suppression-policy` to a `--from` replay, so a suppressed finding could print as open; drop `--from` or `--suppression-policy`".to_string());
    }
    let machine_format = format == app::ExplainFormat::Agent;
    let progress = (!crate::cli::progress::progress_silenced(quiet, machine_format)).then(|| {
        crate::cli::progress::CliProgressSink::for_stderr(
            crate::cli::progress::stderr_interactive(),
            crate::cli::progress::ProgressPolicy::STANDARD,
        )
    });
    let progress_sink = progress
        .as_ref()
        .map(|sink| sink as &dyn app::AnalysisProgressSink);
    let rendered = match from_artifact.as_deref() {
        Some(artifact_path) => app::explain_finding_from_artifact_with_navigation_mode(
            input,
            &selector,
            &config,
            artifact_path,
            asserted_base.as_deref(),
            explicit.mode,
            format,
        )?,
        None => {
            disclose_attached_terminal_stdin_read(input.diff_file.as_deref());
            app::explain_finding_with_config_navigation_mode_and_progress(
                input,
                &selector,
                &config,
                explicit.mode,
                worktree,
                worktree_from_default,
                app::ExplainRun {
                    format,
                    sink: progress_sink,
                },
            )?
        }
    };
    // #7352 review: producer `completed` is held until `commit_success`;
    // without this call the dropped sink projects `ripr progress: failed`
    // despite the successful render, exactly the `ripr check` contract the
    // stage lines borrow.
    if let Some(progress) = &progress {
        progress.commit_success();
    }
    println!("{rendered}");
    Ok(())
}

/// `ripr explain --format`: the human explanation or the compact agent lines
/// (#12104). `json` is deliberately not offered: `ripr context` is the JSON
/// route for one finding, and the refusal says so.
fn parse_explain_format(value: &str) -> Result<app::ExplainFormat, String> {
    match value {
        "human" | "text" => Ok(app::ExplainFormat::Human),
        "agent" => Ok(app::ExplainFormat::Agent),
        "json" => {
            let message = "`ripr explain --format json` is not offered; use `ripr context --at <finding-id>` for the JSON packet, or `--format agent` for compact lines"
                .to_string();
            // #11584: a JSON-requesting caller gets the typed refusal too.
            crate::cli::usage_refusal::note_unknown_value(
                "json",
                &message,
                Some("ripr explain --help"),
            );
            Err(message)
        }
        other => Err(unknown_value(
            "explain format",
            other,
            &["human", "text", "agent"],
        )),
    }
}

/// The selector-less `explain`/`context` error. `listing` lists finding ids
/// for the same scope: a `--worktree` run names a worktree-scoped listing,
/// since plain `ripr check --json` omits findings only uncommitted edits
/// produce.
pub(super) fn missing_selector_error(what: &str, listing: &str) -> String {
    format!(
        "{what}; pass a finding id (e.g. `probe:src_lib.rs:error_path:abc123`) or `file:line`. Run `{listing}` to list finding ids"
    )
}

/// #8872/#8902: bind a member-relative `file:line` drill-in selector (`explain`
/// and `context`) to the invocation directory. With `--from`/`--diff`
/// (`replay`) the named file need not exist in the working tree (for example a
/// file the diff deletes), so a selector that binds to nothing is not refused:
/// it is anchored to the invocation directory instead (never left as a bare
/// suffix that could match a sibling member's finding); with an unmoved root it
/// is used as typed.
fn bind_member_drill_in_selector(
    prefix: Option<&str>,
    root: &Path,
    item: String,
    replay: bool,
) -> Result<String, String> {
    match check::bind_member_selector_item(prefix, root, &item) {
        Err(_) if replay => match prefix {
            Some(prefix) => {
                // Normalize `./` first so `./pkg/x.rs:2` is not prefixed twice.
                let bare = item.trim_start_matches("./");
                let anchored = if bare.starts_with(&format!("{prefix}/")) {
                    bare.to_string()
                } else {
                    format!("{prefix}/{bare}")
                };
                match anchored.rsplit_once(':') {
                    Some((file, _)) => {
                        check::refuse_root_shadowed_selector(root, file).map(|()| anchored)
                    }
                    None => Ok(anchored),
                }
            }
            None => Ok(item),
        },
        bound => bound,
    }
}

/// `ripr check` reads the working tree by default when it holds uncommitted
/// tracked edits, and prints finding ids from that run. `explain`/`context`
/// must resolve those ids against the same subject, so a live-repository
/// drill-in without a supplied scope (`--diff`, `--from`, candidate tree)
/// follows the shared `app::diff_source` default instead of re-analysing
/// committed history only.
pub(super) fn dirty_tree_default_is_worktree(
    input: &CheckInput,
    from_artifact: bool,
    committed: bool,
) -> bool {
    !committed
        && !from_artifact
        && input.diff_file.is_none()
        && input.git_candidate.is_none()
        && app::diff_source::select_live_diff_source(
            &input.root,
            app::diff_source::DiffSourceRequest::Default,
            input.git_timeout,
        )
        .is_working_tree()
}

/// Bind `--path`/`--exclude` onto a drill-in command's [`CheckInput`] (#9340).
/// Empty vectors leave the unrestricted default. Pattern errors use the same
/// [`crate::analysis::DiffScopeFilter::new`] messages `ripr check` prints.
pub(super) fn bind_diff_scope_flags(
    input: &mut CheckInput,
    include: Vec<String>,
    exclude: Vec<String>,
) -> Result<(), String> {
    if include.is_empty() && exclude.is_empty() {
        return Ok(());
    }
    input.scope = crate::analysis::DiffScopeFilter::new(include, exclude)?;
    Ok(())
}

/// Explicit live sources are mutually exclusive and cannot override a supplied
/// diff or an artifact. These are argv errors, before root or input reads.
pub(super) fn drill_in_scope_conflict(
    command: &str,
    worktree: bool,
    committed: bool,
    diff_file: bool,
    from_artifact: bool,
) -> Result<(), String> {
    if committed && worktree {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            "--worktree",
            &format!(
                "{command} --committed and --worktree select different diff sources; pass one"
            ),
        ));
    }
    if committed && diff_file {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            "--committed",
            &format!("{command} --committed cannot be combined with --diff"),
        ));
    }
    if committed && from_artifact {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            "--committed",
            &format!(
                "{command} --committed cannot be combined with --from: the artifact already records the diff it was written from"
            ),
        ));
    }
    if worktree && diff_file {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            "--worktree",
            &format!("{command} --worktree cannot be combined with --diff"),
        ));
    }
    if worktree && from_artifact {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            "--worktree",
            &format!(
                "{command} --worktree cannot be combined with --from: the artifact already records the diff it was written from"
            ),
        ));
    }
    Ok(())
}

/// `ripr pr-summary` — binary-first PR readiness summary (Campaign 31 item 8).
/// Composes existing RIPR artifacts into a PR evidence summary. Does NOT run
/// analysis or invoke Cargo. The canonical downstream replacement for
/// `cargo xtask ripr-pr-summary`.
pub(super) use pr_summary_command::pr_summary;

/// `ripr annotations` — binary-first GitHub Actions annotations (item 8b).
/// Reads comments.json and emits `::warning` annotation lines. The canonical
/// downstream replacement for `cargo xtask ripr-annotations`.
pub(super) use annotations_command::annotations;

/// `ripr pr-evidence` — binary-first PR evidence packet (Campaign 31 item 8c).
/// Writes the PR diff, runs an in-process RIPR check, and composes the result
/// into a PR evidence packet. The canonical downstream replacement for
/// `cargo xtask ripr-pr`. Unlike the xtask, it calls `check_workspace`
/// directly instead of shelling out to `cargo run -p ripr -- check`.
pub(super) use pr_evidence_command::pr_evidence;

/// `ripr impacted-evidence` — binary-first mutation-routing evidence (item 8e).
/// Reads PR evidence + labels and emits routing decision JSON + Markdown.
pub(super) use impacted_evidence_command::impacted_evidence;

/// `ripr plus` — binary-first RIPR+ repo receipt (composition-only).
/// Composes the repo-wide RIPR+ quality-gate receipt from a pre-computed
/// `repo-exposure-summary-json` or `--gap-ledger` artifact. The canonical
/// downstream replacement for `cargo xtask ripr-plus`. Unlike the xtask, it
/// is artifact-composition-only and does not run an in-process full-repo scan.
pub(super) use ripr_plus_command::ripr_plus;

#[cfg(test)]
mod tests;
