//! Integration-test mirror of `crates/ripr/src/analysis/latency_phase_status.rs` (#17186).
//!
//! `tests/*` targets cannot see `pub(crate)` library items. Keep this parser
//! aligned with the producer-owned module; unit tests on that module are the
//! discriminating controls.

const REVIEW_EVIDENCE_WINDOW_PHASE: &str = "review_evidence_window";
const EVALUATED_STATUS_PREFIX: &str = "evaluated_";
const WINDOW_INFIX: &str = "_window_";
const RETAINED_INFIX: &str = "_retained_";

/// When `line` is an evaluated `review_evidence_window` trace, return `(window_len, retained)`.
///
/// Supplementary shapes under the same phase yield `Ok(None)` instead of an error.
pub(crate) fn try_parse_review_evidence_window_evaluated_from_line(
    line: &str,
) -> Result<Option<(usize, usize)>, String> {
    let Some(rest) = line.strip_prefix("ripr_repo_exposure_latency ") else {
        return Ok(None);
    };
    let mut phase = None;
    let mut status = None;
    for field in rest.split_whitespace() {
        if let Some(value) = field.strip_prefix("phase=") {
            phase = Some(value);
        } else if let Some(value) = field.strip_prefix("status=") {
            status = Some(value);
        }
    }
    let (phase, status) = match (phase, status) {
        (Some(phase), Some(status)) => (phase, status),
        _ => return Ok(None),
    };
    if phase != REVIEW_EVIDENCE_WINDOW_PHASE {
        return Ok(None);
    }
    let Some(body) = status.strip_prefix(EVALUATED_STATUS_PREFIX) else {
        return Ok(None);
    };
    let (evaluated_str, after_evaluated) = match body.split_once(WINDOW_INFIX) {
        Some(parts) => parts,
        None => {
            return Err(format!(
                "phase={REVIEW_EVIDENCE_WINDOW_PHASE} status={status:?} missing `_window_` in evaluated shape; producer=crates/ripr/src/analysis/seam_inventory.rs::classify_evidence_windows"
            ));
        }
    };
    if evaluated_str.parse::<usize>().is_err() {
        return Err(format!(
            "phase={REVIEW_EVIDENCE_WINDOW_PHASE} status={status:?} evaluated total is not a usize; producer=crates/ripr/src/analysis/seam_inventory.rs::classify_evidence_windows"
        ));
    }
    let (window_str, retained_str) = match after_evaluated.split_once(RETAINED_INFIX) {
        Some(parts) => parts,
        None => {
            return Err(format!(
                "phase={REVIEW_EVIDENCE_WINDOW_PHASE} status={status:?} missing `_retained_` in evaluated shape; producer=crates/ripr/src/analysis/seam_inventory.rs::classify_evidence_windows"
            ));
        }
    };
    let window_len = window_str.parse::<usize>().map_err(|_parse_err| {
        format!(
            "phase={REVIEW_EVIDENCE_WINDOW_PHASE} status={status:?} window length is not a usize; producer=crates/ripr/src/analysis/seam_inventory.rs::classify_evidence_windows"
        )
    })?;
    let retained = retained_str.parse::<usize>().map_err(|_parse_err| {
        format!(
            "phase={REVIEW_EVIDENCE_WINDOW_PHASE} status={status:?} retained count is not a usize; producer=crates/ripr/src/analysis/seam_inventory.rs::classify_evidence_windows"
        )
    })?;
    Ok(Some((window_len, retained)))
}
