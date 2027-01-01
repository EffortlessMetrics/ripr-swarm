#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::output::first_pr::{
    MANUAL_VERIFY_LABEL, RECEIPT_AFTER_VERIFY_LABEL, VERIFY_AFTER_EDIT_LABEL,
};
use crate::output::test_support::{read_file, repo_root};
use std::path::Path;

#[test]
fn pr_review_front_panel_matches_fixture_corpus() -> Result<(), String> {
    let repo_root = repo_root()?;
    let corpus_path =
        repo_root.join("fixtures/boundary_gap/expected/pr-review-front-panel/corpus.json");
    let corpus: Value = serde_json::from_str(&read_file(&corpus_path)?)
        .map_err(|err| format!("parse corpus failed: {err}"))?;
    let cases = corpus
        .get("cases")
        .and_then(Value::as_array)
        .ok_or_else(|| "corpus cases missing".to_string())?;

    for case in cases {
        let case_id = string_path(case, &["id"]).ok_or_else(|| "case id missing".to_string())?;
        let inputs = case
            .get("inputs")
            .ok_or_else(|| format!("{case_id} inputs missing"))?;
        let expected_json_path = repo_root.join(
            string_path(case, &["expected_report"])
                .ok_or_else(|| format!("{case_id} expected_report missing"))?,
        );
        let expected_md_path = repo_root.join(
            string_path(case, &["expected_markdown"])
                .ok_or_else(|| format!("{case_id} expected_markdown missing"))?,
        );
        let input = fixture_input(&repo_root, inputs, &expected_md_path)?;
        let report = build_pr_review_front_panel_report(input);

        if case_id == "coverage_flat_grip_improved" {
            let top_issue = report
                .top_issue
                .as_ref()
                .ok_or_else(|| format!("{case_id} top issue missing"))?;
            assert_eq!(
                top_issue.classification.as_deref(),
                Some("exposed"),
                "public classification must use exposure vocabulary"
            );
            assert_eq!(
                top_issue.current_evidence_strength.as_deref(),
                Some("exposed"),
                "public evidence strength must use exposure vocabulary"
            );
            assert_eq!(
                report.movement.before_class.as_deref(),
                Some("weakly_gripped"),
                "movement must preserve the assistant-health grip vocabulary"
            );
            assert_eq!(
                report.movement.after_class.as_deref(),
                Some("strongly_gripped"),
                "movement must retain assistant-health grip vocabulary"
            );
        }

        // #3872/#4307: the guidance-route verify command anchors its
        // redirect at the resolved --root, so the machine prefix projects
        // to `<cwd>/` before comparing AND before re-blessing — a pinned
        // fixture must never carry a real machine directory (placeholder
        // rule: loop_commands).
        let rendered_json = crate::testing::cwd_placeholder::project_cwd_text(
            &render_pr_review_front_panel_json(&report)?,
        );
        assert_eq!(
            rendered_json.trim_end(),
            read_file(&expected_json_path)?.trim_end(),
            "{case_id} JSON fixture drifted"
        );
        let markdown = crate::testing::cwd_placeholder::project_cwd_text(
            &render_pr_review_front_panel_markdown(&report),
        );
        // #3742 class (e): only the explicit RIPR_UPDATE_FIXTURES=1
        // opt-in rewrites the Markdown pin; JSON stays asserted.
        if crate::testing::rebless::fixture_rebless_enabled() {
            std::fs::write(&expected_md_path, &markdown)
                .map_err(|err| format!("write {case_id} Markdown: {err}"))?;
            continue;
        }
        assert_eq!(
            markdown,
            read_file(&expected_md_path)?,
            "{case_id} Markdown fixture drifted"
        );
    }
    Ok(())
}

fn suppressed_panel_input(first_action_json: Option<String>) -> PrReviewFrontPanelInput {
    let gate = serde_json::json!({
        "status": "advisory",
        "decisions": [{
            "id": "gate-1",
            "decision": "suppressed",
            "seam_id": "withheld-seam",
            "static_class": "ungripped",
            "placement": { "path": "src/lib.rs", "line": 6 }
        }]
    });
    PrReviewFrontPanelInput {
        root: ".".to_string(),
        generated_at: "2026-11-09T00:00:00Z".to_string(),
        out_md_path: "target/ripr/reports/pr-review-front-panel.md".to_string(),
        pr_guidance_path: None,
        first_action_path: first_action_json
            .as_ref()
            .map(|_| "first-action.json".to_string()),
        assistant_proof_path: None,
        assistant_health_path: None,
        ledger_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        gate_decision_path: Some("gate-decision.json".to_string()),
        recommendation_calibration_path: None,
        mutation_calibration_path: None,
        coverage_frontier_path: None,
        receipt_path: None,
        pr_guidance_json: None,
        first_action_json: first_action_json.map(Ok),
        assistant_proof_json: None,
        assistant_health_json: None,
        ledger_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        gate_decision_json: Some(Ok(gate.to_string())),
        recommendation_calibration_json: None,
        mutation_calibration_json: None,
        coverage_frontier_json: None,
        receipt_json: None,
    }
}

#[test]
fn suppressed_entry_does_not_outrank_an_actionable_first_action() {
    // #13892: a withheld static-limitation entry lands in `suppressed`;
    // it must not replace the PR's actionable card as the top issue.
    let first_action = serde_json::json!({
        "status": "actionable",
        "selected": {
            "seam_id": "actionable-seam",
            "path": "src/lib.rs",
            "line": 2,
            "classification": "weakly_exposed"
        }
    });
    let report =
        build_pr_review_front_panel_report(suppressed_panel_input(Some(first_action.to_string())));
    assert_eq!(report.summary.top_issue_state, "actionable");
    let top = report.top_issue.as_ref().map(|issue| issue.seam_id.clone());
    assert_eq!(top, Some(Some("actionable-seam".to_string())));
}

#[test]
fn suppressed_top_issue_reports_the_decision_static_class() {
    let report = build_pr_review_front_panel_report(suppressed_panel_input(None));
    assert_eq!(report.summary.top_issue_state, "baseline_only");
    let issue = report.top_issue.as_ref();
    // The internal grip word is presented in exposure vocabulary, and the
    // evidence-strength line agrees with the class line.
    assert_eq!(
        issue.and_then(|issue| issue.classification.as_deref()),
        Some("no_static_path")
    );
    assert_eq!(
        issue.and_then(|issue| issue.current_evidence_strength.as_deref()),
        Some("no_static_path")
    );
}

#[test]
fn pr_review_front_panel_reports_malformed_optional_input() -> Result<(), String> {
    let input = PrReviewFrontPanelInput {
        root: ".".to_string(),
        generated_at: "2026-05-09T12:00:00Z".to_string(),
        out_md_path: "target/ripr/reports/pr-review-front-panel.md".to_string(),
        pr_guidance_path: Some("comments.json".to_string()),
        first_action_path: None,
        assistant_proof_path: None,
        assistant_health_path: None,
        ledger_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        gate_decision_path: None,
        recommendation_calibration_path: None,
        mutation_calibration_path: None,
        coverage_frontier_path: None,
        receipt_path: None,
        pr_guidance_json: Some(Ok("{".to_string())),
        first_action_json: None,
        assistant_proof_json: None,
        assistant_health_json: None,
        ledger_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        gate_decision_json: None,
        recommendation_calibration_json: None,
        mutation_calibration_json: None,
        coverage_frontier_json: None,
        receipt_json: None,
    };
    let report = build_pr_review_front_panel_report(input);
    let rendered = render_pr_review_front_panel_json(&report)?;
    assert!(rendered.contains("\"kind\": \"malformed_input\""));
    assert!(rendered.contains("Optional PR guidance input is malformed"));
    Ok(())
}

