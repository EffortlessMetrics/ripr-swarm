#![cfg(not(ripr_lib_test_skip = "output"))]
#[test]
fn canonical_identity_divergence_matrix_is_pinned_for_gate_and_delta() {
    use super::canonical_identity_divergence as div;
    // The gate and `baseline diff` both call this one rule (issue #1964).
    assert_eq!(div(Some("a"), Some("a")), None);
    assert_eq!(div(Some("a"), Some("b")).as_deref(), Some("a -> b"));
    // A side without a canonical id carries no divergence evidence, so a
    // legacy/identityless side keeps the disclosed fallback join.
    assert_eq!(div(Some("a"), None), None);
    assert_eq!(div(None, Some("b")), None);
    assert_eq!(div(None, None), None);
}

use super::{
    BaselineDeltaInput, PreparedAnalysisScope, absence_not_evaluated_reason,
    build_baseline_delta_report, is_open_ledger_gap, render_baseline_delta_json,
    render_baseline_delta_markdown, reported_gap_absence_not_evaluated_reason,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[test]
fn baseline_delta_rejects_identityless_current_decisions() -> Result<(), String> {
    use crate::output::baseline::{
        baseline_create_report_from_gate_decision_json, render_baseline_create_json,
    };
    use crate::output::baseline_update::{
        BaselineUpdateInput, build_baseline_update_remove_resolved,
    };
    use serde_json::json;

    let source = json!({
        "schema_version": "0.1",
        "decisions": [{"seam_id": "reviewed", "decision": "advisory"}]
    });
    let created = baseline_create_report_from_gate_decision_json(
        "gate.json",
        "unix_ms:1",
        &source.to_string(),
    )?;
    let baseline = render_baseline_create_json(&created)?;
    let baseline_value: Value = serde_json::from_str(&baseline).map_err(|e| e.to_string())?;
    assert_eq!(baseline_value["entries"].as_array().map(Vec::len), Some(1));
    let warning = "required current gate-decision input current.json contains a decision without stable identity";

    for malformed in [Value::Null, json!(42), json!({}), json!({"seam_id": "  "})] {
        // A valid sibling must not hide a corrupt record in a partial denominator.
        for decisions in [
            json!([malformed]),
            json!([source["decisions"][0], malformed]),
        ] {
            let current = json!({"schema_version": "0.1", "decisions": decisions});
            let report = build_baseline_delta_report(BaselineDeltaInput {
                root: ".".to_string(),
                baseline_path: "baseline.json".to_string(),
                current_gate_decision_path: "current.json".to_string(),
                baseline_json: Ok(baseline.clone()),
                current_gate_decision_json: Ok(current.to_string()),
            });
            let rendered: Value = serde_json::from_str(&render_baseline_delta_json(&report)?)
                .map_err(|e| e.to_string())?;
            assert_eq!(rendered["delta"]["resolved"], 0, "{rendered}");
            assert_eq!(rendered["delta"]["still_present"], 0, "{rendered}");
            assert_eq!(rendered["delta"]["missing_current_input"], 1, "{rendered}");
            assert_eq!(rendered["items"][0]["identity"]["seam_id"], "reviewed");
            assert!(
                rendered["warnings"]
                    .as_array()
                    .is_some_and(|warnings| warnings.contains(&json!(warning))),
                "{rendered}"
            );
            let markdown = render_baseline_delta_markdown(&report);
            assert!(markdown.contains("Missing current input"));
            assert!(markdown.contains(warning), "{markdown}");

            for (remove_resolved, migrate_legacy_identities) in [(true, false), (false, true)] {
                let update = build_baseline_update_remove_resolved(BaselineUpdateInput {
                    baseline_path: "baseline.json".to_string(),
                    current_gate_decision_path: "current.json".to_string(),
                    baseline_json: baseline.clone(),
                    current_gate_decision_json: current.to_string(),
                    remove_resolved,
                    migrate_legacy_identities,
                });
                assert!(matches!(update, Err(error) if error.contains("without stable identity")));
            }
        }
    }
    Ok(())
}

#[test]
fn baseline_delta_reports_all_primary_buckets() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "kind": "gate_baseline",
          "entries": [
            {
              "identity": {"seam_id": "same"},
              "path": "src/same.rs",
              "line": 1,
              "static_class": "weakly_gripped",
              "decision": "advisory",
              "evidence": {"missing_discriminator": "same == 1"}
            },
            {
              "identity": {"seam_id": "gone"},
              "path": "src/gone.rs",
              "line": 2,
              "static_class": "weakly_gripped",
              "decision": "advisory"
            },
            {
              "identity": {},
              "decision": "advisory"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "analysis_scope": {"scope": "diff_scoped_changed_files", "changed_production_files": ["src/gone.rs"], "cap_omitted_seams": 0, "omitted_by_policy": 0},
          "decisions": [
            {
              "decision": "advisory",
              "id": "ripr-gate-same",
              "seam_id": "same",
              "source_id": "ripr-review-same",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/same.rs", "line": 1},
              "evidence": {"missing_discriminator": "same == 1", "suppressed": false, "configured_off": false}
            },
            {
              "decision": "blocking",
              "id": "ripr-gate-new",
              "seam_id": "new",
              "source_id": "ripr-review-new",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/new.rs", "line": 4},
              "evidence": {"missing_discriminator": "new == 4", "assertion_shape": "assert_eq!(new(), 4)", "recommended_test": "tests/new.rs::boundary", "suppressed": false, "configured_off": false}
            },
            {
              "decision": "acknowledged",
              "id": "ripr-gate-ack",
              "seam_id": "ack",
              "source_id": "ripr-review-ack",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/ack.rs", "line": 5},
              "gate_reason": "policy-eligible gap acknowledged by ripr-waive",
              "evidence": {"suppressed": false, "configured_off": false}
            },
            {
              "decision": "suppressed",
              "id": "ripr-gate-suppressed",
              "seam_id": "suppressed",
              "source_id": "ripr-review-suppressed",
              "static_class": "weakly_gripped",
              "severity": "off",
              "placement": {"path": "src/suppressed.rs", "line": 6},
              "evidence": {"suppressed": true, "configured_off": true}
            }
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: ".ripr/gate-baseline.json".to_string(),
        current_gate_decision_path: "target/ripr/reports/gate-decision.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 1"));
    assert!(rendered.contains("\"resolved\": 1"));
    assert!(rendered.contains("\"new_policy_eligible\": 1"));
    assert!(rendered.contains("\"acknowledged\": 1"));
    assert!(rendered.contains("\"suppressed\": 1"));
    assert!(rendered.contains("\"invalid_baseline_entry\": 1"));
    assert!(rendered.contains("\"matched_by\": \"seam_id\""));
    assert!(rendered.contains("\"verify_command\""));

    let markdown = render_baseline_delta_markdown(&report);
    assert!(markdown.contains("| New policy-eligible | 1 |"));
    assert!(markdown.contains("Top new policy-eligible gaps:"));
    assert!(markdown.contains("Missing: new == 4"));
    assert!(markdown.contains("Resolved baseline entries:"));
    Ok(())
}

#[test]
fn baseline_delta_matches_by_fallback_and_warns() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {"fallback": "src/fallback.rs:7:weakly_gripped"},
              "path": "src/fallback.rs",
              "line": 7,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/fallback.rs", "line": 7},
              "evidence": {}
            }
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 1"));
    assert!(rendered.contains("\"matched_by\": \"fallback\""));
    assert!(rendered.contains("matched current evidence by fallback"));
    Ok(())
}

#[test]
fn baseline_delta_matches_by_canonical_gap_id_across_line_movement() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {
                "canonical_gap_id": "pricing::discount::threshold_equality",
                "seam_id": "old-seam"
              },
              "path": "src/pricing.rs",
              "line": 10,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {
              "decision": "advisory",
              "seam_id": "new-seam-after-refactor",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/pricing.rs", "line": 88},
              "evidence_record": {
                "canonical_gap_id": "pricing::discount::threshold_equality"
              },
              "evidence": {"missing_discriminator": "amount == threshold"}
            }
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 1"));
    assert!(rendered.contains("\"matched_by\": \"canonical_gap_id\""));
    assert!(rendered.contains("\"seam_id\": \"new-seam-after-refactor\""));
    assert!(!rendered.contains("\"resolved\": 1"));
    Ok(())
}

#[test]
fn baseline_delta_uses_unique_seam_after_shared_canonical_gap_is_ambiguous() -> Result<(), String> {
    let baseline = r#"{"schema_version":"0.1","entries":[
          {"identity":{"canonical_gap_id":"gap:shared","seam_id":"seam:a"}},
          {"identity":{"canonical_gap_id":"gap:shared","seam_id":"seam:b"}}
        ]}"#;
    let current = r#"{"schema_version":"0.1","decisions":[
          {"decision":"advisory","canonical_gap_id":"gap:shared","seam_id":"seam:a","static_class":"weakly_gripped","placement":{"path":"src/a.rs","line":1}},
          {"decision":"advisory","canonical_gap_id":"gap:shared","seam_id":"seam:b","static_class":"weakly_gripped","placement":{"path":"src/b.rs","line":2}}
        ]}"#;
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 2"));
    assert!(rendered.contains("\"stale_baseline_entry\": 0"));
    assert!(rendered.contains("\"resolved\": 0"));
    assert!(rendered.contains("\"new_policy_eligible\": 0"));
    assert!(rendered.contains("\"matched_by\": \"seam_id\""));
    Ok(())
}

#[test]
fn baseline_delta_marks_ambiguous_fallback_as_stale() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {"fallback": "src/ambiguous.rs:7:weakly_gripped"},
              "path": "src/ambiguous.rs",
              "line": 7,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/ambiguous.rs", "line": 7},
              "evidence": {}
            },
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/ambiguous.rs", "line": 7},
              "evidence": {}
            }
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"stale_baseline_entry\": 1"));
    assert!(rendered.contains("matched 2 current decisions by fallback"));
    Ok(())
}

#[test]
fn baseline_delta_reports_missing_current_input() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {"identity": {"seam_id": "same"}, "path": "src/same.rs", "line": 1}
          ]
        }"#;
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "missing.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Err("read missing.json failed: not found".to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"missing_current_input\": 1"));
    assert!(rendered.contains("required current gate-decision input missing.json is invalid"));
    Ok(())
}

#[test]
fn baseline_delta_treats_non_object_review_metadata_as_absent() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {"seam_id": "legacy"},
              "path": "src/legacy.rs",
              "line": 7,
              "review": "legacy-freeform-note"
            }
          ]
        }"#;
    let current = r#"{"schema_version": "0.1", "decisions": [], "analysis_scope": {"scope": "diff_scoped_changed_files", "changed_production_files": ["src/legacy.rs"], "cap_omitted_seams": 0, "omitted_by_policy": 0}}"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"resolved\": 1"));
    assert!(rendered.contains("\"review\": null"));
    Ok(())
}

