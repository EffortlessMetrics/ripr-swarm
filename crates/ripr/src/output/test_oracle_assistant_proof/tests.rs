#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::output::test_support::{read_file, repo_root};
use std::path::Path;

#[test]
fn test_oracle_assistant_proof_matches_canonical_fixture() -> Result<(), String> {
    let repo_root = repo_root()?;
    let fixture =
        repo_root.join("fixtures/boundary_gap/expected/test-oracle-assistant-loop/canonical");
    let pr_guidance = fixture.join("pr-guidance.json");
    let agent_packet =
        repo_root.join("fixtures/boundary_gap/expected/editor-agent-loop/agent-brief.json");
    let before =
        repo_root.join("fixtures/boundary_gap/calibration/before-targeted-test.repo-exposure.json");
    let after =
        repo_root.join("fixtures/boundary_gap/calibration/after-targeted-test.repo-exposure.json");
    let receipt =
        repo_root.join("fixtures/boundary_gap/expected/editor-agent-loop/agent-receipt.json");
    let ledger = fixture.join("pr-evidence-ledger.json");
    let expected_json = fixture.join("test-oracle-assistant-proof.json");
    let expected_md = fixture.join("test-oracle-assistant-proof.md");

    let report = build_test_oracle_assistant_proof_report(TestOracleAssistantProofInput {
        root: ".".to_string(),
        pr_guidance_path: Some(fixture_path(&repo_root, &pr_guidance)),
        agent_packet_path: Some(fixture_path(&repo_root, &agent_packet)),
        before_path: Some(fixture_path(&repo_root, &before)),
        after_path: Some(fixture_path(&repo_root, &after)),
        receipt_path: Some(fixture_path(&repo_root, &receipt)),
        ledger_path: Some(fixture_path(&repo_root, &ledger)),
        coverage_frontier_path: None,
        gate_decision_path: None,
        pr_guidance_json: Some(Ok(read_file(&pr_guidance)?)),
        agent_packet_json: Some(Ok(read_file(&agent_packet)?)),
        before_json: Some(Ok(read_file(&before)?)),
        after_json: Some(Ok(read_file(&after)?)),
        receipt_json: Some(Ok(read_file(&receipt)?)),
        ledger_json: Some(Ok(read_file(&ledger)?)),
        coverage_frontier_json: None,
        gate_decision_json: None,
    });

    assert_eq!(
        render_test_oracle_assistant_proof_json(&report)?,
        read_file(&expected_json)?.trim_end()
    );
    assert_eq!(
        render_test_oracle_assistant_proof_markdown(&report),
        read_file(&expected_md)?
    );
    Ok(())
}

#[test]
fn test_oracle_assistant_proof_reports_incomplete_without_selected_seam() -> Result<(), String> {
    let report = build_test_oracle_assistant_proof_report(TestOracleAssistantProofInput {
        root: ".".to_string(),
        pr_guidance_path: None,
        agent_packet_path: None,
        before_path: None,
        after_path: None,
        receipt_path: None,
        ledger_path: None,
        coverage_frontier_path: None,
        gate_decision_path: None,
        pr_guidance_json: None,
        agent_packet_json: None,
        before_json: None,
        after_json: None,
        receipt_json: None,
        ledger_json: None,
        coverage_frontier_json: None,
        gate_decision_json: None,
    });
    let rendered = render_test_oracle_assistant_proof_json(&report)?;
    assert!(rendered.contains("\"status\": \"incomplete\""));
    assert!(rendered.contains("\"external_provider\": false"));
    assert!(rendered.contains("\"ci_blocking_default\": false"));
    Ok(())
}

