#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;

fn write_opts(gap: &str, status: &str) -> ReceiptWriteOptions {
    ReceiptWriteOptions {
        canonical_gap_id: gap.to_string(),
        packet_id: None,
        verify_command: "cargo test -p ripr".to_string(),
        verify_status: status.to_string(),
        current_head: None,
        out: None,
        json: true,
        root: None,
    }
}

// ── write happy path ──────────────────────────────────────────────────────

#[test]
fn receipt_write_valid_args_writes_json() -> Result<(), String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let opts = ReceiptWriteOptions {
        canonical_gap_id: "crates_ripr_src_lib.rs:error_path:c1a03250".to_string(),
        packet_id: Some("packet-abc123".to_string()),
        verify_command: "cargo test -p ripr".to_string(),
        verify_status: "passed".to_string(),
        current_head: Some(crate::agent::artifact::current_git_head(
            &std::env::current_dir().map_err(|err| err.to_string())?,
        )?),
        out: None,
        json: true,
        root: None,
    };
    let rendered = write_receipt(&opts)?;
    let value: serde_json::Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("receipt JSON should parse: {err}"))?;

    assert_eq!(value["schema_version"], "0.1");
    assert_eq!(value["tool"], "ripr");
    assert_eq!(value["kind"], "receipt");
    assert_eq!(
        value["canonical_gap_id"],
        "crates_ripr_src_lib.rs:error_path:c1a03250"
    );
    assert_eq!(value["packet_id"], "packet-abc123");
    assert_eq!(value["packet_id_available"], true);
    assert_eq!(value["verify_command"], "cargo test -p ripr");
    assert_eq!(value["verify_status"], "passed");
    assert_eq!(
        value["current_head"],
        crate::agent::artifact::current_git_head(
            &std::env::current_dir().map_err(|err| err.to_string())?
        )?
    );
    assert!(value["written_at"].as_str().unwrap_or("").contains('T'));
    assert!(
        value["limits_note"]
            .as_str()
            .unwrap_or("")
            .contains("Static evidence")
    );
    Ok(())
}

#[test]
fn receipt_write_without_packet_id_records_null() -> Result<(), String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let opts = write_opts("crates_ripr_src_lib.rs:error_path:c1a03250", "not_run");
    let rendered = write_receipt(&opts)?;
    let value: serde_json::Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("receipt JSON should parse: {err}"))?;
    assert_eq!(value["packet_id"], serde_json::Value::Null);
    assert_eq!(value["packet_id_available"], false);
    assert_eq!(
        value["current_head"],
        crate::agent::artifact::current_git_head(
            &std::env::current_dir().map_err(|err| err.to_string())?
        )?
    );
    Ok(())
}

#[test]
fn receipt_write_all_valid_statuses_accepted() -> Result<(), String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    for status in VALID_VERIFY_STATUSES {
        write_receipt(&write_opts("gap:test:aabbccdd", status))
            .map_err(|e| format!("status {status:?} should be accepted: {e}"))?;
    }
    Ok(())
}

// ── write fail-closed ─────────────────────────────────────────────────────

#[test]
fn receipt_write_missing_gap_exits_nonzero() -> Result<(), String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let opts = ReceiptWriteOptions {
        canonical_gap_id: "".to_string(),
        packet_id: None,
        verify_command: "cargo test".to_string(),
        verify_status: "passed".to_string(),
        current_head: None,
        out: None,
        json: true,
        root: None,
    };
    match write_receipt(&opts) {
        Ok(_) => Err("write_receipt should have failed with missing gap".to_string()),
        Err(err) => {
            if err.contains("canonical_gap_id") {
                Ok(())
            } else {
                Err(format!("error should mention canonical_gap_id, got: {err}"))
            }
        }
    }
}

#[test]
fn receipt_write_invalid_status_exits_nonzero() -> Result<(), String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let opts = write_opts("gap:demo:aabbccdd", "bogus");
    match write_receipt(&opts) {
        Ok(_) => Err("write_receipt should have failed with invalid status".to_string()),
        Err(err) => {
            if !err.contains("bogus") {
                return Err(format!("error should echo the bad status, got: {err}"));
            }
            if !err.contains("passed") {
                return Err(format!("error should list valid values, got: {err}"));
            }
            Ok(())
        }
    }
}