#[test]
fn baseline_delta_reports_input_shape_errors() -> Result<(), String> {
    let valid_baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {"identity": {"seam_id": "same"}, "path": "src/same.rs", "line": 1}
          ]
        }"#;
    let valid_current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {"decision": "advisory", "seam_id": "same", "evidence": {}}
          ]
        }"#;

    for (baseline_json, current_json, expected) in [
        (
            Err("read baseline.json failed: not found".to_string()),
            Ok(valid_current.to_string()),
            "required baseline input baseline.json is invalid",
        ),
        (
            Ok("{".to_string()),
            Ok(valid_current.to_string()),
            "required baseline input baseline.json is invalid",
        ),
        (
            Ok(r#"{"schema_version":"9","entries":[]}"#.to_string()),
            Ok(valid_current.to_string()),
            "unsupported schema_version",
        ),
        (
            Ok(r#"{"schema_version":"0.1"}"#.to_string()),
            Ok(valid_current.to_string()),
            "missing entries or decisions array",
        ),
        (
            Ok(valid_baseline.to_string()),
            Ok("{".to_string()),
            "required current gate-decision input current.json is invalid",
        ),
        (
            Ok(valid_baseline.to_string()),
            Ok(r#"{"schema_version":"9","decisions":[]}"#.to_string()),
            "current gate-decision input current.json has unsupported schema_version",
        ),
        (
            Ok(valid_baseline.to_string()),
            Ok(r#"{"schema_version":"0.1"}"#.to_string()),
            "current gate-decision input current.json is missing decisions array",
        ),
        (
            Ok(valid_baseline.to_string()),
            Ok(r#"{"schema_version":"0.1","decisions":[],"status":42}"#.to_string()),
            "current gate-decision input current.json has malformed status",
        ),
        (
            Ok(valid_baseline.to_string()),
            Ok(r#"{"schema_version":"0.1","decisions":[],"status":"  "}"#.to_string()),
            "current gate-decision input current.json has malformed status",
        ),
        (
            Ok(valid_baseline.to_string()),
            Ok(r#"{"schema_version":"0.1","decisions":[],"status":"error"}"#.to_string()),
            "current gate-decision input current.json has unknown status",
        ),
    ] {
        let report = build_baseline_delta_report(BaselineDeltaInput {
            root: ".".to_string(),
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "current.json".to_string(),
            baseline_json,
            current_gate_decision_json: current_json,
        });
        let rendered = render_baseline_delta_json(&report)?;
        assert!(rendered.contains(expected), "{rendered}");
        assert!(rendered.contains("\"missing_current_input\""), "{rendered}");
    }

    Ok(())
}

#[test]
fn baseline_delta_matches_identity_methods_and_matched_states() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {"identity": {"source_id": "source-match"}, "path": "src/source.rs", "line": 1},
            {"identity": {"id": "id-match"}, "path": "src/id.rs", "line": 2},
            {"identity": {"dedupe_key": "dedupe-match"}, "path": "src/dedupe.rs", "line": 3},
            {"identity": {"seam_id": "ack-match"}, "path": "src/ack.rs", "line": 4},
            {"identity": {"seam_id": "suppressed-match"}, "path": "src/suppressed.rs", "line": 5},
            {"identity": {"seam_id": "unknown-decision"}, "path": "src/unknown.rs", "line": 6},
            {"identity": {"seam_id": "duplicate"}, "path": "src/dup_a.rs", "line": 7},
            {"identity": {"seam_id": "duplicate"}, "path": "src/dup_b.rs", "line": 8}
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {"decision": "advisory", "source_id": "source-match", "evidence": {}},
            {"decision": "advisory", "id": "id-match", "evidence": {}},
            {"decision": "advisory", "dedupe_key": "dedupe-match", "evidence": {}},
            {"decision": "acknowledged", "seam_id": "ack-match", "gate_reason": "waived by ripr-waive", "evidence": {}},
            {"decision": "not_applicable", "seam_id": "suppressed-match", "gate_reason": "configured off", "evidence": {"configured_off": true}},
            {"seam_id": "unknown-decision", "evidence": {}},
            {"decision": "advisory", "seam_id": "duplicate", "evidence": {}},
            {"decision": "advisory", "source_id": "new-source", "evidence": {}}
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"matched_by\": \"source_id\""));
    assert!(rendered.contains("\"matched_by\": \"id\""));
    assert!(rendered.contains("\"matched_by\": \"dedupe_key\""));
    assert!(rendered.contains("\"decision\": \"unknown\""));
    assert!(rendered.contains("\"acknowledged\": 1"));
    assert!(rendered.contains("\"suppressed\": 1"));
    assert!(rendered.contains("\"stale_baseline_entry\": 1"));
    assert!(rendered.contains("\"new_policy_eligible\": 1"));
    assert!(rendered.contains("already joined by another baseline entry"));
    assert!(rendered.contains("waived by ripr-waive"));
    assert!(rendered.contains("configured off"));
    Ok(())
}

#[test]
fn baseline_delta_markdown_renders_headline_variants() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {"identity": {"seam_id": "line-only"}, "path": "src/line.rs", "line": 3},
            {"identity": {"seam_id": "class-only"}, "path": "src/class.rs", "static_class": "weakly_gripped"},
            {"identity": {"seam_id": "path-only"}, "path": "src/path.rs"},
            {"identity": {"seam_id": "identity-only"}}
          ]
        }"#;
    let current = r#"{"schema_version": "0.1", "decisions": [], "analysis_scope": {"scope": "diff_scoped_changed_files", "changed_production_files": ["src/line.rs", "src/class.rs", "src/path.rs"], "cap_omitted_seams": 0, "omitted_by_policy": 0}}"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let markdown = render_baseline_delta_markdown(&report);
    assert!(markdown.contains("- src/line.rs:3"));
    assert!(markdown.contains("- src/class.rs weakly_gripped"));
    assert!(markdown.contains("- src/path.rs"));
    // A pathless entry cannot be placed inside the analyzed scope, so it
    // is `not_evaluated` (stale), never resolved (issue #9301 F2).
    let json: Value = serde_json::from_str(&render_baseline_delta_json(&report)?)
        .map_err(|err| err.to_string())?;
    assert_eq!(json["delta"]["resolved"], 3, "{json}");
    assert_eq!(json["delta"]["stale_baseline_entry"], 1, "{json}");
    let pathless = json["items"].as_array().and_then(|items| {
        items
            .iter()
            .find(|item| item["bucket"] == "stale_baseline_entry")
    });
    assert_eq!(
        pathless.map(|i| i["evaluation"].clone()),
        Some(json!("not_evaluated"))
    );
    assert!(markdown.contains("Not evaluated by the current analysis (1 total):"));
    assert!(!markdown.contains("Resolved baseline entries:\n- identity-only"));
    Ok(())
}

#[test]
fn baseline_delta_matches_mixed_fixture_contract() -> Result<(), String> {
    let repo_root = repo_root()?;
    let fixture = repo_root.join("fixtures/boundary_gap/expected/baseline-debt-delta/mixed");
    let baseline_path = fixture.join("baseline.json");
    let current_path = fixture.join("current-gate-decision.json");
    let expected_json_path = fixture.join("baseline-debt-delta.json");
    let expected_md_path = fixture.join("baseline-debt-delta.md");
    let baseline_text = read_file(&baseline_path)?;
    let current_text = read_file(&current_path)?;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: fixture_path(&repo_root, &baseline_path),
        current_gate_decision_path: fixture_path(&repo_root, &current_path),
        baseline_json: Ok(baseline_text),
        current_gate_decision_json: Ok(current_text),
    });
    let rendered_json = render_baseline_delta_json(&report)?;
    let rendered_md = render_baseline_delta_markdown(&report);
    if crate::testing::rebless::fixture_rebless_enabled() {
        std::fs::write(&expected_json_path, &rendered_json).map_err(|err| err.to_string())?;
        std::fs::write(&expected_md_path, &rendered_md).map_err(|err| err.to_string())?;
        return Ok(());
    }
    assert_eq!(rendered_json, read_file(&expected_json_path)?.trim_end());
    assert_eq!(rendered_md, read_file(&expected_md_path)?);
    Ok(())
}

