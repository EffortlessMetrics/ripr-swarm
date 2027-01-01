#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcomeCounts, AnalysisOutcomeKind,
    AnalysisRecovery, AnalysisRecoveryKind, AnalysisStage,
};

fn test_incomplete_analysis_outcome(kind: AnalysisOutcomeKind) -> Result<AnalysisOutcome, String> {
    AnalysisOutcome::new(
        kind,
        crate::analysis_outcome::AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: 0,
            finding_count: 0,
        },
        vec![AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::AnalysisPipeline,
            AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, "inspect the failure")?,
        )],
    )
}

fn agent_verify_json() -> &'static str {
    r#"{
  "schema_version": "0.1",
  "tool": "ripr",
  "status": "advisory",
  "inputs": {
    "before": "target/ripr/workflow/before.repo-exposure.json",
    "after": "target/ripr/workflow/after.repo-exposure.json"
  },
  "summary": {
    "improved": 1,
    "changed": 1,
    "regressed": 1,
    "unchanged": 1,
    "new": 1,
    "resolved": 1
  },
  "changed_seams": [
    {
      "seam_id": "seam-a",
      "seam_kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 42,
      "before": "weakly_gripped",
      "after": "strongly_gripped",
      "change": "improved",
      "evidence_delta": ["missing discriminator no longer reported: threshold equality"]
    },
    {
      "seam_id": "seam-d",
      "seam_kind": "return_value",
      "file": "src/report.rs",
      "line": 21,
      "before": "ungripped",
      "after": "reachable_unrevealed",
      "change": "changed",
      "evidence_delta": ["new related test path"]
    },
    {
      "seam_id": "seam-e",
      "seam_kind": "field_value",
      "file": "src/profile.rs",
      "line": 7,
      "before": "weakly_gripped",
      "after": "ungripped",
      "change": "regressed",
      "evidence_delta": ["missing discriminator reappeared"]
    }
  ],
  "unchanged_seams": [
    {
      "seam_id": "seam-b",
      "seam_kind": "error_variant",
      "file": "src/auth.rs",
      "line": 9,
      "before": "weakly_gripped",
      "after": "weakly_gripped",
      "change": "unchanged",
      "evidence_delta": []
    }
  ],
  "new_gaps": [
    {
      "seam_id": "seam-c",
      "seam_kind": "call_presence",
      "file": "src/events.rs",
      "line": 12,
      "grip_class": "ungripped",
      "change": "new"
    }
  ],
  "resolved_gaps": [
    {
      "seam_id": "seam-f",
      "seam_kind": "predicate_boundary",
      "file": "src/flags.rs",
      "line": 31,
      "grip_class": "weakly_gripped",
      "change": "resolved"
    }
  ]
}"#
}

fn fixed_provenance() -> AgentReceiptProvenance {
    AgentReceiptProvenance {
        ripr_version: "0.8.0".to_string(),
        repo_root: ".".to_string(),
        config_fingerprint: Some("fnv1a64:4c94a2f6cfaa5c21".to_string()),
        command_template_version: "0.1".to_string(),
        generated_at: "unix_ms:1778179200000".to_string(),
        workflow_artifact: None,
        before_artifact: AgentReceiptArtifactProvenance {
            path: "target/ripr/workflow/before.repo-exposure.json".to_string(),
            sha256: "sha256:before".to_string(),
        },
        after_artifact: AgentReceiptArtifactProvenance {
            path: "target/ripr/workflow/after.repo-exposure.json".to_string(),
            sha256: "sha256:after".to_string(),
        },
        verify_artifact: AgentReceiptArtifactProvenance {
            path: "target/ripr/workflow/agent-verify.json".to_string(),
            sha256: "sha256:verify".to_string(),
        },
    }
}

fn render_receipt_value(seam_id: &str) -> Result<Value, String> {
    let rendered = render_agent_receipt_json(
        agent_verify_json(),
        "target/ripr/workflow/agent-verify.json".to_string(),
        seam_id,
        None,
        &[],
        fixed_provenance(),
    )?;
    serde_json::from_str(&rendered).map_err(|err| format!("receipt JSON should parse: {err}"))
}

fn assert_next_action(
    seam_id: &str,
    kind: &str,
    expected_summary: &str,
    expected_action: &str,
) -> Result<(), String> {
    let value = render_receipt_value(seam_id)?;
    let action = &value["summary"]["next_action"];

    assert_eq!(action["kind"], kind);
    assert_eq!(action["summary"], expected_summary);
    assert_eq!(action["recommended_action"], expected_action);
    Ok(())
}

fn render_with_bound_gap(bound_gap: Option<Value>, seam_id: &str) -> Result<Value, String> {
    let mut verify: Value = serde_json::from_str(agent_verify_json())
        .map_err(|err| format!("verify JSON should parse: {err}"))?;
    if let (Some(bound_gap), Some(object)) = (bound_gap, verify.as_object_mut()) {
        object.insert("bound_gap".to_string(), bound_gap);
    }
    let rendered = render_agent_receipt_value_json(
        &verify,
        "target/ripr/workflow/agent-verify.json".to_string(),
        seam_id,
        None,
        &[],
        fixed_provenance(),
        AgentReceiptAnalysisOutcome::Present(Box::new(test_complete_analysis_outcome()?)),
    )?;
    serde_json::from_str(&rendered).map_err(|err| format!("receipt JSON should parse: {err}"))
}

#[test]
fn receipt_carries_bound_gap_only_when_the_verify_closure_names_its_seam() -> Result<(), String> {
    let closed = serde_json::json!({
        "gap_id": "seam-a", "before_classification": "weakly_exposed",
        "after_classification": "exposed", "file": "src/a.ts", "line": 5, "closed": true
    });
    // Positive: the receipt repeats the closure it was issued over.
    let receipt = render_with_bound_gap(Some(closed.clone()), "seam-a")?;
    assert_eq!(receipt["bound_gap"], closed);
    // Negatives: no closure, another seam's closure, or a closure that
    // does not read `closed: true` never produce a `bound_gap` member.
    let mut open = closed.clone();
    open["closed"] = serde_json::json!(false);
    for (label, bound, seam) in [
        ("no bound gap", None, "seam-a"),
        ("another seam", Some(closed.clone()), "seam-b"),
        ("not closed", Some(open), "seam-a"),
    ] {
        let receipt = render_with_bound_gap(bound, seam)?;
        if receipt.get("bound_gap").is_some() {
            return Err(format!("{label}: receipt claimed a gap closure"));
        }
    }
    Ok(())
}

