#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{
    MetadataState, ReviewMetadata, RiprZeroStatusInput, RiprZeroStatusReport,
    build_ripr_zero_status_report, classify_review, render_ripr_zero_status_json,
    render_ripr_zero_status_markdown, unix_ms_to_iso_day,
};
use crate::output::first_pr::{REPAIR_AFTER_PHASE_LABEL, REPAIR_AFTER_PHASE_STEP};
use serde_json::{Value, json};

/// 2026-10-05 12:00:00 UTC — noon so same-day ISO deadlines compare on the
/// UTC calendar date, not on a midnight edge.
const RUN_AT_2026_10_05_NOON: &str = "unix_ms:1791201600000";
/// 2026-10-06 12:00:00 UTC — used to pin offset RFC3339 midnight crossings.
const RUN_AT_2026_10_06_NOON: &str = "unix_ms:1791288000000";
const PAST_UNIX_MS_2026_01_01: &str = "unix_ms:1767225600000";
const FUTURE_UNIX_MS_2026_12_31: &str = "unix_ms:1798675200000";

fn complete_review(review_after: &str) -> ReviewMetadata {
    ReviewMetadata {
        invalid: false,
        owner: Some("team".into()),
        reason: Some("baseline".into()),
        created_at: Some("unix_ms:0".into()),
        review_after: Some(review_after.into()),
    }
}

