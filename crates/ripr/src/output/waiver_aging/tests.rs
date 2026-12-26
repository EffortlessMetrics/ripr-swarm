#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

fn input() -> WaiverAgingInput {
    WaiverAgingInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1".to_string(),
        ledger_path: None,
        history_path: None,
        ledger_json: None,
        history_json: None,
    }
}

fn ledger(pr: &str, age_days: usize) -> String {
    format!(
        r#"{{
              "schema_version": "0.1",
              "kind": "pr_evidence_ledger",
              "generated_at": "unix_ms:{pr}",
              "pr": {{"number": "{pr}"}},
              "top_repair_route": {{"seam_id": "seam-a", "path": "src/lib.rs"}},
              "waivers": [{{
                "label": "ripr-waive",
                "canonical_gap_id": "gap-a",
                "decision_id": "decision-a",
                "seam_id": "seam-a",
                "age_prs": 1,
                "age_days": {age_days},
                "reason": "accepted for this PR",
                "still_visible": true
              }}]
            }}"#
    )
}

fn ledger_with_seam(pr: &str, canonical_gap_id: &str, seam_id: &str) -> String {
    format!(
        r#"{{
              "pr": {{"number": "{pr}"}},
              "top_repair_route": {{"seam_id": "{seam_id}", "path": "src/lib.rs"}},
              "waivers": [{{
                "canonical_gap_id": "{canonical_gap_id}",
                "seam_id": "{seam_id}",
                "file": "src/lib.rs",
                "still_visible": true
              }}]
            }}"#
    )
}

fn compact_record(text: &str) -> Result<String, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|error| format!("parse fixture: {error}"))?;
    serde_json::to_string(&value).map_err(|error| format!("compact fixture: {error}"))
}

fn history_record(pr: &str, age_days: usize) -> Result<String, String> {
    compact_record(&ledger(pr, age_days))
}

#[test]
fn missing_inputs_are_incomplete() -> Result<(), String> {
    let report = build_waiver_aging_report(input());
    assert_eq!(report.status, "incomplete");
    assert_eq!(report.summary.waiver_count, 0);
    assert_eq!(report.warnings.len(), 1);
    let rendered = render_waiver_aging_json(&report)?;
    assert!(rendered.contains("\"kind\": \"waiver_aging\""));
    assert!(rendered.contains("\"status\": \"incomplete\""));
    Ok(())
}

#[test]
fn current_ledger_without_history_is_visible_but_not_repeated() -> Result<(), String> {
    let mut input = input();
    input.ledger_path = Some("target/ripr/reports/pr-evidence-ledger.json".to_string());
    input.ledger_json = Some(Ok(ledger("123", 0)));

    let report = build_waiver_aging_report(input);

    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.waiver_count, 1);
    assert_eq!(report.summary.focused_test_candidates, 0);
    assert_eq!(report.records[0].identity, "gap-a");
    assert_eq!(report.records[0].file.as_deref(), Some("src/lib.rs"));
    assert!(report.records[0].still_visible);
    let markdown = render_waiver_aging_markdown(&report);
    assert!(markdown.contains("Repeated waiver is not a failure."));
    Ok(())
}

#[test]
fn history_repeats_same_seam_and_marks_policy_candidates() -> Result<(), String> {
    let mut input = input();
    input.ledger_path = Some("target/ripr/reports/pr-evidence-ledger.json".to_string());
    input.ledger_json = Some(Ok(ledger("125", 40)));
    input.history_path = Some(".ripr/pr-evidence-ledger.jsonl".to_string());
    input.history_json = Some(Ok(format!(
        "{}\n{}\n",
        history_record("123", 10)?,
        history_record("124", 20)?
    )));

    let report = build_waiver_aging_report(input);

    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.waiver_count, 3);
    assert_eq!(report.summary.identity_count, 1);
    assert_eq!(report.summary.repeated_seam_count, 1);
    assert_eq!(report.summary.repeated_file_count, 1);
    assert_eq!(report.summary.max_age_days, 40);
    assert_eq!(report.summary.focused_test_candidates, 1);
    assert_eq!(report.summary.durable_suppression_candidates, 1);
    let record = &report.records[0];
    assert_eq!(record.first_seen, "pr#123");
    assert_eq!(record.last_seen, "pr#125");
    assert!(record.same_seam_waived_repeatedly);
    assert!(record.same_file_waived_repeatedly);
    assert!(record.candidate_for_focused_test);
    assert!(record.candidate_for_durable_suppression);
    Ok(())
}