#[test]
fn baseline_delta_treats_diverged_canonical_behind_shared_fallback_as_stale() -> Result<(), String>
{
    // Issue #1964, fixture 1: same path/line/class, but the canonical gap
    // changed after a source edit. The stale fallback must not make the
    // genuinely new canonical gap look historical.
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {
                "canonical_gap_id": "pricing::discount::old_rule",
                "fallback": "src/pricing.rs:88:weakly_gripped"
              },
              "path": "src/pricing.rs",
              "line": 88,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "root": ".",
          "decisions": [
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/pricing.rs", "line": 88},
              "evidence_record": {
                "canonical_gap_id": "pricing::discount::new_rule"
              },
              "evidence": {"missing_discriminator": "amount > threshold"}
            }
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(
        rendered.contains("\"stale_baseline_entry\": 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"new_policy_eligible\": 1"),
        "{rendered}"
    );
    assert!(rendered.contains("\"still_present\": 0"), "{rendered}");
    assert!(
        rendered.contains("\"legacy_fallback_match\": 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"baseline_match_kind\": \"legacy_path_line_class\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"stale_baseline_warning\": true"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"matched_legacy_identity\": \"src/pricing.rs:88:weakly_gripped\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"canonical_replacement_candidate\": \"pricing::discount::new_rule\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("canonical identity diverged"),
        "{rendered}"
    );
    assert!(
        rendered.contains("pricing::discount::old_rule -> pricing::discount::new_rule"),
        "{rendered}"
    );
    let markdown = render_baseline_delta_markdown(&report);
    assert!(
        markdown.contains("Legacy fallback matches (1 total):"),
        "{markdown}"
    );
    assert!(
        markdown.contains("Legacy identity: src/pricing.rs:88:weakly_gripped"),
        "{markdown}"
    );
    assert!(
        markdown.contains("Canonical replacement candidate: pricing::discount::new_rule"),
        "{markdown}"
    );
    assert!(
        markdown.contains("then run `ripr baseline update --migrate-legacy-identities`"),
        "{markdown}"
    );
    Ok(())
}

#[test]
fn baseline_delta_discloses_pure_legacy_match_with_replacement_candidate() -> Result<(), String> {
    // Issue #1964, fixture 4: the reviewed entry carries no canonical
    // identity at all, but the current candidate does. The match is
    // preserved (compatibility window) and impossible to miss: match kind,
    // warning flag, retained legacy identity, retained replacement.
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {"fallback": "src/legacy.rs:7:weakly_gripped"},
              "path": "src/legacy.rs",
              "line": 7,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "root": ".",
          "decisions": [
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/legacy.rs", "line": 7},
              "evidence_record": {"canonical_gap_id": "legacy::gap::seven"},
              "evidence": {}
            }
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 1"), "{rendered}");
    assert!(
        rendered.contains("\"legacy_fallback_match\": 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"baseline_match_kind\": \"legacy_path_line_class\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"stale_baseline_warning\": true"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"matched_legacy_identity\": \"src/legacy.rs:7:weakly_gripped\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"canonical_replacement_candidate\": \"legacy::gap::seven\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("matched current evidence by fallback"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn baseline_delta_refuses_cross_root_fallback_join_as_stale() -> Result<(), String> {
    // Issue #1964, fixture 5: a legacy baseline recorded for another
    // repository must not launder its history into this repo's delta. The
    // reviewed entry goes stale and the current gap stays new.
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {"fallback": "src/foreign.rs:7:weakly_gripped"},
              "path": "src/foreign.rs",
              "line": 7,
              "static_class": "weakly_gripped",
              "root": "/other/repo"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "root": ".",
          "decisions": [
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/foreign.rs", "line": 7},
              "evidence": {}
            }
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(
        rendered.contains("\"stale_baseline_entry\": 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"new_policy_eligible\": 1"),
        "{rendered}"
    );
    assert!(rendered.contains("\"still_present\": 0"), "{rendered}");
    assert!(rendered.contains("another repository root"), "{rendered}");
    assert!(rendered.contains("/other/repo -> ."), "{rendered}");
    Ok(())
}

#[test]
fn baseline_delta_keeps_same_root_fallback_match_comparable() -> Result<(), String> {
    // Same-root entries (and pre-root-preservation entries without a root)
    // stay comparable: the foreign-root refusal only fires on an explicit
    // mismatch.
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {"fallback": "src/a.rs:1:weakly_gripped"},
              "path": "src/a.rs",
              "line": 1,
              "static_class": "weakly_gripped",
              "root": "."
            },
            {
              "identity": {"fallback": "src/b.rs:2:weakly_gripped"},
              "path": "src/b.rs",
              "line": 2,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "root": ".",
          "decisions": [
            {"decision": "advisory", "static_class": "weakly_gripped", "placement": {"path": "src/a.rs", "line": 1}, "evidence": {}},
            {"decision": "advisory", "static_class": "weakly_gripped", "placement": {"path": "src/b.rs", "line": 2}, "evidence": {}}
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 2"), "{rendered}");
    assert!(
        rendered.contains("\"stale_baseline_entry\": 0"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"legacy_fallback_match\": 2"),
        "{rendered}"
    );
    assert!(!rendered.contains("another repository root"), "{rendered}");
    Ok(())
}

#[test]
fn baseline_delta_marks_ambiguous_fallback_with_retained_legacy_identity() -> Result<(), String> {
    // Issue #1964, fixture 3: two gaps on one line with the same class.
    // No single replacement candidate exists, but the legacy identity is
    // retained and the match stays visible.
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {"fallback": "src/ambiguous.rs:7:weakly_gripped"},
              "path": "src/ambiguous.rs",
              "line": 7,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {"decision": "advisory", "static_class": "weakly_gripped", "placement": {"path": "src/ambiguous.rs", "line": 7}, "evidence": {}},
            {"decision": "advisory", "static_class": "weakly_gripped", "placement": {"path": "src/ambiguous.rs", "line": 7}, "evidence": {}}
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(
        rendered.contains("\"stale_baseline_entry\": 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("matched 2 current decisions by fallback"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"baseline_match_kind\": \"legacy_path_line_class\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"stale_baseline_warning\": true"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"matched_legacy_identity\": \"src/ambiguous.rs:7:weakly_gripped\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"canonical_replacement_candidate\": null"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn baseline_delta_canonical_match_carries_no_legacy_disclosure() -> Result<(), String> {
    // Canonical authority must render exactly as before the disclosure
    // existed: no match-kind key, no warning flag, no legacy fields.
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {"canonical_gap_id": "gap::stable"},
              "path": "src/moved.rs",
              "line": 10,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {
              "decision": "advisory",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/moved.rs", "line": 44},
              "evidence_record": {"canonical_gap_id": "gap::stable"},
              "evidence": {}
            }
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 1"), "{rendered}");
    assert!(
        rendered.contains("\"legacy_fallback_match\": 0"),
        "{rendered}"
    );
    assert!(!rendered.contains("baseline_match_kind"), "{rendered}");
    assert!(!rendered.contains("stale_baseline_warning"), "{rendered}");
    assert!(!rendered.contains("matched_legacy_identity"), "{rendered}");
    assert!(
        !rendered.contains("canonical_replacement_candidate"),
        "{rendered}"
    );
    let markdown = render_baseline_delta_markdown(&report);
    assert!(!markdown.contains("Legacy fallback matches"), "{markdown}");
    Ok(())
}

#[test]
fn baseline_delta_treats_equivalent_root_spellings_as_same_repository() -> Result<(), String> {
    // Issue #1964, review: `.`, `./`, and `.\\` name the same checkout
    // after normalization, so the cross-root refusal must not fire on
    // spelling alone.
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {"fallback": "src/a.rs:1:weakly_gripped"},
              "path": "src/a.rs",
              "line": 1,
              "static_class": "weakly_gripped",
              "root": "./"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "root": ".",
          "decisions": [
            {"decision": "advisory", "static_class": "weakly_gripped", "placement": {"path": "src/a.rs", "line": 1}, "evidence": {}}
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 1"), "{rendered}");
    assert!(
        rendered.contains("\"stale_baseline_entry\": 0"),
        "{rendered}"
    );
    assert!(!rendered.contains("another repository root"), "{rendered}");
    Ok(())
}

#[test]
fn baseline_delta_warns_on_already_joined_fallback_match() -> Result<(), String> {
    // Issue #1964, review: the second entry sharing one fallback identity
    // is counted as a legacy match AND warned, so warning consumers see
    // the same compatibility events the counter reports.
    let baseline = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {"fallback": "src/dup.rs:7:weakly_gripped"},
              "path": "src/dup_a.rs",
              "line": 7,
              "static_class": "weakly_gripped"
            },
            {
              "identity": {"fallback": "src/dup.rs:7:weakly_gripped"},
              "path": "src/dup_b.rs",
              "line": 8,
              "static_class": "weakly_gripped"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [
            {"decision": "advisory", "static_class": "weakly_gripped", "placement": {"path": "src/dup.rs", "line": 7}, "evidence": {}}
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 1"), "{rendered}");
    assert!(
        rendered.contains("\"stale_baseline_entry\": 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"legacy_fallback_match\": 2"),
        "{rendered}"
    );
    assert!(
        rendered.contains("also matched an already joined current decision by fallback"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"baseline_match_kind\": \"legacy_path_line_class\""),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn baseline_delta_markdown_lists_every_legacy_match() -> Result<(), String> {
    // Issue #1964, review: the human compatibility section is exhaustive.
    // Twelve legacy joins list twelve headlines, not ten plus silence.
    let mut entries = Vec::new();
    let mut decisions = Vec::new();
    for index in 0..12 {
        entries.push(format!(
            "{{\"identity\": {{\"fallback\": \"src/legacy{index}.rs:7:weakly_gripped\"}}, \"path\": \"src/legacy{index}.rs\", \"line\": 7, \"static_class\": \"weakly_gripped\"}}"
        ));
        decisions.push(format!(
            "{{\"decision\": \"advisory\", \"static_class\": \"weakly_gripped\", \"placement\": {{\"path\": \"src/legacy{index}.rs\", \"line\": 7}}, \"evidence\": {{}}}}"
        ));
    }
    let baseline = format!(
        "{{\"schema_version\": \"0.1\", \"entries\": [{}]}}",
        entries.join(",")
    );
    let current = format!(
        "{{\"schema_version\": \"0.1\", \"decisions\": [{}]}}",
        decisions.join(",")
    );

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline),
        current_gate_decision_json: Ok(current),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 12"), "{rendered}");
    assert!(
        rendered.contains("\"legacy_fallback_match\": 12"),
        "{rendered}"
    );
    let markdown = render_baseline_delta_markdown(&report);
    assert!(
        markdown.contains("Legacy fallback matches (12 total):"),
        "{markdown}"
    );
    // None of these has a canonical replacement, so the migration keeps them
    // as they are and must not be named as the next step.
    assert!(
        !markdown.contains("run `ripr baseline update --migrate-legacy-identities`"),
        "{markdown}"
    );
    assert_eq!(
        markdown
            .matches("ripr baseline create --from <current gate-decision> --force")
            .count(),
        12,
        "{markdown}"
    );
    for index in 0..12 {
        assert!(
            markdown.contains(&format!("src/legacy{index}.rs:7")),
            "{markdown}"
        );
    }
    Ok(())
}

#[test]
fn baseline_delta_propagates_current_run_limitations() -> Result<(), String> {
    // Issue #6257: a current side disclosing a limited run must surface
    // verbatim in the delta, in the shared vocabulary positions the
    // zero-status partial-denominator guard (#5251/#6095) reads. The
    // guard's own predicates are the oracle: no reimplemented matching.
    // Shape note: production gate decisions carry no limitation
    // envelope (a limited input is refused as config_error), so this
    // decisions-plus-envelope document is hand-supplied; the
    // production-live disclosure is the propagated gate status below.
    let baseline = r#"{"schema_version": "0.1", "entries": []}"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [],
          "analysis_scope": {
            "scope": "diff",
            "run_status": "limited_partial_scope",
            "basis": "partial_diff_budget",
            "downstream_consumable": false
          },
          "run_limitations": [
            {
              "category": "limited_findings_bound",
              "run_status": "limited_findings_bound",
              "basis": "check_findings_bytes",
              "downstream_consumable": false,
              "message": "findings prefix rendered",
              "repair_route": "analysis/check-findings-bytes"
            }
          ],
          "analysis_outcome": {
            "analysis_complete": false,
            "outcome": {"kind": "diff_scope_oversized"}
          }
        }"#;
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    let value: Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("parse self-produced delta: {err}"))?;
    assert!(
        crate::output::gate::discloses_limited_partial_scope(&value),
        "{rendered}"
    );
    assert!(
        crate::output::gate::discloses_limited_findings_bound(&value),
        "{rendered}"
    );
    assert!(
        crate::output::gate::discloses_incomplete_analysis_outcome(&value),
        "{rendered}"
    );
    assert_eq!(
        value["analysis_scope"]["run_status"],
        "limited_partial_scope"
    );
    assert_eq!(
        value["run_limitations"][0]["run_status"],
        "limited_findings_bound"
    );
    assert_eq!(value["analysis_outcome"]["analysis_complete"], false);
    let markdown = render_baseline_delta_markdown(&report);
    assert!(markdown.contains("limited_partial_scope"), "{markdown}");
    assert!(markdown.contains("limited_findings_bound"), "{markdown}");
    assert!(markdown.contains("diff_scope_oversized"), "{markdown}");
    Ok(())
}

#[test]
fn baseline_delta_markdown_renders_document_complete_line_only_when_bounded() {
    // #9010: the propagated bounded-document disclosure is visible in the
    // human surface; the unbounded control carries no such line.
    let render = |outcome: &str| {
        let current = format!(
            r#"{{"schema_version": "0.1", "decisions": [], "analysis_outcome": {outcome}}}"#
        );
        render_baseline_delta_markdown(&build_baseline_delta_report(BaselineDeltaInput {
            root: ".".to_string(),
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "current.json".to_string(),
            baseline_json: Ok(r#"{"schema_version": "0.1", "entries": []}"#.to_string()),
            current_gate_decision_json: Ok(current),
        }))
    };
    let bounded = render(
        r#"{"analysis_complete": true, "document_complete": false, "outcome": {"kind": "complete_with_findings"}}"#,
    );
    assert!(bounded.contains("Analysis complete: `true`"), "{bounded}");
    assert!(bounded.contains("Document complete: `false`"), "{bounded}");
    let control =
        render(r#"{"analysis_complete": true, "outcome": {"kind": "complete_with_findings"}}"#);
    assert!(!control.contains("Document complete"), "{control}");
}

#[test]
fn baseline_delta_markdown_discloses_in_tree_only_workspace_inputs() {
    // #10166: a gate decision admitted on in-tree inputs only carries
    // `workspace_inputs_compared` in its scope; the delta shows it in the human
    // surface (the JSON propagates the scope verbatim). The same-machine route
    // carries no such line.
    let render = |extra: &str| {
        let current = format!(
            r#"{{"schema_version": "0.1", "decisions": [], "analysis_scope": {{"scope": "rust_workspace_complete", "run_status": "complete"{extra}}}}}"#
        );
        render_baseline_delta_markdown(&build_baseline_delta_report(BaselineDeltaInput {
            root: ".".to_string(),
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "current.json".to_string(),
            baseline_json: Ok(r#"{"schema_version": "0.1", "entries": []}"#.to_string()),
            current_gate_decision_json: Ok(current),
        }))
    };
    let admitted = render(
        r#", "workspace_inputs_compared": "in_tree_only", "workspace_inputs_note": "Cargo setup outside the checkout was not compared.""#,
    );
    assert!(
        admitted.contains("Workspace inputs compared (propagated from the current run): `in_tree_only`. Cargo setup outside the checkout was not compared."),
        "{admitted}"
    );
    let control = render("");
    assert!(!control.contains("Workspace inputs compared"), "{control}");
}

#[test]
fn zero_status_withholds_achieved_over_self_produced_limited_delta() -> Result<(), String> {
    // Issue #6257: the existing #5251/#6095 guard becomes reachable on
    // self-produced deltas. An all-clear delta built from a limited
    // current run withholds `achieved`: the denominator is partial, so
    // the state is unknown, never achieved.
    let baseline = r#"{"schema_version": "0.1", "entries": []}"#;
    let current = r#"{
          "schema_version": "0.1",
          "decisions": [],
          "run_limitations": [
            {
              "category": "limited_findings_bound",
              "run_status": "limited_findings_bound",
              "basis": "check_findings_bytes",
              "downstream_consumable": false,
              "message": "findings prefix rendered",
              "repair_route": "analysis/check-findings-bytes"
            }
          ]
        }"#;
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 0"), "{rendered}");
    let status = crate::output::ripr_zero_status::build_ripr_zero_status_report(
        crate::output::ripr_zero_status::RiprZeroStatusInput {
            root: ".".to_string(),
            generated_at: "unix_ms:100000000".to_string(),
            baseline_path: None,
            delta_path: "delta.json".to_string(),
            gap_ledger_path: None,
            gate_path: None,
            pr_guidance_path: None,
            recommendation_calibration_path: None,
            baseline_json: None,
            delta_json: Ok(rendered),
            gap_ledger_json: None,
            gate_json: None,
            pr_guidance_json: None,
            recommendation_calibration_json: None,
        },
    );
    let status_rendered = crate::output::ripr_zero_status::render_ripr_zero_status_json(&status)?;
    let status_value: Value = serde_json::from_str(&status_rendered)
        .map_err(|err| format!("parse zero status: {err}"))?;
    assert_eq!(status_value["status"], "incomplete");
    assert_eq!(status_value["ripr_zero"]["state"], "unknown");
    assert!(
        status_rendered.contains("bounded denominator can never yield achieved"),
        "{status_rendered}"
    );
    Ok(())
}

/// #21195: a failed gate run has no `analysis_scope`, and the entries said to
/// regenerate it with a current build.
#[test]
fn a_failed_gate_run_is_the_reason_its_entries_were_not_judged() -> Result<(), String> {
    let baseline = r#"{"schema_version": "0.1", "subject": {"analyzer_version": "0.10.0"},
        "entries": [{"identity": {"canonical_gap_id": "gap:a"}, "path": "src/lib.rs"},
            {"identity": {"canonical_gap_id": "gap:b"}, "path": "src/lib.rs", "source": "whole_repo_check"}]}"#;
    for (status, failed) in [("config_error", true), ("advisory", false)] {
        let current = format!(
            r#"{{"schema_version": "0.1", "tool": "ripr", "status": "{status}", "decisions": [],
                "subject": {{"analyzer_version": "0.11.0"}}}}"#
        );
        let report = build_baseline_delta_report(BaselineDeltaInput {
            root: ".".to_string(),
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "current.json".to_string(),
            baseline_json: Ok(baseline.to_string()),
            current_gate_decision_json: Ok(current),
        });
        let markdown = render_baseline_delta_markdown(&report);
        assert_eq!(
            markdown
                .matches("Reason: the current gate run did not complete")
                .count(),
            if failed { 2 } else { 0 },
            "{markdown}"
        );
        assert!(!failed || !markdown.contains("current build"), "{markdown}");
        assert!(!render_baseline_delta_json(&report)?.contains("\"resolved\": 1"));
    }
    Ok(())
}

#[test]
fn baseline_delta_propagates_config_error_gate_status() -> Result<(), String> {
    // Issue #6257 review: the current side is gate-decision shaped, and
    // the gate refuses limited inputs as config_error with empty
    // decisions rather than carrying a limitation envelope. A delta
    // from a config_error evaluation must carry the status verbatim, or
    // its empty counts present a complete denominator. The current document
    // below mirrors render_gate_decision_json (status, config_errors,
    // decisions; no limitation fields): the production-live shape.
    let baseline = r#"{"schema_version": "0.1", "entries": []}"#;
    let current = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "status": "config_error",
          "mode": "ci",
          "root": ".",
          "decisions": [],
          "warnings": [],
          "config_errors": ["gate input check.json discloses a limited_partial_scope producer run"],
          "limits_note": "Advisory."
        }"#;
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 0"), "{rendered}");
    assert!(
        rendered.contains("\"current_gate_status\": \"config_error\""),
        "{rendered}"
    );
    let markdown = render_baseline_delta_markdown(&report);
    assert!(
        markdown.contains("Current gate status: `config_error`"),
        "{markdown}"
    );
    // Control: a successful evaluation echoes its status in JSON and
    // stays undisclosed in Markdown (failure-only human surface).
    let passing = current.replace("\"config_error\"", "\"advisory\"");
    let passing_report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(passing),
    });
    let passing_rendered = render_baseline_delta_json(&passing_report)?;
    assert!(
        passing_rendered.contains("\"current_gate_status\": \"advisory\""),
        "{passing_rendered}"
    );
    let passing_markdown = render_baseline_delta_markdown(&passing_report);
    assert!(
        !passing_markdown.contains("Current gate status:"),
        "{passing_markdown}"
    );
    Ok(())
}

#[test]
fn zero_status_withholds_achieved_over_config_error_gate_delta() -> Result<(), String> {
    // Issue #6257 review, end to end: a delta-only zero-status
    // invocation over a delta built from a config_error gate evaluation
    // withholds achieved. Without the propagated status the empty
    // counts would read all-clear.
    let baseline = r#"{"schema_version": "0.1", "entries": []}"#;
    let current = r#"{
          "schema_version": "0.1",
          "tool": "ripr",
          "status": "config_error",
          "mode": "ci",
          "root": ".",
          "decisions": [],
          "warnings": [],
          "config_errors": ["missing required PR guidance file"],
          "limits_note": "Advisory."
        }"#;
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"still_present\": 0"), "{rendered}");
    let status = crate::output::ripr_zero_status::build_ripr_zero_status_report(
        crate::output::ripr_zero_status::RiprZeroStatusInput {
            root: ".".to_string(),
            generated_at: "unix_ms:100000000".to_string(),
            baseline_path: None,
            delta_path: "delta.json".to_string(),
            gap_ledger_path: None,
            gate_path: None,
            pr_guidance_path: None,
            recommendation_calibration_path: None,
            baseline_json: None,
            delta_json: Ok(rendered),
            gap_ledger_json: None,
            gate_json: None,
            pr_guidance_json: None,
            recommendation_calibration_json: None,
        },
    );
    let status_rendered = crate::output::ripr_zero_status::render_ripr_zero_status_json(&status)?;
    let status_value: Value = serde_json::from_str(&status_rendered)
        .map_err(|err| format!("parse zero status: {err}"))?;
    assert_eq!(status_value["status"], "incomplete");
    assert_eq!(status_value["ripr_zero"]["state"], "unknown");
    assert!(
        status_rendered.contains("failed evaluation can never yield achieved"),
        "{status_rendered}"
    );
    Ok(())
}

#[test]
fn baseline_delta_omits_limitation_disclosure_for_complete_runs() -> Result<(), String> {
    // Issue #6257, happy path: a current side without limitation
    // disclosures yields a delta without the disclosure positions — no
    // new noise on complete runs.
    let baseline = r#"{"schema_version": "0.1", "entries": []}"#;
    let current = r#"{"schema_version": "0.1", "decisions": []}"#;
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(!rendered.contains("run_limitations"), "{rendered}");
    assert!(!rendered.contains("analysis_outcome"), "{rendered}");
    assert!(!rendered.contains("analysis_scope"), "{rendered}");
    let value: Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("parse self-produced delta: {err}"))?;
    assert!(!crate::output::gate::discloses_limited_partial_scope(
        &value
    ));
    assert!(!crate::output::gate::discloses_limited_findings_bound(
        &value
    ));
    assert!(!crate::output::gate::discloses_incomplete_analysis_outcome(
        &value
    ));
    let markdown = render_baseline_delta_markdown(&report);
    assert!(
        !markdown.contains("propagated from the current run"),
        "{markdown}"
    );
    assert!(!markdown.contains("Analysis complete:"), "{markdown}");
    Ok(())
}