#[test]
fn classify_review_marks_past_due_iso_calendar_deadline_stale() {
    assert_eq!(
        classify_review(Some(complete_review("2026-01-01")), RUN_AT_2026_10_05_NOON),
        MetadataState::Stale,
        "plain YYYY-MM-DD past the run date must be stale, not silently current"
    );
    assert_eq!(
        classify_review(
            Some(complete_review("2026-01-01T00:00:00Z")),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Stale,
        "RFC3339 calendar deadlines must compare against the UTC run date"
    );
    assert_eq!(
        classify_review(Some(complete_review("2026-01-01")), "2026-10-05T12:00:00Z"),
        MetadataState::Stale,
        "ISO review_after vs RFC3339 generated_at must still evaluate"
    );
    assert_eq!(
        classify_review(
            Some(complete_review("2026-01-01t00:00:00Z")),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Stale,
        "RFC3339 lowercase t is a valid date-time separator"
    );
    assert_eq!(
        classify_review(
            Some(complete_review("2026-01-01T00:00:00z")),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Stale,
        "RFC3339 lowercase z is a valid UTC offset"
    );
    assert_eq!(
        classify_review(
            Some(complete_review("1990-12-31T23:59:60Z")),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Stale,
        "RFC 3339 leap second 23:59:60 stays on that UTC day"
    );
    assert_eq!(
        classify_review(
            Some(complete_review("1990-12-31T15:59:60-08:00")),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Stale,
        "RFC 3339 leap second with offset is the same UTC instant"
    );
}

#[test]
fn classify_review_marks_past_due_unix_ms_deadline_stale() {
    assert_eq!(
        classify_review(
            Some(complete_review(PAST_UNIX_MS_2026_01_01)),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Stale
    );
}

#[test]
fn classify_review_marks_incomparable_review_after_unknown_not_current() {
    assert_eq!(
        classify_review(
            Some(complete_review("not-a-deadline")),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Unknown,
        "unparseable review_after must not fail open to current"
    );
    assert_eq!(
        classify_review(
            Some(complete_review("unix_ms:not-millis")),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Unknown
    );
    assert_eq!(
        classify_review(Some(complete_review("2026-13-40")), RUN_AT_2026_10_05_NOON),
        MetadataState::Unknown,
        "impossible calendar dates are incomparable, not current"
    );
    assert_eq!(
        classify_review(Some(complete_review("2026-02-31")), RUN_AT_2026_10_05_NOON),
        MetadataState::Unknown,
        "February 31 is not a Gregorian date and must not classify stale"
    );
    assert_eq!(
        classify_review(Some(complete_review("2026-02-29")), RUN_AT_2026_10_05_NOON),
        MetadataState::Unknown,
        "29 February on a non-leap year is incomparable"
    );
    assert_eq!(
        classify_review(
            Some(complete_review("2026-12-01Tnot-a-time")),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Unknown,
        "a T suffix that is not RFC3339 must not classify current"
    );
    assert_eq!(
        classify_review(
            Some(complete_review("2026-10-05T12:00:60Z")),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Unknown,
        "second 60 is only a leap second at 23:59 UTC"
    );
    assert_eq!(
        classify_review(
            Some(complete_review("2026-10-05T23:59:60-02:00")),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Unknown,
        "local 23:59:60 is not a leap second unless UTC is 23:59"
    );
    assert_eq!(
        classify_review(Some(complete_review("2026-01-01")), "not-a-timestamp"),
        MetadataState::Unknown,
        "a valid deadline against an unparseable generated_at is unknown"
    );
}

#[test]
fn classify_review_normalizes_rfc3339_offsets_to_utc_day() {
    assert_eq!(
        classify_review(
            Some(complete_review("2026-10-05T23:30:00-02:00")),
            RUN_AT_2026_10_06_NOON
        ),
        MetadataState::Current,
        "written 2026-10-05 with -02:00 is 2026-10-06 UTC, same as the run day"
    );
    assert_eq!(
        classify_review(
            Some(complete_review("2026-10-06T00:30:00+02:00")),
            RUN_AT_2026_10_06_NOON
        ),
        MetadataState::Stale,
        "written 2026-10-06 with +02:00 is 2026-10-05 UTC, the prior run day"
    );
    assert_eq!(
        classify_review(Some(complete_review("2024-02-29")), RUN_AT_2026_10_05_NOON),
        MetadataState::Stale,
        "a real leap-day calendar deadline still compares"
    );
}

#[test]
fn classify_review_keeps_current_and_future_deadlines_current() {
    assert_eq!(
        classify_review(Some(complete_review("2026-10-05")), RUN_AT_2026_10_05_NOON),
        MetadataState::Current,
        "same-day ISO deadline is not in the past"
    );
    assert_eq!(
        classify_review(
            Some(complete_review("2026-10-05T23:59:60Z")),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Current,
        "same-day UTC leap second stays on the UTC run date"
    );
    assert_eq!(
        classify_review(Some(complete_review("2026-12-31")), RUN_AT_2026_10_05_NOON),
        MetadataState::Current
    );
    assert_eq!(
        classify_review(
            Some(complete_review(FUTURE_UNIX_MS_2026_12_31)),
            RUN_AT_2026_10_05_NOON
        ),
        MetadataState::Current
    );
}

#[test]
fn classify_review_requires_the_complete_record_before_deadline_evaluation() {
    // Operator-facing contract (docs/RIPR_ZERO_REPORTING_WORKFLOW.md,
    // "Age And Refresh Baselines"): review ownership and deadlines are
    // operator-set ledger content, and a hand-set deadline is evaluated
    // only when the whole review record is present. An incomplete record
    // stays missing_metadata instead of guessing stale or current.
    let complete = complete_review("2026-01-01");
    for field in ["owner", "reason", "created_at", "review_after"] {
        let mut record = complete.clone();
        match field {
            "owner" => record.owner = None,
            "reason" => record.reason = None,
            "created_at" => record.created_at = None,
            _ => record.review_after = None,
        }
        assert_eq!(
            classify_review(Some(record), RUN_AT_2026_10_05_NOON),
            MetadataState::Missing,
            "review metadata missing `{field}` stays missing_metadata, never stale or current"
        );
    }
    assert_eq!(
        classify_review(None, RUN_AT_2026_10_05_NOON),
        MetadataState::Missing,
        "a baseline entry without any review object is missing_metadata"
    );
}

#[test]
fn unix_ms_to_iso_day_uses_utc_civil_date() {
    assert_eq!(unix_ms_to_iso_day(0).as_deref(), Some("1970-01-01"));
    assert_eq!(
        unix_ms_to_iso_day(1_767_225_600_000).as_deref(),
        Some("2026-01-01")
    );
    assert_eq!(
        unix_ms_to_iso_day(1_791_201_600_000).as_deref(),
        Some("2026-10-05")
    );
    assert_eq!(
        unix_ms_to_iso_day(i128::from(i64::MAX).saturating_mul(86_400_000)).as_deref(),
        None,
        "day counts near i64 limits must fail closed, not overflow civil-date math"
    );
}

#[test]
fn ripr_zero_status_evaluates_iso_review_after_and_fails_closed_on_incomparable()
-> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "created_at": "unix_ms:0",
          "entries": [
            {"identity": {"seam_id": "iso-stale"}, "path": "src/iso.rs", "review": {"owner": "team", "reason": "baseline", "created_at": "unix_ms:0", "review_after": "2026-01-01"}},
            {"identity": {"seam_id": "unix-stale"}, "path": "src/unix.rs", "review": {"owner": "team", "reason": "baseline", "created_at": "unix_ms:0", "review_after": "unix_ms:1767225600000"}},
            {"identity": {"seam_id": "iso-current"}, "path": "src/current.rs", "review": {"owner": "team", "reason": "baseline", "created_at": "unix_ms:0", "review_after": "2026-12-31"}},
            {"identity": {"seam_id": "incomparable"}, "path": "src/bad.rs", "review": {"owner": "team", "reason": "baseline", "created_at": "unix_ms:0", "review_after": "not-a-deadline"}}
          ]
        }"#;
    let delta = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "baseline_debt_delta",
          "baseline": {"path": ".ripr/gate-baseline.json", "entries": 4},
          "delta": {
            "still_present": 0,
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [],
          "warnings": []
        }"#;

    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: RUN_AT_2026_10_05_NOON.to_string(),
        baseline_path: Some(".ripr/gate-baseline.json".to_string()),
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: Some(Ok(baseline.to_string())),
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    let value: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert_eq!(value["baseline"]["metadata"]["stale"], 2, "{rendered}");
    assert_eq!(value["baseline"]["metadata"]["current"], 1, "{rendered}");
    assert_eq!(value["baseline"]["metadata"]["unknown"], 1, "{rendered}");
    assert_eq!(
        value["baseline"]["metadata"]["missing_metadata"], 0,
        "{rendered}"
    );
    let warnings = value["warnings"]
        .as_array()
        .ok_or("warnings array missing")?;
    let warning_text: Vec<&str> = warnings.iter().filter_map(Value::as_str).collect();
    assert!(
        warning_text
            .iter()
            .any(|warning| warning.contains("past-due review metadata")),
        "{warning_text:?}"
    );
    assert!(
        warning_text.iter().any(|warning| {
            warning.contains("not-a-deadline")
                && warning.contains("YYYY-MM-DD")
                && warning.contains("not a comparable deadline")
        }),
        "{warning_text:?}"
    );
    Ok(())
}

#[test]
fn ripr_zero_status_names_human_review_after_and_expected_format() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "created_at": "unix_ms:0",
          "entries": [
            {"identity": {"seam_id": "human-date"}, "path": "src/human.rs", "review": {"owner": "t", "reason": "baseline", "created_at": "unix_ms:0", "review_after": "June 30, 2027"}}
          ]
        }"#;
    let delta = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "baseline_debt_delta",
          "baseline": {"path": ".ripr/gate-baseline.json", "entries": 1},
          "delta": {"still_present": 0, "resolved": 0, "new_policy_eligible": 0, "acknowledged": 0, "suppressed": 0, "stale_baseline_entry": 0, "invalid_baseline_entry": 0, "missing_current_input": 0},
          "items": [],
          "warnings": []
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: RUN_AT_2026_10_05_NOON.to_string(),
        baseline_path: Some(".ripr/gate-baseline.json".to_string()),
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: Some(Ok(baseline.to_string())),
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let markdown = render_ripr_zero_status_markdown(&report);
    assert!(
        markdown.contains("Past-due review entries | 0"),
        "{markdown}"
    );
    assert!(
        markdown.contains("Baseline entries not confirmed | 0"),
        "{markdown}"
    );
    let rendered = render_ripr_zero_status_json(&report)?;
    let warnings = rendered.contains("June 30, 2027")
        && rendered.contains("YYYY-MM-DD")
        && rendered.contains("human-date");
    assert!(warnings, "{rendered}");
    Ok(())
}

/// Two entries of one gap id at different places each cover a gap of their own
/// (#20365), so a past-due review of the second one still shows. A full repeat
/// counts once.
#[test]
fn ripr_zero_status_counts_each_place_of_a_shared_gap_id() -> Result<(), String> {
    let entry = |path: &str, line: usize, review_after: &str| {
        serde_json::json!({
            "identity": {"canonical_gap_id": "gap:shared"},
            "path": path,
            "line": line,
            "review": {"owner": "t", "reason": "baseline", "created_at": "2019-01-01", "review_after": review_after}
        })
    };
    let current = entry("src/a.rs", 1, "2030-01-01");
    let past_due = entry("src/b.rs", 9, "2020-01-01");
    let baseline = serde_json::json!({
        "schema_version": "0.1",
        "kind": "gate_baseline",
        "created_at": "unix_ms:0",
        "entries": [current.clone(), past_due, current]
    });
    let delta = serde_json::json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "baseline_debt_delta",
        "baseline": {"path": ".ripr/gate-baseline.json", "entries": 2},
        "delta": {"still_present": 0, "resolved": 0, "new_policy_eligible": 0, "acknowledged": 0, "suppressed": 0, "stale_baseline_entry": 2, "invalid_baseline_entry": 0, "missing_current_input": 0},
        "items": [],
        "warnings": []
    });
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: RUN_AT_2026_10_05_NOON.to_string(),
        baseline_path: Some(".ripr/gate-baseline.json".to_string()),
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: Some(Ok(baseline.to_string())),
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    assert_eq!(report.baseline.entries, 2);
    assert_eq!(report.baseline.metadata.stale, 1);
    let markdown = render_ripr_zero_status_markdown(&report);
    assert!(
        markdown.contains("Past-due review entries | 1"),
        "{markdown}"
    );
    assert!(
        markdown.contains("Baseline entries not confirmed | 2"),
        "{markdown}"
    );
    Ok(())
}

#[test]
fn ripr_zero_status_keeps_aggregate_unknown_review_without_review_after() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "created_at": "unix_ms:0",
          "entries": [
            {"identity": {"seam_id": "a"}, "path": "src/a.rs", "review": "later"},
            {"identity": {"seam_id": "b"}, "path": "src/b.rs", "review": "later"}
          ]
        }"#;
    let delta = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "baseline_debt_delta",
          "baseline": {"path": ".ripr/gate-baseline.json", "entries": 2},
          "delta": {"still_present": 0, "resolved": 0, "new_policy_eligible": 0, "acknowledged": 0, "suppressed": 0, "stale_baseline_entry": 0, "invalid_baseline_entry": 0, "missing_current_input": 0},
          "items": [],
          "warnings": []
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: RUN_AT_2026_10_05_NOON.to_string(),
        baseline_path: Some(".ripr/gate-baseline.json".to_string()),
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: Some(Ok(baseline.to_string())),
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(
        rendered.contains("2 baseline entries have unparseable or incomparable review metadata"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn ripr_zero_status_dedupes_duplicate_identities_for_metadata_counts() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "created_at": "unix_ms:0",
          "entries": [
            {"identity": {"canonical_gap_id": "gap:same"}, "path": "src/a.rs", "line": 1},
            {"identity": {"canonical_gap_id": "gap:same"}, "path": "src/a.rs", "line": 1}
          ]
        }"#;
    let delta = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "baseline_debt_delta",
          "baseline": {"path": ".ripr/gate-baseline.json", "entries": 2},
          "delta": {"still_present": 0, "resolved": 0, "new_policy_eligible": 0, "acknowledged": 0, "suppressed": 0, "stale_baseline_entry": 0, "invalid_baseline_entry": 0, "missing_current_input": 0},
          "items": [],
          "warnings": []
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: RUN_AT_2026_10_05_NOON.to_string(),
        baseline_path: Some(".ripr/gate-baseline.json".to_string()),
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: Some(Ok(baseline.to_string())),
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    let value: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert_eq!(value["baseline"]["entries"], 1, "{rendered}");
    assert_eq!(
        value["baseline"]["metadata"]["missing_metadata"], 1,
        "{rendered}"
    );
    Ok(())
}

#[test]
fn ripr_zero_status_withholds_achieved_on_analyzer_version_identity_discontinuity()
-> Result<(), String> {
    // Issue #7421: a delta whose only "movement" is one analyzer-version
    // identity-discontinuity item must not read "RIPR 0: achieved". The
    // old delta shape (the same entry silently counted `resolved`) is the
    // control that still achieves, so this pair pins the exact boundary.
    let achieved_delta = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "baseline_debt_delta",
          "baseline": {"path": ".ripr/gate-baseline.json", "entries": 1},
          "delta": {
            "still_present": 0,
            "resolved": 1,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {"bucket": "resolved", "identity": {"canonical_gap_id": "gap:19fe16a568d1c87e"}, "path": "src/lib.rs", "line": 10, "static_class": "activation_unknown", "repair": {}}
          ],
          "warnings": []
        }"#;
    let discontinuity_delta = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "baseline_debt_delta",
          "baseline": {"path": ".ripr/gate-baseline.json", "entries": 1},
          "delta": {
            "still_present": 0,
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 1,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {"bucket": "stale_baseline_entry", "identity": {"canonical_gap_id": "gap:19fe16a568d1c87e"}, "path": "src/lib.rs", "line": 10, "static_class": "activation_unknown", "reason": "Reviewed baseline identity is absent from current gate-decision evidence, but the producing analyzer build changed (baseline `none recorded` -> current `0.11.0+9c88b`); the identity may have been invalidated by the upgrade rather than the debt resolved. Re-create the baseline with the current build (`ripr baseline create --from <current gate-decision> --force`) or verify the gap is genuinely fixed before treating it as resolved.", "analyzer_version_discontinuity": {"baseline_analyzer_version": null, "current_analyzer_version": "0.11.0+9c88b"}, "repair": {"action": "inspect_or_refresh_baseline_entry"}}
          ],
          "warnings": [
            "baseline entry gap:19fe16a568d1c87e is absent from current evidence but the producing analyzer build changed (baseline `none recorded` -> current `0.11.0+9c88b`); treated as stale identity discontinuity, not resolved debt"
          ]
        }"#;

    let control = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: Some(".ripr/gate-baseline.json".to_string()),
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(achieved_delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&control)?;
    assert!(rendered.contains("\"state\": \"achieved\""), "{rendered}");

    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: Some(".ripr/gate-baseline.json".to_string()),
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(discontinuity_delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"not_yet\""), "{rendered}");
    assert!(!rendered.contains("\"state\": \"achieved\""), "{rendered}");
    assert!(
        rendered.contains("stale identity discontinuity, not resolved debt"),
        "{rendered}"
    );
    let markdown = render_ripr_zero_status_markdown(&report);
    assert!(markdown.contains("RIPR 0: not_yet"), "{markdown}");
    assert!(!markdown.contains("RIPR 0: achieved"), "{markdown}");
    Ok(())
}

#[test]
fn ripr_zero_status_reports_not_yet_with_metadata_and_repair_route() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "created_at": "unix_ms:0",
          "entries": [
            {"identity": {"seam_id": "same"}, "path": "src/same.rs", "review": {"owner": "team", "reason": "baseline", "created_at": "unix_ms:0", "review_after": "unix_ms:200000000"}},
            {"identity": {"seam_id": "stale"}, "path": "src/stale.rs", "review": {"owner": "team", "reason": "baseline", "created_at": "unix_ms:0", "review_after": "unix_ms:1"}},
            {"identity": {"seam_id": "missing"}, "path": "src/missing.rs", "review": {"reason": "baseline"}},
            {"identity": {"seam_id": "unknown"}, "path": "src/unknown.rs", "review": "legacy-note"}
          ]
        }"#;
    let delta = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "baseline_debt_delta",
          "baseline": {"path": ".ripr/gate-baseline.json", "entries": 4},
          "delta": {
            "still_present": 1,
            "resolved": 1,
            "new_policy_eligible": 1,
            "acknowledged": 1,
            "suppressed": 1,
            "stale_baseline_entry": 1,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {"bucket": "still_present", "identity": {"seam_id": "same"}, "path": "src/same.rs", "line": 1, "static_class": "weakly_gripped", "missing_discriminator": "same == 1", "suggested_test": {"assertion_shape": "assert_eq!(same(), 1)", "recommended_test": "tests/same.rs::boundary"}, "repair": {"verify_command": "ripr agent verify --json"}},
            {"bucket": "resolved", "identity": {"seam_id": "gone"}, "path": "src/gone.rs", "line": 2, "static_class": "weakly_gripped", "repair": {}},
            {"bucket": "new_policy_eligible", "identity": {"seam_id": "new"}, "path": "src/new.rs", "line": 4, "static_class": "weakly_gripped", "missing_discriminator": "new == 4", "suggested_test": {"assertion_shape": "assert_eq!(new(), 4)", "recommended_test": "tests/new.rs::boundary"}, "repair": {"verify_command": "ripr agent verify --json"}},
            {"bucket": "acknowledged", "identity": {"seam_id": "ack"}, "path": "src/ack.rs", "line": 5, "static_class": "weakly_gripped", "repair": {}},
            {"bucket": "suppressed", "identity": {"seam_id": "suppressed"}, "path": "src/suppressed.rs", "line": 6, "static_class": "weakly_gripped", "repair": {}},
            {"bucket": "stale_baseline_entry", "identity": {"seam_id": "stale"}, "path": "src/stale.rs", "line": 7, "static_class": "weakly_gripped", "repair": {}}
          ],
          "warnings": []
        }"#;
    let gate = r#"{"schema_version":"0.1","summary":{"blocking":2},"warnings":[]}"#;

    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: Some(".ripr/gate-baseline.json".to_string()),
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: Some("target/ripr/reports/gate-decision.json".to_string()),
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: Some(Ok(baseline.to_string())),
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: Some(Ok(gate.to_string())),
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"not_yet\""));
    assert!(rendered.contains("\"visible_unresolved\": 3"));
    assert!(rendered.contains("\"blocking_candidates\": 2"));
    assert!(rendered.contains("\"current\": 1"));
    assert!(rendered.contains("\"stale\": 1"));
    assert!(rendered.contains("\"missing_metadata\": 1"));
    assert!(rendered.contains("\"unknown\": 1"));
    assert!(rendered.contains("\"agent_command\""));

    let markdown = render_ripr_zero_status_markdown(&report);
    assert!(markdown.contains("RIPR 0: not_yet"));
    assert!(markdown.contains("Top repair route:"));
    assert!(markdown.contains("new == 4"));
    Ok(())
}

