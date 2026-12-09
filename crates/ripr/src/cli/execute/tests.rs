#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn execute_handles_top_level_help_and_version() {
    assert_eq!(execute(CliCommand::Help), Ok(()));
    assert_eq!(execute(CliCommand::Version), Ok(()));
}

#[test]
fn execute_dispatches_rerun_parse_errors() {
    assert_eq!(
        execute(CliCommand::Rerun(Vec::new())),
        Err(CommandError::Failure(
            "rerun requires --changed-test <path> or --gap <canonical-gap-id> --gap-ledger <path>; pass one selector, for example `--changed-test tests/a.rs`"
                .to_string()
        ))
    );
}

#[test]
fn execute_dispatches_subcommand_args_without_reparsing_argv() {
    assert_eq!(
        execute(CliCommand::Check(args(&["--format", "xml"]))),
        Err(CommandError::Failure(
            "unknown format \"xml\". Common analysis formats: human, human-full, json, github, sarif. Run `ripr check --help --all` for every accepted format."
                .to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Doctor(args(&["--root"]))),
        Err(CommandError::Failure(
            "missing value for --root; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Doctor(args(&["--profile", "foo"]))),
        Err(CommandError::Failure(
            "unknown doctor profile \"foo\". Accepted: analysis, source-build.".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Init(args(&["--root"]))),
        Err(CommandError::Failure(
            "missing value for --root; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Config(args(&["validate", "--root"]))),
        Err(CommandError::Failure(
            "missing value for --root; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Policy(args(&["unknown"]))),
        Err(CommandError::Failure(
            "unknown policy subcommand \"unknown\". Accepted: readiness, operations, history, promote, preview-promote, waiver-aging, suppression-health."
                .to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Pilot(args(&["--max-seams", "0"]))),
        Err(CommandError::Failure(
            "--max-seams requires a positive integer; pass a whole number of 1 or more, got \"0\""
                .to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Outcome(args(&["--format", "xml"]))),
        Err(CommandError::Failure(
            "unknown outcome format \"xml\". Accepted: md, markdown, text, json.".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::EvidenceHealth(args(&["--root"]))),
        Err(CommandError::Failure(
            "missing value for --root; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::ReviewComments(args(&["--base"]))),
        Err(CommandError::Failure(
            "missing value for --base; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Gate(args(&["evaluate", "--mode", "strict"]))),
        Err(CommandError::Failure("unknown gate mode \"strict\". Accepted: visible-only, acknowledgeable, baseline-check, calibrated-gate.".to_string()))
    );
    assert_eq!(
        execute(CliCommand::Baseline(args(&["create", "--from"]))),
        Err(CommandError::Failure(
            "missing value for --from; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Zero(args(&["status", "--delta"]))),
        Err(CommandError::Failure(
            "missing value for --delta; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::PrLedger(args(&["record", "--pr-number"]))),
        Err(CommandError::Failure(
            "missing value for --pr-number; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::PrComments(args(&["plan", "--mode"]))),
        Err(CommandError::Failure(
            "missing value for --mode; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::PrReview(args(&[
            "front-panel",
            "--first-action"
        ]))),
        Err(CommandError::Failure(
            "missing value for --first-action; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::CoverageGrip(args(&["frontier", "--ledger"]))),
        Err(CommandError::Failure(
            "missing value for --ledger; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::AssistantLoop(args(&["proof", "--pr-guidance"]))),
        Err(CommandError::Failure(
            "missing value for --pr-guidance; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::FirstPr(args(&["--gap-ledger"]))),
        Err(CommandError::Failure(
            "missing value for --gap-ledger; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::FirstAction(args(&["--pr-guidance"]))),
        Err(CommandError::Failure(
            "missing value for --pr-guidance; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Reports(args(&["index", "--reports-dir"]))),
        Err(CommandError::Failure(
            "missing value for --reports-dir; pass a value right after it".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Calibrate(args(&[
            "cargo-mutants",
            "--format",
            "xml"
        ]))),
        Err(CommandError::Failure(
            "unknown calibrate format \"xml\". Accepted: md, markdown, text, json.".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Receipt(args(&["unknown"]))),
        Err(CommandError::Failure(
            "unknown receipt subcommand \"unknown\". Accepted: write, check.".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Agent(args(&["unknown"]))),
        Err(CommandError::Failure(
            "unknown agent subcommand \"unknown\". Accepted: start, brief, packet, card, stub, verify, verify-execute, receipt, status, review-summary, repair."
                .to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Swarm(args(&["queue", "--top", "0"]))),
        Err(CommandError::Failure(
            "swarm queue --top requires a positive integer; pass a whole number of 1 or more, got \"0\"".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Diff(args(&["--format", "xml"]))),
        Err(CommandError::Failure(
            "unknown diff format \"xml\". Accepted: human, text, md, markdown, json.".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Diff(args(&["--format", "jsn"]))),
        Err(CommandError::Failure(
            "unknown diff format \"jsn\". Did you mean `json`? Accepted: human, text, md, markdown, json."
                .to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Doctor(args(&["--profile", "analyss"]))),
        Err(CommandError::Failure(
            "unknown doctor profile \"analyss\". Did you mean `analysis`? Accepted: analysis, source-build."
                .to_string()
        ))
    );
    assert_eq!(execute(CliCommand::Cache(Vec::new())), Ok(()));
    assert_eq!(execute(CliCommand::Feedback(Vec::new())), Ok(()));
    assert_eq!(
        execute(CliCommand::Feedback(args(&["record"]))),
        Err(CommandError::Failure(
            "feedback record requires --snapshot; file and line are not a result identity"
                .to_string()
        ))
    );
}

#[test]
fn execute_dispatches_remaining_command_handlers() {
    assert_eq!(
        execute(CliCommand::Explain(Vec::new())),
        Err(CommandError::Failure(
            "missing finding selector; pass a finding id (e.g. `probe:src_lib.rs:error_path:abc123`) or `file:line`. Run `ripr check --json` to list finding ids".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Context(Vec::new())),
        Err(CommandError::Failure(
            "missing --at or --finding selector; pass a finding id (e.g. `probe:src_lib.rs:error_path:abc123`) or `file:line`. Run `ripr check --json` to list finding ids".to_string()
        ))
    );
    assert_eq!(
        execute(CliCommand::Lsp(args(&["--bad"]))),
        Err(CommandError::Failure(
            "unknown lsp argument \"--bad\". Run `ripr lsp --help`.".to_string()
        ))
    );
}
