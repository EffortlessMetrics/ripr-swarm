#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

const VALID_LEDGER: &str = r##"
schema_version = 1
policy = "quality-gate-exceptions"
owner = "EffortlessMetrics"
status = "active"
updated = "2026-05-28"
due_review = "fail"

[requirements]
required_active = ["ripr-total-burndown"]

[[exception]]
id = "ripr-total-burndown"
kind = "temporary_burndown"
scope = "ripr_plus_total"
owner = "proof-lane"
issue = "#8197"
reason = "Existing repo-wide gaps predate the transition gate."
final_target = "repo-wide unresolved total = 0"
evidence = "target/receipts/quality/ripr-plus.json"
removal_criteria = "final mode requires unresolved total = 0"
created = "2026-05-28"
review_after = "2026-06-28"
expires = "2026-09-30"
"##;

fn parse_valid() -> Result<ExceptionLedger, String> {
    let raw: RawExceptionLedger =
        toml::from_str(VALID_LEDGER).map_err(|err| format!("parse: {err}"))?;
    validate_ledger(raw, "policy/quality-gate-exceptions.toml")
}

#[test]
fn valid_ledger_parses_with_consumer_schema() -> Result<(), String> {
    let ledger = parse_valid()?;
    assert_eq!(ledger.due_review, DueReview::Fail);
    assert_eq!(ledger.ledger_status, "active");
    assert_eq!(ledger.required_active, vec!["ripr-total-burndown"]);
    assert_eq!(ledger.exceptions.len(), 1);
    assert_eq!(ledger.exceptions[0].id, "ripr-total-burndown");
    Ok(())
}

#[test]
fn active_exception_before_review_date_produces_no_violations() -> Result<(), String> {
    let ledger = parse_valid()?;
    let report = evaluate_exception_ledger(&ledger, "2026-06-01", "ledger.toml");
    assert!(report.violations.is_empty(), "{:?}", report.violations);
    assert_eq!(report.active.len(), 1);
    assert_eq!(report.blocking_count(), 0);
    Ok(())
}

#[test]
fn expired_exception_is_blocking_and_leaves_active_set() -> Result<(), String> {
    let ledger = parse_valid()?;
    let report = evaluate_exception_ledger(&ledger, "2026-10-01", "ledger.toml");
    // Expired → quality_exception_expired AND the required entry is no
    // longer active → quality_exception_required_missing. Both visible.
    assert_eq!(report.active.len(), 0);
    assert_eq!(report.blocking_count(), 2);
    assert!(
        report
            .violations
            .iter()
            .any(|violation| violation.kind == VIOLATION_EXPIRED)
    );
    assert!(
        report
            .violations
            .iter()
            .any(|violation| violation.kind == VIOLATION_REQUIRED_MISSING)
    );
    Ok(())
}

#[test]
fn review_due_blocks_under_fail_and_warns_under_warn() -> Result<(), String> {
    let mut ledger = parse_valid()?;
    let report = evaluate_exception_ledger(&ledger, "2026-06-28", "ledger.toml");
    assert_eq!(report.blocking_count(), 1);
    assert_eq!(report.violations[0].kind, VIOLATION_REVIEW_DUE);
    // Still active: review-due does not deactivate the exception.
    assert_eq!(report.active.len(), 1);

    ledger.due_review = DueReview::Warn;
    let report = evaluate_exception_ledger(&ledger, "2026-06-28", "ledger.toml");
    assert_eq!(report.blocking_count(), 0);
    assert_eq!(report.warning_details().len(), 1);
    assert!(report.warning_details()[0].contains(VIOLATION_REVIEW_DUE));
    Ok(())
}

#[test]
fn final_status_ledger_blocks_on_any_active_exception() -> Result<(), String> {
    let mut ledger = parse_valid()?;
    ledger.ledger_status = "final".to_string();
    let report = evaluate_exception_ledger(&ledger, "2026-06-01", "ledger.toml");
    assert_eq!(report.blocking_count(), 1);
    assert_eq!(report.violations[0].kind, VIOLATION_FINAL_ACTIVE);
    Ok(())
}

#[test]
fn required_active_missing_entry_is_blocking() -> Result<(), String> {
    let mut ledger = parse_valid()?;
    ledger
        .required_active
        .push("project-coverage-burndown".to_string());
    let report = evaluate_exception_ledger(&ledger, "2026-06-01", "ledger.toml");
    assert_eq!(report.blocking_count(), 1);
    assert_eq!(report.violations[0].kind, VIOLATION_REQUIRED_MISSING);
    assert_eq!(
        report.violations[0].exception_id,
        "project-coverage-burndown"
    );
    Ok(())
}

