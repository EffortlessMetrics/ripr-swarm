#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;

#[test]
fn false_actionable_audit_reports_zero_rate_for_safe_corpus() -> Result<(), String> {
    let report =
        build_typescript_false_actionable_audit_report(TypeScriptFalseActionableAuditInput {
            root: ".".to_string(),
            generated_at: "123".to_string(),
            corpus_path: "corpus.json".to_string(),
            corpus_json: Ok(safe_corpus()),
        });

    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.cases_total, 2);
    assert_eq!(report.summary.must_remain_non_actionable_total, 2);
    assert_eq!(report.summary.false_actionable_total, 0);
    assert_eq!(report.summary.false_actionable_denominator, 2);
    assert!(report.summary.false_actionable_rate.abs() < f64::EPSILON);
    assert!(
        report
            .disposition_counts
            .iter()
            .any(|row| row.value == "safe_advisory" && row.count == 1)
    );
    Ok(())
}

#[test]
fn false_actionable_audit_counts_packet_ready_and_complete_category() {
    let report =
        build_typescript_false_actionable_audit_report(TypeScriptFalseActionableAuditInput {
            root: ".".to_string(),
            generated_at: "123".to_string(),
            corpus_path: "corpus.json".to_string(),
            corpus_json: Ok(false_actionable_corpus()),
        });

    assert_eq!(report.summary.cases_total, 2);
    assert_eq!(report.summary.repair_packet_ready_true_total, 1);
    assert_eq!(report.summary.complete_packet_category_total, 1);
    assert_eq!(report.summary.false_actionable_total, 2);
    assert!((report.summary.false_actionable_rate - 1.0).abs() < f64::EPSILON);
    assert!(report.cases.iter().all(|case| case.false_actionable));
}

#[test]
fn false_actionable_audit_renders_json_and_markdown() -> Result<(), String> {
    let report =
        build_typescript_false_actionable_audit_report(TypeScriptFalseActionableAuditInput {
            root: ".".to_string(),
            generated_at: "123".to_string(),
            corpus_path: "corpus.json".to_string(),
            corpus_json: Ok(safe_corpus()),
        });

    let json_text = render_typescript_false_actionable_audit_json(&report)?;
    assert!(json_text.contains("\"kind\": \"typescript_false_actionable_audit\""));
    assert!(json_text.contains("\"false_actionable_rate\": 0.0"));

    let markdown = render_typescript_false_actionable_audit_markdown(&report);
    assert!(markdown.contains("# RIPR TypeScript False-Actionable Audit"));
    assert!(markdown.contains("False actionable: `0` / `2` (`0.000`)"));
    assert!(markdown.contains("Gate-decision and badge artifacts keep their existing authority"));
    Ok(())
}

#[test]
fn false_actionable_audit_markdown_shows_imported_text_literally() -> Result<(), String> {
    let mut report =
        build_typescript_false_actionable_audit_report(TypeScriptFalseActionableAuditInput {
            root: ".".to_string(),
            generated_at: "123".to_string(),
            corpus_path: "corpus.json".to_string(),
            corpus_json: Ok(safe_corpus()),
        });
    let id = "case`one|two";
    let risk = "Promise<void> seen by @reviewer";
    let case = report.cases.first_mut().ok_or("fixture case missing")?;
    case.id = id.to_string();
    case.risk_class = risk.to_string();

    let markdown = render_typescript_false_actionable_audit_markdown(&report);
    let rows = crate::output::test_support::rendered_markdown_table_rows(&markdown)?;
    let row = rows
        .iter()
        .find(|row| row.first().is_some_and(|cell| cell == id))
        .ok_or_else(|| format!("no row for the case id:\n{markdown}"))?;
    assert_eq!(row.len(), 4, "case row keeps four cells: {row:?}");
    assert_eq!(row[2], risk.replace("@reviewer", "@\u{2060}reviewer"));
    assert!(!markdown.contains("@reviewer"), "live mention:\n{markdown}");
    Ok(())
}

