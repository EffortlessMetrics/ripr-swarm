#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::super::tests::{args, unique_command_test_dir};
use super::first_action;
use crate::output;
use std::path::PathBuf;

#[test]
fn first_action_parses_option_surface() {
    assert_eq!(
        super::parse_first_action_options(&args(&[
            "--root",
            ".",
            "--pr-guidance",
            "target/ripr/review/comments.json",
            "--assistant-proof",
            "target/ripr/reports/test-oracle-assistant-proof.json",
            "--gap-ledger",
            "target/ripr/reports/gap-decision-ledger.json",
            "--gap-base",
            "origin/main",
            "--ledger",
            "target/ripr/reports/pr-evidence-ledger.json",
            "--baseline-delta",
            "target/ripr/reports/baseline-debt-delta.json",
            "--receipt",
            "target/ripr/reports/agent-receipt.json",
            "--gate-decision",
            "target/ripr/reports/gate-decision.json",
            "--coverage-frontier",
            "target/ripr/reports/coverage-grip-frontier.json",
            "--editor-context",
            "target/ripr/workflow/evidence-context.json",
            "--out",
            "target/ripr/reports/first-useful-action.json",
            "--out-md",
            "target/ripr/reports/first-useful-action.md",
        ])),
        Ok(super::FirstActionOptions {
            gap_base: Some("origin/main".to_string()),
            root: ".".to_string(),
            pr_guidance: Some(PathBuf::from("target/ripr/review/comments.json")),
            assistant_proof: Some(PathBuf::from(
                "target/ripr/reports/test-oracle-assistant-proof.json",
            )),
            gap_ledger: Some(PathBuf::from(
                "target/ripr/reports/gap-decision-ledger.json"
            )),
            ledger: Some(PathBuf::from("target/ripr/reports/pr-evidence-ledger.json")),
            baseline_delta: Some(PathBuf::from(
                "target/ripr/reports/baseline-debt-delta.json",
            )),
            receipt: Some(PathBuf::from("target/ripr/reports/agent-receipt.json")),
            gate_decision: Some(PathBuf::from("target/ripr/reports/gate-decision.json")),
            coverage_frontier: Some(PathBuf::from(
                "target/ripr/reports/coverage-grip-frontier.json",
            )),
            editor_context: Some(PathBuf::from("target/ripr/workflow/evidence-context.json")),
            out: PathBuf::from("target/ripr/reports/first-useful-action.json"),
            out_md: PathBuf::from("target/ripr/reports/first-useful-action.md"),
        })
    );
}

#[test]
fn first_action_requires_input_and_rejects_unknown_args() {
    assert_eq!(
        super::parse_first_action_options(&args(&[])),
        Err("first-action requires at least one explicit artifact input; pass one, for example `--pr-guidance PATH` (run `ripr help first-action` for the list)".to_string())
    );
    assert_eq!(
        super::parse_first_action_options(&args(&["--pr-guidance", ""])),
        Err("first-action --pr-guidance requires a non-empty value".to_string())
    );
    assert_eq!(
        super::parse_first_action_options(&args(&["--bad"])),
        Err("unknown first-action argument \"--bad\". Run `ripr first-action --help`.".to_string())
    );
}

