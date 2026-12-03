use super::*;
use crate::app::receipt::VALID_VERIFY_STATUSES;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}

// ── write option parsing ──────────────────────────────────────────────────

#[test]
fn receipt_write_parse_full_options() -> Result<(), String> {
    let result = parse_receipt_write_options(&args(&[
        "--gap",
        "gap:test:aabbccdd",
        "--packet",
        "packet-123",
        "--verify-command",
        "cargo test -p ripr",
        "--status",
        "passed",
        "--current-head",
        "0123456789abcdef0123456789abcdef01234567",
        "--out",
        "target/ripr/receipts/r.json",
        "--json",
    ]))?;
    assert_eq!(result.canonical_gap_id, "gap:test:aabbccdd");
    assert_eq!(result.packet_id, Some("packet-123".to_string()));
    assert_eq!(result.verify_command, "cargo test -p ripr");
    assert_eq!(result.verify_status, "passed");
    assert_eq!(
        result.current_head,
        Some("0123456789abcdef0123456789abcdef01234567".to_string())
    );
    assert_eq!(
        result.out,
        Some(PathBuf::from("target/ripr/receipts/r.json"))
    );
    assert!(result.json);
    Ok(())
}

#[test]
fn receipt_write_parse_minimal_options() -> Result<(), String> {
    let result = parse_receipt_write_options(&args(&[
        "--gap",
        "gap:test:aabbccdd",
        "--verify-command",
        "cargo test",
        "--status",
        "not_run",
    ]))?;
    assert_eq!(result.packet_id, None);
    assert_eq!(result.out, None);
    assert!(!result.json);
    Ok(())
}

#[test]
fn receipt_write_missing_gap_returns_error() -> Result<(), String> {
    match parse_receipt_write_options(&args(&[
        "--verify-command",
        "cargo test",
        "--status",
        "passed",
    ])) {
        Ok(_) => Err("should have failed with missing gap".to_string()),
        Err(err) => {
            if err.contains("canonical_gap_id") {
                Ok(())
            } else {
                Err(format!("expected canonical_gap_id in error, got: {err}"))
            }
        }
    }
}

#[test]
fn receipt_write_empty_gap_returns_error() -> Result<(), String> {
    match parse_receipt_write_options(&args(&[
        "--gap",
        "",
        "--verify-command",
        "cargo test",
        "--status",
        "passed",
    ])) {
        Ok(_) => Err("should have failed with empty gap".to_string()),
        Err(err) => {
            if err.contains("canonical_gap_id") {
                Ok(())
            } else {
                Err(format!("expected canonical_gap_id in error, got: {err}"))
            }
        }
    }
}

#[test]
fn receipt_write_missing_verify_command_returns_error() -> Result<(), String> {
    match parse_receipt_write_options(&args(&["--gap", "gap:test:aabbccdd", "--status", "passed"]))
    {
        Ok(_) => Err("should have failed with missing verify-command".to_string()),
        Err(err) => {
            if err.contains("--verify-command") {
                Ok(())
            } else {
                Err(format!("expected --verify-command in error, got: {err}"))
            }
        }
    }
}

#[test]
fn receipt_write_missing_status_returns_error() -> Result<(), String> {
    match parse_receipt_write_options(&args(&[
        "--gap",
        "gap:test:aabbccdd",
        "--verify-command",
        "cargo test",
    ])) {
        Ok(_) => Err("should have failed with missing status".to_string()),
        Err(err) => {
            if err.contains("--status") {
                Ok(())
            } else {
                Err(format!("expected --status in error, got: {err}"))
            }
        }
    }
}

#[test]
fn receipt_write_rejects_unknown_argument() -> Result<(), String> {
    match parse_receipt_write_options(&args(&[
        "--gap",
        "gap:test",
        "--verify-command",
        "cmd",
        "--status",
        "passed",
        "--unknown-flag",
    ])) {
        Ok(_) => Err("should have failed with unknown argument".to_string()),
        Err(err) => {
            if err.contains("unknown") {
                Ok(())
            } else {
                Err(format!("expected unknown in error, got: {err}"))
            }
        }
    }
}