#[test]
fn validation_rejects_blank_fields_bad_dates_duplicates_and_unknown_keys() {
    let missing_field = r#"
schema_version = 1
policy = "quality-gate-exceptions"

[[exception]]
id = "x"
kind = "temporary_burndown"
scope = "s"
owner = "o"
reason = ""
final_target = "t"
evidence = "e"
removal_criteria = "r"
created = "2026-05-28"
review_after = "2026-06-28"
expires = "2026-09-30"
"#;
    let raw: Result<RawExceptionLedger, _> = toml::from_str(missing_field);
    let err = raw
        .map_err(|e| e.to_string())
        .and_then(|raw| validate_ledger(raw, "x.toml"))
        .err();
    assert!(
        err.as_deref()
            .is_some_and(|e| e.contains("blank required `reason`")),
        "err: {err:?}"
    );

    let bad_date = missing_field
        .replace("reason = \"\"", "reason = \"r\"")
        .replace("expires = \"2026-09-30\"", "expires = \"soon\"");
    let err = toml::from_str::<RawExceptionLedger>(&bad_date)
        .map_err(|e| e.to_string())
        .and_then(|raw| validate_ledger(raw, "x.toml"))
        .err();
    assert!(
        err.as_deref()
            .is_some_and(|e| e.contains("`expires` `soon` is not in YYYY-MM-DD format")),
        "err: {err:?}"
    );

    // Unknown keys fail at the TOML layer (deny_unknown_fields) so a
    // typo'd field name can never be silently ignored.
    let unknown_key =
        "schema_version = 1\npolicy = \"quality-gate-exceptions\"\nunexpected = true\n";
    let err = toml::from_str::<RawExceptionLedger>(unknown_key)
        .map(|_| ())
        .err()
        .map(|e| e.to_string());
    assert!(
        err.as_deref().is_some_and(|e| e.contains("unexpected")),
        "unknown ledger keys must fail parsing loudly: {err:?}"
    );

    // #21197: only `active` and `final` are ledger statuses. A capitalized
    // or misspelled `final` must not load as a ledger without final
    // enforcement.
    for status in ["Final", "finall", "FINAL", "final ", " final", ""] {
        let unsupported_status = format!(
            "schema_version = 1\npolicy = \"quality-gate-exceptions\"\nstatus = \"{status}\"\n"
        );
        let err = toml::from_str::<RawExceptionLedger>(&unsupported_status)
            .map_err(|e| e.to_string())
            .and_then(|raw| validate_ledger(raw, "x.toml"))
            .err();
        assert!(
            err.as_deref().is_some_and(|e| e.contains(&format!(
                "status = `{status}` is not supported (expected `active` or `final`)"
            ))),
            "status {status:?} err: {err:?}"
        );
    }
    for status in ["active", "final"] {
        let supported_status = format!(
            "schema_version = 1\npolicy = \"quality-gate-exceptions\"\nstatus = \"{status}\"\n"
        );
        let ledger = toml::from_str::<RawExceptionLedger>(&supported_status)
            .map_err(|e| e.to_string())
            .and_then(|raw| validate_ledger(raw, "x.toml"));
        assert_eq!(
            ledger.as_ref().map(|ledger| ledger.ledger_status.as_str()),
            Ok(status),
            "status {status:?}"
        );
    }

    // An absent `status` is the documented default, `active`.
    let absent_status = "schema_version = 1\npolicy = \"quality-gate-exceptions\"\n";
    let ledger = toml::from_str::<RawExceptionLedger>(absent_status)
        .map_err(|e| e.to_string())
        .and_then(|raw| validate_ledger(raw, "x.toml"));
    assert_eq!(
        ledger.as_ref().map(|ledger| ledger.ledger_status.as_str()),
        Ok("active")
    );

    let unsupported_due =
        "schema_version = 1\npolicy = \"quality-gate-exceptions\"\ndue_review = \"ignore\"\n";
    let err = toml::from_str::<RawExceptionLedger>(unsupported_due)
        .map_err(|e| e.to_string())
        .and_then(|raw| validate_ledger(raw, "x.toml"))
        .err();
    assert!(
        err.as_deref()
            .is_some_and(|e| e.contains("due_review = `ignore` is not supported")),
        "err: {err:?}"
    );
}