#[test]
fn receipt_write_invalid_current_head_exits_nonzero() -> Result<(), String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    for current_head in ["abc1234567890", "0123456789abcdef0123456789abcdef0123456g"] {
        let mut opts = write_opts("gap:demo:aabbccdd", "passed");
        opts.current_head = Some(current_head.to_string());
        match write_receipt(&opts) {
            Ok(_) => {
                return Err(format!(
                    "write_receipt should reject invalid current head {current_head:?}"
                ));
            }
            Err(err) if err.contains("40-character hexadecimal SHA") => {}
            Err(err) => {
                return Err(format!(
                    "error should explain current-head format, got: {err}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn receipt_write_rejects_plausible_but_stale_current_head() -> Result<(), String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let mut opts = write_opts("gap:demo:aabbccdd", "passed");
    opts.current_head = Some("0123456789abcdef0123456789abcdef01234567".to_string());
    match write_receipt(&opts) {
        Ok(_) => Err("write_receipt should reject a stale current head".to_string()),
        Err(err) if err.contains("does not match actual repository HEAD") => Ok(()),
        Err(err) => Err(format!(
            "error should identify the HEAD mismatch, got: {err}"
        )),
    }
}

#[test]
fn receipt_write_missing_verify_command_exits_nonzero() -> Result<(), String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let opts = ReceiptWriteOptions {
        canonical_gap_id: "gap:demo:aabbccdd".to_string(),
        packet_id: None,
        verify_command: "".to_string(),
        verify_status: "passed".to_string(),
        current_head: None,
        out: None,
        json: true,
        root: None,
    };
    match write_receipt(&opts) {
        Ok(_) => Err("write_receipt should have failed with missing verify-command".to_string()),
        Err(err) => {
            if err.contains("--verify-command") {
                Ok(())
            } else {
                Err(format!("error should mention --verify-command, got: {err}"))
            }
        }
    }
}

// ── check happy path ──────────────────────────────────────────────────────

#[test]
fn receipt_check_names_the_rewrite_for_a_not_run_receipt() -> Result<(), String> {
    // A ledger-printed receipt command records `--status not_run`; the check
    // says how to turn it into a verification record. A passed receipt gets
    // no such step.
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let dir =
        std::env::temp_dir().join(format!("ripr-receipt-check-not-run-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;
    let check = |status: &str| -> Result<String, String> {
        let path = dir.join(format!("{status}.json"));
        let rendered = write_receipt(&write_opts("gap:check:notrun", status))?;
        std::fs::write(&path, &rendered).map_err(|e| format!("write temp receipt failed: {e}"))?;
        let (message, _) = check_receipt(&ReceiptCheckOptions {
            gap: None,
            path: Some(path),
            ledger: None,
            json: false,
            root: None,
        })?;
        Ok(message)
    };
    let not_run = check("not_run")?;
    assert!(not_run.contains("structurally valid"), "{not_run}");
    assert!(
        not_run.contains("verify_status is not_run")
            && not_run.contains("`--status passed`")
            && not_run.contains("same --gap, --verify-command and --out"),
        "{not_run}"
    );
    let passed = check("passed")?;
    assert!(!passed.contains("not_run"), "{passed}");
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn receipt_check_valid_receipt_exits_zero() -> Result<(), String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let dir = std::env::temp_dir().join(format!("ripr-receipt-check-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;
    let path = dir.join("receipt.json");

    let opts = write_opts("gap:check:aabbccdd", "passed");
    let rendered = write_receipt(&opts)?;
    std::fs::write(&path, &rendered).map_err(|e| format!("write temp receipt failed: {e}"))?;

    let check_opts = ReceiptCheckOptions {
        gap: None,
        path: Some(path.clone()),
        ledger: None,
        json: false,
        root: None,
    };
    let (result, cross_ref) = check_receipt(&check_opts)?;
    assert!(
        result.contains("structurally valid"),
        "should report valid, got: {result}"
    );
    // No ledger provided → cross-reference must be not_available (fail-closed).
    assert_eq!(
        cross_ref,
        ReceiptCrossRefResult::NotAvailable,
        "cross_ref should be not_available when no ledger given"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

// ── check fail-closed ─────────────────────────────────────────────────────

#[test]
fn receipt_check_missing_file_exits_nonzero() -> Result<(), String> {
    let opts = ReceiptCheckOptions {
        gap: None,
        path: Some(PathBuf::from(
            "target/ripr/receipts/nonexistent-receipt.json",
        )),
        ledger: None,
        json: false,
        root: None,
    };
    match check_receipt(&opts) {
        Ok(_) => Err("check_receipt should have failed for missing file".to_string()),
        Err(err) => {
            if !(err.contains("not found") || err.contains("unreadable")) {
                return Err(format!(
                    "error should say not found or unreadable, got: {err}"
                ));
            }
            // The recovery route names the producing command in plain
            // words, and the raw OS errno must not leak (#9851).
            if !err.contains("ripr receipt write") {
                return Err(format!(
                    "error should name the `ripr receipt write` recovery route, got: {err}"
                ));
            }
            if err.contains("os error") {
                return Err(format!("error should not leak a raw OS errno, got: {err}"));
            }
            Ok(())
        }
    }
}

#[test]
fn receipt_check_missing_ledger_names_recovery_route() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-receipt-check-missing-ledger-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;
    let receipt_path = dir.join("receipt.json");
    std::fs::write(
        &receipt_path,
        serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "receipt",
            "canonical_gap_id": "gap:demo",
            "verify_command": "cargo test",
            "verify_status": "passed",
            "current_head": "0123456789abcdef0123456789abcdef01234567",
            "written_at": "2026-10-01T00:00:00Z"
        })
        .to_string(),
    )
    .map_err(|e| format!("write receipt failed: {e}"))?;
    let opts = ReceiptCheckOptions {
        gap: None,
        path: Some(receipt_path),
        ledger: Some(dir.join("missing-ledger.json")),
        json: false,
        root: None,
    };
    match check_receipt(&opts) {
        Ok(_) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err("check_receipt should have failed for a missing --ledger".to_string())
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&dir);
            if !err.contains("receipt check --ledger") || !err.contains("not found") {
                return Err(format!(
                    "error should name the missing ledger path, got: {err}"
                ));
            }
            if !err.contains("reports gap-ledger") {
                return Err(format!(
                    "error should name the gap-ledger recovery route, got: {err}"
                ));
            }
            if err.contains("os error") {
                return Err(format!("error should not leak a raw OS errno, got: {err}"));
            }
            Ok(())
        }
    }
}

#[test]
fn receipt_check_malformed_json_exits_nonzero() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-receipt-check-malformed-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;
    let path = dir.join("bad.json");
    std::fs::write(&path, b"{ not valid json")
        .map_err(|e| format!("write bad json failed: {e}"))?;

    let check_opts = ReceiptCheckOptions {
        gap: None,
        path: Some(path),
        ledger: None,
        json: false,
        root: None,
    };
    match check_receipt(&check_opts) {
        Ok(_) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err("check_receipt should have failed for malformed JSON".to_string())
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&dir);
            if err.contains("malformed") {
                Ok(())
            } else {
                Err(format!("error should say malformed, got: {err}"))
            }
        }
    }
}

#[test]
fn receipt_check_missing_required_field_exits_nonzero() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-receipt-check-missing-field-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;
    let path = dir.join("missing_field.json");
    // Missing canonical_gap_id
    let json = serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "receipt",
        "verify_command": "cargo test",
        "verify_status": "passed",
        "written_at": "2026-06-11T00:00:00Z"
    });
    std::fs::write(&path, json.to_string()).map_err(|e| format!("write json failed: {e}"))?;

    let check_opts = ReceiptCheckOptions {
        gap: None,
        path: Some(path),
        ledger: None,
        json: false,
        root: None,
    };
    match check_receipt(&check_opts) {
        Ok(_) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err("check_receipt should have failed for missing field".to_string())
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&dir);
            if err.contains("canonical_gap_id") {
                Ok(())
            } else {
                Err(format!("error should mention canonical_gap_id, got: {err}"))
            }
        }
    }
}