#[test]
fn agent_receipt_json_selects_changed_seam() -> Result<(), String> {
    let rendered = render_agent_receipt_json(
        agent_verify_json(),
        "target/ripr/workflow/agent-verify.json".to_string(),
        "seam-a",
        Some("tests::pricing_boundary"),
        &["cargo test pricing_boundary".to_string()],
        fixed_provenance(),
    )?;
    let value: Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("receipt JSON should parse: {err}"))?;

    assert_eq!(value["schema_version"], "0.5");
    assert_eq!(value["seam"]["seam_id"], "seam-a");
    assert_eq!(value["seam"]["before"], "weakly_gripped");
    assert_eq!(value["seam"]["after"], "strongly_gripped");
    assert_eq!(value["seam"]["change"], "improved");
    assert_eq!(value["provenance"]["ripr_version"], "0.8.0");
    assert_eq!(value["provenance"]["repo_root"], ".");
    assert_eq!(
        value["provenance"]["config_fingerprint"],
        "fnv1a64:4c94a2f6cfaa5c21"
    );
    assert_eq!(value["provenance"]["command_template_version"], "0.1");
    assert_eq!(value["provenance"]["generated_at"], "unix_ms:1778179200000");
    assert_eq!(value["provenance"]["before_class"], "weakly_gripped");
    assert_eq!(value["provenance"]["after_class"], "strongly_gripped");
    assert_eq!(value["provenance"]["movement"], "improved");
    assert_eq!(
        value["provenance"]["before_artifact"]["sha256"],
        "sha256:before"
    );
    assert_eq!(
        value["provenance"]["limits"]["runtime_mutation_execution"],
        false
    );
    assert_eq!(value["test_changed"], "tests::pricing_boundary");
    assert_eq!(
        value["verification"]["commands_run"][0],
        "cargo test pricing_boundary"
    );
    assert!(
        value["summary"]["next_recommendation"]
            .as_str()
            .unwrap_or_default()
            .contains("attach this receipt")
    );
    assert_eq!(value["summary"]["next_action"]["kind"], "improved");
    assert_eq!(
        value["summary"]["receipt_state"],
        "receipt_movement_improved"
    );
    Ok(())
}

/// #3797 control 6: a focused test that fails `cargo test` still moves
/// static grip, and the receipt cannot tell it from a passing one. So the
/// improved guidance must never tell the agent to keep a test ripr did not
/// run, and the verification axis stays `verification_not_run` even when
/// the caller reports commands it ran.
#[test]
fn improved_receipt_does_not_keep_a_test_ripr_did_not_run() -> Result<(), String> {
    for commands_run in [Vec::new(), vec!["cargo test pricing_boundary".to_string()]] {
        let rendered = render_agent_receipt_json(
            agent_verify_json(),
            "target/ripr/workflow/agent-verify.json".to_string(),
            "seam-a",
            Some("tests::pricing_boundary"),
            &commands_run,
            fixed_provenance(),
        )?;
        let value: Value = serde_json::from_str(&rendered)
            .map_err(|err| format!("receipt JSON should parse: {err}"))?;

        assert_eq!(value["status"], "advisory");
        assert_eq!(value["seam"]["change"], "improved");
        assert_eq!(value["verification"]["status"], "verification_not_run");
        assert_eq!(
            value["verification"]["non_claims"],
            serde_json::json!(["static_only_assurance"])
        );
        for field in [
            &value["summary"]["next_recommendation"],
            &value["summary"]["next_action"]["recommended_action"],
        ] {
            let text = field.as_str().unwrap_or_default();
            assert!(!text.starts_with("Keep"), "{text}");
            assert!(text.contains("keep it only if it passes"), "{text}");
            assert!(text.contains("did not run it"), "{text}");
        }
    }
    Ok(())
}

#[test]
fn agent_receipt_json_selects_new_gap() -> Result<(), String> {
    let rendered = render_agent_receipt_json(
        agent_verify_json(),
        "target/ripr/workflow/agent-verify.json".to_string(),
        "seam-c",
        None,
        &[],
        fixed_provenance(),
    )?;
    let value: Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("receipt JSON should parse: {err}"))?;

    assert_eq!(value["seam"]["seam_id"], "seam-c");
    assert_eq!(value["seam"]["grip_class"], "ungripped");
    assert_eq!(value["seam"]["change"], "new");
    assert_eq!(value["provenance"]["before_class"], Value::Null);
    assert_eq!(value["provenance"]["after_class"], "ungripped");
    assert_eq!(value["test_changed"], Value::Null);
    assert_eq!(value["summary"]["next_action"]["kind"], "new_gap");
    Ok(())
}

#[test]
fn agent_receipt_guidance_covers_improved_state() -> Result<(), String> {
    assert_next_action(
        "seam-a",
        "improved",
        "Static grip improved.",
        "Run the focused test and keep it only if it passes; ripr did not run it. Then include this receipt in review.",
    )
}

#[test]
fn agent_receipt_guidance_covers_changed_state() -> Result<(), String> {
    assert_next_action(
        "seam-d",
        "changed",
        "Static evidence changed without a higher grip class.",
        "Inspect the evidence delta and strengthen the discriminator named by the packet.",
    )
}

#[test]
fn agent_receipt_guidance_covers_regressed_state() -> Result<(), String> {
    assert_next_action(
        "seam-e",
        "regressed",
        "Static grip regressed.",
        "Revisit the test or code change before merge.",
    )
}

#[test]
fn agent_receipt_guidance_covers_unchanged_state() -> Result<(), String> {
    assert_next_action(
        "seam-b",
        "unchanged",
        "Static grip did not improve.",
        "Add the missing discriminator or stronger assertion named by the packet.",
    )
}

#[test]
fn agent_receipt_guidance_covers_new_gap_state() -> Result<(), String> {
    assert_next_action(
        "seam-c",
        "new_gap",
        "A new static seam gap is present.",
        "Generate a fresh packet or brief for this seam.",
    )
}

#[test]
fn agent_receipt_guidance_covers_resolved_state() -> Result<(), String> {
    assert_next_action(
        "seam-f",
        "resolved",
        "The seam disappeared from the after snapshot.",
        "Confirm the seam disappeared intentionally before relying on this receipt.",
    )
}

#[test]
fn agent_receipt_input_paths_extracts_verify_snapshot_paths() -> Result<(), String> {
    let paths = agent_receipt_input_paths(agent_verify_json())?;

    assert_eq!(
        paths.before,
        "target/ripr/workflow/before.repo-exposure.json"
    );
    assert_eq!(paths.after, "target/ripr/workflow/after.repo-exposure.json");
    Ok(())
}

/// #5250: minimal verify document holding one `unchanged` seam whose
/// evidence moved. `after_signals` is the raw JSON fragment for the
/// after-side signal fields (or empty for a document that predates
/// them); `delta_line` is the single `evidence_delta` entry.
fn unchanged_class_verify_json(after_signals: &str, delta_line: &str) -> String {
    format!(
        r#"{{"inputs": {{"before": "target/ripr/workflow/before.repo-exposure.json", "after": "target/ripr/workflow/after.repo-exposure.json"}}, "changed_seams": [], "unchanged_seams": [{{"seam_id": "seam-static", "seam_kind": "predicate_boundary", "file": "src/pricing.rs", "line": 42, "before": "weakly_gripped", "after": "weakly_gripped", "change": "unchanged", "evidence_delta": ["{delta_line}"]{after_signals}}}], "new_gaps": [], "resolved_gaps": []}}"#
    )
}

