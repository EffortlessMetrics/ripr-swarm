#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{
    PrEvidenceLedgerInput, build_pr_evidence_ledger_report, render_pr_evidence_ledger_json,
    render_pr_evidence_ledger_jsonl_record, render_pr_evidence_ledger_markdown,
};
use crate::output::first_pr::{REPAIR_AFTER_PHASE_LABEL, REPAIR_AFTER_PHASE_STEP};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// #5263: the ledger's caller-asserted pr identity is disclosed against
/// the gate decision's recorded producer subject: an agreeing (full-SHA
/// or prefix) identity stays silent, a disagreement lands in `warnings`,
/// and a gate without a producer subject stays silent too.
#[test]
fn pr_ledger_discloses_base_head_disagreement_with_gate_producer_subject() -> Result<(), String> {
    let producer_subject = r#"{
            "subject": {"inputs": {"pr_guidance": {"producer_subject": {
                "base_sha": "1111111111111111111111111111111111111111",
                "head_sha": "2222222222222222222222222222222222222222"
            }}}},
            "status": "advisory"
        }"#;
    let gate_without_subject = r#"{"status": "advisory"}"#;
    let input = |gate_json: &str, base: &str, head: &str| PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "4242".to_string(),
        base: base.to_string(),
        head: head.to_string(),
        labels: Vec::new(),
        gate_path: Some("gate.json".to_string()),
        baseline_delta_path: None,
        zero_status_path: None,
        pr_guidance_path: None,
        gap_ledger_path: None,
        recommendation_calibration_path: None,
        agent_receipt_path: None,
        coverage_path: None,
        history_path: None,
        gate_json: Some(Ok(gate_json.to_string())),
        baseline_delta_json: None,
        zero_status_json: None,
        pr_guidance_json: None,
        gap_ledger_json: None,
        recommendation_calibration_json: None,
        agent_receipt_json: None,
        coverage_json: None,
        history_json: None,
    };

    let agreeing = build_pr_evidence_ledger_report(input(
        producer_subject,
        "1111111111111111111111111111111111111111",
        "2222",
    ));
    assert!(
        !agreeing
            .warnings
            .iter()
            .any(|warning| warning.contains("pr identity mismatch")),
        "a full-SHA/prefix agreement must stay silent, got {:?}",
        agreeing.warnings
    );

    let disagreeing = build_pr_evidence_ledger_report(input(
        producer_subject,
        "9999999999999999999999999999999999999999",
        "2222222222222222222222222222222222222222",
    ));
    let mismatch = disagreeing
        .warnings
        .iter()
        .find(|warning| warning.contains("pr identity mismatch"))
        .ok_or("a base/head disagreement with the gate's producer subject must warn")?;
    assert!(mismatch.contains("9999999999999999999999999999999999999999"));
    assert!(mismatch.contains("1111111111111111111111111111111111111111"));

    let unproven = build_pr_evidence_ledger_report(input(
        gate_without_subject,
        "9999999999999999999999999999999999999999",
        "2222222222222222222222222222222222222222",
    ));
    assert!(
        !unproven
            .warnings
            .iter()
            .any(|warning| warning.contains("pr identity mismatch")),
        "a gate without a producer subject cannot agree or disagree"
    );

    // Revision names (the generated CI spelling) cannot be cross-checked
    // against resolved SHAs and must stay silent, not false-positive.
    let named = build_pr_evidence_ledger_report(input(producer_subject, "origin/main", "HEAD"));
    assert!(
        !named
            .warnings
            .iter()
            .any(|warning| warning.contains("pr identity mismatch")),
        "an unresolvable revision name must stay silent, got {:?}",
        named.warnings
    );

    // A degraded recorded value ("a") must not prefix-agree everything.
    let degraded_receipt = r#"{
            "subject": {"inputs": {"pr_guidance": {"producer_subject": {
                "base_sha": "a",
                "head_sha": "b"
            }}}},
            "status": "advisory"
        }"#;
    let degraded = build_pr_evidence_ledger_report(input(
        degraded_receipt,
        "9999999999999999999999999999999999999999",
        "2222222222222222222222222222222222222222",
    ));
    assert!(
        degraded
            .warnings
            .iter()
            .any(|warning| warning.contains("pr identity mismatch")),
        "a non-SHA recorded value must not prefix-agree an asserted SHA"
    );
    Ok(())
}

