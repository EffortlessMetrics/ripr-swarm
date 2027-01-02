use super::fixture_input;
use super::*;
use crate::output::gate::{
    gate_decision_cap_omission_notice, gate_decision_inline_detail,
    presentation::gate_decision_should_fail,
};
use crate::testing::fixture_workspace::HermeticGateFixture;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_GUIDANCE_FILE: AtomicUsize = AtomicUsize::new(0);

fn read_repo_fixture(path: &Path) -> Result<String, String> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| "workspace root missing for fixture read".to_string())?;
    fs::read_to_string(root.join(path)).map_err(|err| format!("read {}: {err}", path.display()))
}

fn patch_guidance(scope: Value, run_receipt: Option<Value>) -> Result<Value, String> {
    let source = read_repo_fixture(Path::new(
        "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
    ))?;
    let mut guidance: Value =
        serde_json::from_str(&source).map_err(|err| format!("parse fixture guidance: {err}"))?;
    guidance["analysis_scope"] = scope;
    match run_receipt {
        Some(receipt) => guidance["run_receipt"] = receipt,
        None => {
            if let Some(object) = guidance.as_object_mut() {
                object.remove("run_receipt");
            }
        }
    }
    Ok(guidance)
}

fn cap_scope_with_false_exemption(count: u64) -> Result<Value, String> {
    let source = read_repo_fixture(Path::new(
        "fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json",
    ))?;
    let fixture: Value =
        serde_json::from_str(&source).map_err(|err| format!("parse fixture guidance: {err}"))?;
    let mut scope = fixture["analysis_scope"].clone();
    scope["cap_omitted_seams"] = json!(count);
    scope["cap_omitted_seams_may_include_changed_lines"] = json!(false);
    Ok(scope)
}

fn receipt_with_build(
    fixture: &Arc<HermeticGateFixture>,
    build: Option<&str>,
) -> Result<Value, String> {
    let git = |args: &[&str]| -> Result<String, String> {
        crate::git::run_git(fixture.path(), args).map_err(|err| err.to_string())
    };
    // The corpus copy sits in the temporary folder. Where that folder is inside
    // a checkout, the gate compares the receipt with its `HEAD`; elsewhere (a
    // Windows runner) there is no checkout, and the gate compares nothing.
    let head_sha =
        git(&["rev-parse", "HEAD"]).map_or_else(|_| "0".repeat(40), |head| head.trim().to_string());
    let base_sha = git(&["rev-parse", "main"])
        .map(|value| value.trim().to_string())
        .or_else(|_| git(&["rev-parse", "HEAD~1"]).map(|value| value.trim().to_string()))
        .unwrap_or_else(|_| head_sha.clone());
    let mut receipt = json!({
        "schema_version": "0.1",
        "status": "complete",
        "root_identity": "test-root",
        "base_sha": base_sha,
        "head_sha": head_sha,
        "configured_timeout_ms": 60000,
        "last_completed_phase": "artifact_io",
        "active_phase": null,
        "completed_artifacts": ["comments.json"],
        "missing_artifacts": [],
        "reusable_cache_identity": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        "limitations": [],
        "non_claims": ["static review guidance is advisory evidence only"],
        "atomic_write_status": "committed"
    });
    if let Some(build) = build {
        receipt["analyzer_version"] = json!(build);
    }
    Ok(receipt)
}

fn write_guidance_under_fixture(
    fixture: &Arc<HermeticGateFixture>,
    guidance: &Value,
) -> Result<PathBuf, String> {
    let name = format!(
        "comments-producer-build-{}.json",
        NEXT_GUIDANCE_FILE.fetch_add(1, Ordering::Relaxed)
    );
    let path = fixture.path().join(&name);
    let rendered =
        serde_json::to_string_pretty(guidance).map_err(|err| format!("render guidance: {err}"))?;
    fs::write(&path, rendered).map_err(|err| format!("write guidance: {err}"))?;
    Ok(PathBuf::from(name))
}

