//! Producer-owned status vocabulary for selected latency-trace phases (#17186).
//!
//! [`super::resource_cost::trace_latency_phase`] owns the stderr line shape;
//! this module owns how named phases spell their `status=` field and how
//! committed tests interpret those shapes without restating the grammar.

/// Phase name for per-window evaluated/retained accounting during review evidence.
pub(crate) const REVIEW_EVIDENCE_WINDOW_PHASE: &str = "review_evidence_window";

const EVALUATED_STATUS_PREFIX: &str = "evaluated_";
const WINDOW_INFIX: &str = "_window_";
const RETAINED_INFIX: &str = "_retained_";

/// Emit the evaluated-window `status=` value for [`REVIEW_EVIDENCE_WINDOW_PHASE`].
pub(crate) fn review_evidence_window_evaluated_status(
    evaluated: usize,
    window_len: usize,
    retained: usize,
) -> String {
    format!(
        "{EVALUATED_STATUS_PREFIX}{evaluated}{WINDOW_INFIX}{window_len}{RETAINED_INFIX}{retained}"
    )
}

#[cfg(test)]
mod parse;

#[cfg(test)]
#[path = "latency_phase_status/tests.rs"]
mod tests;
