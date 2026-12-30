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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProductionRiprAnalysisResult {
    /// Identities the analyzer bound for this run.
    pub bindings: ProductionProviderBindings,
    /// Authoritative exposure facts or a disclosed non-complete outcome.
    pub disposition: ProductionRiprAnalysisDisposition,
}

/// Identities the production analyzer actually consumed for one run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProductionProviderBindings {
    /// Repository identity carried by the request snapshot.
    pub repository_id: String,
    /// Snapshot identity from the request.
    pub snapshot_id: String,
    /// Source view consumed by analysis.
    pub source_view: RiprSourceViewV1,
    /// Digest of the analyzed source tree.
    pub source_digest: String,
    /// Digest of the configuration used for the run.
    pub config_digest: String,
    /// Analyzer generation string that must match the request.
    pub analyzer_generation: String,
    /// Seam identity from the request subject binding.
    pub seam_id: String,
    /// Subject identity from the request.
    pub subject_id: String,
    /// Digest of the subject body analyzed.
    pub subject_body_digest: String,
}

/// How one production run ended, before public receipt projection.
/// Whether the analyzer produced authoritative exposure facts or a disclosed
/// non-complete provider result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProductionRiprAnalysisDisposition {
    /// Complete static analysis with native exposure and test-evidence summary.
    Authoritative {
        /// Native exposure classification for the changed behavior.
        native_status: ExposureClass,
        /// Related-test evidence summary from production analysis.
        evidence: Box<TestEvidenceSummary>,
        /// Count of subjects included before any truncation disclosure.
        analyzed_subject_count: u64,
        /// When true, the receipt must disclose partial truncation.
        truncated: bool,
    },
    /// A bounded outcome that maps directly to a provider result class.
    Disclosed {
        /// Declared provider result class for this run.
        result_class: RiprProviderResultClassV1,
        /// Structured diagnostics explaining the disclosed outcome.
        diagnostics: Vec<RiprProviderDiagnosticV1>,
        /// Human-readable limitations carried into the receipt.
        limitations: Vec<String>,
        /// When true, analysis stopped before covering the full scope.
        truncated: bool,
    },
}

/// Map one validated request and bound production result into a receipt that
/// passes `RiprAnalysisReceiptV1::validate`.
pub fn project_production_ripr_analysis_receipt(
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
            let (result_class, diagnostics) = map_authoritative_result_class(
                &native_status,
                evidence.missing_discriminator_count,
            );
            if result_class == RiprProviderResultClassV1::NotProven {
                return finish(build_disclosed_receipt(
                    request,
                    provider_version,
                    binary_digest,
                    result_class,
                    diagnostics,
                    Vec::new(),
                    false,
                ));
            }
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

/// Map native exposure plus discriminator gaps into a provider result class.
/// Unknown infection/propagation/static judgments must not surface as `Completed`.
fn map_authoritative_result_class(
    native_status: &ExposureClass,
    missing_discriminator_count: usize,
) -> (RiprProviderResultClassV1, Vec<RiprProviderDiagnosticV1>) {
    use ExposureClass::{
        Exposed, InfectionUnknown, NoStaticPath, PropagationUnknown, ReachableUnrevealed,
        StaticUnknown, WeaklyExposed,
    };
    match *native_status {
        Exposed if missing_discriminator_count > 0 => {
            (RiprProviderResultClassV1::Findings, Vec::new())
        }
        Exposed => (RiprProviderResultClassV1::Completed, Vec::new()),
        WeaklyExposed | ReachableUnrevealed | NoStaticPath => {
            (RiprProviderResultClassV1::Findings, Vec::new())
        }
        InfectionUnknown | PropagationUnknown | StaticUnknown => {
            let status_token = native_status.as_str();
            (
                RiprProviderResultClassV1::NotProven,
                vec![RiprProviderDiagnosticV1 {
                    code: "native_exposure_not_proven".into(),
                    message: format!(
                        "native exposure status `{status_token}` is not a completed provider finding"
                    ),
                    source_path: None,
                    start_line: None,
                    start_column: None,
                    next_action: Some(
                        "treat the receipt as incomplete evidence, not a clean result".into(),
                    ),
                }],
            )
        }
    }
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
