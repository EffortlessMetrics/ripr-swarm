//! Discriminating controls for `analysis::latency_phase_status` (#17186).

use ripr::analysis::latency_phase_status::{
    REVIEW_EVIDENCE_WINDOW_EVALUATED_PRODUCER, REVIEW_EVIDENCE_WINDOW_PHASE,
    ReviewEvidenceWindowStatus, classify_review_evidence_window_status, parse_latency_trace_fields,
    review_evidence_window_evaluated_status, try_parse_review_evidence_window_evaluated_from_line,
};

fn sample_latency_line(phase: &str, status: &str) -> String {
    format!("ripr_repo_exposure_latency phase={phase} status={status} duration_ms=0")
}

#[test]
fn producer_evaluated_status_round_trips_without_test_side_literals() -> Result<(), String> {
    let status = review_evidence_window_evaluated_status(40, 32, 10);
    let line = sample_latency_line(REVIEW_EVIDENCE_WINDOW_PHASE, &status);
    let counts = try_parse_review_evidence_window_evaluated_from_line(&line)?
        .ok_or_else(|| format!("evaluated line must parse: {line}"))?;
    assert_eq!(counts.window_len, 32);
    assert_eq!(counts.retained, 10);
    Ok(())
}

/// Known-wrong control: a second shape under the same phase must not fail parsing.
#[test]
fn supplementary_status_under_review_evidence_window_is_tolerated() -> Result<(), String> {
    let evaluated = sample_latency_line(
        REVIEW_EVIDENCE_WINDOW_PHASE,
        &review_evidence_window_evaluated_status(40, 32, 10),
    );
    let built = sample_latency_line(REVIEW_EVIDENCE_WINDOW_PHASE, "built_window_32_pending_1");
    assert!(try_parse_review_evidence_window_evaluated_from_line(&evaluated)?.is_some());
    assert!(try_parse_review_evidence_window_evaluated_from_line(&built)?.is_none());
    assert_eq!(
        classify_review_evidence_window_status("built_window_32_pending_1")?,
        ReviewEvidenceWindowStatus::Supplementary {
            status: "built_window_32_pending_1".to_string()
        }
    );
    Ok(())
}

/// Removal control: dropping `_retained_` from the evaluated shape must fail with context.
#[test]
fn evaluated_shape_missing_retained_names_phase_status_and_producer() {
    let status = "evaluated_40_window_32";
    let error = classify_review_evidence_window_status(status)
        .err()
        .unwrap_or_default();
    assert!(
        error.contains(&format!("phase={REVIEW_EVIDENCE_WINDOW_PHASE}")),
        "{error}"
    );
    assert!(error.contains(&format!("status={status:?}")), "{error}");
    assert!(
        error.contains(REVIEW_EVIDENCE_WINDOW_EVALUATED_PRODUCER),
        "{error}"
    );
    assert!(error.contains("_retained_"), "{error}");
}

#[test]
fn latency_trace_field_parse_reads_optional_token() -> Result<(), String> {
    let line = "ripr_repo_exposure_latency token=t1 phase=cache_load status=hit duration_ms=3";
    let fields = parse_latency_trace_fields(line)
        .ok_or_else(|| "expected a latency trace line".to_string())?;
    assert_eq!(fields.phase, "cache_load");
    assert_eq!(fields.status, "hit");
    Ok(())
}
