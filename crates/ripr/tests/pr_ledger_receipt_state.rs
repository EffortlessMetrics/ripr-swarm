//! `ripr pr-ledger record --agent-receipt` records only canonical receipt
//! lifecycle states (#18303): an unrecognized or blank `receipt_state` fails
//! closed to `receipt_missing` instead of being echoed into the ledger.

use std::fs;
use std::path::Path;
use std::process::Command;

fn record_state(label: &str, receipt: &str) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-pr-ledger-receipt-state-{label}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|e| format!("mkdir: {e}"))?;
    fs::write(dir.join("gaps.json"), "[]\n").map_err(|e| format!("write gaps: {e}"))?;
    fs::write(dir.join("receipt.json"), receipt).map_err(|e| format!("write receipt: {e}"))?;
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
            "--gap-ledger",
            "gaps.json",
            "--agent-receipt",
            "receipt.json",
            "--root",
            ".",
            "--out",
            "out.json",
        ])
        .current_dir(&dir)
        .output()
        .map_err(|e| format!("run ripr: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let state = read_state(&dir.join("out.json"));
    let _ = fs::remove_dir_all(&dir);
    state
}

fn read_state(path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("read ledger: {e}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("parse ledger: {e}"))?;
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
