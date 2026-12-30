#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;
use crate::domain::{ExposureClass, OracleKind, TestEvidenceEntry, TestEvidenceSummary};
use crate::provider_contract::{
    RIPR_ANALYSIS_REQUEST_SCHEMA_VERSION, RiprAnalysisRequestV1, RiprEvidenceSubjectV1,
    RiprProviderCapabilityV1, RiprProviderContractErrorCodeV1, RiprProviderDiagnosticV1,
    RiprProviderResultClassV1, RiprRepositorySnapshotV1, RiprSourceViewV1,
};

const HASH: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TREE_ID: &str = "git-tree:0123456789abcdef0123456789abcdef01234567";
const TREE_DIGEST: &str = "sha256:a0ea7c116d4ed114740a21f4a4a5967e1e6e31755bb8c8896829278d75d55636";

fn bindings() -> ProductionProviderBindings {
    ProductionProviderBindings {
        repository_id: "EffortlessMetrics/ripr-swarm".into(),
        snapshot_id: TREE_ID.into(),
        source_view: RiprSourceViewV1::GitTree,
        source_digest: TREE_DIGEST.into(),
        config_digest: HASH.into(),
        analyzer_generation: "ripr-analyzer.v1".into(),
        seam_id: "seam-1".into(),
        subject_id: "subject-1".into(),
        subject_body_digest: HASH.into(),
    }
}

fn request() -> RiprAnalysisRequestV1 {
    RiprAnalysisRequestV1 {
        schema_version: RIPR_ANALYSIS_REQUEST_SCHEMA_VERSION.into(),
        request_id: "request-1".into(),
        capability: RiprProviderCapabilityV1::TestGripSummary,
        repository: RiprRepositorySnapshotV1 {
            repository_id: bindings().repository_id,
            snapshot_id: bindings().snapshot_id,
            source_view: bindings().source_view,
            source_digest: bindings().source_digest,
        },
        subject: RiprEvidenceSubjectV1 {
            requirement_id: Some("REQ-1".into()),
            evidence_purpose: Some("boundary discriminator".into()),
            seam_id: bindings().seam_id,
            subject_id: bindings().subject_id,
            subject_body_digest: bindings().subject_body_digest,
        },
        analysis_mode: "ready".into(),
        profile: "rust".into(),
        config_digest: bindings().config_digest,
        analyzer_generation: bindings().analyzer_generation,
        output_root: "target/ripr-provider".into(),
        requested_claim: "static test-grip evidence".into(),
    }
}

fn evidence_summary(missing: usize) -> TestEvidenceSummary {
    TestEvidenceSummary::from_parts(
        "seam-1",
        vec![TestEvidenceEntry {
            test_name: "grips_boundary".into(),
            file: "crates/ripr/tests/grip.rs".into(),
            line: 42,
            oracle_kind: OracleKind::ExactValue.as_str().into(),
            oracle_strength: "strong".into(),
            relation_reason: "direct_owner_call".into(),
            relation_confidence: String::new(),
            assertion_shape: String::new(),
            exact_assertion_text: None,
            test_target_identity: None,
            has_test_target: true,
        }],
        &(0..missing)
            .map(|index| format!("missing-{index}"))
            .collect::<Vec<_>>(),
    )
}

fn authoritative_production(missing: usize) -> ProductionRiprAnalysisResult {
    authoritative_production_with_status(ExposureClass::Exposed, missing)
}

fn authoritative_production_with_status(
    native_status: ExposureClass,
    missing: usize,
) -> ProductionRiprAnalysisResult {
    ProductionRiprAnalysisResult {
        bindings: bindings(),
        disposition: ProductionRiprAnalysisDisposition::Authoritative {
            native_status,
            evidence: Box::new(evidence_summary(missing)),
            analyzed_subject_count: 1,
            truncated: false,
        },
    }
}

