//! `ripr pr-ledger record --agent-receipt` records only canonical receipt
//! lifecycle states (#18303): an unrecognized or blank `receipt_state` fails
//! closed to `receipt_missing` instead of being echoed into the ledger.
//!
//! A named input that could not be read is marked unavailable, never listed
//! like a supplied receipt (#20550).

use std::fs;
use std::process::Command;

/// Run `ripr pr-ledger record` with `inputs` in a scratch directory holding
/// `files`, and return the JSON and Markdown records.
fn record_ledger(
    label: &str,
    files: &[(&str, &str)],
    inputs: &[&str],
) -> Result<(String, String), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-pr-ledger-receipt-state-{label}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|e| format!("mkdir: {e}"))?;
    for (name, text) in files {
        fs::write(dir.join(name), text).map_err(|e| format!("write {name}: {e}"))?;
    }
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "pr-ledger",
            "record",
            "--pr-number",
            "1",
            "--base",
            "a",
            "--head",
            "b",
            "--root",
            ".",
            "--out",
            "out.json",
            "--out-md",
            "out.md",
        ])
        .args(inputs)
        .current_dir(&dir)
        .output()
        .map_err(|e| format!("run ripr: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let json = fs::read_to_string(dir.join("out.json")).map_err(|e| format!("read ledger: {e}"))?;
    let markdown =
        fs::read_to_string(dir.join("out.md")).map_err(|e| format!("read ledger: {e}"))?;
    let _ = fs::remove_dir_all(&dir);
    Ok((json, markdown))
}

fn record_state(label: &str, receipt: &str) -> Result<String, String> {
    let (json, _) = record_ledger(
        label,
        &[("gaps.json", "[]\n"), ("receipt.json", receipt)],
        &[
            "--gap-ledger",
            "gaps.json",
            "--agent-receipt",
            "receipt.json",
        ],
    )?;
    read_state(&json)
}

fn read_state(text: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("parse ledger: {e}"))?;
    value
        .pointer("/repair_receipts/0/receipt_state")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("no repair_receipts[0].receipt_state in {text}"))
}

#[test]
fn unknown_and_blank_receipt_state_record_receipt_missing() -> Result<(), String> {
    for (label, receipt) in [
        ("unknown", r#"{"receipt_state":"Verified"}"#),
        ("blank", r#"{"receipt_state":""}"#),
        ("space", r#"{"summary":{"receipt_state":"   "}}"#),
    ] {
        let state = record_state(label, receipt)?;
        if state != "receipt_missing" {
            return Err(format!("{label}: expected receipt_missing, got `{state}`"));
        }
    }
    Ok(())
}

#[test]
fn known_receipt_state_spelling_still_records_canonical_state() -> Result<(), String> {
    let state = record_state("known", r#"{"receipt_state":"Found"}"#)?;
    if state != "receipt_found" {
        return Err(format!("expected receipt_found, got `{state}`"));
    }
    Ok(())
}

#[test]
fn unreadable_named_inputs_are_marked_unavailable() -> Result<(), String> {
    let (json, markdown) = record_ledger(
        "unavailable",
        &[("broken.json", "{not json")],
        &[
            "--gate",
            "no-gate.json",
            "--baseline-delta",
            "broken.json",
            "--zero-status",
            "no-zero.json",
            "--pr-guidance",
            "no-guidance.json",
            "--gap-ledger",
            "no-gaps.json",
            "--recommendation-calibration",
            "no-calibration.json",
            "--agent-receipt",
            "nope.json",
            "--coverage",
            "no-coverage.json",
            "--history",
            "no-history.jsonl",
        ],
    )?;
    let mark = "(unavailable, not used; see Warnings)";
    for row in [
        "- Gate decision: no-gate.json",
        "- Baseline debt delta: broken.json",
        "- RIPR Zero status: no-zero.json",
        "- Gap decision ledger: no-gaps.json",
        "- Agent receipt: nope.json",
    ] {
        let expected = format!("{row} {mark}\n");
        if !markdown.contains(&expected) {
            return Err(format!("missing `{row} {mark}`:\n{markdown}"));
        }
    }
    for claim in ["coverage input not supplied", "history input not supplied"] {
        if markdown.contains(claim) || json.contains(claim) {
            return Err(format!("a named input read `{claim}`:\n{markdown}"));
        }
    }
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|e| format!("parse ledger: {e}"))?;
    let expected = serde_json::json!([
        "gate_decision",
        "baseline_debt_delta",
        "ripr_zero_status",
        "pr_guidance",
        "gap_decision_ledger",
        "recommendation_calibration",
        "agent_receipt",
        "coverage",
        "history"
    ]);
    if value["unavailable_inputs"] != expected {
        return Err(format!("unexpected unavailable_inputs:\n{json}"));
    }
    let frontier = &value["coverage_grip_frontier"];
    if frontier["status"] != "unsupported"
        || frontier["interpretation"]
            != "coverage input is unavailable and was not used; coverage and behavioral grip remain separate axes"
    {
        return Err(format!("unexpected coverage frontier:\n{json}"));
    }
    if value["inputs"]["agent_receipt"] != "nope.json" {
        return Err(format!("inputs must keep the named path:\n{json}"));
    }
    Ok(())
}

#[test]
fn read_and_unnamed_inputs_are_not_marked_unavailable() -> Result<(), String> {
    let (json, markdown) = record_ledger(
        "available",
        &[
            ("gaps.json", "[]\n"),
            ("receipt.json", r#"{"receipt_state":"Found"}"#),
        ],
        &[
            "--gap-ledger",
            "gaps.json",
            "--agent-receipt",
            "receipt.json",
        ],
    )?;
    for row in [
        "- Gate decision: not supplied\n",
        "- Gap decision ledger: gaps.json\n",
        "- Agent receipt: receipt.json\n",
        "coverage input not supplied",
        "history input not supplied",
    ] {
        if !markdown.contains(row) {
            return Err(format!("missing `{row}`:\n{markdown}"));
        }
    }
    if markdown.contains("(unavailable") || json.contains("unavailable_inputs") {
        return Err(format!("nothing was unavailable:\n{markdown}\n{json}"));
    }
    Ok(())
}

#[test]
fn history_with_no_parsable_record_is_unavailable_and_an_empty_one_is_not() -> Result<(), String> {
    for (label, history, unavailable) in [
        ("garbage-history", "garbage\nmore\n", true),
        ("empty-history", "\n", false),
        ("partial-history", "garbage\n{}\n", false),
    ] {
        let (json, markdown) = record_ledger(
            label,
            &[("gaps.json", "[]\n"), ("history.jsonl", history)],
            &["--gap-ledger", "gaps.json", "--history", "history.jsonl"],
        )?;
        let value: serde_json::Value =
            serde_json::from_str(&json).map_err(|e| format!("parse ledger: {e}"))?;
        let listed = value["unavailable_inputs"] == serde_json::json!(["history"]);
        if listed != unavailable
            || value["history"].is_null() != unavailable
            || markdown.contains("\nHistory:\n") == unavailable
            || markdown.contains("history input unavailable") != unavailable
        {
            return Err(format!("{label}:\n{markdown}\n{json}"));
        }
    }
    Ok(())
}