/// #14291: `kind`, `tool` and `schema_version` must name the record this
/// ripr writes; a writer-produced receipt in the same test stays valid.
#[test]
fn receipt_check_rejects_foreign_identity_fields() -> Result<(), String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let dir = std::env::temp_dir().join(format!(
        "ripr-receipt-check-identity-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;
    let base = serde_json::json!({
        "schema_version": RECEIPT_SCHEMA_VERSION,
        "tool": "ripr",
        "kind": "receipt",
        "canonical_gap_id": "gap:demo",
        "verify_command": "cargo test",
        "verify_status": "passed",
        "current_head": "0123456789abcdef0123456789abcdef01234567",
        "written_at": "2026-10-01T00:00:00Z"
    });
    let check = |name: &str, value: &serde_json::Value| {
        let path = dir.join(format!("{name}.json"));
        std::fs::write(&path, value.to_string())
            .map_err(|e| format!("write receipt failed: {e}"))?;
        Ok::<_, String>(check_receipt(&ReceiptCheckOptions {
            gap: None,
            path: Some(path),
            ledger: None,
            json: false,
            root: None,
        }))
    };
    let long = "x".repeat(200);
    let cases: Vec<(&str, &str, serde_json::Value, &str)> = vec![
        (
            "future_schema",
            "schema_version",
            serde_json::json!("9.9"),
            "\"9.9\"",
        ),
        (
            "zero_schema",
            "schema_version",
            serde_json::json!("0.0"),
            "\"0.0\"",
        ),
        (
            "numeric_schema",
            "schema_version",
            serde_json::json!(0.1),
            "a number",
        ),
        (
            "agent_kind",
            "kind",
            serde_json::json!("agent_receipt"),
            "\"agent_receipt\"",
        ),
        (
            "other_tool",
            "tool",
            serde_json::json!("other-tool"),
            "\"other-tool\"",
        ),
        (
            "long_tool",
            "tool",
            serde_json::json!(long),
            "a long or non-printable string",
        ),
        (
            "control_kind",
            "kind",
            serde_json::json!("rec\u{1b}[2J"),
            "a long or non-printable string",
        ),
    ];
    let mut failures = Vec::new();
    for (name, field, found, described) in cases {
        let mut receipt = base.clone();
        receipt[field] = found;
        match check(name, &receipt)? {
            Ok((text, _)) => failures.push(format!("{name}: accepted: {text}")),
            Err(err) => {
                let expected = match field {
                    "schema_version" => RECEIPT_SCHEMA_VERSION,
                    "tool" => "ripr",
                    _ => "receipt",
                };
                let names_field =
                    err.contains(&format!("`{field}` is {described}, expected {expected:?};"));
                let next_step = err.contains("rewrite");
                if !names_field || !next_step || err.contains(&"x".repeat(40)) {
                    failures.push(format!("{name}: unexpected error: {err}"));
                }
            }
        }
    }
    // A receipt missing `current_head` keeps the #4737 explanation even
    // when an identity field is also wrong.
    let mut pre_head = base.clone();
    pre_head["kind"] = serde_json::json!("agent_receipt");
    if let Some(object) = pre_head.as_object_mut() {
        object.remove("current_head");
    }
    match check("pre_head", &pre_head)? {
        Err(err) if err.contains("missing required field `current_head`") => {}
        other => failures.push(format!("pre-HEAD receipt: {other:?}")),
    }
    // Control: the writer's own receipt still checks as valid.
    let written = write_receipt(&write_opts("gap:demo", "passed"))?;
    let written: serde_json::Value =
        serde_json::from_str(&written).map_err(|e| format!("parse written receipt: {e}"))?;
    match check("written", &written)? {
        Ok((text, _)) if text.contains("structurally valid") => {}
        other => failures.push(format!("writer-produced receipt: {other:?}")),
    }
    let _ = std::fs::remove_dir_all(&dir);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn receipt_check_missing_current_head_exits_nonzero() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-receipt-check-missing-head-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;
    let path = dir.join("missing_head.json");
    let json = serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "receipt",
        "canonical_gap_id": "gap:test:aabbccdd",
        "verify_command": "cargo test",
        "verify_status": "passed",
        "written_at": "2026-06-11T00:00:00Z"
    });
    std::fs::write(&path, json.to_string()).map_err(|e| format!("write json failed: {e}"))?;
    // The rewrite targets the file that was checked, so following it
    // repairs an explicit `--path` receipt instead of writing elsewhere.
    let out_arg = format!("--out {}", shell_arg(&path.display().to_string()));

    let result = check_receipt(&ReceiptCheckOptions {
        gap: None,
        path: Some(path),
        ledger: None,
        json: false,
        root: None,
    });
    let _ = std::fs::remove_dir_all(&dir);
    match result {
        Ok(_) => Err("check_receipt should reject a receipt without current_head".to_string()),
        // #4737: the rejection names why (a pre-HEAD-binding receipt)
        // and the rewrite command, not only the missing field. The
        // verify-command token is host-quoted (#7729).
        Err(err)
            if err.contains("missing required field `current_head`")
                && err.contains("ripr 0.10 or earlier")
                && err.contains(
                    &format!(
                        "ripr receipt write --gap gap:test:aabbccdd --verify-command {} --status <passed|failed|not_run|unknown>",
                        shell_arg("cargo test")
                    ),
                )
                && err.ends_with(&out_arg) =>
        {
            Ok(())
        }
        Err(err) => Err(format!("error should explain the missing current_head, got: {err}")),
    }
}

#[test]
fn receipt_check_invalid_current_head_exits_nonzero() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-receipt-check-invalid-head-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;
    let path = dir.join("invalid_head.json");
    let json = serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "receipt",
        "canonical_gap_id": "gap:test:aabbccdd",
        "verify_command": "cargo test",
        "verify_status": "passed",
        "current_head": "not-a-sha",
        "written_at": "2026-06-11T00:00:00Z"
    });
    std::fs::write(&path, json.to_string()).map_err(|e| format!("write json failed: {e}"))?;

    let result = check_receipt(&ReceiptCheckOptions {
        gap: None,
        path: Some(path),
        ledger: None,
        json: false,
        root: None,
    });
    let _ = std::fs::remove_dir_all(&dir);
    match result {
        Ok(_) => Err("check_receipt should reject an invalid current_head".to_string()),
        Err(err) if err.contains("current_head") => Ok(()),
        Err(err) => Err(format!("error should mention current_head, got: {err}")),
    }
}