#[test]
fn ripr_zero_status_uses_gap_ledger_targets_when_supplied() -> Result<(), String> {
    let delta = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "baseline_debt_delta",
          "baseline": {"entries": 0},
          "delta": {
            "still_present": 0,
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": []
        }"#;
    let gap_ledger = r#"{
          "gap_records": [
            {
              "gap_id": "gap:repo:pricing:reintroduced-boundary",
              "source_currentness": "candidate_current",
              "canonical_gap_id": "gap:rust:pricing:discount:threshold-boundary",
              "kind": "MissingBoundaryAssertion",
              "language": "rust",
              "language_status": "stable",
              "scope": "repo_scoped",
              "evidence_class": "predicate_boundary",
              "gap_state": "reintroduced",
              "policy_state": "reintroduced",
              "repairability": "repairable",
              "anchor": {"file": "src/pricing.rs", "line": 42},
              "repair_route": {
                "route_kind": "AddBoundaryAssertion",
                "target_file": "tests/pricing.rs",
                "assertion_shape": "assert_eq!(discount(100, 100), 90)"
              },
              "verification_commands": ["cargo xtask fixtures boundary_gap"],
              "projection_eligibility": {
                "ripr_zero_count": {"eligible": true, "reason": "repo_policy_targeted_unresolved_gap"},
                "ripr_plus_count": {"eligible": true, "reason": "broader_repo_advisory_gap"}
              }
            }
          ]
        }"#;

    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: Some("target/ripr/reports/gap-decision-ledger.json".to_string()),
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: Some(Ok(gap_ledger.to_string())),
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });

    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"target_source\": \"gap_decision_ledger\""));
    assert!(rendered.contains("\"visible_unresolved\": 1"));
    assert!(rendered.contains("\"source\": \"gap_decision_ledger\""));
    assert!(rendered.contains("\"gap_id\": \"gap:repo:pricing:reintroduced-boundary\""));
    assert!(rendered.contains("\"verify_command\": \"cargo xtask fixtures boundary_gap\""));
    let markdown = render_ripr_zero_status_markdown(&report);
    assert!(markdown.contains("Target source: `gap_decision_ledger`"));
    assert!(markdown.contains("assert_eq!(discount(100, 100), 90)"));
    Ok(())
}