/// F60-4: with no baseline debt delta and no RIPR Zero status the gap
/// counts were never measured. Their zero defaults must not render as
/// "0 visible unresolved gaps" beside an actionable gap; a supplied
/// baseline delta still renders its numbers.
#[test]
fn unmeasured_gap_counts_do_not_render_as_zero() -> Result<(), String> {
    let gate = r#"{"status":"blocked","summary":{"blocking":1,"acknowledged":0,"suppressed":0}}"#;
    let delta = r#"{"delta":{"new_policy_eligible":2,"still_present":1,"resolved":0,"acknowledged":0,"suppressed":0}}"#;
    let input = |delta_json: Option<&str>| PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "1".to_string(),
        base: "base".to_string(),
        head: "head".to_string(),
        labels: Vec::new(),
        gate_path: Some("gate.json".to_string()),
        baseline_delta_path: delta_json.map(|_| "delta.json".to_string()),
        zero_status_path: None,
        pr_guidance_path: None,
        gap_ledger_path: None,
        recommendation_calibration_path: None,
        agent_receipt_path: None,
        coverage_path: None,
        history_path: None,
        gate_json: Some(Ok(gate.to_string())),
        baseline_delta_json: delta_json.map(|json| Ok(json.to_string())),
        zero_status_json: None,
        pr_guidance_json: None,
        gap_ledger_json: None,
        recommendation_calibration_json: None,
        agent_receipt_json: None,
        coverage_json: None,
        history_json: None,
    };

    let unmeasured = build_pr_evidence_ledger_report(input(None));
    // Fixture construction: a gate blocks, and no count source exists.
    if unmeasured.movement.blocking_candidates != 1 {
        return Err("fixture gate must block one candidate".to_string());
    }
    let json = render_pr_evidence_ledger_json(&unmeasured)?;
    if !json.contains("\"count_source\": \"not_measured\"") {
        return Err(format!("JSON must name the missing source:\n{json}"));
    }
    let markdown = render_pr_evidence_ledger_markdown(&unmeasured);
    for row in [
        "| New policy-eligible gaps | not measured |",
        "| Visible unresolved gaps | not measured |",
    ] {
        if !markdown.contains(row) {
            return Err(format!("missing `{row}`:\n{markdown}"));
        }
    }
    if markdown.contains("| Visible unresolved gaps | 0 |") {
        return Err(format!("an unmeasured count rendered as zero:\n{markdown}"));
    }

    let measured = build_pr_evidence_ledger_report(input(Some(delta)));
    let json = render_pr_evidence_ledger_json(&measured)?;
    if !json.contains("\"count_source\": \"baseline_delta\"") {
        return Err(format!("JSON must name the baseline delta:\n{json}"));
    }
    let markdown = render_pr_evidence_ledger_markdown(&measured);
    if !markdown.contains("| New policy-eligible gaps | 2 |") || markdown.contains("not measured") {
        return Err(format!("measured counts render as numbers:\n{markdown}"));
    }
    Ok(())
}

#[test]
fn pr_evidence_ledger_joins_primary_artifacts() -> Result<(), String> {
    let gate = r#"{
          "schema_version": "0.1",
          "mode": "acknowledgeable",
          "status": "acknowledged",
          "summary": {"blocking": 0, "acknowledged": 1, "suppressed": 1},
          "policy": {"acknowledgement_labels": ["ripr-waive"]},
          "inputs": {"labels": ["ripr-waive"]},
          "decisions": [
            {
              "id": "ripr-gate-ack",
              "decision": "acknowledged",
              "seam_id": "ack",
              "source_id": "ripr-review-ack",
              "evidence_record": {"canonical_gap_id": "pricing::ack::boundary"},
              "gate_reason": "policy-eligible gap acknowledged by ripr-waive",
              "policy": {"acknowledgement_label": "ripr-waive"},
              "placement": {"path": "src/ack.rs", "line": 5},
              "evidence": {
                "missing_discriminator": "ack == 5",
                "assertion_shape": "assert_eq!(ack(), 5)",
                "recommended_test": "tests/ack.rs::boundary"
              }
            },
            {
              "id": "ripr-gate-suppressed",
              "decision": "suppressed",
              "seam_id": "suppressed",
              "evidence_record": {"canonical_gap_id": "pricing::suppressed::boundary"},
              "gate_reason": "configured-hidden candidate preserved",
              "evidence": {"suppressed": true}
            }
          ]
        }"#;
    let delta = r#"{
          "schema_version": "0.1",
          "kind": "baseline_debt_delta",
          "delta": {
            "still_present": 2,
            "resolved": 3,
            "new_policy_eligible": 1,
            "acknowledged": 1,
            "suppressed": 1
          },
          "items": [
            {
              "bucket": "new_policy_eligible",
              "identity": {"canonical_gap_id": "pricing::new::boundary", "seam_id": "new", "id": "ripr-gate-new"},
              "path": "src/new.rs",
              "line": 4,
              "missing_discriminator": "new == 4",
              "suggested_test": {"assertion_shape": "assert_eq!(new(), 4)", "recommended_test": "tests/new.rs::boundary"},
              "repair": {"verify_command": "ripr agent verify --json"}
            }
          ]
        }"#;
    let zero = r#"{
          "schema_version": "0.1",
          "kind": "ripr_zero_status",
          "ripr_zero": {"state": "not_yet", "visible_unresolved": 4, "new_policy_eligible": 1, "blocking_candidates": 0},
          "baseline": {"still_present": 2, "resolved": 3},
          "repair_routes": [
            {
              "source": "baseline_debt_delta",
              "canonical_gap_id": "pricing::new::boundary",
              "seam_id": "new",
              "path": "src/new.rs",
              "line": 4,
              "missing_discriminator": "new == 4",
              "suggested_test": "assert_eq!(new(), 4)",
              "related_test": "tests/new.rs::boundary",
              "verify_command": "ripr agent verify --json",
              "agent_command": "ripr agent start --root . --seam-id new --out target/ripr/workflow"
            }
          ]
        }"#;
    let agent_receipt = r#"{
          "schema_version": "0.3",
          "provenance": {"canonical_gap_id": "pricing::new::boundary", "seam_id": "new", "movement": "improved"},
          "test_changed": "tests/new.rs::boundary"
        }"#;
    let history = r#"{"movement":{"baseline_resolved":2,"new_policy_eligible":0},"waivers":[{"seam_id":"ack","age_days":2}]}"#;

    let report = build_pr_evidence_ledger_report(PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "123".to_string(),
        base: "base".to_string(),
        head: "head".to_string(),
        labels: Vec::new(),
        gate_path: Some("gate.json".to_string()),
        baseline_delta_path: Some("delta.json".to_string()),
        zero_status_path: Some("zero.json".to_string()),
        pr_guidance_path: None,
        gap_ledger_path: None,
        recommendation_calibration_path: None,
        agent_receipt_path: Some("agent-receipt.json".to_string()),
        coverage_path: None,
        history_path: Some("history.jsonl".to_string()),
        gate_json: Some(Ok(gate.to_string())),
        baseline_delta_json: Some(Ok(delta.to_string())),
        zero_status_json: Some(Ok(zero.to_string())),
        pr_guidance_json: None,
        gap_ledger_json: None,
        recommendation_calibration_json: None,
        agent_receipt_json: Some(Ok(agent_receipt.to_string())),
        coverage_json: None,
        history_json: Some(Ok(history.to_string())),
    });
    let rendered = render_pr_evidence_ledger_json(&report)?;
    assert!(rendered.contains("\"kind\": \"pr_evidence_ledger\""));
    assert!(rendered.contains("\"new_policy_eligible\": 1"));
    assert!(rendered.contains("\"baseline_resolved\": 3"));
    assert!(rendered.contains("\"decision\": \"acknowledged\""));
    assert!(rendered.contains("\"label\": \"ripr-waive\""));
    assert!(rendered.contains("\"age_prs\": 2"));
    assert!(rendered.contains("\"age_days\": 2"));
    assert!(rendered.contains("\"source\": \"agent_receipt\""));
    assert!(rendered.contains("\"state\": \"improved\""));
    assert!(rendered.contains("\"status\": \"not_available\""));
    assert!(rendered.contains("\"top_repair_route\""));
    assert!(rendered.contains("\"canonical_gap_id\": \"pricing::ack::boundary\""));
    assert!(rendered.contains("\"canonical_gap_id\": \"pricing::suppressed::boundary\""));
    assert!(rendered.contains("\"canonical_gap_id\": \"pricing::new::boundary\""));

    let markdown = render_pr_evidence_ledger_markdown(&report);
    assert!(markdown.contains("# RIPR PR Evidence Ledger"));
    assert!(markdown.contains("Start here:"));
    assert!(markdown.contains("Supporting movement counts:"));
    assert!(markdown.contains("| Baseline gaps resolved | 3 |"));
    assert!(markdown.contains("Limits: Read-only advisory PR evidence ledger"));
    Ok(())
}