#[test]
fn test_oracle_assistant_proof_warns_for_invalid_supplied_inputs() -> Result<(), String> {
    let report = build_test_oracle_assistant_proof_report(TestOracleAssistantProofInput {
        root: ".".to_string(),
        pr_guidance_path: Some("comments.json".to_string()),
        agent_packet_path: Some("agent-brief.json".to_string()),
        before_path: None,
        after_path: None,
        receipt_path: None,
        ledger_path: None,
        coverage_frontier_path: None,
        gate_decision_path: None,
        pr_guidance_json: Some(Ok("{".to_string())),
        agent_packet_json: Some(Err("missing agent packet".to_string())),
        before_json: None,
        after_json: None,
        receipt_json: None,
        ledger_json: None,
        coverage_frontier_json: None,
        gate_decision_json: None,
    });
    let rendered = render_test_oracle_assistant_proof_json(&report)?;
    assert!(rendered.contains("optional PR guidance input comments.json is invalid"));
    assert!(rendered.contains("optional agent packet input agent-brief.json is invalid"));
    Ok(())
}

#[test]
fn test_oracle_assistant_proof_keeps_summary_only_guidance_visible() -> Result<(), String> {
    let guidance = r#"{
          "summary_only": [
            {
              "seam_id": "summary-seam",
              "kind": "predicate_boundary",
              "grip_class": "weakly_gripped",
              "missing_discriminator": "threshold equality",
              "summary_only_reason": "no changed line could safely receive an annotation",
              "suggested_test": {
                "assertion_shape": "assert_eq!(discounted_total(threshold), expected)",
                "near_test": "below_threshold_has_no_discount",
                "recommended_file": "tests/pricing.rs"
              }
            }
          ]
        }"#;
    let before = repo_exposure("summary-seam", "weakly_gripped", "src/lib.rs", 7);
    let after = repo_exposure("summary-seam", "strongly_gripped", "src/lib.rs", 7);
    let report = build_test_oracle_assistant_proof_report(TestOracleAssistantProofInput {
        root: ".".to_string(),
        pr_guidance_path: Some("comments.json".to_string()),
        agent_packet_path: None,
        before_path: Some("before.json".to_string()),
        after_path: Some("after.json".to_string()),
        receipt_path: None,
        ledger_path: Some("ledger.json".to_string()),
        coverage_frontier_path: Some("coverage-grip-frontier.json".to_string()),
        gate_decision_path: Some("gate-decision.json".to_string()),
        pr_guidance_json: Some(Ok(guidance.to_string())),
        agent_packet_json: None,
        before_json: Some(Ok(before)),
        after_json: Some(Ok(after)),
        receipt_json: None,
        ledger_json: Some(Ok(r#"{"kind":"pr_evidence_ledger"}"#.to_string())),
        coverage_frontier_json: Some(Ok(r#"{"kind":"coverage_grip_frontier"}"#.to_string())),
        gate_decision_json: Some(Ok(r#"{"kind":"gate_decision"}"#.to_string())),
    });

    let rendered = render_test_oracle_assistant_proof_json(&report)?;
    assert!(rendered.contains("\"status\": \"advisory\""));
    assert!(rendered.contains("\"placement\": \"summary_only\""));
    assert!(rendered.contains("no changed line could safely receive an annotation"));
    assert!(rendered.contains("\"state\": \"improved\""));
    assert!(rendered.contains("\"source\": \"repo_exposure\""));
    assert!(rendered.contains("\"coverage_frontier\": \"coverage-grip-frontier.json\""));
    assert!(rendered.contains("\"gate_decision\": \"gate-decision.json\""));
    assert!(rendered.contains("tests/pricing.rs::below_threshold_has_no_discount"));
    Ok(())
}

#[test]
fn test_oracle_assistant_proof_quotes_hostile_root_seam_and_snapshot_paths() -> Result<(), String> {
    let guidance = r#"{
          "comments": [
            {
              "seam_id": "src_we ird_it's;x.rs:predicate:ec6d6f91",
              "kind": "predicate_boundary",
              "grip_class": "strongly_gripped",
              "missing_discriminator": "variant equality",
              "placement": {"path": "src/lib.rs", "line": 9, "mode": "changed_line"},
              "suggested_test": {"intent": "Add one focused discriminator test."},
              "llm_guidance": {}
            }
          ]
        }"#;
    let seam = "src_we ird_it's;x.rs:predicate:ec6d6f91";
    let before = repo_exposure(seam, "strongly_gripped", "src/lib.rs", 9);
    let after = repo_exposure(seam, "weakly_gripped", "src/lib.rs", 9);
    let report = build_test_oracle_assistant_proof_report(TestOracleAssistantProofInput {
        root: "it's a repo".to_string(),
        pr_guidance_path: Some("comments.json".to_string()),
        agent_packet_path: None,
        before_path: Some("before snap.json".to_string()),
        after_path: Some("after;snap.json".to_string()),
        receipt_path: None,
        ledger_path: None,
        coverage_frontier_path: None,
        gate_decision_path: None,
        pr_guidance_json: Some(Ok(guidance.to_string())),
        agent_packet_json: None,
        before_json: Some(Ok(before)),
        after_json: Some(Ok(after)),
        receipt_json: None,
        ledger_json: None,
        coverage_frontier_json: None,
        gate_decision_json: None,
    });

    let rendered = render_test_oracle_assistant_proof_json(&report)?;
    let value: Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse JSON: {err}"))?;
    let mut commands = Vec::new();
    collect_strings(&value, &mut commands);
    // Host-aware quoting (#7729): bash single quotes off Windows, double
    // quotes on it.
    let start = format!(
        "ripr agent start --root {} --seam-id {} --out target/ripr/workflow",
        shell_arg("it's a repo"),
        shell_arg(seam)
    );
    let verify = format!(
        "ripr agent verify --root {} --before {} --after {} --json",
        shell_arg("it's a repo"),
        shell_arg("before snap.json"),
        shell_arg("after;snap.json")
    );
    assert!(commands.iter().any(|text| text == &start), "{commands:?}");
    assert!(commands.iter().any(|text| text == &verify), "{commands:?}");
    Ok(())
}

fn collect_strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| collect_strings(item, out)),
        Value::Object(map) => map.values().for_each(|item| collect_strings(item, out)),
        _ => {}
    }
}

#[test]
fn test_oracle_assistant_proof_handles_guidance_only_regression() -> Result<(), String> {
    let guidance = r#"{
          "comments": [
            {
              "seam_id": "regressed-seam",
              "kind": "predicate_boundary",
              "grip_class": "strongly_gripped",
              "missing_discriminator": "variant equality",
              "placement": {"path": "src/lib.rs", "line": 9, "mode": "changed_line"},
              "suggested_test": {
                "intent": "Add one focused discriminator test.",
                "recommended_name": "variant_boundary",
                "recommended_file": "tests/pricing.rs"
              },
              "llm_guidance": {"verify_command": "ripr agent verify --json"}
            }
          ]
        }"#;
    let before = repo_exposure("regressed-seam", "strongly_gripped", "src/lib.rs", 9);
    let after = repo_exposure("regressed-seam", "weakly_gripped", "src/lib.rs", 9);
    let report = build_test_oracle_assistant_proof_report(TestOracleAssistantProofInput {
        root: "fixture-root".to_string(),
        pr_guidance_path: Some("comments.json".to_string()),
        agent_packet_path: None,
        before_path: Some("before.json".to_string()),
        after_path: Some("after.json".to_string()),
        receipt_path: None,
        ledger_path: None,
        coverage_frontier_path: None,
        gate_decision_path: None,
        pr_guidance_json: Some(Ok(guidance.to_string())),
        agent_packet_json: None,
        before_json: Some(Ok(before)),
        after_json: Some(Ok(after)),
        receipt_json: None,
        ledger_json: None,
        coverage_frontier_json: None,
        gate_decision_json: None,
    });

    let rendered = render_test_oracle_assistant_proof_json(&report)?;
    assert!(rendered.contains("\"source\": \"pr_guidance\""));
    assert!(rendered.contains("\"state\": \"regressed\""));
    assert!(rendered.contains("\"suggested_test\": \"Add one focused discriminator test.\""));
    assert!(rendered.contains("\"related_test\": \"tests/pricing.rs::variant_boundary\""));
    assert!(rendered.contains("\"agent_command\": \"ripr agent start --root fixture-root --seam-id regressed-seam --out target/ripr/workflow\""));
    Ok(())
}

