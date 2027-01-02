//! CLI adapter for `ripr first-action` (#4854 extraction).

use crate::cli::commands_options::*;
use crate::cli::commands_timestamps::generated_at_unix_ms;
use crate::cli::help;
use crate::cli::parse::reconcile_root;
use crate::cli::suggest::unknown_argument;
use crate::output;
use std::path::PathBuf;

use super::{emit_report_warnings, read_optional_text_for_report, write_text_file};
use super::{non_empty_path_arg, non_empty_string_arg};

pub(in crate::cli) fn first_action(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_first_action_help();
        return Ok(());
    }

    let mut options = parse_first_action_options(args)?;
    let root = std::path::Path::new(&options.root);
    output::first_run_ledger::check_output_path(&options.out, root, false)?;
    output::first_run_ledger::check_output_path(&options.out_md, root, false)?;
    let packet_base = std::env::var(output::first_run_ledger::PACKET_BASE).ok();
    let path = options.gap_ledger.as_deref().unwrap_or_else(|| {
        std::path::Path::new(output::gap_decision_ledger::DEFAULT_GAP_DECISION_LEDGER_OUT)
    });
    let transaction = if packet_base.is_some() {
        output::first_run_ledger::Transaction::acquire(path, root)?
    } else {
        None
    };
    if let (Some(owner), Some(base)) = (&transaction, packet_base) {
        let selected = owner.select(path, root, &base)?;
        if options.gap_ledger.is_some() || selected.is_file() {
            options.gap_ledger = Some(selected);
            if !base.is_empty() {
                options.gap_base = Some(base);
            }
        }
    }
    let pr_guidance_path = options
        .pr_guidance
        .as_ref()
        .map(|path| output::first_useful_action::display_path(path));
    let assistant_proof_path = options
        .assistant_proof
        .as_ref()
        .map(|path| output::first_useful_action::display_path(path));
    let gap_ledger_path = options
        .gap_ledger
        .as_ref()
        .map(|path| output::first_useful_action::display_path(path));
    let ledger_path = options
        .ledger
        .as_ref()
        .map(|path| output::first_useful_action::display_path(path));
    let baseline_delta_path = options
        .baseline_delta
        .as_ref()
        .map(|path| output::first_useful_action::display_path(path));
    let receipt_path = options
        .receipt
        .as_ref()
        .map(|path| output::first_useful_action::display_path(path));
    let gate_decision_path = options
        .gate_decision
        .as_ref()
        .map(|path| output::first_useful_action::display_path(path));
    let coverage_frontier_path = options
        .coverage_frontier
        .as_ref()
        .map(|path| output::first_useful_action::display_path(path));
    let editor_context_path = options
        .editor_context
        .as_ref()
        .map(|path| output::first_useful_action::display_path(path));
    let mut reads = super::SuppliedInputReads::default();
    let mut pr_guidance_sha256 = None;
    let pr_guidance_json = options.pr_guidance.as_ref().map(|path| {
        let read = crate::bounded_input::read_regular_artifact_bytes_and_text(path).map_err(|err| {
            format!(
                "read PR guidance {} failed: {}; check that the --pr-guidance path exists and is readable, then rerun `ripr first-action`",
                output::baseline_delta::display_path(path),
                crate::bounded_input::read_failure_detail(&err)
            )
        });
        if let Err(error) = &read {
            reads.failures.push(format!("--pr-guidance: {error}"));
        }
        read.map(|(bytes, text)| {
            pr_guidance_sha256 = Some(output::first_useful_action::sha256_bytes(&bytes));
            text
        })
    });
    let input = output::first_useful_action::FirstUsefulActionInput {
        root: options.root,
        gap_base: options.gap_base,
        generated_at: first_action_generated_at()?,
        pr_guidance_path,
        assistant_proof_path,
        gap_ledger_path,
        ledger_path,
        baseline_delta_path,
        receipt_path,
        gate_decision_path,
        coverage_frontier_path,
        editor_context_path,
        pr_guidance_json,
        pr_guidance_sha256,
        assistant_proof_json: options
            .assistant_proof
            .as_ref()
            .map(|path| read_optional_text_for_report("assistant proof", path)),
        gap_ledger_json: options
            .gap_ledger
            .as_ref()
            .map(|path| read_optional_text_for_report("gap decision ledger", path)),
        ledger_json: options
            .ledger
            .as_ref()
            .map(|path| read_optional_text_for_report("PR evidence ledger", path)),
        baseline_delta_json: options
            .baseline_delta
            .as_ref()
            .map(|path| read_optional_text_for_report("baseline debt delta", path)),
        receipt_json: options
            .receipt
            .as_ref()
            .map(|path| read_optional_text_for_report("receipt", path)),
        gate_decision_json: options
            .gate_decision
            .as_ref()
            .map(|path| read_optional_text_for_report("gate decision", path)),
        coverage_frontier_json: options
            .coverage_frontier
            .as_ref()
            .map(|path| read_optional_text_for_report("coverage/grip frontier", path)),
        editor_context_json: options
            .editor_context
            .as_ref()
            .map(|path| read_optional_text_for_report("editor context", path)),
    };
    let report = output::first_useful_action::build_first_useful_action_report(input);
    let rendered_json = output::first_useful_action::render_first_useful_action_json(&report)?;
    let rendered_md = output::first_useful_action::render_first_useful_action_markdown(&report);
    write_text_file(&options.out, &rendered_json)?;
    write_text_file(&options.out_md, &rendered_md)?;
    println!("Wrote {}", output::path::human_path(&options.out));
    println!("Wrote {}", output::path::human_path(&options.out_md));
    // Missing-input warnings ride stderr like every other advisory surface
    // (#9856): a run that routed from nothing must not look like a healthy
    // run in the terminal or in `2>&1` CI logs.
    emit_report_warnings(output::first_useful_action::first_useful_action_warnings(
        &report,
    ));
    reads.finish("first-action")
}