#[test]
fn pr_evidence_ledger_routes_repairable_gap_records() -> Result<(), String> {
    let gap_ledger = r#"{
          "schema_version": "0.1",
          "kind": "gap_decision_ledger",
          "gap_records": [
            {
              "gap_id": "gap:pr:pricing:threshold-boundary",
              "canonical_gap_id": "gap:rust:pricing:discount:threshold-boundary",
              "kind": "MissingBoundaryAssertion",
              "language": "rust",
              "language_status": "stable",
              "scope": "pr_local",
              "evidence_class": "predicate_boundary",
              "gap_state": "actionable",
              "policy_state": "new",
              "repairability": "repairable",
              "anchor": {
                "file": "src/pricing.rs",
                "line": 42,
                "owner": "pricing::discount"
              },
              "repair_route": {
                "route_kind": "AddBoundaryAssertion",
                "target_file": "tests/pricing.rs",
                "assertion_shape": "assert_eq!(discount(100, 100), 90)",
                "related_test": "tests/pricing.rs::discount_threshold"
              },
              "verification_commands": [
                "cargo xtask fixtures boundary_gap",
                "cargo xtask goldens check"
              ]
            }
          ]
        }"#;

    let report = build_pr_evidence_ledger_report(PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "123".to_string(),
        base: "base".to_string(),
        head: "head".to_string(),
        labels: Vec::new(),
        gate_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        pr_guidance_path: None,
        gap_ledger_path: Some("gap-ledger.json".to_string()),
        recommendation_calibration_path: None,
        agent_receipt_path: None,
        coverage_path: None,
        history_path: None,
        gate_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        pr_guidance_json: None,
        gap_ledger_json: Some(Ok(gap_ledger.to_string())),
        recommendation_calibration_json: None,
        agent_receipt_json: None,
        coverage_json: None,
        history_json: None,
    });
    let rendered = render_pr_evidence_ledger_json(&report)?;
    assert!(rendered.contains("\"status\": \"advisory\""));
    assert!(rendered.contains("\"gap_decision_ledger\": \"gap-ledger.json\""));
    assert!(rendered.contains("\"source\": \"gap_decision_ledger\""));
    assert!(rendered.contains("\"gap_id\": \"gap:pr:pricing:threshold-boundary\""));
    assert!(
        rendered.contains("\"canonical_gap_id\": \"gap:rust:pricing:discount:threshold-boundary\"")
    );
    assert!(rendered.contains("\"path\": \"src/pricing.rs\""));
    assert!(rendered.contains("\"line\": 42"));
    assert!(rendered.contains("\"suggested_test\": \"assert_eq!(discount(100, 100), 90)\""));
    assert!(rendered.contains("\"related_test\": \"tests/pricing.rs::discount_threshold\""));
    assert!(rendered.contains("\"verify_command\": \"cargo xtask fixtures boundary_gap\""));

    let markdown = render_pr_evidence_ledger_markdown(&report);
    assert!(markdown.contains("src/pricing.rs:42"));
    assert!(markdown.contains("Gap: gap:pr:pricing:threshold-boundary"));
    assert!(markdown.contains("Gap decision ledger: gap-ledger.json"));
    assert!(markdown.contains("Verify after the test edit: `cargo xtask fixtures boundary_gap`"));
    Ok(())
}

#[test]
fn pr_evidence_ledger_reports_incomplete_without_evidence() -> Result<(), String> {
    let report = build_pr_evidence_ledger_report(PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "123".to_string(),
        base: "base".to_string(),
        head: "head".to_string(),
        labels: Vec::new(),
        gate_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        pr_guidance_path: None,
        gap_ledger_path: None,
        recommendation_calibration_path: None,
        agent_receipt_path: None,
        coverage_path: None,
        history_path: None,
        gate_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        pr_guidance_json: None,
        gap_ledger_json: None,
        recommendation_calibration_json: None,
        agent_receipt_json: None,
        coverage_json: None,
        history_json: None,
    });
    let rendered = render_pr_evidence_ledger_json(&report)?;
    assert!(rendered.contains("\"status\": \"incomplete\""));
    assert!(rendered.contains("\"coverage_grip_frontier\""));
    Ok(())
}