#[test]
fn baseline_delta_discloses_analyzer_version_identity_discontinuity_as_stale() -> Result<(), String>
{
    // Issue #7421 exact repro shape: a baseline written by a build that
    // predated subject.analyzer_version persistence (the pre-#7250
    // transition) diffed against current evidence from a different,
    // versioned build. The renamed seam identity finds no current match;
    // the old behavior silently counted it `resolved` and zero status
    // read "achieved". The identity loss must be disclosed instead.
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "entries": [
            {
              "identity": {
                "canonical_gap_id": "gap:19fe16a568d1c87e",
                "seam_id": "98cec8f197508a31",
                "fallback": "src/lib.rs:10:activation_unknown"
              },
              "path": "src/lib.rs",
              "line": 10,
              "static_class": "activation_unknown",
              "decision": "advisory"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "subject": {
            "analyzer_version": "0.11.0+9c88b96acd0f51b91c246de419946ca8692f4f8b"
          },
          "decisions": [
            {
              "decision": "advisory",
              "canonical_gap_id": "gap:rust:src/lib.rs:shipping_cost:predicate_boundary:predicate:weight_grams==1_000",
              "seam_id": "98d24ff19753a56d",
              "static_class": "no_static_path",
              "placement": {"path": "src/lib.rs", "line": 10},
              "evidence": {}
            }
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("\"resolved\": 0"), "{rendered}");
    assert!(
        rendered.contains("\"stale_baseline_entry\": 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"bucket\": \"stale_baseline_entry\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"analyzer_version_discontinuity\""),
        "{rendered}"
    );
    assert!(
        rendered.contains("\"baseline_analyzer_version\": null"),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "\"current_analyzer_version\": \"0.11.0+9c88b96acd0f51b91c246de419946ca8692f4f8b\""
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains("stale identity discontinuity, not resolved debt"),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "baseline `none recorded` -> current `0.11.0+9c88b96acd0f51b91c246de419946ca8692f4f8b`"
        ),
        "{rendered}"
    );
    let markdown = render_baseline_delta_markdown(&report);
    assert!(
        markdown.contains("Analyzer-version identity discontinuities (1 total):"),
        "{markdown}"
    );
    assert!(
        markdown.contains("Baseline build: none recorded"),
        "{markdown}"
    );
    assert!(
        markdown.contains("Current build: 0.11.0+9c88b96acd0f51b91c246de419946ca8692f4f8b"),
        "{markdown}"
    );
    assert!(
        markdown.contains("re-create the baseline with the current build"),
        "{markdown}"
    );
    Ok(())
}

#[test]
fn baseline_delta_discloses_version_crossing_when_both_sides_recorded() -> Result<(), String> {
    // Issue #7421: once baselines persist their producing build, a
    // recorded version mismatch is disclosed with both versions — and a
    // canonical identity that persisted across the upgrade still joins
    // normally, so the disclosure never over-reaches into successful
    // matches.
    let baseline = r#"{
          "schema_version": "0.1",
          "subject": {
            "analyzer_version": "0.11.0+a079b4d61983f4f199cd1895af581a3495847093"
          },
          "entries": [
            {
              "identity": {
                "canonical_gap_id": "gap:surviving",
                "seam_id": "old-seam"
              },
              "path": "src/kept.rs",
              "line": 2,
              "static_class": "weakly_gripped",
              "decision": "advisory"
            },
            {
              "identity": {
                "canonical_gap_id": "gap:renamed",
                "seam_id": "old-renamed-seam"
              },
              "path": "src/renamed.rs",
              "line": 5,
              "static_class": "activation_unknown",
              "decision": "advisory"
            }
          ]
        }"#;
    let current = r#"{
          "schema_version": "0.1",
          "subject": {
            "analyzer_version": "0.11.0+9c88b96acd0f51b91c246de419946ca8692f4f8b"
          },
          "decisions": [
            {
              "decision": "advisory",
              "canonical_gap_id": "gap:surviving",
              "seam_id": "new-seam",
              "static_class": "weakly_gripped",
              "placement": {"path": "src/kept.rs", "line": 2},
              "evidence": {}
            }
          ]
        }"#;

    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    // The surviving canonical id still joins across the version boundary.
    assert!(rendered.contains("\"still_present\": 1"), "{rendered}");
    assert!(rendered.contains("\"resolved\": 0"), "{rendered}");
    assert!(
        rendered.contains("\"stale_baseline_entry\": 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "\"baseline_analyzer_version\": \"0.11.0+a079b4d61983f4f199cd1895af581a3495847093\""
        ),
        "{rendered}"
    );
    assert!(!rendered.contains("baseline_match_kind"), "{rendered}");
    Ok(())
}

#[test]
fn baseline_delta_keeps_same_or_unversioned_builds_resolved() -> Result<(), String> {
    // Issue #7421 control: without evidence that the producing build
    // changed — both sides unversioned (the old-vs-old world) or both
    // sides recording the same build — an absent baseline identity stays
    // `resolved`. The discontinuity disclosure fires only across a
    // provable build boundary.
    let baseline_body = r#"{
          "schema_version": "0.1",
          "entries": [
            {
              "identity": {"canonical_gap_id": "gap:fixed"},
              "path": "src/fixed.rs",
              "line": 3,
              "static_class": "weakly_gripped",
              "decision": "advisory"
            }
          ]
        }"#;
    let baseline_with_version = baseline_body.replace(
        "\"entries\":",
        "\"subject\": {\"analyzer_version\": \"0.11.0+same\"},\n  \"entries\":",
    );
    assert!(baseline_with_version.contains("0.11.0+same"));
    let unversioned_current = r#"{
          "schema_version": "0.1",
          "analysis_scope": {"scope": "diff_scoped_changed_files", "changed_production_files": ["src/fixed.rs"], "cap_omitted_seams": 0, "omitted_by_policy": 0},
          "decisions": []
        }"#;
    let versioned_current = r#"{
          "schema_version": "0.1",
          "subject": {"analyzer_version": "0.11.0+same"},
          "analysis_scope": {"scope": "diff_scoped_changed_files", "changed_production_files": ["src/fixed.rs"], "cap_omitted_seams": 0, "omitted_by_policy": 0},
          "decisions": []
        }"#;

    let unversioned_report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline_body.to_string()),
        current_gate_decision_json: Ok(unversioned_current.to_string()),
    });
    let rendered = render_baseline_delta_json(&unversioned_report)?;
    assert!(rendered.contains("\"resolved\": 1"), "{rendered}");
    assert!(
        rendered.contains("\"stale_baseline_entry\": 0"),
        "{rendered}"
    );
    assert!(
        !rendered.contains("analyzer_version_discontinuity"),
        "{rendered}"
    );

    let same_version_report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline_with_version.clone()),
        current_gate_decision_json: Ok(versioned_current.to_string()),
    });
    let rendered = render_baseline_delta_json(&same_version_report)?;
    assert!(rendered.contains("\"resolved\": 1"), "{rendered}");
    assert!(
        rendered.contains("\"stale_baseline_entry\": 0"),
        "{rendered}"
    );
    assert!(
        !rendered.contains("analyzer_version_discontinuity"),
        "{rendered}"
    );

    // The same baseline against a genuinely different recorded build is
    // disclosed, keeping this control honest.
    let other_version_current = versioned_current.replace("0.11.0+same", "0.11.0+other");
    let crossing_report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline_with_version),
        current_gate_decision_json: Ok(other_version_current),
    });
    let rendered = render_baseline_delta_json(&crossing_report)?;
    assert!(rendered.contains("\"resolved\": 0"), "{rendered}");
    assert!(
        rendered.contains("\"stale_baseline_entry\": 1"),
        "{rendered}"
    );
    Ok(())
}

fn scoped_gate_decision(changed_files: &[&str]) -> String {
    serde_json::json!({
        "schema_version": "0.1",
        "decisions": [],
        "analysis_scope": {
            "scope": "diff_scoped_changed_files",
            "run_status": "limited_diff_scope",
            "changed_files": changed_files,
            "changed_production_files": changed_files,
            "cap_omitted_seams": 0,
            "omitted_by_policy": 0,
        },
    })
    .to_string()
}

/// #14898: a diff-scoped current decision covering `src/g.rs` (so an
/// absent entry there could read as resolved) that withholds `owners`
/// and `seam_ids` by an owner opt-out.
fn opted_out_gate_decision(owner_opt_outs: Value) -> String {
    serde_json::json!({
        "schema_version": "0.1",
        "decisions": [],
        "analysis_scope": {
            "scope": "diff_scoped_changed_files",
            "run_status": "limited_diff_scope",
            "changed_files": ["src/g.rs"],
            "changed_production_files": ["src/g.rs"],
            "cap_omitted_seams": 0,
            "omitted_by_policy": 0,
            "owner_opt_outs": owner_opt_outs,
        },
    })
    .to_string()
}

