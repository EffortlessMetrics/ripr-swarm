//! Thin CLI adapter for `ripr first-pr` (#4854 extraction).

use crate::cli::help;
use crate::cli::parse::reconcile_root;
use crate::cli::suggest::unknown_argument;
use crate::output::first_pr::{FIRST_PR_HELP, FirstPrOptions, first_pr_with_options};

pub(crate) fn first_pr(args: &[String]) -> Result<(), String> {
    run_named(args, "first-pr")
}

/// The `start-here` alias: identical behavior, but refusals name `start-here`.
pub(crate) fn start_here(args: &[String]) -> Result<(), String> {
    run_named(args, "start-here")
}

fn run_named(args: &[String], command: &'static str) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return Ok(());
    }
    let options = parse_options(args, command)?;
    // #15249: a missing or non-directory `--root` is the shared root refusal,
    // naming the command actually run, before any disclosure or write.
    // This is the directory check only: packet writes follow `--out-dir`, and
    // `--check` writes nothing, so an unrelated external `target` link must
    // not block composing a packet into an independent directory.
    crate::cli::commands_context::ensure_command_root_dir(
        std::path::Path::new(&options.root),
        command,
    )?;
    first_pr_with_options(options)
}

fn parse_options(args: &[String], command: &'static str) -> Result<FirstPrOptions, String> {
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats_aliased(
        args,
        command,
        &[
            "--base",
            "--head",
            "--check-output",
            "--gap-ledger",
            "--first-action",
            "--review-comments",
            "--agent-packet",
            "--gate-decision",
            "--receipts-dir",
            "--output-dir",
        ],
        &[("--out-dir", "--output-dir")],
        &["--root"],
    )?;
    let mut options = FirstPrOptions {
        command,
        preflight: true,
        ..FirstPrOptions::default()
    };
    let mut root_explicit = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let value = non_empty_arg(args, i, "--root", command)?.to_string();
                let reconciled = reconcile_root(
                    std::path::Path::new(&options.root),
                    root_explicit,
                    &value,
                    command,
                )?;
                options.root = reconciled.display().to_string();
                root_explicit = true;
            }
            "--base" => {
                i += 1;
                options.base = non_empty_arg(args, i, "--base", command)?.to_string();
                options.base_explicit = true;
            }
            "--head" => {
                i += 1;
                options.head = non_empty_arg(args, i, "--head", command)?.to_string();
            }
            "--check-output" => {
                i += 1;
                options.check_output =
                    Some(non_empty_arg(args, i, "--check-output", command)?.to_string());
            }
            "--gap-ledger" => {
                i += 1;
                options.gap_ledger = non_empty_arg(args, i, "--gap-ledger", command)?.to_string();
                options.gap_ledger_explicit = true;
            }
            "--first-action" => {
                i += 1;
                options.first_action =
                    non_empty_arg(args, i, "--first-action", command)?.to_string();
            }
            "--review-comments" => {
                i += 1;
                options.review_comments =
                    non_empty_arg(args, i, "--review-comments", command)?.to_string();
            }
            "--agent-packet" => {
                i += 1;
                options.agent_packet =
                    non_empty_arg(args, i, "--agent-packet", command)?.to_string();
            }
            "--gate-decision" => {
                i += 1;
                options.gate_decision =
                    non_empty_arg(args, i, "--gate-decision", command)?.to_string();
            }
            "--receipts-dir" => {
                i += 1;
                options.receipts_dir =
                    non_empty_arg(args, i, "--receipts-dir", command)?.to_string();
            }
            // `--output-dir` is the directory spelling `check` uses (#10543
            // item 4); `--out-dir` stays accepted as a hidden alias so
            // existing scripts keep working.
            "--output-dir" | "--out-dir" => {
                i += 1;
                options.out_dir = non_empty_arg(args, i, "--output-dir", command)?.to_string();
            }
            "--check" => options.check = true,
            "--run-chain" => options.run_chain = true,
            other => return Err(unknown_argument(command, other)),
        }
        i += 1;
    }
    if options.run_chain && options.check {
        return Err(format!(
            "{command} --run-chain cannot be combined with --check: --check only validates an existing packet and never runs analysis; run {command} with only one of the two"
        ));
    }
    if options.run_chain && options.check_output.is_some() {
        return Err(format!(
            "{command} --run-chain cannot be combined with --check-output: a supplied check output already provides the gap ledger input, so there is no chain to run; run {command} with only one of the two"
        ));
    }
    Ok(options)
}

fn non_empty_arg<'a>(
    args: &'a [String],
    index: usize,
    flag: &str,
    command: &str,
) -> Result<&'a str, String> {
    let Some(value) = args.get(index) else {
        return Err(crate::cli::parse::missing_value(flag));
    };
    if value.trim().is_empty() {
        let message =
            format!("{command} {flag} requires a non-empty value; pass a value right after {flag}");
        crate::cli::usage_refusal::note_missing_value(flag, &message);
        return Err(message);
    }
    Ok(value)
}

fn print_help() {
    println!("{}", help::render_command_help(FIRST_PR_HELP, &[]));
}

#[cfg(test)]
#[path = "first_pr_tests.rs"]
mod tests;