#[test]
fn pr_evidence_ledger_matches_fixture_contract() -> Result<(), String> {
    let repo_root = repo_root()?;
    let fixture = repo_root.join("fixtures/boundary_gap/expected/pr-evidence-ledger/mixed");
    let gate_path = fixture.join("gate-decision.json");
    let delta_path = fixture.join("baseline-debt-delta.json");
    let zero_path = fixture.join("ripr-zero-status.json");
    let guidance_path = fixture.join("comments.json");
    let receipt_path = fixture.join("agent-receipt.json");
    let history_path = fixture.join("history.jsonl");
    let expected_json_path = fixture.join("pr-evidence-ledger.json");
    let expected_md_path = fixture.join("pr-evidence-ledger.md");

    let report = build_pr_evidence_ledger_report(PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "123".to_string(),
        base: "base".to_string(),
        head: "head".to_string(),
        labels: Vec::new(),
        gate_path: Some(fixture_path(&repo_root, &gate_path)),
        baseline_delta_path: Some(fixture_path(&repo_root, &delta_path)),
        zero_status_path: Some(fixture_path(&repo_root, &zero_path)),
        pr_guidance_path: Some(fixture_path(&repo_root, &guidance_path)),
        gap_ledger_path: None,
        recommendation_calibration_path: None,
        agent_receipt_path: Some(fixture_path(&repo_root, &receipt_path)),
        coverage_path: None,
        history_path: Some(fixture_path(&repo_root, &history_path)),
        gate_json: Some(Ok(read_file(&gate_path)?)),
        baseline_delta_json: Some(Ok(read_file(&delta_path)?)),
        zero_status_json: Some(Ok(read_file(&zero_path)?)),
        pr_guidance_json: Some(Ok(read_file(&guidance_path)?)),
        gap_ledger_json: None,
        recommendation_calibration_json: None,
        agent_receipt_json: Some(Ok(read_file(&receipt_path)?)),
        coverage_json: None,
        history_json: Some(Ok(read_file(&history_path)?)),
    });
    assert_eq!(
        render_pr_evidence_ledger_json(&report)?,
        read_file(&expected_json_path)?.trim_end()
    );
    assert_eq!(
        render_pr_evidence_ledger_markdown(&report),
        read_file(&expected_md_path)?
    );
    Ok(())
}

#[test]
fn pr_evidence_ledger_jsonl_record_is_compact_full_object() -> Result<(), String> {
    let report = build_pr_evidence_ledger_report(PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "123".to_string(),
        base: "base".to_string(),
        head: "head".to_string(),
        labels: Vec::new(),
        gate_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        pr_guidance_path: Some("comments.json".to_string()),
        gap_ledger_path: None,
        recommendation_calibration_path: None,
        agent_receipt_path: None,
        coverage_path: None,
        history_path: None,
        gate_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        pr_guidance_json: Some(Ok(r#"{"comments":[]}"#.to_string())),
        gap_ledger_json: None,
        recommendation_calibration_json: None,
        agent_receipt_json: None,
        coverage_json: None,
        history_json: None,
    });
    let line = render_pr_evidence_ledger_jsonl_record(&report)?;
    assert!(
        !line.contains('\n') && !line.contains('\r'),
        "jsonl record must be one line: {line}"
    );
    let parsed: Value = serde_json::from_str(&line)
        .map_err(|err| format!("jsonl record must parse as JSON: {err}"))?;
    assert_eq!(
        parsed.get("kind").and_then(Value::as_str),
        Some("pr_evidence_ledger")
    );
    assert!(parsed.get("movement").is_some());
    Ok(())
}

#[test]
fn pr_evidence_ledger_warns_for_invalid_optional_inputs() -> Result<(), String> {
    let report = build_pr_evidence_ledger_report(PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "123".to_string(),
        base: "base".to_string(),
        head: "head".to_string(),
        labels: Vec::new(),
        gate_path: Some("gate.json".to_string()),
        baseline_delta_path: Some("delta.json".to_string()),
        zero_status_path: Some("zero.json".to_string()),
        pr_guidance_path: Some("comments.json".to_string()),
        gap_ledger_path: None,
        recommendation_calibration_path: None,
        agent_receipt_path: None,
        coverage_path: None,
        history_path: Some("history.jsonl".to_string()),
        gate_json: None,
        baseline_delta_json: Some(Err("missing fixture".to_string())),
        zero_status_json: Some(Ok("{".to_string())),
        pr_guidance_json: Some(Ok(r#"{"comments":[]}"#.to_string())),
        gap_ledger_json: None,
        recommendation_calibration_json: None,
        agent_receipt_json: None,
        coverage_json: None,
        history_json: Some(Err("missing history".to_string())),
    });
    let rendered = render_pr_evidence_ledger_json(&report)?;
    assert!(rendered.contains("gate decision path gate.json was supplied"));
    assert!(rendered.contains("optional baseline debt delta input delta.json is invalid"));
    assert!(rendered.contains("optional RIPR Zero status input zero.json is invalid"));
    assert!(rendered.contains("optional history input history.jsonl is invalid"));
    Ok(())
}

#[test]
fn pr_evidence_ledger_covers_pr_guidance_calibration_and_frontier() -> Result<(), String> {
    let guidance = r#"{
          "comments": [
            {
              "seam_id": "guidance-seam",
              "placement": {"path": "src/guidance.rs", "line": 9},
              "missing_discriminator": "guidance == true",
              "suggested_test": {"assertion_shape": "assert!(guidance())", "near_test": "tests/guidance.rs::existing"},
              "llm_guidance": {"verify_command": "ripr agent verify --json"}
            }
          ]
        }"#;
    let calibration = r#"{
          "recommendations": [
            {
              "seam_id": "guidance-seam",
              "static_movement": {"state": "improved", "source": "receipt"},
              "suggested_test": {"recommended_file": "tests/guidance.rs"}
            },
            {
              "seam_id": "unchanged-seam",
              "static_movement": {"state": "unchanged"},
              "suggested_test": {"near_test": "tests/unchanged.rs::case"}
            },
            {
              "seam_id": "regressed-seam",
              "static_movement": {"state": "regressed"}
            },
            {
              "seam_id": "ignored-seam",
              "static_movement": {"state": "unknown"}
            }
          ]
        }"#;
    let coverage = r#"{
          "coverage_delta_percent": "0.0",
          "ripr_visible_unresolved_delta": -3,
          "quadrants": {
            "covered_with_ripr_gap": 2,
            "covered_without_ripr_gap": 5,
            "uncovered_with_ripr_gap": 1,
            "uncovered_without_ripr_gap": 7
          }
        }"#;

    let report = build_pr_evidence_ledger_report(PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "123".to_string(),
        base: "base".to_string(),
        head: "head".to_string(),
        labels: Vec::new(),
        gate_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        pr_guidance_path: Some("comments.json".to_string()),
        gap_ledger_path: None,
        recommendation_calibration_path: Some("recommendation-calibration.json".to_string()),
        agent_receipt_path: None,
        coverage_path: Some("coverage.json".to_string()),
        history_path: None,
        gate_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        pr_guidance_json: Some(Ok(guidance.to_string())),
        gap_ledger_json: None,
        recommendation_calibration_json: Some(Ok(calibration.to_string())),
        agent_receipt_json: None,
        coverage_json: Some(Ok(coverage.to_string())),
        history_json: None,
    });
    let rendered = render_pr_evidence_ledger_json(&report)?;
    assert!(rendered.contains("\"source\": \"pr_guidance\""));
    assert!(rendered.contains("\"coverage_delta_percent\": \"0.0\""));
    assert!(rendered.contains("behavioral grip improved without line-coverage movement"));
    assert!(rendered.contains("\"source\": \"recommendation_calibration\""));
    assert!(rendered.contains("\"state\": \"regressed\""));
    assert!(!rendered.contains("ignored-seam"));

    let markdown = render_pr_evidence_ledger_markdown(&report);
    assert!(markdown.contains("src/guidance.rs:9"));
    assert!(markdown.contains("Coverage delta: 0.0"));
    Ok(())
}

