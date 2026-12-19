//! Project production analyzer output into the public provider receipt contract
//! (#11532 / #3309). The CLI and other adapters must call this service; they must
//! not assemble `RiprAnalysisReceiptV1` themselves.

use crate::domain::{ExposureClass, TestEvidenceSummary};
use crate::provider_contract::{
    RIPR_ANALYSIS_RECEIPT_SCHEMA_VERSION, RIPR_PROVIDER_CLAIM_BOUNDARY,
    RIPR_REQUIRED_EXCLUDED_CLAIMS, RiprAnalysisReceiptV1, RiprAnalysisRequestV1,
    RiprProviderCapabilityV1, RiprProviderContractErrorV1, RiprProviderDiagnosticV1,
    RiprProviderEvidenceSummaryV1, RiprProviderResultClassV1, RiprSourceViewV1,
};

/// Production analyzer output bound to the identities a provider receipt must
/// preserve. Analysis producers assemble this; this module does not run analysis.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "staged provider receipt projection; #3310 wires the installed provider adapter to this service"
    )
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProductionRiprAnalysisResult {
    pub(crate) bindings: ProductionProviderBindings,
    pub(crate) disposition: ProductionRiprAnalysisDisposition,
}

/// Identities the production analyzer actually consumed for one run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProductionProviderBindings {
    pub(crate) repository_id: String,
    pub(crate) snapshot_id: String,
    pub(crate) source_view: RiprSourceViewV1,
    pub(crate) source_digest: String,
    pub(crate) config_digest: String,
    pub(crate) analyzer_generation: String,
    pub(crate) seam_id: String,
    pub(crate) subject_id: String,
    pub(crate) subject_body_digest: String,
}

/// How one production run ended, before public receipt projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProductionRiprAnalysisDisposition {
    Authoritative {
        native_status: ExposureClass,
        evidence: TestEvidenceSummary,
        analyzed_subject_count: u64,
        truncated: bool,
    },
    Disclosed {
        result_class: RiprProviderResultClassV1,
        diagnostics: Vec<RiprProviderDiagnosticV1>,
        limitations: Vec<String>,
        truncated: bool,
    },
}

/// Map one validated request and bound production result into a receipt that
/// passes `RiprAnalysisReceiptV1::validate`.
pub(crate) fn project_production_ripr_analysis_receipt(
    request: RiprAnalysisRequestV1,
    production: ProductionRiprAnalysisResult,
    provider_version: impl Into<String>,
    binary_digest: impl Into<String>,
) -> Result<RiprAnalysisReceiptV1, RiprProviderContractErrorV1> {
    request.validate()?;

    let provider_version = provider_version.into();
    let binary_digest = binary_digest.into();

    if request.capability == RiprProviderCapabilityV1::CapturedRiprReceiptValidation {
        return finish(build_disclosed_receipt(
            request,
            provider_version,
            binary_digest,
            RiprProviderResultClassV1::Unsupported,
            vec![RiprProviderDiagnosticV1 {
                code: "unsupported_capability".into(),
                message: "captured receipt validation is not an analysis capability".into(),
                source_path: None,
                start_line: None,
                start_column: None,
                next_action: None,
            }],
            Vec::new(),
            false,
        ));
    }

    if let Some(reason) = binding_mismatch(&request, &production.bindings) {
        return finish(build_disclosed_receipt(
            request,
            provider_version,
            binary_digest,
            RiprProviderResultClassV1::StaleInput,
            vec![RiprProviderDiagnosticV1 {
                code: "stale_input".into(),
                message: reason,
                source_path: None,
                start_line: None,
                start_column: None,
                next_action: Some("supply a request that matches the analyzed snapshot".into()),
            }],
            Vec::new(),
            false,
        ));
    }

    let receipt = match production.disposition {
        ProductionRiprAnalysisDisposition::Authoritative {
            native_status,
            evidence,
            analyzed_subject_count,
            truncated,
        } => {
            if evidence.seam_id != request.subject.seam_id {
                return finish(build_disclosed_receipt(
                    request,
                    provider_version,
                    binary_digest,
                    RiprProviderResultClassV1::StaleInput,
                    vec![RiprProviderDiagnosticV1 {
                        code: "stale_input".into(),
                        message: "production evidence summary seam does not match the request"
                            .into(),
                        source_path: None,
                        start_line: None,
                        start_column: None,
                        next_action: None,
                    }],
                    Vec::new(),
                    false,
                ));
            }
            if truncated {
                return finish(build_disclosed_receipt(
                    request,
                    provider_version,
                    binary_digest,
                    RiprProviderResultClassV1::Partial,
                    vec![RiprProviderDiagnosticV1 {
                        code: "truncated_analysis".into(),
                        message: "analysis stopped before the bounded scope completed".into(),
                        source_path: None,
                        start_line: None,
                        start_column: None,
                        next_action: None,
                    }],
                    Vec::new(),
                    true,
                ));
            }
            if analyzed_subject_count == 0 {
                return finish(build_disclosed_receipt(
                    request,
                    provider_version,
                    binary_digest,
                    RiprProviderResultClassV1::NotProven,
                    vec![RiprProviderDiagnosticV1 {
                        code: "zero_subjects".into(),
                        message: "authoritative capabilities require a nonzero analyzed subject"
                            .into(),
                        source_path: None,
                        start_line: None,
                        start_column: None,
                        next_action: None,
                    }],
                    Vec::new(),
                    false,
                ));
            }
            let result_class = if evidence.missing_discriminator_count > 0 {
                RiprProviderResultClassV1::Findings
            } else {
                RiprProviderResultClassV1::Completed
            };
            build_authoritative_receipt(
                request,
                provider_version,
                binary_digest,
                result_class,
                native_status,
                provider_summary(&evidence, analyzed_subject_count),
                false,
            )
        }
        ProductionRiprAnalysisDisposition::Disclosed {
            result_class,
            diagnostics,
            limitations,
            truncated,
        } => build_disclosed_receipt(
            request,
            provider_version,
            binary_digest,
            result_class,
            diagnostics,
            limitations,
            truncated,
        ),
    };

    finish(receipt)
}