/// Baseline entries in `src/g.rs`, one per `(seam_id, changed_owner)`.
fn owner_baseline(entries: &[(&str, Option<&str>)]) -> String {
    let entries: Vec<Value> = entries
        .iter()
        .enumerate()
        .map(|(line, (seam_id, owner))| {
            let mut entry = serde_json::json!({
                "identity": {"seam_id": seam_id, "canonical_gap_id": format!("gap:rust:{seam_id}")},
                "path": "src/g.rs",
                "line": line + 1,
                "static_class": "weakly_gripped",
                "decision": "advisory",
            });
            if let Some(owner) = owner {
                entry["changed_owner"] = Value::String((*owner).to_string());
            }
            entry
        })
        .collect();
    serde_json::json!({"schema_version": "0.1", "kind": "gate_baseline", "entries": entries})
        .to_string()
}

/// Bucket and markers of the delta item for each seam id.
fn owner_delta(
    baseline: &str,
    current: &str,
) -> Result<BTreeMap<String, (String, Value, Value)>, String> {
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered: Value = serde_json::from_str(&render_baseline_delta_json(&report)?)
        .map_err(|err| err.to_string())?;
    Ok(rendered["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some((
                item["identity"]["seam_id"].as_str()?.to_string(),
                (
                    item["bucket"].as_str()?.to_string(),
                    item["withheld_by"].clone(),
                    item["evaluation"].clone(),
                ),
            ))
        })
        .collect())
}

/// The seam ids `baseline update --remove-resolved` keeps.
fn owner_update_keeps(baseline: &str, current: &str) -> Result<BTreeSet<String>, String> {
    let report = crate::output::baseline_update::build_baseline_update_remove_resolved(
        crate::output::baseline_update::BaselineUpdateInput {
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "current.json".to_string(),
            baseline_json: baseline.to_string(),
            current_gate_decision_json: current.to_string(),
            remove_resolved: true,
            migrate_legacy_identities: false,
        },
    )?;
    let rendered: Value = serde_json::from_str(
        &crate::output::baseline_update::render_baseline_update_json(&report)?,
    )
    .map_err(|err| err.to_string())?;
    Ok(rendered["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["identity"]["seam_id"].as_str().map(String::from))
        .collect())
}

#[test]
fn spelled_and_empty_owners_are_kept_by_delta_and_update() -> Result<(), String> {
    // `spelled` names the withheld owner with `./` and a backslash;
    // `empty` records a blank changed_owner in the withheld owner's file,
    // which both consumers read as no owner. `plain` resolves.
    let baseline = owner_baseline(&[
        ("spelled", Some(".\\src\\g.rs::skipped")),
        ("spelled_suffixed", Some("./src\\g.rs::twin#L3")),
        ("empty", Some("  ")),
        ("plain", Some("src/g.rs::fixed")),
        ("other_file", Some("src/h.rs::skipped")),
    ]);
    let current = opted_out_gate_decision(serde_json::json!({
        "withheld": 1,
        "reason": "owner_mutants_skip",
        "seam_ids": ["fresh0001"],
        "owners": ["src/g.rs::skipped", "src/g.rs::twin#L9"],
    }));
    let items = owner_delta(&baseline, &current)?;
    assert_eq!(
        items.get("spelled_suffixed").map(|item| item.2.clone()),
        Some(serde_json::json!("not_evaluated")),
        "{items:?}"
    );
    // Normalization stays file-scoped: the same item in another file
    // is not the withheld owner.
    assert_eq!(
        items.get("other_file").map(|item| item.0.as_str()),
        Some("resolved"),
        "{items:?}"
    );
    assert_eq!(
        items.get("spelled").map(|item| item.1.clone()),
        Some(serde_json::json!("owner_mutants_skip")),
        "{items:?}"
    );
    assert_eq!(
        items.get("empty").map(|item| item.2.clone()),
        Some(serde_json::json!("not_evaluated")),
        "{items:?}"
    );
    assert_eq!(
        items.get("plain").map(|item| item.0.as_str()),
        Some("resolved"),
        "{items:?}"
    );
    let kept = owner_update_keeps(&baseline, &current)?;
    for id in ["spelled", "spelled_suffixed", "empty"] {
        assert!(kept.contains(id), "{id}: {kept:?}");
    }
    assert!(
        !kept.contains("plain") && !kept.contains("other_file"),
        "{kept:?}"
    );
    Ok(())
}

#[test]
fn owner_opt_outs_withhold_matched_entries_and_keep_others_resolvable() -> Result<(), String> {
    // `exact` is the unsuffixed withheld owner (its ids moved), `by_id`
    // is named by seam id, `plain` is a genuine fix (positive control).
    let baseline = owner_baseline(&[
        ("exact", Some("src/g.rs::skipped")),
        ("by_id", Some("src/g.rs::moved")),
        ("plain", Some("src/g.rs::fixed")),
    ]);
    let current = opted_out_gate_decision(serde_json::json!({
        "withheld": 2,
        "reason": "owner_mutants_skip",
        "seam_ids": ["by_id", "fresh0001"],
        "owners": ["src/g.rs::skipped"],
    }));
    let items = owner_delta(&baseline, &current)?;
    let withheld = (
        "suppressed".to_string(),
        serde_json::json!("owner_mutants_skip"),
        Value::Null,
    );
    assert_eq!(items.get("exact"), Some(&withheld), "{items:?}");
    assert_eq!(items.get("by_id"), Some(&withheld), "{items:?}");
    assert_eq!(
        items.get("plain"),
        Some(&("resolved".to_string(), Value::Null, Value::Null)),
        "{items:?}"
    );
    let kept = owner_update_keeps(&baseline, &current)?;
    assert_eq!(
        kept,
        BTreeSet::from(["exact".to_string(), "by_id".to_string()]),
        "{kept:?}"
    );
    Ok(())
}

#[test]
fn suffixed_cfg_twins_are_disclosed_as_ambiguous_not_opted_out() -> Result<(), String> {
    // Two same-named `cfg` twins: the skipped one was `gate#L2` and is
    // now `gate#L3` (the inserted attribute line). The sibling was
    // `gate#L3`, the very key the skipped twin now holds. Neither old
    // key establishes which owner opted out, so both are disclosed as
    // not evaluated: never resolved, and the sibling is never silently
    // read as opted out. An unrelated owner in the same file still
    // resolves.
    let baseline = owner_baseline(&[
        ("twin_skipped", Some("src/g.rs::gate#L2")),
        ("twin_sibling", Some("src/g.rs::gate#L3")),
        ("unrelated", Some("src/g.rs::other")),
        ("unsuffixed", Some("src/g.rs::gate")),
    ]);
    let current = opted_out_gate_decision(serde_json::json!({
        "withheld": 1,
        "reason": "owner_mutants_skip",
        "seam_ids": ["fresh0001"],
        "owners": ["src/g.rs::gate#L3"],
    }));
    let items = owner_delta(&baseline, &current)?;
    let ambiguous = (
        "stale_baseline_entry".to_string(),
        Value::Null,
        serde_json::json!("not_evaluated"),
    );
    for twin in ["twin_skipped", "twin_sibling", "unsuffixed"] {
        assert_eq!(items.get(twin), Some(&ambiguous), "{twin}: {items:?}");
    }
    assert_eq!(
        items.get("unrelated"),
        Some(&("resolved".to_string(), Value::Null, Value::Null)),
        "{items:?}"
    );
    let kept = owner_update_keeps(&baseline, &current)?;
    assert!(!kept.contains("unrelated"), "{kept:?}");
    assert_eq!(kept.len(), 3, "{kept:?}");
    Ok(())
}

#[test]
fn legacy_entries_and_malformed_disclosures_fail_closed() -> Result<(), String> {
    // A legacy entry (no changed_owner) in a file holding a withheld
    // owner is not evaluated; one in another file still resolves.
    let mut baseline: Value = serde_json::from_str(&owner_baseline(&[
        ("legacy", None),
        ("elsewhere", None),
        ("spelled", None),
    ]))
    .map_err(|err| err.to_string())?;
    baseline["entries"][1]["path"] = serde_json::json!("src/h.rs");
    // The same file spelled with `./` and a backslash still matches.
    baseline["entries"][2]["path"] = serde_json::json!(".\\src\\g.rs");
    let baseline = baseline.to_string();
    let mut current: Value = serde_json::from_str(&opted_out_gate_decision(serde_json::json!({
        "withheld": 1,
        "reason": "owner_mutants_skip",
        "seam_ids": ["fresh0001"],
        "owners": ["src/g.rs::skipped"],
    })))
    .map_err(|err| err.to_string())?;
    current["analysis_scope"]["changed_files"] = serde_json::json!(["src/g.rs", "src/h.rs"]);
    current["analysis_scope"]["changed_production_files"] =
        serde_json::json!(["src/g.rs", "src/h.rs"]);
    let items = owner_delta(&baseline, &current.to_string())?;
    assert_eq!(
        items.get("legacy").map(|item| item.2.clone()),
        Some(serde_json::json!("not_evaluated")),
        "{items:?}"
    );
    assert_eq!(
        items.get("spelled").map(|item| item.2.clone()),
        Some(serde_json::json!("not_evaluated")),
        "{items:?}"
    );
    assert_eq!(
        items.get("elsewhere").map(|item| item.0.as_str()),
        Some("resolved"),
        "{items:?}"
    );
    // A disclosure that does not name every withheld seam refuses every
    // absent entry, the plain one too.
    current["analysis_scope"]["owner_opt_outs"]["withheld"] = serde_json::json!(2);
    let items = owner_delta(&baseline, &current.to_string())?;
    for id in ["legacy", "elsewhere", "spelled"] {
        assert_eq!(
            items.get(id).map(|item| item.2.clone()),
            Some(serde_json::json!("not_evaluated")),
            "{id}: {items:?}"
        );
    }
    Ok(())
}

#[test]
fn comparable_path_folds_dot_prefixes_and_backslashes() {
    assert_eq!(super::comparable_path("./src/g.rs"), "src/g.rs");
    assert_eq!(super::comparable_path(".\\src\\g.rs"), "src/g.rs");
    assert_eq!(super::comparable_path("././src/g.rs"), "src/g.rs");
    assert_eq!(super::comparable_path("src/g.rs"), "src/g.rs");
    assert_ne!(super::comparable_path("../src/g.rs"), "src/g.rs");
}

fn two_gap_baseline() -> &'static str {
    r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "entries": [
            {"identity": {"canonical_gap_id": "gap:fixed"}, "path": "src/fixed.rs", "line": 3, "static_class": "weakly_gripped", "decision": "advisory"},
            {"identity": {"canonical_gap_id": "gap:elsewhere"}, "path": "src/elsewhere.rs", "line": 9, "static_class": "weakly_gripped", "decision": "advisory"}
          ]
        }"#
}

#[test]
fn baseline_delta_and_update_keep_out_of_scope_gaps_not_evaluated() -> Result<(), String> {
    // Issue #9301 F2: a diff-scoped gate decision lists only gaps in the
    // analyzed files. Positive control: `src/fixed.rs` is inside the
    // scope and absent, so it is genuinely `resolved` and removable.
    // Discriminating negative: `src/elsewhere.rs` is outside the scope,
    // so its absence is `not_evaluated` (never resolved) and
    // `--remove-resolved` must keep the live debt.
    let current = scoped_gate_decision(&["src/fixed.rs"]);
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(two_gap_baseline().to_string()),
        current_gate_decision_json: Ok(current.clone()),
    });
    let rendered: Value = serde_json::from_str(&render_baseline_delta_json(&report)?)
        .map_err(|err| err.to_string())?;
    assert_eq!(rendered["delta"]["resolved"], 1, "{rendered}");
    assert_eq!(rendered["delta"]["stale_baseline_entry"], 1, "{rendered}");
    let items = rendered["items"].as_array().ok_or("items missing")?;
    let resolved = items
        .iter()
        .find(|item| item["bucket"] == "resolved")
        .ok_or("no resolved item")?;
    assert_eq!(resolved["path"], "src/fixed.rs");
    assert!(resolved.get("evaluation").is_none(), "{resolved}");
    let skipped = items
        .iter()
        .find(|item| item["path"] == "src/elsewhere.rs")
        .ok_or("no elsewhere item")?;
    assert_eq!(skipped["bucket"], "stale_baseline_entry", "{skipped}");
    assert_eq!(skipped["evaluation"], "not_evaluated", "{skipped}");
    assert!(
        skipped["not_evaluated_reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("outside the files")),
        "{skipped}"
    );

    let update = crate::output::baseline_update::build_baseline_update_remove_resolved(
        crate::output::baseline_update::BaselineUpdateInput {
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "current.json".to_string(),
            baseline_json: two_gap_baseline().to_string(),
            current_gate_decision_json: current,
            remove_resolved: true,
            migrate_legacy_identities: false,
        },
    )?;
    let updated = crate::output::baseline_update::render_baseline_update_json(&update)?;
    assert!(updated.contains("gap:elsewhere"), "{updated}");
    assert!(!updated.contains("gap:fixed"), "{updated}");
    assert_eq!(
        crate::output::baseline_update::baseline_update_removed_resolved_count(&update),
        1
    );
    Ok(())
}