fn evaluate_guidance(
    guidance: &Value,
    mode: GateMode,
    baseline: Option<&str>,
) -> Result<GateDecisionReport, String> {
    let (fixture, mut input) = fixture_input(mode)?;
    input.pr_guidance = Some(write_guidance_under_fixture(&fixture, guidance)?);
    if let Some(baseline_path) = baseline {
        input.baseline = Some(PathBuf::from(baseline_path));
    }
    build_gate_decision_report(&input)
}

#[test]
fn same_build_cap_statement_trusted_without_build_mismatch_warning() -> Result<(), String> {
    let build = crate::build_identity::cache_identity();
    let scope = cap_scope_with_false_exemption(4)?;
    let (fixture, _) = fixture_input(GateMode::Acknowledgeable)?;
    let guidance = patch_guidance(scope, Some(receipt_with_build(&fixture, Some(build))?))?;
    let report = evaluate_guidance(&guidance, GateMode::Acknowledgeable, None)?;
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    Ok(())
}

#[test]
fn mismatched_build_cap_warning_blocks_calibrated_gate() -> Result<(), String> {
    let scope = cap_scope_with_false_exemption(4)?;
    let (fixture, _) = fixture_input(GateMode::CalibratedGate)?;
    let guidance = patch_guidance(
        scope,
        Some(receipt_with_build(
            &fixture,
            Some("0.0.0+deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"),
        )?),
    )?;
    let report = evaluate_guidance(
        &guidance,
        GateMode::CalibratedGate,
        Some(
            "fixtures/boundary_gap/expected/calibrated-gate/baseline-check-existing/baseline.json",
        ),
    )?;
    assert!(
        report.warnings.iter().any(|warning| {
            warning.contains("producer build")
                && warning.contains("differs from the evaluating build")
        }),
        "{:?}",
        report.warnings
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("cap_omitted_seams: 4 seam(s)")),
        "{:?}",
        report.warnings
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning == CAP_BLOCK_WARNING),
        "{:?}",
        report.warnings
    );
    assert!(gate_decision_should_fail(&report));
    let notice = gate_decision_cap_omission_notice(&report)
        .ok_or("cap omission notice must be derived from recorded warnings")?;
    assert!(notice.contains("cap_omitted_seams: 4 seam(s)"), "{notice}");
    assert!(
        report.warnings.iter().any(|warning| warning == &notice),
        "{:?}",
        report.warnings
    );
    let detail = gate_decision_inline_detail(&report);
    assert!(
        detail.contains(&notice),
        "inline detail must include the cap omission disclosure, got `{detail}`"
    );
    assert!(
        !detail.trim_end().ends_with(';'),
        "inline detail must not end with a dangling separator, got `{detail}`"
    );
    Ok(())
}

#[test]
fn missing_producer_build_identity_treats_cap_statement_as_not_established() -> Result<(), String> {
    let scope = cap_scope_with_false_exemption(3)?;
    let (fixture, _) = fixture_input(GateMode::Acknowledgeable)?;
    let guidance = patch_guidance(scope, Some(receipt_with_build(&fixture, None)?))?;
    let report = evaluate_guidance(&guidance, GateMode::Acknowledgeable, None)?;
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("run_receipt carries no analyzer_version")),
        "{:?}",
        report.warnings
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("cap_omitted_seams: 3 seam(s)")),
        "{:?}",
        report.warnings
    );
    let notice = gate_decision_cap_omission_notice(&report)
        .ok_or("missing producer build must still surface cap omission notice")?;
    assert!(notice.contains("cap_omitted_seams: 3"));
    Ok(())
}

#[test]
fn mismatched_build_without_cap_omissions_emits_only_build_warning() -> Result<(), String> {
    let scope = cap_scope_with_false_exemption(0)?;
    let (fixture, _) = fixture_input(GateMode::Acknowledgeable)?;
    let guidance = patch_guidance(
        scope,
        Some(receipt_with_build(
            &fixture,
            Some("0.0.0+deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"),
        )?),
    )?;
    let report = evaluate_guidance(&guidance, GateMode::Acknowledgeable, None)?;
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    assert!(
        report.warnings[0].contains("differs from the evaluating build"),
        "{:?}",
        report.warnings
    );
    assert!(
        !report
            .warnings
            .iter()
            .any(|warning| warning == CAP_BLOCK_WARNING),
        "{:?}",
        report.warnings
    );
    Ok(())
}
