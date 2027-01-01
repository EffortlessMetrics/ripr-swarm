//! `pr-review` CLI adapter.

use crate::cli::commands_options::PrReviewFrontPanelOptions;
use crate::cli::commands_timestamps::generated_at_unix_ms;
use crate::cli::help;
use crate::cli::parse::reconcile_root;
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::output;
use std::path::{Path, PathBuf};

use super::super::{
    emit_report_warnings, read_report_input_plain, refuse_output_naming_input, write_text_file,
};
use super::super::{non_empty_path_arg, non_empty_string_arg};

pub(crate) const PR_REVIEW_FRONT_PANEL_REQUIRES_INPUT: &str = "pr-review front-panel requires at least one explicit artifact input; pass one, for example `--pr-guidance target/ripr/review/comments.json` (run `ripr help pr-review` for the list)";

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
    front_panel(rest)
}

fn front_panel(args: &[String]) -> Result<(), String> {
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
fn parse_pr_review_front_panel_options(
    args: &[String],
) -> Result<PrReviewFrontPanelOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "pr-review front-panel",
        &[
            "--pr-guidance",
            "--first-action",
            "--assistant-proof",
            "--assistant-health",
            "--ledger",
            "--baseline-delta",
            "--zero-status",
            "--gate-decision",
            "--recommendation-calibration",
            "--mutation-calibration",
            "--coverage-frontier",
            "--receipt",
            "--out",
            "--out-md",
        ],
        &["--root"],
    )?;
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
fn pr_review_front_panel_generated_at() -> Result<String, String> {
    generated_at_unix_ms()
}
