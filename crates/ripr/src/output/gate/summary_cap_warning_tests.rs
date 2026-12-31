#![cfg(not(ripr_lib_test_skip = "output"))]
//! Focused #21622 coverage in its own module under `output::gate`.

use super::*;
use crate::app::Mode;
use crate::output::gap_decision_ledger::parse_gap_records_json;
use crate::output::review_comments::render_gap_record_review_comments_json;
use crate::testing::fixture_workspace::hermetic_gate_fixture_root;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn temp_dir(name: &str) -> Result<PathBuf, String> {
    let path = std::env::temp_dir().join(format!(
        "ripr-gate-summary-cap-{name}-{}",
        std::process::id()
    ));
    if path.exists() {
        fs::remove_dir_all(&path).map_err(|err| err.to_string())?;
    }
    fs::create_dir_all(&path).map_err(|err| err.to_string())?;
    Ok(path)
}

fn write_temp_json(dir: &Path, name: &str, contents: &str) -> Result<PathBuf, String> {
    let path = dir.join(name);
    fs::write(&path, contents).map_err(|err| err.to_string())?;
    Ok(path)
}

fn minimal_guidance_document() -> Value {
    json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "status": "advisory",
        "root": ".",
        "base": "main",
        "head": "HEAD",
        "comments": [],
        "summary_only": [],
        "suppressed": [],
        "warnings": []
    })
}

fn summary_cap_suppressed(count: usize) -> Vec<Value> {
    (0..count)
        .map(|index| {
            json!({
                "gap_id": format!("gap:summary-cap:{index}"),
                "file": "src/a.rs",
                "line": index + 1,
                "reason": "summary_cap",
                "message": "The PR guidance summary item cap was reached."
            })
        })
        .collect()
}

fn gate_report_from_guidance(doc: &Value, mode: GateMode) -> Result<GateDecisionReport, String> {
    let root = temp_dir("gate-summary-cap")?;
    let body = serde_json::to_string(doc).map_err(|err| err.to_string())?;
    let path = write_temp_json(&root, "guidance.json", &body)?;
    let rel = path
        .strip_prefix(&root)
        .map_err(|err| err.to_string())?
        .to_path_buf();
    let input = GateEvaluateInput {
        root,
        repo_exposure: None,
        pr_guidance: Some(rel),
        gap_ledger: None,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };
    build_gate_decision_report(&input)
}

const CALIBRATED_BASELINE: &str = "fixtures/boundary_gap/expected/calibrated-gate/calibrated-high-confidence-new-gap/baseline.json";

fn gate_report_calibrated(
    doc: &Value,
) -> Result<
    (
        Arc<crate::testing::fixture_workspace::HermeticGateFixture>,
        GateDecisionReport,
    ),
    String,
> {
    let fixture = hermetic_gate_fixture_root()?;
    let guidance_rel = "guidance-cap-warning.json";
    fs::write(
        fixture.path().join(guidance_rel),
        serde_json::to_string(doc).map_err(|err| err.to_string())?,
    )
    .map_err(|err| err.to_string())?;
    let input = GateEvaluateInput {
        root: fixture.path().to_path_buf(),
        repo_exposure: None,
        pr_guidance: Some(PathBuf::from(guidance_rel)),
        gap_ledger: None,
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: Some(PathBuf::from(CALIBRATED_BASELINE)),
        mode: GateMode::CalibratedGate,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };
    let report = build_gate_decision_report(&input)?;
    Ok((fixture, report))
}

fn cap_warning_count(report: &GateDecisionReport) -> usize {
    report
        .warnings
        .iter()
        .filter(|warning| warning.contains("cap_omitted_seams:"))
        .count()
}

fn eligible_gap_record(gap_id: &str, dedupe: &str) -> Value {
    json!({
        "source_currentness": "candidate_current",
        "gap_id": gap_id,
        "seam_id": gap_id,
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
            "dedupe_fingerprint": dedupe
        },
        "repair_route": {
            "route_kind": "AddBoundaryAssertion",
            "target_file": "tests/pricing.rs",
            "assertion_shape": "assert_eq!(discount(100, 100), 90)",
            "changed_behavior": "amount == threshold"
        },
        "verification_commands": ["cargo xtask fixtures boundary_gap"],
        "projection_eligibility": {
            "pr_comment": {
                "eligible": true,
                "reason": "stable_anchor_and_repair_route"
            }
        }
    })
}