fn project(
    request: RiprAnalysisRequestV1,
    production: ProductionRiprAnalysisResult,
) -> Result<RiprAnalysisReceiptV1, RiprProviderContractErrorV1> {
    project_production_ripr_analysis_receipt(request, production, "0.4.0", HASH)
}

#[test]
fn completed_authoritative_projection_validates() -> Result<(), String> {
    let receipt = project(request(), authoritative_production(0))
        .map_err(|error| format!("projection failed: {error}"))?;
    assert_eq!(receipt.result_class, RiprProviderResultClassV1::Completed);
    assert!(receipt.analysis_complete);
    assert_eq!(receipt.native_status, Some(ExposureClass::Exposed));
    assert_eq!(
        receipt
            .summary
            .as_ref()
            .map(|summary| summary.seam_id.as_str()),
        Some("seam-1")
    );
    assert_eq!(
        receipt
            .summary
            .as_ref()
            .map(|s| s.missing_discriminator_count),
        Some(0)
    );
    receipt
        .validate()
        .map_err(|error| format!("expected validated receipt, got {error}"))
}

#[test]
fn findings_projection_retains_missing_discriminator_denominator() -> Result<(), String> {
    let receipt = project(request(), authoritative_production(1))
        .map_err(|error| format!("projection failed: {error}"))?;
    assert_eq!(receipt.result_class, RiprProviderResultClassV1::Findings);
    assert_eq!(
        receipt
            .summary
            .as_ref()
            .map(|summary| summary.missing_discriminator_count),
        Some(1)
    );
    receipt
        .validate()
        .map_err(|error| format!("expected validated receipt, got {error}"))
}

#[test]
fn stale_snapshot_binding_emits_stale_input_not_completed() -> Result<(), String> {
    let mut production = authoritative_production(0);
    production.bindings.snapshot_id = "git-tree:ffffffffffffffffffffffffffffffffffffffff".into();
    let receipt =
        project(request(), production).map_err(|error| format!("projection failed: {error}"))?;
    assert_eq!(receipt.result_class, RiprProviderResultClassV1::StaleInput);
    assert!(!receipt.analysis_complete);
    assert!(receipt.summary.is_none());
    assert!(
        receipt
            .diagnostics
            .iter()
            .any(|diag| diag.code == "stale_input"),
        "expected stale_input diagnostic, got {receipt:?}"
    );
    receipt
        .validate()
        .map_err(|error| format!("expected validated stale receipt, got {error}"))
}

#[test]
fn analyzer_generation_mismatch_fails_closed_with_stale_input() -> Result<(), String> {
    let mut production = authoritative_production(0);
    production.bindings.analyzer_generation = "ripr-analyzer.v0".into();
    let receipt =
        project(request(), production).map_err(|error| format!("projection failed: {error}"))?;
    assert_eq!(receipt.result_class, RiprProviderResultClassV1::StaleInput);
    assert!(
        receipt.diagnostics[0]
            .message
            .contains("analyzer_generation"),
        "message should name the mismatched field: {}",
        receipt.diagnostics[0].message
    );
    Ok(())
}

#[test]
fn receipt_validation_capability_is_unsupported_not_completed() -> Result<(), String> {
    let mut analysis_request = request();
    analysis_request.capability = RiprProviderCapabilityV1::CapturedRiprReceiptValidation;
    let receipt = project(analysis_request, authoritative_production(0))
        .map_err(|error| format!("projection failed: {error}"))?;
    assert_eq!(receipt.result_class, RiprProviderResultClassV1::Unsupported);
    assert!(!receipt.analysis_complete);
    receipt
        .validate()
        .map_err(|error| format!("expected validated unsupported receipt, got {error}"))
}

#[test]
fn malformed_request_refuses_projection_before_receipt_construction() {
    let mut bad_request = request();
    bad_request.schema_version = "ripr_analysis_request.v9".into();
    let outcome = project(bad_request, authoritative_production(0));
    assert_eq!(
        outcome.err().map(|error| error.code),
        Some(RiprProviderContractErrorCodeV1::UnsupportedSchema)
    );
}