/// #16890: a mutation calibration file `ripr calibrate` did not write is a
/// malformed input, not "available" calibration; a producer-shaped file still
/// reads as available.
#[test]
fn front_panel_refuses_a_mutation_calibration_of_the_wrong_shape() -> Result<(), String> {
    let panel = |contents: &str| {
        let mut input = suppressed_panel_input(None);
        input.mutation_calibration_path = Some("mutation-calibration.json".to_string());
        input.mutation_calibration_json = Some(Ok(contents.to_string()));
        build_pr_review_front_panel_report(input)
    };
    let refused = panel(r#"{"schema_version":"0.4","metrics":{"matched_total":0},"matches":[]}"#);
    assert_eq!(refused.calibration.mutation, "not_available");
    let warning = refused
        .warnings
        .iter()
        .find(|warning| warning.kind == "malformed_input")
        .ok_or("expected a malformed_input warning for the calibration")?;
    assert!(
        warning.message.contains("supported schemas"),
        "{}",
        warning.message
    );
    assert_eq!(
        warning.source_artifact.as_deref(),
        Some("mutation-calibration.json")
    );
    let loaded = panel(r#"{"schema_version":"0.3","metrics":{"matched_total":0},"matches":[]}"#);
    assert_eq!(loaded.calibration.mutation, "available");
    assert!(
        loaded
            .warnings
            .iter()
            .all(|warning| warning.kind != "malformed_input")
    );
    Ok(())
}

/// #14628: the markdown "Missing input" line must name the input whose
/// warning promoted the panel to `missing_required_input`, not whichever
/// warning happens to be first in the list.
#[test]
fn missing_input_line_names_the_promoted_required_input() -> Result<(), String> {
    let input = PrReviewFrontPanelInput {
        root: ".".to_string(),
        generated_at: "2026-05-09T12:00:00Z".to_string(),
        out_md_path: "target/ripr/reports/pr-review-front-panel.md".to_string(),
        pr_guidance_path: None,
        first_action_path: None,
        assistant_proof_path: None,
        assistant_health_path: None,
        ledger_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        gate_decision_path: None,
        recommendation_calibration_path: None,
        mutation_calibration_path: None,
        coverage_frontier_path: None,
        receipt_path: None,
        pr_guidance_json: None,
        first_action_json: None,
        assistant_proof_json: None,
        assistant_health_json: None,
        ledger_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        gate_decision_json: None,
        recommendation_calibration_json: None,
        mutation_calibration_json: None,
        coverage_frontier_json: None,
        receipt_json: None,
    };
    let mut report = build_pr_review_front_panel_report(input);
    report.summary.top_issue_state = "missing_required_input".to_string();
    report.missing_required_input_from_read_failure = true;
    // The required warning's message deliberately does not name its own
    // artifact, and a later optional warning's message does name the proof.
    // A selection keyed on the message text would therefore pick the wrong
    // warning; only a selection keyed on `kind` names the proof (#14628).
    report.warnings = vec![
        PanelWarning {
            kind: "missing_optional_input".to_string(),
            message: "Optional PR guidance input is unreadable.".to_string(),
            source_artifact: Some("docs/pr-guidance.json".to_string()),
        },
        PanelWarning {
            kind: "missing_required_input".to_string(),
            message: "Required input is unreadable.".to_string(),
            source_artifact: Some("test-oracle-assistant-proof.json".to_string()),
        },
        PanelWarning {
            kind: "missing_optional_input".to_string(),
            message: "Assistant proof artifact is unreadable.".to_string(),
            source_artifact: Some("docs/assistant-proof-notes.json".to_string()),
        },
    ];
    let markdown = render_pr_review_front_panel_markdown(&report);
    assert!(
        markdown.contains("- Missing input: test-oracle-assistant-proof.json"),
        "{markdown}"
    );
    assert!(
        !markdown.contains("- Missing input: docs/pr-guidance.json"),
        "{markdown}"
    );
    assert!(
        !markdown.contains("- Missing input: docs/assistant-proof-notes.json"),
        "{markdown}"
    );
    Ok(())
}

/// #14628 negative control: with no `missing_required_input` warning the
/// line still names the first warning, as it did before the fix.
#[test]
fn missing_input_line_falls_back_to_the_first_warning() -> Result<(), String> {
    let input = PrReviewFrontPanelInput {
        root: ".".to_string(),
        generated_at: "2026-05-09T12:00:00Z".to_string(),
        out_md_path: "target/ripr/reports/pr-review-front-panel.md".to_string(),
        pr_guidance_path: None,
        first_action_path: None,
        assistant_proof_path: None,
        assistant_health_path: None,
        ledger_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        gate_decision_path: None,
        recommendation_calibration_path: None,
        mutation_calibration_path: None,
        coverage_frontier_path: None,
        receipt_path: None,
        pr_guidance_json: None,
        first_action_json: None,
        assistant_proof_json: None,
        assistant_health_json: None,
        ledger_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        gate_decision_json: None,
        recommendation_calibration_json: None,
        mutation_calibration_json: None,
        coverage_frontier_json: None,
        receipt_json: None,
    };
    let mut report = build_pr_review_front_panel_report(input);
    report.summary.top_issue_state = "missing_required_input".to_string();
    report.warnings = vec![
        PanelWarning {
            kind: "missing_optional_input".to_string(),
            message: "Optional PR guidance input is unreadable.".to_string(),
            source_artifact: Some("docs/pr-guidance.json".to_string()),
        },
        PanelWarning {
            kind: "malformed_input".to_string(),
            message: "Optional ledger input is malformed.".to_string(),
            source_artifact: Some("ledger.json".to_string()),
        },
    ];
    let markdown = render_pr_review_front_panel_markdown(&report);
    assert!(
        markdown.contains("- Missing input: docs/pr-guidance.json"),
        "{markdown}"
    );
    Ok(())
}

/// #14628 negative control: a synthesized `missing_required_input` warning
/// (first-action named a different artifact, the proof is present) must not
/// outrank a real unusable input.
#[test]
fn missing_input_line_ignores_a_synthesized_required_warning() -> Result<(), String> {
    let input = PrReviewFrontPanelInput {
        root: ".".to_string(),
        generated_at: "2026-05-09T12:00:00Z".to_string(),
        out_md_path: "target/ripr/reports/pr-review-front-panel.md".to_string(),
        pr_guidance_path: None,
        first_action_path: None,
        assistant_proof_path: None,
        assistant_health_path: None,
        ledger_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        gate_decision_path: None,
        recommendation_calibration_path: None,
        mutation_calibration_path: None,
        coverage_frontier_path: None,
        receipt_path: None,
        pr_guidance_json: None,
        first_action_json: None,
        assistant_proof_json: None,
        assistant_health_json: None,
        ledger_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        gate_decision_json: None,
        recommendation_calibration_json: None,
        mutation_calibration_json: None,
        coverage_frontier_json: None,
        receipt_json: None,
    };
    let mut report = build_pr_review_front_panel_report(input);
    report.summary.top_issue_state = "missing_required_input".to_string();
    report.missing_required_input_from_read_failure = false;
    report.warnings = vec![
        PanelWarning {
            kind: "missing_optional_input".to_string(),
            message: "Optional receipt input is unreadable.".to_string(),
            source_artifact: Some("target/ripr/reports/agent-receipt.json".to_string()),
        },
        PanelWarning {
            kind: "missing_required_input".to_string(),
            message: "Assistant proof artifact is missing.".to_string(),
            source_artifact: Some("test-oracle-assistant-proof.json".to_string()),
        },
    ];
    let markdown = render_pr_review_front_panel_markdown(&report);
    assert!(
        markdown.contains("- Missing input: target/ripr/reports/agent-receipt.json"),
        "{markdown}"
    );
    assert!(
        !markdown.contains("- Missing input: test-oracle-assistant-proof.json"),
        "{markdown}"
    );
    Ok(())
}

/// #20561: `agent verify` reads the head source alone, so a card read against
/// its diff keeps its own check on the panel. The same card without the
/// marker gets the workflow's verify command.
#[test]
fn a_card_read_against_its_diff_keeps_its_own_verify_command() -> Result<(), String> {
    let recheck = "ripr check --root . --base origin/main";
    for (read_from, own) in [(Some("diff"), true), (None, false)] {
        let mut card = serde_json::json!({
            "seam_id": "2377220e7659a12e",
            "missing_discriminator": "100 (equality boundary)",
            "llm_guidance": { "command": recheck, "verify_command": recheck }
        });
        if let Some(read_from) = read_from {
            card["boundary_read_from"] = serde_json::Value::from(read_from);
        }
        let guidance = serde_json::json!({ "comments": [], "summary_only": [card] });
        let report = build_pr_review_front_panel_report(PrReviewFrontPanelInput {
            pr_guidance_path: Some("comments.json".to_string()),
            pr_guidance_json: Some(Ok(guidance.to_string())),
            gate_decision_path: None,
            gate_decision_json: None,
            ..suppressed_panel_input(Some(r#"{"status":"actionable"}"#.to_string()))
        });
        let verify = report
            .top_issue
            .as_ref()
            .and_then(|issue| issue.verify_command.as_deref())
            .ok_or_else(|| format!("{read_from:?}: the panel names no verify command"))?;
        if (verify == recheck) != own || verify.contains("ripr agent verify") == own {
            return Err(format!(
                "{read_from:?}: unexpected verify command `{verify}`"
            ));
        }
    }
    Ok(())
}

/// #14628 round 5: a first-action fallback that names a different artifact
/// must not make the panel name a present, parsing proof as the missing
/// input, and the synthesized warning must not claim the proof is missing.
#[test]
fn synthesized_required_warning_does_not_name_a_present_proof() -> Result<(), String> {
    let input = PrReviewFrontPanelInput {
        root: ".".to_string(),
        generated_at: "2026-05-09T12:00:00Z".to_string(),
        out_md_path: "target/ripr/reports/pr-review-front-panel.md".to_string(),
        pr_guidance_path: None,
        first_action_path: Some("first-useful-action.json".to_string()),
        assistant_proof_path: Some("test-oracle-assistant-proof.json".to_string()),
        assistant_health_path: None,
        ledger_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        gate_decision_path: None,
        recommendation_calibration_path: None,
        mutation_calibration_path: None,
        coverage_frontier_path: None,
        receipt_path: None,
        pr_guidance_json: None,
        first_action_json: Some(Ok(
            r#"{"status":"missing_required_artifact","fallback":{"kind":"missing_required_artifact","missing":"receipt verify/artifact evidence"}}"#
                .to_string(),
        )),
        assistant_proof_json: Some(Ok("{}".to_string())),
        assistant_health_json: None,
        ledger_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        gate_decision_json: None,
        recommendation_calibration_json: None,
        mutation_calibration_json: None,
        coverage_frontier_json: None,
        receipt_json: None,
    };
    let report = build_pr_review_front_panel_report(input);
    assert_eq!(report.summary.top_issue_state, "missing_required_input");
    assert!(
        !report.missing_required_input_from_read_failure,
        "the proof parsed, so the panel is not incomplete because of it"
    );
    let markdown = render_pr_review_front_panel_markdown(&report);
    assert!(
        !markdown.contains("- Missing input:"),
        "a present, parsing proof must not be named as the missing input: {markdown}"
    );
    assert!(
        !report.warnings.iter().any(|warning| warning
            .source_artifact
            .as_deref()
            .is_some_and(|path| path.ends_with("test-oracle-assistant-proof.json"))),
        "no warning may name the present proof: {:?}",
        report.warnings
    );
    assert!(
        !report.warnings.iter().any(|warning| warning
            .message
            .contains("Assistant proof artifact is missing")),
        "the synthesized warning must not claim the proof is missing: {:?}",
        report.warnings
    );
    Ok(())
}

/// #14628 x #14553: an unreadable proof that sits behind an optional
/// guidance warning must still be the input the panel names. The promotion
/// runs first and the synthesized-warning push stays a plain `if`, so the
/// promoted warning is neither replaced nor skipped, and the read-failure
/// flag is set for it. Resolving the merge the other way - promotion in an
/// `else if` - leaves the flag false and the line names the guidance file.
#[test]
fn unreadable_proof_behind_an_optional_warning_still_names_the_proof() -> Result<(), String> {
    let input = PrReviewFrontPanelInput {
        root: ".".to_string(),
        generated_at: "2026-05-09T12:00:00Z".to_string(),
        out_md_path: "target/ripr/reports/pr-review-front-panel.md".to_string(),
        pr_guidance_path: Some("docs/pr-guidance.json".to_string()),
        first_action_path: None,
        assistant_proof_path: Some("test-oracle-assistant-proof.json".to_string()),
        assistant_health_path: None,
        ledger_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        gate_decision_path: None,
        recommendation_calibration_path: None,
        mutation_calibration_path: None,
        coverage_frontier_path: None,
        receipt_path: None,
        pr_guidance_json: Some(Err("permission denied".to_string())),
        first_action_json: None,
        assistant_proof_json: Some(Err(PanelInputError {
            not_found: false,
            message: "permission denied".to_string(),
        })),
        assistant_health_json: None,
        ledger_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        gate_decision_json: None,
        recommendation_calibration_json: None,
        mutation_calibration_json: None,
        coverage_frontier_json: None,
        receipt_json: None,
    };
    let report = build_pr_review_front_panel_report(input);
    assert_eq!(report.summary.top_issue_state, "missing_required_input");
    assert!(
        report.missing_required_input_from_read_failure,
        "the promoted proof warning is a read failure"
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.kind == "missing_required_input"
                && warning.source_artifact.as_deref() == Some("test-oracle-assistant-proof.json")),
        "the unreadable proof keeps its read cause under the required kind: {:?}",
        report.warnings
    );
    assert!(
        !report
            .warnings
            .iter()
            .any(|warning| warning.kind == "missing_required_input"
                && warning.message == "Assistant proof artifact is missing."),
        "the generic missing sentence must not replace the read cause: {:?}",
        report.warnings
    );
    let markdown = render_pr_review_front_panel_markdown(&report);
    assert!(
        markdown.contains("- Missing input: test-oracle-assistant-proof.json"),
        "{markdown}"
    );
    assert!(
        !markdown.contains("- Missing input: docs/pr-guidance.json"),
        "{markdown}"
    );
    Ok(())
}

#[test]
fn assistant_health_movement_keeps_one_producer_vocabulary() -> Result<(), String> {
    let repo_root = repo_root()?;
    let inputs = serde_json::json!({
        "assistant_health": "fixtures/boundary_gap/expected/assistant-loop-health/complete-improved/assistant-loop-health.json"
    });
    let expected_md_path = repo_root.join(
        "fixtures/boundary_gap/expected/pr-review-front-panel/coverage-flat-grip-improved/pr-review-front-panel.md",
    );
    let input = fixture_input(&repo_root, &inputs, &expected_md_path)?;
    let report = build_pr_review_front_panel_report(input);

    assert_eq!(
        report.movement.before_class.as_deref(),
        Some("weakly_gripped")
    );
    assert_eq!(
        report.movement.after_class.as_deref(),
        Some("strongly_gripped")
    );
    assert_ne!(
        report.movement.before_class.as_deref(),
        Some("weakly_exposed")
    );
    // This input feeds only assistant_health, so top_issue (which derives
    // from first_action) is None here. The exposure-vocabulary contrast
    // for the same fixture family — top_issue stays `exposed` while the
    // movement pair keeps grip vocabulary — is pinned by the
    // coverage_flat_grip_improved case in the table-driven test above.
    Ok(())
}

#[test]
fn first_action_top_issue_ignores_target_evidence_strength() -> Result<(), String> {
    let input = PrReviewFrontPanelInput {
        root: ".".to_string(),
        generated_at: "2026-05-09T12:00:00Z".to_string(),
        out_md_path: "target/ripr/reports/pr-review-front-panel.md".to_string(),
        pr_guidance_path: None,
        first_action_path: Some("first-action.json".to_string()),
        assistant_proof_path: None,
        assistant_health_path: None,
        ledger_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        gate_decision_path: None,
        recommendation_calibration_path: None,
        mutation_calibration_path: None,
        coverage_frontier_path: None,
        receipt_path: None,
        pr_guidance_json: None,
        first_action_json: None,
        assistant_proof_json: None,
        assistant_health_json: None,
        ledger_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        gate_decision_json: None,
        recommendation_calibration_json: None,
        mutation_calibration_json: None,
        coverage_frontier_json: None,
        receipt_json: None,
    };
    let parsed = ParsedPanelSources {
        first_action: Some(
            serde_json::from_str(
                r#"{
                        "selected": {"classification": "weakly_exposed"},
                        "target": {"current_evidence_strength": "target-only value"}
                    }"#,
            )
            .map_err(|e| e.to_string())?,
        ),
        ..Default::default()
    };

    let issue = top_issue_from_first_action(&input, &parsed)
        .ok_or_else(|| "expected first-action top issue".to_string())?;
    assert_eq!(
        issue.current_evidence_strength, None,
        "first-action top issue must source evidence strength only from selected"
    );
    Ok(())
}

#[test]
fn compact_suggested_test_extracts_boundary_subjects_without_fixture_specific_names() {
    assert_eq!(
        compact_suggested_test(
            "Add a focused boundary test that exercises total <= max_total and assert the exact output."
        ),
        "add total <= max_total boundary assertion"
    );
    assert_eq!(
        compact_suggested_test(
            "assert_eq!(foo(/* boundary input where left != right */), expected)"
        ),
        "add left != right boundary assertion"
    );
    assert_eq!(
        compact_suggested_test("Review RIPR evidence."),
        "review ripr evidence."
    );
}

#[test]
fn mixed_assistant_health_keeps_unresolved_repair_visible() -> Result<(), String> {
    let repo_root = repo_root()?;
    let inputs = serde_json::json!({
        "assistant_health": "fixtures/boundary_gap/expected/assistant-loop-health/multi-proof/assistant-loop-health.json",
        "coverage_frontier": "fixtures/boundary_gap/expected/pr-review-front-panel/coverage-flat-grip-improved/coverage-grip-frontier.json"
    });
    let expected_md_path = repo_root.join(
        "fixtures/boundary_gap/expected/pr-review-front-panel/mixed-health/pr-review-front-panel.md",
    );
    let input = fixture_input(&repo_root, &inputs, &expected_md_path)?;
    let report = build_pr_review_front_panel_report(input);
    let json = render_pr_review_front_panel_json(&report)?;
    let markdown = render_pr_review_front_panel_markdown(&report);

    assert!(json.contains("\"top_issue_state\": \"unchanged_after_attempt\""));
    assert!(json.contains("\"movement_state\": \"unchanged\""));
    assert!(json.contains("\"missing_discriminator\": \"input that hits the boundary"));
    assert!(json.contains("unchanged-after-attempt/agent-receipt.json"));
    assert!(!json.contains("\"top_issue_state\": \"already_improved\""));
    assert!(markdown.contains("Repair route: focused_test"));
    assert!(!markdown.contains("no further repair is recommended"));
    Ok(())
}

#[test]
fn unknown_assistant_health_fails_closed_before_aggregate_improvement() -> Result<(), String> {
    let repo_root = repo_root()?;
    let inputs = serde_json::json!({
        "assistant_health": "fixtures/boundary_gap/expected/assistant-loop-health/multi-proof/assistant-loop-health.json",
        "coverage_frontier": "fixtures/boundary_gap/expected/pr-review-front-panel/coverage-flat-grip-improved/coverage-grip-frontier.json"
    });
    let expected_md_path = repo_root.join(
        "fixtures/boundary_gap/expected/pr-review-front-panel/mixed-health/pr-review-front-panel.md",
    );
    let mut input = fixture_input(&repo_root, &inputs, &expected_md_path)?;
    input.assistant_health_json = Some(Ok(serde_json::json!({
        "summary": {"improved": 1, "unknown_movement": 1, "repair_queue": 1},
        "proofs": [
            {
                "proof_state": "complete",
                "movement_state": "improved",
                "seam": {"seam_id": "improved-seam"},
                "movement": {"before_class": "weakly_gripped", "after_class": "strongly_gripped"}
            },
            {
                "proof_state": "missing_required_input",
                "movement_state": "unknown",
                "seam": null,
                "movement": {"before_class": null, "after_class": null}
            }
        ]
    })
    .to_string()));

    let report = build_pr_review_front_panel_report(input);
    let json = render_pr_review_front_panel_json(&report)?;
    assert!(json.contains("\"status\": \"incomplete\""));
    assert!(json.contains("\"top_issue_state\": \"missing_required_input\""));
    assert!(json.contains("\"movement_state\": \"unknown\""));
    assert!(!json.contains("\"top_issue_state\": \"already_improved\""));
    Ok(())
}

#[test]
fn assistant_health_movement_does_not_require_coverage_frontier() -> Result<(), String> {
    let repo_root = repo_root()?;
    let inputs = serde_json::json!({
        "assistant_health": "fixtures/boundary_gap/expected/assistant-loop-health/unchanged/assistant-loop-health.json"
    });
    let expected_md_path = repo_root.join(
        "fixtures/boundary_gap/expected/pr-review-front-panel/mixed-health/pr-review-front-panel.md",
    );
    let input = fixture_input(&repo_root, &inputs, &expected_md_path)?;

    let json = render_pr_review_front_panel_json(&build_pr_review_front_panel_report(input))?;
    assert!(json.contains("\"top_issue_state\": \"unchanged_after_attempt\""));
    assert!(json.contains("\"movement_state\": \"unchanged\""));
    Ok(())
}

#[test]
fn selected_proof_status_rejects_stale_same_path_receipt() -> Result<(), String> {
    let repo_root = repo_root()?;
    let inputs = serde_json::json!({
        "assistant_health": "fixtures/boundary_gap/expected/assistant-loop-health/unchanged/assistant-loop-health.json",
        "receipt": "fixtures/boundary_gap/expected/first-useful-action/unchanged-after-attempt/agent-receipt.json"
    });
    let expected_md_path = repo_root.join(
        "fixtures/boundary_gap/expected/pr-review-front-panel/mixed-health/pr-review-front-panel.md",
    );
    let mut input = fixture_input(&repo_root, &inputs, &expected_md_path)?;
    input.receipt_json = Some(Ok(serde_json::json!({
        "provenance": {"seam_id": "67fc764ba37d77bd", "movement": "improved"},
        "seam": {"seam_id": "67fc764ba37d77bd", "change": "improved"},
        "summary": {"receipt_state": "receipt_movement_improved"}
    })
    .to_string()));

    let json = render_pr_review_front_panel_json(&build_pr_review_front_panel_report(input))?;
    assert!(json.contains("\"status\": \"receipt_found\""));
    assert!(!json.contains("\"status\": \"receipt_movement_improved\""));
    Ok(())
}

#[test]
fn selected_proof_uses_current_same_path_receipt_only_as_fallback() -> Result<(), String> {
    let repo_root = repo_root()?;
    let inputs = serde_json::json!({
        "assistant_health": "fixtures/boundary_gap/expected/assistant-loop-health/unchanged/assistant-loop-health.json",
        "receipt": "fixtures/boundary_gap/expected/first-useful-action/unchanged-after-attempt/agent-receipt.json"
    });
    let expected_md_path = repo_root.join(
        "fixtures/boundary_gap/expected/pr-review-front-panel/mixed-health/pr-review-front-panel.md",
    );
    let mut input = fixture_input(&repo_root, &inputs, &expected_md_path)?;
    let mut health: Value = serde_json::from_str(
        input
            .assistant_health_json
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .ok_or_else(|| "assistant health fixture missing".to_string())?,
    )
    .map_err(|err| format!("parse assistant health fixture failed: {err}"))?;
    health["proofs"][0]["receipt"]
        .as_object_mut()
        .ok_or_else(|| "selected proof receipt missing".to_string())?
        .remove("status");
    input.assistant_health_json = Some(Ok(health.to_string()));

    let json = render_pr_review_front_panel_json(&build_pr_review_front_panel_report(input))?;
    assert!(json.contains("\"status\": \"receipt_movement_unchanged\""));
    Ok(())
}

#[test]
fn selected_proof_rejects_regenerated_same_path_receipt_fallback() -> Result<(), String> {
    let repo_root = repo_root()?;
    let inputs = serde_json::json!({
        "assistant_health": "fixtures/boundary_gap/expected/assistant-loop-health/unchanged/assistant-loop-health.json",
        "receipt": "fixtures/boundary_gap/expected/first-useful-action/unchanged-after-attempt/agent-receipt.json"
    });
    let expected_md_path = repo_root.join(
        "fixtures/boundary_gap/expected/pr-review-front-panel/mixed-health/pr-review-front-panel.md",
    );
    let mut input = fixture_input(&repo_root, &inputs, &expected_md_path)?;
    let mut health: Value = serde_json::from_str(
        input
            .assistant_health_json
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .ok_or_else(|| "assistant health fixture missing".to_string())?,
    )
    .map_err(|err| format!("parse assistant health fixture failed: {err}"))?;
    health["proofs"][0]["receipt"]
        .as_object_mut()
        .ok_or_else(|| "selected proof receipt missing".to_string())?
        .remove("status");
    input.assistant_health_json = Some(Ok(health.to_string()));
    input.receipt_json = Some(Ok(serde_json::json!({
        "provenance": {
            "seam_id": "67fc764ba37d77bd",
            "movement": "improved",
            "before_class": "weakly_gripped",
            "after_class": "strongly_gripped"
        },
        "seam": {
            "seam_id": "67fc764ba37d77bd",
            "change": "improved",
            "before": "weakly_gripped",
            "after": "strongly_gripped"
        },
        "summary": {
            "receipt_state": "receipt_movement_improved",
            "next_action": {"kind": "improved"}
        }
    })
    .to_string()));

    let json = render_pr_review_front_panel_json(&build_pr_review_front_panel_report(input))?;
    assert!(json.contains("\"status\": \"receipt_missing\""));
    assert!(!json.contains("\"status\": \"receipt_movement_improved\""));
    Ok(())
}

#[test]
fn selected_proof_accepts_matching_changed_source_receipt_fallback() -> Result<(), String> {
    let repo_root = repo_root()?;
    let inputs = serde_json::json!({
        "assistant_health": "fixtures/boundary_gap/expected/assistant-loop-health/unchanged/assistant-loop-health.json",
        "receipt": "fixtures/boundary_gap/expected/first-useful-action/unchanged-after-attempt/agent-receipt.json"
    });
    let expected_md_path = repo_root.join(
        "fixtures/boundary_gap/expected/pr-review-front-panel/mixed-health/pr-review-front-panel.md",
    );
    let mut input = fixture_input(&repo_root, &inputs, &expected_md_path)?;
    let mut health: Value = serde_json::from_str(
        input
            .assistant_health_json
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .ok_or_else(|| "assistant health fixture missing".to_string())?,
    )
    .map_err(|err| format!("parse assistant health fixture failed: {err}"))?;
    let selected = &mut health["proofs"][0];
    selected["movement_state"] = Value::String("unknown".to_string());
    selected["movement"]["source_state"] = Value::String("changed".to_string());
    selected["receipt"]
        .as_object_mut()
        .ok_or_else(|| "selected proof receipt missing".to_string())?
        .remove("status");
    input.assistant_health_json = Some(Ok(health.to_string()));
    input.receipt_json = Some(Ok(serde_json::json!({
        "provenance": {
            "seam_id": "67fc764ba37d77bd",
            "movement": "changed",
            "before_class": "weakly_gripped",
            "after_class": "weakly_gripped"
        },
        "seam": {
            "seam_id": "67fc764ba37d77bd",
            "change": "changed",
            "before": "weakly_gripped",
            "after": "weakly_gripped"
        },
        "summary": {
            "receipt_state": "receipt_found",
            "next_action": {"kind": "changed"}
        }
    })
    .to_string()));

    let json = render_pr_review_front_panel_json(&build_pr_review_front_panel_report(input))?;
    assert!(json.contains("\"status\": \"receipt_found\""));
    assert!(!json.contains("\"status\": \"receipt_missing\""));
    Ok(())
}

const CARRIED_HEALTH_HANDOFF: &str =
    "ripr agent repair --root . --seam-id 67fc764ba37d77bd --phase before";

#[test]
fn invalid_improved_after_class_preserves_repair_packet() -> Result<(), String> {
    let repo_root = repo_root()?;
    let inputs = serde_json::json!({
        "assistant_health": "fixtures/boundary_gap/expected/assistant-loop-health/complete-improved/assistant-loop-health.json",
        "coverage_frontier": "fixtures/boundary_gap/expected/pr-review-front-panel/coverage-flat-grip-improved/coverage-grip-frontier.json"
    });
    let expected_md_path = repo_root.join(
        "fixtures/boundary_gap/expected/pr-review-front-panel/coverage-flat-grip-improved/pr-review-front-panel.md",
    );
    for invalid_after in [
        Value::Null,
        Value::String("unknown".to_string()),
        Value::String("ungripped".to_string()),
        Value::String("infection_unknown".to_string()),
        Value::String("propagation_unknown".to_string()),
        Value::String("static_unknown".to_string()),
    ] {
        let mut input = fixture_input(&repo_root, &inputs, &expected_md_path)?;
        let mut health: Value = serde_json::from_str(
            input
                .assistant_health_json
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .ok_or_else(|| "assistant health fixture missing".to_string())?,
        )
        .map_err(|err| format!("parse assistant health fixture failed: {err}"))?;
        health["proofs"][0]["movement"]["after_class"] = invalid_after;
        // The proof carries its handoff; the panel must keep that exact
        // command rather than clearing it or deriving another (#3906).
        health["proofs"][0]["handoff"]["agent_command"] =
            Value::String(CARRIED_HEALTH_HANDOFF.to_string());
        input.assistant_health_json = Some(Ok(health.to_string()));

        let report = build_pr_review_front_panel_report(input);
        let issue = report
            .top_issue
            .as_ref()
            .ok_or_else(|| "invalid improved proof lost its top issue".to_string())?;
        assert_eq!(report.summary.top_issue_state, "actionable");
        assert_ne!(report.summary.top_issue_state, "already_improved");
        assert_eq!(report.summary.policy_state, "new_policy_eligible");
        assert_eq!(report.movement.state, "improved");
        assert_eq!(issue.classification.as_deref(), Some("weakly_exposed"));
        assert!(issue.missing_discriminator.is_some());
        assert!(issue.focused_proof_intent.is_some());
        assert!(issue.related_test.is_some());
        assert!(issue.suggested_test.is_some());
        assert_eq!(issue.agent_command.as_deref(), Some(CARRIED_HEALTH_HANDOFF));
        assert!(issue.no_action_reason.is_none());
    }
    Ok(())
}

#[test]
fn mixed_health_regression_keeps_repair_visible_over_improvement() -> Result<(), String> {
    let repo_root = repo_root()?;
    let inputs = serde_json::json!({
        "assistant_health": "fixtures/boundary_gap/expected/assistant-loop-health/multi-proof/assistant-loop-health.json",
        "coverage_frontier": "fixtures/boundary_gap/expected/pr-review-front-panel/coverage-flat-grip-improved/coverage-grip-frontier.json"
    });
    let expected_md_path = repo_root.join(
        "fixtures/boundary_gap/expected/pr-review-front-panel/mixed-health/pr-review-front-panel.md",
    );
    let mut input = fixture_input(&repo_root, &inputs, &expected_md_path)?;
    let mut health: Value = serde_json::from_str(
        input
            .assistant_health_json
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .ok_or_else(|| "assistant health fixture missing".to_string())?,
    )
    .map_err(|err| format!("parse assistant health fixture failed: {err}"))?;
    health["proofs"][1]["movement_state"] = Value::String("regressed".to_string());
    health["proofs"][1]["movement"]["after_class"] =
        Value::String("reachable_unrevealed".to_string());
    input.assistant_health_json = Some(Ok(health.to_string()));

    let report = build_pr_review_front_panel_report(input);
    assert_eq!(report.summary.top_issue_state, "actionable");
    assert_eq!(report.summary.policy_state, "none");
    assert_eq!(report.movement.state, "regressed");
    assert!(report.top_issue.is_some());
    Ok(())
}

#[test]
fn health_only_regression_does_not_create_policy_authority() -> Result<(), String> {
    let repo_root = repo_root()?;
    let inputs = serde_json::json!({
        "assistant_health": "fixtures/boundary_gap/expected/assistant-loop-health/regressed/assistant-loop-health.json"
    });
    let expected_md_path = repo_root.join(
        "fixtures/boundary_gap/expected/pr-review-front-panel/mixed-health/pr-review-front-panel.md",
    );
    let input = fixture_input(&repo_root, &inputs, &expected_md_path)?;
    let report = build_pr_review_front_panel_report(input);
    assert_eq!(report.summary.top_issue_state, "actionable");
    assert_eq!(report.summary.policy_state, "none");
    assert_eq!(report.movement.state, "regressed");
    assert!(report.top_issue.is_some());

    let mut authorized = fixture_input(&repo_root, &inputs, &expected_md_path)?;
    authorized.gate_decision_path = Some("gate.json".to_string());
    authorized.gate_decision_json = Some(Ok(
        serde_json::json!({"status": "not_configured"}).to_string()
    ));
    let report = build_pr_review_front_panel_report(authorized);
    assert_eq!(report.summary.top_issue_state, "actionable");
    assert_eq!(report.summary.policy_state, "new_policy_eligible");
    Ok(())
}

#[test]
fn receipt_class_identity_rejects_vacuous_or_unknown_evidence() -> Result<(), String> {
    let mut selected = serde_json::json!({
        "receipt": {"artifact": "receipt.json"},
        "seam": {"seam_id": "seam-1"},
        "movement": {
            "source_state": "improved",
            "before_class": "weakly_gripped",
            "after_class": "strongly_gripped"
        }
    });
    let parsed = serde_json::json!({
        "provenance": {
            "seam_id": "seam-1",
            "movement": "improved",
            "before_class": "weakly_gripped",
            "after_class": "strongly_gripped"
        },
        "seam": {
            "seam_id": "seam-1",
            "change": "improved",
            "before": "weakly_gripped",
            "after": "strongly_gripped"
        },
        "summary": {"next_action": {"kind": "improved"}}
    });
    for (label, value) in [
        ("missing", Value::Object(serde_json::Map::new())),
        ("null", Value::Null),
        ("unknown", Value::String("unknown".to_string())),
    ] {
        selected["movement"]["after_class"] = value;
        assert_eq!(
            selected_proof_receipt_status(&selected, Some(&parsed), Some("receipt.json")),
            RECEIPT_MISSING,
            "{label} selected after class must not authenticate a receipt"
        );
    }
    selected["movement"]["after_class"] = Value::String("strongly_gripped".to_string());
    let mut absent = parsed.clone();
    if let Some(object) = absent["provenance"].as_object_mut() {
        object.remove("before_class");
        object.remove("after_class");
    }
    if let Some(object) = absent["seam"].as_object_mut() {
        object.remove("before");
        object.remove("after");
    }
    assert_eq!(
        selected_proof_receipt_status(&selected, Some(&absent), Some("receipt.json")),
        RECEIPT_MISSING
    );
    Ok(())
}

#[test]
fn receipt_class_identity_normalizes_grip_aliases() -> Result<(), String> {
    let selected = serde_json::json!({
        "receipt": {"artifact": "receipt.json"},
        "seam": {"seam_id": "seam-1"},
        "movement": {
            "source_state": "improved",
            "before_class": "weakly_gripped",
            "after_class": "strongly_gripped"
        }
    });
    let parsed = serde_json::json!({
        "provenance": {
            "seam_id": "seam-1",
            "movement": "improved",
            "before_class": "weakly_exposed",
            "after_class": "exposed"
        },
        "seam": {
            "seam_id": "seam-1",
            "change": "improved",
            "before": "weakly_exposed",
            "after": "exposed"
        },
        "summary": {"next_action": {"kind": "improved"}}
    });
    assert_eq!(
        selected_proof_receipt_status(&selected, Some(&parsed), Some("receipt.json")),
        "receipt_movement_improved"
    );
    Ok(())
}

#[test]
fn ungripped_receipt_alias_matches_without_promoting_improvement() -> Result<(), String> {
    let selected = serde_json::json!({
        "receipt": {"artifact": "receipt.json"},
        "seam": {"seam_id": "seam-1"},
        "movement": {
            "source_state": "changed",
            "before_class": "ungripped",
            "after_class": "weakly_gripped"
        }
    });
    let parsed = serde_json::json!({
        "provenance": {
            "seam_id": "seam-1",
            "movement": "changed",
            "before_class": "no_static_path",
            "after_class": "weakly_exposed"
        },
        "seam": {
            "seam_id": "seam-1",
            "change": "changed",
            "before": "no_static_path",
            "after": "weakly_exposed"
        },
        "summary": {"next_action": {"kind": "changed"}}
    });
    assert_eq!(
        selected_proof_receipt_status(&selected, Some(&parsed), Some("receipt.json")),
        "receipt_found"
    );

    let improvement = PanelMovement {
        state: "improved".to_string(),
        before_class: Some("ungripped".to_string()),
        after_class: Some("ungripped".to_string()),
        source_artifact: None,
    };
    assert!(!movement_has_concrete_improvement(&improvement));
    Ok(())
}

fn fixture_input(
    repo_root: &Path,
    inputs: &Value,
    expected_md_path: &Path,
) -> Result<PrReviewFrontPanelInput, String> {
    let pr_guidance = path_from_inputs(inputs, "pr_guidance");
    let first_action = path_from_inputs(inputs, "first_action");
    let assistant_proof = path_from_inputs(inputs, "assistant_proof");
    let assistant_health = path_from_inputs(inputs, "assistant_health");
    let ledger = path_from_inputs(inputs, "ledger");
    let baseline_delta = path_from_inputs(inputs, "baseline_delta");
    let zero_status = path_from_inputs(inputs, "zero_status");
    let gate_decision = path_from_inputs(inputs, "gate_decision");
    let recommendation_calibration = path_from_inputs(inputs, "recommendation_calibration");
    let mutation_calibration = path_from_inputs(inputs, "mutation_calibration");
    let coverage_frontier = path_from_inputs(inputs, "coverage_frontier");
    let receipt = path_from_inputs(inputs, "receipt");

    Ok(PrReviewFrontPanelInput {
        root: string_path(inputs, &["root"]).unwrap_or_else(|| {
            if first_action.is_some() || assistant_health.is_some() {
                "fixtures/boundary_gap/input".to_string()
            } else {
                ".".to_string()
            }
        }),
        generated_at: "2026-05-09T12:00:00Z".to_string(),
        out_md_path: fixture_path(repo_root, expected_md_path),
        pr_guidance_json: pr_guidance.as_deref().map(|path| {
            crate::bounded_input::read_to_string(repo_root.join(path)).map_err(|err| {
                format!(
                    "read PR guidance {path} failed: {}",
                    crate::bounded_input::read_failure_detail(&err)
                )
            })
        }),
        first_action_json: read_optional_fixture(repo_root, first_action.as_deref())?,
        assistant_proof_json: read_optional_fixture_typed(repo_root, assistant_proof.as_deref())?,
        assistant_health_json: read_optional_fixture(repo_root, assistant_health.as_deref())?,
        ledger_json: read_optional_fixture(repo_root, ledger.as_deref())?,
        baseline_delta_json: read_optional_fixture(repo_root, baseline_delta.as_deref())?,
        zero_status_json: read_optional_fixture(repo_root, zero_status.as_deref())?,
        gate_decision_json: read_optional_fixture(repo_root, gate_decision.as_deref())?,
        recommendation_calibration_json: read_optional_fixture(
            repo_root,
            recommendation_calibration.as_deref(),
        )?,
        mutation_calibration_json: read_optional_fixture(
            repo_root,
            mutation_calibration.as_deref(),
        )?,
        coverage_frontier_json: read_optional_fixture(repo_root, coverage_frontier.as_deref())?,
        receipt_json: read_optional_fixture(repo_root, receipt.as_deref())?,
        pr_guidance_path: pr_guidance,
        first_action_path: first_action,
        assistant_proof_path: assistant_proof,
        assistant_health_path: assistant_health,
        ledger_path: ledger,
        baseline_delta_path: baseline_delta,
        zero_status_path: zero_status,
        gate_decision_path: gate_decision,
        recommendation_calibration_path: recommendation_calibration,
        mutation_calibration_path: mutation_calibration,
        coverage_frontier_path: coverage_frontier,
        receipt_path: receipt,
    })
}

// ── #14631: the stderr warning line names the proof path once ────────

const PROMOTED_PROOF_PATH: &str = "work/test-oracle-assistant-proof.json";

fn proof_warning_line(input: PrReviewFrontPanelInput) -> Result<String, String> {
    let report = build_pr_review_front_panel_report(input);
    pr_review_front_panel_input_warnings(&report)
        .into_iter()
        .find(|line| line.starts_with("Assistant proof artifact is "))
        .ok_or_else(|| format!("no assistant proof warning line: {:?}", report.warnings))
}

/// An unreadable proof promoted to `missing_required_input` keeps a read
/// cause that already names the path; the renderer must not append it.
#[test]
fn promoted_unreadable_proof_line_names_its_path_once() -> Result<(), String> {
    let mut input = blank_panel_input();
    input.assistant_proof_path = Some(PROMOTED_PROOF_PATH.to_string());
    input.assistant_proof_json = Some(Err(PanelInputError {
        not_found: false,
        message: format!("read assistant proof {PROMOTED_PROOF_PATH} failed: is a directory"),
    }));
    let line = proof_warning_line(input)?;
    assert_eq!(
        line,
        format!(
            "Assistant proof artifact is unreadable: read assistant proof \
                 {PROMOTED_PROOF_PATH} failed: is a directory"
        )
    );
    assert_eq!(line.matches(PROMOTED_PROOF_PATH).count(), 1, "{line}");
    Ok(())
}

/// Negative control: the generic absent-proof sentence names no path, so
/// the renderer still appends it exactly once.
#[test]
fn generic_missing_proof_line_still_appends_its_path() -> Result<(), String> {
    let mut input = blank_panel_input();
    input.assistant_proof_path = Some(PROMOTED_PROOF_PATH.to_string());
    input.assistant_proof_json = Some(Err(PanelInputError {
        not_found: true,
        message: format!("read assistant proof {PROMOTED_PROOF_PATH} failed: not found"),
    }));
    let line = proof_warning_line(input)?;
    assert_eq!(
        line,
        format!("Assistant proof artifact is missing: {PROMOTED_PROOF_PATH}")
    );
    Ok(())
}

// ── #3906: carried repair start, never a synthesized one ─────────────

const PANEL_CARRIED_REPAIR: &str = "ripr agent repair --root . --seam-id seam-a --phase before";

fn blank_panel_input() -> PrReviewFrontPanelInput {
    PrReviewFrontPanelInput {
        root: ".".to_string(),
        generated_at: "2026-05-09T12:00:00Z".to_string(),
        out_md_path: "target/ripr/reports/pr-review-front-panel.md".to_string(),
        pr_guidance_path: None,
        first_action_path: None,
        assistant_proof_path: None,
        assistant_health_path: None,
        ledger_path: None,
        baseline_delta_path: None,
        zero_status_path: None,
        gate_decision_path: None,
        recommendation_calibration_path: None,
        mutation_calibration_path: None,
        coverage_frontier_path: None,
        receipt_path: None,
        pr_guidance_json: None,
        first_action_json: None,
        assistant_proof_json: None,
        assistant_health_json: None,
        ledger_json: None,
        baseline_delta_json: None,
        zero_status_json: None,
        gate_decision_json: None,
        recommendation_calibration_json: None,
        mutation_calibration_json: None,
        coverage_frontier_json: None,
        receipt_json: None,
    }
}

fn rendered_panel(
    input: PrReviewFrontPanelInput,
) -> Result<(PanelTopIssue, String, String), String> {
    let report = build_pr_review_front_panel_report(input);
    let json = render_pr_review_front_panel_json(&report)?;
    let markdown = render_pr_review_front_panel_markdown(&report);
    let issue = report
        .top_issue
        .ok_or_else(|| format!("expected a top issue: {json}"))?;
    Ok((issue, json, markdown))
}

fn assert_no_repair_loop_command(json: &str, markdown: &str) {
    for text in [json, markdown] {
        assert!(
            !text.contains("agent start"),
            "synthesized agent start: {text}"
        );
        assert!(
            !text.contains("agent repair"),
            "uncarried agent repair: {text}"
        );
    }
}

fn assert_repair_start_leads(issue: &PanelTopIssue, markdown: &str) {
    assert_eq!(issue.repair_command.as_deref(), Some(PANEL_CARRIED_REPAIR));
    assert_eq!(issue.agent_command.as_deref(), Some(PANEL_CARRIED_REPAIR));
    let line = format!("- Repair start: `{PANEL_CARRIED_REPAIR}`\n");
    assert_eq!(
        markdown.matches(&line).count(),
        2,
        "the repair start leads the top issue and the Repair block: {markdown}"
    );
    // #3906 (F60-14): each start is followed by its after phase, and
    // verify and receipt are the manual alternative.
    let transaction = format!("{line}- {REPAIR_AFTER_PHASE_LABEL}: {REPAIR_AFTER_PHASE_STEP}\n");
    assert_eq!(markdown.matches(&transaction).count(), 2, "{markdown}");
    assert!(
        !markdown.contains(&format!("- {VERIFY_AFTER_EDIT_LABEL}:")),
        "{markdown}"
    );
    assert!(
        !markdown.contains(&format!("- {RECEIPT_AFTER_VERIFY_LABEL}:")),
        "{markdown}"
    );
    assert!(
        markdown.contains(&format!("- {MANUAL_VERIFY_LABEL}:")),
        "{markdown}"
    );
    assert!(!markdown.contains("- Agent handoff:"), "{markdown}");
}

fn first_action_json(repair: Option<&str>) -> String {
    let mut commands = serde_json::json!({
        "verify": "ripr agent verify --root . --json",
        "receipt": "ripr agent receipt --root . --json"
    });
    if let Some(repair) = repair {
        commands["repair"] = Value::from(repair);
    }
    serde_json::json!({
        "status": "actionable",
        "selected": {
            "seam_id": "seam-a",
            "path": "src/lib.rs",
            "line": 3,
            "classification": "weakly_exposed"
        },
        "commands": commands
    })
    .to_string()
}

#[test]
fn first_action_top_issue_carries_repair_start_and_never_synthesizes_one() -> Result<(), String> {
    let mut without = blank_panel_input();
    without.first_action_path = Some("first-action.json".to_string());
    without.first_action_json = Some(Ok(first_action_json(None)));
    let (issue, json, markdown) = rendered_panel(without)?;
    assert_eq!(issue.seam_id.as_deref(), Some("seam-a"));
    assert_eq!(issue.repair_command, None);
    assert_eq!(issue.agent_command, None);
    assert_no_repair_loop_command(&json, &markdown);

    let mut with = blank_panel_input();
    with.first_action_path = Some("first-action.json".to_string());
    with.first_action_json = Some(Ok(first_action_json(Some(PANEL_CARRIED_REPAIR))));
    let (issue, json, markdown) = rendered_panel(with)?;
    assert_repair_start_leads(&issue, &markdown);
    assert!(json.contains(&format!("\"repair_command\": \"{PANEL_CARRIED_REPAIR}\"")));
    assert!(!json.contains("agent start"));
    Ok(())
}

#[test]
fn guidance_top_issue_carries_repair_start_else_the_inspection_command() -> Result<(), String> {
    let inspection = "ripr agent brief --root . --seam-id seam-a --json";
    let guidance = |repair: Option<&str>| {
        let mut llm_guidance = serde_json::json!({ "command": inspection });
        if let Some(repair) = repair {
            llm_guidance["repair_command"] = Value::from(repair);
        }
        serde_json::json!({
            "summary_only": [{
                "seam_id": "seam-a",
                "missing_discriminator": "x == 1",
                "llm_guidance": llm_guidance
            }]
        })
        .to_string()
    };
    let input = |repair: Option<&str>| {
        let mut input = blank_panel_input();
        input.first_action_path = Some("first-action.json".to_string());
        input.first_action_json = Some(Ok(first_action_json(None)));
        input.pr_guidance_path = Some("comments.json".to_string());
        input.pr_guidance_json = Some(Ok(guidance(repair)));
        input
    };

    let (issue, json, markdown) = rendered_panel(input(None))?;
    assert_eq!(issue.source, "pr_guidance");
    assert_eq!(issue.repair_command, None);
    assert_eq!(issue.agent_command.as_deref(), Some(inspection));
    assert_no_repair_loop_command(&json, &markdown);

    let (issue, _json, _markdown) = rendered_panel(input(Some(PANEL_CARRIED_REPAIR)))?;
    assert_eq!(issue.source, "pr_guidance");
    assert_eq!(issue.repair_command.as_deref(), Some(PANEL_CARRIED_REPAIR));
    assert_eq!(issue.agent_command.as_deref(), Some(PANEL_CARRIED_REPAIR));
    Ok(())
}

#[test]
fn acknowledged_gate_top_issue_carries_only_the_gate_route_repair_start() -> Result<(), String> {
    let repo_root = repo_root()?;
    let inputs = serde_json::json!({
        "gate_decision": "fixtures/boundary_gap/expected/pr-evidence-ledger/mixed/gate-decision.json"
    });
    let expected_md_path = repo_root.join(
        "fixtures/boundary_gap/expected/pr-review-front-panel/acknowledged/pr-review-front-panel.md",
    );
    let without = fixture_input(&repo_root, &inputs, &expected_md_path)?;
    let (issue, json, markdown) = rendered_panel(without)?;
    assert_eq!(issue.source, "gate_decision");
    assert_eq!(issue.seam_id.as_deref(), Some("ack"));
    assert_eq!(issue.agent_command, None);
    assert_no_repair_loop_command(&json, &markdown);

    let mut with = fixture_input(&repo_root, &inputs, &expected_md_path)?;
    let mut gate: Value = serde_json::from_str(
        with.gate_decision_json
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .ok_or_else(|| "gate fixture missing".to_string())?,
    )
    .map_err(|err| format!("parse gate fixture: {err}"))?;
    gate["decisions"][0]["repair_route"] =
        serde_json::json!({ "repair_command": PANEL_CARRIED_REPAIR });
    with.gate_decision_json = Some(Ok(gate.to_string()));
    let (issue, _json, markdown) = rendered_panel(with)?;
    assert_eq!(issue.source, "gate_decision");
    assert_eq!(issue.repair_command.as_deref(), Some(PANEL_CARRIED_REPAIR));
    assert_eq!(issue.agent_command.as_deref(), Some(PANEL_CARRIED_REPAIR));
    // A waived finding shows no Repair block, so the start leads only the
    // top issue.
    assert!(markdown.contains(&format!("- Repair start: `{PANEL_CARRIED_REPAIR}`\n")));
    Ok(())
}

fn python_ledger_panel(records: Vec<Value>, with_path: bool) -> PrReviewFrontPanelReport {
    let mut input = blank_panel_input();
    if with_path {
        input.ledger_path = Some("target/ripr/reports/gap-ledger.json".to_string());
    }
    input.ledger_json = Some(Ok(serde_json::json!({ "records": records }).to_string()));
    build_pr_review_front_panel_report(input)
}

fn python_record(state: &str, repairability: &str) -> Value {
    serde_json::json!({
        "language": "python",
        "language_status": "preview",
        "gap_state": state,
        "repairability": repairability,
        "gap_id": "gap-1",
        "anchor": { "file": "pkg/mod.py", "line": 7 }
    })
}

#[test]
fn python_no_action_states_render_their_own_vocabulary_without_a_repair_route() -> Result<(), String>
{
    let cases = [
        (
            "already_observed",
            "Python evidence is already observed; no repair packet emitted.",
            "Current Python test evidence already observes the changed behavior.",
        ),
        (
            "no_related_test",
            "Python evidence has no safe related-test route.",
            "No related static Python test path was found for the changed owner.",
        ),
        (
            "heuristic_only",
            "Python evidence is heuristic-only; no repair packet emitted.",
            "Only heuristic Python related-test proximity was found.",
        ),
        (
            "static_limitation",
            "Python repair routing stopped at a static limitation.",
            "Python preview hit static limitation `unknown`.",
        ),
    ];
    for (state, headline, evidence) in cases {
        let report = python_ledger_panel(vec![python_record(state, "no_action")], true);
        assert_eq!(report.summary.top_issue_state, state);
        assert_eq!(report.summary.headline, headline);
        assert_eq!(report.summary.placement, "not_available");
        let issue = report
            .top_issue
            .as_ref()
            .ok_or_else(|| format!("{state}: top issue missing"))?;
        assert_eq!(issue.source, "gap_decision_ledger");
        assert_eq!(issue.classification.as_deref(), Some(state));
        assert_eq!(issue.current_evidence_strength.as_deref(), Some(evidence));
        assert_eq!(issue.path.as_deref(), Some("pkg/mod.py"));
        assert_eq!(issue.line, Some(7));
        assert_eq!(issue.repair_command, None);
        assert_eq!(issue.agent_command, None);
        assert_eq!(issue.receipt.status, RECEIPT_NOT_APPLICABLE);
        let json = render_pr_review_front_panel_json(&report)?;
        let markdown = render_pr_review_front_panel_markdown(&report);
        assert_no_repair_loop_command(&json, &markdown);
        assert!(
            markdown.contains("- Why not actionable: "),
            "{state}: {markdown}"
        );
        assert!(
            report
                .artifacts
                .iter()
                .any(|artifact| artifact.label == "Gap decision ledger"),
            "{state}: ledger artifact must be listed"
        );
    }
    Ok(())
}

#[test]
fn python_static_limitation_reason_names_the_limit_and_defaults_the_detail() -> Result<(), String> {
    let mut record = python_record("static_limitation", "analyzer_limitation");
    record["static_limit_kind"] = serde_json::json!("dynamic_dispatch");
    let report = python_ledger_panel(vec![record.clone()], true);
    let issue = report
        .top_issue
        .as_ref()
        .ok_or_else(|| "top issue missing".to_string())?;
    assert_eq!(
        issue.current_evidence_strength.as_deref(),
        Some("Python preview hit static limitation `dynamic_dispatch`.")
    );
    assert_eq!(
        issue.no_action_reason.as_deref(),
        Some(
            "static limit `dynamic_dispatch` prevents a safe repair packet: \
                 syntax-first Python preview evidence cannot route this shape safely"
        )
    );

    record["static_limit_detail"] = serde_json::json!("decorator rewrites the callee");
    let report = python_ledger_panel(vec![record], true);
    let issue = report
        .top_issue
        .as_ref()
        .ok_or_else(|| "top issue missing".to_string())?;
    assert_eq!(
        issue.no_action_reason.as_deref(),
        Some(
            "static limit `dynamic_dispatch` prevents a safe repair packet: \
                 decorator rewrites the callee"
        )
    );
    Ok(())
}

#[test]
fn python_no_action_ledger_fails_closed_on_ineligible_records() {
    let mut stable = python_record("heuristic_only", "no_action");
    stable["language_status"] = serde_json::json!("stable");
    let mut rust = python_record("heuristic_only", "no_action");
    rust["language"] = serde_json::json!("rust");
    let repairable = python_record("heuristic_only", "repairable");
    let unknown_state = python_record("brand_new_state", "no_action");
    let mut no_state = python_record("heuristic_only", "no_action");
    if let Some(object) = no_state.as_object_mut() {
        object.remove("gap_state");
    }
    for record in [stable, rust, repairable, unknown_state, no_state] {
        let report = python_ledger_panel(vec![record.clone()], true);
        assert!(report.top_issue.is_none(), "must not promote: {record}");
        assert_eq!(report.summary.top_issue_state, "no_actionable_seam");
        assert_eq!(
            report.summary.headline,
            "No actionable PR-local RIPR guidance."
        );
    }
}

#[test]
fn python_no_action_ledger_requires_its_path_and_skips_to_first_eligible_record() {
    // Loaded ledger text without a ledger path cannot name a source artifact.
    let report = python_ledger_panel(vec![python_record("no_related_test", "no_action")], false);
    assert!(report.top_issue.is_none());
    assert_eq!(report.summary.top_issue_state, "no_actionable_seam");

    // An ineligible leading record is skipped; the first eligible one wins.
    let mut skipped = python_record("heuristic_only", "repairable");
    skipped["gap_id"] = serde_json::json!("skipped");
    let mut wanted = python_record("no_related_test", "analyzer_limitation");
    wanted["gap_id"] = serde_json::json!("wanted");
    let mut later = python_record("already_observed", "no_action");
    later["gap_id"] = serde_json::json!("later");
    let report = python_ledger_panel(vec![skipped, wanted, later], true);
    let seam = report.top_issue.as_ref().and_then(|i| i.seam_id.as_deref());
    assert_eq!(seam, Some("wanted"));
    assert_eq!(report.summary.top_issue_state, "no_related_test");
}

fn path_from_inputs(inputs: &Value, key: &str) -> Option<String> {
    inputs.get(key).and_then(value_as_string)
}

fn read_optional_fixture(
    repo_root: &Path,
    path: Option<&str>,
) -> Result<Option<Result<String, String>>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    let absolute = repo_root.join(path);
    if absolute.exists() {
        return Ok(Some(Ok(read_file(&absolute)?)));
    }
    Ok(Some(Err(format!(
        "{} does not exist",
        display_path(&absolute)
    ))))
}

/// [`read_optional_fixture`] for the assistant proof: the not-found case is
/// derived from the io error kind so the fixture inputs match the typed
/// production reader (#14553).
fn read_optional_fixture_typed(
    repo_root: &Path,
    path: Option<&str>,
) -> Result<Option<Result<String, PanelInputError>>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    let absolute = repo_root.join(path);
    match std::fs::read_to_string(&absolute) {
        Ok(text) => Ok(Some(Ok(text))),
        Err(error) => Ok(Some(Err(PanelInputError {
            not_found: error.kind() == std::io::ErrorKind::NotFound,
            message: format!(
                "read assistant proof {} failed: {error}",
                display_path(&absolute)
            ),
        }))),
    }
}

fn fixture_path(repo_root: &Path, path: &Path) -> String {
    match path.strip_prefix(repo_root) {
        Ok(relative) => display_path(relative),
        Err(_) => display_path(path),
    }
}

/// A backtick in a command does not close the code span it is shown in.
#[test]
fn a_backtick_in_a_command_stays_inside_its_code_span() -> Result<(), String> {
    let command = "ripr agent repair 'a` ![x](https://example.com)'";
    let mut input = blank_panel_input();
    input.first_action_path = Some("first-action.json".to_string());
    input.first_action_json = Some(Ok(first_action_json(Some(command))));
    let (_issue, _json, markdown) = rendered_panel(input)?;
    assert_eq!(
        markdown
            .matches(&format!("- Repair start: ``{command}``\n"))
            .count(),
        2,
        "{markdown}"
    );
    Ok(())
}