#[test]
fn receipt_check_invalid_status_in_file_exits_nonzero() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-receipt-check-bad-status-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;
    let path = dir.join("bad_status.json");
    let json = serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "receipt",
        "canonical_gap_id": "gap:test:aabbccdd",
        "verify_command": "cargo test",
        "verify_status": "invalid_status",
        "current_head": "0123456789abcdef0123456789abcdef01234567",
        "written_at": "2026-06-11T00:00:00Z"
    });
    std::fs::write(&path, json.to_string()).map_err(|e| format!("write json failed: {e}"))?;

    let check_opts = ReceiptCheckOptions {
        gap: None,
        path: Some(path),
        ledger: None,
        json: false,
        root: None,
    };
    match check_receipt(&check_opts) {
        Ok(_) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err("check_receipt should have failed for invalid status".to_string())
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&dir);
            if err.contains("invalid_status") {
                Ok(())
            } else {
                Err(format!(
                    "error should mention the bad status value, got: {err}"
                ))
            }
        }
    }
}

#[test]
fn receipt_check_no_path_no_gap_exits_nonzero() -> Result<(), String> {
    let opts = ReceiptCheckOptions {
        gap: None,
        path: None,
        ledger: None,
        json: false,
        root: None,
    };
    match check_receipt(&opts) {
        Ok(_) => Err("check_receipt should have failed with no path and no gap".to_string()),
        Err(err) => {
            if err.contains("--path") || err.contains("--gap") {
                Ok(())
            } else {
                Err(format!("error should require path or gap, got: {err}"))
            }
        }
    }
}

// ── RIPR-SPEC-0110 controls: cross-reference tests ────────────────────────

fn make_receipt_file(dir: &std::path::Path, gap_id: &str) -> Result<PathBuf, String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let path = dir.join("receipt.json");
    let json = serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "receipt",
        "canonical_gap_id": gap_id,
        "verify_command": "cargo test",
        "verify_status": "passed",
        "current_head": crate::agent::artifact::current_git_head(
            &std::env::current_dir().map_err(|err| err.to_string())?
        )?,
        "written_at": "2026-06-14T00:00:00Z"
    });
    std::fs::write(&path, json.to_string()).map_err(|e| format!("write receipt failed: {e}"))?;
    Ok(path)
}

fn make_ledger_file(dir: &std::path::Path, gap_ids: &[&str]) -> Result<PathBuf, String> {
    let path = dir.join("ledger.json");
    let records: Vec<serde_json::Value> = gap_ids
        .iter()
        .map(|id| {
            serde_json::json!({
                "gap_id": id,
                "canonical_gap_id": id,
                "kind": "MissingValueAssertion",
                "language": "rust",
                "language_status": "stable",
                "scope": "repo_scoped",
                "evidence_class": "return_value",
                "gap_state": "actionable",
                "policy_state": "new",
                "repairability": "repairable",
                "authority_boundary": "gate_decision_artifact_only"
            })
        })
        .collect();
    let ledger = serde_json::json!(records);
    std::fs::write(&path, ledger.to_string()).map_err(|e| format!("write ledger failed: {e}"))?;
    Ok(path)
}

/// Control 1 (RIPR-SPEC-0110): receipt's canonical_gap_id NOT in the live
/// gap set → `orphan_receipt`.
#[test]
fn receipt_check_orphan_when_gap_absent_from_ledger() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-xref-orphan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;

    let receipt_path = make_receipt_file(&dir, "gap:missing:aabbccdd")?;
    // Ledger contains a DIFFERENT gap — the receipt's gap is absent.
    let ledger_path = make_ledger_file(&dir, &["gap:other:1234abcd"])?;

    let opts = ReceiptCheckOptions {
        gap: None,
        path: Some(receipt_path),
        ledger: Some(ledger_path),
        json: false,
        root: None,
    };
    let (msg, cross_ref) = check_receipt(&opts)?;
    assert_eq!(
        cross_ref,
        ReceiptCrossRefResult::OrphanReceipt,
        "gap absent from ledger → orphan_receipt; msg: {msg}"
    );
    assert!(
        msg.contains("orphan_receipt"),
        "message should mention orphan_receipt, got: {msg}"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// Control 2 (RIPR-SPEC-0110): no `--ledger` → cross-reference is
/// `not_available` (NEVER `receipt_ok`); structural check still exits 0.
/// This is the fail-closed core: ledger-absent ≠ receipt valid.
#[test]
fn receipt_check_cross_reference_not_available_when_ledger_absent() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-xref-noledger-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;

    let receipt_path = make_receipt_file(&dir, "gap:demo:aabbccdd")?;

    let opts = ReceiptCheckOptions {
        gap: None,
        path: Some(receipt_path),
        ledger: None, // ← no ledger
        json: false,
        root: None,
    };
    let (msg, cross_ref) = check_receipt(&opts)?;

    // Must be not_available, NEVER receipt_ok.
    assert_eq!(
        cross_ref,
        ReceiptCrossRefResult::NotAvailable,
        "ledger absent → must be not_available, not receipt_ok; msg: {msg}"
    );
    assert_ne!(
        cross_ref,
        ReceiptCrossRefResult::ReceiptOk,
        "ledger absent must NEVER produce receipt_ok"
    );
    assert!(
        msg.contains("not_available"),
        "message should contain not_available, got: {msg}"
    );
    // Structural check succeeds → check_receipt returns Ok (exit 0 semantics).

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #4727: a `--ledger` that was named but cannot be read or parsed is an
/// error (exit 2), not `not_available` with exit 0. Only an absent
/// `--ledger` yields `not_available`.
#[test]
fn receipt_check_fails_when_named_ledger_is_unreadable_or_unparsable() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-xref-badledger-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;
    let receipt_path = make_receipt_file(&dir, "gap:demo:aabbccdd")?;
    let garbage = dir.join("garbage.json");
    std::fs::write(&garbage, "not json").map_err(|e| format!("write garbage: {e}"))?;
    let check = |ledger: PathBuf| {
        check_receipt(&ReceiptCheckOptions {
            gap: None,
            path: Some(receipt_path.clone()),
            ledger: Some(ledger),
            json: true,
            root: None,
        })
    };
    let missing_result = check(dir.join("nope.json"));
    let garbage_result = check(garbage);
    let _ = std::fs::remove_dir_all(&dir);
    match missing_result {
        Err(err) if err.contains("unreadable") => {}
        other => return Err(format!("missing ledger must fail, got {other:?}")),
    }
    match garbage_result {
        Err(err) if err.contains("is not a gap decision ledger") => Ok(()),
        other => Err(format!("unparsable ledger must fail, got {other:?}")),
    }
}