fn render_static_receipt(verify_json: &str) -> Result<Value, String> {
    let rendered = render_agent_receipt_json(
        verify_json,
        "target/ripr/workflow/agent-verify.json".to_string(),
        "seam-static",
        None,
        &[],
        fixed_provenance(),
    )?;
    serde_json::from_str(&rendered).map_err(|err| format!("receipt JSON should parse: {err}"))
}

#[test]
fn agent_receipt_json_errors_when_seam_is_missing() {
    assert_eq!(
        render_agent_receipt_json(
            agent_verify_json(),
            "target/ripr/workflow/agent-verify.json".to_string(),
            "missing",
            None,
            &[],
            fixed_provenance(),
        ),
        Err("agent receipt seam_id missing was not found in agent verify JSON; pass a --seam-id that the verify JSON lists".to_string())
    );
}

#[test]
fn agent_receipt_unchanged_class_satisfied_discriminator_names_gate() -> Result<(), String> {
    // Satisfaction needs both an explicitly empty missing list and a
    // `yes` discriminate leg: several seam kinds never name missing
    // discriminators while their oracle stays weak.
    let verify = unchanged_class_verify_json(
        r#", "after_missing_discriminators": [], "after_discriminate_state": "yes", "after_open_legs": ["observe (weak)"]"#,
        "missing discriminator no longer reported: threshold equality",
    );
    let value = render_static_receipt(&verify)?;
    let expected: Value = serde_json::from_str(
        r#"{
  "analysis_outcome": {
    "analysis_complete": true,
    "outcome": {
      "claim_boundary": "Static analysis outcome only; no correctness, test-adequacy, runtime-execution, or merge-readiness claim.",
      "counts": {
        "candidate_line_count": 1,
        "changed_file_count": 1,
        "changed_line_count": 1,
        "finding_count": 0,
        "probe_count": 1
      },
      "identity": {
        "base_revision": null,
        "config_identity": null,
        "git_candidate_subject": null,
        "input_identity": null,
        "repository_identity": null,
        "root_identity": null,
        "snapshot_identity": null
      },
      "kind": "complete_no_findings",
      "limitations": [],
      "schema_version": "0.1"
    },
    "semantic_digest": "sha256:89c2c6fad1805d30efd0b9e5ae55ab26e04836e4fe2b82b5fbd19abfa993039a"
  },
  "analysis_outcome_error": null,
  "analysis_outcome_status": "complete",
  "inputs": {
    "after": "target/ripr/workflow/after.repo-exposure.json",
    "agent_verify_json": "target/ripr/workflow/agent-verify.json",
    "before": "target/ripr/workflow/before.repo-exposure.json"
  },
  "provenance": {
    "after_artifact": {
      "path": "target/ripr/workflow/after.repo-exposure.json",
      "sha256": "sha256:after"
    },
    "after_class": "weakly_gripped",
    "before_artifact": {
      "path": "target/ripr/workflow/before.repo-exposure.json",
      "sha256": "sha256:before"
    },
    "before_class": "weakly_gripped",
    "command_template_version": "0.1",
    "config_fingerprint": "fnv1a64:4c94a2f6cfaa5c21",
    "generated_at": "unix_ms:1778179200000",
    "limits": {
      "runtime_adequacy_claim": false,
      "runtime_mutation_execution": false,
      "static_artifact_relationship": true
    },
    "movement": "unchanged",
    "repo_root": ".",
    "ripr_version": "0.8.0",
    "seam_id": "seam-static",
    "verify_artifact": {
      "path": "target/ripr/workflow/agent-verify.json",
      "sha256": "sha256:verify"
    },
    "workflow_artifact": null
  },
  "schema_version": "0.5",
  "seam": {
    "after": "weakly_gripped",
    "before": "weakly_gripped",
    "change": "unchanged",
    "evidence_delta": [
      "missing discriminator no longer reported: threshold equality"
    ],
    "file": "src/pricing.rs",
    "grip_class": null,
    "guidance_note": "The missing discriminators are satisfied and static evidence moved (see `seam.evidence_delta`), but the grip class stayed `weakly_gripped`; the class is gated by observe (weak).",
    "line": 42,
    "seam_id": "seam-static",
    "seam_kind": "predicate_boundary"
  },
  "status": "advisory",
  "summary": {
    "next_action": {
      "kind": "unchanged",
      "recommended_action": "The missing discriminators are satisfied and static evidence moved (see `seam.evidence_delta`), but the grip class stayed `weakly_gripped`; the class is gated by observe (weak). Investigate the gate, then rerun agent verify.",
      "summary": "Static grip did not improve."
    },
    "next_recommendation": "The missing discriminators are satisfied and static evidence moved (see `seam.evidence_delta`), but the grip class stayed `weakly_gripped`; the class is gated by observe (weak). Investigate the gate, then rerun agent verify.",
    "receipt_state": "receipt_movement_unchanged",
    "remaining_gap": "Static grip class did not move."
  },
  "test_changed": null,
  "tool": "ripr",
  "verification": {
    "commands_run": [],
    "non_claims": [
      "static_only_assurance"
    ],
    "status": "verification_not_run"
  }
}"#,
    )
    .map_err(|err| format!("expected receipt should parse: {err}"))?;

    assert_eq!(value, expected);
    assert!(
        value["summary"]["next_recommendation"]
            .as_str()
            .unwrap_or_default()
            .contains("gated by observe (weak)")
    );
    Ok(())
}