#[test]
fn disclosed_production_partial_preserves_diagnostics() -> Result<(), String> {
    let production = ProductionRiprAnalysisResult {
        bindings: bindings(),
        disposition: ProductionRiprAnalysisDisposition::Disclosed {
            result_class: RiprProviderResultClassV1::Partial,
            diagnostics: vec![RiprProviderDiagnosticV1 {
                code: "seams_deferred".into(),
                message: "inventory incomplete".into(),
                source_path: None,
                start_line: None,
                start_column: None,
                next_action: None,
            }],
            limitations: vec!["bounded preview".into()],
            truncated: false,
        },
    };
    let receipt =
        project(request(), production).map_err(|error| format!("projection failed: {error}"))?;
    assert_eq!(receipt.result_class, RiprProviderResultClassV1::Partial);
    assert_eq!(receipt.diagnostics[0].code, "seams_deferred");
    assert_eq!(receipt.limitations, vec!["bounded preview"]);
    receipt
        .validate()
        .map_err(|error| format!("expected validated partial receipt, got {error}"))
}

#[test]
fn native_exposure_status_maps_fail_closed_result_class() -> Result<(), String> {
    for native_status in ExposureClass::ALL {
        let status = native_status.clone();
        let receipt = project(
            request(),
            authoritative_production_with_status(status.clone(), 0),
        )
        .map_err(|error| format!("projection failed for {status:?}: {error}"))?;
        match status {
            ExposureClass::Exposed => {
                assert_eq!(receipt.result_class, RiprProviderResultClassV1::Completed);
                assert_eq!(receipt.native_status, Some(ExposureClass::Exposed));
                assert!(receipt.analysis_complete);
            }
            ExposureClass::WeaklyExposed
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::NoStaticPath => {
                assert_eq!(receipt.result_class, RiprProviderResultClassV1::Findings);
                assert_eq!(receipt.native_status, Some(status.clone()));
                assert!(receipt.analysis_complete);
            }
            ExposureClass::InfectionUnknown
            | ExposureClass::PropagationUnknown
            | ExposureClass::StaticUnknown => {
                assert_eq!(receipt.result_class, RiprProviderResultClassV1::NotProven);
                assert!(receipt.native_status.is_none());
                assert!(!receipt.analysis_complete);
                assert!(receipt.summary.is_none());
                assert!(
                    receipt.diagnostics.iter().any(|diag| {
                        diag.code == "native_exposure_not_proven"
                            && diag.message.contains(status.as_str())
                    }),
                    "expected diagnostic naming {status:?}, got {receipt:?}"
                );
            }
        }
        receipt
            .validate()
            .map_err(|error| format!("expected validated receipt for {status:?}, got {error}"))?;
    }
    Ok(())
}

#[test]
fn exposed_with_missing_discriminators_is_findings_not_completed() -> Result<(), String> {
    let receipt = project(request(), authoritative_production(1))
        .map_err(|error| format!("projection failed: {error}"))?;
    assert_eq!(receipt.result_class, RiprProviderResultClassV1::Findings);
    assert_eq!(receipt.native_status, Some(ExposureClass::Exposed));
    receipt
        .validate()
        .map_err(|error| format!("expected validated receipt, got {error}"))
}

#[test]
fn evidence_seam_mismatch_cannot_project_authoritative_summary() -> Result<(), String> {
    let mut production = authoritative_production(0);
    if let ProductionRiprAnalysisDisposition::Authoritative { evidence, .. } =
        &mut production.disposition
    {
        evidence.seam_id = "other-seam".into();
    }
    let receipt =
        project(request(), production).map_err(|error| format!("projection failed: {error}"))?;
    assert_eq!(receipt.result_class, RiprProviderResultClassV1::StaleInput);
    assert!(receipt.summary.is_none());
    Ok(())
}