/// #4727: `--gap` names which gap the receipt must be for. A receipt for
/// a different gap, reached via `--path`, must not pass as its check.
#[test]
fn receipt_check_refuses_receipt_for_a_different_gap() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-xref-gapmismatch-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;
    let receipt_path = make_receipt_file(&dir, "gap:one:aabbccdd")?;
    let check = |gap: &str| {
        check_receipt(&ReceiptCheckOptions {
            gap: Some(gap.to_string()),
            path: Some(receipt_path.clone()),
            ledger: None,
            json: false,
            root: None,
        })
    };
    let other = check("gap:two:aabbccdd");
    let same = check("gap:one:aabbccdd");
    let _ = std::fs::remove_dir_all(&dir);
    match other {
        Err(err) if err.contains("not the requested --gap `gap:two:aabbccdd`") => {}
        other => return Err(format!("mismatched --gap must fail, got {other:?}")),
    }
    match same {
        Ok((_, ReceiptCrossRefResult::NotAvailable)) => Ok(()),
        other => Err(format!(
            "matching --gap must pass structurally, got {other:?}"
        )),
    }
}

/// Control 3 (RIPR-SPEC-0110): receipt's canonical_gap_id IS in the live
/// gap set → `receipt_ok`.
#[test]
fn receipt_check_ok_when_gap_present() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-xref-ok-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create temp dir failed: {e}"))?;

    let gap_id = "gap:present:aabbccdd";
    let receipt_path = make_receipt_file(&dir, gap_id)?;
    let ledger_path = make_ledger_file(&dir, &[gap_id])?;

    let opts = ReceiptCheckOptions {
        gap: None,
        path: Some(receipt_path),
        ledger: Some(ledger_path),
        json: false,
        root: None,
    };
    let (msg, cross_ref) = check_receipt(&opts)?;
    assert_eq!(
        cross_ref,
        ReceiptCrossRefResult::ReceiptOk,
        "gap present in ledger → receipt_ok; msg: {msg}"
    );
    assert!(
        msg.contains("receipt_ok"),
        "message should mention receipt_ok, got: {msg}"
    );
    // The state must not read as a closure verdict (RC walk).
    assert!(
        msg.contains("does not say the gap is closed"),
        "receipt_ok must say what it does not establish, got: {msg}"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

// ── receipt_out_path resolution ───────────────────────────────────────────

#[test]
fn receipt_out_path_uses_explicit_path_when_provided() {
    let opts = ReceiptWriteOptions {
        canonical_gap_id: "gap:test:aabbccdd".to_string(),
        packet_id: None,
        verify_command: "cargo test".to_string(),
        verify_status: "passed".to_string(),
        current_head: None,
        out: Some(PathBuf::from("custom/path/r.json")),
        json: true,
        root: None,
    };
    assert_eq!(receipt_out_path(&opts), PathBuf::from("custom/path/r.json"));
}

#[test]
fn receipt_out_path_defaults_to_canonical_location() {
    let opts = write_opts("gap:test:aabbccdd", "passed");
    assert_eq!(
        receipt_out_path(&opts),
        PathBuf::from("target/ripr/receipts/gap%3Atest%3Aaabbccdd.json")
    );
}

// ── receipt_file_stem portability ─────────────────────────────────────────

#[test]
fn receipt_file_stem_percent_encodes_filesystem_unsafe_characters() {
    assert_eq!(
        receipt_file_stem("gap:rust:pricing:aabbccdd"),
        "gap%3Arust%3Apricing%3Aaabbccdd"
    );
    assert_eq!(
        receipt_file_stem("a<b>c:d\"e/f\\g|h?i*j"),
        "a%3Cb%3Ec%3Ad%22e%2Ff%5Cg%7Ch%3Fi%2Aj"
    );
    assert_eq!(receipt_file_stem("gap\u{0007}bell"), "gap%07bell");
    assert_eq!(receipt_file_stem("100%certain"), "100%25certain");
    assert_eq!(receipt_file_stem("gap.test_ok-1"), "gap.test_ok-1");
}

#[test]
fn receipt_file_stem_is_collision_free_for_distinct_gap_ids() {
    // A lossy `-` mapping would collapse these pairs onto one file name,
    // letting a default write overwrite another gap's receipt.
    for (left, right) in [
        ("gap:rust:a-b", "gap:rust:a:b"),
        ("gap:rust:a%3Ab", "gap:rust:a:b"),
        ("gap:rust:a b", "gap:rust:a%20b"),
    ] {
        assert_ne!(
            receipt_file_stem(left),
            receipt_file_stem(right),
            "distinct gap ids must not share a default receipt file: {left} vs {right}"
        );
    }
}

#[test]
fn receipt_write_and_check_resolve_the_same_default_path() -> Result<(), String> {
    let gap = "gap:rust:pricing:discount:threshold-boundary";
    let write_path = receipt_out_path(&write_opts(gap, "passed"));
    let check_opts = ReceiptCheckOptions {
        gap: Some(gap.to_string()),
        path: None,
        ledger: None,
        json: false,
        root: None,
    };
    let check_path = resolve_check_path(&check_opts)?;
    assert_eq!(write_path, check_path);
    let file_name = check_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("default receipt path has no UTF-8 file name: {check_path:?}"))?;
    assert!(
        !file_name.chars().any(|c| matches!(
            c,
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
        ) || c.is_ascii_control()),
        "default receipt file name must be filesystem-portable: {file_name}"
    );
    Ok(())
}