#[test]
fn ripr_zero_status_prefers_evidence_record_repair_context() -> Result<(), String> {
    let delta = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "baseline_debt_delta",
          "baseline": {"entries": 0},
          "delta": {
            "still_present": 0,
            "resolved": 0,
            "new_policy_eligible": 1,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {
              "bucket": "new_policy_eligible",
              "identity": {"seam_id": "legacy-seam"},
              "path": "src/legacy.rs",
              "line": 1,
              "static_class": "legacy_class",
              "missing_discriminator": "legacy discriminator",
              "suggested_test": {
                "assertion_shape": "legacy assertion",
                "recommended_test": "tests/legacy.rs::legacy"
              },
              "repair": {"verify_command": "legacy verify"},
              "evidence_record": {
                "schema_version": "0.1",
                "seam_id": "record-seam",
                "canonical_gap_id": null,
                "owner": "pricing::discounted_total",
                "location": {"file": "src/pricing.rs", "line": 88},
                "seam_kind": "predicate_boundary",
                "grip_class": "weakly_gripped",
                "headline_eligible": true,
                "evidence_path": {},
                "observed_values": [],
                "missing_discriminators": [
                  {"value": "amount == discount_threshold", "reason": "missing equality boundary"}
                ],
                "related_tests": [],
                "recommendation": {
                  "action": "write_targeted_test",
                  "reason": "extend the nearest related test",
                  "recommended_test": {
                    "name": "discounted_total_boundary_test",
                    "file": "tests/pricing.rs",
                    "reason": "nearest related test"
                  },
                  "nearest_test_to_imitate": {
                    "name": "above_threshold_discount",
                    "file": "tests/pricing.rs",
                    "line": 12,
                    "oracle_kind": "exact_value",
                    "oracle_strength": "strong",
                    "evidence_summary": "exact value assertion",
                    "relation_reason": "direct_owner_call",
                    "relation_confidence": "high"
                  },
                  "candidate_values": [],
                  "assertion_shape": {
                    "kind": "exact_return_value",
                    "example": "assert_eq!(discounted_total(/* threshold */), expected)"
                  },
                  "verify_command": "ripr evidence-movement --before before.json --after after.json"
                },
                "actionability": {},
                "calibration": {},
                "static_limitations": [
                  {"stage": "propagate", "state": "unknown", "reason": "call target unresolved"}
                ]
              }
            }
          ],
          "warnings": []
        }"#;

    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let markdown = render_ripr_zero_status_markdown(&report);
    let rendered = render_ripr_zero_status_json(&report)?;
    let value = serde_json::from_str::<Value>(&rendered)
        .map_err(|err| format!("RIPR Zero status JSON should parse: {err}"))?;
    let route = value
        .get("repair_routes")
        .and_then(Value::as_array)
        .and_then(|routes| routes.first())
        .ok_or_else(|| format!("missing repair route in: {rendered}"))?;
    assert_eq!(
        route.get("path").and_then(Value::as_str),
        Some("src/pricing.rs"),
        "expected evidence_record path in: {rendered}"
    );
    assert_eq!(
        route.get("static_class").and_then(Value::as_str),
        Some("weakly_gripped"),
        "expected evidence_record grip class in: {rendered}"
    );
    assert_eq!(
        route.get("missing_discriminator").and_then(Value::as_str),
        Some("amount == discount_threshold"),
        "expected evidence_record missing discriminator in: {rendered}"
    );
    assert_eq!(
        route.get("suggested_test").and_then(Value::as_str),
        Some("assert_eq!(discounted_total(/* threshold */), expected)"),
        "expected evidence_record assertion shape in: {rendered}"
    );
    assert_eq!(
        route.get("related_test").and_then(Value::as_str),
        Some("tests/pricing.rs::above_threshold_discount"),
        "expected evidence_record related test in: {rendered}"
    );
    assert_eq!(
        route.get("verify_command").and_then(Value::as_str),
        Some("ripr evidence-movement --before before.json --after after.json"),
        "expected evidence_record verify command in: {rendered}"
    );
    // #3906: this record carries no repair start, so neither the route
    // nor its Markdown names a repair-loop command for `record-seam`.
    assert_eq!(route.get("agent_command"), Some(&Value::Null));
    assert!(route.get("repair_command").is_none());
    assert!(!rendered.contains("agent start") && !rendered.contains("agent repair"));
    assert!(!markdown.contains("agent start") && !markdown.contains("agent repair"));

    let carried = "ripr agent repair --root . --seam-id record-seam --phase before";
    let mut carried_delta: Value =
        serde_json::from_str(delta).map_err(|err| format!("parse delta fixture: {err}"))?;
    carried_delta["items"][0]["evidence_record"]["canonical_item"] =
        serde_json::json!({ "repair_command": carried });
    let carried_report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(carried_delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let carried_rendered = render_ripr_zero_status_json(&carried_report)?;
    let carried_value = serde_json::from_str::<Value>(&carried_rendered)
        .map_err(|err| format!("RIPR Zero status JSON should parse: {err}"))?;
    assert_eq!(
        carried_value["repair_routes"][0]["repair_command"],
        Value::from(carried)
    );
    assert_eq!(
        carried_value["repair_routes"][0]["agent_command"],
        Value::from(carried)
    );
    let carried_markdown = render_ripr_zero_status_markdown(&carried_report);
    // #3906 (F60-14): the after phase follows the carried start.
    assert!(
        carried_markdown.contains(&format!(
            "  Repair start: {carried}\n  {REPAIR_AFTER_PHASE_LABEL}: {REPAIR_AFTER_PHASE_STEP}\n"
        )),
        "{carried_markdown}"
    );
    assert!(!carried_markdown.contains("  Verify after the test edit:"));
    let limitation = route
        .get("static_limitations")
        .and_then(Value::as_array)
        .and_then(|limits| limits.first())
        .and_then(Value::as_str);
    assert_eq!(
        limitation,
        Some("propagate/unknown: call target unresolved"),
        "expected evidence_record static limitation in: {rendered}"
    );
    assert!(
        markdown.contains("Static limit: propagate/unknown: call target unresolved"),
        "expected markdown static limitation in: {markdown}"
    );
    Ok(())
}