#[test]
fn pr_evidence_ledger_covers_gate_and_baseline_route_fallbacks() -> Result<(), String> {
    let gate = r#"{
          "mode": "baseline-check",
          "status": "blocked",
          "summary": {"blocking": 1},
          "policy": {"acknowledgement_labels": ["ripr-waive"]},
          "decisions": [
            {
              "id": "gate-blocking",
              "decision": "blocking",
              "seam_id": "gate-seam",
              "evidence": {
                "missing_discriminator": "gate == true",
                "assertion_shape": "assert!(gate())",
                "recommended_test": "tests/gate.rs::case"
              }
            }
          ]
        }"#;
    let coverage = r#"{"coverage": {"delta_percent": 1.25}}"#;

    let gate_report = build_pr_evidence_ledger_report(PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "123".to_string(),
        base: "base".to_string(),
        head: "head".to_string(),
        labels: Vec::new(),
        gate_path: Some("gate.json".to_string()),
        baseline_delta_path: None,
        zero_status_path: None,
        pr_guidance_path: None,
        gap_ledger_path: None,
        recommendation_calibration_path: None,
        agent_receipt_path: None,
        coverage_path: Some("coverage.json".to_string()),
        history_path: None,
        gate_json: Some(Ok(gate.to_string())),
        baseline_delta_json: None,
        zero_status_json: None,
        pr_guidance_json: None,
        gap_ledger_json: None,
        recommendation_calibration_json: None,
        agent_receipt_json: None,
        coverage_json: Some(Ok(coverage.to_string())),
        history_json: None,
    });
    let gate_markdown = render_pr_evidence_ledger_markdown(&gate_report);
    assert!(gate_markdown.contains("- Identity: gate-seam"));
    assert!(gate_markdown.contains("Coverage delta: 1.25"));
    let gate_json = render_pr_evidence_ledger_json(&gate_report)?;
    assert!(gate_json.contains("\"source\": \"gate_decision\""));

    let delta = r#"{
          "delta": {"still_present": 1, "resolved": 0, "new_policy_eligible": 0, "acknowledged": 0, "suppressed": 1},
          "items": [
            {
              "bucket": "suppressed",
              "identity": {"id": "suppressed-id", "seam_id": "suppressed-seam"},
              "reason": "fixture suppression"
            },
            {
              "bucket": "still_present",
              "identity": {"seam_id": "baseline-seam"},
              "path": "src/baseline.rs",
              "missing_discriminator": "baseline == true",
              "suggested_test": {"assertion_shape": "assert!(baseline())"},
              "repair": {"verify_command": "ripr agent verify --json"}
            }
          ]
        }"#;
    let unsupported_coverage = "{}";
    let baseline_report = build_pr_evidence_ledger_report(PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "123".to_string(),
        base: "base".to_string(),
        head: "head".to_string(),
        labels: Vec::new(),
        gate_path: None,
        baseline_delta_path: Some("delta.json".to_string()),
        zero_status_path: None,
        pr_guidance_path: None,
        gap_ledger_path: None,
        recommendation_calibration_path: None,
        agent_receipt_path: None,
        coverage_path: Some("coverage.json".to_string()),
        history_path: None,
        gate_json: None,
        baseline_delta_json: Some(Ok(delta.to_string())),
        zero_status_json: None,
        pr_guidance_json: None,
        gap_ledger_json: None,
        recommendation_calibration_json: None,
        agent_receipt_json: None,
        coverage_json: Some(Ok(unsupported_coverage.to_string())),
        history_json: None,
    });
    let baseline_json = render_pr_evidence_ledger_json(&baseline_report)?;
    assert!(baseline_json.contains("\"source\": \"baseline_debt_delta\""));
    assert!(baseline_json.contains("fixture suppression"));
    assert!(baseline_json.contains("has no supported coverage/grip frontier fields"));
    Ok(())
}