#[test]
fn baseline_delta_unrelated_diff_resolves_nothing_and_missing_scope_fails_closed()
-> Result<(), String> {
    // The audit repro: a diff touching only unrelated files.
    for current in [
        scoped_gate_decision(&["tests/unrelated.rs"]),
        // A legacy decision with no scope disclosure fails closed too.
        r#"{"schema_version": "0.1", "decisions": []}"#.to_string(),
    ] {
        let report = build_baseline_delta_report(BaselineDeltaInput {
            root: ".".to_string(),
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "current.json".to_string(),
            baseline_json: Ok(two_gap_baseline().to_string()),
            current_gate_decision_json: Ok(current.clone()),
        });
        let rendered: Value = serde_json::from_str(&render_baseline_delta_json(&report)?)
            .map_err(|err| err.to_string())?;
        assert_eq!(rendered["delta"]["resolved"], 0, "{rendered}");
        assert_eq!(rendered["delta"]["stale_baseline_entry"], 2, "{rendered}");
        let update = crate::output::baseline_update::build_baseline_update_remove_resolved(
            crate::output::baseline_update::BaselineUpdateInput {
                baseline_path: "baseline.json".to_string(),
                current_gate_decision_path: "current.json".to_string(),
                baseline_json: two_gap_baseline().to_string(),
                current_gate_decision_json: current,
                remove_resolved: true,
                migrate_legacy_identities: false,
            },
        )?;
        assert_eq!(
            crate::output::baseline_update::baseline_update_after_entry_count(&update),
            2
        );
    }
    Ok(())
}

/// #21190: policy omissions block an absent entry only in the functions the
/// scope says they are in, and a disclosure that does not add up blocks all.
#[test]
fn policy_omissions_block_only_their_own_functions() {
    let with_new = |owners: Value, new: Value, path: &str, owner: Option<&str>| {
        let mut scope = json!({
            "scope": "diff_scoped_changed_files",
            "changed_production_files": ["src/a.rs", "src/b.rs"],
            "cap_omitted_seams": 0,
            "omitted_by_policy": 5,
            "strongly_gripped_omitted_seams": 2,
        });
        if !owners.is_null() {
            scope["unresolved_omitted_seams_by_owner"] = owners;
        }
        if !new.is_null() {
            scope["unresolved_omitted_new_owners"] = new;
        }
        absence_not_evaluated_reason(&PreparedAnalysisScope::new(Some(&scope)), Some(path), owner)
    };
    let reason =
        |owners: Value, path: &str, owner: Option<&str>| with_new(owners, json!([]), path, owner);
    let owners = json!({"src/a.rs::opaque": 2, "src/a.rs::twin#2": 1});
    let blocked = |path: &str, owner: Option<&str>| reason(owners.clone(), path, owner).is_some();
    assert!(!blocked("src/a.rs", Some("src/a.rs::fixed")));
    // The function may have moved to the other file or to another type.
    assert!(blocked("src/b.rs", Some("src/b.rs::opaque")));
    assert!(blocked("src/b.rs", Some("src/b.rs::Old::opaque")));
    assert!(!blocked("src/b.rs", Some("src/b.rs::fixed")));
    // The base may not have `opaque`, so any entry's code may be in it now.
    // Without a sound list that is not known.
    for new in [
        json!(["src/a.rs::opaque"]),
        json!(["src/a.rs::unknown"]),
        json!([1]),
        json!({}),
        Value::Null,
    ] {
        assert!(
            with_new(
                owners.clone(),
                new.clone(),
                "src/b.rs",
                Some("src/b.rs::fixed")
            )
            .is_some(),
            "{new}"
        );
    }
    assert!(blocked("src/a.rs", Some("src/a.rs::opaque")));
    assert!(blocked("src/a.rs", Some(".\\src\\a.rs::opaque")));
    // Same-named functions are renumbered when one is added.
    assert!(blocked("src/a.rs", Some("src/a.rs::twin")));
    assert!(blocked("src/a.rs", Some("src/a.rs::twin#3")));
    // An entry that names no function is compared by file.
    assert!(blocked("./src/a.rs", None));
    assert!(blocked("src/a.rs", Some("opaque")));
    assert!(!blocked("src/b.rs", None));
    // Coverage of the file is still required.
    assert!(blocked("src/c.rs", Some("src/c.rs::fixed")));
    for broken in [
        Value::Null,
        json!({}),
        json!([]),
        json!({"src/a.rs::opaque": 2}),
        json!({"src/a.rs::opaque": 4}),
        json!({"src/a.rs::opaque": "3"}),
        json!({"src/a.rs::opaque": 3, "src/a.rs::none": 0}),
        json!({"opaque": 3}),
    ] {
        assert!(
            reason(broken.clone(), "src/a.rs", Some("src/a.rs::fixed")).is_some(),
            "{broken}"
        );
    }
}

#[test]
fn absence_predicate_covers_scope_edge_cases() {
    let scope = |extra: Value| {
        let mut base = json!({
            "scope": "diff_scoped_changed_files",
            "changed_files": ["src/a.rs", "src/a.py", "README.md"],
            "changed_production_files": ["src/a.rs"],
            "cap_omitted_seams": 0,
            "omitted_by_policy": 0,
        });
        if let (Some(b), Some(e)) = (base.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                b.insert(k.clone(), v.clone());
            }
        }
        base
    };
    let reason = |s: &Value, path: Option<&str>| {
        absence_not_evaluated_reason(&PreparedAnalysisScope::new(Some(s)), path, None)
    };
    // Covered: plain, `./`, and backslash spellings normalize.
    assert!(reason(&scope(json!({})), Some("src/a.rs")).is_none());
    assert!(reason(&scope(json!({})), Some("./src/a.rs")).is_none());
    assert!(reason(&scope(json!({})), Some("src\\a.rs")).is_none());
    assert!(
        reason(
            &scope(json!({"changed_production_files": ["./src/a.rs"]})),
            Some("src/a.rs")
        )
        .is_none()
    );
    // changed_production_files alone is enough for coverage.
    assert!(
        reason(
            &scope(json!({"changed_files": [], "changed_production_files": ["src/b.rs"]})),
            Some("src/b.rs")
        )
        .is_none()
    );
    // Non-Rust changed files are listed in `changed_files` but were never
    // evaluated by the Rust-seam analysis: not covered (#9301).
    assert!(reason(&scope(json!({})), Some("src/a.py")).is_some());
    assert!(reason(&scope(json!({})), Some("README.md")).is_some());
    // `changed_files` alone is not a coverage claim.
    assert!(
        reason(
            &json!({"scope": "diff_scoped_changed_files", "changed_files": ["src/a.rs"], "cap_omitted_seams": 0, "omitted_by_policy": 0}),
            Some("src/a.rs")
        )
        .is_some()
    );
    // Missing or nonzero producer-drop counters fail closed.
    for key in ["cap_omitted_seams", "omitted_by_policy"] {
        let mut missing = scope(json!({}));
        if let Some(object) = missing.as_object_mut() {
            object.remove(key);
        }
        assert!(reason(&missing, Some("src/a.rs")).is_some(), "{key}");
        assert!(reason(&scope(json!({ key: 1 })), Some("src/a.rs")).is_some());
        assert!(reason(&scope(json!({ key: "0" })), Some("src/a.rs")).is_some());
    }
    // Negatives.
    assert!(reason(&scope(json!({})), Some("src/other.rs")).is_some());
    assert!(reason(&scope(json!({})), None).is_some());
    assert!(reason(&scope(json!({})), Some("")).is_some());
    assert!(reason(&scope(json!({"scope": "mystery"})), Some("src/a.rs")).is_some());
    assert!(reason(&scope(json!({"scope": "working_set"})), Some("src/a.rs")).is_some());
    let ledger = reason(
        &scope(json!({"scope": "gap_ledger_artifact"})),
        Some("src/a.rs"),
    );
    assert!(ledger.is_some_and(|r| r.contains("#9599")));
    // A refused workspace coverage names the differing classes, including
    // the non-input labels; an empty or absent list adds nothing.
    for classes in [
        json!(["config", "membership"]),
        json!(["records_or_disclosure"]),
        json!(["config_unloadable"]),
    ] {
        let expected = classes
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let refused = reason(
            &scope(json!({"scope": "gap_ledger_artifact", "coverage_refused": classes})),
            Some("src/a.rs"),
        );
        assert!(
            refused.is_some_and(|r| r.contains(&format!("differing: {expected})"))),
            "{expected}"
        );
    }
    for none in [json!([]), json!("config"), json!([7])] {
        let plain = reason(
            &scope(json!({"scope": "gap_ledger_artifact", "coverage_refused": none})),
            Some("src/a.rs"),
        );
        assert!(plain.is_some_and(|r| !r.contains("differing:")));
    }
    assert!(reason(&scope(json!({"unevaluated_seams": 2})), Some("src/a.rs")).is_some());
    assert!(reason(&scope(json!({"unevaluated_seams": 0})), Some("src/a.rs")).is_none());
    assert!(reason(&scope(json!({"unevaluated_seams": "1"})), Some("src/a.rs")).is_some());
    assert!(reason(&scope(json!({"cap_omitted_seams": 1})), Some("src/a.rs")).is_some());
    // #18050: strongly gripped policy omissions were evaluated, so they
    // alone do not block resolution; any other policy omission still does,
    // and a malformed or overstated strong count establishes nothing.
    assert!(reason(&scope(json!({"omitted_by_policy": 3})), Some("src/a.rs")).is_some());
    assert!(
        reason(
            &scope(json!({"omitted_by_policy": 3, "strongly_gripped_omitted_seams": 3})),
            Some("src/a.rs")
        )
        .is_none()
    );
    assert!(
        reason(
            &scope(json!({"omitted_by_policy": 3, "strongly_gripped_omitted_seams": 2})),
            Some("src/a.rs")
        )
        .is_some_and(|r| r.contains("`omitted_by_policy` > 0"))
    );
    assert!(
        reason(
            &scope(json!({"omitted_by_policy": 1, "strongly_gripped_omitted_seams": 2})),
            Some("src/a.rs")
        )
        .is_some_and(|r| r.contains("more `strongly_gripped_omitted_seams`"))
    );
    assert!(
        reason(
            &scope(json!({"omitted_by_policy": 3, "strongly_gripped_omitted_seams": "3"})),
            Some("src/a.rs")
        )
        .is_some_and(|r| r.contains("malformed `strongly_gripped_omitted_seams`"))
    );
    assert!(
        reason(
            &scope(json!({"cap_omitted_seams": 1, "omitted_by_policy": 3, "strongly_gripped_omitted_seams": 3})),
            Some("src/a.rs")
        )
        .is_some_and(|r| r.contains("`cap_omitted_seams` > 0"))
    );
    assert!(
        reason(
            &scope(json!({"absent_changed_files": ["src/a.rs"]})),
            Some("src/a.rs")
        )
        .is_some()
    );
    assert!(
        reason(
            &scope(json!({"absent_changed_files": "src/a.rs"})),
            Some("src/a.rs")
        )
        .is_some()
    );
    assert!(
        reason(
            &scope(json!({"changed_production_files": "src/a.rs"})),
            Some("src/a.rs")
        )
        .is_some()
    );
    // A parser-declined file is not coverage even if listed elsewhere;
    // malformed disclosure fails closed; absence of the key reads as before.
    assert!(
        reason(
            &scope(json!({"parser_declined_files": ["src/a.rs"]})),
            Some("src/a.rs")
        )
        .is_some_and(|r| r.contains("not parsed"))
    );
    assert!(
        reason(
            &scope(json!({"parser_declined_files": ["src/other.rs"]})),
            Some("src/a.rs")
        )
        .is_none()
    );
    assert!(
        reason(
            &scope(json!({"parser_declined_files": [7]})),
            Some("src/a.rs")
        )
        .is_some()
    );
    assert!(
        reason(
            &scope(json!({"parser_declined_files": "src/a.rs"})),
            Some("src/a.rs")
        )
        .is_some()
    );
    // Non-string entry in absent_changed_files fails closed; a scope
    // object with no `scope` key is unrecognized.
    assert!(
        reason(
            &scope(json!({"absent_changed_files": [7]})),
            Some("src/a.rs")
        )
        .is_some()
    );
    let mut no_kind = scope(json!({}));
    if let Some(object) = no_kind.as_object_mut() {
        object.remove("scope");
    }
    assert!(reason(&no_kind, Some("src/a.rs")).is_some_and(|r| r.contains("unknown")));
    // Complete whole-Rust-workspace coverage from the ledger path (#9599):
    // Rust paths are covered, non-Rust and malformed disclosures are not.
    let workspace = json!({
        "scope": "rust_workspace_complete",
        "run_status": "complete",
        "basis": "repo_exposure_complete_run",
        "corpus": {
            "scope": "rust_workspace",
            "cache_schema_version": "1.93",
            "files_content_hash": "0123456789abcdef",
            "analyzed_production_files": [
                "src/anywhere/new.rs", "crates/a/src/lib.rs", "src/target.rs"
            ],
            "analysis_inputs": {"cfg_features_hash": "a", "config_hash": "b", "test_intent_hash": "c", "suppressions_hash": "d", "workspace_manifests_hash": "e", "lockfile_hash": "f", "toolchain_hash": "g", "analyzer_version": "h"},
        },
        "records_total": 1,
        "records_digest": format!("sha256:{}", "0".repeat(64)),
    });
    assert!(reason(&workspace, Some("src/anywhere/new.rs")).is_none());
    assert!(reason(&workspace, Some("crates/a/src/lib.rs")).is_none());
    assert!(reason(&workspace, Some("src/not-admitted.rs")).is_some());
    for files in [
        Value::Null,
        json!([]),
        json!([7]),
        json!(["src/anywhere/new.rs", "src/anywhere/new.rs"]),
        json!(["src/../anywhere/new.rs"]),
    ] {
        let mut malformed = workspace.clone();
        malformed["corpus"]["analyzed_production_files"] = files;
        assert!(reason(&malformed, Some("src/anywhere/new.rs")).is_some());
    }
    let mut missing = workspace.clone();
    if let Some(corpus) = missing["corpus"].as_object_mut() {
        corpus.remove("analyzed_production_files");
    }
    assert!(reason(&missing, Some("src/anywhere/new.rs")).is_some());
    // Spellings that could name a different file than the run saw, and
    // directories the producer's walk never enters, are not covered.
    for odd in [
        "../outside/x.rs",
        "src/../x.rs",
        "/abs/y.rs",
        "vol:/abs/y.rs",
        "vol:\\abs\\y.rs",
        "./src/win.rs",
        "src\\win.rs",
        "src/./a.rs",
        "src//a.rs",
        "src/lib.rs ",
        " src/lib.rs",
        "target/debug/build/gen.rs",
        "crates/a/target/gen.rs",
        "fixtures/case/src/lib.rs",
        "node_modules/pkg/x.rs",
        ".git/hooks/x.rs",
        ".ripr/x.rs",
        "src/",
        "x.rs/",
    ] {
        assert!(reason(&workspace, Some(odd)).is_some(), "{odd:?}");
    }
    // A file *named* like an ignored directory is still a file.
    assert!(reason(&workspace, Some("src/target.rs")).is_none());
    assert!(reason(&workspace, Some("scripts/tool.py")).is_some_and(|r| r.contains("Rust")));
    assert!(reason(&workspace, None).is_some());
    for broken in [
        json!({"run_status": "limited"}),
        json!({"basis": "other"}),
        json!({"corpus": {"scope": "other", "files_content_hash": "x"}}),
        json!({"corpus": {"scope": "rust_workspace"}}),
        json!({"corpus": {"scope": "rust_workspace", "files_content_hash": "0123456789abcdef"}}),
        json!({"corpus": {"scope": "rust_workspace", "cache_schema_version": "1.93", "files_content_hash": "DEADBEEF"}}),
        json!({"records_total": "1"}),
        json!({"records_digest": "deadbeef"}),
        json!({"records_digest": "sha256:00"}),
        json!({"records_digest": format!("sha256:{}", "z".repeat(64))}),
        json!({"corpus": {"scope": "rust_workspace", "files_content_hash": "x", "unavailable": "root"}}),
        json!({"records_digest": 7}),
    ] {
        let mut scope_value = workspace.clone();
        if let (Some(target), Some(patch)) = (scope_value.as_object_mut(), broken.as_object()) {
            for (key, value) in patch {
                target.insert(key.clone(), value.clone());
            }
        }
        assert!(reason(&scope_value, Some("src/a.rs")).is_some(), "{broken}");
    }
    let missing = json!({"scope": "diff_scoped_changed_files"});
    assert!(reason(&missing, Some("src/a.rs")).is_some());
    // Non-object or absent scope fails closed.
    assert!(reason(&json!("scoped"), Some("src/a.rs")).is_some());
    assert!(reason(&json!([1]), Some("src/a.rs")).is_some());
    assert!(
        absence_not_evaluated_reason(&PreparedAnalysisScope::new(None), Some("src/a.rs"), None)
            .is_some()
    );
}