#[test]
fn evidence_record_context_handles_invalid_and_fallback_shapes() -> Result<(), String> {
    assert!(
        super::evidence_record_repair_context_from_value(None).is_none(),
        "missing evidence_record should not produce repair context"
    );
    let invalid = serde_json::json!("not an object");
    assert!(
        super::evidence_record_repair_context_from_value(Some(&invalid)).is_none(),
        "non-object evidence_record should not produce repair context"
    );

    let record = serde_json::json!({
      "schema_version": "0.1",
      "seam_id": "record-seam",
      "canonical_gap_id": null,
      "owner": "pricing::discounted_total",
      "location": {"file": "src/pricing.rs"},
      "seam_kind": "predicate_boundary",
      "grip_class": "reachable_unrevealed",
      "headline_eligible": true,
      "evidence_path": {},
      "observed_values": [],
      "missing_discriminators": [
        {"value": "amount == discount_threshold"}
      ],
      "related_tests": [],
      "recommendation": {
        "recommended_test": {
          "file": "tests/pricing.rs",
          "name": "discounted_total_boundary_test"
        },
        "verify_command": "ripr evidence-movement --before before.json --after after.json"
      },
      "actionability": {},
      "calibration": {},
      "static_limitations": [
        {"stage": "activate", "reason": "constant unresolved"},
        {"state": "unknown", "reason": "state only"},
        {"reason": "plain reason"},
        {"stage": "observe"}
      ]
    });

    let context = super::evidence_record_repair_context_from_value(Some(&record))
        .ok_or_else(|| "expected valid evidence_record repair context".to_string())?;
    assert!(
        context.line.is_none(),
        "line should be absent in partial context: {context:?}"
    );
    assert_eq!(
        context.suggested_test.as_deref(),
        Some("tests/pricing.rs::discounted_total_boundary_test"),
        "recommended_test should be assertion fallback: {context:?}"
    );
    assert_eq!(
        context.related_test.as_deref(),
        Some("tests/pricing.rs::discounted_total_boundary_test"),
        "recommended_test should be related-test fallback: {context:?}"
    );
    assert_eq!(
        context.static_limitations,
        [
            "activate: constant unresolved",
            "unknown: state only",
            "plain reason",
        ],
        "unexpected static limitation labels: {context:?}"
    );
    Ok(())
}

#[test]
fn evidence_record_test_labels_accept_partial_labels() -> Result<(), String> {
    let file_only = serde_json::json!({"file": "tests/pricing.rs"});
    let name_only = serde_json::json!({"name": "discounted_total_boundary"});
    let empty = serde_json::json!({});
    assert_eq!(
        super::test_label_from_value(Some(&file_only)),
        Some("tests/pricing.rs".to_string()),
        "file-only test label should use file"
    );
    assert_eq!(
        super::test_label_from_value(Some(&name_only)),
        Some("discounted_total_boundary".to_string()),
        "name-only test label should use name"
    );
    assert!(
        super::test_label_from_value(Some(&empty)).is_none(),
        "empty test label should not produce a label"
    );
    assert!(
        super::test_label_from_value(None).is_none(),
        "missing test label should not produce a label"
    );
    Ok(())
}

#[test]
fn ripr_zero_status_falls_back_to_legacy_fields_when_record_is_partial() -> Result<(), String> {
    let delta = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "baseline_debt_delta",
          "baseline": {"entries": 0},
          "delta": {
            "still_present": 0,
            "resolved": 0,
            "new_policy_eligible": 1,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {
              "bucket": "new_policy_eligible",
              "identity": {},
              "path": "src/legacy.rs",
              "line": 7,
              "static_class": "legacy_class",
              "missing_discriminator": "legacy discriminator",
              "suggested_test": {
                "assertion_shape": "legacy assertion",
                "recommended_test": "tests/legacy.rs::legacy_case"
              },
              "repair": {"verify_command": "legacy verify"},
              "evidence_record": {
                "schema_version": "0.1",
                "seam_id": "record-seam",
                "canonical_gap_id": null,
                "owner": "pricing::discounted_total",
                "seam_kind": "predicate_boundary",
                "headline_eligible": true,
                "evidence_path": {},
                "observed_values": [],
                "missing_discriminators": [],
                "related_tests": [],
                "recommendation": {},
                "actionability": {},
                "calibration": {},
                "static_limitations": []
              }
            }
          ],
          "warnings": []
        }"#;

    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    let value = serde_json::from_str::<Value>(&rendered)
        .map_err(|err| format!("RIPR Zero status JSON should parse: {err}"))?;
    let route = value
        .get("repair_routes")
        .and_then(Value::as_array)
        .and_then(|routes| routes.first())
        .ok_or_else(|| format!("missing repair route in: {rendered}"))?;
    assert_eq!(
        route.get("seam_id").and_then(Value::as_str),
        Some("record-seam"),
        "expected record seam fallback in: {rendered}"
    );
    assert_eq!(
        route.get("path").and_then(Value::as_str),
        Some("src/legacy.rs"),
        "expected legacy path fallback in: {rendered}"
    );
    assert_eq!(
        route.get("line").and_then(Value::as_u64),
        Some(7),
        "expected legacy line fallback in: {rendered}"
    );
    assert_eq!(
        route.get("static_class").and_then(Value::as_str),
        Some("legacy_class"),
        "expected legacy static class fallback in: {rendered}"
    );
    assert_eq!(
        route.get("missing_discriminator").and_then(Value::as_str),
        Some("legacy discriminator"),
        "expected legacy missing discriminator fallback in: {rendered}"
    );
    assert_eq!(
        route.get("suggested_test").and_then(Value::as_str),
        Some("legacy assertion"),
        "expected legacy assertion fallback in: {rendered}"
    );
    assert_eq!(
        route.get("related_test").and_then(Value::as_str),
        Some("tests/legacy.rs::legacy_case"),
        "expected legacy related test fallback in: {rendered}"
    );
    assert_eq!(
        route.get("verify_command").and_then(Value::as_str),
        Some("legacy verify"),
        "expected legacy verify fallback in: {rendered}"
    );
    assert_eq!(
        route.get("agent_command"),
        Some(&Value::Null),
        "a seam id without a carried repair start names no agent command: {rendered}"
    );
    assert!(!rendered.contains("agent start") && !rendered.contains("agent repair"));
    Ok(())
}

#[test]
fn ripr_zero_status_reports_achieved_when_no_visible_debt_remains() -> Result<(), String> {
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "baseline": {"entries": 1},
          "delta": {
            "still_present": 0,
            "resolved": 1,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {"bucket": "resolved", "identity": {"seam_id": "r"}, "path": "src/r.rs"}
          ]
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"achieved\""));
    assert!(rendered.contains("\"visible_unresolved\": 0"));
    Ok(())
}

#[test]
fn ripr_zero_status_reports_unknown_for_a_content_free_delta() -> Result<(), String> {
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta"
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(rendered.contains("has no delta section"), "{rendered}");
    assert!(!rendered.contains("\"state\": \"achieved\""), "{rendered}");
    Ok(())
}