#[test]
fn same_canonical_gap_with_different_seams_is_not_same_seam_repeat() -> Result<(), String> {
    let mut input = input();
    input.ledger_path = Some("target/ripr/reports/pr-evidence-ledger.json".to_string());
    input.ledger_json = Some(Ok(ledger_with_seam("125", "gap-a", "seam-b")));
    input.history_path = Some(".ripr/pr-evidence-ledger.jsonl".to_string());
    input.history_json = Some(Ok(format!(
        "{}\n",
        compact_record(&ledger_with_seam("124", "gap-a", "seam-a"))?
    )));

    let report = build_waiver_aging_report(input);

    assert_eq!(report.summary.waiver_count, 2);
    assert_eq!(report.summary.identity_count, 1);
    assert_eq!(report.summary.repeated_seam_count, 0);
    assert!(!report.records[0].same_seam_waived_repeatedly);
    assert!(report.records[0].candidate_for_focused_test);
    Ok(())
}

#[test]
fn numeric_pr_numbers_render_seen_labels() {
    let mut input = input();
    input.ledger_path = Some("target/ripr/reports/pr-evidence-ledger.json".to_string());
    input.ledger_json = Some(Ok(r#"{
              "pr": {"number": 123},
              "waivers": [
                {"canonical_gap_id": "gap-a", "seam_id": "seam-a", "still_visible": true}
              ]
            }"#
    .to_string()));

    let report = build_waiver_aging_report(input);

    assert_eq!(report.records[0].first_seen, "pr#123");
    assert_eq!(report.records[0].last_seen, "pr#123");
}

#[test]
fn distinct_waivers_in_same_file_mark_file_repeat() {
    let mut input = input();
    input.ledger_path = Some("target/ripr/reports/pr-evidence-ledger.json".to_string());
    input.ledger_json = Some(Ok(
        r#"{
              "pr": {"number": "9"},
              "waivers": [
                {"canonical_gap_id": "gap-a", "seam_id": "seam-a", "file": "src/lib.rs", "age_prs": 1, "age_days": 0, "still_visible": true},
                {"canonical_gap_id": "gap-b", "seam_id": "seam-b", "file": "src/lib.rs", "age_prs": 1, "age_days": 0, "still_visible": true}
              ]
            }"#
        .to_string(),
    ));

    let report = build_waiver_aging_report(input);

    assert_eq!(report.summary.waiver_count, 2);
    assert_eq!(report.summary.repeated_seam_count, 0);
    assert_eq!(report.summary.repeated_file_count, 2);
    assert!(
        report
            .records
            .iter()
            .all(|record| record.same_file_waived_repeatedly)
    );
}

#[test]
fn invalid_supplied_ledger_is_config_error() -> Result<(), String> {
    let mut input = input();
    input.ledger_path = Some("target/ripr/reports/pr-evidence-ledger.json".to_string());
    input.ledger_json = Some(Ok("{".to_string()));

    let report = build_waiver_aging_report(input);

    assert_eq!(report.status, "config_error");
    assert_eq!(report.summary.warnings, 2);
    let rendered = render_waiver_aging_json(&report)?;
    assert!(rendered.contains("invalid JSON"));
    Ok(())
}

#[test]
fn history_jsonl_parse_warnings_do_not_hide_valid_records() -> Result<(), String> {
    let mut input = input();
    input.history_path = Some(".ripr/pr-evidence-ledger.jsonl".to_string());
    input.history_json = Some(Ok(format!("not-json\n{}\n", history_record("7", 1)?)));

    let report = build_waiver_aging_report(input);

    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.waiver_count, 1);
    assert_eq!(report.summary.warnings, 1);
    assert!(report.warnings[0].contains("invalid JSONL record"));
    Ok(())
}

#[test]
fn waiver_identity_from_the_ledger_renders_as_one_code_cell() -> Result<(), String> {
    // #17514: canonical gap ids come from a ledger the repository can commit.
    let mut input = input();
    input.ledger_path = Some("target/ripr/reports/pr-evidence-ledger.json".to_string());
    input.ledger_json = Some(Ok(ledger("125", 40).replace(
        "\"canonical_gap_id\": \"gap-a\"",
        "\"canonical_gap_id\": \"gap`|`[pwn](https://evil.example)\"",
    )));
    let report = build_waiver_aging_report(input);
    let markdown = render_waiver_aging_markdown(&report);
    let row = markdown
        .lines()
        .find(|line| line.contains("evil.example"))
        .ok_or_else(|| format!("the waiver row must render:\n{markdown}"))?;
    assert!(
        row.starts_with("| ``") && row.contains("gap`\\|`[pwn](https://evil.example)"),
        "the identity must be one code cell with its pipe escaped: {row}"
    );
    Ok(())
}