#[test]
fn test_oracle_assistant_proof_handles_unknown_movement_and_no_handoff() -> Result<(), String> {
    let guidance = r#"{
          "comments": [
            {
              "seam_id": "unknown-seam",
              "kind": "predicate_boundary",
              "missing_discriminator": "unknown equality",
              "placement": {"path": "src/lib.rs", "line": 12, "mode": "owner_function_line"}
            }
          ]
        }"#;
    let before = repo_exposure("unknown-seam", "opaque", "src/lib.rs", 12);
    let after = repo_exposure("unknown-seam", "static_unknown", "src/lib.rs", 12);
    let report = build_test_oracle_assistant_proof_report(TestOracleAssistantProofInput {
        root: ".".to_string(),
        pr_guidance_path: Some("comments.json".to_string()),
        agent_packet_path: None,
        before_path: Some("before.json".to_string()),
        after_path: Some("after.json".to_string()),
        receipt_path: None,
        ledger_path: None,
        coverage_frontier_path: None,
        gate_decision_path: None,
        pr_guidance_json: Some(Ok(guidance.to_string())),
        agent_packet_json: None,
        before_json: Some(Ok(before)),
        after_json: Some(Ok(after)),
        receipt_json: None,
        ledger_json: None,
        coverage_frontier_json: None,
        gate_decision_json: None,
    });

    let rendered = render_test_oracle_assistant_proof_json(&report)?;
    assert!(rendered.contains("\"placement\": \"unknown\""));
    assert!(rendered.contains("\"state\": \"unknown\""));
    assert!(rendered.contains("\"artifact\": null"));
    assert!(rendered.contains("\"source\": \"not_available\""));
    Ok(())
}

