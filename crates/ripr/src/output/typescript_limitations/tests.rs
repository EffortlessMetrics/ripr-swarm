#![cfg(not(ripr_lib_test_skip = "output"))]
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

#[test]
fn bounded_samples_and_renderings_are_independent_of_finding_order() -> Result<(), String> {
    use serde_json::json;

    // Declared in the expected order. Equal IDs can still name different
    // languages or locations, and equal samples are separate findings.
    let samples = [
        json!({"finding_id":"a","language":"typescript"}),
        json!({"finding_id":"r","language":"javascript"}),
        json!({"finding_id":"r","language":"javascript","file":"a.js"}),
        json!({"finding_id":"r","language":"javascript","file":"a.js","line":2}),
        json!({"finding_id":"r","language":"javascript","file":"a.js","line":2}),
        json!({"finding_id":"r","language":"javascript","file":"a.js","line":10}),
        json!({"finding_id":"r","language":"javascript","file":"b.js","line":1}),
        json!({"finding_id":"r","language":"typescript","file":"a.ts","line":1}),
        json!({"finding_id":"z","language":"javascript"}),
    ];
    for ordered in [
        &samples[..2],
        &samples[1..4],
        &samples[..],
        &samples[2..],
        &samples[4..],
    ] {
        let mut findings: Vec<Value> = ordered.iter().map(|sample| json!({
            "id": sample["finding_id"], "language": sample["language"],
            "probe": {"file":sample["file"], "line":sample["line"]},
            "evidence": ["typescript_limitation:  limit ", "typescript_package_limitation: limit",
                         "typescript_limitation: other"]
        })).collect();
        let mut reference = None;
        for _ in 0..2 {
            for _ in 0..findings.len() {
                let report = build_typescript_limitation_leaderboard_report(
                    TypeScriptLimitationLeaderboardInput {
                        root: ".".into(),
                        generated_at: "fixed".into(),
                        check_output_path: "check.json".into(),
                        check_output_json: Ok(json!({"findings":findings}).to_string()),
                    },
                );
                let json = render_typescript_limitation_leaderboard_json(&report)?;
                let markdown = render_typescript_limitation_leaderboard_markdown(&report);
                let value: Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
                assert_eq!(value["summary"]["findings_total"], ordered.len());
                assert_eq!(value["summary"]["limitations_total"], 2 * ordered.len());
                let first = &value["limitations"][0];
                assert_eq!(first["kind"], "limit");
                assert_eq!(first["count"], ordered.len());
                assert_eq!(
                    first["sources"],
                    json!(["typescript_limitation", "typescript_package_limitation"])
                );
                assert_eq!(first["samples"], json!(&ordered[..ordered.len().min(3)]));
                assert_eq!(value["limitations"][1]["kind"], "other");
                assert_eq!(value["limitations"][1]["samples"], first["samples"]);
                let rendered = (json, markdown);
                assert_eq!(reference.get_or_insert_with(|| rendered.clone()), &rendered);
                findings.rotate_left(1);
            }
            findings.reverse();
        }
    }
    Ok(())
}