#[test]
fn receipt_write_requires_values_for_value_flags() -> Result<(), String> {
    for flag in &[
        "--gap",
        "--packet",
        "--verify-command",
        "--status",
        "--current-head",
        "--out",
    ] {
        match parse_receipt_write_options(&args(&[flag])) {
            Ok(_) => {
                return Err(format!("flag {flag} should require value"));
            }
            Err(err) => {
                if !err.contains("missing value") {
                    return Err(format!(
                        "flag {flag} should say 'missing value', got: {err}"
                    ));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn receipt_write_rejects_invalid_current_head() -> Result<(), String> {
    for current_head in ["abc1234567890", "0123456789abcdef0123456789abcdef0123456g"] {
        match parse_receipt_write_options(&args(&[
            "--gap",
            "gap:test:aabbccdd",
            "--verify-command",
            "cargo test",
            "--status",
            "passed",
            "--current-head",
            current_head,
        ])) {
            Ok(_) => {
                return Err(format!(
                    "parser should reject invalid current head {current_head:?}"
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

// ── check option parsing ──────────────────────────────────────────────────

#[test]
fn receipt_check_parse_path_option() -> Result<(), String> {
    let result = parse_receipt_check_options(&args(&["--path", "target/ripr/receipts/r.json"]))?;
    assert_eq!(
        result.path,
        Some(PathBuf::from("target/ripr/receipts/r.json"))
    );
    assert_eq!(result.gap, None);
    Ok(())
}

#[test]
fn receipt_check_parse_gap_option() -> Result<(), String> {
    let result = parse_receipt_check_options(&args(&["--gap", "gap:test:aabbccdd"]))?;
    assert_eq!(result.gap, Some("gap:test:aabbccdd".to_string()));
    assert_eq!(result.path, None);
    Ok(())
}

#[test]
fn receipt_check_parse_positional_path() -> Result<(), String> {
    let result = parse_receipt_check_options(&args(&["target/ripr/receipts/r.json"]))?;
    assert_eq!(
        result.path,
        Some(PathBuf::from("target/ripr/receipts/r.json"))
    );
    Ok(())
}

#[test]
fn receipt_check_parse_empty_gives_both_none() -> Result<(), String> {
    let result = parse_receipt_check_options(&args(&[]))?;
    assert_eq!(result.gap, None);
    assert_eq!(result.path, None);
    assert_eq!(result.ledger, None);
    Ok(())
}

#[test]
fn receipt_check_parse_ledger_option() -> Result<(), String> {
    let result = parse_receipt_check_options(&args(&[
        "--path",
        "target/ripr/receipts/r.json",
        "--ledger",
        "target/ripr/reports/gap-decision-ledger.json",
    ]))?;
    assert_eq!(
        result.ledger,
        Some(PathBuf::from(
            "target/ripr/reports/gap-decision-ledger.json"
        ))
    );
    Ok(())
}

#[test]
fn receipt_check_rejects_empty_ledger() -> Result<(), String> {
    match parse_receipt_check_options(&args(&["--ledger", ""])) {
        Ok(_) => Err("should have failed with empty ledger".to_string()),
        Err(err) => {
            if err.contains("non-empty") {
                Ok(())
            } else {
                Err(format!("expected non-empty in error, got: {err}"))
            }
        }
    }
}

#[test]
fn receipt_check_rejects_empty_path() -> Result<(), String> {
    match parse_receipt_check_options(&args(&["--path", ""])) {
        Ok(_) => Err("should have failed with empty path".to_string()),
        Err(err) => {
            if err.contains("non-empty") {
                Ok(())
            } else {
                Err(format!("expected non-empty in error, got: {err}"))
            }
        }
    }
}

#[test]
fn receipt_check_rejects_unknown_argument() -> Result<(), String> {
    match parse_receipt_check_options(&args(&["--unknown"])) {
        Ok(_) => Err("should have failed with unknown argument".to_string()),
        Err(err) => {
            if err.contains("unknown") {
                Ok(())
            } else {
                Err(format!("expected unknown in error, got: {err}"))
            }
        }
    }
}

#[test]
fn receipt_check_parse_json_flag_defaults_false() -> Result<(), String> {
    let without = parse_receipt_check_options(&args(&[]))?;
    assert!(!without.json);
    let with =
        parse_receipt_check_options(&args(&["--path", "target/ripr/receipts/r.json", "--json"]))?;
    assert!(with.json);
    assert_eq!(
        with.path,
        Some(PathBuf::from("target/ripr/receipts/r.json"))
    );
    Ok(())
}

// ── check --json rendering ────────────────────────────────────────────────

#[test]
fn receipt_check_json_ok_shape() -> Result<(), String> {
    let msg =
        "receipt at target/ripr/receipts/r.json is structurally valid; cross_reference: receipt_ok";
    let rendered = render_receipt_check_json(msg, &ReceiptCrossRefResult::ReceiptOk)?;
    let value: serde_json::Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("receipt check JSON must parse: {err}"))?;
    assert_eq!(value["schema_version"], "0.1");
    assert_eq!(value["ok"], true);
    assert_eq!(value["cross_reference"]["kind"], "receipt_ok");
    assert_eq!(value["cross_reference"]["detail"], msg);
    Ok(())
}

#[test]
fn receipt_check_json_not_available_is_not_an_error() -> Result<(), String> {
    let rendered = render_receipt_check_json(
        "receipt at r.json is structurally valid; cross_reference: not_available",
        &ReceiptCrossRefResult::NotAvailable,
    )?;
    let value: serde_json::Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("receipt check JSON must parse: {err}"))?;
    // No cross-reference was performed, so there is no error verdict and
    // the document reports ok=true — while still naming the
    // not_available kind. Consumers requiring a performed check must
    // assert on kind, not ok alone.
    assert_eq!(value["ok"], true);
    assert_eq!(value["cross_reference"]["kind"], "not_available");
    Ok(())
}

#[test]
fn receipt_check_json_error_shapes() -> Result<(), String> {
    for (cross_ref, kind) in [
        (ReceiptCrossRefResult::OrphanReceipt, "orphan_receipt"),
        (
            ReceiptCrossRefResult::ReceiptGapMismatch,
            "receipt_gap_mismatch",
        ),
    ] {
        let rendered = render_receipt_check_json(
            &format!("receipt at r.json is structurally valid; cross_reference: {kind}"),
            &cross_ref,
        )?;
        let value: serde_json::Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("receipt check JSON must parse: {err}"))?;
        assert_eq!(value["ok"], false, "{kind} must render ok=false");
        assert_eq!(value["cross_reference"]["kind"], kind);
        assert!(
            value["cross_reference"]["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains(kind)),
            "{kind} detail must name the typed state"
        );
    }
    Ok(())
}

// ── dispatch ──────────────────────────────────────────────────────────────

#[test]
fn run_receipt_unknown_subcommand_returns_error() {
    assert_eq!(
        run_receipt(&args(&["unknown"])),
        Err("unknown receipt subcommand \"unknown\". Accepted: write, check.".to_string())
    );
}

#[test]
fn unknown_receipt_subcommand_suggests_write_for_writte() {
    assert_eq!(
        run_receipt(&args(&["writte"])),
        Err(
            "unknown receipt subcommand \"writte\". Did you mean `write`? Accepted: write, check."
                .to_string()
        )
    );
}

#[test]
fn run_receipt_no_args_prints_help() {
    assert_eq!(run_receipt(&args(&[])), Ok(()));
}

// ── help text content ─────────────────────────────────────────────────────

#[test]
fn receipt_help_text_mentions_key_content() {
    assert!(RECEIPT_HELP.contains("ripr receipt write"));
    assert!(RECEIPT_HELP.contains("ripr receipt check"));
    assert!(RECEIPT_HELP.contains("canonical repair receipts"));
    assert!(RECEIPT_HELP.contains("ripr agent receipt"));
    assert!(RECEIPT_WRITE_HELP.contains("--gap"));
    assert!(RECEIPT_WRITE_HELP.contains("--verify-command"));
    assert!(RECEIPT_WRITE_HELP.contains("--status"));
    assert!(RECEIPT_WRITE_HELP.contains("passed"));
    assert!(RECEIPT_WRITE_HELP.contains("failed"));
    assert!(RECEIPT_WRITE_HELP.contains("not_run"));
    assert!(RECEIPT_WRITE_HELP.contains("unknown"));
    assert!(RECEIPT_WRITE_HELP.contains("canonical_gap_id"));
    assert!(RECEIPT_CHECK_HELP.contains("--path"));
    assert!(RECEIPT_CHECK_HELP.contains("--gap"));
    assert!(RECEIPT_CHECK_HELP.contains("--ledger"));
    assert!(RECEIPT_CHECK_HELP.contains("--json"));
    // Confirm orphan outcome is documented
    assert!(RECEIPT_CHECK_HELP.contains("orphan_receipt"));
    // Confirm the fail-closed sentinel is documented
    assert!(RECEIPT_CHECK_HELP.contains("not_available"));
}

#[test]
fn valid_verify_statuses_are_the_four_canonical_values() {
    // Confirm the four canonical values from RIPR-SPEC-0079 are present.
    assert!(VALID_VERIFY_STATUSES.contains(&"passed"));
    assert!(VALID_VERIFY_STATUSES.contains(&"failed"));
    assert!(VALID_VERIFY_STATUSES.contains(&"not_run"));
    assert!(VALID_VERIFY_STATUSES.contains(&"unknown"));
    assert_eq!(VALID_VERIFY_STATUSES.len(), 4);
}

#[test]
fn cross_ref_failure_advice_discriminates_orphan_from_mismatch() {
    let orphan = cross_ref_failure_advice(&ReceiptCrossRefResult::OrphanReceipt);
    let mismatch = cross_ref_failure_advice(&ReceiptCrossRefResult::ReceiptGapMismatch);
    assert!(orphan.contains("add that gap to the ledger"));
    assert!(!mismatch.contains("add that gap to the ledger"));
    assert!(mismatch.contains("write a new receipt"));
    assert!(!orphan.contains("write a new receipt"));
    for advice in [orphan, mismatch] {
        assert!(advice.contains("delete the stale receipt"));
        assert!(!advice.contains("regenerate the receipt"));
        assert!(!advice.contains("pass the matching"));
    }
}