#[test]
fn gate_summary_cap_suppressed_cards_trigger_cap_omitted_warnings() -> Result<(), String> {
    let ledger_caps = (0..17)
        .map(|index| {
            eligible_gap_record(
                &format!("gap:ledger-cap:{index}"),
                &format!("dedupe:ledger-cap:{index}"),
            )
        })
        .collect::<Vec<_>>();
    let records_json = json!({ "records": ledger_caps }).to_string();
    let records = parse_gap_records_json(&records_json)?;
    let ledger_rendered = render_gap_record_review_comments_json(
        Path::new("."),
        "main",
        "HEAD",
        &Mode::Draft,
        "target/ripr/reports/gap-decision-ledger.json",
        &records,
    )?;
    let ledger_doc: Value =
        serde_json::from_str(&ledger_rendered).map_err(|err| err.to_string())?;
    let omitted = ledger_doc["analysis_scope"]["cap_omitted_seams"]
        .as_u64()
        .ok_or("ledger render should disclose cap_omitted_seams")?;
    assert_eq!(omitted, 4, "{ledger_doc}");
    let ack = gate_report_from_guidance(&ledger_doc, GateMode::Acknowledgeable)?;
    assert_eq!(cap_warning_count(&ack), 1, "{:?}", ack.warnings);
    assert!(
        ack.warnings
            .iter()
            .any(|warning| warning.contains(&format!("cap_omitted_seams: {omitted} seam(s)"))),
        "{:?}",
        ack.warnings
    );
    let (_fixture, calibrated) = gate_report_calibrated(&ledger_doc)?;
    assert_eq!(calibrated.status, GATE_STATUS_BLOCKED, "{calibrated:?}");
    assert!(
        calibrated
            .warnings
            .iter()
            .any(|warning| warning == CAP_BLOCK_WARNING),
        "{:?}",
        calibrated.warnings
    );

    let combined_root = temp_dir("gate-summary-cap-ledger")?;
    let ledger_rel = "cap-warning-ledger.json";
    fs::write(combined_root.join(ledger_rel), records_json.clone())
        .map_err(|err| err.to_string())?;
    let guidance_rel = "cap-warning-guidance.json";
    fs::write(combined_root.join(guidance_rel), ledger_rendered.as_bytes())
        .map_err(|err| err.to_string())?;
    let combined_input = GateEvaluateInput {
        root: combined_root.clone(),
        repo_exposure: None,
        pr_guidance: Some(PathBuf::from(guidance_rel)),
        gap_ledger: Some(PathBuf::from(ledger_rel)),
        sarif_policy: None,
        labels_json: None,
        labels: Vec::new(),
        agent_verify: None,
        agent_receipt: None,
        recommendation_calibration: None,
        mutation_calibration: None,
        baseline: None,
        mode: GateMode::Acknowledgeable,
        acknowledgement_labels: Vec::new(),
        exception_policy: None,
        acknowledgements: None,
    };
    let combined = build_gate_decision_report(&combined_input)?;
    assert_eq!(
        cap_warning_count(&combined),
        0,
        "ledger-backed evaluation must not treat render-cap omissions as unjudged: {:?}",
        combined.warnings
    );

    // #21681: beside a ledger that lacks some of the findings, the review was
    // rendered from another ledger, so what its cap left out is unjudged.
    let other_ledger = json!({ "records": ledger_caps.get(..1) }).to_string();
    fs::write(combined_root.join(ledger_rel), other_ledger).map_err(|err| err.to_string())?;
    let beside_another = build_gate_decision_report(&combined_input)?;
    assert_eq!(
        cap_warning_count(&beside_another),
        1,
        "{:?}",
        beside_another.warnings
    );

    let mut both = minimal_guidance_document();
    both["analysis_scope"] = json!({
        "scope": "gap_ledger_artifact",
        "cap_omitted_seams": 3,
        "cap_omitted_seams_may_include_changed_lines": true
    });
    both["suppressed"] = json!(summary_cap_suppressed(3));
    let both_report = gate_report_from_guidance(&both, GateMode::VisibleOnly)?;
    assert_eq!(cap_warning_count(&both_report), 1);
    assert!(
        both_report.warnings[0].contains("cap_omitted_seams: 3 seam(s)"),
        "{:?}",
        both_report.warnings
    );

    let mut suppressed_only = minimal_guidance_document();
    suppressed_only["suppressed"] = json!(summary_cap_suppressed(2));
    let legacy = gate_report_from_guidance(&suppressed_only, GateMode::BaselineCheck)?;
    assert_eq!(cap_warning_count(&legacy), 1);
    assert!(
        legacy.warnings[0].contains("cap_omitted_seams: 2 seam(s)"),
        "{:?}",
        legacy.warnings
    );
    let (_fixture, legacy_blocked) = gate_report_calibrated(&suppressed_only)?;
    assert_eq!(legacy_blocked.status, GATE_STATUS_BLOCKED);

    let mut at_cap = minimal_guidance_document();
    at_cap["analysis_scope"] = json!({"cap_omitted_seams": 0});
    let quiet = gate_report_from_guidance(&at_cap, GateMode::Acknowledgeable)?;
    assert_eq!(cap_warning_count(&quiet), 0, "{:?}", quiet.warnings);
    assert_eq!(quiet.status, "pass", "{quiet:?}");

    let mut other = minimal_guidance_document();
    other["suppressed"] = json!([{
        "gap_id": "gap:other",
        "reason": "not_pr_comment_eligible",
        "message": "ineligible"
    }]);
    let unrelated = gate_report_from_guidance(&other, GateMode::Acknowledgeable)?;
    assert_eq!(cap_warning_count(&unrelated), 0, "{:?}", unrelated.warnings);

    Ok(())
}