#[test]
fn agent_receipt_unchanged_class_weak_discriminate_keeps_strengthen_guidance() -> Result<(), String>
{
    // An empty missing list with a weak discriminate leg must not read
    // as satisfied: several seam kinds never name missing
    // discriminators while their oracle stays weak. The note names the
    // weak leg and the next steps keep the strengthen instruction.
    let verify = unchanged_class_verify_json(
        r#", "after_missing_discriminators": [], "after_discriminate_state": "weak", "after_open_legs": ["discriminate (weak)"]"#,
        "missing discriminator no longer reported: threshold equality",
    );
    let value = render_static_receipt(&verify)?;
    let expected: Value = serde_json::from_str(
        r#"{
  "analysis_outcome": {
    "analysis_complete": true,
    "outcome": {
      "claim_boundary": "Static analysis outcome only; no correctness, test-adequacy, runtime-execution, or merge-readiness claim.",
      "counts": {
        "candidate_line_count": 1,
        "changed_file_count": 1,
        "changed_line_count": 1,
        "finding_count": 0,
        "probe_count": 1
      },
      "identity": {
        "base_revision": null,
        "config_identity": null,
        "git_candidate_subject": null,
        "input_identity": null,
        "repository_identity": null,
        "root_identity": null,
        "snapshot_identity": null
      },
      "kind": "complete_no_findings",
      "limitations": [],
      "schema_version": "0.1"
    },
    "semantic_digest": "sha256:89c2c6fad1805d30efd0b9e5ae55ab26e04836e4fe2b82b5fbd19abfa993039a"
  },
  "analysis_outcome_error": null,
  "analysis_outcome_status": "complete",
  "inputs": {
    "after": "target/ripr/workflow/after.repo-exposure.json",
    "agent_verify_json": "target/ripr/workflow/agent-verify.json",
    "before": "target/ripr/workflow/before.repo-exposure.json"
  },
  "provenance": {
    "after_artifact": {
      "path": "target/ripr/workflow/after.repo-exposure.json",
      "sha256": "sha256:after"
    },
    "after_class": "weakly_gripped",
    "before_artifact": {
      "path": "target/ripr/workflow/before.repo-exposure.json",
      "sha256": "sha256:before"
    },
    "before_class": "weakly_gripped",
    "command_template_version": "0.1",
    "config_fingerprint": "fnv1a64:4c94a2f6cfaa5c21",
    "generated_at": "unix_ms:1778179200000",
    "limits": {
      "runtime_adequacy_claim": false,
      "runtime_mutation_execution": false,
      "static_artifact_relationship": true
    },
    "movement": "unchanged",
    "repo_root": ".",
    "ripr_version": "0.8.0",
    "seam_id": "seam-static",
    "verify_artifact": {
      "path": "target/ripr/workflow/agent-verify.json",
      "sha256": "sha256:verify"
    },
    "workflow_artifact": null
  },
  "schema_version": "0.5",
  "seam": {
    "after": "weakly_gripped",
    "before": "weakly_gripped",
    "change": "unchanged",
    "evidence_delta": [
      "missing discriminator no longer reported: threshold equality"
    ],
    "file": "src/pricing.rs",
    "grip_class": null,
    "guidance_note": "Static evidence moved (see `seam.evidence_delta`) but the grip class stayed `weakly_gripped`; the discriminate leg is still weak.",
    "line": 42,
    "seam_id": "seam-static",
    "seam_kind": "predicate_boundary"
  },
  "status": "advisory",
  "summary": {
    "next_action": {
      "kind": "unchanged",
      "recommended_action": "Static evidence moved (see `seam.evidence_delta`) but the grip class stayed `weakly_gripped`; the discriminate leg is still weak. Strengthen the oracle asserting the changed behavior, then rerun agent verify.",
      "summary": "Static grip did not improve."
    },
    "next_recommendation": "Static evidence moved (see `seam.evidence_delta`) but the grip class stayed `weakly_gripped`; the discriminate leg is still weak. Strengthen the oracle asserting the changed behavior, then rerun agent verify.",
    "receipt_state": "receipt_movement_unchanged",
    "remaining_gap": "Static grip class did not move."
  },
  "test_changed": null,
  "tool": "ripr",
  "verification": {
    "commands_run": [],
    "non_claims": [
      "static_only_assurance"
    ],
    "status": "verification_not_run"
  }
}"#,
    )
    .map_err(|err| format!("expected receipt should parse: {err}"))?;

    assert_eq!(value, expected);
    assert!(
        !value["seam"]["guidance_note"]
            .as_str()
            .unwrap_or_default()
            .contains("satisfied")
    );
    Ok(())
}

#[test]
fn agent_receipt_unchanged_class_unrecorded_discriminate_stays_unknown() -> Result<(), String> {
    // An empty missing list with no recorded discriminate state must
    // not read as satisfied either: the note says satisfaction is
    // unknown and the generic next steps stay.
    let verify = unchanged_class_verify_json(
        r#", "after_missing_discriminators": [], "after_discriminate_state": null, "after_open_legs": ["reach (not recorded)", "activate (not recorded)", "propagate (not recorded)", "observe (not recorded)", "discriminate (not recorded)"]"#,
        "missing discriminator no longer reported: threshold equality",
    );
    let value = render_static_receipt(&verify)?;
    let expected: Value = serde_json::from_str(
        r#"{
  "analysis_outcome": {
    "analysis_complete": true,
    "outcome": {
      "claim_boundary": "Static analysis outcome only; no correctness, test-adequacy, runtime-execution, or merge-readiness claim.",
      "counts": {
        "candidate_line_count": 1,
        "changed_file_count": 1,
        "changed_line_count": 1,
        "finding_count": 0,
        "probe_count": 1
      },
      "identity": {
        "base_revision": null,
        "config_identity": null,
        "git_candidate_subject": null,
        "input_identity": null,
        "repository_identity": null,
        "root_identity": null,
        "snapshot_identity": null
      },
      "kind": "complete_no_findings",
      "limitations": [],
      "schema_version": "0.1"
    },
    "semantic_digest": "sha256:89c2c6fad1805d30efd0b9e5ae55ab26e04836e4fe2b82b5fbd19abfa993039a"
  },
  "analysis_outcome_error": null,
  "analysis_outcome_status": "complete",
  "inputs": {
    "after": "target/ripr/workflow/after.repo-exposure.json",
    "agent_verify_json": "target/ripr/workflow/agent-verify.json",
    "before": "target/ripr/workflow/before.repo-exposure.json"
  },
  "provenance": {
    "after_artifact": {
      "path": "target/ripr/workflow/after.repo-exposure.json",
      "sha256": "sha256:after"
    },
    "after_class": "weakly_gripped",
    "before_artifact": {
      "path": "target/ripr/workflow/before.repo-exposure.json",
      "sha256": "sha256:before"
    },
    "before_class": "weakly_gripped",
    "command_template_version": "0.1",
    "config_fingerprint": "fnv1a64:4c94a2f6cfaa5c21",
    "generated_at": "unix_ms:1778179200000",
    "limits": {
      "runtime_adequacy_claim": false,
      "runtime_mutation_execution": false,
      "static_artifact_relationship": true
    },
    "movement": "unchanged",
    "repo_root": ".",
    "ripr_version": "0.8.0",
    "seam_id": "seam-static",
    "verify_artifact": {
      "path": "target/ripr/workflow/agent-verify.json",
      "sha256": "sha256:verify"
    },
    "workflow_artifact": null
  },
  "schema_version": "0.5",
  "seam": {
    "after": "weakly_gripped",
    "before": "weakly_gripped",
    "change": "unchanged",
    "evidence_delta": [
      "missing discriminator no longer reported: threshold equality"
    ],
    "file": "src/pricing.rs",
    "grip_class": null,
    "guidance_note": "Static evidence moved (see `seam.evidence_delta`) but the grip class stayed `weakly_gripped`; the discriminate state was not recorded, so satisfaction is unknown; inspect the seam packet.",
    "line": 42,
    "seam_id": "seam-static",
    "seam_kind": "predicate_boundary"
  },
  "status": "advisory",
  "summary": {
    "next_action": {
      "kind": "unchanged",
      "recommended_action": "Add the missing discriminator or stronger assertion named by the packet.",
      "summary": "Static grip did not improve."
    },
    "next_recommendation": "Add or strengthen the missing discriminator named by the seam packet, then rerun agent verify.",
    "receipt_state": "receipt_movement_unchanged",
    "remaining_gap": "Static grip class did not move."
  },
  "test_changed": null,
  "tool": "ripr",
  "verification": {
    "commands_run": [],
    "non_claims": [
      "static_only_assurance"
    ],
    "status": "verification_not_run"
  }
}"#,
    )
    .map_err(|err| format!("expected receipt should parse: {err}"))?;

    assert_eq!(value, expected);
    Ok(())
}

