//! Opt-in stderr trace switches shared by the resource-cost receipt and the
//! work-count line (#14199).
//!
//! These read two environment variables and format a receipt prefix. They
//! sit below the language adapters so the parse counters in
//! [`work_counts`](super::work_counts) can emit without reaching back into
//! the `ripr` facade, which owns the resource-cost receipt itself.

/// The opt-in stderr trace switch the resource-cost receipt owns. Presence enables
/// tracing; the value is never read, so `RIPR_REPO_EXPOSURE_LATENCY_TRACE=0`
/// still enables it - the same contract the phase trace already had.
pub const LATENCY_TRACE_ENV: &str = "RIPR_REPO_EXPOSURE_LATENCY_TRACE";

/// Optional receipt-authentication token. A harness that scrapes receipts from
/// stderr sets this to a fresh random value per child; the receipt lines then
/// carry `token=<value>` after the receipt prefix, so a line that merely starts
/// with the receipt prefix (for example one injected through a hostile file
/// name in a diagnostic) is not trusted as machine data. Unset, or not 1-64
/// ASCII alphanumerics, the receipt keeps its original unauthenticated shape.
pub const RECEIPT_TOKEN_ENV: &str = "RIPR_REPO_EXPOSURE_LATENCY_RECEIPT_TOKEN";

/// The receipt line prefix for `prefix` (which ends in a space), carrying the
/// harness token when one was supplied.
pub fn authenticated_receipt_prefix(prefix: &str) -> String {
    receipt_prefix_with_token(prefix, std::env::var(RECEIPT_TOKEN_ENV).ok().as_deref())
}

/// The receipt prefix for `prefix` with `token` appended when it is 1-64
/// ASCII alphanumerics; otherwise `prefix` unchanged.
pub fn receipt_prefix_with_token(prefix: &str, token: Option<&str>) -> String {
    match token.filter(|token| {
        (1..=64).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_alphanumeric())
    }) {
        Some(token) => format!("{prefix}token={token} "),
        None => prefix.to_string(),
    }
}

/// Whether the opt-in trace family is enabled for this process.
pub fn latency_trace_enabled() -> bool {
    std::env::var_os(LATENCY_TRACE_ENV).is_some()
}