#[test]
fn first_action_cli_writes_gap_record_report() -> Result<(), String> {
    let dir = unique_command_test_dir("first-action-gap-record");
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("create first-action gap-record dir: {err}"))?;
    let gap_ledger = dir.join("gap-decision-ledger.json");
    let out = dir.join("first-useful-action.json");
    let out_md = dir.join("first-useful-action.md");
    std::fs::write(
        &gap_ledger,
        r#"{
  "schema_version": "0.1",
  "kind": "gap_decision_ledger",
  "records": [
    {
      "gap_id": "gap:pr:pricing:threshold-boundary",
      "source_currentness": "candidate_current",
      "canonical_gap_id": "gap:rust:pricing:discount:threshold-boundary",
      "kind": "MissingBoundaryAssertion",
      "language": "rust",
      "language_status": "stable",
      "scope": "pr_local",
      "evidence_class": "predicate_boundary",
      "gap_state": "actionable",
      "policy_state": "new",
      "repairability": "repairable",
      "anchor": {
        "file": "src/pricing.rs",
        "line": 42,
        "dedupe_fingerprint": "gap:rust:pricing:discount:threshold-boundary"
      },
      "repair_route": {
        "route_kind": "AddBoundaryAssertion",
        "target_file": "tests/pricing.rs",
        "assertion_shape": "assert_eq!(discount(100, 100), 90)"
      },
      "verification_commands": [
        "cargo xtask fixtures boundary_gap"
      ]
    }
  ]
}"#,
    )
    .map_err(|err| format!("write gap decision ledger: {err}"))?;

    super::first_action(&args(&[
        "--gap-ledger",
        &gap_ledger.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))?;

    let json =
        std::fs::read_to_string(&out).map_err(|err| format!("read first-action JSON: {err}"))?;
    assert!(json.contains(r#""source": "gap_ledger""#));
    assert!(json.contains(r#""repair_route": "AddBoundaryAssertion""#));
    let markdown = std::fs::read_to_string(&out_md)
        .map_err(|err| format!("read first-action Markdown: {err}"))?;
    assert!(markdown.contains("Repair MissingBoundaryAssertion via AddBoundaryAssertion"));

    std::fs::remove_dir_all(&dir)
        .map_err(|err| format!("remove first-action gap-record dir: {err}"))?;
    Ok(())
}

#[test]
fn first_action_missing_input_writes_report_then_refuses() -> Result<(), String> {
    // A supplied input that cannot be read is a could-not-complete
    // condition (exit 2, #15254): the report is still written and keeps
    // its warnings (#9856), but the command refuses instead of exiting 0.
    let dir = unique_command_test_dir("first-action-missing-input");
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("create first-action missing-input dir: {err}"))?;
    let missing = dir.join("missing-pr-guidance.json");
    let out = dir.join("first-useful-action.json");
    let out_md = dir.join("first-useful-action.md");
    let refusal = super::first_action(&args(&[
        "--pr-guidance",
        &missing.display().to_string(),
        "--out",
        &out.display().to_string(),
        "--out-md",
        &out_md.display().to_string(),
    ]))
    .err()
    .ok_or("missing-input first-action must refuse (exit 2)")?;
    assert!(
        refusal.contains("--pr-guidance") && refusal.contains("Pass an existing file"),
        "{refusal}"
    );
    let json =
        std::fs::read_to_string(&out).map_err(|err| format!("read first-action JSON: {err}"))?;
    let value: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("first-action JSON must parse: {err}"))?;
    let warnings = value
        .get("warnings")
        .and_then(serde_json::Value::as_array)
        .ok_or("first-action JSON must carry a warnings array")?;
    assert!(!warnings.is_empty(), "warnings must not be empty: {json}");
    let missing_display = output::first_useful_action::display_path(&missing);
    assert!(
        warnings.iter().any(|warning| warning
            .as_str()
            .is_some_and(|text| text.contains(&missing_display))),
        "warnings must name the missing input {missing_display}: {json}"
    );
    // The stderr surface renders the same warnings: non-empty and naming
    // the missing input.
    let texts: Vec<String> = warnings
        .iter()
        .filter_map(serde_json::Value::as_str)
        .map(str::to_string)
        .collect();
    let rendered = super::super::render_report_warnings(&texts);
    assert!(!rendered.is_empty(), "stderr warnings must be non-empty");
    assert!(rendered.contains(&missing_display), "{rendered}");
    std::fs::remove_dir_all(&dir)
        .map_err(|err| format!("remove first-action missing-input dir: {err}"))?;
    Ok(())
}

#[test]
fn first_action_dispatch_wiring_requires_input() {
    assert_eq!(
        first_action(&args(&[])),
        Err("first-action requires at least one explicit artifact input; pass one, for example `--pr-guidance PATH` (run `ripr help first-action` for the list)".to_string())
    );
}