#[test]
fn agent_receipt_unchanged_class_missing_discriminator_keeps_add_discriminator_guidance()
-> Result<(), String> {
    // Removal control for the satisfied case above: without the new
    // test the discriminator is still missing, so the generic
    // add-discriminator guidance must stay.
    let verify = unchanged_class_verify_json(
        r#", "after_missing_discriminators": ["threshold equality"], "after_discriminate_state": "weak", "after_open_legs": ["discriminate (weak)"]"#,
        "missing discriminator still reported: threshold equality",
    );
    let value = render_static_receipt(&verify)?;
    let expected: Value = serde_json::from_str(
        r#"{
  "analysis_outcome": {
    "analysis_complete": true,
    "outcome": {
      "claim_boundary": "Static analysis outcome only; no correctness, test-adequacy, runtime-execution, or merge-readiness claim.",
      "counts": {
        "candidate_line_count": 1,
        "changed_file_count": 1,
        "changed_line_count": 1,
        "finding_count": 0,
        "probe_count": 1
      },
      "identity": {
        "base_revision": null,
        "config_identity": null,
        "git_candidate_subject": null,
        "input_identity": null,
        "repository_identity": null,
        "root_identity": null,
        "snapshot_identity": null
      },
      "kind": "complete_no_findings",
      "limitations": [],
      "schema_version": "0.1"
    },
    "semantic_digest": "sha256:89c2c6fad1805d30efd0b9e5ae55ab26e04836e4fe2b82b5fbd19abfa993039a"
  },
  "analysis_outcome_error": null,
  "analysis_outcome_status": "complete",
  "inputs": {
    "after": "target/ripr/workflow/after.repo-exposure.json",
    "agent_verify_json": "target/ripr/workflow/agent-verify.json",
    "before": "target/ripr/workflow/before.repo-exposure.json"
  },
  "provenance": {
    "after_artifact": {
      "path": "target/ripr/workflow/after.repo-exposure.json",
      "sha256": "sha256:after"
    },
    "after_class": "weakly_gripped",
    "before_artifact": {
      "path": "target/ripr/workflow/before.repo-exposure.json",
      "sha256": "sha256:before"
    },
    "before_class": "weakly_gripped",
    "command_template_version": "0.1",
    "config_fingerprint": "fnv1a64:4c94a2f6cfaa5c21",
    "generated_at": "unix_ms:1778179200000",
    "limits": {
      "runtime_adequacy_claim": false,
      "runtime_mutation_execution": false,
      "static_artifact_relationship": true
    },
    "movement": "unchanged",
    "repo_root": ".",
    "ripr_version": "0.8.0",
    "seam_id": "seam-static",
    "verify_artifact": {
      "path": "target/ripr/workflow/agent-verify.json",
      "sha256": "sha256:verify"
    },
    "workflow_artifact": null
  },
  "schema_version": "0.5",
  "seam": {
    "after": "weakly_gripped",
    "before": "weakly_gripped",
    "change": "unchanged",
    "evidence_delta": [
      "missing discriminator still reported: threshold equality"
    ],
    "file": "src/pricing.rs",
    "grip_class": null,
    "guidance_note": "Static evidence moved (see `seam.evidence_delta`) but the grip class stayed `weakly_gripped`; 1 discriminator is still missing (threshold equality).",
    "line": 42,
    "seam_id": "seam-static",
    "seam_kind": "predicate_boundary"
  },
  "status": "advisory",
  "summary": {
    "next_action": {
      "kind": "unchanged",
      "recommended_action": "Add the missing discriminator or stronger assertion named by the packet.",
      "summary": "Static grip did not improve."
    },
    "next_recommendation": "Add or strengthen the missing discriminator named by the seam packet, then rerun agent verify.",
    "receipt_state": "receipt_movement_unchanged",
    "remaining_gap": "Static grip class did not move."
  },
  "test_changed": null,
  "tool": "ripr",
  "verification": {
    "commands_run": [],
    "non_claims": [
      "static_only_assurance"
    ],
    "status": "verification_not_run"
  }
}"#,
    )
    .map_err(|err| format!("expected receipt should parse: {err}"))?;

    assert_eq!(value, expected);
    assert!(
        value["summary"]["next_action"]["recommended_action"]
            .as_str()
            .unwrap_or_default()
            .contains("Add the missing discriminator")
    );
    Ok(())
}

#[test]
fn agent_receipt_guidance_evidence_delta_reference_resolves_in_receipt() -> Result<(), String> {
    // The guidance names the field holding the movement it cites; the
    // receipt has no top-level `evidence_delta`, so the named path must
    // exist and be non-empty on every arm that cites it.
    let signal_sets = [
        r#", "after_missing_discriminators": [], "after_discriminate_state": "yes", "after_open_legs": ["observe (weak)"]"#,
        r#", "after_missing_discriminators": [], "after_discriminate_state": "weak", "after_open_legs": []"#,
        r#", "after_missing_discriminators": [], "after_open_legs": []"#,
        r#", "after_missing_discriminators": ["threshold equality"], "after_discriminate_state": "weak", "after_open_legs": []"#,
    ];
    for signals in signal_sets {
        let verify = unchanged_class_verify_json(
            signals,
            "missing discriminator no longer reported: threshold equality",
        );
        let value = render_static_receipt(&verify)?;
        assert!(value.get("evidence_delta").is_none());
        let note = value["seam"]["guidance_note"]
            .as_str()
            .ok_or("guidance_note should be present")?;
        assert!(note.contains("`seam.evidence_delta`"), "{note}");
        let delta = value["seam"]["evidence_delta"]
            .as_array()
            .ok_or("seam.evidence_delta should be an array")?;
        assert!(!delta.is_empty());
    }
    Ok(())
}

