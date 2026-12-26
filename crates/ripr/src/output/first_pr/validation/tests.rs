#![cfg(not(ripr_lib_test_skip = "output"))]
use super::validate_preflight;
#[cfg(unix)]
use super::validate_start_here_packet;
use serde_json::{Value, json};

fn preflight_with(recovery: Value) -> Value {
    let mut check = json!({
        "id": "git_head",
        "status": "needs_attention",
        "message": "Head ref is missing."
    });
    check["recovery_commands"] = recovery.clone();
    json!({
        "status": "needs_attention",
        "mode": "write",
        "checks": [check],
        "recovery_commands": recovery
    })
}

fn violations_for(recovery: Value) -> Vec<String> {
    let mut violations = Vec::new();
    validate_preflight(&preflight_with(recovery), &mut violations);
    violations
}

#[test]
fn preflight_accepts_well_formed_recovery_commands() {
    assert!(violations_for(json!(["git -C . rev-parse --verify HEAD"])).is_empty());
}

#[test]
fn preflight_rejects_malformed_recovery_commands() {
    for malformed in [json!([null]), json!([""]), json!([]), json!("not an array")] {
        let violations = violations_for(malformed.clone());
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("recovery_commands")),
            "{malformed} was accepted: {violations:?}"
        );
    }
}

#[test]
fn preflight_rejects_whitespace_only_recovery_command_entries() {
    // `""` is already covered above. Whitespace-only entries are a
    // distinct mutation of dropping `trim()` in `validate_recovery_fields`.
    for malformed in [json!(["   "]), json!(["\t"]), json!([" \n "])] {
        let violations = violations_for(malformed.clone());
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("recovery_commands")),
            "{malformed} was accepted: {violations:?}"
        );
    }
}

#[test]
fn preflight_rejects_non_string_recovery_guidance() {
    let mut preflight = preflight_with(json!(["git status"]));
    preflight["recovery_guidance"] = json!(7);
    let mut violations = Vec::new();
    validate_preflight(&preflight, &mut violations);
    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("recovery_guidance")),
        "{violations:?}"
    );
}

/// A FIFO at `start-here.json` must fail validation without blocking (#19218).
#[cfg(unix)]
#[test]
fn validate_start_here_packet_refuses_fifo_without_blocking() -> Result<(), String> {
    use std::sync::mpsc;
    use std::time::Duration;

    let dir = std::env::temp_dir().join(format!(
        "ripr-validate-start-here-fifo-{}",
        crate::testing::unique_temp_suffix()
    ));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let json = dir.join("start-here.json");
    let markdown = dir.join("start-here.md");
    std::fs::write(&markdown, "# x\n").map_err(|err| err.to_string())?;
    let made = std::process::Command::new("mkfifo")
        .arg(&json)
        .status()
        .map_err(|err| format!("mkfifo: {err}"))?;
    assert!(made.success(), "mkfifo failed");
    let (tx, rx) = mpsc::channel();
    let probe_json = json.clone();
    let probe_markdown = markdown.clone();
    std::thread::spawn(move || {
        let _ = tx.send(validate_start_here_packet(
            &probe_json,
            &probe_markdown,
            "ripr first-pr",
        ));
    });
    let outcome = rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|err| format!("validate_start_here_packet blocked on fifo: {err}"))?;
    assert!(outcome.is_err(), "fifo start-here must be refused");
    std::fs::remove_file(&json).map_err(|err| err.to_string())?;
    std::fs::write(
        &json,
        r#"{
  "schema_version": "0.1",
  "tool": "ripr",
  "kind": "first_pr_start_here",
  "status": "no_action",
  "posture": "advisory",
  "selected": {
    "state": "no_action",
    "output_state": "no_actionable_gap",
    "reason": "No repairable PR-local Rust gap was selected."
  },
  "commands": {},
  "artifacts": []
}"#,
    )
    .map_err(|err| err.to_string())?;
    validate_start_here_packet(&json, &markdown, "ripr first-pr")
        .map_err(|err| format!("regular start-here control must validate: {err}"))?;
    std::fs::remove_dir_all(&dir).map_err(|err| err.to_string())?;
    Ok(())
}