fn parse_first_action_options(args: &[String]) -> Result<FirstActionOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "first-action",
        &[
            "--pr-guidance",
            "--assistant-proof",
            "--gap-base",
            "--gap-ledger",
            "--ledger",
            "--baseline-delta",
            "--receipt",
            "--gate-decision",
            "--coverage-frontier",
            "--editor-context",
            "--out",
            "--out-md",
        ],
        &["--root"],
    )?;
    let mut root = ".".to_string();
    let mut root_explicit = false;
    let mut pr_guidance = None;
    let mut assistant_proof = None;
    let mut gap_base = None;
    let mut gap_ledger = None;
    let mut ledger = None;
    let mut baseline_delta = None;
    let mut receipt = None;
    let mut gate_decision = None;
    let mut coverage_frontier = None;
    let mut editor_context = None;
    let mut out = PathBuf::from(output::first_useful_action::DEFAULT_FIRST_USEFUL_ACTION_OUT);
    let mut out_md = PathBuf::from(output::first_useful_action::DEFAULT_FIRST_USEFUL_ACTION_MD_OUT);

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_string_arg(args, i, "--root", "first-action")?;
                let reconciled = reconcile_root(
                    std::path::Path::new(&root),
                    root_explicit,
                    &value,
                    "first-action",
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
                    "first-action",
                )?);
            }
            "--assistant-proof" => {
                i += 1;
                assistant_proof = Some(non_empty_path_arg(
                    args,
                    i,
                    "--assistant-proof",
                    "first-action",
                )?);
            }
            "--gap-base" => {
                i += 1;
                gap_base = Some(non_empty_string_arg(args, i, "--gap-base", "first-action")?);
            }
            "--gap-ledger" => {
                i += 1;
                gap_ledger = Some(non_empty_path_arg(args, i, "--gap-ledger", "first-action")?);
            }
            "--ledger" => {
                i += 1;
                ledger = Some(non_empty_path_arg(args, i, "--ledger", "first-action")?);
            }
            "--baseline-delta" => {
                i += 1;
                baseline_delta = Some(non_empty_path_arg(
                    args,
                    i,
                    "--baseline-delta",
                    "first-action",
                )?);
            }
            "--receipt" => {
                i += 1;
                receipt = Some(non_empty_path_arg(args, i, "--receipt", "first-action")?);
            }
            "--gate-decision" => {
                i += 1;
                gate_decision = Some(non_empty_path_arg(
                    args,
                    i,
                    "--gate-decision",
                    "first-action",
                )?);
            }
            "--coverage-frontier" => {
                i += 1;
                coverage_frontier = Some(non_empty_path_arg(
                    args,
                    i,
                    "--coverage-frontier",
                    "first-action",
                )?);
            }
            "--editor-context" => {
                i += 1;
                editor_context = Some(non_empty_path_arg(
                    args,
                    i,
                    "--editor-context",
                    "first-action",
                )?);
            }
            "--out" => {
                i += 1;
                out = non_empty_path_arg(args, i, "--out", "first-action")?;
            }
            "--out-md" => {
                i += 1;
                out_md = non_empty_path_arg(args, i, "--out-md", "first-action")?;
            }
            other => return Err(unknown_argument("first-action", other)),
        }
        i += 1;
    }

    if pr_guidance.is_none()
        && assistant_proof.is_none()
        && gap_ledger.is_none()
        && ledger.is_none()
        && baseline_delta.is_none()
        && receipt.is_none()
        && gate_decision.is_none()
        && coverage_frontier.is_none()
        && editor_context.is_none()
    {
        return Err("first-action requires at least one explicit artifact input; pass one, for example `--pr-guidance PATH` (run `ripr help first-action` for the list)".to_string());
    }

    super::refuse_output_naming_input(
        "first-action",
        &[("--out", &out), ("--out-md", &out_md)],
        &[
            ("--pr-guidance", pr_guidance.as_deref()),
            ("--assistant-proof", assistant_proof.as_deref()),
            ("--gap-ledger", gap_ledger.as_deref()),
            ("--ledger", ledger.as_deref()),
            ("--baseline-delta", baseline_delta.as_deref()),
            ("--receipt", receipt.as_deref()),
            ("--gate-decision", gate_decision.as_deref()),
            ("--coverage-frontier", coverage_frontier.as_deref()),
            ("--editor-context", editor_context.as_deref()),
        ],
    )?;
    Ok(FirstActionOptions {
        gap_base,
        root,
        pr_guidance,
        assistant_proof,
        gap_ledger,
        ledger,
        baseline_delta,
        receipt,
        gate_decision,
        coverage_frontier,
        editor_context,
        out,
        out_md,
    })
}

fn first_action_generated_at() -> Result<String, String> {
    generated_at_unix_ms()
}

#[cfg(test)]
#[path = "first_action_tests.rs"]
mod tests;
