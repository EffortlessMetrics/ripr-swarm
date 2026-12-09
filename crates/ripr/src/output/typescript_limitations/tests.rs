#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;

#[test]
fn typescript_limitation_leaderboard_counts_unique_kinds_per_finding() -> Result<(), String> {
    let report =
        build_typescript_limitation_leaderboard_report(TypeScriptLimitationLeaderboardInput {
            root: ".".to_string(),
            generated_at: "123".to_string(),
            check_output_path: "check.json".to_string(),
            check_output_json: Ok(sample_check_output()),
        });

    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.findings_total, 3);
    assert_eq!(report.summary.typescript_family_findings_total, 2);
    assert_eq!(report.summary.limitations_total, 4);
    assert_eq!(report.summary.distinct_limitations_total, 3);
    assert_eq!(
        report.summary.top_limitation_kind.as_deref(),
        Some("typescript_package_root_unresolved")
    );
    assert_eq!(report.limitations[0].count, 2);
    assert!(
        report.limitations[0]
            .sources
            .contains(&"typescript_package_limitation".to_string())
    );
    let import_graph = report
        .limitations
        .iter()
        .find(|entry| entry.kind == "typescript_import_graph_unresolved")
        .ok_or_else(|| "missing import graph limitation entry".to_string())?;
    assert_eq!(import_graph.count, 1);
    assert!(
        import_graph
            .sources
            .contains(&"static_limit_kind".to_string())
    );
    assert_eq!(
        import_graph.samples[0].file.as_deref(),
        Some("src/view.jsx")
    );
    Ok(())
}

#[test]
fn limitation_leaderboard_markdown_shows_imported_text_literally() -> Result<(), String> {
    let mut report =
        build_typescript_limitation_leaderboard_report(TypeScriptLimitationLeaderboardInput {
            root: ".".to_string(),
            generated_at: "123".to_string(),
            check_output_path: "check.json".to_string(),
            check_output_json: Ok(sample_check_output()),
        });
    // A Next.js parallel route, a `__tests__` directory, a generic and a
    // pipe: the shapes that used to notify an account, turn bold, vanish
    // as HTML or split the cell.
    let file = "app/@modal/__tests__/Array<T>/a|b.tsx";
    let kind = "limit`kind";
    let entry = report
        .limitations
        .first_mut()
        .ok_or("fixture limitation missing")?;
    entry.kind = kind.to_string();
    entry.sources = vec!["src|one".to_string(), "<two>".to_string()];
    let sample = entry.samples.first_mut().ok_or("fixture sample missing")?;
    sample.file = Some(file.to_string());
    sample.line = Some(7);
    sample.finding_id = "probe:x".to_string();

    let markdown = render_typescript_limitation_leaderboard_markdown(&report);
    let rows = crate::output::test_support::rendered_markdown_table_rows(&markdown)?;
    let row = rows
        .iter()
        .find(|row| row.first().is_some_and(|cell| cell == kind))
        .ok_or_else(|| format!("no row for the limitation kind:\n{markdown}"))?;
    assert_eq!(row.len(), 4, "limitation row keeps four cells: {row:?}");
    assert_eq!(row[2], "src|one, <two>");
    assert_eq!(
        row[3], "app/@modal/__tests__/Array<T>/a|b.tsx:7 (probe:x)",
        "the sample is one code span: no mention, emphasis or HTML in it"
    );
    assert!(
        markdown.contains("| `app/@modal/__tests__/Array<T>/a\\|b.tsx:7 (probe:x)` |"),
        "sample cell is not a code span:\n{markdown}"
    );
    Ok(())
}

#[test]
fn typescript_limitation_leaderboard_renders_json_and_markdown() -> Result<(), String> {
    let report =
        build_typescript_limitation_leaderboard_report(TypeScriptLimitationLeaderboardInput {
            root: ".".to_string(),
            generated_at: "123".to_string(),
            check_output_path: "check.json".to_string(),
            check_output_json: Ok(sample_check_output()),
        });

    let json_text = render_typescript_limitation_leaderboard_json(&report)?;
    assert!(json_text.contains("\"kind\": \"typescript_limitation_leaderboard\""));
    assert!(json_text.contains("\"typescript_import_graph_unresolved\""));
    assert!(json_text.contains("\"static_limit_kind\""));

    let markdown = render_typescript_limitation_leaderboard_markdown(&report);
    assert!(markdown.contains("# RIPR TypeScript Limitation Leaderboard"));
    assert!(markdown.contains("typescript_package_root_unresolved"));
    assert!(markdown.contains("Gate-decision and badge artifacts keep their existing authority"));
    Ok(())
}

#[test]
fn typescript_limitation_leaderboard_warns_when_no_typescript_family_findings() {
    let report =
        build_typescript_limitation_leaderboard_report(TypeScriptLimitationLeaderboardInput {
            root: ".".to_string(),
            generated_at: "123".to_string(),
            check_output_path: "check.json".to_string(),
            check_output_json: Ok(r#"{
  "findings": [
    {
      "id": "probe:src_lib.rs:predicate:33333333",
      "language": "rust",
      "probe": {"file": "src/lib.rs", "line": 1},
      "evidence": []
    }
  ]
}"#
            .to_string()),
        });

    assert_eq!(report.status, "advisory");
    assert_eq!(report.summary.findings_total, 1);
    assert_eq!(report.summary.typescript_family_findings_total, 0);
    assert_eq!(report.summary.limitations_total, 0);
    assert_eq!(report.warnings.len(), 1);
    assert!(
        report.warnings[0]
            .contains("check output contained 1 finding, but none were TypeScript-family")
    );
}

#[test]
fn typescript_limitation_leaderboard_blocks_on_malformed_check_output() {
    let report =
        build_typescript_limitation_leaderboard_report(TypeScriptLimitationLeaderboardInput {
            root: ".".to_string(),
            generated_at: "123".to_string(),
            check_output_path: "check.json".to_string(),
            check_output_json: Ok("{}".to_string()),
        });

    assert_eq!(report.status, "blocked");
    assert_eq!(report.summary.limitations_total, 0);
    assert!(report.warnings[0].contains("expected check output object with findings array"));
}

fn sample_check_output() -> String {
    r#"{
  "findings": [
    {
      "id": "probe:src_view.jsx:typescript_preview:11111111",
      "language": "javascript",
      "probe": {"file": "src/view.jsx", "line": 7, "owner": "javascript:src/view.jsx::View"},
      "static_limit_kind": "missing_import_graph",
      "evidence": [
        "typescript_limitation: typescript_import_graph_unresolved",
        "typescript_limitation: typescript_import_graph_unresolved",
        "typescript_package_limitation: typescript_package_root_unresolved"
      ]
    },
    {
      "id": "probe:src_dispatch.ts:typescript_preview:22222222",
      "language": "typescript",
      "probe": {"file": "src/dispatch.ts", "line": 2, "owner": "typescript:src/dispatch.ts::dispatch"},
      "static_limit_kind": "dynamic_dispatch",
      "evidence": [
        "typescript_package_limitation: typescript_package_root_unresolved"
      ]
    },
    {
      "id": "probe:src_lib.rs:predicate:33333333",
      "language": "rust",
      "probe": {"file": "src/lib.rs", "line": 1},
      "static_limit_kind": "dynamic_dispatch",
      "evidence": []
    }
  ]
}"#
    .to_string()
}
