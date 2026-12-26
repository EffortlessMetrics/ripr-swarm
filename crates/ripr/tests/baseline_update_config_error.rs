//! `ripr baseline update` refuses a current gate decision whose status is
//! `config_error` (#17842). That run evaluated nothing, so its empty
//! decisions list cannot show which reviewed entries are resolved; a
//! shrink-only update against it could drop every reviewed entry.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const BASELINE: &str = r#"{
  "schema_version": "0.1",
  "tool": "ripr",
  "kind": "gate_baseline",
  "reviewed": true,
  "entries": [
    {
      "identity": {"seam_id": "reviewed-debt"},
      "path": "src/lib.rs",
      "line": 3,
      "static_class": "weakly_gripped",
      "review": {"owner": "test-platform", "reason": "known debt", "review_after": "2027-03-01T00:00:00Z"}
    }
  ],
  "warnings": []
}
"#;

fn scratch(label: &str) -> Result<PathBuf, String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "ripr-baseline-update-config-error-{label}-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).map_err(|error| format!("create scratch: {error}"))?;
    fs::write(dir.join("baseline.json"), BASELINE)
        .map_err(|error| format!("write baseline: {error}"))?;
    Ok(dir)
}

fn update(dir: &PathBuf, current: &str) -> Result<(Option<i32>, String, String), String> {
    fs::write(dir.join("current.json"), current)
        .map_err(|error| format!("write current: {error}"))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([
            "baseline",
            "update",
            "--baseline",
            "baseline.json",
            "--current",
            "current.json",
            "--remove-resolved",
        ])
        .current_dir(dir)
        .output()
        .map_err(|error| format!("run ripr baseline update: {error}"))?;
    let after = fs::read_to_string(dir.join("baseline.json"))
        .map_err(|error| format!("read baseline: {error}"))?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).to_string(),
        after,
    ))
}

#[test]
fn baseline_update_refuses_config_error_decision_and_keeps_the_ledger() -> Result<(), String> {
    let dir = scratch("refuse")?;
    let result = update(
        &dir,
        r#"{"schema_version":"0.1","status":"config_error","analysis_scope":{"scope":"diff_scoped_changed_files","changed_production_files":["src/lib.rs"],"cap_omitted_seams":0,"omitted_by_policy":0},"decisions":[]}"#,
    );
    let _ = fs::remove_dir_all(&dir);
    let (code, stderr, after) = result?;
    if code != Some(2) {
        return Err(format!("expected exit 2, got {code:?}; stderr: {stderr}"));
    }
    if !stderr.contains("status `config_error`")
        || !stderr.contains("rerun `ripr baseline update` with the new decision")
    {
        return Err(format!(
            "refusal does not name the cause and next step: {stderr}"
        ));
    }
    if after != BASELINE {
        return Err(format!("refused update changed the baseline: {after}"));
    }
    Ok(())
}

/// Control: the same empty decision list from a completed run that analyzed
/// the entry's file is a real "resolved" answer, so the entry is removed.
#[test]
fn baseline_update_completed_empty_decision_still_removes_resolved() -> Result<(), String> {
    let dir = scratch("control")?;
    let result = update(
        &dir,
        r#"{"schema_version":"0.1","status":"advisory","analysis_scope":{"scope":"diff_scoped_changed_files","changed_production_files":["src/lib.rs"],"cap_omitted_seams":0,"omitted_by_policy":0},"decisions":[]}"#,
    );
    let _ = fs::remove_dir_all(&dir);
    let (code, stderr, after) = result?;
    if code != Some(0) {
        return Err(format!("expected exit 0, got {code:?}; stderr: {stderr}"));
    }
    if after.contains("reviewed-debt") {
        return Err(format!(
            "completed empty decision kept the resolved entry: {after}"
        ));
    }
    Ok(())
}