#[test]
fn test_oracle_assistant_proof_prefers_agent_packet_evidence_record() -> Result<(), String> {
    let agent_packet = r#"{
          "root": "fixture-root",
          "packets": [
            {
              "seam_id": "legacy-seam",
              "seam_kind": "legacy_kind",
              "file": "legacy.rs",
              "line": 1,
              "current_grip": "legacy_grip",
              "missing_discriminators": [{"value": "legacy missing"}],
              "evidence_record": {
                "schema_version": "0.1",
                "seam_id": "record-seam",
                "canonical_gap_id": "canonical-record",
                "owner": "pricing::discounted_total",
                "location": {"file": "src/pricing.rs", "line": 42},
                "seam_kind": "predicate_boundary",
                "grip_class": "weakly_gripped",
                "headline_eligible": true,
                "missing_discriminators": [
                  {"value": "record equality", "reason": "record reason"}
                ],
                "recommendation": {
                  "recommended_test": {
                    "file": "tests/pricing.rs",
                    "name": "discounted_total_equality_boundary",
                    "reason": "near related test"
                  },
                  "nearest_test_to_imitate": {
                    "file": "tests/pricing.rs",
                    "name": "above_threshold_discount"
                  },
                  "assertion_shape": {
                    "kind": "exact_return_value",
                    "example": "assert_eq!(discounted_total(100, 100), 90)"
                  },
                  "verify_command": "ripr agent verify --json",
                  "reason": "extend the nearest related test"
                },
                "static_limitations": [
                  {"stage": "propagate", "state": "unknown", "reason": "record limitation"}
                ]
              }
            }
          ]
        }"#;
    let report = build_test_oracle_assistant_proof_report(TestOracleAssistantProofInput {
        root: ".".to_string(),
        pr_guidance_path: None,
        agent_packet_path: Some("agent-packet.json".to_string()),
        before_path: None,
        after_path: None,
        receipt_path: None,
        ledger_path: None,
        coverage_frontier_path: None,
        gate_decision_path: None,
        pr_guidance_json: None,
        agent_packet_json: Some(Ok(agent_packet.to_string())),
        before_json: None,
        after_json: None,
        receipt_json: None,
        ledger_json: None,
        coverage_frontier_json: None,
        gate_decision_json: None,
    });

    let rendered = render_test_oracle_assistant_proof_json(&report)?;
    assert!(rendered.contains("\"seam_id\": \"record-seam\""));
    assert!(rendered.contains("\"canonical_gap_id\": \"canonical-record\""));
    assert!(rendered.contains("\"owner\": \"pricing::discounted_total\""));
    assert!(rendered.contains("\"path\": \"src/pricing.rs\""));
    assert!(rendered.contains("\"line\": 42"));
    assert!(rendered.contains("\"missing_discriminator\": \"record equality\""));
    assert!(rendered.contains("\"evidence_source\": \"evidence_record\""));
    assert!(rendered.contains("propagate unknown: record limitation"));
    assert!(rendered.contains("\"source\": \"evidence_record\""));
    assert!(rendered.contains("tests/pricing.rs::above_threshold_discount"));
    assert!(rendered.contains("assert_eq!(discounted_total(100, 100), 90)"));
    assert!(rendered.contains("\"verify_command\": \"ripr agent verify --json\""));
    assert!(!rendered.contains("legacy missing"));
    Ok(())
}