#[test]
fn ripr_zero_status_reports_unknown_for_a_partial_delta_section() -> Result<(), String> {
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {"resolved": 1}
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(rendered.contains("partial delta section"), "{rendered}");
    Ok(())
}

#[test]
fn ripr_zero_status_reports_unknown_for_a_malformed_delta_count() -> Result<(), String> {
    // Present-but-malformed counts must never read as zero debt (#6095
    // review): null, string, and negative counts are all Invalid.
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": null,
            "resolved": 0,
            "new_policy_eligible": "0",
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": -1,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": []
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(rendered.contains("malformed counts"), "{rendered}");
    assert!(rendered.contains("still_present"), "{rendered}");
    assert!(!rendered.contains("\"state\": \"achieved\""), "{rendered}");
    Ok(())
}

/// Adapted from the #9010 adoption handoff: a bounded document keeps the
/// bounded-denominator refusal and never prints a false incomplete-analysis
/// warning while the producer's `analysis_complete` is true; an explicit
/// `analysis_complete: false` still prints it.
#[test]
fn zero_bounded_document_preserves_producer_analysis_disclosure() -> Result<(), String> {
    for source in ["delta", "ledger"] {
        for mode in ["document", "legacy", "full"] {
            for analysis_complete in [true, false] {
                let mut delta = serde_json::json!({
                    "schema_version": "0.1", "kind": "baseline_debt_delta",
                    "delta": {"still_present": 0, "resolved": 0, "new_policy_eligible": 0,
                        "acknowledged": 0, "suppressed": 0, "stale_baseline_entry": 0,
                        "invalid_baseline_entry": 0, "missing_current_input": 0},
                    "items": []
                });
                let mut ledger = serde_json::json!({"gap_records": []});
                let producer = if source == "delta" {
                    &mut delta
                } else {
                    &mut ledger
                };
                producer["analysis_outcome"] = serde_json::json!({
                    "analysis_complete": analysis_complete,
                    "outcome": {"kind": if analysis_complete {"complete_with_findings"} else {"partial_with_limitations"}}
                });
                match mode {
                    "document" => {
                        producer["analysis_outcome"]["document_complete"] =
                            serde_json::json!(false);
                    }
                    "legacy" => {
                        producer["run_limitations"] =
                            serde_json::json!([{"category": "limited_findings_bound"}]);
                    }
                    _ => {}
                }
                let report = build_ripr_zero_status_report(RiprZeroStatusInput {
                    root: ".".to_string(),
                    generated_at: "unix_ms:100000000".to_string(),
                    baseline_path: None,
                    delta_path: "delta.json".to_string(),
                    gap_ledger_path: Some("ledger.json".to_string()),
                    gate_path: None,
                    pr_guidance_path: None,
                    recommendation_calibration_path: None,
                    baseline_json: None,
                    delta_json: Ok(delta.to_string()),
                    gap_ledger_json: Some(Ok(ledger.to_string())),
                    gate_json: None,
                    pr_guidance_json: None,
                    recommendation_calibration_json: None,
                });
                for rendered in [
                    render_ripr_zero_status_json(&report)?,
                    render_ripr_zero_status_markdown(&report),
                ] {
                    assert_eq!(
                        rendered.contains("findings-bounded producer run"),
                        mode != "full",
                        "{source}/{mode}/{analysis_complete}: {rendered}"
                    );
                    assert_eq!(
                        rendered.contains("incomplete analysis outcome"),
                        !analysis_complete,
                        "{source}/{mode}/{analysis_complete}: {rendered}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn ripr_zero_status_refuses_a_bounded_analysis_document_but_not_the_control() -> Result<(), String>
{
    // #9010: `document_complete: false` alone (no run_limitations[]) must
    // never yield achieved; the unbounded control with the same counts
    // does. A non-boolean member is a malformed disclosure.
    let render = |outcome: &str| -> Result<String, String> {
        let delta = format!(
            r#"{{
              "schema_version": "0.1",
              "kind": "baseline_debt_delta",
              "delta": {{
                "still_present": 0,
                "resolved": 0,
                "new_policy_eligible": 0,
                "acknowledged": 0,
                "suppressed": 0,
                "stale_baseline_entry": 0,
                "invalid_baseline_entry": 0,
                "missing_current_input": 0
              }},
              "items": [],
              "analysis_outcome": {outcome}
            }}"#
        );
        let report = build_ripr_zero_status_report(RiprZeroStatusInput {
            root: ".".to_string(),
            generated_at: "unix_ms:100000000".to_string(),
            baseline_path: None,
            delta_path: "delta.json".to_string(),
            gap_ledger_path: None,
            gate_path: None,
            pr_guidance_path: None,
            recommendation_calibration_path: None,
            baseline_json: None,
            delta_json: Ok(delta),
            gap_ledger_json: None,
            gate_json: None,
            pr_guidance_json: None,
            recommendation_calibration_json: None,
        });
        render_ripr_zero_status_json(&report)
    };
    let bounded = render(
        r#"{"analysis_complete": true, "document_complete": false, "outcome": {"kind": "complete_with_findings"}}"#,
    )?;
    assert!(!bounded.contains("\"state\": \"achieved\""), "{bounded}");
    assert!(
        bounded.contains("findings-bounded producer run"),
        "{bounded}"
    );
    let control =
        render(r#"{"analysis_complete": true, "outcome": {"kind": "complete_with_findings"}}"#)?;
    assert!(control.contains("\"state\": \"achieved\""), "{control}");
    let malformed = render(r#"{"analysis_complete": true, "document_complete": "false"}"#)?;
    assert!(
        malformed.contains("analysis_outcome.document_complete"),
        "{malformed}"
    );
    assert!(
        !malformed.contains("\"state\": \"achieved\""),
        "{malformed}"
    );
    Ok(())
}

#[test]
fn ripr_zero_status_reports_unknown_for_a_malformed_run_state_disclosure() -> Result<(), String> {
    // Present-but-malformed run-state disclosures fail closed (#6770
    // review): a corrupt qualifier is never a complete denominator, even
    // when the counts themselves validate. Explicit null stays absent.
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 0,
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [],
          "analysis_outcome": "garbage",
          "analysis_scope": null,
          "run_limitations": {},
          "current_gate_status": 42
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(
        rendered.contains("malformed run-state disclosures"),
        "{rendered}"
    );
    assert!(rendered.contains("analysis_outcome"), "{rendered}");
    assert!(rendered.contains("run_limitations"), "{rendered}");
    assert!(rendered.contains("current_gate_status"), "{rendered}");
    assert!(!rendered.contains("analysis_scope"), "{rendered}");
    assert!(!rendered.contains("\"state\": \"achieved\""), "{rendered}");
    Ok(())
}

#[test]
fn ripr_zero_status_reports_unknown_for_a_malformed_disclosure_member() -> Result<(), String> {
    // Predicate-consumed members validate, not just envelope shapes
    // (#6770 review): {"analysis_complete": "false"} dodges the
    // boolean-false predicate, so without member validation a corrupt
    // qualifier reads as a complete denominator. Null limitation
    // entries stay lenient, matching top-level null handling.
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 0,
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [],
          "analysis_outcome": {"analysis_complete": "false"},
          "analysis_scope": {"run_status": 42},
          "run_limitations": [{"run_status": 42}, "bare-string", null],
          "current_gate_status": "  "
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(
        rendered.contains("malformed run-state disclosures"),
        "{rendered}"
    );
    assert!(
        rendered.contains("analysis_outcome.analysis_complete"),
        "{rendered}"
    );
    assert!(rendered.contains("analysis_scope.run_status"), "{rendered}");
    assert!(rendered.contains("run_limitations[]"), "{rendered}");
    assert!(rendered.contains("current_gate_status"), "{rendered}");
    assert!(!rendered.contains("\"state\": \"achieved\""), "{rendered}");
    Ok(())
}

#[test]
fn ripr_zero_status_reports_unknown_for_a_blank_disclosure_discriminator() -> Result<(), String> {
    // Blank discriminators are corrupt, not undisclosed (#6770 review):
    // the predicates match exact vocabulary tokens, so blank members
    // dodge disclosure; likewise an entry with no usable discriminator
    // and an out-of-schema gate status. All fail as Invalid, never as
    // a complete denominator.
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 0,
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [],
          "analysis_scope": {"run_status": "  "},
          "run_limitations": [{"run_status": " "}, {"category": ""}, {}],
          "current_gate_status": "error"
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(
        rendered.contains("malformed run-state disclosures"),
        "{rendered}"
    );
    assert!(rendered.contains("analysis_scope.run_status"), "{rendered}");
    assert!(rendered.contains("run_limitations[]"), "{rendered}");
    assert!(rendered.contains("current_gate_status"), "{rendered}");
    assert!(!rendered.contains("\"state\": \"achieved\""), "{rendered}");
    Ok(())
}

#[test]
fn ripr_zero_status_reports_unknown_for_overflowing_delta_counts() -> Result<(), String> {
    // Aggregates that overflow must fail closed (#6095 review): a wrapped
    // sum would fabricate zero visible debt and `achieved`. usize::MAX
    // keeps the overflow exact on any pointer width.
    let delta = format!(
        r#"{{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {{
            "still_present": {},
            "resolved": 0,
            "new_policy_eligible": 1,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          }},
          "items": []
        }}"#,
        usize::MAX
    );
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(rendered.contains("aggregates overflow"), "{rendered}");
    assert!(!rendered.contains("\"state\": \"achieved\""), "{rendered}");
    Ok(())
}

#[test]
fn ripr_zero_status_reports_unknown_for_unclassified_items_under_resolved_counts()
-> Result<(), String> {
    // An unclassifiable item blocks achieved even when historical
    // resolved counts are positive: resolved is not current-debt
    // evidence for an item of unknown classification (#6095 review).
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 0,
            "resolved": 1,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [{"bucket": "unrecognized", "path": "src/mystery.rs"}]
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(rendered.contains("contradictory"), "{rendered}");
    assert!(!rendered.contains("\"state\": \"achieved\""), "{rendered}");
    Ok(())
}

#[test]
fn ripr_zero_status_discloses_a_partial_scope_delta_and_withholds_achieved() -> Result<(), String> {
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "run_status": "limited_partial_scope",
          "delta": {
            "still_present": 0,
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": []
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(rendered.contains("limited_partial_scope"), "{rendered}");
    assert!(!rendered.contains("\"state\": \"achieved\""), "{rendered}");
    Ok(())
}

#[test]
fn ripr_zero_status_keeps_not_yet_for_debt_under_a_partial_scope_delta() -> Result<(), String> {
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "run_status": "limited_partial_scope",
          "delta": {
            "still_present": 2,
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {"bucket": "still_present", "identity": {"seam_id": "a"}, "path": "src/a.rs"},
            {"bucket": "still_present", "identity": {"seam_id": "b"}, "path": "src/b.rs"}
          ]
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"not_yet\""), "{rendered}");
    assert!(rendered.contains("limited_partial_scope"), "{rendered}");
    Ok(())
}

#[test]
fn ripr_zero_status_reports_unknown_when_items_contradict_zero_counts() -> Result<(), String> {
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 0,
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [{"bucket": "still_present", "path": "src/a.rs"}]
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(rendered.contains("contradict"), "{rendered}");
    Ok(())
}

#[test]
fn ripr_zero_status_discloses_a_partial_scope_gap_ledger() -> Result<(), String> {
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 0,
            "resolved": 1,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {"bucket": "resolved", "identity": {"seam_id": "r"}, "path": "src/r.rs"}
          ]
        }"#;
    let gap_ledger = r#"{
          "run_status": "limited_partial_scope",
          "gap_records": []
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: Some("gap-ledger.json".to_string()),
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: Some(Ok(gap_ledger.to_string())),
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(
        rendered.contains("gap decision ledger input gap-ledger.json discloses"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn ripr_zero_status_rejects_a_blocked_gap_ledger_with_producer_warnings() -> Result<(), String> {
    // A `status: "blocked"` ledger with producer warnings is a failed
    // producer, never a complete zero denominator: an otherwise clean
    // delta must report unknown and preserve the warnings (#6095 review).
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 0,
            "resolved": 1,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {"bucket": "resolved", "identity": {"seam_id": "r"}, "path": "src/r.rs"}
          ]
        }"#;
    let gap_ledger = r#"{
          "status": "blocked",
          "records": [],
          "warnings": ["parse ledger-source.json failed: invalid JSON: expected value at line 1 column 1"]
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: Some("gap-ledger.json".to_string()),
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: Some(Ok(gap_ledger.to_string())),
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(
        rendered
            .contains("gap decision ledger input gap-ledger.json discloses a blocked producer run"),
        "{rendered}"
    );
    assert!(
        rendered.contains("producer warning: parse ledger-source.json failed"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn ripr_zero_status_accepts_a_warning_free_blocked_gap_ledger_as_zero() -> Result<(), String> {
    // The producer also reports `status: "blocked"` for a genuinely
    // empty zero-gap ledger; with no warnings that stays a complete zero
    // denominator and a clean delta still reports achieved.
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 0,
            "resolved": 1,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {"bucket": "resolved", "identity": {"seam_id": "r"}, "path": "src/r.rs"}
          ]
        }"#;
    let gap_ledger = r#"{
          "status": "blocked",
          "records": [],
          "warnings": []
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: Some("gap-ledger.json".to_string()),
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: Some(Ok(gap_ledger.to_string())),
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"achieved\""), "{rendered}");
    assert!(
        rendered.contains("\"target_source\": \"gap_decision_ledger\""),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn ripr_zero_status_keeps_delta_debt_under_a_failed_gap_ledger() -> Result<(), String> {
    // A failed (blocked) ledger must not erase visible delta debt: the
    // delta keeps the not_yet signal while the report stays incomplete
    // and preserves the producer warnings (#6095 review).
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 2,
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {"bucket": "still_present", "identity": {"seam_id": "a"}, "path": "src/a.rs"},
            {"bucket": "still_present", "identity": {"seam_id": "b"}, "path": "src/b.rs"}
          ]
        }"#;
    let gap_ledger = r#"{
          "status": "blocked",
          "records": [],
          "warnings": ["parse ledger-source.json failed: source file not found"]
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: Some("gap-ledger.json".to_string()),
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: Some(Ok(gap_ledger.to_string())),
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"not_yet\""), "{rendered}");
    assert!(rendered.contains("\"visible_unresolved\": 2"), "{rendered}");
    assert!(
        rendered.contains("\"target_source\": \"baseline_debt_delta\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("producer warning: parse ledger-source.json failed"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn ripr_zero_status_surfaces_a_failed_gate_decision() -> Result<(), String> {
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 0,
            "resolved": 1,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {"bucket": "resolved", "identity": {"seam_id": "r"}, "path": "src/r.rs"}
          ]
        }"#;
    let gate = r#"{
          "schema_version": "0.1",
          "kind": "gate_decision",
          "status": "config_error",
          "config_errors": ["gate evaluate requires --pr-guidance <path> or --gap-ledger <path>"],
          "summary": {"blocking": 2}
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: Some("gate.json".to_string()),
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: Some(Ok(gate.to_string())),
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(
        rendered.contains("reports status config_error (1 config errors)"),
        "{rendered}"
    );
    // A failed gate evaluation is meaningless blocking evidence: the
    // count is forced to 0 and a zero-count delta reports unknown, never
    // achieved (#6095 review).
    assert!(
        rendered.contains("\"blocking_candidates\": 0"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"status\": \"incomplete\""),
        "{rendered}"
    );
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    Ok(())
}