/// #20321: an unjudged seam holds a comment unless the scope lists the
/// comment's line in a fully judged changed function. A baseline entry keeps
/// refusing on the count whatever the list says.
#[test]
fn an_unjudged_seam_elsewhere_releases_only_a_line_in_a_fully_judged_function() {
    let scope = |functions: Value| {
        json!({
            "scope": "diff_scoped_changed_files",
            "cap_omitted_seams": 0,
            "omitted_by_policy": 2,
            "static_limited_omitted_seams": 1,
            "changed_files": ["src/a.rs"],
            "changed_production_files": ["src/a.rs"],
            "fully_judged_changed_functions": functions
        })
    };
    let reason = |scope: &Value, line: u64| {
        reported_gap_absence_not_evaluated_reason(
            &PreparedAnalysisScope::new(Some(scope)),
            "src/a.rs",
            line,
        )
    };
    let listed = scope(json!([
        {"file": "src/a.rs", "owner": "f", "start_line": 10, "end_line": 20}
    ]));
    for line in [10, 15, 20] {
        assert_eq!(reason(&listed, line), None, "{line}");
    }
    for line in [0, 9, 21] {
        assert!(reason(&listed, line).is_some(), "{line}");
    }
    assert!(
        absence_not_evaluated_reason(
            &PreparedAnalysisScope::new(Some(&listed)),
            Some("src/a.rs"),
            None
        )
        .is_some()
    );
    for functions in [
        json!([]),
        json!("src/a.rs"),
        json!([{"file": "src/b.rs", "owner": "f", "start_line": 10, "end_line": 20}]),
        json!([{"file": "src/a.rs", "owner": "f", "start_line": 10}]),
        json!([{"file": "src/a.rs", "owner": "f", "start_line": 0, "end_line": 20}]),
        json!([{"file": "src/a.rs", "owner": "f", "start_line": "10", "end_line": 20}]),
    ] {
        let scope = scope(functions);
        assert!(reason(&scope, 15).is_some(), "{scope}");
    }
    // The list answers only the static-limited count.
    for (key, value) in [
        ("static_limited_omitted_seams", json!("1")),
        ("cap_omitted_seams", json!(1)),
        ("unevaluated_seams", json!(1)),
        ("budget_stopped_seams", json!(1)),
        ("parser_declined_files", json!(["src/a.rs"])),
    ] {
        let mut scope = listed.clone();
        scope[key] = value;
        assert!(reason(&scope, 15).is_some(), "{key}");
    }
}

#[test]
fn baseline_update_reports_preserved_not_evaluated_entries() -> Result<(), String> {
    let current = scoped_gate_decision(&["src/fixed.rs"]);
    let update = crate::output::baseline_update::build_baseline_update_remove_resolved(
        crate::output::baseline_update::BaselineUpdateInput {
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "current.json".to_string(),
            baseline_json: two_gap_baseline().to_string(),
            current_gate_decision_json: current,
            remove_resolved: true,
            migrate_legacy_identities: false,
        },
    )?;
    assert_eq!(
        crate::output::baseline_update::baseline_update_preserved_stale_count(&update),
        1
    );
    let rendered = crate::output::baseline_update::render_baseline_update_json(&update)?;
    assert!(
        rendered.contains("outside the files the current analysis covered"),
        "{rendered}"
    );
    Ok(())
}

/// #21191: only an open gap of a ledger counts; every other `not_applicable`
/// decision stays out of the baseline.
#[test]
fn only_an_open_ledger_gap_is_read_as_an_open_gap() {
    let decision = |key: &str, value: Value| {
        let mut decision = json!({
            "decision": "not_applicable",
            "source": "gap_decision_ledger",
            "gap_state": "actionable",
            "severity": "warning",
        });
        decision[key] = value;
        decision
    };
    for state in ["actionable", "static_limitation", "unknown"] {
        assert!(
            is_open_ledger_gap(&decision("gap_state", json!(state))),
            "{state}"
        );
    }
    for (key, value) in [
        ("gap_state", json!("already_observed")),
        ("gap_state", json!("internal_only")),
        ("gap_state", Value::Null),
        ("source", json!("pr_guidance")),
        ("severity", json!("off")),
        ("decision", json!("suppressed")),
        ("evidence", json!({"suppressed": true})),
        ("evidence", json!({"configured_off": true})),
    ] {
        assert!(
            !is_open_ledger_gap(&decision(key, value.clone())),
            "{key} {value}"
        );
    }
}

/// #21191: a reviewed gap the ledger still lists as open is present, not
/// suppressed. One that is switched off stays suppressed.
#[test]
fn a_reviewed_gap_a_ledger_lists_as_open_is_still_present() -> Result<(), String> {
    for (gap_state, severity, bucket) in [
        ("actionable", "warning", "still_present"),
        ("static_limitation", "warning", "still_present"),
        ("actionable", "off", "suppressed"),
    ] {
        let mut current: Value = serde_json::from_str(&scoped_gate_decision(&["src/fixed.rs"]))
            .map_err(|err| err.to_string())?;
        current["decisions"] = serde_json::json!([{
            "decision": "not_applicable",
            "canonical_gap_id": "gap:debt",
            "gap_state": gap_state,
            "severity": severity,
            "source": "gap_decision_ledger",
            "placement": {"path": "src/fixed.rs", "line": 3},
        }]);
        let report = build_baseline_delta_report(BaselineDeltaInput {
            root: ".".to_string(),
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "current.json".to_string(),
            baseline_json: Ok(r#"{
                "schema_version": "0.1",
                "kind": "gate_baseline",
                "entries": [
                  {"identity": {"canonical_gap_id": "gap:debt"}, "path": "src/fixed.rs", "line": 3, "static_class": "weakly_gripped", "decision": "advisory"}
                ]
            }"#
            .to_string()),
            current_gate_decision_json: Ok(current.to_string()),
        });
        let delta: Value = serde_json::from_str(&render_baseline_delta_json(&report)?)
            .map_err(|err| err.to_string())?;
        assert_eq!(delta["delta"][bucket], 1, "{gap_state} {severity}: {delta}");
        assert_eq!(delta["items"].as_array().map(Vec::len), Some(1), "{delta}");
    }
    Ok(())
}

/// #20367: the whole-workspace ledger lists every seam, so a closed gap leaves
/// an `already_observed` row on the same seam. That row must not keep the entry
/// alive; any other state on the seam must.
#[test]
fn an_already_observed_row_resolves_its_entry_only_inside_the_scope() -> Result<(), String> {
    let baseline = r#"{
          "schema_version": "0.1",
          "kind": "gate_baseline",
          "entries": [
            {"identity": {"canonical_gap_id": "gap:debt", "seam_id": "seam-1"}, "path": "src/fixed.rs", "line": 3, "static_class": "weakly_gripped", "decision": "advisory"}
          ]
        }"#;
    for (gap_state, scope_file, resolved) in [
        ("already_observed", "src/fixed.rs", 1),
        ("already_observed", "src/elsewhere.rs", 0),
        ("static_limitation", "src/fixed.rs", 0),
        ("actionable", "src/fixed.rs", 0),
    ] {
        let mut current: Value = serde_json::from_str(&scoped_gate_decision(&[scope_file]))
            .map_err(|err| err.to_string())?;
        current["decisions"] = serde_json::json!([{
            "decision": "not_applicable",
            "canonical_gap_id": "gap:rust:seam-1",
            "seam_id": "seam-1",
            "gap_state": gap_state,
            "source": "gap_decision_ledger",
            "placement": {"path": "src/fixed.rs", "line": 3},
        }]);
        let current = current.to_string();
        let report = build_baseline_delta_report(BaselineDeltaInput {
            root: ".".to_string(),
            baseline_path: "baseline.json".to_string(),
            current_gate_decision_path: "current.json".to_string(),
            baseline_json: Ok(baseline.to_string()),
            current_gate_decision_json: Ok(current.clone()),
        });
        let delta: Value = serde_json::from_str(&render_baseline_delta_json(&report)?)
            .map_err(|err| err.to_string())?;
        assert_eq!(
            delta["delta"]["resolved"], resolved,
            "{gap_state} {scope_file}: {delta}"
        );
        let update = crate::output::baseline_update::build_baseline_update_remove_resolved(
            crate::output::baseline_update::BaselineUpdateInput {
                baseline_path: "baseline.json".to_string(),
                current_gate_decision_path: "current.json".to_string(),
                baseline_json: baseline.to_string(),
                current_gate_decision_json: current,
                remove_resolved: true,
                migrate_legacy_identities: false,
            },
        )?;
        let updated: Value = serde_json::from_str(
            &crate::output::baseline_update::render_baseline_update_json(&update)?,
        )
        .map_err(|err| err.to_string())?;
        assert_eq!(
            updated["entries"].as_array().map(Vec::len),
            Some(1 - resolved),
            "{gap_state} {scope_file}: {updated}"
        );
    }
    Ok(())
}