#[test]
fn receipt_check_resolves_a_0_10_raw_gap_id_file_name() -> Result<(), String> {
    let base =
        std::env::temp_dir().join(format!("ripr-receipt-legacy-path-{}", std::process::id()));
    let receipts = base.join(RECEIPT_DEFAULT_DIRECTORY);
    std::fs::create_dir_all(&receipts).map_err(|e| format!("create dir failed: {e}"))?;
    let gap = "gap:4b5fdc1a2a157b0d";
    let opts = ReceiptCheckOptions {
        gap: Some(gap.to_string()),
        path: None,
        ledger: None,
        json: false,
        root: None,
    };
    let encoded = receipt_default_path(gap);
    let legacy = PathBuf::from(RECEIPT_DEFAULT_DIRECTORY).join("gap:4b5fdc1a2a157b0d.json");

    // Nothing on disk: the current encoded path is reported as missing.
    let nothing = resolve_check_path_from(&opts, &base);
    // Only the 0.10 file name exists: resolve it.
    let legacy_written = std::fs::write(base.join(&legacy), "{}");
    let only_legacy = resolve_check_path_from(&opts, &base);
    // Both exist: the current encoded file wins.
    let encoded_written = std::fs::write(base.join(&encoded), "{}");
    let both = resolve_check_path_from(&opts, &base);
    let _ = std::fs::remove_dir_all(&base);

    legacy_written.map_err(|e| format!("write legacy failed: {e}"))?;
    encoded_written.map_err(|e| format!("write encoded failed: {e}"))?;
    assert_eq!(nothing?, encoded);
    assert_eq!(only_legacy?, legacy);
    assert_eq!(both?, encoded);
    Ok(())
}

/// A dangling link at the current encoded path is still the current
/// receipt: the check must report it, not fall back to a 0.10 file.
#[cfg(unix)]
#[test]
fn receipt_check_keeps_a_dangling_current_path_over_the_0_10_name() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!(
        "ripr-receipt-dangling-current-{}",
        std::process::id()
    ));
    let receipts = base.join(RECEIPT_DEFAULT_DIRECTORY);
    std::fs::create_dir_all(&receipts).map_err(|e| format!("create dir failed: {e}"))?;
    let gap = "gap:4b5fdc1a2a157b0d";
    let opts = ReceiptCheckOptions {
        gap: Some(gap.to_string()),
        path: None,
        ledger: None,
        json: false,
        root: None,
    };
    let encoded = receipt_default_path(gap);
    let legacy = PathBuf::from(RECEIPT_DEFAULT_DIRECTORY).join("gap:4b5fdc1a2a157b0d.json");
    let legacy_written = std::fs::write(base.join(&legacy), "{}");
    let linked = std::os::unix::fs::symlink(base.join("missing-target"), base.join(&encoded));
    let resolved = resolve_check_path_from(&opts, &base);
    let _ = std::fs::remove_dir_all(&base);

    legacy_written.map_err(|e| format!("write legacy failed: {e}"))?;
    linked.map_err(|e| format!("symlink failed: {e}"))?;
    assert_eq!(resolved?, encoded);
    Ok(())
}

#[test]
fn legacy_receipt_path_refuses_ids_that_name_another_directory() {
    for gap in [
        "",
        "gap/../../etc",
        "..",
        "gap/..",
        "../gap",
        "/etc/gap",
        "gap\\x",
        "gap\nx",
    ] {
        assert_eq!(legacy_receipt_default_path(gap), None, "{gap:?}");
    }
    // An id the encoding leaves unchanged has no separate legacy name.
    assert_eq!(legacy_receipt_default_path("gap-plain-id"), None);
    assert_eq!(
        legacy_receipt_default_path("gap:rust:a"),
        Some(PathBuf::from(RECEIPT_DEFAULT_DIRECTORY).join("gap:rust:a.json"))
    );
    // #15899: an ordinary Rust gap id embeds the file path, and 0.10
    // wrote it as nested directories below the receipts directory. Two
    // dots inside a name (a range predicate) are not a parent directory.
    assert_eq!(
        legacy_receipt_default_path(LEGACY_NESTED_GAP),
        Some(
            PathBuf::from(RECEIPT_DEFAULT_DIRECTORY)
                .join("gap:rust:src")
                .join("lib.rs:total:predicate:n==0..10.json")
        )
    );
}

const LEGACY_NESTED_GAP: &str = "gap:rust:src/lib.rs:total:predicate:n==0..10";