// ── #3906: carried repair start, never a synthesized one ─────────────

const LEDGER_CARRIED_REPAIR: &str = "ripr agent repair --root . --seam-id seam-a --phase before";

#[derive(Default)]
struct LedgerSources {
    gate: Option<String>,
    delta: Option<String>,
    zero: Option<String>,
    guidance: Option<String>,
    gap_ledger: Option<String>,
}

fn ledger_route(sources: LedgerSources) -> Result<(serde_json::Value, String), String> {
    let path = |value: &Option<String>, name: &str| value.as_ref().map(|_| name.to_string());
    let report = build_pr_evidence_ledger_report(PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "123".to_string(),
        base: "base".to_string(),
        head: "head".to_string(),
        labels: Vec::new(),
        gate_path: path(&sources.gate, "gate.json"),
        baseline_delta_path: path(&sources.delta, "delta.json"),
        zero_status_path: path(&sources.zero, "zero.json"),
        pr_guidance_path: path(&sources.guidance, "comments.json"),
        gap_ledger_path: path(&sources.gap_ledger, "gap-ledger.json"),
        recommendation_calibration_path: None,
        agent_receipt_path: None,
        coverage_path: None,
        history_path: None,
        gate_json: sources.gate.map(Ok),
        baseline_delta_json: sources.delta.map(Ok),
        zero_status_json: sources.zero.map(Ok),
        pr_guidance_json: sources.guidance.map(Ok),
        gap_ledger_json: sources.gap_ledger.map(Ok),
        recommendation_calibration_json: None,
        agent_receipt_json: None,
        coverage_json: None,
        history_json: None,
    });
    let rendered = render_pr_evidence_ledger_json(&report)?;
    let value: serde_json::Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse ledger: {err}"))?;
    let markdown = render_pr_evidence_ledger_markdown(&report);
    let route = value
        .get("top_repair_route")
        .cloned()
        .ok_or_else(|| format!("missing top_repair_route: {rendered}"))?;
    Ok((route, format!("{rendered}\n{markdown}")))
}

fn assert_no_repair_loop_command(rendered: &str) {
    assert!(
        !rendered.contains("agent start"),
        "synthesized agent start: {rendered}"
    );
    assert!(
        !rendered.contains("agent repair"),
        "uncarried agent repair: {rendered}"
    );
}

fn assert_repair_start_leads(route: &serde_json::Value, rendered: &str) {
    assert_eq!(route["repair_command"], LEDGER_CARRIED_REPAIR);
    assert_eq!(route["agent_command"], LEDGER_CARRIED_REPAIR);
    assert!(rendered.contains(&format!("- Repair start: `{LEDGER_CARRIED_REPAIR}`\n")));
    // #3906 (F60-14): the after phase follows the start, and verify and
    // receipt are the manual alternative rather than peer next steps.
    assert!(
        rendered.contains(&format!(
            "- Repair start: `{LEDGER_CARRIED_REPAIR}`\n- {REPAIR_AFTER_PHASE_LABEL}: {REPAIR_AFTER_PHASE_STEP}\n"
        )),
        "{rendered}"
    );
    assert!(
        !rendered.contains("- Verify after the test edit:"),
        "{rendered}"
    );
    assert!(!rendered.contains("- Receipt after verify:"), "{rendered}");
    assert!(!rendered.contains("- Agent handoff:"), "{rendered}");
    assert!(!rendered.contains("agent start"), "{rendered}");
}

fn ledger_card(repair: Option<&str>) -> String {
    let mut llm_guidance = serde_json::json!({"verify_command": "ripr agent verify --json"});
    if let Some(repair) = repair {
        llm_guidance["repair_command"] = serde_json::Value::from(repair);
    }
    serde_json::json!({
        "comments": [{
            "seam_id": "seam-a",
            "placement": {"path": "src/a.rs", "line": 3},
            "receipt_command": "ripr agent receipt --root . --seam-id seam-a --json",
            "llm_guidance": llm_guidance
        }]
    })
    .to_string()
}

fn ledger_gate(repair: Option<&str>) -> String {
    let mut decision = serde_json::json!({
        "id": "gate-blocking",
        "decision": "blocking",
        "seam_id": "seam-a",
        "placement": {"path": "src/a.rs", "line": 3}
    });
    if let Some(repair) = repair {
        decision["repair_route"] = serde_json::json!({ "repair_command": repair });
    }
    serde_json::json!({
        "mode": "baseline-check",
        "status": "blocked",
        "summary": {"blocking": 1},
        "decisions": [decision]
    })
    .to_string()
}

#[test]
fn guidance_route_carries_repair_start_and_the_card_root_receipt() -> Result<(), String> {
    let (route, rendered) = ledger_route(LedgerSources {
        guidance: Some(ledger_card(None)),
        ..LedgerSources::default()
    })?;
    assert_eq!(route["source"], "pr_guidance");
    assert_eq!(route["seam_id"], "seam-a");
    assert!(route.get("repair_command").is_none());
    assert_eq!(route["agent_command"], serde_json::Value::Null);
    assert_eq!(
        route["receipt_command"], "ripr agent receipt --root . --seam-id seam-a --json",
        "review cards put receipt_command at the card root"
    );
    assert_no_repair_loop_command(&rendered);

    let (route, rendered) = ledger_route(LedgerSources {
        guidance: Some(ledger_card(Some(LEDGER_CARRIED_REPAIR))),
        ..LedgerSources::default()
    })?;
    assert_repair_start_leads(&route, &rendered);
    Ok(())
}