/// #12824: a null `nearest_test_to_imitate` is absent, so the first related
/// test is still named.
#[test]
fn test_oracle_assistant_proof_treats_a_null_imitate_test_as_absent() -> Result<(), String> {
    let record = serde_json::json!({
        "recommendation": {"nearest_test_to_imitate": null},
        "related_tests": [{"name": "lone_runs", "file": "src/lib.rs"}]
    });
    assert_eq!(
        super::related_test_from_record(&record),
        Some("src/lib.rs::lone_runs".to_string())
    );
    Ok(())
}

/// #12824: with no test to imitate, the record's place to work wins over the
/// first related row, which can pin a different error arm (#12734).
#[test]
fn test_oracle_assistant_proof_names_the_place_to_work_over_the_first_row() {
    let record = serde_json::json!({
        "canonical_item": {"related_test": {
            "name": "masked_odd", "file": "src/lib.rs", "reason": "direct_owner_call"
        }},
        "recommendation": {"nearest_test_to_imitate": null},
        "related_tests": [
            {"name": "pinned_even", "file": "src/lib.rs"},
            {"name": "masked_odd", "file": "src/lib.rs"}
        ]
    });
    assert_eq!(
        super::related_test_from_record(&record),
        Some("src/lib.rs::masked_odd".to_string())
    );

    // A proposed target is not an existing test.
    let proposed = serde_json::json!({
        "canonical_item": {"related_test": {
            "name": "proposed_test", "file": "tests/new.rs",
            "reason": "recommended_test_target"
        }},
        "recommendation": {"nearest_test_to_imitate": null},
        "related_tests": [{"name": "lone_runs", "file": "src/lib.rs"}]
    });
    assert_eq!(
        super::related_test_from_record(&proposed),
        Some("src/lib.rs::lone_runs".to_string())
    );
}