// Used only by the Unix tests below; unconfigured elsewhere so the
// Windows test build has no dead code under `-D warnings`.
#[cfg(unix)]
fn legacy_nested_base(label: &str) -> Result<PathBuf, String> {
    let base = std::env::temp_dir().join(format!(
        "ripr-receipt-legacy-nested-{label}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join(RECEIPT_DEFAULT_DIRECTORY))
        .map_err(|e| format!("create dir failed: {e}"))?;
    Ok(base)
}

fn gap_check_opts(gap: &str) -> ReceiptCheckOptions {
    ReceiptCheckOptions {
        gap: Some(gap.to_string()),
        path: None,
        ledger: None,
        json: false,
        root: None,
    }
}

/// #15899: the nested 0.10 path resolves, and the current encoded file
/// still wins when both exist. Unix only: Windows cannot create the
/// colon-named directory 0.10 wrote.
#[cfg(unix)]
#[test]
fn receipt_check_resolves_a_0_10_nested_gap_id_path() -> Result<(), String> {
    let base = legacy_nested_base("resolve")?;
    let opts = gap_check_opts(LEGACY_NESTED_GAP);
    let encoded = receipt_default_path(LEGACY_NESTED_GAP);
    let legacy = PathBuf::from(RECEIPT_DEFAULT_DIRECTORY)
        .join("gap:rust:src")
        .join("lib.rs:total:predicate:n==0..10.json");

    let nothing = resolve_check_path_from(&opts, &base);
    let nested_dir =
        std::fs::create_dir_all(base.join(RECEIPT_DEFAULT_DIRECTORY).join("gap:rust:src"));
    let legacy_written = std::fs::write(base.join(&legacy), "{}");
    let only_legacy = resolve_check_path_from(&opts, &base);
    let encoded_written = std::fs::write(base.join(&encoded), "{}");
    let both = resolve_check_path_from(&opts, &base);
    let _ = std::fs::remove_dir_all(&base);

    nested_dir.map_err(|e| format!("create nested dir failed: {e}"))?;
    legacy_written.map_err(|e| format!("write legacy failed: {e}"))?;
    encoded_written.map_err(|e| format!("write encoded failed: {e}"))?;
    assert_eq!(nothing?, encoded);
    assert_eq!(only_legacy?, legacy);
    assert_eq!(both?, encoded);
    Ok(())
}

/// A link on the nested path that leads out of the receipts directory is
/// not followed: the lookup falls back to the current path, whether the
/// link is the nested directory or the receipt file itself. A receipts
/// tree reached through a linked `target` is still inside itself.
#[cfg(unix)]
#[test]
fn receipt_check_does_not_follow_a_0_10_path_out_of_the_receipts_directory() -> Result<(), String> {
    use std::os::unix::fs::symlink;
    let encoded = receipt_default_path(LEGACY_NESTED_GAP);
    let legacy = PathBuf::from(RECEIPT_DEFAULT_DIRECTORY)
        .join("gap:rust:src")
        .join("lib.rs:total:predicate:n==0..10.json");
    let file_name = "lib.rs:total:predicate:n==0..10.json";
    let opts = gap_check_opts(LEGACY_NESTED_GAP);

    // The nested directory is a link to a directory outside.
    let base = legacy_nested_base("dir-link")?;
    let outside = base.join("outside");
    let setup = std::fs::create_dir_all(&outside)
        .and_then(|()| std::fs::write(outside.join(file_name), "{}"))
        .and_then(|()| {
            symlink(
                &outside,
                base.join(RECEIPT_DEFAULT_DIRECTORY).join("gap:rust:src"),
            )
        });
    let reachable = base.join(&legacy).exists();
    let dir_link = resolve_check_path_from(&opts, &base);
    let _ = std::fs::remove_dir_all(&base);
    setup.map_err(|e| format!("dir-link setup failed: {e}"))?;
    assert!(
        reachable,
        "the escaping receipt must exist through the link"
    );
    assert_eq!(dir_link?, encoded);

    // The receipt file is a link to a file outside.
    let base = legacy_nested_base("file-link")?;
    let outside = base.join("outside.json");
    let nested = base.join(RECEIPT_DEFAULT_DIRECTORY).join("gap:rust:src");
    let setup = std::fs::create_dir_all(&nested)
        .and_then(|()| std::fs::write(&outside, "{}"))
        .and_then(|()| symlink(&outside, nested.join(file_name)));
    let reachable = base.join(&legacy).exists();
    let file_link = resolve_check_path_from(&opts, &base);
    let _ = std::fs::remove_dir_all(&base);
    setup.map_err(|e| format!("file-link setup failed: {e}"))?;
    assert!(
        reachable,
        "the escaping receipt must exist through the link"
    );
    assert_eq!(file_link?, encoded);

    // `target` itself is a link: the receipt is still inside the
    // receipts directory, so it resolves.
    let base = legacy_nested_base("target-link")?;
    let real_target = base.join("real-target");
    let nested = real_target.join("ripr/receipts/gap:rust:src");
    let setup = std::fs::remove_dir_all(base.join("target"))
        .and_then(|()| std::fs::create_dir_all(&nested))
        .and_then(|()| std::fs::write(nested.join(file_name), "{}"))
        .and_then(|()| symlink(&real_target, base.join("target")));
    let target_link = resolve_check_path_from(&opts, &base);
    let _ = std::fs::remove_dir_all(&base);
    setup.map_err(|e| format!("target-link setup failed: {e}"))?;
    assert_eq!(target_link?, legacy);
    Ok(())
}

/// #15899: the not-found message names the file ripr looked for. The
/// default file name already contains `%XX`; it must not be escaped again.
#[test]
fn receipt_check_not_found_prints_the_path_it_looked_at() -> Result<(), String> {
    let gap = "gap:rust:src/absent_15899.rs:f:predicate:a==b";
    let Err(err) = check_receipt(&gap_check_opts(gap)) else {
        return Err("a missing receipt must not check".to_string());
    };
    let looked_at =
        "target/ripr/receipts/gap%3Arust%3Asrc%2Fabsent_15899.rs%3Af%3Apredicate%3Aa==b.json";
    assert_eq!(receipt_default_path(gap), PathBuf::from(looked_at));
    assert!(
        err.contains(&format!("receipt at {looked_at} not found")),
        "{err}"
    );
    assert!(!err.contains("%25"), "{err}");
    // A `--gap` lookup that finds nothing names the `--path` route.
    assert!(err.contains("`--path`"), "{err}");
    Ok(())
}

#[test]
fn bounded_receipt_file_stem_caps_the_complete_default_path() {
    let at_limit = "1".repeat(MAX_RECEIPT_FILENAME_STEM_LEN);
    let beyond_limit = format!("{at_limit}0");
    let distinct_beyond_limit = format!("{at_limit}1");
    let at_limit_path = receipt_default_path(&at_limit);
    let beyond_limit_path = receipt_default_path(&beyond_limit);
    let distinct_beyond_limit_path = receipt_default_path(&distinct_beyond_limit);

    assert_eq!(
        at_limit_path.to_string_lossy().len(),
        MAX_RECEIPT_DEFAULT_PATH_LEN
    );
    assert_eq!(
        beyond_limit_path.to_string_lossy().len(),
        MAX_RECEIPT_DEFAULT_PATH_LEN
    );
    assert_ne!(at_limit_path, beyond_limit_path);
    assert_ne!(beyond_limit_path, distinct_beyond_limit_path);
    assert!(
        beyond_limit_path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.contains('~'))
    );
}

#[test]
fn bounded_receipt_file_stem_preserves_short_and_percent_boundaries() {
    let short = "gap:rust:pricing:aabbccdd";
    assert_eq!(bounded_receipt_file_stem(short), receipt_file_stem(short));

    let prefix = "1".repeat(MAX_RECEIPT_FILENAME_STEM_LEN - 1 - RECEIPT_FILENAME_HASH_HEX_LEN);
    let percent_boundary = format!("{prefix}:{}", "tail".repeat(100));
    let bounded = bounded_receipt_file_stem(&percent_boundary);
    assert_eq!(bounded.as_bytes().get(prefix.len()), Some(&b'~'));
}

#[test]
fn bounded_receipt_file_stem_handles_multibyte_prefix_boundaries() {
    let value = format!(
        "{}é{}",
        "1".repeat(MAX_RECEIPT_FILENAME_STEM_LEN - RECEIPT_FILENAME_HASH_HEX_LEN - 2),
        "1".repeat(100)
    );
    let path = receipt_default_path(&value);
    assert!(path.to_string_lossy().len() <= MAX_RECEIPT_DEFAULT_PATH_LEN);
}

// ── written_at format ─────────────────────────────────────────────────────

#[test]
fn written_at_rfc3339_produces_valid_timestamp() -> Result<(), String> {
    let ts = written_at_rfc3339()?;
    // Should look like 2026-06-11T12:34:56Z
    assert!(
        ts.len() == 20 && ts.ends_with('Z') && ts.contains('T'),
        "timestamp should be RFC3339 UTC: {ts}"
    );
    Ok(())
}

// ── HEAD binding (#1941, #2329) ──────────────────────────────────────────

/// Create a temp git repo with one commit and return (root, head_sha).
fn temp_git_repo() -> Result<(std::path::PathBuf, String), String> {
    let stamp = crate::testing::unique_temp_suffix();
    let dir = std::env::temp_dir().join(format!("ripr-receipt-head-{stamp}"));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let run = |args: &[&str]| -> Result<(), String> {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(args)
            .output()
            .map_err(|err| format!("git {:?}: {err}", args))?;
        if !output.status.success() {
            return Err(format!(
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(())
    };
    run(&["init"])?;
    run(&["config", "user.email", "test@example.com"])?;
    run(&["config", "user.name", "Test"])?;
    std::fs::write(dir.join("README"), "init").map_err(|err| err.to_string())?;
    run(&["add", "."])?;
    run(&["commit", "-m", "init"])?;
    let head = resolve_git_head(&dir)
        .ok_or_else(|| "resolve_git_head returned None for a fresh repo".to_string())?;
    Ok((dir, head))
}

#[test]
fn resolve_git_head_forwards_its_deadline_to_git() -> Result<(), String> {
    // #4363: a zero deadline is refused before spawn, so the probe must
    // fail open even on a repo where HEAD resolves. Dropping the
    // deadline (passing `None`) would return the head and fail here.
    let (dir, head) = temp_git_repo()?;
    let bounded = resolve_git_head_within(&dir, std::time::Duration::from_mins(1));
    let refused = resolve_git_head_within(&dir, std::time::Duration::ZERO);
    let _ = std::fs::remove_dir_all(&dir);
    if bounded.as_deref() != Some(head.as_str()) {
        return Err(format!("control: expected {head}, got {bounded:?}"));
    }
    if refused.is_some() {
        return Err(format!("zero deadline must fail open, got {refused:?}"));
    }
    Ok(())
}

#[test]
fn resolve_git_head_fails_open_for_a_missing_root() -> Result<(), String> {
    // #4363: the shared git authority spawns with `current_dir(root)`,
    // so a missing root now fails the spawn rather than exiting non-zero.
    // Both must land in the same fail-open `None`.
    let missing = std::env::temp_dir().join(format!(
        "ripr-receipt-missing-root-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    if missing.exists() {
        return Err(format!(
            "fixture root unexpectedly exists: {}",
            missing.display()
        ));
    }
    match resolve_git_head(&missing) {
        None => Ok(()),
        Some(head) => Err(format!("missing root resolved a HEAD: {head}")),
    }
}

#[test]
fn head_binding_accepts_matching_head() -> Result<(), String> {
    // #2329: when --root and --current-head are both provided, and the
    // head matches git rev-parse HEAD, validation succeeds.
    let (root, head) = temp_git_repo()?;
    let opts = ReceiptWriteOptions {
        canonical_gap_id: "gap:test".to_string(),
        packet_id: None,
        verify_command: "cargo test".to_string(),
        verify_status: "passed".to_string(),
        current_head: Some(head),
        out: None,
        json: true,
        root: Some(root.clone()),
    };
    let result = validate_write_options(&opts);
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn head_binding_rejects_mismatched_head() -> Result<(), String> {
    // #2329: when --current-head does not match the actual git HEAD at
    // --root, validation fails with a head-mismatch message.
    let (root, _real_head) = temp_git_repo()?;
    let fake_head = "0".repeat(40);
    let opts = ReceiptWriteOptions {
        canonical_gap_id: "gap:test".to_string(),
        packet_id: None,
        verify_command: "cargo test".to_string(),
        verify_status: "passed".to_string(),
        current_head: Some(fake_head),
        out: None,
        json: true,
        root: Some(root.clone()),
    };
    let result = validate_write_options(&opts);
    let _ = std::fs::remove_dir_all(&root);
    let err = match result {
        Ok(()) => return Err("mismatched head must be rejected".to_string()),
        Err(e) => e,
    };
    assert!(
        err.contains("does not match"),
        "error must explain the mismatch: {err}"
    );
    Ok(())
}

/// #16511: only a failed cross-reference carries advice, and neither failure
/// prescribes rewriting the receipt under its own id or passing `--gap`.
#[test]
fn failure_advice_is_state_specific() {
    let report = |cross_ref, fingerprint: Option<&str>, rewrite_passes| ReceiptCheckReport {
        verify_status: "passed".to_string(),
        message: String::new(),
        cross_ref,
        receipt_path: "stale.json".to_string(),
        receipt_gap_id: "gap:old".to_string(),
        ledger_fingerprint: fingerprint.map(str::to_string),
        rewrite_passes,
    };
    assert_eq!(
        report(ReceiptCrossRefResult::ReceiptOk, None, false).failure_advice(),
        None
    );
    assert_eq!(
        report(ReceiptCrossRefResult::NotAvailable, None, false).failure_advice(),
        None
    );

    let orphan = report(ReceiptCrossRefResult::OrphanReceipt, None, false)
        .failure_advice()
        .unwrap_or_default();
    let rewrite = report(
        ReceiptCrossRefResult::ReceiptGapMismatch,
        Some("gap:new"),
        true,
    )
    .failure_advice()
    .unwrap_or_default();
    let no_rewrite = report(
        ReceiptCrossRefResult::ReceiptGapMismatch,
        Some("gap:elsewhere"),
        false,
    )
    .failure_advice()
    .unwrap_or_default();

    assert!(orphan.contains("`gap:old`") && orphan.contains("receipt_missing"));
    assert!(rewrite.contains("`ripr receipt write --gap gap:new "));
    assert!(!no_rewrite.contains("ripr receipt write"));
    assert!(!orphan.contains("ripr receipt write"));
    for advice in [&orphan, &rewrite, &no_rewrite] {
        assert!(
            advice.contains("delete the stale receipt `stale.json`"),
            "{advice}"
        );
        assert!(!advice.contains("regenerate the receipt"), "{advice}");
        assert!(!advice.contains("--gap gap:old"), "{advice}");
    }
}