#[test]
fn agent_receipt_guidance_note_stays_null_outside_unchanged_with_movement() -> Result<(), String> {
    // #5250: the refined note only annotates `unchanged` seams whose
    // evidence moved. Other buckets stay `null` even when they carry
    // after-side signals, and true no-movement stays `null`.
    let improved = render_receipt_value("seam-a")?;
    assert!(improved["seam"]["guidance_note"].is_null());
    let quiet = render_receipt_value("seam-b")?;
    assert!(quiet["seam"]["guidance_note"].is_null());

    let verify = unchanged_class_verify_json(
        r#", "after_missing_discriminators": [], "after_open_legs": []"#,
        "missing discriminator no longer reported: threshold equality",
    )
    .replace(r#""change": "unchanged""#, r#""change": "improved""#);
    let value = render_static_receipt(&verify)?;
    assert!(value["seam"]["guidance_note"].is_null());
    Ok(())
}

#[test]
fn agent_receipt_unchanged_class_null_missing_list_stays_generic() -> Result<(), String> {
    // #5250 review: a movement `null` (the after snapshot never
    // recorded the field) must not read as an explicitly satisfied
    // empty list.
    let verify = unchanged_class_verify_json(
        r#", "after_missing_discriminators": null, "after_discriminate_state": "yes", "after_open_legs": []"#,
        "missing discriminator no longer reported: threshold equality",
    );
    let value = render_static_receipt(&verify)?;

    assert!(value["seam"]["guidance_note"].is_null());
    assert_eq!(
        value["summary"]["next_recommendation"],
        "Add or strengthen the missing discriminator named by the seam packet, then rerun agent verify."
    );
    Ok(())
}

#[test]
fn agent_receipt_unchanged_class_without_after_signals_stays_generic() -> Result<(), String> {
    // Verify documents that predate the after-signals keep the
    // fail-safe generic guidance (no refined note).
    let verify = unchanged_class_verify_json(
        "",
        "missing discriminator no longer reported: threshold equality",
    );
    let value = render_static_receipt(&verify)?;

    assert!(value["seam"]["guidance_note"].is_null());
    assert_eq!(
        value["summary"]["next_recommendation"],
        "Add or strengthen the missing discriminator named by the seam packet, then rerun agent verify."
    );
    assert_eq!(
        value["summary"]["next_action"]["recommended_action"],
        "Add the missing discriminator or stronger assertion named by the packet."
    );
    Ok(())
}

#[test]
fn agent_receipt_preserves_incomplete_typed_outcome_and_digest() -> Result<(), String> {
    let outcome = test_incomplete_analysis_outcome(AnalysisOutcomeKind::UnsupportedInput)?;
    let rendered = render_agent_receipt_value_json(
        &serde_json::from_str(agent_verify_json()).map_err(|error| error.to_string())?,
        "target/ripr/workflow/agent-verify.json".to_string(),
        "seam-a",
        None,
        &[],
        fixed_provenance(),
        AgentReceiptAnalysisOutcome::Present(Box::new(outcome)),
    )?;
    let value: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert_eq!(value["status"], "incomplete");
    assert_eq!(value["analysis_outcome_status"], "incomplete");
    assert_eq!(value["analysis_outcome"]["analysis_complete"], false);
    assert_eq!(
        value["analysis_outcome"]["outcome"]["kind"],
        "unsupported_input"
    );
    assert_eq!(
        value["analysis_outcome"]["outcome"]["limitations"][0]["kind"],
        "producer_failure"
    );
    assert!(value["analysis_outcome"]["semantic_digest"].is_string());
    Ok(())
}

#[test]
fn agent_receipt_keeps_distinct_outcome_digests() -> Result<(), String> {
    let verify: Value =
        serde_json::from_str(agent_verify_json()).map_err(|error| error.to_string())?;
    let mut digests = Vec::new();
    for kind in [
        AnalysisOutcomeKind::UnsupportedInput,
        AnalysisOutcomeKind::PartialWithLimitations,
    ] {
        let outcome = test_incomplete_analysis_outcome(kind)?;
        let rendered = render_agent_receipt_value_json(
            &verify,
            "target/ripr/workflow/agent-verify.json".to_string(),
            "seam-a",
            None,
            &[],
            fixed_provenance(),
            AgentReceiptAnalysisOutcome::Present(Box::new(outcome)),
        )?;
        let value: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
        digests.push(
            value["analysis_outcome"]["semantic_digest"]
                .as_str()
                .ok_or_else(|| "expected semantic digest".to_string())?
                .to_string(),
        );
    }
    assert_ne!(digests[0], digests[1]);
    Ok(())
}

#[test]
fn agent_receipt_does_not_look_clean_without_producer_evidence() -> Result<(), String> {
    let rendered = render_agent_receipt_value_json(
        &serde_json::from_str(agent_verify_json()).map_err(|error| error.to_string())?,
        "target/ripr/workflow/agent-verify.json".to_string(),
        "seam-a",
        None,
        &[],
        fixed_provenance(),
        AgentReceiptAnalysisOutcome::Unavailable {
            status: AgentReceiptUnavailableStatus::Missing,
            reason: "producer artifact is missing".to_string(),
        },
    )?;
    let value: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert_eq!(value["status"], "incomplete");
    assert_eq!(value["analysis_outcome_status"], "missing");
    assert_eq!(value["analysis_outcome"], Value::Null);
    assert_eq!(
        value["analysis_outcome_error"],
        "producer artifact is missing"
    );
    Ok(())
}

#[test]
fn agent_receipt_marks_malformed_or_stale_evidence_invalid() -> Result<(), String> {
    let status = AgentReceiptUnavailableStatus::Invalid;
    let rendered = render_agent_receipt_value_json(
        &serde_json::from_str(agent_verify_json()).map_err(|error| error.to_string())?,
        "target/ripr/workflow/agent-verify.json".to_string(),
        "seam-a",
        None,
        &[],
        fixed_provenance(),
        AgentReceiptAnalysisOutcome::Unavailable {
            status,
            reason: "producer identity is stale".to_string(),
        },
    )?;
    let value: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert_eq!(value["status"], "invalid");
    assert_eq!(value["analysis_outcome_status"], status.as_str());
    assert_eq!(value["analysis_outcome"], Value::Null);
    Ok(())
}

/// The reading consumers use to call a repair loop complete is tied to the
/// fields this module renders: only an `advisory` receipt whose grip
/// improved shows the gap closed; an `invalid` one with the same movement
/// does not, and unchanged, changed, or regressed movement leaves the gap
/// open whatever the status. A new or resolved seam is neither.
#[test]
fn agent_receipt_reading_ties_gap_closure_to_status_and_movement() -> Result<(), String> {
    let verify: Value =
        serde_json::from_str(agent_verify_json()).map_err(|error| error.to_string())?;
    let render = |seam_id: &str, analysis_outcome| -> Result<AgentReceiptReading, String> {
        let rendered = render_agent_receipt_value_json(
            &verify,
            "target/ripr/workflow/agent-verify.json".to_string(),
            seam_id,
            None,
            &[],
            fixed_provenance(),
            analysis_outcome,
        )?;
        let value: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
        Ok(AgentReceiptReading::from_value(&value))
    };
    let complete = || -> Result<AgentReceiptAnalysisOutcome, String> {
        Ok(AgentReceiptAnalysisOutcome::Present(Box::new(
            test_complete_analysis_outcome()?,
        )))
    };
    let invalid = || AgentReceiptAnalysisOutcome::Unavailable {
        status: AgentReceiptUnavailableStatus::Invalid,
        reason: "producer identity is stale".to_string(),
    };

    let improved = render("seam-a", complete()?)?;
    assert_eq!(
        improved.status.as_deref(),
        Some(AGENT_RECEIPT_STATUS_ADVISORY)
    );
    assert_eq!(improved.movement.as_deref(), Some("improved"));
    assert!(improved.shows_gap_closed());
    assert!(!improved.leaves_gap_open());

    let improved_invalid = render("seam-a", invalid())?;
    assert_eq!(improved_invalid.status.as_deref(), Some("invalid"));
    assert_eq!(
        improved_invalid.analysis_outcome_error.as_deref(),
        Some("producer identity is stale")
    );
    assert!(!improved_invalid.shows_gap_closed());
    assert!(!improved_invalid.leaves_gap_open());

    for seam_id in ["seam-b", "seam-d", "seam-e"] {
        let open = render(seam_id, complete()?)?;
        assert!(open.is_advisory(), "{seam_id}");
        assert!(!open.shows_gap_closed(), "{seam_id}");
        assert!(open.leaves_gap_open(), "{seam_id}");
        assert!(open.recommended_action.is_some(), "{seam_id}");
    }
    for seam_id in ["seam-c", "seam-f"] {
        let neither = render(seam_id, complete()?)?;
        assert!(!neither.shows_gap_closed(), "{seam_id}");
        assert!(!neither.leaves_gap_open(), "{seam_id}");
    }
    Ok(())
}

#[test]
fn agent_receipt_recommends_review_only_for_an_advisory_receipt() -> Result<(), String> {
    let verify: Value =
        serde_json::from_str(agent_verify_json()).map_err(|error| error.to_string())?;
    let render = |outcome: AgentReceiptAnalysisOutcome| -> Result<Value, String> {
        let rendered = render_agent_receipt_value_json(
            &verify,
            "target/ripr/workflow/agent-verify.json".to_string(),
            "seam-a",
            None,
            &[],
            fixed_provenance(),
            outcome,
        )?;
        serde_json::from_str(&rendered).map_err(|error| error.to_string())
    };

    // The improved seam's movement guidance recommends review inclusion,
    // and an advisory receipt keeps it.
    let advisory = render(AgentReceiptAnalysisOutcome::Present(Box::new(
        test_complete_analysis_outcome()?,
    )))?;
    assert_eq!(advisory["status"], "advisory");
    assert_eq!(
        advisory["summary"]["next_action"]["recommended_action"],
        "Run the focused test and keep it only if it passes; ripr did not run it. Then include this receipt in review."
    );
    assert_eq!(
        advisory["summary"]["next_recommendation"],
        "Run the focused test with the project's test command and keep it only if it passes; ripr compared static evidence and did not run it. Then attach this receipt with the agent verify JSON."
    );

    let invalid = render(AgentReceiptAnalysisOutcome::Unavailable {
        status: AgentReceiptUnavailableStatus::Invalid,
        reason: "Analysis outcome artifact base does not match its typed identity.".to_string(),
    })?;
    let invalid_step = "This receipt is not review evidence because its status is `invalid` (Analysis outcome artifact base does not match its typed identity); do not include it in review. Regenerate the analysis outcome for this workspace with `ripr check --format json`, written beside the agent verify JSON, then rerun agent verify and agent receipt; in the repair loop, start a new attempt with `ripr agent repair --seam-id <seam-id> --phase before` and run the after-phase command it prints.";
    assert_eq!(invalid["status"], "invalid");
    assert_eq!(
        invalid["summary"]["next_action"]["recommended_action"],
        invalid_step
    );
    assert_eq!(invalid["summary"]["next_recommendation"], invalid_step);
    // The movement itself is still described; only the next step changes.
    assert_eq!(invalid["summary"]["next_action"]["kind"], "improved");
    assert_eq!(
        invalid["summary"]["next_action"]["summary"],
        "Static grip improved."
    );

    let missing = render(AgentReceiptAnalysisOutcome::Unavailable {
        status: AgentReceiptUnavailableStatus::Missing,
        reason: "producer artifact is missing".to_string(),
    })?;
    let partial = render(AgentReceiptAnalysisOutcome::Present(Box::new(
        test_incomplete_analysis_outcome(AnalysisOutcomeKind::PartialWithLimitations)?,
    )))?;
    assert_eq!(
        partial["summary"]["next_action"]["recommended_action"],
        "This receipt is not review evidence because its status is `incomplete` (the analysis outcome is not complete; see `analysis_outcome`); do not include it in review. Resolve what kept the analysis from completing, then rerun agent verify and agent receipt; in the repair loop, start a new attempt with `ripr agent repair --seam-id <seam-id> --phase before` and run the after-phase command it prints."
    );
    for receipt in [&invalid, &missing, &partial] {
        assert_ne!(receipt["status"], "advisory", "{receipt}");
        for pointer in [
            "/summary/next_action/recommended_action",
            "/summary/next_recommendation",
        ] {
            let text = receipt
                .pointer(pointer)
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{pointer} is not a string: {receipt}"))?;
            assert!(
                text.contains("is not review evidence")
                    && !text.contains("include this receipt in review")
                    && !text.contains("attach this receipt"),
                "{pointer} of a `{}` receipt: {text}",
                receipt["status"]
            );
        }
    }
    Ok(())
}

/// #16329: producer output for every analysis-outcome projection is
/// recognized, while a document that breaks the producer's element or
/// outcome/status pairing is not (it keeps the generic refusal).
#[test]
fn workflow_receipt_recognition_follows_producer_shape() -> Result<(), String> {
    let verify: Value =
        serde_json::from_str(agent_verify_json()).map_err(|error| error.to_string())?;
    let digest = format!("sha256:{}", "a".repeat(64));
    let render = |outcome: AgentReceiptAnalysisOutcome| -> Result<Value, String> {
        let mut provenance = fixed_provenance();
        provenance.before_artifact.sha256 = digest.clone();
        provenance.after_artifact.sha256 = digest.clone();
        provenance.verify_artifact.sha256 = digest.clone();
        let rendered = render_agent_receipt_value_json(
            &verify,
            "target/ripr/workflow/agent-verify.json".to_string(),
            "seam-a",
            Some("pricing_boundary"),
            &["cargo test pricing_boundary".to_string()],
            provenance,
            outcome,
        )?;
        serde_json::from_str(&rendered).map_err(|error| error.to_string())
    };
    let genuine = [
        render(AgentReceiptAnalysisOutcome::Present(Box::new(
            test_complete_analysis_outcome()?,
        )))?,
        render(AgentReceiptAnalysisOutcome::Present(Box::new(
            test_incomplete_analysis_outcome(AnalysisOutcomeKind::PartialWithLimitations)?,
        )))?,
        render(AgentReceiptAnalysisOutcome::Unavailable {
            status: AgentReceiptUnavailableStatus::Missing,
            reason: "producer artifact is missing".to_string(),
        })?,
        render(AgentReceiptAnalysisOutcome::Unavailable {
            status: AgentReceiptUnavailableStatus::Invalid,
            reason: "producer identity is stale".to_string(),
        })?,
    ];
    for receipt in &genuine {
        assert!(
            is_agent_workflow_receipt(receipt),
            "producer output must be recognized: {receipt}"
        );
    }

    let complete = &genuine[0];
    let missing = &genuine[2];
    let mut object_command = complete.clone();
    object_command["verification"]["commands_run"] = serde_json::json!([{}]);
    let mut missing_with_object = missing.clone();
    missing_with_object["analysis_outcome"] = serde_json::json!({});
    let mut complete_without_outcome = complete.clone();
    complete_without_outcome["analysis_outcome"] = Value::Null;
    let mut invalid_without_error = genuine[3].clone();
    invalid_without_error["analysis_outcome_error"] = Value::Null;
    for (case, document) in [
        ("non-string command", object_command),
        ("missing status with outcome object", missing_with_object),
        ("complete status without outcome", complete_without_outcome),
        ("invalid status without error", invalid_without_error),
    ] {
        assert!(!is_agent_workflow_receipt(&document), "{case}");
    }
    Ok(())
}

/// Each member the producer always writes is checked on its own: a receipt
/// that is right everywhere else is still not the producer's.
#[test]
fn one_foreign_member_is_enough_to_refuse_a_workflow_receipt() -> Result<(), String> {
    let verify: Value =
        serde_json::from_str(agent_verify_json()).map_err(|error| error.to_string())?;
    let digest = format!("sha256:{}", "a".repeat(64));
    let mut provenance = fixed_provenance();
    provenance.before_artifact.sha256 = digest.clone();
    provenance.after_artifact.sha256 = digest.clone();
    provenance.verify_artifact.sha256 = digest;
    let rendered = render_agent_receipt_value_json(
        &verify,
        "target/ripr/workflow/agent-verify.json".to_string(),
        "seam-a",
        Some("pricing_boundary"),
        &["cargo test pricing_boundary".to_string()],
        provenance,
        AgentReceiptAnalysisOutcome::Present(Box::new(test_complete_analysis_outcome()?)),
    )?;
    let genuine: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert!(is_agent_workflow_receipt(&genuine), "control: {genuine}");

    let short = format!("sha256:{}", "a".repeat(63));
    let not_hex = format!("sha256:{}", "g".repeat(64));
    for (pointer, value) in [
        ("/tool", "other"),
        ("/schema_version", "0.0"),
        ("/status", "invalid"),
        ("/provenance/seam_id", "seam-b"),
        ("/provenance/movement", "other"),
        ("/verification/status", "passed"),
        ("/seam/seam_id", " "),
        ("/summary/next_action/kind", " "),
        ("/inputs/before", " "),
        ("/provenance/before_artifact/path", " "),
        ("/provenance/after_artifact/sha256", &short),
        ("/provenance/verify_artifact/sha256", &not_hex),
    ] {
        let mut document = genuine.clone();
        *document
            .pointer_mut(pointer)
            .ok_or_else(|| format!("the producer writes {pointer}: {genuine}"))? =
            Value::from(value);
        assert!(!is_agent_workflow_receipt(&document), "{pointer}");
    }
    let mut numbered = genuine.clone();
    numbered["test_changed"] = Value::from(1);
    assert!(!is_agent_workflow_receipt(&numbered), "test_changed");
    // The repair loop's receipt carries this member; the workflow's does not.
    let mut other_kind = genuine.clone();
    other_kind["canonical_gap_id"] = Value::from("gap:a");
    assert!(!is_agent_workflow_receipt(&other_kind), "canonical_gap_id");
    // A receipt that names no changed test is still the producer's.
    let mut unnamed = genuine;
    unnamed["test_changed"] = Value::Null;
    assert!(is_agent_workflow_receipt(&unnamed));
    Ok(())
}

/// #23777: a receipt issued from a seam-file verify document copies the
/// scope and its reading carries it; a whole-repository receipt has no such
/// member, so its bytes are unchanged.
#[test]
fn receipt_carries_the_seam_file_scope_of_its_verify_document() -> Result<(), String> {
    let scope = crate::output::outcome::snapshot_scope_json("src/pricing.rs");
    let render = |scoped: bool| -> Result<Value, String> {
        let mut verify: Value = serde_json::from_str(agent_verify_json())
            .map_err(|err| format!("verify JSON should parse: {err}"))?;
        if scoped {
            verify["snapshot_scope"] = scope.clone();
        }
        let rendered = render_agent_receipt_value_json(
            &verify,
            "target/ripr/workflow/agent-verify.json".to_string(),
            "seam-a",
            None,
            &[],
            fixed_provenance(),
            AgentReceiptAnalysisOutcome::Present(Box::new(test_complete_analysis_outcome()?)),
        )?;
        serde_json::from_str(&rendered).map_err(|err| format!("receipt JSON should parse: {err}"))
    };
    let scoped = render(true)?;
    assert_eq!(scoped["snapshot_scope"], scope);
    let reading = AgentReceiptReading::from_value(&scoped);
    assert_eq!(
        reading.snapshot_scope_file.as_deref(),
        Some("src/pricing.rs")
    );
    let statement = "This comparison covered only the seams of `src/pricing.rs`; seams in other files were not compared.";
    assert_eq!(
        reading.snapshot_scope_statement().as_deref(),
        Some(statement)
    );
    assert_eq!(
        snapshot_scope_statement(&scoped).as_deref(),
        Some(statement)
    );
    // The movement is still this seam's own; the scope only qualifies it.
    assert!(reading.shows_gap_closed());

    let whole = render(false)?;
    assert!(whole.get("snapshot_scope").is_none());
    let reading = AgentReceiptReading::from_value(&whole);
    assert_eq!(reading.snapshot_scope_file, None);
    assert_eq!(reading.snapshot_scope_statement(), None);
    assert_eq!(snapshot_scope_statement(&whole), None);
    Ok(())
}