fn finish(
    receipt: RiprAnalysisReceiptV1,
) -> Result<RiprAnalysisReceiptV1, RiprProviderContractErrorV1> {
    receipt.validate()?;
    Ok(receipt)
}

fn binding_mismatch(
    request: &RiprAnalysisRequestV1,
    bindings: &ProductionProviderBindings,
) -> Option<String> {
    let repository = &request.repository;
    let subject = &request.subject;
    let checks: [(&str, bool); 9] = [
        (
            "repository_id",
            bindings.repository_id == repository.repository_id,
        ),
        (
            "snapshot_id",
            bindings.snapshot_id == repository.snapshot_id,
        ),
        (
            "source_view",
            bindings.source_view == repository.source_view,
        ),
        (
            "source_digest",
            bindings.source_digest == repository.source_digest,
        ),
        (
            "config_digest",
            bindings.config_digest == request.config_digest,
        ),
        (
            "analyzer_generation",
            bindings.analyzer_generation == request.analyzer_generation,
        ),
        ("seam_id", bindings.seam_id == subject.seam_id),
        ("subject_id", bindings.subject_id == subject.subject_id),
        (
            "subject_body_digest",
            bindings.subject_body_digest == subject.subject_body_digest,
        ),
    ];
    let mut mismatches = Vec::new();
    for (field, ok) in checks {
        if !ok {
            mismatches.push(field);
        }
    }
    if mismatches.is_empty() {
        None
    } else {
        Some(format!(
            "production bindings disagree with the request for: {}",
            mismatches.join(", ")
        ))
    }
}

fn provider_summary(
    evidence: &TestEvidenceSummary,
    analyzed_subject_count: u64,
) -> RiprProviderEvidenceSummaryV1 {
    RiprProviderEvidenceSummaryV1 {
        seam_id: evidence.seam_id.clone(),
        analyzed_subject_count,
        related_tests: evidence
            .related_tests
            .iter()
            .cloned()
            .map(Into::into)
            .collect(),
        missing_discriminator_count: evidence.missing_discriminator_count as u64,
        strongest_oracle: evidence.strongest_oracle.clone(),
        fingerprint: evidence.fingerprint.clone(),
    }
}

fn build_authoritative_receipt(
    request: RiprAnalysisRequestV1,
    provider_version: String,
    binary_digest: String,
    result_class: RiprProviderResultClassV1,
    native_status: ExposureClass,
    summary: RiprProviderEvidenceSummaryV1,
    truncated: bool,
) -> RiprAnalysisReceiptV1 {
    RiprAnalysisReceiptV1 {
        schema_version: RIPR_ANALYSIS_RECEIPT_SCHEMA_VERSION.into(),
        analyzer_generation: request.analyzer_generation.clone(),
        request,
        provider_version,
        binary_digest,
        result_class,
        native_status: Some(native_status),
        analysis_complete: true,
        truncated,
        summary: Some(summary),
        diagnostics: Vec::new(),
        limitations: Vec::new(),
        claim_boundary: RIPR_PROVIDER_CLAIM_BOUNDARY.into(),
        excluded_claims: excluded_claims(),
    }
}

fn build_disclosed_receipt(
    request: RiprAnalysisRequestV1,
    provider_version: String,
    binary_digest: String,
    result_class: RiprProviderResultClassV1,
    diagnostics: Vec<RiprProviderDiagnosticV1>,
    limitations: Vec<String>,
    truncated: bool,
) -> RiprAnalysisReceiptV1 {
    RiprAnalysisReceiptV1 {
        schema_version: RIPR_ANALYSIS_RECEIPT_SCHEMA_VERSION.into(),
        analyzer_generation: request.analyzer_generation.clone(),
        request,
        provider_version,
        binary_digest,
        result_class,
        native_status: None,
        analysis_complete: false,
        truncated,
        summary: None,
        diagnostics,
        limitations,
        claim_boundary: RIPR_PROVIDER_CLAIM_BOUNDARY.into(),
        excluded_claims: excluded_claims(),
    }
}

fn excluded_claims() -> Vec<String> {
    RIPR_REQUIRED_EXCLUDED_CLAIMS
        .iter()
        .map(|claim| (*claim).to_string())
        .collect()
}

#[cfg(test)]
mod tests;