#[test]
fn card_and_gate_routes_carry_the_optional_complete_receipt_chain() -> Result<(), String> {
    let outcome = "ripr check --root . --mode draft --format json > target/ripr/workflow/analysis-outcome.json";
    let verify = "ripr agent verify --root . --before before.json --after after.json --json > target/ripr/workflow/agent-verify.json";
    let receipt = "ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id seam-a --json";
    for supplied in [None, Some(outcome)] {
        let mut guidance = serde_json::json!({"verify_command": verify});
        let mut gate_route = serde_json::json!({"seam_id": "seam-a", "verify_command": verify, "receipt_command": receipt});
        if let Some(command) = supplied {
            guidance["analysis_outcome_command"] = serde_json::json!(command);
            gate_route["analysis_outcome_command"] = serde_json::json!(command);
        }
        for sources in [
            LedgerSources { guidance: Some(serde_json::json!({
                "comments": [{"seam_id": "seam-a", "llm_guidance": guidance, "receipt_command": receipt}]
            }).to_string()), ..LedgerSources::default() },
            LedgerSources { gate: Some(serde_json::json!({
                "mode": "visible-only", "status": "advisory", "decisions": [{
                    "decision": "advisory", "seam_id": "seam-a", "repair_route": gate_route
                }]
            }).to_string()), ..LedgerSources::default() },
        ] {
            let (route, markdown) = ledger_route(sources)?;
            if route.get("verify_command").and_then(Value::as_str) != Some(verify)
                || route.get("receipt_command").and_then(Value::as_str) != Some(receipt)
            {
                return Err(format!("ledger replaced the producer's verify/receipt chain: {route}"));
            }
            match supplied {
                Some(command) if route.get("analysis_outcome_command").and_then(Value::as_str) == Some(command) && markdown.contains(command) => {}
                None if route.get("analysis_outcome_command").is_none() && !markdown.contains(outcome) => {}
                _ => return Err(format!("ledger lost or invented optional outcome: {route}")),
            }
        }
    }
    Ok(())
}

#[test]
fn gate_route_carries_only_the_gate_route_repair_start() -> Result<(), String> {
    let (route, rendered) = ledger_route(LedgerSources {
        gate: Some(ledger_gate(None)),
        ..LedgerSources::default()
    })?;
    assert_eq!(route["source"], "gate_decision");
    assert_eq!(route["seam_id"], "seam-a");
    assert_eq!(route["agent_command"], serde_json::Value::Null);
    assert_no_repair_loop_command(&rendered);

    let (route, rendered) = ledger_route(LedgerSources {
        gate: Some(ledger_gate(Some(LEDGER_CARRIED_REPAIR))),
        ..LedgerSources::default()
    })?;
    assert_eq!(route["source"], "gate_decision");
    assert_repair_start_leads(&route, &rendered);
    Ok(())
}

#[test]
fn gap_and_baseline_routes_name_no_repair_loop_command_for_a_seam_id() -> Result<(), String> {
    let gap_ledger = r#"{"gap_records":[{"gap_id":"gap:pr:a","seam_id":"seam-a","kind":"MissingBoundaryAssertion","language":"rust","language_status":"stable","scope":"pr_local","gap_state":"actionable","policy_state":"new","repairability":"repairable","anchor":{"file":"src/a.rs","line":3},"repair_route":{"route_kind":"AddBoundaryAssertion"},"verification_commands":["cargo xtask fixtures boundary_gap"]}]}"#;
    let (route, rendered) = ledger_route(LedgerSources {
        gap_ledger: Some(gap_ledger.to_string()),
        ..LedgerSources::default()
    })?;
    assert_eq!(route["source"], "gap_decision_ledger");
    assert_eq!(route["seam_id"], "seam-a");
    assert_eq!(route["verify_command"], "cargo xtask fixtures boundary_gap");
    assert_eq!(route["agent_command"], serde_json::Value::Null);
    assert_no_repair_loop_command(&rendered);

    let delta = r#"{"items":[{"bucket":"new_policy_eligible","identity":{"seam_id":"seam-a"},"path":"src/a.rs","line":3,"repair":{"verify_command":"ripr agent verify --json"}}]}"#;
    let (route, rendered) = ledger_route(LedgerSources {
        delta: Some(delta.to_string()),
        ..LedgerSources::default()
    })?;
    assert_eq!(route["source"], "baseline_debt_delta");
    assert_eq!(route["seam_id"], "seam-a");
    assert_eq!(route["agent_command"], serde_json::Value::Null);
    assert_no_repair_loop_command(&rendered);

    let zero = |repair: Option<&str>| {
        let mut route = serde_json::json!({
            "source": "baseline_debt_delta",
            "seam_id": "seam-a",
            "path": "src/a.rs",
            "line": 3,
            "agent_command": null
        });
        if let Some(repair) = repair {
            route["repair_command"] = serde_json::Value::from(repair);
            route["agent_command"] = serde_json::Value::from(repair);
        }
        serde_json::json!({ "kind": "ripr_zero_status", "repair_routes": [route] }).to_string()
    };
    let (route, rendered) = ledger_route(LedgerSources {
        zero: Some(zero(None)),
        ..LedgerSources::default()
    })?;
    assert_eq!(route["source"], "ripr_zero_status");
    assert_eq!(route["agent_command"], serde_json::Value::Null);
    assert_no_repair_loop_command(&rendered);
    let (route, rendered) = ledger_route(LedgerSources {
        zero: Some(zero(Some(LEDGER_CARRIED_REPAIR))),
        ..LedgerSources::default()
    })?;
    assert_repair_start_leads(&route, &rendered);
    Ok(())
}