/// #13673: brief schema 0.2 carries the bound verify command once under
/// `next`; a brief-only proof still recommends it.
#[test]
fn test_oracle_assistant_proof_reads_the_brief_next_verify_command() -> Result<(), String> {
    let brief = r#"{
          "schema_version": "0.2",
          "top_seams": [
            {
              "seam_id": "brief-seam",
              "owner": "pricing::discounted_total",
              "file": "src/pricing.rs",
              "line": 42,
              "seam_kind": "predicate_boundary",
              "grip_class": "weakly_gripped",
              "verification": {"suggested_test_command": "cargo test boundary"}
            }
          ],
          "next": {"verify_after_edit": "ripr agent verify --root /abs/repo --before b.json --after a.json --json"}
        }"#;
    let report = build_test_oracle_assistant_proof_report(TestOracleAssistantProofInput {
        root: ".".to_string(),
        pr_guidance_path: None,
        agent_packet_path: Some("agent-brief.json".to_string()),
        before_path: None,
        after_path: None,
        receipt_path: None,
        ledger_path: None,
        coverage_frontier_path: None,
        gate_decision_path: None,
        pr_guidance_json: None,
        agent_packet_json: Some(Ok(brief.to_string())),
        before_json: None,
        after_json: None,
        receipt_json: None,
        ledger_json: None,
        coverage_frontier_json: None,
        gate_decision_json: None,
    });
    let rendered = render_test_oracle_assistant_proof_json(&report)?;
    assert!(
        rendered.contains(
            "\"verify_command\": \"ripr agent verify --root /abs/repo --before b.json --after a.json --json\""
        ),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn test_oracle_assistant_proof_prefers_repo_exposure_evidence_record_movement() -> Result<(), String>
{
    let guidance = r#"{
          "comments": [
            {
              "seam_id": "record-seam",
              "kind": "legacy_kind",
              "missing_discriminator": "legacy missing",
              "placement": {"path": "legacy.rs", "line": 1, "mode": "changed_line"}
            }
          ]
        }"#;
    let before = repo_exposure_with_record("record-seam", "weakly_gripped", "strongly_gripped");
    let after = repo_exposure_with_record("record-seam", "strongly_gripped", "weakly_gripped");
    let report = build_test_oracle_assistant_proof_report(TestOracleAssistantProofInput {
        root: ".".to_string(),
        pr_guidance_path: Some("comments.json".to_string()),
        agent_packet_path: None,
        before_path: Some("before.json".to_string()),
        after_path: Some("after.json".to_string()),
        receipt_path: None,
        ledger_path: None,
        coverage_frontier_path: None,
        gate_decision_path: None,
        pr_guidance_json: Some(Ok(guidance.to_string())),
        agent_packet_json: None,
        before_json: Some(Ok(before)),
        after_json: Some(Ok(after)),
        receipt_json: None,
        ledger_json: None,
        coverage_frontier_json: None,
        gate_decision_json: None,
    });

    let rendered = render_test_oracle_assistant_proof_json(&report)?;
    assert!(rendered.contains("\"seam_kind\": \"predicate_boundary\""));
    assert!(rendered.contains("\"path\": \"src/record.rs\""));
    assert!(rendered.contains("\"missing_discriminator\": \"record missing\""));
    assert!(rendered.contains("\"before_class\": \"weakly_gripped\""));
    assert!(rendered.contains("\"after_class\": \"strongly_gripped\""));
    assert!(rendered.contains("\"state\": \"improved\""));
    assert!(rendered.contains("\"source\": \"evidence_record\""));
    assert!(!rendered.contains("\"before_class\": \"strongly_gripped\""));
    Ok(())
}

fn fixture_path(repo_root: &Path, path: &Path) -> String {
    match path.strip_prefix(repo_root) {
        Ok(path) => display_path(path),
        Err(_err) => display_path(path),
    }
}

fn repo_exposure(seam_id: &str, grip_class: &str, file: &str, line: u64) -> String {
    format!(
        r#"{{
  "schema_version": "0.2",
  "scope": "repo",
  "seams": [
    {{
      "seam_id": "{seam_id}",
      "kind": "predicate_boundary",
      "file": "{file}",
      "line": {line},
      "grip_class": "{grip_class}",
      "missing_discriminators": [{{"value": "threshold equality"}}],
      "observed_values": ["1"]
    }}
  ]
}}"#
    )
}

fn repo_exposure_with_record(
    seam_id: &str,
    record_grip_class: &str,
    legacy_grip_class: &str,
) -> String {
    format!(
        r#"{{
  "schema_version": "0.3",
  "scope": "repo",
  "seams": [
    {{
      "seam_id": "legacy-seam",
      "kind": "legacy_kind",
      "file": "legacy.rs",
      "line": 1,
      "grip_class": "{legacy_grip_class}",
      "observed_values": ["legacy"],
      "evidence_record": {{
        "schema_version": "0.1",
        "seam_id": "{seam_id}",
        "owner": "record::owner",
        "location": {{"file": "src/record.rs", "line": 42}},
        "seam_kind": "predicate_boundary",
        "grip_class": "{record_grip_class}",
        "missing_discriminators": [
          {{"value": "record missing", "reason": "record reason"}}
        ],
        "observed_values": [
          {{"value": "100", "line": 42, "text": "record", "context": "function_argument"}}
        ],
        "recommendation": {{
          "assertion_shape": {{"kind": "exact_return_value", "example": "assert_eq!(record(), 1)"}}
        }},
        "static_limitations": []
      }}
    }}
  ]
}}"#
    )
}
