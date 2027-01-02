//! `pr-ledger` CLI adapter.

use crate::cli::commands_options::PrEvidenceLedgerOptions;
use crate::cli::commands_timestamps::generated_at_unix_ms;
use crate::cli::help;
use crate::cli::parse::{expect_path_value, reconcile_root};
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::output;
use std::path::PathBuf;

use super::super::{
    anchor_contained_output, maybe_append_jsonl, read_optional_text_for_report,
    refuse_output_naming_input, resolve_implicit_command_root, write_text_file,
};
use super::super::{non_empty_path_arg, non_empty_string_arg};

/// Missing-required-input refusals (#14076). Each names where the value comes
/// from, so the reader is not left at "requires X". The exact text is pinned
/// by `tests/cli_error_message_snapshots.rs`.
pub(crate) const PR_LEDGER_JSONL_COLLISION: &str = "pr-ledger record --out-jsonl must not be the same path as --out, --out-md, or an evidence input";
pub(crate) const PR_LEDGER_REQUIRES_PR_NUMBER: &str = "pr-ledger record requires --pr-number <value>; pass the pull request number or a local identifier, for example `--pr-number 123`";
pub(crate) const PR_LEDGER_REQUIRES_BASE: &str = "pr-ledger record requires --base <revision>; pass the pull request's base commit, for example `--base origin/main`";
pub(crate) const PR_LEDGER_REQUIRES_HEAD: &str = "pr-ledger record requires --head <revision>; pass the pull request's head commit, for example `--head HEAD`";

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
    record(rest)
}

fn record(args: &[String]) -> Result<(), String> {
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
        generated_at: generated_at_unix_ms()?,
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

pub(crate) fn parse_pr_evidence_ledger_options(
    args: &[String],
) -> Result<PrEvidenceLedgerOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "pr-ledger record",
        &[
            "--pr-number",
            "--base",
            "--head",
            "--gate",
            "--baseline-delta",
            "--zero-status",
            "--pr-guidance",
            "--gap-ledger",
            "--recommendation-calibration",
            "--agent-receipt",
            "--coverage",
            "--history",
            "--out",
            "--out-md",
            "--out-jsonl",
        ],
        &["--root", "--label"],
    )?;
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
pub(crate) fn refuse_pr_ledger_output_naming_input(
    options: &PrEvidenceLedgerOptions,
) -> Result<(), String> {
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