#[test]
fn pr_evidence_ledger_reports_history_trends() -> Result<(), String> {
    let regressing = report_with_history(
        r#"{"movement":{"baseline_resolved":0,"new_policy_eligible":2},"waivers":[]}"#,
    );
    let stable = report_with_history(
        r#"{"movement":{"baseline_resolved":0,"new_policy_eligible":0},"waivers":[]}"#,
    );
    let unknown = report_with_history("");
    let invalid = report_with_history("{");

    assert!(render_pr_evidence_ledger_json(&regressing)?.contains("\"trend\": \"regressing\""));
    assert!(render_pr_evidence_ledger_json(&stable)?.contains("\"trend\": \"stable\""));
    assert!(render_pr_evidence_ledger_json(&unknown)?.contains("\"trend\": \"unknown\""));
    assert!(render_pr_evidence_ledger_json(&invalid)?.contains("contains an invalid JSONL record"));
    Ok(())
}

fn report_with_history(history: &str) -> super::PrEvidenceLedgerReport {
    build_pr_evidence_ledger_report(PrEvidenceLedgerInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1000".to_string(),
        pr_number: "123".to_string(),
        base: "base".to_string(),
        head: "head".to_string(),
        labels: Vec::new(),
        gate_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        pr_guidance_path: Some("comments.json".to_string()),
        gap_ledger_path: None,
        recommendation_calibration_path: None,
        agent_receipt_path: None,
        coverage_path: None,
        history_path: Some("history.jsonl".to_string()),
        gate_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        pr_guidance_json: Some(Ok(r#"{"comments":[]}"#.to_string())),
        gap_ledger_json: None,
        recommendation_calibration_json: None,
        agent_receipt_json: None,
        coverage_json: None,
        history_json: Some(Ok(history.to_string())),
    })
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
fn seam_only_agent_receipt_takes_its_canonical_gap_id_from_the_ledger() -> Result<(), String> {
    // #16329 audit row 12: a loop receipt names only its seam, so
    // repair_receipts[].canonical_gap_id stayed null even when the supplied
    // gap ledger maps that seam to exactly one canonical gap.
    let record = |seam: &str, canonical: &str| {
        serde_json::json!({
            "gap_id": format!("gap:pr:{seam}"),
            "canonical_gap_id": canonical,
            "seam_id": seam,
            "gap_state": "actionable",
            "repairability": "not_repairable",
        })
    };
    let receipt_gap_id = |records: Vec<Value>, receipt: &str| -> Result<Value, String> {
        let gap_ledger = serde_json::json!({
            "schema_version": "0.1",
            "kind": "gap_decision_ledger",
            "records": records,
        });
        let report = build_pr_evidence_ledger_report(PrEvidenceLedgerInput {
            root: ".".to_string(),
            generated_at: "unix_ms:1000".to_string(),
            pr_number: "123".to_string(),
            base: "base".to_string(),
            head: "head".to_string(),
            labels: Vec::new(),
            gate_path: None,
            baseline_delta_path: None,
            zero_status_path: None,
            pr_guidance_path: None,
            gap_ledger_path: Some("gap-ledger.json".to_string()),
            recommendation_calibration_path: None,
            agent_receipt_path: Some("agent-receipt.json".to_string()),
            coverage_path: None,
            history_path: None,
            gate_json: None,
            baseline_delta_json: None,
            zero_status_json: None,
            pr_guidance_json: None,
            gap_ledger_json: Some(Ok(gap_ledger.to_string())),
            recommendation_calibration_json: None,
            agent_receipt_json: Some(Ok(receipt.to_string())),
            coverage_json: None,
            history_json: None,
        });
        let rendered: Value = serde_json::from_str(&render_pr_evidence_ledger_json(&report)?)
            .map_err(|error| error.to_string())?;
        Ok(rendered["repair_receipts"][0]["canonical_gap_id"].clone())
    };
    let seam_only = r#"{"provenance": {"seam_id": "new", "movement": "improved"}}"#;

    let mapped = receipt_gap_id(
        vec![
            record("new", "gap:rust:pricing:new"),
            record("other", "gap:rust:pricing:other"),
        ],
        seam_only,
    )?;
    assert_eq!(mapped, Value::String("gap:rust:pricing:new".to_string()));

    // Two canonical ids for one seam: no guess.
    let ambiguous = receipt_gap_id(
        vec![
            record("new", "gap:rust:pricing:new"),
            record("new", "gap:rust:pricing:new-other"),
        ],
        seam_only,
    )?;
    assert_eq!(ambiguous, Value::Null);

    // The ledger does not map the receipt's seam.
    let unmapped = receipt_gap_id(vec![record("other", "gap:rust:pricing:other")], seam_only)?;
    assert_eq!(unmapped, Value::Null);

    // A receipt that names its own canonical id keeps it.
    let own = receipt_gap_id(
        vec![record("new", "gap:rust:pricing:new")],
        r#"{"provenance": {"seam_id": "new", "canonical_gap_id": "gap:rust:pricing:own", "movement": "improved"}}"#,
    )?;
    assert_eq!(own, Value::String("gap:rust:pricing:own".to_string()));
    Ok(())
}

/// A backtick in a command does not close the code span it is shown in.
#[test]
fn a_backtick_in_a_command_stays_inside_its_code_span() -> Result<(), String> {
    let command = "ripr agent repair 'a` ![x](https://example.com)'";
    let (_route, rendered) = ledger_route(LedgerSources {
        guidance: Some(ledger_card(Some(command))),
        ..LedgerSources::default()
    })?;
    assert!(
        rendered.contains(&format!("- Repair start: ``{command}``\n")),
        "{rendered}"
    );
    Ok(())
}