#[test]
fn ripr_zero_status_reports_unknown_when_items_exceed_a_nonzero_count() -> Result<(), String> {
    // The producer aggregates counts from the emitted items, so a
    // still_present count of 1 carrying 2 items is a contradictory
    // document, which cannot yield a verdict (#6095 review).
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 1,
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": [
            {"bucket": "still_present", "identity": {"seam_id": "a"}, "path": "src/a.rs"},
            {"bucket": "still_present", "identity": {"seam_id": "b"}, "path": "src/b.rs"}
          ]
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(
        rendered.contains("bucket still_present reports count 1 but carries 2 item(s)"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn ripr_zero_status_reports_unknown_when_a_nonzero_count_carries_no_items() -> Result<(), String> {
    // A positive count with no items is the same contradiction from the
    // other side: the counts cannot be trusted, so no verdict (#6095
    // review).
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 1,
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          },
          "items": []
        }"#;
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"state\": \"unknown\""), "{rendered}");
    assert!(
        rendered.contains("bucket still_present reports count 1 but carries 0 item(s)"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn ripr_zero_status_reports_incomplete_when_delta_is_missing() -> Result<(), String> {
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "missing.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Err("read missing.json failed: not found".to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    assert!(rendered.contains("\"status\": \"incomplete\""));
    assert!(rendered.contains("\"state\": \"unknown\""));
    assert!(rendered.contains("required baseline debt delta input missing.json is invalid"));
    Ok(())
}

