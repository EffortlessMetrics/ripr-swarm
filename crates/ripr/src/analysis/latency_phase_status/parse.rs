//! Test-only parsers for [`super::review_evidence_window_evaluated_status`] shapes (#17186).

/// Producer site for evaluated-window statuses; cited in parse errors.
pub(super) const REVIEW_EVIDENCE_WINDOW_EVALUATED_PRODUCER: &str =
    "crates/ripr/src/analysis/seam_inventory.rs::classify_evidence_windows";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ReviewEvidenceWindowEvaluatedCounts {
    pub(super) window_len: usize,
    pub(super) retained: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ReviewEvidenceWindowStatus {
    /// Carries the retained-payload bound oracle in `cli_smoke`.
    Evaluated {
        evaluated_total: usize,
        counts: ReviewEvidenceWindowEvaluatedCounts,
    },
    /// Another shape under the same phase; committed tests ignore it.
    Supplementary { status: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ParsedLatencyTraceFields {
    pub(super) phase: String,
    pub(super) status: String,
}

/// Extract `phase` and `status` from one `ripr_repo_exposure_latency` stderr line.
pub(super) fn parse_latency_trace_fields(line: &str) -> Option<ParsedLatencyTraceFields> {
    let rest = line.strip_prefix("ripr_repo_exposure_latency ")?;
    let mut phase = None;
    let mut status = None;
    for field in rest.split_whitespace() {
        if let Some(value) = field.strip_prefix("phase=") {
            phase = Some(value.to_string());
        } else if let Some(value) = field.strip_prefix("status=") {
            status = Some(value.to_string());
        }
    }
    Some(ParsedLatencyTraceFields {
        phase: phase?,
        status: status?,
    })
}

/// Classify one `status=` payload for [`super::REVIEW_EVIDENCE_WINDOW_PHASE`].
pub(super) fn classify_review_evidence_window_status(
    status: &str,
) -> Result<ReviewEvidenceWindowStatus, String> {
    const EVALUATED_STATUS_PREFIX: &str = "evaluated_";
    let Some(body) = status.strip_prefix(EVALUATED_STATUS_PREFIX) else {
        return Ok(ReviewEvidenceWindowStatus::Supplementary {
            status: status.to_string(),
        });
    };
    parse_evaluated_status(body, status)
}

fn parse_evaluated_status(body: &str, status: &str) -> Result<ReviewEvidenceWindowStatus, String> {
    const WINDOW_INFIX: &str = "_window_";
    const RETAINED_INFIX: &str = "_retained_";
    let phase = super::REVIEW_EVIDENCE_WINDOW_PHASE;
    let producer = REVIEW_EVIDENCE_WINDOW_EVALUATED_PRODUCER;
    let (evaluated_str, after_evaluated) = body.split_once(WINDOW_INFIX).ok_or_else(|| {
        evaluated_parse_error(
            phase,
            status,
            producer,
            "missing `_window_` in evaluated shape",
        )
    })?;
    let evaluated_total = evaluated_str.parse::<usize>().map_err(|_parse_err| {
        evaluated_parse_error(phase, status, producer, "evaluated total is not a usize")
    })?;
    let (window_str, retained_str) =
        after_evaluated.split_once(RETAINED_INFIX).ok_or_else(|| {
            evaluated_parse_error(
                phase,
                status,
                producer,
                "missing `_retained_` in evaluated shape",
            )
        })?;
    let window_len = window_str.parse::<usize>().map_err(|_parse_err| {
        evaluated_parse_error(phase, status, producer, "window length is not a usize")
    })?;
    let retained = retained_str.parse::<usize>().map_err(|_parse_err| {
        evaluated_parse_error(phase, status, producer, "retained count is not a usize")
    })?;
    Ok(ReviewEvidenceWindowStatus::Evaluated {
        evaluated_total,
        counts: ReviewEvidenceWindowEvaluatedCounts {
            window_len,
            retained,
        },
    })
}

fn evaluated_parse_error(phase: &str, status: &str, producer: &str, detail: &str) -> String {
    format!("phase={phase} status={status:?} {detail}; producer={producer}")
}

/// When `line` is an evaluated [`super::REVIEW_EVIDENCE_WINDOW_PHASE`] trace, return its counts.
///
/// Supplementary shapes under the same phase yield `Ok(None)` instead of an error.
pub(super) fn try_parse_review_evidence_window_evaluated_from_line(
    line: &str,
) -> Result<Option<ReviewEvidenceWindowEvaluatedCounts>, String> {
    let Some(fields) = parse_latency_trace_fields(line) else {
        return Ok(None);
    };
    if fields.phase != super::REVIEW_EVIDENCE_WINDOW_PHASE {
        return Ok(None);
    }
    match classify_review_evidence_window_status(&fields.status)? {
        ReviewEvidenceWindowStatus::Evaluated { counts, .. } => Ok(Some(counts)),
        ReviewEvidenceWindowStatus::Supplementary { .. } => Ok(None),
    }
}