fn repo_root() -> Result<PathBuf, String> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| "CARGO_MANIFEST_DIR did not have a workspace parent".to_string())
}

fn read_file(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|err| format!("read {} failed: {err}", path.display()))
}

fn fixture_path(repo_root: &Path, path: &Path) -> String {
    match path.strip_prefix(repo_root) {
        Ok(relative) => relative.to_string_lossy().replace('\\', "/"),
        Err(_) => path.to_string_lossy().replace('\\', "/"),
    }
}

#[test]
fn a_reported_gap_reads_judged_policy_omissions_as_evaluated_and_nothing_else() {
    // #17596: the two forms of the predicate differ only on policy omissions
    // ripr judged.
    let scope = |edit: fn(&mut Value)| {
        let mut scope = json!({
            "scope": "diff_scoped_changed_files",
            "cap_omitted_seams": 0,
            "omitted_by_policy": 1,
            "changed_files": ["src/a.rs"],
            "changed_production_files": ["src/a.rs"]
        });
        edit(&mut scope);
        scope
    };
    let baseline = |scope: &Value| {
        absence_not_evaluated_reason(
            &PreparedAnalysisScope::new(Some(scope)),
            Some("src/a.rs"),
            None,
        )
    };
    let reported = |scope: &Value| {
        reported_gap_absence_not_evaluated_reason(
            &PreparedAnalysisScope::new(Some(scope)),
            "src/a.rs",
            12,
        )
    };
    let judged = scope(|_| {});
    assert!(baseline(&judged).is_some());
    assert_eq!(reported(&judged), None);

    let refused: [fn(&mut Value); 7] = [
        |scope| scope["static_limited_omitted_seams"] = json!(1),
        |scope| scope["static_limited_omitted_seams"] = json!("1"),
        |scope| scope["omitted_by_policy"] = json!("1"),
        |scope| scope["cap_omitted_seams"] = json!(1),
        |scope| scope["unevaluated_seams"] = json!(1),
        |scope| scope["parser_declined_files"] = json!(["src/a.rs"]),
        |scope| scope["changed_production_files"] = json!(["src/b.rs"]),
    ];
    for (index, edit) in refused.into_iter().enumerate() {
        let scope = scope(edit);
        assert!(reported(&scope).is_some(), "case {index}: {scope}");
    }
    let mut undisclosed = scope(|_| {});
    if let Some(object) = undisclosed.as_object_mut() {
        object.remove("omitted_by_policy");
    }
    assert!(reported(&undisclosed).is_some());
    assert!(
        reported_gap_absence_not_evaluated_reason(
            &PreparedAnalysisScope::new(None),
            "src/a.rs",
            12
        )
        .is_some()
    );
}

/// #18061: `baseline diff` binds the canonical delta to the producer subject
/// its gate decision recorded, and falls back to the checkout's HEAD (no base
/// claim) when the decision has none or does not parse.
#[test]
fn baseline_causal_subject_reads_the_gate_decision_producer_subject() {
    use crate::app::causal_projection::CausalDeltaSubject;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let decision = serde_json::json!({
        "subject": {"inputs": {"pr_guidance": {"producer_subject": {
            "base_sha": "1111111111111111111111111111111111111111",
            "head_sha": "2222222222222222222222222222222222222222"
        }}}}
    })
    .to_string();
    assert_eq!(
        super::baseline_causal_subject(root, Ok(&decision)),
        Some(CausalDeltaSubject::new(
            "2222222222222222222222222222222222222222",
            Some("1111111111111111111111111111111111111111".to_string()),
        ))
    );
    let fallback = CausalDeltaSubject::checkout_head(root);
    // Non-vacuous: the fallback is this checkout's real HEAD with no base
    // claim, so the equalities below cannot pass as `None == None`.
    let head = crate::git::run_git(root, &["rev-parse", "HEAD"])
        .map(|out| out.trim().to_string())
        .unwrap_or_default();
    assert_eq!(fallback, Some(CausalDeltaSubject::new(head, None)));
    let no_subject = serde_json::json!({"subject": {"inputs": {}}}).to_string();
    assert_eq!(
        super::baseline_causal_subject(root, Ok(&no_subject)),
        fallback
    );
    let unreadable = "read failed".to_string();
    assert_eq!(
        super::baseline_causal_subject(root, Err(&unreadable)),
        fallback
    );
}

fn delta_for(baseline: &Value, current: &Value) -> Result<Value, String> {
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    serde_json::from_str(&render_baseline_delta_json(&report)?).map_err(|err| err.to_string())
}

#[test]
fn a_seam_join_across_diverged_canonical_ids_is_stale_and_new() -> Result<(), String> {
    // #20364: an edited predicate keeps its offset, and so its seam id.
    let baseline = json!({"schema_version": "0.1", "entries": [
        {"identity": {"canonical_gap_id": "gap:10", "seam_id": "seam:a", "source_id": "review:a"}},
    ]});
    let decision = |canonical: &str| {
        json!({"schema_version": "0.1", "decisions": [
            {"decision": "blocking", "canonical_gap_id": canonical, "seam_id": "seam:a", "source_id": "review:a"},
        ]})
    };
    let edited = delta_for(&baseline, &decision("gap:500"))?;
    assert_eq!(edited["delta"]["still_present"], 0, "{edited}");
    assert_eq!(edited["delta"]["stale_baseline_entry"], 1, "{edited}");
    assert_eq!(edited["delta"]["new_policy_eligible"], 1, "{edited}");
    assert!(edited.to_string().contains("gap:10 -> gap:500"), "{edited}");

    let unchanged = delta_for(&baseline, &decision("gap:10"))?;
    assert_eq!(unchanged["delta"]["still_present"], 1, "{unchanged}");
    Ok(())
}

#[test]
fn moved_gaps_that_share_an_id_stay_present_while_each_has_an_entry() -> Result<(), String> {
    let entry = |seam: &str| json!({"identity": {"canonical_gap_id": "gap:10", "seam_id": seam}});
    let decision =
        |seam: &str| json!({"decision": "blocking", "canonical_gap_id": "gap:10", "seam_id": seam});
    let current =
        json!({"schema_version": "0.1", "decisions": [decision("new:a"), decision("old:b")]});

    // `old:b` belongs to the second entry even though the first is read first.
    let covered = delta_for(
        &json!({"schema_version": "0.1", "entries": [entry("old:a"), entry("old:b")]}),
        &current,
    )?;
    assert_eq!(covered["delta"]["still_present"], 2, "{covered}");
    assert_eq!(covered["delta"]["new_policy_eligible"], 0, "{covered}");

    // #20365: one entry covers one of them.
    let exceeded = delta_for(
        &json!({"schema_version": "0.1", "entries": [entry("old:b")]}),
        &current,
    )?;
    assert_eq!(exceeded["delta"]["still_present"], 1, "{exceeded}");
    assert_eq!(exceeded["delta"]["new_policy_eligible"], 1, "{exceeded}");
    Ok(())
}

#[test]
fn a_whole_repository_baseline_joins_by_the_check_gap_id() -> Result<(), String> {
    // #20363: the entry names the gap as `ripr check` does and records no
    // producing build.
    let baseline = json!({"schema_version": "0.1", "mode": "whole_repo_check", "entries": [
        {"identity": {"canonical_gap_id": "gap:rust:src/lib.rs:f:x"}, "path": "src/lib.rs"},
        {"identity": {"canonical_gap_id": "gap:rust:src/lib.rs:g:y"}, "path": "src/lib.rs"},
        {"identity": {"canonical_gap_id": "gap:rust:src/other.rs:h:z"}, "path": "src/other.rs"},
    ]});
    let current = json!({
        "schema_version": "0.1",
        "subject": {"analyzer_version": "0.11.0+abc"},
        "analysis_scope": {"scope": "diff_scoped_changed_files", "changed_production_files": ["src/lib.rs"], "cap_omitted_seams": 0, "omitted_by_policy": 0},
        "decisions": [{
            "decision": "advisory",
            "canonical_gap_id": "gap:hash",
            "check_gap_id": "gap:rust:src/lib.rs:f:x",
            "seam_id": "seam:a",
            "placement": {"path": "src/lib.rs", "line": 5},
        }],
    });
    let delta = delta_for(&baseline, &current)?;
    assert_eq!(delta["delta"]["still_present"], 1, "{delta}");
    assert_eq!(delta["delta"]["new_policy_eligible"], 0, "{delta}");
    let bucket_of = |id: &str| {
        delta["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["identity"]["canonical_gap_id"] == id)
            .map(|item| (item["bucket"].clone(), item["reason"].to_string()))
            .ok_or_else(|| format!("no item for {id}: {delta}"))
    };
    // Inside the analyzed file the absence is stale, and no build change is claimed.
    let (bucket, reason) = bucket_of("gap:rust:src/lib.rs:g:y")?;
    assert_eq!(bucket, "stale_baseline_entry");
    assert!(reason.contains("builds cannot be compared"), "{reason}");
    assert!(!reason.contains("build changed"), "{reason}");
    // Outside it the entry was not evaluated.
    let (_, reason) = bucket_of("gap:rust:src/other.rs:h:z")?;
    assert!(!reason.contains("analyzer build"), "{reason}");
    Ok(())
}

#[test]
fn baseline_delta_human_bucket_label_does_not_reuse_review_staleness_wording() -> Result<(), String>
{
    use crate::output::baseline_delta::stale_baseline_entry_bucket_title;
    assert_eq!(
        stale_baseline_entry_bucket_title(),
        "Baseline entries not confirmed"
    );
    let baseline = r#"{"schema_version":"0.1","kind":"gate_baseline","entries":[]}"#;
    let current = r#"{"schema_version":"0.1","decisions":[]}"#;
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let markdown = render_baseline_delta_markdown(&report);
    assert!(
        markdown.contains("| Baseline entries not confirmed |"),
        "{markdown}"
    );
    assert!(!markdown.contains("| Stale baseline entry |"), "{markdown}");
    Ok(())
}

#[test]
fn baseline_diff_refuses_numeric_kind_like_gate_check() -> Result<(), String> {
    let baseline = r#"{"schema_version":"0.1","kind":5,"entries":[]}"#;
    let current = r#"{"schema_version":"0.1","decisions":[]}"#;
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("unsupported kind"), "{rendered}");
    assert!(rendered.contains("ripr baseline create"), "{rendered}");
    Ok(())
}

#[test]
fn baseline_diff_refuses_unsupported_kind_like_gate_check() -> Result<(), String> {
    let baseline = r#"{"schema_version":"0.1","kind":"gate_baselin","entries":[]}"#;
    let current = r#"{"schema_version":"0.1","decisions":[]}"#;
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(
        rendered.contains("unsupported kind `gate_baselin`"),
        "{rendered}"
    );
    assert!(rendered.contains("ripr baseline create"), "{rendered}");
    Ok(())
}

#[test]
fn baseline_diff_warns_on_duplicate_entry_identities() -> Result<(), String> {
    let baseline = r#"{
      "schema_version":"0.1",
      "kind":"gate_baseline",
      "entries":[
        {"identity":{"canonical_gap_id":"gap:same"},"path":"src/a.rs","line":1,"static_class":"weakly_gripped"},
        {"identity":{"canonical_gap_id":"gap:same"},"path":"src/a.rs","line":1,"static_class":"weakly_gripped"}
      ]
    }"#;
    let current = r#"{
      "schema_version":"0.1",
      "decisions":[
        {"decision":"advisory","canonical_gap_id":"gap:same","placement":{"path":"src/a.rs","line":1},"static_class":"weakly_gripped","evidence":{}}
      ]
    }"#;
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    let value: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert!(rendered.contains("duplicate"), "{rendered}");
    assert_eq!(value["baseline"]["entries"], 2, "{rendered}");
    assert_eq!(value["baseline"]["valid"], 1, "{rendered}");

    // Another place under the same id is an entry of its own.
    let two_places = baseline.replacen("\"line\":1", "\"line\":9", 1);
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(two_places),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    let value: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert!(!rendered.contains("duplicate"), "{rendered}");
    assert_eq!(value["baseline"]["valid"], 2, "{rendered}");
    Ok(())
}

#[test]
fn unsupported_schema_version_warning_names_recovery_steps() -> Result<(), String> {
    let baseline = r#"{"schema_version":"9.9","kind":"gate_baseline","entries":[]}"#;
    let current = r#"{"schema_version":"0.1","decisions":[]}"#;
    let report = build_baseline_delta_report(BaselineDeltaInput {
        root: ".".to_string(),
        baseline_path: "baseline.json".to_string(),
        current_gate_decision_path: "current.json".to_string(),
        baseline_json: Ok(baseline.to_string()),
        current_gate_decision_json: Ok(current.to_string()),
    });
    let rendered = render_baseline_delta_json(&report)?;
    assert!(rendered.contains("upgrade ripr"), "{rendered}");
    assert!(
        rendered.contains("ripr baseline create --from"),
        "{rendered}"
    );
    Ok(())
}