fn zero_report_for_delta(delta: &str) -> RiprZeroStatusReport {
    build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    })
}

fn delta_with_excluded(still_present: usize, excluded: &str) -> String {
    format!(
        r#"{{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "analysis_scope": {{
            "run_status": "limited_diff_scope",
            "excluded_languages": {excluded}
          }},
          "delta": {{
            "still_present": {still_present},
            "resolved": 0,
            "new_policy_eligible": 0,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
          }},
          "items": [{items}]
        }}"#,
        items = (0..still_present)
            .map(|index| format!(
                r#"{{"bucket": "still_present", "path": "src/lib.rs", "line": {index}}}"#
            ))
            .collect::<Vec<_>>()
            .join(",")
    )
}

const GO_EXCLUDED_ROW: &str = r#"[{"language": "go", "status": "unsupported", "findings": 0, "disclosure": "typed_limitation", "limitations": ["1 changed file(s) in a language with no ripr adapter"]}]"#;

#[test]
fn ripr_zero_status_withholds_achieved_when_changed_source_is_excluded() {
    let report = zero_report_for_delta(&delta_with_excluded(0, GO_EXCLUDED_ROW));
    assert_eq!(report.ripr_zero.state, "unknown");
    assert_eq!(report.status, "incomplete");
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("excluded from analysis (go)")),
        "{:?}",
        report.warnings
    );

    // The empty list a producer may emit is not an exclusion.
    let report = zero_report_for_delta(&delta_with_excluded(0, "[]"));
    assert_eq!(report.ripr_zero.state, "achieved");
    assert_eq!(report.status, "advisory");
}

#[test]
fn ripr_zero_status_keeps_not_yet_for_debt_beside_an_excluded_language() {
    let report = zero_report_for_delta(&delta_with_excluded(1, GO_EXCLUDED_ROW));
    assert_eq!(report.ripr_zero.state, "not_yet");
    assert_eq!(report.ripr_zero.visible_unresolved, 1);
    assert_eq!(report.status, "incomplete");
}

#[test]
fn ripr_zero_status_refuses_a_malformed_excluded_language_list() {
    for excluded in [
        "null",
        r#""go""#,
        r#"[{"status": "unsupported"}]"#,
        r#"[{"language": " "}]"#,
        "[1]",
    ] {
        let report = zero_report_for_delta(&delta_with_excluded(0, excluded));
        assert_eq!(report.ripr_zero.state, "unknown", "{excluded}");
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.contains("analysis_scope.excluded_languages")),
            "{excluded}: {:?}",
            report.warnings
        );
    }
}

#[test]
fn ripr_zero_refuses_inconsistent_diff_review_counts() -> Result<(), serde_json::Error> {
    let mut delta: Value = serde_json::from_str(&delta_with_excluded(0, GO_EXCLUDED_ROW))?;
    let counted =
        json!({"go": {"reviewed_changed_production_files": 0, "unsupported_changed_files": 1}});
    delta["analysis_scope"]["diff_review_file_counts"] = counted.clone();
    let consistent = zero_report_for_delta(&delta.to_string());
    assert_eq!(consistent.ripr_zero.state, "unknown");
    assert!(
        consistent
            .warnings
            .iter()
            .any(|w| w.contains("excluded from analysis (go)"))
    );

    for (excluded, counts) in [
        (None, counted.clone()),
        (Some(json!([])), counted.clone()),
        (Some(json!([{"language":"other"}])), counted),
        (
            Some(json!([{"language":"go"}])),
            json!({"go": {"unsupported_changed_files": -1}}),
        ),
        (None, json!({})),
    ] {
        delta["analysis_scope"] = json!({"diff_review_file_counts": counts});
        if let Some(rows) = excluded {
            delta["analysis_scope"]["excluded_languages"] = rows;
        }
        let report = zero_report_for_delta(&delta.to_string());
        assert_eq!(report.ripr_zero.state, "unknown", "{delta}");
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("analysis_scope.diff_review_file_counts")),
            "{:?}",
            report.warnings
        );
    }
    Ok(())
}

/// #12824: with no test to imitate, `related_test` names the existing test to
/// work in, not the proposed one.
#[test]
fn ripr_zero_status_related_test_names_the_place_to_work_not_a_proposal() -> Result<(), String> {
    let delta = json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "baseline_debt_delta",
        "baseline": {"entries": 0},
        "delta": {
            "still_present": 0,
            "resolved": 0,
            "new_policy_eligible": 1,
            "acknowledged": 0,
            "suppressed": 0,
            "stale_baseline_entry": 0,
            "invalid_baseline_entry": 0,
            "missing_current_input": 0
        },
        "items": [{
            "bucket": "new_policy_eligible",
            "identity": {"seam_id": "seam"},
            "path": "src/lib.rs",
            "line": 2,
            "evidence_record": {
                "seam_id": "seam",
                "recommendation": {
                    "nearest_test_to_imitate": null,
                    "recommended_test": {"name": "proposed", "file": "tests/lib.rs"}
                },
                "canonical_item": {"related_test": {
                    "name": "lone_runs",
                    "file": "src/lib.rs",
                    "reason": "direct_owner_call"
                }}
            }
        }]
    });
    let report = build_ripr_zero_status_report(RiprZeroStatusInput {
        root: ".".to_string(),
        generated_at: "unix_ms:100000000".to_string(),
        baseline_path: None,
        delta_path: "target/ripr/reports/baseline-debt-delta.json".to_string(),
        gap_ledger_path: None,
        gate_path: None,
        pr_guidance_path: None,
        recommendation_calibration_path: None,
        baseline_json: None,
        delta_json: Ok(delta.to_string()),
        gap_ledger_json: None,
        gate_json: None,
        pr_guidance_json: None,
        recommendation_calibration_json: None,
    });
    let rendered = render_ripr_zero_status_json(&report)?;
    let value = serde_json::from_str::<Value>(&rendered).map_err(|err| err.to_string())?;
    assert_eq!(
        value["repair_routes"][0]["related_test"],
        Value::from("src/lib.rs::lone_runs"),
        "{rendered}"
    );
    Ok(())
}