#[test]
fn false_actionable_audit_blocks_on_malformed_corpus() {
    let report =
        build_typescript_false_actionable_audit_report(TypeScriptFalseActionableAuditInput {
            root: ".".to_string(),
            generated_at: "123".to_string(),
            corpus_path: "corpus.json".to_string(),
            corpus_json: Ok("{}".to_string()),
        });

    assert_eq!(report.status, "blocked");
    assert_eq!(report.summary.cases_total, 0);
    assert!(report.warnings[0].contains("expected schema_version 0.1"));
}

#[test]
fn false_actionable_audit_blocks_on_incomplete_case_row() {
    let report =
        build_typescript_false_actionable_audit_report(TypeScriptFalseActionableAuditInput {
            root: ".".to_string(),
            generated_at: "123".to_string(),
            corpus_path: "corpus.json".to_string(),
            corpus_json: Ok(incomplete_case_corpus()),
        });

    assert_eq!(report.status, "blocked");
    assert_eq!(report.summary.cases_total, 0);
    assert!(report.warnings[0].contains("missing or non-boolean field must_remain_non_actionable"));
}

fn safe_corpus() -> String {
    r#"{
  "schema_version": "0.1",
  "kind": "typescript_preview_false_actionable_audit_corpus",
  "cases": [
    {
      "id": "snapshot_only_weak_oracle",
      "language": "typescript",
      "risk_class": "snapshot-only weak oracle",
      "evidence_kind": "snapshot",
      "disposition": "safe_advisory",
      "gap_state": "unknown",
      "actionability_category": "incomplete_repair_packet",
      "static_limit_kind": null,
      "repair_packet_ready": false,
      "must_remain_non_actionable": true,
      "authority_boundary": "preview_advisory_only",
      "source_fixture": "fixtures/typescript_jest_vitest_assertion_facts",
      "source_finding_id": "probe:one"
    },
    {
      "id": "dynamic_dispatch_limit",
      "language": "javascript",
      "risk_class": "dynamic dispatch limit",
      "evidence_kind": "dynamic_dispatch",
      "disposition": "named_static_limitation",
      "gap_state": "static_limitation",
      "actionability_category": "dynamic_dispatch",
      "static_limit_kind": "dynamic_dispatch",
      "repair_packet_ready": false,
      "must_remain_non_actionable": true,
      "authority_boundary": "preview_advisory_only",
      "source_fixture": "fixtures/ts_static_limit",
      "source_finding_id": "probe:two"
    }
  ]
}"#
    .to_string()
}

fn false_actionable_corpus() -> String {
    r#"{
  "schema_version": "0.1",
  "kind": "typescript_preview_false_actionable_audit_corpus",
  "cases": [
    {
      "id": "bad_packet_ready",
      "language": "typescript",
      "risk_class": "bad packet ready",
      "evidence_kind": "mock",
      "disposition": "safe_advisory",
      "gap_state": "unknown",
      "actionability_category": "incomplete_repair_packet",
      "repair_packet_ready": true,
      "must_remain_non_actionable": true,
      "authority_boundary": "preview_advisory_only",
      "source_fixture": "fixtures/x",
      "source_finding_id": "probe:bad"
    },
    {
      "id": "bad_complete_category",
      "language": "typescript",
      "risk_class": "bad complete category",
      "evidence_kind": "mock",
      "disposition": "safe_advisory",
      "gap_state": "unknown",
      "actionability_category": "complete_repair_packet",
      "repair_packet_ready": false,
      "must_remain_non_actionable": true,
      "authority_boundary": "preview_advisory_only",
      "source_fixture": "fixtures/x",
      "source_finding_id": "probe:bad2"
    }
  ]
}"#
    .to_string()
}

fn incomplete_case_corpus() -> String {
    r#"{
  "schema_version": "0.1",
  "kind": "typescript_preview_false_actionable_audit_corpus",
  "cases": [
    {
      "id": "bad_missing_denominator",
      "language": "typescript",
      "risk_class": "bad packet ready",
      "evidence_kind": "mock",
      "disposition": "safe_advisory",
      "gap_state": "actionable",
      "actionability_category": "complete_repair_packet",
      "repair_packet_ready": true,
      "authority_boundary": "preview_advisory_only",
      "source_fixture": "fixtures/x",
      "source_finding_id": "probe:bad"
    }
  ]
}"#
    .to_string()
}
